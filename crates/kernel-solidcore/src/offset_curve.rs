//! Offset of a curve along a face: the curve whose every point is a given distance from a source
//! curve on the face, measured along the face. Each point is the end of the geodesic (the
//! straightest path on the surface) of that length leaving the source square to it, so the band
//! between the source and its offset has the same width along the face everywhere.
//!
//! The geometry is the kernel's: `solidcore::curve::geodesic_offset`, through
//! `solidcore_ops::curve::offset_on_surface_over`, on the face alone as a one-face sheet. It
//! integrates the geodesic equation in the surface's own (u, v) with its metric, fits a cubic
//! B-spline through the geodesics' ends and measures it against the geodesic shot at the middle of
//! every span, doubling the stations until that deviation is within the tolerance. On a plane the
//! geodesics are straight lines (the ordinary offset); on a developable face (a cylinder, cone or
//! extrusion) they unroll to straight lines, so the ends are where the offset in the unrolled flat
//! maps back to.
//!
//! This module picks the source (the face's edge nearest a point, with the side the face is on;
//! or curves lying on the face, with the side a point is on), calls the kernel, and cuts the
//! result to the face: the kernel keeps the geodesics on the face's surface box, and the parts of
//! the offset outside the face's own boundary (its trims, as the isoparametric curves read them)
//! are cut off at that boundary. An offset that leaves the face everywhere, a source not on the
//! face, and the kernel's refusals (a geodesic leaving the surface, a singular point, an offset
//! that folds over itself, a fit past the tolerance) are refused.
//!
//! Where the face is joined to others across smooth edges (#34046: its faces meet within the
//! shaded view's half a degree all along the edge), the offset runs on across them: the
//! geodesics go on along the next face (`solidcore_ops::tangent::across::offset_across_faces`),
//! an edge source runs on along the tangent chain of edges bounding those faces
//! (`solidcore_ops::tangent::across::boundary_chain`), each piece into its own face, and the
//! boundary that cuts the offset is the joined faces' outline. A point of the offset is read on the
//! joined faces where the geodesics round it end on them; where one ends past the trims of the face
//! it ran on, only on that face's surface ([`Region::faces_at`]), so an offset that does not cross
//! (at a solid's fillet, #35318) ends at the face's edge and not where it has strayed from the next
//! face by the tolerance. Where the chain or the offset stops (a crease, a corner, the outline) is
//! reported. A piece cut no longer than [`TOUCH`] times the reading of a point as on a face only
//! touches the faces and is left out ([`Region::touches`]). A source curve that runs over several
//! joined faces is parted at the edges between them (the kernel's `part_on_face`), each part offset
//! from its own face, all to one side of the curve: the side the point picked is on is told at the
//! part nearest it and carried from part to part ([`part_sides`]). A side asked for by name (left or
//! right of the curve, #37146) is told on the face picked, and is the same side of the curve on every
//! joined face ([`turned_parts`]). A face with no smooth neighbour is offset exactly as before.

use std::cell::OnceCell;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use solidcore_ops::curve::OffsetSide;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::tangent::across::SmoothFaces;
use solidcore_record::Vec3;
use solidcore_record::brep;
use solidcraft_geom::{Aabb3, Vec3Geom};

use crate::body::Body;
use crate::iso::FaceTrims;
use crate::{KernelError, Result};

/// Points along a curve the source and the offset are read at.
const SAMPLES: usize = 128;
/// The points along an edge (less one) that vote on which side of it the face is.
const SIDE_VOTES: usize = 32;
/// Bisection steps that find where the source's geodesics stop staying on the face.
const EDGE_STEPS: usize = 24;
/// The longest part of a curve that only touches a face, in readings of a point as on it. A curve
/// that runs out over the face's boundary reads as on it until it is one reading past, so what it
/// has there is one reading long where it meets the boundary square (to a rounding either way, so
/// one reading is no limit), and one over the sine of the angle where it does not: less than twice
/// above 30°.
const TOUCH: f64 = 2.0;
/// How near its own trims, in sizes of the body, a point lies squarely on a face: a source curve
/// that runs on across a smooth edge is parted between the two faces within this of the edge, a
/// hundredth of what the offset's curves are joined within (`size * 1e-6`).
const SQUARELY: f64 = 1e-8;

pub use solidcraft_kernel_api::op_values::OffsetFrom;

pub use solidcraft_kernel_api::op_values::{FaceOffset, OffsetPiece};

use solidcraft_kernel_api::op_values::{CurveSide, OffsetToward};

pub use solidcraft_kernel_api::op_values::OffsetMeasure;

/// One source curve on its range, the face it lies on (into which an edge's offset goes), and
/// the side to offset to.
#[derive(Clone)]
struct Source {
    curve: brep::Curve,
    range: [f64; 2],
    face: usize,
    side: OffsetSide,
    /// A piece of an edge's tangent chain other than the edge picked: one that cannot be offset
    /// is left out (the chain stops before it) rather than refusing the offset.
    chained: bool,
    /// The piece of what was picked it is, which each of its curves is given with.
    piece: OffsetPiece,
    /// Where `curve` over `range` lies along that piece.
    along: Along,
}

/// Where a source's curve lies along the piece of what was picked it is of.
#[derive(Clone, Copy)]
struct Along {
    /// The whole range of the curve picked, which the source may be a part of.
    range: [f64; 2],
    /// Its length (mm), that of the curves picked before it, and that of all of them; none where the
    /// kernel can't measure one of them.
    lengths: Option<Lengths>,
    /// Read from its end: an edge its face's loop runs along backward. So an edge that is made anew
    /// the other way round starts at the same end.
    back: bool,
}

/// The lengths of [`Along`].
#[derive(Clone, Copy)]
struct Lengths {
    own: f64,
    before: f64,
    whole: f64,
}

impl Along {
    /// An edge, a piece of its own, that its face's loop runs along `forward` or not.
    fn edge(curve: &brep::Curve, range: [f64; 2], forward: bool) -> Result<Self> {
        let lengths = length_of(curve, range)?.map(|own| Lengths { own, before: 0.0, whole: own });
        Ok(Self { range, lengths, back: !forward })
    }

    /// Each of `curves`, one after the other along the same piece.
    fn curves(curves: &[(brep::Curve, [f64; 2])]) -> Result<Vec<Self>> {
        let own = curves.iter().map(|(curve, range)| length_of(curve, *range)).collect::<Result<Option<Vec<f64>>>>()?;
        let whole: f64 = own.iter().flatten().sum();
        let mut before = 0.0;
        let along = curves.iter().enumerate().map(|(k, (_, range))| {
            let own = own.as_ref().and_then(|own| own.get(k)).copied();
            let lengths = own.map(|own| Lengths { own, before, whole });
            before += own.unwrap_or_default();
            Self { range: *range, lengths, back: false }
        });
        Ok(along.collect())
    }

    /// The part of the piece from `curve`'s parameter `a` to `b`, and the length of the whole piece,
    /// in mm along it whatever the curve's parameter does. From is the larger where the piece is read
    /// from the curve's end. None where the kernel can't measure it.
    fn span(&self, curve: &brep::Curve, a: f64, b: f64) -> Result<Option<[f64; 3]>> {
        let Some(Lengths { own, before, whole }) = self.lengths.filter(|l| l.whole > 0.0) else { return Ok(None) };
        let [lo, hi] = self.range;
        // the kernel's length from the curve's start; from its end where it can't tell a part so
        // short at the start
        let at = |t: f64| -> Result<Option<f64>> {
            if t <= lo {
                return Ok(Some(before));
            }
            if t >= hi {
                return Ok(Some(before + own));
            }
            let near = match length_of(curve, [lo, t])? {
                Some(near) => Some(near),
                None => length_of(curve, [t, hi])?.map(|far| own - far),
            };
            Ok(near.map(|near| before + near.clamp(0.0, own)))
        };
        let (Some(from), Some(to)) = (at(a)?, at(b)?) else { return Ok(None) };
        Ok(Some(if self.back { [whole - from, whole - to, whole] } else { [from, to, whole] }))
    }
}

/// The length of `curve` over `range` (mm); none where the kernel gives none.
fn length_of(curve: &brep::Curve, range: [f64; 2]) -> Result<Option<f64>> {
    match solidcore_ops::curve::arc_length(curve, Some(range)) {
        Ok(length) => Ok((length.is_finite() && length >= 0.0).then_some(length)),
        Err(e) if crate::body::ops_stopped(&e) => Err(refused(e)),
        Err(_) => Ok(None),
    }
}

/// The faces an offset runs over: the picked face alone, or it and the faces joined to it across
/// smooth edges, as the offset across them reads them.
struct Region<'a> {
    body: &'a Body,
    faces: Vec<usize>,
    /// Each of `faces`' trims, read for points on it.
    on: &'a [OnFace<'a>],
    /// How far off its surface a point may lie and still be on a face of the region
    /// ([`on_face_reading`]).
    near: f64,
    /// The joined faces, read once for every geodesic asked of them; none where the face is alone.
    joined: Option<&'a SmoothFaces>,
    /// Along the faces or in a straight line (#34047).
    measure: OffsetMeasure,
}

/// An offset of a source over one range of it.
struct Made {
    /// The offset. Its parameter is that of the kernel's form of the source, not the source's own
    /// where that is a circle or an ellipse: [`Self::source_at`] is the one way between the two.
    curve: brep::Curve,
    /// The range of the source it is of, in the source's own parameter.
    of: [f64; 2],
    deviation: f64,
    /// Where its geodesics end, in the order of the parameter; none for an offset on its source's
    /// face alone, which all of them end on.
    ends: Vec<End>,
}

/// Where one geodesic of an offset ends.
struct End {
    /// The parameter on the offset (its own, as [`Made::curve`]'s).
    t: f64,
    /// The face whose surface it ended on and the point; none where it left the faces.
    on: Option<(usize, Vec3)>,
}

impl Made {
    /// The parameter of its source `s` that the offset's own parameter `t` is of.
    fn source_at(&self, s: &Source, t: f64) -> Result<f64> {
        let [lo, hi] = self.of;
        solidcore_ops::curve::offset_source_parameter(&s.curve, self.of, t).map(|at| at.max(lo).min(hi)).map_err(refused)
    }

    /// The geodesics' ends with their parameters in the span and the nearest on either side of it.
    fn round(&self, [lo, hi]: [f64; 2]) -> &[End] {
        let first = self.ends.partition_point(|e| e.t <= lo).saturating_sub(1);
        let last = self.ends.partition_point(|e| e.t < hi).min(self.ends.len().saturating_sub(1));
        self.ends.get(first..=last).unwrap_or_default()
    }
}

impl<'a> Region<'a> {
    /// Whether `p` lies on face `f` of the region within its trims, off its surface by up to
    /// [`Self::near`] too: a leg of a geodesic across the faces starts from a point of the
    /// face before it, within the offset's tolerance of this one, not on it.
    fn holds(&self, f: usize, p: Vec3) -> bool {
        self.faces.iter().position(|&g| g == f).and_then(|i| self.on.get(i)).is_some_and(|o| o.inside_near(p, self.near))
    }

    /// The side of `s` as the joined faces take it. A source's side is told on its face's own sheet
    /// ([`crate::surfaces::face_sheet`]); the joined faces are the body's, whose surface may face the
    /// other way ([`turned_alone`]).
    fn joined_side(&self, s: &Source) -> OffsetSide {
        let turned = self.faces.iter().position(|&g| g == s.face).and_then(|i| self.on.get(i)).is_some_and(|o| o.turned);
        if turned { other_side(s.side) } else { s.side }
    }

