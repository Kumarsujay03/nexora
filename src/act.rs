// Actions. Nexora never kills single tab processes: from outside the browser it
// cannot know which tab you are using or which one holds a half-filled form.
// Instead it freezes whole apps you are not using (nothing is lost; they wake when
// you click them) and, only as a last resort, closes an app cleanly.

use crate::sys::{self, Group, SIGKILL, SIGTERM};
use std::fs;
use std::thread::sleep;
use std::time::Duration;

pub struct Outcome {
    pub bytes: u64,
    pub text: String,
}

fn prefix(dry: bool) -> &'static str {
    if dry {
        "[dry-run] would have "
    } else {
        ""
    }
}

/// Pause every process of the app (cgroup v2 freezer). Its memory stays intact, so
/// the kernel can move it out to zram while you work in other apps.
pub fn freeze(g: &Group, dry: bool) -> Outcome {
    if !dry {
        for s in &g.scopes {
            let _ = fs::write(s.join("cgroup.freeze"), "1");
        }
    }
    Outcome {
        bytes: g.cost(),
        text: format!(
            "{}froze {} (~{})",
            prefix(dry),
            g.name,
            sys::human(g.cost())
        ),
    }
}

pub fn thaw(g: &Group) -> Outcome {
    for s in &g.scopes {
        let _ = fs::write(s.join("cgroup.freeze"), "0");
    }
    Outcome {
        bytes: g.cost(),
        text: format!("woke {}", g.name),
    }
}

/// Idle-app squeeze: ask the kernel to push up to `bytes` of this app's least-used
/// memory out to swap (zram), through cgroup v2 `memory.reclaim`. The app keeps
/// running; pages come back on their own when it touches them again.
pub fn squeeze(g: &Group, bytes: u64, dry: bool) -> Outcome {
    if dry {
        return Outcome {
            bytes,
            text: format!(
                "[dry-run] would have squeezed {} (~{})",
                g.name,
                sys::human(bytes)
            ),
        };
    }
    let before = sys::group_ram(g);
    let per = (bytes / g.scopes.len().max(1) as u64).max(sys::MIB);
    for s in &g.scopes {
        let f = s.join("memory.reclaim");
        // anon pages only (Linux 6.10+); older kernels refuse the option, so retry plain
        if fs::write(&f, format!("{per} swappiness=200")).is_err() {
            let _ = fs::write(&f, per.to_string());
        }
    }
    let freed = before.saturating_sub(sys::group_ram(g));
    Outcome {
        bytes: freed,
        text: format!("squeezed {}: {} moved into zram", g.name, sys::human(freed)),
    }
}

/// Ask the app to quit (SIGTERM to its top-level processes, so browsers save their
/// session), then force it after `grace` seconds through cgroup.kill.
/// `urgent` (automatic rescue): a frozen app is stopped without waking it.
pub fn close_app(g: &Group, grace: u64, dry: bool, urgent: bool) -> Outcome {
    let bytes = g.cost();
    let text = format!("{}closed {} (~{})", prefix(dry), g.name, sys::human(bytes));
    if dry {
        return Outcome { bytes, text };
    }
    if g.frozen && !urgent {
        thaw(g); // you asked: wake it so it can save and quit cleanly
    } else if g.frozen {
        // Waking it to shut down cleanly would pull its memory back in and make the
        // stall worse, so a frozen app is stopped directly.
        for s in &g.scopes {
            let _ = fs::write(s.join("cgroup.kill"), "1");
        }
        return Outcome {
            bytes,
            text: format!("{text} (it was frozen)"),
        };
    }
    let pids = sys::group_pids(g);
    for &pid in &pids {
        if let Some((ppid, _, _)) = sys::stat(pid) {
            if !pids.contains(&ppid) {
                sys::signal(pid, SIGTERM);
            }
        }
    }
    for _ in 0..grace * 4 {
        if sys::group_pids(g).is_empty() {
            return Outcome { bytes, text };
        }
        sleep(Duration::from_millis(250));
    }
    for s in &g.scopes {
        if fs::write(s.join("cgroup.kill"), "1").is_err() {
            for p in sys::cg_pids(s) {
                sys::signal(p, SIGKILL);
            }
        }
    }
    Outcome {
        bytes,
        text: format!("{text}, forced after {grace} s"),
    }
}
