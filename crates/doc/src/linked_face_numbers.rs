//! The numbers the faces of a linked file go by (#39268).
//!
//! A STEP file names no faces, so a reference to one is `F<import>:face:<k>`, `k` its place in the
//! file. A new version of the file may list the same faces in another order. [`carry`] matches the
//! faces of the two versions by their exact geometry, so each face that is still there keeps its
//! number wherever it now stands in the file, and a face that is new gets a number no face had.
//!
//! A body can have its shells in another order than the file lists them (a hollow the file has first):
//! its faces' places in the file are then `solidcraft_kernel::ImportedBody::face_numbers`, and those
//! of the hollow are named `F<import>:within:<k>`. The numbers kept here are by the place in the body.

use std::collections::{HashMap, HashSet};

use cad_geom::prelude::*;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_kernel::{Body, FaceSurface};

/// How far (mm) a face of the new version may lie from one of the old and still be the same: more
/// than the digits a STEP file leaves off its numbers, less than any change someone makes.
const SAME_FACE: f64 = 1e-4;

/// The numbers the faces of a linked file go by, and the file they are for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkedFaceNumbers {
    /// The digest of the file ([`file_digest`]). The numbers say nothing about another version of
    /// it, which a release that does not read them can have put here.
    #[serde(default)]
    pub file: String,
    /// The numbers by the file's body index.
    #[serde(default)]
    pub bodies: Vec<FaceNumbers>,
}

impl LinkedFaceNumbers {
    /// Whether every face goes by its place in the file.
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// The numbers by body, for the file whose digest is `file`: none when they are for another.
    pub fn for_file(&self, file: &str) -> &[FaceNumbers] {
        if self.file == file { &self.bodies } else { &[] }
    }
}

/// The digest of what an import holds, as its evaluation and its faces' certificates have it.
/// `None` for records the kernel can't digest.
pub fn file_digest(step: &str, records: Option<&solidcraft_kernel::ImportRecords>) -> Option<String> {
    match records {
        Some(records) => solidcraft_kernel::records_digest(records).ok().map(|digest| digest.sha256.clone()),
        None => Some(crate::config::payload_digest(step)),
    }
}

/// The numbers the faces of one body go by, by their place in the body as read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceNumbers {
    /// Each face's number. Empty: its place in the file ([`place_in_file`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<usize>,
    /// The first number no face of any version had, so that what refers to a face that is gone
    /// never finds another one.
    #[serde(default)]
    pub next: usize,
}

/// The place in the file of face `face` of a body as read. `listed` is
/// `solidcraft_kernel::ImportedBody::face_numbers`: `None` when the body has its faces as the file does.
pub fn place_in_file(listed: Option<&[usize]>, face: usize) -> usize {
    listed.and_then(|listed| listed.get(face).copied()).unwrap_or(face)
}

impl FaceNumbers {
    /// Whether each face goes by its place in the file.
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// The number of face `face` of a body read from a file that lists its faces as `listed` says.
    pub fn number(&self, listed: Option<&[usize]>, face: usize) -> usize {
        if self.is_empty() { place_in_file(listed, face) } else { self.of(face) }
    }

    /// The number of the face at `place` in a body whose file lists its faces as the body has them.
    pub fn of(&self, place: usize) -> usize {
        match self.faces.get(place) {
            Some(number) => *number,
            None if self.is_empty() => place,
            // The file is read with more faces than when it was numbered.
            None => self.next.saturating_add(place - self.faces.len()),
        }
    }

    /// Numbers no face had for the `count` faces of a body that is new, from `next` on.
    pub fn fresh(count: usize, next: usize) -> Self {
        let end = next.saturating_add(count);
        Self::new((next..end).collect(), end)
    }

    /// The numbers `faces`, kept only when they say more than the faces' places do.
    fn new(faces: Vec<usize>, next: usize) -> Self {
        if next == faces.len() && faces.iter().enumerate().all(|(place, number)| place == *number) { Self::default() } else { Self { faces, next } }
    }
}

/// What [`carry`] made of a body's faces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Carried {
    /// The numbers of the new version's faces.
    pub numbers: FaceNumbers,
    /// The numbers whose face is not the one it was: it moved or changed size and was found by its
    /// place in the file, or it is one of several pieces now, or it is gone, or a face it bordered
    /// is still there and it borders it no longer, with no new face between the two (a step cut
    /// into a longer part, whose wall stands where the part ended).
    pub changed: Vec<usize>,
    /// The numbers of two faces that shared an edge and are both still there without one: a round
    /// lies between them now, or one moved away from the other.
    pub parted: Vec<(usize, usize)>,
}

/// A version of a linked body whose faces have numbers.
pub struct Numbered<'a> {
    pub body: &'a Body,
    /// The number of each face as the design holds it (`None` for a face with none).
    pub numbers: Vec<Option<usize>>,
    /// A face of it is named `within:<k>`: its file lists a hollow before the solid round it.
    pub within: bool,
}

