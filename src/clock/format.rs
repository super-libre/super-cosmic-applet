// SPDX-License-Identifier: GPL-3.0-only
//! The clock's text: what the panel shows and what the calendar heads with,
//! localized as COSMIC's clock localizes it, through ICU4X.
//!
//! Ported from cosmic-applet-time, pop-os/cosmic-applets, GPL-3.0-only
//! (`cosmic-applet-time/src/window.rs`). Copyright 2023 System76.
//!
//! Upstream formats inside its view functions; here the formatting is pulled
//! out into plain functions of the settings, the locale and the time, so
//! tests can pin the text for a locale and an instant of their own.
use icu::{
    datetime::{
        DateTimeFormatter, DateTimeFormatterPreferences, fieldsets,
        input::{Date as IcuDate, DateTime, Time},
        options::TimePrecision,
    },
    locale::{Locale, preferences::extensions::unicode::keywords::HourCycle},
};
use jiff::{Zoned, civil::Date, fmt::strtime};

use super::config::TimeAppletConfig;

/// The locale dates and times are written in: `LC_TIME`, then `LC_ALL`, then
/// `LANG`, the first one ICU understands, else US English.
pub fn system_locale() -> Locale {
    for var in ["LC_TIME", "LC_ALL", "LANG"] {
        if let Ok(value) = std::env::var(var)
            && let Some(locale) = parse_locale(&value)
        {
            return locale;
        }
    }
    log::warn!("No valid locale found in the environment; writing dates in en-US");
    english()
}

/// A POSIX locale name, like `de_DE.UTF-8`, as ICU's locale: the whole of
/// it, else its language alone.
fn parse_locale(value: &str) -> Option<Locale> {
    let cleaned = value.split('.').next().unwrap_or(value).replace('_', "-");
    Locale::try_from_str(&cleaned).ok().or_else(|| {
        cleaned
            .split('-')
            .next()
            .and_then(|language| Locale::try_from_str(language).ok())
    })
}

/// US English, the fallback when the environment names no locale.
pub fn english() -> Locale {
    Locale::try_from_str("en-US").expect("en-US is a valid locale")
}

/// `date`, at the time of day of `now`: what ICU formats. The calendar's
/// labels only show the date part, but ICU wants a whole date and time.
fn icu_datetime(date: Date, now: &Zoned) -> DateTime<icu::calendar::Gregorian> {
    DateTime {
        date: IcuDate::try_new_gregorian(
            i32::from(date.year()),
            date.month().unsigned_abs(),
            date.day().unsigned_abs(),
        )
        .expect("a jiff date is a valid Gregorian date"),
        time: Time::try_new(
            now.hour().unsigned_abs(),
            now.minute().unsigned_abs(),
            now.second().unsigned_abs(),
            0,
        )
        .expect("a jiff time is a valid time"),
    }
}

/// Format `date` (at `now`'s time of day) with a field set, for `prefs`.
/// A macro rather than a function: each field set is its own type, with
/// data bounds too long to spell out.
macro_rules! localized {
    ($prefs:expr, $fieldset:expr, $date:expr, $now:expr $(,)?) => {
        DateTimeFormatter::try_new($prefs, $fieldset)
            .expect("ICU's compiled data covers every field set the clock uses")
            .format(&icu_datetime($date, $now))
            .to_string()
    };
}

/// The preferences the panel's text is written with: the locale's, in the
/// hour cycle the user picked.
fn panel_prefs(config: &TimeAppletConfig, locale: &Locale) -> DateTimeFormatterPreferences {
    let mut prefs = DateTimeFormatterPreferences::from(locale.clone());
    prefs.hour_cycle = Some(if config.military_time {
        HourCycle::H23
    } else {
        HourCycle::H12
    });
    prefs
}

