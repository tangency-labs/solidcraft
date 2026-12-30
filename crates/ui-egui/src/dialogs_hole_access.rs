//! Hole Access (#44143): whether a picked hole can be drilled with the parts about it in place.
//! A form for `inspect.hole_access`, checked off the window thread as Socket Reach is. Without a
//! tool it lists the free radius along the hole's axis and says nothing about a real tool; with
//! one, what each part of the tool hits and when. Parts picked as installed later are compared:
//! the answer before they go in, and after.

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::Mat;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::joints::PlacedPose;
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::{Ahead, Sel, Session, kernel};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use super::{Check, pt};
use crate::SolveApp;
use crate::selection::{BODIES, EDGES, FACES, SelInput, SelectionExt as _};

pub(crate) const COMMAND: &str = "inspect.hole_access";

/// What the check runs with, as typed. The tool's sizes start empty: they come from the tool at
/// hand, and an answer for made-up ones would read as one for a real tool.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sizes {
    /// Check a tool, or measure the free space.
    pub with_tool: bool,
    /// Empty: the hole's diameter.
    pub cutter_diameter: String,
    pub cutter_length: String,
    /// Empty: as the hole, so the point of a blind hole's floor or a flat end.
    pub point_angle: String,
    /// Empty: the cutter's diameter.
    pub shank_diameter: String,
    pub stickout: String,
    /// Empty, both: no holder.
    pub holder_diameter: String,
    pub holder_length: String,
    /// The tool comes from the hole's other end.
    pub flip: bool,
}

/// Where the parts showed when the check began: the moves an exploded view, a drag or a script
/// shows and the poses of a previewed motion. None of them changes the design, and each moves
/// parts the answer and its shapes are about.
#[derive(Clone, Debug, Default, PartialEq)]
struct Stand {
    moves: BTreeMap<u64, Mat>,
    drag: BTreeMap<u64, Mat>,
    poses: Option<Vec<PlacedPose>>,
}

impl Stand {
    fn of(s: &Session) -> Stand {
        Stand { moves: s.pending_moves.clone(), drag: s.drag_moves().clone(), poses: s.pending_poses.clone() }
    }

    fn holds(&self, s: &Session) -> bool {
        self.moves == s.pending_moves && self.drag == *s.drag_moves() && self.poses == s.pending_poses
    }
}

#[derive(Clone, Debug, Default)]
pub struct HoleAccessForm {
    pub sizes: Sizes,
    pub(super) result: Option<Value>,
    /// The tool at its deepest (or the free column), then what each body in its way loses to it,
    /// in world placement.
    pub(super) shown: Vec<Mesh>,
    /// The picks, the sizes, the design and where its parts showed that the result, or the check
    /// under way, is for.
    of: Vec<Sel>,
    asked: Sizes,
    stand: Stand,
    design: Weak<solidcraft_engine::doc::Document>,
    pub(super) check: Option<Check>,
}

impl HoleAccessForm {
    pub(crate) fn length_fields(&mut self) -> Vec<&mut String> {
        let s = &mut self.sizes;
        vec![&mut s.cutter_diameter, &mut s.cutter_length, &mut s.shank_diameter, &mut s.stickout, &mut s.holder_diameter, &mut s.holder_length]
    }
}

pub(super) fn inputs() -> Vec<SelInput> {
    vec![
        SelInput::new("ui.hole_access_hole", EDGES | FACES, false).tip("ui.hole_access_hole_tip"),
        SelInput::new("ui.hole_access_later", BODIES, true).tip("ui.hole_access_later_tip"),
    ]
}

