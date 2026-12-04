#!/bin/sh
# Build and install Clutch for the current user. udev rules need sudo (printed below).
set -eu
cd "$(dirname "$0")"
BINDIR="$HOME/.local/bin"

cargo build --release -p clutchd
if pkg-config --exists webkit2gtk-4.1; then
    cargo build --release -p clutch-ui
    UI=1
else
    echo "!! webkit2gtk4.1-devel missing: skipping clutch-ui (sudo dnf install webkit2gtk4.1-devel libsoup3-devel)"
    UI=0
fi

install -Dm755 target/release/clutchd "$BINDIR/clutchd"
[ "$UI" = 1 ] && install -Dm755 target/release/clutch-ui "$BINDIR/clutch-ui"

sed "s|@BINDIR@|$BINDIR|" dist/clutchd.service | install -Dm644 /dev/stdin "$HOME/.config/systemd/user/clutchd.service"
sed "s|@BINDIR@|$BINDIR|" dist/io.github.DavyA.Clutch.desktop | install -Dm644 /dev/stdin "$HOME/.local/share/applications/io.github.DavyA.Clutch.desktop"
rm -f "$HOME/.local/share/applications/clutch.desktop" # name used before 0.1.0
install -Dm644 dist/io.github.DavyA.Clutch.metainfo.xml "$HOME/.local/share/metainfo/io.github.DavyA.Clutch.metainfo.xml"
install -Dm644 crates/clutch-ui/icons/icon.png "$HOME/.local/share/icons/hicolor/512x512/apps/clutch.png"

EXT="$HOME/.local/share/gnome-shell/extensions/clutch-focus@clutch.dev"
install -Dm644 dist/gnome-extension/clutch-focus@clutch.dev/metadata.json "$EXT/metadata.json"
install -Dm644 dist/gnome-extension/clutch-focus@clutch.dev/extension.js "$EXT/extension.js"

systemctl --user daemon-reload
systemctl --user enable clutchd.service
systemctl --user restart clutchd.service

if systemctl --user is-active -q solaar.service 2>/dev/null || pgrep -x solaar >/dev/null; then
    echo "!! Solaar is running. It configures the same devices and will fight Clutch; quit it and remove it from autostart."
fi
if [ ! -e /etc/udev/rules.d/70-clutch.rules ]; then
    echo "Device permissions (once): sudo install -m644 dist/70-clutch.rules /etc/udev/rules.d/ && sudo udevadm control --reload && sudo udevadm trigger"
fi
echo "Per-app profiles on GNOME: log out and back in, then: gnome-extensions enable clutch-focus@clutch.dev"
echo "Done. Logs: journalctl --user -u clutchd -f"
