'use strict';
// Clutch UI. State lives in clutchd; this page renders it and sends config edits back.

const rpc = window.__TAURI__
  ? (method, params = {}) => window.__TAURI__.core.invoke('rpc', { method, params })
  // Browser dev mode: an HTTP bridge forwarding POST /rpc to the socket.
  : async (method, params = {}) => {
      const r = await (await fetch('/rpc', { method: 'POST', body: JSON.stringify({ method, params }) })).json();
      if (r.error) throw r.error;
      return r.result;
    };

const $ = (s) => document.querySelector(s);
// Deep equality ignoring key order (the daemon returns keys sorted).
const same = (a, b) =>
  a === b ||
  (typeof a === 'object' && typeof b === 'object' && a && b &&
    Object.keys(a).length === Object.keys(b).length &&
    Object.keys(a).every((k) => same(a[k], b[k])));
// Display name: some firmware names carry a long generic prefix.
const short = (name) => name.replace(/^Wireless (Mobile )?Mouse /, '');
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

const ICONS = {
  mouse: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><rect x="6" y="2.5" width="12" height="19" rx="6"/><path d="M12 6.5v3.5"/></svg>',
  keyboard: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><rect x="2" y="6" width="20" height="12" rx="2.5"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10"/></svg>',
};
const icon = (d) => ICONS[d.kind] || (d.kind === 'trackball' ? ICONS.mouse : ICONS.keyboard);

const PRESETS = [
  ['Middle click', ['BTN_MIDDLE']],
  ['Back', ['BTN_SIDE']],
  ['Forward', ['BTN_EXTRA']],
  ['Copy', ['KEY_LEFTCTRL', 'KEY_C']],
  ['Paste', ['KEY_LEFTCTRL', 'KEY_V']],
  ['Cut', ['KEY_LEFTCTRL', 'KEY_X']],
  ['Undo', ['KEY_LEFTCTRL', 'KEY_Z']],
  ['Redo', ['KEY_LEFTCTRL', 'KEY_LEFTSHIFT', 'KEY_Z']],
  ['Activities overview', ['KEY_LEFTMETA']],
  ['Workspace left', ['KEY_LEFTMETA', 'KEY_PAGEUP']],
  ['Workspace right', ['KEY_LEFTMETA', 'KEY_PAGEDOWN']],
  ['Switch application', ['KEY_LEFTALT', 'KEY_TAB']],
  ['Close window', ['KEY_LEFTALT', 'KEY_F4']],
  ['Zoom in', ['KEY_LEFTCTRL', 'KEY_EQUAL']],
  ['Zoom out', ['KEY_LEFTCTRL', 'KEY_MINUS']],
  ['Volume up', ['KEY_VOLUMEUP']],
  ['Volume down', ['KEY_VOLUMEDOWN']],
  ['Mute', ['KEY_MUTE']],
  ['Play / pause', ['KEY_PLAYPAUSE']],
  ['Next track', ['KEY_NEXTSONG']],
  ['Previous track', ['KEY_PREVIOUSSONG']],
  ['Screenshot', ['KEY_SYSRQ']],
  ['Lock screen', ['KEY_LEFTMETA', 'KEY_L']],
  ['Show applications', ['KEY_LEFTMETA', 'KEY_A']],
  ['Maximize window', ['KEY_LEFTMETA', 'KEY_UP']],
  ['Restore window', ['KEY_LEFTMETA', 'KEY_DOWN']],
  ['Snap window left', ['KEY_LEFTMETA', 'KEY_LEFT']],
  ['Snap window right', ['KEY_LEFTMETA', 'KEY_RIGHT']],
  ['Browser back', ['KEY_LEFTALT', 'KEY_LEFT']],
  ['Browser forward', ['KEY_LEFTALT', 'KEY_RIGHT']],
  ['New tab', ['KEY_LEFTCTRL', 'KEY_T']],
  ['Close tab', ['KEY_LEFTCTRL', 'KEY_W']],
  ['Reopen closed tab', ['KEY_LEFTCTRL', 'KEY_LEFTSHIFT', 'KEY_T']],
];
const preset = (name) => ({ type: 'keys', keys: PRESETS.find((p) => p[0] === name)[1] });
const DIRS = ['up', 'down', 'left', 'right', 'click'];
const pair = (l, r) => ({ left: preset(l), right: preset(r) });
const keyPair = (l, r) => ({ left: { type: 'keys', keys: l }, right: { type: 'keys', keys: r } });
// Thumb wheel modes. null = native horizontal scrolling.
const TW_PRESETS = [
  ['Horizontal scroll', null],
  ['Volume', pair('Volume down', 'Volume up')],
  ['Zoom', pair('Zoom out', 'Zoom in')],
  ['Switch tabs', keyPair(['KEY_LEFTCTRL', 'KEY_PAGEUP'], ['KEY_LEFTCTRL', 'KEY_PAGEDOWN'])],
  ['Switch workspaces', pair('Workspace left', 'Workspace right')],
];
const gset = (up, down, left, right, click) => ({ up: preset(up), down: preset(down), left: preset(left), right: preset(right), click: preset(click) });
// Ready-made gesture sets; anything else shows as Custom.
const GESTURE_SETS = [
  ['Desktop navigation', gset('Activities overview', 'Show applications', 'Workspace left', 'Workspace right', 'Activities overview')],
  ['Window snapping', gset('Maximize window', 'Restore window', 'Snap window left', 'Snap window right', 'Activities overview')],
  ['Media controls', gset('Volume up', 'Volume down', 'Previous track', 'Next track', 'Play / pause')],
  ['Browser', gset('New tab', 'Close tab', 'Browser back', 'Browser forward', 'Reopen closed tab')],
];
const GESTURE_DEFAULT = GESTURE_SETS[0][1];

let devices = [];
let config = { devices: {} };
let apps = { active: '', seen: [] };
let sel = null;
let tab = location.hash.slice(1) || null;
let profile = '';
let addingProfile = false;
const gsel = {}; // cid -> direction being edited in the gesture pad
let error = null;
let lastJson = '';
let pointerDown = false;
let adding = false; // "Add device" view open
let pairing = { state: 'idle' };
let receivers = [];
let perms = { denied: [], rules_outdated: false };
let pairTimer = null;

// ---------- data ----------

async function refresh(force) {
  try {
    const d = await rpc('devices');
    const p = await rpc('permissions').catch(() => perms);
    if (JSON.stringify(p) !== JSON.stringify(perms)) (perms = p), (lastJson = '');
    const j = JSON.stringify(d);
    const changed = j !== lastJson || error;
    if (error) await loadConfig(); // daemon came back: its config may differ
    error = null;
    devices = d;
    lastJson = j;
    if (force || (changed && !editing())) render();
  } catch (e) {
    if (error !== String(e)) {
      error = String(e);
      render();
    }
  }
}

