// Reading the kernel: /proc/meminfo, /proc/swaps, PSI, zram stats, and the
// per-app cgroups that GNOME/systemd create under app.slice.

use crate::config::Config;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[repr(C)]
pub struct Tm {
    pub sec: i32,
    pub min: i32,
    pub hour: i32,
    pub mday: i32,
    pub mon: i32,
    pub year: i32,
    pub wday: i32,
    pub yday: i32,
    pub isdst: i32,
    pub gmtoff: i64,
    pub zone: *const u8,
}

extern "C" {
    fn getuid() -> u32;
    fn kill(pid: i32, sig: i32) -> i32;
    #[link_name = "signal"]
    fn c_signal(sig: i32, handler: usize) -> usize;
    fn mlockall(flags: i32) -> i32;
    fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
}

pub const SIGTERM: i32 = 15;
pub const SIGKILL: i32 = 9;
pub const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
pub const MIB: u64 = 1024 * 1024;

/// Die quietly on a closed pipe (`nexora top | head`) like other CLI tools,
/// instead of Rust's default of panicking on the next print.
pub fn default_sigpipe() {
    unsafe { c_signal(13, 0) }; // SIGPIPE -> SIG_DFL
}

pub fn uid() -> u32 {
    unsafe { getuid() }
}

pub fn signal(pid: i32, sig: i32) -> bool {
    pid > 1 && unsafe { kill(pid, sig) } == 0
}

/// Keep our own pages in RAM so we stay responsive while everything else thrashes.
/// MCL_CURRENT | MCL_FUTURE | MCL_ONFAULT: only pages we actually touch get locked.
pub fn lock_memory() -> bool {
    unsafe { mlockall(1 | 2 | 4) == 0 }
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn local(t: i64) -> Tm {
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    unsafe { localtime_r(&t, &mut tm) };
    tm
}

pub fn hhmm(t: i64) -> String {
    let tm = local(t);
    format!("{:02}:{:02}", tm.hour, tm.min)
}

pub fn date(t: i64) -> String {
    let tm = local(t);
    format!("{:04}-{:02}-{:02}", tm.year + 1900, tm.mon + 1, tm.mday)
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", uid())))
        .join("nexora")
}

pub fn config_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("nexora/nexora.conf")
}

pub fn pct(a: u64, b: u64) -> f64 {
    if b == 0 {
        0.0
    } else {
        a as f64 * 100.0 / b as f64
    }
}

pub fn gib(b: u64) -> String {
    format!("{:.1}", b as f64 / GIB)
}

/// "1.2 GiB" or "640 MiB"
pub fn human(b: u64) -> String {
    if b >= 1024 * MIB {
        format!("{:.1} GiB", b as f64 / GIB)
    } else {
        format!("{} MiB", b / MIB)
    }
}

// ---------------------------------------------------------------- system memory

#[derive(Clone, Copy, Default)]
pub struct Mem {
    pub total: u64,
    pub avail: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl Mem {
    pub fn read() -> Mem {
        let mut m = Mem::default();
        let s = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        for line in s.lines() {
            let mut it = line.split_whitespace();
            let (Some(k), Some(v)) = (it.next(), it.next()) else {
                continue;
            };
            let v = v.parse::<u64>().unwrap_or(0) * 1024;
            match k {
                "MemTotal:" => m.total = v,
                "MemAvailable:" => m.avail = v,
                "SwapTotal:" => m.swap_total = v,
                "SwapFree:" => m.swap_free = v,
                _ => {}
            }
        }
        // Test hook: pretend overall usage is N % (never set in the service unit).
        // (a number, or a file path holding the number so tests can change it live)
        let fake = std::env::var("NEXORA_TEST_LOAD").ok().map(|v| {
            if v.starts_with('/') {
                fs::read_to_string(&v).unwrap_or_default()
            } else {
                v
            }
        });
        if let Some(t) = fake.and_then(|v| v.trim().parse::<f64>().ok()) {
            let want = (t / 100.0 * (m.total + m.swap_total) as f64) as u64;
            let used = want.min(m.total / 100 * 97);
            m.avail = m.total - used;
            m.swap_free = m.swap_total.saturating_sub(want - used);
        }
        m
    }
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.avail)
    }
    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
    pub fn ram_pct(&self) -> f64 {
        pct(self.used(), self.total)
    }
    pub fn swap_pct(&self) -> f64 {
        pct(self.swap_used(), self.swap_total)
    }
    /// The "overall" number: (RAM used + swap used) / (RAM + swap).
    pub fn combined_pct(&self) -> f64 {
        pct(self.used() + self.swap_used(), self.total + self.swap_total)
    }
}

