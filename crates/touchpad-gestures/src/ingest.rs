//! Reading a compositor's gesture events with the recognizer that reads
//! frames.
//!
//! A touchpad reports contact points. A compositor does not: by the time GNOME
//! Shell has an event, the individual fingers are gone and what is left is "a
//! four-finger swipe moved this far" or "a pinch is now at this scale". That is
//! a different vocabulary, and the tempting answer — a second recognizer that
//! understands it — is the wrong one. Two recognizers means two activation
//! thresholds, two cancellation rules, and two cooldowns, and the day they
//! disagree is the day a gesture behaves differently depending on which backend
//! is installed.
//!
//! So there is one recognizer, and this module gives it frames. Each compositor
//! event is turned into the contact frame it would have been: the contacts a
//! gesture of that many fingers starts from, moved by exactly what the
//! compositor said had happened. Every threshold, the arming rule, the
//! reversal rule, the value-at-release rule, the cooldown, and the frame health
//! counters are therefore the ones in [`crate::recognizer`], unchanged and
//! untouched.
//!
//! Two things this path cannot do, stated rather than hidden.
//!
//! **It cannot see a thumb.** Clutter's touchpad gesture events carry a contact
//! count and nothing else about the contacts, so thumb-and-three and four
//! fingers are the same four contacts here. The rule this module applies is in
//! [`assumes_thumb`], and it is deliberately narrow: a thumb is assumed only
//! where assuming it cannot shadow another gesture.
//!
//! **It cannot report holds or taps.** Only swipe and pinch cross this bridge,
//! so a hold or a tap configured against a compositor backend is never
//! recognized. It is not silently turned into something else.

use crate::definition::{GestureDefinition, GestureShape};
use crate::recognizer::{
    ContactPoint, GestureEvent, Recognizer, RecognizerScale, TouchFrame, TouchOutcome, synthetic,
};

/// Which of the compositor's two gesture streams an event came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompositorGestureKind {
    Swipe,
    /// Pinch, spread, and rotate all arrive on this one. Which of the three it
    /// turns out to be is the recognizer's decision, from the movement.
    Pinch,
}

impl CompositorGestureKind {
    /// The shapes this stream can produce. A swipe event can never become a
    /// pinch, and this is where that is stated once.
    pub fn shapes(self) -> &'static [GestureShape] {
        match self {
            Self::Swipe => &[GestureShape::Swipe],
            Self::Pinch => &[
                GestureShape::Pinch,
                GestureShape::Spread,
                GestureShape::Rotate,
            ],
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Swipe => "swipe",
            Self::Pinch => "pinch",
        }
    }
}

/// Where a compositor gesture is in its life. The same four the adapter
/// interface carries on the wire.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompositorPhase {
    Begin,
    Update,
    End,
    Cancel,
}

impl CompositorPhase {
    /// The wire values `org.betteros.TouchpadAdapter1` uses, which are the
    /// values the extension writes. An unknown number is refused rather than
    /// guessed at, because guessing a phase invents a gesture.
    pub fn from_wire(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Begin),
            1 => Some(Self::Update),
            2 => Some(Self::End),
            3 => Some(Self::Cancel),
            _ => None,
        }
    }

    pub fn wire(self) -> u32 {
        match self {
            Self::Begin => 0,
            Self::Update => 1,
            Self::End => 2,
            Self::Cancel => 3,
        }
    }
}

/// One event as the compositor reported it.
///
/// The two relative figures are relative to the previous event and the one
/// absolute figure is measured from the beginning of the gesture, which is what
/// Clutter delivers. Accumulating them is this module's job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompositorGesture {
    pub kind: CompositorGestureKind,
    pub phase: CompositorPhase,
    pub fingers: u8,
    /// Motion since the previous event, in libinput's unaccelerated units as
    /// Mutter passes them on (the extension after 0.2.17, ticket 131): see
    /// [`EventScale`] for what one unit is. Not screen pixels. Swipe only.
    pub dx: f32,
    pub dy: f32,
    /// The pinch scale measured from the start of the gesture; `1.0` at the
    /// beginning. Pinch only.
    pub scale: f32,
    /// The turn since the previous event, in radians. Pinch only.
    pub angle_delta: f32,
    pub at_ms: u64,
}

impl CompositorGesture {
    pub fn swipe(phase: CompositorPhase, fingers: u8, dx: f32, dy: f32, at_ms: u64) -> Self {
        Self {
            kind: CompositorGestureKind::Swipe,
            phase,
            fingers,
            dx,
            dy,
            scale: 1.0,
            angle_delta: 0.0,
            at_ms,
        }
    }

    /// The same event as it arrived from the GNOME Shell adapter.
    ///
    /// `None` for a phase this build does not know and for a contact count that
    /// will not fit a touchpad. Both are refusals rather than guesses: an event
    /// that cannot be understood must not become a gesture that was not made.
    pub fn from_shell(event: &touchpad_session::ShellGestureEvent) -> Option<Self> {
        use touchpad_session::ShellGestureEvent;

        let phase = CompositorPhase::from_wire(event.phase())?;
        let fingers = u8::try_from(event.fingers()).ok()?;
        Some(match *event {
            ShellGestureEvent::Swipe { dx, dy, at_ms, .. } => {
                Self::swipe(phase, fingers, dx as f32, dy as f32, at_ms)
            }
            ShellGestureEvent::Pinch {
                scale,
                angle_delta,
                at_ms,
                ..
            } => Self::pinch(phase, fingers, scale as f32, angle_delta as f32, at_ms),
        })
    }

    pub fn pinch(phase: CompositorPhase, fingers: u8, scale: f32, angle: f32, at_ms: u64) -> Self {
        Self {
            kind: CompositorGestureKind::Pinch,
            phase,
            fingers,
            dx: 0.0,
            dy: 0.0,
            scale,
            angle_delta: angle,
            at_ms,
        }
    }
}

