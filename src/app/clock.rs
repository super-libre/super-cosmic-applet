// SPDX-License-Identifier: GPL-3.0-only
//! The applet's side of clock mode: what it listens to, what it does with
//! the clock's messages, and when the panel slides between the clock and a
//! product's activity.
//!
//! Partly ported from cosmic-applet-time, pop-os/cosmic-applets,
//! GPL-3.0-only (`cosmic-applet-time/src/window.rs`, its `subscription` and
//! `update`). Copyright 2023 System76.
use std::time::Duration;

use cosmic::{
    app as cosmic_app,
    applet::token::subscription::{TokenRequest, TokenUpdate, activation_token_subscription},
    iced::{Rectangle, Subscription, time::Instant},
    widget::rectangle_tracker::{RectangleUpdate, rectangle_tracker_subscription},
};
use log::{debug, warn};

use super::SuperApplet;
use crate::app::Message;
use crate::clock::{
    Activity, ClockMessage,
    config::{CONFIG_ID, TimeAppletConfig},
    system,
};
use crate::features::Feature;
use crate::models::state::Phase;

/// What opens COSMIC Settings on its date and time page.
const DATETIME_SETTINGS: [&str; 2] = ["cosmic-settings", "time"];

impl SuperApplet {
    /// What clock mode listens to: the time, the time zone, waking from
    /// sleep, COSMIC's clock settings, where the panel button is, the
    /// compositor's activation tokens, and while the panel slides, every
    /// frame. Nothing on a side.
    pub(super) fn clock_subscriptions(&self) -> Vec<Subscription<Message>> {
        let Some(clock) = &self.clock else {
            return Vec::new();
        };
        let mut subs = vec![
            // Keyed by the period: a change of it restarts the ticks.
            Subscription::run_with(clock.config.ticks_every_second(), system::ticks),
            Subscription::run(system::timezone),
            Subscription::run(system::wake_from_sleep),
            self.core
                .watch_config::<TimeAppletConfig>(CONFIG_ID)
                .map(|update| {
                    // A setting the user never changed has no file, which
                    // reads as an error; its default stands.
                    for e in update.errors {
                        debug!("COSMIC's clock settings: {e}");
                    }
                    Message::Clock(ClockMessage::ConfigChanged(update.config))
                }),
            rectangle_tracker_subscription(0)
                .map(|(_, update)| Message::Clock(ClockMessage::Rectangle(update))),
            activation_token_subscription(0).map(|u| Message::Clock(ClockMessage::Token(u))),
        ];
        if clock.slide.sliding() {
            // Every frame, for a smooth slide.
            subs.push(
                cosmic::iced::time::every(Duration::from_millis(16))
                    .map(|now| Message::Clock(ClockMessage::SlideTick(now))),
            );
        }
        subs
    }

    pub(super) fn clock_message(&mut self, message: ClockMessage) -> cosmic_app::Task<Message> {
        let Some(clock) = &mut self.clock else {
            return cosmic_app::Task::none();
        };
        match message {
            ClockMessage::Tick => clock.tick(),
            ClockMessage::TimezoneChanged(name) => clock.set_timezone(&name),
            ClockMessage::ConfigChanged(config) => clock.config = config,
            ClockMessage::SelectDay(day) => clock.calendar.select_day(day),
            ClockMessage::PreviousMonth => clock.calendar.previous_month(),
            ClockMessage::NextMonth => clock.calendar.next_month(),
            ClockMessage::OpenDateTimeSettings => {
                // With a token the compositor lets COSMIC Settings take the
                // focus; without the token subscription up, it opens anyway.
                if let Some(tx) = &clock.token_tx {
                    let request = TokenRequest {
                        app_id: <Self as cosmic::Application>::APP_ID.to_string(),
                        exec: DATETIME_SETTINGS.join(" "),
                    };
                    if tx.send(request).is_ok() {
                        return cosmic_app::Task::none();
                    }
                }
                Self::open_datetime_settings(None);
            }
            ClockMessage::Token(update) => match update {
                TokenUpdate::Init(tx) => clock.token_tx = Some(tx),
                TokenUpdate::Finished => clock.token_tx = None,
                TokenUpdate::ActivationToken { token, .. } => {
                    Self::open_datetime_settings(token.as_deref());
                }
            },
            ClockMessage::Rectangle(update) => match update {
                RectangleUpdate::Rectangle((_, rectangle)) => clock.rectangle = rectangle,
                RectangleUpdate::Init(tracker) => clock.rectangle_tracker = Some(tracker),
            },
            ClockMessage::SlideTick(now) => clock.slide.tick(now),
        }
        cosmic_app::Task::none()
    }

