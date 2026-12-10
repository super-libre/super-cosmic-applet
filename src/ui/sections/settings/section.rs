// SPDX-License-Identifier: GPL-3.0-only
use cosmic::{
    Apply, Element,
    applet::padded_control,
    iced::{
        Alignment, Length,
        widget::{column, row, slider},
    },
    theme,
    widget::{Space, segmented_control, text, toggler},
};

use crate::{
    app::Message,
    ui::{
        sections::settings::components::visualization_theme::{
            create_colors_row, create_live_transcript_toggle, create_visualization_theme_selector,
            create_working_animation_selector,
        },
        views::{PopupContentParams, section_divider},
    },
};

/// The applet's settings: the icon, then the visualization. Both products
/// draw in the same style and animation; the palette gives each its color.
pub fn create_applet_settings_section<'a>(params: &PopupContentParams<'a>) -> Element<'a, Message> {
    let PopupContentParams {
        config,
        icon_alignment_model,
        ..
    } = *params;
    let spacing = theme::active().cosmic().spacing;

    // The settings stack with no gap of their own: each row's padding is
    // the space between two of them, as in COSMIC's own applets.
    let mut settings_column = column![].width(Length::Fill);

    // The icon's settings, on a side. Clock mode shows the clock where a
    // side shows the icon, so they'd set nothing there.
    if params.clock.is_none() {
        settings_column = settings_column.push(
            // Show icon toggle
            padded_control(
                row![
                    text::body("Show Icon"),
                    Space::new().width(Length::Fill),
                    toggler(config.ui.show_icon).on_toggle(Message::SetShowIcon)
                ]
                .spacing(spacing.space_xs)
                .align_y(Alignment::Center),
            ),
        );

        // Icon alignment selector (only show if icon is enabled)
        if config.ui.show_icon {
            settings_column = settings_column.push(
                padded_control(
                    column![
                        text::body("Icon Position"),
                        segmented_control::horizontal(icon_alignment_model)
                            .on_activate(Message::SetIconAlignmentEntity)
                    ]
                    .spacing(spacing.space_xxs)
                    .apply(Element::from),
                )
                .apply(Element::from),
            );
        }

        settings_column = settings_column.push(section_divider());
    }

    // Last, so the toggle sits right above the settings it hides.
    settings_column = settings_column.push(
        // Show visualizations toggle
        padded_control(
            row![
                text::body("Show Visualization"),
                Space::new().width(Length::Fill),
                toggler(config.ui.show_visualization).on_toggle(Message::SetShowVisualizations)
            ]
            .spacing(spacing.space_xs)
            .align_y(Alignment::Center),
        ),
    );

    // Visualization size slide (only show if the visualization is enabled)
    if config.ui.show_visualization {
        // Width slider. Clock mode draws the whole visualization where a
        // side draws half, so its own length runs twice as far.
        let (width, range, set): (u32, _, fn(u32) -> Message) = if params.clock.is_some() {
            (config.ui.clock_width, 60..=600, Message::SetClockWidth)
        } else {
            (config.ui.applet_width, 60..=300, Message::SetAppletWidth)
        };
        settings_column = settings_column
            .push(padded_control(
                column![
                    text::body("Visualization Size"),
                    row![
                        text::caption(format!("{width}px")),
                        slider(range, width, set)
                            .on_release(Message::AppletWidthSet)
                            .width(Length::Fill)
                    ]
                    .spacing(spacing.space_xs)
                    .align_y(Alignment::Center),
                ]
                .spacing(spacing.space_xxs),
            ))
            .push(create_visualization_theme_selector(
                &config.visualization.theme,
                params.popup,
            ));
        if params.offers_live_transcript {
            settings_column = settings_column.push(create_live_transcript_toggle(
                config.visualization.live_transcript,
            ));
        }
        settings_column = settings_column
            .push(create_working_animation_selector(
                config.visualization.working_animation,
                params.popup,
            ))
            .push(create_colors_row(config.visualization.palette));
    }

    settings_column.apply(Element::from)
}

