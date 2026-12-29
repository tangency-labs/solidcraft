//! Where the Weld panel's size arrows stand on a fillet (W63): on the joint's root, each pointing the way its size is
//! measured from there.

use cad_geom::vector::direction_between;
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::Body;
use solidcraft_kernel::api::{Plane, Vec3};

use super::{
    FaceSurface, FilletFace, FilletPick, FilletSize, TOUCH, Vec2, WeldNotice, arr, corner_with_openings, edge_break, face_surface, far_pick,
    fillet_joints, fillet_size, gapped, joint_faces, joint_picks, lying_of, on_face, picked, ring_at, run_length, tack_paths, to_segment, vadd,
    vscale, vsub, vunit,
};
use crate::up_to;
use crate::weld::WeldSettings;

/// A fillet's size arrows ([`size_arrows`]); its directions are unit ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeArrows {
    /// The point of the root they stand on: its middle, or the middle of what is welded ([`Self::where_laid`]).
    pub base: [f64; 3],
    /// Along each leg, on the joint's first face (z1) and on its second (z2): for an edge picked at a part's
    /// foot, up that part and along the one it stands on.
    pub legs: [[f64; 3]; 2],
    /// Along the throat: square to the flat face between two equal legs.
    pub throat: [f64; 3],
    /// The stretch of the root they stand in the middle of: one point where the joint is not straight.
    pub(super) stretch: [[f64; 3]; 2],
    /// The line the weld's lengths are told along, from end to end: the root, or across a gap the foot's edge.
    pub(super) root: [[f64; 3]; 2],
    /// From that line to the root.
    off: [f64; 3],
}

pub(super) fn middle([a, b]: [[f64; 3]; 2]) -> [f64; 3] {
    vscale(vadd(a, b), 0.5)
}

/// The plane through `at` square to `n`, its way out.
pub(super) fn plane_at(at: [f64; 3], n: [f64; 3]) -> Option<up_to::Plane> {
    let plane = Plane::from_normal(Vec3::from(at), Vec3::from(n))?;
    Some([plane.origin, plane.x, plane.y].map(arr))
}

/// The size arrows of the fillet `s` at the first joint its picks name, on the side the weld is on (the arrow
/// side's, for a weld on both). They do not depend on its size, so one that does not fit keeps them. `None` for
/// another weld, and on a sketch ([`super::sizes_on_path`]).
pub fn size_arrows(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<SizeArrows> {
    if s.weld_type != "fillet" || s.path.is_some() {
        return None;
    }
    let far = s.side == "other" && !s.both_sides;
    if let Some(sharp) = edge_break::sharp(s, parts, far) {
        return size_arrows(&sharp.asked, &sharp.parts(parts));
    }
    let line = picked(s, "line", parts).ok()?;
    let near = *fillet_joints(&line, parts).0.first()?;
    let pick = if far { far_pick(&near, parts)? } else { near };
    let (pair, on) = joint_faces(&pick, parts)?;
    let flat = on.iter().all(|&(part, face, _)| parts[part].1.planar_face(face).is_some());
    // (the joint itself, from legs that hardly leave it)
    let corner = || corner_with_openings(pair, on, parts, FilletSize::Legs([2.0 * TOUCH; 2]), FilletFace::Flat, None, false);
    let Some(c) = flat.then(corner).flatten() else {
        return at_one_place(s, parts, &pick, flat).or_else(|| beside_lying(s, parts, &pick));
    };
    let legs = [vunit(c.toes[0])?, vunit(c.toes[1])?];
    let at = |t: f64| vadd(c.root, vscale(c.along, t));
    // (over an opening in the joint there is no bead to stand on)
    let longest = c.runs.iter().copied().max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))?;
    let stretch = longest.map(at);
    let throat = direction_between(vscale(legs[0], -1.0), legs[1])?;
    Some(SizeArrows { base: middle(stretch), legs, throat, stretch, root: [at(c.from), at(c.to)], off: [0.0; 3] })
}

