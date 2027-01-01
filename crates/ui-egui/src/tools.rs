//! Interactive sketch tools: click points on the sketch plane (or pick sketch entities) and the
//! tool runs the matching command. Tools are UI state only; the work is done by commands.

use cad_geom::det::DetMath;
use cad_values::Vec2;
use egui::{Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Definition, Input, Mode, Registration, Route, Visit};

use crate::SolveApp;
use crate::tool_modifiers::{Audit, Binding, Match, ModAction, ModifierCombo, Scope, ToolModifiers, Trigger};
use crate::viewport::{Hit, Proj, pick_for_tool as pick, sketch_point_at};

/// Every command added after the viewport inventory needs a checked form
/// definition for its modes or a reason why it never starts a tool.
pub const REGISTRATIONS: &[Definition] = &[
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "construct.plane.best_fit",
            reason: "takes its points as parameters, and has no button or dialog yet",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "annotation.graphics.read",
            reason: "searches the text of an imported STEP file and returns the evidence",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "annotation.datum_system.list",
            reason: "lists the datum systems the saved tolerance frames use, and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "annotation.zone.check",
            reason: "reads measured points a program gives it, and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "annotation.query",
            reason: "reads the annotations of a model for a script or an agent, and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "annotation.zone.save_check",
            reason: "takes measured points from a program and saves their flatness check",
        })
    },
    || Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive { command: "assembly.clash_review.list", reason: "lists records" }),
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "view.camera",
            reason: "reads where the view looks from and to, and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "view.roll_left",
            reason: "turns the view one step and opens nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "view.roll_right",
            reason: "turns the view one step and opens nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "annotation.check.audit",
            reason: "compares a list of checks with a report, both given by a program, and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "assembly.clash_review.save_check",
            reason: "checks every body with the values given and saves what it found",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "annotation.check.compare",
            reason: "compares two saved reports a program gives it and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "assembly.clash_review.set",
            reason: "takes both parts and the decision as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "select.components",
            reason: "it selects at once, from the component given or the selection",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "inspect.section.curves",
            reason: "a query for scripts and agents: it returns the cut's curves, and has no button or dialog",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "browser.name_order",
            reason: "sorts Browser rows using the placement path and direction supplied by the menu",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "browser.see_through",
            reason: "switches how the selected parts are drawn",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "canvas.check_dimensions",
            reason: "adds up the lengths a program gives it and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "motion.motor_check",
            reason: "checks the motors of a motion run against the numbers it is given and changes nothing in the design",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "inspect.undercuts",
            reason: "it only reads a body and returns a report, called with its parameters",
        })
    },
    register_cable_route,
    || Ok(Registration::NonInteractive { command: "route.preview", reason: "Solves a supplied route and optional grip without opening a tool." }),
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "mesh.check",
            reason: "it only reads the mesh and returns a report",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "measurement.add",
            reason: "keeps a measurement of the items given",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "measurement.delete",
            reason: "deletes the kept measurement given",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "measurement.edit",
            reason: "changes the kept measurement given",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "measurement.list",
            reason: "lists the kept measurements",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "browser.toggle_bodies",
            reason: "hides or shows every body at once and takes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "file.list",
            reason: "lists files in an allowed folder and never opens a tool",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "file.export_parts",
            reason: "takes the folder and the file names as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "sketch.fillet.edit",
            reason: "takes rounds already in the sketch and has no window yet",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "route.guide",
            reason: "takes the cable, the edge and the radius as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "scan.mesh",
            reason: "a script supplies the cloud, direction and edge limit to preview or create the mesh",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "scan.mesh_source",
            reason: "reports the measurements that produced a saved mesh",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "sketch.line.segment_kind",
            reason: "it switches the Line tool that is already out between lines and arcs",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "sketch.spline.rebuild",
            reason: "it has no window: the spline and its counts come with the call",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "timeline.inspect_pick",
            reason: "it only reads a checkpoint, called with its parameters; its window is a report",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "drawing.sketch.line_weight",
            reason: "takes the sketch, its curves and the line as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "drawing.dimension.compare",
            reason: "compares the dimensions given with the model and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "occurrence.rename",
            reason: "takes the placement and its new name as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "select.same_surface",
            reason: "changes the selection at once, from the faces selected or named",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "plugin.own_grants",
            reason: "tells a running plugin what the user approved for it, and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "plugin.undo_own",
            reason: "a running plugin asks for its own last step to be undone",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "tolerance.study.simulate",
            reason: "draws samples of a study a program gives it, and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "sketch.snap.hold",
            reason: "it holds the snap of the sketch tool that is already out",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "inspect.weld_check",
            reason: "colours the weld beads by how they stand, on or off, and opens nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "ui.dialog_apply",
            reason: "presses Apply in the dialog that is open and opens none",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.along",
            reason: "makes the welds of copied parts again, called by paste with the placements it made",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.inspection",
            reason: "takes the welds and the test result as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.library.apply",
            reason: "takes the procedure's number and the welds as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.library.check",
            reason: "compares welds with the library's procedures and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.library.delete",
            reason: "deletes the entry given",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.library.export",
            reason: "writes the library to the file given",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.library.import",
            reason: "takes the library from the file given",
        })
    },
    || Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive { command: "weld.library.list", reason: "lists the library" }),
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.like",
            reason: "makes a weld with another weld's settings on the picks given; the app opens the Weld panel by itself for it",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.next",
            reason: "steps to another weld and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.part.edit",
            reason: "takes the part and what changes as parameters; the panel opens from the part in the Browser",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.previous",
            reason: "steps to another weld and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.procedure.apply",
            reason: "takes the procedure's number and the welds as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.procedure.check",
            reason: "compares welds with the design's procedures and changes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.procedure.delete",
            reason: "deletes the procedure given",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.procedure.list",
            reason: "lists the design's procedures",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.procedure.set",
            reason: "takes the whole procedure as a parameter",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.rename",
            reason: "takes the weld and its name as parameters",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.renumber",
            reason: "numbers every weld of the design and takes nothing",
        })
    },
    || {
        Ok(solidcraft_ui_intent::form::registration::Registration::NonInteractive {
            command: "weld.review",
            reason: "takes the welds and the mark as parameters",
        })
    },
    || {
        let (boundary, modes) = crate::dialogs_weld_library::definition()?;
        Ok(solidcraft_ui_intent::form::registration::Registration::Interactive { command: "weld.library.set", boundary, modes, inventory: None })
    },
    || {
        let (boundary, modes) = crate::weld_part_definition::library()?;
        Ok(solidcraft_ui_intent::form::registration::Registration::Interactive { command: "weld.part.library", boundary, modes, inventory: None })
    },
    || {
        let (boundary, modes) = crate::weld_part_definition::place()?;
        Ok(solidcraft_ui_intent::form::registration::Registration::Interactive { command: "weld.part.place", boundary, modes, inventory: None })
    },
];

fn register_cable_route() -> Result<Registration, String> {
    let boundary = NodeId::new("cable").map_err(|e| e.to_string())?;
    let mut modes = Vec::new();
    for name in ["path", "rounded", "flexible", "edge", "virtual"] {
        for limit in [false, true] {
            let mut draft = crate::cable_route::CableDraft::default();
            // Each repeated schema slot is registered once. Include both end cards
            // and an intermediate card: only that one can slide or round a corner.
            draft.anchors.extend((0..3).map(|i| crate::cable_route::Anchor {
                point: Some(cad_values::Vec3::new(i as f64, 0.0, 0.0)),
                direction: (i == 0 && name == "flexible").then_some([1.0, 0.0, 0.0]),
                round: i == 1 && name == "rounded",
                radius: (i == 1 && name == "rounded").then_some(5.0),
                ..Default::default()
            }));
            draft.flexible = !matches!(name, "path" | "rounded");
            draft.min_bend_radius = limit.then_some(10.0);
            if matches!(name, "edge" | "virtual") {
                draft.pick = crate::cable_route::Pick::Guide;
            }
            draft.virtual_radius = (name == "virtual").then_some(5.0);
            let key = if limit { format!("{name}.limited") } else { name.to_owned() };
            modes.push(cable_mode(&boundary, NodeId::new(key).map_err(|e| e.to_string())?, draft)?);
        }
    }
    Ok(Registration::Interactive { command: "route.create", boundary, modes, inventory: None })
}

/// Each reference card borrows its own local action buffers. Visit it before
/// those buffers drop, including its fields even when the card is folded.
struct CableFields(Result<Visit, String>);

impl crate::dialogs::tool_body::ToolBody for CableFields {
    fn picks(&mut self, _: crate::dialogs::tool_body::Picks<'_>) {
        self.0 = Err("Cable picks must be declared in the form".into());
    }

    fn fields(&mut self, fields: Vec<crate::tool_form::Field<'_>>) {
        let previous = std::mem::replace(&mut self.0, Err(String::new()));
        self.0 = previous.and_then(|visit| visit.batch(&fields));
    }
}

/// Bind the same fields the tool presents. A point pick supplies a placement and its
/// point together; a real rounded edge additionally supplies the guide frame and radius.
fn cable_mode(boundary: &NodeId, key: NodeId, mut draft: crate::cable_route::CableDraft) -> Result<Mode, String> {
    const ANCHOR: &[&str] =
        &["anchors[].occurrence", "anchors[].occurrence[]", "anchors[].point[]", "anchors[].point.x", "anchors[].point.y", "anchors[].point.z"];
    const GUIDE: &[&str] = &[
        "guide.occurrence",
        "guide.occurrence[]",
        "guide.point[]",
        "guide.point.x",
        "guide.point.y",
        "guide.point.z",
        "guide.along[]",
        "guide.normal[]",
    ];
    let field = |id: &str| boundary.child(id).map_err(|e| e.to_string());
    let panel_only = |field, reason| Route::PanelOnly { field, reason, reviewer: "cable tool author (agent self-review)" };
    let mut inputs = vec![
        Input {
            parameter: None,
            route: Route::PickGroup { field: field("anchors")?, role: NodeId::new("cable:anchors").map_err(|e| e.to_string())?, parameters: ANCHOR },
        },
        Input { parameter: Some("name"), route: Route::Panel(field("name")?) },
        Input { parameter: Some("from.route"), route: Route::System { reason: "New routes start independently. Editing keeps the saved parent." } },
        Input { parameter: Some("from.anchor"), route: Route::System { reason: "A branch inherits its split anchor from the parent route." } },
        Input { parameter: None, route: Route::Panel(field("flexible")?) },
        Input { parameter: None, route: Route::Panel(field("body")?) },
        Input { parameter: None, route: Route::Panel(field("limit")?) },
        Input { parameter: Some("od"), route: panel_only(field("od")?, "Outside diameter specifies cable stock, not a path displacement.") },
        Input {
            parameter: Some("lengths[]"),
            route: Route::System { reason: "Span lengths are determined by distributing the cut length, if any." },
        },
    ];
    for parameter in ["section.kind", "section.width", "section.thickness", "anchors[].normal[]"] {
        inputs.push(Input { parameter: Some(parameter), route: Route::System { reason: "The round cable tool does not author ribbon sections." } });
    }
    for (i, anchor) in draft.anchors.iter().enumerate() {
        let card = field(&format!("cable:anchor:{i}"))?;
        let child = |id: &str| card.child(id).map_err(|e| e.to_string());
        inputs.push(Input { parameter: None, route: Route::Derived(child("position")?) });
        if draft.flexible {
            inputs.push(Input { parameter: (i == 0).then_some("anchors[].direction[]"), route: Route::Panel(child("direction")?) });
            if anchor.direction.is_some() {
                for id in ["x", "y", "z"] {
                    inputs.push(Input {
                        parameter: None,
                        route: panel_only(child(id)?, "Components specify an exact clip axis, not distances to move the anchor."),
                    });
                }
            }
            if i == 1 {
                inputs.push(Input { parameter: Some("anchors[].slides"), route: Route::Panel(child("slides")?) });
            }
        } else if i == 1 {
            inputs.push(Input { parameter: Some("anchors[].round"), route: Route::Panel(child("round")?) });
            let radius = if anchor.round {
                panel_only(child("radius")?, "The specified bend bypasses the theoretical corner; that anchor is not the centre of an arc.")
            } else {
                Route::System { reason: "The path passes through this corner instead of rounding it." }
            };
            inputs.push(Input { parameter: Some("anchors[].radius"), route: radius });
        }
    }
    let limit = if draft.min_bend_radius.is_some() {
        panel_only(field("min_bend_radius")?, "The bend limit is a safety threshold, not an arc to place.")
    } else {
        Route::System { reason: "No minimum bend limit selected." }
    };
    inputs.push(Input { parameter: Some("min_bend_radius"), route: limit });
    let mut guide = GUIDE.to_vec();
    if draft.flexible {
        for parameter in ["anchors[].round", "anchors[].radius"] {
            inputs.push(Input { parameter: Some(parameter), route: Route::System { reason: "The solver determines flexible cable bends." } });
        }
        inputs.push(Input {
            parameter: Some("cut_length"),
            route: panel_only(field("cut_length")?, "Laid-out stock length is not the endpoint distance."),
        });
        if draft.pick == crate::cable_route::Pick::Guide {
            for id in ["virtual_round", "flip"] {
                inputs.push(Input { parameter: None, route: Route::Panel(field(id)?) });
            }
        }
        if draft.virtual_radius.is_some() {
            inputs.push(Input {
                parameter: Some("guide.radius"),
                route: panel_only(field("virtual_radius")?, "A sharp edge has no radius to drag. The guide envelope does not modify the part."),
            });
        } else {
            guide.push("guide.radius");
        }
        inputs.push(Input {
            parameter: None,
            route: Route::PickGroup { field: field("guide")?, role: NodeId::new("cable:guide").map_err(|e| e.to_string())?, parameters: &guide },
        });
    } else {
        for parameter in GUIDE.iter().copied().chain(["guide.radius", "cut_length", "anchors[].slides", "anchors[].direction[]"]) {
            inputs.push(Input {
                parameter: Some(parameter),
                route: Route::System { reason: "Stock length, supports and sliding or directed clips require a flexible cable." },
            });
        }
    }
    let mut controls = crate::cable_panel::Controls::new(&draft);
    let mut host = CableFields(Visit::new(boundary.clone()).batch(&crate::cable_panel::fields(&mut draft, &mut controls, "mm", 3)));
    crate::cable_panel::anchors(&mut host, &mut draft, "mm", 3);
    host.0?.finish(key, &inputs, None)
}

const DRAW_SCOPES: &[Scope] = &[Scope::SketchDraw, Scope::SketchDrag];

/// Rectangles: Shift forces a square (`SquareRectangle`). Shift does not snap to a midpoint here
/// (an empty binding overrides the sketch scopes' one).
const SQUARE_BINDINGS: &[Binding] = &[
    Binding {
        action: ModAction::SquareRectangle,
        defaults: &[ModifierCombo::SHIFT],
        matching: Match::AtLeast,
        trigger: Trigger::Live,
        rebindable: true,
    },
    Binding { action: ModAction::TargetMidpoint, defaults: &[], matching: Match::AtLeast, trigger: Trigger::Live, rebindable: true },
];

/// Per-tool modifier descriptors owned by this host file (coordinator seeds / audits these).
pub const MODIFIERS: &[ToolModifiers] = &[
    ToolModifiers { tool: "sketch.line", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.rectangle.two_point", scopes: DRAW_SCOPES, bindings: SQUARE_BINDINGS, audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.rectangle.center", scopes: DRAW_SCOPES, bindings: SQUARE_BINDINGS, audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.rectangle.rounded", scopes: DRAW_SCOPES, bindings: SQUARE_BINDINGS, audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.rectangle.three_point", scopes: DRAW_SCOPES, bindings: SQUARE_BINDINGS, audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.rectangle.edge_center", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.circle.center", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.circle.two_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.circle.three_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.arc.three_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.arc.center_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.polygon.inscribed", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.polygon.circumscribed", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.polygon.edge", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.slot.center_to_center", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.slot.overall", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.dimension", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    // Constraint tools: pick-only; no tool-specific modifier chords.
    ToolModifiers { tool: "sketch.constraint.horizontal_vertical", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.horizontal", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.vertical", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.fix", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.coincident", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.tangent", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.equal", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.parallel", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.perpendicular", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.concentric", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.collinear", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.midpoint", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.symmetry", scopes: &[], bindings: &[], audit: Audit::VerifiedNoOp },
];

#[cfg(test)]
#[path = "sketch_display_preview_tests.rs"]
mod display_preview_tests;

#[cfg(test)]
#[path = "sketch_neutral_click_tests.rs"]
mod neutral_click_tests;

#[cfg(test)]
#[path = "symmetry_pick_tests.rs"]
mod symmetry_pick_tests;

#[cfg(test)]
#[path = "sketch_centre_align_ui_tests.rs"]
mod centre_align_ui_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Click points; `n` points complete the shape (0 = chain until finished).
    Draw(usize),
    /// Draw a freehand stroke with a primary pointer drag.
    Brush3d,
    /// Pick sketch entities; `n` picks run the command.
    Pick(usize),
    /// Pick one straight line, or two distinct points to align: Horizontal and Vertical (and the
    /// combined command, which only agents and scripts start).
    HorizontalVertical,
    Dimension,
    /// A tool from `sketch_tools` (it handles its own clicks).
    Ext,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub cmd: &'static str,
    pub kind: Kind,
    /// Clicked points (sketch coordinates) and the sketch point they snapped to.
    pub pts: Vec<(Vec2, Option<String>)>,
    pub hover: Option<(Vec2, Option<String>)>,
    /// Picked entity ids.
    pub picks: Vec<String>,
    /// Whether dropping the picks whose curve is gone (the Undo button) emptied the pick list and
    /// nothing was picked since: a right-click on the view then keeps the tool on. Set only for
    /// the tools that apply on a right-click; the constraint tools end on one whatever they hold.
    pub picks_dropped: bool,
    /// Horizontal/Vertical point references, or the Dimension tool's midpoint snaps.
    pub point_picks: Vec<Value>,
    /// Inline dimension boxes for the shape being drawn, the point count they were made for,
    /// and whether the first box should take the keyboard.
    pub dims: Vec<crate::sketch_dims::DimBox>,
    /// Locked inputs from earlier stages of this shape (arc radius, slot length).
    pub dim_history: Vec<crate::sketch_dims::DimBox>,
    pub dims_stage: usize,
    pub dims_focus: bool,
    /// A side typed while the square modifier was held keeps that shape square after release.
    pub square: bool,
    /// How far (radians, signed) the cursor has gone round a centre-point arc's centre since its
    /// start was placed: its sign is the way the arc runs (#6645).
    pub arc_turn: f64,
    /// Where each point was placed and the sketch points the snap lined it up with (#7828):
    /// constrained to them once the shape is made.
    pub lined: Vec<(Vec2, Vec<crate::sketch_tools::Lined>)>,
    /// The Line tool's chain, which a rest on its last point switches to tangent arcs and back
    /// (#9489).
    pub chain: crate::sketch_line_arc::LineChain,
    /// A construction line tool's line type (#10258, #15066), numbered as the Sketch Palette's
    /// Line Type icons: 0 normal, 1 construction, 2 centerline, 3 infinite. Infinite draws an
    /// infinite construction line in one click, or a construction segment once a length is
    /// typed; the others always draw a segment. A tool starts at the type last chosen, so
    /// switching between the construction line methods keeps it.
    pub line_type: u8,
    /// A construction line tool works as before #15066 (`construction_line_classic`): the
    /// Construction/Normal switch under the Length box sets `line_type`, and only a typed length
    /// makes a segment. Kept in step with the preference while the tool runs.
    pub classic: bool,
    /// The 3-Point Arc's tangent mode is on (`sketch_arc_tangent_snap`, #20719): its third point
    /// has Radius and Sweep boxes and a centre cross. Kept in step with the preference while the
    /// tool runs; off, the tool shows only the pointer's coordinates, as before.
    pub arc_modes: bool,
    /// The 2-Point and Center Rectangle draw a rectangle that can be turned (#21467): its sides
    /// held parallel and perpendicular with only the bottom one horizontal. Set with the tool's own
    /// Fixed/Can turn switch; a rectangle tool starts at the choice last made.
    pub rotatable: bool,
    /// The degree Control Point Spline draws at (#12323): the Degree row of the sketch palette's
    /// Feature Options, 3 (a cubic) unless changed there.
    pub spline_degree: u8,
    /// Orientation mode chosen for the Sketch Dimension tool before placing (#26398): Auto follows
    /// the cursor; Aligned, Horizontal, or Vertical forces that constraint kind.
    pub dimension_orientation: crate::dim_view::DimensionOrientation,
    /// A circle or arc tool's size box is a diameter (`Some(true)`) or a radius, as the placement
    /// menu's switch left it; `None` keeps the tool's own.
    pub radial: Option<bool>,
    /// True when the constraint/dimension tool was entered from a valid preselection: once that
    /// single operation commits, the tool unselects itself (`app.tool = None`).
    pub preselected: bool,
    /// Signals `on_click` not to re-store the tool (used by `Kind::Ext` entity constraints).
    pub finished: bool,
    /// Fit-point splines whose tangent handles were shown when a constraint or dimension tool
    /// started, kept visible after starting the tool clears the selection (#25717).
    pub(crate) spline_handles: Vec<String>,
    pub(crate) brush: crate::brush_3d::Brush,
}

