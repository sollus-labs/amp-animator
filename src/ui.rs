//! Terminal driver: alt-screen paint loop with keypress exit, stamping the
//! final frame into primary-screen scrollback on the way out.
//!
//! The animation body runs in the alternate screen buffer with raw mode
//! enabled, so it owns the viewport and reacts to any key instantly. On
//! exit the buffer is released back to the primary screen — which would
//! normally erase everything — and the frame captured at exit is
//! re-emitted inline so the last visual remains in the terminal history.

use std::{
    io::{self, Stdout, Write as _},
    time::{Duration, Instant},
};

use crossterm::{
    cursor,
    event::{self, Event},
    queue,
    style::{Color, Print, ResetColor, SetForegroundColor},
    terminal::{self, DisableLineWrap, EnableLineWrap, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand as _,
};

use crate::{
    fetch,
    orb::{Cell, Orb},
};

/// Runtime configuration for [`run`].
#[derive(Debug, Clone)]
pub struct Config {
    /// Interval between animation frames and keypress-poll timeout.
    pub frame_interval: Duration,
    /// 1-indexed terminal column where the fastfetch block starts.
    pub info_col: u16,
    /// Raw fastfetch output (with ANSI) to render beside the orb.
    pub fastfetch_text: String,
    /// Maximum wall-clock runtime before auto-exiting. `None` means run
    /// until the user presses a key (PewDiePie-style infinite loop).
    pub max_duration: Option<Duration>,
}

/// Run the animation in the alternate screen until either the deadline
/// expires or any key is pressed, then stamp the last rendered frame into
/// the primary-screen scrollback before returning.
pub fn run(orb: &Orb, cfg: &Config) -> anyhow::Result<()> {
    let mut stdout = io::stdout();
    let height = orb.config().height;

    // Refuse to render when the terminal cannot comfortably hold the
    // orb + fastfetch side-by-side layout. Wrapping in a narrow pane
    // pushes cursor movement off by whole rows and the frames stack.
    if let Ok((cols, _)) = terminal::size() {
        let needed = cfg.info_col.saturating_add(30);
        if cols < needed {
            return Ok(());
        }
    }

    let shifted = fetch::shift_fastfetch(&cfg.fastfetch_text, cfg.info_col);
    let info_lines: Vec<&str> = shifted.split('\n').collect();

    terminal::enable_raw_mode()?;
    stdout
        .execute(EnterAlternateScreen)?
        // Disable auto-wrap so any overflow past the terminal edge is
        // truncated rather than wrapping to the next line — otherwise our
        // relative cursor movement would drift one row per frame.
        .execute(DisableLineWrap)?
        .execute(cursor::Hide)?;
    let _guard = TerminalGuard;

    // Alt-screen canvas starts at (0, 0); subsequent paints use relative
    // cursor movement so the same routine also works for the final
    // primary-screen stamp below.
    queue!(stdout, cursor::MoveTo(0, 0))?;
    stdout.flush()?;

    let start = Instant::now();
    let mut last_t: f32 = 0.0;

    loop {
        let elapsed = start.elapsed();
        if cfg.max_duration.is_some_and(|limit| elapsed >= limit) {
            break;
        }

        #[allow(clippy::cast_possible_truncation)]
        let t = elapsed.as_secs_f64() as f32;
        last_t = t;
        let frame = orb.render(t);
        paint_frame(&mut stdout, &frame, &info_lines, height)?;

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

    // Leave the alternate screen so the primary screen re-surfaces with
    // whatever the user had before. We stay in raw mode briefly so Ctrl+C
    // during the final stamp still behaves cleanly; cursor remains hidden.
    stdout
        .execute(LeaveAlternateScreen)?
        .execute(EnableLineWrap)?;
    terminal::disable_raw_mode()?;

    // Stamp the last frame into primary-screen history: reserve `height`
    // rows via newlines (scrolling if needed), rewind, paint once, then
    // park the cursor one line below the canvas.
    let final_frame = orb.render(last_t);
    for _ in 0..height {
        writeln!(stdout)?;
    }
    queue!(stdout, cursor::MoveUp(height))?;
    paint_frame(&mut stdout, &final_frame, &info_lines, height)?;
    queue!(
        stdout,
        cursor::MoveToColumn(0),
        cursor::MoveDown(height),
        cursor::Show
    )?;
    stdout.flush()?;

    Ok(())
}

/// Draw a single frame in place using only relative cursor movement.
///
/// The cursor must start at column 0 of the canvas's top row; it ends at
/// column 0 of the same row so successive calls redraw cleanly.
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
        queue!(
            out,
            ResetColor,
            crossterm::terminal::Clear(crossterm::terminal::ClearType::UntilNewLine)
        )?;
        if let Some(info) = info_lines.get(row_idx) {
            queue!(out, Print(info))?;
        }
        if u16::try_from(row_idx).unwrap_or(u16::MAX) + 1 < height {
            queue!(out, cursor::MoveDown(1))?;
        }
    }
    if height > 1 {
        queue!(out, cursor::MoveUp(height - 1))?;
    }
    out.flush()
}

/// Restore the terminal on any exit path. All operations are idempotent —
/// if manual cleanup already ran, these become no-ops.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout();
        let _ = stdout.execute(LeaveAlternateScreen);
        let _ = stdout.execute(EnableLineWrap);
        let _ = terminal::disable_raw_mode();
        let _ = stdout.execute(cursor::Show);
    }
}
