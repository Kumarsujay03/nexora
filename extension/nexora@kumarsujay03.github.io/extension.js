// Nexora HUD (theme "Aurora"): top-bar memory telemetry for the nexora service.
// Reads $XDG_RUNTIME_DIR/nexora/state.json (written by the service on tmpfs);
// buttons run `nexora freeze|thaw|close|pause|resume`. Low load by design:
// nothing animates at rest, values ease only when they change while the menu is
// open, and the panel dot only breathes at warn level or above.

import GObject from 'gi://GObject';
import St from 'gi://St';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Clutter from 'gi://Clutter';
import Pango from 'gi://Pango';
import Cairo from 'cairo';
import Shell from 'gi://Shell';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import * as Config from 'resource:///org/gnome/shell/misc/config.js';

const CELLS = 20;          // boxes per gauge
const APP_CELLS = 12;      // boxes per app row
const PANEL_CELLS = 4;     // stacked boxes per gauge in the top-bar pill (a slim vertical meter)
const APP_ROWS = 6;
const EVENT_ROWS = 4;
const GIB = 1024 ** 3;
const MIB = 1024 ** 2;

// Two themes, both soft (nothing neon). Switch with the Theme button; the choice
// is kept in ~/.config/nexora/hud-theme.
//   aurora: deep slate, a load dial, boxes that go teal → sage → gold → rose
//   dusk:   Daylight's layout on dark charcoal: big number, 10-step capsule,
//           tangerine load with green / amber / red health
const PALETTES = {
    aurora: {
        name: 'Aurora', track: 'rgba(255,255,255,0.09)', low: '#5FB3A8', mid: '#9CC49A', warn: '#D9B562', crit: '#D9767F',
        swap: '#7FA0C9', app: '#5FB3A8', zoneWarn: 'rgba(255,255,255,0.09)', zoneCrit: 'rgba(255,255,255,0.09)',
    },
    dusk: {
        name: 'Dusk', track: 'rgba(255,255,255,0.09)', low: '#EE8A4E', mid: '#EE8A4E', warn: '#E2A646', crit: '#DE5F66',
        swap: '#8AA2DB', app: '#EE8A4E', zoneWarn: 'rgba(226,166,70,0.20)', zoneCrit: 'rgba(222,95,102,0.20)',
    },
};
let P = PALETTES.aurora;
const THEME_FILE = () => GLib.build_filenamev([GLib.get_user_config_dir(), 'nexora', 'hud-theme']);
const C = {get track() {
    return P.track;
}};

// Frosted glass behind the drop-down. If Blur my Shell already blurs menus we let it
// (it also rounds the blur to the corners); otherwise GNOME's own background blur.
// Either way the blur only exists while the drop-down is open.
function blurMyShellBlursMenus() {
    try {
        const ext = Main.extensionManager.lookup('blur-my-shell@aunetx');
        if (!ext || ext.state !== 1)
            return false;
        const src = Gio.SettingsSchemaSource.new_from_directory(
            ext.dir.get_child('schemas').get_path(), Gio.SettingsSchemaSource.get_default(), false);
        const schema = src.lookup('org.gnome.shell.extensions.blur-my-shell.popup', true);
        if (!schema)
            return false;
        const s = new Gio.Settings({settings_schema: schema});
        return s.get_boolean('blur') && s.get_boolean('blur-menus');
    } catch (_e) {
        return false;
    }
}

const DBUS_IFACE = `<node>
  <interface name="io.github.kumarsujay03.Nexora">
    <method name="Open"/>
  </interface>
</node>`;

// GNOME 48 replaced St.BoxLayout's `vertical` with `orientation`.
const SHELL_MAJOR = parseInt(Config.PACKAGE_VERSION.split('.')[0], 10);
const VERTICAL = SHELL_MAJOR >= 48 ? {orientation: Clutter.Orientation.VERTICAL} : {vertical: true};

const gib = b => (b / GIB).toFixed(1);
const human = b => (b >= GIB ? `${(b / GIB).toFixed(1)} G` : `${Math.round(b / MIB)} M`);
const hhmm = t => new Date(t * 1000).toTimeString().slice(0, 5);

// Colour of a lit box at a position along a gauge.
function auroraAt(pct, t) {
    if (pct >= t.act)
        return P.crit;
    if (pct >= t.warn)
        return P.warn;
    if (pct >= 55)
        return P.mid;
    return P.low;
}

