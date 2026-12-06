// SPDX-License-Identifier: GPL-3.0-only
//! A real applet for tests: built from the default settings, saving them to a
//! scratch directory of its own, with the products a test says are installed.
//!
//! It never touches the user's settings and never reaches a daemon: the task
//! an update returns is dropped, so a test plays the daemons' side by sending
//! their messages.
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use cosmic::Element;

use super::{DaemonMessage, Message, ProductLink, SuperApplet};
use crate::clock::Clock;
use crate::config::{AppletConfig, SETTINGS_FILE};
use crate::features::Feature;
use crate::models::theme::VisualizationSide;

pub(crate) struct TestApplet {
    pub(crate) applet: SuperApplet,
    dir: PathBuf,
}

impl TestApplet {
    /// An applet on the full side, with `installed` installed and none of
    /// their daemons connected yet.
    pub(crate) fn new(installed: &[Feature]) -> Self {
        Self::with_side(installed, VisualizationSide::Full)
    }

    /// An applet in clock mode, with `installed` installed and none of their
    /// daemons connected yet. Its clock reads Saturday 5 December 2026,
    /// 14:07:09 UTC, in US English, whatever the machine's clock and locale,
    /// with COSMIC's default clock settings.
    pub(crate) fn in_clock_mode(installed: &[Feature]) -> Self {
        let now = "2026-12-05T14:07:09[UTC]".parse().expect("a valid time");
        Self::build(
            installed,
            VisualizationSide::Full,
            Some(Clock::new(now, crate::clock::format::english())),
        )
    }

    pub(crate) fn with_side(installed: &[Feature], side: VisualizationSide) -> Self {
        Self::build(installed, side, None)
    }

    fn build(installed: &[Feature], side: VisualizationSide, clock: Option<Clock>) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "super-cosmic-applet-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (applet, _) = SuperApplet::with_settings(
            cosmic::app::Core::default(),
            side,
            clock,
            AppletConfig::default(),
            dir.clone(),
            installed_check(installed),
        );
        Self { applet, dir }
    }

    /// Send `message`, as iced would.
    pub(crate) fn send(&mut self, message: Message) -> &mut Self {
        let _ = cosmic::Application::update(&mut self.applet, message);
        self
    }

    /// Turn the popup to `page`, and let the slide there run its course.
    pub(crate) fn show_page(&mut self, page: crate::models::state::Page) -> &mut Self {
        self.send(Message::ShowPage(page))
            .send(Message::PageTurnTick(
                cosmic::iced::time::Instant::now() + super::pages::PAGE_TURN,
            ))
    }

    /// Send `message` from `product`'s daemon.
    pub(crate) fn daemon(&mut self, product: Feature, message: DaemonMessage) -> &mut Self {
        self.send(Message::Daemon(product, message))
    }

    pub(crate) fn connect(&mut self, product: Feature) -> &mut Self {
        self.daemon(product, DaemonMessage::Connected)
    }

    pub(crate) fn link(&self, product: Feature) -> &ProductLink {
        self.applet.link(product)
    }

    /// Clock mode's clock. Panics on a side, which has none.
    pub(crate) fn clock(&self) -> &Clock {
        self.applet.clock.as_ref().expect("a clock-mode applet")
    }

    pub(crate) fn clock_mut(&mut self) -> &mut Clock {
        self.applet.clock.as_mut().expect("a clock-mode applet")
    }

    pub(crate) fn config(&self) -> &AppletConfig {
        &self.applet.config
    }

    /// The settings file as this applet last saved it, if it has.
    pub(crate) fn saved(&self) -> Option<AppletConfig> {
        let content = std::fs::read_to_string(self.dir.join(SETTINGS_FILE)).ok()?;
        Some(ron::from_str(&content).expect("the applet saved settings it can't read"))
    }

    pub(crate) fn popup(&self) -> Element<'_, Message> {
        self.applet.view_popup()
    }

    pub(crate) fn panel(&self) -> Element<'_, Message> {
        self.applet.view_applet()
    }
}

impl Drop for TestApplet {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// [`Feature::is_installed`], answering for the products in `installed`. A
/// plain function, as the applet keeps one, so one per case.
fn installed_check(installed: &[Feature]) -> fn(Feature) -> bool {
    match (
        installed.contains(&Feature::Stt),
        installed.contains(&Feature::Tts),
    ) {
        (true, true) => |_| true,
        (true, false) => |p| p == Feature::Stt,
        (false, true) => |p| p == Feature::Tts,
        (false, false) => |_| false,
    }
}
