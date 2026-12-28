use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, ScrollArea, Stroke, Ui, Vec2};
use crate::model::{ClusterState, HostRecord, SelectedItem, VmPowerState, VmRecord};

#[derive(Debug, Clone)]
pub struct MemoryTabState {
    pub selected_vm_ref: Option<String>,
    pub edit_mode_dmc: bool, // true = Dynamic Memory Control (range), false = Fixed memory
    pub edit_dynamic_min_mb: u64,
    pub edit_dynamic_max_mb: u64,
    pub edit_static_max_mb: u64,
    pub filter_vm_text: String,
    pub status_message: Option<(String, bool)>, // (message, is_error)
}

impl Default for MemoryTabState {
    fn default() -> Self {
        Self {
            selected_vm_ref: None,
            edit_mode_dmc: false,
            edit_dynamic_min_mb: 2048,
            edit_dynamic_max_mb: 4096,
            edit_static_max_mb: 4096,
            filter_vm_text: String::new(),
            status_message: None,
        }
    }
}

pub enum MemoryAction {
    None,
    ApplyVmMemory {
        vm_ref: String,
        dynamic_min_bytes: u64,
        dynamic_max_bytes: u64,
        static_max_bytes: u64,
    },
    SelectTarget(SelectedItem),
}

pub fn render_memory_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    tab_state: &mut MemoryTabState,
) -> MemoryAction {
    let mut action = MemoryAction::None;

    ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        // Notification banner
        if let Some((msg, is_err)) = &tab_state.status_message {
            let (bg, stroke, text_color, icon) = if *is_err {
                (crate::ui::theme::rgb(253, 237, 237), crate::ui::theme::rgb(239, 83, 80), crate::ui::theme::rgb(198, 40, 40), "⚠")
            } else {
                (crate::ui::theme::rgb(237, 247, 237), crate::ui::theme::rgb(76, 175, 80), crate::ui::theme::rgb(46, 125, 50), "✔")
            };

            egui::Frame::none()
                .fill(bg)
                .stroke(Stroke::new(1.0_f32, stroke))
                .rounding(crate::ui::theme::radius(4.0))
                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon).bold().color(text_color));
                        ui.label(RichText::new(msg).color(text_color));
                    });
                });
            ui.add_space(6.0);
        }

        match selected {
            SelectedItem::Vm(vm_ref) => {
                if let Some(vm) = state.vms.iter().find(|v| &v.opaque_ref == vm_ref) {
                    action = render_vm_memory(ui, state, vm, tab_state);
                } else {
                    ui.label("Selected Virtual Machine not found in cluster inventory.");
                }
            }
            SelectedItem::Host(host_ref) => {
                if let Some(host) = state.hosts.iter().find(|h| &h.opaque_ref == host_ref) {
                    action = render_host_memory(ui, state, host, tab_state);
                } else {
                    ui.label("Selected Host Node not found in cluster inventory.");
                }
            }
            SelectedItem::Pool(_) | SelectedItem::Sr(_) | SelectedItem::Network(_) | SelectedItem::None => {
                action = render_pool_memory(ui, state, tab_state);
            }
        }
    });

    action
}

