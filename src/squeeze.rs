// Idle-app squeeze: while RAM is filling up, push the cold memory of apps you
// haven't used for a while into zram, before anything has to be frozen or closed.
// The apps keep running; their pages come back by themselves when needed.

use crate::config::Config;
use crate::sys::{self, Group};
use std::collections::HashMap;

pub struct Squeezer {
    started: i64,
    last_focus: HashMap<String, i64>,
    /// key -> (cpu usec at sample, sample time, cores used since the previous sample)
    cpu: HashMap<String, (u64, i64, f64)>,
    last: HashMap<String, i64>,
    pub last_any: i64,
    pub total: u64,
}

impl Squeezer {
    pub fn new(now: i64) -> Self {
        Squeezer {
            started: now,
            last_focus: HashMap::new(),
            cpu: HashMap::new(),
            last: HashMap::new(),
            last_any: 0,
            total: 0,
        }
    }

    /// Called every tick: remember which app is in use and how busy each one is.
    pub fn observe(&mut self, groups: &[Group], now: i64) {
        for g in groups.iter().filter(|g| g.kind == sys::Kind::App) {
            if g.focused {
                self.last_focus.insert(g.key.clone(), now);
            }
            let usec = sys::group_cpu_usec(g);
            match self.cpu.get_mut(&g.key) {
                None => {
                    self.cpu.insert(g.key.clone(), (usec, now, f64::MAX));
                }
                Some((u, t, rate)) if now - *t >= 60 => {
                    *rate = usec.saturating_sub(*u) as f64 / ((now - *t) as f64 * 1e6);
                    *u = usec;
                    *t = now;
                }
                _ => {}
            }
        }
        let keys: Vec<&String> = groups.iter().map(|g| &g.key).collect();
        self.cpu.retain(|k, _| keys.contains(&k));
    }

    pub fn idle_secs(&self, key: &str, now: i64) -> i64 {
        now - self.last_focus.get(key).copied().unwrap_or(self.started)
    }

    fn cores(&self, key: &str) -> f64 {
        self.cpu.get(key).map(|c| c.2).unwrap_or(f64::MAX)
    }

    /// The biggest app that is unused, nearly idle on CPU (< 3 % of a core),
    /// not protected, not in use, and not squeezed in the last 10 minutes.
    pub fn pick<'a>(&self, groups: &'a [Group], c: &Config, now: i64) -> Option<&'a Group> {
        groups
            .iter()
            .filter(|g| g.killable() && !g.focused && g.ram >= 200 * sys::MIB)
            .filter(|g| self.idle_secs(&g.key, now) >= c.squeeze_idle * 60)
            .filter(|g| self.cores(&g.key) < 0.03)
            .filter(|g| self.last.get(&g.key).is_none_or(|t| now - t >= 600))
            .max_by_key(|g| g.ram)
    }

    pub fn mark(&mut self, key: &str, now: i64) {
        self.last.insert(key.to_string(), now);
        self.last_any = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn app(key: &str, mb: u64, focused: bool, protected: bool) -> Group {
        Group {
            key: key.into(),
            name: key.into(),
            kind: sys::Kind::App,
            scopes: vec![PathBuf::from(key)],
            ram: mb * sys::MIB,
            swap: 0,
            browser: false,
            protected,
            frozen: false,
            focused,
        }
    }

    fn idle(sq: &mut Squeezer, key: &str) {
        sq.cpu.insert(key.into(), (0, 0, 0.001));
    }

    #[test]
    fn picks_biggest_idle_unfocused() {
        let c = Config::default();
        let mut sq = Squeezer::new(0);
        let g = vec![
            app("edge", 3000, true, false),
            app("discord", 900, false, false),
            app("brave", 600, false, false),
        ];
        for k in ["edge", "discord", "brave"] {
            idle(&mut sq, k);
        }
        // nothing before the idle time has passed
        assert!(sq.pick(&g, &c, 60).is_none());
        let now = 11 * 60;
        assert_eq!(sq.pick(&g, &c, now).unwrap().key, "discord");
        sq.mark("discord", now);
        assert_eq!(sq.pick(&g, &c, now).unwrap().key, "brave");
    }

    #[test]
    fn skips_busy_protected_and_recently_used() {
        let c = Config::default();
        let mut sq = Squeezer::new(0);
        let g = vec![
            app("claude", 2000, false, true),
            app("music", 800, false, false),
            app("chat", 700, false, false),
        ];
        idle(&mut sq, "claude");
        sq.cpu.insert("music".into(), (0, 0, 0.20)); // playing: busy
        idle(&mut sq, "chat");
        sq.last_focus.insert("chat".into(), 600); // used 1 min ago
        assert!(sq.pick(&g, &c, 660).is_none());
        assert_eq!(sq.pick(&g, &c, 600 + 11 * 60).unwrap().key, "chat");
    }
}
