//! The joined sheet offset (tangency-labs/solidcraft#32027): the faces of a sheet moved by a
//! distance `d` along their normals as one sheet, faces meeting across their sharp edges
//! extended until their offsets meet or trimmed where they cross.
//!
//! The model: the offset sheet `O(F, d)` is the `d` side of the one-sided thicken of the faces
//! `F` from `0` to `d` ([`OffsetSpec::Thicken`](super::mitres::OffsetSpec::Thicken), S1 to S4): the pieces of the material's
//! boundary `∂M` that come from an offset sheet at displacement `d`. Each face of `O` lies on
//! its source face's exact or certified offset (S1); two faces sharing an edge share their
//! mitre (S2); a free edge, or one shared with an unpicked face, maps to the image of that
//! edge, extended to the mitre (S2's step-wall rails, PR #32027's lamina corners); and no
//! part of `O` lies past a face it has crossed (S4's winding labels, with the check below).
//! A closed set of faces (all of a block's) takes the same route: its thicken has no walls,
//! and its `d` side is the offset shell.
//!
//! **A face that vanishes.** An inward offset past a narrow face trims it away (S4 labels it
//! internal) or turns it inside out (a piece of it bounds the material on its wrong side). The
//! extraction holds: (i) every picked face keeps a piece, and (ii) every kept piece faces as its
//! sheet does. Either failing refuses, naming the face
//! ([`OffsetFailure::SheetFaceVanishes`]); every face failing refuses as
//! [`OffsetFailure::SheetOffsetEmpty`]. A body is never built without a face that was picked.
//! Two such faces are refused before S3, which cannot cut them: a sheet S1 found turned inside
//! out, and a face whose neighbours' mitres meet past one of its edges (that edge of its sheet
//! runs back against its input edge) so that its loop encloses its area the other way round.
//! An edge turned over in a face that keeps some of itself is not joined (below).
//!
//! **What lies past a crossing.** Where two offsets cross, each ends on the other. The longer
//! one can come out again: past the other's free edge, or through its unmoved face. That rest
//! bounds the material too, but it lies past a face it has crossed, so it is no part of `O`.
//! Its border shows it: there its own sheet runs on into the material with no other offset to
//! end on. Such a rest is left out when each of its faces keeps a piece that is joined to no
//! such border ([`loose_pieces`]), however large either is. Pieces whose borders all lie on
//! free edges, mitres and crossings stay: a sheet narrowed to nothing at its waist falls into
//! two. Where a face has only pieces with such a border (a whole face past the crossing, or a
//! wall that crosses a less deep one and goes round it), what belongs to `O` is not decided, and
//! the faces are not joined.
//!
//! At one distance a point of an offset inside what another face sweeps is nearer to that face
//! than the distance, so past such a border it is past that face. A longer distance reaches into
//! a neighbour's shorter sweep, and through it, without being past it, so where the distances
//! differ (tangency-labs/solidcraft#34044) the border alone does not say which side of it is `O`.
//! The image of an edge two of the faces share does: `O` is joined there. A rest is left out then
//! only where it holds no such image and each of its faces keeps a piece that does; else the
//! faces are not joined.
//!
//! **Not joined.** Where Stage S2 cannot build or certify `Σ` closed (a gap its closedness
//! check finds, or a step of its own failing as the kernel's fault), or S3, S4 or the
//! extraction fail as the kernel's fault, the faces are not joined:
//! [`OffsetFailure::SheetNotJoined`] names what was found and the input face and edge beside it.
//! The kernel's caller moves those faces apart (each on its own offset, as corners "apart"
//! moves them) and says so, never silently; no refusal is made of input the face-by-face offset
//! builds.
//!
//! **Provenance.** Each face of the result is given its source face's attributes (all but
//! temporary ones), as a kernel edit hands an entity's attributes to what it makes of it:
//! an application's provenance (SolidCraft's history tags) rides from each picked face to its
//! offset. Pieces of one face merge back into one face (`finish_extracted`); pieces of two
//! faces never do, even on one surface (two coplanar faces): the edges between them are kept.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#32027 on #13827's construction).
//!
//! | Rust                       | Upstream |
//! |----------------------------|----------|
//! | [`construct_offset_sheet`] | none (S1 -> S4 of the one-sided thicken, then [`extract_sheet`]) |
//! | [`extract_sheet`]          | none (the `d` side of `∂M`, its faces checked and given their sources' attributes) |
//!
//! Deviations: not upstream.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{EntityRef, Failure, Result, SolidError};
use solidcore_kernel::geom::attribute::Behavior;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::offset::construction::sheets::SheetClass;
use solidcore_kernel::query::api_queries::edge_closest_point;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p5 as bp5;
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::face::p1 as face1;
use solidcore_kernel::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

use super::arrangement::{build_arrangement, Arrangement};
use super::extract::{
    extract_material_mapped, finish_extracted, set_void_flags, ConstructionOptions, ExtractOptions,
};
use super::labels::{label_arrangement, LabelledArrangement};
use super::mitres::{
    assemble_raw_offset_surface, ClosednessDefect, MitreEdgeId, MitreVertexId, RawOffsetSurface,
    SheetDistances, SheetId, SheetRole, SheetSide, VertexGraphCorner, VertexProvenance,
    OP as MITRES_OP,
};

const OP: &str = "offset::construction::extract_sheet";

/// `reason` as this module's failure, with the reason's own status (an unresolved distance's
/// is `SM_ERR_INVALID_INPUT`, the joined sheet's own reasons' `SM_ERR`).
fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).into_error()
}

