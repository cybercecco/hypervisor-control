//! Themes. The UI is drawn with the colours of the first light theme; every such
//! colour goes through [`rgb`] / [`map`], which turns it into the colour of the
//! same role (text, border, surface, accent, status...) in the current theme.
//!
//! The palettes come from the inXpire style guide, each one light or dark and
//! with or without Glass (translucent panels over the globe). "Legacy" is the
//! look the app had before: its light colours as written, its dark ones computed
//! by [`to_dark`], square shapes and the fonts of egui.
//!
//! Areas that are dark in every theme (console, Remote Desktop, VNC) hold a
//! [`keep`] guard while they paint.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use egui::{Color32, FontFamily, RichText, Rounding, Stroke};

/// Palettes: name saved in the configuration, name shown.
pub const PALETTES: [(&str, &str); 8] = [
    ("inxpire", "inXpire"),
    ("databeasy", "Databeasy"),
    ("blue", "Ultramarine"),
    ("teal", "Petrol"),
    ("green", "Forest"),
    ("deepPurple", "Violet night"),
    ("grey", "Graphite"),
    (LEGACY, "Legacy"),
];
pub const LEGACY: &str = "legacy";
const LEGACY_AT: usize = PALETTES.len() - 1;

/// Theme chosen by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// Index in [`PALETTES`]
    pub palette: usize,
    pub dark: bool,
    pub glass: bool,
    /// How much of the backdrop shows through the panels, 0 to 100 (Glass)
    pub transparency: u8,
}

/// Sizes of the text, in percent: everything else grows and shrinks with it.
pub const TEXT_SIZES: std::ops::RangeInclusive<u8> = 80..=200;

/// Next text size, by tens, up or down.
pub fn next_text_size(now: u8, up: bool) -> u8 {
    let next = if up { (now / 10 + 1) * 10 } else { (now.div_ceil(10) - 1) * 10 };
    next.clamp(*TEXT_SIZES.start(), *TEXT_SIZES.end())
}

/// Keep the interface at the text size chosen, which Ctrl + and Ctrl - change too.
/// Returns the new size when they did.
pub fn sync_text_size(ctx: &egui::Context, size: u8, first: bool) -> Option<u8> {
    let now = (ctx.zoom_factor() * 100.0).round();
    let new = if first { size } else { now.clamp(0.0, 255.0) as u8 }.clamp(*TEXT_SIZES.start(), *TEXT_SIZES.end());
    if now != new as f32 {
        ctx.set_zoom_factor(new as f32 / 100.0);
    }
    // the consoles that take the keyboard turn it off
    ctx.options_mut(|o| o.zoom_with_keyboard = true);
    (new != size).then_some(new)
}

/// Transparency of Glass in the style guide.
pub const TRANSPARENCY: u8 = 60;
/// Values of the transparency, 0 to 100
const STEPS: usize = 101;

impl Choice {
    /// Unknown palette names (configuration of a newer version) give the first one.
    pub fn new(palette: &str, dark: bool, glass: bool) -> Self {
        let palette = PALETTES.iter().position(|(k, _)| *k == palette).unwrap_or(0);
        Self { palette, dark, glass: glass && palette != LEGACY_AT, transparency: TRANSPARENCY }
    }

    pub fn title(&self) -> String {
        format!("{} {}", PALETTES[self.palette].1, if self.dark { "dark" } else { "light" })
    }

    fn index(self) -> usize {
        // the transparency makes no difference without Glass
        let transparency = if self.glass { self.transparency.min(100) } else { TRANSPARENCY };
        (self.palette * 4 + self.dark as usize * 2 + self.glass as usize) * STEPS + transparency as usize
    }

    fn from_index(i: usize) -> Self {
        let base = i / STEPS;
        Self { palette: base / 4, dark: base & 2 != 0, glass: base & 1 != 0, transparency: (i % STEPS) as u8 }
    }

    /// Opacity of a panel that has `usual` with the usual transparency: none at 100, full at 0.
    fn opacity(self, usual: f32) -> f32 {
        let (o, mid) = (1.0 - self.transparency.min(100) as f32 / 100.0, 1.0 - TRANSPARENCY as f32 / 100.0);
        match self.transparency {
            TRANSPARENCY => usual,
            t if t > TRANSPARENCY => usual * o / mid,
            _ => usual + (1.0 - usual) * (o - mid) / (1.0 - mid),
        }
    }
}

/// Colours of a theme, by role.
#[derive(Debug, Clone, Copy)]
pub struct Tokens {
    pub primary: Color32,
    pub on_primary: Color32,
    pub brand: Color32,
    pub active_bg: Color32,
    pub on_active: Color32,
    pub bg: Color32,
    pub elevated: Color32,
    pub surface: Color32,
    pub hover: Color32,
    pub card: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub track: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub muted: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub on_danger: Color32,
    pub success_bg: Color32,
    pub on_success_bg: Color32,
    pub warning_bg: Color32,
    pub on_warning_bg: Color32,
    pub danger_bg: Color32,
    pub on_danger_bg: Color32,
    pub info_bg: Color32,
    pub on_info_bg: Color32,
    pub neutral_bg: Color32,
    pub on_neutral_bg: Color32,
    /// Page behind the cards
    pub page: Color32,
    /// Windows, menus, tooltips: always opaque
    pub solid: Color32,
    /// Selected rows whose text keeps the normal colours
    pub selected_row: Color32,
    /// Gradient behind the panels (Glass)
    pub backdrop: [Color32; 3],
}

