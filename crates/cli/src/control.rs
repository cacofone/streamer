//! Basic renderer controls: `pause`, `next`, `previous`, `seek`, `volume`, `mute` and `unmute`.

use std::io::Write;

use clap::Args;

use crate::discover::CliError;
use streamer_core::renderer::Renderer;

use crate::play::{DeviceArgs, fail, find_renderer};

#[derive(Debug, Clone, Args)]
pub struct ControlArgs {
    #[command(flatten)]
    pub device: DeviceArgs,
}

#[derive(Debug, Clone, Args)]
pub struct SeekArgs {
    /// Where to jump to: seconds (`90`) or `m:ss` or `h:mm:ss`
    #[arg(value_parser = parse_time)]
    pub position: u32,
    #[command(flatten)]
    pub device: DeviceArgs,
}

#[derive(Debug, Clone, Args)]
pub struct VolumeArgs {
    /// A level from 0 to 100, or a change such as `+5` or `-5`; without it the volume is shown
    #[arg(allow_hyphen_values = true, value_parser = parse_volume)]
    pub volume: Option<VolumeChange>,
    #[command(flatten)]
    pub device: DeviceArgs,
}

/// A new volume: a level, or a step up or down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeChange {
    Set(u8),
    Step(i16),
}

impl VolumeChange {
    /// The volume after the change, kept between 0 and 100.
    pub fn apply(self, current: u8) -> u8 {
        match self {
            VolumeChange::Set(level) => level,
            VolumeChange::Step(step) => {
                u8::try_from((i16::from(current) + step).clamp(0, 100)).unwrap_or(0)
            }
        }
    }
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
pub fn parse_time(text: &str) -> Result<u32, String> {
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

pub async fn pause<O: Write>(args: &ControlArgs, out: &mut O) -> Result<(), CliError> {
    renderer(&args.device, out)
        .await?
        .transport
        .pause()
        .await
        .map_err(|e| fail(format!("cannot pause: {e}")))?;
    writeln!(out, "Paused")?;
    Ok(())
}

pub async fn next<O: Write>(args: &ControlArgs, out: &mut O) -> Result<(), CliError> {
    renderer(&args.device, out)
        .await?
        .transport
        .next()
        .await
        .map_err(|e| fail(format!("cannot skip to the next track: {e}")))?;
    writeln!(out, "Next")?;
    Ok(())
}

pub async fn previous<O: Write>(args: &ControlArgs, out: &mut O) -> Result<(), CliError> {
    renderer(&args.device, out)
        .await?
        .transport
        .previous()
        .await
        .map_err(|e| fail(format!("cannot go to the previous track: {e}")))?;
    writeln!(out, "Previous")?;
    Ok(())
}

pub async fn seek<O: Write>(args: &SeekArgs, out: &mut O) -> Result<(), CliError> {
    renderer(&args.device, out)
        .await?
        .transport
        .seek(args.position)
        .await
        .map_err(|e| fail(format!("cannot seek (live streams cannot): {e}")))?;
    writeln!(
        out,
        "Jumped to {}",
        streamer_core::upnp::control::format_time(args.position)
    )?;
    Ok(())
}

pub async fn volume<O: Write>(args: &VolumeArgs, out: &mut O) -> Result<(), CliError> {
    let control = volume_control(renderer(&args.device, out).await?)?;
    let current = control
        .volume()
        .await
        .map_err(|e| fail(format!("cannot read the volume: {e}")))?;
    let Some(change) = args.volume else {
        writeln!(out, "Volume: {current}")?;
        return Ok(());
    };
    let target = change.apply(current);
    control
        .set_volume(target)
        .await
        .map_err(|e| fail(format!("cannot set the volume: {e}")))?;
    writeln!(out, "Volume: {target}")?;
    Ok(())
}

pub async fn mute<O: Write>(args: &ControlArgs, muted: bool, out: &mut O) -> Result<(), CliError> {
    let control = volume_control(renderer(&args.device, out).await?)?;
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

    #[test]
    fn steps_stay_in_range() {
        assert_eq!(VolumeChange::Step(5).apply(98), 100);
        assert_eq!(VolumeChange::Step(-5).apply(3), 0);
        assert_eq!(VolumeChange::Set(30).apply(80), 30);
    }
}