    /// How far off a face's surface a point of a curve may lie and still be on it: every face's is the
    /// same.
    fn accept(&self) -> f64 {
        self.on.first().map_or(0.0, |o| o.accept)
    }

    /// How far past a face a point may still read as on it: a part no longer than [`TOUCH`] times
    /// that may only touch it.
    fn reading(&self) -> f64 {
        self.accept().max(self.near)
    }

    /// Whether `p` lies on one of the region's faces ([`Self::holds`]).
    fn holds_any(&self, p: Vec3) -> bool {
        self.on.iter().any(|o| o.inside_near(p, self.near))
    }

    /// Face `f` of the region and those joined to it on the same surface, from one to the next (the
    /// pieces of a split face), which a geodesic on that surface runs onto with no crossing: their
    /// places in the region. Two faces on one surface with others between them (either side of a
    /// groove) are not.
    fn on_surface_of(&self, f: usize) -> &[usize] {
        let place = |f: usize| self.faces.iter().position(|&g| g == f).filter(|&i| i < self.on.len());
        let Some((i, own)) = place(f).and_then(|i| self.on.get(i).map(|o| (i, o))) else { return &[] };
        own.same.get_or_init(|| {
            let mut places = vec![i];
            if self.on.len() < 2 {
                return places;
            }
            let same = crate::surface_kind::on_surface_of(self.body, f, own.accept, self.body.outline_bounds());
            let mut next = vec![f];
            while let Some(g) = next.pop() {
                for h in crate::surface_extend::neighbours(self.body.record(), g) {
                    if let Some(j) = place(h).filter(|j| !places.contains(j) && same(h)) {
                        places.push(j);
                        next.push(h);
                    }
                }
            }
            places
        })
    }

    /// Whether `p` lies on one of the region's faces at `places` ([`Self::holds`]).
    fn holds_at(&self, places: &[usize], p: Vec3) -> bool {
        places.iter().any(|&i| self.on.get(i).is_some_and(|o| o.inside_near(p, self.near)))
    }

    /// Whether a geodesic ended on the faces, not past the trims of the face it ran on.
    fn ended_on(&self, end: &End) -> bool {
        end.on.is_some_and(|(face, p)| self.holds_at(self.on_surface_of(face), p))
    }

    /// The places of the faces on the surfaces the geodesics `round` ended on, `from`'s where there
    /// are none.
    fn surfaces_of(&self, from: usize, round: &[End]) -> Vec<usize> {
        if round.is_empty() {
            return self.on_surface_of(from).to_vec();
        }
        let mut places: Vec<usize> = round.iter().filter_map(|e| e.on).flat_map(|(f, _)| self.on_surface_of(f)).copied().collect();
        places.sort_unstable();
        places.dedup();
        places
    }

    /// The faces (their places in the region) a point of the offset `made` of a source on face
    /// `from` is on, if any, where its parameter is in `span`. Where the geodesics round it all end
    /// on the faces, any of them: the fit may stray over the edge between two. Where one ends past
    /// the trims of the face it ran on, only the faces on the surfaces they ended on: the next face,
    /// tangent there, would read a point as on it until the two are the reading apart (√(2 R t) past
    /// the edge of a round of radius R), though the offset does not run on along it.
    fn faces_at(&self, from: usize, made: &Made, span: [f64; 2]) -> Vec<usize> {
        let round = made.round(span);
        if !round.is_empty() && round.iter().all(|e| self.ended_on(e)) {
            return (0..self.on.len()).collect();
        }
        self.surfaces_of(from, round)
    }

    /// `made`, an offset of `s`, with the ends of the geodesics at the samples its cut
    /// reads ([`samples`]) that the stations round them leave open: the point is on none of the
    /// faces those ended on, so between two that ended on the faces either the offset runs over a
    /// part of another face, which holds it, or past an edge it does not cross (a hole narrower than
    /// the stations are apart), where it ends.
    fn settled(&self, s: &Source, mut made: Made, distance: f64, tolerance: f64) -> Result<Made> {
        let (Some(joined), false) = (self.joined, made.ends.is_empty()) else { return Ok(made) };
        let (Ok(c), Some(over)) = (ExactCurve::read(&made.curve), curve_range(&made.curve)) else { return Ok(made) };
        let open = |&t: &f64| {
            let round = made.round([t; 2]);
            c.point(t).is_some_and(|p| {
                !round.iter().any(|e| e.t == t)
                    && !self.holds_at(&self.surfaces_of(s.face, round), p)
                    && (self.holds_any(p) || round.iter().all(|e| self.ended_on(e)))
            })
        };
        let open: Vec<f64> = samples(over).filter(open).collect();
        if open.is_empty() {
            return Ok(made);
        }
        let on_face = |f: usize, p: [f64; 3]| self.holds(f, Vec3::from(p));
        match solidcore_ops::tangent::across::ends_across_faces(
            joined,
            s.face,
            &s.curve,
            made.of,
            &open,
            distance,
            self.joined_side(s),
            tolerance,
            &on_face,
            self.ops_measure(),
        ) {
            Ok(ends) => {
                made.ends.extend(open.iter().zip(ends).map(|(&t, e)| End { t, on: e.map(|e| (e.face, Vec3::from(e.point))) }));
                made.ends.sort_by(|a, b| a.t.total_cmp(&b.t));
                Ok(made)
            }
            Err(e) if crate::body::ops_stopped(&e) => Err(refused(e)),
            // a failure of the straight measure is one of the offset's own ([`Self::offset`])
            Err(e) if self.straight() => Err(refused(e)),
            // the stations it has say what they can
            Err(_) => Ok(made),
        }
    }

    /// Whether the distance is measured in a straight line.
    fn straight(&self) -> bool {
        self.measure == OffsetMeasure::Straight
    }

    /// The kernel's name for [`Region::measure`].
    fn ops_measure(&self) -> solidcore_ops::curve::OffsetMeasure {
        match self.measure {
            OffsetMeasure::Surface => solidcore_ops::curve::OffsetMeasure::Surface,
            OffsetMeasure::Straight => solidcore_ops::curve::OffsetMeasure::Straight,
        }
    }

    /// `s` over `range` offset `distance` within `tolerance` on its face's own sheet: main's
    /// single-face offset (before #34046).
    fn alone(&self, s: &Source, range: [f64; 2], distance: f64, tolerance: f64) -> std::result::Result<Made, solidcore_ops::Error> {
        let sheet = self.sheet(s.face).map_err(|e| match e {
            KernelError::Stopped(_) => solidcore_ops::Error::Cancelled,
            e => solidcore_ops::Error::Record(e.to_string()),
        })?;
        self.on_sheet(s, range, sheet, distance, tolerance)
    }

    /// [`Self::alone`] on the one-face sheet `sheet`.
    fn on_sheet(&self, s: &Source, range: [f64; 2], sheet: &Body, distance: f64, tolerance: f64) -> std::result::Result<Made, solidcore_ops::Error> {
        solidcore_ops::curve::offset_on_surface_measured_over(&s.curve, range, sheet.record(), distance, s.side, tolerance, self.ops_measure())
            .map(|o| Made { curve: o.curve, of: range, deviation: o.deviation, ends: Vec::new() })
    }

    /// The sheet the offset on face `f` alone is made on ([`OnFace::sheet`]).
    fn sheet(&self, f: usize) -> Result<&Body> {
        let on = self.faces.iter().position(|&g| g == f).and_then(|i| self.on.get(i));
        on.ok_or_else(|| KernelError::Failed("offset curve: the face's trims".into()))?.sheet(self.body, f)
    }

    /// `s` over `range` offset `distance` within `tolerance`: on its face alone where the face has
    /// no smooth neighbour, else on across the joined faces. Where the offset across them fails
    /// other than by leaving them or by a stop (a fold past a neighbour's curvature, a fit past
    /// the tolerance), the face alone, and `stayed` says why.
    fn offset(
        &self,
        s: &Source,
        range: [f64; 2],
        distance: f64,
        tolerance: f64,
        stayed: &mut Option<String>,
    ) -> std::result::Result<Made, solidcore_ops::Error> {
        let Some(joined) = self.joined else { return self.alone(s, range, distance, tolerance) };
        // a geodesic over a face's trims (a hole) leaves it
        let on_face = |f: usize, p: [f64; 3]| self.holds(f, Vec3::from(p));
        match solidcore_ops::tangent::across::offset_across_faces_measured(
            joined,
            s.face,
            &s.curve,
            range,
            distance,
            self.joined_side(s),
            tolerance,
            &on_face,
            self.ops_measure(),
        ) {
            Ok(o) => {
                let ends = o.ends.iter().map(|e| End { t: e.t, on: Some((e.face, Vec3::from(e.point))) }).collect();
                Ok(Made { curve: o.curve, of: range, deviation: o.deviation, ends })
            }
            Err(e) if leaves_surface(&e) || crate::body::ops_stopped(&e) => Err(e),
            // measured straight, a station that fails across the faces (one the distance does not
            // reach, or one the polish does not settle) is refused, not tried again on the
            // source's face alone, where its geodesic would only leave the face or hide the failure
            Err(e) if self.straight() => Err(e),
            Err(e) => {
                stayed.get_or_insert_with(|| e.to_string());
                self.alone(s, range, distance, tolerance)
            }
        }
    }

    /// Whether the geodesics of `s` over `r`, a sliver of its range, stay on the faces: across the
    /// joined faces, else, and where that fails other than by leaving, on its face alone at the loose
    /// tolerance `distance`. Only its two ends are shot (no offset is made of it: a fit of each of the
    /// hundred or so slivers a search asks for cost minutes, #35320, and one so short can read as
    /// folding over itself).
    /// The kernel may refuse so short a part of a circle or an ellipse (its form is not proved on the
    /// conic, by a rounding): its chord is shot then, less than the sliver's own turn off its tangent.
    fn stays(&self, s: &Source, r: [f64; 2], distance: f64, tolerance: f64) -> Result<bool> {
        let said = self.sliver_stays(s, r, distance, tolerance);
        if !matches!(said, Err(KernelError::Invalid(_))) {
            return said;
        }
        let Some(curve) = chord(&s.curve, r) else { return said };
        match self.sliver_stays(&Source { curve, range: [0.0, 1.0], ..s.clone() }, [0.0, 1.0], distance, tolerance) {
            // the reason is the curve's own
            Err(KernelError::Invalid(_)) => said,
            chorded => chorded,
        }
    }

    /// [`Self::stays`] of the part `r` of `s` as it is.
    fn sliver_stays(&self, s: &Source, r: [f64; 2], distance: f64, tolerance: f64) -> Result<bool> {
        let read = |made: std::result::Result<(), solidcore_ops::Error>| match made {
            Ok(()) => Some(Ok(true)),
            Err(e) if leaves_surface(&e) => Some(Ok(false)),
            Err(e) if crate::body::ops_stopped(&e) => Some(Err(refused(e))),
            Err(_) => None,
        };
        if let Some(joined) = self.joined {
            let on_face = |f: usize, p: [f64; 3]| self.holds(f, Vec3::from(p));
            let made = solidcore_ops::tangent::across::stays_across_faces(
                joined,
                s.face,
                &s.curve,
                r,
                distance,
                self.joined_side(s),
                tolerance,
                &on_face,
                self.ops_measure(),
            );
            // measured straight, any other failure across the faces is one of the offset's own
            // ([`Self::offset`]), not to be hidden by the face alone
            if let (true, Err(e)) = (self.straight(), &made)
                && !leaves_surface(e)
            {
                return Err(refused(e.clone()));
            }
            if let Some(said) = read(made) {
                return said;
            }
        }
        // the straight measure's chord search settles to a tenth of the tolerance: at the loose one
        // a probe could stay where the offset itself leaves
        let loose = if self.straight() { tolerance } else { distance };
        let sheet = self.sheet(s.face)?.record();
        match solidcore_ops::curve::offset_ends_on_surface_over(&s.curve, r, sheet, distance, s.side, loose, self.ops_measure()) {
            Ok(_) => Ok(true),
            Err(e) if leaves_surface(&e) => Ok(false),
            Err(e) => Err(refused(e)),
        }
    }