// ---------------------------------------------------------------------------
// 1. VM MEMORY VIEW & MANAGEMENT
// ---------------------------------------------------------------------------
fn render_vm_memory(
    ui: &mut Ui,
    state: &ClusterState,
    vm: &VmRecord,
    tab_state: &mut MemoryTabState,
) -> MemoryAction {
    let mut action = MemoryAction::None;

    // Synchronize edit fields when switching VM
    if tab_state.selected_vm_ref.as_deref() != Some(&vm.opaque_ref) {
        tab_state.selected_vm_ref = Some(vm.opaque_ref.clone());
        tab_state.edit_dynamic_min_mb = vm.memory_dynamic_min / (1024 * 1024);
        tab_state.edit_dynamic_max_mb = vm.memory_dynamic_max / (1024 * 1024);
        tab_state.edit_static_max_mb = vm.memory_static_max / (1024 * 1024);
        tab_state.edit_mode_dmc = vm.memory_dynamic_min != vm.memory_dynamic_max;
        tab_state.status_message = None;
    }

    let actual_mb = vm.memory_actual_bytes as f64 / (1024.0 * 1024.0);
    let dyn_min_mb = vm.memory_dynamic_min as f64 / (1024.0 * 1024.0);
    let dyn_max_mb = vm.memory_dynamic_max as f64 / (1024.0 * 1024.0);
    let static_max_mb = vm.memory_static_max as f64 / (1024.0 * 1024.0);

    // Header
    ui.horizontal(|ui| {
        ui.heading(RichText::new(format!("Memory Allocation & Control: {}", vm.name_label)).size(16.0).bold());
        ui.add_space(8.0);
        let (power_color, power_text) = match vm.power_state {
            VmPowerState::Running => (crate::ui::theme::rgb(0, 150, 60), "⏺ Running"),
            VmPowerState::Halted => (crate::ui::theme::map(Color32::GRAY), "⏹ Halted"),
            VmPowerState::Suspended => (crate::ui::theme::rgb(200, 140, 0), "⏸ Suspended"),
            VmPowerState::Paused => (crate::ui::theme::rgb(200, 140, 0), "⏸ Paused"),
        };
        ui.colored_label(power_color, RichText::new(power_text).bold());
    });
    ui.label(RichText::new("Configure physical RAM allocation, dynamic ballooning limits, and hypervisor memory controls for this virtual machine.").size(12.0).color(crate::ui::theme::rgb(110, 115, 125)));
    ui.add_space(8.0);

    // 4 Key Metric Cards
    ui.horizontal(|ui| {
        metric_card(ui, "Allocated RAM", &format!("{:.0} MB", actual_mb), &format!("{:.2} GB assigned", actual_mb / 1024.0), crate::ui::theme::rgb(0, 110, 220));
        metric_card(ui, "Dynamic Range (DMC)", &format!("{:.0} - {:.0} MB", dyn_min_mb, dyn_max_mb), "Hypervisor target", crate::ui::theme::rgb(46, 125, 50));
        metric_card(ui, "Static Maximum", &format!("{:.0} MB", static_max_mb), &format!("{:.2} GB boot cap", static_max_mb / 1024.0), crate::ui::theme::rgb(120, 40, 160));
        
        let host_name = state.hosts.iter().find(|h| h.opaque_ref == vm.host_ref).map(|h| h.name_label.as_str()).unwrap_or("Pool");
        metric_card(ui, "Resident Host", host_name, "Hypervisor node", crate::ui::theme::rgb(80, 90, 105));
    });

    ui.add_space(12.0);

    // Visual Memory Allocation Bar
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Memory Allocation & Dynamic Range Breakdown").bold().size(13.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("Physical Cap: {:.0} MB", static_max_mb)).color(crate::ui::theme::map(Color32::GRAY)));
            });
        });
        ui.add_space(6.0);

        let bar_width = (ui.available_width() - 10.0).max(250.0);
        let bar_height = 28.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_width, bar_height), egui::Sense::hover());

        let painter = ui.painter();
        // Background track (Static max representation)
        painter.rect_filled(rect, 4.0, crate::ui::theme::rgb(230, 235, 242));
        painter.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(190, 200, 215)));

        let base_max = if static_max_mb > 0.0 { static_max_mb } else { 1024.0 };

        // Dynamic range span (blue)
        let min_ratio = (dyn_min_mb / base_max).clamp(0.0, 1.0) as f32;
        let max_ratio = (dyn_max_mb / base_max).clamp(0.0, 1.0) as f32;
        let dyn_rect = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + rect.width() * min_ratio, rect.min.y + 2.0),
            egui::pos2(rect.min.x + rect.width() * max_ratio, rect.max.y - 2.0),
        );
        painter.rect_filled(dyn_rect, 2.0, crate::ui::theme::rgb(180, 215, 255));
        painter.rect_stroke(dyn_rect, 2.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(90, 150, 230)));

        // Actual active memory bar (darker solid blue)
        let actual_ratio = (actual_mb / base_max).clamp(0.0, 1.0) as f32;
        let actual_rect = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + 2.0, rect.min.y + 2.0),
            egui::pos2(rect.min.x + rect.width() * actual_ratio, rect.max.y - 2.0),
        );
        painter.rect_filled(actual_rect, 2.0, crate::ui::theme::rgb(33, 150, 243));

        // Legend
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            legend_item(ui, crate::ui::theme::rgb(33, 150, 243), &format!("Active Allocated ({:.0} MB)", actual_mb));
            legend_item(ui, crate::ui::theme::rgb(180, 215, 255), &format!("Dynamic Balloon Range ({:.0} - {:.0} MB)", dyn_min_mb, dyn_max_mb));
            legend_item(ui, crate::ui::theme::rgb(230, 235, 242), &format!("Static Maximum Limit ({:.0} MB)", static_max_mb));
        });
    });

    ui.add_space(14.0);

    // Memory Management & Configuration Controls
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("⚙ Manage Memory Allocation (Gestione Memoria)").bold().size(13.0));
            ui.add_space(8.0);
            if vm.power_state == VmPowerState::Running {
                ui.label(RichText::new("⚡ Live dynamic adjustment supported").color(crate::ui::theme::rgb(0, 140, 50)).size(11.0));
            } else {
                ui.label(RichText::new("ℹ VM is halted: full static and dynamic limits can be modified").color(crate::ui::theme::rgb(90, 100, 115)).size(11.0));
            }
        });
        ui.add_space(6.0);

        // Mode Selector: Fixed vs Dynamic (DMC)
        ui.horizontal(|ui| {
            ui.label(RichText::new("Memory Mode:").bold());
            if ui.radio_value(&mut tab_state.edit_mode_dmc, false, "Fixed Memory (Static)").clicked() {
                tab_state.edit_dynamic_min_mb = tab_state.edit_static_max_mb;
                tab_state.edit_dynamic_max_mb = tab_state.edit_static_max_mb;
            }
            if ui.radio_value(&mut tab_state.edit_mode_dmc, true, "Dynamic Memory Control (DMC)").clicked()
                && tab_state.edit_dynamic_min_mb == tab_state.edit_dynamic_max_mb {
                    tab_state.edit_dynamic_min_mb = (tab_state.edit_static_max_mb / 2).max(512);
                }
        });

        ui.add_space(8.0);

        // Memory Presets Bar
        ui.horizontal(|ui| {
            ui.label(RichText::new("Quick Presets:").size(11.0).color(crate::ui::theme::map(Color32::GRAY)));
            let presets = [1024, 2048, 4096, 8192, 16384, 32768, 65536];
            for mb in presets {
                let label = if mb >= 1024 { format!("{} GB", mb / 1024) } else { format!("{} MB", mb) };
                if ui.button(label).clicked() {
                    tab_state.edit_static_max_mb = mb;
                    if tab_state.edit_mode_dmc {
                        tab_state.edit_dynamic_max_mb = mb;
                        tab_state.edit_dynamic_min_mb = (mb / 2).max(512);
                    } else {
                        tab_state.edit_dynamic_min_mb = mb;
                        tab_state.edit_dynamic_max_mb = mb;
                    }
                }
            }
        });

        ui.add_space(10.0);

        // Slider and Value Controls Grid
        if !tab_state.edit_mode_dmc {
            // Fixed Memory Controls
            ui.horizontal(|ui| {
                ui.label(RichText::new("Assigned RAM:").bold());
                let mut gb = (tab_state.edit_static_max_mb as f64) / 1024.0;
                if ui.add(egui::Slider::new(&mut gb, 0.5..=128.0).text("GB").step_by(0.5)).changed() {
                    tab_state.edit_static_max_mb = (gb * 1024.0).round() as u64;
                    tab_state.edit_dynamic_min_mb = tab_state.edit_static_max_mb;
                    tab_state.edit_dynamic_max_mb = tab_state.edit_static_max_mb;
                }
                ui.label(format!("({} MB)", tab_state.edit_static_max_mb));
            });
        } else {
            // DMC Range Controls Grid
            egui::Grid::new("vm_memory_dmc_edit_grid")
                .num_columns(3)
                .spacing([18.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Dynamic Minimum (Minimo Dinamico):").bold());
                    let mut d_min_gb = (tab_state.edit_dynamic_min_mb as f64) / 1024.0;
                    if ui.add(egui::Slider::new(&mut d_min_gb, 0.5..=64.0).text("GB").step_by(0.25)).changed() {
                        tab_state.edit_dynamic_min_mb = (d_min_gb * 1024.0).round() as u64;
                        if tab_state.edit_dynamic_min_mb > tab_state.edit_dynamic_max_mb {
                            tab_state.edit_dynamic_max_mb = tab_state.edit_dynamic_min_mb;
                        }
                        if tab_state.edit_dynamic_max_mb > tab_state.edit_static_max_mb {
                            tab_state.edit_static_max_mb = tab_state.edit_dynamic_max_mb;
                        }
                    }
                    ui.label(format!("{} MB (Floor limit under host pressure)", tab_state.edit_dynamic_min_mb));
                    ui.end_row();

                    ui.label(RichText::new("Dynamic Maximum (Massimo Dinamico):").bold());
                    let mut d_max_gb = (tab_state.edit_dynamic_max_mb as f64) / 1024.0;
                    if ui.add(egui::Slider::new(&mut d_max_gb, 0.5..=128.0).text("GB").step_by(0.5)).changed() {
                        tab_state.edit_dynamic_max_mb = (d_max_gb * 1024.0).round() as u64;
                        if tab_state.edit_dynamic_max_mb < tab_state.edit_dynamic_min_mb {
                            tab_state.edit_dynamic_min_mb = tab_state.edit_dynamic_max_mb;
                        }
                        if tab_state.edit_dynamic_max_mb > tab_state.edit_static_max_mb {
                            tab_state.edit_static_max_mb = tab_state.edit_dynamic_max_mb;
                        }
                    }
                    ui.label(format!("{} MB (Normal operational ceiling)", tab_state.edit_dynamic_max_mb));
                    ui.end_row();

                    ui.label(RichText::new("Static Maximum (Massimo Fisico):").bold());
                    let mut s_max_gb = (tab_state.edit_static_max_mb as f64) / 1024.0;
                    if ui.add(egui::Slider::new(&mut s_max_gb, 0.5..=256.0).text("GB").step_by(1.0)).changed() {
                        tab_state.edit_static_max_mb = (s_max_gb * 1024.0).round() as u64;
                        if tab_state.edit_static_max_mb < tab_state.edit_dynamic_max_mb {
                            tab_state.edit_dynamic_max_mb = tab_state.edit_static_max_mb;
                        }
                    }
                    ui.label(format!("{} MB (Boot allocation ceiling)", tab_state.edit_static_max_mb));
                    ui.end_row();
                });
        }

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);

        // Apply and Reset Buttons
        ui.horizontal(|ui| {
            let is_modified = tab_state.edit_dynamic_min_mb != (vm.memory_dynamic_min / (1024 * 1024))
                || tab_state.edit_dynamic_max_mb != (vm.memory_dynamic_max / (1024 * 1024))
                || tab_state.edit_static_max_mb != (vm.memory_static_max / (1024 * 1024));

            let btn_apply = egui::Button::new(
                RichText::new("💾 Applica Modifiche Memoria (Apply Memory Changes)").bold().color(crate::ui::theme::on_primary()),
            )
            .fill(if is_modified { crate::ui::theme::primary(0, 120, 215) } else { crate::ui::theme::primary(50, 140, 220) })
            .rounding(crate::ui::theme::radius(3.0));

            if ui.add(btn_apply).clicked() {
                let dynamic_min_bytes = tab_state.edit_dynamic_min_mb * 1024 * 1024;
                let dynamic_max_bytes = tab_state.edit_dynamic_max_mb * 1024 * 1024;
                let static_max_bytes = tab_state.edit_static_max_mb * 1024 * 1024;

                action = MemoryAction::ApplyVmMemory {
                    vm_ref: vm.opaque_ref.clone(),
                    dynamic_min_bytes,
                    dynamic_max_bytes,
                    static_max_bytes,
                };

                tab_state.status_message = Some((
                    format!(
                        "Memoria configurata per {}: Dinamica {} - {} MB, Massima {} MB",
                        vm.name_label, tab_state.edit_dynamic_min_mb, tab_state.edit_dynamic_max_mb, tab_state.edit_static_max_mb
                    ),
                    false,
                ));
            }

            if ui.button("🔄 Ripristina Valori (Revert)").clicked() {
                tab_state.edit_dynamic_min_mb = vm.memory_dynamic_min / (1024 * 1024);
                tab_state.edit_dynamic_max_mb = vm.memory_dynamic_max / (1024 * 1024);
                tab_state.edit_static_max_mb = vm.memory_static_max / (1024 * 1024);
                tab_state.edit_mode_dmc = vm.memory_dynamic_min != vm.memory_dynamic_max;
                tab_state.status_message = Some(("Valori ripristinati allo stato iniziale.".into(), false));
            }
        });
    });

    action
}

