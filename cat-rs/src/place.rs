//! Where the cat sits: the primary monitor's work area, bottom-left, feet on the taskbar's top edge.

/// 3x at 96 dpi (a 60 px window for the 20 px sprite), rounded per monitor DPI: 4x at 120, 5x at 144.
pub fn scale_for_dpi(dpi: u32) -> usize {
    ((3 * dpi as usize + 48) / 96).max(1)
}

/// Top-left of the window for a work area (left, top, right, bottom). 12 px (at 96 dpi) in from the
/// left; the sheet's last row holds only the drop shadow, so the window hangs one sprite pixel over the
/// edge to put her feet on it.
pub fn home(work: (i32, i32, i32, i32), dpi: u32, scale: usize) -> (i32, i32) {
    let side = (crate::sheet::SIZE * scale) as i32;
    (work.0 + 12 * dpi as i32 / 96, work.3 - side + scale as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales() {
        assert_eq!(scale_for_dpi(96), 3);
        assert_eq!(scale_for_dpi(120), 4);
        assert_eq!(scale_for_dpi(144), 5);
        assert_eq!(scale_for_dpi(192), 6);
        assert_eq!(scale_for_dpi(10), 1);
    }

    #[test]
    fn bottom_left_of_the_work_area() {
        // 1920 x 1080 with a 48 px taskbar at the bottom
        assert_eq!(home((0, 0, 1920, 1032), 96, 3), (12, 1032 - 60 + 3));
        assert_eq!(home((0, 0, 2560, 1380), 144, 5), (18, 1380 - 100 + 5));
    }
}