/// GNOME 46's own figures for a whole touchpad swipe, in the same
/// unaccelerated units (`swipeTracker.js` in `libshell-14.so`, lines 15-16:
/// `TOUCHPAD_BASE_HEIGHT = 300`, `TOUCHPAD_BASE_WIDTH = 400`). GNOME commits a
/// slow swipe once it is past half of these (`_getEndProgress`, lines
/// 670-677: below the velocity threshold it snaps to the closest point).
pub const GNOME_46_SWIPE_WIDTH_UNITS: f32 = 400.0;
pub const GNOME_46_SWIPE_HEIGHT_UNITS: f32 = 300.0;

/// Where a slow swipe commits, in unaccelerated units: about half of where
/// GNOME 46 commits its own (200 across), so every swipe that worked for the
/// owner on 0.2.17 still works (ticket 131: the slowest that worked are
/// estimated at about 139 and 150 units). Up or down, the same fraction of
/// GNOME's shorter vertical swipe.
pub const SWIPE_COMMIT_UNITS_X: f32 = 105.0;
pub const SWIPE_COMMIT_UNITS_Y: f32 =
    SWIPE_COMMIT_UNITS_X * GNOME_46_SWIPE_HEIGHT_UNITS / GNOME_46_SWIPE_WIDTH_UNITS;

/// Where a swipe arms, in unaccelerated units: a sixth of GNOME's slow
/// commit (about 33 across, 25 up or down, ≈ 3 and 2.4 mm), against
/// GNOME's 16 for deciding a swipe's direction. Kept apart from the commit,
/// so shortening the commit does not let a wobble at the start arm a
/// direction.
pub const SWIPE_ARM_UNITS_X: f32 = GNOME_46_SWIPE_WIDTH_UNITS / 2.0 / 6.0;
pub const SWIPE_ARM_UNITS_Y: f32 = GNOME_46_SWIPE_HEIGHT_UNITS / 2.0 / 6.0;

/// How a compositor's swipe motion becomes a fraction of the pad.
///
/// **The unit.** Mutter 46 passes libinput's unaccelerated gesture deltas on
/// unchanged (`meta-seat-impl.c` 46.2, lines 2431-2432 and 2475-2476), and
/// libinput 1.25 documents them as "normalized to represent those of a device
/// with 1000dpi resolution" (`libinput.h`, lines 2003-2004). On a touchpad it
/// also multiplies them by `0.9 × TP_MAGIC_SLOWDOWN` (0.2968) so the
/// unaccelerated speed matches the accelerated plateau
/// (`filter-touchpad.c`, lines 41 and 144-165; the device's dpi is its x
/// resolution × 25.4, `evdev-mt-touchpad.c` line 3762). One millimetre of
/// finger travel is therefore 1000 / 25.4 × 0.9 × 0.2968 ≈ 10.5 units, on any
/// pad whose kernel driver reports its resolution.
///
/// **The figures.** A slow swipe commits at [`SWIPE_COMMIT_UNITS_X`], 105
/// units (≈ 10 mm) across, and [`SWIPE_COMMIT_UNITS_Y`], about 79 (≈ 7.5 mm)
/// up or down: about half of where GNOME 46 commits its own (200 and 150,
/// half of the 400 and 300 that are its whole swipe), chosen so every swipe
/// that worked for the owner on 0.2.17 still works. With the shipped
/// [`RecognizerScale::swipe_travel`] of 0.18 and activation of 0.6 that is
/// 105 / 0.108 ≈ 972 units to the pad across and ≈ 729 down it. Arming is
/// kept apart from the commit, at [`SWIPE_ARM_UNITS_X`] and `_Y` (about 33
/// and 25 units), through [`RecognizerScale::swipe_arm_progress`]. Two axes,
/// as GNOME has, because its vertical swipe is shorter.
///
/// **Not measured against a hand; to be confirmed by the next release's
/// journal.** Ticket 131 read fifteen of the owner's swipes off the bus on
/// 2026-11-22, but 0.2.17's extension sent them *accelerated*. Estimated in
/// unaccelerated units from those totals, the slow ones that worked came to
/// about 139 and 150 units and the one that did nothing to about 89, which
/// is what the commit sits between
/// (`the_owners_recorded_swipes_keep_working_as_far_as_the_estimates_go`).
/// The journal's "gesture ended" lines (travel in units, progress reached,
/// threshold needed, release speed) are what to tune from. A quick flick
/// commits on its speed whatever its length, as GNOME's does
/// (`recognizer::velocity`), at GNOME's 0.6 units per millisecond over this
/// scale's pad ([`EventRecognizer::with_scales`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EventScale {
    /// Unaccelerated units of horizontal swipe motion that count as the
    /// full width of the pad.
    pub swipe_pad_units_x: f32,
    /// The same for vertical motion.
    pub swipe_pad_units_y: f32,
}

impl Default for EventScale {
    fn default() -> Self {
        let committed_fraction = RecognizerScale::default().swipe_travel
            * crate::definition::GestureDefinition::DEFAULT_ACTIVATION;
        Self {
            swipe_pad_units_x: SWIPE_COMMIT_UNITS_X / committed_fraction,
            swipe_pad_units_y: SWIPE_COMMIT_UNITS_Y / committed_fraction,
        }
    }
}

