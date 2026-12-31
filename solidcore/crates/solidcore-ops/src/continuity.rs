//! The edge-continuity check and curvature combs: which stations along which edges, the
//! tolerances the kernel's measures are compared with, and the verdict per seam.
//!
//! The recipe only: every number is the kernel's ([`solidcore::query::continuity`]), on record
//! order, compared with the caller's tolerances; ops chooses none. A seam's
//! [`SeamReport::order_at_stations`] holds at the stations measured, not between them: it is the
//! highest order whose test, and every lower one's, its worst station passes. The one verdict
//! that holds along the whole edge is [`SeamReport::g1_all_along`], the kernel's proved
//! tangency test (`solidcore::query::tangent_edge::tangent_all_along`) at the caller's angle.
//!
//! Separate sheets ([`sheet_seams`]): where two sheets' boundary edges run together within the
//! caller's zone is the kernel's ([`solidcore::curve::proximity::Overlap`], the run proved
//! both ways), and each seam is measured by the same kernel measure over that run
//! ([`solidcore::query::continuity::continuity_between`]), each face in its own body and from its
//! own edge, so that the gap is the one between the sheets. Ops only
//! picks the pairs of boundary edges, and the side of the second sheet that agrees with the
//! first across the seam (the side sewing would orient it to: the two edge uses running
//! opposite ways along the run, in the sense the kernel's run reports).
//!
//! What a seam leaves over of its two edges is open ([`OpenPiece`]): the parts of an edge no seam
//! covers, each with its length. Of two edges that lean from each other and end side by side, one
//! goes on past the seam, though not past the other's end; that length is the kernel's
//! ([`solidcore::query::continuity::beside_run_ends`]) and is not open. An edge that meets no
//! other sheet at all, whether the sheets' outline or farther off than the zone, is only named
//! where the caller asked for that edge, and counted where not.

use solidcore::curve::proximity::{Overlap, Reach, Run};
use solidcore::geom::object::Shape;
use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore::query::api_queries::face_closest_point_in_shape;
use solidcore::query::brep::{BrepQuery, LiveBrepObjects};
use solidcore::query::continuity::{
    beside_run_ends, closed_seam_along, continuity_along, continuity_between, edge_comb, edge_part,
    iso_comb, lies_beside, ContinuityStation, CurvatureAt,
};
use solidcore::query::tangent_edge::{tangent_all_along, Tangency};
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::face::p2 as face_p2;
use solidcore::topology::{edge, Brep, BrepId, EdgeId, FaceId, FaceuseId};
use solidcore::Vec3;

use crate::body::Body;
use crate::measure::outer_faceuse;
use crate::order::{self, Order};
use crate::session::{answer, read_body, run_on, with_body};
use crate::{Error, Result};

/// Fewest and most stations along one edge: three are its two ends and its middle.
pub const MIN_STATIONS: usize = 3;
/// The most stations along one edge.
pub const MAX_STATIONS: usize = 257;
/// Fewest teeth of a comb.
pub const MIN_COMB_TEETH: usize = 2;
/// Most teeth of a comb.
pub const MAX_COMB_TEETH: usize = 2000;

/// What counts as continuous across a seam: the caller's (ops has no defaults of its own).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContinuityTolerances {
    /// Largest gap between the faces that still counts as coincident (G0), mm.
    pub gap_mm: f64,
    /// Largest angle between the faces' normals that still counts as tangent (G1), radians.
    pub angle_rad: f64,
    /// Largest curvature jump that still counts as curvature continuous (G2), 1/mm.
    pub curvature_per_mm: f64,
    /// Largest jump of the curvature's change across the seam that still counts as G3, 1/mm².
    pub curvature_change_per_mm2: f64,
    /// Largest jump of that change's rate that still counts as G4, 1/mm³.
    pub curvature_change_rate_per_mm3: f64,
}

impl ContinuityTolerances {
    /// The tolerances in order G0 to G4.
    fn by_order(&self) -> [f64; 5] {
        [
            self.gap_mm,
            self.angle_rad,
            self.curvature_per_mm,
            self.curvature_change_per_mm2,
            self.curvature_change_rate_per_mm3,
        ]
    }
}

/// One station of a seam: how far along the edge, where, and the five measures there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeamStation {
    /// 0 at the edge's start, 1 at its end (of its curve's parameter).
    pub edge_fraction: f64,
    /// The edge curve's point.
    pub point: [f64; 3],
    /// G0: the gap between the faces, mm.
    pub gap_mm: f64,
    /// G1: the angle between their outward normals, radians.
    pub normal_angle_rad: f64,
    /// The same angle in degrees, for display.
    pub normal_angle_deg: f64,
    /// G2: the curvature jump across the edge, 1/mm.
    pub curvature_jump_per_mm: f64,
    /// G3: the jump of the curvature's arc-length derivative, 1/mm².
    pub curvature_change_jump_per_mm2: f64,
    /// G4: the jump of its second derivative, 1/mm³.
    pub curvature_change_rate_jump_per_mm3: f64,
}

impl SeamStation {
    /// The five measures in order G0 to G4.
    fn by_order(&self) -> [f64; 5] {
        [
            self.gap_mm,
            self.normal_angle_rad,
            self.curvature_jump_per_mm,
            self.curvature_change_jump_per_mm2,
            self.curvature_change_rate_jump_per_mm3,
        ]
    }
}

