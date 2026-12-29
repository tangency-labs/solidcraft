//! The joints of [`super`] whose open side is no flat face (W682): a pipe with clearance in a round hole through a curved
//! plate (a nozzle set into a shell), and a part whose curved foot stands a little off the part it was cut to fit (a branch
//! coped to its shell, a saddle). For the builder alone the hole is closed up to the pipe, or the foot carried on to the
//! part under it, and the bead is the one of parts that touch.
//!
//! Not here: a hole that is not round (a box section's), one with a chamfer, a coped foot named by one straight edge, a
//! face turned about an axis of its own part (a chamfer, a bevel, a saddle open at both ends).

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp, FaceSurface, boolean, edge_circle, face_surface};

use super::super::{all_touch, edges_close};
use super::{
    By, DEFAULT_REACH_MM, GAP_SLACK, OFF_JOINT, Open, P3, Picked, TOUCH, arr, axis_at, box_beyond, boxes_beyond, distance_within, distances, dot,
    edge_samples, named, nearest_point, on_face, others_near, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld_plug::{curved_openings, inner_point};
use crate::weld_surfacing::whole_face;

/// How a gap onto a curved face is closed.
pub(super) enum Seat {
    /// The walls `faces` of a round hole of `radius` through a curved plate, which lie from `span[0]` to `span[1]` along
    /// `way` from `at`, a point of the axis of the bar in it, `thick` its radius.
    Hole { faces: Vec<usize>, radius: f64, at: P3, way: P3, span: [f64; 2], thick: f64 },
    /// The curved foot `faces`, a point `inside` each, over the part `under`, `most` off it at its widest; the way its round
    /// wall runs down to it. `arcs`: it runs out at both ends in a circular arc, as under a square branch.
    Foot { faces: Vec<usize>, inside: Vec<Vec3>, under: Box<Body>, most: f64, down: Option<P3>, arcs: bool },
}

/// The first joint picked in `line` that is open so. `None` too where the parts are as near as parts that touch.
/// `around`: the weld goes on past the edges picked, all around or on the other side.
pub(super) fn open(line: &[Picked], around: bool, parts: &[(&str, &Body)]) -> Option<Open> {
    let named = named(&[line]);
    let mut pairs: Vec<[usize; 2]> = Vec::new();
    for p in line {
        // (a part clicked alone goes with the one its click is nearest: a lug's shell not with a nozzle elsewhere in it)
        let off = |&b: &usize| p.at.and_then(|q| nearest_point(parts[b].1, q)).map_or(f64::INFINITY, |(d, _)| d);
        let nearest = || others_near(p.part, parts).into_iter().min_by(|x, y| off(x).total_cmp(&off(y)));
        let others = if named.len() > 1 { named.clone() } else { nearest().into_iter().collect() };
        for pair in others.into_iter().filter(|&b| b != p.part).map(|b| [p.part, b]) {
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    }
    pairs.retain(|&[a, b]| ![a, b].iter().any(|&k| parts[k].1.is_mesh()) && !boxes_beyond(parts[a].1, parts[b].1, DEFAULT_REACH_MM));
    pairs.iter().find_map(|&pair| hole(line, pair, parts)).or_else(|| pairs.iter().find_map(|&pair| foot(line, pair, around, parts)))
}

/// The round hole of part `a`, picked by a rim or a face it opens onto, that part `b` runs through with clearance.
fn hole(line: &[Picked], [a, b]: [usize; 2], parts: &[(&str, &Body)]) -> Option<Open> {
    let (body, bar) = (parts[a].1, parts[b].1);
    let edges = body.edge_faces_and_points();
    curved_openings(body).ok()?.into_iter().find_map(|hole| {
        let of_wall = |f: &u32| hole.faces.contains(&(*f as usize));
        let skins: Vec<usize> = hole.ends.iter().flat_map(|&end| whole_face(body, end)).collect();
        let picks_it = |p: &Picked| {
            if p.edge { edges.get(p.index).is_some_and(|(fs, _)| fs.iter().any(of_wall)) } else { skins.contains(&p.index) }
        };
        if !line.iter().any(|p| p.part == a && picks_it(p)) {
            return None;
        }
        let &wall = hole.faces.first()?;
        let FaceSurface::Cylinder { origin, axis, radius } = face_surface(body, wall)? else { return None };
        // (one cylinder all through: no step and no chamfer)
        let one = whole_face(body, wall);
        if !hole.faces.iter().all(|f| one.contains(f)) {
            return None;
        }
        let (origin, way) = (arr(origin), arr(axis.vec()));
        (0..bar.face_count()).find_map(|face| {
            let FaceSurface::Cylinder { origin: on, axis: own, radius: thick } = face_surface(bar, face)? else { return None };
            if dot(arr(own.vec()), way).abs() <= 1.0 - 1e-6 || thick >= radius {
                return None;
            }
            let at = axis_at(arr(on), arr(own.vec()), origin, way);
            let off = to_segment(at, [origin; 2]);
            let gap = [radius - thick - off, radius - thick + off];
            if gap[0] < -GAP_SLACK || gap[1] <= TOUCH || gap[1] > DEFAULT_REACH_MM + GAP_SLACK {
                return None;
            }
            let level = |p: P3| dot(vsub(p, at), way);
            // (its outside, on either side of a rim: it runs through there)
            let runs_through = hole.rims.iter().any(|&rim| {
                let out = vunit(vsub(rim, vadd(at, vscale(way, level(rim)))));
                out.is_some_and(|out| {
                    [1.0, -1.0].into_iter().any(|half| {
                        let out = vscale(out, half);
                        [OFF_JOINT, -OFF_JOINT].into_iter().all(|by| {
                            let p = vadd(vadd(at, vscale(out, thick)), vscale(way, level(rim) + by));
                            on_face(bar, face, p, TOUCH).is_some_and(|(_, n)| dot(n, out) > 0.0)
                        })
                    })
                })
            });
            if !runs_through {
                return None;
            }
            let walls = edges.iter().filter(|(fs, _)| fs.iter().any(of_wall)).flat_map(|(_, pts)| pts.iter());
            let span = walls.map(|&p| level(arr(p))).fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], l| [lo.min(l), hi.max(l)]);
            let seat = Seat::Hole { faces: hole.faces.clone(), radius, at, way, span, thick };
            Some(Open { gap, pair: [a, b], by: By::Seat(seat) })
        })
    })
}

