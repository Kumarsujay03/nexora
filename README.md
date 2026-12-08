<p align="center">
  <img src="docs/banner.svg" alt="Nexora: keeps Linux responsive when memory runs out" width="100%">
</p>

<p align="center">
  <a href="https://github.com/Kumarsujay03/nexora/actions/workflows/ci.yml"><img src="https://github.com/Kumarsujay03/nexora/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Kumarsujay03/nexora/releases/latest"><img src="https://img.shields.io/github/v/release/Kumarsujay03/nexora?color=5ef0ff&labelColor=030c0f" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20x86__64%20%7C%20aarch64-5ef0ff?labelColor=030c0f" alt="Linux x86_64 and aarch64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-5ef0ff?labelColor=030c0f" alt="MIT license"></a>
</p>

**Nexora** stops your Linux desktop from freezing when RAM and swap run out.
Twenty browser tabs, a chat app, an IDE and a video call can push a laptop
into **swap thrashing**: the disk light stays on, the mouse stutters, and you
can't even close anything. Nexora steps in before that happens. It **freezes
the apps you are not using**, so their memory can move out of the way, and
**never touches the app you are working in**.

- **Nothing is lost.** A frozen app keeps every tab, form and unsaved document.
  It wakes the moment you click its window.
- **Acts early, gently.** Long before anything has to be frozen, the unused
  memory of apps you haven't touched for a while moves into compressed swap
  (zram), while they keep running.
- **Watches the CPU too.** Yellow and red alerts when the processor stays
  maxed out, and apps that keep the CPU busy while you aren't using them are
  highlighted for you to close. It never limits or closes an app because of CPU.
- **Tiny.** About 0.3 MB of RAM and 0.1 % CPU. A 0.6 MB static binary with no
  dependencies, written in Rust.
- **Runs as you.** No root, no kernel module. It uses the cgroup v2 freezer
  that systemd already sets up for every app.
- **Top-bar HUD** for GNOME (two themes, Aurora and Dusk), **commands** for
  every desktop, **self-updating** with signed releases.

<p align="center">
  <img src="docs/hud.png" alt="Nexora HUD in the GNOME top bar: RAM, swap and CPU in the pill; load dial, RAM, swap, lag and CPU gauges with temperature; an app busy while unused highlighted; top apps with CPU %, Freeze and Close; activity log" width="440">
</p>

## Install

```bash
curl -fsSL https://github.com/Kumarsujay03/nexora/releases/latest/download/get-nexora.sh | sh
```

The script downloads the release for your CPU (x86_64 or aarch64), checks its
SHA-256 and release signature, and installs Nexora into your home folder.
Prefer to read it first? `curl -fsSLO …/get-nexora.sh && less get-nexora.sh && sh get-nexora.sh`.

The installer then checks whether your system can use **zram** (compressed swap in
RAM: systemd, kernel support, a supported package manager and a little disk space)
and, if it can, asks once:

```
:: Recommended: compressed swap in RAM (zram) — 7.4 GiB of compressed swap in RAM.
   When memory fills up, idle app memory is compressed about 3:1 inside RAM
   instead of going to the slow disk, so the laptop stays responsive.
   Set it up now? [Y/n]
```

It needs your password once. Answer ahead of time with `… | sh -s -- --zram` or
`--no-zram`. If zram is already active (Fedora has it by default), it keeps yours and
only tunes the kernel. Add it later with `sudo ~/.local/share/nexora/system/phase0.sh`,
remove it with `phase0-undo.sh` next to it.

On GNOME, **log out and back in once** so the top-bar HUD loads. Then check
your system:

```bash
nexora doctor
```

<p align="center"><img src="docs/doctor.svg" alt="nexora doctor output" width="720"></p>

## How it works

<p align="center"><img src="docs/levels.svg" alt="warn at 85%, act at 92%, rescue at 95%" width="820"></p>

