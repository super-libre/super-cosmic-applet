// SPDX-License-Identifier: GPL-3.0-only
use std::rc::Rc;

use cosmic::{
    Element,
    iced::{
        Alignment, Length,
        widget::{self as iced_widget, Column, column, row},
    },
    theme::{self, Button},
    widget::{self, button, container, layer_container, mouse_area},
};

use super::SuperApplet;
use super::layout::AppletLayout;
use crate::app::Message;
use crate::clock::{Activity, Clock, format};
use crate::models::state::DaemonConnectionState;
use crate::models::theme::VisualizationSide;
use crate::ui::components::clock_slide::ClockSlide;
use crate::ui::views::{PopupContentParams, create_popup};

// Cache icon bytes to avoid allocation on every render.
static NORMAL_ICON: &[u8] = include_bytes!("../../resources/assets/super-cosmic-applet.svg");
static TRANSPARENT_ICON: &[u8] = include_bytes!("../../resources/assets/transparent-icon.svg");
static ERROR_ICON: &[u8] = include_bytes!("../../resources/assets/error-icon.svg");

impl SuperApplet {
    pub(super) fn view_applet(&self) -> Element<'_, Message> {
        // One box for every state, so switching between the icon and the
        // visualizations never resizes the panel around us.
        let layout = AppletLayout::compute(
            &self.core.applet,
            self.config.ui.show_visualization,
            self.visualization_length(&self.config),
        );

        if let Some(clock) = &self.clock {
            return self.view_clock_panel(clock, &layout);
        }

