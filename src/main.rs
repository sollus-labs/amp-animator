use std::{path::PathBuf, process::Command, time::Duration};

use amp_animator::{
    orb::{Orb, OrbConfig},
    ui,
};
use anyhow::{Context as _, Result};
use clap::Parser;
use crossterm::terminal;

/// Live-rendered terminal orb animation with fastfetch sidecar.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Cli {
    /// Orb grid width in character cells. Ignored in screensaver mode.
    #[arg(long, default_value_t = 30)]
    width: u16,

    /// Orb grid height in character cells. Ignored in screensaver mode.
    #[arg(long, default_value_t = 15)]
    height: u16,

    /// Noise scale — larger values produce bigger, smoother blobs.
    #[arg(long, default_value_t = 12.0)]
    scale: f32,

    /// Time multiplier on the noise y-axis (Amp agent mode: 1.0, rush: 2.5).
    #[arg(long, default_value_t = 0.5)]
    speed: f32,

    /// Deterministic seed for the simplex field.
    #[arg(long, default_value_t = 1337)]
    seed: u32,

    /// 1-indexed column where the fastfetch block begins.
    #[arg(long, default_value_t = 36)]
    info_col: u16,

    /// Target frames per second.
    #[arg(long, default_value_t = 30)]
    fps: u32,

    /// Seconds before the cached fastfetch output is regenerated.
    #[arg(long, default_value_t = 3600)]
    cache_ttl_secs: u64,

    /// Maximum seconds to animate before auto-exiting. `0` (the default)
    /// disables the timeout — the animation runs until the user presses
    /// any key.
    #[arg(long, default_value_t = 0.0)]
    duration_secs: f32,

    /// Screensaver mode: fill the entire terminal with the orb, skip the
    /// fastfetch sidecar, and restore a clean screen on exit (no scrollback
    /// stamp). Any key exits. `--width`/`--height` are overridden by the
    /// terminal's actual dimensions.
    #[arg(long, default_value_t = false)]
    screensaver: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    let (orb_config, fastfetch_text, stamp_on_exit) = if cli.screensaver {
        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        (
            OrbConfig {
                width: cols,
                height: rows,
                scale: cli.scale,
                speed: cli.speed,
                seed: cli.seed,
            },
            String::new(),
            false,
        )
    } else {
        let cache_path = cache_path().context("resolving cache directory")?;
        let fetched = amp_animator::fetch::load_or_refresh(
            &cache_path,
            Duration::from_secs(cli.cache_ttl_secs),
            run_fastfetch,
        )
        .with_context(|| format!("loading fastfetch cache at {}", cache_path.display()))?;
        (
            OrbConfig {
                width: cli.width,
                height: cli.height,
                scale: cli.scale,
                speed: cli.speed,
                seed: cli.seed,
            },
            fetched,
            true,
        )
    };

    let orb = Orb::new(orb_config);

    let frame_interval = Duration::from_millis(1000 / u64::from(cli.fps.max(1)));
    let max_duration = if cli.duration_secs > 0.0 {
        Some(Duration::from_secs_f32(cli.duration_secs))
    } else {
        None
    };

    ui::run(
        &orb,
        &ui::Config {
            frame_interval,
            info_col: cli.info_col,
            fastfetch_text,
            max_duration,
            stamp_on_exit,
        },
    )
}

fn run_fastfetch() -> std::io::Result<String> {
    let output = Command::new("fastfetch")
        .args(["--logo", "none", "--pipe", "false"])
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "fastfetch exited with {:?}",
            output.status.code()
        )));
    }
    String::from_utf8(output.stdout)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn cache_path() -> Result<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME") {
        return Ok(PathBuf::from(xdg)
            .join("amp-animator")
            .join("fastfetch.txt"));
    }
    let home = std::env::var_os("HOME")
        .ok_or_else(|| anyhow::anyhow!("neither XDG_CACHE_HOME nor HOME is set"))?;
    Ok(PathBuf::from(home)
        .join(".cache")
        .join("amp-animator")
        .join("fastfetch.txt"))
}