impl Tool {
    pub fn for_command(id: &str) -> Option<Tool> {
        let (cmd, kind): (&'static str, Kind) = match id {
            crate::brush_3d::COMMAND => (crate::brush_3d::COMMAND, Kind::Brush3d),
            "sketch.line" => ("sketch.line", Kind::Draw(0)),
            "sketch.rectangle.two_point" => ("sketch.rectangle.two_point", Kind::Draw(2)),
            "sketch.rectangle.center" => ("sketch.rectangle.center", Kind::Draw(2)),
            "sketch.rectangle.rounded" => ("sketch.rectangle.rounded", Kind::Draw(2)),
            "sketch.rectangle.three_point" => ("sketch.rectangle.three_point", Kind::Draw(3)),
            "sketch.rectangle.edge_center" => ("sketch.rectangle.edge_center", Kind::Draw(3)),
            "sketch.circle.center" => ("sketch.circle.center", Kind::Draw(2)),
            "sketch.circle.two_point" => ("sketch.circle.two_point", Kind::Draw(2)),
            "sketch.circle.three_point" => ("sketch.circle.three_point", Kind::Draw(3)),
            "sketch.arc.three_point" => ("sketch.arc.three_point", Kind::Draw(3)),
            "sketch.arc3d" => ("sketch.arc3d", Kind::Draw(3)),
            "sketch.line3d" => ("sketch.line3d", Kind::Draw(0)),
            "sketch.spline3d" => ("sketch.spline3d", Kind::Draw(0)),
            "sketch.spline3d.control_point" => ("sketch.spline3d.control_point", Kind::Draw(0)),
            "sketch.blend_curve3d" => ("sketch.blend_curve3d", Kind::Draw(0)),
            "sketch.point3d" => ("sketch.point3d", Kind::Draw(1)),
            "sketch.arc.center_point" => ("sketch.arc.center_point", Kind::Draw(3)),
            "sketch.polygon.inscribed" => ("sketch.polygon.inscribed", Kind::Draw(2)),
            "sketch.polygon.circumscribed" => ("sketch.polygon.circumscribed", Kind::Draw(2)),
            "sketch.polygon.edge" => ("sketch.polygon.edge", Kind::Draw(2)),
            "sketch.slot.center_to_center" => ("sketch.slot.center_to_center", Kind::Draw(3)),
            "sketch.slot.overall" => ("sketch.slot.overall", Kind::Draw(3)),
            "sketch.point" => ("sketch.point", Kind::Draw(1)),
            "sketch.dimension" => ("sketch.dimension", Kind::Dimension),
            "sketch.constraint.horizontal_vertical" => ("sketch.constraint.horizontal_vertical", Kind::HorizontalVertical),
            "sketch.constraint.horizontal" => ("sketch.constraint.horizontal", Kind::HorizontalVertical),
            "sketch.constraint.vertical" => ("sketch.constraint.vertical", Kind::HorizontalVertical),
            "sketch.constraint.fix" => ("sketch.constraint.fix", Kind::Pick(1)),
            "sketch.constraint.coincident" => ("sketch.constraint.coincident", Kind::Pick(2)),
            "sketch.constraint.tangent" => ("sketch.constraint.tangent", Kind::Pick(2)),
            "sketch.constraint.equal" => ("sketch.constraint.equal", Kind::Pick(2)),
            "sketch.constraint.parallel" => ("sketch.constraint.parallel", Kind::Pick(2)),
            "sketch.constraint.perpendicular" => ("sketch.constraint.perpendicular", Kind::Pick(2)),
            "sketch.constraint.concentric" => ("sketch.constraint.concentric", Kind::Pick(2)),
            "sketch.constraint.collinear" => ("sketch.constraint.collinear", Kind::Pick(2)),
            "sketch.constraint.midpoint" => ("sketch.constraint.midpoint", Kind::Pick(2)),
            "sketch.constraint.symmetry" => ("sketch.constraint.symmetry", Kind::Pick(3)),
            _ => return crate::sketch_tools::tool_for(id),
        };
        Some(Tool {
            cmd,
            kind,
            pts: Vec::new(),
            hover: None,
            picks: Vec::new(),
            picks_dropped: false,
            point_picks: Vec::new(),
            dims: Vec::new(),
            dim_history: Vec::new(),
            dims_stage: usize::MAX,
            dims_focus: false,
            square: false,
            arc_turn: 0.0,
            lined: Vec::new(),
            chain: Default::default(),
            line_type: 3,
            classic: false,
            arc_modes: false,
            rotatable: crate::sketch_dims::last_rectangle_rotatable(),
            spline_degree: 3,
            dimension_orientation: Default::default(),
            radial: None,
            preselected: false,
            finished: false,
            spline_handles: Vec::new(),
            brush: Default::default(),
        })
    }
}

pub fn hint(id: &str) -> String {
    match id {
        crate::brush_3d::COMMAND => tr!("sketch.hint.brush_3d").into(),
        crate::brush_3d::ERASE => tr!("sketch.hint.erase_ink").into(),
        "sketch.line" => tr!("sketch.hint.line").into(),
        "sketch.rectangle.two_point" => tr!("sketch.hint.rectangle.two_point").into(),
        "sketch.rectangle.center" => tr!("sketch.hint.rectangle.center").into(),
        "sketch.rectangle.rounded" => tr!("sketch.hint.rectangle.rounded").into(),
        "sketch.rectangle.three_point" => tr!("sketch.hint.rectangle.three_point").into(),
        "sketch.rectangle.edge_center" => tr!("sketch.hint.rectangle.edge_center").into(),
        "sketch.circle.center" => tr!("sketch.hint.circle.center").into(),
        "sketch.arc.three_point" => tr!("sketch.hint.arc.three_point").into(),
        "sketch.arc3d" => tr!("sketch.hint.arc3d").into(),
        "sketch.line3d" => tr!("sketch.hint.line3d").into(),
        "sketch.spline3d" => tr!("sketch.hint.spline3d").into(),
        "sketch.spline3d.control_point" => tr!("sketch.hint.spline3d.control_point").into(),
        "sketch.blend_curve3d" => tr!("sketch.hint.blend_curve3d").into(),
        "sketch.point3d" => tr!("sketch.hint.point3d").into(),
        "sketch.arc.center_point" => tr!("sketch.hint.arc.center_point").into(),
        "sketch.dimension" => tr!("sketch.hint.dimension").into(),
        "sketch.constraint.horizontal_vertical" => tr!("sketch.hint.constraint.horizontal_vertical").into(),
        "sketch.constraint.horizontal" => tr!("sketch.hint.constraint.horizontal").into(),
        "sketch.constraint.vertical" => tr!("sketch.hint.constraint.vertical").into(),
        "sketch.slot.center_to_center" | "sketch.slot.overall" => tr!("sketch.hint.slot").into(),
        "sketch.constraint.midpoint" => tr!("sketch.hint.constraint.midpoint").into(),
        "sketch.constraint.fix" => tr!("sketch.hint.constraint.fix").into(),
        // Curvature and Polygon have a hint of their own.
        _ if id.starts_with("sketch.constraint.") => crate::sketch_tools::hint(id).unwrap_or_else(|| tr!("sketch.hint.constraint.generic").into()),
        _ => crate::sketch_tools::hint(id).unwrap_or_else(|| tr!("sketch.hint.fallback").into()),
    }
}

fn arg(p: &(Vec2, Option<String>)) -> Value {
    match &p.1 {
        Some(id) => json!(id),
        None => json!([p.0.x, p.0.y]),
    }
}

fn xy(p: &(Vec2, Option<String>)) -> Value {
    json!([p.0.x, p.0.y])
}

/// A clicked point that is held where it snapped: a midpoint, on-curve, crossing or body-vertex
/// snap goes as itself, so the command keeps the point there. A snap to an existing point goes as
/// its place, where the command's `connect` joins the two with a Coincident the sketch shows.
/// So does every snap in a drawing sheet's sketch, where the commands take no snap yet. A snap
/// whose curve the Undo button took away does not reach this function as a snap: `run_shape`
/// passes every stored click through `standing` first, which turns it into the place clicked.
fn held(app: &SolveApp, p: &(Vec2, Option<String>)) -> Value {
    match &p.1 {
        Some(id) if solidcraft_engine::cmd::SNAP_PREFIXES.iter().any(|k| id.starts_with(k)) && snap_stands(app, id, p.0) == Some(true) => json!(id),
        _ => xy(p),
    }
}

/// Whether the snap `id` of a click at `at` still names a point, curve or crossing of the sketch
/// being edited. None when there is no such sketch to look in, as in a drawing sheet's sketch.
fn snap_stands(app: &SolveApp, id: &str, at: Vec2) -> Option<bool> {
    if app.session.sheet_sketching() {
        return None;
    }
    let st = crate::open_meshing::session_world(&app.session);
    let ss = app.session.active_sketch.and_then(|sid| st.sketch(sid))?;
    Some(crate::sketch_line_arc::chain_point(&ss.sketch, id, at).is_some())
}

/// A stored click as a tool sends it: a snap whose point or curve the Undo button took away
/// after the click (it leaves the tool on) goes as the place clicked, so the command does not
/// refuse click after click (#21835, #22766), as the Line's chain re-checks its point (#10016).
/// The shapes and the point-by-point tools send their clicks through it; Tangent Arc and Blend
/// Curve, which need the point itself, use it to see that a stored click went stale. It is
/// checked when the clicks are sent, so a Redo that brings the curve back brings the snap back.
pub(crate) fn standing(app: &SolveApp, p: &(Vec2, Option<String>)) -> (Vec2, Option<String>) {
    match &p.1 {
        Some(id) if snap_stands(app, id, p.0) == Some(false) => (p.0, None),
        _ => p.clone(),
    }
}

/// Shift exposes a line midpoint as a point target, only in the alignment tool.
/// How near (screen pixels) a Coincident pick on a model edge must be to the edge's middle to
/// take that middle, as near as a sketch line's middle is offered.
const EDGE_MIDDLE_PX: f32 = 8.0;

/// How near (screen pixels) the cursor must be to a sketch line's middle for the alignment tool
/// to take that middle as the point it aligns, as near as the idle viewport offers that middle
/// (#20442).
const LINE_MIDDLE_PX: f32 = 8.0;

/// The middle of the straight line among `hits` whose middle is within `radius` (screen pixels)
/// of the cursor.
fn midpoint_of(app: &SolveApp, proj: &Proj, hits: &[Hit], pos: Pos2, radius: f32) -> Option<(Vec2, String)> {
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let ss = state.sketch(sid)?;
    hits.iter().find_map(|hit| {
        let Hit::SketchCurve { sketch, id, straight: true, .. } = hit else { return None };
        if *sketch != sid {
            return None;
        }
        let l = ss.sketch.curve_index(id)?;
        let solidcraft_engine::sketch::Shape::Line { a, b } = ss.sketch.shape(l)? else { return None };
        let mid = (a + b) * 0.5;
        let screen = proj.to_screen(ss.plane.to_world(mid))?;
        (screen.distance(pos) <= radius).then_some((mid, id.clone()))
    })
}

/// The active sketch's closest point or curve under the cursor.
fn active_hit<'a>(hits: &'a [Hit], app: &SolveApp) -> Option<&'a Hit> {
    hits.iter().find(|hit| match hit {
        Hit::SketchPoint { sketch, .. } | Hit::SketchCurve { sketch, .. } => Some(*sketch) == app.session.active_sketch,
        _ => false,
    })
}

/// A corner held to a square. Typed dimensions are applied by `sketch_dims::effective`; this
/// first pass keeps a snap only when the square leaves the pointer's corner where it was.
fn squared(t: &Tool, p: (Vec2, Option<String>)) -> (Vec2, Option<String>) {
    if !crate::sketch_dims::square_rectangle(t) {
        return p;
    }
    let point = [p.0.x, p.0.y];
    let corner = match (t.cmd, t.pts.as_slice()) {
        ("sketch.rectangle.two_point" | "sketch.rectangle.center" | "sketch.rectangle.rounded", [first]) => {
            solidcraft_engine::kernel::affine::rectangle_corner([first.0.x, first.0.y], point, t.cmd == "sketch.rectangle.center", true, None, None)
        }
        ("sketch.rectangle.three_point", [a, b]) => {
            solidcraft_engine::kernel::affine::rectangle_three_point([a.0.x, a.0.y], [b.0.x, b.0.y], point, true).map(|corners| corners[2])
        }
        _ => None,
    };
    let Some([x, y]) = corner else { return p };
    let corner = Vec2::new(x, y);
    if corner == p.0 { p } else { (corner, None) }
}

/// Whether `t` is an interactive constraint-picking or dimensioning tool (suppresses
/// drawing-time auto-snaps, green cursor rings, and readouts while picking existing geometry).
pub(crate) fn is_constraint_pick_tool(t: &Tool) -> bool {
    matches!(t.kind, Kind::Pick(_) | Kind::HorizontalVertical | Kind::Dimension)
        || (t.kind == Kind::Ext && crate::sketch_tools::is_entity_constraint_tool(t.cmd))
}

/// The constraint preview icon to show beside the cursor while a constraint or dimension tool runs.
/// Returns `None` while the inline Dimension value editor owns the cursor.
pub(crate) fn constraint_cursor_icon(app: &SolveApp, tool: &Tool, proj: &Proj, pos: Pos2, shift: bool) -> Option<&'static str> {
    if !is_constraint_pick_tool(tool) {
        return None;
    }
    if tool.kind == Kind::Dimension && crate::dim_view::editing() {
        return None;
    }
    // Horizontal and Vertical go one way only and show their own icon.
    if tool.kind == Kind::HorizontalVertical && axis_of_tool(tool.cmd).is_none() {
        return Some(horizontal_vertical_cursor_icon(app, tool, proj, pos, shift));
    }
    solidcraft_engine::find_command(tool.cmd).map(|spec| spec.icon).filter(|icon| !icon.is_empty())
}

fn horizontal_vertical_cursor_icon(app: &SolveApp, tool: &Tool, proj: &Proj, pos: Pos2, shift: bool) -> &'static str {
    let Some(sid) = app.session.active_sketch else { return "c_hv" };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(ss) = state.sketch(sid) else { return "c_hv" };
    let hits = crate::viewport::pick_with_tool(app, Some(tool), proj, pos);
    let hit = active_hit(&hits, app);
    let picked = !tool.point_picks.is_empty();
    let midpoint = if shift {
        midpoint_of(app, proj, &hits, pos, 12.0)
    } else if picked && matches!(hit, Some(Hit::SketchCurve { straight: true, .. })) {
        midpoint_of(app, proj, &hits, pos, LINE_MIDDLE_PX)
    } else {
        None
    };
    let axis_icon = |mode: &str| if mode == "horizontal" { "c_horizontal" } else { "c_vertical" };
    if let Some(first) = tool.point_picks.first() {
        let first_pos = first
            .get("midpoint")
            .and_then(Value::as_str)
            .and_then(|line| ss.sketch.curve_index(line))
            .and_then(|ci| crate::selection::line_midpoint(&ss.sketch, ci))
            .or_else(|| first.as_str().and_then(|id| ss.sketch.resolve_point(id)).and_then(|pi| ss.sketch.point(pi)));
        let hovered_point = midpoint.as_ref().map(|(p, id)| (json!({"midpoint": id}), *p)).or_else(|| match hit {
            Some(Hit::SketchPoint { id, .. }) => ss.sketch.resolve_point(id).and_then(|pi| ss.sketch.point(pi)).map(|p| (json!(id), p)),
            _ => None,
        });
        if let (Some(first_pos), Some((hover_ref, hover_pos))) = (first_pos, hovered_point)
            && &hover_ref != first
        {
            return axis_icon(solidcraft_engine::sketch::axis_mode_between(first_pos, hover_pos));
        }
        if !shift
            && let Some(Hit::SketchCurve { id, straight: true, .. }) = hit
            && let Some(mode) = line_axis_mode(&ss.sketch, id)
        {
            return axis_icon(mode);
        }
        if !shift && let Some((_, _, a, b)) = crate::viewport::preview_handle_line_at(app, Some(tool), proj, pos) {
            return axis_icon(solidcraft_engine::sketch::axis_mode_between(a, b));
        }
    } else if !shift && midpoint.is_none() {
        if let Some(Hit::SketchCurve { id, straight: true, .. }) = hit
            && let Some(mode) = line_axis_mode(&ss.sketch, id)
        {
            return axis_icon(mode);
        }
        if let Some((_, _, a, b)) = crate::viewport::preview_handle_line_at(app, Some(tool), proj, pos) {
            return axis_icon(solidcraft_engine::sketch::axis_mode_between(a, b));
        }
    }
    "c_hv"
}