        if let Some(activity) = self.panel_activity() {
            // The press handler wraps the padded box, not the canvas inside
            // it, so the whole surface toggles the popup, as the icon button
            // does across its own padding.
            let element =
                mouse_area(self.activity_box(activity, &layout)).on_press(Message::TogglePopup);
            self.core.applet.autosize_window(element).into()
        } else {
            // The error glyph is monochrome line art and must follow the panel
            // theme to stay legible; the normal logo is full-color artwork that
            // a theme tint would flatten into a silhouette.
            let (icon_bytes, symbolic) = if self.needs_attention() {
                (ERROR_ICON, true)
            } else if self.config.ui.show_icon {
                (NORMAL_ICON, false)
            } else {
                (TRANSPARENT_ICON, false)
            };

            let icon_alignment = self.config.ui.icon_alignment.to_alignment();

            let icon_button =
                transparent_icon_button(icon_bytes, symbolic, &layout, icon_alignment);

            self.core.applet.autosize_window(icon_button).into()
        }
    }

    /// The panel's box for `activity`: the product in front's live audio,
    /// its working animation, or while the size slider moves, the box a
    /// visualization fills, as a soft block, so its real size is there to
    /// see.
    fn activity_box(&self, activity: Activity, layout: &AppletLayout) -> Element<'_, Message> {
        let content: Element<'_, Message> = match activity {
            Activity::Visualization => self.visualization.clone().into(),
            Activity::Transcript => self.ticker.clone().into(),
            Activity::Working => self.working_animation.clone().into(),
            Activity::SizePreview => container(widget::Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(|theme: &cosmic::Theme| container::Style {
                    background: Some(cosmic::iced::Background::Color(cosmic::iced::Color {
                        a: 0.22,
                        ..theme.cosmic().on_bg_color().into()
                    })),
                    border: cosmic::iced::Border {
                        radius: theme.cosmic().corner_radii.radius_s.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .into(),
        };
        container(content)
            .width(Length::Fixed(layout.total.width))
            .height(Length::Fixed(layout.total.height))
            .padding(layout.padding)
            .into()
    }

    /// Clock mode's panel: the clock, and a product's activity, which slides
    /// in across the panel while there is one. See [`ClockSlide`] for the
    /// box they share.
    fn view_clock_panel<'a>(
        &'a self,
        clock: &'a Clock,
        layout: &AppletLayout,
    ) -> Element<'a, Message> {
        let slide = &clock.slide;
        let activity: Element<'_, Message> = if slide.activity() || slide.sliding() {
            // Centered across the whole box, which takes the click anywhere.
            mouse_area(
                container(self.activity_box(clock.activity, layout))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .on_press(Message::TogglePopup)
            .into()
        } else if self.config.ui.show_visualization {
            // Out of sight, but holding the room a visualization takes, so
            // the box doesn't grow as one starts.
            widget::Space::new()
                .width(Length::Fixed(layout.total.width))
                .height(Length::Fixed(layout.total.height))
                .into()
        } else {
            widget::Space::new().into()
        };

        let panel = ClockSlide::new(
            self.clock_button(clock),
            activity,
            slide.position(),
            layout.horizontal,
        );
        let tracked: Element<'_, Message> = match &clock.rectangle_tracker {
            Some(tracker) => tracker.container(0, panel).ignore_bounds(true).into(),
            None => panel.into(),
        };
        self.core.applet.autosize_window(tracked).into()
    }

    /// The time, as COSMIC's clock shows it on this panel: on one line
    /// across a top or bottom panel, stacked word by word down a side one.
    /// A daemon that needs the user adds the error glyph after it, as a side
    /// shows it in place of its icon.
    ///
    /// Ported from cosmic-applet-time, pop-os/cosmic-applets, GPL-3.0-only
    /// (`cosmic-applet-time/src/window.rs`, `horizontal_layout`,
    /// `vertical_layout` and `view`). Copyright 2023 System76.
    fn clock_button<'a>(&'a self, clock: &'a Clock) -> Element<'a, Message> {
        let applet = &self.core.applet;
        let (icon_width, icon_height) = applet.suggested_size(true);
        let (major_padding, cross_padding) = applet.suggested_padding(true);
        let attention = self.needs_attention().then(|| {
            let size = f32::from(icon_width.min(icon_height)).clamp(12.0, 20.0);
            symbolic_icon(ERROR_ICON, size)
        });

        let content: Element<'_, Message> = if applet.is_horizontal() {
            row![
                applet.text(format::horizontal(&clock.config, &clock.locale, &clock.now)),
                // As tall as the panel, however small the text.
                container(
                    widget::space::vertical()
                        .height(Length::Fixed(f32::from(icon_height + 2 * cross_padding)))
                ),
            ]
            .push_maybe(attention)
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
        } else {
            let stacked = format::vertical(&clock.config, &clock.locale, &clock.now);
            let mut pieces: Vec<Element<'_, Message>> = Vec::new();
            if let Some(date) = stacked.date {
                pieces.extend(date.into_iter().map(|p| applet.text(p).into()));
                pieces.push(
                    iced_widget::rule::horizontal(2)
                        .width(f32::from(icon_width))
                        .into(),
                );
            }
            pieces.extend(stacked.time.into_iter().map(|p| applet.text(p).into()));
            pieces.extend(attention);
            column![
                Column::with_children(pieces)
                    .align_x(Alignment::Center)
                    .spacing(4),
                // As wide as the panel, however narrow the text.
                widget::space::horizontal()
                    .width(Length::Fixed(f32::from(icon_width + 2 * cross_padding))),
            ]
            .align_x(Alignment::Center)
            .into()
        };

        // Centered in whatever box the slide gives it.
        button::custom(
            container(content)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .padding(if applet.is_horizontal() {
            [0, major_padding]
        } else {
            [major_padding, 0]
        })
        .on_press_down(Message::TogglePopup)
        .class(Button::AppletIcon)
        .into()
    }

    /// Whether an installed product's daemon has refused or dropped the
    /// applet, which the panel shows as the error icon until it recovers.
    fn needs_attention(&self) -> bool {
        self.links.iter().any(|l| {
            l.installed
                && matches!(
                    l.daemon_state,
                    DaemonConnectionState::Error(_) | DaemonConnectionState::Blocked(_)
                )
        })
    }

    pub(super) fn view_popup(&self) -> Element<'_, Message> {
        let content = create_popup(
            &PopupContentParams {
                links: &self.links,
                config: &self.config,
                icon_alignment_model: &self.icon_alignment_model,
                popup: self.popup,
                clock: self.clock.as_ref(),
                offers_live_transcript: self.side == VisualizationSide::Full,
            },
            self.pages.shown(),
            self.pages.slide(),
        );

        self.core.applet.popup_container(content).into()
    }
}

