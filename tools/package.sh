#!/bin/sh
# Build the release folder for one architecture from a compiled binary.
#   tools/package.sh <version> <arch> <path/to/nexora> <outdir>
set -eu
v=$1 arch=$2 bin=$3 out=$4
d="$out/nexora-$v"
rm -rf "$d"
mkdir -p "$d"
cp "$bin" "$d/nexora"
chmod 755 "$d/nexora"
cp -r install.sh uninstall.sh README.md LICENSE CHANGELOG.md SECURITY.md assets system extension "$d/"
tar -C "$out" -czf "$out/nexora-$v-$arch.tar.gz" "nexora-$v"
rm -rf "$d"
(cd "$out" && sha256sum "nexora-$v-$arch.tar.gz" > "nexora-$v-$arch.tar.gz.sha256")
