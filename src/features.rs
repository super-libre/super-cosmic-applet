// SPDX-License-Identifier: GPL-3.0-only
//! Super Voice's two features, and what the applet asks of the daemon for
//! each.
//!
//! One daemon serves both features, so the applet holds one session with it:
//! both features present the same [`AppId`] and scopes, and share the token.
//! Each feature has its own `/events` subscription, for its own topics, and
//! its own status line and settings app.

use std::path::{Path, PathBuf};

use super_engine_client::session::AppId;
use super_engine_protocol::ProductSpec;
use super_voice_registry_types::product::SUPER_VOICE;

/// The applet's name as the daemon's client list knows it: its binary, and
/// the name its session token is stored under.
pub const CLIENT_NAME: &str = "super-cosmic-applet";

/// The applet's name in the daemon's consent dialog.
pub const APP_NAME: &str = "Super Applet";

/// Every scope the applet needs, for both features. One token serves both,
/// so it asks for all of them at once: `audio_visualization` for the level
/// meters, `recording_events` for dictation, `playback_events` for speech.
const SCOPES: &[&str] = &["recording_events", "playback_events", "audio_visualization"];

/// [`SCOPES`], and `global_transcriptions` for the live transcript. The
/// daemon's consent dialog says what that one gives: "Read live and final
/// transcription text from every app on this device". So the applet asks
/// for it only while the user has the transcript on.
const SCOPES_WITH_TRANSCRIPTS: &[&str] = &[
    "recording_events",
    "playback_events",
    "audio_visualization",
    "global_transcriptions",
];

/// Speech to text's topics: the recording cycle, and the microphone's level.
const STT_TOPICS: &[&str] = &[
    "recording_state",
    "frequency_bands",
    "transcribing_started",
    "transcribing_stopped",
];

/// [`STT_TOPICS`], and the words: each preview as it comes, and the take's
/// final text.
const STT_TOPICS_WITH_TRANSCRIPTS: &[&str] = &[
    "recording_state",
    "frequency_bands",
    "transcribing_started",
    "transcribing_stopped",
    "partial_stt",
    "final_stt",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Stt,
    Tts,
}

impl Feature {
    pub const ALL: [Self; 2] = [Self::Stt, Self::Tts];