async function loadConfig() {
  try {
    config = await rpc('config');
    apps = await rpc('apps');
  } catch (_) { /* refresh() shows the error */ }
}

// A device keeps its entry when it moves between receiver and Bluetooth: follow it by any of its paths.
const dev = () => {
  const d = devices.find((x) => x.id === sel || x.paths?.some((p) => p.id === sel));
  if (d) sel = d.id;
  return d;
};
let confirmRemove = null; // path id awaiting confirmation

function dc(d = dev()) {
  const c = (config.devices[d.name] ??= {});
  c.buttons ??= {};
  c.profiles ??= {};
  return c;
}

async function save(rerender = true) {
  const d = dev();
  try {
    await rpc('set_device_config', { name: d.name, config: dc(d) });
  } catch (e) {
    alertBanner(String(e));
  }
  if (rerender) render();
  setTimeout(() => refresh(), 500);
}

function alertBanner(msg) {
  const b = document.createElement('div');
  b.className = 'banner err';
  b.textContent = msg;
  $('#main').prepend(b);
  setTimeout(() => b.remove(), 5000);
}

function editing() {
  const a = document.activeElement;
  return pointerDown || (a && (a.classList.contains('rec') || a.type === 'text' || a.type === 'number'));
}

// ---------- actions (button mappings) ----------

const buttonMap = () => (profile ? (dc().profiles[profile] ??= {}) : dc().buttons);

function getAction(path) {
  const [cid, dir] = path.split('/');
  if (cid === 'tw') return dc().thumbwheel?.[dir];
  const a = dir ? gestureForEdit(cid) : buttonMap()[cid];
  return dir ? a?.gestures?.[dir] : a;
}

function setAction(path, a) {
  const [cid, dir] = path.split('/');
  const m = buttonMap();
  if (cid === 'tw') {
    const t = (dc().thumbwheel ??= {});
    if (a) t[dir] = a;
    else delete t[dir];
  } else if (dir) {
    if (a) m[cid].gestures[dir] = a;
    else delete m[cid].gestures[dir];
  } else if (a) m[cid] = a;
  else delete m[cid];
}

function kindOf(a, inGesture) {
  if (!a) return profile && !inGesture ? 'inherit' : inGesture ? 'none' : 'default';
  if (a.type === 'keys') {
    const i = PRESETS.findIndex((p) => p[1].join() === a.keys.join());
    return i >= 0 ? `preset:${i}` : 'keys';
  }
  return { toggle_smart_shift: 'smartshift' }[a.type] || a.type; // incl. 'swipe', 'pan', 'gesture'
}

function actionFor(kind) {
  if (kind.startsWith('preset:')) return { type: 'keys', keys: PRESETS[+kind.slice(7)][1] };
  return {
    inherit: null,
    none: null,
    default: { type: 'default' },
    disabled: { type: 'disabled' },
    keys: { type: 'keys', keys: [] },
    command: { type: 'command', command: '' },
    gesture: { type: 'gesture', gestures: structuredClone(GESTURE_DEFAULT) },
    dpi: { type: 'dpi', dpi: dev().dpi_list.find((v) => v >= 400) ?? dev().dpi_list[0] },
    smartshift: { type: 'toggle_smart_shift' },
    pan: { type: 'pan' },
    swipe: { type: 'swipe', fingers: 3, click: preset('Activities overview') },
  }[kind];
}

function actionSelect(path, a, { gesture, smartshift, inGesture, dpi }) {
  const k = kindOf(a, inGesture);
  const o = (v, label) => `<option value="${v}" ${v === k ? 'selected' : ''}>${esc(label)}</option>`;
  let h = `<select data-act="action" data-path="${path}" aria-label="Action">`;
  if (inGesture) h += o('none', 'Do nothing');
  else {
    if (profile) h += o('inherit', 'Same as all applications');
    h += o('default', 'Default') + o('disabled', 'Disabled');
  }
  h += '<optgroup label="Shortcuts">' + PRESETS.map((p, i) => o(`preset:${i}`, p[0])).join('') + '</optgroup>';
  h += '<optgroup label="Custom">' + o('keys', 'Keystroke…') + o('command', 'Run command…');
  if (gesture && !inGesture) {
    h += o('swipe', 'Touchpad swipe (follows the mouse)') + o('gesture', 'Gestures') + o('pan', 'Pan (hold and move to scroll)');
  }
  if (smartshift) h += o('smartshift', 'Toggle SmartShift');
  if (dpi && !inGesture) h += o('dpi', 'Precision mode (hold)');
  return h + '</optgroup></select>';
}

const keyLabel = (k) =>
  ({ KEY_LEFTCTRL: 'Ctrl', KEY_RIGHTCTRL: 'Ctrl', KEY_LEFTSHIFT: 'Shift', KEY_RIGHTSHIFT: 'Shift', KEY_LEFTALT: 'Alt', KEY_RIGHTALT: 'AltGr', KEY_LEFTMETA: 'Super' })[k] ||
  k.replace(/^(KEY|BTN)_/, '').toLowerCase().replace(/^./, (c) => c.toUpperCase());

function editor(path, a) {
  if (a?.type === 'keys' && kindOf(a) === 'keys') {
    const v = a.keys.map(keyLabel).join(' + ');
    return `<input class="rec" data-path="${path}" readonly value="${esc(v)}" placeholder="Click, then press keys" aria-label="Keystroke">
      <button class="btn" data-act="super" data-path="${path}" title="Add Super (GNOME intercepts it while recording)">+ Super</button>`;
  }
  if (a?.type === 'dpi') {
    const l = dev().dpi_list;
    return `<input type="number" data-act="dpi-held" data-path="${path}" min="${l[0]}" max="${l.at(-1)}" step="50" value="${a.dpi}" aria-label="DPI while held"> <span class="muted">DPI</span>`;
  }
  if (a?.type === 'command') {
    return `<input type="text" data-act="command" data-path="${path}" value="${esc(a.command)}" placeholder="e.g. gnome-calculator" aria-label="Command">`;
  }
  return '';
}

