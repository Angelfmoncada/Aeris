//! Input details macOS leaves to the poster of synthetic events: the click count that turns two
//! clicks into a double click, how text becomes key presses, and wheel amounts. Portable so it is
//! unit-tested everywhere.

use std::time::{Duration, Instant};

use aeris_protocol::ScrollDirection;

/// Maximum distance (points) between the presses of one multi-click.
pub(crate) const CLICK_SLOP: f64 = 4.0;
/// Lines scrolled per wheel click (a Windows wheel notch is three lines).
pub(crate) const LINES_PER_CLICK: i32 = 3;
pub(crate) const MAX_WHEEL_CLICKS: u32 = 30;

/// Click count of successive presses (macOS apps read it from the event, synthetic events must
/// carry it themselves).
#[derive(Debug, Default)]
pub(crate) struct ClickCounter {
    last: Option<(u8, Instant, (f64, f64), i64)>,
}

impl ClickCounter {
    /// Count for a press of `button` at `at`: 1, 2 or 3 (triple clicks select paragraphs).
    pub(crate) fn press(
        &mut self,
        button: u8,
        at: (f64, f64),
        now: Instant,
        interval: Duration,
    ) -> i64 {
        let count = match self.last {
            Some((b, t, p, n))
                if b == button
                    && now.saturating_duration_since(t) <= interval
                    && (at.0 - p.0).abs() <= CLICK_SLOP
                    && (at.1 - p.1).abs() <= CLICK_SLOP =>
            {
                if n >= 3 {
                    1
                } else {
                    n + 1
                }
            }
            _ => 1,
        };
        self.last = Some((button, now, at, count));
        count
    }

    /// Count to put on the release that follows a press.
    pub(crate) fn current(&self, button: u8) -> i64 {
        match self.last {
            Some((b, _, _, n)) if b == button => n,
            _ => 1,
        }
    }
}

/// One step of typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextPiece {
    Enter,
    Tab,
    /// One character as UTF-16 (`len` is 1 or 2 units).
    Char {
        units: [u16; 2],
        len: usize,
    },
}

/// Typing steps for `text`: line breaks (any convention) become Enter, tabs become Tab.
pub(crate) fn text_pieces(text: &str) -> Vec<TextPiece> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .chars()
        .map(|c| match c {
            '\n' => TextPiece::Enter,
            '\t' => TextPiece::Tab,
            other => {
                let mut units = [0u16; 2];
                let len = other.encode_utf16(&mut units).len();
                TextPiece::Char { units, len }
            }
        })
        .collect()
}

/// (vertical, horizontal) wheel deltas in lines; positive is up and left, as on macOS.
pub(crate) fn wheel_lines(direction: ScrollDirection, clicks: u32) -> (i32, i32) {
    let lines = LINES_PER_CLICK * clicks.min(MAX_WHEEL_CLICKS) as i32;
    match direction {
        ScrollDirection::Up => (lines, 0),
        ScrollDirection::Down => (-lines, 0),
        ScrollDirection::Left => (0, lines),
        ScrollDirection::Right => (0, -lines),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: Duration = Duration::from_millis(500);

    #[test]
    fn quick_presses_in_place_make_double_and_triple_clicks() {
        let mut c = ClickCounter::default();
        let t = Instant::now();
        assert_eq!(c.press(0, (10.0, 10.0), t, INTERVAL), 1);
        assert_eq!(c.current(0), 1);
        let t2 = t + Duration::from_millis(150);
        assert_eq!(c.press(0, (11.0, 12.0), t2, INTERVAL), 2);
        assert_eq!(c.current(0), 2);
        let t3 = t2 + Duration::from_millis(150);
        assert_eq!(c.press(0, (11.0, 12.0), t3, INTERVAL), 3);
        let t4 = t3 + Duration::from_millis(150);
        assert_eq!(c.press(0, (11.0, 12.0), t4, INTERVAL), 1);
    }

    #[test]
    fn slow_far_or_other_button_presses_start_over() {
        let mut c = ClickCounter::default();
        let t = Instant::now();
        c.press(0, (10.0, 10.0), t, INTERVAL);
        let slow = t + Duration::from_millis(900);
        assert_eq!(c.press(0, (10.0, 10.0), slow, INTERVAL), 1);
        let near = slow + Duration::from_millis(100);
        assert_eq!(c.press(0, (40.0, 10.0), near, INTERVAL), 1);
        let other = near + Duration::from_millis(100);
        assert_eq!(c.press(1, (40.0, 10.0), other, INTERVAL), 1);
        assert_eq!(c.current(0), 1);
    }

    #[test]
    fn text_becomes_characters_enter_and_tab() {
        let pieces = text_pieces("a\r\nb\tñ😀\rz");
        assert_eq!(pieces.len(), 8);
        assert_eq!(
            pieces[0],
            TextPiece::Char {
                units: [0x61, 0],
                len: 1
            }
        );
        assert_eq!(pieces[1], TextPiece::Enter);
        assert_eq!(pieces[3], TextPiece::Tab);
        assert_eq!(
            pieces[5],
            TextPiece::Char {
                units: [0xD83D, 0xDE00],
                len: 2
            }
        );
        assert_eq!(pieces[6], TextPiece::Enter);
        assert!(text_pieces("").is_empty());
    }

    #[test]
    fn wheel_directions_and_limits() {
        assert_eq!(wheel_lines(ScrollDirection::Up, 1), (3, 0));
        assert_eq!(wheel_lines(ScrollDirection::Down, 2), (-6, 0));
        assert_eq!(wheel_lines(ScrollDirection::Left, 1), (0, 3));
        assert_eq!(wheel_lines(ScrollDirection::Right, 1), (0, -3));
        assert_eq!(wheel_lines(ScrollDirection::Down, 500), (-90, 0));
        assert_eq!(wheel_lines(ScrollDirection::Up, 0), (0, 0));
    }
}
