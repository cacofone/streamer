//! Command line interface of Cacofone Streamer.

mod check;
mod control;
mod discover;
mod output;
mod play;
#[cfg(test)]
mod testing;

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use streamer_core::ssdp::SsdpError;
use streamer_core::ssdp::discovery::Tuning;
use tracing::Level;

use discover::{CliError, DiscoverArgs};

/// Plays music from your home media server to speakers on your network.
#[derive(Debug, Parser)]
#[command(name = "streamer", version, about)]
struct Cli {
    /// Show more detail on stderr (-v for info, -vv for debug, -vvv for trace)
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Find media servers and renderers on the local network
    Discover(DiscoverArgs),
    /// List the radio stations of the playlist
    Stations(play::PlaylistArgs),
    /// Play a radio station on a renderer
    Play(play::PlayArgs),
    /// Stop playback on a renderer
    Stop(play::StopArgs),
    /// Show what a renderer is playing
    Status(play::StatusArgs),
    /// Look at the real streams of the stations: container, quality, bitrate
    Check(check::CheckArgs),
    /// Pause playback on a renderer
    Pause(control::ControlArgs),
    /// Skip to the next track on a renderer
    Next(control::ControlArgs),
    /// Go back to the previous track on a renderer
    Previous(control::ControlArgs),
    /// Jump to a position in the current track
    Seek(control::SeekArgs),
    /// Show or change the volume of a renderer
    Volume(control::VolumeArgs),
    /// Mute a renderer
    Mute(control::ControlArgs),
    /// Unmute a renderer
    Unmute(control::ControlArgs),
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    init_tracing(cli.verbose);

    let result = match cli.command {
        Command::Discover(args) => {
            let stop = async {
                // if the signal handler cannot be installed, just never stop early
                if tokio::signal::ctrl_c().await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            discover::run(
                &args,
                Tuning::default(),
                &mut io::stdout(),
                &mut io::stderr(),
                stop,
            )
            .await
        }
        Command::Stations(args) => play::stations(&args, &mut io::stdout()),
        Command::Play(args) => play::play(&args, &mut io::stdout()).await,
        Command::Stop(args) => play::stop(&args, &mut io::stdout()).await,
        Command::Check(args) => check::run(&args, &mut io::stdout(), &mut io::stderr()).await,
        Command::Pause(args) => control::pause(&args, &mut io::stdout()).await,
        Command::Next(args) => control::next(&args, &mut io::stdout()).await,
        Command::Previous(args) => control::previous(&args, &mut io::stdout()).await,
        Command::Seek(args) => control::seek(&args, &mut io::stdout()).await,
        Command::Volume(args) => control::volume(&args, &mut io::stdout()).await,
        Command::Mute(args) => control::mute(&args, true, &mut io::stdout()).await,
        Command::Unmute(args) => control::mute(&args, false, &mut io::stdout()).await,
        Command::Status(args) => play::status(&args, &mut io::stdout(), &mut io::stderr()).await,
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        // the reader went away (for example `| head`): not an error
        Err(CliError::Io(error)) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            let mut stderr = io::stderr();
            let _ = writeln!(stderr, "error: {error}");
            if let CliError::Discovery(SsdpError::NoUsableInterface) = error {
                let _ = writeln!(
                    stderr,
                    "hint: check your network connection, or name an interface with --interface"
                );
            }
            ExitCode::FAILURE
        }
    }
}

fn init_tracing(verbose: u8) {
    let level = match verbose {
        0 => Level::WARN,
        1 => Level::INFO,
        2 => Level::DEBUG,
        _ => Level::TRACE,
    };
    // logs go to stderr so that stdout stays clean for scripts
    let _ = tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(io::stderr)
        .with_target(false)
        .try_init();
}