    /// Open COSMIC Settings on its date and time page, focused when the
    /// compositor gave a `token`.
    fn open_datetime_settings(token: Option<&str>) {
        let [program, page] = DATETIME_SETTINGS;
        let mut command = std::process::Command::new(program);
        command.arg(page);
        if let Some(token) = token {
            command.env("XDG_ACTIVATION_TOKEN", token);
            command.env("DESKTOP_STARTUP_ID", token);
        }
        if let Err(e) = Self::spawn_detached(&mut command) {
            warn!("Failed to open COSMIC Settings: {e}");
        }
    }

    /// What the panel shows in place of the icon, or the clock, if
    /// anything: the product in front's live audio or its working
    /// animation, when the user has visualizations on, or the size being
    /// set. Dictation's live audio gives way to its words once the first
    /// of them arrive, when the user has the live transcript on.
    pub(super) fn panel_activity(&self) -> Option<Activity> {
        let front = self.front().map(|p| &self.link(p).phase);
        let show = self.config.ui.show_visualization;
        if show && front.is_some_and(Phase::has_live_audio) {
            Some(if self.shows_words() {
                Activity::Transcript
            } else {
                Activity::Visualization
            })
        } else if show && front.is_some_and(Phase::is_working) {
            Some(Activity::Working)
        } else if self.size_preview.showing() {
            Some(Activity::SizePreview)
        } else {
            None
        }
    }

    /// Whether the panel shows dictation's words rather than its audio:
    /// dictation is in front, this applet reads its words, and some have
    /// arrived.
    fn shows_words(&self) -> bool {
        self.front() == Some(Feature::Stt)
            && self.reads_transcripts()
            && !self.transcript.is_empty()
    }

    /// In clock mode, slide to what the panel should show: the activity
    /// while there is one, the clock otherwise. Run after every message,
    /// since any of them may start or end one.
    pub(super) fn sync_clock_slide(&mut self, now: Instant) {
        let activity = self.panel_activity();
        let Some(clock) = &mut self.clock else {
            return;
        };
        if let Some(activity) = activity {
            clock.activity = activity;
        }
        clock.slide.show(activity.is_some(), now);
    }

    /// Where the popup should hang from: the panel button's bounds, once the
    /// tracker has reported them. The applet is as wide as its clock, so the
    /// panel's suggested slot, which the popup hangs from otherwise, may be
    /// only part of it.
    pub(super) fn clock_anchor(&self) -> Option<Rectangle<i32>> {
        let Rectangle {
            x,
            y,
            width,
            height,
        } = self.clock.as_ref()?.rectangle;
        #[allow(clippy::cast_possible_truncation)]
        (width > 0.0 && height > 0.0).then(|| Rectangle {
            x: x.max(1.0) as i32,
            y: y.max(1.0) as i32,
            width: width.max(1.0) as i32,
            height: height.max(1.0) as i32,
        })
    }
}

#[cfg(test)]
mod tests {
    //! Clock mode's handling, on an applet whose clock reads 14:07:09 on
    //! Saturday 5 December 2026.
    use cosmic::iced::time::Instant;

    use crate::app::testing::TestApplet;
    use crate::app::{DaemonMessage, Message};
    use crate::clock::{Activity, ClockMessage, slide::CLOCK_SLIDE};
    use crate::features::Feature::{Stt, Tts};

    fn applet() -> TestApplet {
        let mut applet = TestApplet::in_clock_mode(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);
        applet
    }

    fn settle(applet: &mut TestApplet) {
        applet.send(Message::Clock(ClockMessage::SlideTick(
            Instant::now() + CLOCK_SLIDE,
        )));
    }

    #[test]
    fn idle_it_rests_on_the_clock() {
        let applet = applet();
        assert_eq!(applet.applet.panel_activity(), None);
        assert!(!applet.clock().slide.activity() && !applet.clock().slide.sliding());
    }

    #[test]
    fn recording_slides_the_visualization_in_and_the_end_slides_it_out() {
        let mut applet = applet();
        applet.daemon(Stt, DaemonMessage::RecordingState(true));
        assert!(applet.clock().slide.activity() && applet.clock().slide.sliding());
        assert_eq!(applet.clock().activity, Activity::Visualization);
        settle(&mut applet);
        assert!(!applet.clock().slide.sliding());

        // Transcribing is activity too: no slide, the animation swaps in.
        applet.daemon(Stt, DaemonMessage::RecordingState(false));
        assert!(applet.clock().slide.activity() && !applet.clock().slide.sliding());
        assert_eq!(applet.clock().activity, Activity::Working);

        applet.daemon(Stt, DaemonMessage::TranscribingStopped);
        assert!(!applet.clock().slide.activity() && applet.clock().slide.sliding());
        assert_eq!(
            applet.clock().activity,
            Activity::Working,
            "what slides out is what showed"
        );
        settle(&mut applet);
        assert!(!applet.clock().slide.sliding());
    }

