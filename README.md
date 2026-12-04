<div align="center">

<img src="crates/clutch-ui/icons/icon.png" width="96" alt="">

# Clutch

**Your Logitech mouse and keyboard, fully configured on Linux.**

An open-source, clean-room alternative to Logitech Options+ for HID++ mice and keyboards (MX Master, MX Anywhere, MX Keys and more), written in Rust.
Gestures, button remapping, SmartShift, DPI, thumb wheel, Easy-Switch, keyboard backlight and per-app profiles,
with a GNOME-style settings window and a tiny background daemon.

[![CI](https://img.shields.io/github/actions/workflow/status/DavyA/clutch/ci.yml?branch=main&label=CI&logo=github)](https://github.com/DavyA/clutch/actions/workflows/ci.yml)
[![Packages](https://img.shields.io/github/actions/workflow/status/DavyA/clutch/packages.yml?label=packages&logo=github)](https://github.com/DavyA/clutch/actions/workflows/packages.yml)
[![Release](https://img.shields.io/github/v/release/DavyA/clutch?sort=semver&display_name=tag&color=success)](https://github.com/DavyA/clutch/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/DavyA/clutch/total?color=success)](https://github.com/DavyA/clutch/releases)
[![License: GPL v3+](https://img.shields.io/badge/license-GPLv3%2B-blue)](LICENSE)
<br>
[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust)](https://www.rust-lang.org)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Linux](https://img.shields.io/badge/Linux-systemd-FCC624?logo=linux&logoColor=black)](#install)
[![GNOME](https://img.shields.io/badge/GNOME-Wayland-4A86CF?logo=gnome&logoColor=white)](#how-it-works)
[![Packages](https://img.shields.io/badge/packages-deb%20%7C%20rpm%20%7C%20Arch-informational)](#install)

<img src="docs/buttons.png" width="780" alt="Clutch settings window: smooth swipe gesture for the MX Master 3S">

</div>

## Why Clutch

- **Mac-like smooth swipe.** Hold the gesture button and move the mouse: GNOME's workspace and overview animations follow your hand and settle when you let go, exactly like a trackpad swipe.
- **Gestures and remapping.** Any reprogrammable button can type a shortcut, run a command, pan, switch DPI or start a gesture, with a different action per direction.
- **Set it and forget it.** Settings live in a daemon that re-applies them after sleep, reconnects, receiver replugs and Easy-Switch hops.
- **Light.** About 5 MB of memory and no CPU while idle. The window is just a client: close it and everything keeps working.
- **No account, no telemetry, no cloud.**

## Features

| | |
|---|---|
| **Gestures** | Smooth swipe (a virtual touchpad that drives GNOME's native 3/4-finger gestures), or a shortcut per direction (up, down, left, right, click) with ready-made sets: desktop navigation, window snapping, media, browser |
| **Buttons** | Keystrokes, mouse buttons, shell commands, pan-to-scroll, precision DPI while held, toggle SmartShift, or disabled |
| **Per-app profiles** | Different button actions for each application, switched as you change windows |
| **Pointer and wheel** | DPI, ratchet / free-spin, SmartShift sensitivity, scroll direction, high-resolution scrolling |
| **Thumb wheel** | Horizontal scroll, volume, zoom, tabs, workspaces or any two shortcuts |
| **Keyboard** | Fn-key inversion, backlight mode and level, extra keys (dictation, emoji, screenshot…) remappable |
| **Easy-Switch** | Switch a device to another computer from the window |
| **Devices** | Battery level with low-battery notifications, online and asleep state, firmware; pair and remove devices on Bolt, Unifying and Bluetooth |
| **Connections** | A device paired over a receiver and Bluetooth shows up once, with the same settings on every connection |
| **Permissions** | A new device Clutch may not access triggers a notification; one click installs the udev rule |

<table>
<tr>
<td><img src="docs/pointer.png" alt="Point and scroll settings"></td>
<td><img src="docs/add-device.png" alt="Add device: Bolt receiver or Bluetooth"></td>
</tr>
<tr>
<td><img src="docs/connections.png" alt="Connections of a device"></td>
<td><img src="docs/buttons-dark.png" alt="Dark mode"></td>
</tr>
</table>

## Devices

Clutch speaks the HID++ 2.0 protocol, so it adapts to each device's features rather than relying on a model list.

| Device | Connection | Status |
|---|---|---|
| MX Master 3S | Bolt | Tested |
| MX Keys S | Bolt | Tested |
| MX Anywhere 2 | Unifying, Bluetooth LE | Tested |
| MX Master, MX Master 2S/3, MX Anywhere 3, MX Keys and other HID++ 2.0 devices | Bolt, Unifying, Bluetooth, USB | Expected to work; reports welcome |

## Install

Clutch targets current Linux desktops with systemd. It is developed on Fedora with GNOME on Wayland; the daemon itself is desktop-agnostic.

### Packages

Download the package for your system from the [latest release](https://github.com/DavyA/clutch/releases/latest):

```sh
sudo dnf install ./clutch-hid-*.rpm      # Fedora
sudo apt install ./clutch-hid_*.deb      # Debian 13+, Ubuntu 24.04+
```

On Arch, build [`packaging/aur/PKGBUILD`](packaging/aur/PKGBUILD) with `makepkg -si`.

The package installs the device permissions and enables the background service for every user. Log out and back in (or run `systemctl --user start clutchd`), then open **Clutch** from the app grid. For per-app profiles on GNOME, run `gnome-extensions enable clutch-focus@clutch.dev`.

### From source

**1. Dependencies:** A Rust toolchain ([rustup](https://rustup.rs)) plus the WebKitGTK development files for the window:

```sh
# Fedora
sudo dnf install -y webkit2gtk4.1-devel libsoup3-devel librsvg2-devel
# Debian / Ubuntu
sudo apt install -y build-essential libwebkit2gtk-4.1-dev libsoup-3.0-dev librsvg2-dev
```

**2. Build and install** for your user (into `~/.local/bin`, with a systemd user service and a desktop entry):

```sh
git clone https://github.com/DavyA/clutch && cd clutch
./install.sh
```

**3. Device access**, once. Clutch also offers this through a notification the first time it finds a device it can't open:

```sh
sudo install -m644 dist/70-clutch.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

**4. Per-app profiles on GNOME:** log out and back in, then run `gnome-extensions enable clutch-focus@clutch.dev`.

Open **Clutch** from the app grid. Logs: `journalctl --user -u clutchd -f`.

> [!IMPORTANT]
> Quit **Solaar** and remove it from autostart. It drives the same devices and will undo Clutch's settings.

### Uninstall

Packages: `sudo dnf remove clutch-hid` or `sudo apt remove clutch-hid`. From source:

```sh
systemctl --user disable --now clutchd
rm ~/.local/bin/clutchd ~/.local/bin/clutch-ui ~/.config/systemd/user/clutchd.service \
   ~/.local/share/applications/io.github.DavyA.Clutch.desktop ~/.local/share/metainfo/io.github.DavyA.Clutch.metainfo.xml ~/.local/share/icons/hicolor/512x512/apps/clutch.png
rm -r ~/.local/share/gnome-shell/extensions/clutch-focus@clutch.dev
sudo rm /etc/udev/rules.d/70-clutch.rules   # optional
```

Your settings stay in `~/.config/clutch/config.json`.

## How it works

```
 ┌────────────┐  JSON over a Unix socket  ┌──────────────────────────────────────────┐
 │ clutch-ui  │ ────────────────────────▶ │ clutchd (systemd user service)           │
 │ (Tauri)    │                           │  hotplug ─▶ one worker thread per device │
 └────────────┘                           │  HID++ over /dev/hidraw*                 │
 ┌────────────┐  focused app              │  uinput: keys, buttons, wheel, touchpad  │
 │ GNOME ext. │ ────────────────────────▶ │  ~/.config/clutch/config.json            │
 └────────────┘                           └──────────────────────────────────────────┘
```

| Crate | |
|---|---|
| [`clutch-hidpp`](crates/clutch-hidpp) | HID++ 1.0/2.0 over `hidraw`, no dependencies: request/reply matching, receivers, typed feature helpers |
| [`clutchd`](crates/clutchd) | The daemon: hotplug, per-device workers, button diversion, gestures, virtual input devices, pairing, IPC |
| [`clutch-ui`](crates/clutch-ui) | The window: Tauri v2 with plain HTML, CSS and JavaScript |

Stability is the main design goal:

- **One worker per device.** A slow or sleeping device can't stall another one, or the window.
- **Re-applied on every reconnect.** Devices forget diversions and some settings when they sleep or power-cycle; Clutch restores them, including after suspend.
- **Only what you changed is written.** Settings you never touched stay as the device has them.
- **Clean exit.** On shutdown every diverted button and the thumb wheel are handed back, so the device works normally without Clutch.
- **No stuck keys.** Held keys and touchpad fingers are released when a device disconnects; if the daemon dies, the kernel removes its virtual devices.
- **Plays well with others.** Replies meant for other HID++ programs (upower, the kernel) are ignored.

Scripting, the config file format and the IPC methods are documented in [docs/reference.md](docs/reference.md).

## Troubleshooting

| Problem | Fix |
|---|---|
| A device is missing | Check `journalctl --user -u clutchd`. "Permission denied" means the udev rule is missing (step 3). |
| Settings revert after a few seconds | Another HID++ tool (such as Solaar) is running. Quit it. |
| Scrolling is far too fast with hi-res scrolling on | The receiver is driven by `hid-generic`, which doesn't scale hi-res reports. Turn hi-res scrolling off. |
| Smooth swipe does nothing the first time | GNOME takes about 2 s to pick up Clutch's virtual touchpad after it is created. |
| Per-app profiles don't switch | Enable the GNOME extension (step 4). On other desktops, see [docs/reference.md](docs/reference.md). |

## Security

- **Device access.** The udev rule gives the logged-in user access to the HID++ interface of the receivers only; their keyboard interfaces stay root-only. Bluetooth devices have a single HID node, which includes keystrokes, so any program running as you can read it once access is granted. That is true of every HID++ tool on Linux.
- **Virtual input.** Remapping needs `/dev/uinput`, which lets programs running as you create input devices.
- **IPC.** The daemon's socket is only reachable by your user (mode 0600). Anything running as you can change settings, including "Run command" actions; it gains nothing it couldn't already do.
- **Root.** Clutch never runs as root. "Allow access" asks for your password through polkit to install the udev rule, and does nothing else.

Please report security issues privately via GitHub's "Report a vulnerability".

## Related projects

- [Solaar](https://github.com/pwr-Solaar/Solaar): the long-standing Linux device manager for Logitech receivers and devices. Its protocol documentation helped many projects, this one included.
- [OpenLogi](https://github.com/AprilNEA/OpenLogi): a cross-platform Options+ alternative in Rust (macOS, Linux, Windows).
- [Piper](https://github.com/libratbag/piper) / [libratbag](https://github.com/libratbag/libratbag): configuration for gaming mice from several brands.

Clutch focuses on Linux desktops: a daemon that survives sleep and reconnects, per-app profiles that work on native Wayland, and a trackpad-like smooth swipe through GNOME's own gestures.

## Contributing

Bug reports and device reports are very welcome: please include your device, connection and the output of `journalctl --user -u clutchd`.

```sh
cargo build -p clutchd                  # daemon only, no WebKit needed
cargo test -p clutch-hidpp -p clutchd
cargo clippy --all-targets
cargo run -p clutch-hidpp --example identify -- /dev/hidrawN <index>   # print control ids as you press keys
python3 tools/ui-dev-server.py          # the UI in a normal browser, talking to the running daemon
```

## Disclaimer and license

Clutch is an independent project. It is not affiliated with, endorsed by or sponsored by Logitech. Logitech, Logi, MX, Options+, Bolt, Unifying and SmartShift are trademarks of Logitech and/or its affiliates, used here only to describe compatibility. Clutch is a clean-room implementation of the HID++ protocol and contains no Logitech code, images or other material.

Licensed under the [GNU General Public License v3.0 or later](LICENSE).
