// `nexora` commands. Output is HUD-styled (cyan hairlines) on a terminal, plain otherwise.

use crate::act;
use crate::config::Config;
use crate::daemon::{self, Level};
use crate::state;
use crate::sys::{self, Group, Mem, Scanner};
use std::io::{IsTerminal, Write};

const HELP: &str = "nexora: keeps a Linux desktop responsive when memory runs low

usage: nexora <command>

  status              memory gauges, mode and recent actions
  top                 apps by memory (RAM + swap)
  freeze APP          pause an app (nothing is lost; click its window to wake it)
  squeeze APP [MB]    move an app's unused memory into zram now (it keeps running)
  thaw [APP|--all]    wake frozen apps
  close APP [--yes]   close an app cleanly (asks first unless --yes)
  pause [30m|2h|off]  no automatic actions for a while (default 30m)
  resume              end a pause
  config [--edit]     show the config path, or open it in $EDITOR
  log                 recent activity from the journal
  doctor              check what works on this system
  update [--check]    install the latest release (verified by checksum + signature)
  hud                 open the top-bar HUD
  daemon              the background service (systemd runs this)
  version
";

struct Paint(bool);

impl Paint {
    fn c(&self, code: &str, s: &str) -> String {
        if self.0 {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
    fn cyan(&self, s: &str) -> String {
        self.c("38;5;87", s)
    }
    fn dim(&self, s: &str) -> String {
        self.c("38;5;30", s)
    }
    fn amber(&self, s: &str) -> String {
        self.c("38;5;215", s)
    }
    fn red(&self, s: &str) -> String {
        self.c("38;5;203", s)
    }
    fn bold(&self, s: &str) -> String {
        self.c("1;38;5;195", s)
    }
    fn level(&self, pct: f64, warn: f64, act: f64, s: &str) -> String {
        if pct >= act {
            self.red(s)
        } else if pct >= warn {
            self.amber(s)
        } else {
            self.cyan(s)
        }
    }
}

fn bar(p: &Paint, pct: f64, cells: usize, warn: f64, act: f64) -> String {
    let on = ((pct / 100.0) * cells as f64)
        .round()
        .clamp(0.0, cells as f64) as usize;
    let a: String = "▰".repeat(on);
    let b: String = "▱".repeat(cells - on);
    format!("{}{}", p.level(pct, warn, act, &a), p.dim(&b))
}

fn mode_line(cfg: &Config) -> (String, bool) {
    let now = sys::now();
    let pu = state::paused_until();
    if pu > now {
        return (format!("PAUSED until {}", sys::hhmm(pu)), true);
    }
    match cfg.effective_mode() {
        "dry-run" if cfg.mode == "armed" => (format!("DRY-RUN until {}", cfg.dry_run_until), true),
        m => (m.to_uppercase(), m != "armed"),
    }
}

fn status(p: &Paint) -> i32 {
    let (cfg, warns) = Config::load();
    let m = Mem::read();
    let ps = sys::psi();
    let sw = sys::swaps();
    let lvl = daemon::level(&m, &ps, &cfg);
    let (mode, odd) = mode_line(&cfg);
    let (w, a) = (cfg.warn, cfg.act);
    let rule = p.dim(&"─".repeat(58));
    let chip = if odd {
        p.amber(&format!("[ {mode} ]"))
    } else {
        p.cyan(&format!("[ {mode} ]"))
    };
    println!(
        " {} {} {}  {}",
        p.cyan("◢"),
        p.bold("NEXORA"),
        p.dim("// MEMORY TELEMETRY"),
        chip
    );
    println!(" {rule}");
    println!(
        "   {}  {}  {:>5.1}%   {} / {} GiB",
        p.dim("RAM  "),
        bar(p, m.ram_pct(), 24, w, a),
        m.ram_pct(),
        sys::gib(m.used()),
        sys::gib(m.total)
    );
    println!(
        "   {}  {}  {:>5.1}%   {} / {} GiB",
        p.dim("SWAP "),
        bar(p, m.swap_pct(), 24, w, a),
        m.swap_pct(),
        sys::gib(m.swap_used()),
        sys::gib(m.swap_total)
    );
    if let Some(z) = sys::zram() {
        let ratio = if z.orig > 64 * sys::MIB && z.used > 0 {
            format!("×{:.1}", z.orig as f64 / z.used as f64)
        } else {
            "×—".into()
        };
        println!(
            "   {}  zram {} / {} GiB  holds {} GiB in {} GiB RAM {}   disk {} / {} GiB",
            p.dim("     "),
            sys::gib(sw.zram_used),
            sys::gib(sw.zram_total),
            sys::gib(z.orig),
            sys::gib(z.used),
            p.cyan(&ratio),
            sys::gib(sw.disk_used),
            sys::gib(sw.disk_total)
        );
    } else {
        println!(
            "   {}  {}",
            p.dim("     "),
            p.dim("no zram (run system/phase0.sh)")
        );
    }
    let all = m.combined_pct();
    println!(
        "   {}  {}  {:>5.1}%   {}",
        p.dim("LOAD "),
        bar(p, all, 24, w, a),
        all,
        p.dim(&format!(
            "warn {} · act {} · rescue {}",
            cfg.warn, cfg.act, cfg.rescue
        ))
    );
    // "Lag" = memory pressure (PSI): share of the last 10 s that apps spent
    // waiting for memory instead of running. 0 % is smooth; 50 % feels frozen.
    println!(
        "   {}  {:.1}% of the last 10 s waiting for memory{}",
        p.dim("LAG  "),
        ps.some,
        if ps.full >= 1.0 {
            format!(" ({:.1}% fully stuck)", ps.full)
        } else {
            String::new()
        }
    );
    let cpu_pct = crate::cpu::sample_pct(300);
    let temp = crate::cpu::temp()
        .map(|t| format!("   {t:.0} °C"))
        .unwrap_or_default();
    println!(
        "   {}  {}  {:>5.1}%{}",
        p.dim("CPU  "),
        bar(p, cpu_pct, 24, cfg.cpu_warn, cfg.cpu_crit),
        cpu_pct,
        temp
    );
    if cfg.squeeze {
        println!(
            "   {}  on: idle apps (unused {} min) move cold memory to zram when RAM ≥ {}%",
            p.dim("SQZ  "),
            cfg.squeeze_idle,
            cfg.squeeze_ram
        );
    }
    let lv = match lvl {
        Level::Ok => p.cyan("NOMINAL"),
        Level::Warn => p.amber("WARN"),
        Level::Act => p.red("ACT"),
        Level::Rescue => p.red("RESCUE"),
    };
    let daemon = match state::daemon_age() {
        Some(s) if s < 15 => p.cyan("daemon online"),
        _ => p.red("daemon OFFLINE (systemctl --user start nexora)"),
    };
    let eyes = if sys::focus_age().is_some_and(|a| a < 15) {
        p.cyan("HUD sees focus")
    } else {
        p.amber("HUD off: warn-only")
    };
    println!("   {}  {}   {}   {}", p.dim("LEVEL"), lv, daemon, eyes);
    println!(" {rule}");
    for w in warns {
        println!("   {} {}", p.amber("config:"), w);
    }
    let ev = state::read_events();
    if ev.is_empty() {
        println!("   {}", p.dim("no actions yet"));
    } else {
        println!("   {}", p.dim("RECENT"));
        for (t, s) in ev.iter().rev().take(6) {
            println!("   {}  {}", p.dim(&sys::hhmm(*t)), s);
        }
    }
    0
}

fn top(p: &Paint) -> i32 {
    let (cfg, _) = Config::load();
    let groups = Scanner::new().scan(&cfg);
    let max = groups.first().map(|g| g.cost()).unwrap_or(1).max(1);
    println!(" {} {}", p.cyan("◢"), p.bold("TOP CONSUMERS"));
    println!(
        "   {}",
        p.dim(&format!(
            "{:<18} {:>9} {:>9} {:>9}",
            "APP", "RAM", "SWAP", "TOTAL"
        ))
    );
    for g in groups.iter().take(15) {
        let mut tags = Vec::new();
        if g.browser {
            tags.push(p.cyan("browser"))
        }
        if g.protected {
            tags.push(p.amber("protected"))
        }
        if g.frozen {
            tags.push(p.amber("FROZEN"))
        }
        if g.focused {
            tags.push(p.cyan("in use"))
        }
        if g.kind != sys::Kind::App {
            tags.push(p.dim(g.kind.as_str()))
        }
        let share = sys::pct(g.cost(), max);
        println!(
            "   {:<18} {:>9} {:>9} {:>9}  {} {}",
            trunc(&g.name, 18),
            sys::human(g.ram),
            sys::human(g.swap),
            sys::human(g.cost()),
            bar(p, share, 10, 101.0, 101.0),
            tags.join(" ")
        );
    }
    0
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n - 1).collect::<String>() + "…"
    }
}

