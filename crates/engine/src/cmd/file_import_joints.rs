//! A FreeCAD assembly's joints, made once its parts are in (#30003).
//!
//! The import places every part where the file has it and holds them all in one rigid group.
//! Here each joint the file has between two of those parts becomes a joint of the design, and
//! the parts it joins leave the rigid group, so the assembly moves as it does in FreeCAD. A part
//! the file grounds stays in the group: the joints move the others against it.
//!
//! No part is freer than the file has it. A part leaves the group only when every joint in force
//! that the file has on it was made: a part a joint left out ties to another stays held. And no
//! part moves: a joint the file's own placements do not satisfy is left out, and if the solve
//! still moves a part, the design is put back as the import of the solids left it.
//!
//! A joint's two origins are the file's own frames on its two parts, and its values are where
//! the file has the second frame against the first, so a limit reads as it does in FreeCAD. A
//! part is the imported one where the file places it that goes by its name.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};
use solidcraft_doc::joints::{self, Joint, JointExprs, JointKind, JointOrigin};
use solidcraft_doc::{IDENTITY, Mat, mat_inverse, mat_mul};
use solidcraft_io::{AssemblyJoints, FileJoint, FileJointKind, JointPart};

use crate::Session;

/// How far a placement's turn may be from the file's (per matrix entry) to be the same part's.
const TURN_TOLERANCE: f64 = 1e-6;
/// How far a placement may be from the file's to be the same part's, in mm per mm of its
/// distance from the origin (and at the origin).
const PLACE_TOLERANCE: f64 = 1e-6;
/// A part further than this (mm) from where the file has it has moved: two frames this far off
/// one axis are not joined, and a solve that moves a part this far is undone.
const MOVED_TOLERANCE: f64 = 1e-4;
/// How far outside its limits (radians or mm) a joint may be in the file and keep them.
const LIMIT_TOLERANCE: f64 = 1e-6;
/// The most joints a design holds after an import.
const MAX_JOINTS: usize = 10_000;

/// One imported part: its occurrence, where the import has it in the import's component, the
/// names it goes by, and whether it places other parts.
struct Part {
    occurrence: u64,
    placement: Mat,
    names: [String; 2],
    holds_parts: bool,
}

/// A part of the file that is not one imported part: why, and the imported parts where the file
/// places it, any of which may be it.
#[derive(Debug, PartialEq)]
struct Missing {
    why: String,
    near: Vec<u64>,
}

/// Make the joints of the FreeCAD file `bytes` (at `path`) between the parts the import in
/// `reply` (`file.insert_step`'s) placed → `joints_added`, and `rigid_members` as it is after.
/// What cannot come in is a warning; if making them moves a part, the design keeps the parts
/// alone, as the import left them.
pub(super) fn add_freecad_joints(s: &mut Session, path: &str, bytes: &[u8], reply: &mut Value) {
    let Some(component) = reply["component"].as_u64() else { return };
    // No rigid group: the file came in as one part, with nothing to join.
    if s.doc.rigid_group_of(component).is_none() {
        return;
    }
    let mut warnings = Vec::new();
    let added = match solidcraft_io::native_cad_joints(bytes, path) {
        Err(why) => {
            warnings.push(format!("the file's joints were not imported: {why}"));
            Vec::new()
        }
        Ok(file) => {
            let before = super::DesignSnapshot::of(s);
            match add(s, component, reply["occurrence"].as_u64(), &file, &mut warnings) {
                Ok(ids) => ids,
                Err(why) => {
                    before.restore(s);
                    warnings = vec![format!("the file's joints were not imported: {why}")];
                    Vec::new()
                }
            }
        }
    };
    if !added.is_empty() {
        reply["joints_added"] = json!(added);
        match s.doc.rigid_group_of(component).map(|g| s.doc.rigid_group_members(g).len()) {
            Some(members) => reply["rigid_members"] = json!(members),
            None => {
                if let Some(fields) = reply.as_object_mut() {
                    fields.remove("rigid_members");
                }
            }
        }
    }
    if let Some(list) = reply["warnings"].as_array_mut() {
        list.extend(warnings.into_iter().map(Value::from));
    }
}

