// Runtime state in $XDG_RUNTIME_DIR/nexora (tmpfs: never touches the disk).
//   state.json   live telemetry for the GNOME HUD, rewritten every tick
//   events       last actions, one "unix-time<TAB>text" per line
//   paused_until unix time, written by `nexora pause`

use crate::config::Config;
use crate::sys::{self, Group, Mem, Psi, Swaps, Zram};
use std::fmt::Write as _;
use std::fs;

pub const MAX_EVENTS: usize = 20;

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o
}

fn write_atomic(name: &str, body: &str) {
    let dir = sys::runtime_dir();
    let _ = fs::create_dir_all(&dir);
    let tmp = dir.join(format!(".{name}.tmp"));
    if fs::write(&tmp, body).is_ok() {
        let _ = fs::rename(&tmp, dir.join(name));
    }
}

pub fn read_events() -> Vec<(i64, String)> {
    fs::read_to_string(sys::runtime_dir().join("events"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (t, s) = l.split_once('\t')?;
            Some((t.parse().ok()?, s.to_string()))
        })
        .collect()
}

pub fn push_event(text: &str) {
    eprintln!("{text}"); // -> journal
    let mut ev = read_events();
    ev.push((sys::now(), text.replace(['\n', '\t'], " ")));
    let skip = ev.len().saturating_sub(MAX_EVENTS);
    let mut body = String::new();
    for (t, s) in ev.into_iter().skip(skip) {
        let _ = writeln!(body, "{t}\t{s}");
    }
    write_atomic("events", &body);
}

pub fn paused_until() -> i64 {
    fs::read_to_string(sys::runtime_dir().join("paused_until"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

pub fn set_pause(until: i64) {
    if until <= 0 {
        let _ = fs::remove_file(sys::runtime_dir().join("paused_until"));
    } else {
        write_atomic("paused_until", &until.to_string());
    }
}

/// Seconds since the daemon last wrote state.json (None if it never did).
pub fn daemon_age() -> Option<i64> {
    let m = fs::metadata(sys::runtime_dir().join("state.json"))
        .ok()?
        .modified()
        .ok()?;
    let t = m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(sys::now() - t)
}

pub struct Snapshot<'a> {
    pub mem: &'a Mem,
    pub swaps: &'a Swaps,
    pub zram: Option<Zram>,
    pub psi: &'a Psi,
    pub level: &'a str,
    pub mode: &'a str,
    pub paused_until: i64,
    pub sees_focus: bool,
    pub squeezed: u64,
    pub cpu: &'a crate::cpu::CpuWatch,
    pub cfg: &'a Config,
    pub groups: &'a [Group],
}

pub fn write(s: &Snapshot) {
    let m = s.mem;
    let mut o = String::with_capacity(2048);
    let _ = write!(
        o,
        "{{\"v\":1,\"ts\":{},\"mode\":\"{}\",\"dry_run_until\":\"{}\",\"paused_until\":{},\"sees_focus\":{},\"level\":\"{}\",\
\"combined\":{:.1},\"ram\":{{\"total\":{},\"used\":{},\"pct\":{:.1}}},\
\"swap\":{{\"total\":{},\"used\":{},\"pct\":{:.1},\"zram_total\":{},\"zram_used\":{},\"disk_total\":{},\"disk_used\":{}}},",
        sys::now(), s.mode, esc(&s.cfg.dry_run_until), s.paused_until, s.sees_focus, s.level,
        m.combined_pct(), m.total, m.used(), m.ram_pct(),
        m.swap_total, m.swap_used(), m.swap_pct(),
        s.swaps.zram_total, s.swaps.zram_used, s.swaps.disk_total, s.swaps.disk_used,
    );
    match s.zram {
        Some(z) => {
            let _ = write!(o, "\"zram\":{{\"orig\":{},\"used\":{}}},", z.orig, z.used);
        }
        None => o.push_str("\"zram\":null,"),
    }
    let _ = write!(
        o,
        "\"squeezed\":{},\"squeeze\":{},\"cpu\":{{\"pct\":{:.1},\"temp\":{},\"level\":\"{}\",\"warn\":{},\"crit\":{},\"hud\":{}}},\"psi\":{{\"some\":{:.2},\"full\":{:.2}}},\"thresholds\":{{\"warn\":{},\"act\":{},\"rescue\":{}}},\"apps\":[",
        s.squeezed, s.cfg.squeeze,
        s.cpu.pct, crate::cpu::temp().map(|t| format!("{t:.0}")).unwrap_or("null".into()), s.cpu.alerted.as_str(), s.cfg.cpu_warn, s.cfg.cpu_crit, s.cfg.hud_cpu,
        s.psi.some, s.psi.full, s.cfg.warn, s.cfg.act, s.cfg.rescue
    );
    // top 8 by memory, plus any app flagged as busy while unattended
    let now = sys::now();
    let shown: Vec<&Group> = s
        .groups
        .iter()
        .enumerate()
        .filter(|(i, g)| *i < 8 || s.cpu.unattended_mins(&g.key, s.cfg, now).is_some())
        .map(|(_, g)| g)
        .collect();
    for (i, g) in shown.into_iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        let _ = write!(
            o,
            "{{\"key\":\"{}\",\"name\":\"{}\",\"kind\":\"{}\",\"ram\":{},\"swap\":{},\"browser\":{},\"protected\":{},\"frozen\":{},\"focused\":{},\"cpu\":{:.0},\"unattended\":{}}}",
            esc(&g.key), esc(&g.name), g.kind.as_str(), g.ram, g.swap, g.browser, g.protected, g.frozen, g.focused,
            s.cpu.app_pct.get(&g.key).copied().unwrap_or(0.0),
            s.cpu.unattended_mins(&g.key, s.cfg, now).unwrap_or(0)
        );
    }
    o.push_str("],\"events\":[");
    let ev = read_events();
    for (i, (t, text)) in ev.iter().rev().take(8).enumerate() {
        if i > 0 {
            o.push(',');
        }
        let _ = write!(
            o,
            "{{\"ts\":{t},\"time\":\"{}\",\"text\":\"{}\"}}",
            sys::hhmm(*t),
            esc(text)
        );
    }
    o.push_str("]}\n");
    write_atomic("state.json", &o);
}
