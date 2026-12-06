// SPDX-License-Identifier: GPL-3.0-only
//! Clock mode's calendar: the day picked, written out, beside the buttons to
//! the months before and after, then the month's grid, and the way to
//! COSMIC's date and time settings.
//!
//! Ported from cosmic-applet-time, pop-os/cosmic-applets, GPL-3.0-only
//! (`cosmic-applet-time/src/window.rs`, `view_window`, `calendar_grid` and
//! `date_button`). Copyright 2023 System76.
use cosmic::{
    Apply, Element,
    applet::menu_button,
    iced::{
        Alignment, Length,
        widget::{column, row},
    },
    widget::{Button, Grid, button, container, grid, icon, space, text},
};

use crate::app::Message;
use crate::clock::{Clock, ClockMessage, calendar::Day, format};
use crate::ui::views::section_divider;

/// The calendar's label for the way to COSMIC's settings, as upstream's
/// English has it.
pub const DATETIME_SETTINGS: &str = "Date, Time and Calendar Settings...";

/// A day's button, and its column's width.
const DAY: f32 = 44.0;

pub fn create_calendar_section(clock: &Clock) -> Element<'_, Message> {
    let selected = clock.calendar.selected;
    let date = text(format::long_date(&clock.locale, selected, &clock.now)).size(18);
    let day_of_week = text::body(format::long_weekday(&clock.locale, selected, &clock.now));

    let month_controls = row![
        button::icon(icon::from_name("go-previous-symbolic"))
            .padding(8)
            .on_press(Message::Clock(ClockMessage::PreviousMonth)),
        button::icon(icon::from_name("go-next-symbolic"))
            .padding(8)
            .on_press(Message::Clock(ClockMessage::NextMonth)),
    ]
    .spacing(8);

    column![
        row![
            column![date, day_of_week],
            space::horizontal().width(Length::Fill),
            month_controls,
        ]
        .align_y(Alignment::Center)
        .padding([12, 20]),
        calendar_grid(clock).padding([0, 12].into()),
        section_divider(),
        menu_button(text::body(DATETIME_SETTINGS))
            .on_press(Message::Clock(ClockMessage::OpenDateTimeSettings)),
    ]
    .into()
}

/// The weekdays' names, then six weeks of days, starting on the user's
/// first day of the week.
fn calendar_grid(clock: &Clock) -> Grid<'_, Message> {
    let mut calendar = grid().width(Length::Fill);
    let days = clock.calendar.days(clock.config.first_day_of_week);

    for day in days.iter().take(7) {
        calendar = calendar.push(
            text::caption(format::short_weekday(&clock.locale, day.date, &clock.now))
                .apply(container)
                .center_x(Length::Fixed(DAY)),
        );
    }
    calendar = calendar.insert_row();

    for (i, day) in days.iter().enumerate() {
        if i > 0 && i % 7 == 0 {
            calendar = calendar.insert_row();
        }
        calendar = calendar.push(date_button(*day));
    }
    calendar
}

/// A day of the grid: the day picked stands out, today less so, and only
/// the month's own days can be picked.
fn date_button(day: Day) -> Button<'static, Message> {
    let style = if day.selected {
        button::ButtonClass::Suggested
    } else if day.today {
        button::ButtonClass::Standard
    } else {
        button::ButtonClass::Text
    };

    let button = button::custom(
        text::body(day.date.day().to_string())
            .apply(container)
            .center(Length::Fill),
    )
    .class(style)
    .height(Length::Fixed(DAY))
    .width(Length::Fixed(DAY));

    if day.in_month {
        button.on_press(Message::Clock(ClockMessage::SelectDay(day.date.day())))
    } else {
        button
    }
}

#[cfg(test)]
mod calendar_tests {
    //! The calendar, on a clock-mode applet set to Saturday 5 December 2026.
    use crate::app::Message;
    use crate::app::testing::TestApplet;
    use crate::clock::ClockMessage;
    use crate::features::Feature::{Stt, Tts};
    use crate::ui::simulator::{Simulator, in_popup, popup_texts};

