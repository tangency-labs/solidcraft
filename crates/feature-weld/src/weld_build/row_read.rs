//! The lengths a fillet is laid in, read from its settings (T253): what the weld check judges the gaps and the lengths by.

use cad_geom::about_line::{lean, normal_towards};
use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;

use super::{LengthRow, fillet_joints, fillet_throat, joint_faces, part_size, picked, row_of, thinner_sheet};
use crate::weld::WeldSettings;
use crate::weld_fillet::MIN_THROAT_PARTS;
use crate::weld_tolerance::Family;

/// One side of a weld with a row of lengths or a From/To: the lengths, and what they are judged by.
pub(crate) struct SideRow {
    pub(crate) row: LengthRow,
    /// Intermittent, not a From/To alone.
    pub(crate) intermittent: bool,
    /// The throat where the side is a fillet.
    pub(crate) throat: Option<f64>,
    /// How many of a length's two ends are not full size: tapered or rounded.
    pub(crate) run_out: u8,
}

/// The sides of the weld `s`, one or two; `None` for one that is welded along its whole joint.
pub(crate) fn sides(s: &WeldSettings) -> Vec<Option<SideRow>> {
    let read = |s: &WeldSettings, shift: f64, second: bool| {
        let run_out = super::end_shapes(s).into_iter().filter(|end| *end != crate::weld_fillet::End::Square).count();
        Some(SideRow {
            row: row_of(s, shift, second)?,
            intermittent: s.spans.is_some(),
            throat: if s.weld_type == "fillet" { fillet_throat(s) } else { None },
            run_out: u8::try_from(run_out).unwrap_or(2),
        })
    };
    if let Some((arrow, other)) = s.sides_apart() {
        return vec![read(&arrow, 0.0, false), read(&other, 0.0, false)];
    }
    let mut sides = vec![read(s, 0.0, false)];
    // (a floating weld lies on one side of its path only)
    if s.both_sides && s.path.is_none() {
        let shift = s.spans.as_ref().filter(|_| s.staggered).map_or(0.0, |r| r.pitch_mm / 2.0);
        sides.push(read(s, shift, true));
    }
    sides
}

/// How wide the narrower of the two plates is that the fillet `s` joins into one member along its joint, `length` long (mm):
/// both flat, as long as the joint and longer than wide, as a web and a flange are. `None` for any other joint, and for more
/// than one.
pub fn member_width(s: &WeldSettings, parts: &[(&str, &Body)], length: f64) -> Option<f64> {
    if s.weld_type != "fillet" || s.path.is_some() {
        return None;
    }
    let joints = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    let [joint] = &joints[..] else { return None };
    let (_, [(one, _, up), (other, _, out)]) = joint_faces(joint, parts)?;
    let along = normal_towards(up.into(), out.into(), Vec3::new(1.0, 1.0, 1.0))?;
    let width = |part: usize| -> Option<f64> {
        let body = parts.get(part)?.1;
        let thick = part_size::whole(body).filter(|_| part_size::has_no_wall_behind(body))?;
        let reach = body.edge_faces_and_points().into_iter().flat_map(|(_, points)| points).map(|p| lean(p, along));
        let [from, to] = reach.fold([f64::INFINITY, f64::NEG_INFINITY], |[from, to], at| [from.min(at), to.max(at)]);
        // (what a plate as long and as thick holds is as wide)
        let wide = body.volume_at(1e-6)? / (thick * length);
        ((to - from - length).abs() <= thick && wide < length).then_some(wide)
    };
    (one != other).then(|| Some(width(one)?.min(width(other)?)))?
}

/// How thick the thinnest part at any joint of the fillet `s` is (mm), of those that can be read; `None` where none can. In
/// an ISO document a joint on a part under 4 mm counts only where all are: EN 1993-1-8:2005 4.1(1) leaves those out.
pub fn thinner_part(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<f64> {
    if s.weld_type != "fillet" || s.path.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let joints = fillet_joints(&line, parts).0;
    let read: Vec<f64> = joints.iter().filter_map(|joint| thinner_sheet(std::slice::from_ref(joint), parts, false)).collect();
    let judged = |t: &f64| s.family() != Family::Iso || *t >= MIN_THROAT_PARTS - 0.005;
    read.iter().copied().filter(judged).min_by(f64::total_cmp).or_else(|| read.iter().copied().min_by(f64::total_cmp))
}
