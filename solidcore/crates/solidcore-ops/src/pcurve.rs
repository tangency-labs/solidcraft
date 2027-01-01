//! Pcurves of a record's face ([`solidcore::eval::pcurve`]): each edge use's curve in its face's
//! surface parameters, from the record's 3D edges and surface. This checks the records' structure
//! as the record's validation does (counts against a [`Budget`], a use's interval in its curve's
//! natural range, a given pcurve as a valid 2D B-spline), converts them through
//! `solidcore-convert`, calls the kernel, and converts its pcurves back. The pcurve of a
//! B-spline edge folded across a cylinder or cone ([`folded_pcurve`]) is converted the same way.
//!
//! The request types a kernel that makes the remaining pcurves takes ([`TrimFace`], [`Trims`])
//! are here too: they hold records.

use solidcore::eval::pcurve as k;
use solidcore_record::brep::{
    check_curve, check_curve2, check_interval, check_surface, Budget, Curve, Curve2, Surface,
};

pub use solidcore::eval::pcurve::{drop_unsupported_knots, Error, SURFACE_GAP_MARGIN};
pub use solidcore::mass::loop_area::{largest_loop, LoopArea};

type Result<T> = std::result::Result<T, Error>;

/// Why completion of an imported record's periodic seams failed.
#[derive(Debug)]
pub enum PeriodicSeamError {
    /// A surface or pcurve cannot be evaluated.
    Geometry(Error),
    /// Conversion of the record or the completed body failed.
    Conversion(solidcore_convert::brep::Unsupported),
    /// The kernel's topology edit failed, with its typed cause intact.
    Topology(solidcore::SolidError),
    /// Conversion did not keep an input face's index.
    InputFaceLost(usize),
    /// A seam edit made a face without reporting which input face it came from.
    OutputFaceLost(solidcore::FaceId),
}

impl std::fmt::Display for PeriodicSeamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Geometry(e) => write!(f, "{e}"),
            Self::Conversion(e) => write!(f, "{e}"),
            Self::Topology(e) => write!(f, "{e}"),
            Self::InputFaceLost(i) => write!(f, "seam completion lost input face {i}"),
            Self::OutputFaceLost(face) => write!(f, "seam completion lost the origin of {face:?}"),
        }
    }
}

impl std::error::Error for PeriodicSeamError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Geometry(e) => Some(e),
            Self::Conversion(e) => Some(e),
            Self::Topology(e) => Some(e),
            Self::InputFaceLost(_) | Self::OutputFaceLost(_) => None,
        }
    }
}

/// Complete an import's periodic topology after its lifted pcurves are known, before the
/// record is published. Returns the completed record and each output face's input index;
/// `None` leaves a record with in-domain trims and complete sectors unchanged, and so does a
/// completion that cannot be made a record passing the import's checks. The kernel removes crossed internal
/// cuts, splits genuine boundaries at the base cut, inserts seams and translates the pieces.
///
/// # Errors
/// Typed evaluation, conversion and topology failures, including a lost face origin.
pub fn complete_periodic_seams(
    record: &solidcore_record::brep::Brep,
) -> std::result::Result<Option<(solidcore_record::brep::Brep, Vec<usize>)>, PeriodicSeamError> {
    complete_periodic_seams_noted(record).map(|(completed, _)| completed)
}

/// [`complete_periodic_seams`], and where a completion was made but left unused, why: the
/// second value says in a sentence which step refused the completed body (it could not be made
/// a record, or the record failed a check the import makes of every record). It is `None` where
/// the record needed no completion or the completion was used.
///
/// # Errors
/// As [`complete_periodic_seams`].
#[allow(clippy::type_complexity)]
pub fn complete_periodic_seams_noted(
    record: &solidcore_record::brep::Brep,
) -> std::result::Result<
    (
        Option<(solidcore_record::brep::Brep, Vec<usize>)>,
        Option<String>,
    ),
    PeriodicSeamError,