    /// The offset of the whole of `s`, or, where some of its geodesics leave the faces, of the
    /// runs of it whose geodesics stay (none where none does). `stayed` as [`Self::offset`]'s.
    ///
    /// On a flat face alone whose runs are refused (at the end of a run a geodesic stops at the side
    /// of the surface's box, a little short of the distance: on a small face with a slanted edge that
    /// is past the tolerance), the whole source is offset on a wider sheet of the same plane, which no
    /// geodesic leaves, and cut to the face like any other.
    fn runs(&self, s: &Source, distance: f64, tolerance: f64, stayed: &mut Option<String>) -> Result<Runs> {
        match self.offset(s, s.range, distance, tolerance, stayed) {
            Ok(o) => return Ok(Runs { left: false, offsets: vec![o] }),
            Err(e) if leaves_surface(&e) => {}
            Err(e) => return Err(refused(e)),
        }
        let runs = staying_runs(s, self, distance, tolerance)
            .and_then(|runs| runs.into_iter().map(|r| self.offset(s, r, distance, tolerance, stayed).map_err(refused)).collect::<Result<Vec<_>>>());
        let e = match runs {
            Ok(offsets) => return Ok(Runs { left: true, offsets }),
            // across the joined faces the refusal goes to the face alone ([`Self::built`])
            Err(e) if self.joined.is_some() || matches!(e, KernelError::Stopped(_)) => return Err(e),
            Err(e) => e,
        };
        let Some(wide) = wider_plane(self.sheet(s.face)?, distance)? else { return Err(e) };
        match self.on_sheet(s, s.range, &wide, distance, tolerance).map_err(refused) {
            Ok(whole) => Ok(Runs { left: true, offsets: vec![whole] }),
            Err(stop @ KernelError::Stopped(_)) => Err(stop),
            Err(_) => Err(e),
        }
    }

    /// [`Self::runs`], and where that is refused though the source offset on its face alone is
    /// not (a crossing the fit cannot follow within the tolerance, though every probe of it
    /// stays), that: nothing that built before the offset ran on is refused. Measured straight it
    /// is refused ([`Self::offset`]).
    fn built(&self, s: &Source, distance: f64, tolerance: f64, stayed: &mut Option<String>) -> Result<Runs> {
        let e = match self.runs(s, distance, tolerance, stayed) {
            Err(e) if self.joined.is_some() && !self.straight() && !matches!(e, KernelError::Stopped(_)) => e,
            made => return made,
        };
        match self.face_alone().runs(s, distance, tolerance, &mut None) {
            Ok(made) => {
                stayed.get_or_insert_with(|| why(&e));
                Ok(made)
            }
            Err(stop @ KernelError::Stopped(_)) => Err(stop),
            Err(_) => Err(e),
        }
    }

    /// This region with each source offset on its own face alone, main's single-face offset.
    fn face_alone(&self) -> Region<'a> {
        Region { body: self.body, faces: self.faces.clone(), on: self.on, near: self.near, joined: None, measure: self.measure }
    }

    /// Whether `r`, a part cut from the offset `made` of `s` (its other geodesics left the faces,
    /// or the outline cut it), only touches the faces: it is no longer than `reach`, [`TOUCH`] times
    /// how far past a face a point still reads as on it, so that reading alone may have kept it.
    /// Beside the end of a smooth edge a geodesic that runs out over the outline reads as crossing
    /// the edge, though the offset has nothing there. A part the source's face alone has too is no
    /// such touch, however short: main makes it (the offset just short of a corner of the face).
    /// Whether the face alone has it is asked at the point of the source its middle is of.
    fn touches(&self, s: &Source, made: &Made, r: [f64; 2], distance: f64, tolerance: f64, reach: f64) -> Result<bool> {
        if longer(&made.curve, r, reach)? {
            return Ok(false);
        }
        let mid = 0.5 * (r[0] + r[1]);
        let at = ExactCurve::read(&made.curve).ok().and_then(|c| c.point(mid));
        let face = self.faces.iter().position(|&g| g == s.face).and_then(|i| self.on.get(i));
        if !at.zip(face).is_some_and(|(p, on)| on.inside(p)) {
            return Ok(true);
        }
        match made.source_at(s, mid).and_then(|t| self.face_alone().stays(s, sliver(s.range, t), distance, tolerance)) {
            Ok(stays) => Ok(!stays),
            Err(stop @ KernelError::Stopped(_)) => Err(stop),
            Err(_) => Ok(true),
        }
    }
}

/// What a source's offset came to ([`Region::runs`]).
struct Runs {
    /// Some of the source's geodesics left the faces.
    left: bool,
    /// Each run's offset.
    offsets: Vec<Made>,
}

/// A refusal's reason without the command's name before it.
fn why(e: &KernelError) -> String {
    let (KernelError::Invalid(s) | KernelError::Failed(s)) = e else { return e.to_string() };
    s.strip_prefix("offset curve: ").unwrap_or(s).to_string()
}

/// The warning of an offset that stayed on the face picked since the faces joined to it could not
/// be read.
fn not_joined(e: &str) -> String {
    format!("the offset stays on the face picked: the faces that carry on from it smoothly could not be read ({e})")
}

/// The warning of a piece the offset would run on along that is left out.
fn left_out(e: &KernelError) -> String {
    format!("a piece the offset runs on along onto a joined face is left out ({})", why(e))
}

/// The offset of `from` on face `face` of `body` by `distance` (mm, > 0) measured along the face,
/// within `tolerance` mm. From a face's edge the offset goes into the face; from curves lying on
/// the face it goes to the side `toward` (a point on the face) lies on. See the module notes for
/// what is cut and what is refused.
pub fn offset_on_face(body: &Body, face: usize, from: OffsetFrom<'_>, distance: f64, toward: Vec3, tolerance: f64) -> Result<FaceOffset> {
    offset_on_face_to(body, face, from, distance, toward, tolerance, false)
}

/// [`offset_on_face`] on face `face` alone, whatever is joined to it: nothing runs on across a
/// smooth edge, and an edge's offset is that edge's, not its tangent chain's. For a caller that
/// lays something on the face picked (a row of spots along one edge of it), and for an offset curve
/// that a release cut at the face's edge. `toward` and `flip` are as in [`offset_on_face_to`].
pub fn offset_on_face_alone(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: impl Into<OffsetToward>,
    tolerance: f64,
    flip: bool,
) -> Result<FaceOffset> {
    offset(body, face, from, distance, toward.into(), tolerance, flip, OffsetMeasure::Surface, false)
}

/// [`offset_on_face`], to the side of curves lying on the face that `toward` gives (the side a
/// point is on, or a side named by the curves' own direction), or to the other side when `flip`
/// (`toward` stays what was picked; the offset goes the other way). From a face's edge the offset
/// always goes into the face, so `toward` is not read and `flip` is refused there.
///
/// Where the curves run on over faces joined smoothly to `face`, a named side is seen on `face`
/// and is the same side of the curves on every one of them.
pub fn offset_on_face_to(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: impl Into<OffsetToward>,
    tolerance: f64,
    flip: bool,
) -> Result<FaceOffset> {
    offset_on_face_measured(body, face, from, distance, toward, tolerance, flip, OffsetMeasure::Surface, true)
}

/// [`offset_on_face_to`] with the distance measured as `measure` says (#34047): along the face
/// (each point the end of the geodesic of that length leaving the source square to it), or in a
/// straight line (each point that far from the source in 3D, on the face: the kernel's
/// `solidcore::curve::straight_offset`). The source, the side, the faces joined smoothly, the
/// cut to the outline and the refusals are the same; a straight distance the face does not
/// reach from the source is refused. `runs_on`: over the faces joined smoothly, or on the face
/// picked alone, as [`offset_on_face_alone`].
#[allow(clippy::too_many_arguments)]
pub fn offset_on_face_measured(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: impl Into<OffsetToward>,
    tolerance: f64,
    flip: bool,
    measure: OffsetMeasure,
    runs_on: bool,
) -> Result<FaceOffset> {
    offset(body, face, from, distance, toward.into(), tolerance, flip, measure, runs_on)
}

/// The offset of the edge `edge` of face `face` of `body` into the face by `distance` (mm, > 0)
/// along it, within `tolerance`: [`offset_on_face_alone`] from that edge, picked by its index rather
/// than a point near it, the side the face is on voted as there. Its pieces on the face, none
/// where the offset runs off the face everywhere. Inset Surface offsets each edge of a face so.
pub(crate) fn offset_edge_into_face(body: &Body, face: usize, edge: usize, forward: bool, distance: f64, tolerance: f64) -> Result<FaceOffset> {
    if !(distance.is_finite() && distance > 0.0 && tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the distance and the tolerance must be positive numbers".into()));
    }
    let trims = FaceTrims::new(body, face)?;
    let size = body.size().max(1e-9);
    let e = body.record().edges.get(edge).ok_or_else(|| KernelError::Invalid(format!("offset curve: the body has no edge {edge}")))?;
    // On a plane the edge is offset on a sheet no geodesic leaves. On this face's own, the geodesics
    // of an edge that leans over another run off its box: it would get no vote on the side the face
    // is on, and its offset would stop a little short of the boundary.
    let own = crate::surfaces::face_sheet(body, face)?;
    let on = [OnFace { sheet: OnceCell::from(wider_plane(&own, distance)?.unwrap_or(own)), ..OnFace::alone(&trims, size) }];
    // The fit leaves the surface by up to the tolerance between the geodesics' ends: an offset cut
    // where it does would be in pieces, none of which reaches the face's boundary.
    let region = Region { body, faces: vec![face], on: &on, near: tolerance, joined: None, measure: OffsetMeasure::Surface };
    // where along the edge each curve lies is not asked, so its length is not either
    let along = Along { range: e.interval, lengths: None, back: !forward };
    let mut s = edge_along(e, face, forward, false, OffsetPiece::Picked, along);
    let [picked] = &on;
    s.side = picked.edge_side(&s, region.sheet(face)?.record(), side_step(size, distance), Vote::WhereBothStay)?;
    offset_sources(&region, vec![s], distance, tolerance, false)
}

/// The parts of `curve` over `range`, a curve on the surface of face `face` of `body` within
/// `tolerance`, that lie on the face, each cut where it crosses the face's boundary as an offset
/// is. Inset Surface cuts its arcs round the corners so.
pub(crate) fn parts_on_face(body: &Body, face: usize, curve: &brep::Curve, range: [f64; 2], tolerance: f64) -> Result<Vec<[f64; 2]>> {
    let trims = FaceTrims::new(body, face)?;
    let on = &OnFace::alone(&trims, body.size().max(1e-9));
    Ok(cut(&|_| move |p: Vec3| on.inside_near(p, tolerance), curve, range)?.0)
}