/// One edge's report.
#[derive(Clone, Debug, PartialEq)]
pub struct SeamReport {
    /// The edge, by its index in the record.
    pub edge: usize,
    /// The stations that measured, in order along the edge.
    pub stations: Vec<SeamStation>,
    /// For each order G0 to G4, the index in `stations` of the station with the largest value.
    pub worst: [usize; 5],
    /// The highest order (0 to 4) whose measure, and every lower one's, is within its
    /// tolerance at every station measured; `None`: not even G0 there. It says nothing of the
    /// edge between the stations.
    pub order_at_stations: Option<usize>,
    /// Whether the faces meet within the caller's angle all along the edge, proved by the
    /// kernel ([`G1AllAlong`]).
    pub g1_all_along: G1AllAlong,
}

/// The kernel's proved answer to whether a seam is G1 all along it, at the caller's angle.
#[derive(Clone, Debug, PartialEq)]
pub enum G1AllAlong {
    /// The faces' normals are within the angle everywhere along the edge.
    Tangent,
    /// They part by more than the angle somewhere along it.
    NotTangent,
    /// A piece of the edge the kernel's bound cannot place on either side of the angle.
    Undecided,
    /// The kernel does not decide this edge: why.
    NotDecided(String),
}

/// The continuity report of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct ContinuityReport {
    /// The seams measured, in record order.
    pub seams: Vec<SeamReport>,
    /// Edges asked for (or, for all, two-sided edges) of which no station measured.
    pub unmeasured: Vec<usize>,
}

/// A tooth of a curvature comb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombTooth {
    /// Where the tooth stands.
    pub at: [f64; 3],
    /// The curvature vector there, 1/mm: towards the centre of curvature, its length the
    /// curvature (along an iso line: the normal curvature, along the surface normal).
    pub curvature: [f64; 3],
}

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The kernel's tooth as ops gives it.
pub(crate) fn tooth(c: CurvatureAt) -> CombTooth {
    CombTooth {
        at: array(c.point),
        curvature: array(c.curvature),
    }
}

/// The two faces edge `e` bounds, each once; `None` for an edge that is not a seam between
/// two faces (an open boundary, or a periodic face's own seam).
fn two_faces(b: &Brep, e: EdgeId) -> solidcore::Result<Option<[FaceId; 2]>> {
    let mut fs = edge::faces(b, e, None)?;
    fs.sort();
    fs.dedup();
    Ok(match fs.as_slice() {
        &[x, y] => Some([x, y]),
        _ => None,
    })
}

/// The highest order (0 to 4) whose value in `worst`, and every lower one's, is within its
/// tolerance; `None`: not even G0. A value that is not a number is within none.
#[must_use]
pub fn highest_met(worst: [f64; 5], tolerances: [f64; 5]) -> Option<usize> {
    let met = worst
        .iter()
        .zip(tolerances)
        .take_while(|(w, t)| **w <= *t)
        .count();
    met.checked_sub(1)
}

/// One seam: `stations` measures along edge `e` between the outward uses of its faces.
fn seam(
    k: &solidcore::Kernel,
    b: &Brep,
    (record_edge, e, faces): (usize, EdgeId, [FaceId; 2]),
    stations: usize,
    tolerances: [f64; 5],
    g1_all_along: G1AllAlong,
) -> solidcore::Result<Result<Option<SeamReport>>> {
    let mut uses = Vec::with_capacity(2);
    for f in faces {
        match outer_faceuse(b, f)? {
            Ok(fu) => uses.push(fu),
            Err(e) => return Ok(Err(e)),
        }
    }
    let (Some(&a), Some(&c)) = (uses.first(), uses.get(1)) else {
        return Ok(Err(Error::Exception));
    };
    let measured = continuity_along(k, b, e, [a, c], stations)?;
    Ok(Ok(report(record_edge, measured, tolerances, g1_all_along)))
}

/// The report of a seam from the kernel's stations along it, judged against `tolerances`;
/// `None` where no station measured.
fn report(
    record_edge: usize,
    measured: Vec<ContinuityStation>,
    tolerances: [f64; 5],
    g1_all_along: G1AllAlong,
) -> Option<SeamReport> {
    let out: Vec<SeamStation> = measured
        .into_iter()
        .map(|st| {
            let [jump, change, rate] = st.measure.jumps;
            SeamStation {
                edge_fraction: st.edge_fraction,
                point: array(st.measure.point),
                gap_mm: st.measure.gap,
                normal_angle_rad: st.measure.normal_angle,
                normal_angle_deg: st.normal_angle_deg,
                curvature_jump_per_mm: jump,
                curvature_change_jump_per_mm2: change,
                curvature_change_rate_jump_per_mm3: rate,
            }
        })
        .collect();
    if out.is_empty() {
        return None;
    }
    let mut worst = [0_usize; 5];
    let mut worst_values = [f64::INFINITY; 5];
    for (o, (w, v)) in worst.iter_mut().zip(worst_values.iter_mut()).enumerate() {
        let mut best: Option<(usize, f64)> = None;
        for (i, s) in out.iter().enumerate() {
            let x = s.by_order().get(o).copied().unwrap_or(f64::NAN);
            let worse = match best {
                None => true,
                Some((_, b)) if b.is_nan() => false,
                Some((_, b)) => x.is_nan() || x > b,
            };
            if worse {
                best = Some((i, x));
            }
        }
        if let Some((i, x)) = best {
            *w = i;
            *v = x;
        }
    }
    Some(SeamReport {
        edge: record_edge,
        order_at_stations: highest_met(worst_values, tolerances),
        g1_all_along,
        worst,
        stations: out,
    })
}

