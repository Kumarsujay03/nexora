# Changelog

## 1.0.0

First public release.

- Background service that watches RAM, swap and memory stalls (PSI) every 3 s, and every 1 s once memory is high. About 0.3 MB of RAM, a 0.6 MB static binary, no dependencies.
- Levels: **warn** (85 %) sends a notification with Freeze / Close buttons; **act** (92 %) freezes the heaviest app you are not using; **rescue** (95 %) closes an app you are not using, frozen ones first.
- Freezing uses the cgroup v2 freezer: nothing is lost, and the app wakes as soon as you switch to it.
- The app you are using is never frozen or closed. Browsers are never closed automatically. Single tabs are never touched.
- GNOME top-bar HUD (GNOME 45–50): live gauges, top apps with Freeze / Wake / Close, event log, pause. It also tells the service which window is focused.
- X11 desktops without GNOME: focus comes from the window manager. Other Wayland desktops: warnings and manual commands.
- Commands: `status`, `top`, `freeze`, `thaw`, `close`, `pause`, `resume`, `config`, `log`, `doctor`, `update`.
- Phase 0 script: zram swap + kernel tuning for Debian/Ubuntu, Fedora, Arch and openSUSE.
- First week runs as a dry-run (logs what it would do).
- Self-update: a daily timer installs new releases after checking the SHA-256 and the release signature.
- Static builds for x86_64 and aarch64, tested on Ubuntu, Debian, Fedora, Arch and openSUSE.