/// Make `file`'s joints between the parts held by the rigid group of `component` (placed by
/// `top`), release the parts they join, and solve. Returns the joints' ids; the error says which
/// parts the joints would move, and leaves the design for the caller to put back.
fn add(s: &mut Session, component: u64, top: Option<u64>, file: &AssemblyJoints, warnings: &mut Vec<String>) -> Result<Vec<u64>, String> {
    warnings.extend(file.warnings.iter().cloned());
    if file.joints.is_empty() {
        return Ok(Vec::new());
    }
    if file.held_unknown {
        warnings.push("no joint was made: a joint that was left out ties parts the file does not tell, so every part stays held".into());
        return Ok(Vec::new());
    }
    let before = joints::occurrence_worlds(&s.doc);
    let worlds: HashMap<u64, Mat> = s.doc.occurrences.iter().map(|o| o.id).zip(before.iter().copied()).collect();
    let top_world = top.and_then(|occ| worlds.get(&occ).copied()).unwrap_or(IDENTITY);
    let Some(from_world) = mat_inverse(&top_world) else { return Ok(Vec::new()) };
    // The components that have parts placed in them.
    let holding: BTreeSet<u64> = s.doc.occurrences.iter().map(|o| o.parent).collect();
    let members: Vec<u64> = s.doc.rigid_group_of(component).map(|g| s.doc.rigid_group_members(g)).unwrap_or_default();
    let parts: Vec<Part> = members
        .iter()
        .filter_map(|&occurrence| {
            let o = s.doc.occurrences.iter().find(|o| o.id == occurrence)?;
            let made = s.doc.components.iter().find(|c| c.id == o.component).map(|c| c.name.clone()).unwrap_or_default();
            let placement = mat_mul(&from_world, worlds.get(&occurrence)?);
            Some(Part { occurrence, placement, names: [o.name.clone(), made], holds_parts: holding.contains(&o.component) })
        })
        .collect();

    // The parts that stay in the group whatever joins them: those a joint left out ties, and
    // the grounded ones.
    let mut held: BTreeSet<u64> = BTreeSet::new();
    for part in &file.held {
        match find(&parts, part) {
            Ok(occ) => {
                held.insert(occ);
            }
            Err(missing) => held.extend(missing.near),
        }
    }
    let mut drafts: Vec<(Joint, u64, u64)> = Vec::new();
    for j in &file.joints {
        let draft = match (find(&parts, &j.sides[0].part), find(&parts, &j.sides[1].part)) {
            (Ok(a), Ok(b)) if a == b => Err(("both its sides are on one part".to_string(), vec![a])),
            (Ok(a), Ok(b)) => match parts.iter().find(|p| p.holds_parts && (p.occurrence == a || p.occurrence == b)) {
                Some(p) => Err((format!("its part {} places other parts; such a joint is not imported yet", p.names[1]), vec![a, b])),
                None => joint(s, j, a, b, &top_world, warnings).map(|joint| (joint, a, b)).map_err(|why| (why, vec![a, b])),
            },
            (a, b) => {
                let why = [&a, &b].into_iter().find_map(|side| side.as_ref().err().map(|m| m.why.clone())).unwrap_or_default();
                let near = [a, b].into_iter().flat_map(|side| side.map_or_else(|m| m.near, |occ| vec![occ])).collect();
                Err((why, near))
            }
        };
        match draft {
            Ok(draft) => drafts.push(draft),
            Err((why, near)) => {
                warnings.push(format!("joint {} was not imported: {why}", j.name));
                // A joint the file has switched off ties nothing.
                if !j.suppressed {
                    held.extend(near);
                }
            }
        }
    }
    let mut grounded = BTreeSet::new();
    for part in &file.grounded {
        match find(&parts, part) {
            Ok(occ) => {
                grounded.insert(occ);
            }
            Err(missing) => warnings.push(format!("the grounded part is not held in place: {}", missing.why)),
        }
    }
    let stays = |occ: &u64| held.contains(occ) || grounded.contains(occ);

    let mut taken: BTreeSet<String> = s.doc.assembly.joints.iter().map(|j| j.name.clone()).collect();
    let (mut ids, mut joined) = (Vec::new(), BTreeSet::new());
    for (mut joint, a, b) in drafts {
        if !joint.suppressed && stays(&a) && stays(&b) {
            warnings.push(format!("joint {} was not imported: both its parts stay held together", joint.name));
            continue;
        }
        if s.doc.assembly.joints.len() >= MAX_JOINTS {
            return Err("there are too many joints".into());
        }
        if taken.contains(&joint.name) {
            joint.name = solidcraft_doc::copy_name(&joint.name, |n| taken.contains(n));
        }
        joint.id = s.doc_mut().allocate_id().map_err(|e| e.to_string())?;
        taken.insert(joint.name.clone());
        ids.push(joint.id);
        if !joint.suppressed {
            joined.extend([a, b]);
        }
        s.visibility.hidden_joints.retain(|h| *h != joint.id);
        s.doc_mut().assembly.joints.push(joint);
    }
    if ids.is_empty() {
        return Ok(ids);
    }
    joined.retain(|occ| !stays(occ));

    // The file's grounded part is grounded where the import itself is fixed, as the design's
    // first part: there it takes nothing from the user. Beside other parts the import stays free
    // to be placed, as it is without its joints.
    let fixed = top.and_then(|occ| s.doc.occurrences.iter().find(|o| o.id == occ)).is_some_and(|o| o.grounded);
    let d = s.doc_mut();
    if fixed {
        for o in d.occurrences.iter_mut().filter(|o| grounded.contains(&o.id)) {
            o.grounded = true;
        }
    } else if let Some(o) = d.occurrences.iter().find(|o| grounded.contains(&o.id)) {
        warnings.push(format!("{}: grounded in FreeCAD; not grounded here, so the assembly can be placed among the design's other parts", o.name));
    }
    if let Some(group) = d.assembly.rigid_groups.iter_mut().find(|g| g.component == component) {
        group.members.retain(|m| !joined.contains(m));
    }
    d.assembly.rigid_groups.retain(|g| g.component != component || !g.members.is_empty());
    // A joint that does not hold leaves its parts free, where the rigid group held them.
    let sol = super::super::joints::place(s);
    if let Some((_, name, why)) = sol.conflicts.iter().chain(&sol.errors).find(|(id, ..)| ids.contains(id)) {
        return Err(format!("joint {name} does not hold with the file's other joints: {why}"));
    }
    let after = joints::occurrence_worlds(&s.doc);
    let moved: Vec<&str> = s
        .doc
        .occurrences
        .iter()
        .zip(before.iter().zip(&after))
        .filter(|(_, (was, now))| now.iter().flatten().zip(was.iter().flatten()).any(|(a, b)| (a - b).abs() > MOVED_TOLERANCE))
        .map(|(o, _)| o.name.as_str())
        .collect();
    if !moved.is_empty() {
        let shown: Vec<&str> = moved.iter().take(5).copied().collect();
        let more = if moved.len() > shown.len() { format!(" and {} more", moved.len() - shown.len()) } else { String::new() };
        return Err(format!("they would move {}{more} from where the file has {}", shown.join(", "), if moved.len() == 1 { "it" } else { "them" }));
    }
    Ok(ids)
}

