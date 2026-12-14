//! Geometry of the library: how many cards fit the content column (which
//! `shell::content_width` gives), how wide they are, how tall, and how a
//! card's status row splits between chip and icon buttons. Pure numbers.

/// Horizontal gap between cards.
pub const GAP_X: f32 = 16.0;
/// Vertical gap: a row's status line to the next row's thumbnail.
pub const GAP_Y: f32 = 28.0;
/// The narrowest a card gets before a column is dropped.
pub const MIN_CARD_W: f32 = 240.0;
pub const MAX_COLS: usize = 5;

/// Space between thumbnail and title (Figma: first line 14 px under it).
pub const TITLE_TOP: f32 = 10.0;
/// Room kept for a card title: two lines of `TITLE_LH`, so every row lines up.
pub const TITLE_H: f32 = 40.0;
/// A title line's height (Figma: 20 px pitch, egui's default is 17).
pub const TITLE_LH: f32 = 20.0;
/// Space between the title room and the channel row.
pub const CHANNEL_TOP: f32 = 9.0;
/// The channel row (20 px avatar); its place stays when there is no channel.
pub const CHANNEL_H: f32 = 20.0;
/// Space between the channel row and the status row.
pub const CHANNEL_GAP: f32 = 2.0;
/// The status row's height (the chip is 27 px, centred in it).
pub const ROW_H: f32 = 28.0;

/// A card's icon button (square), the gap between them, and the least gap
/// between the status chip and the first button.
pub const ICON_BTN: f32 = 28.0;
pub const ICON_GAP: f32 = 4.0;
pub const TEXT_BTN_GAP: f32 = 8.0;

/// How many cards fit a content width: `clamp(floor((cw+16)/256), 1, 5)`.
pub fn columns(cw: f32) -> usize {
    let fit = ((cw + GAP_X) / (MIN_CARD_W + GAP_X)).floor();
    if fit.is_finite() {
        (fit as i64).clamp(1, MAX_COLS as i64) as usize
    } else {
        1
    }
}

/// A card's width: the cards and gaps fill the row exactly.
pub fn card_width(cw: f32) -> f32 {
    let n = columns(cw) as f32;
    ((cw - GAP_X * (n - 1.0)) / n).max(0.0)
}

/// A card's height: 16:9 thumbnail, title room, channel row, status row.
/// Never depends on what the card holds.
pub fn card_height(card_w: f32) -> f32 {
    card_w * 9.0 / 16.0 + TITLE_TOP + TITLE_H + CHANNEL_TOP + CHANNEL_H + CHANNEL_GAP + ROW_H
}

/// Status row split for `actions` icon buttons (the `⋯` menu comes on top):
/// `(widest the chip may be, width the buttons take)`.
pub fn status_row(card_w: f32, actions: usize) -> (f32, f32) {
    let n = actions as f32 + 1.0;
    let buttons_w = n * ICON_BTN + (n - 1.0) * ICON_GAP;
    ((card_w - buttons_w - TEXT_BTN_GAP).max(0.0), buttons_w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_width_fill_the_row() {
        assert_eq!(columns(1572.), 5);
        assert_eq!(columns(804.), 3);
        assert_eq!(columns(604.), 2);
        let w = card_width(1572.);
        assert!((5. * w + 64. - 1572.).abs() < 0.01);
        assert_eq!(columns(100.), 1);
        assert_eq!(columns(f32::NAN), 1);
        assert!(card_width(-5.0) >= 0.0);
        // Every width: cards plus gaps meet the right edge of the column.
        for cw in [300., 604., 804., 1052., 1572., 1600.] {
            let (n, w) = (columns(cw) as f32, card_width(cw));
            assert!((n * w + GAP_X * (n - 1.) - cw).abs() < 0.01, "{cw}");
            assert!(w >= MIN_CARD_W - 0.01 || cw < MIN_CARD_W);
        }
    }

    #[test]
    fn status_text_room_and_icon_row() {
        // Worst case: two actions plus the menu in a 240 px card.
        let (room, btns) = status_row(240.0, 2);
        assert_eq!((room, btns), (140.0, 92.0));
        assert_eq!(status_row(240.0, 0).1, ICON_BTN);
        for n in 0..=2 {
            let (room, btns) = status_row(300.0, n);
            assert!(room + TEXT_BTN_GAP + btns <= 300.0 + 0.01);
        }
        assert_eq!(status_row(40.0, 2).0, 0.0);
    }

    #[test]
    fn card_height_adds_up() {
        let h = card_height(320.0);
        assert!((h - (180.0 + 10.0 + 40.0 + 9.0 + 20.0 + 2.0 + 28.0)).abs() < 0.01);
        // Figma 1900: 301.6 wide card is about 278 tall.
        assert!((card_height(301.6) - 278.65).abs() < 1.0);
    }
}