/// [`offset_on_face_measured`], its side already said.
#[allow(clippy::too_many_arguments)]
fn offset(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: OffsetToward,
    tolerance: f64,
    flip: bool,
    measure: OffsetMeasure,
    runs_on: bool,
) -> Result<FaceOffset> {
    if flip && matches!(from, OffsetFrom::Edge(_)) {
        return Err(KernelError::Invalid(
            "offset curve: from an edge of the face the curve always goes into the face; Flip is for a curve lying on the face".into(),
        ));
    }
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the distance must be a positive number".into()));
    }
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the tolerance must be a positive number".into()));
    }
    let size = body.size().max(1e-9);
    let accept = size * 1e-6 + 1e-6;
    // the faces joined to this one across smooth edges, this one first (alone where the walk
    // fails, or where the offset is not to run on; a stop is passed on)
    let mut warnings: Vec<String> = Vec::new();
    let read = runs_on.then(|| body.ops_body_result("offset curve", || KernelError::Invalid("offset curve: a mesh body".into())));
    let form = match read.transpose() {
        Ok(form) => form,
        Err(e @ KernelError::Stopped(_)) => return Err(e),
        Err(e) => {
            // a lone face has none to run on to
            if body.record().faces.len() > 1 {
                warnings.push(not_joined(&why(&e)));
            }
            None
        }
    };
    let joined = match &form {
        Some(form) => {
            let (ops, order) = &**form;
            match SmoothFaces::of(ops, order, face, crate::smooth_edges::ANGLE) {
                Ok(joined) => Some(joined),
                Err(e) if crate::body::ops_stopped(&e) => return Err(KernelError::Stopped(format!("offset curve: {e}"))),
                Err(e) => {
                    warnings.push(not_joined(&e.to_string()));
                    None
                }
            }
        }
        None => None,
    };
    let faces = joined.as_ref().map_or_else(|| vec![face], |joined| joined.members().to_vec());
    // each joined face's trims; where one cannot be read, the face alone
    let mut trims = Vec::with_capacity(faces.len());
    for &f in &faces {
        match FaceTrims::new(body, f) {
            Ok(t) => trims.push(t),
            Err(e) if f == face || matches!(e, KernelError::Stopped(_)) => return Err(e),
            Err(e) => {
                warnings.push(not_joined(&why(&e)));
                trims.clear();
                break;
            }
        }
    }
    let alone = faces.len() < 2 || trims.is_empty();
    if trims.is_empty() {
        trims.push(FaceTrims::new(body, face)?);
    }
    // a point is asked of every joined face, most of them far from it: their boxes say so sooner
    // than a projection onto each
    let boxes = if alone { None } else { body.face_boxes() };
    let bounds = |f: usize| boxes.as_ref().and_then(|b| b.get(f)).map(|b| (*b, 0.01 * size));
    let forward = crate::surfaces::face_sides(body.record());
    let turned = turned_alone(body.record(), &forward);
    let ons: Vec<OnFace<'_>> = trims
        .iter()
        .zip(&faces)
        .map(|(t, &f)| OnFace {
            forward: forward.get(f).copied().unwrap_or(true),
            turned: turned.contains(&f),
            bounds: bounds(f),
            ..OnFace::alone(t, size)
        })
        .collect();
    let near = on_face_reading(alone, measure, tolerance, size);
    let region = Region { body, joined: joined.as_ref().filter(|_| !alone), faces: if alone { vec![face] } else { faces }, on: &ons, near, measure };
    let reading = region.reading();
    let reach = TOUCH * reading;
    let on_face = |f: usize| region.faces.iter().position(|&g| g == f).and_then(|i| ons.get(i));
    let on = on_face(face).ok_or_else(|| KernelError::Failed("offset curve: the face's trims".into()))?;
    let sheet = on.sheet(body, face)?;
    let mut edge_at = None;
    let mut asked = None;
    let mut pick = OffsetPiece::Face(face);
    // whether some of the source is the edge picked or lies on the face picked
    let edges = matches!(from, OffsetFrom::Edge(_));
    let mut picked = edges;
    let sources = match from {
        OffsetFrom::Edge(at) => {
            let (first, on_edge, index) = edge_source(body, face, at, size)?;
            edge_at = Some(on_edge);
            pick = OffsetPiece::Edge(index);
            // the tangent chain of edges bounding the joined faces, each piece into its own face
            let pieces = match &form {
                Some(form) => {
                    let (ops, order) = &**form;
                    match solidcore_ops::tangent::across::boundary_chain(ops, order, face, index, crate::smooth_edges::ANGLE) {
                        Ok(chain) => chain.pieces.iter().map(|p| (p.edge, p.face)).collect(),
                        Err(e) if crate::body::ops_stopped(&e) => return Err(KernelError::Stopped(format!("offset curve: {e}"))),
                        Err(e) => {
                            if region.joined.is_some() {
                                warnings.push(format!(
                                    "the offset starts from the edge picked alone: the edges that carry on from it smoothly could not be read ({e})"
                                ));
                            }
                            vec![(index, face)]
                        }
                    }
                }
                None => vec![(index, face)],
            };
            // a lone face's edge alone, as before; its ends are where its chain stops
            let mut pieces: Vec<(usize, usize)> = if region.joined.is_some() { pieces } else { vec![(index, face)] };
            // the picked edge's offset first, as before the chain
            pieces.sort_by_key(|&p| p != (index, face));
            let mut out = Vec::with_capacity(pieces.len());
            for (e, f) in pieces {
                let step = side_step(size, distance);
                if e == index && f == face {
                    let mut s = first.clone();
                    s.side = on.edge_side(&s, sheet.record(), step, Vote::AsMade)?;
                    out.push(s);
                    continue;
                }
                // a piece of the chain that cannot be read is left out: the chain stops at it
                let piece = on_face(f).ok_or_else(|| KernelError::Failed("offset curve: a joined face's trims".into())).and_then(|piece_on| {
                    let mut s = edge_piece(body, f, e)?;
                    s.side = piece_on.edge_side(&s, piece_on.sheet(body, f)?.record(), step, Vote::AsMade)?;
                    Ok(s)
                });
                match piece {
                    Ok(s) => out.push(s),
                    Err(e @ KernelError::Stopped(_)) => return Err(e),
                    Err(e) => warnings.push(left_out(&e)),
                }
            }
            out
        }
        OffsetFrom::Curves(curves) => {
            if curves.is_empty() {
                return Err(KernelError::Invalid("offset curve: no curve to offset".into()));
            }
            let alongs = Along::curves(curves)?;
            let mut parts: Vec<Part> = Vec::new();
            for (k, (curve, range)) in curves.iter().enumerate() {
                check_on_faces(&region, curve, *range)?;
                // each part on the face it lies on (the picked face first): a curve that runs on
                // across a smooth edge (an offset curve's own wire) is offset from each face
                let c = ExactCurve::read(curve).map_err(|e| KernelError::Failed(format!("offset curve: {e}")))?;
                // the runs of the curve each face reads as on it; one that reads all of it leaves
                // the faces after it nothing
                let mut reads: Vec<Vec<[f64; 2]>> = Vec::new();
                for o in &ons {
                    let (runs, _) = cut(&|_| move |p: Vec3| o.inside_near(p, near), curve, *range)?;
                    let whole = runs.contains(range);
                    reads.push(runs);
                    if whole {
                        break;
                    }
                }
                let mut taken: Vec<[f64; 2]> = Vec::new();
                for (i, ((on_part, runs), f)) in ons.iter().zip(&reads).zip(region.faces.iter().copied()).enumerate() {
                    if taken.contains(range) {
                        break;
                    }
                    let later: Vec<[f64; 2]> = reads.iter().skip(i + 1).flatten().copied().collect();
                    // whether the faces still to come read all of a part
                    let elsewhere = |part: [f64; 2]| -> Result<bool> {
                        for left in without(&[part], &later) {
                            if longer(curve, left, accept)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    };
                    let squarely = |p: Vec3| on_part.squarely(p, near, size * SQUARELY);
                    let anywhere = |[a, b]: [f64; 2]| [a, 0.5 * (a + b), b].into_iter().any(|t| c.point(t).is_some_and(squarely));
                    for run in without(runs, &taken) {
                        // a part that the faces still to come take whole only touches this one where
                        // it is no longer than `reach`, or nowhere squarely on this face (a curve
                        // that runs up beside the edge). One that no other face has is kept, unless
                        // it is next to nothing
                        if run != *range && (!longer(curve, run, accept)? || (elsewhere(run)? && (!longer(curve, run, reach)? || !anywhere(run)))) {
                            continue;
                        }
                        // the reading runs on past the smooth edge, over what is the next face's:
                        // each face has its part up to the edge. One with next to none of its own
                        // (a curve that ends at the edge at a shallow angle) only touches it
                        let read = run;
                        let run = c.part_on_face(read, *range, &later, &squarely);
                        if run != read && (run[1] <= run[0] || (!longer(curve, run, reading)? && elsewhere(run)?)) {
                            continue;
                        }
                        taken.push(run);
                        picked |= f == face;
                        parts.push(Part { curve: k, range: run, face: f, whole: f == face && run == *range });
                    }
                }
            }
            // a part of a curve that runs on across a smooth edge (a part on a joined face, or one of
            // its parts on this face) that cannot be sided is left out; curves wholly on this face
            // are sided or refused as before
            let turned = turned_parts(&region, face, &parts);
            let sides = match toward {
                OffsetToward::Point(point) => {
                    let sides = part_sides(&region, curves, &parts, face, sheet.record(), point, distance, size, &mut warnings)?;
                    asked = one_side(&sides, &turned);
                    sides
                }
                OffsetToward::Side(side) => {
                    asked = Some(side);
                    if turned.contains(&None) {
                        let e = "the side of the curve there could not be told from the face picked";
                        warnings.push(left_out(&KernelError::Invalid(e.into())));
                    }
                    turned.iter().map(|turned| turned.map(|turned| seen(side, turned))).collect()
                }
            };
            let mut out = Vec::new();
            for (part, side) in parts.iter().zip(sides) {
                let (Some(side), Some((curve, _)), Some(along)) = (side, curves.get(part.curve), alongs.get(part.curve)) else { continue };
                let side = match (flip, side) {
                    (false, CurveSide::Left) | (true, CurveSide::Right) => OffsetSide::Left,
                    (false, CurveSide::Right) | (true, CurveSide::Left) => OffsetSide::Right,
                };
                let piece = if part.face == face { OffsetPiece::Picked } else { OffsetPiece::Face(part.face) };
                out.push(Source { curve: curve.clone(), range: part.range, face: part.face, side, chained: !part.whole, piece, along: *along });
            }
            // the parts on the picked face first, each group in the source's order: a source that
            // now runs on (an offset curve's own wire) may start on a joined face
            out.sort_by_key(|s| s.face != face);
            out
        }
    };
    let mut out = offset_sources(&region, sources, distance, tolerance, edges)?;
    (out.picked, out.edge_at, out.side) = (pick, edge_at, asked);
    if out.curves.is_empty() {
        return Err(KernelError::Invalid(format!("offset curve: at {distance} mm the offset runs off the face everywhere; use a smaller distance")));
    }
    // what runs on from the source is not the offset of the source: refused where none of its own
    // is left, as a face alone refuses it
    if picked && !out.pieces.contains(&OffsetPiece::Picked) {
        return Err(KernelError::Invalid(format!(
            "offset curve: at {distance} mm the offset of the source picked runs off the face everywhere, though the source runs on beyond the face; use a smaller distance"
        )));
    }
    // each once, however many pieces it is said of
    for w in warnings.into_iter().chain(std::mem::take(&mut out.warnings)) {
        if !out.warnings.contains(&w) {
            out.warnings.push(w);
        }
    }
    Ok(out)
}