// Generated from the inXpire style guide (tokens.css, themes.css): one row per palette, light then dark.
#[rustfmt::skip]
const ROWS: [[u32; 30]; 14] = [
    [0x171717, 0xFFFFFF, 0x1D5B9C, 0xCBDEF2, 0x0A2540, 0xFAFAFA, 0xFFFFFF, 0xFFFFFF, 0xEBEBEB, 0xF2F2F2, 0xE0E0E0, 0xC4C4C4, 0xD9D9D9, 0x171717, 0x4D4D4D, 0x636363, 0x206C2B, 0x7C5803, 0xB3262B, 0xFFFFFF, 0xA9F5A8, 0x032100, 0xFFDEAE, 0x261A00, 0xFBDCDE, 0x892B2E, 0xC6E7FF, 0x001E2D, 0xD9D9D9, 0x171717], // inxpire light
    [0xEDEDED, 0x000000, 0x9CC3EC, 0x11263D, 0xCBDEF2, 0x000000, 0x121212, 0x121212, 0x292929, 0x1F1F1F, 0x2E2E2E, 0x4A4A4A, 0x3A3A3A, 0xEDEDED, 0xC4C4C4, 0xA1A1A1, 0x8DD88E, 0xF0BF6D, 0xF59A9D, 0x2B0A0B, 0x005316, 0xA9F5A8, 0x5E4100, 0xFFDEAE, 0x4F1C1F, 0xF6BFC1, 0x004C6A, 0xC6E7FF, 0x3A3A3A, 0xEDEDED], // inxpire dark
    [0x1D5B9D, 0xFFFFFF, 0x1D5B9D, 0xE1E7EF, 0x1B2430, 0xF0F2F5, 0xF7F9FB, 0xFFFFFF, 0xE0E4EA, 0xF0F2F5, 0xDDE1E7, 0x7C8696, 0xD5D9DF, 0x15181D, 0x556579, 0x556579, 0x206C2B, 0x7C5803, 0xB3262B, 0xFFFFFF, 0xA9F5A8, 0x032100, 0xFFDEAE, 0x261A00, 0xFBDCDE, 0x892B2E, 0xC6E7FF, 0x001E2D, 0xD5D9DF, 0x15181D], // databeasy light
    [0x5893D4, 0x0A2540, 0x5893D4, 0x2A3441, 0xD7DFEA, 0x111111, 0x1B1B1B, 0x1B1B1B, 0x262626, 0x1E1E1E, 0x2E2E2E, 0x6B7684, 0x2E2E2E, 0xEDEDED, 0x94A3B8, 0x94A3B8, 0x8DD88E, 0xF0BF6D, 0xF59A9D, 0x2B0A0B, 0x005316, 0xA9F5A8, 0x5E4100, 0xFFDEAE, 0x4F1C1F, 0xF6BFC1, 0x004C6A, 0xC6E7FF, 0x2E2E2E, 0xEDEDED], // databeasy dark
    [0x0061A3, 0xFFFFFF, 0x0061A3, 0xD5E3FD, 0x0D1C2E, 0xF7F9FF, 0xF0F4FB, 0xFFFFFF, 0xDFE3EA, 0xEAEEF5, 0xC0C7D3, 0x717783, 0xD7DAE1, 0x191C21, 0x414751, 0x414751, 0x206C2B, 0x7C5803, 0xB3262B, 0xFFFFFF, 0xA9F5A8, 0x032100, 0xFFDEAE, 0x261A00, 0xFBDCDE, 0x892B2E, 0xC6E7FF, 0x001E2D, 0xD7DAE1, 0x191C21], // blue light
    [0xA5C8FF, 0x003258, 0xA5C8FF, 0x3A475C, 0xD5E3FD, 0x15181D, 0x191C21, 0x191C21, 0x32353B, 0x1D2025, 0x414751, 0x8B919D, 0x414751, 0xDFE3EA, 0xC0C7D3, 0xC0C7D3, 0x8DD88E, 0xF0BF6D, 0xF59A9D, 0x2B0A0B, 0x005316, 0xA9F5A8, 0x5E4100, 0xFFDEAE, 0x4F1C1F, 0xF6BFC1, 0x004C6A, 0xC6E7FF, 0x414751, 0xDFE3EA], // blue dark
    [0x006A60, 0xFFFFFF, 0x006A60, 0xC3EAE3, 0x00201C, 0xF1FCFA, 0xEBF6F4, 0xFFFFFF, 0xDAE5E3, 0xE5F0EE, 0xB8CAC7, 0x697B77, 0xD1DCDA, 0x151D1C, 0x3A4A47, 0x3A4A47, 0x206C2B, 0x7C5803, 0xB3262B, 0xFFFFFF, 0xA9F5A8, 0x032100, 0xFFDEAE, 0x261A00, 0xFBDCDE, 0x892B2E, 0xC6E7FF, 0x001E2D, 0xD1DCDA, 0x151D1C], // teal light
    [0x1DDECA, 0x003731, 0x1DDECA, 0x2A4D48, 0xC3EAE3, 0x111918, 0x151D1C, 0x151D1C, 0x2E3635, 0x192120, 0x3A4A47, 0x839491, 0x3A4A47, 0xDAE5E3, 0xB8CAC7, 0xB8CAC7, 0x8DD88E, 0xF0BF6D, 0xF59A9D, 0x2B0A0B, 0x005316, 0xA9F5A8, 0x5E4100, 0xFFDEAE, 0x4F1C1F, 0xF6BFC1, 0x004C6A, 0xC6E7FF, 0x3A4A47, 0xDAE5E3], // teal dark
    [0x246C29, 0xFFFFFF, 0x246C29, 0xD4E8D1, 0x101F0E, 0xF5FBF4, 0xEFF5EE, 0xFFFFFF, 0xDEE4DD, 0xEAEFE9, 0xBFC9BE, 0x71796F, 0xD6DCD5, 0x191D18, 0x414940, 0x414940, 0x206C2B, 0x7C5803, 0xB3262B, 0xFFFFFF, 0xA9F5A8, 0x032100, 0xFFDEAE, 0x261A00, 0xFBDCDE, 0x892B2E, 0xC6E7FF, 0x001E2D, 0xD6DCD5, 0x191D18], // green light
    [0x90D88C, 0x003909, 0x90D88C, 0x3A4B39, 0xD4E8D1, 0x151914, 0x191D18, 0x191D18, 0x313631, 0x1D211C, 0x414940, 0x8A9389, 0x414940, 0xDEE4DD, 0xBFC9BE, 0xBFC9BE, 0x8DD88E, 0xF0BF6D, 0xF59A9D, 0x2B0A0B, 0x005316, 0xA9F5A8, 0x5E4100, 0xFFDEAE, 0x4F1C1F, 0xF6BFC1, 0x004C6A, 0xC6E7FF, 0x414940, 0xDEE4DD], // green dark
    [0x6E4F9C, 0xFFFFFF, 0x6E4F9C, 0xEADEF7, 0x20182A, 0xFBF8FF, 0xF6F2FA, 0xFFFFFF, 0xE5E1E8, 0xF0ECF4, 0xCAC4D1, 0x7A7580, 0xDCD9E0, 0x1D1B20, 0x4A454F, 0x4A454F, 0x206C2B, 0x7C5803, 0xB3262B, 0xFFFFFF, 0xA9F5A8, 0x032100, 0xFFDEAE, 0x261A00, 0xFBDCDE, 0x892B2E, 0xC6E7FF, 0x001E2D, 0xDCD9E0, 0x1D1B20], // deepPurple light
    [0xD8B9FF, 0x3B2168, 0xD8B9FF, 0x4C4358, 0xEADEF7, 0x19171C, 0x1D1B20, 0x1D1B20, 0x363439, 0x211F24, 0x4A454F, 0x948E9A, 0x4A454F, 0xE5E1E8, 0xCAC4D1, 0xCAC4D1, 0x8DD88E, 0xF0BF6D, 0xF59A9D, 0x2B0A0B, 0x005316, 0xA9F5A8, 0x5E4100, 0xFFDEAE, 0x4F1C1F, 0xF6BFC1, 0x004C6A, 0xC6E7FF, 0x4A454F, 0xE5E1E8], // deepPurple dark
    [0x5E5E5E, 0xFFFFFF, 0x5E5E5E, 0xE2E2E2, 0x1B1B1B, 0xF9F9F9, 0xF3F3F3, 0xFFFFFF, 0xE2E2E2, 0xEEEEEE, 0xC6C6C6, 0x777777, 0xDADADA, 0x1B1B1B, 0x474747, 0x474747, 0x206C2B, 0x7C5803, 0xB3262B, 0xFFFFFF, 0xA9F5A8, 0x032100, 0xFFDEAE, 0x261A00, 0xFBDCDE, 0x892B2E, 0xC6E7FF, 0x001E2D, 0xDADADA, 0x1B1B1B], // grey light
    [0xC6C6C6, 0x303030, 0xC6C6C6, 0x474747, 0xE2E2E2, 0x181818, 0x1B1B1B, 0x1B1B1B, 0x353535, 0x1F1F1F, 0x474747, 0x919191, 0x474747, 0xE2E2E2, 0xC6C6C6, 0xC6C6C6, 0x8DD88E, 0xF0BF6D, 0xF59A9D, 0x2B0A0B, 0x005316, 0xA9F5A8, 0x5E4100, 0xFFDEAE, 0x4F1C1F, 0xF6BFC1, 0x004C6A, 0xC6E7FF, 0x474747, 0xE2E2E2], // grey dark
];

