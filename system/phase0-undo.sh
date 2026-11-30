#!/usr/bin/env bash
# Remove Nexora phase 0 (zram swap + kernel tuning). The zram-generator package is kept.
set -euo pipefail
[[ $EUID -eq 0 ]] || exec sudo "$0" "$@"
swapoff /dev/zram0 2>/dev/null || true
systemctl stop systemd-zram-setup@zram0.service 2>/dev/null || true
rm -f /etc/sysctl.d/99-nexora-vm.conf /etc/sysctl.d/99-ballast-vm.conf
if [[ -f /etc/systemd/zram-generator.conf.before-nexora ]]; then
  mv /etc/systemd/zram-generator.conf.before-nexora /etc/systemd/zram-generator.conf
else
  rm -f /etc/systemd/zram-generator.conf
fi
systemctl daemon-reload
sysctl -q vm.swappiness=60 vm.page-cluster=3 vm.watermark_scale_factor=10 vm.watermark_boost_factor=15000
echo ":: phase 0 removed"
