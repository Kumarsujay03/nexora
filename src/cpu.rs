// CPU: total use, per-app use, temperature, alerts and a priority boost for the
// app you are using. Reads /proc/stat, each app cgroup's cpu.stat and one thermal
// sensor per tick; writes nothing unless focus changes or an alert fires.

use crate::config::Config;
use crate::sys::{self, Group, Kind};
use std::collections::HashMap;
use std::fs;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Instant;

/// Weight for the app you are using; every other app keeps systemd's default 100.
/// Under full load it gets 4 times the CPU share of each background app.
const BOOST_WEIGHT: u32 = 400;

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub enum CpuLevel {
    Ok,
    Warn,
    Crit,
}

impl CpuLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            CpuLevel::Ok => "ok",
            CpuLevel::Warn => "warn",
            CpuLevel::Crit => "crit",
        }
    }
}

/// (total, idle) jiffies from the first line of /proc/stat.
fn proc_stat() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/stat").ok()?;
    let f: Vec<u64> = s
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    let idle = f.get(3)? + f.get(4).unwrap_or(&0); // idle + iowait
    Some((f.iter().take(8).sum(), idle))
}

/// The CPU package sensor: thermal zone x86_pkg_temp / TCPU / cpu-thermal, else
/// hwmon coretemp / k10temp / zenpower. Found once.
fn temp_path() -> Option<&'static str> {
    static PATH: OnceLock<Option<String>> = OnceLock::new();
    PATH.get_or_init(|| {
        let zones: Vec<_> = fs::read_dir("/sys/class/thermal").ok()?.flatten().collect();
        for want in [
            "x86_pkg_temp",
            "TCPU",
            "cpu-thermal",
            "cpu_thermal",
            "soc_thermal",
        ] {
            for z in &zones {
                if fs::read_to_string(z.path().join("type")).is_ok_and(|t| t.trim() == want) {
                    return Some(z.path().join("temp").to_string_lossy().into_owned());
                }
            }
        }
        for h in fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
            let name = fs::read_to_string(h.path().join("name")).unwrap_or_default();
            if ["coretemp", "k10temp", "zenpower"].contains(&name.trim()) {
                return Some(h.path().join("temp1_input").to_string_lossy().into_owned());
            }
        }
        None
    })
    .as_deref()
}

/// CPU temperature in °C, if the machine exposes it.
pub fn temp() -> Option<f64> {
    let v: f64 = fs::read_to_string(temp_path()?).ok()?.trim().parse().ok()?;
    Some(v / 1000.0)
}

fn ncpu() -> f64 {
    std::thread::available_parallelism().map_or(1, |n| n.get()) as f64
}

/// Total CPU use over `ms` milliseconds (for one-shot commands).
pub fn sample_pct(ms: u64) -> f64 {
    let a = proc_stat();
    std::thread::sleep(std::time::Duration::from_millis(ms));
    match (a, proc_stat()) {
        (Some((t0, i0)), Some((t1, i1))) if t1 > t0 => {
            100.0 * (1.0 - (i1 - i0) as f64 / (t1 - t0) as f64)
        }
        _ => 0.0,
    }
}