> {
    use solidcore_convert::brep::{to_kernel_enclosing_first, to_record};
    use solidcore_record::brep::Loop;
    use std::collections::{BTreeMap, BTreeSet};

    let mut targets = Vec::new();
    for (i, face) in record.faces.iter().enumerate() {
        let surface = solidcore_convert::surface(face.parameters())
            .map_err(|e| PeriodicSeamError::Conversion(e.into()))?;
        let domain = solidcore::eval::SurfaceEval::new(&surface)
            .map_err(|e| PeriodicSeamError::Geometry(e.into()))?
            .domain();
        if domain.period.iter().all(Option::is_none) {
            continue;
        }
        let mut outside = false;
        let mut seen = BTreeSet::new();
        let mut internal_seam = false;
        for l in &face.loops {
            if let Loop::Edges { edges } = l {
                for u in edges {
                    outside |= k::leaves_base_period(domain, &solidcore_convert::curve2(&u.pcurve));
                    internal_seam |= !seen.insert(u.edge);
                }
            }
        }
        // An internal seam may have in-domain trims yet leave a 3D vertex sector
        // crossing the cut. Let the kernel inspect those sectors before taking the
        // no-edit path; bounds alone do not establish seam validity.
        if outside || internal_seam {
            targets.push(i);
        }
    }
    if targets.is_empty() {
        return Ok((None, None));
    }
    let mut kernel = solidcore::Kernel::default();
    let (mut body, order) = to_kernel_enclosing_first(&mut kernel, record, true)
        .map_err(PeriodicSeamError::Conversion)?;
    let mut origins: BTreeMap<_, _> = order
        .faces
        .iter()
        .enumerate()
        .map(|(i, &f)| (f, i))
        .collect();
    let mut changed = false;
    for i in targets {
        let f = *order
            .faces
            .get(i)
            .ok_or(PeriodicSeamError::InputFaceLost(i))?;
        let Some(pieces) =
            solidcore::topology::face::p1::complete_imported_face_seams(&mut kernel, &mut body, f)
                .map_err(PeriodicSeamError::Topology)?
        else {
            continue;
        };
        changed = true;
        for piece in pieces {
            origins.insert(piece, i);
        }
    }
    if !changed {
        return Ok((None, None));
    }
    // The edit deletes the trims of the uses at the seams' vertices and builds them again by
    // sampling their edges. Where an edge lies off its surface by more than its tolerance, which
    // a fitted edge curve can, the sampling comes back over part of the edge's interval and off
    // the edge's end: the body then cannot be made a valid record, or the record fails the
    // checks the import makes of every record. The record as imported passed them, so it
    // stands: a body keeps its lifted trims rather than being refused for the completion's sake.
    // The kernel also moves every trim piece into the base period on its own. Where a loop's
    // consecutive uses lie either side of the cut with no seam edge between them (a vertex sits
    // on the cut), the pieces end a whole period apart and the record no longer agrees with
    // itself: the same checks refuse that completion too.
    let (mut completed, order) = match to_record(&mut kernel, &mut body) {
        Ok(made) => made,
        Err(e) => {
            return Ok((
                None,
                Some(format!(
                    "the completed body could not be made a record: {}",
                    PeriodicSeamError::Conversion(e)
                )),
            ));
        }
    };
    snap_trim_ends(&mut completed);
    if let Some(why) = import_check_failure(&completed) {
        return Ok((None, Some(why)));
    }
    let faces = order
        .faces
        .iter()
        .map(|&f| {
            origins
                .get(&f)
                .copied()
                .ok_or(PeriodicSeamError::OutputFaceLost(f))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok((Some((completed, faces)), None))
}

/// Moves the end knots of each trim that lies within rounding of its edge's interval onto the
/// interval's ends. A trim built over an edge whose parameter range starts a rounding error
/// off the record's (a seam's cut leaves `5.6e-17` where the record says `0`) passes the
/// record's checks, which allow a millionth, yet a reader that asks for the trim over exactly
/// the edge's interval finds it starts after it.
pub(crate) fn snap_trim_ends(record: &mut solidcore_record::brep::Brep) {
    use solidcore::eval::pcurve::snap_end_knots;
    use solidcore_record::brep::{Curve2, Loop};
    const ROUNDING: f64 = 1e-9;
    let intervals: Vec<[f64; 2]> = record.edges.iter().map(|e| e.interval).collect();
    for face in &mut record.faces {
        for l in &mut face.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                let Some(&[lo, hi]) = intervals.get(u.edge as usize) else {
                    continue;
                };
                match &mut *u.pcurve {
                    Curve2::Spline { knots, points } => {
                        snap_end_knots(knots, points, [lo, hi], ROUNDING);
                    }
                    Curve2::RationalSpline { knots, homogeneous } => {
                        snap_end_knots(knots, homogeneous, [lo, hi], ROUNDING);
                    }
                }
            }
        }
    }
}

/// The first of the import's record checks `record` fails, in a sentence, or `None` where it
/// passes them all.
pub(crate) fn import_check_failure(record: &solidcore_record::brep::Brep) -> Option<String> {
    if let Err(e) = crate::record_check::validate_built(record) {
        return Some(format!("the completed record is invalid: {e}"));
    }
    if let Err(e) = crate::record_check::agreement(record) {
        return Some(format!(
            "the completed record disagrees with its own geometry: {e:?}"
        ));
    }
    None
}

