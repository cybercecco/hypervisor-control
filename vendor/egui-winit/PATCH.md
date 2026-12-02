# Local patch to egui-winit 0.29.1

Upstream: https://github.com/emilk/egui (crates.io `egui-winit` 0.29.1),
licensed MIT OR Apache-2.0; used here under the MIT terms (`LICENSE-MIT`).

Wired in through `[patch.crates-io]` in `../../Cargo.toml`.

## Change

`src/lib.rs`:

- new public module `raw_keys` (bounded queue of `(winit::keyboard::KeyCode, pressed)`);
- `State::on_keyboard_input` pushes every physical key event into it.

Reason: egui drops modifier keys (Shift, Ctrl, AltGr...) and keys it has no
`egui::Key` for (e.g. the ISO `<>` key). The VNC console needs every physical
key to send XT scancodes (QEMU Extended Key Event), so the guest applies its
own keyboard layout. Consumer: `src/ui/tabs/console.rs` (`begin_frame`).

## Upgrading egui

Re-apply the two hunks above on the new egui-winit version (search for
`inXpire patch`), or drop the patch if egui exposes physical modifier keys.
