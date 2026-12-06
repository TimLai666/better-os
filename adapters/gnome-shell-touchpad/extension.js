/*
 * Better Touchpad's GNOME Shell adapter.
 *
 * ── The exception this file exists under ────────────────────────────────────
 *
 * Better OS is a Rust-only project. ADR 0012 asked for one bounded exception to
 * that rule, and the project owner granted it on 2026-08-31. This file is the
 * whole of the exception, and the bounds are:
 *
 *   - it bridges typed events and typed actions, and nothing else;
 *   - it contains no threshold, no cooldown, no cancellation rule, no
 *     configuration, and no gesture decision of any kind. Every one of those
 *     lives in `crates/touchpad-gestures`, tested by replay;
 *   - it performs no action GNOME Shell does not already expose, and it
 *     executes nothing: there is no spawn, no shell string, and no free-text
 *     argument on any method here;
 *   - it decides nothing about which gesture means what. It reports what the
 *     compositor saw and does what it is told.
 *
 * ADR 0015 widened the first bound by one value: each gesture signal carries
 * the device node of the device that produced the event, read from the event
 * and copied unchanged. Nothing else about a device is read, nothing is
 * computed from the node, and nothing about any device is kept.
 *
 * Turning GNOME's own swipe trackers off follows the relay rule ADR 0018 set
 * for the shared adapter, extended here by ADR 0035 (proposed): it holds only
 * while the Rust counterpart, the gesture service, owns
 * org.betteros.TouchpadGestures1, and only that name's current owner may ask
 * for it, accepted only when its process runs the packaged
 * /usr/bin/better-touchpad-gestured. The moment the name loses its owner (the
 * service stopped, crashed, or the session is ending) GNOME's trackers are put
 * back. Nothing here judges whether to suppress; the watch only makes sure a
 * request never outlives the process that made it (ticket 131).
 *
 * GNOME's own code turns the workspace tracker back on after every animated
 * workspace switch and when the overview hides, so a suppression does not
 * hold for long; ADR 0035 records that limit. This file does not fight it.
 *
 * If this file grows a decision, the exception has been abused. The right
 * answer is to move the decision back into Rust, not to widen the exception.
 *
 * ── What it cannot do ───────────────────────────────────────────────────────
 *
 * Clutter's touchpad gesture events carry a contact count and nothing about
 * which contact is which, so a thumb is invisible here. `Capabilities` says so,
 * and the Rust side treats thumb-and-three as its four-contact primitive rather
 * than pretending to a detection this stream cannot make.
 */

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Config from 'resource:///org/gnome/shell/misc/config.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const BUS_NAME = 'org.betteros.TouchpadAdapter1';
const OBJECT_PATH = '/org/betteros/TouchpadAdapter1';
const INTERFACE_FILE = 'org.betteros.TouchpadAdapter1.xml';
/** The gesture service: the one caller whose request to suppress is kept. */
const COUNTERPART = 'org.betteros.TouchpadGestures1';
/**
 * The program the counterpart must be. Owning the bus name is not enough: any
 * program in the session could take it first.
 */
const COUNTERPART_EXECUTABLE = '/usr/bin/better-touchpad-gestured';
const ACCESS_DENIED = 'org.freedesktop.DBus.Error.AccessDenied';

/** The wire values for a gesture phase. The Rust side has the same four. */
const PHASE_BEGIN = 0;
const PHASE_UPDATE = 1;
const PHASE_END = 2;
const PHASE_CANCEL = 3;

/** Bumped when the signal or method shapes change in a way a client can see. */
const PROTOCOL_VERSION = 2;

function wirePhase(phase) {
    switch (phase) {
    case Clutter.TouchpadGesturePhase.BEGIN:
        return PHASE_BEGIN;
    case Clutter.TouchpadGesturePhase.UPDATE:
        return PHASE_UPDATE;
    case Clutter.TouchpadGesturePhase.END:
        return PHASE_END;
    case Clutter.TouchpadGesturePhase.CANCEL:
        return PHASE_CANCEL;
    default:
        return null;
    }
}

/**
 * The device node of the device that produced this event, exactly as the shell
 * names it, or '' when it names none. Read from the event, emitted with it,
 * and kept nowhere: which pad means which gestures is decided in Rust.
 */
function deviceNode(event) {
    return event.get_source_device()?.get_device_node() ?? '';
}

