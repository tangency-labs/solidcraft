//! Create Sketch from Section (#17996): one sketch on a section's plane with the cut of the
//! bodies in it. The curves are Intersect's (`sketch.intersect`), so they lie on the exact faces
//! and follow the bodies; the sketch keeps nothing of the section, which can move or go.

use cad_values::{Plane, Vec3};
use serde_json::{Value, json};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use super::board_import::run;
use crate::params::{bad, str_, string_list};
use crate::schema::{TypedContract, output_schema_for, sketch_from_section as contract};
use crate::{EngineError, Result, Session};

const CMD: &str = "sketch.from_section";
const FROM_SECTION: TypedContract<contract::SketchFromSectionParams> = TypedContract::new();

/// How many references one Intersect takes (`sketch_project::run_links`).
const REFS: usize = 1000;
/// Why a body is not linked though its cut is in the sketch.
const SAME_CUT: &str = "its cut is the same as another body's, which the sketch follows";
/// How far a unit normal may be from an axis to be an origin plane moved along it.
const SQUARE: f64 = 1e-12;

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new(CMD, "Create Sketch from Section", crate::checked!("sketch.from_section", from_section))
        .icon("sketch")
        .enabled(no_sketch_open)
        .contract(&FROM_SECTION)
        .output(output_schema_for::<contract::SectionSketch>)
        .params(
            "a new sketch, finished, on the section's plane with the whole cut of the bodies in it, whatever its other planes hide: linked curves, as sketch.intersect makes them, that follow the bodies; material is closed profiles. \
             section?: the id of a plane of the section, shown or hidden (default: the only plane on show; a slice: the plane it is about) | plane?: XY|XZ|YZ, a construction plane name or id, or {origin?, normal} in world mm, with no section needed; \
             bodies?: the bodies to cut, hidden or not (default: every visible solid body); name?. The sketch does not follow the section. \
             Mesh bodies are left out (sketch.fit_curves_to_section), and so is an open body unless it is named; `skipped` lists what was left out, and why",
        )];

/// A sketch being edited is finished first, by hand: it would be left half drawn.
fn no_sketch_open(s: &Session) -> std::result::Result<(), String> {
    if s.sheet_sketching() || s.active_sketch.is_some() { Err("finish the sketch being edited first".into()) } else { Ok(()) }
}

/// The bodies the plane cuts, by their names in the world, and those left out with why.
#[derive(Default)]
struct Cut {
    bodies: Vec<String>,
    skipped: Vec<contract::SectionSketchSkipped>,
}

fn from_section(s: &mut Session, p: &Value) -> Result<Value> {
    no_sketch_open(s).map_err(|why| bad(CMD, why))?;
    let cut = cut_plane(s, p)?;
    let named = string_list(CMD, p, "bodies")?;
    let Cut { bodies, mut skipped } = bodies_cut(s, &cut, &named)?;
    let name = str_(p, "name").map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    let mut made = Vec::new();
    let mut links = Vec::new();
    if !bodies.is_empty() {
        let sketch = open_sketch(s, &cut, name)?;
        for chunk in bodies.chunks(REFS) {
            intersect(s, sketch, chunk, &mut made, &mut links, &mut skipped)?;
        }
        if !made.is_empty() {
            run(s, "sketch.finish", &json!({}))?;
            let name = s.doc.feature(sketch).map(|f| f.name.clone()).unwrap_or_default();
            let reply = contract::SectionSketch { sketch, name, bodies: made, links, skipped, param_warnings: Vec::new() };
            return serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()));
        }
    }
    let why: Vec<String> = skipped.iter().map(|b| format!("{} ({})", b.body, b.reason)).collect();
    Err(bad(CMD, if why.is_empty() { "the plane cuts no visible solid body".to_string() } else { format!("nothing to sketch: {}", why.join(", ")) }))
}

