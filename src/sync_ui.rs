//! "Shared Configuration" window: link this PC to a master-password protected file in a
//! shared folder (see `sync.rs`), unlock it, sync now, change the master password.

use crate::ui::theme::Bold as _;
use crate::{cloud, sync};
use crate::{chrono_now_string, XcpCenterApp};
use egui::{Color32, RichText};

#[derive(Default)]
pub struct SyncDialog {
    pub open: bool,
    /// Folder or full file path typed by the user (set-up only)
    pub path: String,
    pub password: String,
    pub confirm: String,
    pub remember: bool,
    pub new_password: String,
    pub new_confirm: String,
    pub show_change: bool,
    pub error: Option<String>,
    pub info: Option<String>,
    /// Opened at start because the shared file is locked
    pub startup_prompt: bool,
    /// Set-up: 0 = folder / share, 1.. = cloud::ALL[mode - 1]
    pub mode: usize,
    /// Sign-in running in the browser
    pub signin: Option<std::sync::mpsc::Receiver<Result<cloud::SignIn, String>>>,
    /// Signed-in provider target and whether its file exists
    pub signed: Option<(crate::config::SyncConfig, bool)>,
    /// WebDAV address (folder ending with '/' or file), user, password
    pub dav_url: String,
    pub dav_user: String,
    pub dav_password: String,
}

/// Set-up tab of the WebDAV server
const MODE_WEBDAV: usize = 4;

fn spawn_signin(provider: cloud::Provider) -> std::sync::mpsc::Receiver<Result<cloud::SignIn, String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(cloud::sign_in(provider));
    });
    rx
}

impl SyncDialog {
    fn clear_secrets(&mut self) {
        self.password.clear();
        self.confirm.clear();
        self.new_password.clear();
        self.new_confirm.clear();
        self.dav_password.clear();
    }
}

/// File path from what the user typed: a folder gets the default file name.
fn resolve_path(typed: &str) -> String {
    let t = typed.trim();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from);
    let p = match (t.strip_prefix("~/").or_else(|| t.strip_prefix("~\\")), home) {
        (Some(rest), Some(h)) => h.join(rest),
        _ if t == "~" => std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default(),
        _ => std::path::PathBuf::from(t),
    };
    if p.as_os_str().is_empty() {
        String::new()
    } else if p.is_dir() {
        p.join(sync::FILE_NAME).to_string_lossy().to_string()
    } else {
        p.to_string_lossy().to_string()
    }
}

fn grey() -> Color32 {
    crate::ui::theme::rgb(80, 90, 100)
}
fn red() -> Color32 {
    crate::ui::theme::rgb(190, 40, 40)
}
fn green() -> Color32 {
    crate::ui::theme::rgb(30, 130, 60)
}

impl XcpCenterApp {
    /// Save the configuration and, when the shared file is unlocked, sync it.
    pub(crate) fn save_config(&mut self) -> Result<std::path::PathBuf, String> {
        let r = self.app_config.save();
        if r.is_ok() && self.app_config.sync.is_some() && self.sync_rt.unlocked() {
            self.run_sync("save");
        }
        r
    }

    /// Sync with the shared file and log the outcome.
    pub(crate) fn run_sync(&mut self, why: &str) {
        let now = chrono_now_string();
        match self.sync_rt.sync(&mut self.app_config) {
            Ok(rep) => {
                if rep.local_changed {
                    self.refresh_rdp_logins();
                    self.state.push_event(&now, "INFO", "config.sync", "Saved profiles updated from the shared configuration".into());
                }
                if !self.sync_rt.conflicts.is_empty() {
                    self.state.push_event(
                        &now,
                        "WARN",
                        "config.sync",
                        format!("Changed on this PC and on another one, this PC's version kept: {}", self.sync_rt.conflicts.join(", ")),
                    );
                }
            }
            Err(e) => {
                self.state.push_event(&now, "ERROR", "config.sync", format!("Shared configuration ({}): {}", why, e));
                if !self.sync_rt.unlocked() {
                    self.sync_dialog.open = true;
                    self.sync_dialog.error = Some(e);
                }
            }
        }
    }

