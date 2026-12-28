//! A FreeCAD assembly's joints, made once its parts are in (#30003).
//!
//! The import places every part where the file has it and holds them all in one rigid group.
//! Here each joint the file has between two of those parts becomes a joint of the design, and
//! the parts it joins leave the rigid group, so the assembly moves as it does in FreeCAD. A part
//! the file grounds is grounded, and stays in the group: the joints move the others against it.
//!
//! A joint's two origins are the file's own frames on its two parts, and its values are where
//! the file has the second frame against the first, so the parts stay where they are and a limit
//! reads as it does in FreeCAD. A part is found among the imported ones by where the file places
//! it, then by its name: both ways of reading a FreeCAD file place the parts alike, whatever
//! their product trees look like.

use std::collections::BTreeSet;

use cad_geom::det::DetMath;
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
/// A part that moved further than this (mm) as the joints were made is named in a warning.
const MOVED_TOLERANCE: f64 = 1e-4;

/// One imported part: its occurrence, where the import has it in the import's component, and the
/// names it goes by.
struct Part {
    occurrence: u64,
    placement: Mat,
    names: [String; 2],
}

/// Make the joints of the FreeCAD file `bytes` (at `path`) between the parts the import in
/// `reply` (`file.insert_step`'s) placed → `joints_added`, and `rigid_members` as it is after.
/// What cannot come in is a warning; if making them fails, the design keeps the parts alone.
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
                Err(e) => {
                    before.restore(s);
                    warnings = vec![format!("the file's joints were not imported: {e}")];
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
/// `top`), release the parts they join, and solve. Returns the joints' ids.
fn add(s: &mut Session, component: u64, top: Option<u64>, file: &AssemblyJoints, warnings: &mut Vec<String>) -> crate::Result<Vec<u64>> {
    warnings.extend(file.warnings.iter().cloned());
    if file.joints.is_empty() {
        return Ok(Vec::new());
    }
    let top_world = top.map_or(IDENTITY, |occ| joints::occurrence_world(&s.doc, occ));
    let Some(from_world) = mat_inverse(&top_world) else { return Ok(Vec::new()) };
    let members: Vec<u64> = s.doc.rigid_group_of(component).map(|g| s.doc.rigid_group_members(g)).unwrap_or_default();
    let parts: Vec<Part> = members
        .iter()
        .filter_map(|&occurrence| {
            let o = s.doc.occurrences.iter().find(|o| o.id == occurrence)?;
            let made = s.doc.components.iter().find(|c| c.id == o.component).map(|c| c.name.clone()).unwrap_or_default();
            Some(Part { occurrence, placement: mat_mul(&from_world, &joints::occurrence_world(&s.doc, occurrence)), names: [o.name.clone(), made] })
        })
        .collect();
    let before: Vec<(u64, Mat)> = members.iter().map(|&occ| (occ, joints::occurrence_world(&s.doc, occ))).collect();
    let mut taken: BTreeSet<String> = s.doc.assembly.joints.iter().map(|j| j.name.clone()).collect();
    let (mut ids, mut joined) = (Vec::new(), BTreeSet::new());
    for j in &file.joints {
        if s.doc.assembly.joints.len() >= 10_000 {
            warnings.push("too many joints: the rest of the file's were left out".into());
            break;
        }
        let sides = match (find(&parts, &j.sides[0].part), find(&parts, &j.sides[1].part)) {
            (Ok(a), Ok(b)) if a != b => Ok((a, b)),
            (Ok(_), Ok(_)) => Err("both its sides are on one part".to_string()),
            (Err(why), _) | (_, Err(why)) => Err(why),
        };
        let made = sides.and_then(|(a, b)| {
            let name = if taken.contains(&j.name) { solidcraft_doc::copy_name(&j.name, |n| taken.contains(n)) } else { j.name.clone() };
            joint(s, j, name, a, b, &top_world).map(|joint| (joint, a, b))
        });
        match made {
            Ok((joint, a, b)) => {
                taken.insert(joint.name.clone());
                ids.push(joint.id);
                joined.extend([a, b]);
                s.visibility.hidden_joints.retain(|h| *h != joint.id);
                s.doc_mut().assembly.joints.push(joint);
            }
            Err(why) => warnings.push(format!("joint {} was not imported: {why}", j.name)),
        }
    }
    if ids.is_empty() {
        return Ok(ids);
    }
    // A grounded part is grounded here too, so the joints move the other parts against it, and
    // it stays in the rigid group, which keeps it in the import's component if it is released.
    let mut grounded = BTreeSet::new();
    for part in &file.grounded {
        match find(&parts, part) {
            Ok(occ) => {
                joined.remove(&occ);
                grounded.insert(occ);
            }
            Err(why) => warnings.push(format!("the grounded part is not held in place: {why}")),
        }
    }
    let d = s.doc_mut();
    for o in d.occurrences.iter_mut().filter(|o| grounded.contains(&o.id)) {
        o.grounded = true;
    }
    if let Some(group) = d.assembly.rigid_groups.iter_mut().find(|g| g.component == component) {
        group.members.retain(|m| !joined.contains(m));
    }
    d.assembly.rigid_groups.retain(|g| g.component != component || !g.members.is_empty());
    let sol = super::super::joints::resolve(s);
    for (id, name, why) in sol.conflicts.iter().chain(&sol.errors) {
        if ids.contains(id) {
            warnings.push(format!("joint {name} does not hold with the file's other joints: {why}"));
        }
    }
    let moved: Vec<String> = before
        .iter()
        .filter(|(occ, was)| {
            let now = joints::occurrence_world(&s.doc, *occ);
            now.iter().flatten().zip(was.iter().flatten()).any(|(a, b)| (a - b).abs() > MOVED_TOLERANCE)
        })
        .filter_map(|(occ, _)| s.doc.occurrences.iter().find(|o| o.id == *occ).map(|o| o.name.clone()))
        .collect();
    if !moved.is_empty() {
        let shown: Vec<&str> = moved.iter().take(5).map(String::as_str).collect();
        let more = if moved.len() > shown.len() { format!(" and {} more", moved.len() - shown.len()) } else { String::new() };
        warnings.push(format!(
            "the file's joints moved {}{more} from where the file has {}",
            shown.join(", "),
            if moved.len() == 1 { "it" } else { "them" }
        ));
    }
    Ok(ids)
}

/// The imported part that is `part`: the one the import placed where the file places `part`, or
/// among several placed there the one that goes by its name.
fn find(parts: &[Part], part: &JointPart) -> Result<u64, String> {
    let reach = part.placement[3].iter().take(3).fold(1.0_f64, |m, v| m.max(v.abs()));
    let same_place = |p: &&Part| {
        p.placement.iter().zip(&part.placement).enumerate().all(|(column, (a, b))| {
            let tolerance = if column == 3 { PLACE_TOLERANCE * reach } else { TURN_TOLERANCE };
            a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
        })
    };
    let there: Vec<&Part> = parts.iter().filter(same_place).collect();
    let called = |p: &&&Part| p.names.iter().any(|n| *n == part.name || part.instance.as_deref() == Some(n.as_str()));
    match there.as_slice() {
        [] => Err(format!("its part {} was not found among the imported parts", part.name)),
        [one] => Ok(one.occurrence),
        several => match several.iter().filter(called).collect::<Vec<_>>().as_slice() {
            [one] => Ok(one.occurrence),
            _ => Err(format!("{} imported parts are where the file places its part {}", several.len(), part.name)),
        },
    }
}

/// The joint of the design that is the file's joint `j`, called `name`, between occurrences `a`
/// and `b`, in an import placed by `top_world`.
fn joint(s: &mut Session, j: &FileJoint, name: String, a: u64, b: u64, top_world: &Mat) -> Result<Joint, String> {
    let frame_a = mat_mul(top_world, &j.sides[0].frame);
    let frame_b = mat_mul(top_world, &j.sides[1].frame);
    let no_frame = || "one of its frames cannot be placed on its part".to_string();
    let snap_a = s.doc.frame_in_occurrence(a, &frame_a).ok_or_else(no_frame)?;
    let snap_b = s.doc.frame_in_occurrence(b, &frame_b).ok_or_else(no_frame)?;
    // The second frame in the first. FreeCAD leaves the sense of the two z axes to the solve:
    // against each other is the design's mated joint, along each other its flipped one.
    let mut link = mat_mul(&mat_inverse(&frame_a).ok_or_else(no_frame)?, &frame_b);
    let aligned = link[2][2] > 0.0;
    if !aligned {
        for column in [1, 2] {
            for v in link[column].iter_mut().take(3) {
                *v = -*v;
            }
        }
    }
    let turn = link[0][1].det_atan2(link[0][0]);
    let distance = link[3][2];
    let (kind, values, limits, offset, angle) = match j.kind {
        FileJointKind::Revolute => {
            let turn = within(turn, j.turn);
            (JointKind::Revolute, vec![turn], vec![j.turn], distance, 0.0)
        }
        FileJointKind::Slider => (JointKind::Slider, vec![distance], vec![j.slide], 0.0, turn),
        FileJointKind::Cylindrical => {
            let turn = within(turn, j.turn);
            (JointKind::Cylindrical, vec![turn, distance], vec![j.turn, j.slide], 0.0, 0.0)
        }
    };
    let id = s.doc_mut().allocate_id().map_err(|e| e.to_string())?;
    Ok(Joint {
        id,
        name,
        kind,
        a: JointOrigin::new(a, snap_a),
        b: JointOrigin::new(b, snap_b),
        values,
        limits,
        flip: aligned,
        offset,
        angle,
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
    })
}

/// `turn` (radians, within a half turn) as the whole turns more or fewer that put it inside
/// `limits`, when some do: a limit of 170° to 190° holds a part the file has at −175°.
fn within(turn: f64, limits: Option<(f64, f64)>) -> f64 {
    let Some((lo, hi)) = limits else { return turn };
    let whole = std::f64::consts::TAU;
    let turns = (((lo + hi) / 2.0 - turn) / whole).round();
    let moved = turn + turns * whole;
    if (lo..=hi).contains(&moved) { moved } else { turn }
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
        Part { occurrence, placement, names: [format!("{name}:1"), name.to_string()] }
    }

    fn of_file(name: &str, placement: Mat) -> JointPart {
        JointPart { name: name.to_string(), instance: None, placement }
    }

    /// A part is the imported one at its place; among several there (parts modelled in place),
    /// the one with its name; and none when nothing is there or the name does not say.
    #[test]
    fn a_part_is_found_by_where_the_file_places_it_then_by_its_name() {
        let parts = [imported(1, IDENTITY, "Frame"), imported(2, IDENTITY, "Wheel"), imported(3, at(1000.0, 0.0, 5.0), "Wheel")];
        assert_eq!(find(&parts, &of_file("Axle", at(1000.0, 0.0, 5.0))), Ok(3));
        // Within a millionth of where it is, as a file's text rounds it.
        assert_eq!(find(&parts, &of_file("Wheel", at(1000.0005, 0.0, 5.0))), Ok(3));
        assert!(find(&parts, &of_file("Wheel", at(1000.01, 0.0, 5.0))).unwrap_err().contains("was not found"));
        assert_eq!(find(&parts, &of_file("Wheel", IDENTITY)), Ok(2));
        assert_eq!(find(&parts, &JointPart { name: "Rim".into(), instance: Some("Frame:1".into()), placement: IDENTITY }), Ok(1));
        assert!(find(&parts, &of_file("Axle", IDENTITY)).unwrap_err().contains("2 imported parts"));
        // Turned a quarter turn about z at the same origin: another placement.
        let turned = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        assert!(find(&parts, &of_file("Frame", turned)).is_err());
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