/// The rows a tool's sizes are given in, drawn while [`Sizes::with_tool`] is on.
fn tool_fields(s: &mut Sizes) -> [Field<'_>; 7] {
    [
        Field::expr("cutter_diameter", "ui.hole_access_cutter_diameter", &mut s.cutter_diameter, tr!("ui.hole_access_cutter_diameter_hint")),
        Field::expr("cutter_length", "ui.hole_access_cutter_length", &mut s.cutter_length, tr!("ui.hole_access_cutter_length_hint")),
        Field::expr("point_angle", "ui.hole_access_point_angle", &mut s.point_angle, tr!("ui.hole_access_cutter_diameter_hint")),
        Field::expr("shank_diameter", "ui.hole_access_shank_diameter", &mut s.shank_diameter, tr!("ui.hole_access_shank_diameter_hint")),
        Field::expr("stickout", "ui.hole_access_stickout", &mut s.stickout, tr!("ui.hole_access_stickout_hint")),
        Field::expr("holder_diameter", "ui.hole_access_holder_diameter", &mut s.holder_diameter, tr!("ui.hole_access_holder_hint")),
        Field::expr("holder_length", "ui.hole_access_holder_length", &mut s.holder_length, tr!("ui.hole_access_holder_hint")),
    ]
}

fn side_fields<'a>(with_tool: &'a mut bool, flip: &'a mut bool) -> [Field<'a>; 2] {
    [Field::toggle("flip", "ui.hole_access_flip", flip), Field::toggle("with_tool", "ui.hole_access_with_tool", with_tool)]
}

pub(super) fn rows(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut HoleAccessForm, inputs: &[SelInput]) -> bool {
    let picked: Vec<Sel> = inputs.iter().flat_map(|i| i.items.clone()).collect();
    let current = |design: &Weak<solidcraft_engine::doc::Document>| design.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &app.session.doc));
    if let Some(c) = f.check.take() {
        match c.reply.lock().map(|mut r| r.take()).map_err(|_| ()) {
            Ok(None) => {
                f.check = Some(c);
                host.request_frame_after(std::time::Duration::from_millis(100));
            }
            // Shown unless the design changed or a part moved meanwhile.
            Ok(Some((r, m))) => {
                if current(&c.design) && f.stand.holds(&app.session) {
                    (f.result, f.shown, f.of, f.design) = (Some(r), m, c.of, c.design);
                }
                host.request_frame_after(std::time::Duration::ZERO);
            }
            Err(()) => {}
        }
    }
    let mut enter = host.show(side_fields(&mut f.sizes.with_tool, &mut f.sizes.flip));
    if f.sizes.with_tool {
        enter |= host.show(tool_fields(&mut f.sizes));
    }
    // A result for other picks, another tool or side, a design since changed or parts that now
    // show elsewhere is not this hole's answer: dropped with its shapes.
    let stale = f.result.is_some() && (!current(&f.design) || !f.stand.holds(&app.session) || f.of != picked || f.asked != f.sizes);
    if stale {
        (f.result, f.shown) = (None, Vec::new());
    }
    let mut action = false;
    let label = if let Some(started) = f.check.as_ref().map(|c| c.started) {
        let seconds = ((crate::now_ms() - started) / 1000.0).floor().max(0.0);
        host.show([Field::hint("hole_access_running", &tr!("dialog.computing", seconds = &format!("{seconds:.0}")))]);
        tr!("ui.cancel")
    } else if stale {
        tr!("dialog.compute_again")
    } else {
        tr!("dialog.compute")
    };
    host.show([Field::action("hole_access_check", label, true, &mut action)]);
    if action {
        if f.check.is_some() {
            f.check = None;
        } else {
            start(app, f, inputs);
        }
        host.request_frame_after(std::time::Duration::ZERO);
    }
    if f.check.is_none()
        && let Some(r) = f.result.as_ref()
    {
        result_rows(app, host, r);
    }
    enter
}

/// Start the check for what the dialog holds now.
pub(super) fn start(app: &SolveApp, f: &mut HoleAccessForm, inputs: &[SelInput]) {
    (f.result, f.shown) = (None, Vec::new());
    f.asked = f.sizes.clone();
    f.stand = Stand::of(&app.session);
    f.check = Some(check(app, inputs, &f.sizes));
}

