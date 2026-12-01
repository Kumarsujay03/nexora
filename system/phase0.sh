#!/usr/bin/env bash
# Nexora phase 0: compressed swap in RAM (zram) + kernel memory tuning. Needs root once.
# Debian/Ubuntu, Fedora, Arch, openSUSE. Undo with: sudo ./phase0-undo.sh
#
#   phase0.sh --check   (no root) prints one line:
#                       "ok: <size>"            zram can be set up here
#                       "already: <what>"       zram swap is already active
#                       "unsupported: <why>"    it can't be done on this system
#   sudo phase0.sh      set it up
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)

ram_kb=$(awk '/^MemTotal:/{print $2}' /proc/meminfo)
zram_mb=$(( ram_kb / 1024 / 2 )); (( zram_mb > 8192 )) && zram_mb=8192

has_generator() {
  [[ -e /usr/lib/systemd/system-generators/zram-generator || -e /lib/systemd/system-generators/zram-generator ]]
}

kernel_has_zram() {
  [[ -d /sys/module/zram || -e /sys/class/zram-control ]] && return 0
  local m
  m=/lib/modules/$(uname -r)
  ls "$m"/kernel/drivers/block/zram/zram.ko* >/dev/null 2>&1 && return 0
  grep -q '/zram.ko' "$m/modules.builtin" 2>/dev/null && return 0
  command -v modinfo >/dev/null && modinfo zram >/dev/null 2>&1
}

pkg_manager() {
  for p in apt-get dnf pacman zypper; do command -v "$p" >/dev/null && { echo "$p"; return; }; done
}

check() {
  if grep -q '^/dev/zram' /proc/swaps 2>/dev/null; then
    local size; size=$(awk '/^\/dev\/zram/{s+=$3} END{printf "%.1f GiB", s/1048576}' /proc/swaps)
    echo "already: zram swap active ($size)"; return
  fi
  [[ -d /run/systemd/system ]] || { echo "unsupported: needs systemd"; return; }
  if command -v systemd-detect-virt >/dev/null && systemd-detect-virt --container --quiet; then
    echo "unsupported: running inside a container"; return
  fi
  kernel_has_zram || { echo "unsupported: this kernel has no zram support"; return; }
  if ! has_generator; then
    [[ -n $(pkg_manager) ]] || { echo "unsupported: install your distro's zram-generator package first"; return; }
    local free_mb; free_mb=$(df -Pm / | awk 'NR==2{print $4}')
    (( free_mb >= 100 )) || { echo "unsupported: less than 100 MB free on /"; return; }
  fi
  (( ram_kb >= 1000000 )) || { echo "unsupported: less than 1 GB of RAM"; return; }
  awk -v mb="$zram_mb" 'BEGIN{printf "ok: %.1f GiB of compressed swap in RAM\n", mb/1024}'
}

if [[ ${1:-} == --check ]]; then
  check
  exit 0
fi

[[ $EUID -eq 0 ]] || exec sudo "$0" "$@"

status=$(check)
case $status in
  unsupported:*) echo "nexora: zram can't be set up here (${status#unsupported: })" >&2; exit 1 ;;
esac

if [[ $status == already:* ]] && ! grep -qs Nexora /etc/systemd/zram-generator.conf; then
  # zram from the distro or another tool (e.g. Fedora's default): keep it, only tune the kernel
  echo ":: ${status#already: } (set up by your system); keeping it"
else
  if ! has_generator; then
    echo ":: installing zram-generator"
    case $(pkg_manager) in
      apt-get) apt-get install -y systemd-zram-generator ;;
      dnf) dnf install -y zram-generator ;;
      pacman) pacman -S --needed --noconfirm zram-generator ;;
      zypper) zypper -n install zram-generator ;;
    esac
  fi
  if [[ -f /etc/systemd/zram-generator.conf ]] && ! grep -q Nexora /etc/systemd/zram-generator.conf; then
    cp /etc/systemd/zram-generator.conf /etc/systemd/zram-generator.conf.before-nexora
    echo ":: kept your old config as /etc/systemd/zram-generator.conf.before-nexora"
  fi
  install -m644 "$here/zram-generator.conf" /etc/systemd/zram-generator.conf
  echo ":: starting zram swap"
  systemctl daemon-reload
  systemctl restart systemd-zram-setup@zram0.service
fi

rm -f /etc/sysctl.d/99-ballast-vm.conf  # early name
install -m644 "$here/99-nexora-vm.conf" /etc/sysctl.d/99-nexora-vm.conf
sysctl -q -p /etc/sysctl.d/99-nexora-vm.conf
echo
swapon --show
echo ":: phase 0 done (zram is set up again on every boot)"