pub fn on_hover(app: &mut SolveApp, proj: &Proj, pos: Pos2, shift: bool) {
    crate::sketch3d::on_hover(app, proj, pos);
    if let Some(mut tool) = app.tool.take() {
        crate::sketch_line_arc::rejoin(app, &mut tool);
        app.tool = Some(tool);
    }
    crate::sketch_line_arc::follow_direction(app, proj, pos);
    // The alignment tool takes a line's middle as a point: with Shift held, from anywhere on the
    // line; with a point already picked, where the cursor is on the middle (#20442). With no
    // point picked the cursor takes the line, so a line picked on its own is still made
    // horizontal or vertical.
    let alignment = app.tool.as_ref().is_some_and(|t| t.kind == Kind::HorizontalVertical);
    let picked = app.tool.as_ref().is_some_and(|t| t.kind == Kind::HorizontalVertical && !t.point_picks.is_empty());
    let want_middle = alignment && (shift || picked);
    let hits = if want_middle { pick(app, proj, pos) } else { Vec::new() };
    let midpoint = if !want_middle {
        None
    } else if shift {
        midpoint_of(app, proj, &hits, pos, f32::INFINITY)
    } else if matches!(active_hit(&hits, app), Some(Hit::SketchCurve { straight: true, .. })) {
        midpoint_of(app, proj, &hits, pos, LINE_MIDDLE_PX)
    } else {
        None
    };
    let constraint_pick = app.tool.as_ref().is_some_and(is_constraint_pick_tool);
    let dimension_tool = app.tool.as_ref().is_some_and(|t| t.kind == Kind::Dimension);
    let axis_tool = app.tool.as_ref().is_some_and(|t| axis_of_tool(t.cmd).is_some());
    let h = if let Some((point, _)) = midpoint {
        crate::sketch_tools::clear_snap();
        Some((point, Some("Midpoint".into())))
    } else if constraint_pick {
        crate::sketch_tools::clear_snap();
        // Dimension still tracks the raw plane point so live previews/drags follow the pointer, and
        // so do Horizontal and Vertical, for their guide.
        (dimension_tool || axis_tool).then(|| crate::viewport::sketch_plane_cursor(app, proj, pos).map(|p| (p, None))).flatten()
    } else if let Some(point) = app.tool.as_ref().and_then(|tool| crate::sketch_tools::periodic_start_snap(app, tool, proj, pos)) {
        Some((point, Some("Close smooth loop".into())))
    } else {
        crate::sketch_tools::tool_point_at(app, proj, pos, app.tool.as_ref().map(|t| t.cmd))
    };
    let follow = app.preferences.center_arc_follows_cursor;
    if let Some(t) = app.tool.as_mut() {
        t.hover = h.map(|h| squared(t, h));
        if follow {
            follow_arc_turn(t);
        } else {
            t.arc_turn = 0.0;
        }
    }
}

/// Add the cursor's latest step round a centre-point arc's centre to the turn it has made since
/// the start was placed, a step never more than half a turn. A full turn back to the start wraps.
fn follow_arc_turn(t: &mut Tool) {
    let (Some(c), Some(a), Some(h)) = (t.pts.first(), t.pts.get(1), t.hover.as_ref()) else {
        t.arc_turn = 0.0;
        return;
    };
    if t.cmd != "sketch.arc.center_point" || t.pts.len() != 2 {
        t.arc_turn = 0.0;
        return;
    }
    let (c, a, h) = (c.0, a.0, h.0);
    if h.dist(c) <= 1e-9 || a.dist(c) <= 1e-9 {
        return;
    }
    let at = (a - c).angle() + t.arc_turn;
    let step = ((h - c).angle() - at + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    if step.is_finite() {
        t.arc_turn = (t.arc_turn + step) % std::f64::consts::TAU;
    }
}

/// A centre-point arc's sweep from its start to `end` (radians): counter-clockwise, unless the
/// cursor went round the centre clockwise from the start (#6645).
pub(crate) fn center_arc_sweep(t: &Tool, end: Vec2) -> f64 {
    let (Some(c), Some(a)) = (t.pts.first(), t.pts.get(1)) else { return 0.0 };
    let ccw = ((end - c.0).angle() - (a.0 - c.0).angle()).rem_euclid(std::f64::consts::TAU);
    if t.arc_turn < 0.0 && ccw > 0.0 { ccw - std::f64::consts::TAU } else { ccw }
}

pub fn on_click(app: &mut SolveApp, proj: &Proj, pos: Pos2, shift: bool) {
    crate::sketch_tools::with_clicked_tool(app, |app| click(app, proj, pos, shift));
    // Its point took the held snap: the next one starts afresh.
    crate::snap_cycle::release(app);
}

fn click(app: &mut SolveApp, proj: &Proj, pos: Pos2, shift: bool) {
    // A click away dismisses the inline editor; it must not also pick the first entity of
    // the next dimension before that cancellation has been processed. The type-first value
    // of the Dimension tool takes clicks itself (a second pick, or where its text goes).
    if crate::dim_view::editing() && (crate::dim_view::live().is_none() || crate::dim_view::on_pad(pos)) {
        return;
    }
    let Some(mut tool) = app.tool.take() else { return };
    // Its picks still count it as the running tool for Pick only in this sketch (#29459).
    let _held = crate::sketch_pick_scope::hold(tool.cmd);
    // In a 3D sketch the drawing tools take points off the plane.
    if crate::sketch3d::on_click(app, &mut tool, proj, pos) {
        app.tool = Some(tool);
        return;
    }
    match tool.kind {
        Kind::Brush3d => {}
        Kind::Draw(n) => {
            if let Some(p) = sketch_point_at(app, proj, pos) {
                // Typed values win over the cursor; lines snap to horizontal/vertical.
                let p = crate::sketch_dims::placed(app, &tool, &squared(&tool, p));
                // A repeated initial point supplies no extent. Keep waiting rather than
                // attempting a degenerate shape; explicit typed values still validate.
                if n != 1
                    && tool.pts.len() == 1
                    && tool.pts.first().is_some_and(|first| first.0 == p.0)
                    && !tool.dims.iter().any(crate::sketch_dims::is_typed)
                {
                    app.tool = Some(tool);
                    return;
                }
                app.tool = Some(tool);
                place(app, p);
                return;
            }
        }
        Kind::HorizontalVertical => {
            let hits = crate::viewport::pick_with_tool(app, Some(&tool), proj, pos);
            let hit = active_hit(&hits, app);
            // A line's middle is a point the tool takes, the way it takes the line's ends: with
            // Shift held, from anywhere on the line; with a point already picked, where the
            // cursor is on the middle (#20442). With no point picked the click takes the line,
            // so a line picked on its own is still made horizontal or vertical.
            let picked = !tool.point_picks.is_empty();
            let midpoint = if shift {
                midpoint_of(app, proj, &hits, pos, 12.0)
            } else if picked && matches!(hit, Some(Hit::SketchCurve { straight: true, .. })) {
                midpoint_of(app, proj, &hits, pos, LINE_MIDDLE_PX)
            } else {
                None
            };
            let point = midpoint.map(|(_, id)| json!({"midpoint": id})).or_else(|| match hit {
                Some(Hit::SketchPoint { id, .. }) => Some(json!(id)),
                _ => None,
            });
            if let Some(point) = point {
                if let Some(first) = tool.point_picks.first() {
                    if first != &point && app.run(tool.cmd, json!({"points": [first, point]})).is_ok() {
                        tool.point_picks.clear();
                        if tool.preselected {
                            return;
                        }
                    }
                } else {
                    tool.point_picks.push(point);
                }
            } else if !shift {
                let first = tool.point_picks.first().cloned();
                let (line_id, before) = match hit {
                    Some(Hit::SketchCurve { id, straight: true, .. }) => (Some(id.clone()), None),
                    _ => match crate::viewport::preview_handle_line_at(app, Some(&tool), proj, pos) {
                        Some((spline, k, _, _)) => {
                            let start = crate::undo_merge::GestureStart::of(&app.session.undo);
                            let history = (app.session.undo.clone(), app.session.redo.clone());
                            (crate::viewport::store_preview_handle_line(app, &spline, k), Some((start, history)))
                        }
                        None => (None, None),
                    },
                };
                if let Some(id) = line_id {
                    // A line picked on its own is made horizontal/vertical; a line picked after a
                    // point aligns that point with the line (a circle's centre with a square's
                    // edge, #617).
                    let params = match first {
                        None => Some(json!({"line": id})),
                        // Horizontal and Vertical on their own say which way: no `mode` is sent.
                        Some(point) if axis_of_tool(tool.cmd).is_some() => {
                            let state = crate::open_meshing::session_world(&app.session);
                            app.session
                                .active_sketch
                                .and_then(|sid| state.sketch(sid))
                                .and_then(|ss| point_line_points(&ss.sketch, &point, &id))
                                .map(|points| json!({"points": points}))
                        }
                        Some(point) => {
                            let state = crate::open_meshing::session_world(&app.session);
                            app.session.active_sketch.and_then(|sid| state.sketch(sid)).and_then(|ss| point_line_alignment(&ss.sketch, &point, &id))
                        }
                    };
                    if let Some(params) = params
                        && app.run(tool.cmd, params).is_ok()
                    {
                        if let Some((start, _)) = before {
                            start.fold(&mut app.session.undo);
                        }
                        tool.point_picks.clear();
                        if tool.preselected {
                            return;
                        }
                    } else if let Some((start, history)) = before
                        && !start.is_at(&app.session.undo)
                        && app.session.execute("edit.undo", &json!({})).is_ok()
                    {
                        // The click changed nothing: no handle line to redo, and a full history keeps
                        // the oldest step that storing the handles had dropped.
                        (app.session.undo, app.session.redo) = history;
                    }
                }
            }
        }
        Kind::Pick(n) => {
            let mut hits = curve_operands(tool.cmd, crate::viewport::pick_with_tool(app, Some(&tool), proj, pos));
            // Another sketch's point is not one of this sketch's, whatever its id: it is
            // projected here when nothing of this sketch is picked (#25579).
            let active = app.session.active_sketch;
            let foreign = |h: &Hit| matches!(h, Hit::SketchPoint { sketch, .. } if Some(*sketch) != active);
            let foreign_point = hits.iter().find(|h| foreign(h)).cloned();
            hits.retain(|h| !foreign(h));
            // The curve under that point is the other sketch's too: its id would be read here.
            if foreign_point.is_some() {
                // An origin axis under it gives way too, as an axis does to a point.
                hits.retain(|h| !matches!(h, Hit::Axis { .. }) && !matches!(h, Hit::SketchCurve { sketch, .. } if Some(*sketch) != active));
            }
            // The active sketch's own entity first, then an origin axis; anything else of
            // the model is projected before the command uses it. A foreign sketch's curve
            // never reaches the command as a bare id: ids repeat from one sketch to the
            // next, so that id would name one of the active sketch's own curves.
            let entity = active_entity(app, &hits, tool.cmd).map(|(id, _)| id).or_else(|| {
                hits.iter().find_map(|h| match h {
                    // Symmetry's other axes come last, below.
                    Hit::Axis { name, feature: None } if tool.cmd == "sketch.constraint.symmetry" => own_axis(app, name).map(str::to_string),
                    Hit::Axis { name, feature: None } => axis_pick(app, &tool, name),
                    _ => None,
                })
            });
            // Coincident at a sketch line's middle takes that middle, as the model edge's below
            // (#26244): the line's middle goes onto the other pick instead of the two lines
            // becoming collinear. A point there keeps the pick.
            let entity = match (tool.cmd == "sketch.constraint.coincident", midpoint_of(app, proj, &hits, pos, LINE_MIDDLE_PX)) {
                (true, Some((_, line))) if entity.as_deref() == Some(line.as_str()) => Some(json!({"midpoint": line}).to_string()),
                _ => entity,
            };
            // Fix never projects model or foreign-sketch geometry.
            let projects = tool.cmd != "sketch.constraint.fix";
            // With nothing of the sketch there, a body's edge or vertex is picked (kept as its
            // reference): the command projects it, so any body can be constrained to, a mirrored
            // copy too (#6348). Another sketch's curve or point is kept as its reference as well
            // ([`foreign_pick`]), so the click is one undo step (#28355).
            // Coincident at an edge's middle takes that middle (#17920), as at a sketch line's.
            let model = || {
                hits.iter()
                    .filter(|h| projects && matches!(h, Hit::Edge { .. } | Hit::Vertex { .. }))
                    .find_map(|h| {
                        let r = crate::sketch_tools::model_ref(app, h)?;
                        let middle = matches!(h, Hit::Edge { mid, .. } if tool.cmd == "sketch.constraint.coincident"
                            && proj.to_screen(*mid).is_some_and(|at| at.distance(pos) <= EDGE_MIDDLE_PX));
                        Some(if middle { json!({"midpoint": r}) } else { r })
                    })
                    .map(|r| r.to_string())
            };
            let three_d = plane_pick_open(app, &tool);
            // An axis is drawn over an origin plane behind it, and is what the click is on: for
            // Parallel and Perpendicular that plane is never taken in its place, nor any plane
            // behind the axis (#39709). Faces and other planes keep their order.
            let direction = three_d && takes_axis_direction(tool.cmd);
            let on_axis = direction && hits.iter().any(|h| matches!(h, Hit::Axis { .. }));
            let plane_pick = || {
                if !three_d {
                    return None;
                }
                let mut behind_axis = false;
                hits.iter().find_map(|h| match h {
                    Hit::Face { body, point, .. } => Some(json!({"face": [point.x, point.y, point.z], "body": body}).to_string()),
                    Hit::Axis { name, feature } => {
                        behind_axis = true;
                        if direction && feature.is_none() { axis_direction(name) } else { None }
                    }
                    Hit::Plane { feature: None, .. } if on_axis => None,
                    Hit::Plane { .. } if direction && behind_axis => None,
                    Hit::Plane { name, .. } => Some(name.clone()),
                    _ => None,
                })
            };
            if let Some(id) = entity
                .or_else(model)
                .or_else(|| foreign_point.filter(|_| projects).and_then(|h| foreign_pick(app, &[h], tool.cmd)))
                .or_else(|| if projects { foreign_pick(app, &hits, tool.cmd) } else { None })
                // A plane seen edge-on, a line in the view, as the line where it cuts the sketch (#7705).
                .or_else(|| plane_line_pick(app, &tool, proj, pos, &hits))
                .or_else(plane_pick)
                // An origin axis that is not the sketch's own x or y, for Symmetry (#24314): only
                // where nothing else is picked. Seen from the top it lies under a body's edge over
                // it, and that edge stays the pick.
                .or_else(|| {
                    hits.iter().find_map(|h| match h {
                        Hit::Axis { name, feature: None } => axis_pick(app, &tool, name),
                        _ => None,
                    })
                })
                && !tool.picks.contains(&id)
            {
                tool.picks.push(id);
            }
            if tool.picks.len() >= n {
                let applied = run_pick(app, &tool);
                if applied && tool.preselected {
                    return;
                }
                if !applied && tool.preselected {
                    // A seeded external model edge's curve kind is known only after projection;
                    // drop the incompatible seed so subsequent picks aren't trapped.
                    if tool.picks.iter().take(tool.picks.len().saturating_sub(1)).any(|p| p.starts_with('{')) {
                        tool.picks.clear();
                        tool.preselected = false;
                    } else {
                        tool.picks.pop();
                    }
                } else {
                    tool.picks.clear();
                }
            }
        }
        Kind::Ext => {
            crate::sketch_tools::on_click(app, &mut tool, proj, pos);
            if crate::sketch_tools::take_ended() {
                return;
            }
        }
        Kind::Dimension => {
            let hits = crate::viewport::pick_with_tool(app, Some(&tool), proj, pos);
            // The snap identifies the intended line even when another (projected) edge
            // overlaps it and wins the ordinary curve hit. Both picks can be midpoints.
            let snapped = sketch_point_at(app, proj, pos).filter(|_| app.viewport.select_other.forced.is_none());
            crate::sketch_tools::clear_snap();
            let midpoint = snapped.and_then(|(_, snap)| snap).and_then(|id| {
                if id.starts_with("mid:") { return Some(id); }
                // An earlier dimension may already have materialized this midpoint.
                // Picking that point retains the same midpoint intent on subsequent dimensions.
                let state = crate::open_meshing::session_world(&app.session);
                let ss = app.session.active_sketch.and_then(|sid| state.sketch(sid))?;
                let point = ss.sketch.resolve_point(&id)?;
                ss.sketch.constraints.iter().find_map(|c| match c.kind {
                    solidcraft_engine::sketch::ConstraintKind::Midpoint { p, l } if !c.driven && p == point => {
                        ss.sketch.curves.get(l).map(|c| format!("mid:{}", c.id))
                    }
                    _ => None,
                })
            }).filter(|id| {
                let Some(line) = id.strip_prefix("mid:") else { return false };
                let state = crate::open_meshing::session_world(&app.session);
                app.session
                    .active_sketch
                    .and_then(|sid| state.sketch(sid))
                    .is_some_and(|ss| {
                        ss.sketch.curve_index(line).is_some_and(|l| solidcraft_engine::view::sketch_curve_visible(&ss.sketch, l))
                            // A circle/arc and a line still measure their edge-to-edge gap.
                            && tool.picks.first().is_none_or(|first| {
                                ss.sketch.curve_index(first).is_none_or(|l| matches!(ss.sketch.shape(l), Some(solidcraft_engine::sketch::Shape::Line { .. })))
                            })
                    })
            });
            let hit = midpoint
                .as_deref()
                .and_then(|id| id.strip_prefix("mid:"))
                .map(|id| (id.to_string(), true, true))
                .or_else(|| {
                    hits.iter().find_map(|h| match h {
                        Hit::SketchPoint { sketch, id, .. } if Some(*sketch) == app.session.active_sketch => Some((id.clone(), false, true)),
                        Hit::SketchCurve { sketch, id, straight, .. } if Some(*sketch) == app.session.active_sketch => {
                            Some((id.clone(), true, *straight))
                        }
                        Hit::Axis { name, .. } => sketch_axis_of(app, name).map(|a| (a.to_string(), true, true)),
                        _ => None,
                    })
                })
                .or_else(|| {
                    // With nothing of the sketch under the cursor, a body's edge or vertex may be
                    // measured too (#7912): the command projects it into the sketch. An edge is a
                    // length of its own; a vertex waits for the entity it is measured against.
                    hits.iter().find_map(|h| match h {
                        Hit::Edge { .. } => crate::sketch_tools::model_ref(app, h).map(|r| (r.to_string(), true, false)),
                        Hit::Vertex { .. } => crate::sketch_tools::model_ref(app, h).map(|r| (r.to_string(), false, false)),
                        // An origin axis is projected too; it has no length of its own, so it
                        // waits for the entity measured to it (a line's distance to the axis).
                        // Only while the dimension takes another pick: once it has two, a click
                        // on an axis places the dimension as a click on empty space does.
                        Hit::Axis { name, .. } if matches!(name.as_str(), "X" | "Y" | "Z") && tool.picks.len() < 2 => {
                            Some((json!({"axis": name}).to_string(), false, false))
                        }
                        _ => None,
                    })
                })
                // A plane seen edge-on waits in the same way (#7705).
                .or_else(|| {
                    let line = if tool.picks.len() < 2 { plane_line_pick(app, &tool, proj, pos, &hits) } else { None };
                    line.map(|id| (id, false, false))
                });
            let fresh = |tool: &Tool, id: &String| !tool.picks.contains(id) && tool.picks.len() < 2;
            // Where on a circle or arc it was clicked chooses its near or far edge (#26202): only
            // a click that adds it to the dimension, not one that places the text of a dimension
            // whose picks are already made, nor one once its value is being typed.
            if let Some((id, true, _)) = &hit
                && fresh(&tool, id)
                && crate::dim_view::live() != Some(true)
                && let Some(at) = crate::sketch_tools::hit_place(app, &hits, id)
            {
                crate::dim_view::note_pick(id, at);
            }
            // Before a new dimension is under way, a click on an existing one edits its value;
            // the tool stays on for the next dimension. A drag moves it (viewport.rs).
            if crate::dim_view::tool_reaches_existing(app, &tool) && crate::dim_view::tool_click(app, pos, hit.is_some()) {
                app.tool = Some(tool);
                return;
            }
            let typed = crate::dim_view::live();
            // A model edge or vertex (or another sketch's curve) joins as its projection, but a
            // click that only places the text of a dimension being typed projects nothing.
            let joins = typed.is_none_or(|typed| !typed) && tool.picks.len() < 2;
            let hit = hit.or_else(|| {
                let (id, curve) = if joins { project_pick(app, &hits)? } else { return None };
                // The side of another sketch's circle that was clicked counts as one of this sketch.
                if curve
                    && fresh(&tool, &id)
                    && let Some(at) = crate::sketch_tools::foreign_curve_place(app, &hits)
                {
                    crate::dim_view::note_pick(&id, at);
                }
                let sketch = app.session.active_sketch.and_then(|sid| app.session.doc.sketch(sid).ok());
                let line = sketch
                    .and_then(|sk| sk.curve_index(&id).and_then(|l| sk.shape(l)))
                    .is_some_and(|shape| matches!(shape, solidcraft_engine::sketch::Shape::Line { .. }));
                Some((id, curve, !curve || line))
            });
            if let Some(typed) = typed {
                match hit {
                    // Before anything is typed, another entity joins the dimension, as in the
                    // place-first flow (a distance, an angle between lines).
                    Some((id, _, midpoint_target)) if !typed && fresh(&tool, &id) => {
                        let picks = dimension_picks(&tool, id, midpoint.as_deref(), midpoint_target);
                        match crate::dim_view::begin_live(app, picks.clone(), Some(pos), tool.dimension_orientation) {
                            Ok(live) => {
                                if !live {
                                    crate::dim_view::close_live();
                                }
                                tool.picks = picks;
                                if let Some(midpoint) = midpoint {
                                    tool.point_picks.push(json!(midpoint));
                                }
                            }
                            Err(error) => app.set_status(error, true),
                        }
                    }
                    // Otherwise the click places the text; the value keeps the keyboard.
                    _ => {
                        if let Some((at, _)) = crate::sketch_tools::without_cloud_snap(|| sketch_point_at(app, proj, pos)) {
                            crate::sketch_tools::clear_snap();
                            crate::dim_view::pin(app, at);
                        } else {
                            crate::sketch_tools::clear_snap();
                        }
                    }
                }
            } else if let Some((id, curve, midpoint_target)) = hit {
                if fresh(&tool, &id) {
                    tool.picks = dimension_picks(&tool, id, midpoint.as_deref(), midpoint_target);
                    if let Some(midpoint) = midpoint {
                        tool.point_picks.push(json!(midpoint));
                    }
                    // As soon as the picks determine a dimension (one line, circle or arc, or a
                    // second entity), its value takes the keyboard: D, click, type. A pick that
                    // doesn't keeps the place-first flow; placing reports why.
                    if curve || tool.picks.len() == 2 {
                        let _ = crate::dim_view::begin_live(app, tool.picks.clone(), Some(pos), tool.dimension_orientation);
                    }
                }
            } else if !tool.picks.is_empty()
                && let Some((at, _)) = crate::sketch_tools::without_cloud_snap(|| sketch_point_at(app, proj, pos))
            {
                crate::sketch_tools::clear_snap();
                match crate::dim_view::begin_dimension(app, tool.picks.clone(), at, tool.dimension_orientation) {
                    Ok(()) => {
                        tool.picks.clear();
                        tool.point_picks.clear();
                        if tool.preselected && !crate::dim_view::editing() {
                            return;
                        }
                    }
                    Err(error) => app.set_status(error, true),
                }
            }
        }
    }
    let text_placed = crate::sketch_text::editing(app) && !crate::sketch_text::waiting(app);
    if !tool.finished && !text_placed && !crate::sketch_tools::image_placement_finished(&tool) {
        app.tool = Some(tool);
    }
}

/// A single edge still measures its length; a second pick uses the snapped midpoints.
fn dimension_picks(tool: &Tool, id: String, midpoint: Option<&str>, midpoint_target: bool) -> Vec<String> {
    let mut picks = tool.picks.clone();
    if midpoint_target
        && picks.len() == 1
        && let Some(midpoint) = tool.point_picks.first().and_then(Value::as_str)
        && let Some(first) = picks.first_mut()
    {
        *first = midpoint.to_string();
    }
    picks.push(if picks.len() == 1 { midpoint.map(str::to_string).unwrap_or(id) } else { id });
    picks
}

/// Put down the next point of the shape being drawn; the last point runs the command (with
/// the typed values as dimension constraints).
pub fn place(app: &mut SolveApp, p: (Vec2, Option<String>)) {
    let Some(mut tool) = app.tool.take() else { return };
    crate::sketch_line_arc::rejoin(app, &mut tool);
    if tool.kind == Kind::Ext {
        crate::sketch_tools::place_point(app, &mut tool, p);
        // A placed text opens Edit Text, which ends the tool. One that could not be placed after
        // Apply leaves the dialog waiting for another click.
        if !crate::sketch_text::editing(app) || crate::sketch_text::waiting(app) {
            app.tool = Some(tool);
        }
        return;
    }
    let Kind::Draw(n) = tool.kind else {
        app.tool = Some(tool);
        return;
    };
    if let Err(error) = crate::sketch_dims::validate(app, &tool) {
        app.set_status(error, true);
        app.tool = Some(tool);
        return;
    }
    tool.lined.push((p.0, crate::sketch_tools::lined_at(p.0)));
    tool.pts.push(p);
    let before = crate::sketch_tools::point_ids(app);
    if tool.cmd == "sketch.line" {
        // A new chain's first point: nothing drawn yet to go on tangent from.
        if tool.pts.len() == 1 {
            tool.chain = Default::default();
        }
        if tool.pts.len() >= 2 {
            let (a, b) = (tool.pts[tool.pts.len() - 2].clone(), tool.pts[tool.pts.len() - 1].clone());
            let infer = app.preferences.sketch_infer_constraints && !crate::sketch_dims::has_locked(&tool, "Angle");
            let dimensioned = tool.dims.iter().any(crate::sketch_dims::is_typed);
            if let Ok(v) = draw(app, &tool, json!({"points": [arg(&a), arg(&b)], "infer": infer})) {
                let curves: Vec<String> = v["curves"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)).collect();
                // Chain: the next segment starts at this one's end point.
                if let Some(id) = curves.first() {
                    if !infer {
                        crate::inference::clear();
                        tool.lined.clear();
                    } else {
                        // Endpoint inference is part of this drawing. Preserve its original
                        // undo history even when the history is already at the engine's cap.
                        let history = dimensioned.then(|| std::mem::take(&mut app.session.undo));
                        crate::inference::commit(app, id, b.0, b.1.as_deref());
                        crate::sketch_tools::constrain_lined(app, &mut tool, &[a.0, b.0], &before);
                        if let Some(history) = history {
                            app.session.undo = history;
                        }
                    }
                    let last = tool.pts.len() - 1;
                    tool.pts[last].1 = Some(format!("{id}.end"));
                    // The chain needs only its current endpoint, even after many segments.
                    tool.pts = vec![tool.pts[last].clone()];
                    tool.chain.placed(id, a.clone());
                    // The chain closed on its first point: the outline is done, and the tool waits
                    // for a new chain.
                    if crate::sketch_line_arc::closed(app, &tool) {
                        tool.pts.clear();
                        tool.chain = Default::default();
                    }
                }
                crate::sketch_dims::reset(&mut tool);
            } else {
                tool.pts.pop();
                tool.lined.pop();
            }
        }
    } else if n > 0 && tool.pts.len() >= n {
        match run_shape(app, &tool) {
            Ok(curves) => {
                let placed: Vec<Vec2> = tool.pts.iter().map(|p| p.0).collect();
                // A 3-Point Arc whose third point was the tangent snap is tangent to the curves it
                // starts and ends on (#20719).
                if tool.cmd == "sketch.arc.three_point"
                    && let [start, end, through] = placed[..]
                    && let Some(arc) = curves.first()
                {
                    crate::inference::commit_arc(app, arc, start, end, through);
                }
                crate::sketch_tools::constrain_lined(app, &mut tool, &placed, &before);
                tool.pts.clear();
                crate::sketch_dims::reset(&mut tool);
            }
            Err(error) => {
                app.set_status(error, true);
                tool.pts.pop();
                tool.lined.pop();
            }
        }
    }
    app.tool = Some(tool);
}