fn find<'a>(groups: &'a [Group], q: &str) -> Option<&'a Group> {
    let q = q.to_lowercase();
    groups
        .iter()
        .find(|g| g.key == q)
        .or_else(|| groups.iter().find(|g| g.name.to_lowercase() == q))
        .or_else(|| {
            groups
                .iter()
                .find(|g| g.key.contains(&q) || g.name.to_lowercase().contains(&q))
        })
}

fn freeze(args: &[String]) -> i32 {
    let Some(q) = args.first() else {
        eprintln!("usage: nexora freeze APP");
        return 2;
    };
    let (cfg, _) = Config::load();
    let groups = Scanner::new().scan(&cfg);
    let Some(g) = find(&groups, q) else {
        eprintln!("no running app matches '{q}' (see `nexora top`)");
        return 1;
    };
    if !g.killable() {
        eprintln!(
            "{} is protected or not an app; Nexora will not freeze it",
            g.name
        );
        return 1;
    }
    let o = act::freeze(g, false);
    println!(
        "{} (click its window or run `nexora thaw {}` to wake it)",
        o.text, g.key
    );
    state::push_event(&format!("you: {}", o.text));
    0
}

fn squeeze_cmd(args: &[String]) -> i32 {
    let Some(q) = args.first() else {
        eprintln!("usage: nexora squeeze APP [MB]");
        return 2;
    };
    let mb: u64 = args
        .get(1)
        .and_then(|x| x.parse().ok())
        .unwrap_or(256)
        .clamp(16, 4096);
    let (cfg, _) = Config::load();
    let groups = Scanner::new().scan(&cfg);
    let Some(g) = find(&groups, q) else {
        eprintln!("no running app matches '{q}' (see `nexora top`)");
        return 1;
    };
    if g.kind != sys::Kind::App {
        eprintln!("{} is not an app", g.name);
        return 1;
    }
    let o = act::squeeze(g, mb * sys::MIB, false);
    println!("{}", o.text);
    state::push_event(&format!("you: {}", o.text));
    0
}

