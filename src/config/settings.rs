// SPDX-License-Identifier: GPL-3.0-only
//! The applet's settings: one file, `settings.ron`, for every side of every
//! panel the applet runs on. Each side is its own process, and each watches
//! the file (`app::subscription::watch_settings`), so a change made in one
//! popup shows in all of them.
use super::lenient::{bool_or_default, variant_or_default};
use crate::features::{CLIENT_NAME, Feature};
use crate::models::palette::ColorPalette;
use crate::models::theme::{IconAlignment, VisualizationTheme, WorkingAnimationTheme};
use log::{debug, error, warn};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The settings file's name, in [`AppletConfig::config_dir`].
pub const SETTINGS_FILE: &str = "settings.ron";

/// What this process last saved, by file: there is one, but a test saves its
/// own. Held while it saves, and while its watch reads the file, so the watch
/// can tell this applet's own saves from the others' (see
/// [`AppletConfig::read_new`]).
static OWN_SAVES: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppletConfig {
    pub visualization: VisualizationConfig,
    pub ui: UiConfig,
}

/// How the panel draws both products' activity: one style and one working
/// animation, in a pair of colors that tells the two products apart.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisualizationConfig {
    #[serde(deserialize_with = "variant_or_default")]
    pub theme: VisualizationTheme,
    /// Animation shown while a product works: transcribing for speech to
    /// text, synthesizing the first audio for text to speech.
    #[serde(deserialize_with = "variant_or_default")]
    pub working_animation: WorkingAnimationTheme,
    /// The pair of colors the products draw in, one each.
    #[serde(deserialize_with = "variant_or_default")]
    pub palette: ColorPalette,
    /// Whether dictation shows its words, as a caption, in place of the
    /// visualization, on the Full applet and in clock mode. Off unless
    /// asked for: it takes reading every transcript on the machine, which
    /// the daemon asks the user to allow.
    #[serde(deserialize_with = "bool_or_default")]
    pub live_transcript: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub show_icon: bool,
    #[serde(deserialize_with = "variant_or_default")]
    pub icon_alignment: IconAlignment,
    /// How far the visualization runs along the panel, in pixels:
    /// its width on a top or bottom panel, its height on a side one.
    pub applet_width: u32,
    /// The same, for clock mode, which draws the whole visualization where
    /// a side draws half of it, so it gets room for both: its own setting,
    /// so the clock's doesn't stretch the sides, which share this file.
    pub clock_width: u32,
    pub show_visualization: bool, // Whether to show visualizations when recording
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            show_icon: true,
            icon_alignment: IconAlignment::End,
            applet_width: 120,        // Default width in pixels
            clock_width: 240,         // Two halves at their default width
            show_visualization: true, // Default to showing visualizations when recording
        }
    }
}

impl AppletConfig {
    /// The applet's own config directory, `$XDG_CONFIG_HOME/super-cosmic-applet`,
    /// beside the products' own.
    pub fn config_dir() -> PathBuf {
        super_engine_protocol::paths::config_dir(Feature::Stt.spec()).with_file_name(CLIENT_NAME)
    }

    /// Parse `settings.ron`, falling back to defaults on a parse error. Pure
    /// (no I/O) so the load/reset decision is unit-testable. Returns the
    /// config and whether a reset occurred.
    fn parse_or_reset(content: &str) -> (Self, bool) {
        match ron::from_str::<AppletConfig>(content) {
            Ok(config) => (config, false),
            Err(e) => {
                warn!("Failed to parse the applet's settings: {e}. Using defaults.");
                (Self::default(), true)
            }
        }
    }

    /// Load the settings: the defaults until an applet has saved some.
    pub fn load() -> Self {
        Self::load_in(&Self::config_dir())
    }