#[cfg(test)]
mod settings_section_tests {
    //! The settings part of the popup, on a real applet: what shows when, and
    //! that each control's click reaches the saved settings.
    use crate::app::testing::TestApplet;
    use crate::features::Feature::{Stt, Tts};
    use crate::models::theme::IconAlignment;
    use crate::ui::sections::settings::components::visualization_theme::LIVE_TRANSCRIPT;
    use crate::ui::simulator::{in_popup, popup_texts};
    use cosmic::iced::Point;

    /// An applet with both products installed and connected.
    fn connected() -> TestApplet {
        let mut applet = TestApplet::new(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);
        applet
    }

    fn shows(applet: &TestApplet, text: &str) -> bool {
        popup_texts(applet).iter().any(|t| t == text)
    }

    #[test]
    fn the_settings_wait_for_a_connected_daemon() {
        let mut applet = TestApplet::new(&[Stt, Tts]);
        assert!(!shows(&applet, "Show Icon"));

        applet.connect(Tts);

        assert!(shows(&applet, "Show Icon"));
    }

    /// One set of visualization settings, whatever is installed: the
    /// palette is what sets the products apart.
    #[test]
    fn there_are_no_product_tabs() {
        for installed in [&[Stt][..], &[Tts], &[Stt, Tts]] {
            let mut applet = TestApplet::new(installed);
            applet.connect(installed[0]);
            let texts = popup_texts(&applet);
            for label in ["Visualization Style", "Loading Animation", "Colors"] {
                assert_eq!(
                    texts.iter().filter(|t| *t == label).count(),
                    1,
                    "{label:?} with {installed:?}: {texts:?}"
                );
            }
        }
    }

    #[test]
    fn the_settings_run_from_the_icon_to_the_colors() {
        let texts = popup_texts(&connected());
        let at = |label: &str| texts.iter().position(|t| t == label).unwrap();
        assert!(at("Show Icon") < at("Icon Position"));
        assert!(at("Icon Position") < at("Show Visualization"));
        assert!(at("Visualization Size") < at("Visualization Style"));
        assert!(at("Visualization Style") < at("Loading Animation"));
        assert!(at("Loading Animation") < at("Colors"));
    }

    /// The live transcript's switch sits under the style, sends its
    /// message, and the choice is saved for the other applets.
    #[test]
    fn the_live_transcript_switch_turns_it_on_and_saves_it() {
        let mut applet = connected();
        let texts = popup_texts(&applet);
        let at = |label: &str| texts.iter().position(|t| t == label).unwrap();
        assert!(at("Visualization Style") < at(LIVE_TRANSCRIPT));
        assert!(at(LIVE_TRANSCRIPT) < at("Loading Animation"));
        // Just the label: no note under it.
        assert_eq!(
            at(LIVE_TRANSCRIPT) + 1,
            at("Loading Animation"),
            "{texts:?}"
        );

        let sent = in_popup(&mut applet, |ui| {
            ui.click_toggler_of(LIVE_TRANSCRIPT);
        });
        assert_eq!(sent, ["SetLiveTranscript(true)"]);
        assert!(applet.config().visualization.live_transcript);
        assert!(applet.saved().expect("saved").visualization.live_transcript);

        let sent = in_popup(&mut applet, |ui| {
            ui.click_toggler_of(LIVE_TRANSCRIPT);
        });
        assert_eq!(sent, ["SetLiveTranscript(false)"]);
        assert!(!applet.saved().expect("saved").visualization.live_transcript);
    }

    /// The halves only ever draw their bars, so they don't offer it; the
    /// clock draws the whole, and does.
    #[test]
    fn only_the_full_applet_and_the_clock_offer_the_live_transcript() {
        use crate::models::theme::VisualizationSide::{Left, Right};
        for side in [Left, Right] {
            let mut half = TestApplet::with_side(&[Stt, Tts], side.clone());
            half.connect(Stt);
            assert!(shows(&half, "Visualization Style"), "{side:?}");
            assert!(!shows(&half, LIVE_TRANSCRIPT), "{side:?}");
        }
        let mut clock = TestApplet::in_clock_mode(&[Stt, Tts]);
        clock
            .connect(Stt)
            .show_page(crate::models::state::Page::Settings);
        assert!(shows(&clock, LIVE_TRANSCRIPT));
    }

