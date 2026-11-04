//! Home wallpaper rendering.
//!
//! Images become truecolor half blocks. Terminals without truecolor keep the
//! Forge background.

use crate::content::ImagePreview;
use crate::content::present::preview_image;
use std::fs;
use std::path::Path;

const MAX_BYTES: u64 = 8_000_000;

/// Load a local image as terminal cells.
pub fn load(path: &Path, cols: u16, rows: u16) -> Option<ImagePreview> {
    if cols < 2 || rows < 1 {
        return None;
    }
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    preview_image(&bytes, cols, rows)
}
