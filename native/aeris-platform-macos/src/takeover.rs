//! Takeover detection, fed by the event tap: physical keys, clicks, wheel and a real burst of
//! pointer movement mean the user is taking over; Escape twice in a row stops the task. Aeris's
//! own injected input never counts. Same rules as the Windows hooks; portable and clock-injected
//! so it is unit-tested everywhere.

use std::time::{Duration, Instant};

use crate::keymap::MODIFIER_FLAGS;

/// Two Escape presses closer than this stop the task.
pub(crate) const ESC_WINDOW: Duration = Duration::from_millis(600);
/// At most one takeover report this often.
pub(crate) const REPORT_EVERY: Duration = Duration::from_millis(250);
/// Physical pointer travel (points, |dx| + |dy|) that counts as the user moving the mouse.
pub(crate) const MOUSE_TRAVEL: f64 = 6.0;
/// Movement further apart than this starts a new burst (slow jitter does not add up).
pub(crate) const TRAVEL_WINDOW: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signal {
    UserInput { keyboard: bool },
    EscapeTwice,
}

#[derive(Debug, Default)]
pub(crate) struct Takeover {
    last_escape: Option<Instant>,
    last_report: Option<Instant>,
    /// Last pointer position seen, from any source (Aeris's moves included).
    last_mouse: Option<(f64, f64)>,
    /// Physical travel within the current burst of movement.
    travel: f64,
    last_physical_move: Option<Instant>,
    /// Modifier flags seen last (FlagsChanged carries the new state, not the key's direction).
    flags: u64,
}

impl Takeover {
    fn report(&mut self, now: Instant, keyboard: bool, out: &mut Vec<Signal>) {
        if self
            .last_report
            .is_none_or(|t| now.saturating_duration_since(t) >= REPORT_EVERY)
        {
            self.last_report = Some(now);
            out.push(Signal::UserInput { keyboard });
        }
    }

    /// A key went down (key-up events are not reported here).
    pub(crate) fn on_key_down(
        &mut self,
        now: Instant,
        is_escape: bool,
        autorepeat: bool,
        injected: bool,
    ) -> Vec<Signal> {
        let mut out = Vec::new();
        if injected {
            return out;
        }
        if is_escape && !autorepeat {
            if self
                .last_escape
                .is_some_and(|t| now.saturating_duration_since(t) <= ESC_WINDOW)
            {
                self.last_escape = None;
                out.push(Signal::EscapeTwice);
            } else {
                self.last_escape = Some(now);
            }
        }
        self.report(now, true, &mut out);
        out
    }

    /// A modifier changed: pressing one is input, releasing one is not.
    pub(crate) fn on_flags(&mut self, now: Instant, flags: u64, injected: bool) -> Vec<Signal> {
        let mut out = Vec::new();
        let flags = flags & MODIFIER_FLAGS;
        let pressed = flags & !self.flags != 0;
        self.flags = flags;
        if pressed && !injected {
            self.report(now, true, &mut out);
        }
        out
    }

