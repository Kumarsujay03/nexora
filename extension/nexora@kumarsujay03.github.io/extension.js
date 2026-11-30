// Nexora HUD: top-bar memory telemetry for the nexora service.
// Reads $XDG_RUNTIME_DIR/nexora/state.json (written by the service on tmpfs);
// buttons run `nexora free|close|pause|resume`. Nothing heavy runs in the shell.

import GObject from 'gi://GObject';
import St from 'gi://St';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Clutter from 'gi://Clutter';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import * as Config from 'resource:///org/gnome/shell/misc/config.js';

const SEGMENTS = 22;
const APP_ROWS = 6;
const EVENT_ROWS = 4;
const GIB = 1024 ** 3;
const MIB = 1024 ** 2;

const DBUS_IFACE = `<node>
  <interface name="io.github.kumarsujay03.Nexora">
    <method name="Open"/>
  </interface>
</node>`;

// GNOME 48 replaced St.BoxLayout's `vertical` with `orientation`.
const SHELL_MAJOR = parseInt(Config.PACKAGE_VERSION.split('.')[0], 10);
const VERTICAL = SHELL_MAJOR >= 48 ? {orientation: Clutter.Orientation.VERTICAL} : {vertical: true};

function gib(b) {
    return (b / GIB).toFixed(1);
}

function human(b) {
    return b >= GIB ? `${(b / GIB).toFixed(1)}G` : `${Math.round(b / MIB)}M`;
}

function tone(pct, t) {
    if (pct >= t.act)
        return 'crit';
    if (pct >= t.warn)
        return 'warn';
    return 'ok';
}

function label(text, style) {
    return new St.Label({text, style_class: style, y_align: Clutter.ActorAlign.CENTER});
}

// A row of small cells, like a HUD level meter.
class SegBar {
    constructor(cells, style = 'nx-seg') {
        this.actor = new St.BoxLayout({style_class: 'nx-segbar', y_align: Clutter.ActorAlign.CENTER});
        this._cells = [];
        this._state = [];
        for (let i = 0; i < cells; i++) {
            const c = new St.Widget({style_class: `${style} off`});
            this.actor.add_child(c);
            this._cells.push(c);
            this._state.push('off');
        }
    }

    set(pct, t) {
        const on = Math.round(Math.max(0, Math.min(100, pct)) / 100 * this._cells.length);
        const cls = tone(pct, t);
        this._cells.forEach((c, i) => {
            const want = i < on ? cls : 'off';
            if (this._state[i] !== want) {
                c.remove_style_class_name(this._state[i]);
                c.add_style_class_name(want);
                this._state[i] = want;
            }
        });
    }
}

// Thin fill bar (used in the panel and the app list).
class Fill {
    constructor(width, height, style) {
        this._w = width;
        this.actor = new St.Widget({style_class: `${style}-track`, width, height,
            y_align: Clutter.ActorAlign.CENTER});
        this._fill = new St.Widget({style_class: `${style}-fill`, width: 0, height});
        this.actor.add_child(this._fill);
        this._tone = '';
    }

    set(pct, toneName = 'ok') {
        this._fill.width = Math.round(Math.max(0, Math.min(100, pct)) / 100 * this._w);
        if (this._tone !== toneName) {
            if (this._tone)
                this._fill.remove_style_class_name(this._tone);
            this._fill.add_style_class_name(toneName);
            this._tone = toneName;
        }
    }
}