/// The command's parameters, but `setup`, which needs the hole found first.
fn params(app: &SolveApp, inputs: &[SelInput], s: &Sizes) -> Result<Value, &'static str> {
    let at = inputs.first().and_then(|i| i.items.first()).and_then(|sel| match sel {
        Sel::Edge { point, .. } | Sel::Face { point, .. } => Some(*point),
        _ => None,
    });
    let mut p = json!({ "at": pt(at.ok_or("dialog.hole_access_pick")?) });
    let later = inputs.get(1).map(|i| i.items.body_names()).unwrap_or_default();
    if !later.is_empty() {
        p["sequence"] = json!([later]);
    }
    if !s.with_tool {
        return Ok(p);
    }
    const SIZES: &str = "dialog.hole_access_sizes";
    let doc = &app.session.doc;
    // Empty: not given. Anything else has to be a length above zero.
    let size = |text: &str| -> Result<Option<f64>, &'static str> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        let typed = crate::length_input::expression(doc, text, ValueKind::Length);
        doc.eval(&typed, ValueKind::Length).ok().filter(|v| *v > 0.0).map(Some).ok_or(SIZES)
    };
    let mut tool = json!({
        "cutter": { "length": size(&s.cutter_length)?.ok_or(SIZES)? },
        "stickout": size(&s.stickout)?.ok_or(SIZES)?,
    });
    if let Some(d) = size(&s.cutter_diameter)? {
        tool["cutter"]["diameter"] = json!(d);
    }
    if !s.point_angle.trim().is_empty() {
        let angle = doc.eval(&s.point_angle, ValueKind::Angle).map_err(|_| SIZES)?;
        tool["cutter"]["point_angle_deg"] = json!(angle.to_degrees());
    }
    if let Some(d) = size(&s.shank_diameter)? {
        tool["shank_diameter"] = json!(d);
    }
    match (size(&s.holder_diameter)?, size(&s.holder_length)?) {
        (Some(d), Some(l)) => tool["holder"] = json!([{ "diameter": d, "length": l }]),
        (None, None) => {}
        _ => return Err("dialog.hole_access_holder"),
    }
    p["tool"] = tool;
    Ok(p)
}

fn check(app: &SolveApp, inputs: &[SelInput], sizes: &Sizes) -> Check {
    let of: Vec<Sel> = inputs.iter().flat_map(|i| i.items.clone()).collect();
    let check = Check { reply: Default::default(), design: Arc::downgrade(&app.session.doc), of, started: crate::now_ms() };
    let reply = match params(app, inputs, sizes) {
        Err(id) => (json!({ "error": solidcraft_ui_text::tr(id) }), Vec::new()),
        Ok(p) => {
            // The text and the shapes are for the same parts in the same places: those on show.
            let turned = || sizes.flip.then(|| app.session.ahead_as_shown());
            #[cfg(not(target_arch = "wasm32"))]
            if app.apply_off_thread.is_some() {
                let (ahead, turned, world, out, params) =
                    (app.session.ahead_as_shown(), turned(), crate::open_meshing::session_world(&app.session), check.reply.clone(), p.clone());
                let spawned = kernel::kernel_thread("hole access").spawn(move || {
                    let r = run(ahead, turned, &world, params);
                    if let Ok(mut slot) = out.lock() {
                        *slot = Some(r);
                    }
                });
                if spawned.is_ok() {
                    return check;
                }
            }
            run(app.session.ahead_as_shown(), turned(), &crate::open_meshing::session_world(&app.session), p)
        }
    };
    if let Ok(mut slot) = check.reply.lock() {
        *slot = Some(reply);
    }
    check
}

fn vector(v: &Value) -> Option<Vec3> {
    let a = v.as_array()?;
    Some(Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))
}

/// `inspect.hole_access` with `p` on a copy of the session, and the shapes the view shows for it.
/// With another copy to ask in `turned`, from the hole's other end.
fn run(ahead: Ahead, turned: Option<Ahead>, world: &solidcraft_engine::doc::ModelState, mut p: Value) -> (Value, Vec<Mesh>) {
    let ask = |ahead: Ahead, p: Value| match ahead.replies(&[(COMMAND.to_string(), p)]).pop() {
        Some(Ok(r)) => Ok(r),
        Some(Err(e)) => Err(json!({ "error": e.to_string() })),
        None => Err(json!({})),
    };
    if let Some(first) = turned {
        // Which way the hole opens is the command's to say.
        let first = match ask(first, json!({ "at": p["at"], "approach": 1.0, "max_radius": 1.0 })) {
            Ok(r) => r,
            Err(e) => return (e, Vec::new()),
        };
        if let Some(up) = vector(&first["hole"]["towards_spindle"]) {
            p["setup"] = pt(-up);
        }
    }
    match ask(ahead, p.clone()) {
        Ok(r) => {
            let shapes = shapes(world, &r).unwrap_or_default();
            (r, shapes)
        }
        Err(e) => (e, Vec::new()),
    }
}