    /// At start: unlock with the remembered password, or ask for it.
    pub(crate) fn sync_at_startup(&mut self) {
        if self.app_config.sync.is_none() {
            return;
        }
        match sync::unlock_remembered(&mut self.app_config, &mut self.sync_rt) {
            Some(Ok(_)) => {
                let now = chrono_now_string();
                self.state.push_event(&now, "INFO", "config.sync", "Shared configuration loaded".into());
                if !self.sync_rt.conflicts.is_empty() {
                    self.state.push_event(&now, "WARN", "config.sync", format!("Conflicts, this PC's version kept: {}", self.sync_rt.conflicts.join(", ")));
                }
            }
            Some(Err(e)) => {
                self.sync_dialog.open = true;
                self.sync_dialog.startup_prompt = true;
                self.sync_dialog.error = Some(e);
            }
            None => {
                self.sync_dialog.open = true;
                self.sync_dialog.startup_prompt = true;
            }
        }
    }

    /// Notice changes written by other PCs (checked every few seconds).
    pub(crate) fn poll_sync(&mut self) {
        // Folders: a cheap local check. Providers: one API call, every 30 s.
        let cloud = self.app_config.sync.as_ref().map(|s| !s.provider.is_empty()).unwrap_or(false);
        let every = std::time::Duration::from_secs(if cloud { 30 } else { 10 });
        if self.sync_rt.changed_elsewhere(&self.app_config, every) {
            self.run_sync("update from another PC");
        }
    }