/// The seam of a closed face's surface `surface` (clamped, closed in `closes`), which no pair of
/// face uses reaches: `stations` measures along it between the surface's two halves (the
/// kernel's [`closed_seam_along`]), judged against `tolerances` as [`Body::continuity_report`]
/// judges an edge between two faces and reported as record edge `edge`; `None` where no station
/// measured. Its G1 verdict is [`G1AllAlong::NotDecided`]: the kernel proves edges between face
/// uses only.
///
/// # Errors
/// [`Error::Argument`] for a station count outside [`MIN_STATIONS`]..=[`MAX_STATIONS`] or a
/// tolerance that is negative or not finite; the kernel's error.
pub(crate) fn closed_seam_report(
    surface: &solidcore::nurbs::srf_basic::Surface,
    closes: solidcore::nurbs::srf_basic::Direction,
    edge: usize,
    stations: usize,
    tolerances: ContinuityTolerances,
) -> Result<Option<SeamReport>> {
    let tol = tolerances.by_order();
    if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations)
        || !tol.iter().all(|t| t.is_finite() && *t >= 0.0)
    {
        return Err(Error::Argument);
    }
    let measured = run_on("continuity::closed_seam", &[], |k| {
        closed_seam_along(k, surface, closes, stations).map(Ok::<_, Error>)
    })??;
    Ok(report(
        edge,
        measured,
        tol,
        G1AllAlong::NotDecided("a face's own seam".into()),
    ))
}

impl Body {
    /// The edge-continuity check: `stations` stations at even steps of each edge curve's
    /// parameter, the ends included, on the record edges `edges` (empty: every edge that is a
    /// seam between two faces), each measured by the kernel (gap, normal angle, and the jumps
    /// of curvature, its change and that change's rate) between the faces' outward uses, and
    /// judged against the caller's `tolerances` at those stations only; with each seam, the
    /// kernel's proved verdict on G1 all along it at `tolerances.angle_rad`.
    ///
    /// # Errors
    /// [`Error::Argument`] for a station count outside [`MIN_STATIONS`]..=[`MAX_STATIONS`], a
    /// tolerance that is negative or not finite, an index past the edges, or an edge asked for
    /// that is not a seam between two faces; [`Error::Unsupported`] for a face with material on
    /// both sides; the kernel's error.
    pub fn continuity_report(
        &self,
        order: &Order,
        edges: &[usize],
        stations: usize,
        tolerances: ContinuityTolerances,
    ) -> Result<ContinuityReport> {
        let tol = tolerances.by_order();
        if !(MIN_STATIONS..=MAX_STATIONS).contains(&stations)
            || !tol.iter().all(|t| t.is_finite() && *t >= 0.0)
        {
            return Err(Error::Argument);
        }
        let all = edges.is_empty();
        let mut picked: Vec<(usize, EdgeId)> = Vec::new();
        if all {
            for (i, &e) in order.edges.iter().enumerate() {
                picked.push((i, e));
            }
        } else {
            let mut sorted = edges.to_vec();
            sorted.sort_unstable();
            sorted.dedup();
            for i in sorted {
                picked.push((i, order::edge(order, i)?));
            }
        }
        with_body("continuity_report", self, |k, b| {
            let mut seams = Vec::new();
            let mut unmeasured = Vec::new();
            for &(i, e) in &picked {
                let Some(faces) = two_faces(b, e)? else {
                    if all {
                        continue;
                    }
                    return Ok(Err(Error::Argument));
                };
                let g1 = match tangent_all_along(k, b, e, tolerances.angle_rad) {
                    Ok(Some(Tangency::Tangent)) => G1AllAlong::Tangent,
                    Ok(Some(Tangency::NotTangent)) => G1AllAlong::NotTangent,
                    Ok(Some(Tangency::Undecided { .. })) => G1AllAlong::Undecided,
                    Ok(None) => G1AllAlong::NotDecided("not an edge between two face uses".into()),
                    Err(
                        err @ (solidcore::SolidError::Unsupported { .. }
                        | solidcore::SolidError::InvalidInput { .. }),
                    ) => G1AllAlong::NotDecided(err.to_string()),
                    Err(err) => return Err(err),
                };
                match seam(k, b, (i, e, faces), stations, tol, g1)? {
                    Ok(Some(s)) => seams.push(s),
                    Ok(None) => unmeasured.push(i),
                    Err(err) => return Ok(Err(err)),
                }
            }
            Ok(Ok(ContinuityReport { seams, unmeasured }))
        })?
    }

    /// The curvature comb of record edge `edge`: `teeth` teeth at even steps of its curve's
    /// parameter over the edge, the ends included (a closed edge's end is its start, once),
    /// each the kernel's curvature vector there. Stations where the curve has no tangent are
    /// left out.
    ///
    /// # Errors
    /// [`Error::Argument`] for a tooth count outside [`MIN_COMB_TEETH`]..=[`MAX_COMB_TEETH`] or
    /// an index past the edges; the kernel's error.
    pub fn edge_comb(&self, order: &Order, edge: usize, teeth: usize) -> Result<Vec<CombTooth>> {
        if !(MIN_COMB_TEETH..=MAX_COMB_TEETH).contains(&teeth) {
            return Err(Error::Argument);
        }
        let e = order::edge(order, edge)?;
        read_body("edge_comb", self, |k, b| {
            Ok(Ok(edge_comb(k, b, e, teeth)?
                .into_iter()
                .map(tooth)
                .collect()))
        })?
    }