/// The user's strftime format applied to `now`, when they set one and it
/// formats. It stands alone, without ICU, as upstream has it: it may spell
/// out what the locale would.
///
/// Never `strtime::format(..).to_string()`'s panicking path: a bad
/// specifier is an error here, and the localized text shows instead.
fn strftime(config: &TimeAppletConfig, now: &Zoned) -> Option<String> {
    (!config.format_strftime.is_empty())
        .then(|| strtime::format(&config.format_strftime, now).ok())
        .flatten()
}

/// The time on a top or bottom panel: one line, with the date and weekday
/// as the user set them.
pub fn horizontal(config: &TimeAppletConfig, locale: &Locale, now: &Zoned) -> String {
    if let Some(text) = strftime(config, now) {
        return text;
    }
    let prefs = panel_prefs(config, locale);
    let precision = if config.show_seconds {
        TimePrecision::Second
    } else {
        TimePrecision::Minute
    };
    let date = now.date();
    if config.show_date_in_top_panel {
        if config.show_weekday {
            localized!(
                prefs,
                fieldsets::MDET::medium().with_time_precision(precision),
                date,
                now,
            )
        } else {
            localized!(
                prefs,
                fieldsets::MDT::medium().with_time_precision(precision),
                date,
                now,
            )
        }
    } else {
        localized!(
            prefs,
            fieldsets::T::medium().with_time_precision(precision),
            date,
            now,
        )
    }
}

/// The time on a side panel, stacked: each word on a line of its own, so
/// the column stays as narrow as the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vertical {
    /// The date's words, above a rule, when the date shows. `None` for a
    /// strftime format, which is all in `time`.
    pub date: Option<Vec<String>>,
    /// The time's parts: hours and minutes (and seconds) apart, and the
    /// day period.
    pub time: Vec<String>,
}

pub fn vertical(config: &TimeAppletConfig, locale: &Locale, now: &Zoned) -> Vertical {
    if let Some(text) = strftime(config, now) {
        return Vertical {
            date: None,
            time: text.split_whitespace().map(str::to_owned).collect(),
        };
    }
    let prefs = panel_prefs(config, locale);
    let date = config.show_date_in_top_panel.then(|| {
        localized!(prefs, fieldsets::MD::medium(), now.date(), now)
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    });
    let precision = if config.show_seconds {
        TimePrecision::Second
    } else {
        TimePrecision::Minute
    };
    let time = localized!(
        prefs,
        fieldsets::T::medium().with_time_precision(precision),
        now.date(),
        now,
    );
    // Upstream's own split, until ICU4X can format to parts:
    // https://github.com/unicode-org/icu4x/issues/4936
    Vertical {
        date,
        time: time
            .split_whitespace()
            .flat_map(|s| s.split(':'))
            .map(str::to_owned)
            .collect(),
    }
}

/// The calendar's heading: the selected day's date, written out long.
pub fn long_date(locale: &Locale, date: Date, now: &Zoned) -> String {
    localized!(
        DateTimeFormatterPreferences::from(locale.clone()),
        fieldsets::YMD::long(),
        date,
        now,
    )
}

/// The selected day's weekday, written out, under the heading.
pub fn long_weekday(locale: &Locale, date: Date, now: &Zoned) -> String {
    localized!(
        DateTimeFormatterPreferences::from(locale.clone()),
        fieldsets::E::long(),
        date,
        now,
    )
}

