//! Terminal view of an SSH session: paints the vt100 screen and turns keys
//! into the bytes a terminal sends (xterm conventions).

use egui::{Color32, FontId, Key, Pos2, Rect, Ui, Vec2};

use crate::ui::remote::{RemoteAction, RemoteSession, SessionKind};
use crate::vnc::VncStatus;

const FONT_SIZE: f32 = 13.5;
const BG: Color32 = Color32::from_rgb(16, 18, 22);
const FG: Color32 = Color32::from_rgb(220, 222, 226);

/// xterm 256-colour palette.
fn palette(i: u8) -> Color32 {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0), (205, 49, 49), (13, 188, 121), (229, 229, 16), (36, 114, 200), (188, 63, 188), (17, 168, 205), (229, 229, 229),
        (102, 102, 102), (241, 76, 76), (35, 209, 139), (245, 245, 67), (59, 142, 234), (214, 112, 214), (41, 184, 219), (255, 255, 255),
    ];
    match i {
        0..=15 => {
            let (r, g, b) = BASE[i as usize];
            Color32::from_rgb(r, g, b)
        }
        16..=231 => {
            let n = i - 16;
            let lv = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(lv(n / 36), lv((n / 6) % 6), lv(n % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

fn color(c: vt100::Color, default: Color32, bold: bool) -> Color32 {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(i) if bold && i < 8 => palette(i + 8),
        vt100::Color::Idx(i) => palette(i),
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

/// Bytes a terminal sends for a key (None: not a special key).
pub(crate) fn key_bytes(key: Key, m: egui::Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let csi = |s: &str| format!("\x1b[{}", s).into_bytes();
    let arrow = |c: char| if app_cursor { format!("\x1bO{}", c).into_bytes() } else { format!("\x1b[{}", c).into_bytes() };
    if m.ctrl && !m.alt {
        // Ctrl+letter = control character; Ctrl+[ \ ] too
        let name = key.name();
        if name.len() == 1 {
            let ch = name.chars().next().unwrap().to_ascii_uppercase();
            if ch.is_ascii_uppercase() {
                return Some(vec![ch as u8 - b'A' + 1]);
            }
        }
        match key {
            Key::OpenBracket => return Some(vec![0x1b]),
            Key::Backslash => return Some(vec![0x1c]),
            Key::CloseBracket => return Some(vec![0x1d]),
            Key::Space => return Some(vec![0]),
            _ => {}
        }
    }
    Some(match key {
        Key::Enter => b"\r".to_vec(),
        Key::Backspace => vec![0x7f],
        Key::Tab if m.shift => csi("Z"),
        Key::Tab => b"\t".to_vec(),
        Key::Escape => vec![0x1b],
        Key::ArrowUp => arrow('A'),
        Key::ArrowDown => arrow('B'),
        Key::ArrowRight => arrow('C'),
        Key::ArrowLeft => arrow('D'),
        Key::Home => csi("H"),
        Key::End => csi("F"),
        Key::PageUp => csi("5~"),
        Key::PageDown => csi("6~"),
        Key::Insert => csi("2~"),
        Key::Delete => csi("3~"),
        Key::F1 => b"\x1bOP".to_vec(),
        Key::F2 => b"\x1bOQ".to_vec(),
        Key::F3 => b"\x1bOR".to_vec(),
        Key::F4 => b"\x1bOS".to_vec(),
        Key::F5 => csi("15~"),
        Key::F6 => csi("17~"),
        Key::F7 => csi("18~"),
        Key::F8 => csi("19~"),
        Key::F9 => csi("20~"),
        Key::F10 => csi("21~"),
        Key::F11 => csi("23~"),
        Key::F12 => csi("24~"),
        _ => return None,
    })
}

/// Text pasted into the terminal: line ends as Enter, bracketed if the
/// remote program asked for it.
fn paste_bytes(out: &mut Vec<u8>, t: &str, brackets: bool) {
    if brackets {
        out.extend_from_slice(b"\x1b[200~");
    }
    out.extend_from_slice(t.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
    if brackets {
        out.extend_from_slice(b"\x1b[201~");
    }
}

pub fn draw_ssh(ui: &mut Ui, rect: Rect, resp: &egui::Response, s: &mut RemoteSession, fs_key: bool, _now: f64, action: &mut RemoteAction) {
    let SessionKind::Ssh(ssh) = &s.kind else { return };
    let ssh = ssh.clone();
    match ssh.status() {
        VncStatus::Connecting { message } => {
            ui.painter().rect_filled(rect, 4.0, Color32::from_rgb(12, 16, 23));
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, message, FontId::proportional(14.0), Color32::from_rgb(0, 180, 255));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        VncStatus::Disconnected { error } => {
            let title = s.title.clone();
            crate::ui::remote::disconnected(ui, rect, &title, error.as_deref(), &mut s.reconnect_req, action);
            return;
        }
        VncStatus::Connected { .. } => {}
    }

    let font = FontId::monospace(FONT_SIZE);
    let (cw, ch) = ui.fonts(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
    let inner = rect.shrink(4.0);
    let cols = ((inner.width() / cw).floor() as u16).max(10);
    let rows = ((inner.height() / ch).floor() as u16).max(2);
    ssh.resize(cols, rows);

    // Scrollback with the wheel (back to the bottom on typing)
    let scroll_id = egui::Id::new(("ssh_scroll", s.conn_id.as_str()));
    let mut scroll: usize = ui.ctx().data(|d| d.get_temp(scroll_id)).unwrap_or(0);
    if resp.hovered() {
        let dy = ui.input(|i| i.raw_scroll_delta.y);
        if dy != 0.0 {
            let lines = (dy / ch).round() as i64;
            scroll = (scroll as i64 + lines).clamp(0, 100_000) as usize;
        }
    }

    // Keyboard
    let mut out: Vec<u8> = Vec::new();
    let focused = s.focused && ui.input(|i| i.focused);
    let (app_cursor, paste_brackets) = ssh.parser.lock().map(|p| (p.screen().application_cursor(), p.screen().bracketed_paste())).unwrap_or((false, false));
    if focused {
        ui.input(|i| {
            for ev in &i.events {
                match ev {
                    egui::Event::Text(t) => out.extend_from_slice(t.as_bytes()),
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        if fs_key && *key == Key::Enter {
                            continue;
                        }
                        if let Some(b) = key_bytes(*key, *modifiers, app_cursor) {
                            if modifiers.alt && b.len() == 1 {
                                out.push(0x1b);
                            }
                            out.extend(b);
                        }
                    }
                    // egui turns Ctrl+C / Ctrl+X into clipboard events: in a terminal they are signals
                    egui::Event::Copy => out.push(0x03),
                    egui::Event::Cut => out.push(0x18),
                    egui::Event::Paste(t) => paste_bytes(&mut out, t, paste_brackets),
                    _ => {}
                }
            }
        });
    }
    // Right click pastes the clipboard (PuTTY / Windows Terminal style)
    if resp.secondary_clicked() {
        match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(t) if !t.is_empty() => paste_bytes(&mut out, &t, paste_brackets),
            _ => {}
        }
    }
    if !out.is_empty() {
        scroll = 0;
        ssh.send(&out);
    }

    // Paint
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, BG);
    if let Ok(mut p) = ssh.parser.lock() {
        p.screen_mut().set_scrollback(scroll);
        scroll = p.screen().scrollback();
        let screen = p.screen();
        let (srows, scols) = screen.size();
        for r in 0..srows.get() {
            let y = inner.min.y + r as f32 * ch;
            let mut c = 0u16;
            while c < scols.get() {
                let Some(cell) = screen.cell(r, c) else { break };
                let (mut fg, mut bg) = (color(cell.fgcolor(), FG, cell.bold()), color(cell.bgcolor(), BG, false));
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                // Run of cells with the same colours
                let mut text = String::new();
                let start = c;
                while c < scols.get() {
                    let Some(k) = screen.cell(r, c) else { break };
                    let (mut f2, mut b2) = (color(k.fgcolor(), FG, k.bold()), color(k.bgcolor(), BG, false));
                    if k.inverse() {
                        std::mem::swap(&mut f2, &mut b2);
                    }
                    if f2 != fg || b2 != bg {
                        break;
                    }
                    if !k.is_wide_continuation() {
                        let t = k.contents();
                        text.push_str(if t.is_empty() { " " } else { t });
                    }
                    c += 1;
                }
                let x = inner.min.x + start as f32 * cw;
                if bg != BG {
                    painter.rect_filled(Rect::from_min_size(Pos2::new(x, y), Vec2::new((c - start) as f32 * cw, ch)), 0.0, bg);
                }
                if !text.trim().is_empty() {
                    painter.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, text, font.clone(), fg);
                }
            }
        }
        // Cursor (not while looking at the scrollback)
        if scroll == 0 && !screen.hide_cursor() {
            let (cr, cc) = screen.cursor_position();
            let cur = Rect::from_min_size(Pos2::new(inner.min.x + cc as f32 * cw, inner.min.y + cr as f32 * ch), Vec2::new(cw, ch));
            if focused {
                painter.rect_filled(cur, 0.0, Color32::from_rgba_unmultiplied(220, 222, 226, 150));
            } else {
                painter.rect_stroke(cur, 0.0, egui::Stroke::new(1.0_f32, FG));
            }
        }
    }
    if scroll > 0 {
        let b = Rect::from_min_size(Pos2::new(rect.max.x - 170.0, rect.min.y + 4.0), Vec2::new(164.0, 20.0));
        painter.rect_filled(b, 3.0, Color32::from_rgba_premultiplied(40, 40, 0, 220));
        painter.text(b.center(), egui::Align2::CENTER_CENTER, format!("scrollback -{} lines", scroll), FontId::proportional(11.0), Color32::from_rgb(255, 230, 150));
    }
    ui.ctx().data_mut(|d| d.insert_temp(scroll_id, scroll));
    if !s.focused {
        crate::ui::remote::focus_banner(&painter, rect);
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_terminal_bytes() {
        let none = egui::Modifiers::NONE;
        assert_eq!(key_bytes(Key::Enter, none, false).unwrap(), b"\r");
        assert_eq!(key_bytes(Key::ArrowUp, none, false).unwrap(), b"\x1b[A");
        assert_eq!(key_bytes(Key::ArrowUp, none, true).unwrap(), b"\x1bOA");
        assert_eq!(key_bytes(Key::C, egui::Modifiers::CTRL, false).unwrap(), vec![3]);
        assert_eq!(key_bytes(Key::Delete, none, false).unwrap(), b"\x1b[3~");
        assert!(key_bytes(Key::A, none, false).is_none());
    }

    #[test]
    fn palette_covers_cube_and_greys() {
        assert_eq!(palette(16), Color32::from_rgb(0, 0, 0));
        assert_eq!(palette(231), Color32::from_rgb(255, 255, 255));
        assert_eq!(palette(255), Color32::from_rgb(238, 238, 238));
    }
}
