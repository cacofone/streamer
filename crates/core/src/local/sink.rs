//! From the pipe to the card: reads the stream that the relay serves and plays it.
//!
//! The first 44 bytes are the WAV header, which says the format. The samples follow. A format
//! that the card has only in a wider mode (16 bits where it has 24) is written into that mode
//! with zeros under it, which loses nothing. The card's writes block, so they happen on a thread
//! of their own, and the card's clock is what paces the stream.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::io::{AsyncRead, AsyncReadExt};

use super::output::{Output, SinkError};
use crate::stream::pcm::OutputFormat;

/// The bytes of a WAV header that the relay sends.
const HEADER: usize = 44;

/// How many chunks wait for the card, between the pipe and the thread that writes.
const WAITING: usize = 8;

/// What the sink has played, for the position that the player asks for.
#[derive(Debug, Default)]
pub(super) struct Played {
    /// Frames the card has been given in all.
    frames: AtomicU64,
    /// Frames that the card held, not yet played, after the last write.
    queued: AtomicU64,
    /// The rate of the stream, once it is known.
    rate: AtomicU64,
}

impl Played {
    /// How long the stream has been playing, in whole seconds: what was given to the card,
    /// less what the card still holds.
    pub(super) fn seconds(&self) -> u64 {
        let rate = self.rate.load(Ordering::Relaxed).max(1);
        let frames = self.frames.load(Ordering::Relaxed);
        frames.saturating_sub(self.queued.load(Ordering::Relaxed)) / rate
    }
}

/// The format named by a WAV header; `None` when it is not one the relay writes.
pub(crate) fn parse_header(header: &[u8]) -> Option<OutputFormat> {
    if header.len() < HEADER || &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let rate = u32::from_le_bytes(header[24..28].try_into().ok()?);
    let bits = u16::from_le_bytes(header[34..36].try_into().ok()?);
    Some(OutputFormat { rate, bits })
}

/// The mode of the card that carries `format`: the same one when it has it, else a 24-bit mode
/// at the same rate for 16-bit audio.
pub(crate) fn carrier(format: OutputFormat, modes: &[OutputFormat]) -> Option<OutputFormat> {
    if modes.contains(&format) {
        return Some(format);
    }
    let wider = OutputFormat { bits: 24, ..format };
    (format.bits == 16 && modes.contains(&wider)).then_some(wider)
}

/// 16-bit samples as 24-bit ones, three bytes each, with zeros as the low byte.
pub(crate) fn widen(samples: &[u8], out: &mut Vec<u8>) {
    for sample in samples.chunks_exact(2) {
        out.extend_from_slice(&[0, sample[0], sample[1]]);
    }
}

/// Plays what comes from `pipe` until it ends, to a card opened in the mode that carries it.
/// Ends with an error when the card cannot be opened or written to.
///
/// Only one stream has the card at a time: `gate` is held while the card is open, so that a stream
/// that follows another (a station switch) waits until the card has been let go, and does not
/// find it busy.
pub(super) async fn run<R: AsyncRead + Unpin>(
    mut pipe: R,
    output: Arc<dyn Output>,
    modes: Arc<[OutputFormat]>,
    played: Arc<Played>,
    gate: Arc<tokio::sync::Mutex<()>>,
) -> Result<(), SinkError> {
    let io = |e: std::io::Error| SinkError(e.to_string());
    let mut header = [0u8; HEADER];
    pipe.read_exact(&mut header).await.map_err(io)?;
    let format = parse_header(&header)
        .ok_or_else(|| SinkError("the stream does not start as WAV".into()))?;
    let mode = carrier(format, &modes).ok_or_else(|| {
        SinkError(format!(
            "the card has no mode that carries {}",
            format.resolution()
        ))
    })?;
    let widened = mode.bits != format.bits;
    let gate = gate.lock_owned().await;
    let mut card = {
        let output = Arc::clone(&output);
        tokio::task::spawn_blocking(move || output.open(mode))
            .await
            .map_err(|e| SinkError(e.to_string()))??
    };
    tracing::debug!(stream = %format.resolution(), card = %mode.resolution(), widened, "local: playing");
    played.rate.store(u64::from(format.rate), Ordering::Relaxed);
    played.frames.store(0, Ordering::Relaxed);
    played.queued.store(0, Ordering::Relaxed);

    let (sender, mut receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(WAITING);
    let frame = mode.frame_bytes() as u64;
    let thread_played = Arc::clone(&played);
    let writer = std::thread::spawn(move || -> Result<(), SinkError> {
        let result = (|| {
            while let Some(chunk) = receiver.blocking_recv() {
                card.write(&chunk)?;
                thread_played
                    .frames
                    .fetch_add(chunk.len() as u64 / frame, Ordering::Relaxed);
                thread_played
                    .queued
                    .store(card.queued_frames(), Ordering::Relaxed);
            }
            Ok(())
        })();
        // what the card still holds is not played after a stop
        card.drop_queued();
        // the card is let go first, and only then the gate: the next stream opens it at once
        drop(card);
        drop(gate);
        result
    });

    let stream_frame = format.frame_bytes();
    let mut buffer = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    let result = loop {
        let n = match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => break Ok(()),
            Ok(n) => n,
        };
        carry.extend_from_slice(&buffer[..n]);
        // only whole frames are played; a part of one waits for the rest
        let whole = carry.len() / stream_frame * stream_frame;
        if whole == 0 {
            continue;
        }
        let chunk: Vec<u8> = if widened {
            let mut wide = Vec::with_capacity(whole / 2 * 3);
            widen(&carry[..whole], &mut wide);
            wide
        } else {
            carry[..whole].to_vec()
        };
        carry.drain(..whole);
        if sender.send(chunk).await.is_err() {
            // the thread ended: the card failed
            break Ok(());
        }
    };
    drop(sender);
    let written = tokio::task::spawn_blocking(move || writer.join())
        .await
        .map_err(|e| SinkError(e.to_string()))?;
    match written {
        Ok(Err(error)) => Err(error),
        Ok(Ok(())) => result,
        Err(_) => Err(SinkError("the writing of the card panicked".into())),
    }
}
