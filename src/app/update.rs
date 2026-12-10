// SPDX-License-Identifier: GPL-3.0-only
use cosmic::{
    app as cosmic_app,
    iced::{time::Instant, window},
    surface::{action as surface_action, surface_task},
    widget::segmented_button::Entity,
};
use log::{debug, info, warn};

use super::SuperApplet;
use super::init::ping_or_retry;
use super::layout::AppletLayout;
use crate::app::{DaemonMessage, Message};
use crate::config::AppletConfig;
use crate::daemon::{RetryStrategy, ping_daemon};
use crate::features::Feature;
use crate::models::palette::{ColorPalette, ProductColors};
use crate::models::state::{CycleEvent, DaemonConnectionState, Phase, PhaseChange, SpeechEvent};
use crate::models::theme::{IconAlignment, VisualizationTheme, WorkingAnimationTheme};
use crate::models::transcript::Transcript;
use crate::ui::components::ticker::panel_text_size;

impl SuperApplet {
    /// Handle `message`. Then, in clock mode, start the panel sliding if the
    /// message started or ended a product's activity: many can, so it's
    /// checked after each rather than in each.
    pub(super) fn handle_message(&mut self, message: Message) -> cosmic_app::Task<Message> {
        let task = self.dispatch(message);
        self.sync_clock_slide(Instant::now());
        task
    }

    fn dispatch(&mut self, message: Message) -> cosmic_app::Task<Message> {
        match message {
            Message::TogglePopup => self.toggle_popup(),
            Message::CloseRequested(id) => self.close_popup(id),
            Message::Daemon(product, msg) => self.handle_daemon_message(product, msg),
            Message::PingTimeout => self.ping_timeout(),
            Message::AlternateFront => {
                self.alternate = !self.alternate;
                self.sync_shown();
                cosmic_app::Task::none()
            }
            Message::ShowPage(page) => {
                self.pages.open(page, Instant::now());
                cosmic_app::Task::none()
            }
            Message::PageTurnTick(now) => {
                self.pages.tick(now);
                cosmic_app::Task::none()
            }
            Message::Surface(action) => surface_task(action),
            Message::SetVisualizationTheme(theme) => self.set_visualization_theme(theme),
            Message::SetWorkingAnimation(theme) => self.set_working_animation(theme),
            Message::SetColorPalette(palette) => self.set_color_palette(palette),
            Message::OpenGitHub => Self::open_github(),
            Message::LaunchApp => Self::launch_app(),
            Message::SetAppletWidth(width) => self.set_applet_width(width),
            Message::SetClockWidth(width) => self.set_clock_width(width),
            Message::AppletWidthSet => {
                self.size_preview.released(Instant::now());
                cosmic_app::Task::none()
            }
            Message::SizePreviewTick(now) => {
                self.size_preview.tick(now);
                cosmic_app::Task::none()
            }
            Message::SetShowIcon(show_icon) => self.set_show_icon(show_icon),
            Message::SetIconAlignmentEntity(entity) => self.set_icon_alignment(entity),
            Message::SetShowVisualizations(show) => self.set_show_visualizations(show),
            Message::SetLiveTranscript(on) => self.set_live_transcript(on),
            Message::TickerTick(now) => {
                self.ticker.tick(now);
                cosmic_app::Task::none()
            }
            Message::SettingsChanged(config) => self.settings_changed(config),
            Message::WorkingAnimationTick => {
                if let Some(elapsed_ms) = self
                    .front()
                    .and_then(|p| self.link(p).phase.animation_elapsed_ms())
                {
                    self.working_animation.set_elapsed(elapsed_ms);
                }
                cosmic_app::Task::none()
            }
            Message::Clock(message) => self.clock_message(message),
        }
    }

    fn handle_daemon_message(
        &mut self,
        product: Feature,
        message: DaemonMessage,
    ) -> cosmic_app::Task<Message> {
        match message {
            DaemonMessage::Connected => self.daemon_connected(product),
            DaemonMessage::PingResponse => self.ping_response(product),
            DaemonMessage::Error(err) => self.daemon_error(product, &err),
            DaemonMessage::ScheduleRetry => self.schedule_retry(product),
            DaemonMessage::RetryConnection => self.retry_connection(product),
            DaemonMessage::RetryAuthorization => self.retry_authorization(product),
            DaemonMessage::RecordingState(is_recording) => {
                self.apply_cycle_event(product, CycleEvent::RecordingFlag(is_recording))
            }
            DaemonMessage::TranscribingStarted => {
                self.apply_cycle_event(product, CycleEvent::TranscribingStarted)
            }
            DaemonMessage::TranscribingStopped => {
                self.apply_cycle_event(product, CycleEvent::TranscribingStopped)
            }
            DaemonMessage::PartialTranscript { text, source } => {
                self.update_transcript(product, false, |t| t.partial(&text, source))
            }
            DaemonMessage::FinalTranscript(text) => {
                self.update_transcript(product, true, |t| t.finish(&text))
            }
            DaemonMessage::SpeakingState(is_speaking) => {
                self.apply_speech_event(product, SpeechEvent::SpeakingFlag(is_speaking))
            }
            DaemonMessage::SpeechProgress { spoken_ms } => {
                self.apply_speech_event(product, SpeechEvent::Progress { spoken_ms })
            }
            DaemonMessage::FrequencyBands {
                bands,
                total_energy,
            } => self.frequency_bands(product, &bands, total_energy),
            DaemonMessage::Revoked(reason) => self.revoked(product, &reason),
            DaemonMessage::Blocked(reason) => self.blocked(product, reason),
            DaemonMessage::SubscriptionError(_) => self.stream_dropped(product),
            DaemonMessage::OtherEvent(_) => {
                // Informational only.
                cosmic_app::Task::none()
            }
        }
    }

    /// Open or close the panel popup.
    ///
    /// Routed through `cosmic::surface` rather than the raw `get_popup` /
    /// `destroy_popup` wayland commands so libcosmic tracks the surface: it
    /// owns the popup's corner radii and its frosted-glass blur, and re-applies
    /// both when the theme changes. A popup spawned directly is invisible to
    /// that bookkeeping, which leaves it translucent with nothing blurred
    /// behind it whenever the theme has frosted applets on.
    fn toggle_popup(&mut self) -> cosmic_app::Task<Message> {
        if let Some(p) = self.popup.take() {
            self.size_preview.dragging = false;
            // The next popup opens on the main page.
            self.pages = super::pages::Pages::default();
            return surface_task(surface_action::destroy_popup(p));
        }
        let Some(main_window_id) = self.core.main_window_id() else {
            warn!("Cannot toggle popup: main window ID not available");
            return cosmic_app::Task::none();
        };
        if let Some(clock) = &mut self.clock {
            clock.popup_opened();
        }
        surface_task(surface_action::app_popup::<Self>(
            // Defaults: inherit the blur and corner radii libcosmic derives
            // from the theme for an applet popup.
            |_| surface_action::LiveSettings::default(),
            move |app: &mut Self| {
                let new_id = window::Id::unique();
                app.popup.replace(new_id);
                let mut settings =
                    app.core
                        .applet
                        .get_popup_settings(main_window_id, new_id, None, None, None);
                // The clock is as wide as its text: the popup hangs from the
                // whole of it, as COSMIC's clock's does.
                if let Some(anchor) = app.clock_anchor() {
                    settings.positioner.anchor_rect = anchor;
                }
                settings
            },
            // No dedicated view: libcosmic falls back to `view_window`.
            None,
        ))
    }