/// The tool at its deepest, or the free column, and what it takes from each body in its way.
fn shapes(world: &solidcraft_engine::doc::ModelState, r: &Value) -> Option<Vec<Mesh>> {
    let (start, up) = (vector(&r["hole"]["start"])?, vector(&r["hole"]["towards_spindle"])?);
    let hole = r["hole"]["diameter_mm"].as_f64()?;
    let tolerance = |b: &kernel::Body| kernel::MeshTolerance::chord((b.size() * 2e-3).max(1e-3));
    // From `low` to `high` over where the hole starts, as the check has it.
    let round = |diameter: f64, low: f64, high: f64, point: f64| {
        (high - low > 1e-6).then(|| solidcraft_engine::tool_part_body(start, up, diameter / 2.0, [low, high], point).ok()).flatten()
    };
    let Some(tip) = r["tip_depth_mm"].as_f64() else {
        let column = round(hole, 0.0, r["free"]["clear_length_mm"].as_f64()?, 0.0);
        return Some(column.and_then(|b| b.mesh(&tolerance(&b)).ok()).into_iter().collect());
    };
    let travel = tip + r["approach_mm"].as_f64()?;
    // One see-through shape for the tool where it is at its deepest, then the clashes.
    let mut tool: Option<kernel::Body> = None;
    let mut passed = Vec::new();
    for part in r["tool"].as_array()? {
        let (d, from, to) = (part["diameter_mm"].as_f64()?, part["from_mm"].as_f64()?, part["to_mm"].as_f64()?);
        let point = part["point_mm"].as_f64().unwrap_or(0.0);
        tool = match (tool.take(), round(d, from - tip, to - tip, point)) {
            (Some(below), Some(part)) => kernel::boolean(&below, &part, kernel::BoolOp::Union).ok().flatten().or(Some(below)),
            (one, other) => one.or(other),
        };
        passed.push((&part["section"], &part["section_index"], round(d, from - tip, to - tip + travel, point)));
    }
    let mut out = vec![tool.and_then(|b| b.mesh(&tolerance(&b)).ok()).unwrap_or_default()];
    for hit in r["collisions"].as_array().into_iter().flatten() {
        // A target's own hole is the tool's to pass through: its collision is listed, not drawn.
        if hit["target"] == true {
            continue;
        }
        let space = passed.iter().find(|(section, index, _)| **section == hit["section"] && **index == hit["section_index"]);
        let (Some(b), Some((_, _, Some(space)))) = (hit["body"].as_str().and_then(|n| world.body(n)), space) else { continue };
        if let Ok(Some(o)) = kernel::boolean(&b.body, space, kernel::BoolOp::Intersect)
            && let Ok(m) = o.mesh(&tolerance(&o))
        {
            out.push(m);
        }
    }
    Some(out)
}