const NexoraIndicator = GObject.registerClass(
class NexoraIndicator extends PanelMenu.Button {
    _init(ext) {
        super._init(0.5, 'Nexora HUD', false);
        this._ext = ext;
        this._state = null;
        this._statePath = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'nexora', 'state.json']);
        this._bin = GLib.build_filenamev([GLib.get_home_dir(), '.local', 'bin', 'nexora']);
        this._armed = new Map();

        // ---- panel: ◈ [ram bar / swap bar] 62%
        const box = new St.BoxLayout({style_class: 'nx-panel'});
        this._glyph = label('◈', 'nx-panel-glyph');
        const bars = new St.BoxLayout({...VERTICAL, style_class: 'nx-panel-bars', y_align: Clutter.ActorAlign.CENTER});
        this._pRam = new Fill(26, 3, 'nx-mini');
        this._pSwap = new Fill(26, 3, 'nx-mini');
        bars.add_child(this._pRam.actor);
        bars.add_child(this._pSwap.actor);
        this._pPct = label('--', 'nx-panel-pct');
        box.add_child(this._glyph);
        box.add_child(bars);
        box.add_child(this._pPct);
        this.add_child(box);

        // ---- drop-down HUD
        this.menu.actor.add_style_class_name('nx-menu');
        const item = new PopupMenu.PopupBaseMenuItem({reactive: false, can_focus: false, style_class: 'nx-item'});
        item.add_child(this._buildHud());
        this.menu.addMenuItem(item);

        this.menu.connect('open-state-changed', (_m, open) => {
            if (open)
                this._refresh();
        });
    }

    _buildHud() {
        const frame = new St.Widget({layout_manager: new Clutter.BinLayout(), style_class: 'nx-frame'});
        const hud = new St.BoxLayout({...VERTICAL, style_class: 'nx-hud', x_expand: true});
        frame.add_child(hud);
        for (const [x, y, c] of [['START', 'START', 'tl'], ['END', 'START', 'tr'],
            ['START', 'END', 'bl'], ['END', 'END', 'br']]) {
            frame.add_child(new St.Widget({
                style_class: `nx-corner ${c}`,
                x_align: Clutter.ActorAlign[x], y_align: Clutter.ActorAlign[y],
                x_expand: true, y_expand: true,
            }));
        }

        // header
        const head = new St.BoxLayout({style_class: 'nx-head'});
        head.add_child(label('NEXORA', 'nx-title'));
        head.add_child(label('// MEMORY TELEMETRY', 'nx-sub'));
        head.add_child(new St.Widget({x_expand: true}));
        this._chip = label('OFFLINE', 'nx-chip');
        head.add_child(this._chip);
        hud.add_child(head);
        hud.add_child(new St.Widget({style_class: 'nx-rule'}));

        // gauges
        this._gauges = {};
        for (const [key, name] of [['ram', 'RAM'], ['swap', 'SWAP'], ['load', 'LOAD'], ['stall', 'STALL']]) {
            const row = new St.BoxLayout({style_class: 'nx-row'});
            row.add_child(label(name, 'nx-key'));
            const bar = new SegBar(SEGMENTS);
            row.add_child(bar.actor);
            const val = label('', 'nx-val');
            row.add_child(val);
            hud.add_child(row);
            this._gauges[key] = {bar, val};
        }
        this._detail = label('', 'nx-detail');
        hud.add_child(this._detail);
        this._levelLine = label('', 'nx-detail');
        hud.add_child(this._levelLine);

        // apps
        hud.add_child(this._section('PROCESSES // TOP CONSUMERS'));
        this._apps = [];
        for (let i = 0; i < APP_ROWS; i++) {
            const row = new St.BoxLayout({style_class: 'nx-app'});
            const name = label('', 'nx-app-name');
            const fill = new Fill(96, 4, 'nx-appbar');
            const size = label('', 'nx-app-size');
            const tabs = new St.Button({label: 'FREEZE', style_class: 'nx-btn', can_focus: true});
            const kill = new St.Button({label: 'CLOSE', style_class: 'nx-btn danger', can_focus: true});
            const tag = label('', 'nx-tag');
            row.add_child(name);
            row.add_child(fill.actor);
            row.add_child(size);
            row.add_child(new St.Widget({x_expand: true}));
            row.add_child(tag);
            row.add_child(tabs);
            row.add_child(kill);
            const slot = {row, name, fill, size, tabs, kill, tag, app: null};
            tabs.connect('clicked', () => slot.app && this._run([slot.app.frozen ? 'thaw' : 'freeze', slot.app.key]));
            kill.connect('clicked', () => this._confirmClose(slot));
            hud.add_child(row);
            this._apps.push(slot);
        }

        // events
        hud.add_child(this._section('EVENT LOG'));
        this._events = [];
        for (let i = 0; i < EVENT_ROWS; i++) {
            const l = label('', 'nx-event');
            l.clutter_text.ellipsize = 3; // PANGO_ELLIPSIZE_END
            hud.add_child(l);
            this._events.push(l);
        }

        // footer
        hud.add_child(new St.Widget({style_class: 'nx-rule'}));
        const foot = new St.BoxLayout({style_class: 'nx-foot'});
        this._pauseBtn = new St.Button({label: 'PAUSE 30M', style_class: 'nx-btn wide', can_focus: true});
        this._pauseBtn.connect('clicked', () => {
            const paused = this._state && this._state.paused_until > Date.now() / 1000;
            this._run(paused ? ['resume'] : ['pause', '30m']);
        });
        const cfgBtn = new St.Button({label: 'CONFIG', style_class: 'nx-btn wide', can_focus: true});
        cfgBtn.connect('clicked', () => {
            this.menu.close();
            const p = GLib.build_filenamev([GLib.get_user_config_dir(), 'nexora', 'nexora.conf']);
            try {
                Gio.AppInfo.launch_default_for_uri(GLib.filename_to_uri(p, null), null);
            } catch (e) {
                logError(e, 'nexora: open config');
            }
        });
        foot.add_child(this._pauseBtn);
        foot.add_child(cfgBtn);
        foot.add_child(new St.Widget({x_expand: true}));
        this._stamp = label('', 'nx-stamp');
        foot.add_child(this._stamp);
        hud.add_child(foot);
        return frame;
    }

    _section(text) {
        const b = new St.BoxLayout({style_class: 'nx-section'});
        b.add_child(label('▸ ' + text, 'nx-section-text'));
        b.add_child(new St.Widget({style_class: 'nx-section-line', x_expand: true, y_align: Clutter.ActorAlign.CENTER}));
        return b;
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
        slot.kill.label = 'SURE?';
        slot.kill.add_style_class_name('armed');
        const id = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 3, () => {
            this._armed.delete(key);
            if (slot.app && slot.app.key === key) {
                slot.kill.label = 'CLOSE';
                slot.kill.remove_style_class_name('armed');
            }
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

    _apply(s) {
        const now = Date.now() / 1000;
        const offline = !s || now - s.ts > 15;
        this._state = s;
        this.remove_style_class_name('nx-alert');
        if (offline) {
            this._pPct.text = 'OFF';
            this._pRam.set(0);
            this._pSwap.set(0);
            this._chip.text = 'OFFLINE';
            this._setChipTone('crit');
            if (!s)
                return;
        }
        const t = s.thresholds;
        const ramPct = s.ram.pct;
        const swapPct = s.swap.pct;
        const load = s.combined;
        if (!offline) {
            this._pPct.text = `${Math.round(ramPct)}%`;
            this._pRam.set(ramPct, tone(load, t));
            this._pSwap.set(swapPct, tone(load, t));
            for (const c of ['ok', 'warn', 'crit'])
                this._pPct.remove_style_class_name(c);
            this._pPct.add_style_class_name(tone(load, t));
            if (s.level === 'act' || s.level === 'rescue')
                this.add_style_class_name('nx-alert');
        }
        if (!this.menu.isOpen)
            return;

        // chip
        const paused = s.paused_until > now;
        if (!offline) {
            let chip = s.mode.toUpperCase();
            if (paused)
                chip = `PAUSED ${new Date(s.paused_until * 1000).toTimeString().slice(0, 5)}`;
            else if (s.mode === 'dry-run' && s.dry_run_until)
                chip = `DRY-RUN → ${s.dry_run_until.slice(5)}`;
            this._chip.text = chip;
            this._setChipTone(s.mode === 'armed' && !paused ? 'ok' : 'warn');
        }
        this._pauseBtn.label = paused ? 'RESUME' : 'PAUSE 30M';

        // gauges
        const g = this._gauges;
        g.ram.bar.set(ramPct, t);
        g.ram.val.text = `${ramPct.toFixed(0).padStart(3)}%  ${gib(s.ram.used)}/${gib(s.ram.total)}G`;
        g.swap.bar.set(swapPct, t);
        g.swap.val.text = `${swapPct.toFixed(0).padStart(3)}%  ${gib(s.swap.used)}/${gib(s.swap.total)}G`;
        g.load.bar.set(load, t);
        g.load.val.text = `${load.toFixed(0).padStart(3)}%  ${t.warn}·${t.act}·${t.rescue}`;
        g.stall.bar.set(Math.min(100, s.psi.some * 2), {warn: 30, act: 50});
        g.stall.val.text = `${s.psi.some.toFixed(1).padStart(4)}%  full ${s.psi.full.toFixed(1)}`;

        if (s.zram && s.zram.orig > 67108864 && s.zram.used > 0) {
            const r = (s.zram.orig / s.zram.used).toFixed(1);
            this._detail.text = `ZRAM ${gib(s.swap.zram_used)}/${gib(s.swap.zram_total)}G  ` +
                `${gib(s.zram.orig)}G→${gib(s.zram.used)}G ×${r}   DISK ${gib(s.swap.disk_used)}/${gib(s.swap.disk_total)}G`;
        } else if (s.zram) {
            this._detail.text = `ZRAM ${gib(s.swap.zram_total)}G ready · idle   DISK ${gib(s.swap.disk_used)}/${gib(s.swap.disk_total)}G`;
        } else {
            this._detail.text = `ZRAM not active   DISK ${gib(s.swap.disk_used)}/${gib(s.swap.disk_total)}G`;
        }
        const lv = {ok: 'NOMINAL', warn: 'WARN', act: 'ACT', rescue: 'RESCUE'}[s.level] ?? s.level;
        this._levelLine.text = `LEVEL ${lv}   ${s.sees_focus ? 'FOCUS LINK OK' : 'FOCUS LINK LOST: WARN-ONLY'}`;

        // apps
        const apps = (s.apps || []).filter(a => a.kind !== 'service').slice(0, APP_ROWS);
        const max = Math.max(1, ...apps.map(a => a.ram + a.swap));
        this._apps.forEach((slot, i) => {
            const a = apps[i];
            slot.row.visible = !!a;
            if (!a)
                return;
            if (!slot.app || slot.app.key !== a.key) {
                slot.kill.label = 'CLOSE';
                slot.kill.remove_style_class_name('armed');
            }
            slot.app = a;
            const cost = a.ram + a.swap;
            slot.name.text = a.name.length > 14 ? a.name.slice(0, 13) + '…' : a.name;
            slot.size.text = human(cost);
            const manageable = a.kind === 'app' && !a.protected;
            slot.tabs.visible = manageable && (!a.focused || a.frozen);
            slot.tabs.label = a.frozen ? 'WAKE' : 'FREEZE';
            slot.kill.visible = manageable;
            slot.tag.text = a.frozen ? 'FROZEN' : a.focused ? 'IN USE' : a.protected ? 'SHIELD' : a.kind === 'terminal' ? 'TERM' : '';
            for (const c of ['frozen', 'focus'])
                slot.tag.remove_style_class_name(c);
            if (a.frozen)
                slot.tag.add_style_class_name('frozen');
            else if (a.focused)
                slot.tag.add_style_class_name('focus');
            slot.fill.set(cost / max * 100, a.frozen ? 'frozen' : a.protected ? 'dim' : 'ok');
        });

        // events
        const ev = s.events || [];
        this._events.forEach((l, i) => {
            const e = ev[i];
            l.text = e ? `${e.time}  ${e.text}` : (i === 0 ? '--:--  no actions yet' : '');
        });
        this._stamp.text = offline ? 'SIGNAL LOST' : `SYNC ${new Date(s.ts * 1000).toTimeString().slice(0, 8)}`;
    }

    _setChipTone(t) {
        for (const c of ['ok', 'warn', 'crit'])
            this._chip.remove_style_class_name(c);
        this._chip.add_style_class_name(t);
    }

    destroy() {
        this._gone = true;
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
        // 3 s matches the service's tick; 1 s while the HUD is open.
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