/// `icon_bytes` as monochrome line art, in the panel's on-background color.
fn symbolic_icon<'a>(icon_bytes: &'static [u8], size: f32) -> Element<'a, Message> {
    widget::icon(widget::icon::from_svg_bytes(icon_bytes))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .class(theme::Svg::Custom(Rc::new(|theme| {
            iced_widget::svg::Style {
                color: Some(theme.cosmic().background(theme.transparent).on.into()),
            }
        })))
        .into()
}

/// Build the panel button wrapping `icon_bytes`.
///
/// `alignment` runs along the panel — horizontally on a top or bottom panel,
/// vertically on a side one — so the glyph can be lined up with a neighbouring
/// side applet's visualization. The cross axis is always centered.
///
/// `symbolic` selects how the SVG is colored. When set, the icon is recolored
/// wholesale to the panel's on-background color, which suits monochrome line
/// art. When unset, the SVG renders in its own colors: an explicit
/// `svg::Style::color` is applied over the entire image regardless of the
/// handle's symbolic flag, so full-color artwork must not be given a class at
/// all or it collapses into a flat silhouette.
fn transparent_icon_button<'a>(
    icon_bytes: &'static [u8],
    symbolic: bool,
    layout: &AppletLayout,
    alignment: Alignment,
) -> cosmic::widget::Button<'a, Message> {
    let icon_size = (layout.content.height.min(layout.content.width) * 0.6).clamp(16.0, 32.0);

    let mut icon = widget::icon(widget::icon::from_svg_bytes(icon_bytes))
        .width(Length::Fixed(icon_size))
        .height(Length::Fixed(icon_size));

    if symbolic {
        icon = icon.class(theme::Svg::Custom(Rc::new(|theme| {
            iced_widget::svg::Style {
                color: Some(theme.cosmic().background(theme.transparent).on.into()),
            }
        })));
    }

    let aligned = if layout.horizontal {
        layer_container(icon)
            .align_x(alignment)
            .center_y(Length::Fill)
    } else {
        layer_container(icon)
            .align_y(alignment)
            .center_x(Length::Fill)
    };

    button::custom(aligned)
        .width(Length::Fixed(layout.total.width))
        .height(Length::Fixed(layout.total.height))
        // Same inset as the visualizations get, so an aligned icon sits exactly
        // where the visualization's edge would be.
        .padding(layout.padding)
        .class(Button::AppletIcon)
        .on_press_down(Message::TogglePopup)
}

#[cfg(test)]
mod panel_tests {
    //! What the panel shows for each state of the products, told apart by how
    //! it draws: the icon, a product's audio, its working animation, or the
    //! error icon.
    use crate::app::testing::TestApplet;
    use crate::app::{DaemonMessage, Message};
    use crate::features::Feature::{Stt, Tts};
    use crate::ui::simulator::{Simulator, draws_anything, every_click};
    use cosmic::iced::{Size, time::Instant};
    use std::time::Duration;

    /// Room for the panel's box, whatever the default panel makes it.
    const PANEL: Size = Size::new(400.0, 120.0);

    fn screenshot(applet: &TestApplet) -> Vec<u8> {
        Simulator::with_size(applet.panel(), PANEL).screenshot()
    }

    fn connected() -> TestApplet {
        let mut applet = TestApplet::new(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);
        applet
    }

    fn loud() -> DaemonMessage {
        DaemonMessage::FrequencyBands {
            bands: vec![0.8; 64],
            total_energy: 0.8,
        }
    }

    fn recording(applet: &mut TestApplet) {
        applet
            .daemon(Stt, DaemonMessage::RecordingState(true))
            .daemon(Stt, loud());
    }

    fn transcribing(applet: &mut TestApplet) {
        applet
            .daemon(Stt, DaemonMessage::RecordingState(true))
            .daemon(Stt, DaemonMessage::RecordingState(false))
            .send(Message::WorkingAnimationTick);
    }

