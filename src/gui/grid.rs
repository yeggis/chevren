//! Geometry of the library: the one content column the heading and the grid
//! share, how many cards fit it, and how a card's status line splits between
//! text and icon buttons. Pure numbers, no drawing.

/// The content column is never wider than this.
pub const CONTENT_MAX_W: f32 = 1600.0;
/// Space at both sides of the column in a wide / narrow window.
pub const SIDE_WIDE: f32 = 24.0;
pub const SIDE_NARROW: f32 = 16.0;
/// Windows at least this wide use `SIDE_WIDE`.
pub const SIDE_BREAK: f32 = 900.0;
/// Horizontal gap between cards.
pub const GAP_X: f32 = 16.0;
/// Vertical gap: a row's status line to the next row's thumbnail.
pub const GAP_Y: f32 = 24.0;
/// The narrowest a card gets before a column is dropped.
pub const MIN_CARD_W: f32 = 240.0;
pub const MAX_COLS: usize = 5;

/// Space between thumbnail and title, and between title and status row.
pub const CARD_GAP: f32 = 8.0;
/// Room kept for a card title: two lines, so status rows line up.
pub const TITLE_H: f32 = 40.0;
/// The status row's height.
pub const ROW_H: f32 = 28.0;

/// A card's icon button (square), the gap between them, and the least gap
/// between the status text and the first button.
pub const ICON_BTN: f32 = 28.0;
pub const ICON_GAP: f32 = 4.0;
pub const TEXT_BTN_GAP: f32 = 12.0;

/// `(left, width)` of the content column inside a scroll area `full_w` wide
/// (left is measured from the area's left edge).
pub fn column(full_w: f32) -> (f32, f32) {
    let full_w = full_w.max(0.0);
    let side = if full_w >= SIDE_BREAK {
        SIDE_WIDE
    } else {
        SIDE_NARROW
    };
    let w = (full_w - 2.0 * side).clamp(0.0, CONTENT_MAX_W);
    ((full_w - w) / 2.0, w)
}

/// `(columns, card width)` for a content width.
pub fn layout(content_w: f32) -> (usize, f32) {
    let fit = ((content_w + GAP_X) / (MIN_CARD_W + GAP_X)).floor();
    let cols = if fit.is_finite() {
        (fit as i64).clamp(1, MAX_COLS as i64) as usize
    } else {
        1
    };
    let card_w = (content_w - GAP_X * (cols as f32 - 1.0)) / cols as f32;
    (cols, card_w.max(0.0))
}

/// A card's height: 16:9 thumbnail, title room, status row.
pub fn card_height(card_w: f32) -> f32 {
    card_w * 9.0 / 16.0 + CARD_GAP + TITLE_H + CARD_GAP + ROW_H
}

/// Status row split for `actions` icon buttons (the `⋯` menu comes on top):
/// `(widest the text may be, width the buttons take)`.
pub fn status_row(card_w: f32, actions: usize) -> (f32, f32) {
    let n = actions as f32 + 1.0;
    let buttons_w = n * ICON_BTN + (n - 1.0) * ICON_GAP;
    ((card_w - buttons_w - TEXT_BTN_GAP).max(0.0), buttons_w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_edges_by_window_width() {
        // 1900: capped at 1600 and centred; 1100: 24 at each side; 700: 16.
        let (left, w) = column(1900.0);
        assert_eq!((w, left), (1600.0, 150.0));
        let (left, w) = column(1100.0);
        assert_eq!((left, w), (24.0, 1052.0));
        let (left, w) = column(700.0);
        assert_eq!((left, w), (16.0, 668.0));
        assert_eq!(column(900.0).0, 24.0);
        assert_eq!(column(899.0).0, 16.0);
        assert_eq!(column(0.0), (0.0, 0.0));
    }

    #[test]
    fn grid_columns_by_width() {
        for (full, cols) in [(1900.0, 5), (1100.0, 4), (700.0, 2), (500.0, 1), (200.0, 1)] {
            let (_, w) = column(full);
            let (c, card_w) = layout(w);
            assert_eq!(c, cols, "width {full}");
            if full >= 500.0 {
                assert!(card_w >= MIN_CARD_W, "width {full}: {card_w}");
            }
            // Cards and gaps fill the column exactly.
            let used = card_w * c as f32 + GAP_X * (c as f32 - 1.0);
            assert!((used - w).abs() < 0.01 || card_w == 0.0);
        }
        assert!((layout(1600.0).1 - 307.2).abs() < 0.01);
        assert!(layout(0.0).1 >= 0.0);
        assert!(layout(-5.0).1 >= 0.0);
        assert!(layout(f32::NAN).1 >= 0.0);
    }

    #[test]
    fn edges_line_up_with_the_window() {
        for full in [1900.0_f32, 1100.0, 700.0] {
            let (left, w) = column(full);
            let (cols, card_w) = layout(w);
            let last_right = left + (cols as f32) * card_w + (cols as f32 - 1.0) * GAP_X;
            assert!((last_right - (left + w)).abs() < 0.01);
            let side = if full >= SIDE_BREAK { 24.0 } else { 16.0 };
            assert!(full - last_right >= side - 0.01, "{full}");
        }
    }

    #[test]
    fn status_text_room_and_icon_row() {
        // Worst case: two actions plus the menu in a 240 px card.
        let (room, btns) = status_row(240.0, 2);
        assert_eq!((room, btns), (136.0, 92.0));
        assert_eq!(status_row(240.0, 0).1, ICON_BTN);
        // The text never reaches the buttons.
        for n in 0..=2 {
            let (room, btns) = status_row(300.0, n);
            assert!(room + TEXT_BTN_GAP + btns <= 300.0 + 0.01);
        }
        assert_eq!(status_row(40.0, 2).0, 0.0);
    }

    #[test]
    fn card_height_adds_up() {
        let h = card_height(320.0);
        assert!((h - (180.0 + 8.0 + 40.0 + 8.0 + 28.0)).abs() < 0.01);
    }
}
