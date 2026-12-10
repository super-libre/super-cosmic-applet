// SPDX-License-Identifier: GPL-3.0-only
use clap::{Arg, Command, ValueEnum};
use super_cosmic_applet::{AppletMode, VERSION, VisualizationSide, init_logging};

/// What `--side` names: a side of the visualization, or the clock, which
/// shows the whole visualization while a product is active.
#[derive(ValueEnum, Clone, Debug)]
enum Side {
    Full,
    Left,
    Right,
    Clock,
}

impl From<Side> for AppletMode {
    fn from(side: Side) -> Self {
        match side {
            Side::Full => AppletMode::Visualization(VisualizationSide::Full),
            Side::Left => AppletMode::Visualization(VisualizationSide::Left),
            Side::Right => AppletMode::Visualization(VisualizationSide::Right),
            Side::Clock => AppletMode::Clock,
        }
    }
}

fn main() -> cosmic::iced::Result {
    init_logging();
    log::info!("Starting Super Applet {VERSION}");

    let matches = Command::new("super-cosmic-applet")
        .version(VERSION)
        .about("COSMIC panel applet for Super Voice")
        .arg(
            Arg::new("side")
                .long("side")
                .short('s')
                .help(
                    "Visualization side to display, or the clock, which gives way to the \
                     full visualization while Super Voice is active",
                )
                .value_parser(clap::value_parser!(Side))
                .default_value("full"),
        )
        .get_matches();

    let side = matches.get_one::<Side>("side").unwrap().clone();

    cosmic::applet::run::<super_cosmic_applet::SuperApplet>(AppletMode::from(side))
}