/// The numbers for the faces of `new`, the next version of `old`. `was` are the numbers the design
/// kept for `old`, and `listed` the places in the file of `new`'s faces ([`place_in_file`]).
///
/// A face keeps its number when one face of the new version, and no other, lies on its surface and
/// over it. When none does, the face at its place in the file takes the number, if that one is new
/// and a surface of the same kind that faces the same way: a wall the new version moved. So does
/// the only face of the new version that is new, wherever it stands in the file, for the only one
/// of the old that is not found.
///
/// The numbers are kept, also where they are those the file gives, once a version of it had a hollow
/// before the solid round it: what names a face `within:<k>` finds it only by kept numbers when the
/// file has the hollow elsewhere.
///
/// `None` when the kernel can't say which faces lie on each other (a mesh body, a failed query).
pub fn carry(old: &Numbered<'_>, was: &FaceNumbers, new: &Body, listed: Option<&[usize]>) -> Option<Carried> {
    let (old, old_numbers, hollow) = (old.body, old.numbers.as_slice(), old.within || listed.is_some());
    let same = old.same_content(new);
    if same && (!was.is_empty() || !hollow) {
        return Some(Carried { numbers: was.clone(), ..Carried::default() });
    }
    let count = new.face_count();
    let first_free = old_numbers.iter().flatten().map(|n| n.saturating_add(1)).fold(was.next.max(old_numbers.len()), usize::max);
    let kept = |faces, next| if hollow || !was.is_empty() { FaceNumbers { faces, next } } else { FaceNumbers::new(faces, next) };
    if same {
        // The same body, whose faces the file can list in another order now.
        let mut next = first_free;
        let faces = (0..count).map(|k| old_numbers.get(k).copied().flatten().unwrap_or_else(|| take(&mut next))).collect();
        return Some(Carried { numbers: kept(faces, next), ..Carried::default() });
    }
    let met = Met::of(old, new)?;
    let mut numbers: Vec<Option<usize>> = vec![None; count];
    let mut changed = Vec::new();
    for (face, number) in old_numbers.iter().enumerate() {
        let Some(number) = *number else { continue };
        let found = met.partner(face);
        let place = || (0..count).find(|k| was.number(listed, *k) == number).filter(|k| met.is_new(face, *k) && met.same_way(old, face, new, *k));
        if !matches!(found, Some((_, true))) {
            changed.push(number);
        }
        if let Some(slot) = found.map(|(k, _)| k).or_else(place).and_then(|k| numbers.get_mut(k)) {
            *slot = Some(number);
        }
    }
    // One face each that nothing matches: the wall that moved, now at another place in the file.
    if let ([face], [new_face]) = (unmet(&met.by_old).as_slice(), unmet(&met.by_new).as_slice())
        && let Some(slot) = numbers.get_mut(*new_face).filter(|slot| slot.is_none())
        && met.same_way(old, *face, new, *new_face)
    {
        *slot = old_numbers.get(*face).copied().flatten();
    }
    let mut parted = Vec::new();
    for (a, b, between) in met.parted(old, new) {
        let (Some(a), Some(b)) = (old_numbers.get(a).copied().flatten(), old_numbers.get(b).copied().flatten()) else { continue };
        parted.push((a, b));
        if !between {
            changed.extend([a, b]);
        }
    }
    changed.sort_unstable();
    changed.dedup();
    let mut next = first_free;
    let faces = numbers.into_iter().map(|number| number.unwrap_or_else(|| take(&mut next))).collect();
    Some(Carried { numbers: kept(faces, next), changed, parted })
}

/// The number `next`, which no face has then.
fn take(next: &mut usize) -> usize {
    std::mem::replace(next, next.saturating_add(1))
}

/// Which faces of two bodies lie on one surface and over each other.
struct Met {
    /// For each old face, the new faces it meets, and whether each holds the other's inner point.
    by_old: Vec<Vec<(usize, bool)>>,
    /// For each new face, the old faces it meets, the same way.
    by_new: Vec<Vec<(usize, bool)>>,
    /// A point inside each old face, and inside each new one, that is not simply the same face.
    inside: [HashMap<usize, Vec3>; 2],
}