/// Geometry and typed constraints are committed atomically, as one undo step. With "Dimension
/// new shapes" on (Preferences › Sketch), every other size of a shape the engine can dimension
/// joins them at its size as drawn, and with "Also place them from the origin" the shape is then
/// placed until fully constrained; the engine's `dimension_roles` decides which shapes those are.
/// This is the one place drawing tools commit through: the 3D tools (`sketch3d`) take part by
/// committing here once their creators are listed there.
pub(crate) fn draw(app: &mut SolveApp, t: &Tool, mut params: Value) -> Result<Value, String> {
    if matches!(t.cmd, "sketch.spline.control_point" | "sketch.spline.control_point_5") {
        params["control_polygon"] = json!(true);
    }
    let dimensions = crate::sketch_dims::dimensions(t);
    let as_drawn = app.preferences.sketch_auto_dimensions && solidcraft_engine::dimension_roles(t.cmd).is_some();
    let locate = as_drawn && app.preferences.sketch_auto_locate;
    if !as_drawn && dimensions.as_object().is_none_or(|values| values.is_empty()) {
        app.run(t.cmd, params)
    } else {
        let request = json!({"command": t.cmd, "params": params, "dimensions": dimensions, "as_drawn": as_drawn, "locate": locate});
        let result = app.run("sketch.draw.dimensioned", request)?;
        // The internal wrapper has no toolbar category; apply the original creator's line
        // type while retaining the draw's undo history, including at the history limit.
        let history = std::mem::take(&mut app.session.undo);
        crate::sketch_palette::apply_mode(app, t.cmd, &result);
        crate::sketch_palette::apply_mirror(app, t.cmd, None, &result);
        app.session.undo = history;
        // A box typed `name = expression` defined the parameter `name` (#7567).
        let defined: Vec<_> = result["defined"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|name| format!("`{name}`")).collect();
        match defined.as_slice() {
            [] => {}
            [name] => app.set_localized_status(tr!(app, "sketch.parameter_defined", name = name), false),
            names => app.set_localized_status(tr!(app, "sketch.parameters_defined", names = &names.join(", ")), false),
        }
        Ok(result)
    }
}

fn run_shape(app: &mut SolveApp, t: &Tool) -> Result<Vec<String>, String> {
    let pts: Vec<_> = t.pts.iter().map(|p| standing(app, p)).collect();
    let p = &pts;
    let d = |a: usize, b: usize| p[a].0.dist(p[b].0);
    let sides = crate::sketch_dims::locked_value(app, t, "Sides").map_or(6, |v| v as usize);
    let mut params = match t.cmd {
        // A corner or centre clicked on a curve, a midpoint or a crossing stays there, as a
        // line's end does (#18756).
        "sketch.rectangle.two_point" => {
            json!({"p0": held(app, &p[0]), "p1": held(app, &p[1]), "rotatable": t.rotatable})
        }
        "sketch.rectangle.center" => {
            json!({"center": held(app, &p[0]), "corner": held(app, &p[1]), "rotatable": t.rotatable})
        }
        "sketch.rectangle.rounded" => {
            json!({"p0": xy(&p[0]), "p1": xy(&p[1]), "radius": crate::sketch_dims::rounded_radius_value(app, t, p[0].0, p[1].0)})
        }
        "sketch.rectangle.three_point" => json!({"p0": xy(&p[0]), "p1": xy(&p[1]), "p2": xy(&p[2])}),
        "sketch.rectangle.edge_center" => {
            // The second click gives the edge's direction and half-length, the third its width.
            // The middle goes as the circle's centre does: a snap to a line's midpoint, a curve or
            // a crossing as itself, so it is held there; a snap to a point as its place (#7299).
            // The edge's end is read from the click as it was made, as the preview reads it: a
            // snap whose curve Undo took away still keeps the edge off the axis nudge.
            let (a, p1) = (p[0].0, edge_end(p[0].0, &t.pts[1]));
            let d = (p1 - a).normalized().ok_or("the edge's end must differ from its middle")?;
            let corner = a + d * (p1 - a).len() + d.perp() * (p[2].0 - a).dot(d.perp());
            let anchor = match &p[0].1 {
                Some(id) if solidcraft_engine::cmd::SNAP_PREFIXES.iter().any(|k| id.starts_with(k)) => json!(id),
                _ => xy(&p[0]),
            };
            json!({"anchor": anchor, "direction": [d.x, d.y], "corner": xy(&(corner, None))})
        }
        "sketch.circle.center" => {
            // A centre snapped to an existing point goes as its place, where `connect` ties
            // them with a Coincident the sketch shows (#7299); a midpoint, on-curve, crossing or
            // body-vertex snap goes as itself, so the centre is held there. A second click
            // snapped to a point keeps the circle on that point (#3099).
            let center = match &p[0].1 {
                Some(id) if solidcraft_engine::cmd::SNAP_PREFIXES.iter().any(|k| id.starts_with(k)) => json!(id),
                _ => xy(&p[0]),
            };
            let mut v = json!({"center": center, "radius": d(0, 1)});
            if p[1].1.is_some() {
                v["through"] = arg(&p[1]);
            }
            v
        }
        "sketch.circle.two_point" => json!({"p0": xy(&p[0]), "p1": xy(&p[1])}),
        // Each click goes as its snap, as the 3-Point Arc's do: a click snapped to a point or
        // curve keeps the circle on it (#9858).
        "sketch.circle.three_point" => json!({"p0": arg(&p[0]), "p1": arg(&p[1]), "p2": arg(&p[2])}),
        "sketch.arc.three_point" => json!({"start": arg(&p[0]), "end": arg(&p[1]), "through": arg(&p[2])}),
        "sketch.arc.center_point" => {
            // A centre snapped to an existing point goes as its place, where `connect` ties
            // them with a Coincident the sketch shows (#7299); a midpoint, on-curve, crossing or
            // body-vertex snap goes as itself, so the centre is held there.
            let center = match &p[0].1 {
                Some(id) if solidcraft_engine::cmd::SNAP_PREFIXES.iter().any(|k| id.starts_with(k)) => json!(id),
                _ => xy(&p[0]),
            };
            match crate::sketch_dims::locked_value(app, t, "Sweep") {
                Some(sweep) => json!({"center": center, "start": arg(&p[1]), "sweep": sweep.to_degrees()}),
                None if center_arc_sweep(t, p[2].0) < 0.0 => {
                    json!({"center": center, "start": arg(&p[1]), "end": xy(&p[2]), "clockwise": true})
                }
                None => json!({"center": center, "start": arg(&p[1]), "end": xy(&p[2])}),
            }
        }
        "sketch.polygon.inscribed" | "sketch.polygon.circumscribed" => {
            let a = (p[1].0 - p[0].0).angle().to_degrees();
            json!({"center": xy(&p[0]), "radius": d(0, 1), "sides": sides, "angle": a})
        }
        "sketch.polygon.edge" => json!({"p0": xy(&p[0]), "p1": xy(&p[1]), "sides": sides}),
        "sketch.slot.center_to_center" | "sketch.slot.overall" => {
            let dir = (p[1].0 - p[0].0).normalized().unwrap_or(Vec2::X);
            // Seed the creator with the typed width too: an Overall slot places its cap
            // centres from this width before the driving dimension is applied.
            let width = crate::sketch_dims::locked_value(app, t, "Width").unwrap_or_else(|| (2.0 * dir.cross(p[2].0 - p[0].0).abs()).max(1e-3));
            json!({"p0": xy(&p[0]), "p1": xy(&p[1]), "width": width})
        }
        // A midpoint, on-curve, crossing or body-vertex snap goes as itself, so the point is held
        // there (#4691, #15387); a snap to an existing point goes as its place, where `connect`
        // joins them.
        "sketch.point" => match &p[0].1 {
            Some(id) if solidcraft_engine::cmd::SNAP_PREFIXES.iter().any(|k| id.starts_with(k)) => json!({"point": id}),
            _ => json!({"point": xy(&p[0])}),
        },
        _ => return Err(format!("drawing {} is not supported", t.cmd)),
    };
    if matches!(t.cmd, "sketch.rectangle.two_point" | "sketch.rectangle.center" | "sketch.rectangle.rounded" | "sketch.rectangle.three_point") {
        // The creator adds Equal before typed or automatic dimensions, in the same undo step.
        params["equal"] = json!(crate::sketch_dims::square_rectangle(t));
    }
    let result = draw(app, t, params)?;
    Ok(result["curves"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)).collect())
}

/// #617: Aligning a point with a straight line (a circle's centre with a square's edge) aligns
/// the point with the line's midpoint, in the mode the line's dominant axis suggests. None when
/// the curve is not a line.
pub(crate) fn point_line_alignment(sk: &solidcraft_engine::sketch::Sketch, point: &Value, line: &str) -> Option<Value> {
    solidcraft_engine::sketch_selection::point_line_alignment(sk, point, line)
}

/// The `points` pair aligning `point` with the midpoint of `line`; None when `line` is not a line.
pub(crate) fn point_line_points(sk: &solidcraft_engine::sketch::Sketch, point: &Value, line: &str) -> Option<[Value; 2]> {
    solidcraft_engine::sketch_selection::point_line_points(sk, point, line)
}

/// The axis a straight line is closest to: the alignment mode when a point is aligned with it (#617).
fn line_axis_mode(sk: &solidcraft_engine::sketch::Sketch, line: &str) -> Option<&'static str> {
    let solidcraft_engine::sketch::Shape::Line { a, b } = sk.shape(sk.curve_index(line)?)? else { return None };
    Some(solidcraft_engine::sketch::axis_mode_between(a, b))
}