fn set_weight(scope: &str, weight: u32) {
    // systemd enables the cpu controller on the way down; --runtime resets at logout
    let _ = Command::new("systemctl")
        .args([
            "--user",
            "set-property",
            "--runtime",
            scope,
            &format!("CPUWeight={weight}"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub struct CpuWatch {
    prev: Option<(u64, u64)>,
    pub pct: f64,
    apps: HashMap<String, (u64, Instant)>,
    /// key -> % of one core since the last tick (can exceed 100)
    pub app_pct: HashMap<String, f64>,
    high_since: Option<i64>,
    pub alerted: CpuLevel,
    boosted: Vec<String>,
    /// key -> since when it has been busy while you were not using it
    busy_unused: HashMap<String, i64>,
    /// apps already told about this time (cleared when they calm down)
    told: Vec<String>,
}

impl CpuWatch {
    pub fn new() -> Self {
        CpuWatch {
            prev: None,
            pct: 0.0,
            apps: HashMap::new(),
            app_pct: HashMap::new(),
            high_since: None,
            alerted: CpuLevel::Ok,
            boosted: Vec::new(),
            busy_unused: HashMap::new(),
            told: Vec::new(),
        }
    }

    pub fn observe(&mut self, groups: &[Group]) {
        if let Some((t, i)) = proc_stat() {
            if let Some((t0, i0)) = self.prev {
                if t > t0 {
                    self.pct = 100.0 * (1.0 - (i.saturating_sub(i0)) as f64 / (t - t0) as f64);
                }
            }
            self.prev = Some((t, i));
        }
        let now = Instant::now();
        let mut seen = HashMap::new();
        for g in groups.iter().filter(|g| g.kind != Kind::Service) {
            let usec = sys::group_cpu_usec(g);
            if let Some((u0, t0)) = self.apps.get(&g.key) {
                let secs = now.duration_since(*t0).as_secs_f64();
                if secs > 0.2 {
                    self.app_pct.insert(
                        g.key.clone(),
                        usec.saturating_sub(*u0) as f64 / 1e6 / secs * 100.0,
                    );
                }
            }
            seen.insert(g.key.clone(), (usec, now));
        }
        self.apps = seen;
        self.app_pct.retain(|k, _| self.apps.contains_key(k));
    }

    /// The level after it has held for `cpu_alert_secs`; Some(new level) when it rises
    /// (time to alert) or drops back to Ok (time to say so). Spikes never alert.
    pub fn check(&mut self, c: &Config, now: i64) -> Option<CpuLevel> {
        if self.pct >= c.cpu_warn {
            let since = *self.high_since.get_or_insert(now);
            if now - since >= c.cpu_alert_secs {
                let lvl = if self.pct >= c.cpu_crit {
                    CpuLevel::Crit
                } else {
                    CpuLevel::Warn
                };
                if lvl > self.alerted {
                    self.alerted = lvl;
                    return Some(lvl);
                }
            }
        } else if self.pct < c.cpu_warn - 10.0 {
            self.high_since = None;
            if self.alerted != CpuLevel::Ok {
                self.alerted = CpuLevel::Ok;
                return Some(CpuLevel::Ok);
            }
        }
        None
    }

    /// An app's CPU as a share of the whole processor (all cores), like the total.
    pub fn share(&self, key: &str) -> f64 {
        self.app_pct.get(key).copied().unwrap_or(0.0) / ncpu()
    }

    /// Apps sorted by CPU use, busiest first.
    pub fn busiest<'a>(&self, groups: &'a [Group]) -> Vec<(&'a Group, f64)> {
        let mut v: Vec<_> = groups
            .iter()
            .filter_map(|g| self.app_pct.get(&g.key).map(|p| (g, *p)))
            .filter(|(_, p)| *p >= 1.0)
            .collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }

    /// Minutes an app has been busy (>= cpu_unattended_pct of a core) while you were
    /// not using it, once that reaches cpu_unattended_mins. Only apps Nexora may close:
    /// protected apps and terminals (where agents work on purpose) never count.
    pub fn unattended_mins(&self, key: &str, c: &Config, now: i64) -> Option<i64> {
        let mins = (now - self.busy_unused.get(key)?) / 60;
        (mins >= c.cpu_unattended_mins).then_some(mins)
    }

    /// Update who is busy-while-unused; returns apps that just crossed the limit.
    pub fn track_unattended<'a>(
        &mut self,
        groups: &'a [Group],
        c: &Config,
        now: i64,
    ) -> Vec<&'a Group> {
        let mut fresh = Vec::new();
        for g in groups {
            let busy = self
                .app_pct
                .get(&g.key)
                .is_some_and(|p| *p >= c.cpu_unattended_pct);
            if !(busy && g.killable() && !g.focused && !g.frozen) {
                self.busy_unused.remove(&g.key);
                self.told.retain(|k| k != &g.key);
                continue;
            }
            self.busy_unused.entry(g.key.clone()).or_insert(now);
            if self.unattended_mins(&g.key, c, now).is_some() && !self.told.contains(&g.key) {
                self.told.push(g.key.clone());
                fresh.push(g);
            }
        }
        self.busy_unused
            .retain(|k, _| groups.iter().any(|g| &g.key == k));
        fresh
    }

    /// Give the app you are using a higher CPU weight; put the last one back to 100.
    pub fn boost(&mut self, groups: &[Group], on: bool) {
        let want: Vec<String> = if on {
            groups
                .iter()
                .filter(|g| g.focused && g.kind != Kind::Service)
                .flat_map(|g| g.scopes.iter())
                .filter_map(|s| s.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect()
        } else {
            Vec::new()
        };
        if want == self.boosted {
            return;
        }
        for s in self.boosted.iter().filter(|s| !want.contains(s)) {
            set_weight(s, 100);
        }
        for s in want.iter().filter(|s| !self.boosted.contains(s)) {
            set_weight(s, BOOST_WEIGHT);
        }
        self.boosted = want;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_only_after_holding_and_once_per_level() {
        let c = Config::default();
        let mut w = CpuWatch::new();
        w.pct = 93.0;
        assert_eq!(w.check(&c, 0), None); // just started
        assert_eq!(w.check(&c, 10), None); // a spike, not yet
        assert_eq!(w.check(&c, c.cpu_alert_secs), Some(CpuLevel::Warn));
        assert_eq!(w.check(&c, c.cpu_alert_secs + 5), None); // already told
        w.pct = 97.0;
        assert_eq!(w.check(&c, c.cpu_alert_secs + 6), Some(CpuLevel::Crit));
        w.pct = 85.0; // between warn-10 and warn: hold
        assert_eq!(w.check(&c, c.cpu_alert_secs + 7), None);
        w.pct = 40.0;
        assert_eq!(w.check(&c, c.cpu_alert_secs + 8), Some(CpuLevel::Ok));
    }

    fn app(key: &str, focused: bool, protected: bool, kind: Kind) -> Group {
        Group {
            key: key.into(),
            name: key.into(),
            kind,
            scopes: vec![std::path::PathBuf::from(key)],
            ram: 0,
            swap: 0,
            browser: false,
            protected,
            frozen: false,
            focused,
        }
    }

    #[test]
    fn flags_busy_apps_you_are_not_using() {
        let c = Config::default();
        let mut w = CpuWatch::new();
        let g = vec![
            app("discord", false, false, Kind::App),
            app("editor", true, false, Kind::App),     // in use
            app("claude", false, true, Kind::App),     // protected
            app("terminal", false, false, Kind::Term), // agents run here on purpose
        ];
        for k in ["discord", "editor", "claude", "terminal"] {
            w.app_pct.insert(k.into(), 120.0);
        }
        assert!(w.track_unattended(&g, &c, 0).is_empty());
        let later = c.cpu_unattended_mins * 60;
        let hit: Vec<_> = w
            .track_unattended(&g, &c, later)
            .iter()
            .map(|g| g.key.clone())
            .collect();
        assert_eq!(hit, vec!["discord"]);
        assert!(w.track_unattended(&g, &c, later + 60).is_empty()); // told once
        w.app_pct.insert("discord".into(), 2.0); // calmed down
        w.track_unattended(&g, &c, later + 120);
        assert_eq!(w.unattended_mins("discord", &c, later + 120), None);
    }

    #[test]
    fn short_spike_never_alerts() {
        let c = Config::default();
        let mut w = CpuWatch::new();
        w.pct = 99.0;
        assert_eq!(w.check(&c, 0), None);
        w.pct = 20.0;
        assert_eq!(w.check(&c, 5), None);
        w.pct = 99.0;
        assert_eq!(w.check(&c, 6), None); // timer restarted
    }
}