/// Whether a gesture of this kind and contact count should be treated as
/// including a thumb, on a stream that cannot see one.
///
/// The rule is: assume a thumb only when every gesture of that kind and count
/// wants one. If the configuration has both a thumb-and-three pinch and a
/// four-finger pinch, they are indistinguishable here, and the honest answer is
/// to leave the thumb unlabelled — which recognizes the four-finger gesture and
/// never the thumb one, rather than silently picking the wrong one of the two.
///
/// With the shipped Mac-style preset this labels the four-contact pinch and
/// spread — the launcher and Show Desktop — and labels nothing else, because
/// the four-finger swipes want no thumb.
pub fn assumes_thumb(
    definitions: &[GestureDefinition],
    kind: CompositorGestureKind,
    fingers: u8,
) -> bool {
    let shapes = kind.shapes();
    let matching = definitions
        .iter()
        .filter(|gesture| gesture.enabled && gesture.contacts.get() == fingers)
        .filter(|gesture| shapes.contains(&gesture.shape));
    let mut wants_thumb = false;
    let mut wants_none = false;
    for gesture in matching {
        if gesture.thumb_required {
            wants_thumb = true;
        } else {
            wants_none = true;
        }
    }
    wants_thumb && !wants_none
}

/// The gesture currently being reported by the compositor.
#[derive(Clone, Debug)]
struct Live {
    kind: CompositorGestureKind,
    fingers: u8,
    base: Vec<ContactPoint>,
    centre: (f32, f32),
    dx: f32,
    dy: f32,
    scale: f32,
    angle: f32,
    /// The recognizer's number for this touch, when the begin frame
    /// started one; its outcome is read by that number and no other.
    touch: Option<u64>,
}

/// What one compositor gesture amounted to, once it ended (ticket 131): how
/// far it went in the compositor's own units, and what the recognizer made of
/// it. The journal's "gesture ended" line is written from this, and nothing
/// else about the person is in it.
#[derive(Clone, Debug, PartialEq)]
pub struct GestureSummary {
    pub kind: CompositorGestureKind,
    pub fingers: u8,
    /// Total swipe motion in the compositor's pixels: right and down are
    /// positive. Zero for a pinch.
    pub dx: f32,
    pub dy: f32,
    /// The pinch scale at the end, `1.0` for a swipe.
    pub scale: f32,
    /// The pinch's total turn in radians, `0.0` for a swipe.
    pub angle: f32,
    /// What the recognizer decided, when it saw the touch at all.
    pub outcome: Option<TouchOutcome>,
}

/// A [`Recognizer`] driven by compositor events instead of contact frames.
///
/// It owns the recognizer rather than wrapping a borrowed one so that there is
/// exactly one place a compositor-backed gesture is recognized, and so the
/// frames it synthesizes cannot be interleaved with frames from somewhere else.
pub struct EventRecognizer {
    recognizer: Recognizer,
    definitions: Vec<GestureDefinition>,
    events: EventScale,
    live: Option<Live>,
    last: Option<GestureSummary>,
    /// The compositor's last timestamp as it arrived, and how many times it
    /// has wrapped: see [`Self::unwrap_time`].
    last_wire_ms: Option<u64>,
    wraps: u64,
}

/// A compositor timestamp is a 32-bit count of milliseconds (Clutter's
/// `event.get_time()`), so it wraps to zero after about 49.7 days of uptime.
const WIRE_TIME_RANGE: u64 = 1 << 32;

impl EventRecognizer {
    pub fn new(definitions: Vec<GestureDefinition>) -> Self {
        Self::with_scales(
            definitions,
            RecognizerScale::default(),
            EventScale::default(),
        )
    }

    /// The commit speeds in `scale` are replaced by GNOME's 0.6 units per
    /// millisecond over this `events` scale's pad, because how many units a
    /// pad is worth is this scale's to say (ticket 131).
    pub fn with_scales(
        definitions: Vec<GestureDefinition>,
        mut scale: RecognizerScale,
        events: EventScale,
    ) -> Self {
        let speed = crate::recognizer::velocity::GNOME_46_COMMIT_UNITS_PER_MS;
        scale.swipe_commit_speed_x = speed / events.swipe_pad_units_x;
        scale.swipe_commit_speed_y = speed / events.swipe_pad_units_y;
        // How many units the pad is, for deciding a swipe's axis on raw
        // units; and the arming distance in units, whatever the pad's size.
        scale.swipe_units_per_pad_x = events.swipe_pad_units_x;
        scale.swipe_units_per_pad_y = events.swipe_pad_units_y;
        scale.swipe_arm_progress_x =
            SWIPE_ARM_UNITS_X / (events.swipe_pad_units_x * scale.swipe_travel);
        scale.swipe_arm_progress_y =
            SWIPE_ARM_UNITS_Y / (events.swipe_pad_units_y * scale.swipe_travel);
        Self {
            recognizer: Recognizer::with_scale(definitions.clone(), scale),
            definitions,
            events,
            live: None,
            last: None,
            last_wire_ms: None,
            wraps: 0,
        }
    }

    /// The event's time on a scale that never goes backwards when the
    /// compositor's 32-bit millisecond clock wraps (ticket 131 review).
    ///
    /// Without this, every frame after the wrap is older than the last one
    /// and the recognizer drops it as out of order: gestures would stop on a
    /// machine that has been up for 49.7 days. A jump back of more than half
    /// the range is a wrap; a smaller one is a real reordering and is left
    /// for the recognizer to count and drop. A time beyond 32 bits is not
    /// from that clock and is taken as it is.
    fn unwrap_time(&mut self, wire_ms: u64) -> u64 {
        if wire_ms >= WIRE_TIME_RANGE {
            return wire_ms;
        }
        if let Some(last) = self.last_wire_ms {
            if wire_ms < last && last - wire_ms > WIRE_TIME_RANGE / 2 {
                self.wraps += 1;
            } else if wire_ms > last && wire_ms - last > WIRE_TIME_RANGE / 2 && self.wraps > 0 {
                // A late event from before the wrap: its own epoch, and the
                // recognizer drops it as out of order.
                return wire_ms + (self.wraps - 1) * WIRE_TIME_RANGE;
            }
        }
        self.last_wire_ms = Some(wire_ms);
        wire_ms + self.wraps * WIRE_TIME_RANGE
    }

    pub fn recognizer(&self) -> &Recognizer {
        &self.recognizer
    }