/// A weekday's short name, for the head of its column in the month grid.
pub fn short_weekday(locale: &Locale, date: Date, now: &Zoned) -> String {
    localized!(
        DateTimeFormatterPreferences::from(locale.clone()),
        fieldsets::E::short(),
        date,
        now,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saturday 5 December 2026, 14:07:09, in UTC.
    fn afternoon() -> Zoned {
        "2026-12-05T14:07:09[UTC]".parse().expect("a valid time")
    }

    fn config(military_time: bool, show_seconds: bool, show_date: bool) -> TimeAppletConfig {
        TimeAppletConfig {
            military_time,
            show_seconds,
            show_date_in_top_panel: show_date,
            ..Default::default()
        }
    }

    /// ICU separates the time from its day period with a narrow no-break
    /// space, as CLDR does. Tests compare with plain spaces.
    fn plain(text: &str) -> String {
        text.replace(['\u{202f}', '\u{a0}'], " ")
    }

    fn time_only(military_time: bool, show_seconds: bool) -> String {
        plain(&horizontal(
            &config(military_time, show_seconds, false),
            &english(),
            &afternoon(),
        ))
    }

    #[test]
    fn a_12_hour_clock_shows_the_day_period() {
        assert_eq!(time_only(false, false), "2:07 PM");
    }

    #[test]
    fn a_24_hour_clock_runs_past_noon() {
        assert_eq!(time_only(true, false), "14:07");
    }

    #[test]
    fn seconds_show_only_when_asked_for() {
        assert_eq!(time_only(false, true), "2:07:09 PM");
        assert_eq!(time_only(true, true), "14:07:09");
    }

    #[test]
    fn the_date_comes_before_the_time_and_the_weekday_before_that() {
        let mut with_date = config(false, false, true);
        let text = plain(&horizontal(&with_date, &english(), &afternoon()));
        assert!(
            text.starts_with("Dec 5") && text.ends_with("2:07 PM"),
            "{text}"
        );
        assert!(!text.contains("Sat"), "{text}");

        with_date.show_weekday = true;
        let text = plain(&horizontal(&with_date, &english(), &afternoon()));
        assert!(
            text.starts_with("Sat") && text.ends_with("2:07 PM"),
            "{text}"
        );
    }

    #[test]
    fn a_strftime_format_replaces_the_localized_text() {
        let custom = TimeAppletConfig {
            format_strftime: "%H.%M.%S".into(),
            ..Default::default()
        };
        assert_eq!(horizontal(&custom, &english(), &afternoon()), "14.07.09");
    }

    /// A format jiff can't apply falls back to the localized text rather
    /// than panicking the panel.
    #[test]
    fn a_broken_strftime_format_falls_back_to_the_localized_text() {
        let broken = TimeAppletConfig {
            format_strftime: "%H %".into(),
            show_date_in_top_panel: false,
            ..Default::default()
        };
        assert_eq!(
            plain(&horizontal(&broken, &english(), &afternoon())),
            "2:07 PM"
        );
    }

    /// On a side panel every part of the time gets a line of its own, and
    /// the date its own lines above them.
    #[test]
    fn a_side_panel_stacks_the_parts() {
        let stacked = vertical(&config(false, true, true), &english(), &afternoon());
        assert_eq!(stacked.date, Some(vec!["Dec".to_string(), "5".to_string()]));
        assert_eq!(
            stacked.time.iter().map(|p| plain(p)).collect::<Vec<_>>(),
            ["2", "07", "09 PM"]
                .iter()
                .flat_map(|p| p.split(' '))
                .collect::<Vec<_>>()
        );

        let bare = vertical(&config(true, false, false), &english(), &afternoon());
        assert_eq!(bare.date, None);
        assert_eq!(bare.time, ["14", "07"]);
    }

    #[test]
    fn the_calendar_heading_writes_the_date_out() {
        let now = afternoon();
        assert_eq!(long_date(&english(), now.date(), &now), "December 5, 2026");
        assert_eq!(long_weekday(&english(), now.date(), &now), "Saturday");
        assert_eq!(short_weekday(&english(), now.date(), &now), "Sat");
    }

    /// The locale changes the words, not just the order: the same day in
    /// German.
    #[test]
    fn another_locale_writes_its_own_words() {
        let now = afternoon();
        let german = parse_locale("de_DE.UTF-8").expect("de-DE parses");
        assert_eq!(long_weekday(&german, now.date(), &now), "Samstag");
        let text = horizontal(&config(true, false, false), &german, &now);
        assert_eq!(text, "14:07");
    }

    #[test]
    fn a_posix_locale_name_parses_whole_or_by_its_language() {
        assert_eq!(
            parse_locale("en_GB.UTF-8").map(|l| l.to_string()),
            Some("en-GB".into())
        );
        assert_eq!(parse_locale("C").map(|l| l.to_string()), None);
    }
}
