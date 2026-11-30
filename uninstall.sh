#!/usr/bin/env bash
# Remove Nexora. Keeps ~/.config/nexora unless --purge.
# zram from phase 0 stays; remove it with: sudo ~/.local/share/nexora/system/phase0-undo.sh (before uninstalling)
set -uo pipefail
uuid=nexora@kumarsujay03.github.io
share=${XDG_DATA_HOME:-$HOME/.local/share}
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
# GNOME settings live in dconf, outside $HOME: only touch them for the real home
real_home=$(getent passwd "$(id -u)" | cut -d: -f6)
if [[ $HOME == "$real_home" ]] && command -v gsettings >/dev/null; then
  gnome-extensions disable "$uuid" 2>/dev/null
  cur=$(gsettings get org.gnome.shell enabled-extensions 2>/dev/null || true)
  if [[ $cur == *"$uuid"* ]]; then
    new=$(echo "$cur" | sed "s/, '$uuid'//; s/'$uuid', //; s/'$uuid'//")
    gsettings set org.gnome.shell enabled-extensions "$new" 2>/dev/null
  fi
fi
# the user's systemd manager is shared too: only for the real home
[[ $HOME == "$real_home" ]] && systemctl --user disable --now nexora.service nexora-update.timer 2>/dev/null
"$HOME/.local/bin/nexora" thaw --all >/dev/null 2>&1   # never leave an app frozen
rm -f "$units/nexora.service" "$units/nexora-update.service" "$units/nexora-update.timer" \
      "$HOME/.local/bin/nexora" "$share/icons/hicolor/scalable/apps/nexora.svg"
rm -rf "$share/gnome-shell/extensions/$uuid" "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/nexora" \
       "${XDG_CACHE_HOME:-$HOME/.cache}/nexora"
[[ ${1:-} == --purge ]] && rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/nexora"
[[ $HOME == "$real_home" ]] && systemctl --user daemon-reload 2>/dev/null
# last: this script may live in the folder it removes
rm -rf "$share/nexora"
echo ":: Nexora removed"