    pub(crate) fn render_sync_dialog(&mut self, ctx: &egui::Context) {
        if !self.sync_dialog.open {
            return;
        }
        let mut open = true;
        let linked = self.app_config.sync.clone();
        egui::Window::new("🔐 Shared Configuration")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(540.0);
                match &linked {
                    None => self.sync_setup_ui(ui),
                    Some(sc) => self.sync_linked_ui(ui, sc),
                }
                if let Some(e) = &self.sync_dialog.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("⚠ {}", e)).color(red()));
                }
                if let Some(i) = &self.sync_dialog.info {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("✔ {}", i)).color(green()));
                }
            });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.sync_dialog.open = false;
            self.sync_dialog.startup_prompt = false;
            self.sync_dialog.error = None;
            self.sync_dialog.info = None;
            self.sync_dialog.clear_secrets();
        }
    }

    fn sync_setup_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(
                "Share every saved pool, cluster and Xen Orchestra profile, credentials included, \
                 with your other PCs through one encrypted file on Dropbox, Google Drive, OneDrive, \
                 a WebDAV server (Nextcloud, NAS...) or a shared folder.",
            )
            .size(12.0),
        );
        ui.label(
            RichText::new(
                "The file is encrypted (Argon2id + AES-256-GCM) and opens only with the master password. \
                 The password is never written in the file and cannot be recovered: keep it safe.",
            )
            .size(11.5)
            .color(grey()),
        );
        ui.add_space(8.0);

        // Where: shared folder, or a provider reached directly
        ui.horizontal(|ui| {
            ui.label(RichText::new("Store it in:").bold());
            let d = &mut self.sync_dialog;
            let before = d.mode;
            ui.selectable_value(&mut d.mode, 0, "📁 Folder / share");
            for (i, p) in cloud::ALL.into_iter().enumerate() {
                let r = ui.add_enabled(p.available(), egui::SelectableLabel::new(d.mode == i + 1, format!("☁ {}", p.name())));
                let r = r.on_disabled_hover_text(format!("{} is not configured in this build (OAuth client id missing).", p.name()));
                if r.clicked() {
                    d.mode = i + 1;
                }
            }
            ui.selectable_value(&mut d.mode, MODE_WEBDAV, "🌐 WebDAV")
                .on_hover_text("Nextcloud, ownCloud, Synology, QNAP, pCloud, Koofr, Box... with user name and app password");
            if d.mode != before {
                d.signed = None;
                d.signin = None;
                d.error = None;
                d.info = None;
            }
        });
        ui.add_space(6.0);

        // Resolve the target and whether its file exists
        let target: Option<(crate::config::SyncConfig, bool)> = if self.sync_dialog.mode == 0 {
            let d = &mut self.sync_dialog;
            ui.label(RichText::new("Shared folder or file").bold());
            ui.add(egui::TextEdit::singleline(&mut d.path).desired_width(f32::INFINITY).hint_text("e.g. ~/Dropbox or \\\\server\\share\\it"));
            let folders = sync::cloud_folders();
            if !folders.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Found:").size(11.5).color(grey()));
                    for (label, p) in folders {
                        if ui.small_button(format!("📁 {}", label)).on_hover_text(p.to_string_lossy()).clicked() {
                            d.path = p.join(sync::FILE_NAME).to_string_lossy().to_string();
                            d.error = None;
                        }
                    }
                });
            }
            let path = resolve_path(&d.path);
            if path.is_empty() {
                None
            } else {
                let exists = std::path::Path::new(&path).is_file();
                ui.label(
                    RichText::new(if exists {
                        format!("A shared file exists: {} — enter its master password to join it.", path)
                    } else {
                        format!("A new shared file will be created: {}", path)
                    })
                    .size(11.5)
                    .color(grey()),
                );
                Some((sync::folder_target(&path), exists))
            }
        } else if self.sync_dialog.mode == MODE_WEBDAV {
            self.webdav_setup_ui(ui);
            self.sync_dialog.signed.clone()
        } else {
            let provider = cloud::ALL[self.sync_dialog.mode - 1];
            self.cloud_signin_ui(ui, provider);
            self.sync_dialog.signed.clone()
        };

        let Some((target, exists)) = target else { return };
        ui.add_space(6.0);
        let d = &mut self.sync_dialog;
        egui::Grid::new("sync_setup_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Master password:");
            ui.add(egui::TextEdit::singleline(&mut d.password).password(true).desired_width(260.0));
            ui.end_row();
            if !exists {
                ui.label("Confirm:");
                ui.add(egui::TextEdit::singleline(&mut d.confirm).password(true).desired_width(260.0));
                ui.end_row();
            }
        });
        crate::ui::theme::checkbox(ui, &mut d.remember, "Remember the master password on this PC")
            .on_hover_text("Kept encrypted with this PC's key (OS keychain). Otherwise it is asked at every start.");
        ui.add_space(8.0);

        let label = if exists { "🔓 Join shared file" } else { "💾 Create shared file" };
        if ui.add_enabled(!d.password.is_empty(), egui::Button::new(RichText::new(label).bold())).clicked() {
            d.error = None;
            d.info = None;
            let (pw, confirm, remember) = (d.password.clone(), d.confirm.clone(), d.remember);
            let result = if exists {
                sync::join(&mut self.app_config, &mut self.sync_rt, target, &pw, remember)
            } else if pw != confirm {
                Err("The two passwords do not match.".into())
            } else {
                sync::create(&mut self.app_config, &mut self.sync_rt, target, &pw, remember)
            };
            let ok = result.is_ok();
            self.after_sync_action(result.map(|r| if exists { format!("Joined. {}", describe(&r)) } else { "Shared file created.".into() }));
            if ok {
                self.sync_dialog.signed = None;
            }
        }
    }

    /// WebDAV address and credentials (set-up).
    fn webdav_setup_ui(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.sync_dialog;
        if let Some((t, exists)) = &d.signed {
            ui.label(RichText::new(format!("✔ Connected as {} — {}", t.cloud_account, t.path)).color(green()));
            ui.label(
                RichText::new(if *exists {
                    "A shared file exists there: enter its master password to join it."
                } else {
                    "No shared file there yet: a new one will be created."
                })
                .size(11.5)
                .color(grey()),
            );
            if ui.small_button("Change server").clicked() {
                d.signed = None;
            }
            return;
        }
        ui.label(
            RichText::new(
                "Folder address ending with '/' (or the full file address). Nextcloud / ownCloud: \
                 https://server/remote.php/dav/files/USER/folder/ — use an app password.",
            )
            .size(11.5)
            .color(grey()),
        );
        egui::Grid::new("sync_dav_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Address:");
            ui.add(egui::TextEdit::singleline(&mut d.dav_url).desired_width(340.0).hint_text("https://"));
            ui.end_row();
            ui.label("User name:");
            ui.add(egui::TextEdit::singleline(&mut d.dav_user).desired_width(220.0));
            ui.end_row();
            ui.label("Password:");
            ui.add(egui::TextEdit::singleline(&mut d.dav_password).password(true).desired_width(220.0));
            ui.end_row();
        });
        if ui.add_enabled(!d.dav_url.trim().is_empty() && !d.dav_user.trim().is_empty(), egui::Button::new("🔌 Connect")).clicked() {
            d.error = None;
            match sync::webdav_target(&d.dav_url, &d.dav_user, &d.dav_password).and_then(|t| {
                let e = sync::target_exists(&t)?;
                Ok((t, e))
            }) {
                Ok(t) => {
                    d.signed = Some(t);
                    d.dav_password.clear();
                }
                Err(e) => d.error = Some(e),
            }
        }
    }

    /// Sign-in button and progress for a provider (set-up).
    fn cloud_signin_ui(&mut self, ui: &mut egui::Ui, provider: cloud::Provider) {
        ui.label(
            RichText::new(format!(
                "The file is kept in {}. The app can only reach its own folder there, never the rest of your files.",
                provider.location()
            ))
            .size(11.5)
            .color(grey()),
        );
        if let Some(signed) = self.poll_signin() {
            match signed.and_then(|s| {
                let t = sync::cloud_target(&s)?;
                let exists = sync::target_exists(&t)?;
                Ok((t, exists))
            }) {
                Ok(t) => self.sync_dialog.signed = Some(t),
                Err(e) => self.sync_dialog.error = Some(e),
            }
        }
        let d = &mut self.sync_dialog;
        match &d.signed {
            Some((t, exists)) => {
                ui.label(RichText::new(format!("✔ Signed in as {}", if t.cloud_account.is_empty() { "(account)" } else { &t.cloud_account })).color(green()));
                ui.label(
                    RichText::new(if *exists {
                        "A shared file exists there: enter its master password to join it."
                    } else {
                        "No shared file there yet: a new one will be created."
                    })
                    .size(11.5)
                    .color(grey()),
                );
            }
            None if d.signin.is_some() => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Waiting for the sign-in in your browser...");
                    if ui.small_button("Cancel").clicked() {
                        d.signin = None;
                    }
                });
            }
            None => {
                if ui.button(RichText::new(format!("🔑 Sign in to {}...", provider.name())).bold()).clicked() {
                    d.error = None;
                    d.signin = Some(spawn_signin(provider));
                }
            }
        }
    }

    /// Result of a running sign-in, once available.
    fn poll_signin(&mut self) -> Option<Result<cloud::SignIn, String>> {
        let rx = self.sync_dialog.signin.as_ref()?;
        match rx.try_recv() {
            Ok(r) => {
                self.sync_dialog.signin = None;
                Some(r)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.sync_dialog.signin = None;
                Some(Err("The sign-in was interrupted.".into()))
            }
        }
    }

    fn sync_linked_ui(&mut self, ui: &mut egui::Ui, sc: &crate::config::SyncConfig) {
        let unlocked = self.sync_rt.unlocked();
        egui::Grid::new("sync_status_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("Shared file:");
            match cloud::Provider::from_id(&sc.provider) {
                Some(p) => ui.label(format!("{} — {}", p.location(), if sc.cloud_account.is_empty() { "?" } else { &sc.cloud_account })),
                None => ui.label(RichText::new(&sc.path).monospace().size(11.5)),
            };
            ui.end_row();
            ui.label("State:");
            if unlocked {
                ui.label(RichText::new("🔓 Unlocked — changes are shared automatically").color(green()));
            } else {
                ui.label(RichText::new("🔒 Locked").color(red()));
            }
            ui.end_row();
            ui.label("Last sync:");
            ui.label(sc.last_sync.clone().unwrap_or_else(|| "never".into()));
            ui.end_row();
            ui.label("Password:");
            ui.label(if sc.remembered.is_empty() { "asked at every start" } else { "remembered on this PC" });
            ui.end_row();
        });
        ui.add_space(8.0);

        if !unlocked {
            let d = &mut self.sync_dialog;
            if d.startup_prompt {
                ui.label("Enter the master password to load the saved profiles shared with your other PCs.");
            }
            ui.horizontal(|ui| {
                ui.label("Master password:");
                let r = ui.add(egui::TextEdit::singleline(&mut d.password).password(true).desired_width(220.0));
                if d.startup_prompt && d.password.is_empty() && !r.has_focus() {
                    r.request_focus();
                }
            });
            crate::ui::theme::checkbox(ui, &mut d.remember, "Remember the master password on this PC");
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.sync_dialog.password.is_empty(), egui::Button::new(RichText::new("🔓 Unlock").bold())).clicked()
                    || (enter && !self.sync_dialog.password.is_empty())
                {
                    let (pw, remember) = (self.sync_dialog.password.clone(), self.sync_dialog.remember);
                    self.sync_dialog.error = None;
                    let r = sync::unlock_linked(&mut self.app_config, &mut self.sync_rt, &pw, remember);
                    let ok = r.is_ok();
                    self.after_sync_action(r.map(|r| format!("Unlocked. {}", describe(&r))));
                    if ok && self.sync_dialog.startup_prompt {
                        self.sync_dialog.open = false;
                        self.sync_dialog.startup_prompt = false;
                    }
                }
                if self.sync_dialog.startup_prompt && ui.button("Work offline").on_hover_text("Use the profiles saved on this PC; changes are not shared until you unlock.").clicked() {
                    self.sync_dialog.open = false;
                    self.sync_dialog.startup_prompt = false;
                    self.sync_dialog.clear_secrets();
                }
            });
        } else {
            ui.horizontal(|ui| {
                if ui.button("🔄 Sync now").clicked() {
                    self.sync_dialog.error = None;
                    let r = self.sync_rt.sync(&mut self.app_config);
                    self.after_sync_action(r.map(|r| describe(&r)));
                }
                if ui.button("🔑 Change master password...").clicked() {
                    self.sync_dialog.show_change = !self.sync_dialog.show_change;
                }
                if !sc.remembered.is_empty() && ui.button("Forget password on this PC").clicked() {
                    sync::forget_password(&mut self.app_config);
                    self.sync_dialog.info = Some("The master password will be asked at the next start.".into());
                }
            });
            if self.sync_dialog.show_change {
                ui.add_space(6.0);
                let d = &mut self.sync_dialog;
                egui::Grid::new("sync_change_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("New master password:");
                    ui.add(egui::TextEdit::singleline(&mut d.new_password).password(true).desired_width(220.0));
                    ui.end_row();
                    ui.label("Confirm:");
                    ui.add(egui::TextEdit::singleline(&mut d.new_confirm).password(true).desired_width(220.0));
                    ui.end_row();
                });
                ui.label(RichText::new("The other PCs will ask for the new password at their next sync.").size(11.5).color(grey()));
                if ui.button(RichText::new("Change password").bold()).clicked() {
                    let (a, b) = (self.sync_dialog.new_password.clone(), self.sync_dialog.new_confirm.clone());
                    let r = if a != b {
                        Err("The two passwords do not match.".to_string())
                    } else {
                        sync::change_password(&mut self.app_config, &mut self.sync_rt, &a)
                    };
                    let ok = r.is_ok();
                    self.after_sync_action(r.map(|_| "Master password changed.".to_string()));
                    if ok {
                        self.sync_dialog.show_change = false;
                    }
                }
            }
        }
        if !self.sync_rt.conflicts.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("Changed here and on another PC (this PC's version kept): {}", self.sync_rt.conflicts.join(", ")))
                    .size(11.5)
                    .color(crate::ui::theme::rgb(170, 110, 0)),
            );
        }
        if sc.provider == sync::WEBDAV {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(format!("WebDAV password of {}:", sc.cloud_account));
                ui.add(egui::TextEdit::singleline(&mut self.sync_dialog.dav_password).password(true).desired_width(160.0));
                if ui
                    .add_enabled(!self.sync_dialog.dav_password.is_empty(), egui::Button::new("Save"))
                    .on_hover_text("Use it after changing the password (or app password) on the server.")
                    .clicked()
                {
                    let pw = self.sync_dialog.dav_password.clone();
                    let r = sync::webdav_target(&sc.path, &sc.cloud_account, &pw).and_then(|t| {
                        if let Some(s) = self.app_config.sync.as_mut() {
                            s.cloud_token = t.cloud_token;
                        }
                        self.app_config.save()?;
                        Ok("WebDAV password updated.".to_string())
                    });
                    self.after_sync_action(r);
                }
            });
        }
        if let Some(p) = cloud::Provider::from_id(&sc.provider) {
            ui.add_space(4.0);
            if let Some(r) = self.poll_signin() {
                let r = r.and_then(|si| {
                    let sealed = sync::seal_cloud_token(&si.refresh_token)?;
                    if let Some(s) = self.app_config.sync.as_mut() {
                        s.cloud_token = sealed;
                        s.cloud_account = si.account.clone();
                    }
                    self.app_config.save()?;
                    Ok(format!("Signed in to {} again.", p.name()))
                });
                self.after_sync_action(r);
            }
            if self.sync_dialog.signin.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Waiting for the sign-in in your browser...");
                    if ui.small_button("Cancel").clicked() {
                        self.sync_dialog.signin = None;
                    }
                });
            } else if ui
                .button(format!("🔑 Sign in to {} again", p.name()))
                .on_hover_text("Use it when the provider asks for a new sign-in (expired or revoked access).")
                .clicked()
            {
                self.sync_dialog.error = None;
                self.sync_dialog.signin = Some(spawn_signin(p));
            }
        }
        ui.add_space(8.0);
        ui.separator();
        if ui
            .button("Stop sharing on this PC")
            .on_hover_text("This PC keeps its saved profiles; the shared file and the other PCs are not changed.")
            .clicked()
        {
            sync::unlink(&mut self.app_config, &mut self.sync_rt);
            self.sync_dialog.info = Some("Sharing stopped on this PC.".into());
            self.sync_dialog.error = None;
        }
    }

    fn after_sync_action(&mut self, r: Result<String, String>) {
        let now = chrono_now_string();
        match r {
            Ok(msg) => {
                self.state.push_event(&now, "INFO", "config.sync", msg.clone());
                self.sync_dialog.info = Some(msg);
                self.sync_dialog.error = None;
                self.sync_dialog.clear_secrets();
            }
            Err(e) => {
                self.sync_dialog.info = None;
                self.sync_dialog.error = Some(e);
                self.sync_dialog.password.clear();
                self.sync_dialog.confirm.clear();
            }
        }
    }
}

fn describe(r: &sync::SyncReport) -> String {
    match (r.local_changed, r.shared_written) {
        (true, true) => "Profiles received and shared.".into(),
        (true, false) => "Profiles received from the shared file.".into(),
        (false, true) => "This PC's profiles shared.".into(),
        (false, false) => "Already up to date.".into(),
    }
}
