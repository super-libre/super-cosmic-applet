// SPDX-License-Identifier: GPL-3.0-only
mod clock;
mod init;
pub(crate) mod layout;
pub mod messages;
mod pages;
mod subscription;
#[cfg(test)]
pub(crate) mod testing;
mod update;
mod view;

use std::path::PathBuf;
use std::time::Duration;

use cosmic::iced::time::Instant;

use cosmic::{
    Element, app as cosmic_app,
    iced::{Subscription, window},
    widget::segmented_button::{Entity, SingleSelectModel},
};

pub use messages::*;

use crate::clock::Activity;
use crate::config::AppletConfig;
use crate::daemon::RetryStrategy;
use crate::features::Feature;
use crate::models::state::{DaemonConnectionState, Phase};
use crate::models::theme::{AppletMode, VisualizationSide};
use crate::models::transcript::Transcript;
use crate::ui::components::sound_visualization::VisualizationComponent;
use crate::ui::components::ticker::TickerComponent;
use crate::ui::components::working_animation_component::WorkingAnimationComponent;
use subscription::{EventsSubscriptionId, PING_INTERVAL_SECS, events_subscription, watch_settings};

/// How long the panel shows one product's visualization before the other's,
/// when both are active at once.
const ALTERNATE_SECS: u64 = 3;

/// How long every applet keeps showing its size after the last change to it.
const SIZE_PREVIEW_LINGER: Duration = Duration::from_millis(1200);

/// The panel showing the box a visualization fills while its size changes,
/// so the real size is there to see.
///
/// Each applet is its own process, so a change made from one popup reaches
/// the others only through the settings file. Every applet takes a change to
/// the size, its own or another's, as a reason to show it for
/// [`SIZE_PREVIEW_LINGER`]; the applet whose slider is held shows it until
/// it's let go too. So the Left and Right applets show their sizes together,
/// whichever popup the slider is in, and stop together.
#[derive(Debug, Default)]
struct SizePreview {
    /// This applet's size slider is held.
    dragging: bool,
    /// When the preview ends, unless the size changes again first.
    until: Option<Instant>,
}

impl SizePreview {
    /// The size changed, here or in another applet.
    fn changed(&mut self, now: Instant) {
        self.until = Some(now + SIZE_PREVIEW_LINGER);
    }

    /// This applet's slider moved the size.
    fn dragged(&mut self, now: Instant) {
        self.dragging = true;
        self.changed(now);
    }

    /// This applet's slider was let go. The preview lingers as the other
    /// applets' does, so they all end together.
    fn released(&mut self, now: Instant) {
        self.dragging = false;
        self.changed(now);
    }

    /// Time passed: past the linger, with no slider held, the preview ends.
    fn tick(&mut self, now: Instant) {
        if !self.dragging && self.until.is_some_and(|until| now >= until) {
            self.until = None;
        }
    }

    fn showing(&self) -> bool {
        self.dragging || self.until.is_some()
    }
}

/// The applet's link to one product's daemon.
pub struct ProductLink {
    pub product: Feature,
    /// Whether the product is installed. A product that isn't gets no
    /// subscription, no pings and no status line. Checked again on every
    /// ping, so a product installed later shows up without a restart.
    pub installed: bool,
    pub daemon_state: DaemonConnectionState,
    pub retry_strategy: RetryStrategy,
    /// Keys the product's `/events` subscription, so a forced re-auth
    /// (`DaemonMessage::RetryAuthorization`) tears down the old stream and
    /// starts a fresh one.
    pub restart_counter: u64,
    /// What the product is doing, and the clock behind its working animation.
    pub phase: Phase,
}

impl ProductLink {
    pub(crate) fn new(product: Feature, installed: bool) -> Self {
        Self {
            product,
            installed,
            daemon_state: DaemonConnectionState::Connecting,
            retry_strategy: RetryStrategy::for_initial_connection(),
            restart_counter: 0,
            phase: Self::idle(product),
        }
    }