Every 3 seconds (every second once memory is high), Nexora reads a few small
kernel files: `/proc/meminfo`, swap, [memory pressure (PSI)](https://docs.kernel.org/accounting/psi.html)
and each app's cgroup. *Overall memory* is (RAM used + swap used) / (RAM + swap).

| Level | Default | What Nexora does |
|-------|---------|------------------|
| **warn**   | 85 % | One notification with **Freeze X** / **Close Y** buttons. Clicking it opens the HUD. |
| **act**    | 92 % (or heavy stalls) | **Freezes** the heaviest app you are not using (at most 2 per episode). |
| **rescue** | 95 % (or severe stalls) | **Closes** an app you are not using, frozen ones first. It asks the app to quit cleanly, then forces it after 8 s. |

When memory is back under 75 %, everything Nexora froze wakes up again.

### CPU

Nexora also watches the processor, and only watches: it never closes or limits an
app because of CPU. A yellow alert comes when the CPU stays at or above 90 % for 30 s,
a red one at 95 %, naming the busiest apps. An app that keeps using at least half a
core for 5 minutes while you are not using it is highlighted in the HUD and you get one
notification offering to close or freeze it; protected apps and terminals (where AI
agents run on purpose) are never flagged. The HUD shows CPU use and temperature, and
the top bar shows CPU next to RAM and swap. App CPU is shown as a share of the whole
processor, the same scale as the total.

Optional: `cpu_boost = true` gives the app you are using 4 times the CPU share of each
background app while the CPU is fully busy. It changes nothing when the CPU has room,
never caps or pauses anything, and resets at logout.

### Idle-app squeeze

Before any of that, while RAM is above **60 %**, Nexora looks for an app you
haven't used for **10 minutes** that is also nearly idle on CPU, and asks the
kernel to move up to **256 MB** of its least-used memory into zram (through the
cgroup v2 `memory.reclaim` file). The app keeps running and loses nothing;
its pages come back by themselves when it needs them. One app at a time, each
at most once every 10 minutes, never the app you are using or a protected
one. Because it is harmless, it also runs during the dry-run week. The HUD and
`nexora status` show how much has been squeezed. Turn it off with
`squeeze = false`, or squeeze an app by hand with `nexora squeeze APP`.

### Safety rules

- **The app you are using is never frozen or closed.** On GNOME the HUD reports
  the focused window; on X11 desktops the window manager does. When Nexora can't
  tell which app you are using, it **only warns**.
- **Browsers are never closed automatically**, because they may hold
  half-filled forms. Freezing them is safe and loses nothing.
- **Single tabs are never touched.** From outside the browser no tool can know
  which tab you are on or which one has typed form data. For tabs, turn on the
  browser's own tab sleeping, which does know: Chrome / Edge / Brave
  *Memory Saver* or *Sleeping tabs*, Firefox *Unload tabs*.
- Protected apps (by default Claude, VS Code, Cursor, terminals, editors, file
  manager, OBS, Zoom), terminal jobs and system services are never touched.
- An app you just woke is not frozen again for 2 minutes.
- **The first week is a dry-run:** Nexora only logs and notifies what it would do.
- The service caps itself at 24 MB, is never swapped out, and locks its few
  pages in RAM, so it keeps working while everything else stalls.

## Commands

<p align="center"><img src="docs/status.svg" alt="nexora status" width="720"></p>

```
nexora status              gauges, mode, recent actions
nexora top                 apps by memory (RAM + swap)
nexora freeze APP          pause an app (click its window to wake it)
nexora squeeze APP [MB]    move an app's unused memory into zram now (default 256)
nexora thaw [APP|--all]    wake frozen apps
nexora close APP [--yes]   close an app cleanly
nexora pause [30m|2h|off]  no automatic actions for a while
nexora resume
nexora config [--edit]     edit settings (applied within seconds)
nexora log                 the service's journal
nexora doctor              check what works on this system
nexora update [--check]    install the latest release now
```

<p align="center"><img src="docs/top.svg" alt="nexora top" width="660"></p>

## Settings

`~/.config/nexora/nexora.conf`, applied live:

```ini
mode = "armed"                 # armed | dry-run | notify
dry_run_until = "2026-12-07"   # "armed" behaves like dry-run until this date
warn = 85
act = 92
rescue = 95
stall = 25                     # PSI % that also counts as act / rescue
max_freeze = 2
min_app_mb = 300               # never auto-close apps smaller than this
auto_close_browsers = false
auto_update = true
squeeze = true                 # move idle apps' unused memory into zram early
squeeze_ram = 60               # % RAM before squeezing starts
squeeze_idle = 10              # minutes an app must be unused (and idle on CPU)
squeeze_mb = 256               # at most this much per app, once every 10 minutes
cpu_warn = 90                  # yellow alert: whole CPU at or above this %...
cpu_crit = 95                  # ...red alert at this %...
cpu_alert_secs = 30            # ...held this long (short spikes never alert)
cpu_unattended_pct = 50        # % of one core an unused app must keep using...
cpu_unattended_mins = 5        # ...for this long to be highlighted
cpu_boost = false              # true: the app you use gets 4x the CPU share when busy
hud_cpu = true                 # show CPU in the top-bar pill
protect = ["claude", "code", "cursor", "gnome-terminal", "ptyxis", "kgx", "console",
           "gnome-text-editor", "nautilus", "obs", "zoom"]
browsers = ["msedge", "brave", "chrome", "chromium", "vivaldi", "opera", "firefox"]
```

## Works on

Any Linux with **systemd** and **cgroup v2**, which covers every current
mainstream distribution. Static binaries for **x86_64** and **aarch64**. CI
installs and runs every build on Ubuntu, Debian, Fedora, Arch and openSUSE.

| Desktop | Freeze / close automatically | HUD | Notifications + commands |
|---------|:---:|:---:|:---:|
| GNOME 45–50 (Wayland or X11) | ✓ | ✓ | ✓ |
| Any X11 desktop (Xfce, Cinnamon, MATE, KDE on X11, …) | ✓ (focus via the window manager) | — | ✓ |
| KDE Plasma / other Wayland desktops | warn-only | — | ✓ |

Automatic actions need apps to run in their own systemd scopes, which GNOME,
KDE and most systemd-based sessions do. `nexora doctor` tells you what works
on your machine.

## Updates

A daily timer (`nexora-update.timer`) installs new releases. A release is
installed only if its SHA-256 matches **and** its signature verifies against
the Nexora release key compiled into the binary (see [SECURITY.md](SECURITY.md)).
A failed check changes nothing. To turn it off, set `auto_update = false`;
then `nexora update` updates when you choose.

## Uninstall

```bash
~/.local/share/nexora/uninstall.sh            # keeps your settings
~/.local/share/nexora/uninstall.sh --purge    # removes them too
sudo ~/.local/share/nexora/system/phase0-undo.sh   # zram, if you set it up (run before uninstall)
```

## Build from source

```bash
git clone https://github.com/Kumarsujay03/nexora && cd nexora
./install.sh            # needs Rust (https://rustup.rs); builds and installs
cargo test              # unit tests
tests/fake-apps.sh      # throwaway apps in their own scopes, to try freeze / close safely
```

Layout: `src/daemon.rs` (levels and decisions), `src/act.rs` (freeze, wake,
squeeze, close), `src/squeeze.rs` (which idle app to squeeze), `src/cpu.rs` (CPU use, alerts, focus boost), `src/sys.rs` (/proc and cgroups), `src/update.rs` (signed updates),
`extension/` (GNOME HUD), `system/` (units and the zram setup).
Releases: bump `Cargo.toml` and `CHANGELOG.md`, push, then `tools/make-release.sh X.Y.Z`.

## Contact

Questions and ideas: [open an issue](https://github.com/Kumarsujay03/nexora/issues).
Security reports: **contact@kumarsujay.com** (see [SECURITY.md](SECURITY.md)).

MIT © Sujay Kumar
