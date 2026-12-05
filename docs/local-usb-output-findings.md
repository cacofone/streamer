# Local USB output: research and measurements

This page records what was found while deciding how to add a "this computer" output to Cacofone Streamer (bit-perfect USB audio on Linux first, an Android app later). It is a record of facts, with their sources, and of what was measured on real hardware. Nothing described here as a plan has been built yet.

Every statement says how it is known: **measured** (done here, on this machine or network), **documented** (a manufacturer or standard says so) or **reported** (forum posts or trade press, not checked). Dates are 2026-12-04 and 2026-12-05.

## 1. The goal

Play the lossless radio stations of the playlist through a pair of Bowers & Wilkins Px7 S3 headphones connected by USB-C, without anything in between changing the samples. Bluetooth cannot do this, and the DLNA relay only reaches network speakers. Later, the same core should be usable in an Android app.

## 2. What a USB headphone receives

- A USB headphone or DAC is a USB audio device. It takes **PCM** samples, never FLAC. Whatever plays a FLAC stream decodes it first (documented, and consistent with every source found).
- A headphone declares which formats it takes: bit depth, sample rates and channel counts. A request outside that list has to be refused or converted. Whether a given pair of USB headphones supports "FLAC" is therefore the wrong question; the right one is which rates and bit depths it declares.
- Some USB-C headphones use analog audio over USB-C (Audio Accessory Mode), which is limited to 16-bit stereo at 44.1 kHz and has no DAC to feed. That is not the case for the Px7 S3 (section 7).

## 3. Where the industry is going: FLAC on the wire, PCM at the end

Reported (trade press, not market data):

| Service or product | Format |
|---|---|
| Tidal | FLAC (it replaced MQA with FLAC) |
| Qobuz | FLAC up to 24-bit/192 kHz (also offers other formats for downloads) |
| Amazon Music | FLAC up to 24-bit/192 kHz |
| Spotify lossless | FLAC, 24-bit/44.1 kHz |
| Apple Music | ALAC, 16-bit/44.1 kHz up to 24-bit/192 kHz |
| Roon | its own RAAT protocol, raw PCM, not UPnP or DLNA; the Roon server decodes before sending |

Conclusion: FLAC (and ALAC for Apple) is the common way to carry lossless music over the network. PCM is what the DAC finally receives. No source showed WAV or LPCM growing as a transport. No market-share data was found, and nothing on whether DLNA is declining.

## 4. What the network speakers accept (measured)

Read from each device's `GetProtocolInfo` (its list of accepted formats):

**Marantz MODEL M1** (firmware Aios 5.0V), all 19 entries:
- lossy: `audio/mpeg`, `audio/mp3`, `audio/aac`, `audio/m4a`, `audio/x-ms-wma`, `audio/vnd.dlna.adts`
- raw PCM: `audio/L16` only at `rate=44100` or `rate=48000`, `channels=1` or `2`
- `audio/wav` with no restriction stated
- `audio/flac` with no restriction stated
- DSD: `audio/dsd`, `audio/dsf`, `audio/dff` and their `x-` variants

**WiiM Mini** (20 entries): `audio/wav` and `audio/x-wav` only with the DLNA profile `LPCM`, `audio/flac`, `audio/ogg` (so it takes Ogg directly), AAC, MP3, AC3, APE, M4A, WMA.

Documented: Marantz states for the M1 that WAV, ALAC and FLAC play up to **24-bit/192 kHz**, and DSD at 2.8 and 5.6 MHz, from a network share or USB. Denon's HEOS manual gives the same ceiling for the platform. These specifications are about files; none of them describes an endless live stream sent over DLNA.

What this means:
- `audio/L16` is 16-bit by definition (RFC 2586 and RFC 3551). `audio/L24` exists (RFC 3190), but neither speaker lists it. Raw hi-res PCM therefore cannot go out as `audio/L16`.
- Hi-res PCM can go out as `audio/wav` on the Marantz (listed without limits, and documented up to 24/192). **Not tested**: whether the M1 plays a live WAV with an open-ended length in its header.
- The WiiM's WAV entry carries the `LPCM` profile. What that permits was not confirmed; DLNA's own guidelines were not found.
- FLAC is listed without limits on both speakers and works on both today.
- An early theory that the Marantz cannot play 96 kHz FLAC was wrong: the same station played the day before, and the actual cause of that failure was the speaker waking from standby (section 10).