/// One oriented edge of a loop, as [`pcurves`] reads it: the edge's index (a seam edge, used
/// twice, is fitted once), its curve record and interval, whether the loop runs along it, the
/// edge record's own tolerance (its pcurve is fitted to that, never closer than the face's), and
/// the use's exact pcurve where the producer holds one (`given`, on the use's interval in its
/// curve's direction). A given pcurve is taken as it is, only moved by whole periods with its
/// loop.
#[derive(Clone, Copy, Debug)]
pub struct EdgeUse<'a> {
    /// The edge's index.
    pub edge: u32,
    /// The edge's curve.
    pub curve: &'a Curve,
    /// The edge's interval on its curve.
    pub interval: [f64; 2],
    /// Whether the loop runs along the edge.
    pub forward: bool,
    /// The edge's own tolerance.
    pub tolerance: f64,
    /// The use's exact pcurve where the producer holds one.
    pub given: Option<&'a Curve2>,
}

/// One edge of a face handed to a kernel for its pcurves ([`TrimFace`]).
#[derive(Clone, Debug)]
pub struct TrimEdge<'a> {
    /// What the edge is.
    pub curve: &'a Curve,
    /// The NURBS form the edge is parameterised on, when it has one.
    pub nurbs: Option<&'a Curve>,
    /// The edge's interval.
    pub interval: [f64; 2],
    /// Into [`TrimFace::vertices`].
    pub vertices: [u32; 2],
    /// The edge's tolerance.
    pub tolerance: f64,
}

/// One edge use of a [`TrimFace`]'s loop: its edge (into [`TrimFace::edges`]), whether the loop
/// runs along it, and its exact pcurve where it has one.
#[derive(Clone, Debug)]
pub struct TrimUse {
    /// Into [`TrimFace::edges`].
    pub edge: u32,
    /// Whether the loop runs along the edge.
    pub forward: bool,
    /// The use's exact pcurve, where it has one.
    pub pcurve: Option<Curve2>,
}

/// A face whose pcurves are partly unknown, as a kernel takes it to make them: its surface (what
/// it is, the NURBS form it is parameterised on, the parameter box), its edges and their
/// vertices, and its loops (relative to the surface's natural normal).
#[derive(Clone, Debug)]
pub struct TrimFace<'a> {
    /// What the surface is.
    pub surface: &'a Surface,
    /// The NURBS form the face is parameterised on, when it has one.
    pub nurbs: Option<&'a Surface>,
    /// The face's parameter box, u then v.
    pub domain: [[f64; 2]; 2],
    /// The face's edges.
    pub edges: Vec<TrimEdge<'a>>,
    /// The edges' vertices.
    pub vertices: Vec<[f64; 3]>,
    /// Each vertex's tolerance, as `vertices`: how far along its curve a kernel may move an
    /// edge's end at that vertex (its edges end within it there) when the caller measures the
    /// gap that makes and covers it with the edge's tolerance. Empty where the caller covers
    /// none: an end then moves within the edge's own tolerance only.
    pub vertex_tolerances: Vec<f64>,
    /// The face's loops.
    pub loops: Vec<Vec<TrimUse>>,
    /// The face's tolerance.
    pub tolerance: f64,
}

/// A kernel that makes the pcurves of a face's uses that have no closed form, keeping the given
/// ones: for each loop, every use's pcurve on its edge's interval in its curve's direction.
/// A reader may ask for several faces' trims together, on threads its caller starts.
pub trait Trims: Sync {
    /// The pcurves of every loop's uses.
    ///
    /// # Errors
    /// Why the face's pcurves could not be made.
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String>;

    /// Whether this maker is asked for the pcurve of a use, with no closed form, of an edge on
    /// `curve` on a face of `surface`. A face with a use it does not take is refused as with no
    /// maker at all.
    fn takes(&self, _surface: &Surface, _curve: &Curve) -> bool {
        true
    }
}

/// Pcurves made by the kernel's own trim construction, for a file being read: the face goes to
/// the kernel alone, a sheet with its bare uses untrimmed, and comes back with the trims the
/// kernel gives them.
///
/// The sheet is taken as it is, and the trims' distances from their edges are sampled, not proved,
/// as SolidCraft's own import does: the reader measures each pcurve against its edge in any case. A
/// sheet that gives no pcurve of every use on its edge's interval that way, or not within a limit
/// on the kernel's work, is healed first and asked again. So is one with a pcurve that runs far
/// ahead of its edge or behind it, and the nearer pcurves are kept. Healing every sheet cost
/// several times the read (#35994).
#[derive(Clone, Copy, Debug, Default)]
pub struct KernelTrims;