    fn close_popup(&mut self, id: window::Id) -> cosmic_app::Task<Message> {
        if Some(id) == self.popup {
            self.popup = None;
            self.size_preview.dragging = false;
            self.pages = super::pages::Pages::default();
        }
        cosmic_app::Task::none()
    }

    fn daemon_connected(&mut self, product: Feature) -> cosmic_app::Task<Message> {
        let link = self.link_mut(product);
        // Log only the transition: this fires from both a successful
        // (re)connect ping and the subscription's `Connected` update, which
        // would otherwise log twice at startup.
        if link.daemon_state != DaemonConnectionState::Connected {
            info!("Connected to {}", product.display_name());
        }
        link.daemon_state = DaemonConnectionState::Connected;
        link.retry_strategy.reset();
        // The /events subscription reconnects by itself, so this deliberately
        // does NOT bump `restart_counter`. Restarting it on every successful
        // ping would cancel the subscription's task mid-flight and send every
        // ping cycle back for a token.
        cosmic_app::Task::none()
    }

    fn ping_response(&mut self, product: Feature) -> cosmic_app::Task<Message> {
        // Fires on every liveness ping (~5 s) while connected: steady state,
        // so log at debug.
        debug!("{} ping OK", product.display_name());
        let link = self.link_mut(product);
        link.daemon_state = DaemonConnectionState::Connected;
        link.retry_strategy.reset();
        cosmic_app::Task::none()
    }

    fn daemon_error(&mut self, product: Feature, err: &str) -> cosmic_app::Task<Message> {
        warn!("{} error: {err}", product.display_name());
        let link = self.link_mut(product);
        // Reset backoff when an established connection drops, so reconnecting
        // starts from the initial-connection strategy.
        if matches!(link.daemon_state, DaemonConnectionState::Connected) {
            link.retry_strategy = RetryStrategy::for_initial_connection();
            info!(
                "Lost the connection to {}, reconnecting",
                product.display_name()
            );
        }
        // Retry forever: schedule the next attempt.
        cosmic_app::Task::perform(async {}, move |()| {
            cosmic::Action::App(Message::Daemon(product, DaemonMessage::ScheduleRetry))
        })
    }

    fn schedule_retry(&mut self, product: Feature) -> cosmic_app::Task<Message> {
        let link = self.link_mut(product);
        link.retry_strategy.should_retry(); // Always true; increments the attempt counter.
        let delay = link.retry_strategy.next_delay();
        debug!(
            "Retrying {} in {delay:?} (attempt {})",
            product.display_name(),
            link.retry_strategy.attempt
        );
        link.daemon_state = DaemonConnectionState::Connecting;
        cosmic_app::Task::perform(
            async move {
                tokio::time::sleep(delay).await;
            },
            move |()| cosmic::Action::App(Message::Daemon(product, DaemonMessage::RetryConnection)),
        )
    }

    fn retry_connection(&mut self, product: Feature) -> cosmic_app::Task<Message> {
        let link = self.link_mut(product);
        if !link.installed {
            // Uninstalled since the retry was scheduled: stop retrying.
            return cosmic_app::Task::none();
        }
        if matches!(link.daemon_state, DaemonConnectionState::Error(_)) {
            // Manual retry from the error state: reset backoff.
            link.retry_strategy = RetryStrategy::for_initial_connection();
            link.daemon_state = DaemonConnectionState::Connecting;
        }
        ping_or_retry(product, self.scopes(product))
    }

    fn retry_authorization(&mut self, product: Feature) -> cosmic_app::Task<Message> {
        info!(
            "Asking {} for authorization again after a denial",
            product.display_name()
        );
        // No token to drop: a denial leaves this process without one. The
        // restarted subscription takes a token another applet process got
        // meanwhile, or asks the daemon, which shows a fresh consent dialog.
        let link = self.link_mut(product);
        // Restart the subscription so the ended task starts afresh.
        link.restart_counter = link.restart_counter.wrapping_add(1);
        link.daemon_state = DaemonConnectionState::Connecting;
        link.retry_strategy = RetryStrategy::for_initial_connection();
        cosmic_app::Task::none()
    }

    /// Ping every installed product's daemon, and notice a product installed
    /// or removed since the last ping.
    fn ping_timeout(&mut self) -> cosmic_app::Task<Message> {
        let mut tasks = Vec::new();
        let is_installed = self.is_installed;
        let scopes = Feature::ALL.map(|p| self.scopes(p));
        for link in &mut self.links {
            let product = link.product;
            let installed = is_installed(product);
            if installed != link.installed {
                info!(
                    "{} was {}",
                    product.display_name(),
                    if installed { "installed" } else { "removed" }
                );
                link.installed = installed;
                link.daemon_state = DaemonConnectionState::Connecting;
                link.retry_strategy = RetryStrategy::for_initial_connection();
                if installed {
                    tasks.push(ping_or_retry(product, scopes[product as usize]));
                }
                continue;
            }
            if link.installed && link.daemon_state == DaemonConnectionState::Connected {
                tasks.push(cosmic_app::Task::perform(
                    ping_daemon(product, scopes[product as usize]),
                    move |result| {
                        cosmic::Action::App(Message::Daemon(
                            product,
                            match result {
                                Ok(_) => DaemonMessage::PingResponse,
                                Err(e) => DaemonMessage::Error(format!("Connection lost: {e}")),
                            },
                        ))
                    },
                ));
            }
        }
        self.sync_shown();
        cosmic_app::Task::batch(tasks)
    }

    /// Fold one of speech to text's recording-cycle events into its phase.
    /// A new take starts the transcript afresh, and the end of one clears
    /// it.
    fn apply_cycle_event(
        &mut self,
        product: Feature,
        event: CycleEvent,
    ) -> cosmic_app::Task<Message> {
        let new_take =
            event == CycleEvent::RecordingFlag(true) && !self.link(product).phase.has_live_audio();
        if new_take || event == CycleEvent::TranscribingStopped {
            self.clear_transcript();
        }
        let change = match &mut self.link_mut(product).phase {
            Phase::Recording(phase) => phase.apply(event),
            Phase::Speech(_) => {
                warn!("{} sent a recording event", product.display_name());
                PhaseChange::default()
            }
        };
        self.after_phase_change(product, change)
    }