/// The edge of `brep` that three or more of its faces share, if any: which offsets would meet
/// across it is not decided.
///
/// # Errors
///
/// A cancellation (polled per edge); kernel topology errors.
fn non_manifold_edge(k: &Kernel, brep: &Brep) -> Result<Option<EdgeId>> {
    for e in bp1::edges(brep, None)? {
        k.check_cancelled(OP)?;
        if edge::faces(brep, e, None)?.len() > 2 {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// Whether `brep` has a lamina edge (on the boundary of one face, two edge uses): an open
/// sheet, which bounds no material. A seam (one face on both sides of it, four uses) is not
/// one.
///
/// # Errors
///
/// A cancellation (polled per edge); kernel topology errors.
fn has_free_edge(k: &Kernel, brep: &Brep) -> Result<bool> {
    for e in bp1::edges(brep, None)? {
        k.check_cancelled(OP)?;
        if eu1::edge_is_lamina(brep, e)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A face of a closed set of `brep`'s faces (a component joined by shared edges with no
/// lamina edge) when another component is open, else `None`: the closed set's offset bounds
/// material and the open sheet's none, which one extraction does not decide for both.
///
/// # Errors
///
/// A cancellation (polled per edge and per face); kernel topology errors.
fn closed_beside_open(k: &Kernel, brep: &Brep) -> Result<Option<FaceId>> {
    fn root(parent: &[usize], mut i: usize) -> usize {
        while let Some(&p) = parent.get(i) {
            if p == i {
                break;
            }
            i = p;
        }
        i
    }
    let faces = bp1::faces(brep, None)?;
    let index: BTreeMap<FaceId, usize> = faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    let mut open = BTreeSet::new();
    for e in bp1::edges(brep, None)? {
        k.check_cancelled(OP)?;
        let on: Vec<usize> = edge::faces(brep, e, None)?
            .iter()
            .filter_map(|f| index.get(f).copied())
            .collect();
        if eu1::edge_is_lamina(brep, e)? {
            open.extend(on.iter().copied());
        }
        if let Some((&first, rest)) = on.split_first() {
            for &other in rest {
                let (a, b) = (root(&parent, first), root(&parent, other));
                if let Some(slot) = parent.get_mut(a) {
                    *slot = b;
                }
            }
        }
    }
    let mut open_roots = BTreeSet::new();
    for &i in &open {
        k.check_cancelled(OP)?;
        open_roots.insert(root(&parent, i));
    }
    if open_roots.is_empty() {
        return Ok(None);
    }
    for (i, f) in faces.iter().enumerate() {
        k.check_cancelled(OP)?;
        if !open_roots.contains(&root(&parent, i)) {
            return Ok(Some(*f));
        }
    }
    Ok(None)
}

/// The faces of the sheet (or closed set of faces) `source` offset by `distances` along their
/// normals as one sheet: the module's model, S1 to S4 of the one-sided thicken of each face
/// from `0` to its distance ([`OffsetSpec::ThickenEach`](super::mitres::OffsetSpec::ThickenEach); one distance for every face is
/// `Thicken { d1: 0, d2: distance }`), then [`extract_sheet`]. `distances` holds one distance
/// for every face, or one per face in `source`'s face-list order (tangency-labs/solidcraft#34044):
/// across a sharp edge the faces still meet where their offsets do, each at its own distance.
///
/// The caller gives faces that face one way across their shared edges (a thicken's own
/// precondition), and distances of one sign ([`SheetDistances::of`]).
///
/// # Errors
///
/// [`OffsetFailure::DistanceUnresolved`] for a distance that is not finite or shorter than
/// the model tolerance (the two sides of the thicken would not part; the tolerance itself is
/// resolved, as the offset executive and ops' remedy take it);
/// [`OffsetFailure::SheetDistancesUnfit`] (invalid input) for distances
/// [`SheetDistances::of`] does not take (a list of another length, a 0, two signs);
/// [`OffsetFailure::SheetNonManifold`] for an edge three or more faces share;
/// [`OffsetFailure::SheetClosedBesideOpen`] for a closed set of the faces beside an open sheet;
/// [`OffsetFailure::SheetNotJoined`] where S2 cannot close the boundary the offset is cut from,
/// or a later step fails as the kernel's fault (what was found and where named; the caller
/// moves the faces apart instead, saying so);
/// [`OffsetFailure::SheetFaceVanishes`] or [`OffsetFailure::SheetOffsetEmpty`] as
/// [`extract_sheet`] (an empty material is the latter); the construction's refusals
/// (`Folds`, `Collapses`, `NotCertified`, ...) and kernel errors.
pub fn construct_offset_sheet(
    k: &mut Kernel,
    source: &mut Brep,
    distances: &[f64],
    options: &ConstructionOptions,
) -> Result<Brep> {
    k.check_cancelled(OP)?;
    let resolution = source.tolerance();
    for &distance in distances {
        if !(distance.is_finite() && distance.abs() >= resolution) {
            return Err(failed(OffsetFailure::DistanceUnresolved {
                distance: distance.abs(),
                resolution,
            }));
        }
    }
    if let Some(edge) = non_manifold_edge(k, source)? {
        return Err(failed(OffsetFailure::SheetNonManifold { edge }));
    }
    if let Some(face) = closed_beside_open(k, source)? {
        return Err(failed(OffsetFailure::SheetClosedBesideOpen { face }));
    }
    let distances = SheetDistances::of(source, distances)?;
    let distance = distances.side();
    let built = thicken_and_extract(k, source, &distances, options);
    built.map_err(|e| {
        if matches!(
            e.offset_failure(),
            Some(OffsetFailure::ShellLeavesNoCavity { .. })
        ) {
            // The sheet's own reason and status (offset routines read no status), the
            // labelling's refusal kept as its cause.
            Failure::new(OP, OffsetFailure::SheetOffsetEmpty { distance })
                .caused_by(e)
                .into_error()
        } else {
            e
        }
    })
}

/// S1 to S4 of `spec` on `source`, then [`extract_sheet`] at `distance`. Where S2 cannot
/// close `Σ` (its closedness report has a defect, or a step of its own fails as the kernel's
/// fault), or S3, S4 or the extraction fail as the kernel's fault ([`not_joined`]),
/// [`OffsetFailure::SheetNotJoined`] says what was found and where: the faces are not joined,
/// and a caller moves them apart instead (#32027's fallback), never without saying so. A face
/// S3 cannot cut is answered first: turned inside out or trimmed away whole, refused by name;
/// an edge of it turned over, not joined there ([`turned_over`]).
fn thicken_and_extract(
    k: &mut Kernel,
    source: &mut Brep,
    distances: &SheetDistances,
    options: &ConstructionOptions,
) -> Result<Brep> {
    let spec = &distances.spec();
    let distance = distances.side();
    // S2's refusals of the input (a face that folds, a face not certified, ...) and a
    // cancellation stay as they are; any other failure of S2 is its own limit, which the
    // faces are moved apart for, said (the location best-effort: it only names the place)
    let raw = assemble_raw_offset_surface(k, source, spec, &options.mitre)
        .map_err(|e| not_joined(S2_BUILD, Some(&*source), e))?;
    // Two faces meeting smoothly at different distances (#34044): their offsets run apart
    // along the whole edge and never meet, and S2 bridges them with a step wall, which is no
    // part of either face's offset. A thicken's own side walls bridge a face's unmoved copy (0)
    // and its offset, so a wall between two moved rails is such a step: not joined there.
    if let Some(edge) = raw.sheets.iter().find_map(|s| match s.role {
        SheetRole::StepWall {
            edge,
            from_displacement,
            to_displacement,
        } if from_displacement != 0.0 && to_displacement != 0.0 => Some(edge),
        _ => None,
    }) {
        return Err(failed(OffsetFailure::SheetNotJoined {
            defect: SMOOTH_AT_DIFFERENT_DISTANCES,
            stage: S2_BUILD,
            cause: None,
            face: None,
            edge: Some(edge),
            unextended: None,
        }));
    }
    // A face whose `d`-side sheet S1 found turned inside out (past its centre of curvature)
    // keeps no piece: (ii) refuses every piece of that sheet, and (i) the face without one.
    // So it is refused here, as `extract_sheet` would refuse it, before S3 cuts the sheet up.
    if let Some(face) = turned_face(k, source, &raw, distance)? {
        return Err(failed(OffsetFailure::SheetFaceVanishes {
            face,
            distance: distances.of_face(face),
        }));
    }
    // Where its neighbours' mitres meet past an edge of a face, its loop runs back over
    // itself there, which S3 cannot cut: the face trimmed away whole is refused naming it, as
    // (i) refuses it; an edge turned over in a face that keeps some of itself is not joined.
    match turned_over(k, source, &raw, distance)
        .map_err(|e| not_joined(S2_BUILD, Some(&*source), e))?
    {
        Some(TurnedOver::Face(face)) => {
            return Err(failed(OffsetFailure::SheetFaceVanishes {
                face,
                distance: distances.of_face(face),
            }));
        }
        Some(TurnedOver::Edge { face, edge }) => {
            return Err(failed(OffsetFailure::SheetNotJoined {
                defect: EDGE_TURNS_OVER,
                stage: S2_BUILD,
                cause: None,
                face: Some(face),
                edge,
                unextended: None,
            }));
        }
        None => {}
    }
    // A lamina corner the convention could not solve is built by the vertex graph, the path
    // before it, whose free segment the convention exists to correct: not joined there, said
    // with the convention's cause, rather than a joined sheet whose corner went unchecked.
    if let Some(corner) = raw.vertex_graph_corners.first() {
        return Err(corner_not_joined(corner));
    }
    let report = raw
        .verify_closed(k)
        .map_err(|e| not_joined(S2_CHECK, None, e))?;
    if let Some(defect) = report.defects.first() {
        let (face, edge) = defect_place(source, &raw, defect).unwrap_or((None, None));
        return Err(failed(gap_not_joined(&raw, defect, face, edge)));
    }
    // S3 and S4 are the construction's own steps too: what they cannot do is its limit, said
    // as not joined, never as a bare kernel error; the extraction's refusals stay as they are.
    // (Their entities are the arrangement's, not the input's: no place is named.)
    let arrangement = build_arrangement(k, None, &raw, &options.arrangement)
        .map_err(|e| not_joined(S3, None, e))?;
    let labelled = label_arrangement(k, &arrangement, Some(&raw), spec)
        .map_err(|e| not_joined(S4, None, e))?;
    extract_sheet(
        k,
        source,
        &raw,
        &arrangement,
        &labelled,
        distances,
        &options.extract,
    )
    .map_err(|e| not_joined(EXTRACTION, None, e))
}

/// The first face of `source`, in its face order, whose `d`-side sheet in `raw` S1 found
/// turned inside out: one pass over the sheets (polling cancellation per sheet) collects their
/// source faces, then the face order picks the one named.
///
/// # Errors
///
/// A cancellation.
fn turned_face(
    k: &Kernel,
    source: &Brep,
    raw: &RawOffsetSurface,
    distance: f64,
) -> Result<Option<FaceId>> {
    let mut turned = BTreeSet::new();
    for s in &raw.sheets {
        k.check_cancelled(OP)?;
        if let Some((of, true)) = d_side_source(raw, s.id, distance) {
            turned.insert(of);
        }
    }
    if turned.is_empty() {
        return Ok(None);
    }
    Ok(bp1::faces(source, None)?
        .into_iter()
        .find(|f| turned.contains(f)))
}

/// A gap S2's closedness check found in `raw`, at `face` and `edge` of the input, as
/// [`OffsetFailure::SheetNotJoined`]: the gap stays what was found (its kind), and where a
/// thicken's unmoved sheet at it kept its face's own domain because its extension failed, that
/// failure (its kind and operation) is said beside it, as context: the check does not prove it
/// caused the gap (an edge it cannot prove may be off another sheet at it, and an endpoint
/// mismatch tests no surface).
fn gap_not_joined(
    raw: &RawOffsetSurface,
    defect: &ClosednessDefect,
    face: Option<FaceId>,
    edge: Option<EdgeId>,
) -> OffsetFailure {
    let unextended = defect_sheets(raw, defect).iter().find_map(|sid| {
        let Some(SheetRole::OffsetFace {
            source: of, side, ..
        }) = raw.sheets.get(sid.0).map(|s| &s.role)
        else {
            return None;
        };
        raw.unextended
            .iter()
            .find(|(f, s, _, _)| f == of && s == side)
            .map(|&(_, _, kind, operation)| (kind, operation))
    });
    OffsetFailure::SheetNotJoined {
        defect: defect_kind(defect),
        stage: S2_CHECK,
        cause: None,
        face,
        edge,
        unextended,
    }
}

/// The steps of the construction, as [`OffsetFailure::SheetNotJoined`] names them.
const S2_BUILD: &str = "the raw offset surface (S2)";
const S2_CHECK: &str = "the closedness check (S2)";
const S3: &str = "the arrangement (S3)";
const S4: &str = "the winding labels (S4)";
const EXTRACTION: &str = "the extraction";

/// What [`OffsetFailure::SheetNotJoined`] says of a lamina corner the convention could not
/// solve ([`super::mitres::VertexGraphCorner`]).
const LAMINA_CORNER_UNSOLVED: &str = "a free corner the lamina convention could not solve";

/// A lamina corner the convention could not solve ([`VertexGraphCorner`]) as
/// [`OffsetFailure::SheetNotJoined`]: the convention's cause is kept as its cause (S2's own
/// failure, so its class is the cause's: a missing part of the corner stays a defect), and the
/// face it names (a rail missing that face's offset, or the first face where no mitre branch
/// holds both crossings) is the face beside the corner.
fn corner_not_joined(corner: &VertexGraphCorner) -> SolidError {
    let face = match corner.cause.entity() {
        Some(EntityRef::Face(f)) => Some(f),
        _ => None,
    };
    Failure::new(
        OP,
        OffsetFailure::SheetNotJoined {
            defect: LAMINA_CORNER_UNSOLVED,
            stage: S2_BUILD,
            cause: Some(corner.cause.kind()),
            face,
            edge: None,
            unextended: None,
        },
    )
    .caused_by(Failure::new(MITRES_OP, corner.cause).into_error())
    .into_error()
}

/// What [`OffsetFailure::SheetNotJoined`] says of an edge of a face whose neighbours' mitres
/// meet past it, the face keeping some of itself ([`turned_over`]).
const EDGE_TURNS_OVER: &str = "an edge's offset turns over: its neighbours' mitres meet past it";
const SMOOTH_AT_DIFFERENT_DISTANCES: &str =
    "two faces meeting smoothly at the edge are offset by different distances, so their offsets \
     never meet";

/// A failure `e` of the step `stage` of the joined construction as
/// [`OffsetFailure::SheetNotJoined`]: the step, the kind of `e`, what it found (a defect's own
/// words, else the operation `e` came from) and, given the `source` its entities name (S2's),
/// where, best-effort. `e` is kept as its cause, so its class is `e`'s (a defect stays one);
/// its status is the reason's own (offset routines read no status, RFC 0024). Work given up (a cancellation, a spent work budget, an unported call:
/// [`SolidError::is_unported_or_cancelled`]) stays as it is, as every fallback leaves it. So
/// does a refusal of the input: from S2 (`source` given) any offset failure that is not a
/// defect (a face that folds, ...); after it, whose entities are the arrangement's, only the
/// extraction's own answers (a face vanishing, nothing left).
fn not_joined(stage: &'static str, source: Option<&Brep>, e: SolidError) -> SolidError {
    let refusal = e.offset_failure().is_some_and(|o| match source {
        Some(_) => !o.is_defect(),
        None => matches!(
            o,
            OffsetFailure::SheetFaceVanishes { .. }
                | OffsetFailure::SheetOffsetEmpty { .. }
                | OffsetFailure::SheetNotJoined { .. }
                | OffsetFailure::ShellLeavesNoCavity { .. }
        ),
    });
    if e.is_unported_or_cancelled() || refusal {
        return e;
    }
    let (face, edge) = match (source, e.entity()) {
        (Some(_), Some(EntityRef::Face(f))) => (Some(f), None),
        (Some(source), Some(EntityRef::Edge(x))) => (
            edge::faces(source, x, None)
                .ok()
                .and_then(|on| on.first().copied()),
            Some(x),
        ),
        _ => (None, None),
    };
    let defect = match e.offset_failure() {
        Some(OffsetFailure::Defect { why }) => *why,
        _ => e.operation(),
    };
    Failure::new(
        OP,
        OffsetFailure::SheetNotJoined {
            defect,
            stage,
            cause: Some(e.kind()),
            face,
            edge,
            unextended: None,
        },
    )
    .caused_by(e)
    .into_error()
}

/// What [`turned_over`] finds in a face's `d`-side sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnedOver {
    /// The face trimmed away whole: its sheet's outer loop, through the images of its input
    /// vertices, encloses its input loop's area the other way round.
    Face(FaceId),
    /// An edge of the face turned over, the face keeping some of itself (or its loop not
    /// decided by its vertices: a curved face, a seam): the input edge where it lies.
    Edge { face: FaceId, edge: Option<EdgeId> },
}

/// The first face of `source` whose `d`-side offset sheet (the thicken from `0` to
/// `distance`) has an edge turned over: an edge between the images of two input vertices
/// whose chord runs against the chord between those vertices. Its neighbours' mitres have met
/// past that edge (an inward offset past a narrow face: the L's short leg moved in past
/// `a tan(θ/2)`). Edges whose ends come from one input vertex (a mitre's rulings, a closed
/// edge's seam), or from input vertices within the tolerance of each other, say nothing and
/// are skipped. The face is trimmed away whole ([`TurnedOver::Face`]) when its sheet's outer
/// loop, taken through its vertices, encloses the area of its input loop through theirs the
/// other way round, or runs back along every edge of it (the loop reflected through its
/// middle: a cube's face moved in past its half-width, whose loop encloses its area the same
/// way round); otherwise the turned edge is named ([`TurnedOver::Edge`]).
///
/// # Errors
///
/// A cancellation (polled per sheet); kernel topology errors (an input vertex not in
/// `source`).
fn turned_over(
    k: &Kernel,
    source: &Brep,
    raw: &RawOffsetSurface,
    distance: f64,
) -> Result<Option<TurnedOver>> {
    let input_vertex =
        |v: MitreVertexId| match raw.vertices.get(v.0).map(|m| (m.provenance, m.point)) {
            Some((VertexProvenance::InputVertex(of) | VertexProvenance::StepCorner(of), at)) => {
                Some((of, at))
            }
            _ => None,
        };
    // a face trimmed away whole is named before an edge turned over in a face that keeps
    // some of itself (a ridge between two faces that both stay), whichever sheet comes first
    let mut edge_turned = None;
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        let Some((face, _)) = d_side_source(raw, sheet.id, distance) else {
            continue;
        };
        let mut turned = None;
        for oe in sheet.loops.iter().flat_map(|l| &l.edges) {
            let Some(e) = raw.edges.get(oe.edge.0) else {
                continue;
            };
            let (Some((va, pa)), Some((vb, pb))) = (input_vertex(e.start), input_vertex(e.end))
            else {
                continue;
            };
            if va == vb {
                continue;
            }
            let chord = pb - pa;
            let along = source.vertex(vb)?.point - source.vertex(va)?.point;
            let tol = raw.tolerance.max(e.tolerance);
            if chord.length() > tol && along.length() > tol && chord.dot(along) < 0.0 {
                turned = Some((va, vb));
                break;
            }
        }
        let Some((va, vb)) = turned else {
            continue;
        };
        // the outer loop through its vertices' images, and through their input vertices, with
        // its edges between two input vertices apart, and how many of those run back
        let mut images = Vec::new();
        let mut inputs = Vec::new();
        let mut decided = true;
        let (mut chords, mut back) = (0_usize, 0_usize);
        for oe in sheet
            .loops
            .iter()
            .filter(|l| l.is_outer)
            .flat_map(|l| &l.edges)
        {
            let Some(e) = raw.edges.get(oe.edge.0) else {
                decided = false;
                break;
            };
            let (start, end) = e.ends(oe.direction);
            let Some((of, at)) = input_vertex(start) else {
                decided = false;
                break;
            };
            images.push(at);
            let was_at = source.vertex(of)?.point;
            inputs.push(was_at);
            if let Some((to, to_at)) = input_vertex(end) {
                let chord = to_at - at;
                let along = source.vertex(to)?.point - was_at;
                let tol = raw.tolerance.max(e.tolerance);
                if to != of && chord.length() > tol && along.length() > tol {
                    chords += 1;
                    if chord.dot(along) < 0.0 {
                        back += 1;
                    }
                }
            }
        }
        let (now, was) = (vector_area(&images), vector_area(&inputs));
        let tol = raw.tolerance;
        let reflected = chords >= 2 && back == chords;
        if decided && was.length() > tol * tol && (now.dot(was) <= 0.0 || reflected) {
            return Ok(Some(TurnedOver::Face(face)));
        }
        if edge_turned.is_none() {
            edge_turned = Some((face, va, vb));
        }
    }
    match edge_turned {
        Some((face, va, vb)) => Ok(Some(TurnedOver::Edge {
            face,
            edge: input_edge(source, face, va, vb)?,
        })),
        None => Ok(None),
    }
}

/// Twice the vector area of the closed polygon `points` (Newell's sum of `p_i × p_(i+1)`):
/// along the normal it turns about, as long as twice the area it encloses. Taken about the
/// first point, so the products stay the polygon's size wherever it lies (the area is the
/// same about any point).
fn vector_area(points: &[Point3]) -> Vec3 {
    let Some(&o) = points.first() else {
        return Vec3::ZERO;
    };
    let mut sum = Vec3::ZERO;
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        sum += (*a - o).cross(*b - o);
    }
    sum
}

/// The edge of `face` in `source` between the input vertices `a` and `b`, if it has one.
///
/// # Errors
///
/// Kernel topology errors.
fn input_edge(source: &Brep, face: FaceId, a: VertexId, b: VertexId) -> Result<Option<EdgeId>> {
    for e in bp1::edges(source, None)? {
        let ends = edge::vertices(source, e, None)?;
        let joins = ends.contains(&Some(a)) && ends.contains(&Some(b));
        if joins && edge::faces(source, e, None)?.contains(&face) {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// The kind of an S2 closedness defect, as the joined offset names it
/// ([`OffsetFailure::SheetNotJoined`]).
const fn defect_kind(defect: &ClosednessDefect) -> &'static str {
    match defect {
        ClosednessDefect::EmptySheet { .. } => "EmptySheet",
        ClosednessDefect::EmptyLoop { .. } => "EmptyLoop",
        ClosednessDefect::DanglingEdgeRef { .. } => "DanglingEdgeRef",
        ClosednessDefect::DanglingVertexRef { .. } => "DanglingVertexRef",
        ClosednessDefect::BrokenLoopChain { .. } => "BrokenLoopChain",
        ClosednessDefect::UnbalancedEdgeUse { .. } => "UnbalancedEdgeUse",
        ClosednessDefect::EndpointMismatch { .. } => "EndpointMismatch",
        ClosednessDefect::CurveOffSheet { .. } => "CurveOffSheet",
    }
}

/// The sheets of `raw` an S2 closedness defect touches: its own sheet, the sheets of a curve
/// off them, or the sheets whose loops use the edge it names.
fn defect_sheets(raw: &RawOffsetSurface, defect: &ClosednessDefect) -> Vec<SheetId> {
    let on_edge = |id: MitreEdgeId| -> Vec<SheetId> {
        raw.sheets
            .iter()
            .filter(|s| {
                s.loops
                    .iter()
                    .flat_map(|l| &l.edges)
                    .any(|oe| oe.edge == id)
            })
            .map(|s| s.id)
            .collect()
    };
    match defect {
        ClosednessDefect::EmptySheet { sheet }
        | ClosednessDefect::EmptyLoop { sheet, .. }
        | ClosednessDefect::DanglingEdgeRef { sheet, .. }
        | ClosednessDefect::BrokenLoopChain { sheet, .. } => vec![*sheet],
        ClosednessDefect::CurveOffSheet { sheets, .. } => sheets.clone(),
        ClosednessDefect::DanglingVertexRef { edge, .. }
        | ClosednessDefect::UnbalancedEdgeUse { edge, .. }
        | ClosednessDefect::EndpointMismatch { edge, .. } => on_edge(*edge),
    }
}

/// Where in `source` an S2 closedness defect of `raw` lies: a face beside it (an offset
/// sheet's source, else a face of a step wall's edge) and the input edge at it (a step wall's
/// edge, else the edge two offset sheets' source faces share), each where the sheets the
/// defect touches name one.
///
/// # Errors
///
/// Kernel topology errors.
fn defect_place(
    source: &Brep,
    raw: &RawOffsetSurface,
    defect: &ClosednessDefect,
) -> Result<(Option<FaceId>, Option<EdgeId>)> {
    let sheets = defect_sheets(raw, defect);
    let mut faces: Vec<FaceId> = Vec::new();
    let mut edge = None;
    for sid in &sheets {
        match raw.sheets.get(sid.0).map(|s| &s.role) {
            Some(SheetRole::OffsetFace { source: f, .. }) if !faces.contains(f) => faces.push(*f),
            Some(SheetRole::StepWall { edge: e, .. }) => edge = edge.or(Some(*e)),
            _ => {}
        }
    }
    if edge.is_none() {
        if let [a, b, ..] = faces.as_slice() {
            for e in bp1::edges(source, None)? {
                let on = edge::faces(source, e, None)?;
                if on.contains(a) && on.contains(b) {
                    edge = Some(e);
                    break;
                }
            }
        }
    }
    // the face named is one of the edge's, where the edge is named
    let face = match edge {
        Some(e) => {
            let on = edge::faces(source, e, None)?;
            on.iter()
                .find(|f| faces.contains(f))
                .or_else(|| on.first())
                .copied()
        }
        None => faces.first().copied(),
    };
    Ok((face, edge))
}

/// The source face of `sheet` when it is an offset sheet on the `d` side of the thicken from
/// `0` to `distance` (its `max` side, `Forward`, for `distance > 0`; its `min` side for
/// `distance < 0`), with whether S1 found it turned inside out ([`SheetClass::Inverted`]: past
/// the face's centre of curvature); else `None` (the `0` side, a step wall, a corner step).
fn d_side_source(raw: &RawOffsetSurface, sheet: SheetId, distance: f64) -> Option<(FaceId, bool)> {
    let d_side = if distance > 0.0 {
        SheetSide::Forward
    } else {
        SheetSide::Reversed
    };
    match raw.sheets.get(sheet.0)?.role {
        SheetRole::OffsetFace {
            source,
            class,
            side,
            ..
        } if side == d_side => Some((source, class == SheetClass::Inverted)),
        _ => None,
    }
}

/// A kept `d`-side piece: its source face, and whether its surface's natural normal runs
/// along the source face's side (`Σ`'s offset sheet at `d` faces along it for `d > 0`, against
/// it for `d < 0`; the piece's sign against its sheet says the rest).
#[derive(Clone, Copy, Debug)]
struct KeptPiece {
    source: FaceId,
    /// The `d`-side sheet it is a piece of.
    sheet: SheetId,
    along_source: bool,
}

/// The kept `d`-side pieces: each piece of `∂M` from an offset sheet at `distance` whose
/// outward side agrees with its sheet's (by the arrangement face), with the source faces of
/// the pieces that disagree (turned inside out).
///
/// # Errors
///
/// A cancellation (polled per piece); [`OffsetFailure::Defect`] for a labelled piece the
/// arrangement does not hold.
fn d_side_pieces(
    k: &Kernel,
    raw: &RawOffsetSurface,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
    distance: f64,
) -> Result<(BTreeMap<FaceId, KeptPiece>, BTreeSet<FaceId>)> {
    let mut kept = BTreeMap::new();
    let mut inverted = BTreeSet::new();
    for (pid, flip_normal) in labelled.material_boundary_pieces() {
        k.check_cancelled(OP)?;
        let piece = arrangement.pieces.get(pid.0).ok_or_else(|| {
            failed(OffsetFailure::Defect {
                why: "labelled piece id out of bounds for arrangement",
            })
        })?;
        // `∂M`'s outward side against the piece's natural normal, as `sources_sigma` signs are
        // (against the sheet's side in `Σ`, which for an inverted sheet already faces against
        // its source: a piece of one bounds the material the wrong way round however it signs)
        let outward: i8 = if flip_normal { -1 } else { 1 };
        let mut source = None;
        let mut agrees = None;
        for &(sid, sign) in &piece.sources_sigma {
            // the part of a hole past its sheet's outer loop (a hole beside a mitre that trims
            // the face short of it) is no part of the sheet: the face is trimmed away there
            if piece.sheet_winding(sid) != 1 {
                continue;
            }
            if let Some((f, turned)) = d_side_source(raw, sid, distance) {
                source = Some(f);
                if sign == outward && !turned {
                    agrees = Some((sign, sid));
                    break;
                }
            }
        }
        match (source, agrees) {
            (Some(f), Some((sign, sheet))) => {
                kept.insert(
                    piece.face,
                    KeptPiece {
                        source: f,
                        sheet,
                        along_source: (sign > 0) == (distance > 0.0),
                    },
                );
            }
            (Some(f), None) => {
                inverted.insert(f);
            }
            (None, _) => {}
        }
    }
    Ok((kept, inverted))
}

/// What [`OffsetFailure::SheetNotJoined`] says of a kept piece that ends inside its own sheet on
/// no other offset, and that [`loose_pieces`] cannot leave out.
const RUNS_PAST: &str = "a face's offset runs on past the end of one it meets";

/// The pairs of sheets of `raw` that share an edge of it, each both ways round: two `d`-side
/// sheets share the image of an edge their faces share.
///
/// # Errors
///
/// A cancellation (polled per sheet).
fn sheets_sharing_an_edge(
    k: &Kernel,
    raw: &RawOffsetSurface,
) -> Result<BTreeSet<(SheetId, SheetId)>> {
    let mut by_edge: BTreeMap<MitreEdgeId, BTreeSet<SheetId>> = BTreeMap::new();
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        for oe in sheet.loops.iter().flat_map(|l| &l.edges) {
            by_edge.entry(oe.edge).or_default().insert(sheet.id);
        }
    }
    let mut pairs = BTreeSet::new();
    for sheets in by_edge.values() {
        for &a in sheets {
            pairs.extend(sheets.iter().filter(|&&b| b != a).map(|&b| (a, b)));
        }
    }
    Ok(pairs)
}

/// The pieces of `kept` past a crossing (module docs, "What lies past a crossing"): those joined,
/// across the edges the kept pieces share, to a border where a piece's sheet runs on into the
/// material and no other kept piece ends, when each of their source faces also keeps a piece
/// joined to no such border. Where the `distances` differ, the piece kept must hold the image of
/// an edge its face shares, and those left out none.
///
/// # Errors
///
/// [`OffsetFailure::SheetNotJoined`] naming the first face (in `kept`'s order) that has such a
/// piece and none it may keep for it; a cancellation (polled per edge); kernel topology errors.
fn loose_pieces(
    k: &Kernel,
    raw: &RawOffsetSurface,
    arrangement: &Arrangement,
    distances: &SheetDistances,
    kept: &BTreeMap<FaceId, KeptPiece>,
) -> Result<BTreeSet<FaceId>> {
    let pieces: BTreeMap<FaceId, usize> = arrangement
        .pieces
        .iter()
        .enumerate()
        .map(|(i, p)| (p.face, i))
        .collect();
    let covers = |f: FaceId, sheet: SheetId| {
        let piece = pieces.get(&f).and_then(|&i| arrangement.pieces.get(i));
        piece.is_some_and(|p| p.sheet_winding(sheet) == 1)
    };
    let own_runs_on = |f: FaceId, on: &[FaceId]| {
        let own = kept.get(&f);
        own.is_some_and(|own| on.iter().any(|&o| o != f && covers(o, own.sheet)))
    };
    let differ = distances.differ();
    let shared = if differ {
        sheets_sharing_an_edge(k, raw)?
    } else {
        BTreeSet::new()
    };
    // the pieces with the image of a shared edge on them: two sheets that share it end there
    let mut at_shared: BTreeSet<FaceId> = BTreeSet::new();
    let mut loose: BTreeSet<FaceId> = BTreeSet::new();
    let mut beside: BTreeMap<FaceId, BTreeSet<FaceId>> = BTreeMap::new();
    for e in bp1::edges(&arrangement.complex, None)? {
        k.check_cancelled(OP)?;
        let on = edge::faces(&arrangement.complex, e, None)?;
        let ends: BTreeSet<FaceId> = on
            .iter()
            .copied()
            .filter(|f| kept.contains_key(f))
            .collect();
        for &f in ends.iter().filter(|_| ends.len() > 1) {
            beside.entry(f).or_default().extend(ends.iter().copied());
            let image = |o: FaceId| {
                let sheets = kept.get(&f).zip(kept.get(&o));
                sheets.is_some_and(|(a, b)| shared.contains(&(a.sheet, b.sheet)))
                    && !own_runs_on(f, &on)
                    && !own_runs_on(o, &on)
            };
            if differ && ends.iter().any(|&o| image(o)) {
                at_shared.insert(f);
            }
        }
        let (Some(&f), 1) = (ends.first(), ends.len()) else {
            continue;
        };
        if own_runs_on(f, &on) {
            loose.insert(f);
        }
    }
    let mut next: Vec<FaceId> = loose.iter().copied().collect();
    while let Some(f) = next.pop() {
        k.check_cancelled(OP)?;
        for &o in beside.get(&f).into_iter().flatten() {
            if loose.insert(o) {
                next.push(o);
            }
        }
    }
    let stays: BTreeSet<FaceId> = kept
        .iter()
        .filter(|(f, _)| !loose.contains(f) && (!differ || at_shared.contains(f)))
        .map(|(_, p)| p.source)
        .collect();
    let undecided = loose.iter().find_map(|f| {
        let source = kept.get(f)?.source;
        (at_shared.contains(f) || !stays.contains(&source)).then_some(source)
    });
    if let Some(face) = undecided {
        return Err(failed(OffsetFailure::SheetNotJoined {
            defect: RUNS_PAST,
            stage: EXTRACTION,
            cause: None,
            face: Some(face),
            edge: None,
            unextended: None,
        }));
    }
    Ok(loose)
}

/// The `d` side of the thicken's material boundary as the offset sheet (module docs):
///
/// 1. the `d`-side pieces of `∂M` are found, each with its source face, and checked: every face
///    of `source` keeps a piece (i) and every kept piece faces as its sheet does (ii); those
///    past a crossing are left out ([`loose_pieces`]);
/// 2. `∂M` is extracted (`extract_material_mapped`, `set_void_flags`) and every face but the
///    kept pieces removed;
/// 3. an open result (an edge on one face) bounds no material: its one region is void, and
///    each face whose surface's normal runs against its source face's side is turned over, so
///    every face faces as its source does; a closed set's offset shell has its void flags set
///    again (`set_void_flags`) and faces out of the material it bounds, its source's side;
/// 4. each face is given its source face's attributes, then `finish_extracted` merges the
///    pieces of one face (never across an edge between two sources' pieces), puts planar faces
///    on planes and makes analytic edges exact.
///
/// # Errors
///
/// [`OffsetFailure::SheetOffsetEmpty`] when no piece is kept;
/// [`OffsetFailure::SheetFaceVanishes`] naming the first face (in `source`'s face order) that
/// keeps no piece or has a piece turned inside out, with its own distance;
/// [`OffsetFailure::SheetNotJoined`] as [`loose_pieces`]; [`OffsetFailure::Defect`] for an
/// arrangement whose pieces or faces do not match; kernel errors.
pub fn extract_sheet(
    k: &mut Kernel,
    source: &Brep,
    raw: &RawOffsetSurface,
    arrangement: &Arrangement,
    labelled: &LabelledArrangement,
    distances: &SheetDistances,
    options: &ExtractOptions,
) -> Result<Brep> {
    k.check_cancelled(OP)?;
    let distance = distances.side();
    let (mut kept, inverted) = d_side_pieces(k, raw, arrangement, labelled, distance)?;
    if kept.is_empty() {
        return Err(failed(OffsetFailure::SheetOffsetEmpty { distance }));
    }
    let with_piece: BTreeSet<FaceId> = kept.values().map(|p| p.source).collect();
    for f in bp1::faces(source, None)? {
        if inverted.contains(&f) || !with_piece.contains(&f) {
            return Err(failed(OffsetFailure::SheetFaceVanishes {
                face: f,
                distance: distances.of_face(f),
            }));
        }
    }

    // Every face still keeps a piece: a face's pieces are left out only beside one that stays.
    let loose = loose_pieces(k, raw, arrangement, distances, &kept)?;
    kept.retain(|f, _| !loose.contains(f));

    let (mut brep, copy_map) = extract_material_mapped(k, arrangement, labelled)?;
    set_void_flags(k, &mut brep)?;
    let mut keep: Vec<(FaceId, KeptPiece)> = Vec::new();
    let mut drop: Vec<FaceId> = Vec::new();
    for f in bp1::faces(&brep, None)? {
        k.check_cancelled(OP)?;
        let source_face = match copy_map.get_at(Some(EntityRef::Face(f)))? {
            Some(EntityRef::Face(orig)) => kept.get(&orig).copied(),
            _ => None,
        };
        match source_face {
            Some(s) => keep.push((f, s)),
            None => drop.push(f),
        }
    }
    if keep.is_empty() {
        return Err(failed(OffsetFailure::Defect {
            why: "the extracted boundary lost every kept offset piece",
        }));
    }

    let prev_edit = brep.editing_enabled();
    brep.set_editing_enabled(true);
    let removed = bp5::remove_faces(k, &mut brep, true, &drop);
    brep.set_editing_enabled(prev_edit);
    removed?;

    // A closed set's offset shell bounds the material between it and the regions' outside; an
    // open sheet's faces have both sides in the one region left (the infinite one, which
    // `remove_faces` keeps as it merges), which bounds nothing.
    if has_free_edge(k, &brep)? {
        for r in bp1::regions(&brep, None)? {
            brep.region_mut(r)?.is_void = 1;
        }
        for &(f, piece) in &keep {
            if !piece.along_source {
                face1::turn_over(k, &mut brep, f)?;
            }
        }
        brep.refresh_cached_topology();
    } else {
        set_void_flags(k, &mut brep)?;
    }

    // Pieces of two faces stay apart where they meet on one surface (two coplanar faces), so
    // each keeps its own source's attributes.
    let source_of: BTreeMap<FaceId, FaceId> = keep.iter().map(|&(f, p)| (f, p.source)).collect();
    let mut keep_edges = Vec::new();
    for e in bp1::edges(&brep, None)? {
        let sources: BTreeSet<FaceId> = edge::faces(&brep, e, None)?
            .iter()
            .filter_map(|f| source_of.get(f).copied())
            .collect();
        if sources.len() > 1 {
            keep_edges.push(e);
        }
    }

    for &(f, piece) in &keep {
        for (_, a) in source.entity_attributes(EntityRef::Face(piece.source)) {
            if !matches!(a.behavior(), Behavior::Temp) {
                brep.add_attribute(EntityRef::Face(f), a.make_copy())?;
            }
        }
    }

    finish_extracted(k, &mut brep, *options, Some(&keep_edges))?;
    brep.refresh_cached_topology();
    Ok(brep)
}

/// Gives each edge of `made` that lies on an edge of `source` (its two ends and its middle within
/// the bodies' tolerance) that edge's lasting attributes, as a kernel edit hands an entity's
/// attributes to what it keeps of it.
///
/// # Errors
///
/// Those of the topology queries, of evaluating an edge's curve and of adding an attribute.
pub fn carry_edge_attributes(k: &Kernel, source: &Brep, made: &mut Brep) -> Result<()> {
    let tolerance = source.tolerance().max(made.tolerance());
    let edges = made.edge_list().to_vec();
    for e in edges {
        let (Some(curve), Some(start), Some(end)) = (
            edge::curve(made, e)?,
            edge::start_vertex(made, e)?,
            edge::end_vertex(made, e)?,
        ) else {
            continue;
        };
        let points = [
            vertex::point(made, start)?,
            curve.evaluate_point(k, edge::interval(made, e)?.mid())?,
            vertex::point(made, end)?,
        ];
        let Some(&on) = source.edge_list().iter().find(|&&s| {
            points.iter().all(|&p| {
                edge_closest_point(k, source, s, p).is_ok_and(|c| c.closest.distance <= tolerance)
            })
        }) else {
            continue;
        };
        for (_, a) in source.entity_attributes(EntityRef::Edge(on)) {
            let has = made
                .entity_attributes(EntityRef::Edge(e))
                .iter()
                .any(|(_, held)| held.attribute_id() == a.attribute_id());
            if !has && !matches!(a.behavior(), Behavior::Temp) {
                made.add_attribute(EntityRef::Edge(e), a.make_copy())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1 × 2 rectangle turns about +z with twice its area, 4, at the origin and 1e9 away
    /// alike: the products are taken about its first point, not the origin.
    #[test]
    fn a_polygons_vector_area_does_not_depend_on_where_it_lies() {
        for at in [0.0, 1e9] {
            let p = |x: f64, y: f64| Point3::new(at + x, at + y, at);
            let n = vector_area(&[p(0.0, 0.0), p(1.0, 0.0), p(1.0, 2.0), p(0.0, 2.0)]);
            assert_eq!(n, Vec3::new(0.0, 0.0, 4.0), "at {at}");
        }
        assert_eq!(vector_area(&[]), Vec3::ZERO);
    }

    /// The turned-face check names the first face in the body's face order whose `d`-side
    /// sheet is turned inside out, whatever order the sheets come in, and ignores a turned
    /// sheet on the other side; it polls cancellation as it goes through the sheets.
    #[test]
    fn a_turned_face_is_the_first_in_face_order_and_its_scan_can_be_cancelled() {
        use solidcore_kernel::geom::extent2d::Extent2d;
        use solidcore_kernel::geom::vector2d::Vec2;
        use solidcore_kernel::kernel::CancelToken;
        use solidcore_kernel::surface::plane::Plane;
        use solidcore_kernel::surface::surface::p2::Surface;

        use super::super::mitres::TrimmedSheet;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let faces = bp1::faces(&block, None).unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        );
        let sheet = |id: usize, face: FaceId, class: SheetClass, side: SheetSide| TrimmedSheet {
            id: SheetId(id),
            role: SheetRole::OffsetFace {
                source: face,
                displacement: 0.0,
                class,
                side,
            },
            surface: Surface::from(plane.clone()),
            uv_domain: domain,
            tolerance: 0.0,
            outward_reversed: false,
            loops: Vec::new(),
        };
        // d < 0: the `d` side is the reversed one. Face 0 is turned on the forward side only,
        // face 4 before face 2 among the sheets, face 1 not turned.
        let raw = RawOffsetSurface {
            tolerance: 1e-6,
            sheets: vec![
                sheet(0, faces[0], SheetClass::Inverted, SheetSide::Forward),
                sheet(1, faces[1], SheetClass::Regular, SheetSide::Reversed),
                sheet(2, faces[4], SheetClass::Inverted, SheetSide::Reversed),
                sheet(3, faces[2], SheetClass::Inverted, SheetSide::Reversed),
            ],
            edges: Vec::new(),
            vertices: Vec::new(),
            dropped_spines: Vec::new(),
            vertex_graph_corners: Vec::new(),
            unextended: Vec::new(),
        };
        assert_eq!(turned_face(&k, &block, &raw, -1.0).unwrap(), Some(faces[2]));
        // d > 0: only face 0's forward sheet is on the `d` side and turned
        assert_eq!(turned_face(&k, &block, &raw, 1.0).unwrap(), Some(faces[0]));
        let plain = RawOffsetSurface {
            sheets: vec![sheet(0, faces[1], SheetClass::Regular, SheetSide::Reversed)],
            ..raw.clone()
        };
        assert_eq!(turned_face(&k, &block, &plain, -1.0).unwrap(), None);
        // the first poll of the scan stops it
        k.set_cancel_token(CancelToken::after_polls(1));
        let error = turned_face(&k, &block, &raw, -1.0).unwrap_err();
        assert!(error.is_cancelled(), "{error}");
    }

    /// A finite distance shorter than the body's tolerance (half a block's) is refused as
    /// [`OffsetFailure::DistanceUnresolved`] with that reason's own comparison status,
    /// `SM_ERR_INVALID_INPUT` (its row in the kernel's status table), not the joined sheet's
    /// `SM_ERR`.
    #[test]
    fn an_unresolved_distance_keeps_its_own_status() {
        use solidcore_kernel::error::SM_ERR_INVALID_INPUT;

        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let options = ConstructionOptions::default();
        let distance = block.tolerance() / 2.0;
        assert!(distance > 0.0);
        let error = construct_offset_sheet(&mut k, &mut block, &[distance], &options).unwrap_err();
        assert!(
            matches!(
                error.offset_failure(),
                Some(OffsetFailure::DistanceUnresolved { .. })
            ),
            "{error}"
        );
        assert_eq!(error.sm_status(), Some(SM_ERR_INVALID_INPUT));
    }

    /// A distance that is not finite is the caller's input too for those who come past
    /// [`construct_offset_sheet`]: [`SheetDistances::of`] and `sheet_meets_sharply`, with one
    /// distance or one per face, and a per-face thicken refuse it with the reason's own status.
    #[test]
    fn a_distance_that_is_not_finite_is_invalid_input_to_every_caller() {
        use solidcore_kernel::error::SM_ERR_INVALID_INPUT;

        use super::super::mitres::sheets::build_offset_sheets;
        use super::super::mitres::{sheet_meets_sharply, MitreOptions, OffsetSpec};
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let faces = bp1::faces(&block, None).unwrap();
        let options = MitreOptions::default();
        let refused = |e: Option<SolidError>, what: &str| {
            let e = e.expect(what);
            assert!(
                matches!(
                    e.offset_failure(),
                    Some(OffsetFailure::DistanceUnresolved { .. })
                ),
                "{what}: {e}"
            );
            assert_eq!(e.sm_status(), Some(SM_ERR_INVALID_INPUT), "{what}");
        };
        for d in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut each = vec![1.0; faces.len()];
            each[1] = d;
            for given in [&[d][..], &each[..]] {
                refused(
                    SheetDistances::of(&block, given).err(),
                    &format!("the distances {given:?}"),
                );
                refused(
                    sheet_meets_sharply(&k, &mut block, given, &options).err(),
                    &format!("the turn at {given:?}"),
                );
            }
            let to = faces.iter().copied().zip(each).collect();
            refused(
                build_offset_sheets(&k, &mut block, &OffsetSpec::ThickenEach { to }, &options)
                    .err(),
                &format!("the sheets at {d}"),
            );
        }
    }

    /// The scans of the input before S2 (an edge three faces share, a closed set beside an
    /// open sheet) and of S2's sheets (an edge turned over) poll cancellation as they walk:
    /// uncancelled, a block has neither and its plain sheet nothing turned over; with the
    /// first poll cancelled, each stops on it.
    #[test]
    fn the_joined_sheets_scans_can_be_cancelled() {
        use solidcore_kernel::geom::extent2d::Extent2d;
        use solidcore_kernel::geom::vector2d::Vec2;
        use solidcore_kernel::kernel::CancelToken;
        use solidcore_kernel::surface::plane::Plane;
        use solidcore_kernel::surface::surface::p2::Surface;

        use super::super::mitres::TrimmedSheet;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let faces = bp1::faces(&block, None).unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        );
        let raw = RawOffsetSurface {
            tolerance: 1e-6,
            sheets: vec![TrimmedSheet {
                id: SheetId(0),
                role: SheetRole::OffsetFace {
                    source: faces[0],
                    displacement: 1.0,
                    class: SheetClass::Regular,
                    side: SheetSide::Forward,
                },
                surface: Surface::from(plane),
                uv_domain: domain,
                tolerance: 0.0,
                outward_reversed: false,
                loops: Vec::new(),
            }],
            edges: Vec::new(),
            vertices: Vec::new(),
            dropped_spines: Vec::new(),
            vertex_graph_corners: Vec::new(),
            unextended: Vec::new(),
        };
        assert_eq!(non_manifold_edge(&k, &block).unwrap(), None);
        assert_eq!(closed_beside_open(&k, &block).unwrap(), None);
        assert_eq!(turned_over(&k, &block, &raw, 1.0).unwrap(), None);
        k.set_cancel_token(CancelToken::after_polls(1));
        let error = non_manifold_edge(&k, &block).unwrap_err();
        assert!(error.is_cancelled(), "{error}");
        let error = closed_beside_open(&k, &block).unwrap_err();
        assert!(error.is_cancelled(), "{error}");
        let error = turned_over(&k, &block, &raw, 1.0).unwrap_err();
        assert!(error.is_cancelled(), "{error}");
    }

    /// A lamina corner the convention could not solve is not joined naming the face its cause
    /// names (a rail missing that face's offset: `FacesApart`), with that cause kept in the
    /// error's chain; a corner whose parts are missing (`Defect`) names no face and stays a
    /// defect through its cause.
    #[test]
    fn an_unsolved_lamina_corner_keeps_its_cause_and_face() {
        let face = FaceId::from_index(3);
        let apart = OffsetFailure::FacesApart { face };
        let error = corner_not_joined(&VertexGraphCorner {
            vertex: VertexId::from_index(0),
            cause: apart,
        });
        assert_eq!(
            error.offset_failure(),
            Some(&OffsetFailure::SheetNotJoined {
                defect: LAMINA_CORNER_UNSOLVED,
                stage: S2_BUILD,
                cause: Some(apart.kind()),
                face: Some(face),
                edge: None,
                unextended: None,
            })
        );
        assert_eq!(error.entity(), Some(EntityRef::Face(face)));
        assert_eq!(
            error.cause().and_then(SolidError::offset_failure),
            Some(&apart)
        );
        let missing = OffsetFailure::Defect {
            why: "a lamina corner's mitre has no curve",
        };
        let error = corner_not_joined(&VertexGraphCorner {
            vertex: VertexId::from_index(0),
            cause: missing,
        });
        assert_eq!(error.entity(), None);
        assert!(error.is_defect(), "{error}");
        assert_eq!(
            error.cause().and_then(SolidError::offset_failure),
            Some(&missing)
        );
    }

    /// A gap the closedness check finds stays the gap where an unmoved sheet at it kept its
    /// face's domain because its extension failed: the edge off that sheet is still
    /// `CurveOffSheet`, with the extension's failure beside it; a gap on no unextended sheet
    /// has nothing beside it.
    #[test]
    fn a_gap_beside_an_unextended_sheet_stays_the_gap() {
        use solidcore_kernel::error::ErrorKind;
        use solidcore_kernel::geom::extent2d::Extent2d;
        use solidcore_kernel::geom::vector2d::Vec2;
        use solidcore_kernel::surface::plane::Plane;
        use solidcore_kernel::surface::surface::p2::Surface;

        use super::super::mitres::{MitreEdgeId, TrimmedSheet};

        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        );
        let face = FaceId::from_index(0);
        let sheet = |id: usize, side: SheetSide| TrimmedSheet {
            id: SheetId(id),
            role: SheetRole::OffsetFace {
                source: face,
                displacement: 0.0,
                class: SheetClass::Regular,
                side,
            },
            surface: Surface::from(plane.clone()),
            uv_domain: domain,
            tolerance: 0.0,
            outward_reversed: false,
            loops: Vec::new(),
        };
        let raw = RawOffsetSurface {
            tolerance: 1e-6,
            sheets: vec![sheet(0, SheetSide::Forward), sheet(1, SheetSide::Reversed)],
            edges: Vec::new(),
            vertices: Vec::new(),
            dropped_spines: Vec::new(),
            vertex_graph_corners: Vec::new(),
            unextended: vec![(face, SheetSide::Forward, ErrorKind::OffsetFolds, "extend")],
        };
        let gap = |sheet: usize| ClosednessDefect::CurveOffSheet {
            edge: MitreEdgeId(0),
            sheets: vec![SheetId(sheet)],
            limit: 1e-6,
        };
        assert_eq!(
            gap_not_joined(&raw, &gap(0), Some(face), None),
            OffsetFailure::SheetNotJoined {
                defect: "CurveOffSheet",
                stage: S2_CHECK,
                cause: None,
                face: Some(face),
                edge: None,
                unextended: Some((ErrorKind::OffsetFolds, "extend")),
            }
        );
        assert_eq!(
            gap_not_joined(&raw, &gap(1), None, None),
            OffsetFailure::SheetNotJoined {
                defect: "CurveOffSheet",
                stage: S2_CHECK,
                cause: None,
                face: None,
                edge: None,
                unextended: None,
            }
        );
    }

    /// tangency-labs/solidcraft#34044: one distance for every face is the one-sided thicken
    /// `Thicken { d1: 0, d2: d }`, sheet for sheet (each face's two sheets at `max(0, d)` and
    /// `min(0, d)`, in the same order), so the joined offset at one distance is what it was. Each
    /// face's own distance gives its sheets its own; a list of another length, a 0 or two signs
    /// are refused, and the side is the sign every distance has. A body with no faces, and a
    /// per-face thicken missing a face, are refused as the caller's input, the latter naming
    /// the face.
    #[test]
    fn a_distance_per_face_is_the_one_sided_thicken_of_each_face() {
        use super::super::mitres::sheets::build_offset_sheets;
        use super::super::mitres::{MitreOptions, OffsetSpec};
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let faces = bp1::faces(&block, None).unwrap();
        let sheets = |k: &Kernel, block: &mut Brep, spec: &OffsetSpec| {
            let plan = build_offset_sheets(k, block, spec, &MitreOptions::default()).unwrap();
            let each: Vec<(FaceId, SheetSide, f64)> = plan
                .sheets
                .iter()
                .map(|s| (s.source_face, s.side, s.displacement))
                .collect();
            (each, plan.displacements, plan.is_thicken)
        };
        for d in [2.0, -2.0] {
            let one = SheetDistances::of(&block, &[d]).unwrap();
            assert_eq!(one.side(), d);
            let thicken = OffsetSpec::Thicken { d1: 0.0, d2: d };
            assert_eq!(
                sheets(&k, &mut block, &one.spec()),
                sheets(&k, &mut block, &thicken),
                "by {d}"
            );
            // and the whole raw offset surface S2 builds from them (S3 reads only that, and S4
            // reads the spec where ThickenEach and Thicken are one arm), each from a fresh block
            let raw = |spec: &OffsetSpec| {
                let mut k = Kernel::default();
                let mut block =
                    create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
                format!(
                    "{:?}",
                    assemble_raw_offset_surface(&k, &mut block, spec, &MitreOptions::default())
                )
            };
            assert_eq!(raw(&one.spec()), raw(&thicken), "S2 by {d}");
            let listed = SheetDistances::of(&block, &vec![d; faces.len()]).unwrap();
            assert_eq!(
                listed, one,
                "by {d}: a list of one distance is that distance"
            );
        }
        // each face its own, all out: face i by i + 1
        let mut own: Vec<f64> = Vec::new();
        for _ in &faces {
            own.push(own.last().copied().unwrap_or(0.0) + 1.0);
        }
        let each = SheetDistances::of(&block, &own).unwrap();
        assert_eq!(each.side(), own.last().copied().unwrap());
        let (built, _, _) = sheets(&k, &mut block, &each.spec());
        for (i, f) in faces.iter().enumerate() {
            assert_eq!(each.of_face(*f), own[i]);
            let moved: Vec<f64> = built
                .iter()
                .filter(|(of, _, _)| of == f)
                .map(|(_, _, d)| *d)
                .collect();
            assert_eq!(
                moved,
                vec![own[i], 0.0],
                "face {i}: forward at its own, reversed at 0"
            );
        }
        // the caller's distances that do not fit: invalid input naming the counts, never a
        // defect of the kernel (tangency-labs/solidcraft#35565 review)
        let unfit = |r: Result<SheetDistances>, given: usize| {
            let e = r.err();
            let failure = e.as_ref().and_then(SolidError::offset_failure);
            failure
                == Some(&OffsetFailure::SheetDistancesUnfit {
                    faces: faces.len(),
                    given,
                })
                && failure.is_some_and(|f| {
                    f.kind() == solidcore_kernel::error::ErrorKind::InvalidInput && !f.is_defect()
                })
        };
        assert!(unfit(SheetDistances::of(&block, &[1.0, 2.0]), 2));
        let mut mixed = own.clone();
        mixed[0] = -1.0;
        assert!(unfit(SheetDistances::of(&block, &mixed), faces.len()));
        mixed[0] = 0.0;
        assert!(unfit(SheetDistances::of(&block, &mixed), faces.len()));
        assert!(unfit(SheetDistances::of(&block, &[]), 0));

        // the caller's other input that does not fit, each named and invalid input, never a
        // defect (tangency-labs/solidcraft#35565 review): a body with no faces (with one
        // distance or none), and a per-face thicken that lists no distance for a face of the
        // body (the last face left out), which names that face
        let refused = |e: Option<SolidError>, want: OffsetFailure, entity: Option<EntityRef>| {
            let e = e.expect("refused");
            assert_eq!(e.offset_failure(), Some(&want), "{e}");
            assert_eq!(
                e.kind(),
                solidcore_kernel::error::ErrorKind::InvalidInput,
                "{e}"
            );
            assert!(!e.is_defect(), "{e}");
            assert_eq!(e.entity(), entity, "{e}");
        };
        for given in [&[1.0][..], &[][..]] {
            let e = SheetDistances::of(&Brep::new(), given).err();
            refused(e, OffsetFailure::SheetWithoutFaces, None);
        }
        let last = *faces.last().unwrap();
        let mut to: BTreeMap<FaceId, f64> = faces.iter().map(|f| (*f, 1.0)).collect();
        to.remove(&last);
        let spec = OffsetSpec::ThickenEach { to };
        let e = build_offset_sheets(&k, &mut block, &spec, &MitreOptions::default()).err();
        refused(
            e,
            OffsetFailure::SheetFaceWithoutDistance { face: last },
            Some(EntityRef::Face(last)),
        );
    }
}
