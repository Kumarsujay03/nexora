#!/usr/bin/env bash
# The installer's zram offer: answers y / Enter / n on a terminal, --zram, --no-zram,
# no terminal, and --update. The real phase 0 is replaced by a stub and sudo by `env`,
# so nothing on the machine changes.
#   tests/check-zram-offer.sh path/to/nexora-binary
set -euo pipefail
bin=$(realpath "$1")
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tools/package.sh 0.0.0 test "$bin" "$work" > /dev/null
tar -xzf "$work"/nexora-0.0.0-test.tar.gz -C "$work"
pkg=$work/nexora-0.0.0
cat > "$pkg/system/phase0.sh" <<'EOF'
#!/bin/bash
[ "${1:-}" = --check ] && { echo "ok: 7.4 GiB of compressed swap in RAM"; exit 0; }
echo "STUB-PHASE0-RAN"
EOF
chmod +x "$pkg/system/phase0.sh"

# Runs the installer in a throwaway data dir; $HOME stays real so the offer is allowed,
# but --no-service keeps it away from systemd and GNOME settings.
inst() {
  XDG_DATA_HOME=$work/share NEXORA_SUDO=env bash "$pkg/install.sh" --no-service "$@" 2>&1
}
on_tty() {  # on_tty ANSWER: run with a pseudo-terminal that types ANSWER
  printf '%s\n' "$1" | SHELL=/bin/bash script -qec \
    "env XDG_DATA_HOME=$work/share NEXORA_SUDO=env bash $pkg/install.sh --no-service" /dev/null 2>&1 | tr -d '\r'
}
fail() { echo "FAIL: $*"; exit 1; }

out=$(on_tty y);   grep -q STUB-PHASE0-RAN <<< "$out" || fail "answer y did not run phase 0"
out=$(on_tty "");  grep -q STUB-PHASE0-RAN <<< "$out" || fail "Enter (default yes) did not run phase 0"
out=$(on_tty n);   grep -q STUB-PHASE0-RAN <<< "$out" && fail "answer n ran phase 0"
grep -q "add it later" <<< "$out" || fail "answer n gave no hint"
out=$(inst --zram < /dev/null);    grep -q STUB-PHASE0-RAN <<< "$out" || fail "--zram did not run phase 0"
out=$(inst --no-zram < /dev/null); grep -q STUB-PHASE0-RAN <<< "$out" && fail "--no-zram ran phase 0"
out=$(setsid bash -c "XDG_DATA_HOME=$work/share NEXORA_SUDO=env bash $pkg/install.sh --no-service" < /dev/null 2>&1) || true
grep -q STUB-PHASE0-RAN <<< "$out" && fail "no terminal: phase 0 ran without asking"
grep -q "add it later" <<< "$out" || fail "no terminal: no hint"
out=$(inst --update < /dev/null);  grep -qE "STUB-PHASE0-RAN|zram" <<< "$out" && fail "--update touched zram"
echo "zram offer check passed"