fn is_line_curve(sketch: Option<&solidcraft_engine::sketch::Sketch>, id: &str) -> bool {
    sketch.and_then(|sk| sk.curve_index(id).and_then(|ci| sk.shape(ci))).is_some_and(|sh| matches!(sh, solidcraft_engine::sketch::Shape::Line { .. }))
}

/// Whether the constraint `cmd` takes a drawn 3D line as an operand: the wire solver relates one
/// to another line (`relation_3d`) for Parallel, Perpendicular, Collinear and Tangent, and holds a
/// 3D point on one (`coincident_3d`) for Coincident (#30208).
pub(crate) fn takes_drawn_3d_line(cmd: &str) -> bool {
    matches!(
        cmd,
        "sketch.constraint.parallel"
            | "sketch.constraint.perpendicular"
            | "sketch.constraint.collinear"
            | "sketch.constraint.tangent"
            | "sketch.constraint.coincident"
    )
}

/// Whether `cmd` takes a 3D curve `id` of `sketch`: a drawn or included 3D line for the
/// line-taking constraints (#29799), an included 3D curve for Coincident, or a drawn/included
/// 3D curve (line, arc, control-point spline, circle) for Tangent (#25294).
pub(crate) fn takes_drawn_3d_curve(cmd: &str, sketch: Option<&solidcraft_engine::sketch::Sketch>, id: &str) -> bool {
    let Some(sk) = sketch else { return false };
    if sk.wire_index(id).is_none() {
        return false;
    }
    if sk.is_line_operand(id) {
        return takes_drawn_3d_line(cmd);
    }
    match cmd {
        "sketch.constraint.coincident" => sk.is_curve_operand(id),
        "sketch.constraint.tangent" => sk.is_drawn_arc(id) || sk.is_drawn_control_spline(id) || sk.is_curve_operand(id),
        _ => false,
    }
}

/// Whether `cmd` accepts a plane or planar face as one of its picks in a 3D sketch.
pub(crate) fn takes_plane_pick(cmd: &str) -> bool {
    matches!(cmd, "sketch.constraint.parallel" | "sketch.constraint.perpendicular" | "sketch.constraint.tangent")
}

/// Whether a click with `tool` can take a plane or a planar face now: one of the tools of
/// [`takes_plane_pick`], in a 3D sketch or with a drawn 3D curve already among its picks. The
/// click and the highlight under the pointer ask the same question (`pick_policy::lights`).
pub(crate) fn plane_pick_open(app: &SolveApp, tool: &Tool) -> bool {
    takes_plane_pick(tool.cmd)
        && app.session.active_sketch.is_some_and(|sid| {
            crate::open_meshing::session_world(&app.session)
                .sketch(sid)
                .is_some_and(|ss| ss.sketch.view.three_d || tool.picks.iter().any(|p| ss.sketch.wire_index(p).is_some()))
        })
}

/// Whether the constraint tool takes a node of a drawn 3D curve as a point operand.
/// Other tools see the curve under the node.
pub(crate) fn takes_drawn_3d_point(cmd: &str) -> bool {
    matches!(cmd, "sketch.constraint.coincident" | "sketch.constraint.perpendicular")
}

pub(crate) fn curve_compatible_with_constraint(cmd: &str, sketch: Option<&solidcraft_engine::sketch::Sketch>, id: &str) -> bool {
    if sketch.is_some_and(|sk| sk.wire_index(id).is_some()) {
        return takes_drawn_3d_curve(cmd, sketch, id);
    }
    match cmd {
        "sketch.constraint.horizontal"
        | "sketch.constraint.vertical"
        | "sketch.constraint.horizontal_vertical"
        | "sketch.constraint.parallel"
        | "sketch.constraint.perpendicular"
        | "sketch.constraint.collinear"
        | "sketch.constraint.midpoint"
        | "sketch.constraint.polygon" => is_line_curve(sketch, id),
        "sketch.constraint.concentric" => sketch
            .and_then(|sk| sk.curve_index(id).and_then(|ci| sk.shape(ci)))
            .is_some_and(|sh| !matches!(sh, solidcraft_engine::sketch::Shape::Line { .. })),
        _ => true,
    }
}

/// Only consume a complete, unambiguous selection; command validation owns geometry. The rules
/// are the commands' own (`CommandSpec::for_selection`).
#[cfg(test)]
pub(crate) fn constraint_preselection(
    command: &str,
    selection: &[solidcraft_engine::Sel],
    sketch: Option<&solidcraft_engine::sketch::Sketch>,
) -> Option<Value> {
    solidcraft_engine::sketch_selection::constraint_params(command, selection, sketch)
}

/// Move a compatible partial selection into a constraint tool's pick list so the user can finish
/// by picking only the remaining operands. Returns `true` when `tool` was seeded.
pub(crate) fn seed_constraint_preselection(app: &SolveApp, tool: &mut Tool) -> bool {
    use solidcraft_engine::Sel::{Axis, Edge, ExternalSketchCurve, ExternalSketchPoint, SketchCurve, SketchMidpoint, SketchPoint, Vertex};
    let selection = &app.session.selection;
    if selection.is_empty() {
        return false;
    }
    let active = app.session.active_sketch;
    let state = crate::open_meshing::session_world(&app.session);
    let sketch = active.and_then(|s| state.sketch(s)).map(|ss| &ss.sketch);
    if tool.kind == Kind::HorizontalVertical {
        if selection.len() != 1 {
            return false;
        }
        let picked = match &selection[0] {
            SketchPoint { id } => Some(json!(id)),
            SketchMidpoint { id } if is_line_curve(sketch, id) => Some(json!({"midpoint": id})),
            Vertex { body, point } => Some(json!({"vertex": [point.x, point.y, point.z], "body": body})),
            ExternalSketchPoint { sketch, id } => Some(json!({"sketch": sketch, "point": id})),
            _ => None,
        };
        if let Some(point) = picked {
            tool.point_picks.push(point);
            return true;
        }
        return false;
    }
    let (max_picks, takes_points): (usize, bool) = match tool.cmd {
        "sketch.constraint.parallel"
        | "sketch.constraint.perpendicular"
        | "sketch.constraint.equal"
        | "sketch.constraint.collinear"
        | "sketch.constraint.curvature" => (1, false),
        "sketch.constraint.tangent" | "sketch.constraint.coincident" | "sketch.constraint.concentric" | "sketch.constraint.midpoint" => (1, true),
        "sketch.constraint.symmetry" => (2, true),
        "sketch.constraint.polygon" => (2, false),
        "sketch.constrainer" => (200, true),
        _ => return false,
    };
    if selection.len() > max_picks {
        return false;
    }
    let takes_external = !matches!(tool.cmd, "sketch.constraint.fix" | "sketch.constraint.polygon" | "sketch.constrainer");
    // Tangent takes curve end points, never standalone vertices or external sketch points.
    let takes_external_points = takes_external && takes_points && tool.cmd != "sketch.constraint.tangent";
    let mut picks = Vec::with_capacity(selection.len());
    for sel in selection {
        let Some(id) = (match sel {
            SketchCurve { id, sketch: s } if s.is_none_or(|sid| Some(sid) == active) && curve_compatible_with_constraint(tool.cmd, sketch, id) => {
                Some(id.clone())
            }
            SketchCurve { id, sketch: Some(s) }
                if takes_external && Some(*s) != active && curve_compatible_with_constraint(tool.cmd, state.sketch(*s).map(|ss| &ss.sketch), id) =>
            {
                Some(json!({"sketch": s, "curve": id}).to_string())
            }
            SketchPoint { id } if takes_points => Some(id.clone()),
            // A line's middle is Coincident's point: the line it meets goes with `{midpoint}` (#26244).
            SketchMidpoint { id } if tool.cmd == "sketch.constraint.coincident" && is_line_curve(sketch, id) => {
                Some(json!({"midpoint": id}).to_string())
            }
            Edge { body, point, .. } if takes_external => Some(json!({"edge": [point.x, point.y, point.z], "body": body}).to_string()),
            ExternalSketchCurve { sketch: s, id }
                if takes_external && curve_compatible_with_constraint(tool.cmd, state.sketch(*s).map(|ss| &ss.sketch), id) =>
            {
                Some(json!({"sketch": s, "curve": id}).to_string())
            }
            Vertex { body, point } if takes_external_points => Some(json!({"vertex": [point.x, point.y, point.z], "body": body}).to_string()),
            ExternalSketchPoint { sketch, id } if takes_external_points => Some(json!({"sketch": sketch, "point": id}).to_string()),
            // A construction axis (`feature`) is no origin axis, though it may be called `X`.
            Axis { name, feature: None } => axis_pick(app, tool, name).or_else(|| axis_direction_pick(app, tool, name)),
            _ => None,
        }) else {
            return false;
        };
        if picks.contains(&id) {
            return false;
        }
        picks.push(id);
    }
    tool.picks = picks;
    true
}

/// Move 1 or 2 valid dimension operands from the current selection into `tool.picks`.
pub(crate) fn seed_dimension_preselection(app: &SolveApp, tool: &mut Tool) -> bool {
    use solidcraft_engine::Sel::{Axis, SketchCurve, SketchPoint};
    let selection = &app.session.selection;
    if !(1..=2).contains(&selection.len()) {
        return false;
    }
    let active = app.session.active_sketch;
    let mut picks = Vec::with_capacity(selection.len());
    for sel in selection {
        let Some(id) = (match sel {
            SketchCurve { id, sketch: s } if s.is_none_or(|sid| Some(sid) == active) => Some(id.clone()),
            SketchPoint { id } => Some(id.clone()),
            Axis { name, .. } => sketch_axis_of(app, name).map(str::to_string),
            _ => None,
        }) else {
            return false;
        };
        if picks.contains(&id) {
            return false;
        }
        picks.push(id);
    }
    tool.picks = picks;
    true
}

pub(crate) fn projection_preselection(doc: &solidcraft_engine::doc::Document, selection: &[solidcraft_engine::Sel]) -> Option<Vec<Value>> {
    use solidcraft_engine::Sel;
    // The projection command processes at most 1000 references; never consume a subset.
    if selection.is_empty() || selection.len() > 1000 {
        return None;
    }
    selection
        .iter()
        .map(|item| {
            Some(match item {
                Sel::Body { name } => json!({"body":name}),
                Sel::Feature { id } if doc.feature(*id).is_some_and(|f| f.kind.can_supply_bodies()) => json!({"feature":id}),
                Sel::ExternalSketchCurve { sketch, id } => json!({"sketch":sketch,"curve":id}),
                // A straight line of another sketch, picked into the dialog, names its sketch
                // (#3726): the same reference the external pick stands for (#10291).
                Sel::SketchCurve { id, sketch: Some(sketch) } => json!({"sketch":sketch,"curve":id}),
                Sel::ExternalSketchPoint { sketch, id } => json!({"sketch":sketch,"point":id}),
                Sel::Vertex { body, point } => json!({"body":body,"vertex":[point.x,point.y,point.z]}),
                Sel::Edge { body, point, .. } => json!({"body":body,"edge":[point.x,point.y,point.z]}),
                Sel::Face { body, point, .. } => json!({"body":body,"face":[point.x,point.y,point.z]}),
                Sel::Axis { name, feature } => json!({"axis":Sel::pick_key(name, *feature)}),
                Sel::Plane { name, feature } => json!({"plane":Sel::pick_key(name, *feature)}),
                Sel::ConstructionPoint { name, feature } => json!({"point":Sel::pick_key(name, *feature)}),
                _ => return None,
            })
        })
        .collect()
}

/// `x` or `y` when the origin axis `name` is the active sketch's own x or y axis: along it, and
/// through the sketch's origin.
pub(crate) fn sketch_axis_of(app: &SolveApp, name: &str) -> Option<&'static str> {
    let st = crate::open_meshing::session_world(&app.session);
    solidcraft_engine::sketch_selection::sketch_axis(st.sketch(app.session.active_sketch?)?, name)
}

/// An origin axis as a pick of `tool`, or None when the tool does not take it. Any pick of
/// Symmetry (#1075, #24314) and either pick of Coincident, Collinear and Tangent (#15461) may be
/// any origin axis: the sketch's own `x` / `y`, otherwise its reference, which the command
/// projects. In Symmetry an axis can only be what the other two mirror about, whenever it is
/// picked (#24226): its line, or the point where it meets a sketch it is square to.
fn axis_pick(app: &SolveApp, tool: &Tool, name: &str) -> Option<String> {
    match tool.cmd {
        cmd if matches!(cmd, "sketch.constraint.coincident" | "sketch.constraint.symmetry") || takes_axis_curve(cmd) => {
            axis_operand(app, name).map(|v| match v {
                Value::String(id) => id,
                other => other.to_string(),
            })
        }
        _ => None,
    }
}

/// The curve-pair constraints whose `a` / `b` may be an origin axis: a line on it, a curve
/// touching it (#15461).
pub(crate) fn takes_axis_curve(command: &str) -> bool {
    matches!(command, "sketch.constraint.tangent" | "sketch.constraint.collinear")
}

/// Whether `tool` takes a plane seen edge-on for the line where it cuts the sketch (#7705): a
/// dimension, and the constraints that hold something to a line whatever its length.
pub(crate) fn takes_plane_line(tool: &Tool) -> bool {
    tool.kind == Kind::Dimension
        || takes_axis_curve(tool.cmd)
        || matches!(
            tool.cmd,
            "sketch.constraint.coincident" | "sketch.constraint.parallel" | "sketch.constraint.perpendicular" | "sketch.constraint.symmetry"
        )
}

/// The plane seen edge-on under the cursor as `tool`'s pick: its reference, which the command
/// turns into the line where it cuts the sketch. A plane seen at any other angle is an area, not a
/// line, and stays out of the way of a click on what lies over it. In a 3D sketch these tools take
/// the plane itself ([`plane_pick_open`]), so none is given there.
fn plane_line_pick(app: &SolveApp, tool: &Tool, proj: &Proj, pos: Pos2, hits: &[Hit]) -> Option<String> {
    if !takes_plane_line(tool) {
        return None;
    }
    let st = crate::open_meshing::session_world(&app.session);
    if st.sketch(app.session.active_sketch?)?.sketch.view.three_d {
        return None;
    }
    let (_, ray) = proj.ray(pos);
    hits.iter().find_map(|h| match h {
        Hit::Plane { name, feature, .. }
            if crate::dialogs::plane_of_pick(&app.session, name, *feature).is_some_and(|plane| crate::viewport::edge_on(plane.normal(), ray)) =>
        {
            crate::sketch_tools::model_ref(app, h).map(|r| r.to_string())
        }
        _ => None,
    })
}

/// The constraints that hold a drawn 3D line to the direction of an origin axis.
fn takes_axis_direction(command: &str) -> bool {
    matches!(command, "sketch.constraint.parallel" | "sketch.constraint.perpendicular")
}

/// Whether `tool` picks in 3D: the active sketch is a 3D one, or a 3D curve is picked already.
fn picks_in_3d(app: &SolveApp, tool: &Tool) -> bool {
    app.session.active_sketch.is_some_and(|sid| {
        crate::open_meshing::session_world(&app.session)
            .sketch(sid)
            .is_some_and(|ss| ss.sketch.view.three_d || tool.picks.iter().any(|p| ss.sketch.wire_index(p).is_some()))
    })
}

/// An origin axis as the direction Parallel or Perpendicular holds a 3D line to (#39709), or None
/// for every other tool and in a flat sketch.
fn axis_direction_pick(app: &SolveApp, tool: &Tool, name: &str) -> Option<String> {
    if takes_axis_direction(tool.cmd) && picks_in_3d(app, tool) { axis_direction(name) } else { None }
}

/// Origin axis `name` as the operand of a direction constraint.
fn axis_direction(name: &str) -> Option<String> {
    matches!(name, "X" | "Y" | "Z").then(|| json!({"axis": name}).to_string())
}

/// Origin axis `name` as a constraint operand: the sketch's own `x` / `y`, unless a curve or point
/// of the sketch is called that; then the axis reference, which can't be mistaken for it.
pub(crate) fn axis_operand(app: &SolveApp, name: &str) -> Option<Value> {
    own_axis(app, name).map(|id| json!(id)).or_else(|| matches!(name, "X" | "Y" | "Z").then(|| json!({"axis": name})))
}

/// The sketch's own `x` / `y` that origin axis `name` lies along, unless a curve or point of the
/// active sketch has that id.
fn own_axis(app: &SolveApp, name: &str) -> Option<&'static str> {
    let st = crate::open_meshing::session_world(&app.session);
    solidcraft_engine::sketch_selection::own_axis(st.sketch(app.session.active_sketch?)?, name)
}

/// An origin axis picked in the browser while a pick tool that takes it runs: the same as
/// clicking it in the view. False when there is no such tool. A construction axis (`feature`) is
/// no origin axis, though it may be called `X`: it gives no direction to hold a 3D line to.
pub(crate) fn pick_axis_from_browser(app: &mut SolveApp, name: &str, feature: Option<u64>) -> bool {
    let Some(mut tool) = app.tool.take() else { return false };
    // A dimension measures the axis's projection against the other pick, as a click in the view does.
    if matches!(tool.kind, Kind::Dimension) && matches!(name, "X" | "Y" | "Z") && tool.picks.len() < 2 {
        let id = json!({"axis": name}).to_string();
        // A value already typed into the open dimension is kept: the axis joins only before
        // anything is typed, as a second pick in the view does.
        if !tool.picks.contains(&id) && crate::dim_view::live() != Some(true) {
            tool.picks.push(id);
            if tool.picks.len() == 2 {
                match crate::dim_view::begin_live(app, tool.picks.clone(), None, tool.dimension_orientation) {
                    Ok(true) => {}
                    Ok(false) => crate::dim_view::close_live(),
                    Err(error) => app.set_status(error, true),
                }
            }
        }
        app.tool = Some(tool);
        return true;
    }
    let picked = match tool.kind {
        Kind::Pick(n) => {
            axis_pick(app, &tool, name).or_else(|| if feature.is_none() { axis_direction_pick(app, &tool, name) } else { None }).map(|id| (n, id))
        }
        _ => None,
    };
    let Some((n, id)) = picked else {
        app.tool = Some(tool);
        return false;
    };
    // The same axis twice is one pick, as a second click on it in the view is.
    if tool.picks.contains(&id) {
        app.tool = Some(tool);
        return true;
    }
    tool.picks.push(id);
    if tool.picks.len() >= n {
        let applied = run_pick(app, &tool);
        if applied && tool.preselected {
            return true;
        }
        if !applied && tool.preselected {
            tool.picks.pop();
        } else {
            tool.picks.clear();
        }
    }
    app.tool = Some(tool);
    true
}

