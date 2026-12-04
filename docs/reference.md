# Clutch reference

Details for scripting and tinkering. Start with the [README](../README.md).

## IPC socket

Newline-delimited JSON on `$XDG_RUNTIME_DIR/clutch.sock` (mode 0600):

```sh
echo '{"id":1,"method":"devices"}' | socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/clutch.sock
```

| method | params | result |
|---|---|---|
| `devices` | | device snapshots (state, capabilities, controls) |
| `config` | | the full config |
| `set_device_config` | `{name, config}` | saves and applies |
| `reload` | | re-reads `config.json` and applies it |
| `set_host` | `{id, host}` | Easy-Switch (0-based) |
| `set_active_app` | `{app}` | switches per-app profiles |
| `apps` | | `{active, seen}` |
| `receivers` | | `[{node, kind, name}]` |
| `pair_start` | `{node?}` | receiver node, or none for Bluetooth |
| `pair_choose` | `{id}` | Bluetooth address from `pair_status.found` |
| `pair_status` / `pair_cancel` | | `{via, state, message, found, passkey, keyboard, device}` |
| `permissions` | | `{denied, rules_outdated}` |
| `fix_permissions` | | installs the udev rule via pkexec (asynchronous) |

On compositors other than GNOME, anything can report focus. For example, on sway:
`swaymsg -t subscribe -m '["window"]' | jq --unbuffered -c '{method:"set_active_app",params:{app:(.container.app_id // .container.window_properties.class // "" | ascii_downcase)}}' | socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/clutch.sock`

## Config file

`~/.config/clutch/config.json`. It is keyed by device name; the GUI writes it.

```json
{
  "gesture_threshold": 50,
  "devices": {
    "MX Master 3S": {
      "dpi": 1600,
      "smartshift": 12,
      "buttons": {
        "195": { "type": "gesture", "gestures": {
          "up":    { "type": "keys", "keys": ["KEY_LEFTMETA"] },
          "left":  { "type": "keys", "keys": ["KEY_LEFTMETA", "KEY_PAGEUP"] },
          "right": { "type": "keys", "keys": ["KEY_LEFTMETA", "KEY_PAGEDOWN"] } } },
        "83":  { "type": "keys", "keys": ["BTN_SIDE"] },
        "196": { "type": "toggle_smart_shift" }
      },
      "profiles": { "firefox": { "86": { "type": "keys", "keys": ["KEY_LEFTCTRL", "KEY_T"] } } }
    }
  }
}
```

Action types: `default`, `disabled`, `keys` (evdev names, held while the button is held), `command` (`sh -c`), `toggle_smart_shift`, `dpi` (`{"type":"dpi","dpi":400}`, precision mode), `gesture`.
`thumbwheel` takes `{"left": action, "right": action}`; an empty map means native horizontal scrolling.
`swipe_speed` (default 0.6) is touchpad travel per count of mouse movement for `{"type":"swipe","fingers":3,"click":…}`.
`pan_speed` (default 2.0) is the scroll speed while panning, in high-resolution wheel units per count of movement.
`gesture_threshold` is the movement, in raw sensor counts, before a gesture counts as a swipe rather than a click. Tune it to taste.

## Developer notes

- **Bluetooth devices with vendor 0000:** BlueZ sometimes registers BLE mice (e.g. MX Anywhere 2) without their USB IDs. Clutch recognises them by their HID++ descriptor, and the udev rule grants access by name. Reinstall `dist/70-clutch.rules` after updating.
- **Swipe self-test:** `cargo test -p clutchd -- --ignored swipe` opens and closes the GNOME overview with the virtual touchpad.
- **Hi-res scrolling:** when the receiver is bound to `hid-generic` (as with a Bolt receiver here), the kernel doesn't scale hi-res wheel reports, so scrolling becomes very fast. Leave it off unless the device uses the kernel's HID++ driver.
- **Find a key's control id:** `cargo run -p clutch-hidpp --example identify -- /dev/hidraw2 1 120` prints each key as you press it. Keys are paused while it runs.
- **Protocol probe:** `cargo run -p clutch-hidpp --example probe -- /dev/hidraw2 1` (device index 1–6 behind a receiver, 255 for a direct device).
- **Dev build:** `cargo build -p clutchd` works without WebKit. `cargo build` builds everything.
- **UI in a browser:** `python3 tools/ui-dev-server.py` serves the UI on http://127.0.0.1:8765 and forwards its calls to the running daemon, so CSS and JS changes only need a reload.
- **Trust model:** the socket is created mode 0600 in `$XDG_RUNTIME_DIR` (or `/tmp/clutch-$UID/`). Any process running as your user can call every method, including setting `command` actions, which run with `sh -c`.