/// The offsets of `sources` by `distance` along the faces of `region`, cut to them: the runs whose
/// geodesics stay where some leave, each piece cut where it crosses the faces' boundary. Empty where
/// every piece lies off the faces. `edges`: the sources are the edges of a chain, whose
/// ends are where it stops. What was picked is the caller's to say.
fn offset_sources(region: &Region<'_>, sources: Vec<Source>, distance: f64, tolerance: f64, edges: bool) -> Result<FaceOffset> {
    let accept = region.accept();
    let reach = TOUCH * region.reading();
    let mut out = FaceOffset {
        curves: Vec::new(),
        pieces: Vec::new(),
        spans: Vec::new(),
        picked: OffsetPiece::Picked,
        deviation: 0.0,
        clipped: false,
        edge_at: None,
        side: None,
        stopped_at: Vec::new(),
        warnings: Vec::new(),
    };
    let mut warnings = Vec::new();
    let mut stopped_at = Vec::new();
    // the ends of the edge pieces that made a curve: where the chain built stops
    let mut built_ends: Vec<[Vec3; 2]> = Vec::new();
    for s in sources {
        let mut stayed = None;
        let Runs { left, offsets } = match region.built(&s, distance, tolerance, &mut stayed) {
            Ok(made) => made,
            Err(e) if leaves_out(s.chained, region.straight(), &e) && !matches!(e, KernelError::Stopped(_)) => {
                if longer(&s.curve, s.range, accept)? {
                    warnings.push(left_out(&e));
                }
                continue;
            }
            Err(e) => return Err(e),
        };
        // cut where geodesics left, even where none stays
        out.clipped |= left;
        if let Some(e) = stayed.as_ref().filter(|_| s.chained && offsets.is_empty()) {
            warnings.push(left_out(&KernelError::Invalid(e.clone())));
        } else if let Some(e) = stayed {
            warnings.push(format!("the offset is not carried on across a smooth edge everywhere it could be ({e})"));
        }
        let before = out.curves.len();
        let ends = edges.then(|| source_ends(&s)).flatten();
        for made in offsets {
            let run = made.of;
            let made = region.settled(&s, made, distance, tolerance)?;
            // on a smooth region the offset is fitted within `tolerance` of the surface: a point that
            // near a face (capped, `on_face_reading`) is on it; along a face alone, main's reading
            let inside = |span: [f64; 2]| {
                let places = region.faces_at(s.face, &made, span);
                move |p: Vec3| region.holds_at(&places, p)
            };
            let curve = &made.curve;
            let range = curve_range(curve).ok_or_else(|| KernelError::Failed("offset curve: the kernel's offset has no range".into()))?;
            let (mut pieces, clipped) = cut(&inside, curve, range)?;
            out.clipped |= clipped || run != s.range;
            if region.joined.is_some() {
                // an offset never cut is its source's own, however short; a cut one may only touch
                let mut own = Vec::with_capacity(pieces.len());
                for r in pieces {
                    if (run == s.range && r == range) || !region.touches(&s, &made, r, distance, tolerance, reach)? {
                        own.push(r);
                    }
                }
                pieces = own;
                if pieces.is_empty() {
                    continue;
                }
            }
            out.deviation = out.deviation.max(made.deviation);
            // where the geodesics stopped staying: a run's end inside the source's, where a piece
            // kept reaches it
            if let (true, Ok(c)) = (run != s.range, ExactCurve::read(curve)) {
                stopped_at.extend((run[0] != s.range[0] && pieces.iter().any(|r| r[0] == range[0])).then(|| c.point(range[0])).flatten());
                stopped_at.extend((run[1] != s.range[1] && pieces.iter().any(|r| r[1] == range[1])).then(|| c.point(range[1])).flatten());
            }
            if clipped {
                // where the outline cut it: the ends of the pieces kept that are not the offset's own
                if let Ok(c) = ExactCurve::read(curve) {
                    for t in pieces.iter().flat_map(|&[lo, hi]| [lo, hi]).filter(|&t| t != range[0] && t != range[1]) {
                        stopped_at.extend(c.point(t));
                    }
                }
            }
            for r in pieces {
                let [lo, hi] = [made.source_at(&s, r[0])?, made.source_at(&s, r[1])?];
                out.spans.push(s.along.span(&s.curve, lo, hi)?);
                out.curves.push((curve.clone(), r));
            }
        }
        if out.curves.len() > before {
            out.pieces.resize(out.curves.len(), s.piece);
            built_ends.extend(ends);
        }
    }
    stopped_at.extend(run_ends(&built_ends, accept));
    out.stopped_at = stopped_at;
    out.warnings = warnings;
    Ok(out)
}

