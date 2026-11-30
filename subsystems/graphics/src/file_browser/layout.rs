//! Size arithmetic of the file browser view, separate from LVGL so that host tests can check it.
//!
//! The list is a virtual list: the page has `count` entries of `row_height` pixels, but only a pool
//! of row objects exists. Two spacers above and below the pool give the list the height of the
//! whole page, so the scroll position maps to the first entry that the pool shows.

use super::model::PAGE_SIZE;

/// Screens narrower or lower than this use the compact layout.
pub(crate) const REGULAR_MINIMUM_WIDTH: i32 = 320;
pub(crate) const REGULAR_MINIMUM_HEIGHT: i32 = 240;

/// The smallest pool: one partly visible row above and below the focused row.
pub(crate) const MINIMUM_POOL: usize = 3;

/// Pixel sizes of one layout, computed from the browser size and the font line heights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Metrics {
    pub compact: bool,
    /// Padding of the browser and space between its bars.
    pub padding: i32,
    /// Space between the controls of a bar.
    pub gap: i32,
    /// Height of one list row, separator included.
    pub row_height: i32,
    /// Horizontal padding of a row.
    pub row_padding: i32,
    /// Width and height of an icon button.
    pub control: i32,
}

impl Metrics {
    /// `line_height` is the line height of the regular font, `small_line_height` the one of the
    /// small font that the compact layout uses.
    pub(crate) fn new(width: i32, height: i32, line_height: i32, small_line_height: i32) -> Self {
        let compact = width < REGULAR_MINIMUM_WIDTH || height < REGULAR_MINIMUM_HEIGHT;
        if compact {
            Self {
                compact,
                padding: 2,
                gap: 2,
                // One text line, 3 pixels above and below, and the separator.
                row_height: small_line_height + 2 * 3 + 1,
                row_padding: 4,
                control: small_line_height + 2 * 4,
            }
        } else {
            Self {
                compact,
                padding: 6,
                gap: 4,
                row_height: line_height + 2 * 8 + 1,
                row_padding: 8,
                control: line_height + 2 * 8,
            }
        }
    }

    /// Row objects for a list of `list_height` pixels: the rows that can be visible at the same
    /// time, plus one for the row that enters while the list scrolls.
    pub(crate) fn pool(&self, list_height: i32) -> usize {
        let row_height = self.row_height.max(1);
        let visible = (list_height.max(0) + row_height - 1) / row_height;
        (visible as usize + 1).clamp(MINIMUM_POOL, PAGE_SIZE)
    }

    /// The page index of the entry that the first pool row shows at scroll position `scroll`.
    pub(crate) fn first(&self, scroll: i32, count: usize, pool: usize) -> usize {
        let first = (scroll.max(0) / self.row_height.max(1)) as usize;
        first.min(count.saturating_sub(pool))
    }

    /// The scroll position that shows `entry` completely, moves as little as possible from
    /// `scroll`, and keeps one pool row above and below `entry` when the page has more entries
    /// there. The keypad and the encoder can then always move the focus to the next row.
    pub(crate) fn scroll_to(
        &self,
        entry: usize,
        scroll: i32,
        list_height: i32,
        count: usize,
        pool: usize,
    ) -> i32 {
        let row_height = self.row_height.max(1);
        let top = entry as i32 * row_height;
        let bottom = top + row_height;
        let mut scroll = scroll.min(top).max(bottom - list_height);
        if entry > 0 && scroll / row_height >= entry as i32 {
            // The entry is in the first pool row: show half of the entry above it.
            scroll = (top - row_height / 2).max(bottom - list_height);
        }
        if entry + 1 < count && entry as i32 - scroll / row_height >= pool as i32 - 1 {
            // The entry is in the last pool row: move it up by one row.
            scroll = ((entry as i32 + 2 - pool as i32) * row_height).max(bottom - list_height);
        }
        let maximum = (count as i32 * row_height - list_height).max(0);
        scroll.clamp(0, maximum)
    }

    /// Heights of the spacers above and below the pool.
    pub(crate) fn spacers(&self, first: usize, count: usize, pool: usize) -> (i32, i32) {
        let below = count.saturating_sub(first + pool);
        (
            first as i32 * self.row_height,
            below as i32 * self.row_height,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Line heights of the regular (14 px) and small (10 px) Montserrat fonts.
    const LINE: i32 = 16;
    const SMALL_LINE: i32 = 12;

    #[test]
    fn small_screens_use_the_compact_layout() {
        for (width, height, compact) in [
            (480, 320, false),
            (320, 480, false),
            (320, 240, false),
            (240, 240, true),
            (240, 135, true),
            (160, 120, true),
        ] {
            assert_eq!(
                Metrics::new(width, height, LINE, SMALL_LINE).compact,
                compact,
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn the_pool_is_the_visible_rows_plus_one() {
        let metrics = Metrics::new(480, 320, LINE, SMALL_LINE);
        assert_eq!(metrics.row_height, 33);
        assert_eq!(metrics.pool(33 * 6), 7);
        assert_eq!(metrics.pool(33 * 6 + 1), 8);
        assert_eq!(metrics.pool(10), MINIMUM_POOL);
        assert_eq!(metrics.pool(10_000), PAGE_SIZE);
    }

    #[test]
    fn the_first_row_follows_the_scroll_position_and_stays_in_the_page() {
        let metrics = Metrics::new(160, 120, LINE, SMALL_LINE);
        let row = metrics.row_height;
        assert_eq!(metrics.first(0, 16, 4), 0);
        assert_eq!(metrics.first(row * 3 + row / 2, 16, 4), 3);
        assert_eq!(metrics.first(row * 20, 16, 4), 12);
        assert_eq!(metrics.first(row * 3, 2, 4), 0);
    }

    #[test]
    fn focused_entries_keep_a_neighbour_row_on_each_side() {
        let metrics = Metrics::new(480, 320, LINE, SMALL_LINE);
        let row = metrics.row_height;
        let height = row * 6 + row / 2;
        let pool = metrics.pool(height);
        for entry in 0..16 {
            let scroll = metrics.scroll_to(entry, 0, height, 16, pool);
            let first = metrics.first(scroll, 16, pool);
            let index = entry - first;
            assert!(
                scroll <= entry as i32 * row,
                "entry {entry} starts below the top"
            );
            assert!(
                scroll + height >= (entry as i32 + 1) * row,
                "entry {entry} ends above the bottom"
            );
            assert!(entry == 0 || index >= 1, "entry {entry} has no row above");
            assert!(
                entry == 15 || index + 1 < pool,
                "entry {entry} has no row below"
            );
        }
    }

    #[test]
    fn spacers_and_pool_cover_the_page() {
        let metrics = Metrics::new(240, 135, LINE, SMALL_LINE);
        let (above, below) = metrics.spacers(5, 16, 6);
        assert_eq!(
            above + below + 6 * metrics.row_height,
            16 * metrics.row_height
        );
        assert_eq!(metrics.spacers(0, 3, 6), (0, 0));
    }
}
