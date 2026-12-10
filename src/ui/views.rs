// SPDX-License-Identifier: GPL-3.0-only
use crate::{
    app::{Message, ProductLink},
    clock::Clock,
    config::AppletConfig,
    models::state::{DaemonConnectionState, Page},
    ui::{
        components::page_slide::{Direction, PageSlide},
        sections::{
            app_info::create_app_info_section,
            calendar::create_calendar_section,
            settings::{colors_page::create_colors_page, section::create_applet_settings_section},
            status::create_status_section,
        },
    },
};
use cosmic::{
    Apply, Element,
    applet::{menu_button, menu_control_padding, padded_control},
    iced::{
        Alignment,
        widget::{column, row},
    },
    theme,
    widget::{divider, icon, segmented_button::SingleSelectModel, text},
};

/// Parameters for creating popup content to avoid too many function arguments
pub struct PopupContentParams<'a> {
    pub links: &'a [ProductLink],
    pub config: &'a AppletConfig,
    pub icon_alignment_model: &'a SingleSelectModel,
    /// The popup this content is drawn in, which the dropdowns open their
    /// menus over.
    pub popup: Option<cosmic::iced::window::Id>,
    /// The clock and calendar, in clock mode.
    pub clock: Option<&'a Clock>,
    /// Whether to offer the live transcript: on the Full applet and the
    /// clock, which draw it. A half would only ever draw its bars.
    pub offers_live_transcript: bool,
}

/// The popup: the page `shown`, or while `slide` says the popup is moving
/// to it, the page it leaves sliding out as `shown` slides in.
pub fn create_popup<'a>(
    params: &PopupContentParams<'a>,
    shown: Page,
    slide: Option<(Page, f32)>,
) -> Element<'a, Message> {
    let page = |page: Page| match (page, params.clock) {
        // In clock mode the popup opens on the calendar, and Super Voice's
        // part is a page of its own.
        (Page::Main, Some(clock)) => create_calendar_page(params, clock),
        (Page::Main | Page::Settings, None) => create_popup_content(params),
        (Page::Settings, Some(_)) => create_settings_page(params),
        (Page::Colors, clock) => create_colors_page(
            params.config.visualization.palette,
            if clock.is_some() {
                Page::Settings
            } else {
                Page::Main
            },
        ),
    };
    match slide {
        Some((from, progress)) => PageSlide::new(
            page(from),
            page(shown),
            progress,
            if shown > from {
                Direction::Forward
            } else {
                Direction::Back
            },
        )
        .into(),
        None => page(shown),
    }
}

/// A line between two of the popup's sections, with as much room above it
/// as below.
pub fn section_divider<'a>() -> Element<'a, Message> {
    let spacing = theme::active().cosmic().spacing;
    padded_control(divider::horizontal::default())
        .padding([spacing.space_xs, spacing.space_s])
        .apply(Element::from)
}

/// The main page: the applet, with the apps it opens, then each product's
/// status and the settings.
fn create_popup_content<'a>(params: &PopupContentParams<'a>) -> Element<'a, Message> {
    let header = padded_control(create_app_info_section(params.links, false))
        .padding(menu_control_padding())
        .apply(Element::from);
    voice_sections(column![header], params)
        .padding([8, 0])
        .into()
}

/// Each product's status and the applet's settings, below `content`, with a
/// line between each.
fn voice_sections<'a>(
    mut content: cosmic::iced::widget::Column<'a, Message, cosmic::Theme, cosmic::Renderer>,
    params: &PopupContentParams<'a>,
) -> cosmic::iced::widget::Column<'a, Message, cosmic::Theme, cosmic::Renderer> {
    let any_connected = params
        .links
        .iter()
        .any(|l| l.installed && l.daemon_state == DaemonConnectionState::Connected);
    if let Some(status) = create_status_section(params.links) {
        content = content.push(section_divider()).push(
            padded_control(status)
                .padding(menu_control_padding())
                .apply(Element::from),
        );
    }
    // The settings appear once either daemon is connected.
    if any_connected {
        content = content
            .push(section_divider())
            .push(create_applet_settings_section(params));
    }
    content
}

/// Clock mode's main page: the header, whose last button leads to the
/// settings page, then the calendar.
fn create_calendar_page<'a>(
    params: &PopupContentParams<'a>,
    clock: &'a Clock,
) -> Element<'a, Message> {
    column![
        padded_control(create_app_info_section(params.links, true))
            .padding(menu_control_padding())
            .apply(Element::from),
        section_divider(),
        create_calendar_section(clock),
    ]
    .padding([8, 0])
    .into()
}

/// The page's name heading clock mode's settings page: an arrow back to the
/// calendar, as the Colors page has back to the page before it.
pub const SETTINGS_PAGE: &str = "Settings";

/// Clock mode's settings page: the way back to the calendar, then what a
/// side's main page shows below its header.
fn create_settings_page<'a>(params: &PopupContentParams<'a>) -> Element<'a, Message> {
    let spacing = theme::active().cosmic().spacing;
    let back = menu_button(
        row![
            icon::from_name("go-previous-symbolic").size(16).icon(),
            text(SETTINGS_PAGE).size(16),
        ]
        .spacing(spacing.space_xs)
        .align_y(Alignment::Center),
    )
    .on_press(Message::ShowPage(Page::Main));
    voice_sections(column![back], params).padding([8, 0]).into()
}

#[cfg(test)]
mod popup_tests {
    //! The popup as a whole. Each section has its own tests; these pin what
    //! the sections add up to.
    use crate::app::Message;
    use crate::app::testing::TestApplet;
    use crate::features::Feature::{Stt, Tts};
    use crate::models::state::Page;
    use crate::ui::simulator::{Simulator, every_click, popup_texts};