## 5. Decoding costs almost nothing (measured)

Symphonia 0.6.1 decoding Ogg FLAC and converting it to interleaved 32-bit samples (what an output needs), three runs each, on a Ryzen 7 PRO 4750U laptop (2020):

| Station quality | CPU as a share of one core, at real-time playback |
|---|---|
| 16-bit/44.1 kHz | about 0.1% |
| 24-bit/48 kHz | 0.15% |
| 24-bit/96 kHz | 0.24% |
| 24-bit/192 kHz | 0.5% to 0.55% |

ffmpeg needed about 1.4% for the same 24/192 stream. Slower hardware was not measured (a small ARM board might be several times slower; still a few percent). **The FLAC encoding step that a unified DLNA path would need was not measured.**

## 6. The decoder: Symphonia

Measured from crates.io and GitHub on 2026-12-04:

| | claxon | symphonia |
|---|---|---|
| last release | 0.4.3, August 2020 | 0.6.1, August 2026 (three releases in 2026) |
| last code change | October 2022 | December 2026, every few days |
| maintainers | essentially one | 56 contributors |
| downloads, last 90 days | 1.9 million | 12.9 million |
| license | Apache-2.0 | MPL-2.0 |
| scope | plain FLAC only | many formats |

**Decision: Symphonia 0.6.1, features `flac` and `ogg` only.**
- 14 crates in all: 6 Symphonia crates (about 305 KiB compressed, about 33,700 lines of Rust) and 8 others. Six of those 8 are already in `Cargo.lock`; only `num-complex` and `regex-lite` are new. All are MIT or Apache-2.0. About 0.8 MB is added to a binary. The default features would pull in 30 crates.
- MPL-2.0 permits packaging, distribution and sale as part of another project, including on app stores; the obligations are to keep the notices, share any modified MPL files, and tell recipients where the source is. It needs `MPL-2.0` added to `deny.toml` and a notices file. (Not legal advice.)
- Tested on the repository's fixtures and on real recordings of Riverside Radio (chained, 24-bit/48 kHz) and Radio Calico: tags are read, each new song in a chained stream returns `ResetRequired` with a new track, a non-seekable source works, and the sample counts match ffmpeg (199.8 s and 229 s). Its packets are exactly the raw FLAC frames (4,930 bytes equal to ffmpeg's plain FLAC) and `extra_data` is the 34-byte STREAMINFO.
- **Not tested:** Symphonia against a live station connection (only recordings), and a stream that joins in the middle of a page.

## 7. Hardware measured: the Px7 S3 on this machine

ALSA card 3 `USB`, device `hw:CARD=USB,DEV=0`, USB id 19b5:0041, "full speed" (12 Mbit/s). Declared playback modes (`/proc/asound/card3/stream0`):

| Mode | Format | Sample rates |
|---|---|---|
| alternate setting 1 | S16_LE, stereo | 48, 44.1, 32, 22.05, 16, 8 kHz |
| alternate setting 2 | S24_3LE (3-byte packing), stereo | **96 and 48 kHz only** |

There is no 24-bit at 44.1 kHz and nothing at 88.2 or 192 kHz. 16-bit audio at 96 kHz can ride in the 24-bit mode with zero padding without loss.

**Tests with ffmpeg straight to `hw:`** (so nothing resamples silently):

| Test | Station | Result of `hw_params` |
|---|---|---|
| 16-bit/44.1 kHz | Zappa Streams | S16_LE, 44100, period 87, buffer 88200 |
| 24-bit/48 kHz | Radio Calico | S24_3LE, 48000, period 94, buffer 96000 |
| 24-bit/96 kHz | Radio Club 80 \| Rock | S24_3LE, 96000, period 128, buffer 131072 |
| 24-bit/44.1 kHz | SECTOR \| Space | refused by `hw:` ("Conversion failed"); the ALSA text was not captured |

