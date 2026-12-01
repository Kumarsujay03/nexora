#!/usr/bin/env bash
# Install Nexora for the current user (no root needed).
# Works from a release folder (prebuilt ./nexora binary) or from a source
# checkout (builds with cargo).
#
#   ./install.sh               install or upgrade
#   ./install.sh --update      the same, quietly (used by `nexora update`)
#   ./install.sh --no-service  files only, no systemd units started (CI, containers)
#   ./install.sh --zram        also set up compressed swap in RAM (zram) without asking
#   ./install.sh --no-zram     don't offer zram
#
# On a first install it checks whether zram (compressed swap in RAM) can be set up
# here and asks. It needs your password once; undo any time with
#   sudo ~/.local/share/nexora/system/phase0-undo.sh
set -euo pipefail
cd "$(dirname "$0")"

uuid=nexora@kumarsujay03.github.io
quiet=0
service=1
zram=${NEXORA_ZRAM:-ask}   # ask | yes | no
for a in "$@"; do
  case $a in
    --update) quiet=1 ;;
    --no-service) service=0 ;;
    --zram) zram=yes ;;
    --no-zram) zram=no ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) echo "nexora: unknown option $a" >&2; exit 2 ;;
  esac
done
say() { [[ $quiet == 1 ]] || echo ":: $*"; }
warn() { echo "nexora: $*" >&2; }
die() { echo "nexora: $*" >&2; exit 1; }

[[ $(id -u) != 0 ]] || die "run this as your normal user, not root (Nexora lives in your home folder)"
[[ $(uname -s) == Linux ]] || die "Nexora runs on Linux only"
[[ -f /sys/fs/cgroup/cgroup.controllers ]] || die "needs cgroup v2 (the systemd unified hierarchy, default on every current distro)"

bin=$HOME/.local/bin
share=${XDG_DATA_HOME:-$HOME/.local/share}
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user

if [[ -f Cargo.toml ]]; then
  command -v cargo >/dev/null || die "building from source needs Rust (https://rustup.rs), or use a release: see README"
  say "building"
  cargo build --release --quiet
  src=target/release/nexora
elif [[ -x ./nexora ]]; then
  src=./nexora
else
  die "no nexora binary in $(pwd)"
fi

say "installing to $bin/nexora"
mkdir -p "$bin"
install -m755 "$src" "$bin/.nexora.new"
mv -f "$bin/.nexora.new" "$bin/nexora"   # atomic: a running service keeps its old copy
install -Dm644 assets/nexora.svg "$share/icons/hicolor/scalable/apps/nexora.svg"

# helpers kept after install: phase 0 (zram) and the uninstaller
mkdir -p "$share/nexora/system"
install -m755 system/phase0.sh system/phase0-undo.sh "$share/nexora/system/"
install -m644 system/zram-generator.conf system/99-nexora-vm.conf "$share/nexora/system/"
install -m755 uninstall.sh "$share/nexora/uninstall.sh"

mkdir -p "$units"
install -m644 system/nexora.service system/nexora-update.service system/nexora-update.timer "$units/"

ext_installed=0
if command -v gnome-shell >/dev/null; then
  say "GNOME top-bar HUD"
  ext="$share/gnome-shell/extensions/$uuid"
  mkdir -p "$ext"
  install -m644 extension/$uuid/metadata.json extension/$uuid/extension.js extension/$uuid/stylesheet.css "$ext/"
  install -Dm644 extension/$uuid/icons/nexora-symbolic.svg "$ext/icons/nexora-symbolic.svg"
  ext_installed=1
fi

"$bin/nexora" config >/dev/null   # writes ~/.config/nexora/nexora.conf on first install

real_home=$(getent passwd "$(id -u)" | cut -d: -f6)
[[ $HOME == "$real_home" ]] || service=0   # a test/fake home must not touch the real session
if [[ $service == 1 ]]; then
  if systemctl --user show-environment >/dev/null 2>&1; then
    say "starting the service"
    systemctl --user daemon-reload
    systemctl --user enable nexora.service nexora-update.timer >/dev/null 2>&1
    systemctl --user restart nexora.service
    systemctl --user start nexora-update.timer
  else
    warn "no systemd user session found: start it yourself with \`nexora daemon\` (e.g. from your desktop's autostart)"
  fi
  # GNOME settings live in dconf, outside $HOME: only touch them for the real home
  if [[ $ext_installed == 1 ]] && command -v gsettings >/dev/null; then
    cur=$(gsettings get org.gnome.shell enabled-extensions 2>/dev/null || echo "@as []")
    if [[ $cur != *"$uuid"* ]]; then
      if [[ $cur == "@as []" || $cur == "[]" ]]; then new="['$uuid']"; else new="${cur%]}, '$uuid']"; fi
      gsettings set org.gnome.shell enabled-extensions "$new" || true
      [[ $quiet == 1 ]] || echo ":: the HUD appears in the top bar after you log out and back in once"
    fi
  fi
fi

case ":$PATH:" in
  *":$bin:"*) ;;
  *) [[ $quiet == 1 ]] || warn "$bin is not in your PATH: add it, or run $bin/nexora" ;;
esac

# zram: compressed swap in RAM. Offered on first installs (never on updates),
# only after checking that this system can do it.
offer_zram() {
  local phase0="$share/nexora/system/phase0.sh" status answer
  local hint=":: you can add it later (compressed swap in RAM): sudo $phase0"
  status=$(bash "$phase0" --check 2>/dev/null || echo "unsupported: check failed")
  case $status in
    already:*) say "zram: ${status#already: }"; return ;;
    unsupported:*) say "zram: not possible here (${status#unsupported: })"; return ;;
  esac
  [[ $zram == no ]] && { echo "$hint"; return; }
  if [[ $zram == ask ]]; then
    # a fake/test home, or no terminal to ask on (CI, piped without a tty): just hint
    if [[ $HOME != "$real_home" ]] || ! { exec 3</dev/tty; } 2>/dev/null; then
      echo "$hint"; return
    fi
    echo
    echo ":: Recommended: compressed swap in RAM (zram) — ${status#ok: }."
    echo "   When memory fills up, idle app memory is compressed about 3:1 inside RAM"
    echo "   instead of going to the slow disk, so the laptop stays responsive."
    echo "   Needs your password once. Undo any time: sudo $share/nexora/system/phase0-undo.sh"
    printf "   Set it up now? [Y/n] "
    read -r -u 3 answer || answer=n
    exec 3<&-
    [[ $answer =~ ^[Nn] ]] && { echo "$hint"; return; }
  fi
  # NEXORA_SUDO is for tests only (e.g. NEXORA_SUDO=env runs the step without sudo)
  ${NEXORA_SUDO:-sudo} bash "$phase0" || warn "zram setup didn't finish; try again later: sudo $phase0"
}

if [[ $quiet == 0 ]]; then
  [[ $zram == no && -z ${NEXORA_ZRAM:-} ]] || offer_zram
  echo ":: done. Check your system with: nexora doctor"
fi