    /// Fold one of text to speech's utterance events into its phase.
    fn apply_speech_event(
        &mut self,
        product: Feature,
        event: SpeechEvent,
    ) -> cosmic_app::Task<Message> {
        let change = match &mut self.link_mut(product).phase {
            Phase::Speech(phase) => phase.apply(event),
            Phase::Recording(_) => {
                warn!("{} sent a speech event", product.display_name());
                PhaseChange::default()
            }
        };
        self.after_phase_change(product, change)
    }

    /// Fold one of the daemon's transcripts into the take's, with `fold`,
    /// and show the result, every word of it settled when it's the `last`.
    /// Only dictation has words, and only during a take: one that arrives
    /// after it ended, as one on its own task can, would otherwise show in
    /// the next.
    fn update_transcript(
        &mut self,
        product: Feature,
        last: bool,
        fold: impl FnOnce(&mut Transcript),
    ) -> cosmic_app::Task<Message> {
        if product == Feature::Stt && self.link(product).phase.is_active() {
            fold(&mut self.transcript);
            // The box the words are drawn in, as the panel lays it out: the
            // ticker lays the line out to fit it.
            let room = AppletLayout::compute(
                &self.core.applet,
                self.config.ui.show_visualization,
                self.visualization_length(&self.config),
            )
            .content;
            // At the clock's size, as the panel has it now.
            self.ticker
                .set_text_size(panel_text_size(&self.core.applet));
            let text = self.transcript.text();
            if last {
                self.ticker.finish(text, room, Instant::now());
            } else {
                self.ticker.show(text, room, Instant::now());
            }
        }
        cosmic_app::Task::none()
    }

    fn clear_transcript(&mut self) {
        self.transcript.clear();
        self.ticker.clear();
    }

    /// Carry out what a phase change leaves for the drawing components, which
    /// only ever draw the product in front.
    fn after_phase_change(
        &mut self,
        product: Feature,
        change: PhaseChange,
    ) -> cosmic_app::Task<Message> {
        let in_front = self.front() == Some(product);
        if change.animation_restarted && in_front {
            self.working_animation.reset();
        }
        if change.visualization_stale && self.shown == Some(product) {
            self.visualization.clear();
        }
        self.sync_shown();
        cosmic_app::Task::none()
    }

    /// Keep `shown` on the product in front, clearing the bars and restarting
    /// the animation when that changes, so the panel never draws one
    /// product's audio as the other's, nor in the other's look.
    fn sync_shown(&mut self) {
        let front = self.front();
        if front != self.shown {
            self.visualization.clear();
            self.working_animation.reset();
            self.audio_level = 0.0;
            self.is_speech_detected = false;
            self.shown = front;
            self.apply_look();
        }
    }

    /// Give the drawing components the look of the product they draw: the
    /// shared style and animation, in that product's color.
    fn apply_look(&mut self) {
        let look = &self.config.visualization;
        let Some(product) = self.shown else {
            return;
        };
        let colors = ProductColors::Palette(look.palette, product);
        self.visualization.update_theme(look.theme.clone());
        self.visualization.update_colors(colors);
        self.working_animation.update_theme(look.working_animation);
        self.working_animation.update_colors(colors);
    }

    fn frequency_bands(
        &mut self,
        product: Feature,
        bands: &[f32],
        total_energy: f32,
    ) -> cosmic_app::Task<Message> {
        // Only the product in front draws. The other's bands are dropped
        // rather than mixed into the same bars.
        if self.front() == Some(product) {
            self.visualization
                .update_frequency_bands(bands, total_energy);
            self.audio_level = total_energy;
            self.is_speech_detected = total_energy > 0.02;
        }
        cosmic_app::Task::none()
    }

    /// The product's `/events` stream dropped. It reconnects by itself (the
    /// subscription task logs why), but what it missed meanwhile is lost.
    fn stream_dropped(&mut self, product: Feature) -> cosmic_app::Task<Message> {
        self.link_mut(product).forget_activity();
        self.sync_shown();
        cosmic_app::Task::none()
    }

    fn revoked(&mut self, product: Feature, reason: &str) -> cosmic_app::Task<Message> {
        warn!(
            "{} revoked the session (reason={reason}); getting a new token",
            product.display_name()
        );
        // Treat like a dropped connection, so the reconnect path gets a new
        // token (another applet process's, or from a fresh /auth/request) and
        // subscribes again.
        let link = self.link_mut(product);
        link.daemon_state = DaemonConnectionState::Error(format!("revoked: {reason}"));
        link.forget_activity();
        self.sync_shown();
        cosmic_app::Task::none()
    }

    fn blocked(&mut self, product: Feature, reason: String) -> cosmic_app::Task<Message> {
        warn!(
            "{} denied the subscription ({reason}); waiting for an explicit retry",
            product.display_name()
        );
        let link = self.link_mut(product);
        link.daemon_state = DaemonConnectionState::Blocked(reason);
        link.forget_activity();
        self.sync_shown();
        cosmic_app::Task::none()
    }

    fn set_visualization_theme(&mut self, theme: VisualizationTheme) -> cosmic_app::Task<Message> {
        self.config
            .update_in(&self.settings_dir, |c| c.visualization.theme = theme);
        if self.shown.is_some() {
            self.apply_look();
            self.visualization
                .update_audio_level(self.audio_level, self.is_speech_detected);
        }
        cosmic_app::Task::none()
    }

    fn set_working_animation(&mut self, theme: WorkingAnimationTheme) -> cosmic_app::Task<Message> {
        self.config.update_in(&self.settings_dir, |c| {
            c.visualization.working_animation = theme;
        });
        self.apply_look();
        cosmic_app::Task::none()
    }

    fn set_color_palette(&mut self, palette: ColorPalette) -> cosmic_app::Task<Message> {
        self.config
            .update_in(&self.settings_dir, |c| c.visualization.palette = palette);
        self.apply_look();
        cosmic_app::Task::none()
    }