/// Glass, per palette: hue of the backdrop, ink of the panels, text on primary, accent.
const GLASS: [[u32; 4]; 7] = [
    [0x1D5B9C, 0x0A2546, 0x0F3A6E, 0xCFE4FB],
    [0x35587F, 0x0A2546, 0x0F3A6E, 0xCFE4FB],
    [0x3A45A8, 0x141A4C, 0x232C80, 0xCFE4FB],
    [0x0B625B, 0x062F2E, 0x07504A, 0xB8F0E8],
    [0x2A6236, 0x0F2F1A, 0x1C4D27, 0xC4F0C6],
    [0x5C3F98, 0x271747, 0x432A78, 0xE2D5FB],
    [0x4D535A, 0x1F2328, 0x2B3036, 0xDFE5EC],
];

fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// egui blends in gamma space: multiplying the bytes gives the opacity that CSS gives.
fn alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a)
}

/// `a` with `share` of it, the rest `b` (opaque colours).
fn mix(a: Color32, b: Color32, share: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 * share + y as f32 * (1.0 - share)).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

impl Tokens {
    /// Not for Legacy, which has no tokens (it gets those of the first palette).
    pub fn of(c: Choice) -> Self {
        let p = c.palette % ROWS.len().min(GLASS.len());
        let r = ROWS[p * 2 + c.dark as usize].map(hex);
        let mut t = Tokens {
            primary: r[0],
            on_primary: r[1],
            brand: r[2],
            active_bg: r[3],
            on_active: r[4],
            bg: r[5],
            elevated: r[6],
            surface: r[7],
            hover: r[8],
            card: r[9],
            border: r[10],
            border_strong: r[11],
            track: r[12],
            text: r[13],
            secondary: r[14],
            muted: r[15],
            success: r[16],
            warning: r[17],
            danger: r[18],
            on_danger: r[19],
            success_bg: r[20],
            on_success_bg: r[21],
            warning_bg: r[22],
            on_warning_bg: r[23],
            danger_bg: r[24],
            on_danger_bg: r[25],
            info_bg: r[26],
            on_info_bg: r[27],
            neutral_bg: r[28],
            on_neutral_bg: r[29],
            page: r[5],
            solid: r[6],
            selected_row: r[3],
            backdrop: [r[5]; 3],
        };
        if c.glass {
            let [hue, ink, on_primary, brand] = GLASS[p].map(hex);
            let (white, night) = (Color32::WHITE, if c.dark { hex(0x020A14) } else { hex(0x001026) });
            let shares = if c.dark { [0.42, 0.18, 0.08] } else { [1.0, 0.65, 0.34] };
            t = Tokens {
                primary: white,
                on_primary,
                brand,
                active_bg: brand,
                on_active: ink,
                bg: ink,
                elevated: alpha(ink, c.opacity(0.46)),
                surface: alpha(ink, c.opacity(0.36)),
                hover: alpha(white, 0.18),
                card: alpha(ink, c.opacity(if c.dark { 0.34 } else { 0.40 })),
                border: alpha(white, 0.28),
                border_strong: alpha(white, 0.58),
                track: alpha(white, 0.20),
                text: white,
                secondary: alpha(white, 0.97),
                muted: alpha(white, 0.93),
                success: hex(0xA9F5A8),
                warning: hex(0xFFF3DC),
                danger: hex(0xFFC9CB),
                on_danger: hex(0x2B0A0B),
                success_bg: hex(0x005316),
                on_success_bg: hex(0xA9F5A8),
                warning_bg: hex(0x5E4100),
                on_warning_bg: hex(0xFFDEAE),
                danger_bg: hex(0x4F1C1F),
                on_danger_bg: hex(0xF6BFC1),
                info_bg: hex(0x004C6A),
                on_info_bg: hex(0xC6E7FF),
                neutral_bg: mix(ink, white, 0.78),
                on_neutral_bg: white,
                page: alpha(ink, c.opacity(0.0)),
                solid: ink,
                selected_row: alpha(brand, 0.14),
                backdrop: shares.map(|s| mix(hue, night, s)),
            };
        }
        t
    }
}