/// What the check found, the answer first: the rows a short window scrolls to when they appear.
fn result_rows(app: &SolveApp, host: &mut impl ToolBody, r: &Value) {
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        host.note([Field::error_status("hole_access_error", e)]);
        return;
    }
    let mm = |v: f64| crate::prefs::show_mm(app, v, 1);
    let list = |v: &Value| v.as_array().map_or(Vec::new(), |a| a.to_vec());
    let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    let unchecked = list(&r["unchecked"]);
    // Before the parts picked as installed later go in, and after.
    for step in list(&r["sequence"]) {
        let after = step["step"].as_u64() != Some(0);
        let (id, label) =
            if after { ("hole_access_after", tr!("dialog.hole_access_after")) } else { ("hole_access_before", tr!("dialog.hole_access_before")) };
        let blocked = names(&step["blocked_by"]);
        let text = match (step["clear"].as_bool(), step["clear_length_mm"].as_f64()) {
            (Some(true), _) => tr!("dialog.hole_access_can").to_string(),
            (Some(false), _) if blocked.is_empty() => tr!("dialog.hole_access_unknown").to_string(),
            (Some(false), _) => tr!("dialog.hole_access_cannot", bodies = &blocked).to_string(),
            (None, Some(length)) if blocked.is_empty() => mm(length),
            (None, Some(length)) => tr!("dialog.hole_access_free_until", length = &mm(length), body = &blocked).to_string(),
            (None, None) => continue,
        };
        host.note([Field::value(id, label, &text)]);
    }
    if let Some(clear) = r["clear"].as_bool() {
        if clear {
            host.note([Field::hint("hole_access_clear", tr!("dialog.hole_access_clear"))]);
        } else if list(&r["collisions"]).is_empty() {
            host.note([Field::warning("hole_access_incomplete", tr!("dialog.hole_access_incomplete"))]);
        }
        for (i, hit) in list(&r["collisions"]).iter().enumerate() {
            let section = match hit["section"].as_str() {
                Some("cutter") => tr!("dialog.hole_access_cutter"),
                Some("shank") => tr!("dialog.hole_access_shank"),
                _ => tr!("dialog.hole_access_holder_part"),
            };
            let phase = match hit["phase"].as_str() {
                Some("approach") => tr!("dialog.hole_access_approach"),
                Some("feed") => tr!("dialog.hole_access_feed"),
                _ => tr!("dialog.hole_access_retract"),
            };
            let depth = hit["depth_mm"].as_f64().unwrap_or(0.0);
            let at = mm(depth.abs());
            let text = if depth < 0.0 {
                tr!("dialog.hole_access_hit_above", section = section, phase = phase, depth = &at)
            } else {
                tr!("dialog.hole_access_hit_in", section = section, phase = phase, depth = &at)
            };
            host.note([Field::value(&format!("hole_access_hit_{i}"), hit["body"].as_str().unwrap_or(""), &text)]);
        }
    }
    let free = &r["free"];
    if let Some(length) = free["clear_length_mm"].as_f64() {
        let text = match free["blocked_by"].as_str() {
            Some(body) => tr!("dialog.hole_access_free_until", length = &mm(length), body = body),
            None => mm(length),
        };
        host.note([Field::value("hole_access_free_length", tr!("dialog.hole_access_free_length"), &text)]);
        host.note([Field::hint("hole_access_no_tool", tr!("dialog.hole_access_no_tool"))]);
        let widest = free["max_radius_mm"].as_f64().unwrap_or(0.0);
        for (i, band) in list(&free["bands"]).iter().enumerate() {
            let v = |key: &str| band[key].as_f64().unwrap_or(0.0);
            let radius = match band["body"].as_str() {
                Some(body) => tr!("dialog.hole_access_radius_to", radius = &mm(v("radius_mm")), body = body),
                None => tr!("dialog.hole_access_radius_over", radius = &mm(widest)),
            };
            // From 0.0, as `-0.0` would read "-0.00".
            let (low, high) = (0.0 - v("from_mm"), 0.0 - v("to_mm"));
            let span = tr!("dialog.hole_access_span", from = &mm(low), to = &mm(high)).to_string();
            host.show([Field::value(&format!("hole_access_band_{i}"), &span, &radius)]);
        }
    }
    let hidden = names(&r["hidden"]);
    if !hidden.is_empty() {
        host.note([Field::value("hole_access_hidden", tr!("dialog.hole_access_hidden"), &hidden)]);
    }
    for (i, u) in unchecked.iter().enumerate() {
        host.note([Field::value(&format!("hole_access_unchecked_{i}"), u["body"].as_str().unwrap_or(""), u["reason"].as_str().unwrap_or(""))]);
    }
}

