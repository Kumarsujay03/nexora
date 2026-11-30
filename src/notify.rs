// Desktop notifications through notify-send. Clicking the notification opens the
// HUD drop-down in the top bar; buttons run the action straight away.

use crate::act;
use crate::config::Config;
use crate::state;
use crate::sys::{self, Scanner};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static WAITING: AtomicUsize = AtomicUsize::new(0);

fn icon() -> String {
    let p = sys::home().join(".local/share/icons/hicolor/scalable/apps/nexora.svg");
    if p.exists() {
        p.to_string_lossy().into_owned()
    } else {
        "dialog-warning-symbolic".into()
    }
}

/// actions: (id, label). Ids: "freeze:<app>", "thaw:<app>", "close:<app>". A click on the body opens the HUD.
pub fn send(title: &str, body: &str, critical: bool, actions: &[(String, String)]) {
    let mut cmd = Command::new("notify-send");
    cmd.args([
        "-a",
        "Nexora",
        "-i",
        &icon(),
        "-u",
        if critical { "critical" } else { "normal" },
    ])
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    // Only a few notifications may wait for a click at once; the rest are plain.
    let interactive = WAITING.load(Ordering::SeqCst) < 3;
    if interactive {
        cmd.arg("--wait").arg("--action=default=Open HUD");
        for (id, label) in actions {
            cmd.arg(format!("--action={id}={label}"));
        }
        cmd.stdout(Stdio::piped());
    } else {
        cmd.stdout(Stdio::null());
    }
    cmd.arg("--").arg(title).arg(body);
    let Ok(child) = cmd.spawn() else {
        // No notify-send (libnotify-bin): plain notification straight over D-Bus.
        let _ = Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.Notifications",
                "--object-path",
                "/org/freedesktop/Notifications",
                "--method",
                "org.freedesktop.Notifications.Notify",
                "Nexora",
                "0",
                "dialog-warning",
                title,
                body,
                "[]",
                "{}",
                "-1",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return;
    };
    if interactive {
        WAITING.fetch_add(1, Ordering::SeqCst);
    }
    let _ = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || {
            let out = child.wait_with_output();
            if interactive {
                WAITING.fetch_sub(1, Ordering::SeqCst);
                if let Ok(o) = out {
                    handle(String::from_utf8_lossy(&o.stdout).trim());
                }
            }
        });
}

pub fn open_hud() -> bool {
    Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.gnome.Shell",
            "--object-path",
            "/io/github/kumarsujay03/Nexora",
            "--method",
            "io.github.kumarsujay03.Nexora.Open",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn handle(action: &str) {
    if action.is_empty() {
        return;
    }
    if action == "default" {
        if !open_hud() {
            send(
                "Nexora",
                "The top-bar HUD is not loaded. Run `nexora status` in a terminal.",
                false,
                &[],
            );
        }
        return;
    }
    let Some((verb, key)) = action.split_once(':') else {
        return;
    };
    let (cfg, _) = Config::load();
    let groups = Scanner::new().scan(&cfg);
    let Some(g) = groups.iter().find(|g| g.key == key) else {
        return;
    };
    let out = match verb {
        "freeze" if g.killable() => act::freeze(g, false),
        "thaw" => act::thaw(g),
        "close" if g.killable() => act::close_app(g, cfg.grace, false, false),
        _ => return,
    };
    state::push_event(&format!("you: {}", out.text));
}