/// Index of the theme in use. Unit tests that do not choose one get Legacy light.
#[cfg(not(test))]
static CURRENT: AtomicUsize = AtomicUsize::new(LEGACY_AT * 4 * STEPS + TRANSPARENCY as usize);
// every test has a thread, and a theme, of its own
#[cfg(test)]
thread_local!(static CURRENT: AtomicUsize = const { AtomicUsize::new(LEGACY_AT * 4 * STEPS + TRANSPARENCY as usize) });

thread_local! {
    static KEEP: Cell<u32> = const { Cell::new(0) };
}

fn index() -> usize {
    #[cfg(test)]
    return CURRENT.with(|c| c.load(Ordering::Relaxed));
    #[cfg(not(test))]
    CURRENT.load(Ordering::Relaxed)
}

/// The theme in use, without its transparency.
fn at() -> usize {
    index() / STEPS
}

pub fn current() -> Choice {
    Choice::from_index(index())
}

pub fn is_legacy() -> bool {
    at() / 4 == LEGACY_AT
}

pub fn is_glass() -> bool {
    at() & 1 != 0
}

/// Text is light on dark: dark themes, and every theme with Glass.
pub fn is_dark() -> bool {
    at() & 3 != 0
}

/// Colours of the current theme.
pub fn tokens() -> &'static Tokens {
    // each one computed when it is first used
    static ALL: [OnceLock<Tokens>; PALETTES.len() * 4 * STEPS] = [const { OnceLock::new() }; PALETTES.len() * 4 * STEPS];
    let i = index();
    ALL[i].get_or_init(|| Tokens::of(Choice::from_index(i)))
}

fn set_current(index: usize) {
    #[cfg(test)]
    CURRENT.with(|c| c.store(index, Ordering::Relaxed));
    #[cfg(not(test))]
    CURRENT.store(index, Ordering::Relaxed);
}

/// Switch the whole app to a theme.
pub fn apply(ctx: &egui::Context, c: Choice) {
    set_current(c.index());
    ctx.set_fonts(fonts(is_legacy()));
    apply_colours(ctx);
}

/// Change only the transparency of Glass: quick enough to follow the mouse.
pub fn apply_transparency(ctx: &egui::Context, percent: u8) {
    set_current(Choice { transparency: percent, ..current() }.index());
    apply_colours(ctx);
}

fn apply_colours(ctx: &egui::Context) {
    let (visuals, legacy) = (visuals(), is_legacy());
    // both styles: egui picks one by itself following the theme of the system
    ctx.all_styles_mut(|s| {
        s.visuals = visuals.clone();
        s.spacing = Default::default();
        if !legacy {
            s.spacing.button_padding = egui::vec2(6.0, 2.0);
            s.spacing.interact_size.y = 20.0;
            s.spacing.menu_margin = egui::Margin::same(8.0);
            s.spacing.window_margin = egui::Margin::same(12.0);
        }
    });
}

/// Family of the headings, buttons and labels in evidence.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Geist, then the fonts of egui for the symbols; Legacy has only the latter.
pub fn fonts(legacy: bool) -> egui::FontDefinitions {
    let mut f = egui::FontDefinitions::default();
    let fallback = f.families[&FontFamily::Proportional].clone();
    let mut family = |latin: (&str, &'static [u8]), ext: (&str, &'static [u8])| {
        let mut names = Vec::new();
        for (name, bytes) in [latin, ext] {
            // Geist is wider than the font of egui, and the tables are as wide as the page
            let tweak = egui::FontTweak { scale: 0.95, ..Default::default() };
            f.font_data.insert(name.into(), egui::FontData::from_static(bytes).tweak(tweak));
            names.push(name.to_string());
        }
        names.extend(fallback.iter().cloned());
        names
    };
    let regular = family(
        ("geist", include_bytes!("../../assets/fonts/Geist-Regular-latin.ttf")),
        ("geist-ext", include_bytes!("../../assets/fonts/Geist-Regular-latin-ext.ttf")),
    );
    let bold = family(
        ("geist-600", include_bytes!("../../assets/fonts/Geist-SemiBold-latin.ttf")),
        ("geist-600-ext", include_bytes!("../../assets/fonts/Geist-SemiBold-latin-ext.ttf")),
    );
    if legacy {
        f.families.insert(semibold(), fallback);
    } else {
        f.families.insert(FontFamily::Proportional, regular);
        f.families.insert(semibold(), bold);
    }
    f
}