/// `p` with the plane of the section it is about written out as `plane`, to run on a copy of the
/// session or in a replay of the crash journal: neither has the section ([`Session::scratch`]).
/// None when the section has no such plane; the command run on the session itself then says why.
pub fn section_plane_written_out(s: &Session, p: &Value) -> Option<Value> {
    let (origin, normal) = cut_place(s, p).ok()?;
    let mut out = p.clone();
    if p.get("plane").is_none_or(Value::is_null) {
        let fields = out.as_object_mut()?;
        fields.remove("section");
        let at = |v: Vec3| [v.x, v.y, v.z];
        fields.insert("plane".into(), json!({"origin": at(origin), "normal": at(normal)}));
    }
    Some(out)
}

/// The plane to sketch on, in the world.
fn cut_plane(s: &Session, p: &Value) -> Result<Plane> {
    let (origin, normal) = cut_place(s, p)?;
    Plane::from_normal(origin, normal)
        .filter(|c| c.origin.is_finite() && c.x.is_finite() && c.y.is_finite())
        .ok_or_else(|| bad(CMD, "the plane must be finite"))
}

/// A point on the plane to sketch on and its normal: the section's own, or the one given.
fn cut_place(s: &Session, p: &Value) -> Result<(Vec3, Vec3)> {
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    Ok(match (given("section"), given("plane")) {
        (true, true) => return Err(bad(CMD, "give either `section` (a plane of the section) or `plane`, not both")),
        (_, true) => super::section::plane(s, p, CMD).map(|(origin, normal, _)| (origin, normal))?,
        (true, _) => {
            let id = p.get("section").and_then(Value::as_u64).ok_or_else(|| bad(CMD, "`section` must be a plane's id"))?;
            let plane = s.section.iter().chain(&s.section_hidden).find(|c| c.id == id);
            plane.map(|c| (c.origin, c.normal)).ok_or_else(|| bad(CMD, format!("the section has no plane {id}")))?
        }
        _ => match s.section.as_slice() {
            [one] => (one.origin, one.normal),
            [] => return Err(bad(CMD, "no section is on show: give `plane`, or make one with inspect.section")),
            all => {
                let ids: Vec<String> = all.iter().map(|c| c.id.to_string()).collect();
                return Err(bad(
                    CMD,
                    format!("the section has {} planes on show: give the one to sketch as `section` ({})", all.len(), ids.join(", ")),
                ));
            }
        },
    })
}

/// Which bodies `cut` goes through: of `named`, or of the visible solid bodies.
fn bodies_cut(s: &Session, cut: &Plane, named: &[String]) -> Result<Cut> {
    let state = s.world_state()?;
    if let Some(name) = named.iter().find(|n| !state.bodies.iter().any(|b| b.name == **n)) {
        return Err(bad(CMD, format!("unknown body name `{name}`")));
    }
    let mut out = Cut::default();
    for b in state.bodies.iter().filter(|b| if named.is_empty() { s.body_visible(&b.name) } else { named.contains(&b.name) }) {
        if stopped() {
            return Err(EngineError::Cancelled(CMD.into()));
        }
        let mut left_out = |reason: &str| out.skipped.push(contract::SectionSketchSkipped { body: b.name.clone(), reason: reason.into() });
        if b.body.is_mesh() {
            left_out("mesh body: Fit Curves to Mesh Section draws its cut");
        } else if b.body.is_surface() {
            if named.is_empty() {
                left_out("open body: its cut closes no profile");
            } else {
                out.bodies.push(b.name.clone());
            }
        } else {
            match solidcraft_kernel::section_measure(&b.body, cut, crate::cut_face::SECTION_JOIN) {
                // A body the plane misses is told only when it was asked for by name.
                Ok(regions) if regions.is_empty() => {
                    if !named.is_empty() {
                        left_out("the plane does not cut it");
                    }
                }
                Err(_) if stopped() => return Err(EngineError::Cancelled(CMD.into())),
                // A cut that can't be measured may still be drawn: Intersect says.
                _ => out.bodies.push(b.name.clone()),
            }
        }
    }
    Ok(out)
}

fn stopped() -> bool {
    solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled()
}

