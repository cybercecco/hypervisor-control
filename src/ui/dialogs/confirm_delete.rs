use crate::ui::theme::Bold as _;
use egui::{RichText, Stroke, Vec2, Window};

#[derive(Default, Clone, PartialEq, Debug)]
pub enum DeleteTargetKind {
    #[default]
    None,
    Pool,
    Host,
    Vm,
    Sr,
    /// Delete a custom template and its own disks
    Template,
    /// Turn a halted VM into a template
    ToTemplate,
}

#[derive(Default, Clone, Debug)]
pub struct ConfirmDeleteDialog {
    pub is_open: bool,
    pub kind: DeleteTargetKind,
    pub target_ref: String,
    pub target_name: String,
}

pub enum ConfirmDeleteAction {
    None,
    Confirm {
        kind: DeleteTargetKind,
        target_ref: String,
        target_name: String,
    },
    Cancel,
}

pub fn render_confirm_delete_dialog(
    ctx: &egui::Context,
    dialog: &mut ConfirmDeleteDialog,
) -> ConfirmDeleteAction {
    let mut action = ConfirmDeleteAction::None;

    if !dialog.is_open {
        return action;
    }

    let title = match dialog.kind {
        DeleteTargetKind::Pool => "Confirm Remove Pool",
        DeleteTargetKind::Host => "Confirm Remove Server",
        DeleteTargetKind::Vm => "Confirm Delete Virtual Machine",
        DeleteTargetKind::Sr => "Confirm Forget Storage Repository",
        DeleteTargetKind::Template => "Confirm Delete Template",
        DeleteTargetKind::ToTemplate => "Confirm Convert to Template",
        DeleteTargetKind::None => "Confirm Deletion",
    };

    let mut open = dialog.is_open;
    Window::new(title)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .fixed_size(Vec2::new(430.0, 200.0))
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("⚠").size(32.0));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    match dialog.kind {
                        DeleteTargetKind::Pool => {
                            ui.label(RichText::new(format!("Are you sure you want to forget and remove pool '{}'?", dialog.target_name)).bold().size(13.0));
                            ui.add_space(4.0);
                            ui.label(RichText::new("This will disconnect the XenAPI session and remove the pool and its managed resources from the console.").size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
                        }
                        DeleteTargetKind::Host => {
                            ui.label(RichText::new(format!("Are you sure you want to remove server '{}'?", dialog.target_name)).bold().size(13.0));
                            ui.add_space(4.0);
                            ui.label(RichText::new("This executes RemoveHostCommand (token 0x06004884) / DestroyHostCommand (token 0x0600450a), closing the session and removing the host.").size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
                        }
                        DeleteTargetKind::Vm => {
                            ui.label(RichText::new(format!("Are you sure you want to permanently delete VM '{}'?", dialog.target_name)).bold().size(13.0));
                            ui.add_space(4.0);
                            ui.label(RichText::new("This executes DeleteVMCommand (token 0x06004696, VM.async_destroy), destroying the virtual machine and freeing storage.").size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
                        }
                        DeleteTargetKind::Sr => {
                            ui.label(RichText::new(format!("Are you sure you want to forget Storage Repository '{}'?", dialog.target_name)).bold().size(13.0));
                            ui.add_space(4.0);
                            ui.label(RichText::new("This executes SR.async_forget, detaching the storage repository from the pool.").size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
                        }
                        DeleteTargetKind::Template => {
                            ui.label(RichText::new(format!("Delete template '{}'?", dialog.target_name)).bold().size(13.0));
                            ui.add_space(4.0);
                            ui.label(RichText::new("The template and the disks only it uses are removed from the pool. VMs already created from it are not touched.").size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
                        }
                        DeleteTargetKind::ToTemplate => {
                            ui.label(RichText::new(format!("Convert VM '{}' to a template?", dialog.target_name)).bold().size(13.0));
                            ui.add_space(4.0);
                            ui.label(RichText::new("The VM stops being a VM: it can no longer be started, only used to create new VMs. This app cannot turn it back into a VM.").size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
                        }
                        DeleteTargetKind::None => {}
                    }
                });
            });

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        action = ConfirmDeleteAction::Cancel;
                    }

                    let btn_confirm = egui::Button::new(
                        RichText::new(match dialog.kind {
                            DeleteTargetKind::Pool => "🗑 Remove Pool",
                            DeleteTargetKind::Host => "❌ Remove Server",
                            DeleteTargetKind::Vm => "🗑 Delete VM",
                            DeleteTargetKind::Sr => "❌ Forget Storage",
                            DeleteTargetKind::Template => "🗑 Delete Template",
                            DeleteTargetKind::ToTemplate => "📋 Convert to Template",
                            DeleteTargetKind::None => "Confirm",
                        }).bold().color(crate::ui::theme::on_danger())
                    )
                    .fill(crate::ui::theme::danger(205, 35, 35))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(170, 25, 25)))
                    .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_confirm).clicked() {
                        action = ConfirmDeleteAction::Confirm {
                            kind: dialog.kind.clone(),
                            target_ref: dialog.target_ref.clone(),
                            target_name: dialog.target_name.clone(),
                        };
                    }
                });
            });
        });

    if !open || matches!(action, ConfirmDeleteAction::Cancel | ConfirmDeleteAction::Confirm { .. }) {
        dialog.is_open = false;
    }

    action
}
