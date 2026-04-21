//! Terminal driver: alt-screen paint loop with responsive layout.
//!
//! Chooses between two layouts based on terminal width:
//!
//! * **Side-by-side** — orb on the left, fastfetch shifted to `info_col`
//!   on the right. Requires `cols ≥ info_col + 30`.
//! * **Stacked** — orb on top, a one-row gap, fastfetch below. Kicks in
//!   when the terminal is too narrow for side-by-side but still fits the
//!   orb (`cols ≥ orb_width + 2`).
//!
//! Narrower than that the renderer bails out silently so the caller (shell
//! init, typically) never sees a corrupted canvas.
//!
//! During the animation the canvas lives in the alternate screen buffer
//! with auto-wrap disabled; on exit the last rendered frame plus the
//! fastfetch block are stamped into primary-screen scrollback so the user
//! still has the info after returning to the shell.

use std::{
    io::{self, Stdout, Write as _},
    time::{Duration, Instant},
};

use crossterm::{
    cursor,
    event::{self, Event},
    queue,
    style::{Color, Print, ResetColor, SetForegroundColor},
    terminal::{
        self, Clear, ClearType, DisableLineWrap, EnableLineWrap, EnterAlternateScreen,
        LeaveAlternateScreen,
    },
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
    /// 1-indexed terminal column where the fastfetch block starts in
    /// side-by-side layout.
    pub info_col: u16,
    /// Raw fastfetch output (with ANSI) to render. An empty string
    /// triggers the info-less fullscreen layout.
    pub fastfetch_text: String,
    /// Maximum wall-clock runtime before auto-exiting. `None` runs until
    /// the user presses a key.
    pub max_duration: Option<Duration>,
    /// Whether to stamp the final frame into primary-screen scrollback
    /// after the animation exits. Off in screensaver-style usage.
    pub stamp_on_exit: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// `orb | fastfetch` — fastfetch lives on each orb row at `info_col`.
    SideBySide,
    /// `orb ⏎ fastfetch` — fastfetch painted once below the orb canvas.
    Stacked,
    /// Orb only, no fastfetch. Used when `fastfetch_text` is empty
    /// (screensaver-style runs).
    Fullscreen,
}

/// Run the animation until the user presses a key (or the deadline
/// elapses), then stamp the final frame plus fastfetch into scrollback.
pub fn run(orb: &Orb, cfg: &Config) -> anyhow::Result<()> {
    let mut stdout = io::stdout();
    let orb_height = orb.config().height;
    let orb_width = orb.config().width;

    let (cols, _rows) = terminal::size().unwrap_or((80, 24));
    // Allow oversized orbs to clip at the terminal edge — DisableLineWrap
    // keeps the canvas layout intact. Only bail if we have basically no
    // horizontal room at all.
    if cols < 8 {
        return Ok(());
    }
    let _ = orb_width; // reserved for future responsive tuning

    let layout = if cfg.fastfetch_text.is_empty() {
        Layout::Fullscreen
    } else if cols >= cfg.info_col.saturating_add(30) {
        Layout::SideBySide
    } else {
        Layout::Stacked
    };

    // Pre-compute the info lines the chosen layout needs.
    let info_lines: Vec<String> = match layout {
        Layout::SideBySide => fetch::shift_fastfetch(&cfg.fastfetch_text, cfg.info_col)
            .split('\n')
            .map(String::from)
            .collect(),
        Layout::Stacked => cfg.fastfetch_text.split('\n').map(String::from).collect(),
        Layout::Fullscreen => Vec::new(),
    };
    let info_rows = u16::try_from(info_lines.len()).unwrap_or(u16::MAX);
    let total_height = match layout {
        Layout::SideBySide | Layout::Fullscreen => orb_height,
        // orb + blank spacer row + fastfetch rows
        Layout::Stacked => orb_height.saturating_add(1).saturating_add(info_rows),
    };

    terminal::enable_raw_mode()?;
    stdout
        .execute(EnterAlternateScreen)?
        .execute(DisableLineWrap)?
        .execute(cursor::Hide)?;
    let _guard = TerminalGuard;

    queue!(stdout, cursor::MoveTo(0, 0))?;
    stdout.flush()?;

    // Stacked mode: paint fastfetch once at startup, below the orb canvas.
    // Side-by-side: nothing to do up front — it is redrawn per row in
    // paint_orb below.
    if layout == Layout::Stacked {
        paint_info_block(&mut stdout, &info_lines, orb_height.saturating_add(1))?;
        queue!(stdout, cursor::MoveTo(0, 0))?;
        stdout.flush()?;
    }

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
        let inline_info = (layout == Layout::SideBySide).then_some(info_lines.as_slice());
        paint_orb(&mut stdout, &frame, inline_info, orb_height)?;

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

    stdout
        .execute(LeaveAlternateScreen)?
        .execute(EnableLineWrap)?;
    terminal::disable_raw_mode()?;

    if !cfg.stamp_on_exit {
        stdout.execute(cursor::Show)?;
        return Ok(());
    }

    // Stamp the last frame — and fastfetch in stacked mode — into the
    // primary screen's scrollback so the terminal retains a trace after
    // the app returns.
    let final_frame = orb.render(last_t);
    for _ in 0..total_height {
        writeln!(stdout)?;
    }
    queue!(stdout, cursor::MoveUp(total_height))?;
    let inline_info = (layout == Layout::SideBySide).then_some(info_lines.as_slice());
    paint_orb(&mut stdout, &final_frame, inline_info, orb_height)?;

    if layout == Layout::Stacked {
        paint_info_block(&mut stdout, &info_lines, orb_height.saturating_add(1))?;
        // Cursor ends on the last info line; advance one more to land
        // below the entire stamp.
        queue!(stdout, cursor::MoveToColumn(0), cursor::MoveDown(1))?;
    } else {
        queue!(
            stdout,
            cursor::MoveToColumn(0),
            cursor::MoveDown(orb_height)
        )?;
    }
    queue!(stdout, cursor::Show)?;
    stdout.flush()?;

    Ok(())
}

/// Draw `info_lines` starting `offset_down` rows below the cursor's current
/// position. Cursor ends on the last painted line, at the end of that
/// line's content. Caller is responsible for any subsequent repositioning.
fn paint_info_block(out: &mut Stdout, info_lines: &[String], offset_down: u16) -> io::Result<()> {
    queue!(out, cursor::MoveDown(offset_down))?;
    for (idx, line) in info_lines.iter().enumerate() {
        queue!(out, cursor::MoveToColumn(0), Print(line))?;
        if idx + 1 < info_lines.len() {
            queue!(out, cursor::MoveDown(1))?;
        }
    }
    out.flush()
}

/// Draw a single orb frame in place using only relative cursor movement.
/// When `inline_info` is `Some`, each row has its matching fastfetch line
/// drawn to the right of the orb (side-by-side layout).
fn paint_orb(
    out: &mut Stdout,
    frame: &[Vec<Cell>],
    inline_info: Option<&[String]>,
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
        queue!(out, ResetColor, Clear(ClearType::UntilNewLine))?;
        if let Some(info) = inline_info.and_then(|lines| lines.get(row_idx)) {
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

/// Restore the terminal on any exit path. All operations are idempotent
/// so the guard is safe even after manual cleanup has already run.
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