// ---------------------------------------------------------------------------
// 2. HOST NODE MEMORY VIEW (RAM OCCUPANCY BY ITS RESIDENT VMS)
// ---------------------------------------------------------------------------
fn render_host_memory(
    ui: &mut Ui,
    state: &ClusterState,
    host: &HostRecord,
    tab_state: &mut MemoryTabState,
) -> MemoryAction {
    let mut action = MemoryAction::None;

    let total_gb = host.memory_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let free_gb = host.memory_free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let used_gb = total_gb - free_gb;
    let used_pct = if total_gb > 0.0 { (used_gb / total_gb) * 100.0 } else { 0.0 };

    // VMs on this host
    let host_vms: Vec<&VmRecord> = state.vms.iter().filter(|v| v.host_ref == host.opaque_ref).collect();
    let vms_mem_bytes: u64 = host_vms.iter().map(|v| v.memory_actual_bytes).sum();
    let vms_mem_gb = vms_mem_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let vms_pct = if total_gb > 0.0 { (vms_mem_gb / total_gb) * 100.0 } else { 0.0 };

    let dom0_overhead_gb = (used_gb - vms_mem_gb).max(0.0);
    let dom0_pct = if total_gb > 0.0 { (dom0_overhead_gb / total_gb) * 100.0 } else { 0.0 };

    // Header
    ui.horizontal(|ui| {
        ui.heading(RichText::new(format!("Host Node Memory Occupancy: {}", host.name_label)).size(16.0).bold());
        ui.add_space(8.0);
        if host.is_master {
            ui.colored_label(crate::ui::theme::rgb(0, 102, 204), RichText::new("👑 Pool Master").bold());
        }
    });
    ui.label(RichText::new("Physical host RAM distribution and resident virtual machine memory allocations.").size(12.0).color(crate::ui::theme::rgb(110, 115, 125)));
    ui.add_space(8.0);

    // Summary Metric Cards
    ui.horizontal(|ui| {
        metric_card(ui, "Host Physical RAM", &format!("{:.1} GB", total_gb), "Total installed memory", crate::ui::theme::rgb(0, 110, 220));
        metric_card(ui, "RAM Used by VMs", &format!("{:.1} GB ({:.1}%)", vms_mem_gb, vms_pct), &format!("Across {} resident VMs", host_vms.len()), crate::ui::theme::rgb(33, 150, 243));
        metric_card(ui, "Xen Dom0 / Control", &format!("{:.1} GB ({:.1}%)", dom0_overhead_gb, dom0_pct), "Hypervisor overhead", crate::ui::theme::rgb(140, 60, 180));
        metric_card(ui, "Available Free RAM", &format!("{:.1} GB ({:.1}%)", free_gb, 100.0 - used_pct), "Free for new VMs", crate::ui::theme::rgb(46, 125, 50));
    });

    ui.add_space(12.0);

    // Visual Stacked Bar Chart of Host Memory
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Host Physical RAM Allocation Breakdown").bold().size(13.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("Total: {:.1} GB", total_gb)).color(crate::ui::theme::map(Color32::GRAY)));
            });
        });
        ui.add_space(6.0);

        let bar_width = (ui.available_width() - 10.0).max(250.0);
        let bar_height = 28.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_width, bar_height), egui::Sense::hover());

        let painter = ui.painter();
        // Background
        painter.rect_filled(rect, 4.0, crate::ui::theme::rgb(235, 238, 242));
        painter.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(195, 205, 218)));

        // 1. Dom0 / System segment (Purple)
        let dom0_w = rect.width() * (dom0_pct as f32 / 100.0).clamp(0.0, 1.0);
        let dom0_rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + dom0_w, rect.max.y));
        painter.rect_filled(dom0_rect, 0.0, crate::ui::theme::rgb(142, 68, 173));

        // 2. VMs Allocation segment (Blue)
        let vms_w = rect.width() * (vms_pct as f32 / 100.0).clamp(0.0, 1.0);
        let vms_rect = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + dom0_w, rect.min.y),
            egui::pos2(rect.min.x + dom0_w + vms_w, rect.max.y),
        );
        painter.rect_filled(vms_rect, 0.0, crate::ui::theme::rgb(33, 150, 243));

        // 3. Free RAM segment (Green / Light)
        let free_w = rect.width() - (dom0_w + vms_w);
        if free_w > 0.0 {
            let free_rect = egui::Rect::from_min_max(
                egui::pos2(rect.min.x + dom0_w + vms_w, rect.min.y),
                rect.max,
            );
            painter.rect_filled(free_rect, 0.0, crate::ui::theme::rgb(76, 175, 80));
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            legend_item(ui, crate::ui::theme::rgb(142, 68, 173), &format!("Xen Dom0 ({:.1} GB / {:.1}%)", dom0_overhead_gb, dom0_pct));
            legend_item(ui, crate::ui::theme::rgb(33, 150, 243), &format!("Virtual Machines ({:.1} GB / {:.1}%)", vms_mem_gb, vms_pct));
            legend_item(ui, crate::ui::theme::rgb(76, 175, 80), &format!("Free Physical RAM ({:.1} GB / {:.1}%)", free_gb, 100.0 - used_pct));
        });
    });

    ui.add_space(14.0);

    // Detailed Table of Resident VMs & Memory Usage
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Occupazione RAM delle Virtual Machine del Nodo").bold().size(13.0));
            ui.add_space(8.0);
            ui.label(format!("({} Virtual Machines resident)", host_vms.len()));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::TextEdit::singleline(&mut tab_state.filter_vm_text).hint_text("🔍 Filtra VM per nome...").desired_width(180.0));
            });
        });
        ui.add_space(6.0);

        let filter = tab_state.filter_vm_text.to_lowercase();
        let filtered_vms: Vec<&&VmRecord> = host_vms.iter()
            .filter(|v| filter.is_empty() || v.name_label.to_lowercase().contains(&filter))
            .collect();

        if filtered_vms.is_empty() {
            ui.label("Nessuna macchina virtuale corrisponde al filtro o è residente su questo host.");
        } else {
            egui::Grid::new("host_vms_memory_table")
                .num_columns(7)
                .spacing([14.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("Stato").bold());
                    ui.label(RichText::new("Macchina Virtuale (VM)").bold());
                    ui.label(RichText::new("RAM Assegnata").bold());
                    ui.label(RichText::new("% RAM Host").bold());
                    ui.label(RichText::new("Intervallo Dinamico (DMC)").bold());
                    ui.label(RichText::new("Massimo Fisico").bold());
                    ui.label(RichText::new("Azioni").bold());
                    ui.end_row();

                    for vm in filtered_vms {
                        // 1. Status Icon
                        let (icon_color, icon_txt) = match vm.power_state {
                            VmPowerState::Running => (crate::ui::theme::rgb(0, 160, 60), "⏺ Running"),
                            VmPowerState::Halted => (crate::ui::theme::map(Color32::GRAY), "⏹ Halted"),
                            VmPowerState::Suspended => (crate::ui::theme::rgb(200, 140, 0), "⏸ Suspended"),
                            VmPowerState::Paused => (crate::ui::theme::rgb(200, 140, 0), "⏸ Paused"),
                        };
                        ui.colored_label(icon_color, icon_txt);

                        // 2. VM Name
                        ui.horizontal(|ui| {
                            ui.label("🖥");
                            ui.label(RichText::new(&vm.name_label).bold());
                        });

                        // 3. Allocated RAM
                        let vm_gb = vm.memory_actual_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                        let vm_mb = vm.memory_actual_bytes / (1024 * 1024);
                        ui.label(format!("{:.2} GB ({} MB)", vm_gb, vm_mb));

                        // 4. % of Host RAM with progress bar
                        let share_pct = if total_gb > 0.0 { (vm_gb / total_gb) * 100.0 } else { 0.0 };
                        ui.horizontal(|ui| {
                            let prog = egui::ProgressBar::new((share_pct / 100.0) as f32)
                                .desired_width(70.0)
                                .text(format!("{:.1}%", share_pct));
                            crate::ui::theme::progress(ui, prog);
                        });

                        // 5. Dynamic Range
                        let d_min = vm.memory_dynamic_min / (1024 * 1024);
                        let d_max = vm.memory_dynamic_max / (1024 * 1024);
                        ui.label(format!("{} - {} MB", d_min, d_max));

                        // 6. Static Max
                        let s_max = vm.memory_static_max / (1024 * 1024);
                        ui.label(format!("{} MB", s_max));

                        // 7. Action: Select and Manage
                        if ui.button("⚙ Gestisci Memoria").clicked() {
                            action = MemoryAction::SelectTarget(SelectedItem::Vm(vm.opaque_ref.clone()));
                        }
                        ui.end_row();
                    }
                });
        }
    });

    action
}