    /// The gesture that ended since the last call, with how far it went and
    /// what was made of it (ticket 131). Taken, so a gesture is reported
    /// once and an end with no gesture behind it reports nothing.
    pub fn take_ended(&mut self) -> Option<GestureSummary> {
        self.last.take()
    }

    /// Records the live gesture as ended. The outcome is the recognizer's for
    /// this gesture's own touch, read by its number, so an end the
    /// recognizer dropped (out of order) reports none rather than the
    /// previous gesture's.
    fn conclude(&mut self) {
        let Some(live) = self.live.take() else {
            return;
        };
        let outcome = live
            .touch
            .and_then(|touch| self.recognizer.outcome_of(touch))
            .cloned();
        self.last = Some(GestureSummary {
            kind: live.kind,
            fingers: live.fingers,
            dx: live.dx,
            dy: live.dy,
            scale: live.scale,
            angle: live.angle,
            outcome,
        });
    }

    pub fn events_scale(&self) -> EventScale {
        self.events
    }

    /// Whether a gesture is under way right now.
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// Applies one compositor event and returns what the recognizer made of it.
    pub fn observe(&mut self, event: &CompositorGesture) -> Vec<GestureEvent> {
        let event = &CompositorGesture {
            at_ms: self.unwrap_time(event.at_ms),
            ..*event
        };
        match event.phase {
            CompositorPhase::Begin => {
                let thumb = assumes_thumb(&self.definitions, event.kind, event.fingers);
                let base = synthetic::base_contacts(event.fingers as usize, thumb);
                self.live = Some(Live {
                    kind: event.kind,
                    fingers: event.fingers,
                    centre: synthetic::centre(&base),
                    base,
                    dx: 0.0,
                    dy: 0.0,
                    scale: 1.0,
                    angle: 0.0,
                    touch: None,
                });
                let frame = self.frame(event.at_ms);
                let before = self.recognizer.touch_number();
                let produced = self.recognizer.observe(&frame);
                let after = self.recognizer.touch_number();
                if let Some(live) = self.live.as_mut() {
                    // A begin frame the recognizer dropped, or one that fell
                    // inside a touch still under way, started no touch.
                    live.touch = (after != before).then_some(after);
                }
                produced
            }
            CompositorPhase::Update => {
                // An update with no begin behind it is a stream that started
                // mid-gesture — a client that connected late, or a compositor
                // that dropped the first event. Beginning here would measure
                // the gesture from the middle, so it is ignored until the next
                // one starts properly.
                if self.live.is_none() {
                    return Vec::new();
                }
                self.accumulate(event);
                let frame = self.frame(event.at_ms);
                self.recognizer.observe(&frame)
            }
            CompositorPhase::End => {
                if self.live.is_none() {
                    return Vec::new();
                }
                self.accumulate(event);
                // A swipe's end carries no motion (libinput's swipe end has
                // none). Sending it as a frame would add only its time, and
                // stretch the release speed's last interval to the lift,
                // which GNOME's swipe tracker does not do: it measures to
                // the last update (`swipeTracker.js`, lines 196-199 append
                // nothing at the end).
                let still = event.kind == CompositorGestureKind::Swipe
                    && event.dx == 0.0
                    && event.dy == 0.0;
                let mut produced = if still {
                    Vec::new()
                } else {
                    let frame = self.frame(event.at_ms);
                    self.recognizer.observe(&frame)
                };
                // The fingers left the pad. Whether that commits is the
                // recognizer's rule at release, not this module's.
                produced.extend(self.recognizer.observe(&TouchFrame::lifted(event.at_ms)));
                self.conclude();
                produced
            }
            CompositorPhase::Cancel => {
                let produced = self.recognizer.cancel(event.at_ms);
                self.conclude();
                produced
            }
        }
    }