#[derive(Clone, Copy, Default)]
pub struct Swaps {
    pub zram_total: u64,
    pub zram_used: u64,
    pub disk_total: u64,
    pub disk_used: u64,
}

pub fn swaps() -> Swaps {
    let mut s = Swaps::default();
    let text = fs::read_to_string("/proc/swaps").unwrap_or_default();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 4 {
            continue;
        }
        let size = f[2].parse::<u64>().unwrap_or(0) * 1024;
        let used = f[3].parse::<u64>().unwrap_or(0) * 1024;
        if f[0].contains("/zram") {
            s.zram_total += size;
            s.zram_used += used;
        } else {
            s.disk_total += size;
            s.disk_used += used;
        }
    }
    s
}

/// zram: how much data it holds (orig) and how much RAM that really costs (used).
#[derive(Clone, Copy, Default)]
pub struct Zram {
    pub orig: u64,
    pub used: u64,
}

pub fn zram() -> Option<Zram> {
    let mut z = Zram::default();
    let mut found = false;
    for e in fs::read_dir("/sys/block").ok()?.flatten() {
        let name = e.file_name();
        if !name.to_string_lossy().starts_with("zram") {
            continue;
        }
        let Ok(st) = fs::read_to_string(e.path().join("mm_stat")) else {
            continue;
        };
        let f: Vec<u64> = st
            .split_whitespace()
            .map(|x| x.parse().unwrap_or(0))
            .collect();
        if f.len() >= 3 {
            z.orig += f[0];
            z.used += f[2];
            found = true;
        }
    }
    found.then_some(z)
}

/// Pressure stall information: % of the last 10 s that tasks waited on memory.
#[derive(Clone, Copy, Default)]
pub struct Psi {
    pub some: f64,
    pub full: f64,
}

pub fn psi() -> Psi {
    let mut p = Psi::default();
    let text = fs::read_to_string("/proc/pressure/memory").unwrap_or_default();
    for line in text.lines() {
        let v = line
            .split_whitespace()
            .find_map(|w| w.strip_prefix("avg10="))
            .and_then(|x| x.parse::<f64>().ok())
            .unwrap_or(0.0);
        if line.starts_with("some") {
            p.some = v;
        } else if line.starts_with("full") {
            p.full = v;
        }
    }
    p
}

// ---------------------------------------------------------------- app groups

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    App,
    Term,
    Service,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::App => "app",
            Kind::Term => "terminal",
            Kind::Service => "service",
        }
    }
}

/// One app, possibly spread over several cgroups (Edge puts its main process
/// and its children in two different scopes).
#[derive(Clone)]
pub struct Group {
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub scopes: Vec<PathBuf>,
    pub ram: u64,
    pub swap: u64,
    pub browser: bool,
    pub protected: bool,
    /// paused by the cgroup freezer
    pub frozen: bool,
    /// owns the window you are using right now (reported by the top-bar HUD)
    pub focused: bool,
}

impl Group {
    pub fn cost(&self) -> u64 {
        self.ram + self.swap
    }
    /// May be frozen or closed at all (by you or automatically).
    pub fn killable(&self) -> bool {
        self.kind == Kind::App && !self.protected
    }
}

