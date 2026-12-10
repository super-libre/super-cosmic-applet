// SPDX-License-Identifier: GPL-3.0-only
//! Clock mode: the time on the panel while no product is active, and the
//! calendar in the popup, as COSMIC's own clock applet has them.
//!
//! Much of it is ported from cosmic-applet-time, pop-os/cosmic-applets,
//! GPL-3.0-only; each file that carries its code says so. The applet's
//! side of it, the messages and what it does with them, is in
//! `app::clock`.
pub mod calendar;
pub mod config;
pub mod format;
pub mod slide;
pub mod system;

use cosmic::applet::token::subscription::{TokenRequest, TokenUpdate};
use cosmic::{
    cctk::sctk::reexports::calloop,
    iced::{Rectangle, time::Instant},
    widget::rectangle_tracker::{RectangleTracker, RectangleUpdate},
};
use icu::locale::Locale;
use jiff::{Zoned, tz::TimeZone};

use calendar::Calendar;
use config::TimeAppletConfig;
use slide::Slide;

#[derive(Debug, Clone)]
pub enum ClockMessage {
    /// A second or a minute passed, or the system woke: read the time again.
    Tick,
    /// The system's time zone, as timedated reports it.
    TimezoneChanged(String),
    /// COSMIC's clock settings, as COSMIC Settings saved them.
    ConfigChanged(TimeAppletConfig),
    /// Pick a day of the month the calendar shows.
    SelectDay(i8),
    PreviousMonth,
    NextMonth,
    /// Open COSMIC Settings on its date and time page.
    OpenDateTimeSettings,
    /// The compositor's activation token, for COSMIC Settings to open
    /// focused.
    Token(TokenUpdate),
    /// Where the panel button is, for the popup to open under it.
    Rectangle(RectangleUpdate<u32>),
    /// Time passed while the clock and the activity slide.
    SlideTick(Instant),
}

/// What the panel shows in the clock's stead while a product is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Activity {
    /// A product's live audio.
    #[default]
    Visualization,
    /// Dictation's words so far, in place of its live audio.
    Transcript,
    /// A product's working animation.
    Working,
    /// The box a visualization fills, while its size changes.
    SizePreview,
}

/// Clock mode's state.
pub struct Clock {
    /// The time shown.
    pub now: Zoned,
    /// The zone timedated last reported, once it has.
    timezone: Option<TimeZone>,
    pub calendar: Calendar,
    pub config: TimeAppletConfig,
    /// The locale the dates and times are written in.
    pub locale: Locale,
    pub slide: Slide,
    /// What the activity side of the slide last showed, to draw it while
    /// it slides out after the activity is over.
    pub activity: Activity,
    pub rectangle_tracker: Option<RectangleTracker<u32>>,
    /// The panel button's bounds, as the tracker last reported them.
    pub rectangle: Rectangle,
    /// Where to ask the compositor for an activation token, once the
    /// token subscription is up.
    pub token_tx: Option<calloop::channel::Sender<TokenRequest>>,
}

impl Clock {
    /// The clock at `now`, writing in `locale`, with COSMIC's defaults until
    /// its settings arrive.
    pub fn new(now: Zoned, locale: Locale) -> Self {
        Self {
            calendar: Calendar::on(now.date()),
            now,
            timezone: None,
            config: TimeAppletConfig::default(),
            locale,
            slide: Slide::default(),
            activity: Activity::default(),
            rectangle_tracker: None,
            rectangle: Rectangle::default(),
            token_tx: None,
        }
    }

    /// The clock now, in the system's locale.
    pub fn system() -> Self {
        Self::new(Zoned::now(), format::system_locale())
    }

    /// Read the time again, in the zone timedated reported if it has.
    pub fn tick(&mut self) {
        let now = Zoned::now();
        self.set_now(match &self.timezone {
            Some(tz) => now.with_time_zone(tz.clone()),
            None => now,
        });
    }

    /// Show `now`. Past midnight, today moves on with it; the day picked
    /// stays.
    pub fn set_now(&mut self, now: Zoned) {
        self.calendar.today = now.date();
        self.now = now;
    }

    /// Follow the zone timedated reports. A zone the system's database
    /// doesn't know keeps the one the clock has.
    pub fn set_timezone(&mut self, name: &str) {
        match TimeZone::get(name) {
            Ok(tz) => {
                self.timezone = Some(tz);
                self.tick();
                self.calendar = Calendar::on(self.now.date());
            }
            Err(e) => log::warn!("Unknown time zone {name:?}: {e}"),
        }
    }

    /// The popup opens on today.
    pub fn popup_opened(&mut self) {
        self.calendar = Calendar::on(self.now.date());
    }
}