/// The active sketch's point (`false`) or curve (`true`) under the cursor. Other sketches'
/// entities are not this sketch's: they are projected first ([`project_pick`]).
fn active_entity(app: &SolveApp, hits: &[Hit], cmd: &str) -> Option<(String, bool)> {
    let active = app.session.active_sketch?;
    hits.iter().find_map(|h| match h {
        // A node of a drawn 3D curve of this sketch is one of its points (#29210). The viewport
        // names it `{wire}:{index}`; the commands read `{wire}@{index}`. Only a tool that takes
        // a 3D point takes it: for every other tool the node stays the curve under it, as a 2D
        // point does for the tools that take no point.
        Hit::SketchPoint3d { sketch, id, .. } if *sketch == active && takes_drawn_3d_point(cmd) => {
            let (wire, index) = id.rsplit_once(':')?;
            let r = format!("{wire}@{index}");
            let st = crate::open_meshing::session_world(&app.session);
            let sk = &st.sketch(active)?.sketch;
            // A corner added with Include 3D Geometry is a one-point linked wire, which Coincident
            // holds a 3D point to where it is (#29215): the pick is that wire, not the model
            // vertex under it, which the tool would project onto the sketch plane.
            sk.wire_point(&r)
                .map(|_| (r, false))
                .or_else(|| sk.wires.iter().find(|w| w.id == wire && w.link.is_some() && w.pts.len() == 1).map(|w| (w.id.clone(), false)))
        }
        Hit::SketchPoint { sketch, id, .. } if *sketch == active => Some((id.clone(), false)),
        Hit::SketchCurve { sketch, id, .. } if *sketch == active => Some((id.clone(), true)),
        _ => None,
    })
}

/// A constraint tool's pick on another sketch's curve or point (#28355). A projection the active
/// sketch already holds of it is the pick. One not projected yet is kept as its reference
/// (`{sketch, curve}` or `{sketch, point}`, as text): the constraint command projects it, as it
/// does a body's edge, so the projection and the constraint are one undo step. Only a source
/// with a frozen projection is projected here first ([`project_pick`]): that copy may lie
/// elsewhere by now, and whether it still stands for the source shows when it is projected.
fn foreign_pick(app: &mut SolveApp, hits: &[Hit], cmd: &str) -> Option<String> {
    let active = app.session.active_sketch?;
    let r = hits.iter().find_map(|h| match h {
        Hit::SketchCurve { sketch, id, .. } if *sketch != active => Some(json!({"sketch": sketch, "curve": id})),
        Hit::SketchPoint { sketch, id, .. } if *sketch != active => Some(json!({"sketch": sketch, "point": id})),
        _ => None,
    })?;
    if r.get("curve").is_some()
        && let Some((held, _)) = held_include(app, active, &r, cmd)
    {
        return Some(held);
    }
    if r.get("curve").is_some()
        && takes_drawn_3d_line(cmd)
        && crate::open_meshing::session_world(&app.session).sketch(active).is_some_and(|sk| sk.sketch.view.three_d)
    {
        return Some(r.to_string());
    }
    if let Some((held, _)) = held_projection(app, active, &r, false) {
        return Some(held);
    }
    if held_projection(app, active, &r, true).is_some() {
        return project_pick(app, hits).map(|(id, _)| id);
    }
    Some(r.to_string())
}

/// A model vertex or edge, or another sketch's curve, under the cursor, projected into the
/// active sketch so a constraint or dimension can use it: the projected point (`false`) or
/// curve (`true`). The status line tells what was projected (or why it could not be).
fn project_pick(app: &mut SolveApp, hits: &[Hit]) -> Option<(String, bool)> {
    let active = app.session.active_sketch?;
    let (r, what) = hits.iter().find_map(|h| match h {
        Hit::Vertex { body, point } => Some((json!({"vertex": [point.x, point.y, point.z], "body": body}), "vertex")),
        Hit::Edge { body, mid, .. } => Some((json!({"edge": [mid.x, mid.y, mid.z], "body": body}), "edge")),
        Hit::SketchCurve { sketch, id, .. } if *sketch != active => Some((json!({"sketch": sketch, "curve": id}), "curve")),
        Hit::SketchPoint { sketch, id, .. } if *sketch != active => Some((json!({"sketch": sketch, "point": id}), "vertex")),
        _ => None,
    })?;
    // A curve or point of another sketch that this sketch already holds a projection of is
    // picked as that projection (#28355): its copy may be hidden, so the click reaches the
    // source, and projecting it again is refused.
    if let Some(held) = held_projection(app, active, &r, false) {
        return Some(held);
    }
    let v = match app.run("sketch.project", json!({"refs": [r]})) {
        Ok(v) => v,
        Err(error) => {
            // A frozen projection does not follow its source, so the source is projected as it
            // is now; refused as already there, the frozen copy still lies on it and is the pick.
            if error.contains("already projected into this sketch")
                && let Some(held) = held_projection(app, active, &r, true)
            {
                return Some(held);
            }
            // A pick may refuse, but it must not silently do nothing: its source cannot be
            // projected. The dialog paths say why too (`already_linked`).
            app.set_status(error, true);
            return None;
        }
    };
    let link = v["links"].get(0)?;
    let first = |k: &str| link[k].get(0).and_then(Value::as_str).map(str::to_string);
    // A vertex projects to a point, and so does an edge seen end-on.
    let curve = if what == "vertex" { None } else { first("curves") };
    let picked = curve.map(|c| (c, true)).or_else(|| first("points").map(|p| (p, false)));
    if picked.is_some() {
        app.set_status(solidcraft_ui_text::tr_by_id(&format!("sketch.projected_{what}")), false);
    }
    picked
}

/// The projection sketch `active` holds of another sketch's curve or point, named by `r` as
/// `sketch.project` takes it (`{sketch, curve}` or `{sketch, point}`): the projected curve
/// (`true`), or the projected point (`false`) where there is no curve (a point, or a curve
/// seen end-on). `None` for a model reference and for one not projected yet. `frozen` chooses
/// between the projections that follow their source and the frozen ones, which may lie
/// elsewhere by now.
fn held_projection(app: &SolveApp, active: u64, r: &Value, frozen: bool) -> Option<(String, bool)> {
    held_link(app, active, r, solidcraft_engine::sketch::LinkKind::Project, frozen, None)
}

/// The 3D-included wire (or in-plane linked curve) sketch `active` already holds of another
/// sketch's curve `r` (#29799), reused as a wire only when `cmd` accepts that 3D wire and the
/// link is not placement-specific.
pub(crate) fn held_include(app: &SolveApp, active: u64, r: &Value, cmd: &str) -> Option<(String, bool)> {
    r.get("curve")?;
    held_link(app, active, r, solidcraft_engine::sketch::LinkKind::Include, false, Some(cmd))
}

fn held_link(
    app: &SolveApp,
    active: u64,
    r: &Value,
    kind: solidcraft_engine::sketch::LinkKind,
    frozen: bool,
    cmd: Option<&str>,
) -> Option<(String, bool)> {
    use solidcraft_engine::sketch::{LinkKind, LinkSource};
    let source = r.get("sketch")?.as_u64()?;
    let (curve, point) = (r.get("curve").and_then(Value::as_str), r.get("point").and_then(Value::as_str));
    let sk = app.session.doc.sketch(active).ok()?;
    let link = sk.links.iter().find(|l| {
        l.kind == kind
            && l.frozen == frozen
            && (kind != LinkKind::Include || (!l.lost && l.placement.is_none()))
            && match &l.source {
                LinkSource::SketchCurve { sketch, curve: id } => *sketch == source && curve == Some(id.as_str()),
                LinkSource::SketchPoint { sketch, point: id } => *sketch == source && point == Some(id.as_str()),
                _ => false,
            }
    })?;
    if kind == LinkKind::Include
        && sk.view.three_d
        && let Some(wire) = sk.link_wires(&link.id).first().and_then(|i| sk.wires.get(*i))
        && cmd.is_some_and(|c| takes_drawn_3d_curve(c, Some(sk), &wire.id))
    {
        return Some((wire.id.clone(), wire.pts.len() > 1));
    }
    let projected_curve = sk.link_curves(&link.id).first().and_then(|i| sk.curves.get(*i)).map(|c| (c.id.clone(), true));
    let projected_point = || sk.link_points(&link.id).first().and_then(|i| sk.points.get(*i)).map(|p| (p.id.clone(), false));
    projected_curve.filter(|_| curve.is_some()).or_else(projected_point)
}

/// What a constraint command had to say about a call it took, at the top of its reply or in its
/// `result` (#30210).
pub(crate) fn result_note(reply: &Value) -> Option<&str> {
    reply["note"].as_str().or_else(|| reply["result"]["note"].as_str())
}

/// Whether the running tool takes a box or lasso drawn in the sketch: Fix/UnFix, whose picks are
/// any number of points and curves (#11663). The other tools' picks have roles or an order.
pub(crate) fn takes_box(app: &SolveApp) -> bool {
    app.session.active_sketch.is_some() && app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.constraint.fix")
}

