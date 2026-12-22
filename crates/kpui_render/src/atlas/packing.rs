// @author kongweiguang

//! Safe shelf packing and coverage-layout helpers for fixed-size atlas pages.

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

pub(super) fn write_page_pixels(
    page: &mut Page,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    pixels: &[u8],
) -> Result<(), AtlasError> {
    let channels = if page.kind == super::types::PageKind::Color {
        4usize
    } else {
        1usize
    };
    let page_pitch = usize::from(ATLAS_PAGE_SIDE)
        .checked_mul(channels)
        .ok_or(AtlasError::InvalidBitmap)?;
    let row_len = usize::from(width)
        .checked_mul(channels)
        .ok_or(AtlasError::InvalidBitmap)?;
    for row in 0..usize::from(height) {
        let source_start = row.checked_mul(row_len).ok_or(AtlasError::InvalidBitmap)?;
        let destination_start = usize::from(y)
            .checked_add(row)
            .and_then(|line| line.checked_mul(page_pitch))
            .and_then(|base| base.checked_add(usize::from(x) * channels))
            .ok_or(AtlasError::InvalidBitmap)?;
        let source_end = source_start
            .checked_add(row_len)
            .ok_or(AtlasError::InvalidBitmap)?;
        let destination_end = destination_start
            .checked_add(row_len)
            .ok_or(AtlasError::InvalidBitmap)?;
        let source = pixels
            .get(source_start..source_end)
            .ok_or(AtlasError::InvalidBitmap)?;
        let destination = page
            .bytes
            .get_mut(destination_start..destination_end)
            .ok_or(AtlasError::InvalidBitmap)?;
        destination.copy_from_slice(source);
    }
    Ok(())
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
