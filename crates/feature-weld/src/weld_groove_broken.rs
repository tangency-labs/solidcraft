//! Where holes and notches interrupt a groove round an axis (a branch's hole on a girth weld, B46-8): how
//! much of the turn they take, and the weld opened there.
//!
//! The groove is read and filled as if it ran all the way round ([`crate::weld_groove_revolved`]); the weld
//! turned from it is then cut away over every turn where either part's wall is missing, with ends square to
//! the joint, as a straight seam's are at a hole.

use std::f64::consts::TAU;

use cad_geom::path::rotate_about;
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, KernelError, PathSeg, Result, affine, boolean, edge_circle, revolve};

use crate::weld_build::GAP_SLACK;
use crate::weld_groove::near;
use crate::weld_groove_revolved::ring;

/// The joint's axis: a point on it, its direction, the way out turns are counted from, and the way square
/// to both that they go.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Axis {
    pub origin: [f64; 3],
    pub along: [f64; 3],
    pub out: [f64; 3],
    pub side: [f64; 3],
}

impl Axis {
    /// How far along the axis `p` lies, how far from it, and its turn. `None` on the axis.
    fn place(&self, p: Vec3) -> Option<[f64; 3]> {
        let [along, out, side] = [self.along, self.out, self.side].map(|d| affine::distance_along(self.origin, d, p.into()));
        let turn = affine::counterclockwise_sweep(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(out, side))?;
        Some([along, (out * out + side * side).sqrt(), turn])
    }

    /// The way out from the axis at `turn`.
    fn way(&self, turn: f64) -> [f64; 3] {
        rotate_about(self.out.into(), Vec3::from([0.0; 3]), self.along.into(), turn).into()
    }
}

/// What the groove's reader finds of one part's wall.
#[derive(Debug, Default)]
pub(crate) struct Cuts {
    /// The groove faces.
    pub faces: Vec<usize>,
    /// The circles round them (along the axis, radius), each with the widest slit the bead runs on over.
    pub rims: Vec<(Vec2, f64)>,
    /// Their edges that are no arcs of those.
    pub edges: Vec<usize>,
}

/// The turns `cuts` leaves open in the wall of `body`, and those its holes and notches go through within
/// `reach` (from and to along the axis, and from it).
/// shortcut: a hole's edge is followed through its display points, so one widest between two of them is
/// read a hair narrow; upgrade when the kernel gives an edge's extent about an axis.
fn turns_open(body: &Body, cuts: &Cuts, axis: &Axis, reach: [[f64; 2]; 2], tol: f64) -> Result<Vec<[f64; 2]>> {
    let arc = |e: usize| ring(body, e, axis.origin, [axis.along, axis.out, axis.side], tol);
    let mut open = Vec::new();
    // each arc about the axis: its circle, and the turns it runs from and to
    let mut arcs: Vec<(Vec2, [f64; 2])> = Vec::new();
    for e in 0..body.edge_count() {
        if let Some((circle, angle)) = arc(e)
            && let Some(own) = edge_circle(body, e)
            && let Some([_, _, start]) = axis.place(own.start)
        {
            // (from its end: the middle of its curve's parameter is up to 1° off the middle of the arc where the
            // circle is held as a rational spline)
            let ahead = affine::distance_along([0.0; 3], axis.along, [own.axis.x, own.axis.y, own.axis.z]) > 0.0;
            let from = (if ahead { start } else { start - angle }).rem_euclid(TAU);
            arcs.push((circle, [from, from + angle]));
        }
    }
    for &(rim, bridged) in &cuts.rims {
        let mut on: Vec<[f64; 2]> = arcs.iter().filter(|(c, _)| near(*c, rim, tol)).map(|&(_, turns)| turns).collect();
        on.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let after = on.iter().skip(1).copied().chain(on.first().map(|&[from, to]| [from + TAU, to + TAU]));
        let gaps = on.iter().zip(after).map(|(one, next)| [one[1], next[0]]);
        open.extend(gaps.filter(|[from, to]| (to - from) * rim.y > bridged.max(tol)));
    }
    // the edges of the holes' and notches' own walls, and so their outline on the part's sides
    let topology = body.topology();
    let mut edges = cuts.edges.clone();
    for &e in &cuts.edges {
        for wall in topology.edge_face_pair(e).into_iter().flatten().map(|f| f as usize).filter(|f| !cuts.faces.contains(f)) {
            for x in body.rim_edges(&[wall])? {
                if !edges.contains(&x) && arc(x).is_none() {
                    edges.push(x);
                }
            }
        }
    }
    let all = body.edge_faces_and_points();
    for (_, points) in edges.iter().filter_map(|&e| all.get(e)) {
        let places: Vec<[f64; 3]> = points.iter().filter_map(|&p| axis.place(p)).collect();
        open.extend(places.windows(2).filter_map(|w| if let &[p, q] = w { turns_within(p, q, reach) } else { None }));
    }
    Ok(open)
}

/// The turns the step from `p` to `q` goes through where it lies within `reach`.
fn turns_within(p: [f64; 3], q: [f64; 3], reach: [[f64; 2]; 2]) -> Option<[f64; 2]> {
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for ((p, q), [lo, hi]) in p.into_iter().zip(q).zip(reach) {
        let step = q - p;
        if step.abs() < 1e-12 {
            if p < lo || p > hi {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo - p) / step, (hi - p) / step);
        (from, to) = (from.max(a.min(b)), to.min(a.max(b)));
    }
    let way = q[2] - p[2];
    let way = way - TAU * (way / TAU).round();
    let (a, b) = (p[2] + way * from, p[2] + way * to);
    (from <= to).then(|| [a.min(b), a.max(b)])
}