/// The imported part that is `part`: the one the import placed where the file places `part`
/// that goes by its name.
fn find(parts: &[Part], part: &JointPart) -> Result<u64, Missing> {
    let reach = part.placement[3].iter().take(3).fold(1.0_f64, |m, v| m.max(v.abs()));
    let same_place = |p: &&Part| {
        p.placement.iter().zip(&part.placement).enumerate().all(|(column, (a, b))| {
            let tolerance = if column == 3 { PLACE_TOLERANCE * reach } else { TURN_TOLERANCE };
            a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
        })
    };
    let there: Vec<&Part> = parts.iter().filter(same_place).collect();
    // Its own placement's name says more than its product's, which every copy of the product
    // there shares.
    let placed_as = |p: &&&Part| p.names.iter().any(|n| part.instance.as_deref() == Some(n.as_str()));
    if let [one] = there.iter().filter(placed_as).collect::<Vec<_>>().as_slice() {
        return Ok(one.occurrence);
    }
    let called = |p: &&&Part| p.names.iter().any(|n| *n == part.name);
    let near = || there.iter().map(|p| p.occurrence).collect();
    match (there.len(), there.iter().filter(called).collect::<Vec<_>>().as_slice()) {
        (0, _) => Err(Missing { why: format!("its part {} was not found among the imported parts", part.name), near: Vec::new() }),
        (_, [one]) => Ok(one.occurrence),
        (_, []) => Err(Missing { why: format!("no imported part where the file places its part {} goes by that name", part.name), near: near() }),
        (_, several) => Err(Missing {
            why: format!("{} imported parts where the file places its part {} go by that name", several.len(), part.name),
            near: near(),
        }),
    }
}

