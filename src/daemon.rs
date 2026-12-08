// The background loop. Reads a few small /proc files every 3 s (every 1 s once
// memory is high), decides a level, and acts with hysteresis and a cooldown.
//
//   warn   -> one notification with buttons (freeze / close / open HUD)
//   act    -> freeze the heaviest app you are NOT using (nothing is lost)
//   rescue -> close the heaviest app you are not using (frozen ones first,
//             browsers only if auto_close_browsers = true)
//
// The app that owns the focused window is never touched. Focus comes from the
// top-bar HUD; without it Nexora only warns.

use crate::act;
use crate::config::Config;
use crate::cpu::{CpuLevel, CpuWatch};
use crate::notify;
use crate::squeeze::Squeezer;
use crate::state::{self, Snapshot};
use crate::sys::{self, Group, Mem, Psi, Scanner};
use std::collections::HashMap;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub enum Level {
    Ok,
    Warn,
    Act,
    Rescue,
}

impl Level {
    pub fn as_str(&self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Warn => "warn",
            Level::Act => "act",
            Level::Rescue => "rescue",
        }
    }
}

pub fn level(m: &Mem, p: &Psi, c: &Config) -> Level {
    let all = m.combined_pct();
    let ram = m.ram_pct();
    if all >= c.rescue || (p.full >= c.stall && ram >= 90.0) {
        Level::Rescue
    } else if all >= c.act || (p.some >= c.stall && ram >= 85.0) {
        Level::Act
    } else if all >= c.warn {
        Level::Warn
    } else {
        Level::Ok
    }
}

fn summary(groups: &[Group]) -> String {
    groups
        .iter()
        .filter(|g| g.kind != sys::Kind::Service)
        .take(3)
        .map(|g| format!("{} {}", g.name, sys::human(g.cost())))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Notification buttons: the user picks, so browsers are allowed here.
pub fn buttons(groups: &[Group]) -> Vec<(String, String)> {
    let mut b = Vec::new();
    let others: Vec<&Group> = groups
        .iter()
        .filter(|g| g.killable() && !g.focused)
        .collect();
    if let Some(g) = others.iter().find(|g| !g.frozen) {
        b.push((format!("freeze:{}", g.key), format!("Freeze {}", g.name)));
    }
    if let Some(g) = others.first() {
        b.push((format!("close:{}", g.key), format!("Close {}", g.name)));
    }
    b
}

/// What to freeze at "act": the heaviest unfocused app, not woken in the last 2 min.
fn freeze_pick<'a>(
    groups: &'a [Group],
    c: &Config,
    woken: &HashMap<String, i64>,
    now: i64,
) -> Option<&'a Group> {
    let min = c.min_app_mb * sys::MIB;
    groups
        .iter()
        .filter(|g| g.killable() && !g.focused && !g.frozen && g.cost() >= min)
        .filter(|g| woken.get(&g.key).is_none_or(|t| now - t > 120))
        .max_by_key(|g| g.cost())
}

/// What to close at "rescue": frozen first, then non-browsers, then biggest.
fn close_pick<'a>(groups: &'a [Group], c: &Config) -> Option<&'a Group> {
    let min = c.min_app_mb * sys::MIB;
    groups
        .iter()
        .filter(|g| {
            g.killable() && !g.focused && g.cost() >= min && (!g.browser || c.auto_close_browsers)
        })
        .max_by_key(|g| (g.frozen, !g.browser, g.cost()))
}

fn mtime() -> Option<SystemTime> {
    std::fs::metadata(sys::config_path()).ok()?.modified().ok()
}

#[derive(Default)]
struct Episode {
    warned: bool,
    told_dry: bool,
    told_stuck: bool,
    told_blind: bool,
    hinted: bool,
    frozen: Vec<String>, // keys frozen by us (or "would have", in dry-run)
}