export default class TouchpadAdapterExtension extends Extension {
    enable() {
        this._suppressed = false;
        this._counterpart = null;

        const xml = this._interfaceXml();
        this._exported = Gio.DBusExportedObject.wrapJSObject(xml, this);
        this._exported.export(Gio.DBus.session, OBJECT_PATH);
        this._nameId = Gio.bus_own_name(
            Gio.BusType.SESSION,
            BUS_NAME,
            Gio.BusNameOwnerFlags.NONE,
            null,
            null,
            null);
        this._watchId = Gio.bus_watch_name(
            Gio.BusType.SESSION,
            COUNTERPART,
            Gio.BusNameWatcherFlags.NONE,
            (connection, _name, owner) => {
                this._counterpart = null;
                this._acceptIfPackaged(connection, owner);
            },
            () => {
                // The gesture service is gone, whatever the reason: GNOME
                // gets its own gestures back at once.
                this._counterpart = null;
                this._restoreBuiltInGestures();
            });

        this._capturedId = global.stage.connect(
            'captured-event', (_actor, event) => this._onEvent(event));
    }

    disable() {
        if (this._watchId) {
            Gio.bus_unwatch_name(this._watchId);
            this._watchId = null;
        }
        this._counterpart = null;
        if (this._capturedId) {
            global.stage.disconnect(this._capturedId);
            this._capturedId = null;
        }
        // Whatever was asked for, the desktop gets its own gestures back when
        // this extension goes. A disable, an uninstall, and a shell restart all
        // arrive here.
        this._restoreBuiltInGestures();
        if (this._nameId) {
            Gio.bus_unown_name(this._nameId);
            this._nameId = null;
        }
        if (this._exported) {
            this._exported.unexport();
            this._exported = null;
        }
    }

    /**
     * Accepts the name's owner as the counterpart only when the bus says its
     * process runs the packaged service (ADR 0035, in ADR 0018's form).
     * Anything else that took the name is never answered. A unique name is
     * never reused, so an answer that arrives after the owner left names
     * nobody who can call.
     */
    _acceptIfPackaged(connection, owner) {
        connection.call(
            'org.freedesktop.DBus',
            '/org/freedesktop/DBus',
            'org.freedesktop.DBus',
            'GetConnectionCredentials',
            new GLib.Variant('(s)', [owner]),
            new GLib.VariantType('(a{sv})'),
            Gio.DBusCallFlags.NONE,
            -1,
            null,
            (source, result) => {
                try {
                    const [credentials] = source.call_finish(result).deepUnpack();
                    const pid = credentials.ProcessID.deepUnpack();
                    if (GLib.file_read_link(`/proc/${pid}/exe`) === COUNTERPART_EXECUTABLE)
                        this._counterpart = owner;
                } catch {
                    // No credentials, or no such process: not the service.
                }
            });
    }

    /** The contract, read from the file that ships beside this one. */
    _interfaceXml() {
        const file = this.dir.get_child(INTERFACE_FILE);
        const [, contents] = file.load_contents(null);
        return new TextDecoder().decode(contents);
    }

    _onEvent(event) {
        const type = event.type();
        if (type === Clutter.EventType.TOUCHPAD_SWIPE)
            this._emitSwipe(event);
        else if (type === Clutter.EventType.TOUCHPAD_PINCH)
            this._emitPinch(event);
        // Observing only. Suppressing a built-in gesture is done by disabling
        // the shell's own tracker, never by swallowing an event here, so this
        // handler never changes what anything else on the stage receives.
        return Clutter.EVENT_PROPAGATE;
    }

    _emitSwipe(event) {
        const phase = wirePhase(event.get_gesture_phase());
        if (phase === null)
            return;
        // Unaccelerated, as GNOME's own swipeTracker.js reads it: the same
        // finger travel is the same number at any speed. The accelerated
        // figure made a slow, deliberate swipe far shorter than a fast one, and
        // the owner's slow swipes fell short (ticket 131). Which figure to
        // copy is the only choice here; what it means is decided in Rust.
        const [dx, dy] = event.get_gesture_motion_delta_unaccelerated();
        this._exported.emit_signal('SwipeGesture', new GLib.Variant('(uuddts)', [
            phase,
            event.get_touchpad_gesture_finger_count(),
            dx,
            dy,
            event.get_time(),
            deviceNode(event),
        ]));
    }