/// The curved foot of part `a` beside a wall or an edge picked, all of its rim within a gap's reach of part `b` and looking at it.
/// Its gap is the one under the edges picked, or beside the walls picked, all of the rim's only for a weld `around`: a brace
/// that touches along the wall clicked is welded there, however far its other side stands off.
fn foot(line: &[Picked], [a, b]: [usize; 2], around: bool, parts: &[(&str, &Body)]) -> Option<Open> {
    let (body, under) = (parts[a].1, parts[b].1);
    let edges = body.edge_faces_and_points();
    let walls: Vec<usize> = line.iter().filter(|p| p.part == a && !p.edge).flat_map(|p| whole_face(body, p.index)).collect();
    let picks_it = |e: usize, fs: &[u32]| {
        around || line.iter().any(|p| p.part == a && p.edge && p.index == e) || fs.iter().any(|f| walls.contains(&(*f as usize)))
    };
    let mut beside: Vec<u32> = Vec::new();
    for p in line.iter().filter(|p| p.part == a) {
        for (e, (fs, _)) in edges.iter().enumerate() {
            let picked = if p.edge { e == p.index } else { fs.contains(&(p.index as u32)) };
            if picked {
                beside.extend(fs);
            }
        }
    }
    beside.sort_unstable();
    beside.dedup();
    beside.into_iter().map(|f| f as usize).filter(|&f| body.planar_face(f).is_none()).find_map(|f| {
        let faces = whole_face(body, f);
        let own = |g: &u32| faces.contains(&(*g as usize));
        // (with a circle in its rim it is turned about an axis of its own: a chamfer, a bevel, a bore, a rolled sheet's
        // inside, whose beads are other builders'. A ball's is round however the part on it is cut)
        let round = matches!(face_surface(body, f), Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. } | FaceSurface::Torus { .. }));
        let arcs = round && edges.iter().enumerate().any(|(e, (fs, _))| fs.iter().any(own) && edge_circle(body, e).is_some());
        // (but one of the radius of the part under it was cut to fit that one)
        let radius = |b: &Body, g: usize| match face_surface(b, g)? {
            FaceSurface::Cylinder { radius, .. } => Some(radius),
            _ => None,
        };
        let fitted = || Some((radius(body, f)? - radius(under, under.nearest_face(inner_point(body, f)?.into())?.1)?).abs() <= GAP_SLACK);
        if arcs && fitted() != Some(true) {
            return None;
        }
        // each edge round it: the foot's face there, the wall's, whether it is picked, and points along it
        let rim: Vec<(usize, usize, bool, Vec<Vec3>)> = edges
            .iter()
            .enumerate()
            .filter_map(|(e, (fs, pts))| {
                let (foot, wall) = (*fs.iter().find(|g| own(g))?, *fs.iter().find(|g| !own(g))?);
                Some((foot as usize, wall as usize, picks_it(e, fs), edge_samples(pts)))
            })
            .collect();
        let samples: Vec<Vec3> = rim.iter().flat_map(|(.., pts)| pts.iter().copied()).collect();
        let off = distances(under, &samples);
        let most = off.iter().copied().fold(0.0, f64::max);
        let welded = rim.iter().flat_map(|(_, _, picked, pts)| pts.iter().map(move |_| *picked));
        let own_gap = off.iter().zip(welded).filter(|(_, picked)| *picked);
        let gap = own_gap.fold([f64::INFINITY, 0.0_f64], |[lo, hi], (&d, _)| [lo.min(d), hi.max(d)]);
        if samples.is_empty() || gap[1] <= TOUCH || most > DEFAULT_REACH_MM + GAP_SLACK {
            return None;
        }
        let normal = |g: usize, p: Vec3| body.face_normal_at(g, p).ok().flatten().map(arr);
        let looks = |g: usize, p: Vec3| {
            nearest_point(under, arr(p))
                .is_some_and(|(d, to)| d <= GAP_SLACK || vunit(vsub(to, arr(p))).zip(normal(g, p)).is_some_and(|(way, n)| dot(way, n) > 0.5))
        };
        if !rim.iter().all(|(g, _, _, pts)| pts.iter().all(|&p| looks(*g, p))) {
            return None;
        }
        let inside: Vec<Vec3> = faces.iter().map(|&g| inner_point(body, g).map(Vec3::from)).collect::<Option<_>>()?;
        let n = normal(*faces.first()?, *inside.first()?)?;
        let down = rim.iter().find_map(|&(_, wall, ..)| match face_surface(body, wall)? {
            FaceSurface::Cylinder { axis, .. } => Some(vscale(arr(axis.vec()), dot(arr(axis.vec()), n).signum())),
            _ => None,
        });
        let seat = Seat::Foot { faces, inside, under: Box::new(under.clone()), most, down, arcs };
        Some(Open { gap, pair: [a, b], by: By::Seat(seat) })
    })
}

