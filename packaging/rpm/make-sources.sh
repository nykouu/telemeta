#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Make the tarballs telemeta.spec builds from, in DIR (default: ~/rpmbuild/SOURCES):
#   telemeta-VERSION.tar.gz         the source tree at HEAD (git archive)
#   telemeta-VERSION-vendor.tar.xz  every crate dependency (cargo vendor), for offline builds
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
OUT=${1:-$HOME/rpmbuild/SOURCES}
VERSION=$(sed -n 's/^Version: *//p' "$ROOT/packaging/rpm/telemeta.spec")
mkdir -p "$OUT"
cd "$ROOT"
git archive --format=tar.gz -o "$OUT/telemeta-$VERSION.tar.gz" --prefix="telemeta-$VERSION/" HEAD
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cargo vendor --quiet --locked --versioned-dirs "$tmp/vendor" >/dev/null
tar -C "$tmp" -cJf "$OUT/telemeta-$VERSION-vendor.tar.xz" vendor
ls "$OUT"