/// Text in evidence: heavier type, or only a stronger colour in Legacy.
pub trait Bold {
    fn bold(self) -> Self;
}

impl Bold for RichText {
    fn bold(self) -> Self {
        if is_legacy() {
            self.strong()
        } else {
            self.strong().family(semibold())
        }
    }
}

/// Corner radius drawn as `legacy` before the style guide.
pub fn radius(legacy: f32) -> Rounding {
    Rounding::same(match legacy {
        r if is_legacy() => r,
        r if r <= 2.0 => 10.0,
        r if r <= 3.0 => 8.0,
        r if r <= 4.0 => 10.0,
        _ => 12.0,
    })
}

/// Legacy, or inside an area that is dark in every theme.
fn as_written() -> bool {
    is_legacy() || KEEP.with(|k| k.get()) > 0
}

/// Fill of a main button, and of one that deletes; [`on_primary`] and [`on_danger`] are their text.
pub fn primary(r: u8, g: u8, b: u8) -> Color32 {
    if as_written() { rgb(r, g, b) } else { tokens().primary }
}

pub fn on_primary() -> Color32 {
    if as_written() { map(Color32::WHITE) } else { tokens().on_primary }
}

pub fn danger(r: u8, g: u8, b: u8) -> Color32 {
    if as_written() { rgb(r, g, b) } else { tokens().danger }
}

pub fn on_danger() -> Color32 {
    if as_written() { map(Color32::WHITE) } else { tokens().on_danger }
}

/// Row selected in the trees: fill, border and text.
pub fn active_fill() -> Color32 {
    if is_legacy() { rgb(204, 232, 255) } else { tokens().active_bg }
}

pub fn active_stroke() -> Stroke {
    if is_legacy() { Stroke::new(1.0_f32, rgb(153, 204, 255)) } else { Stroke::NONE }
}

pub fn active_text(r: u8, g: u8, b: u8) -> Color32 {
    if is_legacy() { rgb(r, g, b) } else { tokens().on_active }
}

/// Status dots keep their bright colour in every theme.
pub fn dot(r: u8, g: u8, b: u8) -> Color32 {
    if is_legacy() { rgb(r, g, b) } else { Color32::from_rgb(r, g, b) }
}

/// Fill of the bars around the page and of the tree panel.
pub fn bar(r: u8, g: u8, b: u8) -> Color32 {
    if is_legacy() { rgb(r, g, b) } else { tokens().elevated }
}

/// Page behind the cards: the backdrop shows through with Glass.
pub fn page() -> Color32 {
    if is_glass() { tokens().page } else { page_solid() }
}

/// Page of a window of its own, which has no backdrop.
pub fn page_solid() -> Color32 {
    if is_legacy() { rgb(250, 251, 253) } else { tokens().bg }
}

/// Status label with the text drawn over `color` (a colour already mapped).
pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    if is_legacy() {
        return ui.label(RichText::new(format!(" {} ", text)).size(11.0).strong().color(map(Color32::WHITE)).background_color(color));
    }
    let t = tokens();
    let (fill, on) = match color {
        c if c == t.success => (t.success_bg, t.on_success_bg),
        c if c == t.warning => (t.warning_bg, t.on_warning_bg),
        c if c == t.danger => (t.danger_bg, t.on_danger_bg),
        c if c == t.brand => (t.info_bg, t.on_info_bg),
        _ => (t.neutral_bg, t.on_neutral_bg),
    };
    egui::Frame::none()
        .fill(fill)
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
        .show(ui, |ui| ui.label(RichText::new(text).size(11.0).family(semibold()).color(on)))
        .response
}

/// Card around a group of rows; nothing in Legacy.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if is_legacy() {
        return add(ui);
    }
    let t = tokens();
    egui::Frame::none()
        .fill(t.card)
        .stroke(Stroke::new(1.0_f32, t.border))
        .rounding(radius(6.0))
        .inner_margin(egui::Margin::symmetric(14.0, 12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Check box: the radius of the buttons would make it look like a radio button.
pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, text: impl Into<egui::WidgetText>) -> egui::Response {
    if is_legacy() {
        return ui.checkbox(checked, text);
    }
    let text = text.into();
    let before = ui.style().clone();
    let w = &mut ui.visuals_mut().widgets;
    for v in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        v.rounding = Rounding::same(4.0);
    }
    w.inactive.bg_fill = w.inactive.weak_bg_fill;
    let r = ui.checkbox(checked, text);
    ui.set_style(before);
    r
}

/// Space between the columns of the disk tables, which take the whole width.
pub fn column_gap() -> f32 {
    if is_legacy() { 12.0 } else { 7.0 }
}

/// Progress bar, with a track that shows on a card.
pub fn progress(ui: &mut egui::Ui, bar: egui::ProgressBar) -> egui::Response {
    if is_legacy() {
        return ui.add(bar);
    }
    let before = ui.style().clone();
    ui.visuals_mut().extreme_bg_color = tokens().track;
    let r = ui.add(bar);
    ui.set_style(before);
    r
}

/// Pill of a tab strip or of a segmented control.
pub fn pill(ui: &mut egui::Ui, text: &str, on: bool, min_width: f32) -> egui::Response {
    let t = tokens();
    // not a scope: a child ui does not wrap to the next row
    let before = ui.style().clone();
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    ui.spacing_mut().button_padding = egui::vec2(12.0, 4.0);
    let v = ui.visuals_mut();
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.bg_stroke = Stroke::NONE;
        w.expansion = 0.0;
    }
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    let label = RichText::new(text).size(13.0).family(semibold()).color(if on { t.on_active } else { t.secondary });
    let mut b = egui::Button::new(label).rounding(Rounding::same(14.0)).min_size(egui::vec2(min_width, 27.0));
    if on {
        b = b.fill(t.active_bg);
    }
    let r = ui.add(b);
    ui.set_style(before);
    r
}