    /// [`Self::load`], from the settings file in `dir`.
    fn load_in(dir: &Path) -> Self {
        let path = dir.join(SETTINGS_FILE);
        match fs::read_to_string(&path) {
            Ok(content) => Self::parse_or_reset(&content).0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                warn!("Failed to read {}: {e}. Using defaults.", path.display());
                Self::default()
            }
        }
    }

    /// The settings another applet, or a hand edit, just saved to `path`.
    ///
    /// `None` for what this process saved itself. Its own saves reach its
    /// watch like the others', and during a run of them, a slider drag,
    /// applying an earlier one would set the slider back. Taking the lock
    /// [`Self::save_in`] holds makes the comparison exact: the file is read
    /// either wholly before a save or wholly after it.
    ///
    /// `None` too while the file is missing or doesn't parse, say halfway
    /// through a hand edit, so the running applet keeps what it has instead
    /// of resetting.
    pub fn read_new(path: &Path) -> Option<Self> {
        let own = OWN_SAVES.lock().unwrap_or_else(PoisonError::into_inner);
        let content = fs::read_to_string(path).ok()?;
        if own.get(path) == Some(&content) {
            return None;
        }
        drop(own);
        ron::from_str(&content)
            .inspect_err(|e| debug!("Ignoring the settings file for now: {e}"))
            .ok()
    }

    /// Save the settings to `dir`, by writing them beside the file and
    /// renaming them over it, so an applet watching the file never reads half
    /// of it.
    pub fn save_in(&self, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
        fs::create_dir_all(dir)?;
        let content = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())?;
        // One temporary file per process, so two applets saving at once each
        // rename a whole file into place.
        let temporary = dir.join(format!(".{SETTINGS_FILE}.{}", std::process::id()));
        let path = dir.join(SETTINGS_FILE);
        let mut own = OWN_SAVES.lock().unwrap_or_else(PoisonError::into_inner);
        fs::write(&temporary, &content)?;
        fs::rename(&temporary, &path)?;
        own.insert(path.clone(), content);
        debug!("Saved the applet's settings to {}", path.display());
        Ok(())
    }

    /// Apply an in-place mutation and save it to `dir`. Replaces the fan-out
    /// of `update_*` setters (Applet Tier 3 #21): `config.update_in(dir, |c|
    /// c.ui.show_icon = v)` mutates then saves, logging (not propagating) a
    /// write failure.
    pub fn update_in(&mut self, dir: &Path, mutate: impl FnOnce(&mut Self)) {
        mutate(self);
        if let Err(e) = self.save_in(dir) {
            error!("Failed to save config: {e}");
        }
    }
}

#[cfg(test)]
mod working_animation_config_tests {
    use super::AppletConfig;
    use crate::models::theme::WorkingAnimationTheme;

    #[test]
    fn default_working_animation_is_droplet() {
        let cfg = AppletConfig::default();
        assert_eq!(
            cfg.visualization.working_animation,
            WorkingAnimationTheme::Droplet
        );
    }

    #[test]
    fn old_settings_without_the_field_still_load() {
        // A settings file from before the field existed must still parse
        // (serde default) and yield Droplet, not reset everything else.
        let full = ron::ser::to_string_pretty(&AppletConfig::default(), Default::default())
            .expect("serialize");
        let without: String = full
            .lines()
            .filter(|l| !l.trim_start().starts_with("working_animation"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !without.contains("working_animation"),
            "test setup: line not removed"
        );
        let (cfg, was_reset) = AppletConfig::parse_or_reset(&without);
        assert!(!was_reset, "old settings must still parse:\n{without}");
        assert_eq!(
            cfg.visualization.working_animation,
            WorkingAnimationTheme::Droplet
        );
    }
}

#[cfg(test)]
mod settings_file_tests {
    //! `settings.ron`, as the applet saves it and as a hand edit may leave it.
    use super::{AppletConfig, VisualizationConfig};
    use crate::models::palette::ColorPalette;
    use crate::models::theme::{IconAlignment, VisualizationTheme, WorkingAnimationTheme};

    #[test]
    fn every_setting_survives_a_save() {
        let mut cfg = AppletConfig::default();
        cfg.visualization = VisualizationConfig {
            theme: VisualizationTheme::Waveform,
            working_animation: WorkingAnimationTheme::Comet,
            palette: ColorPalette::CitrusAndSea,
            live_transcript: true,
        };
        cfg.ui.show_icon = false;
        cfg.ui.icon_alignment = IconAlignment::Center;
        cfg.ui.applet_width = 210;
        cfg.ui.show_visualization = false;

        let saved = ron::ser::to_string_pretty(&cfg, Default::default()).expect("serialize");
        let (back, was_reset) = AppletConfig::parse_or_reset(&saved);

        assert!(!was_reset, "saved settings must load:\n{saved}");
        assert_eq!(back, cfg);
    }

    #[test]
    fn a_missing_setting_takes_its_default() {
        let (cfg, was_reset) = AppletConfig::parse_or_reset("(ui: (applet_width: 200))");

        assert!(!was_reset);
        assert_eq!(cfg.ui.applet_width, 200);
        let defaults = AppletConfig::default();
        assert_eq!(cfg.ui.show_icon, defaults.ui.show_icon);
        assert_eq!(cfg.ui.icon_alignment, defaults.ui.icon_alignment);
        assert_eq!(cfg.visualization, defaults.visualization);
    }

