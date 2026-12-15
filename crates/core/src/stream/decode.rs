//! Turning a station's stream (FLAC, Ogg FLAC, MP3 or AAC) into samples at one output rate.
//!
//! `PcmDecoder` reads from any blocking [`Read`], so it runs on a thread of its own: it blocks
//! until the next piece of the stream is there. Whatever the station sends, what comes out is
//! interleaved stereo `f32` at the output rate. A stream that is already at that rate is not
//! touched, so 24-bit audio stays exactly as it was.

use std::io::Read;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::{MetadataOptions, MetadataRevision, RawValue};

use super::StreamError;
use super::pcm::CHANNELS;
use super::tags::TrackInfo;

/// How many frames the resampler takes at a time.
const RESAMPLE_CHUNK: usize = 1024;

/// Samples of a station, ready to be written as PCM.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Interleaved stereo samples at the output rate, whole frames.
    pub samples: Vec<f32>,
    /// The song that starts with this block, when it is the first block of one.
    pub track: Option<TrackInfo>,
}

fn protocol(error: impl std::fmt::Display) -> StreamError {
    StreamError::Protocol(error.to_string())
}

/// Changes the sample rate of interleaved stereo audio.
struct RateConverter {
    inner: Fft<f32>,
    pending: Vec<f32>,
    out: Vec<f32>,
    /// Frames of silence at the start that the resampler's delay makes; they are dropped.
    skip: usize,
}

impl RateConverter {
    fn new(from: u32, to: u32) -> Result<RateConverter, StreamError> {
        let inner = Fft::<f32>::new(
            from as usize,
            to as usize,
            RESAMPLE_CHUNK,
            usize::from(CHANNELS),
            FixedSync::Input,
        )
        .map_err(protocol)?;
        let skip = inner.output_delay();
        let out = vec![0.0; inner.output_frames_max() * usize::from(CHANNELS)];
        Ok(RateConverter {
            inner,
            pending: Vec::new(),
            out,
            skip,
        })
    }

    /// Takes samples in, and appends the converted samples that are ready to `output`.
    fn push(&mut self, input: &[f32], output: &mut Vec<f32>) -> Result<(), StreamError> {
        let channels = usize::from(CHANNELS);
        self.pending.extend_from_slice(input);
        loop {
            let need = self.inner.input_frames_next();
            if self.pending.len() < need * channels {
                return Ok(());
            }
            let source = InterleavedSlice::new(&self.pending[..need * channels], channels, need)
                .map_err(protocol)?;
            let frames_max = self.out.len() / channels;
            let mut sink =
                InterleavedSlice::new_mut(&mut self.out, channels, frames_max).map_err(protocol)?;
            let (used, made) = self
                .inner
                .process_into_buffer(&source, &mut sink, None)
                .map_err(protocol)?;
            let skipped = self.skip.min(made);
            self.skip -= skipped;
            output.extend_from_slice(&self.out[skipped * channels..made * channels]);
            self.pending.drain(..used * channels);
        }
    }
}

/// What a station is sending, as it is before it is converted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceFormat {
    /// Samples per second.
    pub rate: u32,
    /// Bits per sample, when the codec says (lossless ones do).
    pub bits: Option<u32>,
}

/// Reads a stream and gives its audio as [`Block`]s at one rate.
pub(crate) struct PcmDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    out_rate: u32,
    source: SourceFormat,
    converter: Option<RateConverter>,
    /// The tags of the song that plays, as they were last read.
    comments: Vec<(String, String)>,
    /// A song that started and has not been handed on yet.
    new_track: Option<TrackInfo>,
    scratch: Vec<f32>,
    stereo: Vec<f32>,
}

fn comments_of(revision: &MetadataRevision) -> Vec<(String, String)> {
    let per_track = revision.per_track.iter().flat_map(|t| &t.metadata.tags);
    revision
        .media
        .tags
        .iter()
        .chain(per_track)
        .filter_map(|tag| match &tag.raw.value {
            RawValue::String(value) => Some((tag.raw.key.clone(), value.as_ref().clone())),
            RawValue::StringList(values) => values
                .first()
                .map(|value| (tag.raw.key.clone(), value.clone())),
            _ => None,
        })
        .collect()
}