// ---------------------------------------------------------------------------
// 3. POOL MEMORY VIEW (NODE DISTRIBUTION & RESPECTIVE VMS RAM)
// ---------------------------------------------------------------------------
fn render_pool_memory(
    ui: &mut Ui,
    state: &ClusterState,
    _tab_state: &mut MemoryTabState,
) -> MemoryAction {
    let mut action = MemoryAction::None;

    // Calculate pool-wide memory statistics
    let pool_total_bytes: u64 = state.hosts.iter().map(|h| h.memory_total_bytes).sum();
    let pool_free_bytes: u64 = state.hosts.iter().map(|h| h.memory_free_bytes).sum();
    let pool_used_bytes = pool_total_bytes.saturating_sub(pool_free_bytes);

    let pool_total_gb = pool_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let pool_used_gb = pool_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let pool_free_gb = pool_free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let pool_used_pct = if pool_total_gb > 0.0 { (pool_used_gb / pool_total_gb) * 100.0 } else { 0.0 };

    let total_vms_mem_bytes: u64 = state.vms.iter().map(|v| v.memory_actual_bytes).sum();
    let total_vms_mem_gb = total_vms_mem_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let running_vms_count = state.vms.iter().filter(|v| v.power_state == VmPowerState::Running).count();

    // Header
    ui.horizontal(|ui| {
        ui.heading(RichText::new(format!("Pool Memory Distribution: {}", state.pool.name_label)).size(16.0).bold());
        ui.add_space(8.0);
        ui.colored_label(crate::ui::theme::rgb(0, 102, 204), RichText::new(format!("{} Host Nodes", state.hosts.len())).bold());
    });
    ui.label(RichText::new("Cluster-wide memory balancing, node RAM allocations, and virtual machine workloads distribution.").size(12.0).color(crate::ui::theme::rgb(110, 115, 125)));
    ui.add_space(8.0);

    // Pool Global Metrics Cards
    ui.horizontal(|ui| {
        metric_card(ui, "Pool Total RAM", &format!("{:.1} GB", pool_total_gb), &format!("Across {} hypervisor hosts", state.hosts.len()), crate::ui::theme::rgb(0, 110, 220));
        metric_card(ui, "RAM Utilized by VMs", &format!("{:.1} GB", total_vms_mem_gb), &format!("{} active / {} total VMs", running_vms_count, state.vms.len()), crate::ui::theme::rgb(33, 150, 243));
        metric_card(ui, "Pool Free Memory", &format!("{:.1} GB", pool_free_gb), &format!("{:.1}% available capacity", 100.0 - pool_used_pct), crate::ui::theme::rgb(46, 125, 50));
        metric_card(ui, "Pool Allocation Rate", &format!("{:.1}%", pool_used_pct), "Aggregate memory pressure", crate::ui::theme::rgb(142, 68, 173));
    });

    ui.add_space(14.0);

    // Node Distribution Breakdown
    ui.label(RichText::new("Distribuzione della RAM tra i Nodi Host e le rispettive VM").bold().size(14.0));
    ui.add_space(6.0);

    for host in &state.hosts {
        let host_total_gb = host.memory_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let host_free_gb = host.memory_free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let host_used_gb = host_total_gb - host_free_gb;
        let host_used_pct = if host_total_gb > 0.0 { (host_used_gb / host_total_gb) * 100.0 } else { 0.0 };

        let host_vms: Vec<&VmRecord> = state.vms.iter().filter(|v| v.host_ref == host.opaque_ref).collect();
        let host_vms_mem_bytes: u64 = host_vms.iter().map(|v| v.memory_actual_bytes).sum();
        let host_vms_mem_gb = host_vms_mem_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let host_vms_pct = if host_total_gb > 0.0 { (host_vms_mem_gb / host_total_gb) * 100.0 } else { 0.0 };
        let dom0_gb = (host_used_gb - host_vms_mem_gb).max(0.0);
        let dom0_pct = if host_total_gb > 0.0 { (dom0_gb / host_total_gb) * 100.0 } else { 0.0 };

        ui.group(|ui| {
            // Node Header
            ui.horizontal(|ui| {
                ui.label(RichText::new("🖥").size(15.0));
                ui.label(RichText::new(&host.name_label).bold().size(14.0));
                ui.label(RichText::new(format!("({})", host.address)).color(crate::ui::theme::map(Color32::GRAY)));

                if host.is_master {
                    ui.colored_label(crate::ui::theme::rgb(0, 102, 204), RichText::new("👑 Master").bold());
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("🔍 Dettaglio Nodo").clicked() {
                        action = MemoryAction::SelectTarget(SelectedItem::Host(host.opaque_ref.clone()));
                    }
                    ui.label(RichText::new(format!(
                        "Usata: {:.1} GB / {:.1} GB ({:.1}%) | Libera: {:.1} GB",
                        host_used_gb, host_total_gb, host_used_pct, host_free_gb
                    )).bold().color(crate::ui::theme::rgb(40, 50, 70)));
                });
            });

            ui.add_space(4.0);

            // Node Memory Bar
            let bar_width = (ui.available_width() - 8.0).max(200.0);
            let bar_height = 20.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_width, bar_height), egui::Sense::hover());

            let painter = ui.painter();
            painter.rect_filled(rect, 3.0, crate::ui::theme::rgb(235, 238, 242));
            painter.rect_stroke(rect, 3.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(200, 210, 220)));

            let dom0_w = rect.width() * (dom0_pct as f32 / 100.0).clamp(0.0, 1.0);
            let vms_w = rect.width() * (host_vms_pct as f32 / 100.0).clamp(0.0, 1.0);

            // Dom0
            painter.rect_filled(
                egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + dom0_w, rect.max.y)),
                0.0,
                crate::ui::theme::rgb(142, 68, 173),
            );
            // VMs
            painter.rect_filled(
                egui::Rect::from_min_max(egui::pos2(rect.min.x + dom0_w, rect.min.y), egui::pos2(rect.min.x + dom0_w + vms_w, rect.max.y)),
                0.0,
                crate::ui::theme::rgb(33, 150, 243),
            );
            // Free
            let free_w = rect.width() - (dom0_w + vms_w);
            if free_w > 0.0 {
                painter.rect_filled(
                    egui::Rect::from_min_max(egui::pos2(rect.min.x + dom0_w + vms_w, rect.min.y), rect.max),
                    0.0,
                    crate::ui::theme::rgb(76, 175, 80),
                );
            }

            ui.add_space(4.0);

            // Collapsible / Sub-table of VMs on this Node
            egui::CollapsingHeader::new(format!(
                "Virtual Machine Residenti su questo Nodo: {} VM ({:.1} GB RAM allocata)",
                host_vms.len(), host_vms_mem_gb
            ))
            .default_open(true)
            .show(ui, |ui| {
                if host_vms.is_empty() {
                    ui.label("Nessuna VM attiva al momento su questo nodo.");
                } else {
                    egui::Grid::new(format!("pool_host_vms_mem_{}", host.opaque_ref))
                        .num_columns(5)
                        .spacing([14.0, 6.0])
                        .striped(true)
                        .show(ui, |ui| {
                            ui.label(RichText::new("VM").bold());
                            ui.label(RichText::new("Stato").bold());
                            ui.label(RichText::new("RAM Utilizzata").bold());
                            ui.label(RichText::new("% Quota Nodo").bold());
                            ui.label(RichText::new("Azione").bold());
                            ui.end_row();

                            for vm in &host_vms {
                                ui.label(&vm.name_label);
                                let (sc, st) = match vm.power_state {
                                    VmPowerState::Running => (crate::ui::theme::rgb(0, 160, 60), "Running"),
                                    VmPowerState::Halted => (crate::ui::theme::map(Color32::GRAY), "Halted"),
                                    VmPowerState::Suspended => (crate::ui::theme::rgb(200, 140, 0), "Suspended"),
                                    VmPowerState::Paused => (crate::ui::theme::rgb(200, 140, 0), "Paused"),
                                };
                                ui.colored_label(sc, st);

                                let vm_gb = vm.memory_actual_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                ui.label(format!("{:.2} GB ({} MB)", vm_gb, vm.memory_actual_bytes / (1024 * 1024)));

                                let share_pct = if host_total_gb > 0.0 { (vm_gb / host_total_gb) * 100.0 } else { 0.0 };
                                ui.label(format!("{:.1}%", share_pct));

                                if ui.button("⚙ Gestisci").clicked() {
                                    action = MemoryAction::SelectTarget(SelectedItem::Vm(vm.opaque_ref.clone()));
                                }
                                ui.end_row();
                            }
                        });
                }
            });
        });
        ui.add_space(8.0);
    }

    action
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------
fn metric_card(ui: &mut Ui, title: &str, value: &str, subtitle: &str, accent: Color32) {
    egui::Frame::none()
        .fill(crate::ui::theme::rgb(245, 247, 250))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(130.0);
            ui.colored_label(accent, RichText::new(title).size(11.0).bold());
            ui.add_space(2.0);
            ui.label(RichText::new(value).size(16.0).bold().color(crate::ui::theme::rgb(20, 30, 45)));
            ui.add_space(1.0);
            ui.label(RichText::new(subtitle).size(10.0).color(crate::ui::theme::map(Color32::GRAY)));
        });
}