    /// The curvature comb along an iso line of record face `face`: the line of its surface's
    /// `u` parameter (`along_u`) at `v = fixed`, or of `v` at `u = fixed`, over `span` of the
    /// running parameter; `teeth` teeth at even steps of it, the ends included, each the
    /// kernel's normal curvature along the line times the surface normal. Stations at a pole
    /// are left out.
    ///
    /// # Errors
    /// [`Error::Argument`] for a tooth count outside [`MIN_COMB_TEETH`]..=[`MAX_COMB_TEETH`], an
    /// index past the faces, or a parameter that is not finite; the kernel's error.
    pub fn iso_comb(
        &self,
        order: &Order,
        face: usize,
        along_u: bool,
        fixed: f64,
        span: [f64; 2],
        teeth: usize,
    ) -> Result<Vec<CombTooth>> {
        if !(MIN_COMB_TEETH..=MAX_COMB_TEETH).contains(&teeth) {
            return Err(Error::Argument);
        }
        let f = order::face(order, face)?;
        read_body("iso_comb", self, |k, b| {
            match iso_comb(k, b, f, along_u, fixed, span, teeth) {
                Ok(teeth) => Ok(Ok(teeth.into_iter().map(tooth).collect())),
                Err(solidcore::SolidError::InvalidInput { .. }) => Ok(Err(Error::Argument)),
                Err(e) => Err(e),
            }
        })?
    }
}

/// Two sheets' boundary edges that meet ([`SheetSeams`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetMeet {
    /// The two sheets, by their index in the list given, the first the lower.
    pub sheets: [usize; 2],
    /// Each sheet's edge, by its index in that sheet's record.
    pub edges: [usize; 2],
}

/// Where two sheets' boundary edges run along each other and no station could be measured
/// ([`SheetSeams::unmeasured`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnmeasuredSeam {
    /// The two sheets and their edges.
    pub meet: SheetMeet,
    /// The part of each edge the seam runs over, as [`SheetSeam::along`].
    pub along: [[f64; 2]; 2],
}

/// A part of a sheet's boundary edge no other sheet runs along ([`SheetSeams::open`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OpenPiece {
    /// The sheet, by its index in the list given.
    pub sheet: usize,
    /// Its edge, by its index in that sheet's record.
    pub edge: usize,
    /// The part: `[low, high]` fractions of its curve's parameter over the edge.
    pub along: [f64; 2],
    /// Its arc length, mm.
    pub length_mm: f64,
    /// Points of the edge at even steps over the part, its ends included: as many as a seam has
    /// stations.
    pub points: Vec<[f64; 3]>,
}

/// The seam where two separate sheets meet ([`sheet_seams`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetSeam {
    /// The two sheets, by their index in the list given, the first the lower.
    pub sheets: [usize; 2],
    /// Each sheet's edge along the seam, by its index in that sheet's record.
    pub edges: [usize; 2],
    /// The part of each edge the seam runs over: `[low, high]` fractions of its curve's
    /// parameter over the edge (0 at its start, 1 at its end), the first sheet's, then the
    /// second's.
    pub along: [[f64; 2]; 2],
    /// The arc length of the first sheet's edge over its part, mm.
    pub length_mm: f64,
    /// The seam measured along the first sheet's edge over its part (its
    /// [`SeamReport::edge`] is `edges[0]`, its stations' fractions of that edge), between the
    /// first sheet's upward face use and the second sheet's use that agrees with it across
    /// the seam. [`SeamReport::g1_all_along`] is [`G1AllAlong::NotDecided`]: the kernel's
    /// proof runs on one edge between two face uses.
    pub report: SeamReport,
}

/// Where separate sheets meet, and each seam's continuity ([`sheet_seams`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetSeams {
    /// The seams, in order of the sheets, then of the first sheet's edges, then the second's.
    pub seams: Vec<SheetSeam>,
    /// Pairs of edges whose ends meet within the zone but whose run the kernel does not prove
    /// within it: they may part between those ends.
    pub unproved: Vec<SheetMeet>,
    /// Seams of which no station measured: the edges run along each other, and nothing says how
    /// their faces meet there.
    pub unmeasured: Vec<UnmeasuredSeam>,
    /// What the seams leave over of their edges, in order of the sheets, their edges and along
    /// each edge: of every edge in `seams`, `unproved` or `unmeasured`, and of every edge the
    /// caller named, the parts neither a seam in `seams` nor one in `unmeasured` covers. A part
    /// that goes on past the end of the other edge by no more than the gap tolerance is not one: its length, less what of it still
    /// lies beside that end where the edges lean from each other
    /// ([`solidcore::query::continuity::beside_run_ends`]). How far apart the edges are does not
    /// count: a part shorter than that is open too.
    pub open: Vec<OpenPiece>,
    /// How many of the edges looked at run along no edge of another sheet within the zone and
    /// were not named by the caller: the sheets' outline, and edges farther off than the zone,
    /// not told apart and not reported edge by edge.
    pub alone: usize,
}

/// The relative accuracy of the lengths reported.
const LENGTH_ACCURACY: f64 = 1e-9;