/// [`size_arrows`] of a joint whose faces do not meet in a straight corner, from the planes they have where they are
/// nearest the click: round a bar, a tube or a hole, and (`flat`) in the middle of a joint across a gap, from where
/// the two planes meet.
fn at_one_place(s: &WeldSettings, parts: &[(&str, &Body)], pick: &FilletPick, flat: bool) -> Option<SizeArrows> {
    let (pair, on) = joint_faces(pick, parts)?;
    let mut feet = pair;
    let line = if flat {
        let across = joint_picks(pick, parts).and_then(|faces| gapped::across(s, &faces, parts));
        across.map_or([pair[0]; 2], |joint| joint.path)
    } else {
        let rim = tack_paths::shared_edge(pair, on, parts);
        let rim = rim.and_then(|(part, edge)| parts.get(part)?.1.closest_to_point(&[], &[edge], pair[0]).ok().flatten()).map(|near| near.to);
        // (no edge shared: a bar standing off the plate; one lying along it makes no corner)
        let place = rim.or_else(|| ring_at(pair, on, parts).map(|ring| pair[1 - ring.flat])).or_else(|| {
            // (a bar lying along the face: from its own corner, [`beside_lying`])
            if beside_lying(s, parts, pick).is_some() {
                return None;
            }
            // (nor a flat face: where the two faces come nearest each other from the click on)
            let nearest = |i: usize, p: [f64; 3]| {
                let (part, face, _) = on[i];
                parts.get(part)?.1.closest_to_point(&[face], &[], p).ok().flatten().map(|near| near.to)
            };
            for _ in 0..NEARER {
                feet[0] = nearest(0, feet[1])?;
                feet[1] = nearest(1, feet[0])?;
            }
            Some(middle(feet))
        });
        [place?; 2]
    };
    let at = middle(line);
    let plane = |i: usize| {
        let (part, face, n) = on[i];
        let body = parts[part].1;
        let (p, n) = on_face(body, face, at, TOUCH).or_else(|| on_face(body, face, feet[i], TOUCH)).unwrap_or((pair[i], n));
        plane_at(p, n)
    };
    let planes = [plane(0)?, plane(1)?];
    // down each face to the other one
    let down = [up_to::across_to(&planes[0], &planes[1])?, up_to::across_to(&planes[1], &planes[0])?];
    let base = up_to::line_meets_plane(up_to::foot(&planes[0], at)?, down[0], &planes[1])?;
    let (legs, off) = (down.map(|way| vscale(way, -1.0)), vsub(base, at));
    Some(SizeArrows { base, legs, throat: direction_between(down[0], legs[1])?, stretch: line.map(|p| vadd(p, off)), root: line, off })
}

/// How often the place where two curved faces come nearest is looked for again from the last one.
const NEARER: usize = 8;

/// [`size_arrows`] beside a cylinder lying along a flat face (a bar on a plate, a bend on a sheet), from the corner its
/// builder measures the legs from ([`super::LyingRun`]): round a bar that only touches the face the one under its widest
/// point, out along the face and up the side.
fn beside_lying(s: &WeldSettings, parts: &[(&str, &Body)], pick: &FilletPick) -> Option<SizeArrows> {
    let (_, on) = joint_faces(pick, parts)?;
    let radius = on.iter().find_map(|&(part, face, _)| match face_surface(parts.get(part)?.1, face) {
        Some(FaceSurface::Cylinder { radius, .. }) => Some(radius),
        _ => None,
    })?;
    // (the corner is the same for every size: a smaller one where the size asked does not fit)
    let smaller = [2.0, 8.0].map(|part| Some(FilletSize::Legs([radius / part; 2])));
    let mut sizes = std::iter::once(fillet_size(s).ok()).chain(smaller).flatten();
    let run = sizes.find_map(|size| lying_of(pick, parts, size, (FilletFace::Flat, None)))?;
    let [across, off] = [run.frame.x, run.frame.y].map(arr);
    let at = |v: Vec2, end: usize| vadd(run.end(end).0, vadd(vscale(across, v.x), vscale(off, v.y)));
    let root = [at(run.corner, 0), at(run.corner, 1)];
    let out = vscale(across, (run.toes[0] - run.corner).x.signum());
    let under_side = (run.corner.x.abs() - radius).abs() <= TOUCH;
    let up = if under_side { off } else { vunit(vsub(at(run.toes[1], 0), root[0]))? };
    let (part, face, _) = on[0];
    let legs = if parts.get(part)?.1.planar_face(face).is_some() { [out, up] } else { [up, out] };
    SizeArrows::along(root, legs)
}

impl SizeArrows {
    /// Those of a joint straight from end to end of `stretch` (one point twice where it turns), its legs along the unit
    /// ways `legs`.
    pub(super) fn along(stretch: [[f64; 3]; 2], legs: [[f64; 3]; 2]) -> Option<Self> {
        let throat = direction_between(vscale(legs[0], -1.0), legs[1])?;
        Some(Self { base: middle(stretch), legs, throat, stretch, root: stretch, off: [0.0; 3] })
    }

    /// Moved to the middle of the first stretch welded, where the weld `s` is laid on a part of its joint
    /// (From/To, intermittent lengths) as its builder `told`.
    #[must_use]
    pub fn where_laid(self, s: &WeldSettings, told: &[WeldNotice]) -> Self {
        let on_root = |stretch: [[f64; 3]; 2]| (to_segment(middle(stretch), self.root) <= TOUCH).then(|| stretch.map(|p| vadd(p, self.off)));
        let stretch = told.iter().find_map(|notice| match notice {
            WeldNotice::Sections { sections, .. } => sections.iter().filter(|p| !p.skip).find_map(|p| on_root(p.ends)),
            WeldNotice::PathRun { ends } => {
                let ([start, length], way) = (s.extent?, direction_between(ends[0], ends[1])?);
                let to = (start + length).min(run_length(*ends));
                on_root([start, to].map(|t| vadd(ends[0], vscale(way, t))))
            }
            _ => None,
        });
        stretch.map_or(self, |stretch| Self { base: middle(stretch), stretch, ..self })
    }
}