fn legend_item(ui: &mut Ui, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 2.0, color);
        ui.label(RichText::new(text).size(11.0).color(crate::ui::theme::rgb(60, 70, 85)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ClusterState;

    #[test]
    fn test_memory_tab_state_defaults() {
        let state = MemoryTabState::default();
        assert_eq!(state.selected_vm_ref, None);
        assert!(!state.edit_mode_dmc);
        assert_eq!(state.edit_dynamic_min_mb, 2048);
        assert_eq!(state.edit_dynamic_max_mb, 4096);
        assert_eq!(state.edit_static_max_mb, 4096);
    }

    #[test]
    fn test_pool_and_host_memory_aggregation() {
        let cluster = ClusterState::mock_cluster();
        assert!(!cluster.hosts.is_empty());
        assert!(!cluster.vms.is_empty());

        let host = &cluster.hosts[0];
        let host_vms: Vec<&VmRecord> = cluster.vms.iter().filter(|v| v.host_ref == host.opaque_ref).collect();
        let total_vms_mem: u64 = host_vms.iter().map(|v| v.memory_actual_bytes).sum();
        assert!(total_vms_mem > 0);
        assert!(total_vms_mem < host.memory_total_bytes);

        let pool_total: u64 = cluster.hosts.iter().map(|h| h.memory_total_bytes).sum();
        let pool_free: u64 = cluster.hosts.iter().map(|h| h.memory_free_bytes).sum();
        assert!(pool_total > pool_free);
    }
}

