// ~/.config/nexora/nexora.conf: a tiny "key = value" file (TOML-like subset).
// The daemon re-reads it whenever it changes, so no restart is needed.

use crate::sys::{self, Group};
use std::fs;

pub struct Config {
    pub mode: String,
    pub dry_run_until: String,
    pub warn: f64,
    pub act: f64,
    pub rescue: f64,
    pub stall: f64,
    pub cooldown: i64,
    pub max_freeze: usize,
    pub auto_close_browsers: bool,
    pub grace: u64,
    pub min_app_mb: u64,
    pub notify: bool,
    pub auto_update: bool,
    pub squeeze: bool,
    pub squeeze_ram: f64,
    pub squeeze_idle: i64,
    pub squeeze_mb: u64,
    pub cpu_warn: f64,
    pub cpu_crit: f64,
    pub cpu_alert_secs: i64,
    pub cpu_boost: bool,
    pub cpu_unattended_pct: f64,
    pub cpu_unattended_mins: i64,
    pub hud_cpu: bool,
    pub protect: Vec<String>,
    pub browsers: Vec<String>,
}

/// Never touched, whatever the config says.
const ALWAYS_PROTECTED: &[&str] = &[
    "gnome-shell",
    "xwayland",
    "nexora",
    "gdm",
    "systemd",
    "pipewire",
    "wireplumber",
];

const CPU_BLOCK: &str = r#"
# CPU: Nexora only watches and tells you; it never closes or limits an app on its
# own. A yellow alert when the whole CPU stays at or above cpu_warn % for
# cpu_alert_secs seconds, a red one at cpu_crit %, naming the busiest apps.
cpu_warn = 90
cpu_crit = 95
cpu_alert_secs = 30
# An app that keeps using at least cpu_unattended_pct % of one core for
# cpu_unattended_mins minutes while you are not using it is highlighted in the HUD
# and you get one notification offering to close or freeze it. Protected apps and
# terminals (where AI agents run on purpose) are never flagged.
cpu_unattended_pct = 50
cpu_unattended_mins = 5
# Optional: give the app you are using 4x the CPU share of background apps while
# the CPU is busy (nothing is slowed when it is idle). Off unless you turn it on.
cpu_boost = false
hud_cpu = true       # show CPU use in the top-bar pill
"#;

const SQUEEZE_BLOCK: &str = r#"
# Idle-app squeeze: while RAM is above squeeze_ram %, push the unused memory of
# apps you haven't touched for squeeze_idle minutes into zram (they keep running;
# pages come back when the app needs them). Never the app you are using or a
# protected one. Harmless, so it also runs during the dry-run week.
squeeze = true
squeeze_ram = 60     # % RAM before squeezing starts
squeeze_idle = 10    # minutes an app must be unused (and nearly idle on CPU)
squeeze_mb = 256     # at most this much per app, once every 10 minutes
"#;

const TEMPLATE: &str = r#"# Nexora config. Saved changes apply within a few seconds (no restart).
# Percentages are "overall" memory: (RAM used + swap used) / (RAM + swap).

# armed   = act automatically: freeze apps you are not using, close one only as a last resort
# dry-run = only log and notify what it WOULD have done
# notify  = only warn, never act on its own
mode = "armed"

# Until this date, "armed" behaves like "dry-run" (a safe first week).
dry_run_until = "{UNTIL}"

warn = 85      # notify with buttons: freeze app / close app / open HUD
act = 92       # freeze the heaviest app you are NOT using (no data lost; click it to wake it)
rescue = 95    # close the heaviest app you are not using (frozen ones first)

# Memory stall % (PSI, last 10 s) that also counts as act / rescue
stall = 25

cooldown = 30      # seconds between automatic actions
max_freeze = 2     # apps frozen automatically per episode
grace = 8          # seconds an app gets to close cleanly before it is forced
min_app_mb = 300   # never auto-close apps smaller than this
notify = true

# Install new releases automatically (daily check; downloads are verified by
# checksum and the release signature). false = only `nexora update` updates.
auto_update = true

# Idle-app squeeze: while RAM is above squeeze_ram %, push the unused memory of
# apps you haven't touched for squeeze_idle minutes into zram (they keep running;
# pages come back when the app needs them). Never the app you are using or a
# protected one. Harmless, so it also runs during the dry-run week.
squeeze = true
squeeze_ram = 60     # % RAM before squeezing starts
squeeze_idle = 10    # minutes an app must be unused (and nearly idle on CPU)
squeeze_mb = 256     # at most this much per app, once every 10 minutes

# CPU: Nexora only watches and tells you; it never closes or limits an app on its
# own. A yellow alert when the whole CPU stays at or above cpu_warn % for
# cpu_alert_secs seconds, a red one at cpu_crit %, naming the busiest apps.
cpu_warn = 90
cpu_crit = 95
cpu_alert_secs = 30
# An app that keeps using at least cpu_unattended_pct % of one core for
# cpu_unattended_mins minutes while you are not using it is highlighted in the HUD
# and you get one notification offering to close or freeze it. Protected apps and
# terminals (where AI agents run on purpose) are never flagged.
cpu_unattended_pct = 50
cpu_unattended_mins = 5
# Optional: give the app you are using 4x the CPU share of background apps while
# the CPU is busy (nothing is slowed when it is idle). Off unless you turn it on.
cpu_boost = false
hud_cpu = true       # show CPU use in the top-bar pill

