# Changelog

## 1.2.1

- HUD: a **smaller top-bar pill**, about 100 px narrower. Each gauge is now a slim 4-step vertical meter instead of a row of six boxes, and SWAP reads SWP.
- Fix: on a crowded top bar the pill's labels no longer shrink to "R…" and "S…".

## 1.2.0

- **CPU watch.** Nexora now watches the processor too, and only watches: it never closes, freezes or limits an app on its own because of CPU.
- A **yellow alert** when the whole CPU stays at or above 90 % for 30 seconds, a **red alert** at 95 %, naming the busiest apps and offering to freeze one you are not using. Short spikes never alert. Settings `cpu_warn`, `cpu_crit`, `cpu_alert_secs`.
- **Busy while unused:** an app that keeps using at least half a core for 5 minutes while you are not using it is highlighted in the HUD ("Unused 7 min", with its CPU %) and you get one notification with Close and Freeze buttons. Protected apps and terminals, where AI agents run on purpose, are never flagged. Settings `cpu_unattended_pct`, `cpu_unattended_mins`.
- HUD: a **CPU gauge** with the CPU temperature, CPU % on each app row, and CPU in the top-bar pill next to RAM and swap (`hud_cpu = false` hides it there). The top-bar icon takes the worse of the memory and CPU levels.
- `nexora status` has a CPU line with the temperature.
- An app's CPU is shown as a share of the whole processor (all cores), the same scale as the CPU gauge, so the numbers add up. (Measured per core, an app using 1.5 cores would show 150 %.)
- `nexora top | head` and similar pipes no longer crash the command when the reader stops early.
- Optional `cpu_boost = true` gives the app you are using 4x the CPU share of background apps while the CPU is busy (off by default; set through systemd, reset at logout).
- Existing configs get the new settings added automatically, with comments.
- Fix: browsers whose oldest process is a crash-report helper (e.g. Edge's `msedge_crashpad_handler`) are named correctly again.

## 1.1.1

- **The installer offers zram.** On a first install it checks whether this system can use zram (compressed swap in RAM): systemd, kernel support, a supported package manager (apt, dnf, pacman, zypper), 100 MB free disk space and at least 1 GB of RAM, and not inside a container. If it can, it explains what zram does, shows the size for this machine (half the RAM, at most 8 GB) and asks once: `Set it up now? [Y/n]`. It needs your password once.
- Answer ahead of time with `--zram` or `--no-zram`, also through the one-line installer: `curl … | sh -s -- --zram`.
- If zram is already active (Fedora has it by default), Nexora keeps it and only applies its kernel memory tuning.
- Updates never ask. Without a terminal (scripts, CI) the installer never waits; it prints how to add zram later.
- `phase0.sh --check` reports, without root, whether zram can be set up and why not.

## 1.1.0

- **Idle-app squeeze** (new, on by default): while RAM is above 60 %, the cold memory of an app you haven't used for 10 minutes and that is nearly idle on CPU (under 3 % of a core) is moved into zram, up to 256 MB at a time. The app keeps running and nothing is lost; its pages come back when it needs them. One app at a time, each app at most once every 10 minutes, never the app you are using or a protected one, and only while at least 1 GB of swap is free. It is harmless, so it also runs during the dry-run week. Uses the cgroup v2 `memory.reclaim` file.
- New settings `squeeze`, `squeeze_ram`, `squeeze_idle` and `squeeze_mb`. Existing configs get them added automatically, with comments.
- New command: `nexora squeeze APP [MB]` moves an app's unused memory into zram now (default 256 MB).
- New HUD design: a top-bar pill with RAM and swap boxes, a load dial, gauges for RAM, swap and lag, top apps with their share of memory, and an activity log with coloured dots. Two themes, **Aurora** (default) and **Dusk**, switched with the Theme button. The drop-down has a frosted-glass background (left to Blur my Shell if it already blurs menus). Nothing animates at rest; the icon only pulses at warn level or above.
- The HUD shows how much memory squeeze has moved into zram.
- New app icon.
- `nexora status`: the STALL line is now **LAG**, in plain words: the share of the last 10 s that apps spent waiting for memory. A new SQZ line shows the squeeze settings.
- Terminal apps (Ptyxis, GNOME Terminal, Konsole, kitty, Alacritty, WezTerm, foot, Ghostty and others) are recognised as terminals, so they are never frozen or closed, and are named after their biggest job, e.g. "Terminal · clamscan".
- Apps are named after the process that started them, not the biggest one, so a job an app launches no longer renames it.
- A failed daily update check shows a short message in the HUD ("couldn't reach GitHub, will retry tomorrow"); the full reason stays in the journal.
- Phase 0: `vm.watermark_scale_factor` lowered from 125 to 30. The old value kept about 450 MB free that every monitor showed as used. Run `sudo ~/.local/share/nexora/system/phase0.sh` again to apply it.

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
