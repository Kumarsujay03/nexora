#!/usr/bin/env bash
# `nexora update` must refuse a release that is not signed with the Nexora key,
# and one whose checksum does not match. The installed binary must stay as it was.
#   tests/check-update-refused.sh dist
set -euo pipefail
dist=$(cd "$1" && pwd)
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
export HOME=$home XDG_CONFIG_HOME=$home/.config XDG_DATA_HOME=$home/.local/share XDG_RUNTIME_DIR=$home/run
mkdir -p "$XDG_RUNTIME_DIR"
tar -xzf "$dist"/nexora-*.tar.gz -C "$home"
bash "$home"/nexora-*/install.sh --no-service > /dev/null
n=$home/.local/bin/nexora
before=$(sha256sum "$n")
arch=$(uname -m)

fake() {  # fake <name>: a 9.9.9 "release" in $home/<name>
  local base=$home/$1 rel=$home/$1/v9.9.9
  mkdir -p "$rel/nexora-9.9.9"
  cp -r "$home"/nexora-*/. "$rel/nexora-9.9.9/"
  tar -C "$rel" -czf "$rel/nexora-9.9.9-$arch.tar.gz" nexora-9.9.9
  (cd "$rel" && sha256sum "nexora-9.9.9-$arch.tar.gz" > "nexora-9.9.9-$arch.tar.gz.sha256")
  ssh-keygen -q -t ed25519 -N "" -f "$home/$1.key"
  ssh-keygen -q -Y sign -f "$home/$1.key" -n nexora-release "$rel/nexora-9.9.9-$arch.tar.gz"
  echo 9.9.9 > "$base/LATEST"
  echo "file://$base"
}

out=$(NEXORA_UPDATE_BASE=$(fake wrongkey) "$n" update 2>&1) && { echo "update with a foreign key succeeded!"; exit 1; }
grep -q "signature check failed" <<< "$out" || { echo "$out"; exit 1; }

base=$(fake badsum)
echo "0000000000000000000000000000000000000000000000000000000000000000  x" > "$home/badsum/v9.9.9/nexora-9.9.9-$arch.tar.gz.sha256"
out=$(NEXORA_UPDATE_BASE=$base "$n" update 2>&1) && { echo "update with a bad checksum succeeded!"; exit 1; }
grep -q "checksum mismatch" <<< "$out" || { echo "$out"; exit 1; }

grep -q "9.9.9 is available" <<< "$(NEXORA_UPDATE_BASE=$base "$n" update --check)"
[ "$(sha256sum "$n")" = "$before" ] || { echo "binary changed after a refused update!"; exit 1; }
echo "update refusal check passed"