/// The joint of the design that is the file's joint `j` between occurrences `a` and `b`, in an
/// import placed by `top_world`, without its id. Its origins are the file's two frames, and its
/// values are where the file has the second against the first: the turn about the first's z and
/// the distance along it, which is how FreeCAD counts its limits. The error says why the parts,
/// where the file has them, are not joined so.
fn joint(s: &Session, j: &FileJoint, a: u64, b: u64, top_world: &Mat, warnings: &mut Vec<String>) -> Result<Joint, String> {
    let frame_a = mat_mul(top_world, &j.sides[0].frame);
    let frame_b = mat_mul(top_world, &j.sides[1].frame);
    let no_frame = || "one of its frames cannot be placed on its part".to_string();
    let snap_a = s.doc.frame_in_occurrence(a, &frame_a).ok_or_else(no_frame)?;
    let snap_b = s.doc.frame_in_occurrence(b, &frame_b).ok_or_else(no_frame)?;
    let kind = match j.kind {
        FileJointKind::Revolute => JointKind::Revolute,
        FileJointKind::Slider => JointKind::Slider,
        FileJointKind::Cylindrical => JointKind::Cylindrical,
    };
    let free = kind.dofs().len();
    let mut made = Joint {
        id: 0,
        name: j.name.clone(),
        kind,
        a: JointOrigin::new(a, snap_a),
        b: JointOrigin::new(b, snap_b),
        values: vec![0.0; free],
        limits: vec![None; free],
        flip: false,
        offset: 0.0,
        angle: 0.0,
        suppressed: j.suppressed,
        exprs: JointExprs::default(),
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
    };
    let st = s.model.state();
    // With every value at zero, what holds the parts in place is all in the joint's angle and
    // offsets: the turn and the distance the file has, and how far its frames are off one axis.
    // The joint puts them on one axis, so off it, making the joint would move a part.
    let off_axis = || "the file has its two frames off one axis, so it would move a part".to_string();
    let as_placed = joints::keep_in_place_params(&s.doc, &st, &made, &made.values, false).map_err(|_| off_axis())?;
    if as_placed.offset_xy.iter().any(|v| v.abs() > MOVED_TOLERANCE) {
        return Err(off_axis());
    }
    let (turn, distance) = (as_placed.angle, as_placed.offset);
    let mut inside = |value: f64, limits: Option<(f64, f64)>, what: &str| match limits {
        Some((lo, hi)) if value < lo - LIMIT_TOLERANCE || value > hi + LIMIT_TOLERANCE => {
            warnings.push(format!("joint {}: the file has its {what} outside its limits, so the limits were left out", j.name));
            (value, None)
        }
        Some((lo, hi)) => (value.clamp(lo, hi), limits),
        None => (value, None),
    };
    let (values, limits) = match j.kind {
        FileJointKind::Revolute => {
            let (turn, limits) = inside(within(turn, j.turn), j.turn, "turn");
            (vec![turn], vec![limits])
        }
        FileJointKind::Slider => {
            let (distance, limits) = inside(distance, j.slide, "distance");
            (vec![distance], vec![limits])
        }
        FileJointKind::Cylindrical => {
            let (turn, turn_limits) = inside(within(turn, j.turn), j.turn, "turn");
            let (distance, slide_limits) = inside(distance, j.slide, "distance");
            (vec![turn, distance], vec![turn_limits, slide_limits])
        }
    };
    made.limits = limits;
    let kept = joints::keep_in_place_params(&s.doc, &st, &made, &values, false)
        .map_err(|_| "it does not hold its parts where the file has them".to_string())?;
    made.flip = kept.flip;
    made.offset_xy = kept.offset_xy;
    made.offset = kept.offset;
    made.angle = kept.angle;
    made.values = kept.values;
    Ok(made)
}