/// The name a plane parameter takes for the origin plane `plane` (`XY`, `XZ` or `YZ`). An older
/// design can have a construction plane of that name, which makes it ambiguous: then it is the
/// origin plane's other name (`Top` for `XY`), or none when that one is taken too.
fn origin_plane_name(s: &Session, plane: &'static str) -> Option<&'static str> {
    let names = [Some(plane), super::features::origin_plane_alias(plane)];
    names.into_iter().flatten().find(|name| super::features::plane_param(s, Some(&json!(name)), CMD).is_ok())
}

/// A new sketch on `cut` in the active component, left open. Square to one of the component's
/// axes it is on that origin plane, moved by an offset that can be edited; else, or when the
/// design has other planes of that plane's names, it is on a plane of its own with the cut's
/// origin and axes. It faces the way the cut does.
fn open_sketch(s: &mut Session, cut: &Plane, name: Option<String>) -> Result<u64> {
    let frame = s.active_component_frame();
    let inverse = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(CMD, "the active component's placement is singular"))?;
    let turned = |d: Vec3| solidcraft_doc::apply_vector(&inverse, d);
    let own = Plane { origin: solidcraft_doc::apply_point(&inverse, cut.origin), x: turned(cut.x), y: turned(cut.y) };
    let square = ["XY", "XZ", "YZ"].into_iter().find_map(|name| {
        let plane = Plane::named(name)?;
        let faces = |normal: Vec3| normal.dist(own.normal()) < SQUARE;
        let flip = faces(-plane.normal());
        (flip || faces(plane.normal())).then(|| (name, plane.height(own.origin), flip))
    });
    let square = square.and_then(|(plane, height, flip)| Some((origin_plane_name(s, plane)?, height, flip)));
    let mut params = match square {
        Some((plane, height, flip)) => {
            let mut params = json!({"plane": plane, "flip": flip});
            if height.abs() > SQUARE {
                params["offset"] = json!(format!("{height} mm"));
            }
            params
        }
        None => {
            let arr = |v: Vec3| [v.x, v.y, v.z];
            json!({"plane": {"origin": arr(own.origin), "x_dir": arr(own.x), "y_dir": arr(own.y)}, "frame": "component"})
        }
    };
    params["project_edges"] = json!(false);
    if let Some(name) = name {
        params["name"] = json!(name);
    }
    // The plane is in the component's own frame already.
    let _local = crate::frames::local_geometry();
    let made = run(s, "sketch.create", &params)?;
    made.get("sketch").and_then(Value::as_u64).ok_or_else(|| EngineError::Other("the section's sketch was not made".into()))
}

/// Intersects `bodies` into the open `sketch`. All at once, else one by one: a body Intersect
/// refuses is left out with its reason, and the others are drawn. So is one whose cut lies on
/// another's: Intersect draws those curves once, and they follow the first body only.
fn intersect(
    s: &mut Session,
    sketch: u64,
    bodies: &[String],
    made: &mut Vec<String>,
    links: &mut Vec<String>,
    skipped: &mut Vec<contract::SectionSketchSkipped>,
) -> Result<()> {
    let refs: Vec<Value> = bodies.iter().map(|b| json!({"body": b})).collect();
    // A further placement of the sketch's own component is refused, not read at the first one.
    let params = json!({"refs": refs, "projection_link": true, "construction": false, "strict_occurrence_references": true});
    match run(s, "sketch.intersect", &params) {
        Ok(reply) => {
            let new: Vec<String> = reply["links"].as_array().into_iter().flatten().filter_map(|l| l["link"].as_str()).map(str::to_string).collect();
            let all = new.len() == bodies.len();
            links.extend(new);
            let sk = super::sketch_store::read(&s.doc, sketch)?;
            for body in bodies {
                if all || super::sketch_project::links_body(s, sk, body) {
                    made.push(body.clone());
                } else {
                    skipped.push(contract::SectionSketchSkipped { body: body.clone(), reason: SAME_CUT.into() });
                }
            }
        }
        Err(_) if stopped() => return Err(EngineError::Cancelled(CMD.into())),
        Err(e) if bodies.len() == 1 => {
            skipped.extend(bodies.iter().map(|b| contract::SectionSketchSkipped { body: b.clone(), reason: e.to_string() }));
        }
        Err(_) => {
            for body in bodies.chunks(1) {
                intersect(s, sketch, body, made, links, skipped)?;
            }
        }
    }
    Ok(())
}
