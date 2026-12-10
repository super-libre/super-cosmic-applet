// SPDX-License-Identifier: GPL-3.0-only
//! What keeps the clock right: a tick on each second or minute, the
//! system's time zone as systemd-timedated changes it, and a tick on waking
//! from suspend.
//!
//! Ported from cosmic-applet-time, pop-os/cosmic-applets, GPL-3.0-only
//! (`cosmic-applet-time/src/window.rs`). Copyright 2023 System76.
//!
//! Upstream ticks on a tokio interval it re-aims at the next boundary, and
//! keeps one subscription alive across a change of `show_seconds` through a
//! watch channel. Here the period keys the subscription instead, so a
//! change restarts it, and each wait is worked out afresh from the wall
//! clock, which keeps the ticks on the boundary without re-aiming.
use std::pin::Pin;
use std::time::Duration;

use cosmic::iced::futures::{SinkExt, Stream, StreamExt, channel::mpsc};
use jiff::Timestamp;

use super::ClockMessage;
use crate::app::Message;

/// How long from `now_ms`, milliseconds since the epoch, to the next whole
/// second, or the next whole minute.
pub fn until_next_tick(now_ms: i64, every_second: bool) -> Duration {
    let period: i64 = if every_second { 1_000 } else { 60_000 };
    let wait = period - now_ms.rem_euclid(period);
    Duration::from_millis(wait.unsigned_abs())
}

/// A tick on every second, or every minute, on the boundary.
///
/// Tokio's timer runs on the monotonic clock, which stands still through a
/// suspend; [`wake_from_sleep`] covers that.
// `Subscription::run_with` hands the key over as the `&bool` it holds.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub fn ticks(every_second: &bool) -> Pin<Box<dyn Stream<Item = Message> + Send>> {
    let every_second = *every_second;
    Box::pin(cosmic::iced::stream::channel(
        1,
        async move |mut output: mpsc::Sender<Message>| {
            loop {
                let now = Timestamp::now().as_millisecond();
                // A wake a hair early lands just before the boundary; the
                // next wait is that hair, and its tick shows the new time.
                tokio::time::sleep(until_next_tick(now, every_second)).await;
                if output
                    .send(Message::Clock(ClockMessage::Tick))
                    .await
                    .is_err()
                {
                    break; // applet shutting down
                }
            }
        },
    ))
}

/// systemd-timedated's time zone.
#[zbus::proxy(
    interface = "org.freedesktop.timedate1",
    default_service = "org.freedesktop.timedate1",
    default_path = "/org/freedesktop/timedate1"
)]
trait TimeDate {
    #[zbus(property)]
    fn timezone(&self) -> zbus::Result<String>;
}

/// logind's word that the system is about to sleep, or has woken.
#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login1Manager {
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}

/// Send each time zone timedated reports, starting with the current one.
async fn follow_timezone(output: &mut mpsc::Sender<Message>) -> zbus::Result<()> {
    let connection = zbus::Connection::system().await?;
    let proxy = TimeDateProxy::new(&connection).await?;
    // The stream yields the current zone first, changed or not. Made once,
    // so that first item is sent once, not again on every loop.
    let mut changes = proxy.receive_timezone_changed().await;
    while let Some(change) = changes.next().await {
        let timezone = change.get().await?;
        if output
            .send(Message::Clock(ClockMessage::TimezoneChanged(timezone)))
            .await
            .is_err()
        {
            break; // applet shutting down
        }
    }
    Ok(())
}

/// The system's time zone, as it changes. Without timedated, it retries
/// each minute; meanwhile the clock keeps the zone it has.
pub fn timezone() -> Pin<Box<dyn Stream<Item = Message> + Send>> {
    Box::pin(cosmic::iced::stream::channel(
        1,
        async move |mut output: mpsc::Sender<Message>| {
            loop {
                match follow_timezone(&mut output).await {
                    Ok(()) => break,
                    Err(e) => {
                        log::warn!(
                            "Can't follow the system's time zone ({e}); retrying in a minute"
                        );
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    }
                }
            }
            std::future::pending::<()>().await;
        },
    ))
}

async fn watch_sleep(output: &mut mpsc::Sender<Message>) -> zbus::Result<()> {
    let connection = zbus::Connection::system().await?;
    let proxy = Login1ManagerProxy::new(&connection).await?;
    let mut signals = proxy.receive_prepare_for_sleep().await?;
    while let Some(signal) = signals.next().await {
        let waking = !signal.args()?.start;
        if waking
            && output
                .send(Message::Clock(ClockMessage::Tick))
                .await
                .is_err()
        {
            break; // applet shutting down
        }
    }
    Ok(())
}

/// A tick as the system wakes from sleep, so the clock doesn't show the
/// time it went to sleep at until the next boundary.
pub fn wake_from_sleep() -> Pin<Box<dyn Stream<Item = Message> + Send>> {
    Box::pin(cosmic::iced::stream::channel(
        1,
        async move |mut output: mpsc::Sender<Message>| {
            if let Err(e) = watch_sleep(&mut output).await {
                log::warn!("Can't watch for waking from sleep: {e}");
            }
            std::future::pending::<()>().await;
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::until_next_tick;
    use std::time::Duration;

    /// 14:07:09.250 UTC, 5 December 2026, in milliseconds since the epoch.
    const NOW: i64 = 1_796_479_629_250;

    #[test]
    fn with_seconds_it_ticks_on_the_next_second() {
        assert_eq!(until_next_tick(NOW, true), Duration::from_millis(750));
    }

    /// Upstream aligns minute ticks to the next minute, not a minute from
    /// whenever the applet started.
    #[test]
    fn without_seconds_it_ticks_on_the_next_minute() {
        assert_eq!(
            until_next_tick(NOW, false),
            Duration::from_millis(50_750),
            "09.250 into the minute"
        );
    }

    /// Right on the boundary, the wait is a whole period, never zero: a
    /// zero wait would tick in a tight loop.
    #[test]
    fn on_the_boundary_it_waits_a_whole_period() {
        assert_eq!(until_next_tick(60_000, false), Duration::from_secs(60));
        assert_eq!(until_next_tick(1_000, true), Duration::from_secs(1));
    }
}