/// Backdrop of Glass: gradient, reflections and globe, still. Call before any panel.
/// `left` is the width of the tree panel: the globe is centred on the rest.
pub fn paint_backdrop(ctx: &egui::Context, left: f32) {
    if !is_glass() {
        return;
    }
    let t = tokens();
    let r = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    // One mesh with shared vertices: no seams between the cells at any scale
    let (nx, ny) = (40u32, 28u32);
    let mut mesh = egui::Mesh::default();
    let (dx, dy) = (145f32.to_radians().sin(), -(145f32.to_radians().cos()));
    let len = r.width() * dx.abs() + r.height() * dy.abs();
    for j in 0..=ny {
        for i in 0..=nx {
            let (u, v) = (i as f32 / nx as f32, j as f32 / ny as f32);
            let p = egui::pos2(r.min.x + u * r.width(), r.min.y + v * r.height());
            let d = p - r.center();
            let k = ((d.x * dx + d.y * dy) / len + 0.5).clamp(0.0, 1.0);
            let base = if k < 0.45 { mix(t.backdrop[1], t.backdrop[0], k / 0.45) } else { mix(t.backdrop[2], t.backdrop[1], (k - 0.45) / 0.55) };
            let glow = |cx: f32, cy: f32, rx: f32, ry: f32, end: f32| (1.0 - (((u - cx) / rx).powi(2) + ((v - cy) / ry).powi(2)).sqrt() / end).clamp(0.0, 1.0);
            let c = mix(hex(0x72BF44), base, 0.16 * glow(0.8, 0.2, 0.6, 0.4, 0.65));
            let c = mix(Color32::WHITE, c, 0.05 * glow(0.2, 0.8, 0.35, 0.3, 0.6));
            mesh.colored_vertex(p, c);
        }
    }
    for j in 0..ny {
        for i in 0..nx {
            let a = j * (nx + 1) + i;
            mesh.add_triangle(a, a + 1, a + nx + 1);
            mesh.add_triangle(a + 1, a + nx + 2, a + nx + 1);
        }
    }
    painter.add(mesh);
    let vmin = r.width().min(r.height()) / 100.0;
    let centre = egui::pos2((r.min.x + left + r.max.x) / 2.0, r.center().y - 2.0 * vmin);
    // Shadow under the globe
    let shade = if current().dark { alpha(hex(0x6FB0F2), 0.20) } else { alpha(hex(0x020C1A), 0.35) };
    let at = egui::pos2(centre.x, r.center().y + 41.5 * vmin);
    let mut shadow = egui::Mesh::default();
    shadow.colored_vertex(at, shade);
    let n = 48u32;
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        shadow.colored_vertex(at + egui::vec2(a.cos() * 22.0 * vmin, a.sin() * 2.5 * vmin), Color32::TRANSPARENT);
        shadow.add_triangle(0, i + 1, (i + 1) % n + 1);
    }
    painter.add(shadow);
    if let Some(tex) = crate::branding::globe_texture(ctx) {
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        painter.image(tex.id(), egui::Rect::from_center_size(centre, egui::Vec2::splat(100.0 * vmin)), uv, Color32::WHITE);
    }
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
    if KEEP.with(|k| k.get()) > 0 {
        return c;
    }
    if is_legacy() {
        return if is_dark() { to_dark(c) } else { c };
    }
    by_role(c, tokens(), is_dark())
}

/// The colour of `t` with the role that `c` has in the light drawing of the UI.
fn by_role(c: Color32, t: &Tokens, on_dark: bool) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let chroma = r.max(g).max(b) - r.min(g).min(b);
    let (h, s, l) = hsl(r, g, b);
    let bluish = (0.5..0.72).contains(&h);
    let out = if l > 0.985 {
        t.surface
    } else if l > 0.85 && s > 0.3 && !bluish {
        match h {
            h if !(0.05..0.92).contains(&h) => t.danger_bg,
            h if h < 0.2 => t.warning_bg,
            _ => t.success_bg,
        }
    } else if l < 0.22 || chroma <= 40 {
        match l {
            l if l > 0.955 => t.card,
            l if l > 0.936 => t.surface,
            l if l > 0.90 => t.track,
            l if l > 0.80 => t.border,
            l if l > 0.68 => t.border_strong,
            l if l > 0.33 => t.muted,
            l if l > 0.22 => t.secondary,
            _ => t.text,
        }
    } else if bluish {
        match l {
            l if l > 0.85 => t.selected_row,
            l if l > 0.72 => t.border_strong,
            _ => t.brand,
        }
    } else if (0.72..0.92).contains(&h) {
        // purple: a category, not a role
        let (r, g, b) = from_hsl(h, s, if on_dark { l.max(0.80) } else { l.min(0.45) });
        Color32::from_rgb(r, g, b)
    } else {
        match h {
            h if !(0.055..0.92).contains(&h) => t.danger,
            h if h < 0.2 => t.warning,
            _ => t.success,
        }
    };
    if a == 255 { out } else { alpha(out, a as f32 / 255.0) }
}

/// Legacy: the dark-theme counterpart of a light-theme colour.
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

/// Selected text and list entries.
fn selection_fill(t: &Tokens, glass: bool) -> Color32 {
    if glass { alpha(t.brand, 0.26) } else { t.active_bg }
}