# Never closed automatically or from the HUD. Matched against app and scope names.
protect = ["claude", "code", "cursor", "gnome-terminal", "ptyxis", "kgx", "console",
           "gnome-text-editor", "nautilus", "obs", "zoom"]

# Browsers can hold unsent forms, so they are never CLOSED automatically unless this is true.
# (They can still be frozen, which loses nothing.) Single tabs are left to the browser's own
# Memory Saver / Sleeping tabs, which skip the tab you are on and tabs with typed form data.
auto_close_browsers = false
browsers = ["msedge", "brave", "chrome", "chromium", "vivaldi", "opera", "firefox"]
"#;

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: "armed".into(),
            dry_run_until: String::new(),
            warn: 85.0,
            act: 92.0,
            rescue: 95.0,
            stall: 25.0,
            cooldown: 30,
            max_freeze: 2,
            auto_close_browsers: false,
            grace: 8,
            min_app_mb: 300,
            notify: true,
            auto_update: true,
            squeeze: true,
            squeeze_ram: 60.0,
            squeeze_idle: 10,
            squeeze_mb: 256,
            cpu_warn: 90.0,
            cpu_crit: 95.0,
            cpu_alert_secs: 30,
            cpu_boost: false,
            cpu_unattended_pct: 50.0,
            cpu_unattended_mins: 5,
            hud_cpu: true,
            protect: [
                "claude",
                "code",
                "cursor",
                "gnome-terminal",
                "ptyxis",
                "kgx",
                "console",
                "gnome-text-editor",
                "nautilus",
                "obs",
                "zoom",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            browsers: [
                "msedge", "brave", "chrome", "chromium", "vivaldi", "opera", "firefox",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        }
    }
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches('"').to_string()
}

fn strip_comment(line: &str) -> &str {
    let mut q = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => q = !q,
            '#' if !q => return &line[..i],
            _ => {}
        }
    }
    line
}

impl Config {
    /// Create the config file with defaults if it is missing.
    pub fn ensure() {
        let p = sys::config_path();
        if p.exists() {
            return;
        }
        if let Some(d) = p.parent() {
            let _ = fs::create_dir_all(d);
        }
        let until = sys::date(sys::now() + 7 * 86400);
        let _ = fs::write(&p, TEMPLATE.replace("{UNTIL}", &until));
    }

    /// Configs from 1.0.x lack the squeeze settings: append them (with comments).
    pub fn upgrade() {
        let p = sys::config_path();
        if let Ok(text) = fs::read_to_string(&p) {
            let mut text = text.trim_end().to_string();
            let before = text.len();
            // configs from older versions lack these blocks: append them, with comments
            if !text.contains("squeeze") {
                text = format!("{text}\n{SQUEEZE_BLOCK}");
            }
            if !text.contains("cpu_warn") {
                text = format!("{}\n{CPU_BLOCK}", text.trim_end());
            }
            if text.len() != before {
                let _ = fs::write(&p, text);
            }
        }
    }

