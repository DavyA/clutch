#!/bin/sh
# Build clutch-hid_<version>_<arch>.deb on Debian/Ubuntu, after:
#   cargo build --release --locked -p clutchd -p clutch-ui
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
ARCH=$(dpkg --print-architecture)
WORK=$(mktemp -d)
ROOT="$WORK/root"
packaging/stage.sh "$ROOT"
install -Dm644 LICENSE "$ROOT/usr/share/doc/clutch-hid/copyright"
# Library dependencies, as dpkg-shlibdeps finds them (it wants a debian/control).
mkdir -p "$WORK/debian"
echo "Source: clutch-hid" >"$WORK/debian/control"
DEPENDS=$(cd "$WORK" && dpkg-shlibdeps -O root/usr/bin/clutchd root/usr/bin/clutch-ui | sed -n 's/^shlibs:Depends=//p')
mkdir -p "$ROOT/DEBIAN"
sed -e "s/@VERSION@/$VERSION/" -e "s/@ARCH@/$ARCH/" -e "s/@DEPENDS@/$DEPENDS/" \
    -e "s/@SIZE@/$(du -sk "$ROOT/usr" | cut -f1)/" packaging/deb/control >"$ROOT/DEBIAN/control"
install -m755 packaging/deb/postinst packaging/deb/prerm "$ROOT/DEBIAN/"
dpkg-deb --root-owner-group --build "$ROOT" "clutch-hid_${VERSION}_${ARCH}.deb"
rm -rf "$WORK"
