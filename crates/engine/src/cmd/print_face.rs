//! Laying bodies on their print face for a slicer (#8429), or for an STL or 3MF export with
//! `lay_on_print_faces`. The bodies being sent are copied (the
//! state the export writes is already a copy), and each copy whose body has a print face is
//! turned so the face points down, its centre of mass moved onto the world origin in X and Y,
//! and the face moved onto Z = 0: one rigid transform, applied once. The design and its timeline
//! are not touched. Each body is placed on its own, so several land on the origin together and
//! the slicer arranges them, or, with `side_by_side` (#36380), the export does: the copies are then
//! moved apart in rows, each standing on Z = 0.

use cad_geom::row_layout;
use cad_values::{Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::{ModelState, PrintFace};
use solidcraft_geom::{Aabb3, prelude::*};

use super::CommandSpec;
use crate::params::{bad, str_, string_list};
use crate::schema::print_face::{BodyPrintFace, PrintFaceResult, PrintFaceStatus, PrintFacesResult, SideBySide};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("body.print_face", "Print Face", crate::checked!("body.print_face", print_face))
        .icon("print_face")
        .key("Ctrl+B")
        .contract(&PRINT_FACE_CONTRACT)
        .output(crate::schema::output_schema_for::<PrintFaceResult>)
        .params("body: its name; point?: [x, y, z] on a flat face of it, in mm (omit to clear) → {body, face?, saved_with_design}: marks the face a slicer export (file.send_to_slicer, file.save_mesh with slicer, file.open_in_easyprint), or an STL or 3MF export with lay_on_print_faces (file.export, file.export_stl, file.export_3mf, file.save_mesh), lays the body on: turned so the face points down at Z = 0, the centre of mass over the origin. One per body, replacing the last; flat faces of solid bodies only. A print face that is gone or no longer flat is reported in the export's warnings, and the body exported as it lies. saved_with_design is false when saves leave the face out (print faces not kept, as in the app by default)"),
    CommandSpec::new("body.print_faces", "Check Print Faces", crate::checked!("body.print_faces", print_faces))
        .icon("print_face")
        .noundo()
        .read_only()
        .contract(&PRINT_FACES_CONTRACT)
        .output(crate::schema::output_schema_for::<PrintFacesResult>)
        .params("bodies?: name | [names] (default every body) → {bodies: [{body, status: set | none | lost, face?, problem?}], all_set}: whether each body has a print face (body.print_face) that an export would lay it on; lost: one was marked but the face is gone or no longer flat (problem says why). all_set is true when at least one body was checked and every one is set. Read-only"),
];

const PRINT_FACE_CONTRACT: crate::schema::TypedContract<crate::schema::print_face::PrintFaceParams> = crate::schema::TypedContract::new();
const PRINT_FACES_CONTRACT: crate::schema::TypedContract<crate::schema::print_face::PrintFacesParams> = crate::schema::TypedContract::new();

/// Say whether each body has a print face, and whether an export can still find it. Changes
/// nothing.
fn print_faces(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "body.print_faces";
    let names = string_list(cmd, p, "bodies")?;
    let world = s.world_state()?;
    let bodies: Vec<&solidcraft_doc::ModelBody> = if names.is_empty() {
        world.bodies.iter().collect()
    } else {
        names.iter().map(|n| world.body(n).ok_or_else(|| bad(cmd, format!("no body `{n}`")))).collect::<Result<_>>()?
    };
    let checked: Vec<BodyPrintFace> = bodies
        .into_iter()
        .map(|b| {
            let face = s.doc.print_faces.get(b.definition_name()).map(|t| t.name.clone());
            let (status, problem) = match s.doc.print_face(&world, b) {
                None => (PrintFaceStatus::None, None),
                Some(Ok(_)) => (PrintFaceStatus::Set, None),
                Some(Err(e)) => (PrintFaceStatus::Lost, Some(e.to_string())),
            };
            BodyPrintFace { body: b.name.clone(), status, face, problem }
        })
        .collect();
    let all_set = !checked.is_empty() && checked.iter().all(|b| b.status == PrintFaceStatus::Set);
    let reply = PrintFacesResult { bodies: checked, all_set, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Mark or clear a body's print face.
fn print_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "body.print_face";
    let name = str_(p, "body").ok_or_else(|| bad(cmd, "give `body`"))?;
    let point = match p.get("point") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::params::vec3(v).ok_or_else(|| bad(cmd, "`point` must be [x, y, z] of numbers"))?),
    };
    let world = s.world_state()?;
    let body = world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    let key = body.definition_name().to_string();
    let face = match point {
        None => {
            s.doc_mut().print_faces.remove(&key);
            None
        }
        Some(point) => {
            let index = solidcraft_doc::appearance::face_index_at(body, point).ok_or_else(|| bad(cmd, "no face of the body at `point`"))?;
            let target = s.doc.print_face_target(&world, body, index).map_err(|e| bad(cmd, e.to_string()))?;
            let face = target.name.clone();
            s.doc_mut().print_faces.insert(key, target);
            Some(face)
        }
    };
    let saved_with_design = face.is_none() || s.keep_print_faces;
    let reply = PrintFaceResult { body: name.to_string(), face, saved_with_design, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The bodies the design shows whose print faces it holds, by the names it shows them under
/// (#30189): a body of a component placed twice once per placement. A print face kept for a body
/// that is gone (removed by a later feature) names nothing.
pub(super) fn bodies_with_print_faces(s: &Session) -> Vec<String> {
    if s.doc.print_faces.is_empty() {
        return Vec::new();
    }
    let Ok(world) = s.world_state() else { return Vec::new() };
    world.bodies.iter().filter(|b| s.doc.print_faces.contains_key(b.definition_name())).map(|b| b.name.clone()).collect()
}

/// The clear distance between two parts laid out side by side (mm): room for a brim round each.
const SIDE_GAP: f64 = 5.0;

/// How an STL or 3MF export places the bodies for printing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ForPrint {
    /// `lay_on_print_faces`: each body with a print face is laid on it.
    pub lay: bool,
    /// `side_by_side`: the parts are laid out in rows on Z = 0, none over another.
    pub side_by_side: bool,
}

impl ForPrint {
    /// What a slicer is sent: laid on the print faces, and the slicer arranges the parts.
    pub(super) const SLICER: ForPrint = ForPrint { lay: true, side_by_side: false };

    /// Whether the export moves any body from where it lies in the design.
    pub(super) fn moves(self) -> bool {
        self.lay || self.side_by_side
    }
}

/// Which bodies were laid on their print face, and a warning for each that has one but was
/// exported as it lies; with `side_by_side`, how the parts were laid out.
#[derive(Debug, Default)]
pub(super) struct Laid {
    pub bodies: Vec<String>,
    pub warnings: Vec<String>,
    /// `side_by_side`: the rows; `None` without it, or when nothing could be laid out.
    rows: Option<Rows>,
}

/// The parts laid out in rows.
#[derive(Debug, Default)]
struct Rows {
    /// Each part's bodies, with their boxes where they were laid.
    parts: Vec<Vec<(String, Aabb3)>>,
    /// How many parts could not be laid out and stay where they lie.
    left: usize,
}

impl Laid {
    /// How the parts of the written file are laid out: those of `skipped`, the bodies that could
    /// not be meshed, are not in it.
    pub(super) fn side_by_side(&self, skipped: &[String]) -> Option<Box<SideBySide>> {
        let rows = self.rows.as_ref()?;
        let (mut parts, mut whole) = (0, Aabb3::EMPTY);
        for part in &rows.parts {
            let mut written = part.iter().filter(|(name, _)| !skipped.contains(name)).peekable();
            parts += usize::from(written.peek().is_some());
            whole = written.fold(whole, |all, (_, b)| all.union(b));
        }
        let size = if parts == 0 { Vec2::ZERO } else { row_layout::footprint(&whole) };
        Some(Box::new(SideBySide { parts, width: size.x, depth: size.y, left: rows.left }))
    }

    /// Add what happened to an export's reply.
    pub(super) fn report(self, out: &mut serde_json::Value) {
        let Some(obj) = out.as_object_mut() else { return };
        if !self.bodies.is_empty() {
            obj.insert("print_faces".into(), serde_json::json!(self.bodies));
        }
        if !self.warnings.is_empty() {
            obj.insert("warnings".into(), serde_json::json!(self.warnings));
        }
    }
}

