//! inXpire brand assets (logo, application icon, colours), embedded in the binary.

use crate::ui::theme::Bold as _;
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
    // Legacy always had the logo for light backgrounds
    if crate::ui::theme::is_dark() && !crate::ui::theme::is_legacy() {
        static DARK: OnceLock<Option<TextureHandle>> = OnceLock::new();
        return texture(ctx, &DARK, "inxpire_logo_dark", include_bytes!("../assets/brand/logo-dark-600.png"));
    }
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

/// Globe of the Glass backdrop, with its aura.
pub fn globe_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    static CELL: OnceLock<Option<TextureHandle>> = OnceLock::new();
    CELL.get_or_init(|| {
        let (w, h, rgba) = decode(include_bytes!("../assets/brand/globe-backdrop.png"))?;
        // Premultiplied as written: `from_rgba_unmultiplied` works in linear space and makes the faint aura bright
        let pm = |c: u8, a: u8| (c as u16 * a as u16 / 255) as u8;
        let pixels = rgba.chunks_exact(4).map(|p| Color32::from_rgba_premultiplied(pm(p[0], p[3]), pm(p[1], p[3]), pm(p[2], p[3]), p[3])).collect();
        Some(ctx.load_texture("inxpire_globe", egui::ColorImage { size: [w as usize, h as usize], pixels }, TextureOptions::LINEAR))
    })
    .clone()
}

/// Mark of the company, for small placements.
fn company_mark_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    static CELL: OnceLock<Option<TextureHandle>> = OnceLock::new();
    texture(ctx, &CELL, "inxpire_company_mark", include_bytes!("../assets/brand/inxpire-mark-64.png"))
}

/// Application mark at 64 px, for small placements.
pub fn mark_small_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    static CELL: OnceLock<Option<TextureHandle>> = OnceLock::new();
    texture(ctx, &CELL, "inxpire_mark_64", include_bytes!("../assets/brand/favicon-64.png"))
}

/// "inXpire It-Solutions" in the colours for the current theme.
fn wordmark_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    static LIGHT: OnceLock<Option<TextureHandle>> = OnceLock::new();
    static DARK: OnceLock<Option<TextureHandle>> = OnceLock::new();
    static WHITE: OnceLock<Option<TextureHandle>> = OnceLock::new();
    if crate::ui::theme::is_glass() {
        texture(ctx, &WHITE, "inxpire_wordmark_white", include_bytes!("../assets/brand/inxpire-wordmark-white.png"))
    } else if crate::ui::theme::is_dark() {
        texture(ctx, &DARK, "inxpire_wordmark_dark", include_bytes!("../assets/brand/inxpire-wordmark-dark.png"))
    } else {
        texture(ctx, &LIGHT, "inxpire_wordmark_light", include_bytes!("../assets/brand/inxpire-wordmark-light.png"))
    }
}

/// Mark, line and wordmark, `height` points tall.
pub fn company_logo(ui: &mut egui::Ui, height: f32) {
    if let Some(tex) = company_mark_texture(ui.ctx()) {
        ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(height, height)));
    }
    let (line, _) = ui.allocate_exact_size(egui::vec2(1.0, height), egui::Sense::hover());
    ui.painter().rect_filled(line, 0.0, crate::ui::theme::tokens().brand);
    if let Some(tex) = wordmark_texture(ui.ctx()) {
        let s = tex.size_vec2();
        ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(s.x * height / s.y, height)));
    }
}

/// Draw the wide logo scaled to `height` points.
pub fn logo(ui: &mut egui::Ui, height: f32) -> egui::Response {
    match logo_texture(ui.ctx()) {
        Some(tex) => {
            let s = tex.size_vec2();
            ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(s.x * height / s.y, height)))
        }
        None => ui.label(egui::RichText::new("inXpire").bold().color(BLUE)),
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