    #[test]
    fn idle_it_shows_the_icon_and_a_click_opens_the_popup() {
        let applet = connected();
        assert!(draws_anything(&screenshot(&applet)));
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);
    }

    #[test]
    fn with_the_icon_hidden_idle_draws_nothing() {
        let mut applet = connected();
        applet.send(Message::SetShowIcon(false));
        assert!(!draws_anything(&screenshot(&applet)));
        assert_eq!(
            every_click(|| applet.panel()),
            ["TogglePopup"],
            "an invisible applet still opens its popup"
        );
    }

    /// The error icon shows through a hidden icon: a refused or dropped
    /// session needs the user, so it can't stay invisible.
    #[test]
    fn a_daemon_that_needs_attention_shows_the_error_icon() {
        for trouble in [
            DaemonMessage::Blocked("user denied".into()),
            DaemonMessage::Revoked("exe_changed".into()),
        ] {
            let mut applet = connected();
            let icon = screenshot(&applet);
            applet.daemon(Tts, trouble.clone());
            let error = screenshot(&applet);
            assert!(draws_anything(&error), "{trouble:?} drew nothing");
            assert_ne!(error, icon, "{trouble:?} drew the normal icon");

            applet.send(Message::SetShowIcon(false));
            assert_eq!(screenshot(&applet), error, "{trouble:?} hid with the icon");
        }
    }

    #[test]
    fn recording_draws_the_microphone_and_a_click_opens_the_popup() {
        let mut applet = connected();
        let icon = screenshot(&applet);

        recording(&mut applet);

        let drawn = screenshot(&applet);
        assert!(draws_anything(&drawn));
        assert_ne!(drawn, icon, "recording still drew the icon");
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);
    }

    #[test]
    fn speaking_draws_the_speech() {
        let mut applet = connected();
        let icon = screenshot(&applet);

        applet
            .daemon(Tts, DaemonMessage::SpeakingState(true))
            .daemon(Tts, DaemonMessage::SpeechProgress { spoken_ms: 40 })
            .daemon(Tts, loud());

        let drawn = screenshot(&applet);
        assert!(draws_anything(&drawn));
        assert_ne!(drawn, icon, "speaking still drew the icon");
    }

    #[test]
    fn transcribing_draws_the_working_animation_and_a_click_opens_the_popup() {
        let mut applet = connected();
        let icon = screenshot(&applet);

        transcribing(&mut applet);

        let drawn = screenshot(&applet);
        assert!(draws_anything(&drawn));
        assert_ne!(drawn, icon, "transcribing still drew the icon");
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);
    }

    fn words(text: &str) -> DaemonMessage {
        DaemonMessage::PartialTranscript {
            text: text.into(),
            source: crate::models::transcript::PreviewSource::Stream,
        }
    }

    /// Long past any slide.
    fn settled() -> Message {
        Message::TickerTick(Instant::now() + Duration::from_secs(5))
    }

    /// With the live transcript on, the bars show until the first words,
    /// which then take their place; transcribing shows the animation.
    #[test]
    fn the_words_take_the_bars_place_once_they_arrive() {
        let mut applet = connected();
        applet.send(Message::SetLiveTranscript(true));
        recording(&mut applet);
        let bars = screenshot(&applet);

        applet.daemon(Stt, words("hello there")).send(settled());
        let words = screenshot(&applet);
        assert!(draws_anything(&words));
        assert_ne!(words, bars, "the words drew the bars");
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);

        applet
            .daemon(Stt, DaemonMessage::RecordingState(false))
            .send(Message::WorkingAnimationTick);
        let working = screenshot(&applet);
        assert!(draws_anything(&working));
        assert_ne!(working, words, "transcribing still drew the words");
    }

    /// The words change nothing on the panel with the transcript off, or on
    /// a half, which draws only its bars.
    #[test]
    fn words_leave_the_bars_where_they_arent_shown() {
        use crate::models::theme::VisualizationSide::Left;
        let mut off = connected();
        let mut half = TestApplet::with_side(&[Stt, Tts], Left);
        half.connect(Stt).send(Message::SetLiveTranscript(true));
        for applet in [&mut off, &mut half] {
            recording(applet);
            let bars = screenshot(applet);
            applet.daemon(Stt, words("hello there")).send(settled());
            assert_eq!(screenshot(applet), bars);
        }
    }

    /// How wide what the panel draws is, in pixels.
    fn drawn_width(applet: &TestApplet) -> usize {
        let shot = screenshot(applet);
        (0..400)
            .filter(|x| (0..120).any(|y| shot[(y * 400 + x) * 4 + 3] > 0))
            .count()
    }

    /// Well past the preview's linger.
    fn later() -> Message {
        Message::SizePreviewTick(Instant::now() + Duration::from_secs(5))
    }

    /// An applet with the icon hidden, so idle it draws nothing.
    fn invisible() -> TestApplet {
        let mut applet = connected();
        applet.send(Message::SetShowIcon(false));
        assert_eq!(drawn_width(&applet), 0);
        applet
    }

    /// Dragging the size slider shows the box a visualization will fill, at
    /// the size set, for as long as the slider is held and a moment after.
    #[test]
    fn dragging_the_size_slider_shows_the_applets_real_size() {
        let mut applet = invisible();

        applet.send(Message::SetAppletWidth(200));
        assert!((199..=201).contains(&drawn_width(&applet)), "not 200px");
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);

        applet.send(later());
        assert!(drawn_width(&applet) > 0, "gone while the slider is held");

        applet.send(Message::AppletWidthSet);
        assert!(drawn_width(&applet) > 0, "gone the moment it was let go");
        applet.send(later());
        assert_eq!(drawn_width(&applet), 0, "the preview stayed");
    }

    /// The Left and Right applets show their sizes together: a size another
    /// applet's slider saved shows here too, then goes.
    #[test]
    fn another_applets_resize_shows_the_size_here_too() {
        let mut applet = invisible();
        let mut theirs = applet.config().clone();
        theirs.ui.applet_width = 220;

        applet.send(Message::SettingsChanged(theirs));
        assert!((219..=221).contains(&drawn_width(&applet)), "not 220px");

        applet.send(Message::SizePreviewTick(Instant::now()));
        assert!(drawn_width(&applet) > 0, "gone before the linger was up");
        applet.send(later());
        assert_eq!(drawn_width(&applet), 0, "the preview stayed");
    }

    /// The clock's length is the clock's: a side neither resizes nor shows
    /// a size for it.
    #[test]
    fn the_clocks_length_leaves_a_side_alone() {
        let mut applet = invisible();
        let mut clocks = applet.config().clone();
        clocks.ui.clock_width = 600;
        applet.send(Message::SettingsChanged(clocks));
        assert_eq!(drawn_width(&applet), 0);
    }

    /// Only a change of size shows it: another applet's new colors don't.
    #[test]
    fn another_applets_other_changes_show_no_size() {
        let mut applet = invisible();
        let mut theirs = applet.config().clone();
        theirs.visualization.palette = crate::models::palette::ColorPalette::Harbor;

        applet.send(Message::SettingsChanged(theirs));
        assert_eq!(drawn_width(&applet), 0);
    }

    #[test]
    fn with_visualizations_off_activity_keeps_the_icon() {
        let mut applet = connected();
        applet.send(Message::SetShowVisualizations(false));
        let icon = screenshot(&applet);

        recording(&mut applet);
        assert_eq!(screenshot(&applet), icon, "recording drew its audio");

        applet.daemon(Stt, DaemonMessage::RecordingState(false));
        assert_eq!(screenshot(&applet), icon, "transcribing drew its animation");
    }

    /// A product that is installed but not connected says nothing, by
    /// itself, about whether the user needs to act.
    #[test]
    fn a_daemon_still_connecting_shows_the_icon_not_the_error() {
        let mut connecting = TestApplet::new(&[Stt, Tts]);
        connecting.connect(Stt);
        assert_eq!(screenshot(&connecting), screenshot(&connected()));
    }
}

