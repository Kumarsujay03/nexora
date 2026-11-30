#!/usr/bin/env bash
# Nexora phase 0: compressed swap in RAM (zram) + kernel memory tuning. Needs root once.
# Debian/Ubuntu, Fedora, Arch, openSUSE. Undo with: sudo ./phase0-undo.sh
set -euo pipefail
[[ $EUID -eq 0 ]] || exec sudo "$0" "$@"
here=$(cd "$(dirname "$0")" && pwd)

if [[ ! -e /usr/lib/systemd/system-generators/zram-generator && ! -e /lib/systemd/system-generators/zram-generator ]]; then
  echo ":: installing zram-generator"
  if command -v apt-get >/dev/null; then apt-get install -y systemd-zram-generator
  elif command -v dnf >/dev/null; then dnf install -y zram-generator
  elif command -v pacman >/dev/null; then pacman -S --needed --noconfirm zram-generator
  elif command -v zypper >/dev/null; then zypper -n install zram-generator
  else echo "install your distro's zram-generator package, then run this again" >&2; exit 1
  fi
fi

if [[ -f /etc/systemd/zram-generator.conf ]] && ! grep -q Nexora /etc/systemd/zram-generator.conf; then
  cp /etc/systemd/zram-generator.conf /etc/systemd/zram-generator.conf.before-nexora
  echo ":: kept your old config as /etc/systemd/zram-generator.conf.before-nexora"
fi
install -m644 "$here/zram-generator.conf" /etc/systemd/zram-generator.conf
rm -f /etc/sysctl.d/99-ballast-vm.conf  # early name
install -m644 "$here/99-nexora-vm.conf" /etc/sysctl.d/99-nexora-vm.conf

echo ":: starting zram swap"
systemctl daemon-reload
systemctl restart systemd-zram-setup@zram0.service
sysctl -q -p /etc/sysctl.d/99-nexora-vm.conf
echo
swapon --show
echo ":: phase 0 done (zram is set up again on every boot)"