/// The form's fields and picks against the command's inputs, for [`crate::tools::REGISTRATIONS`]:
/// one mode with a tool, one without.
pub(crate) fn definition() -> Result<solidcraft_ui_intent::form::registration::Registration, String> {
    use crate::tool_form::Accessory;
    use solidcraft_ui_intent::NodeId;
    use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};
    use solidcraft_ui_intent::form::{GeometryPick, PickOutcome};

    let id = |text: &str| NodeId::new(text).map_err(|e| format!("{text}: {e}"));
    const TOOL_SIZE: &str = "a size of the tool, read off the tool or its data sheet and not off the design";
    let mode = |with_tool: bool| {
        let mut sizes = Sizes { with_tool, ..Sizes::default() };
        let mut visit = Visit::new(id("tool")?);
        for (at, label) in [("tool/hole", "ui.hole_access_hole"), ("tool/later", "ui.hole_access_later")] {
            let mut outcome = PickOutcome::default();
            let pick = GeometryPick {
                label,
                prompt: "",
                help: "",
                active: false,
                filled: false,
                available: true,
                clearable: false,
                expanded: None,
                chain: None,
                listed: None,
                colour: None,
            };
            visit = visit.resolved_pick(id(at)?, &Field::accessory(label, Accessory::GeometryPick(&pick, &mut outcome)))?;
        }
        visit = visit.batch(&side_fields(&mut sizes.with_tool, &mut sizes.flip))?;
        if with_tool {
            visit = visit.batch(&tool_fields(&mut sizes))?;
        }
        let mut inputs = vec![
            Input {
                parameter: None,
                route: Route::PickGroup { field: id("tool/hole")?, role: id("hole")?, parameters: &["at.x", "at.y", "at.z", "at[]"] },
            },
            Input {
                parameter: None,
                route: Route::PickGroup { field: id("tool/later")?, role: id("later")?, parameters: &["sequence[]", "sequence[][]"] },
            },
            Input { parameter: None, route: Route::Panel(id("tool/flip")?) },
            Input { parameter: None, route: Route::Panel(id("tool/with_tool")?) },
        ];
        let system = |parameter: &'static str, reason: &'static str| Input { parameter: Some(parameter), route: Route::System { reason } };
        inputs.extend(
            ["setup.x", "setup.y", "setup.z", "setup[]"].map(|p| system(p, "the hole's own direction, or its reverse with From the other side")),
        );
        inputs.extend(
            ["feature", "targets", "targets[]"].map(|p| system(p, "the picked hole says it: the feature's bodies on its axis are the ones drilled")),
        );
        inputs.extend(
            ["installed", "installed[]", "not_installed", "not_installed[]"]
                .map(|p| system(p, "the dialog compares before and after the parts installed later; a script names one state")),
        );
        inputs.extend(
            ["depth", "approach", "max_radius", "basis"].map(|p| system(p, "the command's default: the hole's own depth, from above everything")),
        );
        inputs.extend(
            ["tool_bodies.cutter", "tool_bodies.cutter[]", "tool_bodies.shank", "tool_bodies.shank[]", "tool_bodies.holder", "tool_bodies.holder[]"]
                .map(|p| system(p, "a tool of bodies is a script's to give: the dialog takes sizes")),
        );
        let sizes = [
            ("tool.cutter.diameter", "tool/cutter_diameter"),
            ("tool.cutter.length", "tool/cutter_length"),
            ("tool.cutter.point_angle_deg", "tool/point_angle"),
            ("tool.shank_diameter", "tool/shank_diameter"),
            ("tool.stickout", "tool/stickout"),
            ("tool.holder[].diameter", "tool/holder_diameter"),
            ("tool.holder[].length", "tool/holder_length"),
        ];
        for (parameter, field) in sizes {
            inputs.push(if with_tool {
                Input { parameter: Some(parameter), route: Route::NonSpatial { field: id(field)?, reason: TOOL_SIZE } }
            } else {
                system(parameter, "no tool is checked: the free space is measured")
            });
        }
        visit.finish(id(if with_tool { "with_tool" } else { "free_space" })?, &inputs, None)
    };
    Ok(Registration::Interactive { command: COMMAND, boundary: id("tool")?, modes: vec![mode(false)?, mode(true)?], inventory: None })
}