/// The edges of `body` that lie on `other` all along, between a face that lies there and one that does not.
fn rims(body: &Body, other: &Body) -> Vec<usize> {
    // (a face with no point counts as off: its edge is not left without a bead, untold)
    let off = |f: &u32| inner_point(body, *f as usize).is_none_or(|p| distance_within(other, p, TOUCH) > TOUCH);
    let lies = |pts: &[Vec3]| {
        pts.first().is_some_and(|&p| !box_beyond(other, arr(p), TOUCH)) && all_touch(other, &pts.iter().map(|&p| arr(p)).collect::<Vec<P3>>())
    };
    let edges = body.edge_faces_and_points();
    edges.iter().enumerate().filter(|(_, (fs, pts))| lies(pts) && fs.iter().any(off)).map(|(e, _)| e).collect()
}

impl Seat {
    /// `body` closed over its gap. `None` where the kernel does not make it, or it does not fit all round.
    pub(super) fn close(&self, body: &Body) -> Option<Body> {
        let pieces = body.lumps().ok()?.len();
        let whole = |cut: &Body| cut.lumps().is_ok_and(|lumps| lumps.len() == pieces);
        match self {
            // the plate healed over its hole, and a hole cut again as wide as the bar
            Self::Hole { faces, radius, at, way, span: [lo, hi], thick } => {
                let healed = solidcraft_kernel::delete_faces(body, faces).ok()?;
                // (a dished plate stands higher over its hole than at the rim: a cap left there is a piece more. No further
                // than that at first, for the shell's far side)
                [radius / 4.0, *radius].into_iter().find_map(|past| {
                    let from = vadd(*at, vscale(*way, lo - past));
                    let bar = solidcraft_kernel::cylinder(from.into(), (*way).into(), *thick, hi - lo + 2.0 * past).ok()?;
                    boolean(&healed, &bar, BoolOp::Cut).ok().flatten().filter(whole)
                })
            }
            // the foot carried on into the part under it, less that part
            Self::Foot { inside, under, most, down, .. } => {
                let into = 2.0 * TOUCH;
                let fits = |longer: &Body| {
                    let cut = boolean(longer, under, BoolOp::Cut).ok().flatten().filter(whole)?;
                    let rims = rims(&cut, under);
                    (!rims.is_empty() && edges_close(&cut, rims)).then_some(cut)
                };
                let moved = solidcraft_kernel::offset_faces(body, inside, most + into).ok();
                // (a foot the kernel does not move: the part and itself once more, further down along its round wall)
                moved.and_then(|longer| fits(&longer)).or_else(|| {
                    let by = vscale((*down)?, 2.0 * most + into);
                    let lower = solidcraft_kernel::transform(body, by.into(), Vec3::ZERO, by.into(), 0.0).ok()?;
                    fits(&boolean(body, &lower, BoolOp::Union).ok().flatten()?)
                })
            }
        }
    }

