//! Basic renderer controls: `pause`, `next`, `previous`, `seek`, `volume`, `mute` and `unmute`.

use std::io::Write;

use clap::Args;

use crate::discover::CliError;
use streamer_core::renderer::Renderer;
use streamer_core::upnp::VolumeChange;

use crate::play::{DeviceArgs, fail, find_renderer};

#[derive(Debug, Clone, Args)]
pub(crate) struct ControlArgs {
    #[command(flatten)]
    pub device: DeviceArgs,
}

#[derive(Debug, Clone, Args)]
pub(crate) struct SeekArgs {
    /// Where to jump to: seconds (`90`) or `m:ss` or `h:mm:ss`
    #[arg(value_parser = parse_time)]
    pub position: u32,
    #[command(flatten)]
    pub device: DeviceArgs,
}

#[derive(Debug, Clone, Args)]
pub(crate) struct VolumeArgs {
    /// A level from 0 to 100, or a change such as `+5` or `-5`; without it the volume is shown
    #[arg(allow_hyphen_values = true, value_parser = parse_volume)]
    pub volume: Option<VolumeChange>,
    #[command(flatten)]
    pub device: DeviceArgs,
}

fn parse_volume(text: &str) -> Result<VolumeChange, String> {
    let text = text.trim();
    let number = |t: &str| {
        t.parse::<u16>()
            .map_err(|_| format!("\"{text}\" is not a volume (use 0-100, +N or -N)"))
    };
    if let Some(step) = text.strip_prefix('+') {
        Ok(VolumeChange::Step(
            i16::try_from(number(step)?.min(100)).unwrap_or(100),
        ))
    } else if let Some(step) = text.strip_prefix('-') {
        Ok(VolumeChange::Step(
            -i16::try_from(number(step)?.min(100)).unwrap_or(100),
        ))
    } else {
        let level = number(text)?;
        if level > 100 {
            return Err("the volume is at most 100".to_string());
        }
        Ok(VolumeChange::Set(u8::try_from(level).unwrap_or(100)))
    }
}

/// Reads `90`, `1:30` or `1:02:05` as seconds.
pub(crate) fn parse_time(text: &str) -> Result<u32, String> {
    let bad = || format!("\"{text}\" is not a time (use seconds, m:ss or h:mm:ss)");
    let mut seconds: u32 = 0;
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.len() > 3 {
        return Err(bad());
    }
    for part in &parts {
        let value: u32 = part.parse().map_err(|_| bad())?;
        seconds = seconds
            .checked_mul(60)
            .and_then(|s| s.checked_add(value))
            .ok_or_else(bad)?;
    }
    Ok(seconds)
}

async fn renderer<O: Write>(device: &DeviceArgs, out: &mut O) -> Result<Renderer, CliError> {
    find_renderer(device, out).await
}

pub(crate) async fn pause<O: Write>(args: &ControlArgs, out: &mut O) -> Result<(), CliError> {
    pause_on(&renderer(&args.device, out).await?, out).await
}

async fn pause_on<O: Write>(renderer: &Renderer, out: &mut O) -> Result<(), CliError> {
    renderer
        .transport
        .pause()
        .await
        .map_err(|e| fail(format!("cannot pause: {e}")))?;
    writeln!(out, "Paused")?;
    Ok(())
}

pub(crate) async fn next<O: Write>(args: &ControlArgs, out: &mut O) -> Result<(), CliError> {
    next_on(&renderer(&args.device, out).await?, out).await
}

async fn next_on<O: Write>(renderer: &Renderer, out: &mut O) -> Result<(), CliError> {
    renderer
        .transport
        .next()
        .await
        .map_err(|e| fail(format!("cannot skip to the next track: {e}")))?;
    writeln!(out, "Next")?;
    Ok(())
}

pub(crate) async fn previous<O: Write>(args: &ControlArgs, out: &mut O) -> Result<(), CliError> {
    previous_on(&renderer(&args.device, out).await?, out).await
}

