//! `fastfetch` integration helpers.
//!
//! Two concerns live here:
//!
//! 1. **Caching.** `fastfetch` costs ~20 ms per invocation; re-running it on
//!    every terminal open would be wasteful. [`load_or_refresh`] reads a
//!    cached snapshot from disk if it is younger than `max_age`, and
//!    otherwise invokes the caller-supplied refresh closure and persists
//!    the result.
//!
//! 2. **Cursor-position rewriting.** `fastfetch --logo none --pipe false`
//!    emits CHA ("Cursor Horizontal Absolute", `ESC [ N G`) control
//!    sequences to align its key/value columns. When we render its output
//!    alongside an orb on the left side of the terminal, those absolute
//!    positions teleport the cursor backwards. [`shift_fastfetch`] shifts
//!    every CHA rightward by `start_col - 1` and prepends a CHA to
//!    `start_col` at the beginning of each line, so the block renders as a
//!    self-contained right-hand column regardless of what was drawn left
//!    of it.

use std::{
    fmt::Write as _,
    fs,
    io,
    path::Path,
    time::{Duration, SystemTime},
};

/// Rewrite an ANSI text block so it renders in a column starting at
/// `start_col` (1-indexed).
///
/// Every CHA sequence inside is shifted by `start_col - 1`, and each line
/// is prefixed with a CHA that anchors the cursor to `start_col` before
/// any text is emitted.
#[must_use]
pub fn shift_fastfetch(input: &str, start_col: u16) -> String {
    let offset = start_col.saturating_sub(1);
    let prefix = format!("\x1b[{start_col}G");
    let mut out = String::with_capacity(input.len() + input.len() / 4);
    let mut first = true;
    for line in input.split('\n') {
        if !first {
            out.push('\n');
        }
        first = false;
        out.push_str(&prefix);
        append_shifted_line(&mut out, line, offset);
    }
    out
}

/// Append `line` to `out`, rewriting any `ESC [ N G` sequences to
/// `ESC [ (N + offset) G`. Non-CHA escape sequences pass through verbatim.
fn append_shifted_line(out: &mut String, line: &str, offset: u16) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == 0x1B && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            // Possible CSI. Scan forward for digits terminated by 'G'.
            let mut j = i + 2;
            let digits_start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > digits_start && j < bytes.len() && bytes[j] == b'G' {
                // Unwrap-safe: digits_start..j is pure ASCII digits.
                let num: u16 = std::str::from_utf8(&bytes[digits_start..j])
                    .expect("ASCII digits")
                    .parse()
                    .unwrap_or(0);
                let shifted = num.saturating_add(offset);
                write!(out, "\x1b[{shifted}G").expect("writing to String cannot fail");
                i = j + 1;
                continue;
            }
        }
        // Not a CHA: emit the next UTF-8 char as-is.
        let ch_end = next_char_boundary(line, i);
        out.push_str(&line[i..ch_end]);
        i = ch_end;
    }
}

fn next_char_boundary(s: &str, i: usize) -> usize {
    let mut j = i + 1;
    while j < s.len() && !s.is_char_boundary(j) {
        j += 1;
    }
    j
}

/// Read a cached snapshot or regenerate it.
///
/// If `path` exists and is younger than `max_age`, its contents are
/// returned. Otherwise `refresh` is invoked, the fresh value is persisted
/// at `path` (creating parent directories if needed), and returned.
pub fn load_or_refresh<P, F>(path: P, max_age: Duration, refresh: F) -> io::Result<String>
where
    P: AsRef<Path>,
    F: FnOnce() -> io::Result<String>,
{
    let path = path.as_ref();
    if is_fresh(path, max_age) {
        return fs::read_to_string(path);
    }
    let fresh = refresh()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, &fresh)?;
    Ok(fresh)
}

fn is_fresh(path: &Path, max_age: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < max_age)
}

#[cfg(test)]
mod tests {
    use super::{load_or_refresh, shift_fastfetch};
    use std::{cell::Cell, fs, io, time::Duration};
    use tempfile::TempDir;

    #[test]
    fn plain_text_without_cha_gets_prefix_per_line() {
        let out = shift_fastfetch("foo\nbar", 36);
        assert_eq!(out, "\x1b[36Gfoo\n\x1b[36Gbar");
    }

    #[test]
    fn cha_codes_are_shifted_by_start_col_minus_one() {
        // `\x1b[10G` at start_col=36 becomes `\x1b[45G` (10 + 35).
        let input = "A\x1b[10GB";
        let out = shift_fastfetch(input, 36);
        assert_eq!(out, "\x1b[36GA\x1b[45GB");
    }

    #[test]
    fn non_cha_csi_sequences_are_preserved() {
        // SGR colour codes (terminated by `m`, not `G`) must pass through.
        let input = "\x1b[1;31mred\x1b[0m";
        let out = shift_fastfetch(input, 10);
        assert_eq!(out, "\x1b[10G\x1b[1;31mred\x1b[0m");
    }

    #[test]
    fn multiple_chas_on_one_line_each_get_shifted() {
        let input = "a\x1b[5Gb\x1b[15Gc";
        let out = shift_fastfetch(input, 3);
        assert_eq!(out, "\x1b[3Ga\x1b[7Gb\x1b[17Gc");
    }

    #[test]
    fn empty_input_produces_single_prefix() {
        assert_eq!(shift_fastfetch("", 36), "\x1b[36G");
    }

    #[test]
    fn load_or_refresh_invokes_refresh_when_file_missing() -> io::Result<()> {
        let dir = TempDir::new()?;
        let path = dir.path().join("missing.txt");
        let called = Cell::new(false);
        let got = load_or_refresh(&path, Duration::from_secs(60), || {
            called.set(true);
            Ok("fresh".to_owned())
        })?;
        assert_eq!(got, "fresh");
        assert!(called.get(), "refresh should be called");
        assert_eq!(fs::read_to_string(&path)?, "fresh");
        Ok(())
    }

    #[test]
    fn load_or_refresh_reads_cache_when_fresh() -> io::Result<()> {
        let dir = TempDir::new()?;
        let path = dir.path().join("cache.txt");
        fs::write(&path, "cached")?;
        let called = Cell::new(false);
        let got = load_or_refresh(&path, Duration::from_secs(3600), || {
            called.set(true);
            Ok("fresh".to_owned())
        })?;
        assert_eq!(got, "cached");
        assert!(!called.get(), "refresh should not fire on fresh cache");
        Ok(())
    }

    #[test]
    fn load_or_refresh_regenerates_when_stale() -> io::Result<()> {
        let dir = TempDir::new()?;
        let path = dir.path().join("stale.txt");
        fs::write(&path, "old")?;
        // Zero max_age forces refresh.
        let got = load_or_refresh(&path, Duration::from_secs(0), || Ok("new".to_owned()))?;
        assert_eq!(got, "new");
        assert_eq!(fs::read_to_string(&path)?, "new");
        Ok(())
    }
}