/// How many times the kernel may check for a stop while it makes a sheet's trims without healing
/// it: a count of work, the same on every machine. An edge farther off its surface than its
/// tolerance is halved again and again and never drops onto it. The most a face that trimmed took
/// among the spring wires of #20575 was 44,828.
const AS_IT_IS_POLLS: u64 = 80_000;

/// How many times its edge's tolerance a pcurve may be from the edge at the same parameter before
/// the healed sheet is asked for a nearer one.
const FAR_FROM_EDGE: f64 = 10.0;

impl Trims for KernelTrims {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        let (record, bare) = trim_sheet(face)?;
        let limit = crate::cancel::CancelToken::after_polls(AS_IT_IS_POLLS);
        let as_it_is = crate::cancel::within(&limit, || sheet_trims(face, &record, &bare, true));
        if crate::cancel::is_cancelled() {
            return as_it_is.map(|(trims, _)| trims);
        }
        let Ok((trims, gap)) = as_it_is else {
            return sheet_trims(face, &record, &bare, false).map(|(trims, _)| trims);
        };
        if gap <= FAR_FROM_EDGE {
            return Ok(trims);
        }
        match sheet_trims(face, &record, &bare, false) {
            Ok((healed, healed_gap)) if healed_gap <= gap => Ok(healed),
            Err(e) if crate::cancel::is_cancelled() => Err(e),
            _ => Ok(trims),
        }
    }
}

/// The pcurves of `face`'s uses from the trims the kernel gives its sheet `record`, the uses `bare`
/// untrimmed ([`trim_sheet`]): the sheet `as_it_is`, or healed first. With them, the most any made
/// pcurve is from its edge at the same parameter, in the edge's tolerances ([`k::widest_gap`]).
fn sheet_trims(
    face: &TrimFace<'_>,
    record: &solidcore_record::brep::Brep,
    bare: &[(u32, u32, u32)],
    as_it_is: bool,
) -> std::result::Result<(Vec<Vec<Curve2>>, f64), String> {
    use solidcore_record::brep::Loop;
    let (body, input) =
        crate::Body::from_record_bare(record, as_it_is, bare).map_err(|e| e.to_string())?;
    let (made, output) = body.to_record_sampled().map_err(|e| e.to_string())?;
    let [made_face] = made.faces.as_slice() else {
        return Err("trim construction did not keep one face".into());
    };
    let uses: Vec<_> = made_face
        .loops
        .iter()
        .flat_map(|l| match l {
            Loop::Edges { edges } => edges.as_slice(),
            Loop::Vertex { .. } => &[],
        })
        .collect();
    let on = solidcore_convert::surface(face.nurbs.unwrap_or(face.surface))
        .ok()
        .and_then(|s| solidcore::eval::SurfaceEval::new(&s).ok());
    let mut widest = 0.0_f64;
    let trims = face
        .loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|u| {
                    if let Some(pc) = &u.pcurve {
                        return Ok(pc.clone());
                    }
                    let id = input
                        .edges
                        .get(u.edge as usize)
                        .ok_or("input trim edge lost")?;
                    let edge = output
                        .edges
                        .iter()
                        .position(|e| e == id)
                        .ok_or("output trim edge lost")?;
                    let made = uses
                        .iter()
                        .find(|m| m.edge as usize == edge && m.forward == u.forward)
                        .map(|m| (*m.pcurve).clone())
                        .ok_or("trim use lost")?;
                    // An edge that runs past its surface's patch is cut back to it: its pcurve is
                    // then of a part of the edge. The healed sheet's is the caller's to refuse.
                    let own = face.edges.get(u.edge as usize).ok_or("edge reference")?;
                    let whole = made
                        .interval()
                        .is_some_and(|i| k::on_edge_interval(i, own.interval));
                    if as_it_is && !whole {
                        return Err("the kernel trimmed a part of the edge".into());
                    }
                    let along = solidcore_convert::curve(own.nurbs.unwrap_or(own.curve))
                        .ok()
                        .and_then(|c| solidcore::eval::CurveEval::new(&c).ok());
                    let gap = match (&on, &along) {
                        (Some(on), Some(along)) if whole => k::widest_gap(
                            on,
                            along,
                            &solidcore_convert::curve2(&made),
                            own.tolerance,
                        ),
                        _ => f64::INFINITY,
                    };
                    widest = widest.max(gap);
                    Ok(made)
                })
                .collect()
        })
        .collect::<std::result::Result<_, String>>()?;
    Ok((trims, widest))
}

