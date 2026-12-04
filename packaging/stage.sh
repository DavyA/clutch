#!/bin/sh
# Copy built Clutch files into DESTDIR with system paths. Shared by the RPM spec,
# the .deb and the AUR package, so they all install the same layout.
#   cargo build --release -p clutchd -p clutch-ui && packaging/stage.sh DESTDIR
set -eu
DESTDIR=${1:?usage: stage.sh DESTDIR}
cd "$(dirname "$0")/.."
BIN=${CARGO_TARGET_DIR:-target}/release

install -Dm755 "$BIN/clutchd" "$DESTDIR/usr/bin/clutchd"
install -Dm755 "$BIN/clutch-ui" "$DESTDIR/usr/bin/clutch-ui"
sed 's|@BINDIR@|/usr/bin|' dist/clutchd.service | install -Dm644 /dev/stdin "$DESTDIR/usr/lib/systemd/user/clutchd.service"
echo 'enable clutchd.service' | install -Dm644 /dev/stdin "$DESTDIR/usr/lib/systemd/user-preset/80-clutch.preset"
install -Dm644 dist/70-clutch.rules "$DESTDIR/usr/lib/udev/rules.d/70-clutch.rules"
sed 's|@BINDIR@/||' dist/io.github.DavyA.Clutch.desktop | install -Dm644 /dev/stdin "$DESTDIR/usr/share/applications/io.github.DavyA.Clutch.desktop"
install -Dm644 dist/io.github.DavyA.Clutch.metainfo.xml "$DESTDIR/usr/share/metainfo/io.github.DavyA.Clutch.metainfo.xml"
install -Dm644 crates/clutch-ui/icons/icon.png "$DESTDIR/usr/share/icons/hicolor/512x512/apps/clutch.png"
EXT=usr/share/gnome-shell/extensions/clutch-focus@clutch.dev
install -Dm644 "dist/gnome-extension/clutch-focus@clutch.dev/metadata.json" "$DESTDIR/$EXT/metadata.json"
install -Dm644 "dist/gnome-extension/clutch-focus@clutch.dev/extension.js" "$DESTDIR/$EXT/extension.js"
