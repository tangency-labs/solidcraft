//! Closed shells of a surface model that are written inside out. Each closed shell of such a model
//! bounds a solid of its own, and the file may write it either way round. One facing inward is
//! either a cavity, which stays as it is, or a solid, which would be taken from the rest and is
//! turned outward.
//!
//! What it is follows from how many of the model's other closed shells contain it, whichever way
//! round those are written: inside an odd number of them it lies in material and is a cavity, and
//! inside none, or in a solid's cavity, it is a solid.
//!
//! Containing is asked of one point of the shell that keeps clear of the other one, on the exact
//! geometry: the shells of a surface model may share walls, but do not cross.

use solidcore_ops::{Body, Order, PointClass, cancel};
use solidcore_record::brep::{Brep, Loop, Shell};

use super::index;
use crate::read::R;

/// How many times the two bodies' tolerances together a point of one shell keeps off the other
/// before it tells on which side of it the shell lies. A nearer one may lie on a wall they share.
const CLEAR: f64 = 10.0;

/// How many faces' points [`Alone::more_points`] adds at a time.
const FACES_AT_ONCE: usize = 8;

/// One closed shell of a record as a body of its own, facing outward where its side is known.
struct Alone {
    record: Brep,
    body: Body,
    order: Order,
    /// Points of the shell: its corners, then one inside each of its first `read` faces.
    points: Vec<[f64; 3]>,
    read: usize,
    /// Whether a face gave no point clear of its edges.
    missed: bool,
}

/// Where a shell lies against another one.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Inside,
    Outside,
    /// Every one of its faces lies on the other shell: the two are one surface.
    Same,
}

/// A shell facing inward, and what is known of the shells around it.
struct Inward {
    shell: usize,
    alone: Option<Alone>,
    /// How many other shells contain it.
    around: usize,
    /// How many inward shells before it are the same surface.
    same: usize,
    /// Whether its place against every shell so far is known.
    placed: bool,
}

/// Turns each solid of `brep`, a surface model whose closed shells each bound one, outward where
/// its faces face inward and it is no cavity ([`self`]). Where two inward shells are one surface in
/// a solid, one is the cavity and the other the solid that fills it. Returns how many were turned,
/// and how many were left as written because their place among the others was not found.
pub(super) fn turn_solids_outward(brep: &mut Brep) -> R<(usize, usize)> {
    let mut solids = Vec::new();
    for region in brep.regions.iter().skip(1).filter(|r| !r.void) {
        for &shell in &region.shells {
            let outward = crate::kernel::shell_volume_positive_at_its_place(brep, shell as usize, false).ok();
            stopped()?;
            solids.push((shell as usize, outward));
        }
    }
    let mut inward: Vec<Inward> = solids
        .iter()
        .filter(|(_, outward)| *outward == Some(false))
        .map(|&(shell, _)| Inward { shell, alone: None, around: 0, same: 0, placed: true })
        .collect();
    if inward.is_empty() {
        return Ok((0, 0));
    }
    if solids.len() > 1 {
        for one in &mut inward {
            one.alone = Alone::of(brep, one.shell, false);
            one.placed = one.alone.is_some();
            stopped()?;
        }
        for &(other, outward) in &solids {
            let container = Alone::of(brep, other, outward.unwrap_or(true));
            for one in inward.iter_mut().filter(|one| one.placed && one.shell != other) {
                stopped()?;
                let place = match (&mut one.alone, &container) {
                    (Some(alone), Some(container)) => alone.place(container, outward.is_some()),
                    _ => None,
                };
                match place {
                    Some(Place::Inside) => one.around += 1,
                    Some(Place::Same) if outward == Some(false) && other < one.shell => one.same += 1,
                    Some(_) => {}
                    None => one.placed = false,
                }
            }
        }
        stopped()?;
    }
    let left = inward.iter().filter(|one| !one.placed).count();
    inward.retain(|one| {
        let cavity = !one.around.is_multiple_of(2) && one.same.is_multiple_of(2);
        one.placed && !cavity
    });
    for one in &inward {
        turn(brep, one.shell)?;
    }
    Ok((inward.len(), left))
}