// JS KeyboardEvent.code -> evdev name
const CODE = {
  Escape: 'ESC', Backquote: 'GRAVE', Minus: 'MINUS', Equal: 'EQUAL', BracketLeft: 'LEFTBRACE', BracketRight: 'RIGHTBRACE',
  Backslash: 'BACKSLASH', Semicolon: 'SEMICOLON', Quote: 'APOSTROPHE', Comma: 'COMMA', Period: 'DOT', Slash: 'SLASH',
  ArrowLeft: 'LEFT', ArrowRight: 'RIGHT', ArrowUp: 'UP', ArrowDown: 'DOWN', PageUp: 'PAGEUP', PageDown: 'PAGEDOWN',
  PrintScreen: 'SYSRQ', ContextMenu: 'COMPOSE', CapsLock: 'CAPSLOCK', IntlBackslash: '102ND',
  ControlLeft: 'LEFTCTRL', ControlRight: 'RIGHTCTRL', ShiftLeft: 'LEFTSHIFT', ShiftRight: 'RIGHTSHIFT',
  AltLeft: 'LEFTALT', AltRight: 'RIGHTALT', MetaLeft: 'LEFTMETA', MetaRight: 'RIGHTMETA',
};
const evdevName = (code) =>
  'KEY_' + (CODE[code] || code.replace(/^Key|^Digit/, '').replace(/^Numpad/, 'KP').toUpperCase());

// ---------- rendering ----------

function battery(b) {
  if (!b) return '';
  const cls = b.percent <= 15 ? 'low' : b.percent <= 30 ? 'mid' : '';
  return `<span class="bat ${cls}" title="${b.charging ? 'Charging' : 'Battery'}"><i><span style="width:${Math.max(2, b.percent * 0.18)}px"></span></i>${b.percent}%${b.charging ? ' ⚡' : ''}</span>`;
}

function renderSide() {
  $('#devs').innerHTML = devices
    .map(
      (d) => `<button class="dev ${d.id === sel && !adding ? 'sel' : ''}" data-id="${esc(d.id)}">
        <span class="ico">${icon(d)}</span>
        <span><b>${esc(short(d.name))}</b><small><span class="dot ${d.online ? 'on' : ''}"></span>${d.online ? esc(d.transport) : 'Asleep'}${d.battery ? ' · ' + d.battery.percent + '%' : ''}</small></span>
      </button>`,
    )
    .join('');
  $('#add').classList.toggle('sel', adding);
  $('#status').textContent = error ? 'Daemon unreachable' : `clutchd connected · ${devices.filter((d) => d.online).length} online`;
}

function tabsFor(d) {
  const t = [];
  if (d.controls.some((c) => c.divertable)) t.push(['buttons', 'Buttons']);
  if (d.dpi_list.length || d.freespin != null || d.scroll_invert != null || d.thumbwheel_invert != null) t.push(['pointer', 'Point & scroll']);
  if (d.fn_swap != null || d.backlight != null) t.push(['keyboard', 'Keyboard']);
  if (d.host_count > 1) t.push(['hosts', 'Easy-Switch']);
  t.push(['device', 'Connections']);
  return t;
}

const TAB_ICONS = {
  buttons: '<svg viewBox="0 0 16 16"><rect x="4" y="1.5" width="8" height="13" rx="4"/><path d="M8 4.5v2"/></svg>',
  pointer: '<svg viewBox="0 0 16 16"><path d="M3 2l9.5 5-4 1.2L6.8 12.5z"/></svg>',
  keyboard: '<svg viewBox="0 0 16 16"><rect x="1.5" y="4" width="13" height="8.5" rx="2"/><path d="M4.5 7h.01M7 7h.01M9.5 7h.01M12 7h.01M5 10h6"/></svg>',
  device: '<svg viewBox="0 0 16 16"><path d="M6.5 9.5l3-3M7 4.5l1-1a2.5 2.5 0 013.5 3.5l-1 1M9 11.5l-1 1A2.5 2.5 0 014.5 9l1-1"/></svg>',
  hosts: '<svg viewBox="0 0 16 16"><rect x="1.5" y="2.5" width="13" height="8.5" rx="1.5"/><path d="M5.5 14h5M8 11v3"/></svg>',
};

function render() {
  const main = $('#main');
  $('#switcher').innerHTML = '';
  if (error) {
    renderSide();
    main.innerHTML = `<div class="empty"><div><h1>Can't reach clutchd</h1><p>${esc(error)}</p>
      <p>Start it with <code>systemctl --user start clutchd</code></p></div></div>`;
    return;
  }
  if (!dev()) sel = devices[0]?.id ?? null;
  renderSide();
  if (adding) {
    main.innerHTML = permBanner() + viewAdd();
    return;
  }
  const d = dev();
  if (!d) {
    main.innerHTML = `${permBanner()}<div class="empty"><div><h1>No devices found</h1><p>Turn on a wireless mouse or keyboard, or plug in its receiver.</p>
      <p><button class="btn sugg" data-pair="open">Add device</button></p></div></div>`;
    return;
  }
  const tabs = tabsFor(d);
  if (!tabs.some((t) => t[0] === tab)) tab = tabs[0]?.[0];
  const view = { buttons: viewButtons, pointer: viewPointer, keyboard: viewKeyboard, hosts: viewHosts, device: viewDevice }[tab];
  $('#switcher').innerHTML = tabs
    .map(([k, l]) => `<button data-tab="${k}" class="${k === tab ? 'sel' : ''}" aria-pressed="${k === tab}">${TAB_ICONS[k]}<span>${l}</span></button>`)
    .join('');
  main.innerHTML = `
    <div class="head">
      <div class="ico">${icon(d)}</div>
      <div><h1>${esc(short(d.name))}</h1><p>${d.online ? 'Connected via ' + esc(d.transport) : 'Asleep or out of range'}${d.firmware ? ' · ' + esc(d.firmware) : ''}</p></div>
      <div class="bat-wrap" style="margin-left:auto">${battery(d.battery)}</div>
    </div>
    ${permBanner()}
    ${d.online ? '' : '<div class="banner">This device is asleep. Changes are saved and applied when it wakes up.</div>'}
    ${view ? view(d) : ''}`;
}

const toggle = (act, on, extra = '') =>
  `<label class="switch"><input type="checkbox" data-act="${act}" ${on ? 'checked' : ''} ${extra}><span></span></label>`;
const row = (title, sub, control, cls = '') =>
  `<div class="row ${cls}"><div class="lbl"><b>${title}</b>${sub ? `<small>${sub}</small>` : ''}</div>${control}</div>`;

const ARROWS = {
  up: '<path d="M12 19V5M5 12l7-7 7 7"/>',
  down: '<path d="M12 5v14M5 12l7 7 7-7"/>',
  left: '<path d="M19 12H5M12 5l-7 7 7 7"/>',
  right: '<path d="M5 12h14M12 5l7 7-7 7"/>',
  click: '<rect x="7" y="3" width="10" height="18" rx="5"/><path d="M12 7v3"/>',
};
const DIR_LABEL = { up: 'Up', down: 'Down', left: 'Left', right: 'Right', click: 'Click' };