/// The plane of the one-face sheet `face` as a square sheet that reaches past every one of its
/// points by more than `distance`, facing as the sheet does; none where the face is not flat or the
/// sheet can't be made. A stop is passed on.
fn wider_plane(face: &Body, distance: f64) -> Result<Option<Body>> {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let r = face.record();
    let (Some(f), Some(at)) = (r.faces.first(), r.vertices.first()) else { return Ok(None) };
    let brep::Surface::Plane { u_axis, v_axis, .. } = f.surface else { return Ok(None) };
    // a sheet used against its surface's normal has it turned over ([`turned_alone`]): left of a curve
    // on the one is left of it on the other only where the wider one is turned too
    let y = Vec3::from(v_axis);
    let y = if crate::surfaces::face_sides(r).first().copied().unwrap_or(true) { y } else { -y };
    let plane = Plane { origin: at.point.into(), x: u_axis.into(), y };
    let w = 2.0 * (face.size() + distance);
    let outer = Loop2::polygon(&[Vec2::new(-w, -w), Vec2::new(w, -w), Vec2::new(w, w), Vec2::new(-w, w)]);
    match crate::patch_region(&plane, &Region2 { outer, holes: Vec::new() }) {
        Ok(wide) => Ok(Some(wide)),
        Err(e @ KernelError::Stopped(_)) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The step the side of a curve is told at, on a body of `size` for an offset by `distance`.
fn side_step(size: f64, distance: f64) -> f64 {
    (size * 1e-3).min(0.5 * distance)
}

/// Whether `curve` over `range` is longer than `reach` (the kernel's arc length; so read where it
/// has none).
fn longer(curve: &brep::Curve, range: [f64; 2], reach: f64) -> Result<bool> {
    match solidcore_ops::curve::arc_length(curve, Some(range)) {
        Ok(length) => Ok(length > reach),
        Err(e) if crate::body::ops_stopped(&e) => Err(refused(e)),
        Err(_) => Ok(true),
    }
}

/// The parts of `runs` in none of `taken`, in order.
fn without(runs: &[[f64; 2]], taken: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut left = runs.to_vec();
    for &[lo, hi] in taken {
        left = left.into_iter().flat_map(|[a, b]| [[a, b.min(lo)], [a.max(hi), b]]).filter(|[a, b]| b > a).collect();
    }
    left
}

/// The points of a source's two ends, its range's ends on its curve.
fn source_ends(s: &Source) -> Option<[Vec3; 2]> {
    let c = ExactCurve::read(&s.curve).ok()?;
    Some([c.point(s.range[0])?, c.point(s.range[1])?])
}

/// Where a chain of pieces (each its two end points, in any order) stops: the kernel's
/// (`solidcore_ops::tangent::across::chain_stops`), the ends that no other end meets within `tol`.
pub(crate) fn run_ends(pieces: &[[Vec3; 2]], tol: f64) -> Vec<Vec3> {
    let pieces: Vec<[[f64; 3]; 2]> = pieces.iter().map(|[a, b]| [(*a).into(), (*b).into()]).collect();
    solidcore_ops::tangent::across::chain_stops(&pieces, tol).into_iter().map(Vec3::from).collect()
}

/// The kernel's refusal of a geodesic that runs out of the surface's parameter box.
fn leaves_surface(e: &solidcore_ops::Error) -> bool {
    e.to_string().contains("leaves the surface")
}

/// Whether a source's refusal `e` leaves it out of the offset (the chain stops before it) rather
/// than refusing the offset: only for a piece of an edge's tangent chain other than the edge
/// picked (`chained`). Measured `straight`, only where its points leave the faces (the outline
/// cuts them, as along the face): a station the straight distance does not reach, or one the
/// polish does not settle, refuses the whole offset as it does from the picked edge (#34047).
pub(crate) fn leaves_out(chained: bool, straight: bool, e: &KernelError) -> bool {
    chained && (!straight || e.to_string().contains("leaves the surface"))
}

/// Runs of the source probed along it.
const PROBES: usize = 32;

/// The parts of the source whose geodesics stay on the face's surface: the source probed at
/// [`PROBES`] + 1 points (the kernel's geodesics from both ends of a sliver of it there), each change
/// between staying and leaving found by bisection, each run pulled in by a millionth of the source's
/// range at an end found so. Empty when every probe leaves.
fn staying_runs(s: &Source, region: &Region<'_>, distance: f64, tolerance: f64) -> Result<Vec<[f64; 2]>> {
    let [a, b] = s.range;
    let width = sliver_width(s.range);
    let stays = |t: f64| region.stays(s, sliver(s.range, t), distance, tolerance);
    let at = |k: usize| probe(s.range, k);
    let mut valid = Vec::with_capacity(PROBES + 1);
    for k in 0..=PROBES {
        valid.push(stays(at(k))?);
    }
    let edge = |out: f64, inn: f64| -> Result<f64> {
        let (mut out, mut inn) = (out, inn);
        for _ in 0..EDGE_STEPS {
            let mid = 0.5 * (out + inn);
            if stays(mid)? { inn = mid } else { out = mid }
        }
        // Pulled in, so the run's own end stays too.
        Ok(inn + (out - inn).signum() * -width)
    };
    let mut runs = Vec::new();
    let mut k = 0;
    while k <= PROBES {
        if !valid.get(k).copied().unwrap_or(false) {
            k += 1;
            continue;
        }
        let start = k;
        while valid.get(k + 1).copied().unwrap_or(false) {
            k += 1;
        }
        let lo = if start == 0 { a } else { edge(at(start - 1), at(start))? };
        let hi = if k == PROBES { b } else { edge(at(k + 1), at(k))? };
        if hi > lo {
            runs.push([lo, hi]);
        }
        k += 1;
    }
    Ok(runs)
}

/// The width of the sliver of a source over a range that is shot to tell whether its geodesics
/// stay there: a millionth of the range.
fn sliver_width([a, b]: [f64; 2]) -> f64 {
    (b - a) * 1e-6
}

/// The sliver of `range` from `t`, or up to it at the range's end.
fn sliver(range: [f64; 2], t: f64) -> [f64; 2] {
    let width = sliver_width(range);
    if t + width <= range[1] { [t, t + width] } else { [t - width, t] }
}

/// The chord of the part `r` of a circle or an ellipse; none of another curve, nor where the part's
/// ends can't be read.
fn chord(curve: &brep::Curve, [from, to]: [f64; 2]) -> Option<brep::Curve> {
    if !matches!(curve, brep::Curve::Circle { .. } | brep::Curve::Ellipse { .. }) {
        return None;
    }
    let c = ExactCurve::read(curve).ok()?;
    Some(brep::Curve::Line { start: c.point(from)?.into(), end: c.point(to)?.into() })
}

/// The `k`th of the [`PROBES`] + 1 probes over `range`, its ends exactly the range's own (in
/// floating point `a + (b - a)` need not be `b`: over [-0.1, 0.2] it is 0.20000000000000004,
/// past the curve's interval).
pub(crate) fn probe([a, b]: [f64; 2], k: usize) -> f64 {
    if k >= PROBES { b } else { a + (b - a) * k as f64 / PROBES as f64 }
}

fn refused(e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Argument => KernelError::Invalid("offset curve: the kernel does not take this curve or distance".into()),
        // Stopped work is no refusal of the curve: passed on as a stop.
        e if crate::body::ops_stopped(&e) => crate::body::ops_failure("offset curve", e),
        other => KernelError::Invalid(format!("offset curve: {other}")),
    }
}

/// The face's edge nearest `at` (each edge's closest point to it over its whole interval, the
/// kernel's), on its interval, with the side the face lies on: the face is to the left of its
/// loop's direction about the surface's own normal, so to the left of the edge's curve where the
/// loop runs along it, else to the right. Also that closest point, where the link keeps the edge,
/// and the edge's index.
fn edge_source(body: &Body, face: usize, at: Vec3, size: f64) -> Result<(Source, Vec3, usize)> {
    let r = body.record();
    let f = r.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
    let mut best: Option<(f64, [f64; 3], usize, bool)> = None;
    for wire in &f.loops {
        let brep::Loop::Edges { edges } = wire else { continue };
        for use_ in edges {
            let edge = r.edges.get(use_.edge as usize).ok_or_else(|| KernelError::Invalid("offset curve: a loop names a missing edge".into()))?;
            let c = match solidcore_ops::curve::closest_point_over(edge.parameters(), edge.interval, at.into(), size * 1e-9) {
                Ok(Some(c)) => c,
                Err(e) if crate::body::ops_stopped(&e) => return Err(refused(e)),
                Ok(None) | Err(_) => continue,
            };
            if best.is_none_or(|(bd, ..)| c.distance < bd) {
                best = Some((c.distance, c.point, use_.edge as usize, use_.forward));
            }
        }
    }
    let (d, p, index, forward) = best.ok_or_else(|| KernelError::Invalid("offset curve: the face has no edges".into()))?;
    if d > size * 0.05 {
        return Err(KernelError::Invalid("offset curve: the edge point is not on an edge of the face".into()));
    }
    let edge = r.edges.get(index).ok_or_else(|| KernelError::Invalid("offset curve: a loop names a missing edge".into()))?;
    let along = Along::edge(edge.parameters(), edge.interval, forward)?;
    Ok((edge_along(edge, face, forward, false, OffsetPiece::Picked, along), Vec3::from(p), index))
}

/// The edge `e`, which its loop runs along `forward` or not, as a source into face `face`: to the
/// side the loop's direction gives (as [`edge_source`]; the vote then decides).
fn edge_along(e: &brep::Edge, face: usize, forward: bool, chained: bool, piece: OffsetPiece, along: Along) -> Source {
    let side = if forward { OffsetSide::Left } else { OffsetSide::Right };
    Source { curve: e.parameters().clone(), range: e.interval, face, side, chained, piece, along }
}

/// Edge `edge` of face `face` as a source into the face ([`edge_along`]), a piece of a chain.
fn edge_piece(body: &Body, face: usize, edge: usize) -> Result<Source> {
    let r = body.record();
    let missing = || KernelError::Invalid("offset curve: the chain names a missing edge".into());
    let f = r.faces.get(face).ok_or_else(missing)?;
    let forward = f
        .loops
        .iter()
        .filter_map(|l| match l {
            brep::Loop::Edges { edges } => Some(edges),
            _ => None,
        })
        .flatten()
        .find(|u| u.edge as usize == edge)
        .map(|u| u.forward)
        .ok_or_else(missing)?;
    let e = r.edges.get(edge).ok_or_else(missing)?;
    let along = Along::edge(e.parameters(), e.interval, forward)?;
    Ok(edge_along(e, face, forward, true, OffsetPiece::Edge(edge), along))
}

/// The other side of a curve.
fn other_side(side: OffsetSide) -> OffsetSide {
    match side {
        OffsetSide::Left => OffsetSide::Right,
        OffsetSide::Right => OffsetSide::Left,
    }
}

/// `side` of a curve as it is seen where the surface faces the same way, or the other (`turned`).
fn seen(side: CurveSide, turned: bool) -> CurveSide {
    match (side, turned) {
        (side, false) => side,
        (CurveSide::Left, true) => CurveSide::Right,
        (CurveSide::Right, true) => CurveSide::Left,
    }
}

/// A part of one of the curves offset, on one of the joined faces.
struct Part {
    /// The curve, by its place among them.
    curve: usize,
    range: [f64; 2],
    face: usize,
    /// It is the whole curve, on the face picked.
    whole: bool,
}

/// Two parts, by their places, that run on into each other.
struct Join {
    parts: [usize; 2],
    /// What is left of the one, on its face's own sheet, is right of the other.
    turned: bool,
}

/// Whether the own sheet of the face each of `parts` lies on faces against that of `face`, the face
/// picked: what is left of a curve on the one is right of it on the other then. None for a part on a
/// face `face` does not lead to. This is what makes a side named on `face` one side of the curves
/// on every joined face, also when a curve has moved from `face` onto the next.
///
/// Told from face to face by the edges they share, with no geometry: a face lies to the left of its
/// loops about its surface's own normal, so two surfaces face the same way where their loops run
/// opposite ways along the edge, and a face's own sheet faces as the body uses the face. So all face
/// alike on a solid or a sheet, unless some of the sheet's faces were turned over.
fn turned_parts(region: &Region<'_>, face: usize, parts: &[Part]) -> Vec<Option<bool>> {
    let mut known = BTreeMap::from([(face, false)]);
    if parts.iter().any(|p| p.face != face) {
        // each edge's uses by the region's faces: the face, and whether its loop runs along the
        // edge seen from the side the face's own sheet faces
        let mut uses: BTreeMap<u32, Vec<(usize, bool)>> = BTreeMap::new();
        for (&f, on) in region.faces.iter().zip(region.on) {
            for wire in region.body.record().faces.get(f).map_or(&[][..], |face| &face.loops) {
                let brep::Loop::Edges { edges } = wire else { continue };
                for u in edges {
                    uses.entry(u.edge).or_default().push((f, u.forward == on.forward));
                }
            }
        }
        // two sheets that face the same way run opposite ways along the edge between them
        let between: Vec<[(usize, bool); 2]> = uses.into_values().filter_map(|uses| <[(usize, bool); 2]>::try_from(uses).ok()).collect();
        let mut next = vec![(face, false)];
        while let Some((f, turned)) = next.pop() {
            for &[a, b] in &between {
                for ((from, along), (to, back)) in [(a, b), (b, a)] {
                    if from != f {
                        continue;
                    }
                    if let Entry::Vacant(slot) = known.entry(to) {
                        let there = *slot.insert(turned != (along == back));
                        next.push((to, there));
                    }
                }
            }
        }
    }
    parts.iter().map(|p| known.get(&p.face).copied()).collect()
}

/// The one side all of the parts go to, `sides` on their own faces, named as it is seen on the face
/// picked (`turned` as [`turned_parts`]). None where they go to different ones, or one has none: no
/// single name stands for what the point gave then, and the point decides again next time.
fn one_side(sides: &[Option<CurveSide>], turned: &[Option<bool>]) -> Option<CurveSide> {
    let mut named = sides.iter().zip(turned).map(|(side, turned)| Some(seen((*side)?, (*turned)?)));
    let first = named.next().flatten()?;
    named.all(|side| side == Some(first)).then_some(first)
}

/// The side each of `parts` (of `curves`, on the faces of `region`) is offset to, on its face's own
/// sheet; none for one whose side cannot be told, which `warnings` says. Where all are whole curves on
/// the face picked, `face` (its sheet `sheet`), each goes to the side of it `toward` is on, as on a
/// face alone. Else the parts that run on into each other ([`part_joins`]) go to one side of the curve
/// they make: that of `toward` at the part nearest it, one on the face picked where there is one.
/// Told at each part anew, the side would change from one turn of a helix to the next, or where a
/// curve comes back over the point on a face folded over the one picked.
#[allow(clippy::too_many_arguments)]
fn part_sides(
    region: &Region<'_>,
    curves: &[(brep::Curve, [f64; 2])],
    parts: &[Part],
    face: usize,
    sheet: &brep::Brep,
    toward: Vec3,
    distance: f64,
    size: f64,
    warnings: &mut Vec<String>,
) -> Result<Vec<Option<CurveSide>>> {
    let accept = region.accept();
    let curve_of = |p: &Part| {
        let missing = || KernelError::Failed("offset curve: a part of no curve".into());
        curves.get(p.curve).map(|(curve, _)| curve).ok_or_else(missing)
    };
    let by_point = |p: &Part, range: [f64; 2]| -> Result<CurveSide> {
        let curve = curve_of(p)?;
        if p.face == face {
            return curve_side(curve, range, sheet, toward, distance, size, accept);
        }
        curve_side(curve, range, region.sheet(p.face)?.record(), toward, distance, size, accept)
    };
    if parts.iter().all(|p| p.whole) {
        return parts.iter().map(|p| by_point(p, p.range).map(Some)).collect();
    }
    let joins = part_joins(region, curves, parts, region.reading());
    let mut sides = vec![None; parts.len()];
    let mut left: BTreeSet<usize> = (0..parts.len()).collect();
    while let Some(first) = left.pop_first() {
        // the parts it runs on into, each with whether its left is the first's right
        let mut run = vec![(first, false)];
        let mut next = 0;
        while let Some(&(at, turned)) = run.get(next) {
            next += 1;
            for join in &joins {
                let on = match join.parts {
                    [a, b] if a == at => b,
                    [a, b] if b == at => a,
                    _ => continue,
                };
                if left.remove(&on) {
                    run.push((on, turned != join.turned));
                }
            }
        }
        // those on the face picked first, the nearest to the point first
        let mut asked = Vec::with_capacity(run.len());
        for &(at, turned) in &run {
            let Some(p) = parts.get(at) else { continue };
            let away = distance_to(curve_of(p)?, p.range, toward, size)?.unwrap_or(f64::INFINITY);
            asked.push((p.face != face, away, p, turned));
        }
        asked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut told = None;
        let mut why = None;
        'asked: for (elsewhere, away, p, turned) in asked {
            // a point as far from the part's offset as from the part has no side of it: then without its
            // ends
            let [a, b] = p.range;
            for less in [0.0, 0.01, 0.1] {
                match by_point(p, [a + less * (b - a), b - less * (b - a)]) {
                    Ok(side) => {
                        told = Some(seen(side, turned));
                        break 'asked;
                    }
                    Err(e @ KernelError::Stopped(_)) => return Err(e),
                    // the point is on the curve: on neither side of it, whatever a part further off says
                    Err(e) if !elsewhere && away <= accept => return Err(e),
                    Err(e) => {
                        why.get_or_insert(e);
                    }
                }
            }
        }
        if let (None, Some(e)) = (told, &why) {
            warnings.push(left_out(e));
        }
        for (at, turned) in run {
            if let Some(slot) = sides.get_mut(at) {
                *slot = told.map(|side| seen(side, turned));
            }
        }
    }
    Ok(sides)
}

