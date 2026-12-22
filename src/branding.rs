//! inXpire brand assets (logo, application icon, colours), embedded in the binary.

use egui::{Color32, TextureHandle, TextureOptions};
use std::sync::OnceLock;

pub const PRODUCT_NAME: &str = "inXpire Hypervisor Control";
pub const COMPANY: &str = "inXpire S.r.l.";
pub const WEBSITE: &str = "https://www.inxpire.it";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Brand blue of the inXpire mark.
pub const BLUE: Color32 = Color32::from_rgb(0x1E, 0x5A, 0x9C);
/// Brand green of the inXpire mark.
#[allow(dead_code)]
pub const GREEN: Color32 = Color32::from_rgb(0x62, 0xB2, 0x46);

const ICON_256: &[u8] = include_bytes!("../assets/icon-256.png");
const ICON_512: &[u8] = include_bytes!("../assets/icon-512.png");
const LOGO_WIDE: &[u8] = include_bytes!("../assets/inxpire-logo.png");

fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((w, h, img.into_raw()))
}

/// Window / taskbar / dock icon.
pub fn window_icon() -> Option<egui::IconData> {
    decode(ICON_256).map(|(width, height, rgba)| egui::IconData { rgba, width, height })
}

fn texture(ctx: &egui::Context, cell: &'static OnceLock<Option<TextureHandle>>, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    cell.get_or_init(|| {
        decode(bytes).map(|(w, h, rgba)| {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            ctx.load_texture(name, img, TextureOptions::LINEAR)
        })
    })
    .clone()
}

/// Horizontal "mark | inXpire" logo.
pub fn logo_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    static CELL: OnceLock<Option<TextureHandle>> = OnceLock::new();
    texture(ctx, &CELL, "inxpire_logo", LOGO_WIDE)
}

/// Square mark only.
pub fn mark_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    static CELL: OnceLock<Option<TextureHandle>> = OnceLock::new();
    texture(ctx, &CELL, "inxpire_mark", ICON_256)
}

/// Square mark at 512 px, for large placements.
pub fn mark_large_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    static CELL: OnceLock<Option<TextureHandle>> = OnceLock::new();
    texture(ctx, &CELL, "inxpire_mark_512", ICON_512)
}

/// Draw the wide logo scaled to `height` points.
pub fn logo(ui: &mut egui::Ui, height: f32) -> egui::Response {
    match logo_texture(ui.ctx()) {
        Some(tex) => {
            let s = tex.size_vec2();
            ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(s.x * height / s.y, height)))
        }
        None => ui.label(egui::RichText::new("inXpire").strong().color(BLUE)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_assets_decode() {
        let icon = super::window_icon().expect("icon decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert!(super::decode(super::LOGO_WIDE).is_some());
    }
}