function actionLabel(a) {
  if (!a) return 'Do nothing';
  const k = kindOf(a, true);
  if (k.startsWith('preset:')) return PRESETS[+k.slice(7)][0];
  if (a.type === 'keys') return a.keys.length ? a.keys.map(keyLabel).join(' + ') : 'Keystroke (not set)';
  if (a.type === 'command') return a.command ? `Run ${a.command}` : 'Command (not set)';
  if (a.type === 'toggle_smart_shift') return 'Toggle SmartShift';
  if (a.type === 'swipe') return 'Touchpad swipe';
  return a.type;
}

// ---------- gestures ----------

// Action choices shown as chips, grouped by what they're for.
const GROUPS = [
  ['Desktop', ['Activities overview', 'Show applications', 'Workspace left', 'Workspace right', 'Switch application', 'Lock screen', 'Screenshot']],
  ['Windows', ['Maximize window', 'Restore window', 'Snap window left', 'Snap window right', 'Close window']],
  ['Media', ['Play / pause', 'Next track', 'Previous track', 'Volume up', 'Volume down', 'Mute']],
  ['Browser', ['Browser back', 'Browser forward', 'New tab', 'Close tab', 'Reopen closed tab', 'Zoom in', 'Zoom out']],
  ['Editing', ['Copy', 'Paste', 'Cut', 'Undo', 'Redo']],
];
const gtrig = {}; // device id -> chosen gesture trigger while gestures are off

// Gesture mapping in effect for a control (a profile inherits All applications).
const gestureOf = (cid) => buttonMap()[cid] ?? (profile ? dc().buttons[cid] : undefined);

// The mapping to edit; in a profile, copy the inherited one first.
function gestureForEdit(cid) {
  const m = buttonMap();
  if (!m[cid] && profile && dc().buttons[cid]) m[cid] = structuredClone(dc().buttons[cid]);
  return m[cid];
}

function chip(label, act, attrs, on) {
  return `<button class="chip ${on ? 'sel' : ''}" data-act="${act}" ${attrs} aria-pressed="${!!on}">${esc(label)}</button>`;
}

// Quick sets + direction pad + action picker for one gesture-mapped control.
function gestureBody(d, ctl, a) {
  const cid = ctl.cid;
  const sel = gsel[cid] ?? 'up';
  const set = GESTURE_SETS.findIndex((g) => same(g[1], a.gestures));
  const sets = GESTURE_SETS.map((g, i) => chip(g[0], 'gset', `data-path="${cid}" data-v="${i}"`, i === set)).join('');
  const tile = (dir) => {
    const g = a.gestures[dir];
    return `<button class="gtile g-${dir} ${dir === sel ? 'sel' : ''} ${g ? '' : 'empty'}" data-act="gdir" data-cid="${cid}" data-v="${dir}"
      aria-pressed="${dir === sel}" aria-label="${DIR_LABEL[dir]}: ${esc(actionLabel(g))}">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${ARROWS[dir]}</svg>
      <b>${DIR_LABEL[dir]}</b><small>${esc(actionLabel(g))}</small></button>`;
  };
  const g = a.gestures[sel];
  const k = kindOf(g, true);
  const pick = (label, v) => chip(label, 'gpick', `data-cid="${cid}" data-dir="${sel}" data-v="${v}"`, k === v);
  const groups = GROUPS.map(([name, items]) => `<div class="ggroup"><span>${name}</span><div class="chips">${items
    .map((n) => pick(n, `preset:${PRESETS.findIndex((p) => p[0] === n)}`)).join('')}</div></div>`).join('');
  const other = pick('Do nothing', 'none') + pick('Keystroke…', 'keys') + pick('Run command…', 'command') +
    (d.freespin != null ? pick('Toggle SmartShift', 'smartshift') : '');
  const how = sel === 'click' ? 'Press and release without moving the mouse' : `Hold the button, move the mouse ${sel}, release`;
  return `<div class="gsets"><span class="muted">Quick sets</span>${sets}${set < 0 ? '<span class="chip ghost">Custom</span>' : ''}</div>
    <div class="gpad">
      <div><div class="step">1 · Choose a direction</div><div class="gcross">${DIRS.map(tile).join('')}</div></div>
      <div class="gpick"><div class="step" style="margin:0">2 · Choose what it does</div>
        <div class="ghead"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${ARROWS[sel]}</svg>
          <div><b>${DIR_LABEL[sel]}: ${esc(actionLabel(g))}</b><small>${how}</small></div></div>
        ${groups}
        <div class="ggroup"><span>Other</span><div class="chips">${other}</div></div>
        ${k === 'keys' || k === 'command' ? `<div class="gcustom">${editor(`${cid}/${sel}`, g)}</div>` : ''}
      </div>
    </div>`;
}

const isGesture = (a) => a?.type === 'gesture' || a?.type === 'swipe';

const SWIPE_ART = `<svg class="sart" viewBox="0 0 300 150" aria-hidden="true">
  <g class="ws"><rect x="14" y="58" width="76" height="50" rx="8"/><rect x="112" y="52" width="76" height="62" rx="9" class="cur"/><rect x="210" y="58" width="76" height="50" rx="8"/></g>
  <g class="arr"><path d="M104 132h-34m8-7-8 7 8 7"/><path d="M196 132h34m-8-7 8 7-8 7"/><path d="M150 40V8m-7 8 7-8 7 8"/></g>
  <text x="150" y="146" text-anchor="middle">workspaces</text></svg>`;

// Touchpad-style swipe: the compositor animates; we just pick fingers, click, speed.
function swipeBody(d, ctl, a) {
  const cid = ctl.cid;
  const k = kindOf(a.click, true);
  const clicks = ['Activities overview', 'Show applications', 'Middle click', 'Play / pause', 'Lock screen']
    .map((n) => chip(n, 'sclick', `data-cid="${cid}" data-v="preset:${PRESETS.findIndex((p) => p[0] === n)}"`, k === `preset:${PRESETS.findIndex((p) => p[0] === n)}`))
    .join('') + chip('Do nothing', 'sclick', `data-cid="${cid}" data-v="none"`, k === 'none');
  const speed = config.swipe_speed ?? 0.6;
  return `<div class="swipe">
    <div class="sdemo">${SWIPE_ART}
      <ul>
        <li><b>← →</b> Slide between workspaces</li>
        <li><b>↑</b> Activities overview; keep going for the app grid</li>
        <li><b>↓</b> Back out of the overview</li>
        <li><b>Release</b> to settle: it finishes or springs back</li>
      </ul></div>
    <div class="list">
      ${row('Click without moving', '', `<div class="chips">${clicks}</div>`, 'col')}
      ${row('Fingers', 'GNOME uses 3. Pick 4 if an extension moved its gestures.',
        `<div class="seg">${[3, 4].map((n) => `<button data-act="sfing" data-cid="${cid}" data-v="${n}" class="${(a.fingers ?? 3) === n ? 'sel' : ''}">${n}</button>`).join('')}</div>`)}
      <div class="row col"><div class="lbl"><b>Sensitivity</b><small>How far the mouse travels per workspace</small></div>
        <div style="display:flex;align-items:center;gap:16px"><input type="range" data-act="sspeed" min="0.2" max="2" step="0.1" value="${speed}" aria-label="Swipe sensitivity"><span class="val" id="sspeed-val">${speed.toFixed(1)}×</span></div></div>
    </div>
  </div>`;
}