/// Copies keep the print faces of the bodies they were made from (Move/Copy, Mirror), as they
/// keep their look: the copies are the bodies feature `reply` made, in the order of `sources`.
/// A copy whose face can't be matched is left without one.
pub(super) fn copies_keep_print_faces(s: &mut Session, reply: &Value, sources: &[String]) {
    let Some(id) = reply.get("feature").and_then(Value::as_u64) else { return };
    let state = s.model.state();
    let copies: Vec<_> = state.bodies.iter().filter(|b| b.feature == id).collect();
    if copies.len() != sources.len() {
        return;
    }
    let mut inherited = Vec::new();
    for (source, copy) in sources.iter().zip(copies) {
        let Some(source) = state.body(source) else { continue };
        if let Some(Ok(target)) = s.doc.copied_print_face(&state, source, copy) {
            inherited.push((copy.definition_name().to_string(), target));
        }
    }
    for (body, target) in inherited {
        s.doc_mut().print_faces.insert(body, target);
    }
}

/// Place the bodies of `state` named in `bodies` (all of them when it is empty) as `how` says: on
/// their print faces, then side by side. The parts of one 3MF object (`parts`) keep their places to
/// each other.
pub(super) fn place_for_print(s: &Session, state: &mut ModelState, bodies: &[String], parts: &[(String, Vec<String>)], how: ForPrint) -> Laid {
    let mut laid = if how.lay { lay_on_print_faces(s, state, bodies, parts) } else { Laid::default() };
    if how.side_by_side {
        laid.rows = lay_side_by_side(state, bodies, parts, &mut laid.warnings);
    }
    laid
}

/// Lay the named bodies out in rows, [`SIDE_GAP`] apart and each standing on Z = 0, the whole over
/// the origin. A part is one body, or an object of `parts` with all its bodies. One whose size can't be
/// measured stays where it was, with a warning.
fn lay_side_by_side(state: &mut ModelState, bodies: &[String], parts: &[(String, Vec<String>)], warnings: &mut Vec<String>) -> Option<Rows> {
    // Each part's bodies, in the design's order; an object's stand where its first one does.
    let mut units: Vec<(Option<usize>, Vec<usize>)> = Vec::new();
    for (i, b) in state.bodies.iter().enumerate().filter(|(_, b)| bodies.is_empty() || bodies.contains(&b.name)) {
        let object = parts.iter().position(|(_, members)| members.contains(&b.name));
        match units.iter_mut().find(|(of, _)| object.is_some() && *of == object) {
            Some((_, together)) => together.push(i),
            None => units.push((object, vec![i])),
        }
    }
    let name = |state: &ModelState, unit: &[usize]| unit.first().and_then(|i| state.bodies.get(*i)).map(|b| b.name.clone()).unwrap_or_default();
    let mut rows = Rows::default();
    // The bodies of each part that can be measured, their boxes, and the box round all of them.
    let mut measured: Vec<(Vec<usize>, Vec<Aabb3>)> = Vec::new();
    let mut whole = Vec::new();
    for (_, unit) in units {
        let boxes: std::result::Result<Vec<Aabb3>, _> = unit.iter().filter_map(|i| state.bodies.get(*i)).map(|b| b.body.written_bounds()).collect();
        match boxes {
            Ok(boxes) => {
                whole.push(boxes.iter().fold(Aabb3::EMPTY, |all, one| all.union(one)));
                measured.push((unit, boxes));
            }
            Err(e) => {
                rows.left += 1;
                warnings.push(format!("`{}` was not laid out beside the others: its size can't be measured ({e})", name(state, &unit)));
            }
        }
    }
    let Some(places) = row_layout::on_the_bed(&whole, SIDE_GAP) else {
        warnings.push("the parts were not laid out side by side: one of them has no measurable size".into());
        return None;
    };
    for ((unit, boxes), by) in measured.into_iter().zip(places) {
        let m = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [by.x, by.y, by.z, 1.]];
        match move_together(state, &unit, m) {
            Ok(()) => {
                let names = unit.iter().filter_map(|i| state.bodies.get(*i)).map(|b| b.name.clone());
                rows.parts.push(names.zip(boxes.iter().map(|b| row_layout::moved(b, by))).collect());
            }
            Err(e) => {
                rows.left += 1;
                warnings.push(format!("`{}` was not laid out beside the others: {e}", name(state, &unit)));
            }
        }
    }
    Some(rows)
}

/// Move the bodies at `together` by `m`: all of them, or none when one can't be, as one part left
/// behind would pull an object apart.
fn move_together(state: &mut ModelState, together: &[usize], m: [[f64; 4]; 4]) -> std::result::Result<(), solidcraft_kernel::KernelError> {
    let moved: Vec<_> = together
        .iter()
        .filter_map(|i| state.bodies.get(*i))
        .map(|b| solidcraft_kernel::transform_matrix(&b.body, m))
        .collect::<std::result::Result<_, _>>()?;
    for (i, body) in together.iter().zip(moved) {
        if let Some(b) = state.bodies.get_mut(*i) {
            b.body = body;
        }
    }
    Ok(())
}

/// Lay the bodies of `state` named in `bodies` (all of them when it is empty) on their print faces.
/// The bodies that are parts of one 3MF object (`parts`, `objects: component`) move together, so
/// the object keeps its shape: turning one part on its own would pull it out of the rest. The
/// object is laid on the print face of its one part that has one (#27495); with print faces on
/// several of its parts none says which way is down, and the object stays as it lies.
pub(super) fn lay_on_print_faces(s: &Session, state: &mut ModelState, bodies: &[String], parts: &[(String, Vec<String>)]) -> Laid {
    let mut laid = Laid::default();
    // Each move: the bodies it turns, the one whose print face it is, and the transform.
    let mut moves: Vec<(Vec<usize>, usize, [[f64; 4]; 4])> = Vec::new();
    let mut object_faces: Vec<Vec<(usize, [[f64; 4]; 4])>> = vec![Vec::new(); parts.len()];
    let sent = |name: &String| bodies.is_empty() || bodies.contains(name);
    for (i, b) in state.bodies.iter().enumerate() {
        if !sent(&b.name) {
            continue;
        }
        let face = match s.doc.print_face(state, b) {
            None => continue,
            Some(Ok(face)) => face,
            Some(Err(e)) => {
                laid.warnings.push(format!("`{}` was exported as it lies: {e}", b.name));
                continue;
            }
        };
        let centre = match solidcraft_kernel::measure_mass(&b.body) {
            Ok(m) => m.centroid,
            Err(e) => {
                laid.warnings.push(format!("`{}` was exported as it lies: no centre of mass ({e})", b.name));
                continue;
            }
        };
        let m = bed_matrix(face, centre);
        match parts.iter().position(|(_, members)| members.contains(&b.name)).and_then(|o| object_faces.get_mut(o)) {
            Some(faces) => faces.push((i, m)),
            None => moves.push((vec![i], i, m)),
        }
    }
    for ((object, members), faces) in parts.iter().zip(&object_faces) {
        if let [(with_face, m)] = faces.as_slice() {
            let together = state.bodies.iter().enumerate().filter(|(_, b)| sent(&b.name) && members.contains(&b.name)).map(|(i, _)| i).collect();
            moves.push((together, *with_face, *m));
            continue;
        }
        for (i, _) in faces {
            let Some(b) = state.bodies.get(*i) else { continue };
            laid.warnings.push(format!(
                "`{}` was exported as it lies: it is a part of the object `{object}`, which keeps its shape and has print faces on several parts",
                b.name
            ));
        }
    }
    for (together, with_face, m) in moves {
        let name = state.bodies.get(with_face).map(|b| b.name.clone()).unwrap_or_default();
        match move_together(state, &together, m) {
            Ok(()) => laid.bodies.push(name),
            Err(e) => laid.warnings.push(format!("`{name}` was exported as it lies: {e}")),
        }
    }
    laid
}

/// The rotation (rows) that turns unit vector `n` to −Z. A face that already points down is
/// left as it is; one that points straight up is turned half a turn about X.
fn turn_down(n: Vec3) -> [Vec3; 3] {
    let down = Vec3::new(0., 0., -1.);
    let c = n.dot(down);
    let v = n.cross(down);
    let s2 = v.len2();
    if s2 <= 1e-24 {
        return if c > 0. { [Vec3::X, Vec3::Y, Vec3::Z] } else { [Vec3::X, -Vec3::Y, -Vec3::Z] };
    }
    // Rodrigues: R e = e + v × e + v × (v × e) (1 − c) / |v|²; these are R's columns.
    let k = (1. - c) / s2;
    let [x, y, z] = [Vec3::X, Vec3::Y, Vec3::Z].map(|e| e + v.cross(e) + v.cross(v.cross(e)) * k);
    [Vec3::new(x.x, y.x, z.x), Vec3::new(x.y, y.y, z.y), Vec3::new(x.z, y.z, z.z)]
}