pub fn run() -> i32 {
    let locked = sys::lock_memory();
    Config::ensure();
    Config::upgrade();
    let (mut cfg, warns) = Config::load();
    let mut cfg_time = mtime();
    for w in &warns {
        state::push_event(&format!("config: {w}"));
    }
    eprintln!(
        "nexora {} started (memory locked: {locked}, mode: {})",
        env!("CARGO_PKG_VERSION"),
        cfg.effective_mode()
    );
    let mut scan = Scanner::new();
    let mut ep = Episode::default();
    let mut woken: HashMap<String, i64> = HashMap::new();
    let mut last_action: i64 = 0;
    let mut sq = Squeezer::new(sys::now());
    let mut cpu = CpuWatch::new();

    loop {
        let t = mtime();
        if t != cfg_time {
            cfg_time = t;
            let (c, w) = Config::load();
            cfg = c;
            state::push_event(&format!("config reloaded (mode {})", cfg.effective_mode()));
            for x in w {
                state::push_event(&format!("config: {x}"));
            }
        }

        let m = Mem::read();
        let p = sys::psi();
        let mut groups = scan.scan(&cfg);
        let now = sys::now();

        // You switched to a frozen app: wake it at once (also while paused).
        if let Some(g) = groups.iter_mut().find(|g| g.focused && g.frozen) {
            act::thaw(g);
            g.frozen = false;
            woken.insert(g.key.clone(), now);
            ep.frozen.retain(|k| k != &g.key);
            state::push_event(&format!("woke {} (you switched to it)", g.name));
        }

        let lvl = level(&m, &p, &cfg);
        let paused_until = state::paused_until();
        let paused = paused_until > now;
        let mode = if paused {
            "paused"
        } else {
            cfg.effective_mode()
        };
        let dry = mode == "dry-run";
        let all = m.combined_pct();
        let mut sees_focus = sys::focus_age().is_some_and(|a| a < 15);
        // No HUD (other desktops): on X11 ask the window manager, only when about to act.
        if !sees_focus && lvl >= Level::Act {
            if let Some(scope) = sys::x11_focus_scope() {
                sees_focus = true;
                for g in groups.iter_mut() {
                    g.focused = g
                        .scopes
                        .iter()
                        .any(|s| s.file_name().is_some_and(|n| n.to_string_lossy() == scope));
                }
            }
        }

        if !paused && lvl >= Level::Warn {
            let head = format!(
                "Memory {:.0}% (RAM {:.0}%, swap {:.0}%)",
                all,
                m.ram_pct(),
                m.swap_pct()
            );
            if lvl == Level::Warn {
                if !ep.warned {
                    ep.warned = true;
                    state::push_event(&format!("warning: {head}"));
                    if cfg.notify {
                        notify::send(&head, &summary(&groups), false, &buttons(&groups));
                    }
                }
            } else if now - last_action >= cfg.cooldown {
                ep.warned = true;
                last_action = now;
                let mut done = None;
                if mode == "notify" || !sees_focus {
                    // notify-only mode, or no HUD: we cannot tell which app you are using
                    if !ep.hinted {
                        ep.hinted = true;
                        let why = if mode == "notify" {
                            ""
                        } else {
                            "\nNexora can't see which app you are using (HUD off), so it did nothing."
                        };
                        state::push_event(&format!("{}: {head}", lvl.as_str()));
                        if cfg.notify {
                            notify::send(
                                &head,
                                &format!("{}{why}", summary(&groups)),
                                lvl == Level::Rescue,
                                &buttons(&groups),
                            );
                        }
                        ep.told_blind = !sees_focus;
                    }
                } else {
                    if ep.frozen.len() < cfg.max_freeze {
                        if let Some(g) = freeze_pick(&groups, &cfg, &woken, now) {
                            let o = act::freeze(g, dry);
                            ep.frozen.push(g.key.clone());
                            done = Some((o, false));
                        }
                    }
                    if done.is_none() && lvl == Level::Rescue {
                        if let Some(g) = close_pick(&groups, &cfg) {
                            ep.frozen.retain(|k| k != &g.key);
                            done = Some((act::close_app(g, cfg.grace, dry, true), true));
                        } else if !ep.told_stuck {
                            ep.told_stuck = true;
                            state::push_event("critical: nothing safe to close automatically");
                            if cfg.notify {
                                notify::send(&head, &format!("Nothing safe to close automatically (browsers and the app you are using are skipped).\n{}", summary(&groups)), true, &buttons(&groups));
                            }
                        }
                    }
                    if let Some((o, closed)) = &done {
                        state::push_event(&o.text);
                        if cfg.notify && (!dry || !ep.told_dry) {
                            ep.told_dry |= dry;
                            let (title, tail) = if dry {
                                ("Nexora dry-run".to_string(), "")
                            } else if *closed {
                                (format!("Nexora freed ~{}", sys::human(o.bytes)), "")
                            } else {
                                (
                                    "Nexora froze an app".to_string(),
                                    "\nNothing is lost. Click its window to wake it.",
                                )
                            };
                            notify::send(
                                &title,
                                &format!("{}{tail}\n{head}", o.text),
                                *closed && !dry,
                                &[],
                            );
                        }
                    }
                }
            }
        }

        // CPU: alert when it stays high, and favour the app you are using.
        cpu.observe(&groups);
        cpu.boost(&groups, cfg.cpu_boost && sees_focus);
        if let Some(clvl) = cpu.check(&cfg, now) {
            let busy = cpu.busiest(&groups);
            let names = busy
                .iter()
                .take(3)
                .map(|(g, _)| format!("{} {:.0}%", g.name, cpu.share(&g.key)))
                .collect::<Vec<_>>()
                .join(" · ");
            let temp = crate::cpu::temp()
                .map(|t| format!(", {t:.0} °C"))
                .unwrap_or_default();
            if clvl == CpuLevel::Ok {
                state::push_event(&format!("CPU back to normal ({:.0}%{temp})", cpu.pct));
            } else {
                let head = format!(
                    "CPU {:.0}%{temp}: {}",
                    cpu.pct,
                    if clvl == CpuLevel::Crit {
                        "very high"
                    } else {
                        "high"
                    }
                );
                state::push_event(&format!("cpu {}: {head} ({names})", clvl.as_str()));
                if cfg.notify && !paused {
                    // offer to freeze the busiest app you are not using
                    let btn: Vec<(String, String)> = busy
                        .iter()
                        .find(|(g, _)| g.killable() && !g.focused && !g.frozen)
                        .map(|(g, _)| {
                            vec![(format!("freeze:{}", g.key), format!("Freeze {}", g.name))]
                        })
                        .unwrap_or_default();
                    notify::send(
                        &head,
                        &format!("Busiest: {names}"),
                        clvl == CpuLevel::Crit,
                        &btn,
                    );
                }
            }
        }

        for g in cpu.track_unattended(&groups, &cfg, now) {
            let pct = cpu.share(&g.key); // of the whole processor, like the CPU gauge
            let msg = format!(
                "{} has used {pct:.0}% CPU for {} min while you weren't using it",
                g.name, cfg.cpu_unattended_mins
            );
            state::push_event(&format!("busy, unattended: {msg}"));
            if cfg.notify && !paused {
                notify::send(
                    &format!("{} is busy in the background", g.name),
                    &format!("{msg}. Close it if you don't need it."),
                    false,
                    &[
                        (format!("close:{}", g.key), format!("Close {}", g.name)),
                        (format!("freeze:{}", g.key), "Freeze".to_string()),
                    ],
                );
            }
        }

        // Idle-app squeeze: move cold memory of unused apps into zram early, one app
        // at a time. Harmless (nothing stops), so it also runs in the dry-run week;
        // never in notify-only mode, while paused, or without knowing the app in use.
        if cfg.squeeze {
            sq.observe(&groups, now);
            if !paused
                && mode != "notify"
                && sees_focus
                && lvl <= Level::Warn
                && m.ram_pct() >= cfg.squeeze_ram
                && m.swap_free > sys::GIB as u64
                && now - sq.last_any >= 30
            {
                if let Some(g) = sq.pick(&groups, &cfg, now) {
                    let amount = (cfg.squeeze_mb * sys::MIB).min(g.ram / 3);
                    let o = act::squeeze(g, amount, false);
                    sq.mark(&g.key, now);
                    sq.total += o.bytes;
                    if o.bytes >= 16 * sys::MIB {
                        state::push_event(&o.text);
                    }
                }
            }
        }

        // Calm again: wake what we froze, reset the episode.
        if all < cfg.warn - 10.0 && lvl == Level::Ok && !ep.frozen.is_empty() {
            let mut names = Vec::new();
            for g in groups
                .iter()
                .filter(|g| g.frozen && ep.frozen.contains(&g.key))
            {
                act::thaw(g);
                names.push(g.name.clone());
            }
            if !names.is_empty() {
                state::push_event(&format!(
                    "memory back to {all:.0}%: woke {}",
                    names.join(", ")
                ));
            }
            ep.frozen.clear();
            groups = scan.scan(&cfg);
        }
        if all < cfg.warn - 5.0 && lvl == Level::Ok && ep.warned {
            state::push_event(&format!("back to normal ({all:.0}%)"));
            let keep = std::mem::take(&mut ep.frozen);
            ep = Episode {
                frozen: keep,
                ..Episode::default()
            };
        }
        woken.retain(|_, t| now - *t < 600);

        state::write(&Snapshot {
            mem: &m,
            swaps: &sys::swaps(),
            zram: sys::zram(),
            psi: &p,
            level: lvl.as_str(),
            mode,
            paused_until: if paused { paused_until } else { 0 },
            sees_focus,
            squeezed: sq.total,
            cpu: &cpu,
            cfg: &cfg,
            groups: &groups,
        });

        let fast = lvl >= Level::Warn || !ep.frozen.is_empty();
        sleep(Duration::from_secs(if fast { 1 } else { 3 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn mem(used_gb: u64, swap_used_gb: u64) -> Mem {
        let g = 1u64 << 30;
        Mem {
            total: 16 * g,
            avail: (16 - used_gb) * g,
            swap_total: 4 * g,
            swap_free: (4 - swap_used_gb) * g,
        }
    }
    fn app(key: &str, gb: u64, browser: bool, focused: bool, frozen: bool) -> Group {
        Group {
            key: key.into(),
            name: key.into(),
            kind: sys::Kind::App,
            scopes: vec![PathBuf::from(key)],
            ram: gb << 30,
            swap: 0,
            browser,
            protected: false,
            frozen,
            focused,
        }
    }
    #[test]
    fn levels() {
        let c = Config::default();
        let calm = Psi::default();
        assert_eq!(level(&mem(8, 0), &calm, &c), Level::Ok);
        assert_eq!(level(&mem(16, 1), &calm, &c), Level::Warn);
        assert_eq!(level(&mem(16, 3), &calm, &c), Level::Rescue);
        let busy = Psi {
            some: 30.0,
            full: 0.0,
        };
        assert_eq!(level(&mem(15, 0), &busy, &c), Level::Act);
    }
    #[test]
    fn stall_escalates() {
        let c = Config::default();
        let p = Psi {
            some: 40.0,
            full: 30.0,
        };
        assert_eq!(level(&mem(15, 0), &p, &c), Level::Rescue);
    }
    #[test]
    fn never_touches_focused_app() {
        let c = Config::default();
        let g = vec![
            app("edge", 6, true, true, false),
            app("discord", 1, false, false, false),
        ];
        assert_eq!(
            freeze_pick(&g, &c, &HashMap::new(), 0).unwrap().key,
            "discord"
        );
        assert_eq!(close_pick(&g, &c).unwrap().key, "discord");
    }
    #[test]
    fn browsers_not_closed_by_default() {
        let mut c = Config::default();
        let g = vec![
            app("edge", 6, true, false, true),
            app("brave", 3, true, false, false),
        ];
        assert!(close_pick(&g, &c).is_none());
        assert_eq!(
            freeze_pick(&g, &c, &HashMap::new(), 0).unwrap().key,
            "brave"
        ); // freezing is safe
        c.auto_close_browsers = true;
        assert_eq!(close_pick(&g, &c).unwrap().key, "edge"); // frozen first
    }
    #[test]
    fn recently_woken_not_refrozen() {
        let c = Config::default();
        let g = vec![app("discord", 2, false, false, false)];
        let mut w = HashMap::new();
        w.insert("discord".to_string(), 100);
        assert!(freeze_pick(&g, &c, &w, 150).is_none());
        assert!(freeze_pick(&g, &c, &w, 300).is_some());
    }
}
