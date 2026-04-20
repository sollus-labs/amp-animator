//! Terminal driver: alt-screen entry, raw mode, paint loop, keypress exit.
//!
//! This is the only module with terminal side effects. The animation loop
//! advances time on a monotonic clock, not frame count, so the motion speed
//! is unaffected if a frame takes longer to paint than the poll interval.

use std::{
    io::{self, Stdout, Write as _},
    time::{Duration, Instant},
};

use crossterm::{
    cursor,
    event::{self, Event},
    queue,
    style::{Color, Print, ResetColor, SetForegroundColor},
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand as _,
};

use crate::{
    fetch,
    orb::{Cell, Orb},
};

/// Runtime configuration for [`run`].
#[derive(Debug, Clone)]
pub struct Config {
    /// Interval between animation frames (also the keypress-poll timeout).
    pub frame_interval: Duration,
    /// 1-indexed terminal column where the fastfetch block starts.
    pub info_col: u16,
    /// Raw fastfetch output (with ANSI) to render beside the orb.
    pub fastfetch_text: String,
    /// Maximum wall-clock runtime before auto-exiting. `None` means run
    /// indefinitely (until keypress). A bounded value is appropriate for
    /// shell-greeting use where blocking the prompt forever is undesirable.
    pub max_duration: Option<Duration>,
}

/// Run the animation until the deadline expires or the user presses a key.
///
/// Enters the alternate screen buffer, hides the cursor, enables raw mode,
/// paints `fastfetch_text` once at `info_col`, then loops rendering the
/// orb at `(0, 0)` until either `max_duration` elapses or any key arrives.
/// On any exit path — success, error, or panic via the [`TerminalGuard`]
/// drop — the terminal is restored.
pub fn run(orb: &Orb, cfg: &Config) -> anyhow::Result<()> {
    let mut stdout = io::stdout();
    terminal::enable_raw_mode()?;
    stdout
        .execute(EnterAlternateScreen)?
        .execute(cursor::Hide)?;
    let _guard = TerminalGuard;

    // Paint the static fastfetch block once.
    let shifted = fetch::shift_fastfetch(&cfg.fastfetch_text, cfg.info_col);
    queue!(stdout, cursor::MoveTo(0, 0), Print(&shifted))?;
    stdout.flush()?;

    let start = Instant::now();
    loop {
        let elapsed = start.elapsed();
        if cfg.max_duration.is_some_and(|limit| elapsed >= limit) {
            break;
        }

        #[allow(clippy::cast_possible_truncation)]
        let t = elapsed.as_secs_f64() as f32;
        let frame = orb.render(t);
        paint_frame(&mut stdout, &frame)?;

        // Shorten the poll window if it would overshoot the deadline so the
        // auto-exit is tight regardless of frame_interval.
        let poll_for = cfg
            .max_duration
            .and_then(|limit| limit.checked_sub(elapsed))
            .map_or(cfg.frame_interval, |remaining| {
                remaining.min(cfg.frame_interval)
            });

        if event::poll(poll_for)? {
            if let Event::Key(_) = event::read()? {
                break;
            }
        }
    }
    Ok(())
}

fn paint_frame(out: &mut Stdout, frame: &[Vec<Cell>]) -> io::Result<()> {
    for (row_idx, row) in frame.iter().enumerate() {
        let y = u16::try_from(row_idx).unwrap_or(u16::MAX);
        queue!(out, cursor::MoveTo(0, y))?;
        for cell in row {
            if cell.ch == ' ' {
                queue!(out, Print(' '))?;
            } else {
                queue!(
                    out,
                    SetForegroundColor(Color::Rgb {
                        r: cell.color.r,
                        g: cell.color.g,
                        b: cell.color.b,
                    }),
                    Print(cell.ch)
                )?;
            }
        }
    }
    queue!(out, ResetColor)?;
    out.flush()
}

/// Restore the terminal when this value drops, even on panic. Errors are
/// deliberately swallowed: the process is already on its way out.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout();
        let _ = stdout.execute(cursor::Show);
        let _ = stdout.execute(LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}