    fn applet() -> TestApplet {
        let mut applet = TestApplet::in_clock_mode(&[Stt, Tts]);
        applet.connect(Stt).connect(Tts);
        applet
    }

    /// The texts from the weekdays' row on, up to the settings' button.
    fn grid(applet: &TestApplet) -> Vec<String> {
        let texts = popup_texts(applet);
        let start = texts
            .iter()
            .position(|t| t == "Saturday")
            .expect("the heading")
            + 1;
        texts[start..start + 7 + 42].to_vec()
    }

    #[test]
    fn it_heads_with_the_day_written_out() {
        let texts = popup_texts(&applet());
        let at = texts
            .iter()
            .position(|t| t == "December 5, 2026")
            .expect("the date");
        assert_eq!(texts[at + 1], "Saturday");
    }

    /// COSMIC's default week starts on Sunday: December 2026 opens on the
    /// 29th of November.
    #[test]
    fn the_grid_starts_on_the_first_day_of_the_week_set() {
        let mut applet = applet();
        let days = grid(&applet);
        assert_eq!(days[..7], ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]);
        assert_eq!(days[7..10], ["29", "30", "1"]);

        let mut monday_first = applet.clock().config.clone();
        monday_first.first_day_of_week = 0;
        applet.send(Message::Clock(ClockMessage::ConfigChanged(monday_first)));
        let days = grid(&applet);
        assert_eq!(days[..7], ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
        assert_eq!(days[7..9], ["30", "1"]);
    }

    #[test]
    fn its_arrows_turn_the_month() {
        let mut applet = applet();
        applet.send(Message::Clock(ClockMessage::NextMonth));
        assert!(popup_texts(&applet).contains(&"January 5, 2027".to_string()));
        applet
            .send(Message::Clock(ClockMessage::PreviousMonth))
            .send(Message::Clock(ClockMessage::PreviousMonth));
        assert!(popup_texts(&applet).contains(&"November 5, 2026".to_string()));
    }

    /// Both arrows and every day of the month send their message.
    #[test]
    fn the_arrows_and_the_months_days_take_clicks() {
        let applet = applet();
        let clicks = crate::ui::simulator::every_click(|| applet.popup());
        for expected in [
            "Clock(PreviousMonth)",
            "Clock(NextMonth)",
            "Clock(SelectDay(1))",
            "Clock(SelectDay(31))",
            "Clock(OpenDateTimeSettings)",
        ] {
            assert!(
                clicks.iter().any(|c| c == expected),
                "{expected}: {clicks:?}"
            );
        }
    }

    /// The days of the months around it show, but can't be picked:
    /// November's 29th, the grid's first day, comes before December's.
    #[test]
    fn the_days_of_the_months_around_it_take_no_click() {
        let applet = applet();
        let mut ui = Simulator::new(applet.popup());
        ui.click("29");
        assert!(ui.into_messages().is_empty());
    }

    #[test]
    fn a_day_clicked_becomes_the_heading() {
        let mut applet = applet();
        let sent = in_popup(&mut applet, |ui| {
            // The only 24th in a grid that opens on November's 29th.
            ui.click("24");
        });
        assert_eq!(sent, ["Clock(SelectDay(24))"]);
        assert!(Simulator::new(applet.popup()).shows("December 24, 2026"));
        assert!(Simulator::new(applet.popup()).shows("Thursday"));
    }

    /// The settings' button opens COSMIC Settings, which a test mustn't do:
    /// the test only checks that it asks to.
    #[test]
    fn it_ends_with_the_way_to_cosmics_date_and_time_settings() {
        let applet = applet();
        let mut ui = Simulator::new(applet.popup());
        ui.click(super::DATETIME_SETTINGS);
        let sent: Vec<String> = ui
            .into_messages()
            .iter()
            .map(|m| format!("{m:?}"))
            .collect();
        assert_eq!(sent, ["Clock(OpenDateTimeSettings)"]);
    }
}