/// One boundary edge while the seams are sought: its record index, the kernel edge, the upward
/// face use of its one face, and the box its curve stays in.
struct BoundaryEdge {
    index: usize,
    edge: EdgeId,
    upward: FaceuseId,
    reach: Reach,
    /// Whether the caller named it.
    named: bool,
    /// Whether another sheet's edge meets it at all.
    met: bool,
    /// The parts measured seams cover, each `[low, high]`, with how far past each end the edge
    /// still lies beside the other, mm.
    covered: Vec<([f64; 2], [f64; 2])>,
}

/// The kind of the [`Error::Declined`] that [`sheet_seams_along`] gives for more stations than its
/// caller allows.
pub const TOO_MANY_STATIONS: &str = "TooManyStations";

/// Takes `stations` from the `left` ones the caller allows; [`Error::Declined`]
/// ([`TOO_MANY_STATIONS`]) where fewer are left.
fn spend(left: &mut usize, stations: usize) -> Result<()> {
    *left = left.checked_sub(stations).ok_or_else(|| Error::Declined {
        kind: TOO_MANY_STATIONS,
        words: "the seams found take more stations than allowed".into(),
    })?;
    Ok(())
}

/// Why a seam between separate sheets has no proved verdict on G1 all along it.
const G1_ONE_EDGE: &str =
    "the proof of G1 all along runs on one edge between two face uses; separate sheets meet along two edges";

/// One sheet's boundary edges, each with the upward use of its one face: all of them, or those
/// `named` (record indices; [`Error::Argument`] for one that is not a boundary edge).
fn boundary(
    k: &solidcore::Kernel,
    b: &Brep,
    order: &Order,
    named: &[usize],
) -> solidcore::Result<Result<Vec<BoundaryEdge>>> {
    let mut out: Vec<BoundaryEdge> = Vec::new();
    for (index, &edge) in order.edges.iter().enumerate() {
        if !named.is_empty() && !named.contains(&index) {
            continue;
        }
        if !eu1::edge_is_lamina(b, edge)? {
            continue;
        }
        let [f] = edge::faces(b, edge, None)?[..] else {
            continue;
        };
        let Some(curve) = edge::curve(b, edge)? else {
            continue;
        };
        let reach = curve.reach(k, &edge::interval(b, edge)?)?;
        match outer_faceuse(b, f)? {
            Ok(upward) => out.push(BoundaryEdge {
                index,
                edge,
                upward,
                reach,
                named: !named.is_empty(),
                met: false,
                covered: Vec::new(),
            }),
            Err(err) => return Ok(Err(err)),
        }
    }
    let all_found = named.iter().all(|i| out.iter().any(|e| e.index == *i));
    Ok(if all_found {
        Ok(out)
    } else {
        Err(Error::Argument)
    })
}

/// Whether edge `e`'s use in face use `fu` runs along its curve's parameter; `None` for a use
/// of unknown orientation or no use of `e` in `fu`.
fn runs_forward(b: &Brep, e: EdgeId, fu: FaceuseId) -> solidcore::Result<Option<bool>> {
    for u in edge::edgeuses(b, e, None, None)? {
        if eu1::faceuse(b, u)? == Some(fu) {
            return Ok(match eu1::orientation(b, u)? {
                OrientType::Same => Some(true),
                OrientType::Opposite => Some(false),
                OrientType::Unknown => None,
            });
        }
    }
    Ok(None)
}

/// The continuity of the seams where separate `sheets` meet (each with its [`Order`]): every
/// pair of boundary edges (edges one face uses once) of two different sheets whose curves the
/// kernel proves run together within `zone_mm` over a run of positive length
/// ([`solidcore::curve::proximity::Overlap`]) is a seam over that run, measured as
/// [`Body::continuity_report`] measures a seam inside one body: `stations` stations at even
/// steps of the first sheet's edge over the run, the ends included, by the kernel
/// ([`solidcore::query::continuity::continuity_between`]: the gap is the distance between the two
/// sheets at their edges), judged against `tolerances`. The
/// second sheet's face is measured on the side that agrees with the first's upward side
/// across the seam, as sewing the two would orient it. What the seams leave over of their
/// edges is reported open. The sheets are unchanged.
///
/// # Errors
/// [`Error::Argument`] for fewer than two sheets, a sheet given twice, a zone not finite and
/// positive, a station count outside [`MIN_STATIONS`]..=[`MAX_STATIONS`] or a tolerance that is
/// negative or not finite; [`Error::Unsupported`] for a face with material on both sides;
/// [`Error::Internal`] for a sheet an earlier panic left unfinished; the kernel's error.
pub fn sheet_seams(
    sheets: &[(&Body, &Order)],
    zone_mm: f64,
    stations: usize,
    tolerances: ContinuityTolerances,
) -> Result<SheetSeams> {
    sheet_seams_along(sheets, &[], zone_mm, stations, usize::MAX, tolerances)
}

