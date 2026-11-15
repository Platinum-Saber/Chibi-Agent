//! Where the cat sits: the primary monitor's work area, bottom-left, feet on the taskbar's top edge.

/// 4x at 96 dpi (a 64 px window), rounded per monitor DPI: 5x at 120, 6x at 144.
pub fn scale_for_dpi(dpi: u32) -> usize {
    ((4 * dpi as usize + 48) / 96).max(1)
}

/// Top-left of the window for a work area (left, top, right, bottom). 12 px (at 96 dpi) in from the
/// left; the sheet's last row is empty, so the window hangs one sprite pixel over the edge to put her
/// feet on it.
pub fn home(work: (i32, i32, i32, i32), dpi: u32, scale: usize) -> (i32, i32) {
    let side = (crate::sheet::SIZE * scale) as i32;
    (work.0 + 12 * dpi as i32 / 96, work.3 - side + scale as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales() {
        assert_eq!(scale_for_dpi(96), 4);
        assert_eq!(scale_for_dpi(120), 5);
        assert_eq!(scale_for_dpi(144), 6);
        assert_eq!(scale_for_dpi(192), 8);
        assert_eq!(scale_for_dpi(10), 1);
    }

    #[test]
    fn bottom_left_of_the_work_area() {
        // 1920 x 1080 with a 48 px taskbar at the bottom
        assert_eq!(home((0, 0, 1920, 1032), 96, 4), (12, 1032 - 64 + 4));
        // a second monitor to the left doesn't matter: the work area is the primary's
        assert_eq!(home((0, 0, 2560, 1380), 144, 6), (18, 1380 - 96 + 6));
    }
}
