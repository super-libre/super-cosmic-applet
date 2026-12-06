// SPDX-License-Identifier: GPL-3.0-only
//! The popup's calendar: the month it shows, the day picked in it, and the
//! six weeks of days its grid lays out.
//!
//! Ported from cosmic-applet-time, pop-os/cosmic-applets, GPL-3.0-only
//! (`cosmic-applet-time/src/time.rs` and `src/window.rs`). Copyright 2023
//! System76.
use jiff::{
    ToSpan,
    civil::{Date, Weekday},
};

/// How many days the grid shows: six weeks, enough for any month however
/// its first day falls.
pub const GRID_DAYS: i8 = 42;

/// The weekday a calendar week starts on, from the clock's
/// `first_day_of_week`: 0 is Monday, through 5, Saturday, and anything else
/// Sunday, as upstream reads it.
pub fn first_weekday(first_day_of_week: u8) -> Weekday {
    match first_day_of_week {
        0 => Weekday::Monday,
        1 => Weekday::Tuesday,
        2 => Weekday::Wednesday,
        3 => Weekday::Thursday,
        4 => Weekday::Friday,
        5 => Weekday::Saturday,
        _ => Weekday::Sunday,
    }
}

/// The first date the grid shows for `year`'s `month`: the start of the
/// week the month's first day falls in.
pub fn calendar_first(year: i16, month: i8, from_weekday: Weekday) -> Date {
    let date = Date::new(year, month, 1).expect("valid date");
    let num_days = date.weekday().since(from_weekday);
    date.checked_sub(num_days.days()).expect("valid date")
}

/// What the calendar shows: today, and the day picked, whose month the grid
/// shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Calendar {
    pub today: Date,
    pub selected: Date,
}

/// One day in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    pub date: Date,
    /// In the month shown, rather than the end of the one before or the
    /// start of the one after. Only these can be picked.
    pub in_month: bool,
    pub selected: bool,
    pub today: bool,
}

impl Calendar {
    /// The calendar opened on `today`.
    pub fn on(today: Date) -> Self {
        Self {
            today,
            selected: today,
        }
    }

    /// Pick `day` of the month shown. A day the month doesn't have changes
    /// nothing.
    pub fn select_day(&mut self, day: i8) {
        if let Ok(date) = self.selected.with().day(day).build() {
            self.selected = date;
        }
    }

    /// The month before, on the same day, or its last when it is shorter.
    pub fn previous_month(&mut self) {
        if let Ok(date) = self.selected.checked_sub(1.month()) {
            self.selected = date;
        }
    }

    /// The month after, on the same day, or its last when it is shorter.
    pub fn next_month(&mut self) {
        if let Ok(date) = self.selected.checked_add(1.month()) {
            self.selected = date;
        }
    }

    /// The grid's first date, for a week starting on `first_day_of_week`.
    pub fn first(self, first_day_of_week: u8) -> Date {
        calendar_first(
            self.selected.year(),
            self.selected.month(),
            first_weekday(first_day_of_week),
        )
    }

    /// Every day the grid shows, week by week from the first.
    pub fn days(self, first_day_of_week: u8) -> Vec<Day> {
        let first = self.first(first_day_of_week);
        (0..GRID_DAYS)
            .map(|i| {
                let date = first
                    .checked_add(i.days())
                    .expect("valid date in calendar range");
                Day {
                    date,
                    in_month: date.first_of_month() == self.selected.first_of_month(),
                    selected: date == self.selected,
                    today: date == self.today,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn the_first_day_of_week_setting_names_monday_to_sunday() {
        let days: Vec<Weekday> = (0..=6).map(first_weekday).collect();
        assert_eq!(
            days,
            [
                Weekday::Monday,
                Weekday::Tuesday,
                Weekday::Wednesday,
                Weekday::Thursday,
                Weekday::Friday,
                Weekday::Saturday,
                Weekday::Sunday,
            ]
        );
        assert_eq!(first_weekday(42), Weekday::Sunday, "out of range");
    }

    /// December 2026 starts on a Tuesday: a Sunday-first grid opens on the
    /// 29th of November, a Monday-first one on the 30th.
    #[test]
    fn the_grid_opens_on_the_week_the_month_starts_in() {
        let calendar = Calendar::on(date(2026, 12, 5));
        assert_eq!(calendar.first(6), date(2026, 11, 29));
        assert_eq!(calendar.first(0), date(2026, 11, 30));
        assert_eq!(calendar.first(1), date(2026, 12, 1), "Tuesday-first");
    }

    #[test]
    fn every_column_is_the_same_weekday() {
        for first_day_of_week in 0..=6 {
            let days = Calendar::on(date(2026, 2, 14)).days(first_day_of_week);
            assert_eq!(days.len(), 42);
            for (i, day) in days.iter().enumerate() {
                assert_eq!(
                    day.date.weekday(),
                    days[i % 7].date.weekday(),
                    "{first_day_of_week}: {}",
                    day.date
                );
            }
            assert_eq!(days[0].date.weekday(), first_weekday(first_day_of_week));
        }
    }

    #[test]
    fn the_grid_marks_the_month_today_and_the_day_picked() {
        let mut calendar = Calendar::on(date(2026, 12, 5));
        calendar.select_day(24);
        let days = calendar.days(6);

        let in_month: Vec<i8> = days
            .iter()
            .filter(|d| d.in_month)
            .map(|d| d.date.day())
            .collect();
        assert_eq!(in_month, (1..=31).collect::<Vec<_>>());
        let today: Vec<Date> = days.iter().filter(|d| d.today).map(|d| d.date).collect();
        assert_eq!(today, [date(2026, 12, 5)]);
        let picked: Vec<Date> = days.iter().filter(|d| d.selected).map(|d| d.date).collect();
        assert_eq!(picked, [date(2026, 12, 24)]);
    }

    #[test]
    fn the_months_go_back_and_forth_across_the_year() {
        let mut calendar = Calendar::on(date(2026, 12, 5));
        calendar.next_month();
        assert_eq!(calendar.selected, date(2027, 1, 5));
        calendar.previous_month();
        calendar.previous_month();
        assert_eq!(calendar.selected, date(2026, 11, 5));
        assert_eq!(calendar.today, date(2026, 12, 5), "today stays today");
    }

    /// From the 31st, a shorter month lands on its last day.
    #[test]
    fn a_shorter_month_lands_on_its_last_day() {
        let mut calendar = Calendar::on(date(2026, 1, 31));
        calendar.next_month();
        assert_eq!(calendar.selected, date(2026, 2, 28));
    }

    #[test]
    fn a_day_the_month_lacks_picks_nothing() {
        let mut calendar = Calendar::on(date(2026, 2, 3));
        calendar.select_day(30);
        assert_eq!(calendar.selected, date(2026, 2, 3));
    }
}