    _emitPinch(event) {
        const phase = wirePhase(event.get_gesture_phase());
        if (phase === null)
            return;
        this._exported.emit_signal('PinchGesture', new GLib.Variant('(uuddts)', [
            phase,
            event.get_touchpad_gesture_finger_count(),
            event.get_gesture_pinch_scale(),
            event.get_gesture_pinch_angle_delta(),
            event.get_time(),
            deviceNode(event),
        ]));
    }

    // ── The shell-owned actions ─────────────────────────────────────────────

    ShowOverview() {
        Main.overview.show();
    }

    ShowDesktop() {
        // GNOME 46 has no show-desktop action of its own, so this is what the
        // phrase means: every window on the active workspace minimised. The
        // window list comes from the shell; nothing is executed.
        const workspace = global.workspace_manager.get_active_workspace();
        for (const actor of global.get_window_actors()) {
            const window = actor.meta_window;
            if (window.is_skip_taskbar() || window.get_workspace() !== workspace)
                continue;
            window.minimize();
        }
    }

    SwitchWorkspace(direction) {
        const manager = global.workspace_manager;
        const motion = direction < 0
            ? Meta.MotionDirection.LEFT
            : Meta.MotionDirection.RIGHT;
        const target = manager.get_active_workspace().get_neighbor(motion);
        if (target)
            target.activate(global.get_current_time());
    }

    /**
     * Turns GNOME's own three-finger swipe trackers off, or puts them back
     * exactly as they were. The trackers are objects the shell owns; this
     * flips the `enabled` property each one already has rather than reaching
     * into how they work.
     *
     * Turning them off is taken only from the gesture service's current owner,
     * so the request ends with that process. Putting them back is taken from
     * anyone, because it only ever returns GNOME to its own behaviour.
     */
    SuppressBuiltInGesturesAsync([suppress], invocation) {
        if (suppress) {
            if (this._counterpart === null || invocation.get_sender() !== this._counterpart) {
                invocation.return_dbus_error(
                    ACCESS_DENIED, `only ${COUNTERPART} may turn GNOME's gestures off`);
                return;
            }
            this._suppressBuiltInGestures();
        } else {
            this._restoreBuiltInGestures();
        }
        invocation.return_value(null);
    }

    _swipeTrackers() {
        const trackers = [];
        // Overview and the application grid.
        if (Main.overview?._swipeTracker)
            trackers.push(Main.overview._swipeTracker);
        // Switching workspaces.
        if (Main.wm?._workspaceAnimation?._swipeTracker)
            trackers.push(Main.wm._workspaceAnimation._swipeTracker);
        return trackers;
    }

    _suppressBuiltInGestures() {
        if (this._suppressed)
            return;
        for (const tracker of this._swipeTrackers())
            tracker.enabled = false;
        this._suppressed = true;
    }

    /**
     * Puts the trackers back the way GNOME keeps them when nothing is under
     * way: enabled. A value captured when suppressing could be GNOME's own
     * `false` from the middle of a workspace animation (workspaceAnimation.js
     * turns its tracker off for the animation and on again after it), and
     * writing that back would leave the gesture off for good.
     */
    _restoreBuiltInGestures() {
        if (!this._suppressed)
            return;
        for (const tracker of this._swipeTrackers())
            tracker.enabled = true;
        this._suppressed = false;
    }

    /**
     * What this event stream can and cannot tell apart. Reported rather than
     * assumed, because a capability nobody states is a capability somebody
     * guesses at.
     */
    Capabilities() {
        return JSON.stringify({
            protocol_version: PROTOCOL_VERSION,
            shell_version: Config.PACKAGE_VERSION ?? 'unknown',
            // Clutter reports how many contacts a gesture has.
            finger_count: true,
            // And nothing at all about which of them is a thumb.
            thumb_detection: false,
            // Swipe and pinch both arrive as begin/update/end/cancel with
            // cumulative deltas, so progress is continuous.
            continuous_progress: true,
            gesture_kinds: ['swipe', 'pinch'],
            actions: ['overview', 'show-desktop', 'switch-workspace'],
            // Stated because the Better OS action catalog has a row for it and
            // GNOME 46 has no facility that answers it: the window picker is
            // the overview itself and cannot be filtered to one application.
            unsupported_actions: ['current-application-windows'],
            // How many of GNOME's own swipe trackers this build can reach. A
            // shell that renamed or removed them reports zero here, which is
            // the difference between "suppression did nothing" and "suppression
            // was never possible" — and the only way a client can tell.
            built_in_trackers: this._swipeTrackers().length,
            built_in_gestures_suppressed: this._suppressed,
        });
    }
}
