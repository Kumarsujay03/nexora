#!/usr/bin/env bash
# Install a packaged release into a throwaway home, use it, uninstall it.
#   tests/check-install.sh dist
set -euo pipefail
# (grep reads captured output, never a pipe: with pipefail a closed pipe would fail the test)
dist=$(cd "$1" && pwd)
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
export HOME=$home XDG_CONFIG_HOME=$home/.config XDG_DATA_HOME=$home/.local/share XDG_RUNTIME_DIR=$home/run
mkdir -p "$XDG_RUNTIME_DIR"
tar -xzf "$dist"/nexora-*.tar.gz -C "$home"
bash "$home"/nexora-*/install.sh --no-service
n=$home/.local/bin/nexora
"$n" version
test -f "$XDG_CONFIG_HOME/nexora/nexora.conf"
test -x "$XDG_DATA_HOME/nexora/system/phase0.sh"
test -x "$XDG_DATA_HOME/nexora/uninstall.sh"
grep -q nexora.conf <<< "$("$n" config)"
grep -q 'NEXORA' <<< "$(NO_COLOR=1 "$n" status)"
"$n" top > /dev/null
"$n" doctor || true          # the service is not running here, so doctor exits 1
grep -q paused <<< "$("$n" pause 10m)"
grep -q resumed <<< "$("$n" resume)"
"$n" freeze no-such-app && exit 1
grep -q freeze <<< "$("$n" help)"
# the daemon starts, writes its state and keeps running
"$n" daemon & pid=$!
for _ in $(seq 20); do [ -s "$XDG_RUNTIME_DIR/nexora/state.json" ] && break; sleep 0.5; done
kill "$pid"
python3 -m json.tool "$XDG_RUNTIME_DIR/nexora/state.json" > /dev/null
bash "$XDG_DATA_HOME/nexora/uninstall.sh" --purge
test ! -e "$n"
test ! -e "$XDG_CONFIG_HOME/nexora"
test ! -e "$XDG_DATA_HOME/nexora"
echo "install check passed"