/// `thaw APP`, `thaw --all`, or `thaw --pid N` (the HUD uses this when you focus a window).
fn thaw(args: &[String]) -> i32 {
    let (cfg, _) = Config::load();
    let groups = Scanner::new().scan(&cfg);
    let picked: Vec<&Group> = match args.first().map(|s| s.as_str()) {
        Some("--all") | None => groups.iter().filter(|g| g.frozen).collect(),
        Some("--pid") => {
            let scope = args
                .get(1)
                .and_then(|p| p.parse().ok())
                .and_then(sys::scope_of);
            groups
                .iter()
                .filter(|g| {
                    g.frozen
                        && g.scopes.iter().any(|s| {
                            s.file_name().map(|n| n.to_string_lossy().into_owned()) == scope
                        })
                })
                .collect()
        }
        Some(q) => find(&groups, q).into_iter().collect(),
    };
    for g in &picked {
        let o = act::thaw(g);
        println!("{}", o.text);
        state::push_event(&format!("you: {}", o.text));
    }
    if picked.is_empty() && args.first().map(|s| s.as_str()) != Some("--pid") {
        println!("nothing is frozen");
    }
    0
}

fn close(args: &[String]) -> i32 {
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    let Some(q) = args.iter().find(|a| !a.starts_with('-')) else {
        eprintln!("usage: nexora close APP [--yes]");
        return 2;
    };
    let (cfg, _) = Config::load();
    let groups = Scanner::new().scan(&cfg);
    let Some(g) = find(&groups, q) else {
        eprintln!("no running app matches '{q}' (see `nexora top`)");
        return 1;
    };
    if !g.killable() {
        eprintln!(
            "{} is protected or not an app; Nexora will not close it",
            g.name
        );
        return 1;
    }
    if !yes {
        print!("close {} ({})? [y/N] ", g.name, sys::human(g.cost()));
        let _ = std::io::stdout().flush();
        let mut s = String::new();
        let _ = std::io::stdin().read_line(&mut s);
        if !s.trim().eq_ignore_ascii_case("y") {
            println!("cancelled");
            return 1;
        }
    }
    let o = act::close_app(g, cfg.grace, false, false);
    println!("{}", o.text);
    state::push_event(&format!("you: {}", o.text));
    0
}