impl Met {
    /// `None` when a query failed: no answer is not "no face there".
    fn of(old: &Body, new: &Body) -> Option<Self> {
        // Measured once and kept: `one_surface` asks for it with each pair.
        new.exact_bounds().ok()?;
        let mut met = Self { by_old: vec![Vec::new(); old.face_count()], by_new: vec![Vec::new(); new.face_count()], inside: Default::default() };
        // Most faces of a new version are as they were: those need no measuring, and no face of
        // either solid lies over them besides.
        for (o, n) in unchanged_faces(old, new) {
            if let (Some(by_old), Some(by_new)) = (met.by_old.get_mut(o), met.by_new.get_mut(n)) {
                by_old.push((n, true));
                by_new.push((o, true));
            }
        }
        let (left_old, left_new) = (unmet(&met.by_old), unmet(&met.by_new));
        if left_old.is_empty() || left_new.is_empty() {
            return Some(met);
        }
        let (in_old, in_new) = (points_inside(old, &left_old)?, points_inside(new, &left_new)?);
        let by_face = |count: usize, faces: &[usize], found: Vec<Vec<usize>>| -> Vec<Vec<usize>> {
            let mut rows = vec![Vec::new(); count];
            for (face, row) in faces.iter().zip(found) {
                if let Some(slot) = rows.get_mut(*face) {
                    *slot = row;
                }
            }
            rows
        };
        let on_new = by_face(old.face_count(), &left_old, new.faces_within_each(&in_old, &left_new, SAME_FACE).ok()?);
        let on_old = by_face(new.face_count(), &left_new, old.faces_within_each(&in_new, &left_old, SAME_FACE).ok()?);
        met.inside = [left_old.into_iter().zip(in_old).collect(), left_new.into_iter().zip(in_new).collect()];
        let holds = |rows: &[Vec<usize>], face: usize, other: usize| rows.get(face).is_some_and(|row| row.contains(&other));
        let mut pairs: Vec<(usize, usize)> = on_new.iter().enumerate().flat_map(|(o, row)| row.iter().map(move |n| (o, *n))).collect();
        pairs.extend(on_old.iter().enumerate().flat_map(|(n, row)| row.iter().map(move |o| (*o, n))));
        pairs.sort_unstable();
        pairs.dedup();
        for (o, n) in pairs {
            if !one_surface(old, o, new, n) {
                continue;
            }
            let both = holds(&on_new, o, n) && holds(&on_old, n, o);
            if let Some(row) = met.by_old.get_mut(o) {
                row.push((n, both));
            }
            if let Some(row) = met.by_new.get_mut(n) {
                row.push((o, both));
            }
        }
        Some(met)
    }

    /// The new face that old face `face` is now, and whether it is that one beyond doubt: no other
    /// face of either version meets the two. A face cut in pieces is the one piece that holds its
    /// inner point and whose own inner point it holds.
    fn partner(&self, face: usize) -> Option<(usize, bool)> {
        let row = self.by_old.get(face)?;
        if let [(new, _)] = row.as_slice()
            && self.by_new.get(*new).is_some_and(|back| back.len() == 1)
        {
            return Some((*new, true));
        }
        let new = only(row)?;
        (only(self.by_new.get(new)?) == Some(face)).then_some((new, false))
    }

    /// The pairs of old faces that share an edge and are both beyond doubt in the new version, but
    /// share none there, and whether a new face borders both of them there.
    fn parted(&self, old: &Body, new: &Body) -> Vec<(usize, usize, bool)> {
        let (was, now) = (bordering(old), bordering(new));
        let none = HashSet::new();
        let beside = |face: usize| now.get(face).unwrap_or(&none);
        let sure = |face: usize| self.partner(face).filter(|(_, sure)| *sure).map(|(new, _)| new);
        let mut parted = Vec::new();
        for (a, row) in was.iter().enumerate() {
            let Some(new_a) = sure(a) else { continue };
            for b in row.iter().copied().filter(|b| *b > a) {
                let Some(new_b) = sure(b).filter(|new_b| !beside(new_a).contains(new_b)) else { continue };
                let new_face = |face: &usize| self.by_new.get(*face).is_some_and(Vec::is_empty);
                parted.push((a, b, beside(new_a).intersection(beside(new_b)).any(new_face)));
            }
        }
        parted
    }

    /// Whether neither old face `face` nor new face `new` meets any face of the other version.
    fn is_new(&self, face: usize, new: usize) -> bool {
        self.by_old.get(face).is_some_and(Vec::is_empty) && self.by_new.get(new).is_some_and(Vec::is_empty)
    }