#[allow(clippy::type_complexity)]
fn trim_sheet(
    face: &TrimFace<'_>,
) -> std::result::Result<(solidcore_record::brep::Brep, Vec<(u32, u32, u32)>), String> {
    use solidcore_record::brep::{
        self as b, EdgeUseRef, Loop, OrientedEdge, OrientedFace, Region, Shell, Vertex,
    };
    let mut edges: Vec<b::Edge> = face
        .edges
        .iter()
        .map(|e| b::Edge {
            curve: e.curve.clone(),
            nurbs: e.nurbs.cloned().map(Into::into),
            interval: e.interval,
            vertices: e.vertices,
            tolerance: e.tolerance,
            uses: Vec::new(),
        })
        .collect();
    let mut bare = Vec::new();
    let mut loops = Vec::new();
    for (li, l) in face.loops.iter().enumerate() {
        let li = u32::try_from(li).map_err(|_| "too many loops")?;
        let mut uses = Vec::new();
        for (p, u) in l.iter().enumerate() {
            let p = u32::try_from(p).map_err(|_| "too many uses")?;
            let edge = edges.get_mut(u.edge as usize).ok_or("edge reference")?;
            edge.uses.push(EdgeUseRef {
                face: 0,
                r#loop: li,
                position: p,
                upper: !u.forward,
            });
            let pcurve = if let Some(pc) = &u.pcurve {
                pc.clone()
            } else {
                bare.push((0, li, p));
                // Not read: the use goes without a trim (`Body::from_record_bare`).
                Curve2::Spline {
                    knots: vec![
                        edge.interval[0],
                        edge.interval[0],
                        edge.interval[1],
                        edge.interval[1],
                    ],
                    points: vec![[0.0; 2]; 2],
                }
            };
            uses.push(OrientedEdge {
                edge: u.edge,
                forward: u.forward,
                pcurve: pcurve.into(),
            });
        }
        loops.push(Loop::Edges { edges: uses });
    }
    let vertices = face
        .vertices
        .iter()
        .enumerate()
        .map(|(i, &point)| Vertex {
            point,
            tolerance: face
                .vertex_tolerances
                .get(i)
                .copied()
                .unwrap_or(face.tolerance),
        })
        .collect();
    let record = b::Brep {
        version: b::VERSION,
        tolerance: face.tolerance,
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: Vec::new(),
        }],
        faces: vec![b::Face {
            surface: face.surface.clone(),
            nurbs: face.nurbs.cloned().map(Into::into),
            domain: face.domain,
            loops,
        }],
        edges,
        vertices,
    };
    Ok((record, bare))
}