Findings:
- The device behaves exactly as it declares and `hw:` never converts behind our back, so a refusal can be detected and a fallback chosen.
- The driver limits the buffer by bytes (131072 frames at 96 kHz against 96000 at 48 kHz), so the player must request sizes and read back what was granted.
- 24-bit audio is 3 bytes per sample (S24_3LE), not the more common 4-byte layout.
- **Hardware volume:** the headphones expose an ALSA mixer control `PCM` (playback, 0 to 15, was at 8, which is −21 dB). The player can therefore set the volume on the device and keep the samples untouched. It has only 16 steps.

**Coverage of the 120-station playlist** (from each station's recorded format):

| Format | Stations | Plays as it is |
|---|---|---|
| 16-bit/44.1 kHz | 56 | yes |
| 16-bit/48 kHz | 24 | yes |
| 24-bit/48 kHz | 21 | yes |
| 24-bit/96 kHz | 3 | yes |
| 24-bit/44.1 kHz | 9 | no |
| 24-bit/192 kHz | 5 | no |
| 16-bit/192 kHz | 1 | no |
| 16-bit/88.2 kHz | 1 | no |

104 of 120 stations (87%) play bit-perfect. The 16 that need a fallback are: SECTOR Space, Geny, Next, Indigo and Zed, PureClassix, Pure Lounge Radio, TrancePulse and City Radio (24-bit/44.1 kHz); Radio Club 80 Trance, Retro, Ballads and Classics, and Munich Vinyl Radio (24-bit/192 kHz); Easy Radio (16-bit/192 kHz); Mais Extra HD (16-bit/88.2 kHz). Fallbacks are either a lower depth at the same rate, or a rate conversion (192 to 96 kHz and 88.2 to 44.1 kHz are exact 2:1 steps). None is bit-perfect, so the player should say when one is used.

## 8. Dropouts on a live stream (measured, cause not yet confirmed)

- Playing the 16-bit fallback of SECTOR | Space straight from the network gave **short dropouts**; the other three tests played cleanly.
- Measured on that stream with nothing playing: the server delivered between **32 and 495 KB per second** during 17 consecutive seconds (a 24-bit/44.1 kHz FLAC stream needs about 150 to 230 KB/s), and decoding ran at 0.93 to 0.97 times real time. The audio itself decoded without errors.
- ffmpeg writes to the device the moment data arrives and keeps no cushion, so any stall is an underrun. The likely cause is therefore the network, not the 16-bit mode. **To be confirmed**: record the stream to a file, then play the file in the same mode. If that is clean, the cause is the network.
- Consequence for the design: the player must fill its buffer (the same 5-second start delay as the relay) before opening the device, and when the buffer runs dry anyway it should pause and refill (one clear gap) instead of dropping out repeatedly.

## 9. Android (documented)

- Android 14 and later can give an app bit-perfect USB output: `AudioManager.setPreferredMixerAttributes` with `AudioMixerAttributes` and `MIXER_BEHAVIOR_BIT_PERFECT`, which skips mixing, volume and effects. It is optional for phone makers and needs the AIDL audio HAL, so it depends on the device (`getSupportedMixerAttributes` shows what is offered).
- The fallback is a direct USB audio class driver over Android's USB host API (roughly 1,500 to 2,000 lines).
- Android's own host-side USB audio is narrower than the standard (a subset of UAC1, with default rates up to 48 kHz).
- An Android app would be a separate Kotlin project over the Rust core (via `cargo-ndk` and a thin bridge); the ratatui interface is not reused. The core must be made portable first: config and playlist paths passed in, TLS certificate roots from the platform (the current setup reads native root files), nothing from `/proc` or ALSA outside the Linux-only code, and discovery behind a trait.

## 10. Other findings that affect the plan

- **The Marantz in standby** answers on the network a few seconds before its player is ready (the user heard the relay click). The automatic start of the last station failed for that reason on its first try; the fix (retry up to three times, five seconds apart) shipped on 2026-12-05. Its log signature: a connection that the speaker closes 0.7 seconds after the first data, and about ten seconds of an empty or `TRANSITIONING` state before it gives up.
- **It happened again on a manual start** (measured, same day): after about 25 minutes without playing, a manual start of Radio Club 80 | Retro failed with the same signature, and the same station started fine 90 seconds later. The retry only covered the automatic start, so it did not help. Radio Club 80 | Retro is 24-bit/192 kHz and had played at 09:37 and played again at 10:17, so the sample rate is not the cause (HEOS documents up to 24-bit/192 kHz). A manual start is now tried once more after 3 seconds when the renderer took the stream and stayed stopped, and the screen says it is trying again. Any other failure is still reported at once.
- **The buffer cushion collapses after a song hand-off** (measured, **not fixed**). Before the first hand-off the relay held 3.0 s with 2.0 s sent ahead (about 5 s). After it, 0.94 s held; after the second, about 0.06 s held and 0.02 s ahead, and the relay then reported "the buffer ran empty" every 85 ms (15,479 lines, 30 minutes). The relay's pacer assumes that an empty buffer means the renderer has played everything it was sent, which is wrong when a station is delivered in real time: the buffer empties at every frame while the renderer still holds seconds of audio. Consequences: the Buffer meter reads near 0% after the hand-off although the audio may be fine, and a real stall would find little cushion. The log message is now limited to once per 10 seconds; the accounting itself still needs fixing (carry the pacer over from the old connection to the one that takes over, and do not treat an empty buffer as a drained renderer).
- **"The next song did not come"** appeared 5 times in that hour: the speaker asked for the next address, the relay waited 40 seconds for the boundary and then answered 503. The hand-off worked 4 times. Not yet investigated.
- **Streams that are only silence.** Ipe (BR), Sanctuary | Electronica and Jamulus Live passed the format check but sent digital silence (−91 dB, about 200 bytes per second). They were removed. The `check` command only reads the stream's format, so it cannot see this; a sound-level check (a few seconds of real audio above a threshold) would catch it.
- **Radio Paradise** answers HTTP 403 after many requests in a row. That is a rate limit, and four entries had been marked "refused" because of it.
- The 56 stations added on 2026-12-05 were each checked for real audio (54 of the original 59 candidates carried real audio; five looked silent, of which two were fine on a second look and three were removed).

## 11. Decisions and open questions

Decided:
- Decoder: Symphonia 0.6.1 (`flac`, `ogg`).
- Output seam: the player writes samples into a ring buffer counted in seconds; backends (ALSA now, Android, CoreAudio and WASAPI later) read from it. Device discovery sits behind a trait. Nothing in the player touches ALSA types.
- The existing DLNA relay and rewrapper stay as they are for now. Moving the relay onto Symphonia would remove only about 250 to 350 net lines.
- Resume of a live stream drops the buffer and rebuffers from live.
- ALSA through the `alsa` crate on Linux only (`libasound2-dev` is not installed on the author's machine and the CI needs the same step).
- FLAC, not raw PCM, as the format for DLNA speakers, unless a speaker cannot play FLAC. PCM goes only to USB (the same samples, but little-endian and in the device's own packing).

Open:
1. Clock drift between a live station and the DAC: drop or repeat a sample now and then, or let the buffer underrun and refill.
2. Volume: use the device's `PCM` mixer control (16 steps, keeps bit-perfect) as the default.
3. Fallback for the 16 stations the headphones cannot take as they are, and which of the two (lower depth at 44.1 kHz, or 24-bit resampled to 48 kHz) sounds better. Not yet listened to on a recording.
4. Whether the Marantz plays a live 24-bit WAV (needed only if a raw-PCM output for DLNA is wanted).
5. What FLAC encoding costs, if the relay and the local player are ever unified.
6. The exact ALSA error text for a refused mode, so that the player can recognise it.

## 12. Scope estimate for the Linux USB player

About 9 new files and 2,000 new lines (about 1,300 of code and 700 of tests), about 10 existing files changed (about 400 to 600 lines touched), two new dependencies (`symphonia`, `alsa`). Four to six rounds of work with two or three short hardware tests. A throwaway spike (`streamer play --usb` piping PCM to `aplay`, about 150 lines) was offered as a cheaper first step and is not needed now that ffmpeg has answered the same questions.

## 13. Commands used to test the headphones

```sh
cat /proc/asound/cards
for f in /proc/asound/card*/stream0; do echo "== $f"; cat "$f"; done
aplay -l
amixer -c 3 scontents

# 16-bit / 44.1 kHz
ffmpeg -i https://streams.norbert.de/zappa.flac -vn -ar 44100 -ac 2 -c:a pcm_s16le -f alsa hw:CARD=USB,DEV=0
# 24-bit / 48 kHz
ffmpeg -i https://radio3.radio-calico.com:8443/calico -vn -ar 48000 -ac 2 -c:a pcm_s24le -f alsa hw:CARD=USB,DEV=0
# 24-bit / 96 kHz
ffmpeg -i http://stream.radioclub80.cl:9040/live.flac -vn -ar 96000 -ac 2 -c:a pcm_s24le -f alsa hw:CARD=USB,DEV=0
# 24-bit / 44.1 kHz (refused)
ffmpeg -t 10 -i http://89.223.45.5:8000/space-flac -vn -ar 44100 -ac 2 -c:a pcm_s24le -f alsa hw:CARD=USB,DEV=0

# while playing, to see what the device really opened
cat /proc/asound/card3/pcm0p/sub0/hw_params
```

## Sources

- Marantz MODEL M1: [product page](https://marantz.com/product/amplifiers/model-m1/300836.html), [manual](https://manuals.marantz.com/MODELM1/ALL/EN/pdf/MODELM1_ALL_EN.pdf)
- HEOS formats: [Denon: supported file types and codecs](https://manuals.denon.com/HEOSSW/ALL/EN/OKNRSYyqodrnii.php), [Sound & Vision](https://www.soundandvision.com/node/115040)
- Bowers & Wilkins Px7 S3: [product page](https://www.bowerswilkins.com/en-us/product/over-ear-headphones/px7-s3/301020-66-00-308.html), [What Hi-Fi review](https://www.whathifi.com/headphones/bowers-and-wilkins-px7-s3)
- Streaming services: [What Hi-Fi comparison](https://www.whathifi.com/advice/hi-res-music-streaming-services-compared), [SoundGuys: Tidal vs Qobuz](https://www.soundguys.com/tidal-vs-qobuz-140740/)
- Roon: [RAAT](https://help.roonlabs.com/portal/en/kb/articles/raat), [RAAT versus DLNA and UPnP](https://community.roonlabs.com/t/roon-raat-architecture-and-protocol-vs-dlna-upnp-av/8542.md)
- Media types: [audio/L16](https://www.iana.org/assignments/media-types/audio/L16), [audio/L24](https://iana.org/assignments/media-types/audio/L24), [RFC 3190](https://www.rfc-editor.org/rfc/rfc3190.html)
- USB audio: [Android USB digital audio](https://source.android.com/docs/core/audio/usb), [Android USB headset spec](https://source.android.com/docs/core/interaction/accessories/headset/usb-headset-spec), [SoundGuys: USB audio explained](https://soundguys.com/usb-audio-explained-18563)
- Android bit-perfect: [Android audio playback guide](https://developer.android.com/media/platform/improve-audio-playback), [AOSP preferred mixer attributes](https://source.android.com/docs/core/audio/preferred-mixer-attr), [AudioMixerAttributes](https://developer.android.com/reference/android/media/AudioMixerAttributes)
- Decoders: [claxon](https://crates.io/crates/claxon), [symphonia](https://crates.io/crates/symphonia), [Symphonia repository](https://github.com/pdeljanov/Symphonia)
