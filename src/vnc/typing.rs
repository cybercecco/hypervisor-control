//! Text typed on the console key by key. The console of a VM is only a screen, a
//! keyboard and a mouse: it has no clipboard, so "paste" has to press the keys.
//! Physical keys are sent, so the layout set in the guest must be known.

/// Keyboard layout set in the guest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GuestLayout {
    #[default]
    Us,
    Italian,
}

/// One key going down or up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stroke {
    /// XT scancode (QEMU Extended Key Event)
    Scan(bool, u32),
    /// X11 keysym
    Sym(bool, u32),
}

/// The strokes of one character: never split, so no key stays down.
pub type Strokes = Vec<Stroke>;

/// Longest text typed: at about 20 characters a second, some minutes.
pub const MAX_CHARS: usize = 5000;

const SHIFT: u32 = 0x2A;
const ALT: u32 = 0x38;
const ALT_GR: u32 = 0xB8;

impl GuestLayout {
    pub const ALL: [GuestLayout; 2] = [GuestLayout::Us, GuestLayout::Italian];

    pub fn label(self) -> &'static str {
        match self {
            GuestLayout::Us => "US",
            GuestLayout::Italian => "Italian",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            GuestLayout::Us => "us",
            GuestLayout::Italian => "it",
        }
    }

    /// From the configuration; when never chosen, from the language of this PC.
    pub fn from_config(code: &str) -> Self {
        let lang = || ["LC_ALL", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).unwrap_or_default();
        let code = if code.is_empty() { lang() } else { code.to_string() };
        if code.starts_with("it") { GuestLayout::Italian } else { GuestLayout::Us }
    }

    /// Keys in physical order from a scancode on, without and with Shift.
    fn rows(self) -> &'static [(u32, &'static str, &'static str)] {
        match self {
            GuestLayout::Us => &[
                (0x02, "1234567890-=", "!@#$%^&*()_+"),
                (0x10, "qwertyuiop[]", "QWERTYUIOP{}"),
                (0x1E, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
                (0x2B, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
            ],
            GuestLayout::Italian => &[
                (0x02, "1234567890'ì", "!\"£$%&/()=?^"),
                (0x10, "qwertyuiopè+", "QWERTYUIOPé*"),
                (0x1E, "asdfghjklòà\\", "ASDFGHJKLç°|"),
                (0x2B, "ùzxcvbnm,.-", "§ZXCVBNM;:_"),
                (0x56, "<", ">"),
            ],
        }
    }

    /// Scancode and the modifiers to hold.
    fn key(self, ch: char) -> Option<(u32, &'static [u32])> {
        if ch == ' ' {
            return Some((0x39, &[]));
        }
        if self == GuestLayout::Italian {
            let alt_gr = match ch {
                '@' => 0x27,
                '#' => 0x28,
                '[' => 0x1A,
                ']' => 0x1B,
                '€' => 0x12,
                // Linux only, see `strokes`
                '~' => 0x0D,
                '`' => 0x0C,
                '{' => return Some((0x1A, &[ALT_GR, SHIFT])),
                '}' => return Some((0x1B, &[ALT_GR, SHIFT])),
                _ => 0,
            };
            if alt_gr != 0 {
                return Some((alt_gr, &[ALT_GR]));
            }
        }
        self.rows().iter().find_map(|(first, plain, shifted)| {
            let at = |row: &str| row.chars().position(|c| c == ch).map(|i| first + i as u32);
            at(plain).map(|xt| (xt, &[] as &[u32])).or_else(|| at(shifted).map(|xt| (xt, &[SHIFT] as &[u32])))
        })
    }

    fn strokes(self, ch: char, windows: bool) -> Option<Strokes> {
        let press = |held: &[u32], keys: &[u32]| {
            let mut v: Strokes = held.iter().map(|k| Stroke::Scan(true, *k)).collect();
            v.extend(keys.iter().flat_map(|k| [Stroke::Scan(true, *k), Stroke::Scan(false, *k)]));
            v.extend(held.iter().rev().map(|k| Stroke::Scan(false, *k)));
            v
        };
        match ch {
            '\n' => return Some(press(&[], &[0x1C])),
            '\t' => return Some(press(&[], &[0x0F])),
            // Not on the Italian keyboard of Windows: Alt + code on the numeric pad (126, 96)
            '~' if windows && self == GuestLayout::Italian => return Some(press(&[ALT], &[0x4F, 0x50, 0x4D])),
            '`' if windows && self == GuestLayout::Italian => return Some(press(&[ALT], &[0x49, 0x4D])),
            _ => {}
        }
        let (xt, held) = self.key(ch)?;
        Some(press(held, &[xt]))
    }
}

/// Line ends as one Enter; none at the end, which would confirm a login or run a command.
fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").trim_end_matches('\n').to_string()
}