// Colour of an unlit box: Dusk tints the warn and rescue zones so you can see them coming.
function zoneAt(pct, t) {
    if (pct > t.act)
        return P.zoneCrit;
    if (pct > t.warn)
        return P.zoneWarn;
    return P.track;
}

function label(text, style, props = {}) {
    return new St.Label({text, style_class: style, y_align: Clutter.ActorAlign.CENTER, ...props});
}

function hexRgb(h) {
    return [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255);
}

// A row of boxes that fill up: the "boxy" gauge. Each cell keeps its own colour
// (set once) and only toggles between on and off, so an update costs at most a
// few style changes; the CSS transition makes the change a soft 180 ms fade.
class Cells {
    constructor(n, colorFor, style = 'nx-cell', offFor = null, vertical = false) {
        this.actor = new St.BoxLayout({style_class: vertical ? 'nx-cells nx-vcells' : 'nx-cells', y_align: Clutter.ActorAlign.CENTER, ...(vertical ? VERTICAL : {})});
        this._cells = [];
        this._on = [];
        this._colorFor = colorFor;
        this._offFor = offFor;
        this._last = null;
        for (let i = 0; i < n; i++) {
            const c = new St.Widget({style_class: style, style: `background-color: ${C.track};`});
            // vertical meters fill from the bottom up
            if (vertical)
                this.actor.insert_child_at_index(c, 0);
            else
                this.actor.add_child(c);
            this._cells.push(c);
            this._on.push(null);
        }
    }

    // after a theme change: repaint with the new colours
    repaint() {
        this._on = this._on.map(() => null);
        if (this._last)
            this.set(...this._last);
    }

    set(pct, t) {
        this._last = [pct, t];
        const n = this._cells.length;
        const lit = Math.round(Math.max(0, Math.min(100, pct)) / 100 * n);
        this._cells.forEach((c, i) => {
            const pos = (i + 1) / n * 100;
            const color = i < lit ? this._colorFor(pos, t, pct) : (this._offFor ? this._offFor(pos, t) : P.track);
            if (this._on[i] !== color) {
                c.style = `background-color: ${color};`;
                this._on[i] = color;
            }
        });
    }
}

// The load dial: one Cairo arc, repainted only while its value eases.
const Dial = GObject.registerClass(
class Dial extends St.DrawingArea {
    _init() {
        super._init({style_class: 'nx-dial', width: 104, height: 104});
        this._t = {warn: 85, act: 92};
        this.adj = new St.Adjustment({lower: 0, upper: 100, value: 0, actor: this});
        this.adj.connect('notify::value', () => this.queue_repaint());
    }

    setValue(v, t) {
        this._t = t;
        if (Math.abs(this.adj.value - v) < 0.2)
            return;
        this.adj.ease(v, {duration: 400, mode: Clutter.AnimationMode.EASE_OUT_CUBIC});
    }

    vfunc_repaint() {
        const cr = this.get_context();
        const [w, h] = this.get_surface_size();
        const r = Math.min(w, h) / 2 - 7;
        const cx = w / 2, cy = h / 2;
        cr.setLineWidth(9);
        cr.setLineCap(Cairo.LineCap.ROUND);
        cr.setSourceRGBA(1, 1, 1, 0.09);
        cr.arc(cx, cy, r, 0, 2 * Math.PI);
        cr.stroke();
        const v = this.adj.value;
        if (v > 0.5) {
            const g = new Cairo.LinearGradient(0, 0, w, h);
            g.addColorStopRGB(0, ...hexRgb(P.low));
            g.addColorStopRGB(0.55, ...hexRgb(P.mid));
            g.addColorStopRGB(1, ...hexRgb(v >= this._t.warn ? P.crit : P.warn));
            cr.setSource(g);
            const a0 = -Math.PI / 2;
            cr.arc(cx, cy, r, a0, a0 + 2 * Math.PI * v / 100);
            cr.stroke();
        }
        cr.$dispose();
    }
});

