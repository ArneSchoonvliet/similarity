#!/bin/sh
# Installs the similarity-ts binary for Linux or macOS from GitHub Releases.
#
#   curl -fsSL https://raw.githubusercontent.com/ArneSchoonvliet/similarity/main/install.sh | sh
#
# Settings (environment variables):
#   SIMILARITY_TS_VERSION      release to install, e.g. v0.6.0 (default: the latest release)
#   SIMILARITY_TS_INSTALL_DIR  directory for the binary (default: /usr/local/bin when it is
#                              writable, as for root in a container, otherwise ~/.local/bin)
#   SIMILARITY_TS_REPO         GitHub repository with the releases
#                              (default: ArneSchoonvliet/similarity)
#   SIMILARITY_TS_BASE_URL     download location (default: https://github.com/$REPO/releases)
#
# Needs curl or wget, tar, and sha256sum or shasum. The download is checked against the
# release's SHA256SUMS.txt.

set -eu

repo="${SIMILARITY_TS_REPO:-ArneSchoonvliet/similarity}"
base_url="${SIMILARITY_TS_BASE_URL:-https://github.com/$repo/releases}"
version="${SIMILARITY_TS_VERSION:-latest}"

say() {
  printf 'similarity-ts installer: %s\n' "$*" >&2
}

fail() {
  say "error: $*"
  exit 1
}

if command -v curl > /dev/null 2>&1; then
  download() { curl -fsSL --retry 3 -o "$2" "$1"; }
elif command -v wget > /dev/null 2>&1; then
  download() { wget -q -O "$2" "$1"; }
else
  fail "curl or wget is required"
fi

if command -v sha256sum > /dev/null 2>&1; then
  sha256() { sha256sum "$1" | awk '{ print $1 }'; }
elif command -v shasum > /dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | awk '{ print $1 }'; }
else
  fail "sha256sum or shasum is required to verify the download"
fi

from_source="cargo install --git https://github.com/$repo similarity-ts"

arch=$(uname -m)
case "$arch" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) fail "no prebuilt binary for $arch processors; build from source with: $from_source" ;;
esac

os=$(uname -s)
case "$os" in
  Linux) target="$arch-unknown-linux-musl" ;;
  Darwin)
    # A shell running under Rosetta reports x86_64 on Apple silicon; prefer the native binary.
    if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2> /dev/null || true)" = 1 ]; then
      arch=aarch64
    fi
    target="$arch-apple-darwin"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    fail "on Windows, run in PowerShell: irm https://raw.githubusercontent.com/$repo/main/install.ps1 | iex"
    ;;
  *) fail "no prebuilt binary for $os; build from source with: $from_source" ;;
esac

if [ "$version" = latest ]; then
  release_url="$base_url/latest/download"
else
  case "$version" in
    v*) ;;
    *) version="v$version" ;;
  esac
  release_url="$base_url/download/$version"
fi

if [ -n "${SIMILARITY_TS_INSTALL_DIR:-}" ]; then
  install_dir="$SIMILARITY_TS_INSTALL_DIR"
elif [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
  install_dir=/usr/local/bin
elif [ -n "${HOME:-}" ]; then
  install_dir="$HOME/.local/bin"
else
  fail "HOME is not set; choose a directory with SIMILARITY_TS_INSTALL_DIR"
fi

tmp=$(mktemp -d 2> /dev/null || mktemp -d -t similarity-ts)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM

asset="similarity-ts-$target.tar.gz"
say "downloading $release_url/$asset"
download "$release_url/$asset" "$tmp/$asset" \
  || fail "could not download $release_url/$asset (is there a release $version with a $target build?)"
download "$release_url/SHA256SUMS.txt" "$tmp/SHA256SUMS.txt" \
  || fail "could not download $release_url/SHA256SUMS.txt"

# Lines are "<hash>  <file>"; some tools write "<hash> *<file>".
expected=$(awk -v file="$asset" '$2 == file || $2 == "*" file { print $1 }' "$tmp/SHA256SUMS.txt")
[ -n "$expected" ] || fail "$asset is not listed in SHA256SUMS.txt"
actual=$(sha256 "$tmp/$asset")
[ "$actual" = "$expected" ] || fail "checksum mismatch for $asset: expected $expected, got $actual"

tar -xzf "$tmp/$asset" -C "$tmp"
binary="$tmp/similarity-ts-$target/similarity-ts"
[ -f "$binary" ] || fail "$asset does not contain similarity-ts-$target/similarity-ts"

mkdir -p "$install_dir" || fail "could not create $install_dir"
# Copy next to the destination and rename, which also replaces a binary that is running.
cp "$binary" "$install_dir/.similarity-ts.$$" || fail "could not write to $install_dir"
chmod 755 "$install_dir/.similarity-ts.$$"
mv -f "$install_dir/.similarity-ts.$$" "$install_dir/similarity-ts"

say "installed $("$install_dir/similarity-ts" --version) to $install_dir/similarity-ts"
case ":${PATH:-}:" in
  *":$install_dir:"*) ;;
  *) say "$install_dir is not on your PATH; add it with: export PATH=\"$install_dir:\$PATH\"" ;;
esac