    /// Files saved before clock mode have no clock width: the clock takes
    /// two default halves' worth, and the sides keep theirs.
    #[test]
    fn a_file_from_before_clock_mode_gives_the_clock_two_halves() {
        let (cfg, was_reset) = AppletConfig::parse_or_reset("(ui: (applet_width: 150))");
        assert!(!was_reset);
        assert_eq!(cfg.ui.applet_width, 150);
        assert_eq!(cfg.ui.clock_width, 240);
    }

    #[test]
    fn the_clock_width_is_saved_and_read_apart_from_the_sides() {
        let (cfg, _) = AppletConfig::parse_or_reset("(ui: (applet_width: 100, clock_width: 520))");
        assert_eq!((cfg.ui.applet_width, cfg.ui.clock_width), (100, 520));
        let written = ron::to_string(&cfg).expect("serialize");
        assert_eq!(AppletConfig::parse_or_reset(&written).0, cfg);
    }

    #[test]
    fn an_unknown_value_falls_back_without_a_reset() {
        let (cfg, was_reset) = AppletConfig::parse_or_reset(
            "(
                visualization: (theme: Nonexistent, palette: Rainbow, working_animation: Comet),
                ui: (icon_alignment: sideways, applet_width: 150),
            )",
        );

        assert!(!was_reset, "one bad value must not cost the whole file");
        assert_eq!(cfg.visualization.theme, VisualizationTheme::default());
        assert_eq!(cfg.visualization.palette, ColorPalette::default());
        assert_eq!(
            cfg.visualization.working_animation,
            WorkingAnimationTheme::Comet
        );
        assert_eq!(cfg.ui.icon_alignment, IconAlignment::default());
        assert_eq!(cfg.ui.applet_width, 150);
    }

    /// Releases before the palettes set each product's look apart. Such a
    /// file still loads, keeping its other settings, with the shared look at
    /// its defaults.
    #[test]
    fn a_file_with_a_look_per_product_still_loads() {
        let (cfg, was_reset) = AppletConfig::parse_or_reset(
            "(
                visualization: (
                    stt: (
                        theme: BottomEqualizer,
                        working_animation: Droplet,
                        colors: (light_colors: DarkViolet, dark_colors: SystemAccent),
                    ),
                    tts: (
                        theme: Pulse,
                        working_animation: Comet,
                        colors: (light_colors: Orange, dark_colors: SystemAccent),
                    ),
                ),
                ui: (show_icon: false, applet_width: 300),
            )",
        );

        assert!(!was_reset, "an old file must not reset");
        assert_eq!(cfg.visualization, VisualizationConfig::default());
        assert!(!cfg.ui.show_icon);
        assert_eq!(cfg.ui.applet_width, 300);
    }

    /// Reading every dictation takes the user's consent, so the transcript
    /// is off until they turn it on.
    #[test]
    fn the_live_transcript_is_off_by_default() {
        assert!(!AppletConfig::default().visualization.live_transcript);
        let (cfg, was_reset) = AppletConfig::parse_or_reset("(ui: (applet_width: 150))");
        assert!(!was_reset);
        assert!(
            !cfg.visualization.live_transcript,
            "a file from before it turned it on"
        );
    }

    #[test]
    fn the_live_transcript_is_saved_and_read() {
        let mut cfg = AppletConfig::default();
        cfg.visualization.live_transcript = true;
        let written = ron::ser::to_string_pretty(&cfg, Default::default()).expect("serialize");
        assert!(written.contains("live_transcript: true"), "{written}");
        assert_eq!(AppletConfig::parse_or_reset(&written), (cfg, false));
    }

    /// A hand edit that isn't `true` or `false` leaves it off, and the rest
    /// of the file as it was.
    #[test]
    fn a_live_transcript_that_isnt_on_or_off_is_off_without_a_reset() {
        let (cfg, was_reset) = AppletConfig::parse_or_reset(
            "(visualization: (live_transcript: yes, palette: Aurora), ui: (applet_width: 150))",
        );
        assert!(!was_reset, "one bad value must not cost the whole file");
        assert!(!cfg.visualization.live_transcript);
        assert_eq!(cfg.visualization.palette, ColorPalette::Aurora);
        assert_eq!(cfg.ui.applet_width, 150);
    }

    #[test]
    fn a_corrupt_file_resets_to_default() {
        let (cfg, was_reset) = AppletConfig::parse_or_reset("not ::: valid ron (");
        assert!(was_reset, "garbage input must trigger a reset");
        assert_eq!(cfg, AppletConfig::default());
    }
}