// The Gestures card: pick the trigger button, switch gestures on, edit them.
function gestureCard(d) {
  const capable = d.controls.filter((c) => c.divertable && c.gesture);
  if (!capable.length) return '';
  const active = capable.find((c) => isGesture(gestureOf(c.cid)));
  const trig = active ?? capable.find((c) => c.cid === gtrig[d.id]) ?? capable.find((c) => c.cid === 0xc3) ?? capable[0];
  const a = gestureOf(trig.cid);
  const on = isGesture(a);
  const opts = capable.map((c) => `<option value="${c.cid}" ${c.cid === trig.cid ? 'selected' : ''}>${esc(c.name)}</option>`).join('');
  const inherited = profile && on && !buttonMap()[trig.cid];
  return `<div class="card">
    <div class="ghero">
      <div class="lbl"><h3>Gestures</h3>
        <p>Hold <select data-act="gtrig" aria-label="Gesture trigger button">${opts}</select> and move the mouse to trigger an action.</p>
        ${inherited ? '<p class="muted">Same as All applications. Any change here creates an override for this app.</p>' : ''}</div>
      ${toggle('gon', on, `data-cid="${trig.cid}" aria-label="Use gestures"`)}
    </div>
    ${on ? `<div class="gmodes"><div class="seg" role="group" aria-label="Gesture style">
        <button data-act="gmode" data-cid="${trig.cid}" data-v="swipe" class="${a.type === 'swipe' ? 'sel' : ''}">Smooth swipe</button>
        <button data-act="gmode" data-cid="${trig.cid}" data-v="gesture" class="${a.type === 'gesture' ? 'sel' : ''}">Shortcuts</button></div>
        <span class="muted">${a.type === 'swipe' ? 'Workspaces and the overview follow the mouse, like a trackpad.' : 'Each direction runs an action when you release.'}</span></div>
      ${a.type === 'swipe' ? swipeBody(d, trig, a) : gestureBody(d, trig, a)}` : ''}
  </div>`;
}

function viewButtons(d) {
  const c = dc(d);
  const map = buttonMap();
  const names = Object.keys(c.profiles);
  let h = `<div class="profile">
    <select data-act="profile" aria-label="Application profile">
      <option value="">All applications</option>
      ${names.map((n) => `<option ${n === profile ? 'selected' : ''}>${esc(n)}</option>`).join('')}
    </select>
    ${profile ? '<button class="btn danger" data-act="del-profile">Remove profile</button>' : ''}
    ${addingProfile
      ? `<input type="text" id="newapp" list="seen" placeholder="Application id (window class)" aria-label="Application id">
         <datalist id="seen">${apps.seen.filter((a) => !names.includes(a)).map((a) => `<option>${esc(a)}</option>`).join('')}</datalist>
         <button class="btn" data-act="add-profile">Add</button>`
      : '<button class="btn" data-act="new-profile">+ App profile</button>'}
  </div>`;
  h += gestureCard(d);
  const capable = d.controls.filter((x) => x.divertable && x.gesture);
  const trigger = capable.find((x) => isGesture(gestureOf(x.cid)))?.cid;
  h += `<div class="card">${capable.length ? '<h2>Buttons</h2>' : ''}`;
  const smartshift = d.freespin != null;
  const dpi = d.dpi_list.length > 0;
  for (const ctl of d.controls.filter((x) => x.divertable)) {
    const a = map[ctl.cid];
    if (ctl.cid === trigger) {
      h += row(esc(ctl.name), '', `<span class="muted">${gestureOf(ctl.cid).type === 'swipe' ? 'Touchpad swipe' : 'Gestures'} (set up above)</span>`);
      continue;
    }
    h += row(esc(ctl.name), profile && !a ? 'Inherited' : '', editor(`${ctl.cid}`, a) + actionSelect(`${ctl.cid}`, a, { gesture: ctl.gesture, smartshift, dpi }));
    if (a?.type === 'gesture') h += `<div class="ginline">${gestureBody(d, ctl, a)}</div>`;
  }
  return h + '</div>';
}

function viewPointer(d) {
  const c = dc(d);
  let h = '';
  if (d.dpi_list.length) {
    const dpi = c.dpi ?? d.dpi ?? d.dpi_list[0];
    const idx = Math.max(0, d.dpi_list.findIndex((v) => v >= dpi));
    h += `<div class="card"><h2>Pointer speed</h2><div class="row col">
      <div style="display:flex;align-items:center;gap:16px">
        <input type="range" data-act="dpi" min="0" max="${d.dpi_list.length - 1}" value="${idx}" aria-label="Pointer speed">
        <span class="val" id="dpi-val">${d.dpi_list[idx]} DPI</span>
      </div>
      <div class="ticks"><span>${d.dpi_list[0]}</span><span>${d.dpi_list.at(-1)}</span></div>
    </div></div>`;
  }
  if (d.freespin != null || d.scroll_invert != null) {
    h += '<div class="card"><h2>Scroll wheel</h2>';
    if (d.freespin != null) {
      const free = c.freespin ?? d.freespin;
      const thr = c.smartshift ?? d.smartshift ?? 255;
      h += row('Wheel mode', 'Ratchet clicks, or spins freely',
        `<div class="seg"><button data-act="freespin" data-v="0" class="${free ? '' : 'sel'}">Ratchet</button><button data-act="freespin" data-v="1" class="${free ? 'sel' : ''}">Free-spin</button></div>`);
      h += row('SmartShift', 'Switch to free-spin automatically when you scroll fast', toggle('ss-on', thr < 255));
      if (thr < 255) {
        h += `<div class="row col"><div class="lbl"><b>SmartShift sensitivity</b><small>Lower switches sooner</small></div>
          <div style="display:flex;align-items:center;gap:16px"><input type="range" data-act="ss" min="1" max="50" value="${Math.min(thr, 50)}" aria-label="SmartShift sensitivity"><span class="val" id="ss-val">${thr}</span></div></div>`;
      }
    }
    if (d.scroll_invert != null) {
      h += row('Natural scrolling', 'Content follows your finger', toggle('scroll_invert', c.scroll_invert ?? d.scroll_invert));
      h += row('High-resolution scrolling', "Smoother scrolling. Needs the kernel's HID++ driver, or scrolling becomes very fast.", toggle('hires_scroll', c.hires_scroll ?? d.hires_scroll));
    }
    h += '</div>';
  }
  if (d.thumbwheel_invert != null) {
    const tw = c.thumbwheel ?? {};
    let k = TW_PRESETS.findIndex((p) => same(p[1] ?? {}, tw));
    if (k < 0) k = 'custom';
    const opts = TW_PRESETS.map((p, i) => `<option value="${i}" ${i === k ? 'selected' : ''}>${p[0]}</option>`).join('') +
      `<option value="custom" ${k === 'custom' ? 'selected' : ''}>Custom…</option>`;
    h += `<div class="card"><h2>Thumb wheel</h2>
      ${row('Action', 'What rolling the thumb wheel does', `<select data-act="tw" aria-label="Thumb wheel action">${opts}</select>`)}`;
    if (k === 'custom') {
      for (const dir of ['left', 'right']) {
        h += row(`Roll ${dir}`, '', editor(`tw/${dir}`, tw[dir]) + actionSelect(`tw/${dir}`, tw[dir], { inGesture: true }), 'sub');
      }
    }
    h += `${row('Invert direction', '', toggle('thumbwheel_invert', c.thumbwheel_invert ?? d.thumbwheel_invert))}</div>`;
  }
  return h;
}