fn parse_dur(s: &str) -> Option<i64> {
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = n.parse().ok()?;
    Some(
        n * match unit {
            "" | "m" | "min" => 60,
            "h" => 3600,
            "s" => 1,
            _ => return None,
        },
    )
}

fn pause(args: &[String]) -> i32 {
    let arg = args.first().map(|s| s.as_str()).unwrap_or("30m");
    if arg == "off" {
        return resume();
    }
    let Some(d) = parse_dur(arg) else {
        eprintln!("usage: nexora pause [30m|2h|90s|off]");
        return 2;
    };
    let until = sys::now() + d;
    state::set_pause(until);
    state::push_event(&format!("paused until {}", sys::hhmm(until)));
    println!("automatic actions paused until {}", sys::hhmm(until));
    0
}

fn resume() -> i32 {
    state::set_pause(0);
    state::push_event("resumed");
    println!("automatic actions resumed");
    0
}

fn config(args: &[String]) -> i32 {
    Config::ensure();
    let path = sys::config_path();
    if args.iter().any(|a| a == "--edit") {
        let ed = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .unwrap_or_else(|_| "nano".into());
        return std::process::Command::new(ed)
            .arg(&path)
            .status()
            .map(|s| s.code().unwrap_or(1))
            .unwrap_or(1);
    }
    println!("{}", path.display());
    let (_, warns) = Config::load();
    for w in warns {
        println!("warning: {w}");
    }
    0
}