/// [`sheet_seams`] between the boundary edges the caller names: `edges` holds one list of record
/// indices per sheet, an empty list for all of that sheet's boundary edges (no lists at all: all
/// of every sheet's). A named edge that meets no other sheet is open over its whole length. No more
/// than `most_stations` are taken in all: `stations` for each seam, one edge having as many seams
/// as it meets edges, and for each open piece.
///
/// # Errors
/// As [`sheet_seams`]; [`Error::Argument`] for a number of lists other than none or one per sheet,
/// and for a named edge that is not a boundary edge of its sheet; [`Error::Declined`] of the kind
/// [`TOO_MANY_STATIONS`] past `most_stations`.
pub fn sheet_seams_along(
    sheets: &[(&Body, &Order)],
    edges: &[&[usize]],
    zone_mm: f64,
    stations: usize,
    most_stations: usize,
    tolerances: ContinuityTolerances,
) -> Result<SheetSeams> {
    let tol = tolerances.by_order();
    let twice = sheets
        .iter()
        .enumerate()
        .any(|(i, (a, _))| sheets.iter().skip(i + 1).any(|(b, _)| std::ptr::eq(*a, *b)));
    if sheets.len() < 2
        || twice
        || !(edges.is_empty() || edges.len() == sheets.len())
        || !(zone_mm.is_finite() && zone_mm > 0.0)
        || !(MIN_STATIONS..=MAX_STATIONS).contains(&stations)
        || !tol.iter().all(|t| t.is_finite() && *t >= 0.0)
    {
        return Err(Error::Argument);
    }
    if sheets.iter().any(|(b, _)| b.is_poisoned()) {
        return Err(Error::Internal(
            "continuity::sheet_seams: a sheet was left unfinished by an earlier panic".into(),
        ));
    }
    let inputs: Vec<(&'static str, &Body)> = sheets.iter().map(|(b, _)| ("sheet", *b)).collect();
    run_on("continuity::sheet_seams", &inputs, |k| {
        // each sheet once (refused above when given twice), read only, under the kernel's lock
        let guards: Vec<_> = sheets.iter().map(|(b, _)| b.lock()).collect();
        let mut found: Vec<Vec<BoundaryEdge>> = Vec::with_capacity(sheets.len());
        for (i, (g, (_, order))) in guards.iter().zip(sheets).enumerate() {
            match boundary(k, g, order, edges.get(i).copied().unwrap_or_default())? {
                Ok(e) => found.push(e),
                Err(err) => return Ok(Err(err)),
            }
        }
        let mut out = SheetSeams {
            seams: Vec::new(),
            unproved: Vec::new(),
            unmeasured: Vec::new(),
            open: Vec::new(),
            alone: 0,
        };
        let mut left = most_stations;
        for (i, ba) in guards.iter().enumerate() {
            for (j, bb) in guards.iter().enumerate().skip(i + 1) {
                let (Some(ea), Some(eb)) = pair_of(&mut found, i, j) else {
                    continue;
                };
                for a in ea.iter_mut() {
                    for b in eb.iter_mut() {
                        if !a.reach.may_meet(&b.reach, zone_mm) {
                            continue;
                        }
                        k.check_cancelled("continuity::sheet_seams")?;
                        let meet = SheetMeet {
                            sheets: [i, j],
                            edges: [a.index, b.index],
                        };
                        let pair = [(&**ba, &mut *a), (&**bb, &mut *b)];
                        let met = match meeting(k, pair, zone_mm, stations, &mut left)? {
                            Ok(met) => met,
                            Err(err) => return Ok(Err(err)),
                        };
                        match met {
                            Meeting::Apart => {}
                            Meeting::Unproved => out.unproved.push(meet),
                            Meeting::Along {
                                run,
                                beside,
                                length_mm,
                                stations,
                            } => {
                                a.covered.push((run.fractions[0], beside[0]));
                                b.covered.push((run.fractions[1], beside[1]));
                                let g1 = G1AllAlong::NotDecided(G1_ONE_EDGE.into());
                                let Some(report) = report(a.index, stations, tol, g1) else {
                                    out.unmeasured.push(UnmeasuredSeam {
                                        meet,
                                        along: run.fractions,
                                    });
                                    continue;
                                };
                                out.seams.push(SheetSeam {
                                    sheets: [i, j],
                                    edges: [a.index, b.index],
                                    along: run.fractions,
                                    length_mm,
                                    report,
                                });
                            }
                        }
                    }
                }
            }
        }
        for (sheet, (b, edges)) in guards.iter().zip(&found).enumerate() {
            for e in edges {
                if !(e.met || e.named) {
                    out.alone += 1;
                    continue;
                }
                let Some(curve) = edge::curve(b, e.edge)? else {
                    continue;
                };
                let interval = edge::interval(b, e.edge)?;
                for (along, beside) in left_over(&e.covered) {
                    let length = edge_part(k, curve, interval, along, 0, LENGTH_ACCURACY)?.length;
                    if lies_beside(length, beside, tolerances.gap_mm) {
                        continue;
                    }
                    if let Err(err) = spend(&mut left, stations) {
                        return Ok(Err(err));
                    }
                    let part = edge_part(k, curve, interval, along, stations, LENGTH_ACCURACY)?;
                    out.open.push(OpenPiece {
                        sheet,
                        edge: e.index,
                        along,
                        length_mm: part.length,
                        points: part.points.into_iter().map(array).collect(),
                    });
                }
            }
        }
        Ok(Ok(out))
    })?
}

/// The entries `i < j` of `all`, both to change.
fn pair_of<T>(all: &mut [T], i: usize, j: usize) -> (Option<&mut T>, Option<&mut T>) {
    let mut wanted = all
        .iter_mut()
        .enumerate()
        .filter(|(at, _)| *at == i || *at == j)
        .map(|(_, t)| t);
    (wanted.next(), wanted.next())
}

/// How two sheets' boundary edges meet ([`meeting`]).
enum Meeting {
    /// Not at all, or at a point.
    Apart,
    /// At both ends of a run the kernel does not prove within the zone.
    Unproved,
    /// Along a run.
    Along {
        run: Run,
        /// How far each edge still lies beside the other past the low and high end of its part
        /// ([`beside_run_ends`]).
        beside: [[f64; 2]; 2],
        /// The run's length along the first edge.
        length_mm: f64,
        /// The stations over it, those that could be measured: none where a face has no tangent
        /// plane or no derivatives all along it.
        stations: Vec<ContinuityStation>,
    },
}

/// How boundary edge `a` of one sheet meets `b` of another within `zone_mm`, measured at
/// `stations`, taken from the `left` ones the caller allows ([`spend`]). Marks both as met where
/// they do.
fn meeting(
    k: &solidcore::Kernel,
    [(ba, a), (bb, b)]: [(&Brep, &mut BoundaryEdge); 2],
    zone_mm: f64,
    stations: usize,
    left: &mut usize,
) -> solidcore::Result<Result<Meeting>> {
    let (Some(ca), Some(cb)) = (edge::curve(ba, a.edge)?, edge::curve(bb, b.edge)?) else {
        return Ok(Ok(Meeting::Apart));
    };
    let (va, vb) = (edge::interval(ba, a.edge)?, edge::interval(bb, b.edge)?);
    let overlap = ca.proved_overlap(k, &va, cb, &vb, zone_mm)?;
    if overlap == Overlap::Apart {
        return Ok(Ok(Meeting::Apart));
    }
    a.met = true;
    b.met = true;
    let Overlap::Proved(run) = overlap else {
        return Ok(Ok(Meeting::Unproved));
    };
    let beside = beside_run_ends(k, [(ca, va), (cb, vb)], &run, zone_mm, LENGTH_ACCURACY)?;
    let length_mm = edge_part(k, ca, va, run.fractions[0], 0, LENGTH_ACCURACY)?.length;
    let along = |run: Run, stations: Vec<ContinuityStation>| {
        Ok(Ok(Meeting::Along {
            run,
            beside,
            length_mm,
            stations,
        }))
    };
    let (Some(da), Some(db)) = (
        runs_forward(ba, a.edge, a.upward)?,
        runs_forward(bb, b.edge, b.upward)?,
    ) else {
        return along(run, Vec::new());
    };
    // agreeing sides run the seam opposite ways; else the second sheet's other side agrees
    let agree = (da == db) != run.same_sense;
    let side_b = if agree {
        b.upward
    } else {
        let (Some(x), Some(y)) = face_p2::faceuses(bb, b_face(bb, b.upward)?)? else {
            return along(run, Vec::new());
        };
        if x == b.upward {
            y
        } else {
            x
        }
    };
    if let Err(err) = spend(left, stations) {
        return Ok(Err(err));
    }
    let measured = continuity_between(
        k,
        [(ca, va), (cb, vb)],
        &run,
        [(ba, a.upward), (bb, side_b)],
        stations,
    )?;
    along(run, measured)
}

/// The parts of an edge (fractions of it, 0 to 1) the parts `covered` leave over, in order along
/// it, each with how much of it still lies beside the edges the covered parts next to it run
/// along, from either of its ends. Where several covered parts end at one place, the one that goes on
/// farthest beside its edge there counts, whichever was found first.
fn left_over(covered: &[([f64; 2], [f64; 2])]) -> Vec<([f64; 2], [f64; 2])> {
    let mut parts = covered.to_vec();
    parts.sort_by(|(a, _), (b, _)| a[0].total_cmp(&b[0]));
    let mut out = Vec::new();
    // how far the edge is covered, and how far past there it lies beside the other edge
    let (mut reached, mut beside) = (0.0_f64, 0.0_f64);
    for &([low, high], [_, after]) in &parts {
        if low > reached {
            let before = parts
                .iter()
                .filter(|(part, _)| part[0] == low)
                .fold(0.0_f64, |most, (_, [before, _])| most.max(*before));
            out.push(([reached, low], [beside, before]));
        }
        if high > reached {
            (reached, beside) = (high, after);
        } else if high == reached {
            beside = beside.max(after);
        }
    }
    if reached < 1.0 {
        out.push(([reached, 1.0], [beside, 0.0]));
    }
    out
}

/// The face of face use `fu`.
fn b_face(b: &Brep, fu: FaceuseId) -> solidcore::Result<FaceId> {
    b.faceuse(fu)?.face.ok_or_else(|| {
        solidcore::SolidError::invalid_input("continuity::sheet_seams", "a face use of no face")
    })
}

/// The most points [`principal_curvatures`] takes.
pub const MAX_CURVATURE_POINTS: usize = 1 << 20;

/// A sheet's principal curvatures at a point ([`principal_curvatures`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Principal {
    /// The larger principal curvature, 1/mm, convex positive against the face's normal (a
    /// sphere's outside reads `1 / r`).
    pub k1: f64,
    /// The smaller.
    pub k2: f64,
    /// Gaussian curvature, 1/mm²: `k1 * k2`, independent of the face's orientation.
    pub gaussian: f64,
    /// Mean curvature, 1/mm: `(k1 + k2) / 2`, convex positive against the face's normal.
    pub mean: f64,
    /// The unit direction of `k1`.
    pub d1: [f64; 3],
    /// The unit direction of `k2`.
    pub d2: [f64; 3],
}

