//! What a cutout takes of a wall above the bend it stands on (#24180 W112). The seam between two walls is a
//! weld of its own, so a wall is carried on only to where it ends over the cutout: along that end, down to the bend.

use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface};

use super::bowed::prism;
use super::{
    ALIKE, Arm, Carried, Edges, P3, SAME, Side, TOUCH, all_arms, along_sheet, arr, base_of, cross, dot, near_round, points_of, vadd, vscale, vsub,
    vunit,
};

/// A face looks along a bend, and is a wall's end, from this cosine on: 60 degrees and less aslant.
const END: f64 = 0.5;

/// The cutout in the wall on one side of a bend that ends at it.
pub(super) struct WallCut {
    side: usize,
    /// The faces it leaves in the wall, from the bend's end up to the wall's.
    pub(super) faces: Vec<usize>,
    /// The way up the wall, how far up from the bend it goes, and how far back along the bend's axis.
    up: P3,
    pub(super) high: f64,
    back: f64,
    /// The wall's end over it: a point, and the way out of it.
    end: [P3; 2],
}

/// The way along the sheet on side `side` of `arm`, away from the bend.
fn away_from_bend(arm: &Arm, side: usize) -> Option<P3> {
    let (own, other) = (arm.sides[side].out, arm.sides[1 - side].out);
    vunit(vsub(vscale(own, dot(own, other)), other))
}

/// The cutout that goes on from the end of `arm` into the sheet on its side `side`. `None` where that sheet ends
/// over the bend as it does higher up, or nothing of it stands farther out than the cutout. `other`: the corner's other
/// bend, whose own end is no cutout in this wall. (At a corner over 90 degrees in plan it stands in front of this wall, as
/// far out as this one is thick: the other wall behind it was taken for this one's end.)
fn cut_in_wall(body: &Body, edges: &Edges, arm: &Arm, side: usize, other: &Arm) -> Option<WallCut> {
    let (up, out, [r, big]) = (away_from_bend(arm, side)?, arm.sides[side].out, arm.radii);
    let high = |p: P3| dot(vsub(p, arm.origin), up);
    let in_wall = |p: &P3| (r - SAME..=big + SAME).contains(&dot(vsub(*p, arm.origin), out)) && high(*p) > -SAME;
    let points = |faces: &[usize]| points_of(edges, faces).into_iter().filter(in_wall).collect::<Vec<P3>>();
    // a flat face that ends the wall: its way out, a point, how tall it stands and from where
    let end_on = |f: usize| -> Option<(P3, P3, f64, f64)> {
        let Some(FaceSurface::Plane { normal, .. }) = face_surface(body, f) else { return None };
        let n = arr(normal.vec());
        let on = points(&[f]);
        let [low, top] = on.iter().map(|p| high(*p)).fold([f64::INFINITY, f64::NEG_INFINITY], |[low, top], h| [low.min(h), top.max(h)]);
        (dot(n, arm.w) >= END && top - low > TOUCH).then_some((n, *on.first()?, top - low, low))
    };
    let chain = along_sheet(edges, arm, side, None, &other.faces);
    let own: Vec<(P3, P3)> = arm.faces.iter().filter_map(|&f| end_on(f)).map(|(n, p, ..)| (n, p)).collect();
    let mut best: Option<(usize, [P3; 2], f64, f64)> = None;
    for (k, &(f, _)) in chain.iter().enumerate().filter(|(_, (f, _))| !arm.faces.contains(f)) {
        let Some((n, p, tall, low)) = end_on(f) else { continue };
        // (the bend and the wall end in one plane: the seam starts at the bend, whatever is cut in it higher up)
        if own.iter().any(|&(m, q)| dot(m, n) > 1.0 - ALIKE && dot(vsub(p, q), n).abs() < SAME) {
            return None;
        }
        // (its longest end: a tab on it or a broken corner is shorter)
        if best.as_ref().is_none_or(|&(_, _, t, l)| tall > t + SAME || (tall > t - SAME && low < l)) {
            best = Some((k, [p, n], tall, low));
        }
    }
    let (mut k, end, ..) = best?;
    let mut faces = Vec::new();
    while let Some(from) = chain.get(k).and_then(|link| link.1) {
        k = from;
        faces.extend(chain.get(k).map(|link| link.0).filter(|f| !arm.faces.contains(f)));
    }
    let on = points(&[&faces[..], &arm.faces].concat());
    let top = on.iter().map(|p| high(*p)).fold(0.0, f64::max);
    let back = on.iter().map(|p| dot(*p, arm.w)).fold(f64::INFINITY, f64::min);
    // how far out the wall's end stands, down at the bend
    let inside = vadd(arm.origin, vscale(out, r));
    let stands = dot(inside, arm.w) + dot(vsub(end[0], inside), end[1]) / dot(end[1], arm.w);
    (top > TOUCH && stands > back + TOUCH).then_some(WallCut { side, faces, up, high: top, back, end })
}

