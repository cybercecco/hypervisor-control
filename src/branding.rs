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

/// Window of a session or console detached from the main one.
pub fn session_window(title: &str) -> egui::ViewportBuilder {
    static ICON: std::sync::OnceLock<Option<std::sync::Arc<egui::IconData>>> = std::sync::OnceLock::new();
    let b = egui::ViewportBuilder::default()
        .with_app_id("inxpire-xcp-control")
        .with_title(format!("{} - inXpire Hypervisor Control", title))
        .with_inner_size([1100.0, 740.0])
        .with_min_inner_size([480.0, 320.0]);
    match ICON.get_or_init(|| window_icon().map(std::sync::Arc::new)) {
        Some(icon) => b.with_icon(icon.clone()),
        None => b,
    }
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

/// The application mark, `size` points wide, centred on `centre` over a soft brand-blue halo.
pub fn mark_with_halo(ui: &egui::Ui, centre: egui::Pos2, size: f32) {
    use egui::{Color32, Rect, Vec2};
    let painter = ui.painter();
    let (glow, a): ([u8; 3], u16) = if crate::ui::theme::is_dark() { ([30, 90, 156], 6) } else { ([200, 222, 248], 12) };
    let pm = |c: u8| (c as u16 * a / 255) as u8;
    for i in 0..10 {
        let r = size * (0.95 - i as f32 * 0.04);
        painter.circle_filled(centre, r, Color32::from_rgba_premultiplied(pm(glow[0]), pm(glow[1]), pm(glow[2]), a as u8));
    }
    match mark_large_texture(ui.ctx()) {
        Some(tex) => {
            let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            painter.image(tex.id(), Rect::from_center_size(centre, Vec2::splat(size)), uv, Color32::WHITE);
        }
        None => {
            painter.text(centre, egui::Align2::CENTER_CENTER, "inXpire", egui::FontId::proportional(size * 0.3), BLUE);
        }
    }
}
