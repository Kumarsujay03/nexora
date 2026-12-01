#!/bin/sh
# Nexora in one step: downloads the latest release for your CPU, checks its
# SHA-256 and release signature, and installs it in your home folder (no root).
# It then keeps itself up to date.
#
#   curl -fsSL https://github.com/Kumarsujay03/nexora/releases/latest/download/get-nexora.sh | sh
#
# It asks whether to add zram (compressed swap in RAM). Answer ahead of time with
#   ... | sh -s -- --zram     or     ... | sh -s -- --no-zram
#
# Read it first if you like (it's short):
#   curl -fsSLO https://github.com/Kumarsujay03/nexora/releases/latest/download/get-nexora.sh
#   less get-nexora.sh && sh get-nexora.sh
set -eu

repo="${NEXORA_REPO:-Kumarsujay03/nexora}"
version="@VERSION@"  # the release workflow writes the version in here
pubkey="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEa8+idACwUvfMyXqzV63WXbfh01J8a13agHcTi/Cyyo"

say() { printf '%s\n' "$*"; }
die() { printf 'nexora: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Linux ] || die "Nexora runs on Linux only"
[ "$(id -u)" != 0 ] || die "run this as yourself, not as root: Nexora installs into your home folder"
case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) die "no prebuilt release for $(uname -m); build from source (see README)" ;;
esac
for tool in tar sha256sum bash; do
    command -v "$tool" >/dev/null 2>&1 || die "needs $tool"
done

fetch() {  # fetch URL FILE
    if command -v curl >/dev/null 2>&1; then curl -fsSL --retry 3 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then wget -q -O "$2" "$1"
    else die "needs curl or wget"; fi
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM
case "$version" in
    @*)  # not a release copy: ask GitHub for the latest version
        fetch "https://api.github.com/repos/$repo/releases/latest" "$tmp/latest.json" || die "couldn't reach GitHub"
        version="$(sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' "$tmp/latest.json" | head -n1)"
        [ -n "$version" ] || die "couldn't find the latest release"
        ;;
esac
base="https://github.com/$repo/releases/download/v$version"
name="nexora-$version-$arch.tar.gz"

say "== downloading Nexora $version ($arch)"
for f in "$name" "$name.sha256" "$name.sig"; do
    fetch "$base/$f" "$tmp/$f" || die "download failed: $base/$f"
done
(cd "$tmp" && sha256sum -c "$name.sha256" >/dev/null) || die "checksum mismatch: not installing"
if command -v ssh-keygen >/dev/null 2>&1; then
    printf 'nexora-release %s\n' "$pubkey" > "$tmp/allowed_signers"
    ssh-keygen -Y verify -f "$tmp/allowed_signers" -I nexora-release -n nexora-release \
        -s "$tmp/$name.sig" < "$tmp/$name" >/dev/null 2>&1 || die "release signature is not valid: not installing"
    say "== checksum and signature OK"
else
    say "== checksum OK (install openssh-client to also check the signature; updates require it)"
fi
tar -xzf "$tmp/$name" -C "$tmp"
bash "$tmp/nexora-$version/install.sh" "$@"   # e.g. sh -s -- --zram