#[cfg(test)]
mod clock_panel_tests {
    //! Clock mode's panel, on an applet whose clock reads 2:07 PM on
    //! Saturday 5 December 2026, with COSMIC's default clock settings.
    use crate::app::testing::TestApplet;
    use crate::app::{DaemonMessage, Message};
    use crate::clock::{ClockMessage, slide::CLOCK_SLIDE};
    use crate::features::Feature::{Stt, Tts};
    use crate::ui::simulator::{Simulator, draws_anything, every_click};
    use cosmic::iced::{Size, time::Instant};

    const PANEL: Size = Size::new(400.0, 120.0);

    fn applet() -> TestApplet {
        let mut applet = TestApplet::in_clock_mode(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);
        applet
    }

    fn texts(applet: &TestApplet) -> Vec<String> {
        Simulator::with_size(applet.panel(), PANEL)
            .texts()
            .into_iter()
            .map(|t| t.replace('\u{202f}', " "))
            .collect()
    }

    fn panel_box(applet: &TestApplet) -> Size {
        Simulator::with_size(applet.panel(), PANEL).containers()[0].size()
    }

    fn settle(applet: &mut TestApplet) {
        applet.send(Message::Clock(ClockMessage::SlideTick(
            Instant::now() + CLOCK_SLIDE,
        )));
    }