/// Which of `parts` run on into each other: those of one curve one after the other, and those at the
/// ends of two curves that meet within `reading`, each end with the nearest other. Going on along the
/// same way, left stays left where the two faces' own sheets face the same way, as those of a shell do
/// unless some of a sheet's faces were turned over; two that face each other have it turned. Parts
/// whose faces have no tangent plane in common where they meet are not joined.
fn part_joins(region: &Region<'_>, curves: &[(brep::Curve, [f64; 2])], parts: &[Part], reading: f64) -> Vec<Join> {
    let on_face = |f: usize| region.faces.iter().position(|&g| g == f).and_then(|i| region.on.get(i));
    // whether the two faces' own sheets face the same way at `p`
    let alike = |f: usize, g: usize, p: Vec3| -> Option<bool> {
        if f == g {
            return Some(true);
        }
        let (f, g) = (on_face(f)?, on_face(g)?);
        f.trims.normals_agree(g.trims, p, TOUCH * reading).map(|agree| agree == (f.forward == g.forward))
    };
    let point = |p: &Part, t: f64| curves.get(p.curve).and_then(|(c, _)| ExactCurve::read(c).ok()).and_then(|c| c.point(t));
    let mut along: Vec<(usize, &Part)> = parts.iter().enumerate().collect();
    along.sort_by(|(_, a), (_, b)| a.curve.cmp(&b.curve).then(a.range[0].total_cmp(&b.range[0])));
    let mut joins = Vec::new();
    for pair in along.windows(2) {
        let [(i, a), (j, b)] = pair else { continue };
        if a.curve != b.curve {
            continue;
        }
        if let Some(alike) = point(a, a.range[1]).and_then(|p| alike(a.face, b.face, p)) {
            joins.push(Join { parts: [*i, *j], turned: !alike });
        }
    }
    // the curves' own ends: the part, whether it is its start, and where
    let mut ends: Vec<(usize, &Part, bool, Vec3)> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let Some((_, range)) = curves.get(p.curve) else { continue };
        for (start, t, end) in [(true, p.range[0], range[0]), (false, p.range[1], range[1])] {
            if t == end {
                ends.extend(point(p, t).map(|at| (i, p, start, at)));
            }
        }
    }
    for (i, a, start, at) in &ends {
        let met = ends.iter().filter(|(_, b, ..)| b.curve != a.curve).map(|e| (e, e.3.dist(*at))).filter(|(_, d)| *d <= reading);
        let Some(((j, b, other, _), _)) = met.min_by(|(_, c), (_, d)| c.total_cmp(d)) else { continue };
        if let Some(alike) = alike(a.face, b.face, *at) {
            joins.push(Join { parts: [*i, *j], turned: alike == (start == other) });
        }
    }
    joins
}

/// The point of `curve` over `range` nearest to `toward` (the kernel's closest point); none where the
/// curve does not evaluate.
fn nearest_to(curve: &brep::Curve, range: [f64; 2], toward: Vec3, size: f64) -> Result<Option<solidcore_ops::curve::CurvePoint>> {
    match solidcore_ops::curve::closest_point_over(curve, range, toward.into(), size * 1e-9) {
        Ok(p) => Ok(p),
        Err(e) if crate::body::ops_stopped(&e) => Err(refused(e)),
        Err(_) => Ok(None),
    }
}

/// How far `toward` is from `curve` over `range` ([`nearest_to`]).
fn distance_to(curve: &brep::Curve, range: [f64; 2], toward: Vec3, size: f64) -> Result<Option<f64>> {
    Ok(nearest_to(curve, range, toward, size)?.map(|p| p.distance))
}

/// The side of a curve on the face `toward` lies on: an offset by a small step to the left, and
/// whether its nearest point to `toward` is nearer than the curve's (each the kernel's closest
/// point). A point within `on` (the face's own tolerance) of the curve lies on it; the step is
/// less than the point's distance, so a point near the curve still has its side.
///
/// A curve that slants from one side of the surface to another leaves it at one end on either side
/// ((4, 0) to (3, 2) on a surface 4 x 2: below y = 0 to the left, past x = 4 to the right), and then
/// neither step can be made of the whole of it. The side is then told by the curve with its ends
/// pulled halfway to its point nearest `toward`, the foot. That can be an end, past which `toward`
/// lies along the curve more than beside it, so there it is how far `toward` is from the foot the
/// way the step goes that counts, not the two distances.
fn curve_side(curve: &brep::Curve, range: [f64; 2], sheet: &brep::Brep, toward: Vec3, distance: f64, size: f64, on: f64) -> Result<CurveSide> {
    let on_curve = || KernelError::Invalid("offset curve: the side point lies on the curve; pick a point on the side to offset to".into());
    let foot = nearest_to(curve, range, toward, size)?.ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
    let here = foot.distance;
    if here <= on {
        return Err(on_curve());
    }
    let step = side_step(size, distance).min(0.5 * here);
    let nearer_by = |offset: &brep::Curve, r: [f64; 2]| Ok(distance_to(offset, r, toward, size)?.map(|there| here - there));
    let mut told = side_over(curve, range, sheet, step, nearer_by, step * 1e-3)?;
    if matches!(told, Told::NotMade) {
        let [a, b] = range;
        let at = foot.parameter.clamp(a.min(b), a.max(b));
        let beside = |offset: &brep::Curve, r: [f64; 2]| {
            let Some(there) = nearest_to(offset, r, foot.point.into(), size)? else { return Ok(None) };
            let way = cad_geom::vector::direction_between(foot.point, there.point);
            Ok(way.map(|way| cad_geom::vector::distance_along(toward.into(), foot.point, way)))
        };
        told = side_over(curve, [a.midpoint(at), b.midpoint(at)], sheet, step, beside, on.max(step * 1e-3))?;
    }
    match told {
        Told::Side(side) => Ok(side),
        Told::Neither => Err(on_curve()),
        Told::NotMade => Err(KernelError::Invalid(
            "offset curve: the side of the curve the point is on can't be told: no small offset of the curve can be made on either side".into(),
        )),
    }
}

/// What small offsets of a curve say of the side of it a point is on ([`side_over`]).
enum Told {
    Side(CurveSide),
    /// The point is on neither side of the curve.
    Neither,
    /// The offset can be made to neither side.
    NotMade,
}

/// The side of `curve` over `range` a point is on, told by the first of its offsets by `step` to the
/// left and to the right that can be made ([`curve_side`]): `toward` says how far the point is to an
/// offset's side of the curve, less than nothing on the other side, and `least` is the least that
/// tells.
fn side_over(
    curve: &brep::Curve,
    range: [f64; 2],
    sheet: &brep::Brep,
    step: f64,
    toward: impl Fn(&brep::Curve, [f64; 2]) -> Result<Option<f64>>,
    least: f64,
) -> Result<Told> {
    for (probe, [nearer, farther]) in
        [(OffsetSide::Left, [CurveSide::Left, CurveSide::Right]), (OffsetSide::Right, [CurveSide::Right, CurveSide::Left])]
    {
        let o = match solidcore_ops::curve::offset_on_surface_over(curve, range, sheet, step, probe, step * 1e-2) {
            Ok(o) => o,
            // a stop is passed on, here and from the closest points
            Err(e) if crate::body::ops_stopped(&e) => return Err(refused(e)),
            Err(_) => continue,
        };
        let Some(r) = curve_range(&o.curve) else { continue };
        let Some(by) = toward(&o.curve, r)? else { continue };
        if by.abs() <= least {
            return Ok(Told::Neither);
        }
        return Ok(Told::Side(if by > 0.0 { nearer } else { farther }));
    }
    Ok(Told::NotMade)
}

/// A record curve's own parameter range: a line's [0, 1], a spline's knots'.
fn curve_range(c: &brep::Curve) -> Option<[f64; 2]> {
    match c {
        brep::Curve::Line { .. } => Some([0.0, 1.0]),
        brep::Curve::Spline { knots, .. } | brep::Curve::RationalSpline { knots, .. } => Some([*knots.first()?, *knots.last()?]),
        _ => None,
    }
}

/// The faces whose own sheet ([`crate::surfaces::face_sheet`]) the kernel holds with the surface the
/// other way round than the body's: a face used against its surface's normal is turned over in a
/// sheet ([`solidcore_ops::backward_sheet_faces`]), and keeps its surface in a closed shell (a
/// pocket's wall, cut from a solid; the outside of a mirrored one).
/// `forward` is [`crate::surfaces::face_sides`] of `r`.
fn turned_alone(r: &brep::Brep, forward: &[bool]) -> BTreeSet<usize> {
    let in_a_sheet = solidcore_ops::backward_sheet_faces(r);
    let backward = forward.iter().enumerate().filter(|(_, forward)| !**forward);
    backward.map(|(f, _)| f).filter(|&f| !in_a_sheet.iter().any(|&s| s as usize == f)).collect()
}

/// Which votes on an edge's side [`OnFace::edge_side`] counts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Vote {
    /// A side whose offset can't be made has none.
    AsMade,
    /// Only over a range where the offsets on both sides can be made, where there is one: an
    /// offset that runs off the surface says nothing of the side the face is on.
    WhereBothStay,
}

/// The face's trims, read for points on it.
struct OnFace<'a> {
    trims: &'a FaceTrims<'a>,
    /// How far from the surface a point may lie and still be on it (mm).
    accept: f64,
    /// The (u, v) widths of the boundary's tolerance.
    eps: [f64; 2],
    /// The one-face sheet its offset alone is made on, once asked ([`Self::sheet`]).
    sheet: OnceCell<Body>,
    /// Whether the body uses the face along its surface's own normal.
    forward: bool,
    /// Whether the face's own sheet has its surface the other way round ([`turned_alone`]).
    turned: bool,
    /// [`Region::on_surface_of`] this face, once asked.
    same: OnceCell<Vec<usize>>,
    /// The face's box ([`Body::face_boxes`]) and how far past it a point is still asked of the
    /// surface, a hundredth of the body's size: the trims read a millionth of the size past the face,
    /// told in (u, v) at its middle, which is more in mm where the surface is stretched. None for a
    /// face alone, whose surface is asked for every point.
    bounds: Option<(Aabb3, f64)>,
}

impl<'a> OnFace<'a> {
    /// The face of `trims`, of a body of `size`, read alone.
    fn alone(trims: &'a FaceTrims<'a>, size: f64) -> Self {
        let (accept, eps) = (size * 1e-6 + 1e-6, trims.widths(size * 1e-6 + 1e-7));
        Self { trims, accept, eps, sheet: OnceCell::new(), forward: true, turned: false, same: OnceCell::new(), bounds: None }
    }

    /// The face, `face` of `body`, as a one-face sheet ([`crate::surfaces::face_sheet`]), made once.
    fn sheet(&self, body: &Body, face: usize) -> Result<&Body> {
        if let Some(sheet) = self.sheet.get() {
            return Ok(sheet);
        }
        let sheet = crate::surfaces::face_sheet(body, face)?;
        Ok(self.sheet.get_or_init(|| sheet))
    }