/// `turns` in order from 0 up, those that meet within `slack` as one, those no wider left out.
fn joined(mut turns: Vec<[f64; 2]>, slack: f64) -> Vec<[f64; 2]> {
    for [from, to] in &mut turns {
        let start = from.rem_euclid(TAU);
        (*from, *to) = (start, start + *to - *from);
    }
    turns.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for [from, to] in turns {
        match out.last_mut() {
            Some(last) if from <= last[1] + slack => last[1] = last[1].max(to),
            _ => out.push([from, to]),
        }
    }
    // (the last one may run on over the start)
    while let [first, .., last] = out.as_mut_slice()
        && first[0] + TAU <= last[1] + slack
    {
        last[1] = last[1].max(first[1] + TAU);
        out.remove(0);
    }
    out.retain(|[from, to]| to - from > slack);
    out
}

/// A groove round an axis whose walls holes or notches interrupt, as read.
#[derive(Debug)]
pub(crate) struct Broken {
    pub axis: Axis,
    /// The weld's toe: how far along the axis, and its radius.
    pub toe: Vec2,
    /// The parts, each with what interrupts its wall.
    pub walls: Vec<(Body, Cuts)>,
    pub tol: f64,
}

/// Where a weld round an axis is interrupted.
#[derive(Debug)]
pub(crate) struct Openings {
    axis: Axis,
    toe: Vec2,
    /// How far the weld's section reaches along the axis, and from it.
    reach: [[f64; 2]; 2],
    /// The turns with no weld, in order.
    openings: Vec<[f64; 2]>,
}

impl Broken {
    /// The openings of the weld whose section is `region` in `section`, turned about the line along `turn`
    /// through that plane's origin.
    ///
    /// # Errors
    /// The errors of the kernel calls.
    pub(crate) fn open(&self, section: &Plane, turn: Vec2, region: &Region2) -> Result<Openings> {
        let (axis, toe) = (self.axis, self.toe);
        let no_extent = || KernelError::Failed("a fill with no extent".to_owned());
        let extent = |d: Vec2| affine::region_extent_along(region, d, 1e-9).ok_or_else(no_extent);
        let (x, y) = (extent(Vec2::new(1.0, 0.0))?, extent(Vec2::new(0.0, 1.0))?);
        let ((lo, hi), (from, to), way) = if turn.x == 0.0 { (y, x, section.y) } else { (x, y, section.x) };
        let along = if affine::distance_along([0.0; 3], axis.along, way.into()) < 0.0 { [-hi, -lo] } else { [lo, hi] };
        // (the section lies on one side of the axis, or runs in to it)
        let (near, far) = (from.abs().min(to.abs()), from.abs().max(to.abs()));
        let reach = [along, [if from * to > 0.0 { near } else { 0.0 }, far]];
        let within = reach.map(|[lo, hi]| [lo - self.tol, hi + self.tol]);
        let mut open = Vec::new();
        for (body, cuts) in &self.walls {
            open.extend(turns_open(body, cuts, &axis, within, self.tol)?);
        }
        Ok(Openings { axis, toe, reach, openings: joined(open, GAP_SLACK / toe.y.max(GAP_SLACK)) })
    }
}

impl Openings {
    /// The turns the weld runs over, from each opening to the next; none where they take it all.
    pub(crate) fn beads(&self) -> Vec<[f64; 2]> {
        let next = self.openings.iter().skip(1).copied().chain(self.openings.first().map(|&[from, to]| [from + TAU, to + TAU]));
        self.openings.iter().zip(next).map(|(one, next)| [one[1], next[0]]).filter(|[from, to]| to > from).collect()
    }

    /// The toe's radius.
    pub(crate) fn radius(&self) -> f64 {
        self.toe.y
    }

    /// The toe over the turns `bead`.
    pub(crate) fn course(&self, [from, to]: [f64; 2]) -> PathSeg {
        let Axis { origin, along, .. } = self.axis;
        let center = affine::parallelogram_point(origin, along, self.axis.way(from), self.toe.x, 0.0);
        let a = affine::parallelogram_point(origin, along, self.axis.way(from), self.toe.x, self.toe.y);
        PathSeg::Arc { a: a.into(), center: center.into(), axis: along.into(), angle: to - from }
    }

    /// `bodies`, turned all the way round, without what lies in the openings; each piece left a body.
    ///
    /// # Errors
    /// The errors of the kernel calls.
    pub(crate) fn cut(&self, bodies: Vec<Body>) -> Result<Vec<Body>> {
        let [[left, right], [low, high]] = self.reach;
        // clear of the weld's section, and of a run on its back, by the section's own size
        let clear = (right - left) + (high - low);
        let low = if low > clear { low - clear } else { low / 2.0 };
        let corners = [(left - clear, low), (right + clear, low), (right + clear, high + clear), (left - clear, high + clear)];
        let section = Region2 { outer: Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y))), holes: Vec::new() };
        let mut knives = Vec::new();
        for &[from, to] in &self.openings {
            let plane = Plane { origin: self.axis.origin.into(), x: self.axis.along.into(), y: self.axis.way(from).into() };
            knives.extend(revolve(&plane, std::slice::from_ref(&section), Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), to - from)?);
        }
        let mut out = Vec::new();
        for body in bodies {
            let mut left = Some(body);
            for knife in &knives {
                let Some(whole) = left.take() else { break };
                left = boolean(&whole, knife, BoolOp::Cut)?;
            }
            let Some(left) = left else { continue };
            match left.lumps() {
                Ok(lumps) if !lumps.is_empty() => out.extend(lumps),
                _ => out.push(left),
            }
        }
        Ok(out)
    }
}
