// SPDX-License-Identifier: GPL-3.0-only
//! The settings COSMIC's own clock reads, which clock mode reads too, so the
//! clock here looks the way the user set the clock up in COSMIC Settings.
//!
//! Ported from cosmic-applet-time, pop-os/cosmic-applets, GPL-3.0-only
//! (`cosmic-applets-config/src/time.rs`). Copyright 2023 System76.
//!
//! Read only: the applet watches the entry (`Core::watch_config`) and never
//! writes it. COSMIC Settings owns it.
use cosmic::cosmic_config::{self, CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry};

/// The cosmic-config entry COSMIC's clock applet keeps its settings under.
pub const CONFIG_ID: &str = "com.system76.CosmicAppletTime";

// The bools are COSMIC's: each is a key of the entry, by its field's name.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, CosmicConfigEntry, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[version = 1]
pub struct TimeAppletConfig {
    /// A 24-hour clock rather than a 12-hour one.
    pub military_time: bool,
    pub show_seconds: bool,
    /// The calendar's first column: 0 is Monday, through 6, Sunday.
    pub first_day_of_week: u8,
    pub show_date_in_top_panel: bool,
    /// The weekday too, with the date on a top or bottom panel.
    pub show_weekday: bool,
    /// A strftime format that replaces all of the above in the panel, when
    /// set.
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub format_strftime: String,
}

impl Default for TimeAppletConfig {
    /// The defaults COSMIC's clock starts from, for a user who never changed
    /// them.
    fn default() -> Self {
        Self {
            military_time: false,
            show_seconds: false,
            first_day_of_week: 6,
            show_date_in_top_panel: true,
            show_weekday: false,
            format_strftime: String::new(),
        }
    }
}

/// strftime specifiers that print seconds. Subsecond specifiers aren't
/// listed: the clock never ticks faster than once a second. Not exhaustive:
/// a locale's `%X` may print seconds too.
const STRFTIME_SECONDS: &[char] = &['S', 'T', '+', 's'];

impl TimeAppletConfig {
    /// Whether the clock has to tick every second rather than every minute:
    /// it shows seconds, or the user's strftime format prints them whatever
    /// `show_seconds` says, as upstream decides it.
    pub fn ticks_every_second(&self) -> bool {
        if self.format_strftime.is_empty() {
            self.show_seconds
        } else {
            self.format_strftime
                .split('%')
                .skip(1)
                .any(|s| STRFTIME_SECONDS.contains(&s.chars().next().unwrap_or_default()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TimeAppletConfig;

    #[test]
    fn the_defaults_are_cosmics_own() {
        let config = TimeAppletConfig::default();
        assert!(!config.military_time);
        assert!(!config.show_seconds);
        assert_eq!(config.first_day_of_week, 6, "Sunday");
        assert!(config.show_date_in_top_panel);
        assert!(!config.show_weekday);
        assert!(config.format_strftime.is_empty());
    }

    #[test]
    fn it_ticks_every_second_only_to_show_seconds() {
        let mut config = TimeAppletConfig::default();
        assert!(!config.ticks_every_second());
        config.show_seconds = true;
        assert!(config.ticks_every_second());
    }

    /// A strftime format decides by itself: its seconds tick every second
    /// whatever the toggle says, and without them the toggle is moot.
    #[test]
    fn a_strftime_format_ticks_as_often_as_it_prints() {
        let mut config = TimeAppletConfig {
            format_strftime: "%H:%M:%S".into(),
            ..Default::default()
        };
        assert!(config.ticks_every_second());
        config.format_strftime = "%a %H:%M".into();
        config.show_seconds = true;
        assert!(!config.ticks_every_second());
        config.format_strftime = "%T".into();
        assert!(config.ticks_every_second());
    }
}