fn doctor(p: &Paint) -> i32 {
    use std::path::Path;
    let ok = |b: bool| if b { p.cyan("✓") } else { p.red("✗") };
    let warn = p.amber("!");
    let have = |t: &str| {
        std::process::Command::new("sh")
            .args(["-c", &format!("command -v {t}")])
            .stdout(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    let mut bad = 0;
    println!(
        " {} {} {}",
        p.cyan("◢"),
        p.bold("NEXORA"),
        p.dim(&format!("// SYSTEM CHECK  v{}", env!("CARGO_PKG_VERSION")))
    );
    let desk = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".into());
    let sess = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    println!(
        "   desktop: {desk} ({sess}), kernel {}",
        std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .unwrap_or_default()
            .trim()
    );

    let v2 = Path::new("/sys/fs/cgroup/cgroup.controllers").exists();
    println!(" {} cgroup v2", ok(v2));
    let slice = sys::app_slice();
    let mem = slice.join("memory.stat").exists();
    println!(
        " {} per-app memory accounting ({})",
        ok(mem),
        slice.display()
    );
    let (cfg, warns) = Config::load();
    let groups = Scanner::new().scan(&cfg);
    let apps = groups.iter().filter(|g| g.kind == sys::Kind::App).count();
    if apps > 0 {
        println!(" {} apps run in their own scopes ({apps} found)", ok(true));
    } else {
        println!(" {warn} no apps found in their own scopes: this desktop does not launch apps as systemd scopes, so Nexora can only warn");
    }
    let freezer = groups
        .iter()
        .find(|g| g.kind == sys::Kind::App)
        .map(|g| g.scopes[0].join("cgroup.freeze").exists())
        .unwrap_or(v2);
    println!(" {} cgroup freezer", ok(freezer));
    let psi = Path::new("/proc/pressure/memory").exists();
    println!(
        " {} memory pressure (PSI){}",
        if psi { ok(true) } else { warn.clone() },
        if psi {
            ""
        } else {
            ": not enabled in this kernel; percentages only"
        }
    );
    let m = Mem::read();
    let sw = sys::swaps();
    if sw.zram_total > 0 {
        println!(
            " {} zram swap {} GiB (+ {} GiB disk swap)",
            ok(true),
            sys::gib(sw.zram_total),
            sys::gib(sw.disk_total)
        );
    } else {
        println!(
            " {warn} no zram: run `sudo ./system/phase0.sh` from the release folder (recommended)"
        );
    }
    if m.swap_total == 0 {
        println!(" {warn} no swap at all: freezing works best with swap (zram) to move frozen memory into");
    }
    let svc = std::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "nexora"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    println!(" {} service running", ok(svc));
    if !svc {
        bad += 1;
    }
    let hud = sys::focus_age().is_some_and(|a| a < 15);
    let x11 = sys::x11_focus_scope().is_some();
    if hud {
        println!(
            " {} focus: GNOME HUD (the app you use is never touched)",
            ok(true)
        );
    } else if x11 {
        println!(" {} focus: X11 window manager", ok(true));
    } else {
        println!(
            " {warn} focus unknown: Nexora warns but won't freeze or close anything on its own"
        );
        println!(
            "     (GNOME: log out and in once to load the HUD; other Wayland desktops: warn-only)"
        );
    }
    println!(
        " {} notifications{}",
        if have("notify-send") {
            ok(true)
        } else {
            warn.clone()
        },
        if have("notify-send") {
            ""
        } else {
            ": notify-send missing, buttons disabled (install libnotify)"
        }
    );
    let upd = (have("curl") || have("wget")) && have("sha256sum") && have("ssh-keygen");
    println!(
        " {} auto-update tools (curl/wget, sha256sum, ssh-keygen){}",
        if upd { ok(true) } else { warn.clone() },
        if cfg.auto_update {
            ""
        } else {
            "  [auto_update = false]"
        }
    );
    println!(" {} mode {}", ok(true), cfg.effective_mode());
    for w in warns {
        println!(" {warn} config: {w}");
    }
    if !(v2 && mem) {
        bad += 1;
    }
    if bad == 0 {
        0
    } else {
        1
    }
}

pub fn run(args: Vec<String>) -> i32 {
    let p = Paint(
        (std::io::stdout().is_terminal() || std::env::var_os("FORCE_COLOR").is_some())
            && std::env::var_os("NO_COLOR").is_none(),
    );
    let rest = if args.len() > 1 { &args[1..] } else { &[][..] };
    match args.first().map(|s| s.as_str()).unwrap_or("status") {
        "status" | "st" => status(&p),
        "top" => top(&p),
        "freeze" => freeze(rest),
        "squeeze" => squeeze_cmd(rest),
        "thaw" => thaw(rest),
        "close" => close(rest),
        "pause" => pause(rest),
        "resume" => resume(),
        "config" => config(rest),
        "daemon" => daemon::run(),
        "doctor" => doctor(&p),
        "update" => crate::update::run(rest),
        "hud" => {
            if crate::notify::open_hud() {
                0
            } else {
                eprintln!("the Nexora HUD extension is not loaded");
                1
            }
        }
        "log" => std::process::Command::new("journalctl")
            .args([
                "--user",
                "-u",
                "nexora",
                "-n",
                "40",
                "--no-pager",
                "-o",
                "short",
            ])
            .status()
            .map(|s| s.code().unwrap_or(1))
            .unwrap_or(1),
        "version" | "--version" | "-V" => {
            println!("nexora {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            0
        }
        other => {
            eprintln!("unknown command '{other}'\n\n{HELP}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn durations() {
        assert_eq!(parse_dur("30m"), Some(1800));
        assert_eq!(parse_dur("2h"), Some(7200));
        assert_eq!(parse_dur("45"), Some(2700));
        assert_eq!(parse_dur("x"), None);
    }
}
