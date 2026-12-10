// SPDX-License-Identifier: GPL-3.0-only
use std::path::PathBuf;

use cosmic::{
    app as cosmic_app,
    widget::segmented_button::{Entity, SingleSelectModel},
};

use super::{ProductLink, SuperApplet};
use crate::app::{DaemonMessage, Message};
use crate::config::AppletConfig;
use crate::daemon::ping_daemon;
use crate::features::Feature;
use crate::models::palette::ProductColors;
use crate::models::theme::{AppletMode, IconAlignment, VisualizationSide};
use crate::models::transcript::Transcript;
use crate::ui::components::sound_visualization::VisualizationComponent;
use crate::ui::components::ticker::{TickerComponent, panel_text_size};
use crate::ui::components::working_animation_component::WorkingAnimationComponent;

/// Build the icon-alignment selector and activate the entry for the stored
/// [`IconAlignment`].
fn build_icon_alignment_model(
    active: IconAlignment,
) -> (SingleSelectModel, Entity, Entity, Entity) {
    let mut model = SingleSelectModel::default();
    let start = model.insert().text(IconAlignment::Start.pretty_name()).id();
    let center = model
        .insert()
        .text(IconAlignment::Center.pretty_name())
        .id();
    let end = model.insert().text(IconAlignment::End.pretty_name()).id();
    model.activate(match active {
        IconAlignment::Start => start,
        IconAlignment::Center => center,
        IconAlignment::End => end,
    });
    (model, start, center, end)
}

/// Ping `product`'s daemon with a token that serves `scopes`, reporting a
/// success as connected and a failure as a retry to schedule.
pub(super) fn ping_or_retry(
    product: Feature,
    scopes: &'static [&'static str],
) -> cosmic_app::Task<Message> {
    cosmic_app::Task::perform(ping_daemon(product, scopes), move |result| {
        cosmic::Action::App(Message::Daemon(
            product,
            match result {
                Ok(_) => DaemonMessage::Connected,
                Err(e) => {
                    log::debug!("{} is not answering yet: {e}", product.display_name());
                    DaemonMessage::ScheduleRetry
                }
            },
        ))
    })
}

impl SuperApplet {
    pub(super) fn new(
        core: cosmic::app::Core,
        mode: &AppletMode,
    ) -> (Self, cosmic_app::Task<Message>) {
        let clock = mode.is_clock().then(crate::clock::Clock::system);
        // Shared by every side: only what this one draws is its own.
        Self::with_settings(
            core,
            mode.visualization_side(),
            clock,
            AppletConfig::load(),
            AppletConfig::config_dir(),
            Feature::is_installed,
        )
    }

    /// [`Self::new`], given the side the visualization draws, the clock in
    /// clock mode, the settings, the directory they save to, and how to tell
    /// whether a product is installed, so a test can run an applet without
    /// touching the user's, and at a time of its own.
    pub(super) fn with_settings(
        core: cosmic::app::Core,
        visualization_side: VisualizationSide,
        clock: Option<crate::clock::Clock>,
        config: AppletConfig,
        settings_dir: PathBuf,
        is_installed: fn(Feature) -> bool,
    ) -> (Self, cosmic_app::Task<Message>) {
        // Nothing is in front yet: the first product to become active swaps
        // its own look in (`sync_shown`).
        let look = &config.visualization;
        let colors = ProductColors::Palette(look.palette, Feature::Stt);
        let visualization = VisualizationComponent::new(
            0.0,
            false,
            look.theme.clone(),
            visualization_side.clone(),
            colors,
        );

        let working_animation = WorkingAnimationComponent::new(
            look.working_animation,
            visualization_side.clone(),
            colors,
        );
        let mut ticker = TickerComponent::new();
        ticker.set_text_size(panel_text_size(&core.applet));

        let (icon_alignment_model, icon_alignment_start, icon_alignment_center, icon_alignment_end) =
            build_icon_alignment_model(config.ui.icon_alignment);

        let applet = Self {
            core,
            links: Feature::ALL.map(|p| ProductLink::new(p, is_installed(p))),
            popup: None,
            audio_level: 0.0,
            is_speech_detected: false,
            pages: super::pages::Pages::default(),
            alternate: false,
            shown: None,
            visualization,
            working_animation,
            side: visualization_side,
            transcript: Transcript::default(),
            ticker,
            config,
            size_preview: super::SizePreview::default(),
            icon_alignment_model,
            icon_alignment_start,
            icon_alignment_center,
            icon_alignment_end,
            settings_dir,
            is_installed,
            clock,
        };

        for link in &applet.links {
            log::info!(
                "{} is {}",
                link.product.display_name(),
                if link.installed {
                    "installed"
                } else {
                    "not installed"
                }
            );
        }

        // Ping each installed product's daemon on startup. A failure drops
        // into that product's retry loop rather than surfacing an error.
        let pings = applet
            .links
            .iter()
            .filter(|l| l.installed)
            .map(|l| ping_or_retry(l.product, applet.scopes(l.product)))
            .collect::<Vec<_>>();

        (applet, cosmic_app::Task::batch(pings))
    }
}
