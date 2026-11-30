//! The Python client's palette and panel geometry, verbatim from `zeroagent`.
//!
//! Colour names are the roles `zeroagent` renders with: RED = failed tool,
//! GREEN = done, AMBER = pending/ask, TEAL = user line (issue #10, P1 §4).
//! Every value is the exact RGB the Python client puts through
//! `pack_rgb565`, packed here at compile time.

/// Packs 8-bit RGB into an RGB565 pixel (same slice as [`crate::pack_rgb565`]).
const fn rgb(r: u8, g: u8, b: u8) -> u16 {
    ((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3)
}

/// Page background (`BG`).
pub const BG: u16 = rgb(13, 17, 23);
/// Bright prose (`FG`).
pub const FG: u16 = rgb(235, 241, 247);
/// De-emphasised text (`DIM`).
pub const DIM: u16 = rgb(110, 119, 131);
/// Reasoning text (`THOUGHT`).
pub const THOUGHT: u16 = rgb(99, 108, 120);
/// User lines, the model name, ready state (`TEAL`).
pub const TEAL: u16 = rgb(45, 212, 191);
/// Pending / ask / working (`AMBER`).
pub const AMBER: u16 = rgb(251, 191, 36);
/// Failed tool, error rows (`RED`).
pub const RED: u16 = rgb(248, 113, 113);
/// Completed tool (`GREEN`).
pub const GREEN: u16 = rgb(74, 222, 128);
/// Top bar and input strip background (`PANEL`).
pub const PANEL: u16 = rgb(22, 27, 34);
/// Rule lines around the bars (`RULE`).
pub const RULE: u16 = rgb(38, 45, 55);

// ── geometry: zeroagent's layout constants, same names, same values ────────

/// Status-bar height in px (`TOP_H`).
pub const TOP_H: i32 = 14;
/// Input-strip height in px (`INPUT_H`).
pub const INPUT_H: i32 = 15;
/// First body row (`BODY_Y`).
pub const BODY_Y: i32 = TOP_H + 1;
/// Body height in px (`BODY_H`).
pub const BODY_H: i32 = crate::PANEL_H - TOP_H - INPUT_H - 1;
/// Row pitch of the transcript (`LINE_H`).
pub const LINE_H: i32 = 14;
/// Transcript rows visible at once (`MAX_LINES`).
pub const MAX_LINES: i32 = BODY_H / LINE_H;
/// Body rows left for the page hint in the resume picker (`PICKER_ROWS`).
pub const PICKER_ROWS: i32 = MAX_LINES - 1;
/// Reasoning rows shown before the `…` cap (`THOUGHT_LINES`).
pub const THOUGHT_LINES: usize = 2;
/// Body side padding (`PAD_X`).
pub const PAD_X: i32 = 4;
/// Text width between the padding (`TEXT_W`).
pub const TEXT_W: i32 = crate::PANEL_W - PAD_X * 2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_matches_python_pack() {
        // zeroagent packs BG (13,17,23) etc. with the same truncating slice.
        assert_eq!(BG, crate::pack_rgb565(13, 17, 23));
        assert_eq!(FG, crate::pack_rgb565(235, 241, 247));
        assert_eq!(DIM, crate::pack_rgb565(110, 119, 131));
        assert_eq!(THOUGHT, crate::pack_rgb565(99, 108, 120));
        assert_eq!(TEAL, crate::pack_rgb565(45, 212, 191));
        assert_eq!(AMBER, crate::pack_rgb565(251, 191, 36));
        assert_eq!(RED, crate::pack_rgb565(248, 113, 113));
        assert_eq!(GREEN, crate::pack_rgb565(74, 222, 128));
        assert_eq!(PANEL, crate::pack_rgb565(22, 27, 34));
        assert_eq!(RULE, crate::pack_rgb565(38, 45, 55));
    }

    #[test]
    fn geometry_matches_zeroagent() {
        assert_eq!(TOP_H, 14);
        assert_eq!(INPUT_H, 15);
        assert_eq!(BODY_Y, 15);
        assert_eq!(BODY_H, 140);
        assert_eq!(LINE_H, 14);
        assert_eq!(MAX_LINES, 10);
        assert_eq!(PICKER_ROWS, 9);
        assert_eq!(PAD_X, 4);
        assert_eq!(TEXT_W, 312);
    }
}