/// Keys that type `text`, or why it cannot be typed. All or nothing: a password with a
/// character missing would only be a wrong password.
/// `scancodes` false: a server that takes characters (text consoles), the layout does not matter.
pub fn strokes(text: &str, layout: GuestLayout, windows: bool, scancodes: bool) -> Result<Vec<Strokes>, String> {
    let text = normalized(text);
    if text.is_empty() {
        return Err("Nothing to paste: no text in the clipboard".into());
    }
    let count = text.chars().count();
    if count > MAX_CHARS {
        return Err(format!("Text too long to be typed: {} characters, at most {}", count, MAX_CHARS));
    }
    text.chars()
        .enumerate()
        .map(|(i, ch)| {
            if scancodes {
                // The position, not the character: it may be a password
                return layout.strokes(ch, windows).ok_or_else(|| format!("Nothing typed: character {} of the text is not on the {} keyboard", i + 1, layout.label()));
            }
            let sym = match ch {
                '\n' => 0xFF0D,
                '\t' => 0xFF09,
                c => crate::ui::tabs::console::char_to_keysym(c),
            };
            Ok(vec![Stroke::Sym(true, sym), Stroke::Sym(false, sym)])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str, layout: GuestLayout, windows: bool) -> Vec<Vec<(bool, u32)>> {
        strokes(text, layout, windows, true).unwrap().into_iter().map(|c| c.into_iter().map(|s| match s { Stroke::Scan(d, k) | Stroke::Sym(d, k) => (d, k) }).collect()).collect()
    }

    #[test]
    fn keys_of_each_layout() {
        use GuestLayout::*;
        let one = |c: &str, l| typed(c, l, false).remove(0);
        assert_eq!(one("a", Us), [(true, 0x1E), (false, 0x1E)]);
        assert_eq!(one("@", Us), [(true, 0x2A), (true, 0x03), (false, 0x03), (false, 0x2A)]);
        assert_eq!(one("@", Italian), [(true, 0xB8), (true, 0x27), (false, 0x27), (false, 0xB8)]);
        assert_eq!(one("{", Italian), [(true, 0xB8), (true, 0x2A), (true, 0x1A), (false, 0x1A), (false, 0x2A), (false, 0xB8)]);
        assert_eq!(one("_", Italian), [(true, 0x2A), (true, 0x35), (false, 0x35), (false, 0x2A)]);
        assert_eq!(one("/", Us), [(true, 0x35), (false, 0x35)]);
        assert_eq!(one("\\", Italian), [(true, 0x29), (false, 0x29)]);
        assert_eq!(one("`", Us), [(true, 0x29), (false, 0x29)]);
        // the whole of ASCII can be typed, and every key is released
        for l in GuestLayout::ALL {
            for c in ' '..='~' {
                for windows in [false, true] {
                    let s = typed(&format!("{c}."), l, windows).remove(0);
                    let mut down = std::collections::HashSet::new();
                    for (d, k) in s {
                        assert!(if d { down.insert(k) } else { down.remove(&k) }, "{c}");
                    }
                    assert!(down.is_empty(), "{c}");
                }
            }
        }
        assert_eq!(typed("~", Italian, true)[0], [(true, 0x38), (true, 0x4F), (false, 0x4F), (true, 0x50), (false, 0x50), (true, 0x4D), (false, 0x4D), (false, 0x38)]);
    }

    #[test]
    fn text_is_typed_whole_or_not_at_all() {
        // a copied password often ends with a line end: it must not press Enter
        assert_eq!(typed("ab\r\n", GuestLayout::Us, false).len(), 2);
        assert_eq!(typed("a\r\nb", GuestLayout::Us, false)[1], [(true, 0x1C), (false, 0x1C)]);
        let err = strokes("pass€", GuestLayout::Us, false, true).unwrap_err();
        assert!(err.contains("character 5") && !err.contains('€'));
        assert!(strokes("\n", GuestLayout::Us, false, true).is_err());
        assert!(strokes(&"a".repeat(MAX_CHARS + 1), GuestLayout::Us, false, true).is_err());
        assert_eq!(strokes("è\n.", GuestLayout::Us, false, false).unwrap()[..2], [vec![Stroke::Sym(true, 0xE8), Stroke::Sym(false, 0xE8)], vec![Stroke::Sym(true, 0xFF0D), Stroke::Sym(false, 0xFF0D)]]);
    }

    /// Against a real server: IHC_TEST_VNC=127.0.0.1:5977 IHC_TEST_LAYOUT=it IHC_TEST_TEXT=...
    #[test]
    #[ignore]
    fn live_typing() {
        use crate::vnc::{VncSession, VncStatus, VncTarget};
        let env = |k: &str| std::env::var(k).unwrap();
        let addr = env("IHC_TEST_VNC");
        let (host, port) = addr.split_once(':').unwrap();
        let v = VncSession::new_target("t".into(), VncTarget::Direct { host: host.into(), port: port.parse().unwrap(), password: String::new() });
        let wait = |what: &str, ok: &dyn Fn() -> bool| {
            let t = std::time::Instant::now();
            while !ok() {
                assert!(t.elapsed().as_secs() < 40, "{what}");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            t.elapsed()
        };
        wait("connected", &|| matches!(&*v.status.lock().unwrap(), VncStatus::Connected { .. }) && v.supports_scancodes());
        let text = strokes(&env("IHC_TEST_TEXT"), GuestLayout::from_config(&env("IHC_TEST_LAYOUT")), false, true).unwrap();
        let n = text.len();
        v.type_text(text);
        let t = wait("typed", &|| v.typing_left() == 0);
        println!("{n} characters in {t:?}");
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}