pub fn app_slice() -> PathBuf {
    if let Some(p) = std::env::var_os("NEXORA_APP_SLICE") {
        return PathBuf::from(p); // tests only
    }
    let u = uid();
    PathBuf::from(format!(
        "/sys/fs/cgroup/user.slice/user-{u}.slice/user@{u}.service/app.slice"
    ))
}

/// anon + shmem (what the app really holds in RAM) and its swap.
fn cg_mem(dir: &Path) -> (u64, u64) {
    let mut ram = 0;
    if let Ok(st) = fs::read_to_string(dir.join("memory.stat")) {
        for line in st.lines() {
            let mut it = line.split_whitespace();
            match (it.next(), it.next()) {
                (Some("anon"), Some(v)) | (Some("shmem"), Some(v)) => {
                    ram += v.parse::<u64>().unwrap_or(0)
                }
                _ => {}
            }
        }
    }
    let swap = fs::read_to_string(dir.join("memory.swap.current"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    (ram, swap)
}

pub fn cg_pids(dir: &Path) -> Vec<i32> {
    fs::read_to_string(dir.join("cgroup.procs"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}

fn exe_name(pid: i32) -> Option<String> {
    if let Ok(p) = fs::read_link(format!("/proc/{pid}/exe")) {
        if let Some(n) = p.file_name() {
            return Some(
                n.to_string_lossy()
                    .trim_end_matches(" (deleted)")
                    .to_lowercase(),
            );
        }
    }
    fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim().to_lowercase())
}

/// "app-gnome-microsoft\x2dedge-12321.scope" -> "microsoft-edge",
/// "app-com.anthropic.Claude-11677.scope" -> "claude"
pub fn scope_label(name: &str) -> String {
    let mut s = name.trim_end_matches(".scope").replace("\\x2d", "-");
    for p in ["app-gnome-", "app-flatpak-", "app-"] {
        if let Some(r) = s.strip_prefix(p) {
            s = r.to_string();
            break;
        }
    }
    if let Some(r) = s.strip_prefix("snap.") {
        s = r.split('.').next().unwrap_or(r).to_string();
    }
    // drop "-<pid>" or "-<uuid>" suffixes
    if let Some(i) = s.rfind('-') {
        let tail = &s[i + 1..];
        let digits = !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit());
        let hexid = tail.len() >= 8 && tail.chars().all(|c| c.is_ascii_hexdigit());
        if digits || hexid {
            s.truncate(i);
        }
    }
    let s = s.trim_end_matches('-');
    s.rsplit('.').next().unwrap_or(s).to_lowercase()
}

/// Terminal apps: their scope holds the shells and whatever you run in them.
const TERMINALS: &[&str] = &[
    "ptyxis",
    "ptyxis-agent",
    "kgx",
    "console",
    "gnome-terminal",
    "gnome-terminal-server",
    "terminal",
    "konsole",
    "kitty",
    "alacritty",
    "wezterm",
    "wezterm-gui",
    "foot",
    "tilix",
    "terminator",
    "xterm",
    "xfce4-terminal",
    "blackbox",
    "ghostty",
];

const GENERIC_EXE: &[&str] = &[
    "bash", "sh", "dash", "fish", "zsh", "electron", "python", "node", "java", "env", "ruby",
    "perl", "wine", "mono", "dotnet",
];

pub fn friendly(key: &str) -> String {
    match key {
        "msedge" | "microsoft-edge" => "Edge".into(),
        "brave" => "Brave".into(),
        "chrome" | "google-chrome" => "Chrome".into(),
        "chromium" => "Chromium".into(),
        "firefox" => "Firefox".into(),
        "claude-desktop" | "claude" => "Claude".into(),
        "discord" => "Discord".into(),
        "code" => "VS Code".into(),
        "terminal" => "Terminal jobs".into(),
        _ => {
            let mut c = key.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => key.into(),
            }
        }
    }
}

pub struct Scanner {
    cache: HashMap<String, (String, i64)>,
}

impl Scanner {
    pub fn new() -> Self {
        Scanner {
            cache: HashMap::new(),
        }
    }

    fn app_key(&mut self, name: &str, dir: &Path) -> Option<String> {
        let t = now();
        if let Some((k, at)) = self.cache.get(name) {
            if t - at < 60 {
                return Some(k.clone());
            }
        }
        // The oldest process names the app: it is the one that started it. (The biggest
        // can be a job the app launched, e.g. a virus scan run from Claude.) Launchers
        // and interpreters fall back to the scope name below.
        let pid = cg_pids(dir)
            .into_iter()
            .min_by_key(|&p| stat(p).map(|(_, _, start)| start).unwrap_or(u64::MAX))?;
        let mut key = exe_name(pid)?;
        // Interpreters and launchers say nothing about the app: use the scope name.
        let base = key.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        if GENERIC_EXE.contains(&key.as_str())
            || GENERIC_EXE.contains(&base)
            || key.contains("crashpad")
        {
            key = scope_label(name);
        }
        if key == "microsoft-edge" {
            key = "msedge".into();
        }
        self.cache.insert(name.to_string(), (key.clone(), t));
        Some(key)
    }

    pub fn scan(&mut self, cfg: &Config) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let Ok(dir) = fs::read_dir(app_slice()) else {
            return groups;
        };
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let kind = if name.ends_with(".scope") {
                if name.starts_with("vte-spawn")
                    || name.contains("-spawn-")
                    || TERMINALS.contains(&scope_label(&name).as_str())
                {
                    Kind::Term
                } else {
                    Kind::App
                }
            } else if name.ends_with(".service") {
                if name == "nexora.service" {
                    continue;
                }
                Kind::Service
            } else {
                continue;
            };
            // Test hook: only look at scopes whose name contains this text.
            if let Ok(only) = std::env::var("NEXORA_ONLY") {
                if !name.contains(&only) {
                    continue;
                }
            }
            let path = e.path();
            let (ram, swap) = cg_mem(&path);
            if ram + swap == 0 {
                continue;
            }
            let key = match kind {
                Kind::Service => name.trim_end_matches(".service").replace("\\x2d", "-"),
                Kind::Term => "terminal".to_string(),
                Kind::App => match self.app_key(&name, &path) {
                    Some(k) => k,
                    None => continue,
                },
            };
            // A terminal is named after its biggest job: "Terminal · clamscan".
            let job = if kind == Kind::Term {
                self.app_key(&name, &path)
                    .filter(|j| !TERMINALS.contains(&j.as_str()))
            } else {
                None
            };
            seen.push(name);
            // Same app under two process names (Claude: claude-desktop + launcher scope)
            let fname = friendly(&key);
            if let Some(g) = groups.iter_mut().find(|g| {
                g.key == key || (kind == Kind::App && g.kind == Kind::App && g.name == fname)
            }) {
                g.ram += ram;
                g.swap += swap;
                g.scopes.push(path);
            } else {
                groups.push(Group {
                    name: match &job {
                        Some(j) => format!("Terminal · {j}"),
                        None => fname,
                    },
                    key,
                    kind,
                    scopes: vec![path],
                    ram,
                    swap,
                    browser: false,
                    protected: false,
                    frozen: false,
                    focused: false,
                });
            }
        }
        self.cache.retain(|k, _| seen.contains(k));
        let focus = focused_scope();
        for g in &mut groups {
            g.browser = g.kind == Kind::App && cfg.is_browser(&g.key);
            g.protected = cfg.is_protected(g);
            g.frozen = g.scopes.iter().all(|s| is_frozen(s));
            g.focused = focus.as_deref().is_some_and(|f| {
                g.scopes
                    .iter()
                    .any(|s| s.file_name().is_some_and(|n| n == f))
            });
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.cost()));
        groups
    }
}

