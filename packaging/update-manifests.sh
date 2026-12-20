#!/usr/bin/env bash
# Rewrite version and sha256 in every package manifest for a release tag.
# Usage: packaging/update-manifests.sh v0.5.0
# Safe to rerun. An asset missing from the release gets PLACEHOLDER_SHA256.
set -euo pipefail

REPO=areummon/duragon
PLACEHOLDER=PLACEHOLDER_SHA256

tag=${1:?usage: update-manifests.sh <tag, e.g. v0.5.0>}
[[ $tag == v* ]] || { echo "tag must start with v: $tag" >&2; exit 1; }
ver=${tag#v}

root=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

gh release download "$tag" -R "$REPO" -D "$work" --pattern '*.tar.gz' --pattern '*.zip' --clobber

asset_sha() {
  local f="$work/duragon-$tag-$1"
  if [[ -f $f ]]; then sha256sum "$f" | cut -d' ' -f1; else echo "$PLACEHOLDER"; fi
}

raw_sha() {
  curl -fsSL "https://raw.githubusercontent.com/$REPO/$tag/$1" | sha256sum | cut -d' ' -f1
}

linux_x64=$(asset_sha x86_64-unknown-linux-gnu.tar.gz)
linux_arm=$(asset_sha aarch64-unknown-linux-gnu.tar.gz)
mac_arm=$(asset_sha aarch64-apple-darwin.tar.gz)
mac_x64=$(asset_sha x86_64-apple-darwin.tar.gz)
win_x64=$(asset_sha x86_64-pc-windows-msvc.zip)
win_url="https://github.com/$REPO/releases/download/$tag/duragon-$tag-x86_64-pc-windows-msvc.zip"

# Same order as the arch-independent source list in the PKGBUILD.
common=()
for p in packaging/linux/io.github.areummon.Duragon.desktop packaging/icons/32x32.png packaging/icons/128x128.png \
         'packaging/icons/128x128@2x.png' packaging/icons/icon.png LICENSE; do
  common+=("$(raw_sha "$p")")
done

export VER=$ver TAG=$tag LINUX_X64=$linux_x64 LINUX_ARM=$linux_arm MAC_ARM=$mac_arm MAC_X64=$mac_x64
export WIN_X64=$win_x64 WIN_URL=$win_url COMMON="${common[*]}"

old_ver=$(sed -n 's/^pkgver=//p' "$root/aur/PKGBUILD")
export OLD_VER=$old_ver

perl -0pi -e '
  my @c = split / /, $ENV{COMMON};
  s/^pkgver=.*$/pkgver=$ENV{VER}/m;
  s/^pkgrel=.*$/pkgrel=1/m if $ENV{VER} ne $ENV{OLD_VER};
  s/^sha256sums=\(.*\)$/"sha256sums=(" . join(" ", map {"\x27$_\x27"} @c) . ")"/me;
  s/^sha256sums_x86_64=\(.*\)$/sha256sums_x86_64=(\x27$ENV{LINUX_X64}\x27)/m;
  s/^sha256sums_aarch64=\(.*\)$/sha256sums_aarch64=(\x27$ENV{LINUX_ARM}\x27)/m;
' "$root/aur/PKGBUILD"

# .SRCINFO has the version baked into every expanded URL, so swap it everywhere.
perl -pi -e '
  BEGIN { @c = split / /, $ENV{COMMON}; $i = 0 }
  s/\Q$ENV{OLD_VER}\E/$ENV{VER}/g if $ENV{OLD_VER} ne $ENV{VER};
  s/^pkgrel = .*$/pkgrel = 1/ if $ENV{VER} ne $ENV{OLD_VER};
  s/^(\tsha256sums) = .*$/$1 = $c[$i++]/;
  s/^(\tsha256sums_x86_64) = .*$/$1 = $ENV{LINUX_X64}/;
  s/^(\tsha256sums_aarch64) = .*$/$1 = $ENV{LINUX_ARM}/;
' "$root/aur/.SRCINFO"

perl -0pi -e '
  s/^(\s*version )"[^"]*"/$1"$ENV{VER}"/m;
  s/(sha256 arm:\s+)"[^"]*"(,\s+intel:\s+)"[^"]*"/$1"$ENV{MAC_ARM}"$2"$ENV{MAC_X64}"/;
' "$root/homebrew/duragon.rb"

perl -0pi -e '
  s/("version": )"[^"]*"/$1"$ENV{VER}"/;
  s/"url": "[^"]*"(,\s+"hash": )"[^"]*"/"url": "$ENV{WIN_URL}"$1"$ENV{WIN_X64}"/;
' "$root/scoop/duragon.json"

perl -pi -e '
  s/^PackageVersion: .*$/PackageVersion: $ENV{VER}/;
  s/^(\s+InstallerUrl: ).*$/$1$ENV{WIN_URL}/;
  s/^(\s+InstallerSha256: ).*$/$1$ENV{WIN_X64}/;
' "$root"/winget/*.yaml

echo "updated manifests to $tag"