    /// Whether face `o` of `old` and face `n` of `new` are surfaces of one kind that face the same
    /// way: planes with one outward normal, round faces about one direction, freeform faces with
    /// one outward normal at the point inside each.
    fn same_way(&self, old: &Body, o: usize, new: &Body, n: usize) -> bool {
        use FaceSurface::{Cone, Cylinder, Plane, Sphere, Torus};
        match (solidcraft_kernel::face_surface(old, o), solidcraft_kernel::face_surface(new, n)) {
            (Some(Plane { normal: a, .. }), Some(Plane { normal: b, .. })) => aligned(a.vec(), b.vec(), false),
            (Some(Cylinder { axis: a, .. }), Some(Cylinder { axis: b, .. }))
            | (Some(Cone { axis: a, .. }), Some(Cone { axis: b, .. }))
            | (Some(Torus { axis: a, .. }), Some(Torus { axis: b, .. })) => aligned(a.vec(), b.vec(), true),
            (Some(Sphere { .. }), Some(Sphere { .. })) => true,
            (None, None) => {
                let kind = |b: &Body, face| b.face_exact(face).map(|exact| std::mem::discriminant(&exact.surface));
                let [in_old, in_new] = &self.inside;
                let normal = |b: &Body, face, points: &HashMap<usize, Vec3>| b.face_normal_at(face, *points.get(&face)?).ok().flatten();
                kind(old, o).is_some_and(|was| kind(new, n) == Some(was))
                    && normal(old, o, in_old).zip(normal(new, n, in_new)).is_some_and(|(a, b)| aligned(a, b, false))
            }
            _ => false,
        }
    }
}

/// The faces of one version that meet none of the other.
fn unmet(rows: &[Vec<(usize, bool)>]) -> Vec<usize> {
    rows.iter().enumerate().filter(|(_, row)| row.is_empty()).map(|(face, _)| face).collect()
}

/// The faces each face of `body` shares an edge with.
fn bordering(body: &Body) -> Vec<HashSet<usize>> {
    let mut rows = vec![HashSet::new(); body.face_count()];
    let query = solidcraft_kernel::query::Query::of(body);
    for edge in 0..body.edge_count() {
        let faces = query.edge_faces(edge);
        for face in &faces {
            if let Some(row) = rows.get_mut(*face) {
                row.extend(faces.iter().copied().filter(|other| other != face));
            }
        }
    }
    rows
}

/// The one face of `row` that holds the other's inner point and the other way round.
fn only(row: &[(usize, bool)]) -> Option<usize> {
    let mut both = row.iter().filter(|(_, both)| *both).map(|(face, _)| *face);
    both.next().filter(|_| both.next().is_none())
}

/// The faces, `(old, new)`, that are the same in both bodies to the digits a file keeps: one
/// plane, cylinder or cone within the same edges. Those edges bound one region of such a surface
/// and no other. Each is the only such face for the other.
fn unchanged_faces(old: &Body, new: &Body) -> Vec<(usize, usize)> {
    let (rims_old, rims_new) = (rims(old), rims(new));
    let mut middles: Vec<(Vec3, usize)> = rims_new.iter().enumerate().filter_map(|(n, rim)| Some((middle(rim)?, n))).collect();
    middles.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let mut found: Vec<(usize, usize)> = Vec::new();
    for (o, rim) in rims_old.iter().enumerate() {
        let Some(at) = middle(rim) else { continue };
        let same = |n: &usize| rims_new.get(*n).is_some_and(|other| same_points(rim, other)) && one_surface(old, o, new, *n);
        let mut faces = near(&middles, at).filter(same);
        if let (Some(n), None) = (faces.next(), faces.next()) {
            found.push((o, n));
        }
    }
    let mut times = vec![0usize; new.face_count()];
    for (_, n) in &found {
        if let Some(times) = times.get_mut(*n) {
            *times += 1;
        }
    }
    found.retain(|(_, n)| times.get(*n) == Some(&1));
    found
}

/// Points of the edges of each face of `body` (a quarter, half and three quarters along each),
/// by their x. None for a face that is not a plane, a cylinder or a cone, or has an edge with no
/// curve.
fn rims(body: &Body) -> Vec<Vec<(Vec3, usize)>> {
    let mut rims: Vec<Vec<(Vec3, usize)>> = vec![Vec::new(); body.face_count()];
    if body.is_mesh() {
        return rims;
    }
    let mut unread = vec![false; body.face_count()];
    let query = solidcraft_kernel::query::Query::of(body);
    for edge in 0..body.edge_count() {
        let points: Vec<(Vec3, usize)> = body.edge_curve(edge).map_or_else(Vec::new, |curve| {
            let [start, end] = curve.interval();
            [0.25, 0.5, 0.75]
                .into_iter()
                .filter_map(|t| curve.point(start + t * (end - start)))
                .filter(|p| p.is_finite())
                .map(|p| (p, edge))
                .collect()
        });
        for face in query.edge_faces(edge) {
            if let (Some(rim), Some(unread)) = (rims.get_mut(face), unread.get_mut(face)) {
                rim.extend_from_slice(&points);
                *unread |= points.len() != 3;
            }
        }
    }
    for (face, (rim, unread)) in rims.iter_mut().zip(unread).enumerate() {
        let bounded = matches!(
            solidcraft_kernel::face_surface(body, face),
            Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })
        );
        if unread || !bounded {
            rim.clear();
        }
        rim.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    }
    rims
}