    #[test]
    fn with_nothing_installed_it_is_the_header_and_a_note() {
        let applet = TestApplet::new(&[]);
        assert_eq!(
            popup_texts(&applet),
            [
                "Super Applet".to_string(),
                format!("v{}", crate::VERSION),
                "Super Voice is not installed.".to_string(),
                "Install it to use this applet.".to_string(),
            ]
        );
        assert_eq!(
            every_click(|| applet.popup()),
            ["OpenGitHub"],
            "nothing to open, set or retry"
        );
    }

    /// The apps to open are in the header, beside the applet's name, and
    /// the popup ends with the last setting: no row of their own below.
    #[test]
    fn it_opens_with_the_header_and_its_apps_and_ends_with_the_settings() {
        let mut applet = TestApplet::new(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);

        assert_eq!(popup_texts(&applet)[0], "Super Applet");
        let clicks = every_click(|| applet.popup());
        assert_eq!(clicks[..2], ["LaunchApp", "OpenGitHub"]);
        assert_eq!(clicks.last().map(String::as_str), Some("ShowPage(Colors)"));
    }

    /// As a page slides in, the page it replaces is still there, sliding
    /// out: the Colors page comes in from the right, and the main page,
    /// back, from the left.
    #[test]
    fn a_page_further_in_comes_from_the_right_and_back_from_the_left() {
        const WIDTH: f32 = 360.0;
        let mut applet = TestApplet::new(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);

        let x_of =
            |applet: &TestApplet, text: &str| Simulator::new(applet.popup()).bounds_of(text).x;

        applet.send(Message::ShowPage(Page::Colors));
        assert!(x_of(&applet, "Show Icon") < WIDTH / 2.0);
        assert!(x_of(&applet, "Follows your system color") >= WIDTH);

        applet
            .show_page(Page::Colors)
            .send(Message::ShowPage(Page::Main));
        assert!(x_of(&applet, "Show Icon") < 0.0);
        assert!(x_of(&applet, "Follows your system color") < WIDTH / 2.0);
    }
}

#[cfg(test)]
mod clock_popup_tests {
    //! Clock mode's popup: the header and the calendar, and Super Voice's
    //! part on a page of its own.
    use crate::app::testing::TestApplet;
    use crate::features::Feature::{Stt, Tts};
    use crate::models::state::Page;
    use crate::ui::sections::calendar::DATETIME_SETTINGS;
    use crate::ui::simulator::{every_click, in_popup, popup_texts, where_to_send};

    fn applet() -> TestApplet {
        let mut applet = TestApplet::in_clock_mode(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);
        applet
    }

    /// The header a side's popup opens with, then the calendar, down to the
    /// way to COSMIC's date and time settings: none of Super Voice's.
    #[test]
    fn it_opens_on_the_header_and_the_calendar() {
        let texts = popup_texts(&applet());
        assert_eq!(texts[0], "Super Applet");
        assert!(texts.iter().any(|t| t == "December 5, 2026"));
        assert_eq!(texts.last().map(String::as_str), Some(DATETIME_SETTINGS));
        for elsewhere in ["Show Visualization", "Visualization Style"] {
            assert!(!texts.iter().any(|t| t == elsewhere), "{elsewhere:?}");
        }
    }

    #[test]
    fn its_header_has_the_settings_button_after_the_apps() {
        let applet = applet();
        // The calendar's own clicks aside: the popup's middle is a day.
        let clicks: Vec<String> = every_click(|| applet.popup())
            .into_iter()
            .filter(|c| !c.starts_with("Clock("))
            .collect();
        assert_eq!(clicks, ["LaunchApp", "OpenGitHub", "ShowPage(Settings)"]);
    }

    /// The settings button slides Super Voice's page in, with the way back
    /// at its head; back slides the calendar in again.
    #[test]
    fn the_settings_button_slides_to_super_voices_page_and_back() {
        let mut applet = applet();
        let gear = where_to_send(|| applet.popup(), "ShowPage(Settings)").expect("the gear");
        let sent = in_popup(&mut applet, |ui| {
            ui.click_at(gear);
        });
        assert_eq!(sent, ["ShowPage(Settings)"]);
        // Sliding: the calendar on its way out, the page on its way in.
        let texts = popup_texts(&applet);
        assert!(texts.iter().any(|t| t == "December 5, 2026"));
        assert!(texts.iter().any(|t| t == super::SETTINGS_PAGE));

        applet.show_page(Page::Settings);
        let texts = popup_texts(&applet);
        assert_eq!(texts[0], super::SETTINGS_PAGE);
        assert!(texts.iter().any(|t| t == "Show Visualization"));
        assert!(!texts.iter().any(|t| t == "December 5, 2026"));

        let sent = in_popup(&mut applet, |ui| {
            ui.click(super::SETTINGS_PAGE);
        });
        assert_eq!(sent, ["ShowPage(Main)"]);
        applet.show_page(Page::Main);
        assert!(popup_texts(&applet).iter().any(|t| t == "December 5, 2026"));
    }

    /// The Colors page is still a click away, from the settings page.
    #[test]
    fn the_colors_are_reached_from_the_settings_page() {
        let mut applet = applet();
        applet.show_page(Page::Settings);
        let clicks = every_click(|| applet.popup());
        assert_eq!(clicks.last().map(String::as_str), Some("ShowPage(Colors)"));
    }

    /// A daemon still connecting shows its status on the settings page, as
    /// on a side's main page.
    #[test]
    fn the_settings_page_shows_each_products_status() {
        let mut applet = TestApplet::in_clock_mode(&[Stt, Tts]);
        applet.connect(Tts).show_page(Page::Settings);
        let texts = popup_texts(&applet);
        assert!(
            texts.iter().any(|t| t.ends_with(": connecting")),
            "{texts:?}"
        );
    }
}