    /// Spawn a fire-and-forget child and reap it in a detached thread, so a
    /// launched helper never lingers as a zombie in the session-long applet.
    /// The exit status doesn't matter; the `wait` only prevents the zombie.
    pub(super) fn spawn_detached(cmd: &mut std::process::Command) -> std::io::Result<()> {
        let mut child = cmd.spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn open_github() -> cosmic_app::Task<Message> {
        if let Err(e) =
            Self::spawn_detached(std::process::Command::new("xdg-open").arg(crate::REPOSITORY))
        {
            warn!("Failed to open GitHub URL: {e}");
        }
        cosmic_app::Task::none()
    }

    fn launch_app() -> cosmic_app::Task<Message> {
        // `Command::new` already searches `PATH`; then the standard install
        // prefixes.
        let app = crate::features::SETTINGS_APP;
        let launch_attempts = [
            app.binary.to_string(),
            format!("/usr/local/bin/{}", app.binary),
            format!("/usr/bin/{}", app.binary),
        ];
        for command in &launch_attempts {
            if Self::spawn_detached(&mut std::process::Command::new(command)).is_ok() {
                info!("Launched {} with {command}", app.name);
                return cosmic_app::Task::none();
            }
        }
        warn!("Failed to launch {}: tried {launch_attempts:?}", app.name);
        cosmic_app::Task::none()
    }

    fn set_applet_width(&mut self, width: u32) -> cosmic_app::Task<Message> {
        self.config
            .update_in(&self.settings_dir, |c| c.ui.applet_width = width);
        self.size_preview.dragged(Instant::now());
        self.resize_visualization();
        cosmic_app::Task::none()
    }

    fn set_clock_width(&mut self, width: u32) -> cosmic_app::Task<Message> {
        self.config
            .update_in(&self.settings_dir, |c| c.ui.clock_width = width);
        self.size_preview.dragged(Instant::now());
        self.resize_visualization();
        cosmic_app::Task::none()
    }

    /// Refresh the visualization so it adapts to a new size.
    fn resize_visualization(&mut self) {
        self.visualization.clear();
        self.visualization
            .update_audio_level(self.audio_level, self.is_speech_detected);
    }

    fn set_show_icon(&mut self, show_icon: bool) -> cosmic_app::Task<Message> {
        self.config
            .update_in(&self.settings_dir, |c| c.ui.show_icon = show_icon);
        cosmic_app::Task::none()
    }

    /// The icon-alignment selector's entry for `alignment`.
    fn icon_alignment_entity(&self, alignment: IconAlignment) -> Entity {
        match alignment {
            IconAlignment::Start => self.icon_alignment_start,
            IconAlignment::Center => self.icon_alignment_center,
            IconAlignment::End => self.icon_alignment_end,
        }
    }

    fn set_icon_alignment(&mut self, entity: Entity) -> cosmic_app::Task<Message> {
        self.icon_alignment_model.activate(entity);
        let alignment = if entity == self.icon_alignment_start {
            IconAlignment::Start
        } else if entity == self.icon_alignment_center {
            IconAlignment::Center
        } else if entity == self.icon_alignment_end {
            IconAlignment::End
        } else {
            IconAlignment::Start
        };
        self.config
            .update_in(&self.settings_dir, |c| c.ui.icon_alignment = alignment);
        cosmic_app::Task::none()
    }

    fn set_show_visualizations(&mut self, show: bool) -> cosmic_app::Task<Message> {
        self.config
            .update_in(&self.settings_dir, |c| c.ui.show_visualization = show);
        cosmic_app::Task::none()
    }

    /// Turn the live transcript on or off. The subscriptions follow the
    /// settings (see `SuperApplet::events_subscription_id`): on, they ask
    /// for a token that can read the words, which the daemon asks the user
    /// to allow.
    fn set_live_transcript(&mut self, on: bool) -> cosmic_app::Task<Message> {
        self.config
            .update_in(&self.settings_dir, |c| c.visualization.live_transcript = on);
        self.forget_words_unless_on();
        cosmic_app::Task::none()
    }

    /// With the live transcript off, the applet holds no words.
    fn forget_words_unless_on(&mut self) {
        if !self.config.visualization.live_transcript {
            self.clear_transcript();
        }
    }

    /// Take the settings another applet saved, as this one takes its own
    /// changes, without saving them back.
    fn settings_changed(&mut self, config: AppletConfig) -> cosmic_app::Task<Message> {
        if config == self.config {
            return cosmic_app::Task::none();
        }
        // Only a change to the length this applet draws at: the sides
        // preview theirs together, and the clock its own.
        let resized = self.visualization_length(&config) != self.visualization_length(&self.config);
        self.config = config;
        self.forget_words_unless_on();
        let entity = self.icon_alignment_entity(self.config.ui.icon_alignment);
        self.icon_alignment_model.activate(entity);
        self.apply_look();
        if resized {
            // Another applet's slider is moving: show the size here too.
            self.size_preview.changed(Instant::now());
            self.resize_visualization();
        }
        cosmic_app::Task::none()
    }
}

#[cfg(test)]
mod tests {
    //! The applet's message handling, driven the way iced drives it, with
    //! the tests playing both daemons. What a handler leaves for iced to run,
    //! a ping or a popup surface, isn't run.
    use std::time::Duration;

    use cosmic::iced::window;

    use crate::app::testing::TestApplet;
    use crate::app::{DaemonMessage, Message};
    use crate::config::AppletConfig;
    use crate::features::Feature::{self, Stt, Tts};
    use crate::models::palette::{ColorPalette, ProductColors};
    use crate::models::state::{DaemonConnectionState, Page};
    use crate::models::theme::{IconAlignment, VisualizationTheme, WorkingAnimationTheme};

    fn connected(products: &[Feature]) -> TestApplet {
        let mut applet = TestApplet::new(products);
        for &product in products {
            applet.connect(product);
        }
        applet
    }

    /// Speech to text starts recording, or text to speech starts playing
    /// audio: the live phase each draws as the visualization.
    fn make_live(applet: &mut TestApplet, product: Feature) {
        match product {
            Stt => applet.daemon(Stt, DaemonMessage::RecordingState(true)),
            Tts => applet
                .daemon(Tts, DaemonMessage::SpeakingState(true))
                .daemon(Tts, DaemonMessage::SpeechProgress { spoken_ms: 40 }),
        };
    }

    fn bands(product: Feature, energy: f32) -> Message {
        Message::Daemon(
            product,
            DaemonMessage::FrequencyBands {
                bands: vec![energy; 32],
                total_energy: energy,
            },
        )
    }

    mod connection {
        use super::*;

        #[test]
        fn a_connected_daemon_starts_its_retries_over() {
            let mut applet = TestApplet::new(&[Stt]);
            applet.daemon(Stt, DaemonMessage::ScheduleRetry);
            assert_eq!(applet.link(Stt).retry_strategy.attempt, 1);

            applet.connect(Stt);

            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connected
            );
            assert_eq!(applet.link(Stt).retry_strategy.attempt, 0);
        }

