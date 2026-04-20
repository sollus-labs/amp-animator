//! Terminal driver: inline paint loop with relative cursor movement.
//!
//! The animation renders *in place* at the current cursor location without
//! entering the alternate screen buffer or enabling raw mode. Consequences:
//!
//! * No input is captured — keystrokes typed during the animation remain in
//!   the terminal's line buffer and surface on the shell prompt after exit.
//! * Ctrl+C works via the usual cooked-mode SIGINT delivery.
//! * The final frame is left in the terminal scrollback, not erased.
//!
//! Every paint cycle saves the canvas top by moving the cursor up
//! `height - 1` rows after drawing, so the renderer never needs absolute
//! screen coordinates and behaves correctly even when the terminal has
//! scrolled during execution.

use std::{
    io::{self, Stdout, Write as _},
    thread,
    time::{Duration, Instant},
};

use crossterm::{
    cursor, queue,
    style::{Color, Print, ResetColor, SetForegroundColor},
    terminal::{Clear, ClearType},
    ExecutableCommand as _,
};

use crate::{
    fetch,
    orb::{Cell, Orb},
};

/// Runtime configuration for [`run`].
#[derive(Debug, Clone)]
pub struct Config {
    /// Interval between animation frames.
    pub frame_interval: Duration,
    /// 1-indexed terminal column where the fastfetch block starts.
    pub info_col: u16,
    /// Raw fastfetch output (with ANSI) to render beside the orb.
    pub fastfetch_text: String,
    /// Maximum wall-clock runtime before exiting. `None` means run until
    /// the process receives SIGINT.
    pub max_duration: Option<Duration>,
}

/// Run the animation inline at the current cursor position until the
/// deadline expires.
///
/// Reserves `orb.config().height` rows below the current line (scrolling
/// the terminal if needed), paints the orb + fastfetch side-by-side in
/// place for each frame, and on exit leaves the cursor one line below the
/// canvas so the shell prompt renders below the final frame.
pub fn run(orb: &Orb, cfg: &Config) -> anyhow::Result<()> {
    let mut stdout = io::stdout();
    let height = orb.config().height;

    // Reserve the canvas. Printing `height` newlines scrolls terminal
    // content up if we were near the bottom, then MoveUp parks the cursor
    // at the top-left of the reserved region.
    for _ in 0..height {
        writeln!(stdout)?;
    }
    queue!(stdout, cursor::MoveUp(height), cursor::Hide)?;
    stdout.flush()?;
    let _guard = CursorGuard;

    // Pre-shift the fastfetch block. Its lines are indexed by row to sit
    // on the right of each orb row.
    let shifted = fetch::shift_fastfetch(&cfg.fastfetch_text, cfg.info_col);
    let info_lines: Vec<&str> = shifted.split('\n').collect();

    let start = Instant::now();
    loop {
        let elapsed = start.elapsed();
        if cfg.max_duration.is_some_and(|limit| elapsed >= limit) {
            break;
        }

        #[allow(clippy::cast_possible_truncation)]
        let t = elapsed.as_secs_f64() as f32;
        let frame = orb.render(t);
        paint_frame(&mut stdout, &frame, &info_lines, height)?;

        thread::sleep(cfg.frame_interval);
    }

    // Park the cursor one line below the canvas so the shell prompt lands
    // cleanly after the last rendered frame.
    queue!(stdout, cursor::MoveToColumn(0), cursor::MoveDown(height))?;
    stdout.flush()?;
    Ok(())
}

fn paint_frame(
    out: &mut Stdout,
    frame: &[Vec<Cell>],
    info_lines: &[&str],
    height: u16,
) -> io::Result<()> {
    for (row_idx, row) in frame.iter().enumerate() {
        queue!(out, cursor::MoveToColumn(0))?;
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
        // Wipe anything between the orb and the fastfetch column so
        // previous-frame bleed (or other terminal output) cannot persist.
        queue!(out, ResetColor, Clear(ClearType::UntilNewLine))?;
        if let Some(info) = info_lines.get(row_idx) {
            queue!(out, Print(info))?;
        }
        if u16::try_from(row_idx).unwrap_or(u16::MAX) + 1 < height {
            queue!(out, cursor::MoveDown(1))?;
        }
    }
    // Return to the top of the canvas for the next frame.
    if height > 1 {
        queue!(out, cursor::MoveUp(height - 1))?;
    }
    out.flush()
}

/// Restore cursor visibility on drop — including on panic.
struct CursorGuard;

impl Drop for CursorGuard {
    fn drop(&mut self) {
        let _ = io::stdout().execute(cursor::Show);
    }
}
