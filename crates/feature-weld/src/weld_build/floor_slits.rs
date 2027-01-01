//! All around a foot whose corners stand on narrow slits in its floor (#24180, B1-17: a cover on a tray's
//! return flanges, its corners on their 0.2 mm mitre gaps). Along a side the bead runs on over such a slit
//! ([`super::slits`]); at a corner the kernel wraps no bead over one. For the builder alone the slit is filled
//! round the corner, where it is no wider than the root gap the weld's standard takes without a word.

use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2};
use solidcraft_kernel::{Body, extrude_planar_regions, union_all};

use super::{
    GAP_SLACK, TOUCH, arr, beside, cross, distance_within, dot, fillet_joints, fillet_leg, fillet_throat, joint_faces, level, open_foot, picked,
    plate_thickness, standing_first, to_segment, vadd, vscale, vsub, vunit, walls,
};
use crate::weld::WeldSettings;
use crate::weld_tolerance::{Deviation, Joint, Sizes};

type P3 = [f64; 3];

/// How far round a corner the floor is filled, in legs: well past the bead, else just past it.
const ROUND: [f64; 2] = [2.0, 1.05];
/// How many places a side the floor round a corner is looked at.
const PLACES: i32 = 8;

/// Narrow slits under the corners of a foot: how wide one may be, the part they are in, what fills them there.
pub(super) struct Slits {
    pub(super) wide: f64,
    under: usize,
    plugs: Vec<Body>,
}

impl Slits {
    /// The fillet `s`, the place of the part with the slits, and that part with them filled. `None` where the
    /// kernel does not fill them.
    pub(super) fn filled(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(WeldSettings, usize, Body)> {
        let on = parts[self.under];
        let one = union_all(&std::iter::once(on.1).chain(&self.plugs).collect::<Vec<_>>()).ok()?;
        Some((beside::onto(s, &[on], &one)?, self.under, one))
    }
}

/// The slits under the corners of the foot the fillet `s` goes all around. `None` for any other weld, and where
/// no corner stands on one.
pub(super) fn under_corners(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Slits> {
    // (the root of a deep weld would run into the slit)
    if s.weld_type != "fillet" || !s.all_around || s.stretch.is_some() || s.size.contains_key("s") {
        return None;
    }
    let joints = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    let (pair, on) = joint_faces(joints.first()?, parts)?;
    let [wall, floor] = standing_first(pair, on, parts);
    let ((part, side, _), (under, _, m), at) = (on[wall], on[floor], pair[floor]);
    if part == under {
        return None;
    }
    let edges = open_foot::level_edges(parts[part].1, m, at);
    let round = walls::ring(&edges, edges.iter().position(|e| e.1 == side)?);
    let body = parts[under].1;
    // the edges of the floor's faces
    let level_with = |p: P3| dot(vsub(p, at), m).abs() <= TOUCH;
    let outline: Vec<Vec<P3>> = body
        .edge_faces_and_points()
        .iter()
        .map(|(_, points)| points.iter().map(|&p| arr(p)).collect::<Vec<P3>>())
        .filter(|points| points.iter().all(|&p| level_with(p)))
        .collect();
    let leg = fillet_leg(s)?;
    let beside_edge = |c: P3| outline.iter().any(|points| points.windows(2).any(|w| to_segment(c, [w[0], w[1]]) < leg));

    let mut corners: Vec<(P3, P3)> = Vec::new();
    for &k in &round {
        for c in edges[k].2 {
            if beside_edge(c) && !corners.iter().any(|(other, _)| to_segment(c, [*other; 2]) < TOUCH) {
                corners.push((c, vunit(vsub(edges[k].3, c))?));
            }
        }
    }
    if corners.is_empty() {
        return None;
    }
    let deep = plate_thickness(body)?;
    let t = plate_thickness(parts[part].1).map_or(deep, |t| t.min(deep));
    let slit = s.tolerance(Joint::Fillet, Deviation::Gap, Sizes { t, a: fillet_throat(s), ..Sizes::default() }, level(s))?.silent + GAP_SLACK;
    let mut plugs = Vec::new();
    for (c, x) in corners {
        let y = cross(m, x);
        // (a point over a slit has metal within half its width; one over a hole, or off the part, has not)
        let whole = |half: f64| {
            let step = |i: i32| half * f64::from(i) / f64::from(PLACES);
            (-PLACES..=PLACES).all(|i| {
                (-PLACES..=PLACES).all(|j| {
                    let p = vadd(c, vadd(vscale(x, step(i)), vscale(y, step(j))));
                    distance_within(body, p, slit) <= 0.5 * slit
                })
            })
        };
        let Some(half) = ROUND.map(|legs| legs * leg).into_iter().find(|&half| whole(half)) else { continue };
        let plane = Plane { origin: c.into(), x: x.into(), y: y.into() };
        let square = Loop2::polygon(&[Vec2::new(-half, -half), Vec2::new(half, -half), Vec2::new(half, half), Vec2::new(-half, half)]);
        plugs.push(extrude_planar_regions(&plane, &[Region2 { outer: square, holes: Vec::new() }], -deep.min(leg), 0.0).ok()?);
    }
    (!plugs.is_empty()).then_some(Slits { wide: slit, under, plugs })
}
