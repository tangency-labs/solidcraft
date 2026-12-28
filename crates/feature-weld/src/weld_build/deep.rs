//! How deep a fillet's penetration (s) may go before its root comes out at the back of a part: a plate
//! 12 mm thick holds no root 14 mm deep (B10-8). A size bigger than the parts allow gets the size that
//! fits, and the user is told (#24180, Fit).

use cad_geom::about_line::{arc_under, lean, off_line};
use cad_geom::circle_points;
use cad_geom::det::DetMath as _;
use cad_geom::profile::Seg2Geom as _;
use cad_geom::vec_geom::Vec3Geom as _;
use solidcraft_kernel::api::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface, planar_regions_boolean};
use solidcraft_weld_curved::ROOT_STRIPS;

use super::{
    BLEND_OVERLAP, WeldNotice, around_picks, arr, comes_out, dot, fillet_face, fillet_joints, fillet_size, joint_faces, picked, root_arc,
    thick_behind, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::{FilletFace, FilletSize};

/// The settings `s` with its throat with penetration cut to the deepest whole tenth that every part of
/// its joints holds, and the notice that says so. `None` where the one asked fits, or there is none.
pub(super) fn held_in_parts(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(WeldSettings, WeldNotice)> {
    let &asked = s.size.get("s")?;
    let (size, face) = (fillet_size(s).ok()?, fillet_face(s));
    // (blended toes as far out as asked: a root from toe to toe goes deeper the farther they are)
    let run_out = if s.blend_toes { s.overlap.unwrap_or(BLEND_OVERLAP) } else { 0.0 };
    let joints = match s.all_around.then(|| around_picks(s, parts)).flatten() {
        Some(around) => around,
        None => fillet_joints(&picked(s, "line", parts).ok()?, parts).0,
    };
    // the least s of all, the part it is for, and that joint's legs and angle
    let mut least: Option<(f64, &str, [f64; 2], f64)> = None;
    for (pair, on) in joints.iter().filter_map(|pick| joint_faces(pick, parts)) {
        let angle = std::f64::consts::PI - dot(on[0].2, on[1].2).clamp(-1.0, 1.0).det_acos();
        let half = (angle / 2.0).det_cos();
        if half < 1e-6 {
            continue;
        }
        let legs = match (size, face) {
            (FilletSize::Legs(legs), _) => legs,
            (FilletSize::Throat(a), FilletFace::Concave { depth }) => [(a + depth) / half; 2],
            (FilletSize::Throat(a), _) => [a / half; 2],
        };
        for i in [0, 1] {
            let (part, surface, n) = on[i];
            let (name, body) = parts[part];
            let Some(thick) = thickness(body, surface, pair[i], n, on[1 - i].2) else { continue };
            let legs = [legs[i], legs[1 - i]];
            // (no root at that s, smaller than the throat or not to be drawn: nothing comes out)
            let holds = |deep: f64| root_depth((legs, run_out), angle, face, deep).is_none_or(|d| d <= thick + 1e-6);
            if holds(asked) {
                continue;
            }
            let (mut fits, mut past) = (0.0, asked);
            for _ in 0..50 {
                let middle = 0.5 * (fits + past);
                if holds(middle) {
                    fits = middle;
                } else {
                    past = middle;
                }
            }
            if least.is_none_or(|l| fits < l.0) {
                least = Some((fits, name, legs, angle));
            }
        }
    }
    let (fits, name, legs, angle) = least?;
    let fits = (10.0 * fits).floor() / 10.0;
    let mut held = s.clone();
    let built = if root_depth((legs, run_out), angle, face, fits).is_some() {
        held.size.insert("s".to_owned(), fits);
        format!("it is built {fits:.2} mm deep, the deepest that stays inside")
    } else {
        held.size.remove("s");
        "there is no room for any, and the weld is built without it".to_owned()
    };
    Some((held, WeldNotice::Curved(format!("A throat with penetration (s) of {asked:.2} mm would come out at the back of {name}: {built}."))))
}

/// The throat with penetration `asked` where it `holds`, else the deepest whole tenth of a mm that does.
pub(super) fn deepest(asked: f64, holds: impl Fn(f64) -> bool) -> f64 {
    if holds(asked) {
        return asked;
    }
    let (mut fits, mut past) = (0.0, asked);
    for _ in 0..50 {
        let middle = 0.5 * (fits + past);
        if holds(middle) {
            fits = middle;
        } else {
            past = middle;
        }
    }
    (10.0 * fits).floor() / 10.0
}

/// The root of a section whose corner is at the origin, from the toe `p` to the toe `q`, its legs out to `legs`
/// ([`root_arc`]); where the bead there is as thick as `deep` already, through the corner.
pub(super) fn arc(p: Vec2, q: Vec2, legs: [Vec2; 2], face: FilletFace, deep: f64) -> Option<Seg2> {
    let corner = Vec2::new(0.0, 0.0);
    match root_arc(p, q, corner, legs, face, deep) {
        Err(WeldNotice::PenetrationTooSmall { .. }) => circle_points::arc_round(p, q, corner, circle_points::off_chord(p, q, corner)?),
        arc => arc.ok(),
    }
}

/// [`arc`] between plain toes in [`ROOT_STRIPS`] pieces, by the points between them.
pub(super) fn points(p: Vec2, q: Vec2, face: FilletFace, deep: f64) -> Option<Vec<Vec2>> {
    let arc = arc(p, q, [p, q], face, deep)?;
    Some((1..ROOT_STRIPS).map(|k| arc.point_at(k as f64 / ROOT_STRIPS as f64)).collect())
}

/// The metal a penetration `deep` fuses under the legs from `corner` to its plain `toes`: between them and [`root_arc`].
pub(super) fn under_legs(toes: [Vec2; 2], corner: Vec2, face: FilletFace, deep: f64) -> std::result::Result<Region2, WeldNotice> {
    let [mut p, mut q] = toes;
    if circle_points::off_chord(p, q, corner).is_some_and(|off| off < 0.0) {
        (p, q) = (q, p);
    }
    let arc = root_arc(p, q, corner, toes, face, deep)?;
    Ok(Region2 { outer: Loop2 { segs: vec![arc, Seg2::Line { a: q, b: corner }, Seg2::Line { a: corner, b: p }] }, holes: Vec::new() })
}

/// The section `region` of a bead beside a round part, its `toes` and the `corner` its legs are measured from, in one
/// with the metal a penetration `deep` fuses past that corner. The groove between the two parts, which such a bead fills
/// deeper than its corner, stays in it.
pub(super) fn beside_round(region: Region2, toes: [Vec2; 2], corner: Vec2, face: FilletFace, deep: f64) -> std::result::Result<Region2, WeldNotice> {
    let root = under_legs(toes, corner, face, deep)?;
    let mut one = planar_regions_boolean(&[region], &[root], BoolOp::Union, 1e-7).unwrap_or_default();
    // (from a toe over the round part's widest point the line to the corner dips into that part: what it cuts off
    // there, between bead and root, is fused with them and no hole, W671)
    let whole = one.pop().filter(|_| one.is_empty()).ok_or(WeldNotice::PenetrationNotDrawn)?;
    Ok(Region2 { outer: whole.outer, holes: Vec::new() })
}

/// The section of a curved bead at one place of its root, as its penetration is read there.
pub(super) struct Cut<'a> {
    /// The root there, the way out of the corner between the two faces, and the plain toes on them.
    pub(super) root: Vec3,
    pub(super) out: Vec3,
    pub(super) toes: [Vec3; 2],
    /// Each face: its part, the face, and its outward normal at the root.
    pub(super) faces: [(&'a Body, usize, Vec3); 2],
}

impl Cut<'_> {
    /// The throat with penetration `asked`, or the deepest whole tenth of a mm that comes out nowhere at the back of the
    /// part behind face `i`: how thick that is there. `dip`: how far a concave face dips.
    pub(super) fn held(&self, i: usize, dip: f64, asked: f64) -> f64 {
        let ((body, face, n), beside) = (self.faces[i], self.faces[1 - i].2);
        let Some(thick) = thickness(body, face, arr(self.root), arr(n), arr(beside)) else { return asked };
        let round = match face_surface(body, face) {
            Some(FaceSurface::Cylinder { origin, axis, radius }) => Some((origin, axis.vec(), radius)),
            _ => None,
        };
        let under = |q: Vec3| match round {
            Some((origin, axis, radius)) => {
                let deep = radius - off_line(q, origin, axis).len();
                if lean(n, off_line(self.root, origin, axis)) < 0.0 { -deep } else { deep }
            }
            None => lean(self.root - q, n),
        };
        let [a, b] = self.toes;
        let root = |deep: f64| arc_under(a, b, self.root, self.out, deep + dip, ROOT_STRIPS);
        deepest(asked, |deep| root(deep).is_none_or(|points| points.into_iter().all(|q| under(q) <= thick + 1e-6)))
    }
}

/// How deep behind the face its first leg lies on the root of a fillet goes, `legs` long on faces at
/// `angle` and its toes run out `run_out` past them, fused to the throat with penetration `deep` ([`root_arc`]). `None`
/// where it has no root.
fn root_depth((legs, run_out): ([f64; 2], f64), angle: f64, face: FilletFace, deep: f64) -> Option<f64> {
    // the first face along x, the corner at the origin
    let corner = Vec2::new(0.0, 0.0);
    let (sin, cos) = angle.det_sin_cos();
    let ends = |out: f64| {
        let [on, up] = legs.map(|leg| leg + out);
        [Vec2::new(on, 0.0), Vec2::new(up * cos, up * sin)]
    };
    let [mut p, mut q] = ends(run_out);
    if circle_points::off_chord(p, q, corner)? < 0.0 {
        (p, q) = (q, p);
    }
    Some(-root_arc(p, q, corner, ends(0.0), face, deep).ok()?.bounds().min.y)
}

/// How thick `body` is behind its face `face` (outward normal `n`) at `p`: read in from the face, farther
/// from the joint along the other face's normal `other` where the part is cut at a slant there, as
/// [`super::thinner_sheet`] reads it. A round bar or tube standing on the other part holds a root to its
/// axis at most, where the root turned round it meets itself.
pub(crate) fn thickness(body: &Body, face: usize, p: [f64; 3], n: [f64; 3], other: [f64; 3]) -> Option<f64> {
    const OFF: f64 = 0.05;
    let across = vunit(vsub(other, vscale(n, dot(other, n))))?;
    let (inside, back) = (vsub(p, vscale(n, OFF)), vscale(n, -1.0));
    let behind = |step: f64| {
        let from = vadd(inside, vscale(across, step));
        // (under a coped tube's foot the ray would pass below the near wall and come out at the far one's foot, W671)
        if !super::holds(body, from) {
            return None;
        }
        let (far, _, out) = comes_out(body, from, back)?;
        (dot(out, back) > 0.99).then_some(far + OFF)
    };
    let thick = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().find_map(behind).or_else(|| thick_behind(body, inside, back, None))?;
    Some(match face_surface(body, face) {
        Some(FaceSurface::Cylinder { origin, radius, .. }) if dot(n, vsub(p, arr(origin))) > 0.0 => thick.min(radius),
        _ => thick,
    })
}