    /// The phase of a product doing nothing.
    fn idle(product: Feature) -> Phase {
        match product {
            Feature::Stt => Phase::Recording(crate::models::state::RecordingPhase::default()),
            Feature::Tts => Phase::Speech(crate::models::state::SpeechPhase::default()),
        }
    }

    /// Forget what the product was doing: its `/events` stream dropped, and
    /// the events it missed may include the end of it. The daemon does not
    /// repeat a state on a new stream, so a phase kept across one can stay
    /// active for good.
    fn forget_activity(&mut self) {
        self.phase = Self::idle(self.product);
    }

    /// Active, as the panel counts it: connected, and recording, transcribing,
    /// synthesizing or speaking.
    fn is_active(&self) -> bool {
        self.installed
            && self.daemon_state == DaemonConnectionState::Connected
            && self.phase.is_active()
    }
}

/// The product the panel shows: the active one, or when both are, whichever
/// `alternate` points at.
fn pick_front(active: &[Feature], alternate: bool) -> Option<Feature> {
    match active {
        [] => None,
        [only] => Some(*only),
        [first, second, ..] => Some(if alternate { *second } else { *first }),
    }
}

pub struct SuperApplet {
    core: cosmic::app::Core,
    /// One link per product, in `Feature::ALL` order.
    links: [ProductLink; 2],
    popup: Option<window::Id>,
    audio_level: f32,
    is_speech_detected: bool,
    /// The popup's page, and the slide to it while that lasts.
    pages: pages::Pages,
    /// Which product the panel shows while both are active. Flipped every
    /// `ALTERNATE_SECS`.
    alternate: bool,
    /// The product the visualization was last fed, so switching products
    /// clears the other one's bars.
    shown: Option<Feature>,
    visualization: VisualizationComponent,
    working_animation: WorkingAnimationComponent,
    /// Which part of the visualization this applet draws: all of it in
    /// clock mode.
    side: VisualizationSide,
    /// The words of the dictation under way, while the live transcript is
    /// on and this applet draws it.
    transcript: Transcript,
    /// The live transcript, drawn.
    ticker: TickerComponent,
    config: AppletConfig,
    /// Whether the panel shows the visualization's box while nothing fills
    /// it, because its size is changing.
    size_preview: SizePreview,
    icon_alignment_model: SingleSelectModel,
    icon_alignment_start: Entity,
    icon_alignment_center: Entity,
    icon_alignment_end: Entity,
    /// Where the settings are saved, and watched for the other applets'
    /// changes.
    settings_dir: PathBuf,
    /// Whether a product is installed: [`Feature::is_installed`], but for a
    /// test.
    is_installed: fn(Feature) -> bool,
    /// The clock and calendar, in clock mode; `None` on a side.
    clock: Option<crate::clock::Clock>,
}

impl SuperApplet {
    fn link(&self, product: Feature) -> &ProductLink {
        &self.links[product as usize]
    }

    fn link_mut(&mut self, product: Feature) -> &mut ProductLink {
        &mut self.links[product as usize]
    }

    fn active_products(&self) -> Vec<Feature> {
        self.links
            .iter()
            .filter(|l| l.is_active())
            .map(|l| l.product)
            .collect()
    }

    /// How far the visualization runs along the panel, by `config`: clock
    /// mode's own length, or the one the sides share.
    fn visualization_length(&self, config: &AppletConfig) -> u32 {
        if self.clock.is_some() {
            config.ui.clock_width
        } else {
            config.ui.applet_width
        }
    }

    /// The product whose activity the panel shows, if any is active.
    fn front(&self) -> Option<Feature> {
        pick_front(&self.active_products(), self.alternate)
    }