function viewKeyboard(d) {
  const c = dc(d);
  let h = '<div class="card"><h2>Keyboard</h2>';
  if (d.fn_swap != null) {
    h += row('Standard function keys', 'Use F1–F12 without holding Fn; media keys need Fn', toggle('fn_swap', c.fn_swap ?? d.fn_swap));
  }
  if (d.backlight != null) {
    const mode = c.backlight ?? d.backlight;
    const seg = ['off', 'auto', 'manual'].map((m) => `<button data-act="backlight" data-v="${m}" class="${m === mode ? 'sel' : ''}">${m[0].toUpperCase() + m.slice(1)}</button>`).join('');
    h += row('Backlight', 'Automatic adjusts to ambient light', `<div class="seg">${seg}</div>`);
    if (mode === 'manual') {
      const max = Math.max(1, (d.backlight_levels ?? 9) - 1);
      const lvl = c.backlight_level ?? d.backlight_level ?? 4;
      h += `<div class="row col"><div class="lbl"><b>Brightness</b></div><div style="display:flex;align-items:center;gap:16px">
        <input type="range" data-act="backlight_level" min="0" max="${max}" value="${Math.min(lvl, max)}" aria-label="Backlight brightness"><span class="val" id="bl-val">${lvl}</span></div></div>`;
    }
  }
  return h + '</div>';
}

function viewHosts(d) {
  const hosts = Array.from({ length: d.host_count }, (_, i) =>
    `<button class="host ${i === d.current_host ? 'sel' : ''}" data-act="host" data-v="${i}" ${d.online ? '' : 'disabled'}>
      <b>${i + 1}</b>${i === d.current_host ? 'This computer' : 'Switch to channel'}</button>`).join('');
  return `<div class="card"><h2>Easy-Switch</h2><div class="hosts">${hosts}</div></div>
    <p class="muted">Switching moves the device to another paired computer; it disconnects from this one.</p>`;
}

// ---------- connections ----------

const PATH_LABEL = { Bolt: 'Bolt receiver', Unifying: 'Unifying receiver', Receiver: 'Receiver', Bluetooth: 'Bluetooth', USB: 'USB cable' };

function viewDevice(d) {
  const rows = d.paths
    .map((p) => {
      const label = PATH_LABEL[p.transport] ?? p.transport;
      if (confirmRemove === p.id) {
        return row(`Remove from ${label}?`, `${esc(short(d.name))} will need to be paired again to use this connection.`,
          `<button class="btn" data-rm="no">Cancel</button><button class="btn danger-fill" data-rm="yes" data-id="${esc(p.id)}">Remove</button>`, 'confirm');
      }
      const state = p.online ? '<span class="dot on"></span> Connected now' : '<span class="dot"></span> Not connected';
      const btn = p.transport === 'USB' ? '' : `<button class="btn danger" data-rm="ask" data-id="${esc(p.id)}">Remove</button>`;
      return row(label, `<span class="pstat">${state}${p.address ? ' · ' + esc(p.address.toUpperCase()) : ''}</span>`, btn);
    })
    .join('');
  const multi = d.paths.length > 1
    ? '<p class="hint">Paired more than once: Clutch treats these as one device, with the same settings on every connection.</p>'
    : '';
  const about = [['Serial number', d.unit_id], ['Firmware', d.firmware]].filter(([, v]) => v);
  return `<div class="card"><h2>Connections</h2>${multi}${rows}</div>
    ${about.length ? `<div class="card"><h2>About</h2>${about.map(([k, v]) => row(k, '', `<span class="muted">${esc(v)}</span>`)).join('')}</div>` : ''}
    <div class="card"><h2>Add a connection</h2>${row('Pair with another receiver or Bluetooth', 'Use the Easy-Switch button to keep several connections', '<button class="btn" data-pair="open">Add device…</button>')}</div>`;
}

document.addEventListener('click', async (e) => {
  const t = e.target.closest('[data-rm]');
  if (!t) return;
  if (t.dataset.rm === 'ask') confirmRemove = t.dataset.id;
  else if (t.dataset.rm === 'no') confirmRemove = null;
  else {
    t.disabled = true;
    try {
      await rpc('remove_device', { id: t.dataset.id });
    } catch (err) {
      alertBanner(String(err));
    }
    confirmRemove = null;
    await refresh(true);
    return;
  }
  render();
});

// ---------- adding devices ----------

function permBanner() {
  if (!perms.denied.length || !perms.rules_outdated) return '';
  return `<div class="banner perm"><span>Clutch needs permission to access <b>${esc(perms.denied.join(', '))}</b>.</span>
    <button class="btn sugg" data-pair="fix">Allow access</button></div>`;
}

const SV = 'fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"';
const PAIR_ICONS = {
  Bolt: `<svg viewBox="0 0 16 16" ${SV}><path d="M9 1.5L3.5 9H8l-1 5.5L12.5 7H8z"/></svg>`,
  Unifying: `<svg viewBox="0 0 16 16" ${SV}><rect x="5" y="1.5" width="6" height="9" rx="1.5"/><path d="M6.5 10.5v4h3v-4"/></svg>`,
  Bluetooth: `<svg viewBox="0 0 16 16" ${SV}><path d="M4.5 5l7 6-3.5 3V2l3.5 3-7 6"/></svg>`,
};

/** Bolt mice confirm pairing with a left/right click sequence (passkey in binary). */
const clickCode = (pk) => [...(+pk).toString(2).padStart(10, '0')].map((b) => (b === '1' ? 'Right' : 'Left'));

