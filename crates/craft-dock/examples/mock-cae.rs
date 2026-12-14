//! MockCAE: a stand-in for the simulation app.
//!
//! Run it by itself and it is a window that can open MockCAD in a panel. Started by MockCAD it
//! has no window and draws this same interface inside MockCAD instead.

// An example prints its error and draws with f32 trigonometry (display only).
#![allow(clippy::print_stderr, clippy::disallowed_methods)]

#[path = "common/logger.rs"]
mod logger;
#[path = "common/partner.rs"]
mod partner;
#[path = "common/undock.rs"]
mod undock;

use craft_dock::ToolSet;
use craft_dock::app::{AppEnv, DockableApp};

struct MockCae {
    load: f32,
    solved: bool,
    phase: f32,
    /// Whether it was undocked when it last logged its state.
    logged: Option<bool>,
}

fn tool_set(id: &str, name: &str, description: &str) -> ToolSet {
    ToolSet { id: id.into(), name: name.into(), description: description.into() }
}

impl DockableApp for MockCae {
    fn name(&self) -> &'static str {
        "MockCAE"
    }

    fn tool_sets(&self) -> Vec<ToolSet> {
        vec![
            tool_set("linear-static", "Linear static", "One load case, automatic mesh, stress and displacement."),
            tool_set("mesh", "Mesh controls", "Element size, refinement regions and element types."),
            tool_set("nonlinear", "Nonlinear", "Large deformation, contact and plasticity."),
            tool_set("dynamics", "Dynamics", "Modal, harmonic and explicit steps."),
        ]
    }

    /// What a designer gets when they open CAE from inside CAD: one simple check, nothing else.
    fn docked_default(&self) -> Vec<String> {
        vec!["linear-static".into()]
    }

    fn ui(&mut self, ui: &mut egui::Ui, env: &mut AppEnv) {
        undock::log_on_move(ui, env, &mut self.logged, || {
            format!("load {:.1} N, {}, tool sets {:?}", self.load, if self.solved { "solved" } else { "not solved" }, env.enabled_tool_sets)
        });
        if !env.docked {
            ui.heading("MockCAE");
        }

        ui.horizontal_wrapped(|ui| {
            if env.is_enabled("linear-static") {
                let _ = ui.button("Fix face");
                let _ = ui.button("Apply load");
                if ui.button("Solve").clicked() {
                    self.solved = true;
                }
                ui.separator();
            }
            if env.is_enabled("mesh") {
                let _ = ui.button("Element size");
                let _ = ui.button("Refine region");
                ui.separator();
            }
            if env.is_enabled("nonlinear") {
                let _ = ui.button("Contact");
                let _ = ui.button("Plasticity");
                ui.separator();
            }
            if env.is_enabled("dynamics") {
                let _ = ui.button("Modal step");
                let _ = ui.button("Explicit step");
                ui.separator();
            }
            ui.menu_button("More tools", |ui| {
                for set in self.tool_sets() {
                    let mut on = env.is_enabled(&set.id);
                    if ui.checkbox(&mut on, set.name.as_str()).on_hover_text(set.description.as_str()).changed() {
                        env.set_enabled(&set.id, on);
                    }
                }
            });
            undock::controls(ui, env, "MockCAD");
        });

        ui.horizontal(|ui| {
            ui.label("Load (N):");
            if ui.add(egui::Slider::new(&mut self.load, 0.0..=1000.0)).changed() {
                self.solved = false;
            }
            ui.label(if self.solved { "Solved" } else { "Not solved" });
        });

        // The "viewport": a beam whose colour bands stand in for a stress plot.
        let (response, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::hover());
        let rect = response.rect;
        painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
        self.phase += ui.input(|input| input.stable_dt).min(0.1);
        ui.ctx().request_repaint();

        let beam = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width() * 0.8, rect.height() * 0.18));
        let bands = 24;
        let sway = (self.phase * 2.0).sin() * 0.5 + 0.5;
        for i in 0..bands {
            let t = i as f32 / bands as f32;
            let left = beam.left() + beam.width() * t;
            let droop = if self.solved { self.load * 0.03 * t * t * (0.6 + 0.4 * sway) } else { 0.0 };
            let band = egui::Rect::from_min_size(egui::pos2(left, beam.top() + droop), egui::vec2(beam.width() / bands as f32 + 1.0, beam.height()));
            let colour = if self.solved {
                // Highest at the fixed end, as in a cantilever.
                let stress = (1.0 - t) * (self.load / 1000.0);
                egui::Color32::from_rgb((255.0 * stress) as u8, (180.0 * (1.0 - stress)) as u8, (255.0 * (1.0 - stress)) as u8)
            } else {
                egui::Color32::GRAY
            };
            painter.rect_filled(band, 0.0, colour);
        }
        painter.text(
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            if self.solved { "Stress (mock)" } else { "Press Solve" },
            egui::FontId::proportional(14.0),
            ui.visuals().text_color(),
        );
    }
}

fn main() {
    logger::install();
    let app = MockCae { load: 400.0, solved: false, phase: 0.0, logged: None };
    // `--open` opens the partner at once; `--partner PATH` opens another app instead of MockCAD.
    let partner = partner::from_args("MockCAD", "mock-cad");
    if let Err(e) = craft_dock::app::run(app, partner) {
        eprintln!("mock-cae: {e}");
        std::process::exit(1);
    }
}
