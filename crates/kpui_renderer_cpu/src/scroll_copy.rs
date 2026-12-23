// @author kongweiguang

//! Safe physical-pixel framebuffer shifting with exact exposed-edge damage.

use kpui_scene::DamageRect;

use crate::RgbaBuffer;

/// Shifts framebuffer contents and returns non-overlapping strips that now need redraw.
///
/// Rows are copied in vertical overlap order and each row uses memmove semantics, so all four
/// shift directions preserve source pixels. Large shifts clear the full logical contents by
/// reporting the complete viewport as damage; callers repaint those pixels before presentation.
pub fn scroll_copy_shift(buffer: &mut RgbaBuffer, dx: i32, dy: i32) -> [Option<DamageRect>; 2] {
    let width = buffer.width();
    let height = buffer.height();
    if dx == 0 && dy == 0 {
        return [None, None];
    }
    let shift_x = dx.unsigned_abs();
    let shift_y = dy.unsigned_abs();
    let copy_width = width.saturating_sub(shift_x);
    let copy_height = height.saturating_sub(shift_y);
    if copy_width > 0 && copy_height > 0 {
        copy_overlap(buffer, dx, dy, shift_x, shift_y, copy_width, copy_height);
    }
    exposed_strips(width, height, dx, dy, shift_x, shift_y)
}

/// Copies the shared source/destination rectangle in an order that cannot overwrite future rows.
fn copy_overlap(
    buffer: &mut RgbaBuffer,
    dx: i32,
    dy: i32,
    shift_x: u32,
    shift_y: u32,
    copy_width: u32,
    copy_height: u32,
) {
    let width = buffer.width() as usize;
    let bytes = buffer.bytes_mut();
    let source_x = if dx < 0 { shift_x as usize } else { 0 };
    let target_x = if dx > 0 { shift_x as usize } else { 0 };
    let source_y = if dy < 0 { shift_y as usize } else { 0 };
    let target_y = if dy > 0 { shift_y as usize } else { 0 };
    let row_bytes = copy_width as usize * 4;
    for offset in 0..copy_height as usize {
        let row = if dy > 0 {
            copy_height as usize - offset - 1
        } else {
            offset
        };
        let source = (source_y + row) * width * 4 + source_x * 4;
        let target = (target_y + row) * width * 4 + target_x * 4;
        bytes.copy_within(source..source + row_bytes, target);
    }
}

/// Builds left/right then top/bottom damage without double-counting corner pixels.
fn exposed_strips(
    width: u32,
    height: u32,
    dx: i32,
    dy: i32,
    shift_x: u32,
    shift_y: u32,
) -> [Option<DamageRect>; 2] {
    let width_i32 = width as i32;
    let height_i32 = height as i32;
    let horizontal = if dx > 0 {
        Some(DamageRect::new(0, 0, shift_x.min(width) as i32, height_i32))
    } else if dx < 0 {
        let start = width.saturating_sub(shift_x) as i32;
        Some(DamageRect::new(start, 0, width_i32, height_i32))
    } else {
        None
    };
    let remaining_x = if dx > 0 {
        (shift_x.min(width) as i32, width_i32)
    } else if dx < 0 {
        (0, width.saturating_sub(shift_x) as i32)
    } else {
        (0, width_i32)
    };
    let vertical = if dy > 0 {
        Some(DamageRect::new(
            remaining_x.0,
            0,
            remaining_x.1,
            shift_y.min(height) as i32,
        ))
    } else if dy < 0 {
        Some(DamageRect::new(
            remaining_x.0,
            height.saturating_sub(shift_y) as i32,
            remaining_x.1,
            height_i32,
        ))
    } else {
        None
    };
    [horizontal, vertical.filter(|rect| !rect.is_empty())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::Color;

    /// Confirms all four directions preserve the overlap and expose disjoint edge strips.
    #[test]
    fn shifts_copy_overlap_and_report_non_overlapping_damage() {
        for (dx, dy) in [(2, 1), (-2, 1), (2, -1), (-2, -1)] {
            let mut buffer = RgbaBuffer::new(5, 4, Color::TRANSPARENT).unwrap();
            for y in 0..4 {
                for x in 0..5 {
                    let offset = (y * 5 + x) * 4;
                    buffer.bytes_mut()[offset..offset + 4]
                        .copy_from_slice(&[x as u8, y as u8, 0, 255]);
                }
            }
            let damage = scroll_copy_shift(&mut buffer, dx, dy);
            let source_x = if dx < 0 { (-dx) as usize } else { 0 };
            let source_y = if dy < 0 { (-dy) as usize } else { 0 };
            let target_x = if dx > 0 { dx as usize } else { 0 };
            let target_y = if dy > 0 { dy as usize } else { 0 };
            for y in 0..3 {
                for x in 0..3 {
                    let actual = buffer
                        .pixel((target_x + x) as u32, (target_y + y) as u32)
                        .unwrap()
                        .to_rgba8_premul();
                    assert_eq!(actual, [(source_x + x) as u8, (source_y + y) as u8, 0, 255]);
                }
            }
            if let (Some(first), Some(second)) = (damage[0], damage[1]) {
                assert!(!first.intersects(&second));
            }
        }
    }
}