async fn previous_on<O: Write>(renderer: &Renderer, out: &mut O) -> Result<(), CliError> {
    renderer
        .transport
        .previous()
        .await
        .map_err(|e| fail(format!("cannot go to the previous track: {e}")))?;
    writeln!(out, "Previous")?;
    Ok(())
}

pub(crate) async fn seek<O: Write>(args: &SeekArgs, out: &mut O) -> Result<(), CliError> {
    seek_on(&renderer(&args.device, out).await?, args.position, out).await
}

async fn seek_on<O: Write>(
    renderer: &Renderer,
    position: u32,
    out: &mut O,
) -> Result<(), CliError> {
    renderer
        .transport
        .seek(position)
        .await
        .map_err(|e| fail(format!("cannot seek (live streams cannot): {e}")))?;
    writeln!(
        out,
        "Jumped to {}",
        streamer_core::upnp::control::format_time(position)
    )?;
    Ok(())
}

pub(crate) async fn volume<O: Write>(args: &VolumeArgs, out: &mut O) -> Result<(), CliError> {
    volume_on(renderer(&args.device, out).await?, args.volume, out).await
}

async fn volume_on<O: Write>(
    renderer: Renderer,
    change: Option<VolumeChange>,
    out: &mut O,
) -> Result<(), CliError> {
    let control = volume_control(renderer)?;
    let Some(change) = change else {
        let current = control
            .volume()
            .await
            .map_err(|e| fail(format!("cannot read the volume: {e}")))?;
        writeln!(out, "Volume: {current}")?;
        return Ok(());
    };
    let target = control
        .change_volume(change)
        .await
        .map_err(|e| fail(format!("cannot change the volume: {e}")))?;
    writeln!(out, "Volume: {target}")?;
    Ok(())
}

pub(crate) async fn mute<O: Write>(
    args: &ControlArgs,
    muted: bool,
    out: &mut O,
) -> Result<(), CliError> {
    mute_on(renderer(&args.device, out).await?, muted, out).await
}

async fn mute_on<O: Write>(renderer: Renderer, muted: bool, out: &mut O) -> Result<(), CliError> {
    let control = volume_control(renderer)?;
    control
        .set_muted(muted)
        .await
        .map_err(|e| fail(format!("cannot change mute: {e}")))?;
    writeln!(out, "{}", if muted { "Muted" } else { "Unmuted" })?;
    Ok(())
}