    /// Whether an edge between `faces` of the part as it stands is a rim that moves as it is closed.
    pub(super) fn moves(&self, faces: &[u32]) -> bool {
        let (Self::Hole { faces: own, .. } | Self::Foot { faces: own, .. }) = self;
        faces.iter().any(|f| own.contains(&(*f as usize)))
    }
}

/// The rim with the points `before`, clicked at `q`, found again on `body`, closed up to `other`: its edges, each with a point.
/// One closed edge may be two now, and is all of them; for a weld's start (`start`) the one nearest `q`.
pub(super) fn rim_now(before: &[Vec3], q: P3, [body, other]: [&Body; 2], start: bool) -> Option<Vec<(usize, P3)>> {
    let rims = rims(body, other);
    let near = |&e: &usize| body.closest_to_point(&[], &[e], q).ok().flatten().map(|c| (c.distance, e, c.to));
    let (_, edge, at) = rims.iter().filter_map(near).min_by(|x, y| x.0.total_cmp(&y.0))?;
    let closed = before.first().zip(before.last()).is_some_and(|(&a, &b)| to_segment(arr(a), [arr(b); 2]) <= TOUCH);
    let mut found = vec![(edge, at)];
    if closed && !start {
        let chain = solidcraft_kernel::curve_chain_of_edges(body, &[edge], solidcraft_geom::TANGENT_CHAIN).ok()?;
        for e in chain.into_iter().filter(|e| *e != edge && rims.contains(e)) {
            found.push((e, arr(solidcraft_kernel::edge_middle(body, e).ok().flatten()?)));
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use solidcraft_kernel::{Body, BoolOp};

    use super::super::{By, Open};
    use super::{Picked, Seat, open};
    use crate::weld_motion_tests::block;

    fn bar(at: [f64; 3], way: [f64; 3], r: f64, long: f64) -> Body {
        solidcraft_kernel::cylinder(at.into(), way.into(), r, long).unwrap()
    }

    fn less(a: &Body, b: &Body) -> Body {
        solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap()
    }

    fn on_face(body: &Body, part: usize, q: [f64; 3]) -> Picked {
        Picked { part, index: body.nearest_face(q.into()).unwrap().1, at: Some(q), edge: false }
    }

    /// A shell 219.1 x 6.3 with a nozzle 2.85 loose at its middle, and a lug on it 60 along. One click on the skin beside the
    /// lug is no weld of the nozzle's; one beside the nozzle is.
    #[test]
    fn a_click_on_a_shell_names_the_part_beside_it_w682() {
        let (y, up) = ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let whole = less(&bar([0.0, -100.0, 0.0], y, 109.55, 200.0), &bar([0.0, -101.0, 0.0], y, 103.25, 202.0));
        let shell = less(&whole, &bar([0.0, 0.0, 50.0], up, 33.0, 100.0));
        let nozzle = bar([0.0, 0.0, 88.25], up, 30.15, 81.75);
        let lug = block([-5.0, 60.0, 109.5], [5.0, 80.0, 140.0]);
        let parts = [("shell", &shell), ("nozzle", &nozzle), ("lug", &lug)];
        // (8 aside on the skin: 109.55 squared less 64 is 109.2575 squared)
        assert!(open(&[on_face(&shell, 0, [8.0, 70.0, 109.2575])], false, &parts).is_none(), "beside the lug");
        let at_nozzle = open(&[on_face(&shell, 0, [0.0, 36.0, 109.55])], false, &parts);
        assert!(matches!(at_nozzle, Some(Open { by: By::Seat(Seat::Hole { .. }), pair: [0, 1], .. })), "beside the nozzle");
    }

    /// No foot is cut to fit there: a hole's chamfer 1 x 45 degrees, by its lower edge, and the bevel of a tube standing on a
    /// plate, 2.5 high. The bevel's gap runs from 0 to 2.5, past what a fillet bridges, and refused it.
    #[test]
    fn a_chamfer_and_a_bevel_are_no_coped_feet_w682() {
        let up = [0.0, 0.0, 1.0];
        let rod = bar([0.0, 0.0, -20.0], up, 15.0, 60.0);
        let plate = less(&block([-60.0, -60.0, 0.0], [60.0, 60.0, 10.0]), &bar([0.0, 0.0, -1.0], up, 15.0, 12.0));
        let plate = solidcraft_kernel::chamfer(&plate, &[[15.0, 0.0, 10.0].into()], 1.0).unwrap();
        let q = [15.0, 0.0, 9.0];
        let index = plate.nearest_edge(q.into(), 1e-3).unwrap().unwrap().0;
        let chamfer = Picked { part: 0, index, at: Some(q), edge: true };
        assert!(open(&[chamfer], false, &[("plate", &plate), ("rod", &rod)]).is_none(), "a chamfer");

        let tube = less(&bar([0.0; 3], up, 15.0, 40.0), &bar([0.0, 0.0, -1.0], up, 12.0, 42.0));
        let tube = solidcraft_kernel::chamfer(&tube, &[[15.0, 0.0, 0.0].into()], 2.5).unwrap();
        let floor = block([-60.0, -60.0, -10.0], [60.0, 60.0, 0.0]);
        let picks = [on_face(&tube, 0, [15.0, 0.0, 20.0]), on_face(&floor, 1, [40.0, 40.0, 0.0])];
        assert!(open(&picks, false, &[("tube", &tube), ("floor", &floor)]).is_none(), "a bevel");
    }
}
