//! Playing stations on a renderer through one endless stream.
//!
//! A [`PcmSession`] gives a renderer one stream: this computer decodes every station and serves
//! it as WAV (see `PcmRelay`). A new station is fetched and decoded behind the one that plays,
//! and when it is ready the stream goes over to it.
//!
//! A renderer shows what it was told when a stream was given to it: the name, the logo and the
//! song. [`HandoffMode`] says how that is kept right when the station changes:
//!
//! - **Gapless** (the default): the renderer is given the stream again as its next stream, with
//!   the new details, and the relay ends the connection exactly where the new station or song
//!   begins. The renderer asks for it at once and is kept waiting until then, so the audio goes
//!   on from the same buffer. The next address is the very same address: one kind of renderer works out
//!   the format of a stream it starts, and keeps it only for a next stream that has the same
//!   address as the one that plays.
//! - **Fresh start**: the new station is started on the renderer as a stream of its own, with a
//!   normal start, at the price of a short silence at the switch. Songs inside a station are
//!   not told to the renderer.
//! - **Off**: the renderer is told `Cacofone` once and nothing else, and no connection is ever
//!   ended; the stream goes over to the new station inside the connection.
//!
//! What the renderer plays lags behind what the relay sends by the audio it has taken in
//! advance. [`PcmSession::lag`] says how long that is, measured from the position the renderer
//! reports (see [`crate::stream::lag`]), so a front end can change its display at the moment the
//! listener hears the new station.

use crate::budget::Budget;
use crate::formats::{FormatCaps, Quality, below, step_for};
use crate::playlist::Station;
use crate::renderer::{PlayError, Renderer};
use crate::stream::StreamError;
use crate::stream::lag::LagTracker;
use crate::stream::live::{Live, LiveConfig, LiveStatus};
use crate::stream::pcm::{ModeSet, OutputFormat};
use crate::stream::probe::Container;
use crate::stream::tags::TrackInfo;
use crate::stream::wavrelay::{Cut, Meter, PcmRelay, RelayOptions, Spliced};
use crate::upnp::attempt::{Failure, attempt_with_retry};
use crate::upnp::{AudioInfo, AvTransport, ControlError, StreamMeta, TransportState};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

mod naming;
mod options;
mod running;
mod start;
mod switching;
mod watching;

pub use options::{HandoffMode, PcmOptions};
pub use running::PcmSession;
pub use switching::Switched;

use naming::*;
use running::Learning;
use watching::*;

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::running::cushion;
    use super::start::{takes_wav, wav_mime};
    use super::*;

    fn sink(types: &[&str]) -> Vec<String> {
        types.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn a_renderer_that_lists_only_x_wav_is_sent_x_wav() {
        // a television
        let tv = sink(&["audio/l16", "audio/mpeg", "audio/x-wav", "audio/x-flac"]);
        assert_eq!(wav_mime(&tv), "audio/x-wav");
        assert!(takes_wav(&tv));
    }

    #[test]
    fn a_renderer_that_lists_wav_or_nothing_is_sent_audio_wav() {
        // two common renderers list both; one that says nothing is not guessed about
        for types in [&["audio/wav", "audio/x-wav"][..], &["audio/wav"], &[]] {
            assert_eq!(wav_mime(&sink(types)), "audio/wav", "{types:?}");
        }
    }

    #[test]
    fn the_cushion_is_what_waits_here_and_what_the_renderer_holds() {
        let secs = Duration::from_secs;
        assert_eq!(cushion(secs(1), secs(7), secs(60)), secs(8));
        // at the start the renderer has been sent less than its lag
        assert_eq!(cushion(secs(5), secs(8), secs(3)), secs(8));
        // nothing waits and nothing is held
        assert_eq!(
            cushion(Duration::ZERO, Duration::ZERO, secs(60)),
            Duration::ZERO
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_start_is_not_hidden_by_a_station_that_never_fills() {
        use super::start::start_while_filling;
        let attempt = async { Err::<(), _>("the speaker did not answer") };
        let fill = async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            false
        };
        let started = tokio::time::Instant::now();
        let result = start_while_filling(attempt, fill).await;
        assert_eq!(result, Some(Err("the speaker did not answer")));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_station_that_never_fills_ends_a_start_that_is_still_going() {
        use super::start::start_while_filling;
        let attempt = async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok::<(), ()>(())
        };
        let fill = async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            false
        };
        assert_eq!(start_while_filling(attempt, fill).await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_that_played_waits_for_the_station_to_fill() {
        use super::start::start_while_filling;
        let attempt = async { Ok::<(), ()>(()) };
        let fill = async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            true
        };
        assert_eq!(start_while_filling(attempt, fill).await, Some(Ok(())));
    }
}