const NexoraIndicator = GObject.registerClass(
class NexoraIndicator extends PanelMenu.Button {
    _init(ext) {
        super._init(0.5, 'Nexora', false);
        // GNOME paints its own hover/open highlight on panel buttons; the pill does it instead
        this.add_style_class_name('nx-button');
        this._ext = ext;
        this._state = null;
        this._statePath = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'nexora', 'state.json']);
        this._bin = GLib.build_filenamev([GLib.get_home_dir(), '.local', 'bin', 'nexora']);
        this._armed = new Map();
        this._breathing = false;

        // ---- panel pill: ● RAM ▮ 52%  SWP ▮ 18%  CPU ▮ 8% (each ▮ is a 5-step vertical meter)
        const pill = new St.BoxLayout({style_class: 'nx-pill', y_align: Clutter.ActorAlign.CENTER});
        // the Nexora mark; its colour shows the level (accent / amber / red)
        this._icon = Gio.icon_new_for_string(`${ext.path}/icons/nexora-symbolic.svg`);
        this._dot = new St.Icon({gicon: this._icon, style_class: 'nx-pill-icon', y_align: Clutter.ActorAlign.CENTER});
        this._pCells = new Cells(PANEL_CELLS, auroraAt, 'nx-pill-cell', null, true);
        this._pPct = label('--', 'nx-pill-pct');
        this._sCells = new Cells(PANEL_CELLS, () => P.swap, 'nx-pill-cell', null, true);
        this._sPct = label('--', 'nx-pill-pct');
        pill.add_child(this._dot);
        pill.add_child(label('RAM', 'nx-pill-key'));
        pill.add_child(this._pCells.actor);
        pill.add_child(this._pPct);
        pill.add_child(label('SWP', 'nx-pill-key nx-pill-key2'));
        pill.add_child(this._sCells.actor);
        pill.add_child(this._sPct);
        // CPU in the pill (hud_cpu in the config); boxes turn yellow / red at cpu_warn / cpu_crit
        this._cKey = label('CPU', 'nx-pill-key nx-pill-key2');
        this._cCells = new Cells(PANEL_CELLS, auroraAt, 'nx-pill-cell', null, true);
        this._cPct = label('--', 'nx-pill-pct');
        pill.add_child(this._cKey);
        pill.add_child(this._cCells.actor);
        pill.add_child(this._cPct);
        // a crowded panel squeezes its buttons; never let the pill's text turn into "R…"
        for (const l of pill.get_children())
            if (l instanceof St.Label)
                l.clutter_text.ellipsize = Pango.EllipsizeMode.NONE;
        this.add_child(pill);

        // ---- drop-down
        this.menu.actor.add_style_class_name('nx-menu');
        const item = new PopupMenu.PopupBaseMenuItem({reactive: false, can_focus: false, style_class: 'nx-item'});
        this._card = this._buildCard();
        item.add_child(this._card);
        this._pill = pill;
        let saved = 'aurora';
        try {
            const [ok, bytes] = GLib.file_get_contents(THEME_FILE());
            if (ok)
                saved = new TextDecoder().decode(bytes).trim();
        } catch (_e) {}
        this._setTheme(PALETTES[saved] ? saved : 'aurora', false);
        this.menu.addMenuItem(item);
        this.menu.connect('open-state-changed', (_m, open) => {
            if (open) {
                this._syncGlass();
                this._refresh();
            }
        });
    }

    _buildCard() {
        const card = new St.BoxLayout({...VERTICAL, style_class: 'nx-card', x_expand: true});

        // header
        const head = new St.BoxLayout({style_class: 'nx-head'});
        const logo = new St.Bin({style_class: 'nx-logo', y_align: Clutter.ActorAlign.CENTER});
        logo.set_child(new St.Icon({gicon: this._icon, style_class: 'nx-logo-icon', x_align: Clutter.ActorAlign.CENTER, y_align: Clutter.ActorAlign.CENTER}));
        head.add_child(logo);
        const titles = new St.BoxLayout({...VERTICAL, y_align: Clutter.ActorAlign.CENTER});
        titles.add_child(label('Nexora', 'nx-title'));
        titles.add_child(label('Memory guard', 'nx-subtitle'));
        head.add_child(titles);
        head.add_child(new St.Widget({x_expand: true}));
        this._chip = label('Offline', 'nx-chip');
        head.add_child(this._chip);
        card.add_child(head);

        // hero: dial + gauges
        const hero = new St.BoxLayout({style_class: 'nx-hero'});
        const dialBox = new St.Widget({layout_manager: new Clutter.BinLayout(), y_align: Clutter.ActorAlign.CENTER});
        this._dial = new Dial();
        dialBox.add_child(this._dial);
        const center = new St.BoxLayout({...VERTICAL, x_align: Clutter.ActorAlign.CENTER, y_align: Clutter.ActorAlign.CENTER});
        this._dialPct = label('--', 'nx-dial-pct', {x_align: Clutter.ActorAlign.CENTER});
        center.add_child(this._dialPct);
        center.add_child(label('load', 'nx-dial-cap', {x_align: Clutter.ActorAlign.CENTER}));
        dialBox.add_child(center);
        hero.add_child(dialBox);
        this._dialBox = dialBox;
        // Dusk hero: big number + 10-step capsule
        const big = new St.BoxLayout({...VERTICAL, style_class: 'nx-big', y_align: Clutter.ActorAlign.CENTER});
        const num = new St.BoxLayout({style_class: 'nx-big-num'});
        this._bigPct = label('--', 'nx-big-pct');
        num.add_child(this._bigPct);
        num.add_child(label('%', 'nx-big-unit', {y_align: Clutter.ActorAlign.END}));
        big.add_child(num);
        big.add_child(label('overall load', 'nx-dial-cap'));
        this._capsule = new Cells(10, auroraAt, 'nx-capsule-cell', zoneAt);
        big.add_child(this._capsule.actor);
        hero.add_child(big);
        this._bigBox = big;

        const gauges = new St.BoxLayout({...VERTICAL, style_class: 'nx-gauges', x_expand: true, y_align: Clutter.ActorAlign.CENTER});
        this._g = {};
        for (const [key, name, colorFor] of [
            ['ram', 'RAM', auroraAt],
            ['swap', 'Swap', () => P.swap],
            ['stall', 'Lag', auroraAt],
            ['cpu', 'CPU', auroraAt],
        ]) {
            const box = new St.BoxLayout({...VERTICAL, style_class: 'nx-gauge'});
            const top = new St.BoxLayout();
            top.add_child(label(name, 'nx-gauge-key'));
            top.add_child(new St.Widget({x_expand: true}));
            const val = label('', 'nx-gauge-val');
            top.add_child(val);
            box.add_child(top);
            const cells = new Cells(CELLS, colorFor, 'nx-cell', key === 'swap' ? null : zoneAt);
            box.add_child(cells.actor);
            gauges.add_child(box);
            this._g[key] = {cells, val};
        }
        hero.add_child(gauges);
        card.add_child(hero);

        // chips
        const chips = new St.BoxLayout({style_class: 'nx-chips'});
        this._zramChip = label('', 'nx-chip2');
        this._diskChip = label('', 'nx-chip2');
        this._focusChip = label('', 'nx-chip2');
        chips.add_child(this._zramChip);
        chips.add_child(this._diskChip);
        chips.add_child(this._focusChip);
        card.add_child(chips);

        // apps
        card.add_child(label('Top apps', 'nx-section'));
        this._apps = [];
        const list = new St.BoxLayout({...VERTICAL, style_class: 'nx-list'});
        for (let i = 0; i < APP_ROWS; i++) {
            let slot = null;
            const row = new St.BoxLayout({style_class: 'nx-row'});
            const avatar = new St.Bin({style_class: 'nx-avatar', y_align: Clutter.ActorAlign.CENTER});
            const ini = label('', 'nx-avatar-text', {x_align: Clutter.ActorAlign.CENTER});
            avatar.set_child(ini);
            const mid = new St.BoxLayout({...VERTICAL, style_class: 'nx-row-mid', x_expand: true, y_align: Clutter.ActorAlign.CENTER});
            const top = new St.BoxLayout({style_class: 'nx-row-top'});
            const name = label('', 'nx-row-name');
            name.clutter_text.ellipsize = Pango.EllipsizeMode.END;
            const tag = label('', 'nx-tag');
            const size = label('', 'nx-row-size');
            top.add_child(name);
            top.add_child(tag);
            top.add_child(new St.Widget({x_expand: true}));
            top.add_child(size);
            mid.add_child(top);
            const cells = new Cells(APP_CELLS, () => (slot && slot.app && slot.app.frozen ? '#93B4D6' : P.app), 'nx-app-cell');
            mid.add_child(cells.actor);
            const freeze = new St.Button({label: 'Freeze', style_class: 'nx-btn', can_focus: true, y_align: Clutter.ActorAlign.CENTER});
            const close = new St.Button({label: 'Close', style_class: 'nx-btn nx-btn-danger', can_focus: true, y_align: Clutter.ActorAlign.CENTER});
            row.add_child(avatar);
            row.add_child(mid);
            row.add_child(freeze);
            row.add_child(close);
            slot = {row, avatar, ini, name, tag, size, cells, freeze, close, app: null, frozen: null};
            freeze.connect('clicked', () => slot.app && this._run([slot.app.frozen ? 'thaw' : 'freeze', slot.app.key]));
            close.connect('clicked', () => this._confirmClose(slot));
            list.add_child(row);
            this._apps.push(slot);
        }
        card.add_child(list);

        // activity
        card.add_child(label('Activity', 'nx-section'));
        this._events = [];
        for (let i = 0; i < EVENT_ROWS; i++) {
            const row = new St.BoxLayout({style_class: 'nx-event'});
            const dot = new St.Widget({style_class: 'nx-event-dot', y_align: Clutter.ActorAlign.CENTER});
            const time = label('', 'nx-event-time');
            const text = label('', 'nx-event-text', {x_expand: true});
            text.clutter_text.ellipsize = Pango.EllipsizeMode.END;
            row.add_child(dot);
            row.add_child(time);
            row.add_child(text);
            card.add_child(row);
            this._events.push({row, dot, time, text});
        }

        // footer
        const foot = new St.BoxLayout({style_class: 'nx-foot'});
        this._pauseBtn = new St.Button({label: 'Pause 30 min', style_class: 'nx-btn nx-btn-wide', can_focus: true});
        this._pauseBtn.connect('clicked', () => {
            const paused = this._state && this._state.paused_until > Date.now() / 1000;
            this._run(paused ? ['resume'] : ['pause', '30m']);
        });
        const cfgBtn = new St.Button({label: 'Settings', style_class: 'nx-btn nx-btn-wide', can_focus: true});
        cfgBtn.connect('clicked', () => {
            this.menu.close();
            const p = GLib.build_filenamev([GLib.get_user_config_dir(), 'nexora', 'nexora.conf']);
            try {
                Gio.AppInfo.launch_default_for_uri(GLib.filename_to_uri(p, null), null);
            } catch (e) {
                logError(e, 'nexora: open config');
            }
        });
        this._themeBtn = new St.Button({label: 'Theme', style_class: 'nx-btn nx-btn-wide', can_focus: true});
        this._themeBtn.connect('clicked', () => this._setTheme(P === PALETTES.aurora ? 'dusk' : 'aurora', true));
        foot.add_child(this._pauseBtn);
        foot.add_child(cfgBtn);
        foot.add_child(this._themeBtn);
        foot.add_child(new St.Widget({x_expand: true}));
        this._stamp = label('', 'nx-stamp');
        foot.add_child(this._stamp);
        card.add_child(foot);
        return card;
    }

    _syncGlass() {
        const box = this.menu.box;
        const own = box.get_effect('nexora-glass');
        if (blurMyShellBlursMenus()) {
            if (own)
                box.remove_effect(own);
            return;
        }
        if (own)
            return;
        try {
            const fx = new Shell.BlurEffect({mode: Shell.BlurMode.BACKGROUND, brightness: 0.8});
            const scale = St.ThemeContext.get_for_stage(global.stage).scale_factor;
            if ('radius' in fx)
                fx.radius = 30 * scale;
            else
                fx.sigma = 15 * scale;
            box.add_effect_with_name('nexora-glass', fx);
        } catch (e) {
            logError(e, 'nexora: blur');
        }
    }

    _setTheme(key, save) {
        P = PALETTES[key];
        for (const a of [this.menu.actor, this._pill]) {
            a.remove_style_class_name('nx-aurora');
            a.remove_style_class_name('nx-dusk');
            a.add_style_class_name(`nx-${key}`);
        }
        this._dialBox.visible = key === 'aurora';
        this._bigBox.visible = key === 'dusk';
        this._themeBtn.label = `Theme: ${P.name}`;
        const all = [this._pCells, this._sCells, this._cCells, this._capsule, ...Object.values(this._g).map(g => g.cells), ...this._apps.map(a => a.cells)];
        all.forEach(c => c.repaint());
        this._dial.queue_repaint();
        if (save) {
            try {
                GLib.mkdir_with_parents(GLib.path_get_dirname(THEME_FILE()), 0o700);
                GLib.file_set_contents(THEME_FILE(), `${key}\n`);
            } catch (e) {
                logError(e, 'nexora: save theme');
            }
        }
    }

    // First click arms the button for 3 s, second click closes the app.
    _confirmClose(slot) {
        if (!slot.app)
            return;
        const key = slot.app.key;
        if (this._armed.has(key)) {
            GLib.source_remove(this._armed.get(key));
            this._armed.delete(key);
            this._run(['close', key, '--yes']);
            return;
        }
        slot.close.label = 'Sure?';
        slot.close.add_style_class_name('nx-armed');
        const id = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 3, () => {
            this._armed.delete(key);
            slot.close.label = 'Close';
            slot.close.remove_style_class_name('nx-armed');
            return GLib.SOURCE_REMOVE;
        });
        this._armed.set(key, id);
    }

    _run(args) {
        try {
            const p = Gio.Subprocess.new([this._bin, ...args],
                Gio.SubprocessFlags.STDOUT_SILENCE | Gio.SubprocessFlags.STDERR_SILENCE);
            p.wait_async(null, () => this._refresh());
        } catch (e) {
            logError(e, 'nexora: run');
        }
    }

    _refresh() {
        const file = Gio.File.new_for_path(this._statePath);
        file.load_contents_async(null, (f, res) => {
            if (this._gone)
                return;
            let s = null;
            try {
                const [, bytes] = f.load_contents_finish(res);
                s = JSON.parse(new TextDecoder().decode(bytes));
            } catch (_e) {
                s = null;
            }
            this._apply(s);
        });
    }

    _breathe(on) {
        if (on === this._breathing)
            return;
        this._breathing = on;
        this._dot.remove_all_transitions();
        if (on) {
            this._dot.ease({
                opacity: 110, duration: 1000, mode: Clutter.AnimationMode.EASE_IN_OUT_SINE,
                repeatCount: -1, autoReverse: true,
            });
        } else {
            this._dot.opacity = 255;
        }
    }

    _setLevel(actor, level) {
        for (const c of ['nx-ok', 'nx-warn', 'nx-crit', 'nx-off'])
            actor.remove_style_class_name(c);
        actor.add_style_class_name(level);
    }

    _apply(s) {
        const now = Date.now() / 1000;
        const offline = !s || now - s.ts > 15;
        this._state = s;
        if (offline) {
            this._pPct.text = 'off';
            this._sPct.text = '';
            this._pCells.set(0, {warn: 85, act: 92});
            this._sCells.set(0, {warn: 85, act: 92});
            this._cPct.text = '';
            this._cCells.set(0, {warn: 85, act: 92});
            this._setLevel(this._dot, 'nx-off');
            this._breathe(false);
            this._chip.text = 'Offline';
            this._setLevel(this._chip, 'nx-crit');
            if (!s)
                return;
        }
        const t = s.thresholds;
        const load = s.combined;
        const lvl = {ok: 'nx-ok', warn: 'nx-warn', act: 'nx-crit', rescue: 'nx-crit'}[s.level] ?? 'nx-ok';
        if (!offline) {
            this._pPct.text = `${Math.round(s.ram.pct)}%`;
            this._pCells.set(s.ram.pct, t);
            this._sPct.text = `${Math.round(s.swap.pct)}%`;
            this._sCells.set(s.swap.pct, t);
            const cpu = s.cpu ?? {pct: 0, level: 'ok', warn: 90, crit: 95, hud: false};
            const ct = {warn: cpu.warn, act: cpu.crit};
            for (const a of [this._cKey, this._cCells.actor, this._cPct])
                a.visible = !!cpu.hud;
            this._cPct.text = `${Math.round(cpu.pct)}%`;
            this._cCells.set(cpu.pct, ct);
            const rank = {'nx-ok': 0, 'nx-warn': 1, 'nx-crit': 2};
            const clvl = {ok: 'nx-ok', warn: 'nx-warn', crit: 'nx-crit'}[cpu.level] ?? 'nx-ok';
            const worst = rank[clvl] > rank[lvl] ? clvl : lvl;
            this._setLevel(this._dot, worst);
            this._breathe(worst !== 'nx-ok');
        }
        if (!this.menu.isOpen)
            return;

        // chip
        const paused = s.paused_until > now;
        if (!offline) {
            let chip = 'Armed';
            if (paused)
                chip = `Paused until ${hhmm(s.paused_until)}`;
            else if (s.mode === 'dry-run')
                chip = s.dry_run_until ? `Dry-run · until ${s.dry_run_until.slice(5).replace('-', '/')}` : 'Dry-run';
            else if (s.mode === 'notify')
                chip = 'Notify only';
            this._chip.text = chip;
            this._setLevel(this._chip, s.mode === 'armed' && !paused ? 'nx-ok' : 'nx-warn');
        }
        this._pauseBtn.label = paused ? 'Resume' : 'Pause 30 min';

        // hero
        this._dial.setValue(load, t);
        this._dialPct.text = `${Math.round(load)}%`;
        this._bigPct.text = `${Math.round(load)}`;
        this._capsule.set(load, t);
        this._g.ram.cells.set(s.ram.pct, t);
        this._g.ram.val.text = `${gib(s.ram.used)} / ${gib(s.ram.total)} G`;
        this._g.swap.cells.set(s.swap.pct, t);
        this._g.swap.val.text = `${gib(s.swap.used)} / ${gib(s.swap.total)} G`;
        // stall: 50 % of time stalled already freezes a desktop, so scale x2
        this._g.stall.cells.set(Math.min(100, s.psi.some * 2), {warn: 30, act: 50});
        // Lag = memory pressure: % of the last 10 s that apps waited for memory
        this._g.stall.val.text = `${s.psi.some.toFixed(1)} % waiting`;
        if (s.cpu) {
            this._g.cpu.cells.set(s.cpu.pct, {warn: s.cpu.warn, act: s.cpu.crit});
            this._g.cpu.val.text = `${s.cpu.pct.toFixed(0)} %` + (s.cpu.temp !== null ? ` · ${s.cpu.temp} °C` : '');
        }

        // chips
        if (s.zram && s.zram.orig > 64 * MIB && s.zram.used > 0)
            this._zramChip.text = `zram ${gib(s.zram.orig)} → ${gib(s.zram.used)} G · disk ${gib(s.swap.disk_used)} G`;
        else if (s.zram)
            this._zramChip.text = `zram ready · disk ${gib(s.swap.disk_used)} G`;
        else
            this._zramChip.text = `no zram · disk ${gib(s.swap.disk_used)} G`;
        this._diskChip.visible = !!s.squeeze;
        this._diskChip.text = s.squeezed > 16 * MIB ? `squeezed ${human(s.squeezed)}` : 'squeeze on';
        this._focusChip.text = s.sees_focus ? '● focus linked' : '○ focus lost: warn only';
        this._setLevel(this._focusChip, s.sees_focus ? 'nx-ok' : 'nx-warn');

        // apps
        const apps = (s.apps || []).filter(a => a.kind !== 'service')
            .sort((a, b) => (b.unattended > 0) - (a.unattended > 0))
            .slice(0, APP_ROWS);
        const max = Math.max(1, ...apps.map(a => a.ram + a.swap));
        this._apps.forEach((slot, i) => {
            const a = apps[i];
            slot.row.visible = !!a;
            if (!a)
                return;
            if (!slot.app || slot.app.key !== a.key) {
                slot.close.label = 'Close';
                slot.close.remove_style_class_name('nx-armed');
            }
            slot.app = a;
            const cost = a.ram + a.swap;
            slot.ini.text = (a.name[0] || '?').toUpperCase();
            slot.name.text = a.name;
            // a flagged app shows only its CPU, so the row has room for the tag
            slot.size.text = a.unattended > 0 ? `${Math.round(a.cpu)}% CPU` : (a.cpu >= 5 ? `${Math.round(a.cpu)}% CPU · ` : '') + human(cost);
            slot.cells.set(cost / max * 100, t);
            const manageable = a.kind === 'app' && !a.protected;
            slot.freeze.visible = manageable && (!a.focused || a.frozen);
            slot.freeze.label = a.frozen ? 'Wake' : 'Freeze';
            slot.close.visible = manageable;
            let tag = '', tagClass = '';
            if (a.unattended > 0) {
                tag = `Unused ${a.unattended} min`; tagClass = 'nx-tag-hog';
            } else if (a.frozen) {
                tag = 'Frozen'; tagClass = 'nx-tag-frozen';
            } else if (a.focused) {
                tag = a.protected ? 'In use · protected' : 'In use'; tagClass = 'nx-tag-ok';
            } else if (a.protected) {
                tag = 'Protected'; tagClass = 'nx-tag-ok';
            } else if (a.kind === 'terminal') {
                tag = 'Terminal'; tagClass = 'nx-tag-muted';
            }
            slot.tag.text = tag;
            slot.tag.visible = !!tag;
            if (a.unattended > 0)
                slot.row.add_style_class_name('nx-row-hog');
            else
                slot.row.remove_style_class_name('nx-row-hog');
            for (const c of ['nx-tag-frozen', 'nx-tag-ok', 'nx-tag-muted', 'nx-tag-hog'])
                slot.tag.remove_style_class_name(c);
            if (tagClass)
                slot.tag.add_style_class_name(tagClass);
            // freezing fades the row; waking brings it back (250 ms, only on change)
            if (slot.frozen !== a.frozen) {
                slot.frozen = a.frozen;
                slot.row.ease({opacity: a.frozen ? 158 : 255, duration: 250, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
                if (a.frozen)
                    slot.row.add_style_class_name('nx-row-frozen');
                else
                    slot.row.remove_style_class_name('nx-row-frozen');
            }
        });

        // activity
        const ev = s.events || [];
        this._events.forEach((r, i) => {
            const e = ev[i];
            r.row.visible = !!e || i === 0;
            r.time.text = e ? e.time : '';
            r.text.text = e ? e.text : 'Nothing has happened yet';
            const tx = e ? e.text : '';
            let lv = 'nx-ok';
            if (/froze|woke|frozen|squeezed/.test(tx))
                lv = 'nx-frozen';
            else if (/closed|critical|failed|rescue|cpu crit/.test(tx))
                lv = 'nx-crit';
            else if (/warning|act:|paused|dry-run|cpu warn|unattended/.test(tx))
                lv = 'nx-warn';
            for (const c of ['nx-ok', 'nx-warn', 'nx-crit', 'nx-frozen'])
                r.dot.remove_style_class_name(c);
            r.dot.add_style_class_name(lv);
        });
        this._stamp.text = offline ? 'No signal' : `Synced ${new Date(s.ts * 1000).toTimeString().slice(0, 8)}`;
    }

    destroy() {
        this._gone = true;
        this._dial.adj.remove_transition('value'); // an ease in flight would repaint a disposed dial
        this._dot.remove_all_transitions();
        for (const id of this._armed.values())
            GLib.source_remove(id);
        this._armed.clear();
        super.destroy();
    }
});