    /// Pointer event: `is_move` for moves and drags; buttons and wheel always count.
    pub(crate) fn on_mouse(
        &mut self,
        now: Instant,
        p: (f64, f64),
        is_move: bool,
        injected: bool,
    ) -> Vec<Signal> {
        let mut out = Vec::new();
        let previous = self.last_mouse.replace(p);
        if injected {
            return out; // Aeris's own pointer movement
        }
        if !is_move {
            self.report(now, false, &mut out);
            return out;
        }
        if self
            .last_physical_move
            .is_none_or(|t| now.saturating_duration_since(t) > TRAVEL_WINDOW)
        {
            self.travel = 0.0; // a new burst: old jitter does not add up
        }
        self.last_physical_move = Some(now);
        if let Some(last) = previous {
            self.travel += (p.0 - last.0).abs() + (p.1 - last.1).abs();
        }
        if self.travel >= MOUSE_TRAVEL {
            self.travel = 0.0;
            self.report(now, false, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{FLAG_COMMAND, FLAG_NUMERIC_PAD, FLAG_SHIFT};

    fn later(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn aeris_pointer_moves_are_not_a_takeover() {
        let mut s = Takeover::default();
        let t = Instant::now();
        assert!(s.on_mouse(t, (0.0, 0.0), true, false).is_empty());
        // Aeris moved the pointer far away, then 1 pt of sensor jitter.
        assert!(
            s.on_mouse(later(t, 5), (900.0, 700.0), true, true)
                .is_empty()
        );
        assert!(
            s.on_mouse(later(t, 10), (901.0, 700.0), true, false)
                .is_empty()
        );
    }

    #[test]
    fn physical_movement_is_a_takeover() {
        let mut s = Takeover::default();
        let t = Instant::now();
        assert!(s.on_mouse(t, (100.0, 100.0), true, false).is_empty());
        assert_eq!(
            s.on_mouse(later(t, 16), (104.0, 103.0), true, false),
            vec![Signal::UserInput { keyboard: false }]
        );
    }

    #[test]
    fn slow_jitter_does_not_add_up() {
        let mut s = Takeover::default();
        let t = Instant::now();
        assert!(s.on_mouse(t, (10.0, 10.0), true, false).is_empty());
        assert!(
            s.on_mouse(later(t, 10), (13.0, 10.0), true, false)
                .is_empty()
        );
        assert!(
            s.on_mouse(later(t, 1010), (16.0, 10.0), true, false)
                .is_empty()
        );
    }

    #[test]
    fn clicks_and_keys_always_count_but_reports_are_throttled() {
        let mut s = Takeover::default();
        let t = Instant::now();
        assert_eq!(
            s.on_mouse(t, (1.0, 1.0), false, false),
            vec![Signal::UserInput { keyboard: false }]
        );
        assert!(
            s.on_mouse(later(t, 50), (1.0, 1.0), false, false)
                .is_empty()
        );
        assert_eq!(
            s.on_key_down(later(t, 300), false, false, false),
            vec![Signal::UserInput { keyboard: true }]
        );
    }

    #[test]
    fn escape_twice_stops_and_injected_keys_are_ignored() {
        let mut s = Takeover::default();
        let t = Instant::now();
        assert!(s.on_key_down(t, true, false, true).is_empty()); // Aeris's own Escape
        let first = s.on_key_down(later(t, 10), true, false, false);
        assert_eq!(first, vec![Signal::UserInput { keyboard: true }]);
        let second = s.on_key_down(later(t, 200), true, false, false);
        assert_eq!(second, vec![Signal::EscapeTwice]);
    }

    #[test]
    fn escapes_far_apart_or_held_down_are_not_a_double_escape() {
        let mut s = Takeover::default();
        let t = Instant::now();
        s.on_key_down(t, true, false, false);
        let late = s.on_key_down(later(t, 2000), true, false, false);
        assert!(!late.contains(&Signal::EscapeTwice));
        let mut held = Takeover::default();
        held.on_key_down(t, true, false, false);
        let repeat = held.on_key_down(later(t, 100), true, true, false);
        assert!(!repeat.contains(&Signal::EscapeTwice));
    }

    #[test]
    fn pressing_a_modifier_counts_and_releasing_it_does_not() {
        let mut s = Takeover::default();
        let t = Instant::now();
        assert_eq!(
            s.on_flags(t, FLAG_SHIFT | FLAG_NUMERIC_PAD, false),
            vec![Signal::UserInput { keyboard: true }]
        );
        assert!(s.on_flags(later(t, 400), 0, false).is_empty());
        // Aeris's own Command press is not the user.
        assert!(s.on_flags(later(t, 800), FLAG_COMMAND, true).is_empty());
        assert!(s.on_flags(later(t, 900), 0, true).is_empty());
    }
}