    /// The words slide in as the visualization does: the clock goes as the
    /// take starts, the bars give way to the words without a slide, and
    /// the clock comes back when the take is over.
    #[test]
    fn the_transcript_takes_the_visualizations_place_in_the_slide() {
        let mut applet = applet();
        applet.send(Message::SetLiveTranscript(true));
        applet.daemon(Stt, DaemonMessage::RecordingState(true));
        settle(&mut applet);
        assert_eq!(applet.clock().activity, Activity::Visualization);

        applet.daemon(
            Stt,
            DaemonMessage::PartialTranscript {
                text: "hello there".into(),
                source: crate::models::transcript::PreviewSource::Stream,
            },
        );
        assert!(applet.clock().slide.activity() && !applet.clock().slide.sliding());
        assert_eq!(applet.clock().activity, Activity::Transcript);

        applet
            .daemon(Stt, DaemonMessage::RecordingState(false))
            .daemon(Stt, DaemonMessage::TranscribingStopped);
        assert!(!applet.clock().slide.activity() && applet.clock().slide.sliding());
    }

    #[test]
    fn with_visualizations_off_the_clock_stays() {
        let mut applet = applet();
        applet.send(Message::SetShowVisualizations(false));
        applet.daemon(Tts, DaemonMessage::SpeakingState(true));
        assert!(!applet.clock().slide.activity());
    }

    /// Dragging the size slider shows the box the visualization fills in
    /// the clock's stead, as a side shows it in the icon's.
    #[test]
    fn the_size_being_set_slides_in_its_box() {
        let mut applet = applet();
        applet.send(Message::SetAppletWidth(200));
        assert!(applet.clock().slide.activity());
        assert_eq!(applet.clock().activity, Activity::SizePreview);
    }

    #[test]
    fn the_frame_tick_runs_only_while_the_panel_slides() {
        use cosmic::iced::advanced::subscription::into_recipes;
        let count = |applet: &TestApplet| {
            into_recipes(cosmic::Application::subscription(&applet.applet)).len()
        };
        let mut applet = applet();
        let resting = count(&applet);
        applet.daemon(Stt, DaemonMessage::RecordingState(true));
        assert_eq!(count(&applet), resting + 1);
        settle(&mut applet);
        assert_eq!(count(&applet), resting);
    }

    /// A side listens to none of the clock's sources.
    #[test]
    fn only_clock_mode_listens_for_the_time() {
        let side = TestApplet::new(&[Stt, Tts]);
        assert!(side.applet.clock_subscriptions().is_empty());
        assert_eq!(applet().applet.clock_subscriptions().len(), 6);
    }

    #[test]
    fn cosmics_clock_settings_are_taken() {
        let mut applet = applet();
        let mut theirs = applet.clock().config.clone();
        theirs.military_time = true;
        theirs.first_day_of_week = 0;
        applet.send(Message::Clock(ClockMessage::ConfigChanged(theirs.clone())));
        assert_eq!(applet.clock().config, theirs);
    }

    #[test]
    fn a_new_time_zone_moves_the_clock_and_an_unknown_one_doesnt() {
        let mut applet = applet();
        applet.send(Message::Clock(ClockMessage::TimezoneChanged(
            "Asia/Tokyo".into(),
        )));
        assert_eq!(
            applet.clock().now.time_zone().iana_name(),
            Some("Asia/Tokyo")
        );

        applet.send(Message::Clock(ClockMessage::TimezoneChanged(
            "Not/AZone".into(),
        )));
        assert_eq!(
            applet.clock().now.time_zone().iana_name(),
            Some("Asia/Tokyo")
        );
    }

    /// The popup opens on today, wherever the calendar was left.
    #[test]
    fn the_calendar_opens_on_today() {
        let mut applet = applet();
        applet
            .send(Message::Clock(ClockMessage::NextMonth))
            .send(Message::Clock(ClockMessage::SelectDay(9)));
        assert_ne!(
            applet.clock().calendar.selected,
            applet.clock().calendar.today
        );
        applet.clock_mut().popup_opened();
        assert_eq!(
            applet.clock().calendar.selected,
            applet.clock().calendar.today
        );
    }

    #[test]
    fn without_a_tracked_button_the_popup_hangs_from_the_panels_slot() {
        let mut applet = applet();
        assert_eq!(applet.applet.clock_anchor(), None);
        applet.send(Message::Clock(ClockMessage::Rectangle(
            cosmic::widget::rectangle_tracker::RectangleUpdate::Rectangle((
                0,
                cosmic::iced::Rectangle::new(
                    cosmic::iced::Point::new(10.0, 0.0),
                    cosmic::iced::Size::new(180.0, 48.0),
                ),
            )),
        )));
        assert_eq!(
            applet.applet.clock_anchor(),
            Some(cosmic::iced::Rectangle {
                x: 10,
                y: 1,
                width: 180,
                height: 48
            })
        );
    }
}