export default class NexoraExtension extends Extension {
    // Tell the service which window you are using, so it never freezes or closes it.
    _reportFocus() {
        const w = global.display.focus_window;
        const pid = w ? w.get_pid() : 0;
        const dir = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'nexora']);
        try {
            GLib.mkdir_with_parents(dir, 0o700);
            GLib.file_set_contents(GLib.build_filenamev([dir, 'focus']), `${pid}\n`);
        } catch (e) {
            logError(e, 'nexora: focus');
        }
        return pid;
    }

    _onFocus() {
        const pid = this._reportFocus();
        // Clicked a frozen app: wake it right away instead of waiting for the next tick.
        const st = this._indicator?._state;
        if (pid > 0 && st && (st.apps || []).some(a => a.frozen))
            this._indicator._run(['thaw', '--pid', `${pid}`]);
    }

    enable() {
        this._reportFocus();
        this._focusId = global.display.connect('notify::focus-window', () => this._onFocus());
        this._indicator = new NexoraIndicator(this);
        Main.panel.addToStatusArea(this.uuid, this._indicator, 0, 'right');
        this._indicator._refresh();
        // 3 s matches the service's tick; 1 s while the drop-down is open.
        this._tick = 0;
        this._timer = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
            this._tick++;
            if (this._indicator.menu.isOpen || this._tick % 3 === 0)
                this._indicator._refresh();
            if (this._tick % 5 === 0)
                this._reportFocus(); // heartbeat: the service only acts while this is fresh
            return GLib.SOURCE_CONTINUE;
        });
        this._dbus = Gio.DBusExportedObject.wrapJSObject(DBUS_IFACE, {
            Open: () => this._indicator?.menu.open(),
        });
        this._dbus.export(Gio.DBus.session, '/io/github/kumarsujay03/Nexora');
    }

    disable() {
        if (this._focusId) {
            global.display.disconnect(this._focusId);
            this._focusId = 0;
        }
        if (this._timer) {
            GLib.source_remove(this._timer);
            this._timer = 0;
        }
        this._dbus?.unexport();
        this._dbus = null;
        this._indicator?.destroy();
        this._indicator = null;
    }
}