/// Fix the points and curves of a box or lasso drawn while Fix/UnFix runs, in one step; when all
/// of them are fixed already they are freed, as a click frees one. Its dimensions and constraint
/// icons can't be fixed and are passed over. The tool goes on.
pub(crate) fn fix_boxed(app: &mut SolveApp, boxed: &[solidcraft_engine::Sel]) {
    use solidcraft_engine::Sel::{SketchCurve, SketchPoint};
    let entities: Vec<&str> = boxed
        .iter()
        .filter_map(|sel| match sel {
            SketchCurve { id, sketch: None } | SketchPoint { id } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    if entities.is_empty() {
        return;
    }
    if let Ok(reply) = app.run("sketch.constraint.fix", json!({ "entities": entities }))
        && let Some(note) = result_note(&reply)
    {
        app.set_status(note, false);
    }
}

fn run_pick(app: &mut SolveApp, t: &Tool) -> bool {
    // An entity id, or a model edge's or vertex's reference.
    let k: Vec<Value> = t.picks.iter().map(|pick| serde_json::from_str(pick).ok().filter(Value::is_object).unwrap_or_else(|| json!(pick))).collect();
    let params = match t.cmd {
        "sketch.constraint.fix" => json!({"entity": k[0]}),
        "sketch.constraint.coincident" => json!({"a": k[0], "b": k[1]}),
        // In pick order: a point and a line either way round, or two lines to centre.
        "sketch.constraint.midpoint" => json!({"a": k[0], "b": k[1]}),
        "sketch.constraint.symmetry" => {
            let params = {
                let state = crate::open_meshing::session_world(&app.session);
                let active = app.session.active_sketch;
                let normal = |id: u64| state.sketch(id).map(|ss| ss.plane.normal());
                // Another sketch's curve went in as its reference: its kind chooses the roles too,
                // when the sketch lies parallel to this one. Seen at an angle its projection may be
                // of another kind (a line square to this sketch projects to a point), so the pick
                // then fits any role, as before.
                solidcraft_engine::sketch_selection::symmetry_args_with(&k, active.and_then(|id| state.sketch(id)).map(|ss| &ss.sketch), &|id| {
                    let (n, m) = (normal(active?)?, normal(id)?);
                    let parallel = solidcraft_kernel::directions_aligned(n.into(), m.into(), 1.0 - 1e-12, true);
                    state.sketch(id).filter(|_| parallel).map(|ss| &ss.sketch)
                })
            };
            let Some(params) = params else {
                app.set_status(tr!(app, "sketch.symmetry_pick"), true);
                return false;
            };
            params
        }
        _ => json!({"a": k[0], "b": k[1]}),
    };
    // What the command had to say ([`result_note`]) comes first.
    let ran = app.run(t.cmd, params);
    if let Ok(v) = &ran {
        // Another sketch's curve or point went in as its reference ([`foreign_pick`]): the
        // status tells what the command projected, as a pick projected by itself does.
        let projected = k.iter().find(|pick| pick.get("sketch").is_some()).map(|pick| if pick.get("curve").is_some() { "curve" } else { "vertex" });
        if let Some(note) = result_note(v) {
            app.set_status(note, false);
        } else if let Some(what) = projected {
            app.set_status(solidcraft_ui_text::tr_by_id(&format!("sketch.projected_{what}")), false);
        }
    }
    ran.is_ok()
}

/// Parallel, Perpendicular, Equal and Collinear constrain two curves, and their commands take no
/// point. So a click on a curve's end point picks the curve under it, not the point, and a body's
/// edge is taken rather than its vertex (#12092). Tangent also takes a curve's end point: that
/// end then lies on the other curve. A body's vertex ends no sketch curve, so Tangent takes the
/// edge there too.
pub(crate) fn curve_operands(cmd: &str, hits: Vec<Hit>) -> Vec<Hit> {
    let points = match cmd {
        "sketch.constraint.collinear" | "sketch.constraint.equal" | "sketch.constraint.parallel" | "sketch.constraint.perpendicular" => false,
        "sketch.constraint.tangent" => true,
        _ => return hits,
    };
    hits.into_iter().filter(|h| !matches!(h, Hit::Vertex { .. }) && (points || !matches!(h, Hit::SketchPoint { .. }))).collect()
}

/// The Dimension tool measures a body's full circle wherever on it the click is: the point where
/// the circle starts and ends is no corner of the body, so there the circle is picked, not a
/// vertex. A vertex another edge ends at stays one.
pub(crate) fn circles_whole(app: &SolveApp, tool: Option<&Tool>, mut hits: Vec<Hit>) -> Vec<Hit> {
    if tool.is_none_or(|t| t.cmd != "sketch.dimension") || !hits.iter().any(|h| matches!(h, Hit::Vertex { .. })) {
        return hits;
    }
    let st = crate::open_meshing::session_world(&app.session);
    // Where the cursor is on each edge under it: the side of the circle that was clicked.
    let on_edges: Vec<(String, usize, cad_values::Vec3)> = hits
        .iter()
        .filter_map(|h| match h {
            Hit::Edge { body, index, point, .. } => Some((body.clone(), *index, *point)),
            _ => None,
        })
        .collect();
    for h in &mut hits {
        let Hit::Vertex { body, point } = h else { continue };
        let Some(b) = st.body(body) else { continue };
        let mesh = b.mesh();
        let mut ending = mesh
            .edges
            .iter()
            .enumerate()
            .filter(|(i, e)| mesh.edge_pickable(*i) && [e.first(), e.last()].into_iter().flatten().any(|p| p.dist(*point) < 1e-6));
        let (Some((index, e)), None) = (ending.next(), ending.next()) else { continue };
        let whole = solidcraft_engine::kernel::edge_circle(&b.body, index).is_some_and(|c| c.angle >= std::f64::consts::TAU - 1e-9);
        if whole {
            let at = on_edges.iter().find(|(b, i, _)| b == body && *i == index).map_or(*point, |(_, _, at)| *at);
            *h = Hit::Edge { body: body.clone(), index, mid: crate::viewport::polyline_mid(e), point: at };
        }
    }
    hits
}

/// Take back a pending spline point before undo or Backspace reaches the sketch.
pub fn undo_spline_point(app: &mut SolveApp) -> bool {
    if let Some(t) = app.tool.as_mut()
        && matches!(t.cmd, "sketch.spline.fit_point" | "sketch.spline.control_point" | "sketch.spline.control_point_5")
        && !t.pts.is_empty()
    {
        t.pts.pop();
        crate::sketch_dims::reset(t);
        return true;
    }
    // A spline placed in a 3D sketch keeps its points in the 3D sketch's own chain.
    crate::sketch3d::undo_spline_point(app)
}

/// Whether a right-click now offers the radius/diameter switch: the Dimension tool on a circle or
/// arc, or a circle or arc being drawn. `Some(true)`: the size shown is a diameter.
pub(crate) fn placing_radial_switch(app: &SolveApp) -> Option<bool> {
    crate::dim_view::placing_radial(app).or_else(|| app.tool.as_ref().and_then(crate::sketch_dims::radial_box))
}

/// Right click / Esc: end the current chain (line) or cancel the tool.
pub fn finish(app: &mut SolveApp) {
    crate::dim_view::cancel();
    if crate::sketch3d::finish(app) {
        return;
    }
    if crate::sketch_line_arc::finish(app) {
        return;
    }
    if app.tool.take_if(|t| t.kind == Kind::Brush3d).is_some() {
        if app.status_is_tool_hint {
            app.status = None;
        }
        return;
    }
    if let Some(mut t) = app.tool.take_if(|t| t.kind == Kind::Ext) {
        if crate::sketch_tools::finish(app, &mut t) {
            app.tool = Some(t);
        }
        return;
    }
    if let Some(t) = app.tool.as_mut()
        && !t.pts.is_empty()
    {
        t.pts.clear();
        t.picks.clear();
        crate::sketch_dims::reset(t);
        return;
    }
    app.tool = None;
}

/// Rubber-band preview of the shape being drawn.
pub(crate) fn paint_preview_curve(
    mut sketch: solidcraft_engine::sketch::Sketch,
    plane: &cad_values::Plane,
    painter: &egui::Painter,
    proj: &Proj,
    stroke: Stroke,
    mode: u8,
) {
    for curve in &mut sketch.curves {
        let line = matches!(curve.kind, solidcraft_engine::sketch::CurveKind::Line { .. });
        curve.centerline = mode == 2 && line;
        curve.infinite = mode == 3 && line;
        curve.construction |= mode != 0 && !curve.centerline;
    }
    let mut budget = solidcraft_engine::render::SamplingBudget::new(4096, 65_536);
    for index in 0..sketch.curves.len() {
        paint_curve(&sketch, index, plane, painter, proj, stroke, &mut budget);
    }
    crate::scenario::publish_count("tool_preview_curves", sketch.curves.len() as f64);
}

/// `phase` is where a dashed path's pattern stands at its first point (see
/// [`crate::viewport::sketch_segments`]).
pub(crate) fn paint_sketch_path(points: &[cad_values::Vec3], mode: u8, phase: f64, painter: &egui::Painter, proj: &Proj, stroke: Stroke) {
    if mode == 0 {
        let screen: Vec<_> = points.iter().filter_map(|point| proj.to_screen(*point)).collect();
        if screen.len() >= 2 {
            painter.add(egui::Shape::line(screen, stroke));
        }
        return;
    }
    let unit = crate::viewport::dash_unit(proj.cam.half_height());
    for (a, b) in crate::viewport::sketch_segments(points, mode, unit, phase) {
        if let (Some(a), Some(b)) = (proj.to_screen(a), proj.to_screen(b)) {
            painter.line_segment([a, b], stroke);
        }
    }
}

pub(crate) fn paint_curve(
    sketch: &solidcraft_engine::sketch::Sketch,
    index: usize,
    plane: &cad_values::Plane,
    painter: &egui::Painter,
    proj: &Proj,
    stroke: Stroke,
    budget: &mut solidcraft_engine::render::SamplingBudget,
) {
    paint_curve_placed(sketch, index, plane, painter, proj, stroke, budget, None);
}

/// [`paint_curve`], with each piece moved by `placed` first (the Insert SVG/DXF window's
/// placement, drawn without importing the drawing again).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_curve_placed(
    sketch: &solidcraft_engine::sketch::Sketch,
    index: usize,
    plane: &cad_values::Plane,
    painter: &egui::Painter,
    proj: &Proj,
    stroke: Stroke,
    budget: &mut solidcraft_engine::render::SamplingBudget,
    placed: Option<&dyn Fn(cad_values::Seg2) -> cad_values::Seg2>,
) {
    for part in crate::sketch_display::curve_with_budget_placed(sketch, index, plane, proj, painter.ctx().pixels_per_point(), budget, placed).parts {
        let (mode, phase) = crate::sketch_display::stroke_pattern(sketch, index, plane, &part);
        paint_sketch_path(&part, mode, phase, painter, proj, stroke);
    }
}

/// Temporary analytic geometry uses the same exact span extraction as committed curves.
/// It never solves constraints or modifies the document.
pub(crate) fn preview_curve(
    t: &Tool,
    hover: Vec2,
    sweep: Option<f64>,
    rho: Option<f64>,
    slot_width: Option<f64>,
) -> Option<solidcraft_engine::sketch::Sketch> {
    use solidcraft_engine::sketch::{CurveKind, Sketch};
    if !hover.is_finite() || t.pts.len() >= solidcraft_engine::sketch::MAX_SPLINE_POINTS || t.pts.iter().any(|p| !p.0.is_finite()) {
        return None;
    }
    let mut sk = Sketch::new();
    let pts: Vec<_> = t.pts.iter().map(|p| p.0).collect();
    match (t.cmd, pts.as_slice()) {
        ("sketch.circle.center" | "sketch.polygon.inscribed" | "sketch.polygon.circumscribed", [c]) => {
            sk.add_circle(*c, c.dist(hover), None, None).ok()?;
        }
        ("sketch.circle.two_point", [a]) => {
            sk.add_circle((*a + hover) * 0.5, a.dist(hover) * 0.5, None, None).ok()?;
        }
        // The first click is the middle: the line runs from the cursor's mirror image through
        // it to the cursor (#1358), not from the middle to the cursor.
        ("sketch.line.midpoint", [m]) => {
            if m.dist(hover) <= 1e-9 {
                return None;
            }
            sk.add_line(*m * 2.0 - hover, hover, None, None, None).ok()?;
        }
        ("sketch.circle.three_point" | "sketch.arc.three_point", [a, b]) => {
            let centre = preview_circumcentre(*a, *b, hover)?;
            if t.cmd == "sketch.circle.three_point" {
                sk.add_circle(centre, centre.dist(*a), None, None).ok()?;
            } else {
                let angle = |p: Vec2| (p - centre).angle();
                let span = |p: Vec2| (angle(p) - angle(*a)).rem_euclid(std::f64::consts::TAU);
                let ccw = span(hover) < span(*b);
                sk.add_arc(centre, if ccw { *a } else { *b }, if ccw { *b } else { *a }, [None; 3], None).ok()?;
                if let Some(curve) = sk.curves.first_mut() {
                    curve.reversed = !ccw;
                }
            }
        }
        ("sketch.arc.center_point", [c, a]) => {
            let start = (*a - *c).angle();
            let sweep = sweep.unwrap_or_else(|| center_arc_sweep(t, hover));
            if !sweep.is_finite() || sweep.abs() <= 1e-9 || sweep.abs() >= std::f64::consts::TAU {
                return None;
            }
            let b = *c + Vec2::from_angle(start + sweep) * c.dist(*a);
            sk.add_arc(*c, if sweep > 0.0 { *a } else { b }, if sweep > 0.0 { b } else { *a }, [None; 3], None).ok()?;
            if let Some(curve) = sk.curves.first_mut() {
                curve.reversed = sweep < 0.0;
            }
        }
        ("sketch.slot.center_to_center" | "sketch.slot.overall" | "sketch.slot.center_point", [a, b]) => {
            let dir = (*b - *a).normalized()?;
            // Typed widths can be smaller than the final click's pointer minimum.
            let width = slot_width.unwrap_or_else(|| (2.0 * dir.cross(hover - *a).abs()).max(1e-3));
            if !width.is_finite() || width <= 1e-9 {
                return None;
            }
            let radius = width * 0.5;
            let (c0, c1) = match t.cmd {
                "sketch.slot.overall" if a.dist(*b) > width => (*a + dir * radius, *b - dir * radius),
                "sketch.slot.overall" => return None,
                "sketch.slot.center_point" => (*a * 2.0 - *b, *b),
                _ => (*a, *b),
            };
            let n = dir.perp() * radius;
            sk.add_line(c0 - n, c1 - n, None, None, None).ok()?;
            sk.add_arc(c1, c1 - n, c1 + n, [None; 3], None).ok()?;
            sk.add_line(c1 + n, c0 + n, None, None, None).ok()?;
            sk.add_arc(c0, c0 + n, c0 - n, [None; 3], None).ok()?;
            // Overall Slot spans its construction centre line between the outer ends (#35713);
            // the other straight slots span between the arc centres (#7908).
            let (ax0, ax1) = if t.cmd == "sketch.slot.overall" { (*a, *b) } else { (c0, c1) };
            let axis = sk.add_line(ax0, ax1, None, None, None).ok()?;
            sk.curves.get_mut(axis)?.construction = true;
            sk.add_point((c0 + c1) * 0.5, None).ok()?;
            if t.cmd == "sketch.slot.overall" {
                sk.add_point(*a, None).ok()?;
                sk.add_point(*b, None).ok()?;
            }
        }
        ("sketch.slot.arc_center" | "sketch.slot.arc_three_point", [a, b, c]) => {
            let (centre, start, end, radius, width) = if t.cmd == "sketch.slot.arc_center" {
                (*a, *b, *c, a.dist(*b), (2.0 * (hover.dist(*a) - a.dist(*b)).abs()).max(1e-3))
            } else {
                let centre = preview_circumcentre(*a, *c, *b)?;
                let span = |p: Vec2| ((p - centre).angle() - (*a - centre).angle()).rem_euclid(std::f64::consts::TAU);
                let (start, end) = if span(*b) < span(*c) { (*a, *c) } else { (*c, *a) };
                (centre, start, end, centre.dist(*a), (2.0 * hover.dist(*c)).max(1e-3))
            };
            let width = slot_width.unwrap_or(width);
            let t0 = (start - centre).angle();
            let sweep = ((end - centre).angle() - t0).rem_euclid(std::f64::consts::TAU);
            let half = width * 0.5;
            if !radius.is_finite()
                || !half.is_finite()
                || half >= radius
                || end.dist(centre) < 1e-9
                || !(sweep > 1e-6 && sweep < std::f64::consts::TAU - 1e-6)
            {
                return None;
            }
            let at = |angle: f64, r: f64| centre + Vec2::from_angle(angle) * r;
            let t1 = t0 + sweep;
            sk.add_arc(centre, at(t0, radius + half), at(t1, radius + half), [None; 3], None).ok()?;
            sk.add_arc(centre, at(t0, radius - half), at(t1, radius - half), [None; 3], None).ok()?;
            sk.add_arc(at(t1, radius), at(t1, radius + half), at(t1, radius - half), [None; 3], None).ok()?;
            sk.add_arc(at(t0, radius), at(t0, radius - half), at(t0, radius + half), [None; 3], None).ok()?;
            let guide = sk.add_arc(centre, at(t0, radius), at(t1, radius), [None; 3], None).ok()?;
            sk.curves.get_mut(guide)?.construction = true;
            // The middle, halfway along the centre arc, and its construction chords (#7908).
            let mid = at(t0 + sweep * 0.5, radius);
            for end in [at(t0, radius), at(t1, radius)] {
                let chord = sk.add_line(mid, end, None, None, None).ok()?;
                sk.curves.get_mut(chord)?.construction = true;
            }
        }
        ("sketch.ellipse", [c, m]) => {
            let u = (*m - *c).normalized()?;
            let d = hover - *c;
            let k = 1.0 - (d.dot(u) / c.dist(*m)).det_powi(2);
            if !k.is_finite() || k <= 1e-12 {
                return None;
            }
            let r = d.cross(u).abs() / k.sqrt();
            let c = sk.add_point(*c, None).ok()?;
            let m = sk.add_point(*m, None).ok()?;
            sk.add_curve(CurveKind::Ellipse { c, m, r }, None).ok()?;
        }
        ("sketch.conic", [a, b]) => {
            // Positioning the apex (the third click): the live conic through the cursor at the
            // typed `rho` (or the default parabola's 0.5), so the curve it is about to become is
            // on screen while it is being placed, and a typed `rho` reshapes it before the
            // click. Without this the tool showed only the straight start-to-end, end-to-cursor
            // rubber band every tool draws while it has points still to place.
            let rho = rho.filter(|r| r.is_finite() && *r > 1e-6 && *r < 1.0 - 1e-6).unwrap_or(0.5);
            let a = sk.add_point(*a, None).ok()?;
            let b = sk.add_point(*b, None).ok()?;
            let apex = sk.add_point(hover, None).ok()?;
            sk.add_curve(CurveKind::Conic { a, b, apex, rho }, None).ok()?;
        }
        ("sketch.spline.fit_point" | "sketch.spline.control_point" | "sketch.spline.control_point_5", points) if !points.is_empty() => {
            let periodic = t.cmd == "sketch.spline.fit_point" && points.len() >= 3 && points.first() == Some(&hover);
            let mut indices = points.iter().map(|p| sk.add_point(*p, None).ok()).collect::<Option<Vec<_>>>()?;
            if periodic {
                indices.push(*indices.first()?);
            } else if points.last() != Some(&hover) {
                indices.push(sk.add_point(hover, None).ok()?);
            }
            sk.add_curve(
                CurveKind::Spline {
                    pts: indices,
                    control: t.cmd != "sketch.spline.fit_point",
                    degree: match t.cmd {
                        "sketch.spline.control_point_5" => 5,
                        "sketch.spline.control_point" => t.spline_degree,
                        _ => 3,
                    },
                    periodic,
                    nurbs: None,
                    handles: Vec::new(),
                },
                None,
            )
            .ok()?;
        }
        // The 3-Point Rectangle's second step previews the whole rectangle about to be made:
        // the corners a click at the shown point would commit (#29733).
        ("sketch.rectangle.three_point", [a, b]) => {
            if a.dist(*b) <= 1e-9 || b.dist(hover) <= 1e-9 {
                return None;
            }
            let corners = solidcraft_engine::kernel::affine::rectangle_three_point(
                [a.x, a.y],
                [b.x, b.y],
                [hover.x, hover.y],
                crate::sketch_dims::square_rectangle(t),
            )?;
            let corners = corners.map(Vec2::from);
            for i in 0..4 {
                sk.add_line(corners[i], corners[(i + 1) % 4], None, None, None).ok()?;
            }
        }
        _ => return None,
    }
    Some(sk)
}

pub(crate) fn preview_circumcentre(a: Vec2, b: Vec2, c: Vec2) -> Option<Vec2> {
    solidcraft_kernel::planar::circumcentre(a.into(), b.into(), c.into()).map(Vec2::from)
}

/// The polygon's actual straight edges, in the same orientation as the eventual command.
/// Keep preview work bounded even while a side-count expression is being edited.
pub(crate) fn polygon_outline(t: &Tool, hover: Vec2, sides: f64) -> Option<Vec<Vec2>> {
    if !hover.is_finite() || !(3.0..=200.0).contains(&sides) || sides.fract() != 0.0 || t.pts.len() != 1 {
        return None;
    }
    let a = t.pts.first()?.0;
    let n = sides as usize;
    let half = std::f64::consts::PI / sides;
    let distance = a.dist(hover);
    if !a.is_finite() || !distance.is_finite() || distance <= 1e-9 {
        return None;
    }
    let (centre, radius, start) = match t.cmd {
        "sketch.polygon.inscribed" => (a, distance, (hover - a).angle()),
        "sketch.polygon.circumscribed" => (a, distance / half.det_cos(), (hover - a).angle() + half),
        "sketch.polygon.edge" => {
            let radius = distance / (2.0 * half.det_sin());
            let centre = (a + hover) * 0.5 + (hover - a).normalized()?.perp() * (radius * half.det_cos());
            (centre, radius, (a - centre).angle())
        }
        _ => return None,
    };
    let mut corners: Vec<_> = (0..n).map(|i| centre + Vec2::from_angle(start + std::f64::consts::TAU * i as f64 / sides) * radius).collect();
    if corners.iter().any(|p| !p.is_finite()) {
        return None;
    }
    corners.push(*corners.first()?);
    Some(corners)
}

/// The pointer ring is left out where it would touch a dimension's value being placed: drawn
/// after the value, it would sit on the number (#14231). Its largest radius and half its stroke
/// count, so a ring centred just outside the value is left out too.
pub(crate) fn pointer_ring_shown(t: &Tool, at: Pos2) -> bool {
    const REACH: f32 = 6.0 + 1.5 / 2.0;
    !(t.kind == Kind::Dimension && crate::dim_view::draft_text().is_some_and(|r| r.expand(REACH).contains(at)))
}

/// Highlight an affected sketch curve with the viewport's normal selection style.
pub(crate) fn highlight_curve(
    app: &SolveApp,
    sk: &solidcraft_engine::sketch::Sketch,
    ci: usize,
    plane: &cad_values::Plane,
    painter: &egui::Painter,
    proj: &Proj,
    budget: &mut solidcraft_engine::render::SamplingBudget,
) {
    let tk = solidcraft_theme::Tokens::view();
    paint_curve(sk, ci, plane, painter, proj, Stroke::new(crate::prefs::sketch_highlight_width(&app.preferences, 3.5), tk.sel_edge), budget);
}

/// Highlight an affected sketch point or center with the viewport's normal selection style.
pub(crate) fn highlight_point(painter: &egui::Painter, sp: Pos2) {
    let tk = solidcraft_theme::Tokens::view();
    painter.circle_filled(sp, 4.0, tk.sel_vertex);
    painter.circle_stroke(sp, 6.0, Stroke::new(2.0, tk.sel_edge));
}

/// Screen position of a picked external model vertex/edge or external sketch point, for drawing
/// the pending picked-point highlight ring.
pub(crate) fn external_pick_screen_pos(app: &SolveApp, v: &Value, proj: &Proj) -> Option<Pos2> {
    if let Some(pt) = v.get("vertex").or_else(|| v.get("edge")).and_then(Value::as_array) {
        let (x, y, z) = (pt.first()?.as_f64()?, pt.get(1)?.as_f64()?, pt.get(2)?.as_f64()?);
        return proj.to_screen(cad_values::Vec3::new(x, y, z));
    }
    let sid = v.get("sketch").and_then(Value::as_u64)?;
    let pid = v.get("point").and_then(Value::as_str)?;
    let st = crate::open_meshing::session_world(&app.session);
    let ext = st.sketch(sid)?;
    let p = ext.sketch.resolve_point(pid).and_then(|i| ext.sketch.point(i))?;
    proj.to_screen(ext.plane.to_world(p))
}

/// Which way the Horizontal (`Some(true)`) or Vertical (`Some(false)`) tool aligns; `None` for any
/// other tool, the combined Horizontal/Vertical among them, which picks the nearer way itself.
pub(crate) fn axis_of_tool(cmd: &str) -> Option<bool> {
    match cmd {
        "sketch.constraint.horizontal" => Some(true),
        "sketch.constraint.vertical" => Some(false),
        _ => None,
    }
}

/// The screen ends of the guide through `anchor` (sketch coordinates) along the sketch's X axis
/// (`horizontal`) or Y axis, reaching past both sides of `view`: `None` when the direction is
/// seen end on or the anchor is off the screen side of the camera.
pub(crate) fn axis_guide_ends(anchor: Vec2, horizontal: bool, to: impl Fn(Vec2) -> Option<Pos2>, view: egui::Rect) -> Option<[Pos2; 2]> {
    let step = if horizontal { Vec2::new(1.0, 0.0) } else { Vec2::new(0.0, 1.0) };
    let a = to(anchor)?;
    // Both ways from the anchor, so a point behind the camera on one side still gives the line.
    let along = to(anchor + step).map(|b| b - a).or_else(|| to(anchor - step).map(|b| a - b))?;
    let length = along.length();
    if !a.is_finite() || !length.is_finite() || length < 1e-3 {
        return None;
    }
    let reach = 2.0 * (view.width() + view.height() + (a - view.center()).length());
    let dir = along / length;
    Some([a - dir * reach, a + dir * reach])
}

/// The thin dashed guide the Horizontal and Vertical tools show along their direction.
fn paint_axis_guide(anchor: Vec2, horizontal: bool, plane: &cad_values::Plane, painter: &egui::Painter, proj: &Proj, stroke: Stroke) {
    let Some(ends) = axis_guide_ends(anchor, horizontal, |p| proj.to_screen(plane.to_world(p)), proj.rect) else { return };
    painter.extend(crate::ui_kit::dashed_line(&ends, painter.clip_rect(), stroke, 6.0, 4.0));
    // Where it crosses the view, for checks: flat for a horizontal guide in a top view.
    crate::scenario::publish_rect("viewport:axis_guide", egui::Rect::from_two_pos(ends[0], ends[1]).intersect(proj.rect));
}

/// What a pick held by a constraint or dimension tool is, as the view shows it. Read in one place,
/// so the highlight and the pick's number (#28169) cannot disagree about a pick.
enum HeldPick {
    /// A curve of the sketch.
    Curve(usize),
    /// A place on screen: a point of the sketch, a line's middle, a body's vertex or its edge where
    /// it was picked, or another sketch's point.
    At(Pos2),
    /// A whole axis: a world axis (`{"axis":"X"}`) or the sketch's own `x` or `y`; or the line
    /// where a plane (`{"plane":"XZ"}`) cuts the sketch.
    Axis { origin: cad_values::Vec3, dir: cad_values::Vec3 },
}

fn held_pick(app: &SolveApp, t: &Tool, sk: &solidcraft_engine::sketch::Sketch, plane: &cad_values::Plane, proj: &Proj, id: &str) -> Option<HeldPick> {
    if let Some(ci) = sk.curve_index(id) {
        return Some(HeldPick::Curve(ci));
    }
    if let Some(p) = sk.resolve_point(id).and_then(|pi| sk.point(pi)) {
        return proj.to_screen(plane.to_world(p)).map(HeldPick::At);
    }
    // The sketch's own axis: `x` or `y` names it only when no curve or point of the sketch does.
    let own = match id {
        "x" => Some(Vec2::X),
        "y" => Some(Vec2::Y),
        _ => None,
    };
    if let Some(along) = own {
        let origin = plane.to_world(Vec2::ZERO);
        return Some(HeldPick::Axis { origin, dir: plane.to_world(along) - origin });
    }
    let v = serde_json::from_str::<Value>(id).ok()?;
    match v.get("midpoint") {
        Some(Value::String(line)) => {
            // An infinite line's middle is one too, as where it was picked.
            let solidcraft_engine::sketch::Shape::Line { a, b } = sk.shape(sk.curve_index(line)?)? else { return None };
            return proj.to_screen(plane.to_world((a + b) * 0.5)).map(HeldPick::At);
        }
        // A body's edge, picked at its middle.
        Some(edge) => return external_pick_screen_pos(app, edge, proj).map(HeldPick::At),
        None => {}
    }
    if let Some(name) = v.get("plane").and_then(Value::as_str) {
        // By its id or its name, as `Sel::pick_key` writes it.
        let cut = crate::dialogs::plane_of_pick(&app.session, name, name.parse().ok())?;
        let (origin, dir) = solidcraft_kernel::datum::planes_meet(plane, &cut).ok()?;
        return Some(HeldPick::Axis { origin, dir });
    }
    let world = |dir| Some(HeldPick::Axis { origin: cad_values::Vec3::ZERO, dir });
    match v.get("axis").and_then(Value::as_str) {
        Some("X") => world(cad_values::Vec3::X),
        Some("Y") => world(cad_values::Vec3::Y),
        Some("Z") => world(cad_values::Vec3::Z),
        Some(_) => None,
        // A body's round edge is marked on the side that was clicked: it is measured to.
        None => crate::dim_view::picked_at(id)
            .filter(|_| t.kind == Kind::Dimension)
            .and_then(|p| proj.to_screen(plane.to_world(p)))
            .or_else(|| external_pick_screen_pos(app, &v, proj))
            .map(HeldPick::At),
    }
}

/// A point held in `point_picks`, as [`held_pick`] reads it: a point's id, or a reference's JSON.
fn point_pick_id(point: &Value) -> String {
    point.as_str().map_or_else(|| point.to_string(), str::to_string)
}

/// Where the number of the pick at `at` goes: under the pick, as the Measure tool has it, else
/// over it, else to its right or left: the first of them that is not `taken` and lies wholly in
/// `view`. Nowhere when none is. A place is the size of the chip [`pick_number`] paints for a
/// number of that many `digits`.
///
/// [`pick_number`]: crate::icons::markers::pick_number
pub(crate) fn chip_spot(at: Pos2, digits: usize, view: egui::Rect, taken: &dyn Fn(egui::Rect) -> bool) -> Option<egui::Rect> {
    let width = 8.0 + 8.0 * digits as f32;
    let beside = 12.0 + width * 0.5;
    [(0.0, 16.0), (0.0, -16.0), (beside, 0.0), (-beside, 0.0)]
        .into_iter()
        .map(|(dx, dy)| egui::Rect::from_center_size(at + egui::vec2(dx, dy), egui::vec2(width, 20.0)))
        .find(|spot| view.contains_rect(*spot) && !taken(*spot))
}

/// Number the picks a constraint tool is holding, in the order they were made (#28169): the
/// highlight says what is picked, the number says which pick it is. Each is the chip the Measure
/// tool numbers its items with. Called after the constraint glyphs are painted, which would
/// otherwise cover a number, and after the picks a lost curve took with it are dropped. The numbers
/// go when the picks do, on placing or cancelling. A dimension's picks are not numbered, nor yet a
/// set holding a pick [`held_pick`] does not place: another sketch's curve, a drawn 3D line or its
/// node, a feature's axis, a plane or face.
pub(crate) fn number_picks(app: &SolveApp, t: &Tool, painter: &egui::Painter, proj: &Proj) {
    if t.kind == Kind::Dimension || !is_constraint_pick_tool(t) {
        return;
    }
    let Some(sid) = app.session.active_sketch else { return };
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = st.sketch(sid) else { return };
    let at = |id: &str| match held_pick(app, t, &ss.sketch, &ss.plane, proj, id)? {
        HeldPick::Curve(ci) => proj.to_screen(ss.plane.to_world(crate::sketch_tools::curve_middle(&ss.sketch, ci)?)),
        HeldPick::At(sp) => Some(sp),
        // On the axis, a quarter of the view's height along it from its origin: clear of the
        // origin point, which is a pick of its own.
        HeldPick::Axis { origin, dir } => proj.to_screen(origin + dir * (app.cam.half_height() * 0.5)),
    };
    // A number keeps off the constraint glyphs (a glyph sits to one side of its curve's middle,
    // which is "under" for a curve drawn left to right) and off the numbers before it (two
    // crossing lines have one middle, and two picks may be closer than a number is tall).
    let mut chips: Vec<egui::Rect> = Vec::new();
    // Horizontal and Vertical hold their point in `point_picks`; the others hold theirs in `picks`.
    let points: Vec<String> = t.point_picks.iter().map(point_pick_id).collect();
    for (n, id) in (1usize..).zip(t.picks.iter().chain(&points)) {
        let taken = |spot: egui::Rect| !crate::sketch_tools::clear_of_glyphs(spot) || chips.iter().any(|chip| chip.intersects(spot));
        // All of them or none: a pick the view has no place to number would leave a 2 on screen
        // with no 1, which misreads worse than no numbers at all.
        let Some(spot) = at(id).and_then(|pick| chip_spot(pick, n.to_string().len(), proj.rect, &taken)) else { return };
        chips.push(spot);
    }
    let tk = solidcraft_theme::Tokens::get();
    for (n, spot) in (1..).zip(chips) {
        let rect = crate::icons::markers::pick_number(painter, &tk, spot.center(), &n.to_string());
        crate::scenario::publish_rect(&format!("viewport:constraint_pick:{n}"), rect);
    }
}

pub fn preview(app: &SolveApp, t: &Tool, painter: &egui::Painter, proj: &Proj) {
    if t.kind == Kind::Brush3d {
        t.brush.paint(painter);
        return;
    }
    if crate::sketch3d::preview(app, t, painter, proj) {
        return;
    }
    if t.kind == Kind::Ext {
        return crate::sketch_tools::preview(app, t, painter, proj);
    }
    let Some(sid) = app.session.active_sketch else { return };
    // While a dimension's value is typed, the picks are lit where that value puts them, as the
    // sketch is drawn (#31937).
    let st = crate::dim_view::preview_world(app).unwrap_or_else(|| crate::open_meshing::session_world(&app.session));
    let Some(ss) = st.sketch(sid) else { return };
    let to = |p: Vec2| proj.to_screen(ss.plane.to_world(p));
    // Drawn straight onto the view: its side's colours (#4146).
    let tk = solidcraft_theme::Tokens::view();
    let stroke = Stroke::new(1.5, tk.sketch_accent);
    // What is being drawn is as thick as the sketch's curves (#12374).
    let drawn = Stroke::new(crate::prefs::sketch_line_width(&app.preferences, 1.5), tk.sketch_accent);
    if let Some((hp, snap)) = &t.hover
        && let Some(sp) = to(*hp)
    {
        if !is_constraint_pick_tool(t) && pointer_ring_shown(t, sp) {
            let cursor_stroke = if crate::sketch_tools::reference_snap_at(*hp) { Stroke::new(stroke.width, tk.sketch_projected) } else { stroke };
            painter.circle_stroke(sp, if snap.is_some() { 6.0 } else { 3.0 }, cursor_stroke);
        }
        if snap.as_deref() == Some("Midpoint") && t.kind == Kind::HorizontalVertical {
            painter.circle_stroke(sp, 8.0, Stroke::new(2.0, tk.accent));
        }
        // The design's coordinates: not when hidden in Preferences, nor while a value is typed and the sketch is drawn at it.
        if app.preferences.sketch_cursor_coordinates
            && (t.kind == Kind::Dimension || !is_constraint_pick_tool(t))
            && crate::dim_view::preview_world(app).is_none()
        {
            let start = crate::tool_cursor::readout_at(painter, proj.rect, sp);
            let readout = crate::sketch_cursor_readout::paint(painter, start, crate::sketch_cursor_readout::text(app, *hp));
            crate::scenario::publish_rect("viewport:readout", readout);
        }
    }
    if matches!(t.kind, Kind::Pick(_) | Kind::Dimension) {
        let mut display_budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
        let curve_stroke = Stroke::new(crate::prefs::sketch_highlight_width(&app.preferences, 3.5), tk.sel_edge);
        for id in &t.picks {
            // A 3D wire and a point on one live in space, not on the sketch plane: drawn here
            // only, so the pick numbers (which do not place them) stay as they are.
            if let Some(w) = ss.sketch.wire_index(id).and_then(|i| ss.sketch.wires.get(i)) {
                paint_sketch_path(&w.pts, 0, 0.0, painter, proj, curve_stroke);
                continue;
            }
            if let Some(sp) = ss.sketch.wire_point(id).and_then(|p| ss.sketch.wire_point_at(&p)).and_then(|p| proj.to_screen(p)) {
                highlight_point(painter, sp);
                continue;
            }
            match held_pick(app, t, &ss.sketch, &ss.plane, proj, id) {
                Some(HeldPick::Curve(ci)) => highlight_curve(app, &ss.sketch, ci, &ss.plane, painter, proj, &mut display_budget),
                Some(HeldPick::At(sp)) => highlight_point(painter, sp),
                Some(HeldPick::Axis { origin, dir }) => {
                    let span = app.cam.half_height() * 2.0;
                    paint_sketch_path(&[origin - dir * span, origin + dir * span], 0, 0.0, painter, proj, curve_stroke);
                }
                None => {}
            }
        }
    }
    if matches!(t.kind, Kind::HorizontalVertical | Kind::Dimension) {
        for target in &t.point_picks {
            // The Dimension tool holds a line's middle as `mid:<line>`.
            let id = match target.as_str().and_then(|id| id.strip_prefix("mid:")) {
                Some(line) => json!({ "midpoint": line }).to_string(),
                None => point_pick_id(target),
            };
            if let Some(HeldPick::At(sp)) = held_pick(app, t, &ss.sketch, &ss.plane, proj, &id) {
                highlight_point(painter, sp);
            }
        }
    }
    // Horizontal or Vertical: one thin dashed guide along that direction through the cursor for as
    // long as the tool is on, after the first pick too (the picked point has its own ring).
    if let Some(horizontal) = axis_of_tool(t.cmd)
        && let Some((cursor, _)) = &t.hover
    {
        paint_axis_guide(*cursor, horizontal, &ss.plane, painter, proj, Stroke::new(1.0, tk.sketch_accent.gamma_multiply(0.7)));
    }
    let Some(hover) = t.hover.as_ref() else { return };
    let h = crate::sketch_dims::shown(app, t, hover);
    if let Some(corners) = polygon_outline(t, h, crate::sketch_dims::locked_value(app, t, "Sides").unwrap_or(6.0)) {
        let outline: Vec<_> = corners.iter().map(|c| ss.plane.to_world(*c)).collect();
        paint_sketch_path(&outline, crate::sketch_palette::mode(app), 0.0, painter, proj, drawn);
        crate::scenario::publish_count("polygon_preview_edges", (corners.len() - 1) as f64);
        if t.cmd == "sketch.polygon.edge" {
            return;
        }
    }

    if let Some(curve) = preview_curve(
        t,
        h,
        crate::sketch_dims::locked_value(app, t, "Sweep"),
        crate::sketch_dims::locked_value(app, t, "Rho"),
        crate::sketch_dims::locked_value(app, t, "Width"),
    ) {
        paint_preview_curve(curve, &ss.plane, painter, proj, drawn, crate::sketch_palette::mode(app));
        return;
    }
    let pts: Vec<Vec2> = t.pts.iter().map(|p| p.0).collect();
    let line = |a: Vec2, b: Vec2| {
        paint_sketch_path(&[ss.plane.to_world(a), ss.plane.to_world(b)], crate::sketch_palette::mode(app), 0.0, painter, proj, drawn);
    };
    match (t.cmd, pts.as_slice()) {
        ("sketch.line", [.., last]) => {
            line(*last, h);
        }
        ("sketch.rectangle.two_point", [a]) => {
            let (b, c) = (Vec2::new(h.x, a.y), Vec2::new(a.x, h.y));
            line(*a, b);
            line(b, h);
            line(h, c);
            line(c, *a);
        }
        ("sketch.rectangle.rounded", [a]) => {
            let r = crate::sketch_dims::rounded_radius(app, t, *a, h);
            let outline: Vec<_> = rounded_outline(*a, h, r).into_iter().map(|q| ss.plane.to_world(q)).collect();
            paint_sketch_path(&outline, crate::sketch_palette::mode(app), 0.0, painter, proj, drawn);
        }
        ("sketch.rectangle.three_point", [a, b]) if crate::sketch_dims::square_rectangle(t) => {
            if let Some(corners) = solidcraft_engine::kernel::affine::rectangle_three_point([a.x, a.y], [b.x, b.y], [h.x, h.y], true) {
                let corners = corners.map(|[x, y]| Vec2::new(x, y));
                for (start, end) in corners.iter().zip(corners.iter().cycle().skip(1)).take(4) {
                    line(*start, *end);
                }
            }
        }
        ("sketch.rectangle.edge_center", [a]) => {
            let e = edge_end(*a, &(h, t.hover.as_ref().and_then(|x| x.1.clone())));
            line(*a * 2.0 - e, e);
        }
        ("sketch.rectangle.edge_center", [a, b]) => {
            let e = edge_end(*a, &(*b, t.pts.get(1).and_then(|x| x.1.clone())));
            if let Some(k) = edge_center_outline(*a, e, h) {
                for i in 0..4 {
                    line(k[i], k[(i + 1) % 4]);
                }
            }
        }
        ("sketch.rectangle.center", [c]) => {
            let d = h - *c;
            let k =
                [Vec2::new(c.x - d.x, c.y - d.y), Vec2::new(c.x + d.x, c.y - d.y), Vec2::new(c.x + d.x, c.y + d.y), Vec2::new(c.x - d.x, c.y + d.y)];
            for i in 0..4 {
                line(k[i], k[(i + 1) % 4]);
            }
        }
        (_, [a]) => line(*a, h),
        (_, [a, b]) => {
            line(*a, *b);
            line(*b, h);
        }
        _ => {}
    }
}

/// The end of the anchored edge for the second click `p`: within a couple of degrees of a sketch
/// axis it is nudged onto it (as for a line), unless it snapped to existing geometry.
pub(crate) fn edge_end(a: Vec2, p: &(Vec2, Option<String>)) -> Vec2 {
    let v = p.0 - a;
    if p.1.is_some() || v.len() < 1e-12 {
        return p.0;
    }
    a + Vec2::from_angle(crate::sketch_dims::snap_axis(v.angle())) * v.len()
}

/// The corners of the edge-centre rectangle whose edge is centred at `a` and ends at `e`, with
/// its width taken from the cursor `c` (the geometry of the `sketch.rectangle.edge_center`
/// command). None until the edge has a direction.
fn edge_center_outline(a: Vec2, e: Vec2, c: Vec2) -> Option<[Vec2; 4]> {
    let d = (e - a).normalized()?;
    let n = d.perp();
    let w = (c - a).dot(n);
    let (c0, c1) = (a * 2.0 - e, e);
    Some([c0, c1, c1 + n * w, c0 + n * w])
}

/// The closed outline of the rectangle with corners `a`, `b` and corner radius `r` (clamped to
/// fit), as points for a preview: counter-clockwise, arcs sampled, first point repeated last.
pub(crate) fn rounded_outline(a: Vec2, b: Vec2, r: f64) -> Vec<Vec2> {
    let (lo, hi) = (Vec2::new(a.x.min(b.x), a.y.min(b.y)), Vec2::new(a.x.max(b.x), a.y.max(b.y)));
    let r = if r.is_finite() { r.clamp(0.0, 0.5 * (hi.x - lo.x).min(hi.y - lo.y)) } else { 0.0 };
    let q = std::f64::consts::FRAC_PI_2;
    // Corner centres and the angle each arc starts at, CCW from the bottom-right corner.
    let corners = [
        (Vec2::new(hi.x - r, lo.y + r), -q),
        (Vec2::new(hi.x - r, hi.y - r), 0.0),
        (Vec2::new(lo.x + r, hi.y - r), q),
        (Vec2::new(lo.x + r, lo.y + r), 2.0 * q),
    ];
    let mut pts = Vec::with_capacity(4 * 9 + 1);
    for (c, a0) in corners {
        for i in 0..=8 {
            pts.push(c + Vec2::from_angle(a0 + q * f64::from(i) / 8.0) * r);
        }
    }
    if let Some(first) = pts.first().copied() {
        pts.push(first);
    }
    pts
}

#[cfg(test)]
mod constraint_cursor_tests {
    use super::*;
    use crate::scenario::Harness;
    use cad_values::Vec3;

    #[test]
    fn constraint_cursor_icon_follows_tool_and_dynamic_hv() {
        let mut h = Harness::new();
        h.run(&json!([
            {"call": "engine.execute", "params": {"command": "sketch.create", "params": {"plane": "XY"}}},
            // l1: horizontal-ish (0,0)-(30,2); l2: vertical-ish (-20,0)-(-18,30).
            {"call": "engine.execute", "params": {"command": "sketch.line", "params": {"points": [[0, 0], [30, 2]], "infer": false}}},
            {"call": "engine.execute", "params": {"command": "sketch.line", "params": {"points": [[-20, 0], [-18, 30]], "infer": false}}},
            {"call": "ui.view", "params": {"view": "top"}}
        ]))
        .expect("setup sketch");
        h.settle();

        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let proj = crate::viewport::projection(&h.app, rect);
        let screen = |x: f64, y: f64| proj.to_screen(Vec3::new(x, y, 0.0)).expect("on screen");

        // Static command icons across constraint pick tools.
        for (cmd, expected) in [
            ("sketch.constraint.horizontal", "c_horizontal"),
            ("sketch.constraint.vertical", "c_vertical"),
            ("sketch.constraint.parallel", "c_parallel"),
            ("sketch.constraint.curvature", "c_smooth"),
            ("sketch.constraint.polygon", "c_polygon"),
            ("sketch.constrainer", "constrainer"),
            ("sketch.dimension", "dimension"),
        ] {
            let tool = Tool::for_command(cmd).expect(cmd);
            assert_eq!(constraint_cursor_icon(&h.app, &tool, &proj, screen(0.0, -30.0), false), Some(expected), "{cmd}");
        }

        // Horizontal/Vertical dynamically resolves line orientation and empty-space fallback.
        let mut hv = Tool::for_command("sketch.constraint.horizontal_vertical").expect("hv tool");
        assert_eq!(constraint_cursor_icon(&h.app, &hv, &proj, screen(0.0, -30.0), false), Some("c_hv"));
        assert_eq!(constraint_cursor_icon(&h.app, &hv, &proj, screen(15.0, 1.0), false), Some("c_horizontal"));
        assert_eq!(constraint_cursor_icon(&h.app, &hv, &proj, screen(-19.0, 15.0), false), Some("c_vertical"));

        // With 1st point picked at `l1.start` (0, 0), hovering `l2.end` (-18, 30) resolves vertical.
        hv.point_picks.push(json!("l1.start"));
        assert_eq!(constraint_cursor_icon(&h.app, &hv, &proj, screen(-18.0, 30.0), false), Some("c_vertical"));
    }
}
