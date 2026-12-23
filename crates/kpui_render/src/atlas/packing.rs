// @author kongweiguang

//! Coverage conversion used when ClearType is ineligible for its destination.

use super::types::{ATLAS_PAGE_SIDE, AtlasError, Page};

pub(super) fn planned_pack(
    page: &Page,
    width: u16,
    height: u16,
) -> Option<(u16, u16, u16, u16, u16)> {
    let mut x = page.cursor_x;
    let mut y = page.cursor_y;
    let mut row_height = page.row_height;
    if x.checked_add(width)? > ATLAS_PAGE_SIDE {
        x = 0;
        y = y.checked_add(row_height)?;
        row_height = 0;
    }
    if y.checked_add(height)? > ATLAS_PAGE_SIDE {
        return None;
    }
    Some((x, y, x.checked_add(width)?, y, row_height.max(height)))
}

pub(super) fn collapse_cleartype(bytes: &[u8]) -> Result<Vec<u8>, AtlasError> {
    if !bytes.len().is_multiple_of(3) {
        return Err(AtlasError::InvalidBitmap);
    }
    Ok(bytes
        .chunks_exact(3)
        .map(|pixel| {
            ((u16::from(pixel[0]) + u16::from(pixel[1]) + u16::from(pixel[2]) + 1) / 3) as u8
        })
        .collect())
}