/// The mean of the points of `rim`.
fn middle(rim: &[(Vec3, usize)]) -> Option<Vec3> {
    (!rim.is_empty()).then(|| rim.iter().fold(Vec3::ZERO, |sum, (p, _)| sum + *p) * (1.0 / rim.len() as f64))
}

/// Those of `sorted` (by x) within [`SAME_FACE`] of `p`.
fn near(sorted: &[(Vec3, usize)], p: Vec3) -> impl Iterator<Item = usize> + '_ {
    let from = sorted.partition_point(|(q, _)| q.x < p.x - SAME_FACE);
    sorted.iter().skip(from).take_while(move |(q, _)| q.x <= p.x + SAME_FACE).filter(move |(q, _)| q.dist(p) <= SAME_FACE).map(|(_, k)| *k)
}

/// Whether each point of `a` is one of `b` and the other way round, as many of both.
fn same_points(a: &[(Vec3, usize)], b: &[(Vec3, usize)]) -> bool {
    let within = |from: &[(Vec3, usize)], to: &[(Vec3, usize)]| from.iter().all(|(p, _)| near(to, *p).next().is_some());
    a.len() == b.len() && within(a, b) && within(b, a)
}

/// A point inside each of `faces` of `body`; `None` when there is none for one of them.
fn points_inside(body: &Body, faces: &[usize]) -> Option<Vec<Vec3>> {
    let found = body.points_inside_faces(faces).ok();
    found.and_then(|found| found.into_iter().map(|at| at.map(|(point, _)| point)).collect()).or_else(|| {
        // A face the kernel places no point in: every point from the triangles instead.
        let shown = crate::ModelBody::new(String::new(), body.clone(), 0);
        let spots = crate::naming::face_spots(&shown);
        faces.iter().map(|face| spots.get(*face)?.as_ref().map(|spot| spot.point)).collect()
    })
}

/// Whether face `o` of `old` and face `n` of `new` lie on one surface, and face the same way when
/// it is a plane.
pub(crate) fn one_surface(old: &Body, o: usize, new: &Body, n: usize) -> bool {
    match (solidcraft_kernel::face_surface(old, o), solidcraft_kernel::face_surface(new, n)) {
        (Some(a), Some(b)) => {
            let sides = match (&a, &b) {
                (FaceSurface::Plane { normal: a, .. }, FaceSurface::Plane { normal: b, .. }) => aligned(a.vec(), b.vec(), false),
                _ => true,
            };
            sides && new.exact_bounds().is_ok_and(|region| solidcraft_kernel::same_surface(&a, &b, SAME_FACE, &region))
        }
        // A freeform surface: the same one as written.
        (None, None) => old.face_exact(o).zip(new.face_exact(n)).is_some_and(|(a, b)| solidcraft_kernel::same_exact_surface(&a, &b, SAME_FACE)),
        _ => false,
    }
}

