//! App brand: window icon and the in-app mark (sidebar 32 px, first run 48 px).

use eframe::egui;

const ICON_256: &[u8] = include_bytes!("../../assets/icon/hicolor/256x256/apps/chevren.png");
const MARK_32: &[u8] = include_bytes!("../../assets/icon/hicolor/32x32/apps/chevren.png");
const MARK_48: &[u8] = include_bytes!("../../assets/icon/hicolor/48x48/apps/chevren.png");

fn decode(png: &[u8]) -> (usize, usize, Vec<u8>) {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("embedded icon is a valid PNG")
        .to_rgba8();
    (img.width() as usize, img.height() as usize, img.into_raw())
}

/// The 256 px window icon.
pub fn window_icon() -> egui::IconData {
    let (width, height, rgba) = decode(ICON_256);
    egui::IconData {
        rgba,
        width: width as u32,
        height: height as u32,
    }
}

/// The brand mark as a texture; `size` 32 or 48 (anything else uses 48). Cached per size.
pub fn mark(ctx: &egui::Context, size: u32) -> egui::TextureHandle {
    let (name, png) = if size <= 32 {
        ("chevren-mark-32", MARK_32)
    } else {
        ("chevren-mark-48", MARK_48)
    };
    let id = egui::Id::new(name);
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let (w, h, rgba) = decode(png);
    let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
    let tex = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icon_is_256_rgba() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }

    #[test]
    fn mark_is_cached_per_size() {
        let ctx = egui::Context::default();
        assert_eq!(mark(&ctx, 32).size(), [32, 32]);
        assert_eq!(mark(&ctx, 48).size(), [48, 48]);
        assert_eq!(mark(&ctx, 32).id(), mark(&ctx, 32).id());
    }
}
