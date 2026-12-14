//! MockCAD: a stand-in for the design app.
//!
//! Run it by itself and it is a window that can open MockCAE in a panel. Started by MockCAE it
//! has no window and draws this same interface inside MockCAE instead. All of that is in
//! `craft_dock::app::run`; this file is only the app's own interface.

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

struct MockCad {
    turns: f32,
    spin: bool,
    part_name: String,
    extrudes: u32,
    /// Whether it was undocked when it last logged its state.
    logged: Option<bool>,
}

fn tool_set(id: &str, name: &str, description: &str) -> ToolSet {
    ToolSet { id: id.into(), name: name.into(), description: description.into() }
}

impl DockableApp for MockCad {
    fn name(&self) -> &'static str {
        "MockCAD"
    }

    fn tool_sets(&self) -> Vec<ToolSet> {
        vec![
            tool_set("sketch", "Sketch", "Lines, arcs, constraints and dimensions on a plane."),
            tool_set("model", "Model", "Extrude, revolve, fillet and the other solid features."),
            tool_set("assembly", "Assembly", "Components, joints and motion."),
            tool_set("drawing", "Drawing", "Sheets, views and annotations."),
        ]
    }

    /// What a simulation user gets when they open CAD from inside CAE: just enough to change the
    /// shape.
    fn docked_default(&self) -> Vec<String> {
        vec!["sketch".into(), "model".into()]
    }

    fn ui(&mut self, ui: &mut egui::Ui, env: &mut AppEnv) {
        undock::log_on_move(ui, env, &mut self.logged, || {
            format!("part {:?}, {} extrudes, tool sets {:?}", self.part_name, self.extrudes, env.enabled_tool_sets)
        });
        // The title is window chrome: a docked app leaves it to its host.
        if !env.docked {
            ui.heading("MockCAD");
        }

        // The ribbon: one group of buttons per enabled tool set.
        ui.horizontal_wrapped(|ui| {
            if env.is_enabled("sketch") {
                let _ = ui.button("Line");
                let _ = ui.button("Arc");
                let _ = ui.button("Dimension");
                ui.separator();
            }
            if env.is_enabled("model") {
                if ui.button("Extrude").clicked() {
                    self.extrudes += 1;
                }
                let _ = ui.button("Fillet");
                ui.separator();
            }
            if env.is_enabled("assembly") {
                let _ = ui.button("Insert component");
                let _ = ui.button("Joint");
                ui.separator();
            }
            if env.is_enabled("drawing") {
                let _ = ui.button("New sheet");
                let _ = ui.button("Section view");
                ui.separator();
            }
            // Progressive disclosure from the inside: the user (or the app's agent) can always
            // pull in more than the host first asked for.
            ui.menu_button("More tools", |ui| {
                for set in self.tool_sets() {
                    let mut on = env.is_enabled(&set.id);
                    if ui.checkbox(&mut on, set.name.as_str()).on_hover_text(set.description.as_str()).changed() {
                        env.set_enabled(&set.id, on);
                    }
                }
            });
            undock::controls(ui, env, "MockCAE");
        });

        ui.horizontal(|ui| {
            ui.label("Part:");
            ui.text_edit_singleline(&mut self.part_name);
            ui.checkbox(&mut self.spin, "Spin");
            ui.label(format!("Extrudes: {}", self.extrudes));
        });

        // The "viewport": something that moves, to show live frames, and that follows a drag,
        // to show forwarded input.
        let (response, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        if response.dragged() {
            self.turns += response.drag_delta().x * 0.002;
        }
        if self.spin {
            self.turns += ui.input(|input| input.stable_dt).min(0.1) * 0.1;
            ui.ctx().request_repaint();
        }
        let rect = response.rect;
        painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
        let centre = rect.center();
        let radius = rect.width().min(rect.height()) * 0.35;
        let sides = 4 + self.extrudes.min(8) as usize;
        let corners: Vec<egui::Pos2> = (0..sides)
            .map(|i| {
                let angle = (self.turns + i as f32 / sides as f32) * std::f32::consts::TAU;
                centre + radius * egui::vec2(angle.cos(), angle.sin())
            })
            .collect();
        let colour = egui::Color32::from_rgb(90, 160, 255);
        for corner in &corners {
            painter.line_segment([centre, *corner], egui::Stroke::new(1.0, colour.gamma_multiply(0.4)));
        }
        painter.add(egui::Shape::closed_line(corners, egui::Stroke::new(2.5, colour)));
        painter.text(
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            format!("{}  (drag to turn)", self.part_name),
            egui::FontId::proportional(14.0),
            ui.visuals().text_color(),
        );
    }
}

fn main() {
    logger::install();
    let app = MockCad { turns: 0.0, spin: true, part_name: "Bracket".into(), extrudes: 0, logged: None };
    // `--open` opens the partner at once; `--partner PATH` opens another app instead of MockCAE.
    let partner = partner::from_args("MockCAE", "mock-cae");
    if let Err(e) = craft_dock::app::run(app, partner) {
        eprintln!("mock-cad: {e}");
        std::process::exit(1);
    }
}
