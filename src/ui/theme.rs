//! Light / dark theme. The UI was drawn with fixed light-theme colours; in the
//! dark theme every such colour goes through [`rgb`] / [`map`], which turns
//! light backgrounds dark, dark text light and keeps accents readable.
//! Areas that are dark in both themes (console, Remote Desktop, VNC, charts)
//! hold a [`keep`] guard while they paint.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::Color32;

static DARK: AtomicBool = AtomicBool::new(false);

thread_local! {
    static KEEP: Cell<u32> = const { Cell::new(0) };
}

pub fn set_dark(on: bool) {
    DARK.store(on, Ordering::Relaxed);
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// While alive, colours are used as written (screens that are dark anyway).
pub struct Keep;

pub fn keep() -> Keep {
    KEEP.with(|k| k.set(k.get() + 1));
    Keep
}

impl Drop for Keep {
    fn drop(&mut self) {
        KEEP.with(|k| k.set(k.get().saturating_sub(1)));
    }
}

/// Colour of the status dot of a VM with a power command in progress: blinking
/// yellow. Keeps the window repainting while it is shown.
pub fn pending_blink(ui: &egui::Ui) -> Color32 {
    const HALF_PERIOD: f64 = 0.5;
    let t = ui.input(|i| i.time);
    let left = HALF_PERIOD - t % HALF_PERIOD;
    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
    if (t / HALF_PERIOD) as u64 % 2 == 0 {
        Color32::from_rgb(255, 205, 0)
    } else {
        Color32::from_rgba_unmultiplied(255, 205, 0, 50)
    }
}

/// A light-theme colour, adapted to the current theme.
pub fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    map(Color32::from_rgb(r, g, b))
}

/// See [`rgb`]; alpha is kept.
pub fn map(c: Color32) -> Color32 {
    if !is_dark() || KEEP.with(|k| k.get()) > 0 {
        return c;
    }
    to_dark(c)
}

/// The dark-theme counterpart of a light-theme colour.
pub fn to_dark(c: Color32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let (h, s, l) = hsl(r, g, b);
    let (s2, l2) = if s < 0.22 || l < 0.25 {
        // greys and near-black text: lightness mirrored (white panel -> dark
        // panel, dark text -> light text)
        (s, 0.10 + (1.0 - l) * 0.80)
    } else if l > 0.80 {
        // pastel backgrounds -> deep tint of the same hue
        (s * 0.55, 0.16 + (1.0 - l) * 0.6)
    } else {
        // accents and coloured text: bright enough on a dark background
        (s, l.max(0.58))
    };
    let (r2, g2, b2) = from_hsl(h, s2, l2);
    Color32::from_rgba_unmultiplied(r2, g2, b2, a)
}

fn hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    (h, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    (f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

/// egui visuals of the theme.
pub fn visuals(dark: bool) -> egui::Visuals {
    use egui::{Rounding, Stroke};
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let c = |r, g, b| if dark { to_dark(Color32::from_rgb(r, g, b)) } else { Color32::from_rgb(r, g, b) };
    // Classic Windows / XenCenter light palette (and its dark counterpart)
    v.window_fill = c(244, 246, 249);
    v.panel_fill = c(240, 242, 246);
    v.extreme_bg_color = c(255, 255, 255);
    v.faint_bg_color = c(246, 248, 251);
    v.window_stroke = Stroke::new(1.0_f32, c(205, 212, 220));
    v.widgets.noninteractive.bg_fill = c(245, 247, 250);
    v.widgets.noninteractive.weak_bg_fill = c(245, 247, 250);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, c(30, 36, 46));
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c(218, 223, 230));
    v.widgets.inactive.bg_fill = c(238, 241, 245);
    v.widgets.inactive.weak_bg_fill = c(238, 241, 245);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, c(35, 42, 54));
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, c(205, 212, 222));
    v.widgets.inactive.rounding = Rounding::same(3.0);
    v.widgets.hovered.bg_fill = c(222, 238, 253);
    v.widgets.hovered.weak_bg_fill = c(222, 238, 253);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, c(0, 90, 180));
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, c(130, 185, 245));
    v.widgets.hovered.rounding = Rounding::same(3.0);
    v.widgets.active.bg_fill = c(196, 224, 252);
    v.widgets.active.weak_bg_fill = c(196, 224, 252);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, c(0, 70, 150));
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, c(0, 120, 215));
    v.widgets.active.rounding = Rounding::same(3.0);
    v.selection.bg_fill = c(210, 226, 244);
    v.selection.stroke = Stroke::new(1.0_f32, c(0x1E, 0x5A, 0x9C));
    v.hyperlink_color = c(0x1E, 0x5A, 0x9C);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color32) -> f32 {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        (r as f32 + g as f32 + b as f32) / 765.0
    }

    #[test]
    fn dark_theme_swaps_backgrounds_and_text() {
        assert!(lum(to_dark(Color32::WHITE)) < 0.2, "white panel becomes dark");
        assert!(lum(to_dark(Color32::from_rgb(20, 25, 35))) > 0.7, "dark text becomes light");
        let green = to_dark(Color32::from_rgb(20, 160, 60));
        let [r, g, b, _] = green.to_srgba_unmultiplied();
        assert!(g > r && g > b && lum(green) > 0.4, "accent keeps its hue and gets brighter");
        assert_eq!(to_dark(Color32::from_rgba_unmultiplied(255, 255, 255, 100)).a(), 100);
    }

    #[test]
    fn keep_guard_leaves_colours_alone() {
        set_dark(true);
        {
            let _k = keep();
            assert_eq!(map(Color32::WHITE), Color32::WHITE);
        }
        assert_ne!(map(Color32::WHITE), Color32::WHITE);
        set_dark(false);
        assert_eq!(map(Color32::WHITE), Color32::WHITE);
    }
}