/// egui visuals of the current theme.
fn visuals() -> egui::Visuals {
    if is_legacy() {
        return legacy_visuals(is_dark());
    }
    let t = tokens();
    let glass = is_glass();
    let mut v = if is_dark() { egui::Visuals::dark() } else { egui::Visuals::light() };
    let line = |c| Stroke::new(1.0_f32, c);
    v.window_fill = t.solid;
    v.panel_fill = t.solid;
    v.window_stroke = line(t.border);
    v.window_rounding = Rounding::same(16.0);
    v.menu_rounding = Rounding::same(12.0);
    v.extreme_bg_color = if glass { Color32::from_black_alpha(70) } else if is_dark() { mix(t.surface, Color32::BLACK, 0.6) } else { t.surface };
    v.code_bg_color = if glass { Color32::from_black_alpha(70) } else { t.card };
    v.faint_bg_color = if glass { alpha(Color32::WHITE, 0.05) } else { mix(t.card, t.surface, 0.7) };
    v.hyperlink_color = t.brand;
    v.warn_fg_color = t.warning;
    v.error_fg_color = t.danger;
    // Text selected in a field keeps its own colour: with Glass the fill stays translucent
    v.selection.bg_fill = selection_fill(t, glass);
    v.selection.stroke = line(if glass { t.text } else { t.on_active });
    let button = if glass { alpha(Color32::WHITE, 0.08) } else { t.surface };
    let set = |w: &mut egui::style::WidgetVisuals, fill, stroke, text| {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = line(stroke);
        w.fg_stroke = line(text);
        w.rounding = Rounding::same(8.0);
    };
    set(&mut v.widgets.noninteractive, t.card, t.border, t.text);
    // egui fades disabled widgets towards this one: always opaque
    v.widgets.noninteractive.weak_bg_fill = if glass { mix(t.solid, Color32::WHITE, 0.70) } else if is_dark() { t.border_strong } else { t.border };
    set(&mut v.widgets.inactive, button, t.border_strong, t.text);
    if !glass {
        // rail of the sliders
        v.widgets.inactive.bg_fill = t.track;
    }
    set(&mut v.widgets.hovered, t.hover, t.border_strong, t.text);
    set(&mut v.widgets.active, t.hover, t.brand, t.text);
    set(&mut v.widgets.open, t.hover, t.border_strong, t.text);
    v
}

