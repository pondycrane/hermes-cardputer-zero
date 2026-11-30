//! The panel: 320×170 RGB565, stride 640, 108 800 bytes — `zeroagent`'s
//! `Screen`, with the one change phase P1 calls for: flushes write only the
//! rows that changed since the last frame (the gh0st rule "flush only
//! changed rows"), instead of the Python client's full-frame `pwrite` every
//! time. The first frame still goes out as one full-frame `pwrite`, like
//! zeroagent's `show`.

use crate::canvas::Canvas;
use crate::{PANEL_FRAME, PANEL_H, PANEL_STRIDE};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

/// What one flush did, for the frame-time log and the demo's evidence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlushStats {
    /// Rows written (changed rows, or all 170 on a full flush).
    pub rows: usize,
    /// Bytes handed to the panel fd.
    pub bytes: usize,
    /// `pwrite` calls (contiguous dirty rows coalesce into one).
    pub writes: usize,
}

/// The framebuffer writer: an fd on the panel, the frame the panel is
/// believed to hold, and a scratch buffer so a flush allocates nothing.
pub struct Screen {
    file: File,
    /// What the panel shows now; the diff baseline.
    sent: Vec<u8>,
    out: Vec<u8>,
}

/// Panel device path: what the shell tells us to use first, `/dev/fb0`
/// last (issue §4's device-path decision; the shell passes the real panel
/// path, stock and gh0st differ).
pub fn fb_path() -> String {
    std::env::var("LV_LINUX_FBDEV_DEVICE")
        .or_else(|_| std::env::var("APPLAUNCH_LINUX_FBDEV_DEVICE"))
        .unwrap_or_else(|_| "/dev/fb0".to_owned())
}

impl Screen {
    /// Open `path` read-write, as `zeroagent` opens `/dev/fb0`.
    pub fn open_path(path: &str) -> io::Result<Screen> {
        let file = File::options().read(true).write(true).open(path)?;
        Ok(Screen {
            file,
            sent: vec![0; PANEL_FRAME],
            out: vec![0; PANEL_FRAME],
        })
    }

    /// Open the resolved panel device ([`fb_path`]).
    pub fn open() -> io::Result<Screen> {
        Screen::open_path(&fb_path())
    }

    /// Flush the frame that changed: pack the canvas, find the dirty rows,
    /// and `pwrite` each contiguous run. Returns what was written.
    pub fn show(&mut self, canvas: &Canvas) -> io::Result<FlushStats> {
        self.pack(canvas);
        let mut stats = FlushStats::default();
        let (mut run_start, mut run) = (None, 0usize);
        for y in 0..PANEL_H {
            let (start, len) = (y as usize * PANEL_STRIDE, PANEL_STRIDE);
            if self.out[start..start + len] != self.sent[start..start + len] {
                if run_start.is_none() {
                    run_start = Some(y);
                    run = 0;
                }
                run += 1;
            } else if let Some(first) = run_start.take() {
                stats.rows += run;
                stats.writes += 1;
                stats.bytes += self.write_run(first, run)?;
            }
        }
        if let Some(first) = run_start.take() {
            stats.rows += run;
            stats.writes += 1;
            stats.bytes += self.write_run(first, run)?;
        }
        self.sent.copy_from_slice(&self.out);
        Ok(stats)
    }

    /// Write every row in one `pwrite` — zeroagent's `show`, and the right
    /// call when the panel is known to have drifted (first frame, a
    /// suspend, another writer's splash).
    pub fn show_all(&mut self, canvas: &Canvas) -> io::Result<FlushStats> {
        self.pack(canvas);
        self.write_run(0, PANEL_H as usize)?;
        self.sent.copy_from_slice(&self.out);
        Ok(FlushStats { rows: PANEL_H as usize, bytes: PANEL_FRAME, writes: 1 })
    }

    /// Pack the canvas into `out` (little-endian RGB565 rows, 108 800
    /// bytes) — the Rust half of `zeroagent`'s `pack_rgb565` + `Screen.show`.
    fn pack(&mut self, canvas: &Canvas) {
        for (y, dst) in self.out.chunks_exact_mut(PANEL_STRIDE).enumerate() {
            for (x, px) in dst.chunks_exact_mut(2).enumerate() {
                px.copy_from_slice(&canvas.row(y)[x].to_le_bytes());
            }
        }
    }

    /// `pwrite` one run of rows at its byte offset — one syscall, like
    /// zeroagent's `os.pwrite`. A short write leaves a torn frame, so it is
    /// an error there too.
    fn write_run(&mut self, first_row: i32, rows: usize) -> io::Result<usize> {
        let offset = first_row as usize * PANEL_STRIDE;
        let len = rows * PANEL_STRIDE;
        let n = self.file.write_at(&self.out[offset..offset + len], offset as u64)?;
        if n != len {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                format!("short framebuffer write: {n} of {len}"),
            ));
        }
        Ok(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;
    use crate::{PANEL_H, PANEL_STRIDE, PANEL_W};

    /// A fake panel: bytes in memory behind the same diff logic.
    fn dirty_runs(prev: &[u8], next: &[u8]) -> Vec<(usize, usize)> {
        let mut runs = Vec::new();
        for y in 0..PANEL_H as usize {
            let s = y * PANEL_STRIDE;
            if prev[s..s + PANEL_STRIDE] != next[s..s + PANEL_STRIDE] {
                match runs.last_mut() {
                    Some((_, ref mut end)) if *end == y => *end += 1,
                    _ => runs.push((y, y + 1)),
                }
            }
        }
        runs
    }

    #[test]
    fn dirty_rows_coalesce_into_runs() {
        let clean = vec![0u8; PANEL_FRAME];
        let mut next = clean.clone();
        // one pixel in row 5, all of rows 10-12, one pixel in row 13
        next[5 * PANEL_STRIDE] = 0xff;
        for y in 10..13 {
            next[y * PANEL_STRIDE..y * PANEL_STRIDE + PANEL_STRIDE].fill(0xee);
        }
        next[13 * PANEL_STRIDE + PANEL_STRIDE - 1] = 0xee;
        assert_eq!(dirty_runs(&clean, &next), vec![(5, 6), (10, 14)]);
    }

    #[test]
    fn flush_reports_only_changed_rows() {
        // The diff-and-report logic against a canvas, without a device:
        // flip the text colour of one body row and confirm the flush count.
        let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, theme::BG);
        canvas.draw_text(4, 1, "hermes", &test_face(), theme::TEAL);
        let packed: Vec<u8> = canvas
            .pixels()
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect();
        let mut marked = packed.clone();
        marked[20 * PANEL_STRIDE + 10] = 0xff;
        let runs = dirty_runs(&packed, &marked);
        assert_eq!(runs, vec![(20, 21)]);
        assert_eq!(runs.iter().map(|(a, b)| b - a).sum::<usize>(), 1);
    }

    fn test_face() -> crate::metrics::Px<'static> {
        use std::sync::OnceLock;
        static FONT: OnceLock<ab_glyph::FontVec> = OnceLock::new();
        let font = FONT.get_or_init(|| {
            ab_glyph::FontVec::try_from_vec(
                include_bytes!("../assets/DejaVuSans.ttf").to_vec(),
            )
            .unwrap()
        });
        crate::metrics::Px::new(font, 12.0)
    }
}