#[cfg(test)]
mod load_and_save_tests {
    //! The settings on disk, in a scratch directory standing in for
    //! `~/.config/super-cosmic-applet`.
    use super::{AppletConfig, SETTINGS_FILE};
    use crate::features::Feature;
    use std::fs;
    use std::path::PathBuf;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "super-cosmic-applet-load-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create scratch dir");
            Self(dir)
        }

        fn dir(&self, name: &str) -> PathBuf {
            let dir = self.0.join(name);
            fs::create_dir_all(&dir).expect("create dir");
            dir
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn with_width(width: u32) -> AppletConfig {
        let mut config = AppletConfig::default();
        config.ui.applet_width = width;
        config
    }

    #[test]
    fn saved_settings_load_back() {
        let scratch = Scratch::new("round-trip");
        let dir = scratch.dir("applet");
        with_width(240).save_in(&dir).expect("save");

        assert_eq!(AppletConfig::load_in(&dir), with_width(240));
        // The temporary file the save renamed into place is gone.
        let left: Vec<_> = fs::read_dir(&dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(left, [SETTINGS_FILE]);
    }

    #[test]
    fn a_corrupt_settings_file_loads_the_defaults() {
        let scratch = Scratch::new("corrupt-ron");
        let dir = scratch.dir("applet");
        fs::write(dir.join(SETTINGS_FILE), "not ::: ron (").expect("write");

        assert_eq!(AppletConfig::load_in(&dir), AppletConfig::default());
    }

    #[test]
    fn with_nothing_on_disk_the_defaults_load() {
        let scratch = Scratch::new("empty");
        assert_eq!(
            AppletConfig::load_in(&scratch.dir("applet")),
            AppletConfig::default()
        );
    }

    #[test]
    fn an_unreadable_settings_file_loads_the_defaults() {
        let scratch = Scratch::new("unreadable");
        let dir = scratch.dir("applet");
        fs::create_dir_all(dir.join(SETTINGS_FILE)).expect("a directory where the file goes");

        assert_eq!(AppletConfig::load_in(&dir), AppletConfig::default());
    }

    #[test]
    fn saving_where_no_directory_can_be_made_fails() {
        let scratch = Scratch::new("save-fails");
        let file = scratch.0.join("a-file");
        fs::write(&file, "").expect("write");

        assert!(with_width(200).save_in(&file.join("applet")).is_err());
    }

    #[test]
    fn a_change_is_saved() {
        let scratch = Scratch::new("update");
        let dir = scratch.dir("applet");
        let mut config = AppletConfig::default();

        config.update_in(&dir, |c| c.ui.show_icon = false);

        assert!(!config.ui.show_icon);
        assert_eq!(AppletConfig::load_in(&dir), config);
    }

    /// The applet keeps running on what the user chose even when the disk
    /// won't take it.
    #[test]
    fn a_change_that_cant_be_saved_still_applies() {
        let scratch = Scratch::new("update-fails");
        let file = scratch.0.join("a-file");
        fs::write(&file, "").expect("write");
        let mut config = AppletConfig::default();

        config.update_in(&file.join("applet"), |c| c.ui.applet_width = 77);

        assert_eq!(config.ui.applet_width, 77);
    }

    #[test]
    fn another_applets_save_is_new_and_this_ones_is_not() {
        let scratch = Scratch::new("read-new");
        let dir = scratch.dir("applet");
        let path = dir.join(SETTINGS_FILE);

        assert_eq!(AppletConfig::read_new(&path), None, "no file yet");

        with_width(150).save_in(&dir).expect("save");
        assert_eq!(
            AppletConfig::read_new(&path),
            None,
            "this applet's own save"
        );

        let theirs = ron::ser::to_string_pretty(&with_width(260), Default::default()).unwrap();
        fs::write(&path, theirs).expect("write");
        assert_eq!(AppletConfig::read_new(&path), Some(with_width(260)));

        fs::write(&path, "(ui: (applet_width: ").expect("write");
        assert_eq!(AppletConfig::read_new(&path), None, "half a hand edit");
    }

    /// Beside the products' own directories, under the applet's name.
    #[test]
    fn the_settings_live_in_the_applets_own_directory() {
        let dir = AppletConfig::config_dir();
        assert_eq!(
            dir.file_name().and_then(|n| n.to_str()),
            Some("super-cosmic-applet")
        );
        assert_eq!(
            dir.parent(),
            super_engine_protocol::paths::config_dir(Feature::Stt.spec()).parent()
        );
    }
}