    #[test]
    fn turning_the_icon_off_saves_it_and_hides_its_position() {
        let mut applet = connected();

        let sent = in_popup(&mut applet, |ui| {
            ui.click_toggler_of("Show Icon");
        });

        assert_eq!(sent, ["SetShowIcon(false)"]);
        assert!(!applet.config().ui.show_icon);
        assert!(!applet.saved().expect("saved").ui.show_icon);
        assert!(!shows(&applet, "Icon Position"));
    }

    #[test]
    fn turning_the_visualization_off_hides_its_settings() {
        let mut applet = connected();

        let sent = in_popup(&mut applet, |ui| {
            ui.click_toggler_of("Show Visualization");
        });

        assert_eq!(sent, ["SetShowVisualizations(false)"]);
        let texts = popup_texts(&applet);
        for hidden in [
            "Visualization Size",
            "Visualization Style",
            LIVE_TRANSCRIPT,
            "Loading Animation",
            "Colors",
        ] {
            assert!(
                !texts.iter().any(|t| t == hidden),
                "{hidden:?} in {texts:?}"
            );
        }
        assert!(texts.iter().any(|t| t == "Show Icon"));
    }

    #[test]
    fn the_icon_position_control_sets_where_the_icon_sits() {
        let mut applet = connected();
        for (fraction, alignment) in [
            (1.0 / 6.0, IconAlignment::Start),
            (0.5, IconAlignment::Center),
            (5.0 / 6.0, IconAlignment::End),
        ] {
            in_popup(&mut applet, |ui| {
                let control = ui.control_below("Icon Position");
                ui.click_at(Point::new(
                    control.x + control.width * fraction,
                    control.center_y(),
                ));
            });
            assert_eq!(applet.config().ui.icon_alignment, alignment);
            assert_eq!(applet.saved().expect("saved").ui.icon_alignment, alignment);
        }
    }

    /// Clock mode shows no icon, so it has no icon settings; the
    /// visualization's are all there.
    #[test]
    fn clock_mode_has_no_icon_settings() {
        let mut applet = TestApplet::in_clock_mode(&[Stt, Tts]);
        applet
            .connect(Stt)
            .connect(Tts)
            .show_page(crate::models::state::Page::Settings);
        let texts = popup_texts(&applet);
        assert!(
            !texts
                .iter()
                .any(|t| t == "Show Icon" || t == "Icon Position")
        );
        for label in ["Show Visualization", "Visualization Size", "Colors"] {
            assert!(texts.iter().any(|t| t == label), "{label:?} in {texts:?}");
        }
    }

    /// Clock mode's slider runs to 600px and sets the clock's own length,
    /// leaving the sides' alone.
    #[test]
    fn clock_modes_slider_sets_its_own_length_up_to_600px() {
        let mut applet = TestApplet::in_clock_mode(&[Stt, Tts]);
        applet
            .connect(Stt)
            .connect(Tts)
            .show_page(crate::models::state::Page::Settings);
        assert!(shows(&applet, "240px"), "the default, two halves");

        let sent = in_popup(&mut applet, |ui| {
            let slider = ui.control_below("Visualization Size");
            ui.click_at(Point::new(slider.x + slider.width - 1.0, slider.center_y()));
        });

        assert_eq!(sent, ["SetClockWidth(600)", "AppletWidthSet"]);
        let width = applet.config().ui.clock_width;
        assert!(width > 550, "the far end of the slider set {width}px");
        let saved = applet.saved().expect("saved");
        assert_eq!(saved.ui.clock_width, width);
        assert_eq!(saved.ui.applet_width, 120, "the sides' length moved");
    }

    #[test]
    fn the_size_slider_sets_the_visualization_size() {
        let mut applet = connected();

        in_popup(&mut applet, |ui| {
            let slider = ui.control_below("Visualization Size");
            ui.click_at(Point::new(slider.x + slider.width - 1.0, slider.center_y()));
        });

        let width = applet.config().ui.applet_width;
        assert!(
            (250..=300).contains(&width),
            "the far end of the slider set {width}px"
        );
        assert_eq!(
            applet.saved().expect("saved").ui.clock_width,
            240,
            "the clock's length moved"
        );
        assert_eq!(applet.saved().expect("saved").ui.applet_width, width);
        assert!(shows(&applet, &format!("{width}px")));
    }
}