        #[test]
        fn each_scheduled_retry_backs_off_further_and_shows_connecting() {
            let mut applet = connected(&[Stt]);
            for attempt in 1..=3 {
                applet.daemon(Stt, DaemonMessage::ScheduleRetry);
                assert_eq!(applet.link(Stt).retry_strategy.attempt, attempt);
            }
            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connecting
            );
        }

        #[test]
        fn losing_a_live_connection_backs_off_from_the_start() {
            let mut applet = connected(&[Stt]);
            applet.applet.link_mut(Stt).retry_strategy.attempt = 3;

            applet.daemon(Stt, DaemonMessage::Error("Connection lost".into()));
            applet.daemon(Stt, DaemonMessage::ScheduleRetry);

            assert_eq!(applet.link(Stt).retry_strategy.attempt, 1);
            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connecting
            );
        }

        #[test]
        fn a_ping_answered_while_connected_keeps_it_connected() {
            let mut applet = connected(&[Tts]);
            applet.daemon(Tts, DaemonMessage::ScheduleRetry);

            applet.daemon(Tts, DaemonMessage::PingResponse);

            assert_eq!(
                applet.link(Tts).daemon_state,
                DaemonConnectionState::Connected
            );
            assert_eq!(applet.link(Tts).retry_strategy.attempt, 0);
        }

        #[test]
        fn a_manual_retry_from_an_error_starts_over() {
            let mut applet = connected(&[Stt]);
            applet.daemon(Stt, DaemonMessage::Revoked("expired".into()));
            applet.applet.link_mut(Stt).retry_strategy.attempt = 5;

            applet.daemon(Stt, DaemonMessage::RetryConnection);

            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connecting
            );
            assert_eq!(applet.link(Stt).retry_strategy.attempt, 0);
        }

        #[test]
        fn a_retry_for_a_product_removed_meanwhile_is_dropped() {
            let mut applet = connected(&[Stt, Tts]);
            applet.daemon(Tts, DaemonMessage::Revoked("expired".into()));
            applet.applet.link_mut(Tts).installed = false;

            applet.daemon(Tts, DaemonMessage::RetryConnection);

            assert!(matches!(
                applet.link(Tts).daemon_state,
                DaemonConnectionState::Error(_)
            ));
        }

        #[test]
        fn a_revoked_session_is_an_error_until_the_daemon_takes_it_back() {
            let mut applet = connected(&[Stt]);

            applet.daemon(Stt, DaemonMessage::Revoked("exe_changed".into()));
            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Error("revoked: exe_changed".into())
            );

            applet.connect(Stt);
            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connected
            );
        }

        #[test]
        fn a_denied_subscription_is_blocked_with_its_reason() {
            let mut applet = connected(&[Tts]);

            applet.daemon(Tts, DaemonMessage::Blocked("user_denied".into()));

            assert_eq!(
                applet.link(Tts).daemon_state,
                DaemonConnectionState::Blocked("user_denied".into())
            );
        }

        #[test]
        fn what_is_only_for_the_log_changes_nothing() {
            let mut applet = connected(&[Stt]);
            applet.daemon(Stt, DaemonMessage::OtherEvent("subscribed".into()));
            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connected
            );
        }

        #[test]
        fn a_dropped_stream_leaves_the_connection_to_the_ping() {
            let mut applet = connected(&[Stt]);
            applet.daemon(Stt, DaemonMessage::SubscriptionError("stream ended".into()));
            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connected
            );
        }

        /// The events missed while the stream was down include the end of
        /// whatever was going on, so the phase is not carried over: kept, a
        /// speech that ended meanwhile stays "speaking" for good, and the
        /// panel alternates it with every recording after.
        #[test]
        fn a_dropped_stream_forgets_what_the_product_was_doing() {
            for product in [Stt, Tts] {
                let mut applet = connected(&[Stt, Tts]);
                make_live(&mut applet, product);
                assert_eq!(applet.applet.front(), Some(product));

                applet
                    .daemon(
                        product,
                        DaemonMessage::SubscriptionError("stream ended".into()),
                    )
                    .connect(product);

                assert!(
                    !applet.link(product).phase.is_active(),
                    "{product:?} still active after its stream dropped"
                );
                assert_eq!(applet.applet.front(), None);
            }
        }

        #[test]
        fn a_recording_after_a_dropped_speech_stream_is_all_the_panel_shows() {
            let mut applet = connected(&[Stt, Tts]);
            make_live(&mut applet, Tts);

            applet
                .daemon(Tts, DaemonMessage::SubscriptionError("stream ended".into()))
                .connect(Tts);
            make_live(&mut applet, Stt);

            assert_eq!(applet.applet.active_products(), vec![Stt]);
        }

        #[test]
        fn the_ping_notices_a_product_installed_since() {
            let mut applet = connected(&[Stt]);
            assert!(!applet.link(Tts).installed);

            applet.applet.is_installed = |_| true;
            applet.send(Message::PingTimeout);

            assert!(applet.link(Tts).installed);
            assert_eq!(
                applet.link(Tts).daemon_state,
                DaemonConnectionState::Connecting
            );
            assert_eq!(
                applet.link(Stt).daemon_state,
                DaemonConnectionState::Connected
            );
        }

        #[test]
        fn the_ping_notices_a_product_removed_since_and_stops_showing_it() {
            let mut applet = connected(&[Stt, Tts]);
            make_live(&mut applet, Tts);
            assert_eq!(applet.applet.front(), Some(Tts));

            applet.applet.is_installed = |p| p == Stt;
            applet.send(Message::PingTimeout);

            assert!(!applet.link(Tts).installed);
            assert_eq!(
                applet.applet.front(),
                None,
                "a removed product stays in front"
            );
        }
    }

    mod activity {
        use super::*;

        #[test]
        fn a_product_shows_only_once_connected() {
            let mut applet = TestApplet::new(&[Stt]);
            make_live(&mut applet, Stt);
            assert_eq!(applet.applet.front(), None);

            applet.connect(Stt);
            assert_eq!(applet.applet.front(), Some(Stt));
        }

        #[test]
        fn both_active_take_turns_in_front() {
            let mut applet = connected(&[Stt, Tts]);
            make_live(&mut applet, Stt);
            make_live(&mut applet, Tts);
            assert_eq!(applet.applet.front(), Some(Stt));

            applet.send(Message::AlternateFront);
            assert_eq!(applet.applet.front(), Some(Tts));
            assert_eq!(applet.applet.shown, Some(Tts));

            applet.send(Message::AlternateFront);
            assert_eq!(applet.applet.front(), Some(Stt));
        }

        #[test]
        fn only_the_product_in_front_draws_its_audio() {
            let mut applet = connected(&[Stt, Tts]);
            make_live(&mut applet, Stt);
            make_live(&mut applet, Tts);

            applet.send(bands(Tts, 0.9));
            assert_eq!(applet.applet.audio_level, 0.0);
            assert!(
                applet
                    .applet
                    .visualization
                    .bands()
                    .iter()
                    .all(|b| *b == 0.0)
            );

            applet.send(bands(Stt, 0.5));
            assert_eq!(applet.applet.audio_level, 0.5);
            assert!(applet.applet.is_speech_detected);
            assert_eq!(applet.applet.visualization.bands(), &[0.5; 32]);
        }

        #[test]
        fn switching_products_clears_the_other_ones_bars() {
            let mut applet = connected(&[Stt, Tts]);
            make_live(&mut applet, Stt);
            make_live(&mut applet, Tts);
            applet.send(bands(Stt, 0.5));

            applet.send(Message::AlternateFront);

            assert_eq!(applet.applet.audio_level, 0.0);
            assert!(!applet.applet.is_speech_detected);
            assert!(
                applet
                    .applet
                    .visualization
                    .bands()
                    .iter()
                    .all(|b| *b == 0.0)
            );
        }

        #[test]
        fn a_finished_recording_retires_its_bars() {
            let mut applet = connected(&[Stt]);
            make_live(&mut applet, Stt);
            applet.send(bands(Stt, 0.5));

            applet
                .daemon(Stt, DaemonMessage::RecordingState(false))
                .daemon(Stt, DaemonMessage::TranscribingStarted);

            assert!(
                applet
                    .applet
                    .visualization
                    .bands()
                    .iter()
                    .all(|b| *b == 0.0)
            );
            assert!(applet.link(Stt).phase.is_working());

            applet.daemon(Stt, DaemonMessage::TranscribingStopped);
            assert_eq!(applet.applet.front(), None);
        }

        #[test]
        fn an_event_for_the_other_products_activity_is_ignored() {
            let mut applet = connected(&[Stt, Tts]);

            applet
                .daemon(Tts, DaemonMessage::RecordingState(true))
                .daemon(Tts, DaemonMessage::TranscribingStarted)
                .daemon(Stt, DaemonMessage::SpeakingState(true));

            assert!(!applet.link(Tts).phase.is_active());
            assert!(!applet.link(Stt).phase.is_active());
        }

        #[test]
        fn the_working_animation_runs_on_the_clock_of_the_product_in_front() {
            let mut applet = connected(&[Tts]);
            applet.send(Message::WorkingAnimationTick);
            assert_eq!(applet.applet.working_animation.elapsed_ms(), 0.0);

            applet.daemon(Tts, DaemonMessage::SpeakingState(true));
            assert!(applet.link(Tts).phase.is_working(), "synthesizing");
            std::thread::sleep(Duration::from_millis(5));
            applet.send(Message::WorkingAnimationTick);

            assert!(applet.applet.working_animation.elapsed_ms() >= 5.0);
        }
    }

    mod look {
        //! Both products draw in one style and one animation, each in its own
        //! color of the palette, which the components take on whenever that
        //! product comes to the front.
        use super::*;

        #[test]
        fn each_product_draws_the_shared_style_in_its_own_color() {
            let mut applet = connected(&[Stt, Tts]);
            applet
                .send(Message::SetVisualizationTheme(VisualizationTheme::Waveform))
                .send(Message::SetWorkingAnimation(WorkingAnimationTheme::Dots))
                .send(Message::SetColorPalette(ColorPalette::Sunset));

            make_live(&mut applet, Stt);
            assert_eq!(applet.applet.shown, Some(Stt));
            assert_eq!(
                applet.applet.visualization.theme(),
                &VisualizationTheme::Waveform
            );
            assert_eq!(
                applet.applet.visualization.colors(),
                &ProductColors::Palette(ColorPalette::Sunset, Stt)
            );

            make_live(&mut applet, Tts);
            applet.send(Message::AlternateFront);

            assert_eq!(applet.applet.shown, Some(Tts));
            assert_eq!(
                applet.applet.visualization.theme(),
                &VisualizationTheme::Waveform
            );
            assert_eq!(
                applet.applet.working_animation.theme(),
                WorkingAnimationTheme::Dots
            );
            assert_eq!(
                applet.applet.visualization.colors(),
                &ProductColors::Palette(ColorPalette::Sunset, Tts)
            );
            assert_eq!(
                applet.applet.working_animation.colors(),
                &ProductColors::Palette(ColorPalette::Sunset, Tts)
            );
        }

        #[test]
        fn restyling_redraws_the_product_in_front_at_once() {
            let mut applet = connected(&[Tts]);
            make_live(&mut applet, Tts);

            applet
                .send(Message::SetVisualizationTheme(VisualizationTheme::Pulse))
                .send(Message::SetWorkingAnimation(WorkingAnimationTheme::Comet))
                .send(Message::SetColorPalette(ColorPalette::CitrusAndSea));

            assert_eq!(
                applet.applet.visualization.theme(),
                &VisualizationTheme::Pulse
            );
            assert_eq!(
                applet.applet.working_animation.theme(),
                WorkingAnimationTheme::Comet
            );
            assert_eq!(
                applet.applet.visualization.colors(),
                &ProductColors::Palette(ColorPalette::CitrusAndSea, Tts)
            );
        }

        #[test]
        fn restyling_with_nothing_in_front_only_saves_it() {
            let mut applet = connected(&[Stt]);

            applet.send(Message::SetVisualizationTheme(VisualizationTheme::Pulse));

            assert_eq!(applet.applet.shown, None);
            assert_eq!(
                applet.config().visualization.theme,
                VisualizationTheme::Pulse
            );
            // Taken on when a product comes to the front.
            make_live(&mut applet, Stt);
            assert_eq!(
                applet.applet.visualization.theme(),
                &VisualizationTheme::Pulse
            );
        }

        /// The palettes have a page of their own: picking one stays on it,
        /// so trying another is a click away.
        #[test]
        fn picking_a_palette_stays_on_the_colors_page() {
            let mut applet = connected(&[Stt]);
            applet.show_page(Page::Colors);

            applet.send(Message::SetColorPalette(ColorPalette::EmberAndAsh));

            assert_eq!(applet.applet.pages.shown(), Page::Colors);
            assert!(!applet.applet.pages.turning());
        }
    }

    mod settings {
        use super::*;

        #[test]
        fn every_change_is_saved_for_the_other_applets() {
            let mut applet = connected(&[Stt, Tts]);
            let center = applet.applet.icon_alignment_center;

            applet
                .send(Message::SetVisualizationTheme(VisualizationTheme::Pulse))
                .send(Message::SetWorkingAnimation(WorkingAnimationTheme::Comet))
                .send(Message::SetColorPalette(ColorPalette::Aurora))
                .send(Message::SetAppletWidth(240))
                .send(Message::SetShowIcon(false))
                .send(Message::SetIconAlignmentEntity(center))
                .send(Message::SetShowVisualizations(false));

            let saved = applet.saved().expect("the changes were saved");
            assert_eq!(&saved, applet.config());
            assert_eq!(saved.visualization.theme, VisualizationTheme::Pulse);
            assert_eq!(
                saved.visualization.working_animation,
                WorkingAnimationTheme::Comet
            );
            assert_eq!(saved.visualization.palette, ColorPalette::Aurora);
            assert_eq!(saved.ui.applet_width, 240);
            assert!(!saved.ui.show_icon);
            assert_eq!(saved.ui.icon_alignment, IconAlignment::Center);
            assert!(!saved.ui.show_visualization);
        }

        #[test]
        fn each_icon_position_maps_to_its_alignment() {
            let mut applet = connected(&[Stt]);
            for (entity, alignment) in [
                (applet.applet.icon_alignment_start, IconAlignment::Start),
                (applet.applet.icon_alignment_center, IconAlignment::Center),
                (applet.applet.icon_alignment_end, IconAlignment::End),
            ] {
                applet.send(Message::SetIconAlignmentEntity(entity));
                assert_eq!(applet.config().ui.icon_alignment, alignment);
                assert_eq!(applet.applet.icon_alignment_model.active(), entity);
            }
        }

        #[test]
        fn the_colors_page_slides_in_and_back_out() {
            let mut applet = connected(&[Stt]);

            applet.send(Message::ShowPage(Page::Colors));
            assert_eq!(applet.applet.pages.slide(), Some((Page::Main, 0.0)));
            applet.show_page(Page::Main);
            assert_eq!(applet.applet.pages.shown(), Page::Main);
            assert!(!applet.applet.pages.turning());
        }

        /// However the popup closes, on whatever page, it opens again on
        /// the main one.
        #[test]
        fn the_popup_opens_again_on_the_main_page() {
            let id = window::Id::unique();
            for close in [Message::TogglePopup, Message::CloseRequested(id)] {
                let mut applet = connected(&[Stt]);
                applet.applet.popup = Some(id);
                applet.send(Message::ShowPage(Page::Colors));

                applet.send(close.clone());

                assert_eq!(applet.applet.popup, None, "{close:?}");
                assert_eq!(applet.applet.pages.shown(), Page::Main, "{close:?}");
                assert!(!applet.applet.pages.turning(), "{close:?}");
            }
        }

        #[test]
        fn a_new_width_redraws_the_bars_at_that_size() {
            let mut applet = connected(&[Stt]);
            make_live(&mut applet, Stt);
            applet.send(bands(Stt, 0.5));

            applet.send(Message::SetAppletWidth(200));

            // Redrawn from the level alone, until the next bands arrive.
            assert_ne!(applet.applet.visualization.bands(), &[0.5; 32]);
            assert!(applet.applet.visualization.bands().iter().any(|b| *b > 0.0));
        }
    }

    mod sync {
        //! Settings another applet saved, arriving through the watch.
        use super::*;

        fn theirs() -> AppletConfig {
            let mut config = AppletConfig::default();
            config.visualization.theme = VisualizationTheme::Waveform;
            config.visualization.palette = ColorPalette::Glacier;
            config.ui.icon_alignment = IconAlignment::Start;
            config.ui.applet_width = 250;
            config
        }

        #[test]
        fn another_applets_settings_are_taken_without_saving_them_back() {
            let mut applet = connected(&[Stt]);

            applet.send(Message::SettingsChanged(theirs()));

            assert_eq!(applet.config(), &theirs());
            assert_eq!(applet.saved(), None);
        }

        #[test]
        fn another_applets_icon_position_moves_the_selector() {
            let mut applet = connected(&[Stt]);

            applet.send(Message::SettingsChanged(theirs()));

            assert_eq!(
                applet.applet.icon_alignment_model.active(),
                applet.applet.icon_alignment_start
            );
        }

        #[test]
        fn another_applets_restyle_redraws_the_product_in_front() {
            let mut applet = connected(&[Stt]);
            make_live(&mut applet, Stt);
            applet.send(bands(Stt, 0.5));

            applet.send(Message::SettingsChanged(theirs()));

            assert_eq!(
                applet.applet.visualization.theme(),
                &VisualizationTheme::Waveform
            );
            assert_eq!(
                applet.applet.working_animation.colors(),
                &ProductColors::Palette(ColorPalette::Glacier, Stt)
            );
            // The new width redrew the bars from the level.
            assert_ne!(applet.applet.visualization.bands(), &[0.5; 32]);
        }

        #[test]
        fn the_same_settings_again_change_nothing() {
            let mut applet = connected(&[Stt]);
            make_live(&mut applet, Stt);
            applet.send(bands(Stt, 0.5));

            applet.send(Message::SettingsChanged(AppletConfig::default()));

            assert_eq!(applet.applet.visualization.bands(), &[0.5; 32]);
        }
    }

    mod transcript {
        //! The live transcript: what the take's previews add up to, when it
        //! starts afresh, and when the panel shows it instead of the bars.
        use super::*;
        use crate::clock::Activity;
        use crate::models::theme::VisualizationSide::{Left, Right};
        use crate::models::transcript::PreviewSource::{self, Stream, Window};

        fn preview(text: &str, source: PreviewSource) -> DaemonMessage {
            DaemonMessage::PartialTranscript {
                text: text.into(),
                source,
            }
        }

        /// An applet with the transcript on, both products connected, and
        /// a take under way.
        fn dictating() -> TestApplet {
            let mut applet = connected(&[Stt, Tts]);
            applet.send(Message::SetLiveTranscript(true));
            make_live(&mut applet, Stt);
            applet
        }

        fn words(applet: &TestApplet) -> &str {
            applet.applet.transcript.text()
        }

        #[test]
        fn stream_previews_replace_each_other() {
            let mut applet = dictating();
            applet
                .daemon(Stt, preview("hello", Stream))
                .daemon(Stt, preview("hello my name is", Stream));
            assert_eq!(words(&applet), "hello my name is");
            assert_eq!(applet.applet.ticker.text(), "hello my name is");
        }

        #[test]
        fn window_previews_are_stitched_together() {
            let mut applet = dictating();
            applet
                .daemon(Stt, preview("hello my name is jorge", Window))
                .daemon(Stt, preview("name is jorge and i like", Window));
            assert_eq!(words(&applet), "hello my name is jorge and i like");
            assert_eq!(applet.applet.ticker.text(), words(&applet));
        }

        #[test]
        fn the_final_text_replaces_the_previews() {
            let mut applet = dictating();
            applet
                .daemon(Stt, preview("hello my nam", Window))
                .daemon(Stt, DaemonMessage::RecordingState(false))
                .daemon(Stt, DaemonMessage::TranscribingStarted)
                .daemon(
                    Stt,
                    DaemonMessage::FinalTranscript("Hello, my name.".into()),
                );
            assert_eq!(words(&applet), "Hello, my name.");
        }

        /// A take starts with no words, whatever the last one said, and
        /// the end of transcribing leaves none behind.
        #[test]
        fn the_words_clear_when_a_take_starts_and_when_it_is_over() {
            let mut applet = dictating();
            applet
                .daemon(Stt, preview("first take", Stream))
                .daemon(Stt, DaemonMessage::RecordingState(false))
                .daemon(Stt, DaemonMessage::TranscribingStarted);
            assert_eq!(words(&applet), "first take", "kept while transcribing");

            applet.daemon(Stt, DaemonMessage::TranscribingStopped);
            assert_eq!(words(&applet), "");
            assert_eq!(applet.applet.ticker.text(), "");

            // A new take while the last still transcribes starts afresh too.
            applet
                .daemon(Stt, DaemonMessage::RecordingState(true))
                .daemon(Stt, preview("second", Window))
                .daemon(Stt, DaemonMessage::RecordingState(false))
                .daemon(Stt, DaemonMessage::RecordingState(true));
            assert_eq!(words(&applet), "");
        }

        /// The recording flag repeated mid-take is the same take.
        #[test]
        fn the_same_take_reported_again_keeps_its_words() {
            let mut applet = dictating();
            applet
                .daemon(Stt, preview("hello", Stream))
                .daemon(Stt, DaemonMessage::RecordingState(true));
            assert_eq!(words(&applet), "hello");
        }

        /// Each topic has its own task, so a preview can land after the take
        /// ended. It must not show in the next one.
        #[test]
        fn a_preview_after_the_take_is_dropped() {
            let mut applet = dictating();
            applet
                .daemon(Stt, DaemonMessage::RecordingState(false))
                .daemon(Stt, DaemonMessage::TranscribingStopped)
                .daemon(Stt, preview("late", Stream))
                .daemon(Stt, DaemonMessage::FinalTranscript("Late.".into()));
            assert_eq!(words(&applet), "");
        }

        #[test]
        fn turning_the_transcript_off_forgets_the_words() {
            let mut applet = dictating();
            applet.daemon(Stt, preview("hello", Stream));
            applet.send(Message::SetLiveTranscript(false));
            assert_eq!(words(&applet), "");

            applet.send(Message::SetLiveTranscript(true));
            applet.daemon(Stt, preview("again", Stream));
            let mut theirs = applet.config().clone();
            theirs.visualization.live_transcript = false;
            applet.send(Message::SettingsChanged(theirs));
            assert_eq!(words(&applet), "", "another applet turned it off");
        }

        /// The bars until the first words, the words after them, and the
        /// working animation while the take is transcribed.
        #[test]
        fn the_panel_shows_the_bars_then_the_words_then_the_animation() {
            let mut applet = dictating();
            assert_eq!(
                applet.applet.panel_activity(),
                Some(Activity::Visualization)
            );

            applet.daemon(Stt, preview("   ", Stream));
            assert_eq!(
                applet.applet.panel_activity(),
                Some(Activity::Visualization),
                "an empty preview has no words"
            );

            applet.daemon(Stt, preview("hello", Window));
            assert_eq!(applet.applet.panel_activity(), Some(Activity::Transcript));

            applet
                .daemon(Stt, DaemonMessage::RecordingState(false))
                .daemon(Stt, DaemonMessage::TranscribingStarted);
            assert_eq!(applet.applet.panel_activity(), Some(Activity::Working));
        }

        /// Text to speech has no words to show: its turn in front shows its
        /// bars, and dictation's turn its words.
        #[test]
        fn speech_keeps_its_bars() {
            let mut applet = dictating();
            applet.daemon(Stt, preview("hello", Stream));
            make_live(&mut applet, Tts);

            applet.send(Message::AlternateFront);
            assert_eq!(applet.applet.front(), Some(Tts));
            assert_eq!(
                applet.applet.panel_activity(),
                Some(Activity::Visualization)
            );

            applet.send(Message::AlternateFront);
            assert_eq!(applet.applet.panel_activity(), Some(Activity::Transcript));
        }

        #[test]
        fn with_the_transcript_off_the_bars_stay() {
            let mut applet = connected(&[Stt]);
            make_live(&mut applet, Stt);
            applet.daemon(Stt, preview("hello", Stream));
            assert_eq!(
                applet.applet.panel_activity(),
                Some(Activity::Visualization)
            );
        }

        #[test]
        fn the_halves_never_show_the_words() {
            for side in [Left, Right] {
                let mut applet = TestApplet::with_side(&[Stt], side.clone());
                applet.connect(Stt).send(Message::SetLiveTranscript(true));
                make_live(&mut applet, Stt);
                applet.daemon(Stt, preview("hello", Stream));
                assert_eq!(
                    applet.applet.panel_activity(),
                    Some(Activity::Visualization),
                    "{side:?}"
                );
            }
        }

        #[test]
        fn a_vertical_panel_keeps_its_bars() {
            let mut applet = dictating();
            applet.applet.core.applet.anchor =
                cosmic::applet::cosmic_panel_config::PanelAnchor::Right;
            applet.daemon(Stt, preview("hello", Stream));
            assert_eq!(
                applet.applet.panel_activity(),
                Some(Activity::Visualization)
            );
        }
    }

    mod popup {
        use super::*;

        #[test]
        fn without_a_panel_window_the_popup_stays_closed() {
            let mut applet = connected(&[Stt]);

            applet.send(Message::TogglePopup);

            assert_eq!(applet.applet.popup, None);
        }

        #[test]
        fn toggling_an_open_popup_closes_it() {
            let mut applet = connected(&[Stt]);
            applet.applet.popup = Some(window::Id::unique());

            applet.send(Message::TogglePopup);

            assert_eq!(applet.applet.popup, None);
        }

        #[test]
        fn closing_another_window_leaves_the_popup_open() {
            let mut applet = connected(&[Stt]);
            let popup = window::Id::unique();
            applet.applet.popup = Some(popup);

            applet.send(Message::CloseRequested(window::Id::unique()));
            assert_eq!(applet.applet.popup, Some(popup));

            let close = cosmic::Application::on_close_requested(&applet.applet, popup);
            applet.send(close.expect("the applet asks to hear of every close"));
            assert_eq!(applet.applet.popup, None);
        }
    }
}