    fn accumulate(&mut self, event: &CompositorGesture) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        // A gesture whose contact count changed mid-flight is a different
        // gesture. Recording the new count is enough: the frame it produces
        // has a different number of contacts, and the recognizer cancels on
        // exactly that.
        live.fingers = event.fingers;
        match event.kind {
            CompositorGestureKind::Swipe => {
                live.dx += event.dx;
                live.dy += event.dy;
            }
            CompositorGestureKind::Pinch => {
                live.scale = event.scale;
                live.angle += event.angle_delta;
            }
        }
    }

    /// The contact frame this gesture would have produced.
    fn frame(&self, at_ms: u64) -> TouchFrame {
        let Some(live) = self.live.as_ref() else {
            return TouchFrame::lifted(at_ms);
        };
        if live.fingers as usize != live.base.len() {
            // The count changed. Any frame with the new count cancels the
            // gesture, and the contacts it holds are never measured against
            // anything, so the starting arrangement is the honest one to send.
            return TouchFrame::new(
                at_ms,
                synthetic::base_contacts(live.fingers as usize, false),
            );
        }
        let contacts = match live.kind {
            CompositorGestureKind::Swipe => {
                let dx = live.dx / self.events.swipe_pad_units_x;
                let dy = live.dy / self.events.swipe_pad_units_y;
                live.base
                    .iter()
                    .map(|contact| ContactPoint {
                        x: contact.x + dx,
                        y: contact.y + dy,
                        ..*contact
                    })
                    .collect()
            }
            CompositorGestureKind::Pinch => {
                let (cx, cy) = live.centre;
                let (sin, cos) = live.angle.sin_cos();
                let factor = live.scale.max(0.0);
                live.base
                    .iter()
                    .map(|contact| {
                        let (x, y) = ((contact.x - cx) * factor, (contact.y - cy) * factor);
                        ContactPoint {
                            x: cx + x * cos - y * sin,
                            y: cy + x * sin + y * cos,
                            ..*contact
                        }
                    })
                    .collect()
            }
        };
        TouchFrame::new(at_ms, contacts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset::mac_style;
    use crate::recognizer::GestureEventKind;

    fn completed(events: &[GestureEvent]) -> Vec<&str> {
        events
            .iter()
            .filter(|event| event.kind == GestureEventKind::Complete)
            .map(|event| event.gesture.as_str())
            .collect()
    }

    fn kinds(events: &[GestureEvent]) -> Vec<GestureEventKind> {
        events.iter().map(|event| event.kind).collect()
    }

    fn preset() -> EventRecognizer {
        EventRecognizer::new(mac_style().gestures)
    }

    /// A four-finger swipe up, as GNOME Shell would report it: a begin, a few
    /// updates carrying unaccelerated units, and an end, 16 ms apart: quick.
    fn swipe_up(from_ms: u64, total_units: f32, steps: u32) -> Vec<CompositorGesture> {
        swipe_up_over(from_ms, total_units, steps, 16)
    }

    /// The same at `step_ms` a step: 100 ms or more is slower than the
    /// commit speed, so the value at release decides.
    fn swipe_up_over(
        from_ms: u64,
        total_pixels: f32,
        steps: u32,
        step_ms: u64,
    ) -> Vec<CompositorGesture> {
        let step = -total_pixels / steps as f32;
        let mut stream = vec![CompositorGesture::swipe(
            CompositorPhase::Begin,
            4,
            0.0,
            0.0,
            from_ms,
        )];
        for index in 1..=steps {
            let phase = if index == steps {
                CompositorPhase::End
            } else {
                CompositorPhase::Update
            };
            stream.push(CompositorGesture::swipe(
                phase,
                4,
                0.0,
                step,
                from_ms + index as u64 * step_ms,
            ));
        }
        stream
    }

    fn pinch_to(from_ms: u64, scale: f32, steps: u32) -> Vec<CompositorGesture> {
        let mut stream = vec![CompositorGesture::pinch(
            CompositorPhase::Begin,
            4,
            1.0,
            0.0,
            from_ms,
        )];
        for index in 1..=steps {
            let fraction = index as f32 / steps as f32;
            let phase = if index == steps {
                CompositorPhase::End
            } else {
                CompositorPhase::Update
            };
            stream.push(CompositorGesture::pinch(
                phase,
                4,
                1.0 + (scale - 1.0) * fraction,
                0.0,
                from_ms + index as u64 * 16,
            ));
        }
        stream
    }

    fn replay(recognizer: &mut EventRecognizer, stream: &[CompositorGesture]) -> Vec<GestureEvent> {
        stream
            .iter()
            .flat_map(|event| recognizer.observe(event))
            .collect()
    }

    /// The vertical travel, in unaccelerated units, that is one whole swipe
    /// under the shipped scales.
    fn whole_swipe_up() -> f32 {
        EventScale::default().swipe_pad_units_y * RecognizerScale::default().swipe_travel
    }

    /// The same across.
    fn whole_swipe_across() -> f32 {
        EventScale::default().swipe_pad_units_x * RecognizerScale::default().swipe_travel
    }

    /// Ticket 131: a slow swipe commits at about half of where GNOME 46
    /// commits its own (105 units across, about 79 up or down), and not
    /// before; it arms at about 33 and 25 units, apart from the commit.
    #[test]
    fn a_slow_swipe_commits_at_about_half_of_gnomes_distance() {
        let left = |units: f32| {
            let mut stream = vec![CompositorGesture::swipe(
                CompositorPhase::Begin,
                4,
                0.0,
                0.0,
                0,
            )];
            for step in 1..=40u64 {
                stream.push(CompositorGesture::swipe(
                    CompositorPhase::Update,
                    4,
                    -units / 40.0,
                    0.0,
                    step * 16,
                ));
            }
            stream.push(CompositorGesture::swipe(
                CompositorPhase::End,
                4,
                0.0,
                0.0,
                41 * 16,
            ));
            stream
        };
        let mut recognizer = preset();
        assert!(completed(&replay(&mut recognizer, &left(100.0))).is_empty());
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &left(110.0))),
            vec!["workspace-next"]
        );
        let mut recognizer = preset();
        assert!(completed(&replay(&mut recognizer, &swipe_up_over(0, 74.0, 8, 100))).is_empty());
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &swipe_up_over(0, 84.0, 8, 100))),
            vec!["overview"]
        );
        assert!((whole_swipe_across() * 0.6 - 105.0).abs() < 0.01);
        assert!((whole_swipe_up() * 0.6 - 78.75).abs() < 0.01);
        let scale = preset().recognizer().scale();
        assert!((whole_swipe_across() * scale.swipe_arm_progress_x - 33.33).abs() < 0.01);
        assert!((whole_swipe_up() * scale.swipe_arm_progress_y - 25.0).abs() < 0.01);
    }

    /// Ticket 131: every swipe that worked for the owner on 0.2.17 still
    /// works, and the one that did nothing still does nothing. **The inputs
    /// are estimates**: 0.2.17's extension sent accelerated motion, the
    /// per-event capture of 2026-11-22 is gone, and these travels are the
    /// recorded totals turned into unaccelerated units by libinput 1.25's
    /// touchpad acceleration at speed setting 0, taking each swipe at a
    /// constant speed (the ticket's notes). Each is replayed at that constant
    /// speed, to the left (the 4.3 s one went right; the axis is what
    /// counts), with an update every 8 ms.
    #[test]
    fn the_owners_recorded_swipes_keep_working_as_far_as_the_estimates_go() {
        let steady = |units: f32, duration_ms: u64| {
            let steps = duration_ms / 8;
            let updates: Vec<(u64, f32)> = (1..=steps)
                .map(|step| (step * 8, units / steps as f32))
                .collect();
            swipe_left(&updates, duration_ms + 4)
        };
        // 455 ms, about 139 units (0.31 per ms): worked on 0.2.17.
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &steady(139.0, 455))),
            vec!["workspace-next"]
        );
        // 4.3 s, about 150 units (0.04 per ms): worked on 0.2.17.
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &steady(150.0, 4_341))),
            vec!["workspace-next"]
        );
        // 509 ms, about 89 units (0.17 per ms): did nothing, and still does
        // not, by distance or by speed.
        let mut recognizer = preset();
        assert!(completed(&replay(&mut recognizer, &steady(89.0, 509))).is_empty());
        // The quick ones, the shortest and the longest, at their averages.
        for (units, ms) in [(161.0, 137), (503.0, 161)] {
            let mut recognizer = preset();
            assert_eq!(
                completed(&replay(&mut recognizer, &steady(units, ms))),
                vec!["workspace-next"]
            );
        }
    }

    /// A swipe to the left: `updates` of `(milliseconds after the start,
    /// units moved left since the last one)`, ended `end_ms` after the start.
    fn swipe_left(updates: &[(u64, f32)], end_ms: u64) -> Vec<CompositorGesture> {
        let mut stream = vec![CompositorGesture::swipe(
            CompositorPhase::Begin,
            4,
            0.0,
            0.0,
            0,
        )];
        for (at, units) in updates {
            stream.push(CompositorGesture::swipe(
                CompositorPhase::Update,
                4,
                -units,
                0.0,
                *at,
            ));
        }
        stream.push(CompositorGesture::swipe(
            CompositorPhase::End,
            4,
            0.0,
            0.0,
            end_ms,
        ));
        stream
    }

    /// Ticket 131, GNOME 46's velocity rule: an armed swipe released moving
    /// on at 0.6 units per millisecond or more commits whatever its length.
    /// The owner's quick swipes worked on 0.2.17 and must keep working with
    /// the longer commit distance.
    #[test]
    fn a_quick_short_flick_commits_by_speed_and_a_slow_one_does_not() {
        // 100 units in 40 ms: 2.5 units per ms, half the slow commit.
        let quick: Vec<(u64, f32)> = (1..=5).map(|step| (step * 8, 20.0)).collect();
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &swipe_left(&quick, 48))),
            vec!["workspace-next"]
        );
        assert!(matches!(
            recognizer.take_ended().and_then(|ended| ended.outcome),
            Some(TouchOutcome::CompletedBySpeed { speed, .. }) if speed > 4.0
        ));

        // The same 100 units over 1.6 s: 0.06 units per ms.
        let slow: Vec<(u64, f32)> = (1..=40).map(|step| (step * 40, 2.5)).collect();
        let mut recognizer = preset();
        assert!(completed(&replay(&mut recognizer, &swipe_left(&slow, 1_610))).is_empty());
        assert!(matches!(
            recognizer.take_ended().and_then(|ended| ended.outcome),
            Some(TouchOutcome::ReleasedShort { speed: Some(speed), .. }) if speed < 1.0
        ));

        // Quick, but the fingers stopped for longer than the window before
        // lifting: GNOME measures nothing then, and neither does this.
        let mut recognizer = preset();
        assert!(completed(&replay(&mut recognizer, &swipe_left(&quick, 300))).is_empty());
    }

    /// GNOME's other half of the rule: released moving back at the commit
    /// speed, a swipe that was past its threshold does not commit.
    #[test]
    fn a_quick_flick_back_cancels_even_past_the_threshold() {
        // 300 units slowly (0.9 of a whole swipe), then 90 back in 32 ms:
        // released at 0.63, past the 0.6 that would commit it standing still.
        let mut updates: Vec<(u64, f32)> = (1..=15).map(|step| (step * 200, 20.0)).collect();
        updates.extend((1..=4).map(|step| (3_000 + step * 8, -22.5)));
        let mut recognizer = preset();
        let events = replay(&mut recognizer, &swipe_left(&updates, 3_040));
        assert!(completed(&events).is_empty(), "{events:?}");
        assert!(matches!(
            recognizer.take_ended().and_then(|ended| ended.outcome),
            Some(TouchOutcome::FlickedBack { progress, .. }) if progress > 0.6
        ));
    }

    /// Review of ticket 131: the axis is decided on raw units, as GNOME's
    /// `|cdx| > |cdy|` does (45°), not on progress, whose vertical
    /// denominator is shorter. A start of 30 left and 25 up (about 40° from
    /// horizontal) is a swipe to the left; compared by progress it armed the
    /// overview (25 / 131 up against 30 / 175 across) and ended short.
    #[test]
    fn a_start_at_forty_degrees_is_still_a_swipe_across() {
        let mut stream = vec![
            CompositorGesture::swipe(CompositorPhase::Begin, 4, 0.0, 0.0, 0),
            CompositorGesture::swipe(CompositorPhase::Update, 4, -30.0, -25.0, 16),
        ];
        for step in 2..=19u64 {
            stream.push(CompositorGesture::swipe(
                CompositorPhase::Update,
                4,
                -10.0,
                0.0,
                step * 16,
            ));
        }
        stream.push(CompositorGesture::swipe(
            CompositorPhase::End,
            4,
            0.0,
            0.0,
            20 * 16,
        ));
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &stream)),
            vec!["workspace-next"]
        );
    }

    /// Review of ticket 131: Clutter's event time is a 32-bit millisecond
    /// count that wraps after about 49.7 days of uptime. A gesture that
    /// straddles the wrap, and the ones after it, are still recognized
    /// rather than dropped as out of order.
    #[test]
    fn gestures_survive_the_compositor_clock_wrapping() {
        let before = u64::from(u32::MAX) - 40;
        let mut recognizer = preset();
        // Straddles the wrap: begins 40 ms before it, ends after it.
        let stream: Vec<CompositorGesture> = swipe_up(0, whole_swipe_up(), 8)
            .into_iter()
            .map(|event| CompositorGesture {
                at_ms: (before + event.at_ms) % (1 << 32),
                ..event
            })
            .collect();
        assert!(stream.last().unwrap().at_ms < before, "the stream wraps");
        assert_eq!(
            completed(&replay(&mut recognizer, &stream)),
            vec!["overview"]
        );
        // And one entirely after it, well outside the cooldown.
        let after = swipe_up(2_000, whole_swipe_up(), 8);
        assert_eq!(
            completed(&replay(&mut recognizer, &after)),
            vec!["overview"]
        );
        assert_eq!(recognizer.recognizer().health().reordered, 0);
    }

    /// Ticket 131: a swipe to the left whose first few units wobble up and to
    /// the left at once arms the direction that moved most, not the first
    /// gesture in the preset's order (overview, which is up).
    #[test]
    fn a_diagonal_wobble_at_the_start_arms_the_axis_that_moved_most() {
        // The first update moves 45 left and 30 up: both are past arming
        // and up comes first in the preset.
        let mut stream = vec![
            CompositorGesture::swipe(CompositorPhase::Begin, 4, 0.0, 0.0, 0),
            CompositorGesture::swipe(CompositorPhase::Update, 4, -45.0, -30.0, 16),
        ];
        for step in 2..=20u64 {
            stream.push(CompositorGesture::swipe(
                CompositorPhase::Update,
                4,
                -12.0,
                0.0,
                step * 16,
            ));
        }
        stream.push(CompositorGesture::swipe(
            CompositorPhase::End,
            4,
            0.0,
            0.0,
            21 * 16,
        ));
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &stream)),
            vec!["workspace-next"]
        );

        // And the mirror: mostly up with a sideways start arms the overview.
        let mut stream = vec![
            CompositorGesture::swipe(CompositorPhase::Begin, 4, 0.0, 0.0, 0),
            CompositorGesture::swipe(CompositorPhase::Update, 4, 36.0, -40.0, 16),
        ];
        for step in 2..=20u64 {
            stream.push(CompositorGesture::swipe(
                CompositorPhase::Update,
                4,
                0.0,
                -10.0,
                step * 16,
            ));
        }
        stream.push(CompositorGesture::swipe(
            CompositorPhase::End,
            4,
            0.0,
            0.0,
            21 * 16,
        ));
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &stream)),
            vec!["overview"]
        );
    }

    /// Ticket 131 review: an end frame dropped as out of order never released
    /// the touch, so the gesture's summary carries no outcome rather than
    /// the one from the gesture before it.
    #[test]
    fn an_end_dropped_out_of_order_reports_no_outcome_rather_than_the_last_one() {
        let mut recognizer = preset();
        replay(&mut recognizer, &swipe_up(0, whole_swipe_up(), 8));
        let first = recognizer.take_ended().expect("the first gesture ended");
        assert!(matches!(
            first.outcome,
            Some(TouchOutcome::Completed { .. })
        ));

        let stream = [
            CompositorGesture::swipe(CompositorPhase::Begin, 4, 0.0, 0.0, 1_000),
            CompositorGesture::swipe(CompositorPhase::Update, 4, 0.0, -20.0, 1_016),
            // Stamped before the update: the recognizer drops it.
            CompositorGesture::swipe(CompositorPhase::End, 4, 0.0, 0.0, 1_010),
        ];
        replay(&mut recognizer, &stream);
        let second = recognizer.take_ended().expect("the second gesture ended");
        assert_eq!(second.dy, -20.0);
        assert_eq!(second.outcome, None);
    }

    #[test]
    fn a_four_finger_swipe_up_from_the_compositor_is_the_overview_gesture() {
        let mut recognizer = preset();
        let events = replay(&mut recognizer, &swipe_up(0, whole_swipe_up(), 8));
        assert_eq!(completed(&events), vec!["overview"]);
        assert!(kinds(&events).contains(&GestureEventKind::ThresholdCrossed));
        assert!(!recognizer.is_live());
    }

    #[test]
    fn the_thresholds_are_the_recognizers_own_and_a_short_swipe_does_not_commit() {
        let mut recognizer = preset();
        // Half a gesture: past the arming point, nowhere near the 0.6
        // activation threshold.
        let events = replay(
            &mut recognizer,
            &swipe_up_over(0, whole_swipe_up() * 0.4, 8, 100),
        );
        assert!(completed(&events).is_empty(), "{events:?}");
        assert_eq!(kinds(&events).last(), Some(&GestureEventKind::Cancel));
    }

    #[test]
    fn reversing_before_the_fingers_lift_cancels_the_gesture() {
        let mut recognizer = preset();
        let mut stream = swipe_up(0, whole_swipe_up(), 8);
        // Take the end off and push the gesture back down again.
        stream.pop();
        for index in 0..8 {
            stream.push(CompositorGesture::swipe(
                CompositorPhase::Update,
                4,
                0.0,
                whole_swipe_up() / 8.0,
                200 + index * 16,
            ));
        }
        stream.push(CompositorGesture::swipe(
            CompositorPhase::End,
            4,
            0.0,
            0.0,
            400,
        ));
        let events = replay(&mut recognizer, &stream);
        assert!(completed(&events).is_empty(), "{events:?}");
        assert!(kinds(&events).contains(&GestureEventKind::Cancel));
    }

    #[test]
    fn a_compositor_cancel_cancels_whatever_was_under_way() {
        let mut recognizer = preset();
        let mut stream = swipe_up(0, whole_swipe_up(), 8);
        stream.pop();
        stream.push(CompositorGesture::swipe(
            CompositorPhase::Cancel,
            4,
            0.0,
            0.0,
            200,
        ));
        let events = replay(&mut recognizer, &stream);
        assert_eq!(kinds(&events).last(), Some(&GestureEventKind::Cancel));
        assert!(completed(&events).is_empty());
        assert!(!recognizer.is_live());

        // And the next gesture is recognized normally rather than being
        // swallowed by the cancelled one.
        let events = replay(&mut recognizer, &swipe_up(1_000, whole_swipe_up(), 8));
        assert_eq!(completed(&events), vec!["overview"]);
    }

    #[test]
    fn a_four_contact_pinch_is_the_launcher_and_a_spread_is_show_desktop() {
        let mut recognizer = preset();
        let events = replay(&mut recognizer, &pinch_to(0, 0.5, 8));
        assert_eq!(completed(&events), vec!["launcher"]);

        let mut recognizer = preset();
        let events = replay(&mut recognizer, &pinch_to(0, 1.5, 8));
        assert_eq!(completed(&events), vec!["show-desktop"]);
    }

    /// The honesty rule, asserted: the compositor sees four contacts and no
    /// thumb, and the preset's thumb-and-three pinch is still recognized —
    /// because this module assumes the thumb where assuming it is unambiguous.
    #[test]
    fn a_thumb_is_assumed_only_where_it_cannot_shadow_another_gesture() {
        let preset = mac_style().gestures;
        assert!(assumes_thumb(&preset, CompositorGestureKind::Pinch, 4));
        assert!(!assumes_thumb(&preset, CompositorGestureKind::Swipe, 4));
        assert!(!assumes_thumb(&preset, CompositorGestureKind::Pinch, 2));

        // Add a four-finger pinch that wants no thumb, and the thumb can no
        // longer be assumed: the two are the same four contacts here.
        let mut ambiguous = preset;
        ambiguous.push(
            GestureDefinition::new(
                "four-finger-pinch",
                GestureShape::Pinch,
                4,
                false,
                None,
                better_actions::DesktopAction::VolumeMute,
            )
            .unwrap(),
        );
        assert!(!assumes_thumb(&ambiguous, CompositorGestureKind::Pinch, 4));
    }

    #[test]
    fn the_cooldown_swallows_a_repeat_the_same_way_a_replayed_stream_does() {
        let mut recognizer = preset();
        assert_eq!(
            completed(&replay(&mut recognizer, &swipe_up(0, whole_swipe_up(), 8))),
            vec!["overview"]
        );
        let inside = replay(&mut recognizer, &swipe_up(200, whole_swipe_up(), 8));
        assert!(completed(&inside).is_empty(), "{inside:?}");
        let outside = replay(&mut recognizer, &swipe_up(1_000, whole_swipe_up(), 8));
        assert_eq!(completed(&outside), vec!["overview"]);
    }

    #[test]
    fn changing_the_finger_count_mid_gesture_cancels() {
        let mut recognizer = preset();
        let mut stream = swipe_up(0, whole_swipe_up(), 8);
        stream.pop();
        stream.push(CompositorGesture::swipe(
            CompositorPhase::Update,
            3,
            0.0,
            -10.0,
            200,
        ));
        let events = replay(&mut recognizer, &stream);
        assert!(completed(&events).is_empty());
        assert_eq!(kinds(&events).last(), Some(&GestureEventKind::Cancel));
    }

    #[test]
    fn an_update_with_no_begin_behind_it_is_ignored_rather_than_measured() {
        let mut recognizer = preset();
        let stray = CompositorGesture::swipe(CompositorPhase::Update, 4, 0.0, -200.0, 10);
        assert!(recognizer.observe(&stray).is_empty());
        assert!(!recognizer.is_live());
    }

    #[test]
    fn the_frame_health_counters_see_the_compositors_own_stalls() {
        let mut recognizer = preset();
        let mut stream = swipe_up(0, whole_swipe_up(), 8);
        // A quarter of a second with nothing delivered.
        for event in stream.iter_mut().skip(4) {
            event.at_ms += 250;
        }
        replay(&mut recognizer, &stream);
        assert!(
            recognizer.recognizer().health().dropped >= 7,
            "{:?}",
            recognizer.recognizer().health()
        );
    }

    #[test]
    fn a_wire_event_becomes_the_gesture_it_describes_and_nonsense_is_refused() {
        use touchpad_session::ShellGestureEvent;

        let swipe = ShellGestureEvent::Swipe {
            phase: 1,
            fingers: 4,
            dx: -3.5,
            dy: -12.0,
            at_ms: 42,
            device: None,
        };
        assert_eq!(
            CompositorGesture::from_shell(&swipe),
            Some(CompositorGesture::swipe(
                CompositorPhase::Update,
                4,
                -3.5,
                -12.0,
                42
            ))
        );

        let pinch = ShellGestureEvent::Pinch {
            phase: 0,
            fingers: 4,
            scale: 0.8,
            angle_delta: 0.1,
            at_ms: 7,
            device: None,
        };
        assert_eq!(
            CompositorGesture::from_shell(&pinch),
            Some(CompositorGesture::pinch(
                CompositorPhase::Begin,
                4,
                0.8,
                0.1,
                7
            ))
        );

        // A phase this build does not know, and a contact count no hand has.
        assert_eq!(
            CompositorGesture::from_shell(&ShellGestureEvent::Swipe {
                phase: 9,
                fingers: 4,
                dx: 0.0,
                dy: 0.0,
                at_ms: 0,
                device: None,
            }),
            None
        );
        assert_eq!(
            CompositorGesture::from_shell(&ShellGestureEvent::Swipe {
                phase: 1,
                fingers: 4_000,
                dx: 0.0,
                dy: 0.0,
                at_ms: 0,
                device: None,
            }),
            None
        );
    }

    #[test]
    fn an_unknown_phase_number_is_refused_rather_than_guessed_at() {
        for value in 0..4 {
            assert!(CompositorPhase::from_wire(value).is_some());
        }
        assert_eq!(CompositorPhase::from_wire(4), None);
        assert_eq!(CompositorPhase::from_wire(u32::MAX), None);
        for phase in [
            CompositorPhase::Begin,
            CompositorPhase::Update,
            CompositorPhase::End,
            CompositorPhase::Cancel,
        ] {
            assert_eq!(CompositorPhase::from_wire(phase.wire()), Some(phase));
        }
    }
}
