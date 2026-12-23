pub mod toolbar;
pub mod tree;
pub mod status_bar;
pub mod tabs;
pub mod dialogs;
pub mod remote;
pub mod terminal;
pub mod theme;

/// Hover text of the XCP-ng-only controls when a Proxmox cluster is selected.
pub const PVE_NA: &str = "Not available on Proxmox in this version (use the Proxmox web UI meanwhile)";

/// Small red "✖" that closes a session, clears a search or removes a tag.
pub fn close_x(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let text = egui::RichText::new("✖").size(12.0);
    let text = if enabled { text.color(theme::rgb(200, 30, 30)) } else { text };
    ui.add_enabled(enabled, egui::Button::new(text).min_size(egui::vec2(22.0, 20.0)))
}

#[cfg(test)]
mod glyph_tests {
    /// Every symbol in the source texts is in the fonts egui ships: a missing one is drawn as an empty square.
    #[test]
    fn every_symbol_has_a_glyph() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |_| {});
        let font = egui::FontId::proportional(13.0);
        let mut missing = Vec::new();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            for (n, line) in text.lines().enumerate() {
                if line.starts_with("#[cfg(test)]") {
                    break;
                }
                let line = line.split("// ").next().unwrap_or("");
                if line.trim_start().starts_with("//") {
                    continue;
                }
                for c in line.chars().filter(|c| !c.is_ascii() && *c != '\u{fe0f}') {
                    if !ctx.fonts(|fonts| fonts.has_glyph(&font, c)) {
                        missing.push(format!("{}:{} {:?} U+{:04X}", f.display(), n + 1, c, c as u32));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "no glyph for:\n{}", missing.join("\n"));
    }
}