/// `turn` (radians, within a half turn) as the whole turns more or fewer that put it inside
/// `limits`, when some do: a limit of 170° to 190° holds a part the file has at −175°.
fn within(turn: f64, limits: Option<(f64, f64)>) -> f64 {
    let Some((lo, hi)) = limits else { return turn };
    let whole = std::f64::consts::TAU;
    let turns = (((lo + hi) / 2.0 - turn) / whole).round();
    let moved = turn + turns * whole;
    if (lo - LIMIT_TOLERANCE..=hi + LIMIT_TOLERANCE).contains(&moved) { moved } else { turn }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64, z: f64) -> Mat {
        let mut m = IDENTITY;
        m[3] = [x, y, z, 1.0];
        m
    }

    fn imported(occurrence: u64, placement: Mat, name: &str) -> Part {
        Part { occurrence, placement, names: [format!("{name}:1"), name.to_string()], holds_parts: false }
    }

    fn of_file(name: &str, placement: Mat) -> JointPart {
        JointPart { name: name.to_string(), instance: None, placement }
    }

    /// A part is the imported one at its place that goes by its name, also among several there
    /// (parts modelled in place); none when nothing is there, and none when a part there goes by
    /// another name: that one may be it, and is given.
    #[test]
    fn a_part_is_found_by_where_the_file_places_it_and_its_name() {
        let parts = [imported(1, IDENTITY, "Frame"), imported(2, IDENTITY, "Wheel"), imported(3, at(1000.0, 0.0, 5.0), "Wheel")];
        assert_eq!(find(&parts, &of_file("Wheel", at(1000.0, 0.0, 5.0))), Ok(3));
        // Within a millionth of where it is, as a file's text rounds it.
        assert_eq!(find(&parts, &of_file("Wheel", at(1000.0005, 0.0, 5.0))), Ok(3));
        let far = find(&parts, &of_file("Wheel", at(1000.01, 0.0, 5.0))).unwrap_err();
        assert!(far.why.contains("was not found") && far.near.is_empty(), "{far:?}");
        assert_eq!(find(&parts, &of_file("Wheel", IDENTITY)), Ok(2));
        assert_eq!(find(&parts, &JointPart { name: "Rim".into(), instance: Some("Frame:1".into()), placement: IDENTITY }), Ok(1));
        // Two copies of one part at one place: the placement's own name says which.
        let copies = [imported(4, IDENTITY, "Wheel"), Part { names: ["Wheel:2".into(), "Wheel".into()], ..imported(5, IDENTITY, "Wheel") }];
        assert_eq!(find(&copies, &JointPart { name: "Wheel".into(), instance: Some("Wheel:2".into()), placement: IDENTITY }), Ok(5));
        assert_eq!(find(&copies, &of_file("Wheel", IDENTITY)).unwrap_err().near, [4, 5]);
        // A part of the file whose solid did not come in, where another part is.
        let other = find(&parts, &of_file("Axle", at(1000.0, 0.0, 5.0))).unwrap_err();
        assert!(other.why.contains("goes by that name") && other.near == [3], "{other:?}");
        let either = find(&parts, &of_file("Axle", IDENTITY)).unwrap_err();
        assert_eq!(either.near, [1, 2], "{either:?}");
        // Turned a quarter turn about z at the same origin: another placement.
        let turned = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        assert!(find(&parts, &of_file("Frame", turned)).is_err());
    }

    /// A joint on a part that places other parts is left out, and both its parts stay held: here
    /// the knob, which the import keeps in the rigid group, hinged on the file's assembly, which
    /// places every part of it.
    #[test]
    fn a_joint_on_a_part_that_places_other_parts_is_left_out() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-joints-container-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("jointed.FCStd");
        std::fs::write(&path, include_bytes!("../../../io/src/native_cad/fixtures/jointed.FCStd")).unwrap();
        let mut s = Session::default();
        let r = s.execute("file.insert_step", &json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
        let (component, top) = (r["component"].as_u64().unwrap(), r["occurrence"].as_u64());
        let knob = s.doc.occurrences.iter().find(|o| s.doc.components.iter().any(|c| c.id == o.component && c.name == "Knob")).unwrap().id;
        assert!(s.doc.rigid_group_holding(knob).is_some());

        // Both frames on the centre of the base's top face, where the knob stands.
        let side = |part: JointPart| solidcraft_io::JointSide { part, frame: at(50.0, 30.0, 10.0) };
        let probe = FileJoint {
            name: "Probe".into(),
            kind: FileJointKind::Revolute,
            sides: [side(of_file("Knob", at(45.0, 25.0, 10.0))), side(of_file("Assembly", IDENTITY))],
            turn: None,
            slide: None,
            suppressed: false,
        };
        let file = AssemblyJoints { joints: vec![probe], ..AssemblyJoints::default() };
        let mut warnings = Vec::new();
        assert_eq!(add(&mut s, component, top, &file, &mut warnings), Ok(Vec::new()), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("Probe") && w.contains("its part Assembly places other parts")), "{warnings:?}");
        assert!(s.doc.rigid_group_holding(knob).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A turn the file has outside a limit by whole turns is the same turn inside it; one that
    /// no whole turn puts inside stays as it is.
    #[test]
    fn a_turn_is_read_inside_its_limits_when_whole_turns_put_it_there() {
        let deg = f64::to_radians;
        assert_eq!(within(deg(-30.0), None), deg(-30.0));
        assert_eq!(within(deg(-30.0), Some((deg(-45.0), deg(60.0)))), deg(-30.0));
        let inside = within(deg(-175.0), Some((deg(170.0), deg(190.0))));
        assert!((inside - deg(185.0)).abs() < 1e-12, "{inside}");
        assert_eq!(within(deg(100.0), Some((deg(-45.0), deg(60.0)))), deg(100.0));
    }
}