/// The principal curvatures of `sheet` at each of `points`: the nearest point within each
/// face's boundaries is found by the kernel, and the nearest face answers with the kernel's
/// [`solidcore::query::continuity::principal_curvatures`] at that point (`k1 >= k2`, convex positive
/// against the face's normal in its shell, with their directions, Gaussian and mean curvature).
/// `None` if no face has a nearest point, or that point is singular, such as a pole.
///
/// # Errors
/// [`Error::Argument`] for more than [`MAX_CURVATURE_POINTS`] points or a coordinate not finite
/// or past the bound; those of [`Body::from_record`]; the kernel's status.
pub fn principal_curvatures(
    sheet: &solidcore_record::brep::Brep,
    points: &[[f64; 3]],
) -> Result<Vec<Option<Principal>>> {
    if points.len() > MAX_CURVATURE_POINTS || !points.iter().all(|p| crate::sweep::coord_ok(p)) {
        return Err(Error::Argument);
    }
    let (body, _) = Body::from_record(sheet, true)?;
    if points.is_empty() {
        return Ok(Vec::new());
    }
    with_body("continuity::principal_curvatures", &body, |k, b| {
        let faces = b.face_list().to_vec();
        let id = BrepId::from_index(0);
        let mut nearest: Vec<Option<(f64, FaceId, Vec3)>> = vec![None; points.len()];
        for f in faces {
            let Some(shape) = answer(Shape::new(k, &(id, &*b), &[], &[(id, f)], &[], &[]))? else {
                continue;
            };
            let query = BrepQuery::of_brep(b);
            let identity = query.effective_identity();
            let objects = LiveBrepObjects::new(b, &identity, None)?;
            for (p, best) in points.iter().zip(&mut nearest) {
                let p = Vec3::new(p[0], p[1], p[2]);
                let Some(closest) =
                    answer(face_closest_point_in_shape(k, &shape, &objects, (id, f), p))?
                else {
                    continue;
                };
                if best.is_none_or(|(distance, _, _)| closest.distance < distance) {
                    *best = Some((closest.distance, f, closest.point));
                }
            }
        }
        let mut out = Vec::with_capacity(points.len());
        for closest in nearest {
            let Some((_, f, p)) = closest else {
                out.push(None);
                continue;
            };
            let principal = solidcore::query::continuity::principal_curvatures(k, b, f, p)?;
            out.push(principal.map(|pr| Principal {
                k1: pr.k1,
                k2: pr.k2,
                gaussian: pr.gaussian,
                mean: pr.mean,
                d1: array(pr.d1),
                d2: array(pr.d2),
            }));
        }
        Ok(Ok(out))
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::math::{Point2, Point3};
    use solidcore::query::continuity::ContinuityAt;

    fn station(frac: f64, gap: f64, normal_angle: f64) -> ContinuityStation {
        ContinuityStation {
            edge_fraction: frac,
            measure: ContinuityAt {
                point: Point3::ZERO,
                feet: [Point3::ZERO, Point3::ZERO],
                uv: [Point2::ZERO, Point2::ZERO],
                gap,
                normal_angle,
                curvatures: [0.0, 0.0],
                jumps: [0.0, 0.0, 0.0],
            },
            normal_angle_deg: normal_angle * (180.0 / std::f64::consts::PI),
        }
    }

    /// What is left between covered parts does not depend on the order they were found in: of the
    /// two parts that end at 0.5 the one that goes on 0.024 beside its edge counts, of the two that
    /// start at 0.502 the one that comes from 0.03 before.
    #[test]
    fn the_part_left_over_takes_the_farthest_of_the_parts_that_end_there() {
        let mut covered = [
            ([0.0, 0.5], [0.0, 0.0]),
            ([0.0, 0.5], [0.0, 0.024]),
            ([0.502, 1.0], [0.0, 0.0]),
            ([0.502, 1.0], [0.03, 0.0]),
        ];
        for _ in 0..2 {
            assert_eq!(left_over(&covered), [([0.5, 0.502], [0.024, 0.03])]);
            covered.reverse();
        }
    }

    #[test]
    fn report_propagates_nan_regardless_of_station_order() {
        let tol = [1e-3, 1e-3, 1e-3, 1e-3, 1e-3];
        let clean = station(0.0, 0.0, 0.0);
        let nan_angle = station(1.0, 0.0, f64::NAN);

        let r_nan_first = report(0, vec![nan_angle, clean], tol, G1AllAlong::Tangent).unwrap();
        let r_nan_second = report(0, vec![clean, nan_angle], tol, G1AllAlong::Tangent).unwrap();
        assert_eq!(r_nan_first.order_at_stations, Some(0));
        assert_eq!(r_nan_second.order_at_stations, Some(0));
        assert_eq!(r_nan_first.worst[1], 0);
        assert_eq!(r_nan_second.worst[1], 1);

        let r_clean = report(0, vec![clean, clean], tol, G1AllAlong::Tangent).unwrap();
        assert_eq!(r_clean.order_at_stations, Some(4));

        let finite = vec![
            station(0.0, 0.0, 0.1),
            station(0.5, 0.0, 0.5),
            station(1.0, 0.0, 0.2),
        ];
        let r_finite = report(0, finite, tol, G1AllAlong::Tangent).unwrap();
        assert_eq!(r_finite.worst[1], 1);
    }
}