/// Whether `a` and `b` run along one direction (within [`cad_geom::affine::PARALLEL_ANGLE`]),
/// either way along when `unsigned`.
fn aligned(a: Vec3, b: Vec3, unsigned: bool) -> bool {
    cad_geom::vector::directions_aligned(a.into(), b.into(), cad_geom::det::cos(cad_geom::affine::PARALLEL_ANGLE), unsigned)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use cad_values::Vec2;

    fn block(min: [f64; 3], max: [f64; 3]) -> Body {
        solidcraft_kernel::box_solid(min.into(), max.into()).unwrap()
    }

    fn cut(from: &Body, tool: &Body) -> Body {
        solidcraft_kernel::boolean(from, tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
    }

    /// [`super::carry`] between files that list their faces as the bodies have them.
    fn carry(old: &Body, was: &FaceNumbers, numbers: &[Option<usize>], new: &Body) -> Option<Carried> {
        super::carry(&Numbered { body: old, numbers: numbers.to_vec(), within: false }, was, new, None)
    }

    fn numbered(b: &Body) -> Vec<Option<usize>> {
        (0..b.face_count()).map(Some).collect()
    }

    fn face_at(b: &Body, p: [f64; 3]) -> usize {
        b.face_at_point(Vec3::from(p)).unwrap().unwrap()
    }

    /// The number each face at `points` of the new version goes by is the one it had, or `None`
    /// where that face is new.
    #[test]
    fn a_face_that_is_still_there_keeps_its_number_and_a_new_one_gets_its_own() {
        let old = block([0.0; 3], [40.0, 24.0, 10.0]);
        let new = cut(&old, &block([15.0, -1.0, 6.0], [25.0, 25.0, 11.0]));
        let carried = carry(&old, &FaceNumbers::default(), &numbered(&old), &new).unwrap();
        for p in [[0.0, 12.0, 5.0], [40.0, 12.0, 5.0], [5.0, 12.0, 0.0], [5.0, 0.0, 5.0], [5.0, 24.0, 5.0]] {
            assert_eq!(carried.numbers.of(face_at(&new, p)), face_at(&old, p), "{p:?}");
        }
        // The slot cuts the top in two pieces: neither is the whole face it was.
        let top = face_at(&old, [5.0, 12.0, 10.0]);
        assert_eq!(carried.changed, [top]);
        // The slot's own faces have numbers no face had.
        for p in [[20.0, 12.0, 6.0], [15.0, 12.0, 8.0], [25.0, 12.0, 8.0]] {
            assert!(carried.numbers.of(face_at(&new, p)) >= old.face_count(), "{p:?}");
        }
        let mut all: Vec<usize> = (0..new.face_count()).map(|k| carried.numbers.of(k)).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), new.face_count(), "one number each");

        // Back to the first version: the slot's numbers are gone for good.
        let by_face: Vec<_> = (0..new.face_count()).map(|k| Some(carried.numbers.of(k))).collect();
        let back = carry(&new, &carried.numbers, &by_face, &old).unwrap();
        assert_eq!(back.numbers.of(face_at(&old, [0.0, 12.0, 5.0])), face_at(&old, [0.0, 12.0, 5.0]));
        assert!(back.numbers.next >= carried.numbers.next);
    }

    /// A wall that moved is found by its place in the file, and said to have changed.
    #[test]
    fn a_wall_that_moved_keeps_its_number_by_its_place() {
        let (old, new) = (block([0.0; 3], [60.0, 24.0, 10.0]), block([0.0; 3], [80.0, 24.0, 10.0]));
        let carried = carry(&old, &FaceNumbers::default(), &numbered(&old), &new).unwrap();
        assert_eq!(carried.numbers, FaceNumbers::default());
        assert_eq!(carried.changed, [face_at(&old, [60.0, 12.0, 5.0])]);
    }

    /// The wall that moved is at another place in the file, where one that did not move stands: it is
    /// the only new face, for the only one not found.
    #[test]
    fn a_wall_that_moved_and_changed_places_in_the_file_is_the_one_left() {
        let (old, new) = (block([0.0; 3], [60.0, 24.0, 10.0]), block([0.0; 3], [80.0, 24.0, 10.0]));
        let (end, side) = (face_at(&old, [60.0, 12.0, 5.0]), face_at(&old, [30.0, 0.0, 5.0]));
        // The old file listed the end where the new one lists the side, and the other way round.
        let mut faces: Vec<usize> = (0..old.face_count()).collect();
        faces.swap(end, side);
        let by_face: Vec<_> = faces.iter().copied().map(Some).collect();
        let carried = carry(&old, &FaceNumbers::default(), &by_face, &new).unwrap();
        assert_eq!(carried.numbers.of(face_at(&new, [80.0, 12.0, 5.0])), side, "{carried:?}");
        assert_eq!(carried.numbers.of(face_at(&new, [30.0, 0.0, 5.0])), end, "{carried:?}");
        assert_eq!(carried.changed, [side]);
    }

    /// The block is longer and a step is cut into it whose wall stands where it ended. The wall lies
    /// on the old end, so it has its number, but it does not border the bottom as the end did: both
    /// are said to have changed. A round along the edge lies between its two faces: they are the
    /// ones they were, only their edge is gone. A hole or a slot takes no edge.
    #[test]
    fn a_face_that_lost_its_border_to_one_still_there_has_changed_unless_a_new_face_lies_between() {
        let old = block([0.0; 3], [40.0, 24.0, 10.0]);
        let carried = |new: &Body| carry(&old, &FaceNumbers::default(), &numbered(&old), new).unwrap();
        let (end, bottom) = (face_at(&old, [40.0, 12.0, 5.0]), face_at(&old, [20.0, 12.0, 0.0]));
        let pair = [(end.min(bottom), end.max(bottom))];

        let longer = block([0.0; 3], [54.0, 24.0, 10.0]);
        let stepped = cut(&longer, &block([40.0, -1.0, 4.0], [55.0, 25.0, 11.0]));
        let step = carried(&stepped);
        assert_eq!(step.numbers.of(face_at(&stepped, [40.0, 12.0, 7.0])), end);
        assert_eq!(step.parted, pair);
        assert!(step.changed.contains(&end) && step.changed.contains(&bottom), "{step:?}");
        assert_eq!(step.changed.len(), 2, "{step:?}");

        let rounded = solidcraft_kernel::fillet(&old, &[Vec3::new(40.0, 12.0, 0.0)], 2.0).unwrap();
        let round = carried(&rounded);
        assert_eq!((round.parted.as_slice(), round.changed.as_slice()), (&pair[..], &[][..]));

        let pocketed = cut(&old, &block([15.0, 8.0, 6.0], [25.0, 16.0, 11.0]));
        let pocket = carried(&pocketed);
        assert_eq!((pocket.parted, pocket.changed), (Vec::new(), Vec::new()));
    }

    /// A block of 20 x 10 x 5 mm whose third wall is a freeform bulge, each outline point through
    /// `to`.
    fn bulged(to: impl Fn(f64, f64) -> Vec2) -> Body {
        use cad_values::{Loop2, Plane, Region2, Seg2};
        let segs = vec![
            Seg2::Line { a: to(0.0, 0.0), b: to(20.0, 0.0) },
            Seg2::Line { a: to(20.0, 0.0), b: to(20.0, 10.0) },
            Seg2::Cubic { p0: to(20.0, 10.0), p1: to(14.0, 15.0), p2: to(8.0, 12.0), p3: to(0.0, 10.0) },
            Seg2::Line { a: to(0.0, 10.0), b: to(0.0, 0.0) },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        solidcraft_kernel::extrude(&Plane::XY, &[region], 0.0, 5.0).unwrap().remove(0)
    }

    /// A freeform wall that moved is followed by its place only where the face there faces the
    /// same way.
    #[test]
    fn a_freeform_wall_that_moved_is_followed_only_when_it_faces_the_same_way() {
        let freeform = |b: &Body| (0..b.face_count()).find(|k| solidcraft_kernel::face_surface(b, *k).is_none()).unwrap();
        let old = bulged(Vec2::new);
        let wall = freeform(&old);
        // The number of the freeform wall of `new`, which stands where the old one did in the file.
        let number = |new: &Body| {
            let at = freeform(new);
            let mut places: Vec<usize> = (0..new.face_count()).collect();
            places.swap(at, wall);
            let was = FaceNumbers { faces: places, next: new.face_count() };
            let carried = carry(&old, &was, &numbered(&old), new).unwrap();
            assert!(carried.changed.contains(&wall));
            carried.numbers.of(at)
        };
        assert_eq!(number(&bulged(|x, y| Vec2::new(x + 100.0, y))), wall, "the same wall further on");
        let turned = bulged(|x, y| Vec2::new(60.0 - x, -20.0 - y));
        assert!(number(&turned) >= old.face_count(), "the wall faces the other way");
        // Not moved, only listed again: the same one.
        let same = carry(&old, &FaceNumbers::default(), &numbered(&old), &cut(&old, &block([1.0, 1.0, 4.0], [2.0, 2.0, 6.0]))).unwrap();
        assert!(!same.changed.contains(&wall));
    }

    /// Faces the kernel can't measure are not "gone": there is no answer.
    #[test]
    fn a_body_whose_faces_cannot_be_measured_gives_no_answer() {
        let mesh = solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).unwrap();
        let old = block([0.0; 3], [40.0, 24.0, 10.0]);
        assert_eq!(carry(&old, &FaceNumbers::default(), &numbered(&old), &mesh), None);
    }

    /// The faces told from their edges alone: all of a body that is the same, none of a dome that
    /// is a bowl now, whose edges and sphere are the same.
    #[test]
    fn faces_within_the_same_edges_are_unchanged_when_the_edges_leave_no_choice() {
        let drilled =
            cut(&block([0.0; 3], [40.0, 24.0, 10.0]), &solidcraft_kernel::cylinder(Vec3::new(20.0, 12.0, -1.0), Vec3::Z, 4.0, 12.0).unwrap());
        let same: Vec<_> = (0..drilled.face_count()).map(|k| (k, k)).collect();
        assert_eq!(unchanged_faces(&drilled, &drilled), same);
        // Without the hole, the top and the bottom have other edges.
        let mut plain: Vec<_> = unchanged_faces(&drilled, &block([0.0; 3], [40.0, 24.0, 10.0])).into_iter().map(|(o, _)| o).collect();
        plain.sort_unstable();
        let sides = [[0.0, 12.0, 5.0], [40.0, 12.0, 5.0], [20.0, 0.0, 5.0], [20.0, 24.0, 5.0]].map(|p| face_at(&drilled, p));
        assert!(plain.len() == 4 && sides.iter().all(|k| plain.contains(k)), "{plain:?}");
        let ball = solidcraft_kernel::sphere(Vec3::ZERO, 10.0).unwrap();
        let dome = cut(&ball, &block([-20.0, -20.0, -20.0], [20.0, 20.0, 0.0]));
        let bowl = cut(&ball, &block([-20.0, -20.0, 0.0], [20.0, 20.0, 20.0]));
        assert_eq!(unchanged_faces(&dome, &bowl), []);
        let round = face_at(&dome, [0.0, 0.0, 10.0]);
        assert!(carry(&dome, &FaceNumbers::default(), &numbered(&dome), &bowl).unwrap().changed.contains(&round));
    }

    /// The file lists a hollow before the solid round it, and its next version after it. The body is
    /// the same: its faces keep the numbers they had, and those are kept from then on.
    #[test]
    fn numbers_from_a_file_that_lists_a_hollow_first_are_kept() {
        let body = block([0.0; 3], [40.0, 24.0, 10.0]);
        let listed = [4, 5, 0, 1, 2, 3];
        let numbers: Vec<_> = listed.iter().copied().map(Some).collect();
        let old = |numbers: &[Option<usize>], within| Numbered { body: &body, numbers: numbers.to_vec(), within };
        let none = FaceNumbers::default();
        let carried = super::carry(&old(&numbers, true), &none, &body, None).unwrap();
        assert_eq!(carried.numbers, FaceNumbers { faces: listed.to_vec(), next: 6 });
        // Listed so again, and in no other way ever.
        let again = super::carry(&old(&numbers, false), &carried.numbers, &body, Some(&listed)).unwrap();
        assert_eq!(again.numbers, carried.numbers);
        assert_eq!(super::carry(&old(&numbered(&body), false), &none, &body, None).unwrap().numbers, none);
        // The numbers of the file are what a face without a kept one goes by.
        assert_eq!([0, 2].map(|k| none.number(Some(&listed), k)), [4, 0]);
        assert_eq!(carried.numbers.number(Some(&[0, 1, 2, 3, 4, 5]), 0), 4);
    }

    /// The names of a hollow part healed after an update: a face left out has none, the hollow is
    /// `within` where the numbers kept put it before the outside, and every other face answers to its
    /// number as one of a hollow too, last.
    #[test]
    fn kept_numbers_name_the_faces_a_heal_leaves() {
        let body = cut(&block([0.0; 3], [40.0, 24.0, 10.0]), &block([3.0; 3], [6.0; 3]));
        let mut hollow =
            [[3.0, 4.5, 4.5], [6.0, 4.5, 4.5], [4.5, 3.0, 4.5], [4.5, 6.0, 4.5], [4.5, 4.5, 3.0], [4.5, 4.5, 6.0]].map(|p| face_at(&body, p));
        hollow.sort_unstable();
        assert_eq!((body.face_count(), hollow), (12, [6, 7, 8, 9, 10, 11]));
        // As read the outside had a seventh face, at place 1. The file lists the hollow first.
        let source: Vec<usize> = (0..13).filter(|place| *place != 1).collect();
        let listed: Vec<usize> = (6..13).chain(0..6).collect();
        let named = |saved: Option<Vec<usize>>| {
            let saved = saved.map(|faces| FaceNumbers { faces, next: 20 });
            let tool = crate::lineage::imported_tool(body.clone(), 2, &[], Some(&source), Some(&listed), saved.as_ref());
            crate::lineage::made_roles(&tool)
        };
        let of = |names: &[&str]| names.iter().map(|name| (*name).to_string()).collect::<Vec<_>>();
        let by_file = named(None);
        assert_eq!((by_file[0].clone(), by_file[1].clone()), (of(&["face:6"]), of(&["face:8"])));
        assert_eq!(by_file[6], of(&["within:0", "face:0"]));
        // Kept with the hollow first, its faces and those of the outside the other way round.
        let first = named(Some((6..13).rev().chain((0..6).rev()).collect()));
        assert_eq!((first[0].clone(), first[1].clone()), (of(&["face:12", "within:12"]), of(&["face:10", "within:10"])));
        assert_eq!((first[6].clone(), first[11].clone()), (of(&["within:5", "face:5"]), of(&["within:0", "face:0"])));
        // Kept with the hollow last, though this version lists it first, and with a new face outside.
        let last = named(Some([0, 1, 2, 19, 4, 5, 6].into_iter().chain(7..13).collect()));
        assert_eq!((last[2].clone(), last[6].clone()), (of(&["face:19", "within:19"]), of(&["face:7", "within:7"])));
    }

    #[test]
    fn numbers_for_another_version_of_the_file_are_not_used() {
        let bodies = vec![FaceNumbers { faces: vec![1, 0], next: 2 }];
        let numbers = LinkedFaceNumbers { file: file_digest("one", None).unwrap(), bodies: bodies.clone() };
        assert_eq!(numbers.for_file(&file_digest("one", None).unwrap()), bodies);
        assert!(numbers.for_file(&file_digest("two", None).unwrap()).is_empty());
    }

    #[test]
    fn numbers_past_the_faces_they_were_kept_for_are_new_ones() {
        let numbers = FaceNumbers { faces: vec![2, 0], next: 7 };
        assert_eq!([0, 1, 2, 3].map(|k| numbers.of(k)), [2, 0, 7, 8]);
        assert_eq!(FaceNumbers::default().of(3), 3);
        assert_eq!(FaceNumbers::new(vec![0, 1], 2), FaceNumbers::default());
        assert_eq!(FaceNumbers::new(vec![0, 1], 3).next, 3, "a face that went is remembered");
    }
}