fn volume_control(renderer: Renderer) -> Result<streamer_core::upnp::RenderingControl, CliError> {
    renderer
        .volume
        .ok_or_else(|| fail("this renderer has no volume control"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(parse_time("90"), Ok(90));
        assert_eq!(parse_time("1:30"), Ok(90));
        assert_eq!(parse_time("1:02:05"), Ok(3725));
        assert!(parse_time("1:2:3:4").is_err());
        assert!(parse_time("abc").is_err());
        assert!(parse_time("-5").is_err());
    }

    #[test]
    fn volumes() {
        assert_eq!(parse_volume("40"), Ok(VolumeChange::Set(40)));
        assert_eq!(parse_volume("+5"), Ok(VolumeChange::Step(5)));
        assert_eq!(parse_volume("-5"), Ok(VolumeChange::Step(-5)));
        assert!(parse_volume("101").is_err());
        assert!(parse_volume("loud").is_err());
    }

    use std::sync::{Arc, Mutex};
    use streamer_core::upnp::{AvTransport, LocalAnswer, LocalControl, RenderingControl};

    /// A speaker in this process: it keeps a volume and a mute, and answers `Fault` to what it
    /// is told to refuse.
    #[derive(Debug, Default)]
    struct Speaker {
        volume: Mutex<u8>,
        refuses: bool,
        calls: Mutex<Vec<String>>,
    }

    impl LocalControl for Speaker {
        fn action<'a>(&'a self, name: &'a str, arguments: &'a str) -> LocalAnswer<'a> {
            Box::pin(async move {
                self.calls.lock().unwrap().push(name.to_string());
                if self.refuses {
                    return Err(streamer_core::upnp::ControlError::Fault {
                        code: 501,
                        description: "Action Failed".into(),
                    });
                }
                let reply = |inner: &str| {
                    Ok(format!(
                        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:R xmlns:u=\"x\">{inner}</u:R></s:Body></s:Envelope>"
                    )
                    .into_bytes())
                };
                match name {
                    "GetVolume" => reply(&format!(
                        "<CurrentVolume>{}</CurrentVolume>",
                        self.volume.lock().unwrap()
                    )),
                    "SetVolume" => {
                        let start = arguments.find("<DesiredVolume>").unwrap() + 15;
                        let end = arguments.find("</DesiredVolume>").unwrap();
                        *self.volume.lock().unwrap() = arguments[start..end].parse().unwrap();
                        reply("")
                    }
                    _ => reply(""),
                }
            })
        }
    }

    fn speaker(refuses: bool, volume: u8) -> (Renderer, Arc<Speaker>) {
        let speaker = Arc::new(Speaker {
            volume: Mutex::new(volume),
            refuses,
            ..Speaker::default()
        });
        let handler: Arc<dyn LocalControl> = speaker.clone();
        let renderer = Renderer {
            name: "Kitchen".to_string(),
            model: None,
            uuid: "u1".to_string(),
            address: "127.0.0.1".to_string(),
            location: String::new(),
            transport: AvTransport::local(Arc::clone(&handler)),
            volume: Some(RenderingControl::local(handler)),
            connection: None,
            local: None,
        };
        (renderer, speaker)
    }

    #[tokio::test]
    async fn the_controls_tell_what_they_did() {
        let (renderer, speaker) = speaker(false, 20);
        let mut out = Vec::new();
        pause_on(&renderer, &mut out).await.unwrap();
        next_on(&renderer, &mut out).await.unwrap();
        previous_on(&renderer, &mut out).await.unwrap();
        seek_on(&renderer, 90, &mut out).await.unwrap();
        volume_on(renderer.clone(), None, &mut out).await.unwrap();
        volume_on(renderer.clone(), Some(VolumeChange::Step(5)), &mut out)
            .await
            .unwrap();
        mute_on(renderer.clone(), true, &mut out).await.unwrap();
        mute_on(renderer, false, &mut out).await.unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Paused\nNext\nPrevious\nJumped to 0:01:30\nVolume: 20\nVolume: 25\nMuted\nUnmuted\n"
        );
        assert_eq!(*speaker.volume.lock().unwrap(), 25);
    }

    #[tokio::test]
    async fn a_refusal_is_told_with_what_was_tried() {
        let (renderer, _) = speaker(true, 0);
        let mut out = Vec::new();
        for (error, what) in [
            (pause_on(&renderer, &mut out).await, "cannot pause"),
            (
                next_on(&renderer, &mut out).await,
                "cannot skip to the next track",
            ),
            (
                previous_on(&renderer, &mut out).await,
                "cannot go to the previous track",
            ),
            (seek_on(&renderer, 5, &mut out).await, "cannot seek"),
            (
                volume_on(renderer.clone(), None, &mut out).await,
                "cannot read the volume",
            ),
            (
                volume_on(renderer.clone(), Some(VolumeChange::Set(5)), &mut out).await,
                "cannot change the volume",
            ),
            (
                mute_on(renderer, true, &mut out).await,
                "cannot change mute",
            ),
        ] {
            assert!(error.unwrap_err().to_string().contains(what), "{what}");
        }
    }

    #[tokio::test]
    async fn a_renderer_without_volume_control_says_so() {
        let (mut renderer, _) = speaker(false, 0);
        renderer.volume = None;
        let mut out = Vec::new();
        let error = mute_on(renderer, true, &mut out).await.unwrap_err();
        assert!(error.to_string().contains("no volume control"));
    }
}