/// Turns the sides of shell `shell` of `brep` over.
fn turn(brep: &mut Brep, shell: usize) -> R<()> {
    let Some(Shell::Faces { faces, .. }) = brep.shells.get_mut(shell) else { return Err("shell reference".into()) };
    for side in faces {
        side.forward = !side.forward;
    }
    Ok(())
}

/// The error of a stopped import, so that no shell is taken as unplaced because of the stop.
fn stopped() -> R<()> {
    if cancel::is_cancelled() { Err(solidcore_ops::Error::Cancelled.to_string()) } else { Ok(()) }
}

impl Alone {
    /// Shell `shell` of `brep`, turned over unless it is `outward`; `None` where it does not make
    /// a body.
    fn of(brep: &Brep, shell: usize, outward: bool) -> Option<Self> {
        let shell = index(shell).ok()?;
        let region = brep.regions.iter().skip(1).position(|r| !r.void && r.shells == [shell])? + 1;
        let mut record = brep.part(&[region]).ok()?.brep;
        if !outward {
            turn(&mut record, 0).ok()?;
            record = record.canonical().ok()?.brep;
        }
        let (body, order) = Body::from_record(&record, false).ok()?;
        let points = record.vertices.iter().map(|v| v.point).collect();
        Some(Alone { record, body, order, points, read: 0, missed: false })
    }

    /// Finds a point inside each of the next [`FACES_AT_ONCE`] faces, as clear of its edges as the
    /// face has room for. `false` where every face has been read.
    fn more_points(&mut self) -> bool {
        if self.read >= self.record.faces.len() {
            return false;
        }
        for (f, face) in self.record.faces.iter().enumerate().skip(self.read).take(FACES_AT_ONCE) {
            let corner = face.loops.iter().find_map(|l| match l {
                Loop::Edges { edges } => self.record.edges.get(edges.first()?.edge as usize).map(|e| e.vertices[0]),
                Loop::Vertex { vertex } => Some(*vertex),
            });
            let corner = corner.and_then(|v| self.record.vertices.get(v as usize)).map(|v| v.point);
            let inner = corner.and_then(|near| self.body.face_point_clear_of_edges(&self.order, f, near, f64::MAX).ok().flatten());
            self.missed |= inner.is_none();
            self.points.extend(inner);
        }
        self.read = self.read.saturating_add(FACES_AT_ONCE);
        true
    }

    /// Where this shell lies against `other`, told by its first point clear of it; `known` where
    /// `other` is known to face outward, so that its inside is its material. `None` where no point
    /// tells.
    fn place(&mut self, other: &Alone, known: bool) -> Option<Place> {
        let clear = CLEAR * (self.record.tolerance + other.record.tolerance);
        let bounds = other.body.ray_bounds().ok();
        let faces: Vec<usize> = (0..other.record.faces.len()).collect();
        let mut seen = 0;
        let mut told = true;
        loop {
            if seen >= self.points.len() && !self.more_points() {
                return (told && !self.missed && seen > 0).then_some(Place::Same);
            }
            let points = self.points.get(seen..)?;
            seen = self.points.len();
            if points.is_empty() {
                continue;
            }
            let past = |p: &[f64; 3], (lo, hi): &([f64; 3], [f64; 3])| {
                p.iter().zip(lo.iter().zip(hi)).any(|(x, (lo, hi))| *x < lo - clear || *x > hi + clear)
            };
            if bounds.as_ref().is_some_and(|b| points.iter().any(|p| past(p, b))) {
                return Some(Place::Outside);
            }
            let nearest = other.body.closest_to_points(&other.order, &faces, points).ok()?;
            for (point, nearest) in points.iter().zip(nearest) {
                match nearest {
                    Some(n) if n.distance <= clear => {}
                    Some(_) if known => match other.body.classify_point(*point) {
                        Ok(PointClass::Inside) => return Some(Place::Inside),
                        Ok(PointClass::Outside) => return Some(Place::Outside),
                        Ok(PointClass::OnBoundary) | Err(_) => told = false,
                    },
                    Some(_) | None => told = false,
                }
            }
        }
    }
}