    /// The scopes `product`'s token carries, by the settings: the same in
    /// every applet process, whatever it draws. See [`Feature::scopes`].
    fn scopes(&self, product: Feature) -> &'static [&'static str] {
        product.scopes(self.config.visualization.live_transcript)
    }

    /// Whether this applet would draw dictation's words: the Full applet
    /// and the clock, on a top or bottom panel. A half draws half the bars,
    /// and half a line of text says nothing; down a side panel, a line of
    /// text has no room.
    fn draws_transcripts(&self) -> bool {
        self.side == VisualizationSide::Full && self.core.applet.is_horizontal()
    }

    /// Whether this applet subscribes to dictation's words: it would draw
    /// them, and the user has the live transcript on. Only then does the
    /// daemon send it any.
    fn reads_transcripts(&self) -> bool {
        self.config.visualization.live_transcript && self.draws_transcripts()
    }

    /// The `/events` subscription for `link`'s product, keyed so that it
    /// restarts when what it asks for changes.
    fn events_subscription_id(&self, link: &ProductLink) -> EventsSubscriptionId {
        EventsSubscriptionId {
            product: link.product,
            restart_counter: link.restart_counter,
            scopes: self.scopes(link.product),
            topics: link.product.topics(self.reads_transcripts()),
        }
    }
}

impl cosmic::Application for SuperApplet {
    type Message = Message;
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = AppletMode;
    const APP_ID: &'static str = "ai.menjivar.super-cosmic-applet";

    fn init(core: cosmic::app::Core, mode: Self::Flags) -> (Self, cosmic_app::Task<Self::Message>) {
        Self::new(core, &mode)
    }

    fn core(&self) -> &cosmic::app::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::app::Core {
        &mut self.core
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs: Vec<Subscription<Message>> = self
            .links
            .iter()
            .filter(|l| l.installed)
            .map(|l| Subscription::run_with(self.events_subscription_id(l), events_subscription))
            .collect();
        subs.push(
            cosmic::iced::time::every(Duration::from_secs(PING_INTERVAL_SECS))
                .map(|_| Message::PingTimeout),
        );
        subs.push(Subscription::run_with(
            self.settings_dir.clone(),
            watch_settings,
        ));
        if self.active_products().len() > 1 {
            subs.push(
                cosmic::iced::time::every(Duration::from_secs(ALTERNATE_SECS))
                    .map(|_| Message::AlternateFront),
            );
        }
        if self.pages.turning() {
            // Every frame, for a smooth slide.
            subs.push(
                cosmic::iced::time::every(Duration::from_millis(16)).map(Message::PageTurnTick),
            );
        }
        if self.panel_activity() == Some(Activity::Transcript) {
            if self.ticker.moving() {
                // Every frame, while words fade in or the line moves over.
                subs.push(
                    cosmic::iced::time::every(Duration::from_millis(16)).map(Message::TickerTick),
                );
            } else if self.ticker.waiting() {
                // Now and then, for tentative words to settle after a pause.
                subs.push(
                    cosmic::iced::time::every(Duration::from_millis(250)).map(Message::TickerTick),
                );
            }
        }
        if self.size_preview.showing() {
            subs.push(
                cosmic::iced::time::every(Duration::from_millis(100)).map(Message::SizePreviewTick),
            );
        }
        if self
            .front()
            .is_some_and(|p| self.link(p).phase.is_working())
        {
            subs.push(
                cosmic::iced::time::every(Duration::from_millis(33))
                    .map(|_| Message::WorkingAnimationTick),
            );
        }
        subs.extend(self.clock_subscriptions());
        Subscription::batch(subs)
    }

    fn update(&mut self, message: Self::Message) -> cosmic_app::Task<Self::Message> {
        self.handle_message(message)
    }

    fn view(&self) -> Element<'_, Message> {
        self.view_applet()
    }

    fn view_window(&self, _id: window::Id) -> Element<'_, Message> {
        self.view_popup()
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::CloseRequested(id))
    }
}

#[cfg(test)]
mod tests {
    use super::pick_front;
    use crate::features::Feature::{Stt, Tts};