function viewAdd() {
  const p = pairing;
  const title = `<div class="head"><div class="ico"><svg viewBox="0 0 16 16" ${SV}><path d="M8 3v10M3 8h10"/></svg></div><div><h1>Add device</h1><p>Pair a new mouse or keyboard with a receiver or over Bluetooth.</p></div></div>`;
  if (p.state === 'idle') {
    const opts = receivers
      .map((r) => [r.node, r.kind, `${r.kind} receiver`, r.kind === 'Bolt' ? 'Devices with the Bolt logo' : 'Devices with the orange Unifying logo'])
      .concat([['', 'Bluetooth', 'Bluetooth', 'Directly to this computer, no receiver']]);
    return `${title}<div class="card"><h2>Connect with</h2><div class="ways">${opts
      .map(([node, kind, label, sub]) => `<button class="way" data-pair="start" data-node="${esc(node)}"><span class="ico">${PAIR_ICONS[kind] ?? PAIR_ICONS.Unifying}</span><b>${esc(label)}</b><small>${esc(sub)}</small></button>`)
      .join('')}</div></div>`;
  }
  let body = '';
  if (p.state === 'searching') {
    body = `<div class="pstate"><span class="spin"></span><div><b>Looking for devices…</b><p>${esc(p.message)}</p></div></div>`;
    if (p.via === 'Bluetooth') {
      const likely = p.found.filter((f) => f.likely);
      const other = p.found.filter((f) => !f.likely);
      const item = (f) => `<div class="row"><div class="lbl"><b>${esc(f.name)}</b><small>${esc(f.id)}</small></div><button class="btn sugg" data-pair="choose" data-id="${esc(f.id)}">Pair</button></div>`;
      body += likely.length ? likely.map(item).join('') : '<p class="hint">No compatible device in pairing mode yet.</p>';
      if (other.length) body += `<details><summary>Other devices (${other.length})</summary>${other.map(item).join('')}</details>`;
    }
  } else if (p.state === 'pairing') {
    body = `<div class="pstate"><span class="spin"></span><div><b>${esc(p.device || 'Device')}</b><p>${esc(p.message)}</p></div></div>`;
  } else if (p.state === 'passkey') {
    body = p.keyboard
      ? `<div class="pstate"><div><b>Type this code on ${esc(p.device || 'the keyboard')}, then press Enter</b>
          <div class="passkey">${esc(p.passkey)}</div></div></div>`
      : `<div class="pstate"><div><b>On ${esc(p.device || 'the mouse')}, click in this order, then press left and right together</b>
          <div class="clicks">${clickCode(p.passkey).map((c) => `<span class="${c.toLowerCase()}">${c}</span>`).join('')}</div></div></div>`;
  } else if (p.state === 'done') {
    body = `<div class="pstate ok"><span class="tick">✓</span><div><b>${esc(p.device)} is connected</b><p>You can set it up now.</p></div></div>`;
  } else if (p.state === 'failed') {
    body = `<div class="pstate bad"><span class="tick">!</span><div><b>Pairing didn't work</b><p>${esc(p.message)}</p></div></div>`;
  }
  const active = ['searching', 'pairing', 'passkey'].includes(p.state);
  const buttons = active
    ? '<button class="btn" data-pair="cancel">Cancel</button>'
    : p.state === 'done'
      ? '<button class="btn" data-pair="again">Add another</button><button class="btn sugg" data-pair="show">Set it up</button>'
      : '<button class="btn" data-pair="again">Back</button>';
  return `${title}<div class="card"><h2>${esc(p.via)}</h2>${body}<div class="actions">${buttons}</div></div>`;
}

async function pollPair() {
  try {
    pairing = await rpc('pair_status');
  } catch (_) { return; }
  if (!['searching', 'pairing', 'passkey'].includes(pairing.state)) {
    clearInterval(pairTimer);
    pairTimer = null;
    if (pairing.state === 'done') await refresh();
  }
  if (adding) render();
}

async function openAdd() {
  adding = true;
  receivers = await rpc('receivers').catch(() => []);
  pairing = await rpc('pair_status').catch(() => ({ state: 'idle' }));
  // Show the choices unless a pairing is still running (a fresh daemon reports state "").
  if (!['searching', 'pairing', 'passkey'].includes(pairing.state)) pairing = { state: 'idle' };
  render();
}

$('#add').addEventListener('click', openAdd);

document.addEventListener('click', async (e) => {
  const t = e.target.closest('[data-pair]');
  if (!t) return;
  try {
    switch (t.dataset.pair) {
      case 'open': return openAdd();
      case 'fix': t.disabled = true; return await rpc('fix_permissions');
      case 'start':
        await rpc('pair_start', t.dataset.node ? { node: t.dataset.node } : {});
        break;
      case 'choose': await rpc('pair_choose', { id: t.dataset.id }); break;
      case 'cancel': await rpc('pair_cancel'); break;
      case 'again':
        await rpc('pair_cancel'); // also ends a lingering Bluetooth scan
        pairing = { state: 'idle' };
        return render();
      case 'show': {
        const d = devices.find((x) => x.name === pairing.device);
        adding = false;
        if (d) sel = d.id;
        return render();
      }
    }
  } catch (err) {
    alertBanner(String(err));
  }
  await pollPair();
  if (!pairTimer && ['searching', 'pairing', 'passkey'].includes(pairing.state)) pairTimer = setInterval(pollPair, 1000);
});

// ---------- events ----------

$('#devs').addEventListener('click', (e) => {
  const b = e.target.closest('.dev');
  if (!b) return;
  sel = b.dataset.id;
  adding = false;
  profile = '';
  addingProfile = false;
  render();
});

const main = $('#main');
document.addEventListener('pointerdown', () => (pointerDown = true));
document.addEventListener('pointerup', () => (pointerDown = false));