/// The column-major transform that lays `face` on the bed with `centre` above the origin.
fn bed_matrix(face: PrintFace, centre: Vec3) -> [[f64; 4]; 4] {
    let r = turn_down(face.normal);
    let apply = |p: Vec3| Vec3::new(r[0].dot(p), r[1].dot(p), r[2].dot(p));
    let c = apply(centre);
    let z = apply(face.point).z;
    let t = Vec3::new(-c.x, -c.y, -z);
    [[r[0].x, r[1].x, r[2].x, 0.], [r[0].y, r[1].y, r[2].y, 0.], [r[0].z, r[1].z, r[2].z, 0.], [t.x, t.y, t.z, 1.]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    /// A box `L` x 10 x 5 (L = 20 mm) from the origin, called Block.
    fn block() -> Session {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "L", "expression": "20 mm"}));
        run(&mut s, "solid.box", json!({"length": "L", "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Block"}));
        s
    }

    /// Lay every body of `s` on its print face, as a slicer export does: Block's box and centre
    /// of mass afterwards, and what was reported.
    fn laid(s: &Session) -> (solidcraft_geom::Aabb3, Vec3, Laid) {
        let mut state = s.doc.painted(&s.world_state().unwrap());
        let laid = lay_on_print_faces(s, &mut state, &[], &[]);
        let block = state.bodies.iter().find(|b| b.name == "Block").expect("Block");
        let m = solidcraft_kernel::measure_mass(&block.body).expect("measure");
        (m.bbox, m.centroid, laid)
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// The bodies named: each one's box after `lay_on_print_faces` with `parts`, and what was reported.
    fn laid_parts(s: &Session, parts: &[(String, Vec<String>)], names: &[&str]) -> (Vec<solidcraft_geom::Aabb3>, Laid) {
        let mut state = s.doc.painted(&s.world_state().unwrap());
        let laid = lay_on_print_faces(s, &mut state, &[], parts);
        let boxes = names
            .iter()
            .map(|n| solidcraft_kernel::measure_mass(&state.bodies.iter().find(|b| b.name == *n).expect("the body").body).expect("measure").bbox)
            .collect();
        (boxes, laid)
    }

    #[test]
    fn a_part_of_a_3mf_object_keeps_its_place_in_the_object() {
        // With `objects: component` the bodies of a component are the parts of one object:
        // turning one of them on its own would pull it out of the others. The object is laid on
        // the print face of its one part that has one, all its parts together (#27495): Bar,
        // floating 3 mm above Block, is still 3 mm from it afterwards.
        let mut s = block();
        run(&mut s, "solid.box", json!({"length": 4, "width": 10, "height": 2, "corner": [0, 0, 8], "operation": "new", "body_name": "Bar"}));
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        let parts = [("Bracket".to_string(), vec!["Block".to_string(), "Bar".to_string()])];
        let (boxes, laid) = laid_parts(&s, &parts, &["Block", "Bar"]);
        assert_eq!(laid.bodies, ["Block"], "{:?}", laid.warnings);
        assert!(laid.warnings.is_empty(), "{:?}", laid.warnings);
        let [block, bar] = boxes.as_slice() else { panic!("two boxes") };
        // Block's +X face is down: it stands 20 mm high on Z = 0, 5 mm thick along X.
        assert!(near(block.min.z, 0.) && near(block.max.z, 20.) && near(block.max.x - block.min.x, 5.), "{block:?}");
        // Bar went with it: still 3 mm beyond Block's top face (now a side), and as long as before.
        let gap = (bar.min.x - block.max.x).max(block.min.x - bar.max.x);
        assert!(near(gap, 3.) && near(bar.max.z - bar.min.z, 4.), "{bar:?} {block:?}");

        // Print faces on two parts: neither says which way is down, so the object stays as it lies.
        run(&mut s, "body.print_face", json!({"body": "Bar", "point": [4, 5, 9]}));
        let (boxes, laid) = laid_parts(&s, &parts, &["Block", "Bar"]);
        assert!(laid.bodies.is_empty(), "{:?}", laid.bodies);
        assert_eq!(laid.warnings.len(), 2, "{:?}", laid.warnings);
        assert!(laid.warnings.iter().all(|w| w.contains("Bracket") && w.contains("several parts")), "{:?}", laid.warnings);
        let [block, bar] = boxes.as_slice() else { panic!("two boxes") };
        assert!(near(block.min.x, 0.) && near(block.max.x, 20.) && near(block.max.z, 5.), "{block:?}");
        assert!(near(bar.min.z, 8.) && near(bar.max.z, 10.), "{bar:?}");
    }

    #[test]
    fn a_side_face_is_laid_down_at_z_0_with_the_centre_of_mass_over_the_origin() {
        let mut s = block();
        let reply = run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        assert!(reply["face"].is_string(), "{reply}");
        let (bbox, centre, laid) = laid(&s);
        assert_eq!(laid.bodies, ["Block"]);
        assert!(laid.warnings.is_empty(), "{:?}", laid.warnings);
        // The 10 x 5 end face is on the bed, so the 20 mm length now stands up.
        assert!(near(bbox.min.z, 0.) && near(bbox.max.z, 20.), "{bbox:?}");
        assert!(near(centre.x, 0.) && near(centre.y, 0.) && near(centre.z, 10.), "{centre:?}");
        assert!(near((bbox.max.x - bbox.min.x) * (bbox.max.y - bbox.min.y), 50.), "{bbox:?}");
        // The design itself has not moved.
        let m = solidcraft_kernel::measure_mass(&s.model.state().bodies[0].body).expect("measure");
        assert!(near(m.bbox.min.x, 0.) && near(m.bbox.max.x, 20.) && near(m.bbox.max.z, 5.), "{:?}", m.bbox);
    }

    #[test]
    fn a_face_that_points_up_is_turned_over() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        let (bbox, centre, laid) = laid(&s);
        assert_eq!(laid.bodies, ["Block"]);
        assert!(near(bbox.min.z, 0.) && near(bbox.max.z, 5.), "{bbox:?}");
        assert!(near(bbox.max.x - bbox.min.x, 20.) && near(bbox.max.y - bbox.min.y, 10.), "{bbox:?}");
        assert!(near(centre.x, 0.) && near(centre.y, 0.) && near(centre.z, 2.5), "{centre:?}");
    }

    #[test]
    fn the_print_face_follows_the_body_through_a_rebuild() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        run(&mut s, "parameters.change", json!({"name": "L", "expression": "30 mm"}));
        let (bbox, centre, laid) = laid(&s);
        assert!(laid.warnings.is_empty(), "{:?}", laid.warnings);
        assert!(near(bbox.min.z, 0.) && near(bbox.max.z, 30.), "{bbox:?}");
        assert!(near(centre.x, 0.) && near(centre.y, 0.) && near(centre.z, 15.), "{centre:?}");
    }

    #[test]
    fn without_a_print_face_the_body_is_exported_as_it_lies() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        let reply = run(&mut s, "body.print_face", json!({"body": "Block"}));
        assert!(reply.get("face").is_none(), "{reply}");
        assert!(s.doc.print_faces.is_empty());
        let (bbox, _, laid) = laid(&s);
        assert!(laid.bodies.is_empty() && laid.warnings.is_empty());
        assert!(near(bbox.min.x, 0.) && near(bbox.max.x, 20.) && near(bbox.min.z, 0.) && near(bbox.max.z, 5.), "{bbox:?}");
    }

    #[test]
    fn a_print_face_that_was_cut_away_is_reported_and_the_body_exported_as_it_lies() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        // A cut takes the top 2 mm off: the marked face is gone; the new top is the cut's.
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 5, "corner": [-5, -5, 3], "operation": "cut"}));
        let (bbox, _, laid) = laid(&s);
        assert!(laid.bodies.is_empty());
        assert_eq!(laid.warnings.len(), 1, "{:?}", laid.warnings);
        assert!(laid.warnings[0].contains("Block"), "{:?}", laid.warnings);
        assert!(near(bbox.min.x, 0.) && near(bbox.max.z, 3.), "{bbox:?}");
    }

    #[test]
    fn print_faces_says_which_bodies_have_one_and_changes_nothing() {
        let mut s = block();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0], "body_name": "Spacer"}));
        let undo = s.undo.len();
        let r = run(&mut s, "body.print_faces", json!({}));
        assert_eq!(r["all_set"], false, "{r}");
        assert_eq!(r["bodies"], json!([{"body": "Block", "status": "none"}, {"body": "Spacer", "status": "none"}]), "{r}");

        let marked = run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        let undo_after_mark = s.undo.len();
        let r = run(&mut s, "body.print_faces", json!({}));
        assert_eq!(r["bodies"][0]["status"], "set", "{r}");
        assert_eq!(r["bodies"][0]["face"], marked["face"], "{r}");
        assert_eq!(r["bodies"][1]["status"], "none", "{r}");
        assert_eq!(r["all_set"], false, "{r}");

        // Only the bodies asked for, in the order asked for.
        let r = run(&mut s, "body.print_faces", json!({"bodies": ["Block"]}));
        assert_eq!(r["all_set"], true, "{r}");
        assert_eq!(r["bodies"].as_array().map(Vec::len), Some(1), "{r}");
        run(&mut s, "body.print_face", json!({"body": "Spacer", "point": [42.5, 2.5, 0]}));
        let r = run(&mut s, "body.print_faces", json!({"bodies": ["Spacer", "Block"]}));
        assert_eq!(r["bodies"][0]["body"], "Spacer", "{r}");
        assert_eq!(r["all_set"], true, "{r}");

        // Checking is not an undo step and changes no print face.
        assert!(undo < undo_after_mark);
        let before = s.doc.print_faces.clone();
        let steps = s.undo.len();
        run(&mut s, "body.print_faces", json!({}));
        assert_eq!(s.undo.len(), steps);
        assert_eq!(s.doc.print_faces, before);
    }

    #[test]
    fn print_faces_reports_a_face_that_was_cut_away_as_lost() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 5, "corner": [-5, -5, 3], "operation": "cut"}));
        let r = run(&mut s, "body.print_faces", json!({"bodies": ["Block"]}));
        let b = &r["bodies"][0];
        assert_eq!(b["status"], "lost", "{r}");
        assert!(b["face"].is_string() && b["problem"].as_str().is_some_and(|p| !p.is_empty()), "{r}");
        assert_eq!(r["all_set"], false, "{r}");
    }

    #[test]
    fn print_faces_refuses_an_unknown_body_or_a_bad_list_and_is_false_with_no_bodies() {
        let mut s = block();
        let e = s.execute("body.print_faces", &json!({"bodies": ["Bracket"]})).unwrap_err().to_string();
        assert!(e.contains("Bracket"), "{e}");
        let e = s.execute("body.print_faces", &json!({"bodies": 3})).unwrap_err().to_string();
        assert!(e.contains("bodies"), "{e}");
        let e = s.execute("body.print_faces", &json!({"bodies": [1]})).unwrap_err().to_string();
        assert!(e.contains("bodies"), "{e}");
        let r = run(&mut Session::default(), "body.print_faces", json!({}));
        assert_eq!(r, json!({"bodies": [], "all_set": false}));
    }

    #[test]
    fn print_faces_takes_one_name_as_a_list_of_one_with_strict_checks_too() {
        // A plain name is the repository's shorthand for a list of one (`params::string_list`);
        // the contract accepts it as well, so strict parameter checks don't refuse it.
        for check in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
            let mut s = block();
            s.param_check = check;
            let r = run(&mut s, "body.print_faces", json!({"bodies": "Block"}));
            assert_eq!(r["bodies"], json!([{"body": "Block", "status": "none"}]), "{check:?}: {r}");
            let e = s.execute("body.print_faces", &json!({"bodies": 3})).unwrap_err().to_string();
            assert!(e.contains("bodies"), "{check:?}: {e}");
        }
    }

    #[test]
    fn a_print_face_is_saved_with_the_design_and_an_older_design_has_none() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        let saved = serde_json::to_value(&*s.doc).expect("save");
        assert!(saved["print_faces"]["Block"].is_object(), "{}", saved["print_faces"]);
        let opened: solidcraft_doc::Document = serde_json::from_value(saved.clone()).expect("open");
        assert_eq!(opened.print_faces, s.doc.print_faces);
        let mut older = saved;
        older.as_object_mut().expect("object").remove("print_faces");
        let opened: solidcraft_doc::Document = serde_json::from_value(older).expect("open");
        assert!(opened.print_faces.is_empty());
    }

    /// A file in a fresh folder of the system's temporary folder, for `case`.
    fn temp_file(case: &str) -> String {
        let dir = std::env::temp_dir().join(format!("solidcraft-print-faces-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temporary folder");
        dir.join("block.solidcraft").to_string_lossy().into_owned()
    }

    #[test]
    fn without_keep_print_faces_a_save_leaves_them_out_and_the_session_keeps_them() {
        let mut s = block();
        s.keep_print_faces = false;
        let path = temp_file("save");
        // A design without a print face saves with nothing to say about them.
        let plain = run(&mut s, "file.save", json!({"path": path}));
        assert_eq!(plain["print_faces_left_out"], json!([]), "{plain}");
        let set = run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        assert_eq!(set["saved_with_design"], json!(false), "saves leave it out: {set}");
        let saved = run(&mut s, "file.save", json!({"path": path}));
        // The reply says which print faces the file left out (#30189).
        assert_eq!(saved["print_faces_left_out"], json!(["Block"]), "{saved}");
        // The design on screen still has it, and is not left with unsaved changes.
        assert!(s.doc.print_faces.contains_key("Block"));
        assert!(!s.is_dirty());
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert!(opened.doc.print_faces.is_empty(), "the file has no print face");
        assert_eq!(opened.doc.features.len(), s.doc.features.len());
        assert_eq!(opened.doc.params, s.doc.params);
        // With keep_print_faces on (the engine's default), the file keeps it, as before.
        s.keep_print_faces = true;
        let kept = run(&mut s, "file.save", json!({"path": path}));
        assert_eq!(kept["print_faces_left_out"], json!([]), "{kept}");
        let set = run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        assert_eq!(set["saved_with_design"], json!(true), "{set}");
        let cleared = run(&mut s, "body.print_face", json!({"body": "Block"}));
        assert_eq!(cleared["saved_with_design"], json!(true), "{cleared}");
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        run(&mut s, "file.save", json!({"path": path}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert_eq!(opened.doc.print_faces, s.doc.print_faces);
    }

    #[test]
    fn a_design_saved_with_print_faces_opens_without_them_unless_they_are_kept() {
        let mut s = block();
        run(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Brass"}));
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        // Saved as an older version saved it: with the print face in the file.
        let path = temp_file("older");
        run(&mut s, "file.save", json!({"path": path}));
        let mut opened = Session { keep_print_faces: false, ..Session::default() };
        let reply = run(&mut opened, "doc.open", json!({"path": path}));
        assert!(opened.doc.print_faces.is_empty(), "the stored print face is dropped as the design opens");
        // The reply says which print faces were left out (#30189).
        assert_eq!(reply["print_faces_left_out"], json!(["Block"]), "{reply}");
        assert!(!opened.is_dirty(), "dropping it is not an unsaved change");
        assert!(opened.undo.is_empty(), "nor a step to undo");
        // Everything else the file holds is there.
        assert_eq!(opened.doc.features.len(), s.doc.features.len());
        assert_eq!(opened.doc.params, s.doc.params);
        assert_eq!(opened.doc.materials, s.doc.materials);
        assert_eq!(opened.model.state().bodies.len(), 1);
        // The setting is the user's: it survives the open.
        assert!(!opened.keep_print_faces);
        // Kept, the design opens with its print face.
        let mut kept = Session::default();
        let reply = run(&mut kept, "doc.open", json!({"path": path}));
        assert_eq!(kept.doc.print_faces, s.doc.print_faces);
        assert_eq!(reply["print_faces_left_out"], json!([]), "{reply}");
    }

    /// The left-out lists name only bodies the design shows, by the names it shows them under
    /// (#30189): a removed body's print face is not named, on a save or an open.
    #[test]
    fn the_left_out_lists_name_only_bodies_the_design_shows() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0], "body_name": "Other"}));
        run(&mut s, "solid.remove", json!({"bodies": ["Block"]}));
        assert!(s.doc.print_faces.contains_key("Block"), "the removed body's print face stays in the design");
        // Kept, the file holds it; not kept, the save and the open name nothing.
        let path = temp_file("removed");
        run(&mut s, "file.save", json!({"path": path}));
        s.keep_print_faces = false;
        let saved = run(&mut s, "file.save", json!({"path": path, "overwrite": true}));
        assert_eq!(saved["print_faces_left_out"], json!([]), "{saved}");
        let mut opened = Session { keep_print_faces: false, ..Session::default() };
        let reply = run(&mut opened, "doc.open", json!({"path": path}));
        assert_eq!(reply["print_faces_left_out"], json!([]), "{reply}");
    }

    /// A component placed twice: each placement of its body is named as the design shows it.
    #[test]
    fn the_left_out_list_names_each_placement_of_a_body() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Block"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [50, 0, 0]}));
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        let shown: Vec<String> = s.world_state().map(|w| w.bodies.iter().map(|b| b.name.clone()).collect()).unwrap_or_default();
        assert_eq!(shown.len(), 2, "{shown:?}");
        s.keep_print_faces = false;
        let saved = run(&mut s, "file.save", json!({"path": temp_file("placed")}));
        assert_eq!(saved["print_faces_left_out"], json!(shown), "{saved}");
    }

    /// `name` in a fresh folder of the system's temporary folder, for `case`.
    fn temp_path(case: &str, name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("solidcraft-lay-on-print-faces-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temporary folder");
        dir.join(name).to_string_lossy().into_owned()
    }

    /// The box around every triangle of the STL file at `path`, in mm.
    fn stl_box(path: &str) -> ([f64; 3], [f64; 3]) {
        let triangles = solidcraft_io::read_stl(&std::fs::read(path).expect("the STL file")).expect("an STL file");
        assert!(!triangles.is_empty(), "{path} has no triangles");
        let (mut min, mut max) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in triangles.iter().flatten() {
            for k in 0..3 {
                min[k] = min[k].min(f64::from(p[k]));
                max[k] = max[k].max(f64::from(p[k]));
            }
        }
        (min, max)
    }

    /// Near enough for a coordinate an STL file holds as an f32.
    fn near_f32(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn an_stl_export_lays_the_body_on_its_print_face_only_when_asked() {
        // The 10 x 5 end at X = 20 is the print face, so laid the 20 mm length stands up at Z = 0,
        // centred on the origin in X and Y.
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        let undo = s.undo.len();
        let laid_box = |(min, max): ([f64; 3], [f64; 3])| {
            near_f32(min[2], 0.)
                && near_f32(max[2], 20.)
                && near_f32(min[0] + max[0], 0.)
                && near_f32(min[1] + max[1], 0.)
                && near_f32((max[0] - min[0]) * (max[1] - min[1]), 50.)
        };
        for (id, name, extra) in [
            ("file.export_stl", "a.stl", json!({})),
            ("file.export", "b.stl", json!({})),
            ("file.export", "c.stl", json!({"format": "stla"})),
            ("file.save_mesh", "d.stl", json!({})),
            ("file.save_mesh", "e.stl", json!({"format": "stl", "ascii": true})),
        ] {
            let path = temp_path("stl", name);
            let mut p = json!({"path": path, "lay_on_print_faces": true});
            p.as_object_mut().expect("object").extend(extra.as_object().expect("object").clone());
            let reply = run(&mut s, id, p);
            assert_eq!(reply["print_faces"], json!(["Block"]), "{id}: {reply}");
            assert!(reply.get("warnings").is_none(), "{id}: {reply}");
            let bbox = stl_box(&path);
            assert!(laid_box(bbox), "{id} {name}: {bbox:?}");
            // Without the key, or with it false, the body is written as it lies in the design.
            for lay in [json!(null), json!(false)] {
                let path = temp_path("stl-as-it-lies", name);
                let mut p = json!({"path": path, "lay_on_print_faces": lay});
                p.as_object_mut().expect("object").extend(extra.as_object().expect("object").clone());
                let reply = run(&mut s, id, p);
                assert!(reply.get("print_faces").is_none(), "{id}: {reply}");
                let (min, max) = stl_box(&path);
                assert!(near_f32(min[0], 0.) && near_f32(max[0], 20.) && near_f32(min[2], 0.) && near_f32(max[2], 5.), "{id}: {min:?} {max:?}");
            }
        }
        // The design itself has not moved, and nothing was added to undo.
        assert_eq!(s.undo.len(), undo);
        let m = solidcraft_kernel::measure_mass(&s.model.state().bodies[0].body).expect("measure");
        assert!(near(m.bbox.min.x, 0.) && near(m.bbox.max.x, 20.) && near(m.bbox.max.z, 5.), "{:?}", m.bbox);
    }

    #[test]
    fn a_3mf_export_reports_the_bodies_it_laid_on_their_print_face() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        for (id, name) in [("file.export_3mf", "a.3mf"), ("file.export", "b.3mf"), ("file.save_mesh", "c.3mf")] {
            let path = temp_path("3mf", name);
            let reply = run(&mut s, id, json!({"path": path, "lay_on_print_faces": true}));
            assert_eq!(reply["print_faces"], json!(["Block"]), "{id}: {reply}");
            assert!(std::fs::metadata(&path).is_ok_and(|m| m.len() > 0), "{id}: {path}");
        }
    }

    /// How many sides of `triangles` are not shared by exactly two triangles running opposite
    /// ways, corners compared as the file stores them: an open or non-manifold mesh has some.
    fn unmatched_sides(triangles: &[[[f32; 3]; 3]]) -> usize {
        // Adding 0 turns -0 into 0, so a corner on Z = 0 has one key.
        let key = |p: [f32; 3]| p.map(|v| (v + 0.).to_bits());
        let mut sides: std::collections::HashMap<([u32; 3], [u32; 3]), (usize, i64)> = std::collections::HashMap::new();
        for t in triangles {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (a, b) = (key(a), key(b));
                let side = sides.entry((a.min(b), a.max(b))).or_default();
                side.0 += 1;
                side.1 += if a < b { 1 } else { -1 };
            }
        }
        sides.values().filter(|&&(uses, turn)| uses != 2 || turn != 0).count()
    }

    /// Every triangle of the STL or 3MF file at `path`, its corners as the file stores them.
    fn mesh_triangles(path: &str) -> Vec<[[f32; 3]; 3]> {
        let bytes = std::fs::read(path).expect("the mesh file");
        if path.ends_with(".stl") {
            return solidcraft_io::read_stl(&bytes).expect("an STL file");
        }
        let (objects, _) = solidcraft_io::read_3mf(&bytes).expect("a 3MF file");
        objects
            .iter()
            .flat_map(|o| {
                o.triangles.iter().map(|t| {
                    t.map(|i| {
                        let p = o.positions[i as usize];
                        [p.x as f32, p.y as f32, p.z as f32]
                    })
                })
            })
            .collect()
    }

    #[test]
    fn a_body_laid_on_its_print_face_is_written_as_a_closed_mesh() {
        // A 3MF laid on its print face for a slicer had open and non-manifold sides where the
        // same body written as it lies had none (#13151). Laying turns the exact body before it
        // is meshed, so the file holds the same closed surface, turned: every side of a triangle
        // is shared with exactly one other triangle, running the other way. A 40 x 30 x 10 block
        // with its four upright edges rounded (curved faces), laid on its long side (a quarter
        // turn), and one with its top back edge chamfered 3 mm, laid on the 45° face (a turn about
        // a slanted axis). Both formats a slicer is sent.
        let cases = [
            ("solid.fillet", json!({"edges": [[40, 30, 5], [0, 30, 5], [40, 0, 5], [0, 0, 5]], "radius": 4}), [20., 0., 5.]),
            ("solid.chamfer", json!({"edges": [[20, 30, 10]], "distance": 3}), [20., 28.5, 8.5]),
        ];
        for (edit, params, point) in cases {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
            run(&mut s, edit, params);
            run(&mut s, "body.print_face", json!({"body": "Block", "point": point}));
            for (id, name) in [("file.export_3mf", "laid.3mf"), ("file.export_stl", "laid.stl")] {
                let path = temp_path("closed", name);
                let reply = run(&mut s, id, json!({"path": path, "lay_on_print_faces": true}));
                assert_eq!(reply["print_faces"], json!(["Block"]), "{edit} {id}: {reply}");
                assert!(reply.get("warnings").is_none(), "{edit} {id}: {reply}");
                let triangles = mesh_triangles(&path);
                assert!(!triangles.is_empty(), "{edit} {id}: no triangles");
                assert_eq!(unmatched_sides(&triangles), 0, "{edit} {id}: {} triangles", triangles.len());
                // The count sees a hole: one triangle fewer leaves its three sides open.
                assert_eq!(unmatched_sides(&triangles[1..]), 3, "{edit} {id}");
                let lowest = triangles.iter().flatten().map(|p| f64::from(p[2])).fold(f64::INFINITY, f64::min);
                assert!(near_f32(lowest, 0.), "{edit} {id}: the print face is at Z = {lowest}");
            }
        }
    }

    #[test]
    fn an_export_with_lay_on_print_faces_writes_a_body_without_one_as_it_lies() {
        // A second body with no print face lies where it is; a print face cut away is reported.
        let mut s = block();
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [50, 0, 0], "body_name": "Cube", "operation": "new"}));
        let path = temp_path("none", "cube.stl");
        let reply = run(&mut s, "file.export_stl", json!({"path": path, "bodies": ["Cube"], "lay_on_print_faces": true}));
        assert!(reply.get("print_faces").is_none() && reply.get("warnings").is_none(), "{reply}");
        let (min, max) = stl_box(&path);
        assert!(near_f32(min[0], 50.) && near_f32(max[0], 54.) && near_f32(max[2], 4.), "{min:?} {max:?}");
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 5, "corner": [-5, -5, 3], "operation": "cut"}));
        let path = temp_path("cut", "block.stl");
        let reply = run(&mut s, "file.export_stl", json!({"path": path, "bodies": ["Block"], "lay_on_print_faces": true}));
        assert!(reply.get("print_faces").is_none(), "{reply}");
        assert!(reply["warnings"].as_array().is_some_and(|w| w.len() == 1 && w[0].as_str().is_some_and(|w| w.contains("Block"))), "{reply}");
        let (min, max) = stl_box(&path);
        assert!(near_f32(min[0], 0.) && near_f32(max[0], 20.) && near_f32(max[2], 3.), "{min:?} {max:?}");
    }

    #[test]
    fn lay_on_print_faces_is_refused_for_a_format_that_is_not_printed_or_a_value_that_is_not_true_or_false() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        for (id, name, lay) in [
            ("file.export", "a.step", json!(true)),
            ("file.export", "a.obj", json!(true)),
            ("file.export", "a.glb", json!(true)),
            ("file.export", "a.json", json!(true)),
            ("file.export", "a.urdf", json!(true)),
            ("file.export", "a.sdf", json!(true)),
            ("file.export", "b.stl", json!("yes")),
            ("file.export_stl", "c.stl", json!(1)),
            ("file.export_3mf", "d.3mf", json!([true])),
            ("file.save_mesh", "e.stl", json!({})),
        ] {
            let path = temp_path("refused", name);
            let e = s.execute(id, &json!({"path": path, "lay_on_print_faces": lay})).expect_err(id).to_string();
            assert!(e.contains("lay_on_print_faces"), "{id} {name}: {e}");
            assert!(std::fs::metadata(&path).is_err(), "{id} {name}: a refused export writes nothing");
        }
        // MJCF is named by its format: it was written unlaid, the flag ignored.
        let path = temp_path("refused", "robot.xml");
        let e = s.execute("file.export", &json!({"path": path, "format": "mjcf", "lay_on_print_faces": true})).expect_err("mjcf").to_string();
        assert!(e.contains("lay_on_print_faces"), "mjcf: {e}");
        assert!(std::fs::metadata(&path).is_err(), "mjcf: a refused export writes nothing");
        // False is accepted for any format: the file is written as the design has it.
        let path = temp_path("false", "a.step");
        run(&mut s, "file.export", json!({"path": path, "lay_on_print_faces": false}));
        assert!(std::fs::metadata(&path).is_ok());
    }

    #[test]
    fn renaming_the_body_keeps_its_print_face() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [10, 5, 5]}));
        run(&mut s, "body.rename", json!({"body": "Block", "name": "Lid"}));
        assert!(s.doc.print_faces.contains_key("Lid") && !s.doc.print_faces.contains_key("Block"));
        assert_eq!(s.doc.print_faces["Lid"].body, "Lid");
    }

    /// Every body laid on its print face: (name, box, centre of mass) of those laid.
    fn all_laid(s: &Session) -> Vec<(String, solidcraft_geom::Aabb3, Vec3)> {
        let mut state = s.doc.painted(&s.world_state().unwrap());
        let laid = lay_on_print_faces(s, &mut state, &[], &[]);
        assert!(laid.warnings.is_empty(), "{:?}", laid.warnings);
        laid.bodies
            .iter()
            .map(|name| {
                let b = state.bodies.iter().find(|b| &b.name == name).expect("laid body");
                let m = solidcraft_kernel::measure_mass(&b.body).expect("measure");
                (name.clone(), m.bbox, m.centroid)
            })
            .collect()
    }

    #[test]
    fn a_copy_keeps_the_print_face_of_the_body_it_was_copied_from() {
        let mut s = block();
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [0, 50, 0], "copy": true}));
        assert_eq!(s.doc.print_faces.len(), 2, "{:?}", s.doc.print_faces.keys().collect::<Vec<_>>());
        let laid = all_laid(&s);
        assert_eq!(laid.len(), 2, "{laid:?}");
        for (name, bbox, centre) in &laid {
            assert!(near(bbox.min.z, 0.) && near(bbox.max.z, 20.), "{name}: {bbox:?}");
            assert!(near(centre.x, 0.) && near(centre.y, 0.), "{name}: {centre:?}");
        }
    }

    #[test]
    fn a_mirrored_copy_keeps_the_mirrored_print_face() {
        let mut s = block();
        // The end at X = 20; its mirror image in YZ is the copy's end at X = -20.
        run(&mut s, "body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]}));
        run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ"}));
        assert_eq!(s.doc.print_faces.len(), 2, "{:?}", s.doc.print_faces.keys().collect::<Vec<_>>());
        let copy = s.doc.print_faces.keys().find(|k| *k != "Block").expect("the copy's print face").clone();
        let world = s.world_state().unwrap();
        let body = world.body(&copy).expect("copy");
        let face = s.doc.print_face(&world, body).expect("marked").expect("found");
        assert!(near(face.point.x, -20.) && near(face.normal.x, -1.), "{face:?}");
        let laid = all_laid(&s);
        assert_eq!(laid.len(), 2, "{laid:?}");
        for (name, bbox, _) in &laid {
            assert!(near(bbox.min.z, 0.) && near(bbox.max.z, 20.), "{name}: {bbox:?}");
        }
    }

    /// An opposite-hand part is a mirrored copy of its source's bodies, so it keeps their print faces.
    #[test]
    fn an_opposite_hand_component_keeps_the_mirrored_print_face() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Arm"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [10, 0, 0], "body_name": "ArmBody"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "body.print_face", json!({"body": "ArmBody", "point": [30, 5, 2.5]}));
        run(&mut s, "component.mirror", json!({"components": ["Arm"], "plane": "YZ", "as": "opposite_hand"}));
        assert_eq!(s.doc.print_faces.len(), 2, "{:?}", s.doc.print_faces.keys().collect::<Vec<_>>());
        let copy = s.doc.print_faces.keys().find(|k| *k != "ArmBody").expect("the copy's print face").clone();
        let world = s.world_state().unwrap();
        let body = world.bodies.iter().find(|b| b.definition_name() == copy).expect("copy");
        let face = s.doc.print_face(&world, body).expect("marked").expect("found");
        assert!(near(face.point.x, -30.) && near(face.normal.x, -1.), "{face:?}");
        let laid = all_laid(&s);
        assert_eq!(laid.len(), 2, "{laid:?}");
        for (name, bbox, _) in &laid {
            assert!(near(bbox.min.z, 0.) && near(bbox.max.z, 20.), "{name}: {bbox:?}");
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.print_faces.keys().collect::<Vec<_>>(), ["ArmBody"]);
    }

    #[test]
    fn a_copy_of_a_body_without_a_print_face_gets_none() {
        let mut s = block();
        run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [0, 50, 0], "copy": true}));
        run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "XZ"}));
        assert!(s.doc.print_faces.is_empty());
    }

    #[test]
    fn a_point_off_the_body_or_a_body_that_is_not_there_is_refused() {
        let mut s = block();
        assert!(s.execute("body.print_face", &json!({"body": "Block", "point": [100, 100, 100]})).is_err());
        assert!(s.execute("body.print_face", &json!({"body": "Nope", "point": [10, 5, 5]})).is_err());
        assert!(s.execute("body.print_face", &json!({"body": "Block", "point": "top"})).is_err());
        assert!(s.doc.print_faces.is_empty());
    }

    /// A tray with an insert standing in it and a lid on it, a pin lying on its side, a clip turned
    /// 35 degrees far from the origin and a ball in the tray: what a design to print looks like.
    /// The lid is to be printed upside down and the clip flat.
    fn print_kit() -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "Tray"}));
        run(&mut s, "solid.box", json!({"length": 57, "width": 37, "height": 18, "corner": [1.5, 1.5, 2], "operation": "cut", "targets": ["Tray"]}));
        for (name, size, corner) in
            [("Insert", [20, 10, 8], [10., 10., 2.]), ("Lid", [60, 40, 3], [0., 0., 20.]), ("Clip", [30, 8, 4], [1000., -700., 300.])]
        {
            let [l, w, h] = size;
            run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h, "corner": corner, "operation": "new", "body_name": name}));
        }
        run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 30, "base": [0, 20, 40], "axis": "X", "operation": "new", "body_name": "Pin"}));
        run(&mut s, "solid.sphere", json!({"radius": 7, "center": [50, 20, 10], "operation": "new", "body_name": "Ball"}));
        run(&mut s, "body.print_face", json!({"body": "Lid", "point": [30, 20, 23]}));
        run(&mut s, "body.print_face", json!({"body": "Clip", "point": [1015, -696, 304]}));
        run(&mut s, "solid.move", json!({"bodies": ["Clip"], "axis": [1, 1, 0], "angle": "35 deg"}));
        s
    }

    /// The separate surfaces of a mesh file: each one's box and the volume it encloses.
    fn shells(path: &str) -> Vec<(Aabb3, f64)> {
        let triangles = mesh_triangles(path);
        let mut owner: Vec<usize> = (0..triangles.len()).collect();
        fn root(owner: &mut [usize], mut i: usize) -> usize {
            while owner[i] != i {
                owner[i] = owner[owner[i]];
                i = owner[i];
            }
            i
        }
        let mut first: std::collections::HashMap<[u32; 3], usize> = std::collections::HashMap::new();
        for (i, t) in triangles.iter().enumerate() {
            for p in t {
                // (0.0 and -0.0 are one coordinate)
                let j = *first.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(i);
                let (a, b) = (root(&mut owner, i), root(&mut owner, j));
                owner[a] = b;
            }
        }
        let mut shells: std::collections::BTreeMap<usize, (Aabb3, f64)> = std::collections::BTreeMap::new();
        for (i, t) in triangles.iter().enumerate() {
            let [a, b, c] = t.map(|p| Vec3::new(p[0].into(), p[1].into(), p[2].into()));
            let shell = shells.entry(root(&mut owner, i)).or_insert((Aabb3::EMPTY, 0.));
            for p in [a, b, c] {
                shell.0.add(p);
            }
            shell.1 += a.dot(b.cross(c)) / 6.;
        }
        shells.into_values().collect()
    }

    /// The clear distance between two boxes seen from above: negative when one lies over the other.
    fn beside(a: &Aabb3, b: &Aabb3) -> f64 {
        let along = |a0: f64, a1: f64, b0: f64, b1: f64| (b0 - a1).max(a0 - b1);
        along(a.min.x, a.max.x, b.min.x, b.max.x).max(along(a.min.y, a.max.y, b.min.y, b.max.y))
    }

    /// #36380: with `lay_on_print_faces` alone every part laid on its print face lands on the origin.
    /// `side_by_side` writes the same six parts, whole and turned the same way, each on the bed and
    /// at least the gap from every other, in STL and 3MF and from every command that writes them; the
    /// design keeps them where they are.
    #[test]
    fn an_export_lays_the_parts_out_side_by_side() {
        let mut s = print_kit();
        let volume =
            |s: &Session, name: &str| solidcraft_kernel::measure_mass(&s.world_state().unwrap().body(name).expect("the body").body).expect("measure");
        let names = ["Tray", "Insert", "Lid", "Clip", "Pin", "Ball"];
        let before: Vec<_> = names.iter().map(|n| volume(&s, n)).collect();
        let undo = s.undo.len();
        // Height on the bed: the lid upside down is as high as before, the turned clip is flat again.
        let mut want: Vec<(f64, f64)> = before.iter().zip([20., 8., 3., 4., 6., 14.]).map(|(m, high)| (m.volume, high)).collect();
        want.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (id, file) in [("file.export_stl", "a.stl"), ("file.export", "b.3mf"), ("file.export_3mf", "c.3mf"), ("file.save_mesh", "d.stl")] {
            let path = temp_path("beside", file);
            let r = run(&mut s, id, json!({"path": path, "side_by_side": true}));
            assert_eq!(r["print_faces"], json!(["Lid", "Clip"]), "{id}: {r}");
            assert!(r.get("warnings").is_none(), "{id}: {r}");
            let mut shells = shells(&path);
            shells.sort_by(|a, b| a.1.total_cmp(&b.1));
            assert_eq!((shells.len(), &r["side_by_side"]["parts"]), (6, &json!(6)), "{id}: {r}");
            let mut whole = Aabb3::EMPTY;
            for (i, ((b, v), (volume, high))) in shells.iter().zip(&want).enumerate() {
                assert!((v - volume).abs() < 0.01 * volume, "{id}: a part of {v} mm3 for {volume}");
                assert!(b.min.z.abs() < 0.02 && (b.max.z - high).abs() < 0.02, "{id}: {b:?} is not {high} high on the bed");
                for (other, _) in &shells[i + 1..] {
                    assert!(beside(b, other) > SIDE_GAP - 1e-3, "{id}: {b:?} and {other:?}");
                }
                whole = whole.union(b);
            }
            for (key, size, middle) in
                [("width", whole.max.x - whole.min.x, whole.max.x + whole.min.x), ("depth", whole.max.y - whole.min.y, whole.max.y + whole.min.y)]
            {
                assert!((r["side_by_side"][key].as_f64().unwrap() - size).abs() < 0.02 && middle.abs() < 0.02, "{id}: {key} {r} for {whole:?}");
            }
        }
        for (name, was) in names.iter().zip(&before) {
            let now = volume(&s, name);
            assert_eq!((now.bbox.min, now.bbox.max), (was.bbox.min, was.bbox.max), "{name} moved in the design");
        }
        assert_eq!(s.undo.len(), undo);
        // The print faces alone: the lid and the clip lie over each other.
        let laid = all_laid(&s);
        assert!(laid.len() == 2 && beside(&laid[0].1, &laid[1].1) < 0., "{laid:?}");
    }

    /// The parts of a 3MF object stay where they are to each other, and the object is laid out as one: the insert is
    /// still 10 mm from the tray's corner and 2 mm above its floor.
    #[test]
    fn an_object_with_parts_is_laid_out_side_by_side_as_one() {
        let s = print_kit();
        let mut state = s.doc.painted(&s.world_state().unwrap());
        let parts = [("Box".to_string(), vec!["Tray".to_string(), "Insert".to_string()])];
        let laid = place_for_print(&s, &mut state, &[], &parts, ForPrint { lay: true, side_by_side: true });
        assert_eq!(laid.side_by_side(&[]).map(|l| (l.parts, l.left)), Some((5, 0)), "{:?}", laid.warnings);
        let at = |name: &str| state.body(name).expect("the body").body.exact_bounds().expect("a box");
        let (tray, insert) = (at("Tray"), at("Insert"));
        let from = insert.min - tray.min;
        assert!(near(tray.min.z, 0.) && near(from.x, 10.) && near(from.y, 10.) && near(from.z, 2.), "{tray:?} {insert:?}");
        for name in ["Lid", "Clip", "Pin", "Ball"] {
            assert!(beside(&tray, &at(name)) > SIDE_GAP - 1e-6, "{name}: {:?} and {tray:?}", at(name));
        }
    }

    /// The reply counts and measures the parts the file holds: a body that could not be meshed is
    /// not in it, and an object counts while one of its bodies is. A part that was not laid out is
    /// told apart, as the size does not cover it.
    #[test]
    fn the_layout_in_the_reply_is_of_the_bodies_in_the_file() {
        let s = print_kit();
        let mut state = s.doc.painted(&s.world_state().unwrap());
        let parts = [("Box".to_string(), vec!["Tray".to_string(), "Insert".to_string()])];
        let mut laid = place_for_print(&s, &mut state, &[], &parts, ForPrint { lay: true, side_by_side: true });
        let reach = |names: &[&str]| {
            let whole = names.iter().fold(Aabb3::EMPTY, |all, name| all.union(&state.body(name).unwrap().body.exact_bounds().unwrap()));
            (whole.max.x - whole.min.x, whole.max.y - whole.min.y)
        };
        for (skipped, count, written) in [
            (vec![], 5, vec!["Tray", "Insert", "Lid", "Clip", "Pin", "Ball"]),
            (vec!["Insert", "Lid"], 4, vec!["Tray", "Clip", "Pin", "Ball"]),
            (vec!["Tray", "Lid", "Clip", "Pin"], 2, vec!["Insert", "Ball"]),
        ] {
            let skipped: Vec<String> = skipped.into_iter().map(String::from).collect();
            let of = laid.side_by_side(&skipped).unwrap();
            let (width, depth) = reach(&written);
            assert_eq!((of.parts, of.left), (count, 0), "without {skipped:?}");
            assert!(near(of.width, width) && near(of.depth, depth), "without {skipped:?}: {of:?} for {width} x {depth}");
        }
        laid.rows.as_mut().unwrap().left = 1;
        assert_eq!(laid.side_by_side(&[]).unwrap().left, 1);
        assert!(Laid::default().side_by_side(&[]).is_none());
    }

    /// A body too small for the numbers the file holds leaves no triangle in it: the reply names it as
    /// skipped, and neither counts it as a part nor measures it. Ten metres from the middle of the
    /// rows, all corners of a cube of 0.0001 mm are written at one place in X and Y.
    #[test]
    fn a_body_that_leaves_no_triangle_in_the_file_is_not_a_part_of_the_layout() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20000, "width": 100, "height": 10, "corner": [0, 0, 0], "body_name": "Frame"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 100, "width": 20000, "height": 10, "corner": [0, 0, 0], "operation": "join", "targets": ["Frame"]}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"length": 1e-4, "width": 1e-4, "height": 1e-4, "corner": [500, 500, 0], "operation": "new", "body_name": "Speck"}),
        );
        let files = [("file.export_stl", "speck.stl"), ("file.export_3mf", "speck.3mf"), ("file.save_mesh", "saved.stl")];
        for (id, file) in files {
            let r = run(&mut s, id, json!({"path": temp_path("speck", file), "side_by_side": true}));
            assert_eq!(r["skipped"], json!(["Speck"]), "{id}: {r}");
            let rows = &r["side_by_side"];
            assert_eq!(rows["parts"], 1, "{id}: {r}");
            assert!(near_f32(rows["width"].as_f64().unwrap(), 20000.) && near_f32(rows["depth"].as_f64().unwrap(), 20000.), "{id}: {r}");
        }
        // A name that holds the words of the warning is told whole, not as the body named by its beginning, which
        // is in the file and counts: 300 mm deep beside the frame, it makes the layout 305 mm larger one way.
        run(&mut s, "body.rename", json!({"body": "Speck", "name": "Speck: skipped: tip"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 300, "width": 300, "height": 10, "corner": [900, 900, 0], "operation": "new", "body_name": "Speck"}),
        );
        for (id, file) in files {
            let r = run(&mut s, id, json!({"path": temp_path("speck-tip", file), "side_by_side": true}));
            assert_eq!(r["skipped"], json!(["Speck: skipped: tip"]), "{id}: {r}");
            let rows = &r["side_by_side"];
            let (width, depth) = (rows["width"].as_f64().unwrap(), rows["depth"].as_f64().unwrap());
            assert_eq!(rows["parts"], 2, "{id}: {r}");
            assert!(near_f32(width.min(depth), 20000.) && near_f32(width.max(depth), 20000. + SIDE_GAP + 300.), "{id}: {r}");
        }
    }

    /// A mesh file may hold a vertex no triangle uses. One 10 mm under a part and 400 mm beside it is not in
    /// the file written: the part stands on the bed, as far from the next one as any, and the layout is as large
    /// as the triangles are.
    #[test]
    fn a_vertex_no_triangle_uses_does_not_move_the_part_it_came_with() {
        assert_laid_out_as_written("loose", "400 0 -10\n", "", (5, 4));
    }

    /// Nor does a pair of triangles on the same corners that face apart, which the writers leave out (#36380 review):
    /// here it hangs 10 mm under the part. Before, the part was written 10 mm above the bed, and the reply counted the
    /// 400 mm the pair reaches.
    #[test]
    fn two_triangles_that_cancel_do_not_move_the_part_they_came_with() {
        assert_laid_out_as_written("fold", "400 0 -10\n410 0 -10\n400 10 -10\n", "3 4 5 6\n3 4 6 5\n", (7, 6));
    }

    /// Imports a tetrahedron with `vertices` and `faces` of its file besides, which must keep `kept` (points, triangles),
    /// and lays it out beside a box: both must stand on the bed in the file, [`SIDE_GAP`] apart, and the reply must give the
    /// size of what the file holds.
    fn assert_laid_out_as_written(tag: &str, vertices: &str, faces: &str, kept: (usize, usize)) {
        let mut s = Session::default();
        let path = temp_path(&format!("{tag}-in"), "Tetra.ply");
        let head = format!(
            "ply\nformat ascii 1.0\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nelement face {}\nproperty list uchar int vertex_indices\nend_header\n",
            kept.0, kept.1
        );
        let body = format!("0 0 0\n30 0 0\n0 30 0\n0 0 30\n{vertices}3 0 2 1\n3 0 1 3\n3 1 2 3\n3 0 3 2\n{faces}");
        std::fs::write(&path, format!("{head}{body}")).unwrap();
        run(&mut s, "file.insert_mesh", json!({"path": path}));
        let state = s.world_state().unwrap();
        let (points, triangles) = state.bodies[0].body.triangle_mesh().expect("a mesh body");
        assert_eq!((points.len(), triangles.len()), kept, "the body keeps what its file held");
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [60, 0, 0], "operation": "new", "body_name": "Tile"}));
        for (id, file) in [("file.export_stl", "laid.stl"), ("file.export_3mf", "laid.3mf")] {
            let path = temp_path(tag, file);
            let r = run(&mut s, id, json!({"path": path, "side_by_side": true}));
            let parts = shells(&path);
            let [(a, _), (b, _)] = parts.as_slice() else { panic!("{id}: {parts:?}") };
            assert!(a.min.z.abs() < 1e-4 && b.min.z.abs() < 1e-4, "{id}: {parts:?}");
            assert!((beside(a, b) - SIDE_GAP).abs() < 1e-3, "{id}: {parts:?}");
            let (whole, rows) = (a.union(b), &r["side_by_side"]);
            let (width, depth) = (whole.max.x - whole.min.x, whole.max.y - whole.min.y);
            assert!(near_f32(rows["width"].as_f64().unwrap(), width) && near_f32(rows["depth"].as_f64().unwrap(), depth), "{id}: {r} for {whole:?}");
        }
    }

    /// `lay_on_print_faces: false` keeps each part turned as it lies in the design; only the parts named are laid
    /// out; and `side_by_side: false` writes the file that is written without it.
    #[test]
    fn side_by_side_turns_nothing_when_told_not_to_and_takes_only_the_parts_named() {
        let mut s = print_kit();
        let path = temp_path("as-they-lie", "a.stl");
        let r = run(&mut s, "file.export_stl", json!({"path": path, "bodies": ["Lid", "Clip"], "side_by_side": true, "lay_on_print_faces": false}));
        assert!(r.get("print_faces").is_none() && r["side_by_side"]["parts"] == 2, "{r}");
        let mut parts = shells(&path);
        parts.sort_by(|a, b| a.1.total_cmp(&b.1));
        let [(clip, _), (lid, _)] = parts.as_slice() else { panic!("{parts:?}") };
        let clip_was = s.world_state().unwrap().body("Clip").expect("the clip").body.exact_bounds().expect("a box");
        assert!(clip.min.z.abs() < 1e-4 && lid.min.z.abs() < 1e-4 && beside(clip, lid) > SIDE_GAP - 1e-3, "{clip:?} {lid:?}");
        assert!((clip.max.z - (clip_was.max.z - clip_was.min.z)).abs() < 1e-3 && clip.max.z > 10., "the clip still leans: {clip:?}");
        let (plain, off) = (temp_path("plain", "a.stl"), temp_path("off", "a.stl"));
        run(&mut s, "file.export_stl", json!({"path": plain}));
        run(&mut s, "file.export_stl", json!({"path": off, "side_by_side": false}));
        assert_eq!(std::fs::read(plain).unwrap(), std::fs::read(off).unwrap());
    }

    #[test]
    fn side_by_side_is_refused_for_a_format_that_is_not_printed_or_a_value_that_is_not_true_or_false() {
        let mut s = block();
        for (id, name, given) in [
            ("file.export", "a.step", json!(true)),
            ("file.export", "a.obj", json!(true)),
            ("file.export", "a.urdf", json!(true)),
            ("file.export_stl", "c.stl", json!(1)),
            ("file.export_3mf", "d.3mf", json!([true])),
            ("file.save_mesh", "e.stl", json!("yes")),
        ] {
            let path = temp_path("beside-refused", name);
            let e = s.execute(id, &json!({"path": path, "side_by_side": given})).expect_err(id).to_string();
            assert!(e.contains("side_by_side"), "{id} {name}: {e}");
            assert!(std::fs::metadata(&path).is_err(), "{id} {name}: a refused export writes nothing");
        }
    }

    fn turned(n: Vec3) -> Vec3 {
        let r = turn_down(n);
        Vec3::new(r[0].dot(n), r[1].dot(n), r[2].dot(n))
    }

    #[test]
    fn every_normal_is_turned_to_point_down_by_a_rotation() {
        let down = Vec3::new(0., 0., -1.);
        for n in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z, Vec3::new(1., 2., 3.), Vec3::new(-0.3, 0.1, 0.9), Vec3::new(1e-9, 0., 1.)]
        {
            let n = n.normalized().unwrap();
            assert!(turned(n).dist(down) < 1e-12, "{n:?} → {:?}", turned(n));
            let r = turn_down(n);
            // Orthonormal rows with a positive determinant: a rotation, never a mirror.
            for i in 0..3 {
                assert!((r[i].len() - 1.).abs() < 1e-12);
                for j in i + 1..3 {
                    assert!(r[i].dot(r[j]).abs() < 1e-12);
                }
            }
            assert!((r[0].cross(r[1]).dot(r[2]) - 1.).abs() < 1e-12);
        }
    }

    #[test]
    fn a_face_that_points_straight_up_is_turned_half_a_turn_about_x() {
        let r = turn_down(Vec3::Z);
        assert_eq!(r, [Vec3::X, -Vec3::Y, -Vec3::Z]);
    }

    #[test]
    fn the_bed_matrix_puts_the_face_at_z_0_and_the_centre_over_the_origin() {
        let face = PrintFace { index: 0, point: Vec3::new(3., 4., 10.), normal: Vec3::Z };
        let m = bed_matrix(face, Vec3::new(3., 4., 5.));
        let apply = |p: Vec3| {
            Vec3::new(
                m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
                m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
                m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
            )
        };
        assert!(apply(face.point).z.abs() < 1e-12);
        let c = apply(Vec3::new(3., 4., 5.));
        assert!(c.x.abs() < 1e-12 && c.y.abs() < 1e-12 && c.z > 0., "{c:?}");
    }
}