// ---------------------------------------------------------------- processes

pub fn is_frozen(scope: &Path) -> bool {
    fs::read_to_string(scope.join("cgroup.events"))
        .map(|e| e.lines().any(|l| l == "frozen 1"))
        .unwrap_or(false)
}

/// The cgroup (scope name) a process lives in.
pub fn scope_of(pid: i32) -> Option<String> {
    let c = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = c.lines().find_map(|l| l.strip_prefix("0::"))?;
    Some(path.rsplit('/').next()?.to_string())
}

/// Seconds since the HUD last reported focus, and the focused window's scope.
/// The HUD writes the focused window's pid to $XDG_RUNTIME_DIR/nexora/focus.
pub fn focus_age() -> Option<i64> {
    let m = fs::metadata(runtime_dir().join("focus"))
        .ok()?
        .modified()
        .ok()?;
    Some(now() - m.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64)
}

pub fn focused_scope() -> Option<String> {
    let pid: i32 = fs::read_to_string(runtime_dir().join("focus"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    if pid <= 0 {
        return None;
    }
    scope_of(pid)
}

/// Focus on X11 desktops without the HUD: _NET_ACTIVE_WINDOW -> _NET_WM_PID via xprop.
/// Not used on Wayland, where xprop only sees XWayland windows.
pub fn x11_focus_scope() -> Option<String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let run = |args: &[&str]| -> Option<String> {
        let o = std::process::Command::new("xprop")
            .args(args)
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let win = run(&["-root", "-notype", "_NET_ACTIVE_WINDOW"])?;
    let id = win.split_whitespace().last()?.to_string();
    if !id.starts_with("0x") || id == "0x0" {
        return None;
    }
    let pid: i32 = run(&["-id", &id, "-notype", "_NET_WM_PID"])?
        .split('=')
        .nth(1)?
        .trim()
        .parse()
        .ok()?;
    scope_of(pid)
}

/// anon + shmem of all the app's cgroups (what a squeeze can move to zram).
pub fn group_ram(g: &Group) -> u64 {
    g.scopes.iter().map(|s| cg_mem(s).0).sum()
}

/// Total CPU time of the app's cgroups, in microseconds.
pub fn group_cpu_usec(g: &Group) -> u64 {
    g.scopes
        .iter()
        .filter_map(|s| fs::read_to_string(s.join("cpu.stat")).ok())
        .filter_map(|st| {
            st.lines()
                .find_map(|l| l.strip_prefix("usage_usec "))
                .and_then(|v| v.trim().parse::<u64>().ok())
        })
        .sum()
}

pub fn group_pids(g: &Group) -> Vec<i32> {
    g.scopes.iter().flat_map(|s| cg_pids(s)).collect()
}

/// (ppid, utime + stime, starttime) from /proc/pid/stat
pub fn stat(pid: i32) -> Option<(i32, u64, u64)> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &s[s.rfind(')')? + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    let ppid = f.get(1)?.parse().ok()?;
    let ut: u64 = f.get(11)?.parse().ok()?;
    let st: u64 = f.get(12)?.parse().ok()?;
    let start = f.get(19)?.parse().ok()?;
    Some((ppid, ut + st, start))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels() {
        assert_eq!(
            scope_label("app-gnome-microsoft\\x2dedge-12321.scope"),
            "microsoft-edge"
        );
        assert_eq!(
            scope_label("app-com.anthropic.Claude-11677.scope"),
            "claude"
        );
        assert_eq!(
            scope_label("snap.brave.brave-333cc815-8183-4d10-88ca-b62d191eb0dc.scope"),
            "brave"
        );
        assert_eq!(
            scope_label("app-flatpak-com.discordapp.Discord-555.scope"),
            "discord"
        );
    }
}