main.addEventListener('click', async (e) => {
  const t = e.target.closest('[data-tab],[data-act]');
  if (!t) return;
  if (t.dataset.tab) {
    tab = t.dataset.tab;
    return render();
  }
  const c = dc();
  const v = t.dataset.v;
  switch (t.dataset.act) {
    case 'freespin': c.freespin = v === '1'; return save();
    case 'backlight': c.backlight = v; return save();
    case 'host':
      if (+v === dev().current_host) return;
      try { await rpc('set_host', { id: sel, host: +v }); } catch (err) { alertBanner(String(err)); }
      return setTimeout(() => refresh(true), 1500);
    case 'new-profile':
      apps = await rpc('apps').catch(() => apps);
      addingProfile = true;
      render();
      return $('#newapp')?.focus();
    case 'add-profile': {
      const name = $('#newapp').value.trim();
      if (!name) return;
      c.profiles[name] ??= {};
      profile = name;
      addingProfile = false;
      return save();
    }
    case 'del-profile':
      delete c.profiles[profile];
      profile = '';
      return save();
    case 'gdir':
      gsel[t.dataset.cid] = v;
      return render();
    case 'gmode':
      buttonMap()[t.dataset.cid] = actionFor(v);
      return save();
    case 'sclick': {
      const g = gestureForEdit(t.dataset.cid);
      if (v === 'none') delete g.click;
      else g.click = actionFor(v);
      return save();
    }
    case 'sfing':
      gestureForEdit(t.dataset.cid).fingers = +v;
      return save();
    case 'gset':
      gestureForEdit(t.dataset.path).gestures = structuredClone(GESTURE_SETS[+v][1]);
      return save();
    case 'gpick': {
      const g = gestureForEdit(t.dataset.cid);
      const cur = g.gestures[t.dataset.dir];
      if (v === kindOf(cur, true) && (v === 'keys' || v === 'command')) return; // keep what's typed
      const a = actionFor(v);
      if (a) g.gestures[t.dataset.dir] = a;
      else delete g.gestures[t.dataset.dir];
      return save();
    }
    case 'super': {
      const a = getAction(t.dataset.path);
      if (!a.keys.includes('KEY_LEFTMETA')) a.keys.unshift('KEY_LEFTMETA');
      return save();
    }
  }
});

main.addEventListener('keydown', (e) => {
  if (e.target.id === 'newapp' && e.key === 'Enter') return main.querySelector('[data-act=add-profile]').click();
  if (!e.target.classList.contains('rec')) return;
  if (e.key === 'Tab') return;
  e.preventDefault();
  const mods = [];
  if (e.ctrlKey) mods.push('KEY_LEFTCTRL');
  if (e.shiftKey) mods.push('KEY_LEFTSHIFT');
  if (e.altKey) mods.push('KEY_LEFTALT');
  if (e.metaKey) mods.push('KEY_LEFTMETA');
  const key = evdevName(e.code);
  const keys = mods.includes(key) ? mods : [...mods, key];
  e.target.value = keys.map(keyLabel).join(' + ');
  if (/^(Control|Shift|Alt|Meta)/.test(e.code)) return; // wait for the real key
  getAction(e.target.dataset.path).keys = keys;
  e.target.blur();
  save();
});

main.addEventListener('input', (e) => {
  const t = e.target;
  const d = dev();
  if (t.dataset.act === 'dpi') $('#dpi-val').textContent = `${d.dpi_list[+t.value]} DPI`;
  if (t.dataset.act === 'ss') $('#ss-val').textContent = t.value;
  if (t.dataset.act === 'sspeed') $('#sspeed-val').textContent = `${(+t.value).toFixed(1)}×`;
  if (t.dataset.act === 'backlight_level') $('#bl-val').textContent = t.value;
});

main.addEventListener('change', (e) => {
  const t = e.target;
  const c = dc();
  switch (t.dataset.act) {
    case 'dpi': c.dpi = dev().dpi_list[+t.value]; return save(false);
    case 'sspeed':
      config.swipe_speed = +t.value;
      return rpc('set_options', { swipe_speed: +t.value }).catch((err) => alertBanner(String(err)));
    case 'ss': c.smartshift = +t.value; return save(false);
    case 'ss-on': c.smartshift = t.checked ? 10 : 255; return save();
    case 'backlight_level': c.backlight_level = +t.value; return save(false);
    case 'scroll_invert':
    case 'hires_scroll':
    case 'thumbwheel_invert':
    case 'fn_swap':
      c[t.dataset.act] = t.checked;
      return save(false);
    case 'profile':
      profile = t.value;
      addingProfile = false;
      return render();
    case 'action':
      setAction(t.dataset.path, actionFor(t.value));
      return save();
    case 'command':
      getAction(t.dataset.path).command = t.value;
      return save(false);
    case 'gon': {
      const m = buttonMap();
      const cid = t.dataset.cid;
      if (t.checked) m[cid] = actionFor('swipe');
      else if (profile) m[cid] = { type: 'default' };
      else delete m[cid];
      return save();
    }
    case 'gtrig': {
      const m = buttonMap();
      const d = dev();
      const old = d.controls.find((c) => c.divertable && c.gesture && isGesture(gestureOf(c.cid)));
      gtrig[d.id] = +t.value;
      if (old && m[old.cid]) {
        m[t.value] = m[old.cid];
        delete m[old.cid];
        return save();
      }
      return render();
    }
    case 'tw': {
      const p = TW_PRESETS[+t.value];
      c.thumbwheel = t.value === 'custom' ? keyPair([], []) : structuredClone(p[1] ?? {});
      return save();
    }
    case 'dpi-held': {
      // Snap to a value the sensor supports.
      const l = dev().dpi_list;
      const v = l.reduce((best, x) => (Math.abs(x - +t.value) < Math.abs(best - +t.value) ? x : best), l[0]);
      getAction(t.dataset.path).dpi = v;
      return save();
    }
  }
});

$('#switcher').addEventListener('click', (e) => {
  const b = e.target.closest('[data-tab]');
  if (!b) return;
  tab = b.dataset.tab;
  render();
});

// ---------- window + desktop theme ----------

// GNOME accent colours (libadwaita palette).
const ACCENTS = {
  blue: '#3584e4', teal: '#2190a4', green: '#3a944a', yellow: '#c88800', orange: '#ed5b00',
  red: '#e62d42', pink: '#d56199', purple: '#9141ac', slate: '#6f8396',
};

async function applyTheme() {
  try {
    const t = await window.__TAURI__.core.invoke('desktop_theme');
    document.documentElement.dataset.scheme = t.dark ? 'dark' : 'light';
    const accent = ACCENTS[t.accent];
    if (accent) document.documentElement.style.setProperty('--accent', accent);
  } catch (_) { /* not on GNOME: CSS falls back to prefers-color-scheme */ }
}

if (window.__TAURI__) {
  const w = window.__TAURI__.window.getCurrentWindow();
  $('#wctl').addEventListener('click', (e) => {
    const b = e.target.closest('button');
    if (b) ({ min: () => w.minimize(), max: () => w.toggleMaximize(), close: () => w.close() })[b.dataset.w]();
  });
  const syncMax = async () => $('#win').classList.toggle('max', await w.isMaximized());
  w.onResized(syncMax);
  syncMax();
  applyTheme();
  window.addEventListener('focus', applyTheme);
} else {
  document.documentElement.classList.add('browser');
}

(async () => {
  await loadConfig();
  await refresh(true);
  setInterval(refresh, 3000);
  setInterval(() => rpc('apps').then((a) => (apps = a)).catch(() => {}), 15000);
})();
