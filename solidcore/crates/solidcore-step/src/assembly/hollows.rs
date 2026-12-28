//! Closed shells of a surface model that are hollows. Each closed shell of such a model is read as
//! a solid of its own, wherever it lies, but a file can write a solid's hollow as one as well: a
//! shell inside another one that faces into its own space (#42564). That space is no material, and
//! the shell belongs to the material around it, as in a solid with voids.
//!
//! What a shell is follows from the model's other closed shells that contain it, whichever way
//! round they are written: a hollow lies inside an odd number of them, and the innermost faces out
//! and has the hollow's walls clear of its own. A shell that does not tell stays as it is read:
//! solids beside each other, solids written inside out, and shells that cross or lie on each other.
//!
//! Containing is asked of points of the shell that keep clear of the other one, on the exact
//! geometry.

use std::cell::OnceCell;

use solidcore_ops::{Body, Order, PointClass, cancel};
use solidcore_record::brep::part::Part;
use solidcore_record::brep::{Brep, Loop, Region, Shell};

use crate::read::R;

/// How many times the two bodies' tolerances together a point of one shell keeps off the other
/// before it tells on which side of it the shell lies.
const CLEAR: f64 = 10.0;

/// One closed shell of a record, as a body that faces outward.
struct Alone {
    body: Body,
    order: Order,
    /// The box round it, where the kernel gives one: every pair of shells asks it first.
    bounds: Option<([f64; 3], [f64; 3])>,
    faces: Vec<usize>,
    tolerance: f64,
    corners: Vec<[f64; 3]>,
    /// A place among the corners of each face, in the order of the faces.
    middles: Vec<[f64; 3]>,
    /// The corners and a point inside each face, made when first asked for ([`Alone::points`]).
    points: OnceCell<Option<Vec<[f64; 3]>>>,
}

/// A closed shell that bounds a region of material, and what is known of the shells around it.
struct Closed {
    shell: u32,
    outward: Option<bool>,
    alone: Option<Alone>,
    /// The shells that contain it (positions in the list), and whether each keeps clear of it.
    around: Vec<(usize, bool)>,
    /// Whether its place against every other shell is known.
    placed: bool,
}

/// Makes the closed shells of `brep`, a surface model, that are hollows of its solids ([`self`])
/// void, and gives each to the region of the solid around it. The record in canonical order again,
/// and where its items were; `None` where there is no hollow.
pub(super) fn with_hollows(brep: &Brep) -> R<Option<Part>> {
    let mut shells = Vec::new();
    for region in brep.regions.iter().skip(1).filter(|r| !r.void) {
        if let [shell] = region.shells.as_slice() {
            shells.push(Closed { shell: *shell, outward: None, alone: None, around: Vec::new(), placed: true });
        }
    }
    if shells.len() < 2 {
        return Ok(None);
    }
    for one in &mut shells {
        one.outward = crate::kernel::shell_volume_positive_at_its_place(brep, one.shell as usize, false).ok();
        stopped()?;
    }
    if shells.iter().all(|s| s.outward != Some(false)) {
        return Ok(None);
    }
    for one in &mut shells {
        one.alone = Alone::of(brep, one.shell, one.outward);
        stopped()?;
    }
    let mut around = Vec::new();
    for (i, one) in shells.iter().enumerate() {
        let mut containers = Vec::new();
        let mut placed = one.alone.is_some();
        for (j, other) in shells.iter().enumerate().filter(|(j, _)| *j != i) {
            stopped()?;
            match (&one.alone, &other.alone) {
                (Some(one), Some(other)) => match one.inside(other) {
                    Some((true, clear)) => containers.push((j, clear)),
                    Some((false, _)) => {}
                    None => placed = false,
                },
                _ => placed = false,
            }
        }
        around.push((containers, placed));
    }
    stopped()?;
    for (one, (containers, placed)) in shells.iter_mut().zip(around) {
        (one.around, one.placed) = (containers, placed);
    }
    // The solid each hollow is in, and the hollow each solid is loose in, by position in the list.
    let mut hollow_of: Vec<Option<usize>> = Vec::new();
    for one in &shells {
        let hollow = one.outward == Some(false) && !one.around.len().is_multiple_of(2);
        let solid = innermost(&shells, one).filter(|(j, clear)| *clear && shells.get(*j).is_some_and(|s| s.outward == Some(true)));
        hollow_of.push(solid.filter(|_| hollow).map(|(j, _)| j));
    }
    if hollow_of.iter().all(Option::is_none) {
        return Ok(None);
    }
    let is_hollow = |j: usize| hollow_of.get(j).copied().flatten().is_some();
    let mut loose_in: Vec<Option<usize>> = Vec::new();
    for (i, one) in shells.iter().enumerate() {
        loose_in.push(innermost(&shells, one).map(|(j, _)| j).filter(|j| !is_hollow(i) && is_hollow(*j)));
    }

    let held: Vec<u32> =
        shells.iter().zip(&hollow_of).zip(&loose_in).filter(|((_, h), l)| h.is_some() || l.is_some()).map(|((s, _), _)| s.shell).collect();
    let listed = |of: &[Option<usize>], j: usize| shells.iter().zip(of).filter(|(_, o)| **o == Some(j)).map(|(s, _)| s.shell).collect::<Vec<_>>();
    let mut regions = Vec::new();
    let mut voids = Vec::new();
    for (r, region) in brep.regions.iter().enumerate() {
        let mut region = region.clone();
        if r == 0 {
            region.shells.retain(|s| !held.contains(s));
        } else if let Some(j) = shells.iter().position(|s| region.shells == [s.shell]) {
            if is_hollow(j) {
                region.shells.extend(listed(&loose_in, j));
                voids.push(Region { shells: region.shells, void: true });
                continue;
            }
            region.shells.extend(listed(&hollow_of, j));
        }
        regions.push(region);
    }
    regions.append(&mut voids);
    let marked = Brep { regions, ..brep.clone() };
    marked.canonical().map(Some).map_err(|e| e.to_string())
}