impl PcmDecoder {
    /// Starts reading `reader`. `mime` and `extension` help to tell what the stream is; either
    /// may be empty. `rate_for` says the rate the audio comes out at, given what the stream
    /// is. Blocks until the first part of the stream has been read.
    pub(crate) fn new<R: Read + Send + Sync + 'static>(
        reader: R,
        mime: Option<&str>,
        extension: Option<&str>,
        rate_for: impl FnOnce(SourceFormat) -> u32,
    ) -> Result<PcmDecoder, StreamError> {
        let stream =
            MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default());
        let mut hint = Hint::new();
        if let Some(mime) = mime {
            hint.mime_type(mime);
        }
        if let Some(extension) = extension {
            hint.with_extension(extension);
        }
        let mut format = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| protocol(format!("this stream is not one that can be decoded: {e}")))?;
        let (decoder, track_id, source) = open_track(format.as_ref())?;
        let comments = format
            .metadata()
            .current()
            .map(comments_of)
            .unwrap_or_default();
        let new_track =
            Some(TrackInfo::from_comments(&comments)).filter(|t| *t != TrackInfo::default());
        let out_rate = rate_for(source);
        let converter = converter_for(source.rate, out_rate)?;
        Ok(PcmDecoder {
            format,
            decoder,
            track_id,
            out_rate,
            source,
            converter,
            comments,
            new_track,
            scratch: Vec::new(),
            stereo: Vec::new(),
        })
    }

    /// What the station sends.
    pub(crate) fn source(&self) -> SourceFormat {
        self.source
    }

    /// The next block of audio, or `None` when the stream has ended.
    pub(crate) fn next_block(&mut self) -> Result<Option<Block>, StreamError> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                Err(SymphoniaError::ResetRequired) => {
                    // a chained Ogg stream: the next song is a new logical stream
                    let (decoder, track_id, source) = open_track(self.format.as_ref())?;
                    self.decoder = decoder;
                    self.track_id = track_id;
                    self.source = source;
                    self.converter = converter_for(source.rate, self.out_rate)?;
                    self.read_tags(true);
                    continue;
                }
                Err(SymphoniaError::IoError(_)) => return Ok(None),
                Err(error) => return Err(protocol(error)),
            };
            self.read_tags(false);
            if packet.track_id != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(decoded) => decoded,
                // a damaged packet is skipped
                Err(SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_)) => continue,
                Err(error) => return Err(protocol(error)),
            };
            let channels = decoded.spec().channels().count().max(1);
            self.scratch.clear();
            decoded.copy_to_vec_interleaved::<f32>(&mut self.scratch);
            self.stereo.clear();
            to_stereo(&self.scratch, channels, &mut self.stereo);
            let samples = match &mut self.converter {
                Some(converter) => {
                    let mut out = Vec::new();
                    converter.push(&self.stereo, &mut out)?;
                    out
                }
                None => self.stereo.clone(),
            };
            if samples.is_empty() {
                continue;
            }
            return Ok(Some(Block {
                samples,
                track: self.new_track.take(),
            }));
        }
    }

    /// Looks at what the stream has said about the song since the last packet.
    fn read_tags(&mut self, force: bool) {
        let mut metadata = self.format.metadata();
        if metadata.is_latest() && !force {
            return;
        }
        while !metadata.is_latest() {
            metadata.pop();
        }
        let Some(revision) = metadata.current() else {
            return;
        };
        let comments = comments_of(revision);
        if comments != self.comments {
            let track = TrackInfo::from_comments(&comments);
            self.comments = comments;
            self.new_track = Some(track);
        }
    }
}

fn converter_for(from: u32, to: u32) -> Result<Option<RateConverter>, StreamError> {
    if from == to {
        Ok(None)
    } else {
        RateConverter::new(from, to).map(Some)
    }
}

fn open_track(
    format: &dyn FormatReader,
) -> Result<(Box<dyn AudioDecoder>, u32, SourceFormat), StreamError> {
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| protocol("the stream has no audio"))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| protocol("the stream has no audio"))?;
    let rate = params
        .sample_rate
        .ok_or_else(|| protocol("the stream does not say its sample rate"))?;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| protocol(format!("this audio cannot be decoded: {e}")))?;
    Ok((
        decoder,
        track.id,
        SourceFormat {
            rate,
            bits: params.bits_per_sample,
        },
    ))
}