    #[test]
    fn a_test_applet_builds_and_draws_headless() {
        use super::testing::TestApplet;
        let applet = TestApplet::new(&[Stt, Tts]);
        let _ = applet.popup();
        let _ = applet.panel();
        assert!(applet.link(Stt).installed && applet.link(Tts).installed);
        assert_eq!(applet.saved(), None, "nothing changed, so nothing saved");
    }

    #[test]
    fn nothing_active_shows_the_icon() {
        assert_eq!(pick_front(&[], false), None);
        assert_eq!(pick_front(&[], true), None);
    }

    #[test]
    fn one_active_product_is_shown_whatever_the_alternation() {
        for alternate in [false, true] {
            assert_eq!(pick_front(&[Stt], alternate), Some(Stt));
            assert_eq!(pick_front(&[Tts], alternate), Some(Tts));
        }
    }

    #[test]
    fn two_active_products_take_turns() {
        assert_eq!(pick_front(&[Stt, Tts], false), Some(Stt));
        assert_eq!(pick_front(&[Stt, Tts], true), Some(Tts));
    }

    mod subscriptions {
        //! What the applet listens to in each state. iced runs one stream
        //! per recipe and restarts one whose identity changes.
        use std::hash::Hasher as _;

        use cosmic::iced::advanced::subscription::{Hasher, into_recipes};

        use crate::app::testing::TestApplet;
        use crate::app::{DaemonMessage, Message};
        use crate::features::Feature::{Stt, Tts};

        fn identities(applet: &TestApplet) -> Vec<u64> {
            into_recipes(cosmic::Application::subscription(&applet.applet))
                .iter()
                .map(|recipe| {
                    let mut hasher = Hasher::default();
                    recipe.hash(&mut hasher);
                    hasher.finish()
                })
                .collect()
        }

        fn count(applet: &TestApplet) -> usize {
            identities(applet).len()
        }

        #[test]
        fn each_installed_product_gets_its_events_beside_the_ping_and_the_settings_watch() {
            assert_eq!(count(&TestApplet::new(&[])), 2);
            assert_eq!(count(&TestApplet::new(&[Tts])), 3);
            assert_eq!(count(&TestApplet::new(&[Stt, Tts])), 4);
        }

        #[test]
        fn the_turns_timer_runs_only_while_both_are_active() {
            let mut applet = TestApplet::new(&[Stt, Tts]);
            applet
                .connect(Stt)
                .connect(Tts)
                .daemon(Stt, DaemonMessage::RecordingState(true));
            assert_eq!(count(&applet), 4);

            applet
                .daemon(Tts, DaemonMessage::SpeakingState(true))
                .daemon(Tts, DaemonMessage::SpeechProgress { spoken_ms: 40 });
            assert_eq!(count(&applet), 5);
        }

        #[test]
        fn the_animation_tick_runs_only_while_the_product_in_front_works() {
            let mut applet = TestApplet::new(&[Tts]);
            applet
                .connect(Tts)
                .daemon(Tts, DaemonMessage::SpeakingState(true));
            assert_eq!(count(&applet), 4, "synthesizing");

            applet.daemon(Tts, DaemonMessage::SpeechProgress { spoken_ms: 40 });
            assert_eq!(count(&applet), 3, "speaking");
        }

        /// Turning the live transcript on restarts the events with the words'
        /// topic and the wider scopes: the token from before can't read
        /// them, and a running stream keeps the topics it opened with.
        /// Turning it off restarts them without.
        #[test]
        fn turning_the_transcript_on_or_off_restarts_the_events() {
            let mut applet = TestApplet::new(&[Stt]);
            let off = identities(&applet);

            applet.send(Message::SetLiveTranscript(true));
            let on = identities(&applet);
            let restarted = off.iter().filter(|id| !on.contains(id)).count();
            assert_eq!(restarted, 1, "only the events restart");
            assert_eq!(
                applet
                    .applet
                    .events_subscription_id(applet.link(Stt))
                    .topics,
                Stt.topics(true)
            );
            assert_eq!(
                applet
                    .applet
                    .events_subscription_id(applet.link(Stt))
                    .scopes,
                Stt.scopes(true)
            );

            applet.send(Message::SetLiveTranscript(false));
            assert_eq!(identities(&applet), off);
        }