/// The shell right around `one`, by its position in `shells`, and whether it keeps clear of it:
/// the one inside all the others that contain `one`. `None` where no shell does, or the place of
/// one of them is not known.
fn innermost(shells: &[Closed], one: &Closed) -> Option<(usize, bool)> {
    if !one.placed {
        return None;
    }
    let deepest = one.around.len().checked_sub(1)?;
    let mut at = one.around.iter().copied().filter(|(j, _)| shells.get(*j).is_some_and(|s| s.placed && s.around.len() == deepest));
    let found = at.next()?;
    at.next().is_none().then_some(found)
}

/// The error of a stopped import, so that no shell is left as read because of the stop.
fn stopped() -> R<()> {
    if cancel::is_cancelled() { Err(solidcore_ops::Error::Cancelled.to_string()) } else { Ok(()) }
}

impl Alone {
    /// Shell `shell` of `brep`, turned over where it faces inward; `None` where its side is not
    /// known, or it makes no body.
    fn of(brep: &Brep, shell: u32, outward: Option<bool>) -> Option<Self> {
        let outward = outward?;
        let region = brep.regions.iter().skip(1).position(|r| !r.void && r.shells == [shell])?.checked_add(1)?;
        let mut record = brep.part(&[region]).ok()?.brep;
        if !outward {
            let Some(Shell::Faces { faces, .. }) = record.shells.first_mut() else { return None };
            for side in faces {
                side.forward = !side.forward;
            }
            record = record.canonical().ok()?.brep;
        }
        // (not healed: that takes most of the time a whole import does, and this body only tells
        // inside from outside at points well clear of it)
        let (body, order) = Body::from_record(&record, true).ok()?;
        let corners: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
        let mut middles = Vec::new();
        for face in &record.faces {
            let of: Vec<u32> = match face.loops.first()? {
                Loop::Edges { edges } => edges.iter().filter_map(|e| record.edges.get(e.edge as usize)).map(|e| e.vertices[0]).collect(),
                Loop::Vertex { vertex } => vec![*vertex],
            };
            let of: Vec<[f64; 3]> = of.iter().filter_map(|v| corners.get(*v as usize).copied()).collect();
            let sum = of.iter().fold([0.0; 3], |[x, y, z], [px, py, pz]| [x + px, y + py, z + pz]);
            middles.push(sum.map(|x| x / of.len() as f64));
        }
        let bounds = body.ray_bounds().ok();
        Some(Alone {
            body,
            order,
            bounds,
            faces: (0..record.faces.len()).collect(),
            tolerance: record.tolerance,
            corners,
            middles,
            points: OnceCell::new(),
        })
    }

    /// Points of the shell: its corners, and one inside each face, clear of the face's edges.
    /// `None` where a face has no such point. Finding them asks the kernel several times a face,
    /// so only a shell whose corners all lie in the box of another one has them made.
    fn points(&self) -> Option<&[[f64; 3]]> {
        let made = || {
            let mut points = self.corners.clone();
            for (f, middle) in self.middles.iter().enumerate() {
                points.push(self.body.face_point_clear_of_edges(&self.order, f, *middle, 2.0 * CLEAR * self.tolerance).ok()??);
            }
            Some(points)
        };
        self.points.get_or_init(made).as_deref()
    }

    /// Whether this shell lies inside `other`, and whether every point of it asked keeps clear of
    /// it. `None` where no point is clear of it, or some lie inside and some outside.
    fn inside(&self, other: &Alone) -> Option<(bool, bool)> {
        let clear = CLEAR * (self.tolerance + other.tolerance);
        if let Some((lo, hi)) = &other.bounds {
            let past = |p: &[f64; 3]| p.iter().zip(lo.iter().zip(hi)).any(|(x, (lo, hi))| *x < lo - clear || *x > hi + clear);
            if self.corners.iter().any(past) || self.points()?.iter().any(past) {
                return Some((false, true));
            }
        }
        let points = self.points()?;
        let nearest = other.body.closest_to_points(&other.order, &other.faces, points).ok()?;
        let far = |n: &Option<solidcore_ops::MembersClosest>| n.as_ref().map(|n| n.distance > clear);
        let mut off = Vec::new();
        let mut all_clear = true;
        for (point, nearest) in points.iter().zip(&nearest) {
            if far(nearest)? {
                off.push(*point);
            } else {
                all_clear = false;
            }
        }
        let mut found = None;
        for class in other.body.classify_points(&off).ok()? {
            let inside = match class.ok()? {
                PointClass::Inside => true,
                PointClass::Outside => false,
                PointClass::OnBoundary => return None,
            };
            if *found.get_or_insert(inside) != inside {
                return None;
            }
        }
        found.map(|inside| (inside, all_clear))
    }
}
