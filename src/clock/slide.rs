// SPDX-License-Identifier: GPL-3.0-only
//! The panel's slide between the clock and a product's activity, in clock
//! mode.
//!
//! Timed as the popup's page turns are (`app::pages`): a frame tick runs
//! only while the slide does, and the slide sets off fast and settles into
//! place. Unlike a page turn, it can turn back halfway: a recording that
//! ends as it starts sends the clock back from wherever the slide got to,
//! rather than jumping to the end first.
use std::time::Duration;

use cosmic::iced::time::Instant;

/// How long the clock and the activity take to swap.
pub const CLOCK_SLIDE: Duration = Duration::from_millis(300);

/// Which of the two the panel shows, and the slide to it while that lasts.
#[derive(Debug, Default, Clone, Copy)]
pub struct Slide {
    /// The activity is shown, or on its way in; otherwise the clock.
    activity: bool,
    turn: Option<Turn>,
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    /// When the slide would have started, had it come all the way: a slide
    /// that turned back starts partway.
    started: Instant,
    /// How much of [`CLOCK_SLIDE`] has passed, from 0 to 1.
    elapsed: f32,
}

/// How far a slide has come after `elapsed` of its time: fast at first,
/// settling as it lands. The popup's pages ease the same way.
fn ease(elapsed: f32) -> f32 {
    1.0 - (1.0 - elapsed).powi(3)
}

impl Slide {
    /// Whether the activity is shown, or on its way in.
    pub fn activity(&self) -> bool {
        self.activity
    }

    /// Slide to the activity (`true`) or back to the clock. Already headed
    /// there, nothing changes; headed the other way, the slide turns back
    /// from where it is.
    pub fn show(&mut self, activity: bool, now: Instant) {
        if activity == self.activity {
            return;
        }
        // How far the slide is from where it now heads: all the way at
        // rest, or as far as it came the other way.
        let back = self.turn.map_or(1.0, |turn| ease(turn.elapsed));
        // The point of the new slide's time where it is that far from home:
        // the inverse of `ease` for `1 - back` of the way.
        let elapsed = 1.0 - back.cbrt();
        self.activity = activity;
        self.turn = Some(Turn {
            started: now.checked_sub(CLOCK_SLIDE.mul_f32(elapsed)).unwrap_or(now),
            elapsed,
        });
    }

    /// Time passed: the slide moves on, and ends once it has taken
    /// [`CLOCK_SLIDE`].
    pub fn tick(&mut self, now: Instant) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        let elapsed =
            now.saturating_duration_since(turn.started).as_secs_f32() / CLOCK_SLIDE.as_secs_f32();
        if elapsed >= 1.0 {
            self.turn = None;
        } else {
            turn.elapsed = elapsed;
        }
    }

    pub fn sliding(&self) -> bool {
        self.turn.is_some()
    }

    /// Where the slide is: 0 with the clock in place, 1 with the activity.
    pub fn position(&self) -> f32 {
        let toward = self.turn.map_or(1.0, |turn| ease(turn.elapsed));
        if self.activity { toward } else { 1.0 - toward }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, fraction: f32) -> Instant {
        start + CLOCK_SLIDE.mul_f32(fraction)
    }

    #[test]
    fn it_rests_on_the_clock() {
        let slide = Slide::default();
        assert!(!slide.activity() && !slide.sliding());
        assert!(slide.position().abs() < f32::EPSILON);
    }

    #[test]
    fn the_activity_slides_in_eased_and_comes_to_rest() {
        let start = Instant::now();
        let mut slide = Slide::default();
        slide.show(true, start);
        assert!(slide.sliding());
        assert!(slide.position().abs() < 0.001);

        slide.tick(after(start, 0.5));
        let halfway = slide.position();
        assert!(halfway > 0.5 && halfway < 1.0, "{halfway}");

        slide.tick(after(start, 1.0));
        assert!(!slide.sliding());
        assert!((slide.position() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_clock_slides_back_the_other_way() {
        let start = Instant::now();
        let mut slide = Slide::default();
        slide.show(true, start);
        slide.tick(after(start, 1.0));

        let back = after(start, 2.0);
        slide.show(false, back);
        assert!(
            (slide.position() - 1.0).abs() < 0.001,
            "it starts from the activity"
        );
        slide.tick(after(back, 0.5));
        assert!(slide.position() < 0.5, "eased toward the clock");
        slide.tick(after(back, 1.0));
        assert!(!slide.sliding() && slide.position().abs() < f32::EPSILON);
    }

    /// Turned back partway, the slide goes back from where it was rather
    /// than jumping, and takes less than a whole slide to get home.
    #[test]
    fn a_slide_turned_back_partway_carries_on_from_where_it_is() {
        let start = Instant::now();
        let mut slide = Slide::default();
        slide.show(true, start);
        slide.tick(after(start, 0.3));
        let reached = slide.position();

        let turn = after(start, 0.3);
        slide.show(false, turn);
        assert!(
            (slide.position() - reached).abs() < 0.001,
            "{} != {reached}",
            slide.position()
        );
        slide.tick(after(turn, 0.9));
        assert!(
            !slide.sliding(),
            "the way back is shorter than a whole slide"
        );
    }

    #[test]
    fn showing_what_is_shown_moves_nothing() {
        let mut slide = Slide::default();
        slide.show(false, Instant::now());
        assert!(!slide.sliding());
    }
}