/// Visuals of the Legacy theme.
fn legacy_visuals(dark: bool) -> egui::Visuals {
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

    /// Changing theme while the app runs gives the same look as starting with it.
    #[test]
    fn a_live_change_leaves_nothing_of_the_theme_before() {
        let look = |themes: &[Choice]| {
            let ctx = egui::Context::default();
            for c in themes {
                apply(&ctx, *c);
                let _ = ctx.run(Default::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| ui.label(RichText::new("x").bold()));
                });
            }
            [egui::Theme::Light, egui::Theme::Dark].map(|t| {
                // equal only to itself in egui: the same one for every context
                static NUMBERS: OnceLock<egui::style::NumberFormatter> = OnceLock::new();
                let mut s = (*ctx.style_of(t)).clone();
                s.number_formatter = NUMBERS.get_or_init(|| s.number_formatter.clone()).clone();
                s
            })
        };
        let glass = Choice::new("inxpire", true, true);
        for dark in [false, true] {
            let legacy = Choice::new(LEGACY, dark, false);
            assert!(look(&[glass, legacy]) == look(&[legacy]), "Legacy after Glass, dark={}", dark);
            for c in all() {
                assert!(look(&[legacy, c]) == look(&[c]), "{} after Legacy", c.title());
            }
        }
    }

    fn all() -> impl Iterator<Item = Choice> {
        (0..LEGACY_AT * 4).map(|i| Choice::from_index(i * STEPS + TRANSPARENCY as usize))
    }

    /// `top` painted over the opaque `under`.
    fn over(top: Color32, under: Color32) -> Color32 {
        let k = 1.0 - top.a() as f32 / 255.0;
        let m = |x: u8, y: u8| (x as f32 + y as f32 * k).round().min(255.0) as u8;
        Color32::from_rgb(m(top.r(), under.r()), m(top.g(), under.g()), m(top.b(), under.b()))
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let y = |c: Color32| {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (a, b) = (y(a), y(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_theme_is_readable() {
        let mut bad = Vec::new();
        for c in all() {
            let t = Tokens::of(c);
            // What can be behind a translucent panel: the gradient, its reflection, the green of the globe
            let grounds: Vec<Color32> = if c.glass {
                let b = t.backdrop[0];
                vec![b, t.backdrop[2], mix(hex(0x72BF44), b, 0.16), mix(hex(0x67B548), b, 0.35), t.solid]
            } else {
                vec![t.bg]
            };
            let mut check = |what: String, fg: Color32, bg: Color32, min: f32| {
                let k = contrast(over(fg, bg), bg);
                if k < min {
                    bad.push(format!("{} glass={}: {} {:.2}", c.title(), c.glass, what, k));
                }
            };
            for g in grounds {
                for (sn, s) in [("card", t.card), ("surface", t.surface), ("elevated", t.elevated), ("selected", t.selected_row)] {
                    // a selected row is in a table, which has the fill of a card or a surface
                    let bg = if sn == "selected" { over(s, over(t.surface, g)) } else { over(s, g) };
                    for (n, fg) in [("text", t.text), ("secondary", t.secondary), ("muted", t.muted), ("brand", t.brand), ("success", t.success), ("warning", t.warning), ("danger", t.danger)] {
                        check(format!("{} on {}", n, sn), fg, bg, if sn == "selected" { 3.0 } else { 4.5 });
                    }
                }
            }
            let on_selection = if c.glass { t.text } else { t.on_active };
            check("selection".into(), on_selection, over(selection_fill(&t, c.glass), over(t.surface, t.backdrop[0])), 4.5);
            for (n, fg, bg) in [
                ("text on success", t.text, t.success_bg),
                ("text on warning", t.text, t.warning_bg),
                ("text on danger", t.text, t.danger_bg),
                ("success on its fill", t.success, t.success_bg),
                ("warning on its fill", t.warning, t.warning_bg),
                ("danger on its fill", t.danger, t.danger_bg),
                ("primary", t.on_primary, t.primary),
                ("danger button", t.on_danger, t.danger),
                ("active", t.on_active, t.active_bg),
                ("success badge", t.on_success_bg, t.success_bg),
                ("warning badge", t.on_warning_bg, t.warning_bg),
                ("danger badge", t.on_danger_bg, t.danger_bg),
                ("info badge", t.on_info_bg, t.info_bg),
                ("neutral badge", t.on_neutral_bg, t.neutral_bg),
            ] {
                check(n.into(), fg, bg, 4.5);
            }
            assert_eq!(t.solid.a(), 255, "windows are opaque");
        }
        assert!(bad.is_empty(), "{} low contrasts:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn colours_get_the_role_they_are_drawn_with() {
        for c in all() {
            let t = Tokens::of(c);
            let role = |r, g, b| by_role(Color32::from_rgb(r, g, b), &t, c.dark || c.glass);
            for (rgb, want) in [
                ((255, 255, 255), t.surface),
                ((245, 248, 252), t.card),
                ((215, 222, 230), t.border),
                ((128, 128, 128), t.muted),
                ((85, 95, 110), t.muted),
                ((20, 30, 45), t.text),
                ((30, 45, 65), t.text),
                ((0, 102, 204), t.brand),
                ((204, 232, 255), t.selected_row),
                ((200, 40, 40), t.danger),
                ((190, 110, 0), t.warning),
                ((180, 80, 0), t.warning),
                ((20, 160, 60), t.success),
                ((255, 245, 220), t.warning_bg),
                ((253, 237, 237), t.danger_bg),
            ] {
                assert_eq!(role(rgb.0, rgb.1, rgb.2), want, "{:?} in {}", rgb, c.title());
            }
            let ground = over(t.card, t.backdrop[0]);
            assert!(contrast(role(142, 68, 173), ground) > 3.5, "purple in {} glass={}", c.title(), c.glass);
        }
    }

    #[test]
    fn choice_from_the_configuration() {
        assert_eq!(Choice::new("", false, true), Choice { palette: 0, dark: false, glass: true, transparency: TRANSPARENCY });
        assert_eq!(Choice::new("not-yet-known", true, false).palette, 0);
        let legacy = Choice::new(LEGACY, true, true);
        assert_eq!((legacy.title().as_str(), legacy.glass), ("Legacy dark", false));
    }

    #[test]
    fn glass_transparency() {
        for dark in [false, true] {
            let t = |transparency| Tokens::of(Choice { transparency, ..Choice::new("inxpire", dark, true) });
            let fills = |t: Tokens| [t.elevated, t.surface, t.card, t.page].map(|c| c.a());
            let ink = t(0).solid;
            assert_eq!(t(TRANSPARENCY).elevated, alpha(ink, 0.46), "the usual look is the one of the style guide");
            assert_eq!(t(TRANSPARENCY).page, Color32::TRANSPARENT);
            assert_eq!(fills(t(0)), [255; 4]);
            assert_eq!(fills(t(100)), [0; 4]);
            for p in 1..=100 {
                let (more, less) = (fills(t(p - 1)), fills(t(p)));
                assert!(more.iter().zip(less).all(|(a, b)| *a >= b), "{p}%");
                assert_eq!(t(p).solid.a(), 255, "windows are opaque");
            }
        }
        // survives in the theme in use; without Glass it makes no difference
        let c = Choice { transparency: 25, ..Choice::new("teal", true, true) };
        assert_eq!(Choice::from_index(c.index()), c);
        assert_eq!(Choice { glass: false, ..c }.index(), Choice::new("teal", true, false).index());
        let ctx = egui::Context::default();
        apply(&ctx, Choice::new("teal", true, true));
        apply_transparency(&ctx, 25);
        assert_eq!(current(), c);
        assert_eq!(ctx.style().visuals.widgets.noninteractive.bg_fill, Tokens::of(c).card);
    }

    #[test]
    fn text_size() {
        assert_eq!([80, 100, 125, 195, 200].map(|s| next_text_size(s, true)), [90, 110, 130, 200, 200]);
        assert_eq!([80, 100, 125, 200].map(|s| next_text_size(s, false)), [80, 90, 120, 190]);
        let ctx = egui::Context::default();
        // the size asked for in a pass is that of the next one
        let pass = |size, first| {
            let mut new = None;
            let _ = ctx.run(Default::default(), |ctx| new = sync_text_size(ctx, size, first));
            let _ = ctx.run(Default::default(), |_| {});
            (new, ctx.zoom_factor())
        };
        assert_eq!(pass(130, true), (None, 1.3));
        assert_eq!(pass(130, false), (None, 1.3));
        let press = |modifiers| {
            let key = egui::Event::Key { key: egui::Key::Plus, physical_key: None, pressed: true, repeat: false, modifiers };
            let _ = ctx.run(egui::RawInput { events: vec![key], modifiers, ..Default::default() }, |_| {});
            let _ = ctx.run(Default::default(), |_| {});
        };
        press(egui::Modifiers::COMMAND);
        assert_eq!(pass(130, false), (Some(140), 1.4));
        // not while a console has the keyboard
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        press(egui::Modifiers::COMMAND);
        assert_eq!(pass(140, false), (None, 1.4));
        // too small, by keyboard or in the configuration
        ctx.set_zoom_factor(0.3);
        let _ = ctx.run(Default::default(), |_| {});
        assert_eq!(pass(140, false), (Some(80), 0.8));
        assert_eq!(pass(0, true), (Some(80), 0.8));
    }

    #[test]
    fn keep_guard_leaves_colours_alone() {
        set_current(Choice::new(LEGACY, true, false).index());
        {
            let _k = keep();
            assert_eq!(map(Color32::WHITE), Color32::WHITE);
        }
        assert_ne!(map(Color32::WHITE), Color32::WHITE);
        set_current(Choice::new(LEGACY, false, false).index());
        assert_eq!(map(Color32::WHITE), Color32::WHITE);
    }
}
