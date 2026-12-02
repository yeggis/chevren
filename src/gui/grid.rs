//! Geometry of the library grid: how many cards fit a width and how a card's
//! status line splits between text and buttons. Pure numbers, no drawing.

use super::launcher::CardButton;

/// Space at the window's left and right edge.
pub const MARGIN: f32 = 16.0;
/// Horizontal gap between cards.
pub const GAP_X: f32 = 8.0;
/// Vertical gap between card rows.
pub const GAP_Y: f32 = 12.0;
/// The narrowest a card gets before a column is dropped.
pub const MIN_CARD_W: f32 = 260.0;
pub const MAX_COLS: usize = 5;

/// A card button's width and height; the buttons never shrink.
pub const BTN_W: f32 = 62.0;
pub const BTN_H: f32 = 28.0;
/// The `⋯` menu button's width.
pub const MENU_W: f32 = 28.0;
/// Space between the status text and the buttons, and between buttons.
pub const BTN_GAP: f32 = 6.0;

/// `(columns, card width)` for a content width.
pub fn layout(avail_w: f32) -> (usize, f32) {
    let step = MIN_CARD_W + GAP_X;
    let fit = ((avail_w - 2.0 * MARGIN + GAP_X) / step).floor();
    let cols = if fit.is_finite() {
        (fit as i64).clamp(1, MAX_COLS as i64) as usize
    } else {
        1
    };
    let card_w = (avail_w - 2.0 * MARGIN - GAP_X * (cols as f32 - 1.0)) / cols as f32;
    (cols, card_w.max(0.0))
}

/// Status row split: `(widest the text may be, width the buttons take)`.
/// The buttons (action buttons plus the menu) keep their size; the text
/// gives way.
pub fn status_row(card_w: f32, text_w: f32, buttons: &[CardButton]) -> (f32, f32) {
    let buttons_w = MENU_W + buttons.len() as f32 * (BTN_W + BTN_GAP);
    let room = (card_w - buttons_w - BTN_GAP).max(0.0);
    (text_w.min(room), buttons_w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_columns_by_width() {
        for (w, cols) in [(1920.0, 5), (1100.0, 4), (700.0, 2), (500.0, 1), (200.0, 1)] {
            let (c, card_w) = layout(w);
            assert_eq!(c, cols, "width {w}");
            assert!(card_w >= 0.0);
            if w >= 500.0 {
                assert!(card_w >= MIN_CARD_W, "width {w}: {card_w}");
            }
            // The cards and gaps fill the content width exactly.
            if w >= 200.0 {
                let used = card_w * c as f32 + GAP_X * (c as f32 - 1.0) + 2.0 * MARGIN;
                assert!((used - w).abs() < 0.01 || card_w == 0.0);
            }
        }
        assert!(layout(0.0).1 >= 0.0);
        assert!(layout(-5.0).1 >= 0.0);
    }

    #[test]
    fn narrow_card_keeps_buttons() {
        let two = [CardButton::Pause, CardButton::Cancel];
        let (wide_text, wide_btns) = status_row(400.0, 150.0, &two);
        let (narrow_text, narrow_btns) = status_row(260.0, 150.0, &two);
        assert_eq!(wide_btns, narrow_btns);
        assert_eq!(wide_text, 150.0);
        assert!(narrow_text < 150.0 && narrow_text > 0.0);
        // Even a card too small for them never makes the buttons smaller.
        let (tiny_text, tiny_btns) = status_row(40.0, 150.0, &two);
        assert_eq!((tiny_text, tiny_btns), (0.0, wide_btns));
        // No action buttons: only the menu is kept.
        assert_eq!(status_row(300.0, 10.0, &[]).1, MENU_W);
    }
}