    /// The side of an edge the face is on: the side whose offset by a small `step` along the
    /// whole edge lies in the face at more of [`SIDE_VOTES`] points spread along it inside its
    /// ends (the loop's guess on a tie), so a narrow place on the edge (a notch near it) does not
    /// decide; the boundary cut then keeps the parts where the offset fits.
    fn edge_side(&self, s: &Source, sheet: &brep::Brep, step: f64, count: Vote) -> Result<OffsetSide> {
        let other = other_side(s.side);
        // none where the offset can't be made
        let votes = |side: OffsetSide, range: [f64; 2]| -> Result<Option<usize>> {
            let o = match solidcore_ops::curve::offset_on_surface_over(&s.curve, range, sheet, step, side, step * 1e-2) {
                Ok(o) => o,
                Err(e) if crate::body::ops_stopped(&e) => return Err(refused(e)),
                Err(_) => return Ok(None),
            };
            let (Some([lo, hi]), Ok(e)) = (curve_range(&o.curve), ExactCurve::read(&o.curve)) else { return Ok(None) };
            Ok(Some((1..SIDE_VOTES).filter(|&k| e.point(lo + (hi - lo) * k as f64 / SIDE_VOTES as f64).is_some_and(|p| self.inside(p))).count()))
        };
        let told = |(guess, against): (Option<usize>, Option<usize>)| {
            let (guess, against) = (guess.unwrap_or(0), against.unwrap_or(0));
            (guess > 0 || against > 0).then_some(if against > guess { other } else { s.side })
        };
        // The whole edge; where its offset leaves the surface on both sides, its middle half.
        let [a, b] = s.range;
        let mut passed = Vec::new();
        for range in [s.range, [a + 0.25 * (b - a), b - 0.25 * (b - a)]] {
            let counted = (votes(s.side, range)?, votes(other, range)?);
            if count == Vote::WhereBothStay && (counted.0.is_none() || counted.1.is_none()) {
                passed.push(counted);
            } else if let Some(side) = told(counted) {
                return Ok(side);
            }
        }
        // over neither range could both be made
        let side = passed.into_iter().find_map(told);
        side.ok_or_else(|| KernelError::Invalid("offset curve: the face lies on neither side of the edge".into()))
    }

    fn inside(&self, p: Vec3) -> bool {
        self.inside_near(p, 0.0)
    }

    /// [`Self::inside`] for a point that may lie off the surface by `near` too (an offset fitted
    /// within that tolerance).
    fn inside_near(&self, p: Vec3, near: f64) -> bool {
        let reach = self.accept.max(near);
        if self.bounds.as_ref().is_some_and(|(b, room)| b.distance_to(p) > reach + room) {
            return false;
        }
        self.trims.uv_of(p, reach).is_some_and(|uv| self.trims.contains(uv, self.eps))
    }

    /// Whether `p`, off the surface by up to `near` or the face's own reading, lies on the face
    /// itself, within `mm` along it, and not only within a reading past its boundary.
    fn squarely(&self, p: Vec3, near: f64, mm: f64) -> bool {
        self.trims.uv_of(p, self.accept.max(near)).is_some_and(|uv| self.trims.holds_foot(uv, p, mm))
    }
}

/// How far off a face's surface a point may lie and still be read as on it, past the face's own
/// `accept` (a millionth of the body's size). For an offset along a face `alone`, nothing more,
/// which is main's reading exactly, so a face with no smooth neighbour gives main's offset. On a
/// smooth region, and for an offset measured in a straight line on any face, the offset's
/// `tolerance`: the fit lies off the face by up to that between its stations, and a leg of a
/// geodesic across the faces, or an offset curve's own wire read back as a source, is fitted within
/// it. Capped at a thousandth of the body's `size`, the face's step for reading sides, so a large
/// tolerance (1 mm, say) does not read a curve that misses the face by that much as on it.
fn on_face_reading(alone: bool, measure: OffsetMeasure, tolerance: f64, size: f64) -> f64 {
    if alone && measure == OffsetMeasure::Surface { 0.0 } else { tolerance.min(size * 1e-3) }
}

/// Refused unless the curve lies on one of the region's faces at every sample
/// ([`Region::holds_any`]: on a smooth region, or measured in a straight line, off its surface by up
/// to the capped tolerance too, as a fitted curve, an offset curve's own, lies within its tolerance
/// of it).
fn check_on_faces(region: &Region<'_>, curve: &brep::Curve, [a, b]: [f64; 2]) -> Result<()> {
    let c = ExactCurve::read(curve).map_err(|e| KernelError::Invalid(format!("offset curve: {e}")))?;
    if !(a.is_finite() && b.is_finite() && b > a) {
        return Err(KernelError::Invalid("offset curve: the curve's interval is empty".into()));
    }
    for k in 0..=SAMPLES {
        let p = c.point(sample([a, b], k)).ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
        if !region.holds_any(p) {
            return Err(KernelError::Invalid(format!("offset curve: the curve is not on the face (at {:.4}, {:.4}, {:.4})", p.x, p.y, p.z)));
        }
    }
    Ok(())
}

/// The parameter of sample `k` of [`SAMPLES`] of a curve over `[a, b]`.
fn sample([a, b]: [f64; 2], k: usize) -> f64 {
    if k >= SAMPLES { b } else { a + (b - a) * k as f64 / SAMPLES as f64 }
}

/// The parameters [`cut`] reads a curve at over `range`.
fn samples(range: [f64; 2]) -> impl Iterator<Item = f64> {
    (0..=SAMPLES).map(move |k| sample(range, k))
}

/// The parts of `curve` over `[a, b]` inside the faces, each cut where it crosses their boundary
/// (the kernel's `face_crossing` between samples), and whether anything was cut off. `inside` gives
/// the test of a point of the curve whose parameter is in the span given.
fn cut<T: Fn(Vec3) -> bool>(inside: &impl Fn([f64; 2]) -> T, curve: &brep::Curve, [a, b]: [f64; 2]) -> Result<(Vec<[f64; 2]>, bool)> {
    let c = ExactCurve::read(curve).map_err(|e| KernelError::Failed(format!("offset curve: {e}")))?;
    let at = |k: usize| sample([a, b], k);
    let valid: Vec<bool> = samples([a, b]).map(|t| c.point(t).is_some_and(inside([t; 2]))).collect();
    let edge = |out: f64, inn: f64| c.face_crossing(out, inn, &inside([out.min(inn), out.max(inn)]));
    let mut pieces = Vec::new();
    let mut k = 0;
    while k <= SAMPLES {
        if !valid.get(k).copied().unwrap_or(false) {
            k += 1;
            continue;
        }
        let start = k;
        while valid.get(k + 1).copied().unwrap_or(false) {
            k += 1;
        }
        let lo = if start == 0 { a } else { edge(at(start - 1), at(start)) };
        let hi = if k == SAMPLES { b } else { edge(at(k + 1), at(k)) };
        if hi > lo {
            pieces.push([lo, hi]);
        }
        k += 1;
    }
    Ok((pieces, valid.iter().any(|v| !v)))
}

#[cfg(test)]
mod region_tests {
    use super::*;
    use solidcore_record::{Plane, Seg2, Vec2};

    /// Two lines 3 and 4 long one after the other are from 0 to 3 and 3 to 7 of 7, the middle half of
    /// the second from 4 to 6. With one among them that the kernel can't measure (over a range
    /// the wrong way round), no place is made up from the parameter for any of them.
    #[test]
    fn a_source_that_cant_be_measured_says_no_place_along_it() {
        let line = |x: f64, long: f64| (brep::Curve::Line { start: [x, 0.0, 0.0], end: [x + long, 0.0, 0.0] }, [0.0, 1.0]);
        let two = [line(0.0, 3.0), line(3.0, 4.0)];
        let along = Along::curves(&two).unwrap();
        assert_eq!(along[0].span(&two[0].0, 0.0, 1.0).unwrap(), Some([0.0, 3.0, 7.0]));
        let [from, to, whole] = along[1].span(&two[1].0, 0.25, 0.75).unwrap().unwrap();
        assert!((from - 4.0).abs() < 1e-9 && (to - 6.0).abs() < 1e-9 && whole == 7.0, "{from} {to} {whole}");
        let with_none = [line(0.0, 3.0), (line(3.0, 4.0).0, [1.0, 0.0])];
        for (along, (curve, _)) in Along::curves(&with_none).unwrap().iter().zip(&with_none) {
            assert_eq!(along.span(curve, 0.25, 0.75).unwrap(), None);
        }
    }

    /// The parts of a curve's runs on a face past those another face has: cut at both ends of one
    /// taken inside a run, at one end where it overlaps the run's end, nothing of a run it covers,
    /// and a run it does not meet as it is.
    #[test]
    fn runs_without_those_taken_are_what_is_left_of_them() {
        assert_eq!(without(&[[0.0, 1.0]], &[]), [[0.0, 1.0]]);
        assert_eq!(without(&[[0.0, 1.0]], &[[0.25, 0.5]]), [[0.0, 0.25], [0.5, 1.0]]);
        assert_eq!(without(&[[0.0, 0.5], [0.75, 1.0]], &[[0.25, 0.75]]), [[0.0, 0.25], [0.75, 1.0]]);
        assert_eq!(without(&[[0.0, 1.0]], &[[0.5, 1.0], [0.0, 0.5]]), [[0.0; 2]; 0]);
        assert_eq!(without(&[[0.5, 1.0]], &[[0.0, 0.25]]), [[0.5, 1.0]]);
    }

    /// The plane y = 0 (x in [0, 20], z in [0, 10]) extruded 10 up from the line (0, 0)-(20, 0),
    /// whose size (its box's diagonal) is √(20² + 10²) = 22.36. A leg's sample is fitted within the
    /// offset's tolerance of its face, so a smooth region holds a point 1e-3 off the plane at the
    /// tolerance 1e-2 (the default's order), past the face's own 1e-6-of-its-size reading (about
    /// 2.2e-5 here); at the tolerance 1e-4 it does not. At the tolerance 1 the reading is capped at
    /// a thousandth of the size, 0.0224: the point 1e-3 off is held and one 1 mm off is not. For an
    /// offset along it a face alone reads as main did, the face's own 2.2e-5 at any tolerance; for one
    /// in a straight line it reads as a smooth region does.
    #[test]
    fn a_region_holds_a_point_off_its_face_within_the_offsets_capped_tolerance() {
        let body = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }]], 0.0, 10.0).unwrap();
        let size = body.size().max(1e-9);
        assert!((size - 500f64.sqrt()).abs() < 1e-9, "{size}");
        let trims = FaceTrims::new(&body, 0).unwrap();
        let ons = [OnFace::alone(&trims, size)];
        let (surface, straight) = (OffsetMeasure::Surface, OffsetMeasure::Straight);
        let region = |alone: bool, measure: OffsetMeasure, tolerance: f64| Region {
            body: &body,
            faces: vec![0],
            on: &ons,
            joined: None,
            near: on_face_reading(alone, measure, tolerance, size),
            measure,
        };
        let off = Vec3::new(10.0, 1e-3, 5.0);
        let miss = Vec3::new(10.0, 1.0, 5.0);
        assert!(!ons[0].inside(off));
        for (alone, measure) in [(false, surface), (false, straight), (true, straight)] {
            assert!(region(alone, measure, 1e-2).holds(0, off));
            assert!(!region(alone, measure, 1e-4).holds(0, off));
            assert!((on_face_reading(alone, measure, 1.0, size) - size * 1e-3).abs() < 1e-15);
            assert!(region(alone, measure, 1.0).holds(0, off));
            assert!(!region(alone, measure, 1.0).holds(0, miss));
            assert!(!region(alone, measure, 1.0).holds_any(miss));
        }
        // along a face alone: main's reading at any tolerance
        for tolerance in [1e-4, 1e-2, 1.0] {
            assert_eq!(on_face_reading(true, surface, tolerance, size), 0.0);
            assert!(!region(true, surface, tolerance).holds(0, off));
            assert!(region(true, surface, tolerance).holds(0, Vec3::new(10.0, 0.0, 5.0)));
        }
        // outside the trims at any tolerance
        assert!(!region(false, surface, 1e-2).holds(0, Vec3::new(25.0, 0.0, 5.0)));
    }
}