/// Two channels out of any number: mono is played on both sides, more than two keep the first
/// two.
fn to_stereo(input: &[f32], channels: usize, out: &mut Vec<f32>) {
    match channels {
        2 => out.extend_from_slice(input),
        1 => {
            for sample in input {
                out.push(*sample);
                out.push(*sample);
            }
        }
        n => {
            for frame in input.chunks_exact(n) {
                out.push(frame[0]);
                out.push(frame[1]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OGG_FLAC: &[u8] = include_bytes!("../../tests/fixtures/flac/tone440.oga");

    fn decode_all(rate: u32) -> (Vec<f32>, SourceFormat, Option<TrackInfo>) {
        let mut decoder =
            PcmDecoder::new(std::io::Cursor::new(OGG_FLAC), None, Some("oga"), |_| rate).unwrap();
        let source = decoder.source();
        let mut samples = Vec::new();
        let mut track = None;
        while let Some(block) = decoder.next_block().unwrap() {
            track = track.or(block.track);
            samples.extend(block.samples);
        }
        (samples, source, track)
    }

    #[test]
    fn a_stream_at_the_output_rate_is_decoded_as_it_is() {
        let (_, source, _) = decode_all(48_000);
        let (samples, _, _) = decode_all(source.rate);
        assert!(!samples.is_empty());
        assert_eq!(samples.len() % 2, 0, "whole frames");
        assert!(samples.iter().all(|s| s.abs() <= 1.0));
        assert!(samples.iter().any(|s| s.abs() > 0.01), "it is not silence");
    }

    #[test]
    fn a_stream_is_resampled_to_the_output_rate() {
        let (_, source, _) = decode_all(48_000);
        let (same, _, _) = decode_all(source.rate);
        let (up, _, _) = decode_all(source.rate * 2);
        // twice the rate, about twice the frames (the last partial chunk is not flushed)
        let ratio = up.len() as f64 / same.len() as f64;
        assert!((1.8..2.05).contains(&ratio), "{ratio}");
        assert!(up.iter().any(|s| s.abs() > 0.01));
    }

    const MP3: &[u8] = include_bytes!("../../tests/fixtures/audio/tone440.mp3");
    const AAC: &[u8] = include_bytes!("../../tests/fixtures/audio/tone440.aac");

    /// Everything a stream decodes to, at `rate`.
    fn decode_bytes(bytes: &'static [u8], mime: &str, rate: u32) -> (Vec<f32>, SourceFormat) {
        let mut decoder =
            PcmDecoder::new(std::io::Cursor::new(bytes), Some(mime), None, |_| rate).unwrap();
        let source = decoder.source();
        let mut samples = Vec::new();
        while let Some(block) = decoder.next_block().unwrap() {
            samples.extend(block.samples);
        }
        (samples, source)
    }

    #[test]
    fn an_mp3_station_is_decoded_and_brought_to_the_output_rate() {
        let (samples, source) = decode_bytes(MP3, "audio/mpeg", 192_000);
        assert_eq!(source.rate, 44_100);
        // 0.6 s at 192 kHz, stereo: a little less than that comes out (the last partial chunk
        // of the resampler is not flushed, and the encoder pads the start)
        let seconds = samples.len() as f64 / 2.0 / 192_000.0;
        assert!((0.3..0.7).contains(&seconds), "{seconds}");
        assert!(samples.iter().any(|s| s.abs() > 0.05), "it is not silence");
    }

    #[test]
    fn an_aac_station_is_decoded_and_brought_to_the_output_rate() {
        let (samples, source) = decode_bytes(AAC, "audio/aac", 192_000);
        assert_eq!(source.rate, 44_100);
        let seconds = samples.len() as f64 / 2.0 / 192_000.0;
        assert!((0.3..0.7).contains(&seconds), "{seconds}");
        assert!(samples.iter().any(|s| s.abs() > 0.05), "it is not silence");
    }

    #[test]
    fn the_same_station_at_its_own_rate_is_not_resampled() {
        let (own, source) = decode_bytes(MP3, "audio/mpeg", 44_100);
        assert_eq!(source.rate, 44_100);
        // about 0.6 s at 44.1 kHz: no frames were added or lost on the way
        let seconds = own.len() as f64 / 2.0 / 44_100.0;
        assert!((0.55..0.7).contains(&seconds), "{seconds}");
    }

    #[test]
    fn mono_is_played_on_both_sides_and_more_than_two_channels_are_cut_to_two() {
        let mut out = Vec::new();
        to_stereo(&[0.1, 0.2], 1, &mut out);
        assert_eq!(out, [0.1, 0.1, 0.2, 0.2]);
        let mut out = Vec::new();
        to_stereo(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 3, &mut out);
        assert_eq!(out, [1.0, 2.0, 4.0, 5.0]);
    }

    #[test]
    fn something_that_is_not_audio_is_an_error() {
        let result = PcmDecoder::new(std::io::Cursor::new(vec![0u8; 4096]), None, None, |_| {
            48_000
        });
        assert!(result.is_err());
    }

    /// Two songs sent one after the other on one connection (a chained Ogg stream): the second
    /// is read from its own start, and no audio of either is lost.
    #[test]
    fn a_chained_stream_goes_on_with_the_next_song() {
        let chained = [OGG_FLAC, OGG_FLAC].concat();
        let mut decoder =
            PcmDecoder::new(std::io::Cursor::new(chained), None, Some("oga"), |_| 48_000).unwrap();
        let mut frames = 0;
        while let Some(block) = decoder.next_block().unwrap() {
            frames += block.samples.len();
        }
        let (one, _, _) = decode_all(48_000);
        assert!(
            frames as f64 > one.len() as f64 * 1.8,
            "{frames} of {}",
            one.len()
        );
    }
}