    pub fn load() -> (Config, Vec<String>) {
        let text = fs::read_to_string(sys::config_path()).unwrap_or_default();
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> (Config, Vec<String>) {
        let mut c = Config::default();
        let mut warns = Vec::new();
        let mut pending = String::new();
        for raw in text.lines() {
            let line = strip_comment(raw).trim();
            if line.is_empty() {
                continue;
            }
            if !pending.is_empty() {
                pending.push(' ');
                pending.push_str(line);
                if !line.contains(']') {
                    continue;
                }
            } else if line.contains('[') && !line.contains(']') {
                pending = line.to_string();
                continue;
            } else {
                pending = line.to_string();
            }
            let stmt = std::mem::take(&mut pending);
            let Some((k, v)) = stmt.split_once('=') else {
                warns.push(format!("ignored line: {stmt}"));
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let num = || v.parse::<f64>().ok();
            let list = || -> Vec<String> {
                v.trim_start_matches('[')
                    .trim_end_matches(']')
                    .split(',')
                    .map(unquote)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_lowercase())
                    .collect()
            };
            let mut bad = false;
            match k {
                "mode" => {
                    let m = unquote(v);
                    if ["armed", "dry-run", "notify"].contains(&m.as_str()) {
                        c.mode = m
                    } else {
                        bad = true
                    }
                }
                "dry_run_until" => c.dry_run_until = unquote(v),
                "warn" => match num() {
                    Some(x) => c.warn = x,
                    None => bad = true,
                },
                "act" => match num() {
                    Some(x) => c.act = x,
                    None => bad = true,
                },
                "rescue" => match num() {
                    Some(x) => c.rescue = x,
                    None => bad = true,
                },
                "stall" => match num() {
                    Some(x) => c.stall = x,
                    None => bad = true,
                },
                "cooldown" => match num() {
                    Some(x) => c.cooldown = x.max(5.0) as i64,
                    None => bad = true,
                },
                "max_freeze" => match num() {
                    Some(x) => c.max_freeze = (x as usize).min(10),
                    None => bad = true,
                },
                "auto_close_browsers" => c.auto_close_browsers = v == "true",
                "grace" => match num() {
                    Some(x) => c.grace = (x as u64).clamp(1, 60),
                    None => bad = true,
                },
                "min_app_mb" => match num() {
                    Some(x) => c.min_app_mb = x as u64,
                    None => bad = true,
                },
                "notify" => c.notify = v != "false",
                "auto_update" => c.auto_update = v != "false",
                "squeeze" => c.squeeze = v != "false",
                "squeeze_ram" => match num() {
                    Some(x) => c.squeeze_ram = x.clamp(20.0, 99.0),
                    None => bad = true,
                },
                "squeeze_idle" => match num() {
                    Some(x) => c.squeeze_idle = (x as i64).max(1),
                    None => bad = true,
                },
                "cpu_warn" => match num() {
                    Some(x) => c.cpu_warn = x.clamp(50.0, 100.0),
                    None => bad = true,
                },
                "cpu_crit" => match num() {
                    Some(x) => c.cpu_crit = x.clamp(50.0, 100.0),
                    None => bad = true,
                },
                "cpu_alert_secs" => match num() {
                    Some(x) => c.cpu_alert_secs = (x as i64).clamp(5, 600),
                    None => bad = true,
                },
                "cpu_boost" => c.cpu_boost = v == "true",
                "cpu_unattended_pct" => match num() {
                    Some(x) => c.cpu_unattended_pct = x.clamp(5.0, 1600.0),
                    None => bad = true,
                },
                "cpu_unattended_mins" => match num() {
                    Some(x) => c.cpu_unattended_mins = (x as i64).clamp(1, 240),
                    None => bad = true,
                },
                "hud_cpu" => c.hud_cpu = v != "false",
                "squeeze_mb" => match num() {
                    Some(x) => c.squeeze_mb = (x as u64).clamp(16, 4096),
                    None => bad = true,
                },
                "protect" => c.protect = list(),
                "browsers" => c.browsers = list(),
                _ => warns.push(format!("unknown setting: {k}")),
            }
            if bad {
                warns.push(format!("bad value for {k}: {v}"));
            }
        }
        let ok = |x: f64| (50.0..=99.9).contains(&x);
        if !(ok(c.warn) && ok(c.act) && ok(c.rescue) && c.warn <= c.act && c.act <= c.rescue) {
            warns.push(
                "thresholds must be 50-99.9 and warn <= act <= rescue; using 85/92/95".into(),
            );
            c.warn = 85.0;
            c.act = 92.0;
            c.rescue = 95.0;
        }
        (c, warns)
    }

    /// "armed" only after dry_run_until has passed.
    pub fn effective_mode(&self) -> &str {
        if self.mode == "armed"
            && !self.dry_run_until.is_empty()
            && sys::date(sys::now()) < self.dry_run_until
        {
            "dry-run"
        } else {
            &self.mode
        }
    }

    pub fn is_browser(&self, key: &str) -> bool {
        self.browsers
            .iter()
            .any(|b| key == b || key.starts_with(b.as_str()))
    }

    pub fn is_protected(&self, g: &Group) -> bool {
        let mut hay = format!("{} {}", g.key, g.name.to_lowercase());
        for s in &g.scopes {
            if let Some(n) = s.file_name() {
                hay.push(' ');
                hay.push_str(&n.to_string_lossy().replace("\\x2d", "-").to_lowercase());
            }
        }
        ALWAYS_PROTECTED.iter().any(|p| hay.contains(p))
            || self
                .protect
                .iter()
                .any(|p| !p.is_empty() && hay.contains(p.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn template_parses_clean() {
        let (c, w) = Config::parse(&TEMPLATE.replace("{UNTIL}", "2026-12-07"));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.protect.len(), 11);
        assert_eq!(c.browsers[0], "msedge");
        assert_eq!(c.dry_run_until, "2026-12-07");
        assert_eq!(c.act, 92.0);
    }
    #[test]
    fn bad_thresholds_fall_back() {
        let (c, w) = Config::parse("warn = 95\nact = 90\n");
        assert_eq!(c.warn, 85.0);
        assert!(!w.is_empty());
    }
    #[test]
    fn dry_run_window() {
        let (c, _) = Config::parse("dry_run_until = \"2999-01-01\"");
        assert_eq!(c.effective_mode(), "dry-run");
        let (c, _) = Config::parse("dry_run_until = \"2000-01-01\"");
        assert_eq!(c.effective_mode(), "armed");
    }
}