/// The walls of the bends `arms`, at one corner, that its cutout goes into, each with the place of its bend. A sheet both
/// bends share is their base, filled with them.
pub(super) fn wall_cuts(body: &Body, edges: &Edges, arms: [&Arm; 2]) -> Vec<(usize, WallCut)> {
    let shared = |s: &Side, other: &Arm| s.outer.iter().any(|f| other.sides.iter().any(|t| t.outer.contains(f)));
    let walls = [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().filter(|&(k, side)| !shared(&arms[k].sides[side], arms[1 - k]));
    walls.filter_map(|(k, side)| Some((k, cut_in_wall(body, edges, arms[k], side, arms[1 - k])?))).collect()
}

impl WallCut {
    /// Whether `at` on `face` lies on it: beside the wall's sheet, no higher than it goes.
    pub(super) fn has(&self, arm: &Arm, face: usize, at: P3) -> bool {
        let ([r, big], from) = (arm.radii, vsub(at, arm.origin));
        (self.faces.contains(&face) || arm.faces.contains(&face))
            && (r - TOUCH..=big + TOUCH).contains(&dot(from, arm.sides[self.side].out))
            && (-TOUCH..=self.high + TOUCH).contains(&dot(from, self.up))
    }

    /// The wall of `c`'s bend carried on over it, a sheet's thickness past it up and back.
    fn sheet(&self, c: &Carried) -> Option<Body> {
        let (arm, [e, n]) = (c.arm, self.end);
        let (w, out, [r, big]) = (arm.w, arm.sides[self.side].out, arm.radii);
        let past = big - r;
        let (back, top) = (self.back - dot(arm.origin, w) - past, self.high + past);
        // how far along the bend the wall's end stands, `h` up it and `d` through its sheet
        let ends = |h: f64, d: f64| dot(vsub(e, vadd(arm.origin, vadd(vscale(self.up, h), vscale(out, d)))), n) / dot(n, w);
        let [low, high] = [0.0, top].map(|h| ends(h, r).max(ends(h, big)));
        let wall = prism(arm.origin, [w, self.up, out], &[[back, 0.0], [low, 0.0], [high, top], [back, top]], [r, big])?;
        if dot(n, out).abs() < ALIKE {
            return Some(wall);
        }
        // (an end cut aslant through the sheet, as a mitre is)
        let (x, long) = (vunit(cross(n, out))?, 4.0 * (top + (high - back).abs() + big));
        let beyond = prism(e, [x, cross(n, x), n], &[[-long, -long], [long, -long], [long, long], [-long, long]], [0.0, long])?;
        solidcraft_kernel::boolean(&wall, &beyond, BoolOp::Cut).ok().flatten()
    }

    /// `fill`, the corner beside the bend of `c`, one with what this cutout lacks of the wall of `body`.
    pub(super) fn filled(&self, body: &Body, fill: &Body, c: &Carried) -> Option<Body> {
        match solidcraft_kernel::boolean(&self.sheet(c)?, body, BoolOp::Cut).ok()? {
            Some(lacks) => solidcraft_kernel::boolean(fill, &lacks, BoolOp::Union).ok().flatten(),
            None => Some(fill.clone()),
        }
    }
}

/// Where the walls of `body` start that end on the faces `ends` at one corner: a point there and the way down to the
/// bend, for each. `None` for walls that stand on no two bends of one base.
pub(in crate::weld_build) fn wall_feet(body: &Body, ends: [usize; 2]) -> Option<[(P3, P3); 2]> {
    let edges = body.edge_faces_and_points();
    if !near_round(body, &edges, &ends) {
        return None;
    }
    let arms = all_arms(body, &edges);
    let on = |f: usize| arms.iter().filter(move |arm| arm.faces.contains(&f));
    let foot = |arm: &Arm, base: usize| Some((arm.origin, vscale(away_from_bend(arm, 1 - base)?, -1.0)));
    on(ends[0]).flat_map(|p| on(ends[1]).map(move |q| (p, q))).find_map(|(p, q)| {
        let [i, j] = base_of(p, q)?;
        Some([foot(p, i)?, foot(q, j)?])
    })
}