    /// The daemon's names. One daemon, so the same for both features.
    #[allow(
        clippy::unused_self,
        reason = "asked of a feature like the rest, though both answer alike"
    )]
    pub fn spec(self) -> &'static ProductSpec {
        &SUPER_VOICE
    }

    pub fn app_id(self) -> AppId {
        AppId {
            product: self.spec(),
            name: CLIENT_NAME,
        }
    }

    /// The scopes the applet's token carries: [`SCOPES`], and with
    /// `transcripts`, the one that reads dictation's words too. The same for
    /// both features, which share the token, and for every applet process,
    /// whichever of them draws the words: whichever asks first asks for all
    /// the settings want, so the others find a token that serves them too,
    /// without a consent dialog of their own.
    #[allow(
        clippy::unused_self,
        reason = "asked of a feature like the rest, though both answer alike"
    )]
    pub fn scopes(self, transcripts: bool) -> &'static [&'static str] {
        if transcripts {
            SCOPES_WITH_TRANSCRIPTS
        } else {
            SCOPES
        }
    }

    /// The `/events` topics the applet subscribes to for this feature, with
    /// dictation's words when `transcripts`: only an applet that draws them
    /// asks for them.
    ///
    /// The microphone's level is `frequency_bands`, the speakers'
    /// `playback_frequency_bands`. Text to speech's `speech_progress` is there
    /// for one transition: an utterance is accepted before any audio exists
    /// for it, and with a remote backend that gap is long enough to look like
    /// a hang. `spoken_ms > 0` is the daemon saying the first audio is playing.
    /// Speech has no words to show, so `transcripts` changes only dictation's.
    pub fn topics(self, transcripts: bool) -> &'static [&'static str] {
        match (self, transcripts) {
            (Self::Stt, false) => STT_TOPICS,
            (Self::Stt, true) => STT_TOPICS_WITH_TRANSCRIPTS,
            (Self::Tts, _) => &[
                "speaking_state",
                "speech_progress",
                "playback_frequency_bands",
            ],
        }
    }

    /// The name the popup shows for this feature, the one Super Voice's app
    /// gives it.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Stt => "Speech to text",
            Self::Tts => "Text to speech",
        }
    }

    /// Whether the feature is installed on this machine: the daemon binary
    /// sits beside the applet, as the installer puts them, or on `PATH`. One
    /// daemon serves both features, so they are installed together.
    ///
    /// A feature that is not installed gets no subscription and no status
    /// line, rather than a "Connecting..." that never ends.
    pub fn is_installed(self) -> bool {
        let beside_us = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let path = std::env::var_os("PATH");
        let path_dirs = path.iter().flat_map(std::env::split_paths);
        self.is_installed_in(beside_us.into_iter().chain(path_dirs))
    }

    /// Whether the daemon binary is a file in one of `dirs`.
    fn is_installed_in(self, dirs: impl IntoIterator<Item = PathBuf>) -> bool {
        let daemon = self.spec().daemon_binary();
        dirs.into_iter().any(|dir| dir.join(&daemon).is_file())
    }

    /// The daemon's HTTP socket.
    pub fn socket_path(self) -> PathBuf {
        super_engine_protocol::runtime::get_http_socket_path(self.spec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The daemon refuses a subscription whose topics its scopes don't grant,
    /// with a 403 for the whole stream.
    #[test]
    fn every_topic_is_granted_by_the_applets_scopes() {
        for product in Feature::ALL {
            for transcripts in [false, true] {
                assert_eq!(
                    super_engine_protocol::scopes::uncovered_topic(
                        product.spec(),
                        product.scopes(transcripts),
                        product.topics(transcripts)
                    ),
                    None,
                    "{} would refuse the subscription, transcripts {transcripts}",
                    product.display_name()
                );
            }
        }
    }

    /// An applet that doesn't draw the words, a side's, subscribes without
    /// them on the token the settings want, which carries them.
    #[test]
    fn the_wider_token_grants_the_narrower_topics() {
        for product in Feature::ALL {
            assert_eq!(
                super_engine_protocol::scopes::uncovered_topic(
                    product.spec(),
                    product.scopes(true),
                    product.topics(false)
                ),
                None,
                "{}",
                product.display_name()
            );
        }
    }

    /// The token from before the transcript was turned on can't read the
    /// words. The daemon refuses the subscription that asks for them, which
    /// is the applet's cue to ask for the wider token.
    #[test]
    fn the_narrower_token_does_not_grant_the_words() {
        assert_eq!(
            super_engine_protocol::scopes::uncovered_topic(
                Feature::Stt.spec(),
                Feature::Stt.scopes(false),
                Feature::Stt.topics(true)
            ),
            Some("partial_stt")
        );
    }

    /// Reading every dictation on the machine is asked for only while the
    /// user has the transcript on, and the words are subscribed to only
    /// then.
    #[test]
    fn the_words_are_asked_for_only_with_the_transcript_on() {
        for product in Feature::ALL {
            assert!(!product.scopes(false).contains(&"global_transcriptions"));
            assert!(product.scopes(true).contains(&"global_transcriptions"));
            for topic in ["partial_stt", "final_stt"] {
                assert!(!product.topics(false).contains(&topic));
            }
        }
        for topic in ["partial_stt", "final_stt"] {
            assert!(Feature::Stt.topics(true).contains(&topic));
            assert!(
                !Feature::Tts.topics(true).contains(&topic),
                "speech has no words"
            );
        }
        // Everything else stays as it was.
        assert!(
            Feature::Stt
                .topics(false)
                .iter()
                .all(|t| Feature::Stt.topics(true).contains(t))
        );
        assert!(
            Feature::scopes(Feature::Stt, false)
                .iter()
                .all(|s| SCOPES_WITH_TRANSCRIPTS.contains(s))
        );
    }

    /// Both features reach the one daemon with the one token: the same
    /// socket, the same client, the same scopes. A token minted for one
    /// feature's subscription must serve the other's too.
    #[test]
    fn both_features_share_the_daemon_and_the_token() {
        assert_eq!(Feature::Stt.socket_path(), Feature::Tts.socket_path());
        let (stt, tts) = (Feature::Stt.app_id(), Feature::Tts.app_id());
        assert_eq!(stt.name, tts.name);
        assert!(std::ptr::eq(stt.product, tts.product));
        for transcripts in [false, true] {
            assert_eq!(
                Feature::Stt.scopes(transcripts),
                Feature::Tts.scopes(transcripts)
            );
        }
    }
}

/// Super Voice's settings app, which the popup's launch button opens. One app
/// shows both features.
pub struct SettingsApp {
    /// The executable, looked up on `PATH` and in the install prefixes.
    pub binary: &'static str,
    /// Its icon in the icon theme: the name its desktop entry gives.
    pub icon: &'static str,
    /// What the launch button's tooltip calls it.
    pub name: &'static str,
}

pub const SETTINGS_APP: SettingsApp = SettingsApp {
    binary: "super-voice-app",
    icon: "super-voice-app",
    name: "Super Voice",
};

#[cfg(test)]
mod feature_tests {
    use super::{CLIENT_NAME, Feature};
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn both_features_open_super_voices_app() {
        assert_eq!(super::SETTINGS_APP.binary, "super-voice-app");
        // The launch row looks the icon up under the name the desktop entry
        // gives it, which is the binary's.
        assert_eq!(super::SETTINGS_APP.icon, super::SETTINGS_APP.binary);
        assert_eq!(super::SETTINGS_APP.name, "Super Voice");
    }

    #[test]
    fn the_features_are_shown_by_the_names_the_app_gives_them() {
        assert_eq!(Feature::Stt.display_name(), "Speech to text");
        assert_eq!(Feature::Tts.display_name(), "Text to speech");
    }

    /// The daemon keeps the applet's token under its client name.
    #[test]
    fn the_applet_presents_one_name_to_the_daemon() {
        for product in Feature::ALL {
            let app_id = product.app_id();
            assert_eq!(app_id.name, CLIENT_NAME);
            assert_eq!(app_id.product.slug, product.spec().slug);
        }
    }

    /// Each feature follows its own activity and its own sound: the
    /// microphone for dictation, the speakers for speech.
    #[test]
    fn each_feature_subscribes_to_its_own_activity() {
        for transcripts in [false, true] {
            let (stt, tts) = (
                Feature::Stt.topics(transcripts),
                Feature::Tts.topics(transcripts),
            );
            assert!(stt.contains(&"recording_state"));
            assert!(stt.contains(&"frequency_bands"));
            assert!(tts.contains(&"speaking_state"));
            assert!(tts.contains(&"playback_frequency_bands"));
            assert!(!tts.contains(&"frequency_bands"));
        }
    }

    /// A directory for one test, removed when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "super-cosmic-applet-features-{name}-{}",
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

    #[test]
    fn a_feature_is_installed_when_the_daemon_is_in_any_searched_dir() {
        let scratch = Scratch::new("installed");
        let (empty, bin) = (scratch.dir("empty"), scratch.dir("bin"));
        fs::write(bin.join(Feature::Tts.spec().daemon_binary()), "").expect("write daemon");

        // One daemon, so both features are installed with it.
        for feature in Feature::ALL {
            assert!(feature.is_installed_in([empty.clone(), bin.clone()]));
        }
    }

    #[test]
    fn a_feature_with_no_daemon_in_reach_is_not_installed() {
        let scratch = Scratch::new("missing");
        assert!(!Feature::Stt.is_installed_in([scratch.dir("a"), scratch.dir("b")]));
        assert!(!Feature::Stt.is_installed_in(Vec::new()));
    }

    /// A directory with the daemon's name is not the daemon.
    #[test]
    fn only_a_file_counts_as_the_daemon() {
        let scratch = Scratch::new("dir-named-daemon");
        let bin = scratch.dir("bin");
        fs::create_dir_all(bin.join(Feature::Stt.spec().daemon_binary())).expect("mkdir");

        assert!(!Feature::Stt.is_installed_in([bin]));
    }
}