        /// Another applet's popup turning it on reaches this one through the
        /// settings file, and restarts its events the same.
        #[test]
        fn another_applets_toggle_restarts_the_events_too() {
            let mut applet = TestApplet::new(&[Stt]);
            let off = identities(&applet);
            let mut theirs = applet.config().clone();
            theirs.visualization.live_transcript = true;

            applet.send(Message::SettingsChanged(theirs));

            assert_ne!(identities(&applet), off);
            assert_eq!(
                applet
                    .applet
                    .events_subscription_id(applet.link(Stt))
                    .topics,
                Stt.topics(true)
            );
        }

        /// A half never draws the words, so it never subscribes to them; it
        /// asks for the same token as the others, though, so that whichever
        /// process asks first gets one that serves them all.
        #[test]
        fn a_half_asks_for_the_wider_token_but_not_for_the_words() {
            use crate::models::theme::VisualizationSide::{Left, Right};
            for side in [Left, Right] {
                let mut applet = TestApplet::with_side(&[Stt], side.clone());
                applet.send(Message::SetLiveTranscript(true));
                let id = applet.applet.events_subscription_id(applet.link(Stt));
                assert_eq!(id.topics, Stt.topics(false), "{side:?}");
                assert_eq!(id.scopes, Stt.scopes(true), "{side:?}");
            }
        }

        /// Down a side panel there is no room for a line of text.
        #[test]
        fn a_vertical_panel_does_not_subscribe_to_the_words() {
            let mut applet = TestApplet::new(&[Stt]);
            applet.applet.core.applet.anchor =
                cosmic::applet::cosmic_panel_config::PanelAnchor::Left;
            applet.send(Message::SetLiveTranscript(true));
            let id = applet.applet.events_subscription_id(applet.link(Stt));
            assert_eq!(id.topics, Stt.topics(false));
        }

        /// The ticker's frames run only while something changes on the
        /// panel's line: words fading in, the line moving over, or words
        /// still tentative, which settle in time.
        #[test]
        fn the_ticker_tick_runs_only_while_the_line_changes() {
            let mut applet = TestApplet::new(&[Stt]);
            applet
                .send(Message::SetLiveTranscript(true))
                .connect(Stt)
                .daemon(Stt, DaemonMessage::RecordingState(true));
            let recording = count(&applet);

            applet.daemon(
                Stt,
                DaemonMessage::PartialTranscript {
                    text: "hello there".into(),
                    source: crate::models::transcript::PreviewSource::Stream,
                },
            );
            assert_eq!(count(&applet), recording + 1);

            let start = cosmic::iced::time::Instant::now();
            let after = |ms| Message::TickerTick(start + std::time::Duration::from_millis(ms));
            // Faded in, still tentative: a slower tick, for them to settle.
            applet.send(after(500));
            assert_eq!(count(&applet), recording + 1);
            // Settled, and come up to full strength.
            applet.send(after(5000)).send(after(6000));
            assert_eq!(count(&applet), recording);
        }

        /// The Retry button's forced re-authorization bumps the product's
        /// counter, which has to restart its events, and only its events.
        #[test]
        fn a_restart_gives_only_that_products_events_a_new_identity() {
            let mut applet = TestApplet::new(&[Stt, Tts]);
            let before = identities(&applet);

            applet.applet.link_mut(Tts).restart_counter += 1;
            let after = identities(&applet);

            let changed = before.iter().filter(|id| !after.contains(id)).count();
            assert_eq!(changed, 1);
        }
    }
}