    fn record(applet: &mut TestApplet) {
        applet
            .daemon(Stt, DaemonMessage::RecordingState(true))
            .daemon(
                Stt,
                DaemonMessage::FrequencyBands {
                    bands: vec![0.8; 64],
                    total_energy: 0.8,
                },
            );
    }

    #[test]
    fn idle_it_shows_the_time_and_a_click_opens_the_popup() {
        let applet = applet();
        assert_eq!(texts(&applet), ["Dec 5, 2:07 PM"]);
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);
    }

    #[test]
    fn it_follows_cosmics_clock_settings() {
        let mut applet = applet();
        let mut theirs = applet.clock().config.clone();
        theirs.military_time = true;
        theirs.show_seconds = true;
        theirs.show_date_in_top_panel = false;
        applet.send(Message::Clock(ClockMessage::ConfigChanged(theirs)));
        assert_eq!(texts(&applet), ["14:07:09"]);
    }

    /// Recording slides the clock out and the microphone in; once it's in,
    /// the clock is gone and a click still opens the popup.
    #[test]
    fn activity_swaps_the_clock_for_the_visualization() {
        let mut applet = applet();
        let idle = Simulator::with_size(applet.panel(), PANEL).screenshot();

        record(&mut applet);
        settle(&mut applet);

        assert!(texts(&applet).is_empty(), "the clock is still shown");
        let recording = Simulator::with_size(applet.panel(), PANEL).screenshot();
        assert!(draws_anything(&recording));
        assert_ne!(recording, idle);
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);

        applet
            .daemon(Stt, DaemonMessage::RecordingState(false))
            .daemon(Stt, DaemonMessage::TranscribingStopped);
        settle(&mut applet);
        assert_eq!(texts(&applet), ["Dec 5, 2:07 PM"], "the clock is back");
    }

    /// The words show in the clock's place as the bars do.
    #[test]
    fn the_words_show_in_the_clocks_place() {
        let mut applet = applet();
        applet.send(Message::SetLiveTranscript(true));
        record(&mut applet);
        settle(&mut applet);
        let bars = Simulator::with_size(applet.panel(), PANEL).screenshot();

        applet.daemon(
            Stt,
            DaemonMessage::PartialTranscript {
                text: "hello there".into(),
                source: crate::models::transcript::PreviewSource::Window,
            },
        );
        applet.send(Message::TickerTick(
            Instant::now() + std::time::Duration::from_secs(5),
        ));

        assert!(texts(&applet).is_empty(), "the clock is back");
        let words = Simulator::with_size(applet.panel(), PANEL).screenshot();
        assert!(draws_anything(&words));
        assert_ne!(words, bars);
        assert_eq!(every_click(|| applet.panel()), ["TogglePopup"]);
    }

    /// Mid-slide both show, each partway, and neither takes a click; at
    /// the end only the one slid in is left.
    #[test]
    fn the_slide_shows_both_partway_and_then_ends() {
        let mut applet = applet();
        let idle = Simulator::with_size(applet.panel(), PANEL).screenshot();
        record(&mut applet);
        let start = Instant::now();
        applet.send(Message::Clock(ClockMessage::SlideTick(
            start + CLOCK_SLIDE / 4,
        )));
        assert!(applet.clock().slide.sliding());
        let position = applet.clock().slide.position();
        assert!(position > 0.0 && position < 1.0, "{position}");
        let midway = Simulator::with_size(applet.panel(), PANEL).screenshot();
        assert_ne!(midway, idle);
        assert!(every_click(|| applet.panel()).is_empty());

        settle(&mut applet);
        assert!(!applet.clock().slide.sliding());
        assert!((applet.clock().slide.position() - 1.0).abs() < f32::EPSILON);
    }

    /// The panel keeps its size as speech starts and stops: the box holds
    /// the clock and the visualization, whichever shows.
    #[test]
    fn the_box_keeps_its_size_through_the_swap() {
        let mut applet = applet();
        let idle = panel_box(&applet);
        record(&mut applet);
        settle(&mut applet);
        assert_eq!(panel_box(&applet), idle);

        // A visualization longer than the clock sets the box's length.
        applet.send(Message::SetClockWidth(600));
        let long = panel_box(&applet);
        assert!(long.width >= 600.0, "{long:?}");
        assert!((long.height - idle.height).abs() < 0.5, "{long:?} {idle:?}");
    }

    #[test]
    fn with_visualizations_off_the_box_is_the_clocks() {
        let mut applet = applet();
        applet.send(Message::SetClockWidth(300));
        applet.send(Message::SizePreviewTick(
            Instant::now() + std::time::Duration::from_secs(5),
        ));
        settle(&mut applet);
        let with = panel_box(&applet);
        applet.send(Message::SetShowVisualizations(false));
        let without = panel_box(&applet);
        assert!(without.width < with.width, "{without:?} {with:?}");
    }

    /// Down a side panel the time stacks word by word, under the date, as
    /// COSMIC's clock stacks it there; the activity then slides in from
    /// the side.
    #[test]
    fn on_a_side_panel_the_time_stacks() {
        let mut applet = applet();
        applet.applet.core.applet.anchor = cosmic::applet::cosmic_panel_config::PanelAnchor::Left;
        assert_eq!(texts(&applet), ["Dec", "5", "2", "07", "PM"]);

        let idle = panel_box(&applet);
        assert!(idle.height > idle.width, "{idle:?}");
        record(&mut applet);
        settle(&mut applet);
        assert!(texts(&applet).is_empty());
        assert_eq!(panel_box(&applet), idle);
    }

    /// The clock draws at its own length: the sides' length, saved by a side
    /// applet, neither resizes it nor shows its size here. Another clock's
    /// change to the clock's length does, as the sides show theirs together.
    #[test]
    fn only_the_clocks_own_length_resizes_it() {
        let mut applet = applet();
        let idle = panel_box(&applet);

        let mut sides = applet.config().clone();
        sides.ui.applet_width = 300;
        applet.send(Message::SettingsChanged(sides));
        assert!(
            !applet.clock().slide.activity(),
            "it showed the sides' size"
        );
        assert_eq!(panel_box(&applet), idle);

        let mut clocks = applet.config().clone();
        clocks.ui.clock_width = 500;
        applet.send(Message::SettingsChanged(clocks));
        assert!(applet.clock().slide.activity(), "it didn't show its size");
        settle(&mut applet);
        assert!(panel_box(&applet).width >= 500.0);
    }

    /// A daemon that needs the user marks the clock with the error glyph,
    /// which a side shows in place of its icon; the time stays.
    #[test]
    fn a_daemon_that_needs_attention_marks_the_clock() {
        let mut applet = applet();
        let fine = Simulator::with_size(applet.panel(), PANEL).screenshot();
        applet.daemon(Tts, DaemonMessage::Blocked("user denied".into()));
        assert_eq!(texts(&applet), ["Dec 5, 2:07 PM"]);
        assert_ne!(
            Simulator::with_size(applet.panel(), PANEL).screenshot(),
            fine
        );
    }
}