/// For each loop of a face on `surface`, the pcurve of each of its edge uses, in order, within
/// `tolerance` mm (or the use's own edge tolerance where larger) of the edge when lifted onto
/// the surface ([`solidcore::eval::pcurve::pcurves`]).
///
/// # Errors
/// [`Error::Invalid`] for malformed records, [`Error::Failed`] where a use has no pcurve within
/// the tolerance, [`Error::TooLarge`] past the caps.
pub fn pcurves(
    surface: &Surface,
    loops: &[Vec<EdgeUse<'_>>],
    tolerance: f64,
) -> Result<Vec<Vec<Curve2>>> {
    pcurves_within(surface, loops, tolerance, None)
}

/// [`pcurves`] for a face whose parameter box is known (`domain`, u then v)
/// ([`solidcore::eval::pcurve::pcurves_within`]).
///
/// # Errors
/// As [`pcurves`].
pub fn pcurves_within(
    surface: &Surface,
    loops: &[Vec<EdgeUse<'_>>],
    tolerance: f64,
    domain: Option<[[f64; 2]; 2]>,
) -> Result<Vec<Vec<Curve2>>> {
    let face = Converted::new(surface, loops)?;
    let out = k::pcurves_within(&face.surface, &face.loops(), tolerance, domain)?;
    Ok(out
        .into_iter()
        .map(|l| {
            l.into_iter()
                .map(solidcore_convert::record_curve2)
                .collect()
        })
        .collect())
}

/// For each loop of a face on `surface`, each use's pcurve where it has a closed form (or is
/// given), else `None` ([`solidcore::eval::pcurve::exact_pcurves`]).
///
/// # Errors
/// As [`pcurves`], but a use with no closed form is `None`, not an error.
pub fn exact_pcurves(
    surface: &Surface,
    loops: &[Vec<EdgeUse<'_>>],
    tolerance: f64,
    domain: Option<[[f64; 2]; 2]>,
) -> Result<Vec<Vec<Option<Curve2>>>> {
    let face = Converted::new(surface, loops)?;
    let out = k::exact_pcurves(&face.surface, &face.loops(), tolerance, domain)?;
    Ok(out
        .into_iter()
        .map(|l| {
            l.into_iter()
                .map(|c| c.map(solidcore_convert::record_curve2))
                .collect()
        })
        .collect())
}

/// The proved gaps (mm) of a face's edge uses where the face is the whole polynomial spline patch
/// `surface` and each use is a whole copy of one of its four boundary curves, one of each, every
/// one taken by [`exact_pcurves`] as the straight line along it: `None` otherwise
/// ([`solidcore::eval::pcurve::boundary_covers`]). `uses` are the face's one loop, each with the
/// tolerance the importer asks at (the largest of the face's and its edge's), covered `margin`
/// times within `max_tolerance`; `domain` is the face's parameter box where it has one. The
/// surface is checked and converted once for the face, each curve once.
///
/// # Errors
/// [`Error::Invalid`] for a malformed record, an interval, a tolerance, a margin or a maximum that
/// is not valid.
pub fn boundary_covers(
    surface: &Surface,
    uses: &[EdgeUse<'_>],
    domain: Option<[[f64; 2]; 2]>,
    margin: f64,
    max_tolerance: f64,
) -> Result<Option<Vec<f64>>> {
    let face = Converted::new(surface, &[uses.to_vec()])?;
    let loops = face.loops();
    let Some(converted) = loops.first() else {
        return Ok(None);
    };
    k::boundary_covers(&face.surface, converted, domain, margin, max_tolerance)
}

/// The line along a whole boundary curve of the spline patch `surface` at the pace of the edge
/// `curve` on its `interval`, where the closed forms have none, and its proved gap (mm)
/// ([`solidcore::eval::pcurve::boundary_paced`]): for a caller that has the kernel's trim of the
/// edge and takes this line only where it is proved the closer. The token of this thread's ops
/// calls ([`crate::cancel`]) is polled by the proof.
///
/// # Errors
/// [`Error::Invalid`] for a malformed record or interval; [`Error::Cancelled`] where the token
/// stopped the proof.
pub fn boundary_paced(
    surface: &Surface,
    curve: &Curve,
    interval: [f64; 2],
) -> Result<Option<(Curve2, f64)>> {
    let edge = EdgeUse {
        edge: 0,
        curve,
        interval,
        forward: true,
        tolerance: 0.0,
        given: None,
    };
    let face = Converted::new(surface, &[vec![edge]])?;
    let Some(one) = face.loops.first().and_then(|l| l.first()) else {
        return Ok(None);
    };
    let cancel = crate::cancel::current();
    let found = k::boundary_paced(&face.surface, &one.curve, interval, cancel.as_ref())?;
    Ok(found.map(|b| (solidcore_convert::record_curve2(b.pcurve), b.gap)))
}

/// The pcurve on a cylinder or cone face `label` (on its NURBS form `form` when the face has
/// one) of a B-spline edge `curve` folded across it, on the edge's `interval`
/// ([`solidcore::eval::folded::folded_pcurve`]). `None` for another face or curve, a record
/// that does not convert, or past the kernel's piece budget.
#[must_use]
pub fn folded_pcurve(
    label: &Surface,
    form: Option<&Surface>,
    curve: &Curve,
    interval: [f64; 2],
) -> Option<Curve2> {
    // Only a spline on a cylinder or cone has one: nothing else is converted.
    if !matches!(label, Surface::Cylinder { .. } | Surface::Cone { .. })
        || !matches!(curve, Curve::Spline { .. } | Curve::RationalSpline { .. })
    {
        return None;
    }
    let label = solidcore_convert::surface(label).ok()?;
    let form = form.map(solidcore_convert::surface).transpose().ok()?;
    let curve = solidcore_convert::curve(curve).ok()?;
    solidcore::eval::folded::folded_pcurve(&label, form.as_ref(), &curve, interval)
        .map(solidcore_convert::record_curve2)
}

/// The parameters that bracket monotone pieces in both coordinates of a trim curve.
pub fn monotone_breaks(c: &Curve2) -> crate::Result<Vec<f64>> {
    check_curve2(c, &mut Budget::input()).map_err(|_| crate::Error::Argument)?;
    let curve = solidcore_convert::curve2(c);
    crate::session::run("pcurve::monotone_breaks", |k| {
        Ok(Ok(curve.monotone_breaks(k)?))
    })?
}

/// Whether a loop's pcurves (each paired with its forward sense) wind clockwise.
/// `None` means the kernel's certified bounds could not determine the orientation.
///
/// # Errors
/// The pcurve records are malformed or the kernel cancelled the check.
pub fn loop_is_clockwise(pcurves: &[(&Curve2, bool)]) -> crate::Result<Option<bool>> {
    let mut budget = Budget::input();
    let mut curves = Vec::new();
    for &(curve, forward) in pcurves {
        check_curve2(curve, &mut budget).map_err(|e| crate::Error::Record(e.to_string()))?;
        curves.push((solidcore_convert::curve2(curve), forward));
    }
    let curves: Vec<_> = curves
        .iter()
        .map(|(curve, forward)| (curve, *forward))
        .collect();
    crate::session::run("pcurve::loop_is_clockwise", |k| {
        k::loop_is_clockwise(k, &curves)
    })
}

/// The certified signed areas of the loops of one face: each loop its pcurves in turn (each
/// paired with its forward sense), and how far the area meant may lie from theirs (0 where
/// they are the loop). They tell which way each loop runs ([`LoopArea::clockwise`]) and which
/// encloses the most ([`largest_loop`]), as far as that can be proved
/// ([`solidcore::mass::loop_area::pcurve_loop_areas`]).
///
/// # Errors
/// The pcurve records are malformed or the kernel cancelled the check.
pub fn loop_areas(loops: &[(Vec<(&Curve2, bool)>, f64)]) -> crate::Result<Vec<LoopArea>> {
    let mut converted = Vec::new();
    for (pcurves, slack) in loops {
        let mut curves = Vec::new();
        for &(curve, forward) in pcurves {
            // each against a budget of its own: the caller holds them all already, and a face
            // of many edges is no malformed one
            check_curve2(curve, &mut Budget::input())
                .map_err(|e| crate::Error::Record(e.to_string()))?;
            curves.push((solidcore_convert::curve2(curve), forward));
        }
        converted.push((curves, *slack));
    }
    let loops: Vec<(Vec<_>, f64)> = converted
        .iter()
        .map(|(curves, slack)| (curves.iter().map(|(c, f)| (c, *f)).collect(), *slack))
        .collect();
    crate::session::run("pcurve::loop_areas", |k| {
        solidcore::mass::loop_area::pcurve_loop_areas(k, &loops)
    })
}

/// The point of pcurve `c` at `t` (`None` outside its interval or for a malformed record)
/// ([`solidcore::eval::pcurve::eval`]).
#[must_use]
pub fn eval(c: &Curve2, t: f64) -> Option<[f64; 2]> {
    k::eval(&solidcore_convert::curve2(c), t)
}

/// A record edge curve prepared for repeated point queries. Supports lines and
/// polynomial or rational splines. The spline domain is retained so callers
/// cannot accidentally use an extrapolated point to certify a trim.
pub struct EdgePointEval {
    curve: solidcore::eval::CurveEval,
    domain: Option<[f64; 2]>,
}

impl EdgePointEval {
    /// Prepare a supported, valid edge curve.
    #[must_use]
    pub fn new(curve: &Curve) -> Option<Self> {
        let domain = match curve {
            Curve::Line { .. } => None,
            Curve::Spline { knots, points } => Some(spline_domain(knots, points.len())?),
            Curve::RationalSpline { knots, homogeneous } => {
                Some(spline_domain(knots, homogeneous.len())?)
            }
            _ => return None,
        };
        check_curve(curve, &mut Budget::input()).ok()?;
        let curve = solidcore_convert::curve(curve).ok()?;
        Some(Self {
            curve: solidcore::eval::CurveEval::new(&curve).ok()?,
            domain,
        })
    }

    /// Evaluate the point at a finite parameter, refusing spline extrapolation.
    #[must_use]
    pub fn point(&self, t: f64) -> Option<[f64; 3]> {
        if !t.is_finite() || self.domain.is_some_and(|[lo, hi]| t < lo || t > hi) {
            return None;
        }
        let p = self.curve.point(t)?;
        Some([p.x, p.y, p.z])
    }
}

/// Whether every point of the lifted overhang is proved within `reach` of the
/// face's point at `at`. A surface or span that cannot be enclosed is refused.
#[must_use]
pub fn trim_overhang_within(
    trim: &Curve2,
    surface: &Surface,
    first: bool,
    at: f64,
    reach: f64,
) -> bool {
    let Ok(surface) = solidcore_convert::surface(surface) else {
        return false;
    };
    k::trim_overhang_within(&solidcore_convert::curve2(trim), &surface, first, at, reach)
}

fn spline_domain(knots: &[f64], count: usize) -> Option<[f64; 2]> {
    let degree = knots.len().checked_sub(count.checked_add(1)?)?;
    Some([*knots.get(degree)?, *knots.get(count)?])
}

/// The points of `surface` at each of `uvs`, in the surface's own (u, v) (`None` for a surface
/// that does not convert, or a parameter off it) ([`solidcore::eval::SurfaceEval::point`]).
#[must_use]
pub fn surface_points(surface: &Surface, uvs: &[[f64; 2]]) -> Option<Vec<[f64; 3]>> {
    let kernel = solidcore_convert::surface(surface).ok()?;
    let eval = solidcore::eval::SurfaceEval::new(&kernel).ok()?;
    uvs.iter()
        .map(|uv| eval.point(*uv).map(|p| [p.x, p.y, p.z]))
        .collect()
}

/// A pcurve converted once, for the flux of a field through its face: the pieces it is
/// integrated over and its points with their first derivatives, read many times each.
pub struct FluxPcurve(solidcore::eval::Curve2);

impl FluxPcurve {
    /// Pcurve `c` as the kernel's value.
    #[must_use]
    pub fn new(c: &Curve2) -> Self {
        Self(solidcore_convert::curve2(c))
    }

    /// The pieces of the pcurve's interval that the flux of a field through its face is
    /// integrated over, a Gauss rule on each: one or two to each knot span, at most 64 (`None`
    /// for a malformed record) ([`solidcore::eval::pcurve::flux_pieces`]).
    #[must_use]
    pub fn pieces(&self) -> Option<Vec<[f64; 2]>> {
        k::flux_pieces(&self.0)
    }

    /// The point of the pcurve at `t` and its first derivative there (`None` outside its
    /// interval or for a malformed record) ([`solidcore::eval::pcurve::eval_d1`]).
    #[must_use]
    pub fn eval_d1(&self, t: f64) -> Option<([f64; 2], [f64; 2])> {
        k::eval_d1(&self.0, t)
    }
}

/// One use's records as the kernel's values.
struct Use {
    edge: u32,
    curve: solidcore::eval::Curve,
    interval: [f64; 2],
    forward: bool,
    tolerance: f64,
    given: Option<solidcore::eval::Curve2>,
}

/// A face's records checked and converted.
struct Converted {
    surface: solidcore::eval::Surface,
    loops: Vec<Vec<Use>>,
}

impl Converted {
    /// The records' structure, checked as the record's validation does, then converted: the
    /// surface, and each use's curve, interval and given pcurve, against one budget.
    fn new(surface: &Surface, loops: &[Vec<EdgeUse<'_>>]) -> Result<Self> {
        let invalid = |e: solidcore_record::brep::Invalid| Error::Invalid(e.to_string());
        let mut budget = Budget::input();
        check_surface(surface, &mut budget).map_err(invalid)?;
        let mut out = Vec::new();
        // A seam edge used twice is checked once, as the kernel fits it once.
        let mut checked: Vec<u32> = Vec::new();
        for (w, l) in loops.iter().enumerate() {
            let mut uses = Vec::new();
            for (i, u) in l.iter().enumerate() {
                let at = |e: solidcore_record::brep::Invalid| {
                    Error::Invalid(format!("loop {w} use {i}: {e}"))
                };
                if let Some(g) = u.given {
                    check_curve2(g, &mut budget).map_err(|e| {
                        Error::Invalid(format!("loop {w} use {i}: given pcurve: {e}"))
                    })?;
                } else if !checked.contains(&u.edge) {
                    check_curve(u.curve, &mut budget).map_err(at)?;
                    check_interval(&u.interval, u.curve.natural()).map_err(at)?;
                    checked.push(u.edge);
                }
                uses.push(Use {
                    edge: u.edge,
                    curve: solidcore_convert::curve(u.curve).map_err(at)?,
                    interval: u.interval,
                    forward: u.forward,
                    tolerance: u.tolerance,
                    given: u.given.map(solidcore_convert::curve2),
                });
            }
            out.push(uses);
        }
        Ok(Converted {
            surface: solidcore_convert::surface(surface).map_err(invalid)?,
            loops: out,
        })
    }

    /// The kernel's edge uses, borrowing the converted values.
    fn loops(&self) -> Vec<Vec<k::EdgeUse<'_>>> {
        self.loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|u| k::EdgeUse {
                        edge: u.edge,
                        curve: &u.curve,
                        interval: u.interval,
                        forward: u.forward,
                        tolerance: u.tolerance,
                        given: u.given.as_ref(),
                    })
                    .collect()
            })
            .collect()
    }
}
