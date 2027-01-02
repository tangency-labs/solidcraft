//! Shells, face offsets, thickening and sheet offsets: each a sequence of kernel calls on faces
//! taken by their record index, through the body's record [`Order`] ([`Body::to_record`]).
//!
//! - [`shell`]: the faces named opened, the rest offset into a wall (`SmApiShellBrepFull` with
//!   convex edges extended and the results merged); an inward wall of a solid is refused before
//!   the kernel sees it unless the kernel's room test shows a cavity
//!   ([`solidcore::offset::wall_room::shell_wall_room`]).
//! - [`offset_faces`]: the faces named moved along their outward normals
//!   ([`solidcore::offset::offset_faces::OffsetFacesExecutive`]), the same room test first for a
//!   move inward.
//! - [`transform_face`]: one support moved rigidly, its neighbours retrimmed on their own
//!   supports, without rebuilding tangent blends.
//! - [`thicken`]: a sheet thickened to one side, or half each way.
//! - [`offset_sheet`]: every face of a sheet moved onto its surface's offset
//!   (`SmApiOffsetBrepFull`).
//! - [`offset_sheet_joined`]: a sheet's faces moved as one sheet, extended or trimmed to meet
//!   across their sharp edges (the construction's one-sided thicken, #32027);
//!   [`sheet_turns_sharply`] says whether a sheet has such an edge.
//! - [`offset_solid`]: a closed solid grown or shrunk, its convex edges extended or rounded.
//! - [`certified_offset_net`]: the certified B-spline that stands in for an implicit offset
//!   surface where the offset cannot be kept (an export).
//! - [`draft`]: the faces named turned about their line or circle on a neutral plane
//!   ([`solidcore::offset::draft::draft_surface`]), the faces around them extended or trimmed to
//!   meet them (`SmBrep::LocalOperation`).
//!
//! Each changes the body it is given, as the kernel does; a refused or failed one leaves it as
//! it came in ([`crate::session`]'s edit wrapper).

use solidcore::curve::curve::CurveKind;
use solidcore::error::offset::OffsetFailure;
use solidcore::error::{ErrorKind, Reason};
use solidcore::geom::attribute::{ids, Attribute, Behavior};
use solidcore::heal::curve_cusps::heal_short_ended_trims;
use solidcore::mass::integrator::properties::brep_volume_default;
use solidcore::offset::construction::extract::ConstructionOptions;
use solidcore::offset::construction::extract_sheet::{
    carry_edge_attributes, construct_offset_sheet,
};
use solidcore::offset::construction::mitres::sheet_meets_sharply;
use solidcore::offset::draft::definition::plane_draft;
use solidcore::offset::draft::{draft_surfaces, Draft, DraftRefusal};
use solidcore::offset::filled_holes::fill_narrow_holes;
use solidcore::offset::offset_executive::by_shell::{
    offset_by_shell, offset_faces_by_shell, shell_by_shell,
};
use solidcore::offset::offset_executive::closed_thicken::{
    orient_closed_sheet_outward, thicken_closed_symmetric,
};
use solidcore::offset::offset_executive::p1::{
    certified_offset_surface_with_joints, seam_passes_on_net, seamed_implicit_offset_faces,
};
use solidcore::offset::offset_executive::p2::{
    cone_tip_on_rim, inset_cutting_necks, offset_brep_simple, offset_leaves_out_a_face,
    seamed_faces_onto_nets_simple, shell_brep_simple, OffsetOptions, ShellOptions,
};
use solidcore::offset::offset_executive::past_axis::torus_grown_past_its_hole;
use solidcore::offset::offset_executive::tube_pinch::offset_with_pinched_rims;
use solidcore::offset::offset_executive::written_net;
use solidcore::offset::offset_faces::sheet_shape::{FreeEdges, SheetShape};
use solidcore::offset::offset_faces::{
    curvature_fillets_beside, fillet_cut_free, may_rest_on_edges, outward_move,
    rounds_left_on_edges as rounds_left_on_edges_of, slide_with_curvature_fillets,
    slide_with_fillets, straight_move, OffsetFacesExecutive, OffsetFacesRefusal,
};
use solidcore::offset::offset_geometry_creation::faces_touch_at_edge_end;
use solidcore::offset::thin_features::shell_brep_noted;
use solidcore::offset::wall_room::{
    face_offset_room_of_proved, shell_wall_room, shell_wall_room_of_proved, WallRoom,
};
use solidcore::query::api_queries::unit_direction;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::brep::local_events::{
    classify_planar, Decision, EventKind as LocalKind, EventReport,
    Unclassified as LocalUnclassified,
};
use solidcore::topology::brep::local_operation::{
    local_operation_moved, transformed_face_surface, FaceMotion, MovedSupport,
};
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::p3::edit_brep;
use solidcore::topology::brep::sheet::turn_over_sheet;
use solidcore::topology::brep::slid_face::slide_face;
use solidcore::{Brep, EdgeId, EntityRef, FaceId, Kernel, SolidError, Vec3};

use crate::body::{finish_closed, finish_proved, finish_under, Body, Contract, Expect, Proof};
use crate::error::status as kernel_status;
use crate::measure::{locate_points, Located};
use crate::order::{self, Order};
use crate::session::{read_body, with_body, with_body_proof};
use crate::trim::{cut_edges, KernelCutAt};
use crate::{EdgeCloses, Error, OffsetRefusal, RecordEntity, Result, Unsoundness};

use solidcore::offset::draft::drafted_through;
use solidcore::offset::flat_ends::rest_of_flat_ends;

/// The largest offset distance or wall the operations take.
const MAX_DISTANCE: f64 = 1e6;

/// What a ring move that failed once built leaves to its call (#27064, review of #28584): `Some`
/// the error that stops the call, a cancellation or spent fuel; `None` for any other failure,
/// after which the face moves the general way (the ring's edit rolled back with the body).
fn ring_failed(e: Error) -> Option<Error> {
    matches!(e, Error::Cancelled | Error::OutOfFuel { .. }).then_some(e)
}

/// An offset's kernel error as the operation's: its offset refusal where it is one
/// ([`typed`]); a face's surface the kernel refuses to extend as far as the faces beside it
/// need, its `ExtendRefused` as it reaches the operation unwrapped, as
/// [`OffsetRefusal::NotExtended`] (solidcraft#18802: [`crate::error::status`] gives it no type,
/// so it read as a bare `SM_ERR`); else as [`crate::error::status`], the kernel's own words kept
/// for the call's failure detail ([`crate::session::keep_words`]) where that is a bare status.
fn status(e: SolidError, index: &dyn Fn(EntityRef) -> Option<RecordEntity>) -> Error {
    match typed(&e, index) {
        Some(r) => crate::session::noted(&e, r),
        None => match e {
            SolidError::ExtendRefused {
                refusal, distance, ..
            } => {
                let r = Error::OffsetRefused {
                    face: None,
                    why: OffsetRefusal::NotExtended {
                        refusal,
                        largest: distance,
                    },
                };
                crate::session::noted(&e, r)
            }
            e => {
                // typed here, inside the call, the kernel's words would never reach the caller,
                // which then had only the status (solidcraft#29646)
                crate::session::keep_words(&e);
                kernel_status(e)
            }
        },
    }
}

/// A kernel error as ops' offset refusal, for a caller that holds no [`Order`] of the body (any
/// entity it names is unnamed): what the offset operations give for it ([`typed`]), `None` where
/// they give the kernel's status instead, and for a surface extension the kernel refuses, which
/// only the operations' own [`status`] types (SolidCraft's fillets read this too).
#[must_use]
pub fn refusal(e: &SolidError) -> Option<Error> {
    typed(e, &|_| None)
}

impl Body {
    /// Where a face of this body has an outline that touches itself ([`outline_touch`]): a
    /// loop through one vertex twice (not a seam's end), or a vertex of one loop on another
    /// loop of the face; the first such vertex's point, or `None`. What a shell that failed
    /// without saying why can be told: an offset cannot keep such a face's outline.
    ///
    /// # Errors
    /// The kernel's error; [`Error::Internal`] for a body a panic left unfinished.
    pub fn outline_touch(&self) -> Result<Option<[f64; 3]>> {
        read_body("outline_touch", self, |k, b| outline_touch(k, b))
    }

    /// Whether four faces or more meet at a vertex of this body, one of them curved: only then can
    /// [`ShellRules::TouchingWalls`] shell it otherwise than [`ShellRules::Usual`].
    ///
    /// # Errors
    /// The kernel's error; [`Error::Internal`] for a body a panic left unfinished.
    pub fn curved_wall_at_four_face_corner(&self) -> Result<bool> {
        read_body("curved_wall_at_four_face_corner", self, |_, b| {
            curved_wall_at_four_face_corner(b)
        })
    }

    /// Whether two faces of this body touch at an end of an edge they meet sharply along, as two
    /// walls of a loft from corners to a round rim do at the rim: where they do,
    /// [`ShellRules::TouchingWalls`] can thicken a sheet otherwise than [`ShellRules::Usual`].
    ///
    /// # Errors
    /// The kernel's error; [`Error::Internal`] for a body a panic left unfinished.
    pub fn faces_touch_at_edge_end(&self) -> Result<bool> {
        read_body("faces_touch_at_edge_end", self, |k, b| {
            faces_touch_at_edge_end(k, b)
        })
    }

    /// The parts of the flat ends a shell opens at record faces `open` (through `order`) that are
    /// not open themselves, as record faces, and whether an inward wall of `wall` can hold no lid
    /// over them ([`rest_of_flat_ends`], solidcraft#40915).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, repeated or naming a face the body does not
    /// have; the kernel's error; [`Error::Internal`] for a body a panic left unfinished.
    pub fn rest_of_flat_ends(
        &self,
        order: &Order,
        open: &[usize],
        wall: f64,
    ) -> Result<(Vec<usize>, bool)> {
        let rest = read_body("rest_of_flat_ends", self, |k, b| {
            let open = match faces_of(b, order, open) {
                Ok(open) => open,
                Err(e) => return Ok(Err(e)),
            };
            rest_of_flat_ends(k, b, &open, wall).map(Ok)
        })??;
        let index = |f: &FaceId| order.faces.iter().position(|o| o == f);
        Ok((rest.faces.iter().filter_map(index).collect(), rest.no_lid))
    }
}

/// The B-spline that stands in for the implicit offset surface `surface` where it cannot be kept
/// (an export to a form with no offset kind, #21926): the kernel's certified net of the offset of
/// its extended, else its own, base, within `tolerance` of the offset at every parameter in the
/// base's parametrisation, with the certified bound of that distance
/// ([`solidcore::offset::offset_executive::p1::certified_offset_surface`]; the net a shell or a
/// thicken puts in an offset face's place). `None` for a surface that is not an implicit offset.
/// The flag says whether the net is the base's circles turned (#28775): then its every joint of
/// full multiplicity, where the net is only `C0` in its parameter, is one of two kinds, and its
/// normal turns across each exactly as the base's does. It is one of the base's circles, or a
/// knot of the profile: a simple interior knot of a cubic profile becomes a full-multiplicity
/// knot of the net along the profile, not an angular joint, and there the net holds the offset's
/// one-sided derivatives (tangent continuous where the profile is, a crease only where the base's
/// is). A general net's normal can turn at such a joint within its bound.
///
/// # Errors
/// The kernel's: a base with no B-spline form (an offset of an offset), a net not certified within
/// `tolerance` in its budget (a pole, a fold), a tolerance that is not positive, a cancellation.
pub fn certified_offset_net(
    k: &Kernel,
    surface: &Surface,
    tolerance: f64,
) -> solidcore::Result<Option<(Surface, f64, bool)>> {
    match surface.kind() {
        SurfaceKind::OffsetSurface(offset) => {
            certified_offset_surface_with_joints(k, offset, tolerance).map(Some)
        }
        _ => Ok(None),
    }
}

/// Whether the offsets by `distance` of the B-spline `net`'s two sides meet within `tolerance`
/// across each of its interior knots of multiplicity its degree, proved in exact Bernstein
/// arithmetic ([`solidcore::offset::construction::sheets::c0_joints_meet`]): the net is
/// tangent continuous there closely enough that an offset of it is one surface, not a crease.
/// `false` for a distance that is not finite or a tolerance that is not positive.
///
/// # Errors
/// The kernel's: a net whose knots or patches cannot be read.
pub fn offset_joints_meet(
    net: &solidcore::nurbs::srf_basic::Surface,
    distance: f64,
    tolerance: f64,
) -> solidcore::Result<bool> {
    solidcore::offset::construction::sheets::c0_joints_meet(net, distance, tolerance)
}

/// (#18568) For a shell that failed without saying why: where a face of `b` has an outline
/// that touches itself. That is a loop that passes through one vertex twice (not a seam's end),
/// or a vertex of one loop that is a vertex of another loop of the face too, or lies on one of
/// its edges within the vertex's and the edge's tolerances (exact distances to the edges'
/// curves). The first such vertex's point, if any.
pub fn outline_touch(k: &Kernel, b: &Brep) -> solidcore::Result<Option<[f64; 3]>> {
    use solidcore::topology::edgeuse::p1 as eu1;
    use solidcore::topology::vertex;
    for f in solidcore::topology::brep::p1::faces(b, None)? {
        let Some(fu) = b.face(f)?.faceuse else {
            continue;
        };
        let loopuses = eu1::faceuse_loopuses(b, fu, false, None)?;
        // each loop's vertices and edges
        let mut loops = Vec::new();
        for lu in loopuses {
            let (mut vertices, mut edges) = (Vec::new(), Vec::new());
            // each edge use's edge and the vertex it starts at
            for eu in eu1::loopuse_edgeuses(b, lu)? {
                let start = match eu1::vertexuse(b, eu)? {
                    Some(vu) => b.vertexuse(vu)?.vertex,
                    None => None,
                };
                if let (Some(e), Some(v)) = (b.edgeuse(eu)?.edge, start) {
                    edges.push(e);
                    vertices.push(v);
                }
            }
            // A loop through one vertex twice pinches there, unless it is a seam's end: the
            // seam's edge in the loop twice, once each way.
            for (n, &v) in vertices.iter().enumerate() {
                let again = vertices.iter().skip(n + 1).any(|&w| w == v);
                let seam_end = edges
                    .iter()
                    .zip(&vertices)
                    .any(|(e, &w)| w == v && edges.iter().filter(|&f| f == e).count() > 1);
                if again && !seam_end {
                    let p = vertex::point(b, v)?;
                    return Ok(Some([p.x, p.y, p.z]));
                }
            }
            loops.push((vertices, edges));
        }
        for (i, (vertices, _)) in loops.iter().enumerate() {
            for (j, (others, edges)) in loops.iter().enumerate() {
                if i == j {
                    continue;
                }
                for &v in vertices {
                    let p = vertex::point(b, v)?;
                    if others.contains(&v) {
                        return Ok(Some([p.x, p.y, p.z]));
                    }
                    for &e in edges {
                        // an edge the kernel cannot measure the point against is not touched
                        if matches!(
                            solidcore::query::api_queries::vertex_on_edge(k, b, v, e),
                            Ok(true)
                        ) {
                            return Ok(Some([p.x, p.y, p.z]));
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}

/// An offset call's failure as application data: its typed refusal where there is
/// one, alongside the complete kernel diagnostic. A caller still holding a kernel
/// error can retain its operation, entities and cause chain without interpreting it.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    /// The typed offset refusal, with any face unnamed as in [`refusal`]. Phrase
    /// refusals carry the complete diagnostic in their phrase as well.
    pub refusal: Option<Error>,
    /// The kernel's complete statement, including nested causes.
    pub detail: String,
}

/// Extracts an offset call's diagnostic, retaining its refusal as typed data.
#[must_use]
pub fn diagnostic(e: &SolidError) -> Diagnostic {
    let detail = e.to_string();
    let mut refusal = refusal(e);
    if let Some(Error::OffsetRefused {
        why: OffsetRefusal::Phrase { phrase, .. },
        ..
    }) = &mut refusal
    {
        phrase.clone_from(&detail);
    }
    Diagnostic { refusal, detail }
}

/// The offset refusal a kernel error is, the one routing [`status`] and [`refusal`] share: a
/// refusal the kernel gives a reason for by that reason ([`offset_refused`]), its entity through
/// `index`; one without by its kind ([`by_kind`]); else the first offset reason in the chain of
/// its causes, where a stage wrapped it in a failure of its own (the executive's "the offset
/// could not be built" over a vertex moved past an edge's end, #27107: it read as a bare
/// status); `None` for any other error.
fn typed(e: &SolidError, index: &dyn Fn(EntityRef) -> Option<RecordEntity>) -> Option<Error> {
    if let Some(Reason::Offset(o)) = e.failure().map(|f| &f.reason) {
        return Some(offset_refused(*o, e.entity(), index));
    }
    if let Some(r) = by_kind(e.kind()) {
        return Some(r);
    }
    let mut cause = e.cause();
    while let Some(c) = cause {
        if let Some(Reason::Offset(o)) = c.failure().map(|f| &f.reason) {
            return Some(offset_refused(*o, c.entity(), index));
        }
        cause = c.cause();
    }
    None
}

/// The operation's error for an offset refusal of `kind` that has one of its own: walls that
/// touch ([`Error::WallsTouch`]), a wall that folds ([`Error::WallFolds`], no largest wall
/// named), a vertex moved past an edge's other end ([`Error::OffsetRefused`] with
/// [`OffsetRefusal::EdgeVanishes`], no face named).
fn by_kind(kind: ErrorKind) -> Option<Error> {
    match kind {
        ErrorKind::OffsetWallsTouch => Some(Error::WallsTouch),
        ErrorKind::OffsetFolds => Some(Error::WallFolds {
            largest: None,
            at: None,
        }),
        ErrorKind::OffsetEdgeVanishes => Some(Error::OffsetRefused {
            face: None,
            why: OffsetRefusal::EdgeVanishes { closes: None },
        }),
        _ => None,
    }
}

/// The kernel's offset refusal `o` as the operation's error: walls that touch
/// ([`Error::WallsTouch`]), a wall whose face's offset folds ([`Error::WallFolds`], with the
/// largest wall the kernel names), and every other reason as [`Error::OffsetRefused`] (#14783,
/// a vertex moved past an edge's other end among them, #13989): why,
/// and the face the failure is about (`entity`, the reason's own unless the kernel set another)
/// through `index` (`None` where it names none, or one `index` does not find), and a body that
/// fails what its input did not with the entity its check names through `index` too
/// ([`unsound`]). A reason this version does not name yet takes the error of its class where
/// that has one ([`by_kind`]), as it did before it had a reason; it and a phrase are otherwise
/// said by their class and in the kernel's words ([`unnamed`], #15035).
fn offset_refused(
    o: OffsetFailure,
    entity: Option<EntityRef>,
    index: &dyn Fn(EntityRef) -> Option<RecordEntity>,
) -> Error {
    let face = match entity.and_then(index) {
        Some(RecordEntity::Face(i)) => Some(i),
        _ => None,
    };
    let why = match o {
        OffsetFailure::Folds { largest, at, .. } => {
            return Error::WallFolds {
                largest: Some(largest),
                at,
            };
        }
        // a rounded offset's tube that folds (#13685): the wall is the tube's radius
        OffsetFailure::TubeFolds { largest, .. } => return Error::WallFolds { largest, at: None },
        OffsetFailure::WallsTouch { .. } => return Error::WallsTouch,
        OffsetFailure::SectionOrderLost {
            distance, limit, ..
        } => OffsetRefusal::SectionOrderLost { distance, limit },
        OffsetFailure::EdgeVanishes { .. } => OffsetRefusal::EdgeVanishes { closes: None },
        // (the kernel's fold kind also covers an offset not certified regular, which is no
        // fold: its own reason, #14783)
        OffsetFailure::NotCertified { distance, .. }
        | OffsetFailure::TubeNotCertified { distance, .. } => {
            OffsetRefusal::NotCertified { distance }
        }
        OffsetFailure::Collapses {
            distance, radius, ..
        } => OffsetRefusal::Collapses { distance, radius },
        OffsetFailure::NarrowerThanWall { distance, .. } => {
            OffsetRefusal::NarrowerThanWall { distance }
        }
        OffsetFailure::WallsMeetAcross {
            distance, largest, ..
        } => OffsetRefusal::WallsMeetAcross { distance, largest },
        OffsetFailure::BossInsetsPart {
            distance, below, ..
        } => OffsetRefusal::BossInsetsPart { distance, below },
        OffsetFailure::LoopsCross { crossing, .. } => OffsetRefusal::LoopsCross { crossing },
        OffsetFailure::DistanceUnresolved {
            distance,
            resolution,
        } => OffsetRefusal::DistanceUnresolved {
            distance,
            resolution,
        },
        OffsetFailure::ToleranceUnresolved { tolerance } => {
            OffsetRefusal::ToleranceUnresolved { tolerance }
        }
        OffsetFailure::SeamOpened { .. } => OffsetRefusal::SeamOpened,
        OffsetFailure::ExactCurveUncut => OffsetRefusal::ExactCurveUncut,
        OffsetFailure::FacesApart { .. } => OffsetRefusal::FacesApart,
        OffsetFailure::PastSide { largest, .. } => OffsetRefusal::PastSide { largest },
        OffsetFailure::FaceCloses { largest, .. } => OffsetRefusal::FaceCloses { largest },
        OffsetFailure::DraftClosesWall { largest, .. } => {
            OffsetRefusal::DraftClosesWall { largest }
        }
        OffsetFailure::ReachUncertified { .. } => OffsetRefusal::ReachUncertified,
        OffsetFailure::LoopGapUncertified { .. } => OffsetRefusal::LoopGapUncertified,
        OffsetFailure::LoopGapOpen {
            beside,
            off,
            tolerance,
            ..
        } => OffsetRefusal::LoopGapOpen {
            beside: beside.and_then(|f| face_index(index(EntityRef::Face(f)))),
            off,
            tolerance,
        },
        OffsetFailure::SideMissesFace {
            side,
            vertex,
            clear,
            ..
        } => OffsetRefusal::SideMissesFace {
            side: face_index(index(EntityRef::Face(side))),
            vertex: vertex_index(index(EntityRef::Vertex(vertex))),
            clear,
        },
        OffsetFailure::ShellTangentCurveUncertified => OffsetRefusal::TangentGapUncertified,
        OffsetFailure::ShellFeatureOverhangsRound { at } => {
            OffsetRefusal::FeatureOverhangsOpening { at }
        }
        OffsetFailure::ShellHollowNotKept { distance } => OffsetRefusal::HollowNotKept { distance },
        OffsetFailure::ShellCutsTakeHollow { distance } => {
            OffsetRefusal::CutsTakeHollow { distance }
        }
        OffsetFailure::ShellVoidsTouch { face, at } => OffsetRefusal::VoidsTouch {
            face: face_index(index(EntityRef::Face(face))),
            at,
        },
        OffsetFailure::PeriodicSeamIncidence {
            face, ends, rims, ..
        } => OffsetRefusal::SeamIncidence {
            face: face_index(index(EntityRef::Face(face))),
            ends,
            rims,
        },
        OffsetFailure::SheetFaceVanishes { distance, .. } => {
            OffsetRefusal::SheetFaceVanishes { distance }
        }
        OffsetFailure::SheetOffsetEmpty { distance } => {
            OffsetRefusal::SheetOffsetEmpty { distance }
        }
        OffsetFailure::SheetNonManifold { edge } => OffsetRefusal::SheetNonManifold {
            edge: edge_index(index(EntityRef::Edge(edge))),
        },
        OffsetFailure::SheetClosedBesideOpen { .. } => OffsetRefusal::SheetClosedBesideOpen,
        OffsetFailure::SheetNotJoined {
            defect,
            stage,
            cause,
            edge,
            unextended,
            ..
        } => OffsetRefusal::SheetNotJoined {
            defect,
            stage,
            cause,
            edge: edge.and_then(|e| edge_index(index(EntityRef::Edge(e)))),
            unextended: unextended.map(|(kind, _)| kind),
            unextended_operation: unextended.map(|(_, operation)| operation),
        },
        OffsetFailure::Unsound { what } => match unsound(what, index) {
            Some(what) => OffsetRefusal::Unsound { what },
            None => unnamed(&o),
        },
        // the kernel's phrase causes (`OffsetFailure::is_phrase`), and a reason the kernel adds
        // later: still classed and said, never a bare status
        other => match by_kind(other.kind()) {
            Some(e) => return e,
            None => unnamed(&other),
        },
    };
    Error::OffsetRefused { face, why }
}

/// A record face's index, `None` for another entity or none.
fn face_index(e: Option<RecordEntity>) -> Option<usize> {
    match e {
        Some(RecordEntity::Face(i)) => Some(i),
        _ => None,
    }
}

/// A record edge's index, `None` for another entity or none.
fn edge_index(e: Option<RecordEntity>) -> Option<usize> {
    match e {
        Some(RecordEntity::Edge(i)) => Some(i),
        _ => None,
    }
}

/// A record vertex's index, `None` for another entity or none.
fn vertex_index(e: Option<RecordEntity>) -> Option<usize> {
    match e {
        Some(RecordEntity::Vertex(i)) => Some(i),
        _ => None,
    }
}

/// A kernel offset failure ops does not name, as [`OffsetRefusal::Phrase`]: the kernel's class
/// of it, whether it is a defect, and its own statement of it.
fn unnamed(o: &OffsetFailure) -> OffsetRefusal {
    OffsetRefusal::Phrase {
        class: o.kind(),
        defect: o.is_defect(),
        phrase: o.to_string(),
    }
}

/// What the kernel says a built body fails, as ops' [`Unsoundness`]: the entity it names through
/// `index`. `None` for a reason this version does not name yet ([`unnamed`] says it).
fn unsound(
    what: solidcore::error::offset::Unsoundness,
    index: &dyn Fn(EntityRef) -> Option<RecordEntity>,
) -> Option<Unsoundness> {
    use solidcore::error::offset::Unsoundness as K;
    Some(match what {
        K::Check { failures, first } => Unsoundness::Check { failures, first },
        K::GeometryUnchecked => Unsoundness::GeometryUnchecked,
        K::LoopCrossesItself => Unsoundness::LoopCrossesItself,
        K::LoopOrientationUndecided => Unsoundness::LoopOrientationUndecided,
        K::LoopGapNotClosable => Unsoundness::LoopGapNotClosable,
        K::NotManifoldSolid => Unsoundness::NotManifoldSolid,
        K::VolumeNotPositive => Unsoundness::VolumeNotPositive,
        K::VolumeUndecided => Unsoundness::VolumeUndecided,
        K::FaceWithoutArea { surface } => Unsoundness::FaceWithoutArea { surface },
        K::EdgeWithoutInterval => Unsoundness::EdgeWithoutInterval,
        K::ToleranceBeyondBound {
            entity,
            tolerance,
            bound,
        } => Unsoundness::ToleranceBeyondBound {
            entity: entity.and_then(index),
            tolerance,
            bound,
        },
        _ => return None,
    })
}

/// A face's, edge's or vertex's record index through `order`, the [`Order`] of the call's body
/// (of an edge solids touch along, its first record edge, as [`Order::record_edges`] gives it).
fn in_order(order: &Order) -> impl Fn(EntityRef) -> Option<RecordEntity> + '_ {
    move |e| match e {
        EntityRef::Face(f) => position(&order.faces, f).map(RecordEntity::Face),
        EntityRef::Edge(x) => position(&order.edges, x).map(RecordEntity::Edge),
        EntityRef::Vertex(v) => position(&order.vertices, v).map(RecordEntity::Vertex),
        _ => None,
    }
}

/// A face's index among the faces of `b`, for a call that takes no [`Order`]; an edge or vertex
/// is unnamed (without the record, its index is not one the caller knows).
fn in_list(b: &Brep) -> impl Fn(EntityRef) -> Option<RecordEntity> + '_ {
    move |e| match e {
        EntityRef::Face(f) => position(b.face_list(), f).map(RecordEntity::Face),
        _ => None,
    }
}

/// Where `x` is in `list`.
fn position<T: PartialEq + Copy>(list: &[T], x: T) -> Option<usize> {
    list.iter().position(|y| *y == x)
}

/// A distance or wall: finite, not zero, at most [`MAX_DISTANCE`] across.
fn distance_ok(x: f64) -> bool {
    x.is_finite() && x != 0.0 && x.abs() <= MAX_DISTANCE
}

/// The faces of `b` that record indices `faces` name through `order` (the [`Order`] of `b`'s
/// record), each once: an index past the record's faces, one repeated, or one naming a face `b`
/// does not have (an order taken before an edit removed it) is [`Error::Argument`].
fn faces_of(b: &Brep, order: &Order, faces: &[usize]) -> Result<Vec<FaceId>> {
    let mut out: Vec<FaceId> = Vec::new();
    for &i in faces {
        let f = order::face(order, i)?;
        if out.contains(&f) || !b.face_list().contains(&f) {
            return Err(Error::Argument);
        }
        out.push(f);
    }
    Ok(out)
}

/// The convex edges extended and the results merged: `SmApiOffsetBrepFull`'s and
/// `SmApiShellBrepFull`'s offset.
const fn offset_options(distance: f64) -> OffsetOptions {
    OffsetOptions {
        distance,
        extend_convex_edges: true,
        merge_results: true,
    }
}

/// `SmApiShellBrepFull(b, distance, TRUE, TRUE, TRUE, open, r)`: side walls made at a sheet's
/// edges, and a thickened sheet's coplanar side walls one face.
fn shell_brep_full(
    k: &mut Kernel,
    b: &Brep,
    distance: f64,
    open: &[FaceId],
) -> solidcore::Result<Brep> {
    shell_brep_full_noted(k, b, distance, open).map(|s| s.made)
}

/// What [`shell_brep_full_noted`] makes.
struct Shelled {
    made: Brep,
    /// What it made otherwise than asked.
    notes: ShellNotes,
    /// Whether booleans put it together shell by shell ([`shell_by_shell`]): it may then touch
    /// itself along an edge, as a boolean's result may ([`Expect::touching`]).
    by_shell: bool,
}

/// [`shell_brep_full`], with what it made otherwise than asked ([`ShellNotes`]).
fn shell_brep_full_noted(
    k: &mut Kernel,
    b: &Brep,
    distance: f64,
    open: &[FaceId],
) -> solidcore::Result<Shelled> {
    let options = ShellOptions {
        offset: offset_options(distance),
        create_offset_solid: true,
        merge_sheet_side_walls: true,
    };
    // (solidcraft#32524) a solid with closed cavities, shell by shell: its cavities stay empty
    let apart = shell_by_shell(k, b, options, open)?;
    let by_shell = apart.is_some();
    let (made, notes) = match apart {
        Some(made) => made,
        // (a feature narrower than twice an inward wall stays solid: `thin_features`)
        None => shell_brep_noted(k, b, options, open)?,
    };
    let walls = notes.walls.into_iter().map(|w| ThickWall {
        at: [w.at.x, w.at.y, w.at.z],
        outside: [w.outside.x, w.outside.y, w.outside.z],
        thickness: w.thickness,
    });
    let sharp_inside = notes.sharp_inside.into_iter().map(|c| SharpInside {
        at: c.at.map(|at| [at.x, at.y, at.z]),
        radius: c.radius,
        least: c.least,
    });
    let notes = ShellNotes {
        walls: walls.collect(),
        sharp_inside: sharp_inside.collect(),
    };
    Ok(Shelled {
        made,
        notes,
        by_shell,
    })
}

/// What a shell made otherwise than asked, for the caller to say beside the body
/// ([`shell_noted`]): nothing for most shells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShellNotes {
    /// Each place where a feature the shell left solid leaves the wall thicker than asked.
    pub walls: Vec<ThickWall>,
    /// The outer rounds whose inside corner the shell left sharp.
    pub sharp_inside: Vec<SharpInside>,
}

/// An outer round a hair larger than the wall, whose inside corner a shell left sharp: the round
/// left inside is smaller than any the kernel builds ([`shell_noted`], solidcraft#30027).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharpInside {
    /// A point of the round, on a face of the body shelled; `None` where none was found.
    pub at: Option<[f64; 3]>,
    /// The radius left for the inside round: the outer round's less the wall.
    pub radius: f64,
    /// The least radius the kernel builds a round with on the body.
    pub least: f64,
}

/// A wall a shell left thicker than asked, under a feature it kept solid because the feature's
/// faces cannot be offset by the wall ([`shell_noted`], solidcraft#36479).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThickWall {
    /// The point of the hollow's wall where the wall was measured.
    pub at: [f64; 3],
    /// The point of the feature nearest to it, on a face of the body shelled.
    pub outside: [f64; 3],
    /// How far apart the hollow and the outside of the body are there.
    pub thickness: f64,
}

/// The kernel's room test for a wall of `wall` (> 0) inward from every face of `b` but `open`:
/// a cavity shown (or nothing offset) goes on; none shown is [`Error::WallLeavesNoRoom`],
/// with the depth asked and the deepest found; a face the test cannot measure is
/// [`Error::Unsupported`].
fn room(k: &mut Kernel, b: &mut Brep, open: &[FaceId], wall: f64) -> solidcore::Result<Result<()>> {
    Ok(room_answer(shell_wall_room(k, b, open, wall)?, wall))
}

/// [`room`] for a call whose refusal stays the bare [`Error::NoRoom`] (faces moved in, a closed
/// sheet thickened inward): its sizes are a shell wall's.
fn bare_room(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> solidcore::Result<Result<()>> {
    Ok(bare(room(k, b, open, wall)?))
}

/// A room refusal as the bare [`Error::NoRoom`].
fn bare(room: Result<()>) -> Result<()> {
    room.map_err(|e| match e {
        Error::WallLeavesNoRoom { .. } => Error::NoRoom,
        e => e,
    })
}

/// [`room`] for a body the caller has just proved a valid solid facing out (an [`Expect`]
/// made under [`Contract::Proved`] that is a solid's, `b` unchanged since), or one that counts
/// as a solid by its topology under [`Contract::Closed`]: the room test does not prove it
/// (again) ([`shell_wall_room_of_proved`]).
fn room_of_proved(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> solidcore::Result<Result<()>> {
    Ok(room_answer(
        shell_wall_room_of_proved(k, b, open, wall)?,
        wall,
    ))
}

/// The room test's answer for a wall of `wall` as an operation's.
fn room_answer(room: WallRoom, wall: f64) -> Result<()> {
    match room {
        WallRoom::Room { .. } | WallRoom::NoWalls => Ok(()),
        WallRoom::NotShown {
            needs,
            deepest,
            unproved,
        } => Err(Error::WallLeavesNoRoom {
            wall,
            needs,
            deepest,
            unproved,
        }),
        WallRoom::Unmeasurable { .. } => Err(Error::Unsupported(
            "a face whose surface the room test cannot measure",
        )),
    }
}

/// Puts `made` in `b`'s place once it meets `expect`, with the proof the result contract made
/// on it put in `kept`, for the body to keep ([`with_body_proof`]).
fn replace_keeping(
    k: &mut Kernel,
    b: &mut Brep,
    made: Brep,
    expect: Expect,
    kept: &mut Proof,
) -> solidcore::Result<Result<()>> {
    Ok(finish_proved(k, made, expect)?.map(|(r, outward)| {
        *b = r;
        *kept = Proof::proved(outward);
    }))
}

/// [`replace_closed`] of a wall, after the certified heal of fitted curves
/// (`heal_fitted_curves`): the curve where two offsets of a fitted sheet meet is itself fitted, and
/// it can kink or draw a turn far smaller than its edge's tolerance, which the check refuses
/// (tangency-labs/solidcraft#39087). The heal draws such a curve again within that tolerance and
/// raises none; a wall without one stays as it was made.
fn replace_wall(
    k: &mut Kernel,
    b: &mut Brep,
    mut made: Brep,
    expect: Expect,
) -> solidcore::Result<Result<()>> {
    // (a failed heal is no change)
    match edit_brep(k, &mut made, |k, b, scope| {
        solidcore::heal::curve_cusps::heal_fitted_curves(k, b, scope.env)
    }) {
        Err(e) if e.is_cancelled() => return Err(e),
        _ => {}
    }
    replace_closed(k, b, made, expect)
}

/// Puts `made` in `b`'s place once it meets `expect` under the plain call's contract
/// ([`finish_closed`]: the topology test alone): the proof's volume sign cannot be taken over
/// an offset surface with no NURBS form (it errors), so a valid result with one is not refused
/// for it.
fn replace_closed(
    k: &mut Kernel,
    b: &mut Brep,
    made: Brep,
    expect: Expect,
) -> solidcore::Result<Result<()>> {
    // (a runaway offset fit raises the body's tolerance: its other faces are stated at it)
    let mut made = made;
    solidcore::topology::face::p3::raise_faces_to_body_tolerance(&mut made)?;
    Ok(finish_closed(k, made, expect)?.map(|r| *b = r))
}

/// The faces of `body` with record indices `open` (through `order`, its record's [`Order`])
/// opened, the rest offset by `thickness` (negative: inward) into a wall; none opened gives a
/// closed hollow body. A solid gives a solid.
///
/// # Errors
/// [`Error::Argument`] for a thickness not finite, zero or past 1e6, an index past the faces,
/// repeated or naming a face the body does not have, or a closed manifold body that is not a
/// valid solid facing out (facing in, or invalid); [`Error::WallLeavesNoRoom`] for an inward
/// wall of a solid the kernel's room test shows no cavity for. The room test asks for a cavity
/// wider than the body's zone tolerance in a closed shell, or ten times that in an open shell.
/// Its search can miss a cavity that exists. The kernel's refusals and those of [`finish`]
/// also apply.
pub fn shell(body: &Body, order: &Order, open: &[usize], thickness: f64) -> Result<()> {
    shell_with(body, order, open, thickness, Contract::Proved)
}

/// [`shell`] under `contract`. [`Contract::Proved`] is [`shell`]'s own: the input proved a
/// valid solid facing out before the room test, and the result proved so too. Under
/// [`Contract::Closed`] the input counts as a solid by its topology, its orientation taken as
/// given (the room test proves nothing of it, as a boolean under Closed proves nothing of its
/// operands), and the result is given by the topology test alone ([`finish_closed`]), for a
/// caller that checks the result itself (SolidCraft checks every wall it tries once): the proof
/// is not made a second time.
///
/// A shell the validity check refuses that left a hair of an offset closing to a point is made once
/// more with it carried on ([`ShellRules::ClosingHairs`], solidcraft#40953): the pole there is found
/// by that check alone, so a caller under [`Contract::Closed`] asks for it itself. A
/// refused shell of a body with a curved wall at a corner of four faces is made once more by the
/// rules for such a wall ([`ShellRules::TouchingWalls`], solidcore#3776). Where those are refused
/// too, and a march along a crossing curve turned aside where two branches meet, the shell is made
/// once more by the usual rules with the marches going on there
/// ([`crate::session::stepping_over_meetings`], solidcraft#41868). Where that is refused as well,
/// the first refusal is the answer.
///
/// # Errors
/// Those of [`shell`], the result's under `contract`; under [`Contract::Closed`] a closed
/// manifold input is not refused for failing the validity check or facing in.
pub fn shell_with(
    body: &Body,
    order: &Order,
    open: &[usize],
    thickness: f64,
    contract: Contract,
) -> Result<()> {
    let by = |rules| shell_noted(body, order, open, thickness, contract, rules).map(|_| ());
    let stands = |r: &Result<()>| matches!(r, Ok(()) | Err(Error::Cancelled));
    let (first, turned_aside) = crate::session::noting_meetings(|| {
        let left = shells_leaving_a_closing_hair();
        let mut first = by(ShellRules::Usual);
        let invalid = matches!(
            first,
            Err(Error::NotSolidBecause(crate::SolidTest::Invalid, _))
        );
        if invalid && shells_leaving_a_closing_hair() != left {
            first = crate::session::settling_by(first, || by(ShellRules::ClosingHairs), stands);
        }
        crate::session::settling_by(first, || by(ShellRules::TouchingWalls), stands)
    });
    if !turned_aside {
        return first;
    }
    let over = || crate::session::stepping_over_meetings(|| by(ShellRules::Usual));
    crate::session::settling_by(first, over, stands)
}

std::thread_local! {
    static LEFT_A_CLOSING_HAIR: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many shells this thread has asked for so far that left a hair of an offset closing to a
/// point: the only ones [`ShellRules::ClosingHairs`] makes otherwise. Compared before and after a
/// call, it says whether that call was one.
#[must_use]
pub fn shells_leaving_a_closing_hair() -> u64 {
    LEFT_A_CLOSING_HAIR.with(std::cell::Cell::get)
}

/// The rules a shell's offset is made by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellRules {
    /// Those of every offset.
    Usual,
    /// With the rules for a curved wall that touches its neighbours at a corner of four faces
    /// ([`Kernel::with_touching_wall_rules`], solidcore#3776). They build shells the usual rules
    /// refuse and refuse or change others, so they are for a shell [`Self::Usual`] refused.
    TouchingWalls,
    /// With each hair of a trimmed offset that closes to a point carried on until it does not
    /// ([`Kernel::with_closing_hairs`], solidcraft#40953). That moves where the walls beside it
    /// meet, and some shells the usual rules build are refused with it, so it is for a shell
    /// [`Self::Usual`] refused, and only one that left such a hair
    /// ([`shells_leaving_a_closing_hair`]).
    ClosingHairs,
}

/// [`shell_with`] by one set of `rules`, with what it made otherwise than asked ([`ShellNotes`]).
///
/// # Errors
/// Those of [`shell_with`]; [`Error::Unsupported`] by [`ShellRules::TouchingWalls`] for a body
/// they shell as the usual rules do ([`Body::curved_wall_at_four_face_corner`]).
pub fn shell_noted(
    body: &Body,
    order: &Order,
    open: &[usize],
    thickness: f64,
    contract: Contract,
    rules: ShellRules,
) -> Result<ShellNotes> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    let mut notes = ShellNotes::default();
    let mut left = false;
    let touching = rules == ShellRules::TouchingWalls;
    let done = with_body_proof("SmApiShellBrepFull", body, |k, b, proof, kept| {
        if touching && !curved_wall_at_four_face_corner(b)? {
            return Ok(Err(Error::Unsupported(
                "the rules for a touching wall, on a body with no curved wall at a corner of four faces",
            )));
        }
        let open = match faces_of(b, order, open) {
            Ok(f) => f,
            Err(e) => return Ok(Err(e)),
        };
        // (the input's proof taken where the body holds one that stands)
        let expect = Expect::under(k, b, proof, contract)?;
        // a closed manifold body that is no solid (facing in, or invalid) has no inside the
        // room test can read off its faces
        if is_manifold_solid(b)? && !expect.solid() {
            return Ok(Err(Error::Argument));
        }
        #[allow(
            clippy::float_arithmetic,
            reason = "the asked thickness's size: a sign, not geometry"
        )]
        let inward = -thickness;
        // A uniform prism opened at one end face: the body less the prism of its section moved
        // in by the wall, in closed form, where the kernel proves the route covers it
        // (`prism_shell`); every other shell as before.
        if thickness < 0.0 && expect.solid() {
            if let Some(made) = solidcore::prism::shell::prism_shell(k, b, &open, inward)? {
                return match contract {
                    Contract::Proved => replace_keeping(k, b, made, expect, kept),
                    Contract::Closed => replace_closed(k, b, made, expect),
                };
            }
        }
        if thickness < 0.0 && expect.solid() {
            // Proved: the expect proved the input a valid solid facing out just now. Closed: the
            // input counts as a solid by its topology (the contract), so its orientation is
            // taken as given, as a boolean or a blend under Closed takes its operands'; proving
            // it here cost the certified volume sign and a validity check on every shell
            // (T-5017: a third of a refusal) and stood for no proof the caller asked for
            let room = room_of_proved(k, b, &open, inward)?;
            if let Err(e) = room {
                return Ok(Err(e));
            }
        }
        // (solidcraft#29727) an inward wall with no face open bounds a cavity of its own, a
        // region more than the solid had: without one the offset's walls were lost
        let closed_inset = thickness < 0.0 && open.is_empty() && expect.solid();
        let regions = b.regions().iter().count();
        k.narrow_gaps.close(crate::session::gap_closing());
        let made = if touching {
            k.with_touching_wall_rules(|k| shell_brep_full_noted(k, b, thickness, &open))
        } else {
            let (made, hair_left) = k.with_closing_hairs(rules == ShellRules::ClosingHairs, |k| {
                shell_brep_full_noted(k, b, thickness, &open)
            });
            left = hair_left;
            made
        };
        if k.narrow_gaps.met() {
            crate::session::note_narrow_gaps();
        }
        k.narrow_gaps
            .close(solidcore::kernel::GapClosing::default());
        match made {
            Ok(s) if closed_inset && s.made.regions().iter().count() <= regions => {
                Ok(Err(Error::Internal(
                    "SmApiShellBrepFull: the closed shell came out with no cavity".into(),
                )))
            }
            Ok(mut s) => {
                short_ended_trims_healed(k, &mut s.made)?;
                notes = s.notes;
                // (solidcraft#38713) a hollow that meets a pocket along an edge still does
                let expect = if s.by_shell {
                    expect.touching()
                } else {
                    expect
                };
                match contract {
                    Contract::Proved => replace_keeping(k, b, s.made, expect, kept),
                    Contract::Closed => replace_closed(k, b, s.made, expect),
                }
            }
            Err(e) => Ok(Err(status(e, &in_order(order)))),
        }
    });
    if left {
        LEFT_A_CLOSING_HAIR.with(|n| n.set(n.get().wrapping_add(1)));
    }
    done??;
    Ok(notes)
}

/// Heals the trims of a shell's result that turn too sharply for the check in a last step shorter
/// than their edge's tolerance ([`heal_short_ended_trims`], solidcraft#40953): the walls cut each
/// other along traces, and one can end a hair short of its corner. A trim that passes is left as
/// it is, and one that cannot be healed is left to the check.
///
/// # Errors
/// Cancellation.
fn short_ended_trims_healed(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<()> {
    match edit_brep(k, b, |k, b, scope| heal_short_ended_trims(k, b, scope.env)) {
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(()),
    }
}

/// Whether four faces or more meet at a vertex of `b`, one of them curved: where the rules of
/// [`Kernel::with_touching_wall_rules`] can offset the body otherwise than without them.
fn curved_wall_at_four_face_corner(b: &Brep) -> solidcore::Result<bool> {
    for &v in b.vertex_list() {
        let at = solidcore::topology::vertex::faces(b, v)?;
        if at.len() < 4 {
            continue;
        }
        for f in at {
            let surface = b.face(f)?.surface.as_ref();
            if surface.is_some_and(|s| !matches!(s.kind(), SurfaceKind::Plane(_))) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The faces of the solid or surface body `body` with record indices `faces` (through `order`, its
/// record's [`Order`]) moved `distance` along their outward normals (negative: inward; a surface
/// body's along their own normals): each gets its surface's offset and the faces around it are
/// extended or trimmed to meet it; the tangent blends on them follow. A hole or pocket among the
/// faces that they fill as they move out (a bore moved by its radius or more) is gone.
///
/// # Errors
/// [`Error::Argument`] for a distance not finite, zero or past 1e6, no faces, an index past the
/// faces, repeated or naming a face the body does not have, or a body that is not a valid solid
/// facing out, nor a surface body with a free edge; [`Error::NoRoom`] for faces moved in so far that
/// the kernel's room test shows no material behind them, or a blend that no longer fits;
/// [`Error::Unsupported`] for a blend that cannot be put back as it was, or a surface body whose
/// faces would not stay joined as they were; [`Error::NotExact`] for one that needs a continuation that cannot be made exactly;
/// [`Error::BlendsNotFollowed`] for either of the last two where the kernel says why;
/// [`Error::NoEffect`] for a move that moved nothing; the kernel's other refusals.
pub fn offset_faces(body: &Body, order: &Order, faces: &[usize], distance: f64) -> Result<()> {
    offset_faces_with(body, order, faces, distance, Contract::Proved).map(|_| ())
}

/// The axis of a round: a point on it and its direction.
pub type RoundAxis = ([f64; 3], [f64; 3]);

/// [`offset_faces`] under `contract`. [`Contract::Proved`] is [`offset_faces`]'s own: the input
/// proved a valid solid facing out before the move, and the result proved so too. Under
/// [`Contract::Closed`] the input counts as a solid by its topology, its orientation taken as
/// given (as [`shell_with`] and a boolean under Closed take theirs), and the result is given by
/// the topology test alone ([`finish_closed`]), for a caller that checks the result itself
/// (SolidCraft checks every feature's body once): no proof is made of either.
///
/// Under either, a surface body (a body with free edges) moves its faces along their own normals
/// and stays the same faces joined in the same pieces round the same rims (`move_sheet_faces`).
/// That reads its topology, as [`Contract::Closed`] does a solid's: whether a moved face now crosses
/// another is for a caller that checks the result itself.
///
/// Returns the axes, each a point on it and its direction, of the cylinders, cones, spheres and
/// tori beside the faces that the move extended and that are on their own surface again in the
/// result.
///
/// # Errors
/// Those of [`offset_faces`], the result's under `contract`; under [`Contract::Closed`] a
/// closed manifold input is not refused for failing the validity check or facing in.
pub fn offset_faces_with(
    body: &Body,
    order: &Order,
    faces: &[usize],
    distance: f64,
    contract: Contract,
) -> Result<Vec<RoundAxis>> {
    if !distance_ok(distance) || faces.is_empty() {
        return Err(Error::Argument);
    }
    let mut rounds_kept = Vec::new();
    with_body_proof("OffsetFaces", body, |k, b, proof, kept| {
        let picked = match faces_of(b, order, faces) {
            Ok(f) => f,
            Err(e) => return Ok(Err(e)),
        };
        // (the input's proof taken where the body holds one that stands; Closed: the topology)
        let expect = Expect::under(k, b, proof, contract)?;
        // a solid facing out: a manifold body facing in has no inside to move faces into. A surface
        // body has none either, and its faces move by the general move alone (#38616): the room
        // test, the rings and the retries below all read or build a solid.
        if !expect.solid() {
            let sheet = SheetShape::of(b)?;
            if !sheet.is_open() {
                return Ok(Err(Error::Argument));
            }
            let moved = match move_sheet_faces(k, b, order, &picked, distance, sheet)? {
                Ok(rounds) => rounds,
                Err(e) => return Ok(Err(e)),
            };
            rounds_kept.extend(moved);
            let moved = std::mem::take(b);
            return match contract {
                Contract::Proved => replace_keeping(k, b, moved, expect, kept),
                Contract::Closed => replace_closed(k, b, moved, expect),
            };
        }
        // faces moved in: the body must reach deeper than the move behind them
        if distance < 0.0 {
            #[allow(
                clippy::float_arithmetic,
                reason = "the asked distance's size: a sign, not geometry"
            )]
            let inward = -distance;
            // (Proved: the expect above proved the body, or read its proof, so it is not proved
            // again; Closed: its orientation is taken as given)
            if let Err(e) = bare(room_answer(
                face_offset_room_of_proved(k, b, &picked, inward)?,
                inward,
            )) {
                return Ok(Err(e));
            }
        }
        // (#27064) a whole cylinder wall between two planes square to its axis (a drilled hole,
        // a turned boss) moves by one Boolean with the ring between its radii, not by the
        // general move's intersections over the whole body. Anything else (the ring's guards
        // answer `None` before building) moves the general way, and so does a ring that fails
        // once built (`ring_failed`): its edit is rolled back with the body, so the general move
        // starts from the body as it was, and the ring never refuses a wall the general move
        // would move. A cancelled call, or one out of fuel, stops there.
        // A whole torus (one face) moved past its hole: the solid's every face moved, so the
        // move is the solid's offset, trimmed at the axis as [`offset_solid`] trims it (the
        // general move keeps the tube crossing itself through the axis, and is refused). The
        // face made keeps the moved face's attributes, as a face the general move moves does.
        if let [f] = picked.as_slice() {
            if let Some(mut made) = torus_grown_past_its_hole(k, b, distance)? {
                carry_face_attributes(b, *f, &mut made)?;
                return match contract {
                    Contract::Proved => replace_keeping(k, b, made, expect, kept),
                    Contract::Closed => replace_closed(k, b, made, expect),
                };
            }
        }
        // (solidcraft#38844) a closed hollow that touches another cut where the faces move: the
        // two corners part, so the hollow moves as a solid of its own
        // (where that fails or is refused, `b` is as it was, and the general move has its turn)
        match offset_faces_by_shell(k, b, &picked, distance) {
            Ok(None) => {}
            Ok(Some(made)) => {
                let placed = match contract {
                    Contract::Proved => replace_keeping(k, b, made, expect, kept),
                    Contract::Closed => replace_closed(k, b, made, expect),
                };
                match placed {
                    Ok(Ok(())) => return Ok(Ok(())),
                    Ok(Err(e)) => {
                        if let Some(stop) = ring_failed(e) {
                            return Ok(Err(stop));
                        }
                    }
                    Err(e) => {
                        if let Some(stop) = ring_failed(status(e, &in_order(order))) {
                            return Ok(Err(stop));
                        }
                    }
                }
            }
            Err(e) => return Ok(Err(status(e, &in_order(order)))),
        }
        // (solidcraft#43144) a flat face takes the curvature fillets beside it along as they are:
        // their section is no circle, so the general move cannot put them back
        if let [f] = picked.as_slice() {
            match slid_beside_fillets(k, b, *f, distance, contract, expect, kept) {
                Ok(Ok(None)) => {}
                Ok(Ok(Some(axes))) => {
                    rounds_kept = axes;
                    return Ok(Ok(()));
                }
                Ok(Err(stop)) => return Ok(Err(stop)),
                Err(e) => {
                    if let Some(stop) = ring_failed(status(e, &in_order(order))) {
                        return Ok(Err(stop));
                    }
                }
            }
        }
        let ring = match picked.as_slice() {
            [f] => match solidcore::topology::brep::local_operation::offset_complete_cylinder(
                k, b, *f, distance,
            ) {
                Ok(found) => found.is_some(),
                Err(e) => match ring_failed(status(e, &in_order(order))) {
                    Some(stop) => return Ok(Err(stop)),
                    None => false,
                },
            },
            _ => false,
        };
        if !ring {
            // (not upstream) a wall that holes on its rim cut into arcs, for the retry below; where
            // it cannot be read there is none, and only a stop ends the call
            let cut = match solidcore::topology::brep::local_operation::cut_cylinder_wall(
                k, b, &picked, distance,
            ) {
                Ok(found) => found,
                Err(e) => match ring_failed(status(e, &in_order(order))) {
                    Some(stop) => return Ok(Err(stop)),
                    None => None,
                },
            };
            // (the general move leaves its B-rep unspecified where it fails: the retries below
            // start from this copy of the body as it was, its rounds' definitions with it
            // for the one that fills holes; the others read a copy without them, as they did)
            let before = b.clone_standing_for_self_keeping_definitions()?;
            let mut exec = OffsetFacesExecutive::new();
            if let Err(e) = exec.offset_faces(k, b, &picked, distance) {
                let cancelled = e.is_cancelled();
                let refused =
                    faces_move_refused(&exec).unwrap_or_else(|| status(e, &in_order(order)));
                *b = before.clone_standing_for_self()?;
                // (not upstream) several complete cylinder walls whose rings reach each other
                // (two holes grown until they merge): the general move leaves the walls that
                // cross uncut and is refused; they move by their rings together instead
                let rings = picked.len() > 1
                    && match solidcore::topology::brep::local_operation::offset_complete_cylinders(
                        k, b, &picked, distance,
                    ) {
                        Ok(found) => found.is_some(),
                        Err(e) => match ring_failed(status(e, &in_order(order))) {
                            Some(stop) => return Ok(Err(stop)),
                            None => false,
                        },
                    };
                // (not upstream) the wall moved past the holes that cut it: its ring is taken
                // away, or added less the holes
                let past_holes = !rings
                    && match cut.map(|wall| wall.offset(k, b)) {
                        Some(Ok(())) => true,
                        Some(Err(e)) => match ring_failed(status(e, &in_order(order))) {
                            Some(stop) => return Ok(Err(stop)),
                            None => false,
                        },
                        None => false,
                    };
                // (not upstream) holes and pockets the moved faces grow into and fill: the body
                // with them filled moves in its place (`filled_holes`)
                let filled = if cancelled || rings || past_holes {
                    None
                } else {
                    match fill_narrow_holes(k, &before, &picked, distance) {
                        Ok(found) => found,
                        Err(e) => return Ok(Err(status(e, &in_order(order)))),
                    }
                };
                let grown = match filled {
                    Some((mut filled, left)) => {
                        let mut again = OffsetFacesExecutive::new();
                        match again.offset_faces(k, &mut filled, &left, distance) {
                            Ok(()) => {
                                *b = filled;
                                exec = again;
                                true
                            }
                            Err(e) if e.is_cancelled() => {
                                return Ok(Err(status(e, &in_order(order))))
                            }
                            Err(_) => false,
                        }
                    }
                    None => false,
                };
                if !rings && !past_holes && !grown {
                    // (not upstream) an end of a uniform prism is built again from the prism's
                    // section, with no surfaces intersected: walls that meet at a few degrees
                    // cross too poorly for the general move's check
                    let made = if cancelled {
                        None
                    } else {
                        match solidcore::prism::end_move::prism_end_move(k, b, &picked, distance) {
                            Ok(made) => made,
                            Err(e) => return Ok(Err(status(e, &in_order(order)))),
                        }
                    };
                    return match (made, contract) {
                        (Some(made), Contract::Proved) => replace_keeping(k, b, made, expect, kept),
                        (Some(made), Contract::Closed) => replace_closed(k, b, made, expect),
                        (None, _) => Ok(Err(refused)),
                    };
                }
            }
            rounds_kept.extend(round_axes(&exec));
        }
        let moved = std::mem::take(b);
        match contract {
            Contract::Proved => replace_keeping(k, b, moved, expect, kept),
            Contract::Closed => replace_closed(k, b, moved, expect),
        }
    })??;
    Ok(rounds_kept)
}

/// The faces `picked` of the surface body `b`, whose shape is `sheet`, moved `distance` along their
/// own normals (#38616) by the general move ([`OffsetFacesExecutive`]) a solid's faces take: a face
/// beside a moved one is extended or trimmed on its own surface to meet it, and a round between the
/// two that ends on other faces follows at its radius. Where a moved face has a free edge, the edge
/// goes with the face; the free edges of the faces beside it run on along themselves to the moved
/// face.
///
/// What it made is held to the shape the body had ([`SheetShape::kept_by`]) and its free edges to the
/// way they ran ([`FreeEdges`]), which stands in for the test a solid's result gets. Returns the
/// axes of the rounds the move extended, as [`offset_faces_with`].
///
/// # Errors
/// [`Error::Unsupported`] for a body with three faces at an edge, or some faces of which close round
/// a region, and for a result of another shape; [`Error::BlendsNotFollowed`] for a round on a moved
/// face that ends at a free edge; the move's other refusals. The caller puts the body back.
fn move_sheet_faces(
    k: &mut Kernel,
    b: &mut Brep,
    order: &Order,
    picked: &[FaceId],
    distance: f64,
    sheet: SheetShape,
) -> solidcore::Result<Result<Vec<RoundAxis>>> {
    if !sheet.is_plain() {
        return Ok(Err(Error::Unsupported(SHEET_BRANCHES)));
    }
    let mut free = FreeEdges::marked(b)?;
    let mut exec = OffsetFacesExecutive::new();
    if let Err(e) = exec.offset_faces(k, b, picked, distance) {
        return Ok(Err(
            faces_move_refused(&exec).unwrap_or_else(|| status(e, &in_order(order)))
        ));
    }
    if !sheet.kept_by(&SheetShape::of(b)?) {
        return Ok(Err(Error::Unsupported(SHEET_COMES_APART)));
    }
    if free.turned_in(k, b, distance.abs())? {
        return Ok(Err(Error::Unsupported(SHEET_EDGE_TURNED)));
    }
    Ok(Ok(round_axes(&exec)))
}

/// Why [`move_sheet_faces`] refuses a surface body before the move.
const SHEET_BRANCHES: &str = "a surface body where three or more faces meet at an edge, or some \
                              of whose faces close round a space; split the body there first, \
                              then move the face";

/// Why [`move_sheet_faces`] refuses what the move made.
const SHEET_COMES_APART: &str = "the faces beside the moved one no longer meet it all along the \
                                 edges they share, up to the surface body's free edges, or one \
                                 of them closes; try another distance";

/// Why [`move_sheet_faces`] refuses a free edge that comes out as the rest of its closed curve.
const SHEET_EDGE_TURNED: &str = "a free edge of the surface body comes out running the other way \
                                 round its curve; try another distance";

/// The axes of the rounds `exec`'s move extended ([`OffsetFacesExecutive::rounds_kept`]).
fn round_axes(exec: &OffsetFacesExecutive) -> Vec<RoundAxis> {
    exec.rounds_kept()
        .iter()
        .map(|(at, dir)| ([at.x, at.y, at.z], [dir.x, dir.y, dir.z]))
        .collect()
}

/// Gives every face of `made` the attributes face `f` of `b` carries: `made` is built in `f`'s
/// place, so it carries what rides on `f` (its tags among them), as a face a local operation
/// moves keeps them.
///
/// # Errors
/// The kernel's, from the face walk and the attribute writes.
fn carry_face_attributes(b: &Brep, f: FaceId, made: &mut Brep) -> solidcore::Result<()> {
    // (a copy as the kernel's propagation places one: no users yet; a temporary one is not
    // passed on)
    let carried: Vec<Attribute> = b
        .entity_attributes(EntityRef::Face(f))
        .into_iter()
        .filter(|(_, a)| a.behavior() != Behavior::Temp)
        .map(|(_, a)| a.make_copy())
        .collect();
    for g in solidcore::topology::brep::p1::faces(made, None)? {
        for a in &carried {
            made.add_attribute(EntityRef::Face(g), a.make_copy())?;
        }
    }
    Ok(())
}

/// Rotate one face's supporting surface about `axis` through `origin` by `angle` radians,
/// then translate it. Lengths are in mm. The remaining faces stay on their supports and
/// extend or trim to meet it, except the fillets in the inside corners of a flat face moved
/// straight out, or straight in where the body reaches deeper behind the face than the move: they
/// follow it at their sizes, as in [`offset_faces`]. The curvature fillets beside a flat face moved
/// straight out or in follow it too, as they are, where nothing is in the way; one that the moved
/// plane still crosses is trimmed there instead where that leaves no strip of wall. Returns `false`
/// without rebuilding for an invariant support.
///
/// # Errors
/// [`Error::Argument`] for an invalid record face, a body that is not an outward solid,
/// or invalid motion parameters; the local operation's refusal or a result that fails
/// the solid check. A failure rolls back the edit, including topology and provenance.
pub fn transform_face(
    body: &Body,
    order: &Order,
    face: usize,
    translate: [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    angle: f64,
) -> Result<bool> {
    transform_face_with(
        body,
        order,
        face,
        Motion {
            translate,
            origin,
            axis,
            angle,
        },
        Contract::Proved,
    )
}

/// A face's motion for [`transform_face_with`]: rotated about `axis` through `origin` by `angle`
/// radians, then moved by `translate` (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// The move after the turn.
    pub translate: [f64; 3],
    /// A point on the turn's axis.
    pub origin: [f64; 3],
    /// The turn's axis.
    pub axis: [f64; 3],
    /// The turn, in radians.
    pub angle: f64,
}

/// (rounds a move leaves behind: [`rounds_left_on_edges`])
impl crate::session::Answer for Vec<(usize, Option<usize>)> {}

/// The faces of `body`, by record index, that look like a round resting on a sharp edge and that a
/// move of `faces` would leave behind (solidcraft#42589): the wall the round is tangent to, the
/// ledge it rests on the edge of, or the face past that edge moves, along its normal or, with
/// `motion`, by it. Whether such a face is a fillet's, and no arc somebody drew, the caller knows.
/// With each the one of `faces` that holds the edge, none where the wall moves: a round that a later
/// cut ended at that face looks the same, and the caller knows that too.
///
/// # Errors
/// [`Error::Argument`] for an index past the faces; the kernel's failures.
pub fn rounds_left_on_edges(
    body: &Body,
    order: &Order,
    faces: &[usize],
    motion: Option<Motion>,
) -> Result<Vec<(usize, Option<usize>)>> {
    const CALL: &str = "RoundsLeftOnEdges";
    let picked = faces
        .iter()
        .map(|&f| order::face(order, f))
        .collect::<Result<Vec<_>>>()?;
    let near = read_body(CALL, body, |k, b| {
        let near = may_rest_on_edges(k, b, &picked)?;
        Ok(near
            .iter()
            .filter_map(|n| order.faces.iter().position(|f| f == n))
            .collect::<Vec<usize>>())
    })?;
    if near.is_empty() {
        return Ok(Vec::new());
    }
    let motion = motion
        .map(|m| {
            FaceMotion::new(
                Vec3::from_array(m.translate),
                Vec3::from_array(m.origin),
                Vec3::from_array(m.axis),
                m.angle,
            )
        })
        .transpose()
        .map_err(|_| Error::Argument)?;
    // (whether two faces meet smoothly is read with trims the body may lack, on a copy)
    let (copy, order) = body.copy_with_order(order)?;
    let face = |f: &usize| order::face(&order, *f);
    let picked = faces.iter().map(face).collect::<Result<Vec<_>>>()?;
    let near = near.iter().map(face).collect::<Result<Vec<_>>>()?;
    with_body(CALL, &copy, |k, b| {
        let onto = match (&motion, picked.as_slice()) {
            (Some(motion), [one]) => match transformed_face_surface(k, b, *one, motion)? {
                Some(moved) => Some(moved.surface),
                None => return Ok(Vec::new()),
            },
            _ => None,
        };
        let left = rounds_left_on_edges_of(k, b, &near, &picked, onto.as_ref())?;
        let place = |n: FaceId| order.faces.iter().position(|&f| f == n);
        Ok(left
            .into_iter()
            .filter_map(|(round, by)| Some((place(round)?, by.and_then(place))))
            .collect())
    })
}

/// [`transform_face`] under `contract`. [`Contract::Proved`] is [`transform_face`]'s own: the
/// input proved a valid solid facing out, and the result proved so too. Under
/// [`Contract::Closed`] the input counts as a solid by its topology, its orientation taken as
/// given, and the result is given by the topology test alone ([`finish_closed`]), for a caller
/// that checks the result itself: no proof is made of either.
///
/// # Errors
/// Those of [`transform_face`], the result's under `contract`; under [`Contract::Closed`] a
/// closed manifold input is not refused for failing the validity check or facing in.
pub fn transform_face_with(
    body: &Body,
    order: &Order,
    face: usize,
    motion: Motion,
    contract: Contract,
) -> Result<bool> {
    match transform_face_once(body, order, face, motion, contract) {
        Err(Error::OffsetRefused {
            face: named,
            why: OffsetRefusal::EdgeVanishes { closes: None },
        }) => Err(Error::OffsetRefused {
            face: named,
            why: OffsetRefusal::EdgeVanishes {
                closes: edge_closes(body, order, face, motion).map(Box::new),
            },
        }),
        other => other,
    }
}

/// Which edge of `body` closes first as record face `face` moves by `motion`, and at which
/// fraction of the move, from [`local_events`] on the input (DM-1.1 of
/// tangency-labs/solidcraft#16449): for a refusal that says an edge closes to name it. `None`
/// where the events show no edge that closes, or a read fails: the refusal then keeps its
/// plain words.
fn edge_closes(body: &Body, order: &Order, face: usize, motion: Motion) -> Option<EdgeCloses> {
    keeping_failure(|| edge_closes_read(body, order, face, motion))
}

/// `read` run with the failure code and kernel words the last failed call left put back after
/// it: the reads that name a refused move's edge are calls of their own, and one that fails
/// must not leave its failure in place of the refusal's, which the application reports.
fn keeping_failure<T>(read: impl FnOnce() -> Option<T>) -> Option<T> {
    let failed = crate::session::failed_so_far();
    let found = read();
    crate::session::failure_back(failed);
    found
}

/// [`edge_closes`]'s reads.
fn edge_closes_read(body: &Body, order: &Order, face: usize, motion: Motion) -> Option<EdgeCloses> {
    let found = local_events(body, order, &[face], motion).ok()?;
    let (edge, at) = found.events.iter().find_map(|e| match e.kind {
        EventKind::EdgeVanishes { edge } => Some((edge, e.t)),
        _ => None,
    })?;
    let [(a, _), (b, _)] =
        crate::blend::edge_faces_along_ordered(body, order, edge, [0.0, 0.0, 1.0]).ok()?;
    let middle = body.edge_middle(order, edge).ok()?;
    let Motion {
        translate,
        origin,
        axis,
        angle,
    } = motion;
    let motion = FaceMotion::new(
        Vec3::from_array(translate),
        Vec3::from_array(origin),
        Vec3::from_array(axis),
        angle,
    )
    .ok()?;
    let (low, low_turn) = motion.reach(at[0]);
    let (high, high_turn) = motion.reach(at[1]);
    let (distance, angle) = motion.reach(1.0);
    let (moved, turned) = ([low, high], [low_turn, high_turn]);
    Some(EdgeCloses {
        edge,
        faces: [a, b],
        middle,
        at,
        moved,
        distance,
        turned,
        angle,
    })
}

/// The ways [`transform_face`] moves a flat face straight with what lies beside it, before it moves
/// the face by itself.
#[derive(Clone, Copy)]
enum FlatMove {
    /// The fillets in its inside corners taken off and put back ([`moved_with_fillets`]).
    Refilleted,
    /// The pieces of fillet in its inside corners moved with it ([`slid_with_fillets`]).
    SlidWithFillets,
    /// The curvature fillets beside it, and those pieces, moved with it
    /// ([`slid_with_curvature_fillets`]).
    Slid,
    /// By itself, where it ends on what is beside it ([`moved_trimming`]).
    Trimming,
}

/// [`transform_face_with`] as built, its refusal as the local operation gives it.
fn transform_face_once(
    body: &Body,
    order: &Order,
    face: usize,
    motion: Motion,
    contract: Contract,
) -> Result<bool> {
    let Motion {
        translate,
        origin,
        axis,
        angle,
    } = motion;
    let picked = order::face(order, face)?;
    let motion = FaceMotion::new(
        Vec3::from_array(translate),
        Vec3::from_array(origin),
        Vec3::from_array(axis),
        angle,
    )
    .map_err(|_| Error::Argument)?;
    with_body_proof("TransformFace", body, |k, b, proof, kept| {
        if !b.face_list().contains(&picked) {
            return Ok(Err(Error::Argument));
        }
        let expect = Expect::under(k, b, proof, contract)?;
        if !expect.solid() {
            return Ok(Err(Error::Argument));
        }
        let moved = match transformed_face_surface(k, b, picked, &motion) {
            Ok(Some(s)) => s,
            Ok(None) => return Ok(Ok(false)),
            Err(e) => return Ok(Err(status(e, &in_order(order)))),
        };
        // (solidcraft#37981, solidcraft#42585) a flat face moved straight out or in takes the
        // fillets in its inside corners along, as Offset Face does: left where they were, they
        // stood in a pit as deep as the move, or on a step as high as it, which nobody modelled.
        // A fillet that cannot be taken along leaves the move as without this, and so do a turn
        // and a move in that Offset Face has no room for, whose results designs already hold.
        if angle == 0.0 && matches!(moved.surface.kind(), SurfaceKind::Plane(_)) {
            let by = Vec3::from_array(translate);
            // (solidcraft#43144) beside a curvature fillet the face moved by itself, or with the
            // round fillets only, left it on a strip of wall
            let beside = b.with_rollback(|b| curvature_fillets_beside(k, b, picked, by), |_| false);
            let ways: &[FlatMove] = match beside {
                Err(e) if e.is_cancelled() => return Ok(Err(status(e, &in_order(order)))),
                Err(_) | Ok(None) => &[FlatMove::Refilleted, FlatMove::SlidWithFillets],
                Ok(Some(false)) => &[FlatMove::Slid, FlatMove::Refilleted],
                // (it ends on each of them: what lies in its inside corners still comes first)
                Ok(Some(true)) => &[
                    FlatMove::Refilleted,
                    FlatMove::SlidWithFillets,
                    FlatMove::Trimming,
                    FlatMove::Slid,
                ],
            };
            for way in ways {
                let onto = &moved.surface;
                let made = match way {
                    FlatMove::Refilleted => {
                        moved_with_fillets(k, b, picked, by, onto, contract, expect, kept)
                    }
                    // (solidcraft#38382, solidcraft#42585) a slot or a notch through the fillet
                    // stops that: the flat and the pieces of fillet beside it then move as one,
                    // out or in, where nothing is in the way
                    FlatMove::SlidWithFillets => {
                        slid_with_fillets(k, b, picked, by, contract, expect, kept)
                    }
                    FlatMove::Slid => {
                        slid_with_curvature_fillets(k, b, picked, by, contract, expect, kept)
                            .map(|slid| slid.map(|rounds| rounds.is_some()))
                    }
                    FlatMove::Trimming => {
                        moved_trimming(k, b, picked, onto, contract, expect, kept)
                    }
                };
                match made {
                    Ok(Ok(false)) => {}
                    Ok(stop) => return Ok(stop),
                    Err(e) if e.is_cancelled() => return Ok(Err(status(e, &in_order(order)))),
                    Err(_) => {}
                }
            }
        }
        // (solidcraft#41254) a round face that runs smoothly into a wall the move runs along, a
        // half ball on a pin or a slot's half-round bottom, touches that wall and does not cross
        // it: it is moved as it is, and the wall gets longer or shorter.
        let slid = angle == 0.0
            && !matches!(moved.surface.kind(), SurfaceKind::Plane(_))
            && match slide_face(k, b, picked, Vec3::from_array(translate)) {
                Ok(slid) => slid,
                Err(e) => return Ok(Err(status(e, &in_order(order)))),
            };
        if !slid {
            if let Err(e) = local_operation_moved(k, b, picked, moved) {
                return Ok(Err(status(e, &in_order(order))));
            }
        }
        let moved = std::mem::take(b);
        Ok(match contract {
            Contract::Proved => replace_keeping(k, b, moved, expect, kept)?,
            Contract::Closed => replace_closed(k, b, moved, expect)?,
        }
        .map(|()| true))
    })?
}

/// Moves the flat face `picked` of `b` by `by`, straight out of the body or into it, onto `surface`
/// with the fillets in its inside corners following ([`OffsetFacesExecutive::inside_corners`]):
/// taken off, the face moved, put back at their sizes. Into the body only where it reaches deeper
/// behind the face than the move, as [`offset_faces`] asks before it moves a face in
/// ([`face_offset_room_of_proved`]): a pocket's floor moved onto or through the underside is no
/// face offset, and moves as without this, to a through hole (solidcraft#36367). `false`, with `b`
/// as it came in, where the move does not take the face off its plane, no such fillet is beside
/// the face, a piece of one stands cut free of it ([`fillet_cut_free`]), a move in has no such
/// room, or the body made does not meet `expect` under `contract`;
/// the operation's error only where the check of the body made was cancelled or ran out of fuel.
///
/// # Errors
/// The kernel's, from finding the fillets, the room test, the move or the proof; `b` is then as it
/// came in.
#[allow(clippy::too_many_arguments)] // the call's own state, handed on
fn moved_with_fillets(
    k: &mut Kernel,
    b: &mut Brep,
    picked: FaceId,
    by: Vec3,
    surface: &Surface,
    contract: Contract,
    expect: Expect,
    kept: &mut Proof,
) -> solidcore::Result<Result<bool>> {
    let out = outward_move(k, b, picked, by)?;
    if out.abs() <= b.tolerance() {
        return Ok(Ok(false));
    }
    b.with_rollback(
        |b| {
            let mut exec = OffsetFacesExecutive::inside_corners();
            let tol = b.tolerance();
            let found = exec.collect(k, b, &[picked], tol)?;
            if found.is_empty() {
                return Ok(Ok(false));
            }
            // (tangency-labs/solidcraft#43159 review) a piece of such a fillet that slots cut free
            // of the flat is none of those found: the move would leave it where it was
            let taken: Vec<FaceId> = found.iter().filter_map(|x| x.blend).collect();
            if fillet_cut_free(k, b, picked, &taken)? {
                return Ok(Ok(false));
            }
            if out < 0.0 {
                let inward = out.abs();
                let room = face_offset_room_of_proved(k, b, &[picked], inward)?;
                if room_answer(room, inward).is_err() {
                    return Ok(Ok(false));
                }
            }
            exec.move_onto(k, b, &[picked], vec![surface.copy(k)?])?;
            settled(k, b, contract, expect, kept)
        },
        |r| matches!(r, Ok(Ok(true))),
    )
}

/// Moves the flat face `picked` of `b` by `by`, out or in, as one with the pieces of fillet in its
/// inside corners ([`slide_with_fillets`]). `false`, with `b` as it came in, where that move does
/// not apply or the body made does not meet `expect` under `contract`; the operation's error only
/// where the check of the body made was cancelled or ran out of fuel.
///
/// # Errors
/// The kernel's, from finding the fillets, the move or the proof; `b` is then as it came in.
fn slid_with_fillets(
    k: &mut Kernel,
    b: &mut Brep,
    picked: FaceId,
    by: Vec3,
    contract: Contract,
    expect: Expect,
    kept: &mut Proof,
) -> solidcore::Result<Result<bool>> {
    b.with_rollback(
        |b| {
            if !slide_with_fillets(k, b, picked, by)? {
                return Ok(Ok(false));
            }
            settled(k, b, contract, expect, kept)
        },
        |r| matches!(r, Ok(Ok(true))),
    )
}

/// Moves the flat face `picked` of `b` by `by` as one with the curvature fillets beside it and the
/// pieces of fillet in its inside corners ([`slide_with_curvature_fillets`]): the axes of the round
/// walls it extended, as [`offset_faces_with`] returns them. `None`, with `b` as it came in, where
/// that move does not apply, or the body made has other than as many faces, edges and vertices as
/// before, or does not meet `expect` under `contract`; the operation's error only where the check of
/// the body made was cancelled or ran out of fuel.
///
/// # Errors
/// The kernel's, from finding the fillets, the move or the proof; `b` is then as it came in.
fn slid_with_curvature_fillets(
    k: &mut Kernel,
    b: &mut Brep,
    picked: FaceId,
    by: Vec3,
    contract: Contract,
    expect: Expect,
    kept: &mut Proof,
) -> solidcore::Result<Result<Option<Vec<RoundAxis>>>> {
    b.with_rollback(
        |b| {
            let before = entity_counts(b);
            let Some(rounds) = slide_with_curvature_fillets(k, b, picked, by)? else {
                return Ok(Ok(None));
            };
            if entity_counts(b) != before {
                return Ok(Ok(None));
            }
            let axes = |(at, dir): (Vec3, Vec3)| (at.to_array(), dir.to_array());
            Ok(settled(k, b, contract, expect, kept)?
                .map(|stands| stands.then(|| rounds.into_iter().map(axes).collect())))
        },
        |r| matches!(r, Ok(Ok(Some(_)))),
    )
}

/// [`slid_with_curvature_fillets`] of the face `picked` of `b` moved `distance` out, for a flat face
/// with a curvature fillet beside it: `None`, with `b` as it came in, for any other face too.
///
/// # Errors
/// The kernel's, from finding the fillets, the move or the proof; `b` is then as it came in.
fn slid_beside_fillets(
    k: &mut Kernel,
    b: &mut Brep,
    picked: FaceId,
    distance: f64,
    contract: Contract,
    expect: Expect,
    kept: &mut Proof,
) -> solidcore::Result<Result<Option<Vec<RoundAxis>>>> {
    let Some(by) = straight_move(b, picked, distance)? else {
        return Ok(Ok(None));
    };
    let beside = b.with_rollback(|b| curvature_fillets_beside(k, b, picked, by), |_| false)?;
    if beside.is_none() {
        return Ok(Ok(None));
    }
    slid_with_curvature_fillets(k, b, picked, by, contract, expect, kept)
}

/// Moves the flat face `picked` of `b` onto `surface` by itself, where every face beside it is
/// only trimmed or continued to meet it: `false`, with `b` as it came in, where the body made has
/// other than as many faces, edges and vertices as before (a strip of wall between the moved face
/// and a fillet left where it was is a face more), or does not meet `expect` under `contract`; the
/// operation's error only where the check of the body made was cancelled or ran out of fuel.
///
/// # Errors
/// The kernel's, from the move or the proof; `b` is then as it came in.
fn moved_trimming(
    k: &mut Kernel,
    b: &mut Brep,
    picked: FaceId,
    surface: &Surface,
    contract: Contract,
    expect: Expect,
    kept: &mut Proof,
) -> solidcore::Result<Result<bool>> {
    b.with_rollback(
        |b| {
            let before = entity_counts(b);
            // (the support moved with no turn, as [`transformed_face_surface`] gives it)
            let onto = MovedSupport {
                surface: surface.copy(k)?,
                turned_over: false,
                as_asked: None,
            };
            local_operation_moved(k, b, picked, onto)?;
            if entity_counts(b) != before {
                return Ok(Ok(false));
            }
            settled(k, b, contract, expect, kept)
        },
        |r| matches!(r, Ok(Ok(true))),
    )
}

/// How many faces, edges and vertices `b` has.
fn entity_counts(b: &Brep) -> [usize; 3] {
    [
        b.face_list().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    ]
}

/// Whether `b`, just edited, meets `expect` under `contract`: kept then, as the call's result.
/// The operation's error only where the check was cancelled or ran out of fuel.
///
/// # Errors
/// The kernel's, from the check.
fn settled(
    k: &mut Kernel,
    b: &mut Brep,
    contract: Contract,
    expect: Expect,
    kept: &mut Proof,
) -> solidcore::Result<Result<bool>> {
    let moved = std::mem::take(b);
    let made = match contract {
        Contract::Proved => replace_keeping(k, b, moved, expect, kept)?,
        Contract::Closed => replace_closed(k, b, moved, expect)?,
    };
    Ok(match made {
        Ok(()) => Ok(true),
        Err(e) => ring_failed(e).map_or(Ok(false), Err),
    })
}

/// The topology events that moving the record faces `faces` by `motion` causes, and how much of
/// the motion each one needs, without building the result (solidcore #3608, step L2).
///
/// Only planar faces are followed: a vertex of a moved face where three planes meet moves on a
/// closed-form path, and an edge there whose length reaches zero is an event. A face whose
/// edges all reach zero together closes to a point, and one whose edges all but two that do
/// not touch reach zero together closes to an edge. A moved face whose plane comes to lie on a
/// neighbour's plane, the normals the same way, is an event too; a face that closes between
/// them makes two faces neighbours. The rest is named in [`LocalEvents::unclassified`]. The
/// body is only read.
///
/// ```
/// use solidcore_ops::make_box;
/// use solidcore_ops::offset::{local_events, EventKind, Motion};
///
/// let b = make_box([0.0; 3], [10.0, 10.0, 15.0]).unwrap();
/// let order = b.to_record().unwrap().1;
/// // the top is the face whose centroid is at z = 15
/// let top = (0..order.faces.len())
///     .find(|&f| b.face_centroid(&order, f, 1e-8).unwrap().centroid[2] == 15.0)
///     .unwrap();
/// let down = Motion { translate: [0.0, 0.0, -20.0], origin: [0.0; 3], axis: [0.0, 0.0, 1.0], angle: 0.0 };
/// let found = local_events(&b, &order, &[top], down).unwrap();
/// // three quarters of the way down the four side edges shrink to points, and so each side
/// // closes to an edge (its top edge meets its bottom edge)
/// let edges = found.events.iter().filter(|e| matches!(e.kind, EventKind::EdgeVanishes { .. }));
/// let sides = found.events.iter().filter(|e| matches!(e.kind, EventKind::FaceToEdge { .. }));
/// assert_eq!((edges.count(), sides.count()), (4, 4));
/// assert!(found.events.iter().all(|e| e.t[0] <= 0.75 && 0.75 <= e.t[1]));
/// ```
///
/// # Errors
/// [`Error::Argument`] for a face past the record or not in the body, a motion that is not
/// finite or a turn with no axis; the kernel's own refusal of a read.
pub fn local_events(
    body: &Body,
    order: &Order,
    faces: &[usize],
    motion: Motion,
) -> Result<LocalEvents> {
    let Motion {
        translate,
        origin,
        axis,
        angle,
    } = motion;
    let picked = faces
        .iter()
        .map(|&f| order::face(order, f))
        .collect::<Result<Vec<FaceId>>>()?;
    let motion = FaceMotion::new(
        Vec3::from_array(translate),
        Vec3::from_array(origin),
        Vec3::from_array(axis),
        angle,
    )
    .map_err(|_| Error::Argument)?;
    let report = read_body("LocalEvents", body, |k, b| {
        let in_body = b.face_list();
        if !picked.iter().all(|f| in_body.contains(f)) {
            return Ok(Err(Error::Argument));
        }
        Ok(match classify_planar(k, b, &picked, &motion) {
            Ok(r) => Ok(r),
            Err(e) => Err(status(e, &in_order(order))),
        })
    })??;
    LocalEvents::in_record(&report, order)
}

/// What [`local_events`] found: the events in order of their fraction of the motion, and what
/// it could not follow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalEvents {
    /// The events in `(0, 1]` of the motion, earliest first.
    pub events: Vec<Event>,
    /// What could not be followed, each once.
    pub unclassified: Vec<Unclassified>,
}

/// One topology event of a face move.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// What happens.
    pub kind: EventKind,
    /// The fraction of the motion at which it happens, as an enclosure `[lo, hi]`.
    pub t: [f64; 2],
    /// How it was decided.
    pub decided: Decided,
}

/// A topology event, with record indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    /// Record edge `edge` shrinks to a point.
    EdgeVanishes {
        /// The record edge.
        edge: usize,
    },
    /// Record face `face` closes to an edge.
    FaceToEdge {
        /// The record face.
        face: usize,
    },
    /// Record face `face` closes to a point.
    FaceToPoint {
        /// The record face.
        face: usize,
    },
    /// Two record faces come to lie on one plane.
    Cosurface {
        /// The record faces: the moved one, then the neighbour.
        faces: [usize; 2],
    },
}

/// How an [`Event`] was decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decided {
    /// By exact signs.
    Exact,
    /// By a certified enclosure of one root.
    Certified,
    /// The enclosure cannot tell the event from none: count it as an event.
    Ambiguous,
}

/// What [`local_events`] could not follow, with record indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unclassified {
    /// A face at a moved vertex is not a plane.
    NotPlanar {
        /// The record face.
        face: usize,
    },
    /// A moved vertex where other than three faces meet.
    VertexDegree {
        /// The record vertex.
        vertex: usize,
        /// How many faces meet there.
        degree: usize,
    },
    /// The planes at a moved vertex become parallel during the motion.
    Degenerate {
        /// The record vertex.
        vertex: usize,
    },
    /// An edge whose length has no closed form here.
    NotClosedForm {
        /// The record edge.
        edge: usize,
    },
    /// A turn and a move together, or a turn of more than a full turn.
    Motion,
    /// A moved vertex whose exact arithmetic leaves the range of doubles.
    OutOfRange {
        /// The record vertex.
        vertex: usize,
    },
    /// A moved face and a neighbour whose exact arithmetic leaves the range of doubles, so
    /// whether they come to lie on one plane is not decided.
    OutOfRangeFaces {
        /// The record faces: the moved one, then the neighbour.
        faces: [usize; 2],
    },
    /// A record face of other than one loop that loses edges: whether it closes is not
    /// followed.
    Loops {
        /// The record face.
        face: usize,
    },
    /// A record face with no known side, so which way it faces is not known.
    Orientation {
        /// The record face.
        face: usize,
    },
}

impl LocalEvents {
    /// The kernel's report with its entities as record indices; [`Error::Argument`] for an
    /// entity `order` does not hold.
    fn in_record(report: &EventReport, order: &Order) -> Result<Self> {
        let at = |list: &[_], id| list.iter().position(|x| *x == id).ok_or(Error::Argument);
        let face = |f: FaceId| at(&order.faces, f);
        let edge = |e| {
            order
                .edges
                .iter()
                .position(|x| *x == e)
                .ok_or(Error::Argument)
        };
        let vertex = |v| {
            order
                .vertices
                .iter()
                .position(|x| *x == v)
                .ok_or(Error::Argument)
        };
        let events = report
            .events
            .iter()
            .map(|e| {
                let kind = match e.kind {
                    LocalKind::EdgeVanishes { edge: x } => {
                        EventKind::EdgeVanishes { edge: edge(x)? }
                    }
                    LocalKind::FaceToEdge { face: x } => EventKind::FaceToEdge { face: face(x)? },
                    LocalKind::FaceToPoint { face: x } => EventKind::FaceToPoint { face: face(x)? },
                    LocalKind::Cosurface { faces: [x, y] } => EventKind::Cosurface {
                        faces: [face(x)?, face(y)?],
                    },
                };
                let decided = match e.decided {
                    Decision::Exact => Decided::Exact,
                    Decision::Certified => Decided::Certified,
                    Decision::Ambiguous => Decided::Ambiguous,
                };
                Ok(Event {
                    kind,
                    t: [e.at.lo, e.at.hi],
                    decided,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let unclassified = report
            .unclassified
            .iter()
            .map(|u| {
                Ok(match *u {
                    LocalUnclassified::NotPlanar { face: x } => {
                        Unclassified::NotPlanar { face: face(x)? }
                    }
                    LocalUnclassified::VertexDegree { vertex: x, degree } => {
                        Unclassified::VertexDegree {
                            vertex: vertex(x)?,
                            degree,
                        }
                    }
                    LocalUnclassified::Degenerate { vertex: x } => {
                        Unclassified::Degenerate { vertex: vertex(x)? }
                    }
                    LocalUnclassified::NotClosedForm { edge: x } => {
                        Unclassified::NotClosedForm { edge: edge(x)? }
                    }
                    LocalUnclassified::Motion => Unclassified::Motion,
                    LocalUnclassified::OutOfRange { vertex: x } => {
                        Unclassified::OutOfRange { vertex: vertex(x)? }
                    }
                    LocalUnclassified::Loops { face: x } => Unclassified::Loops { face: face(x)? },
                    LocalUnclassified::Orientation { face: x } => {
                        Unclassified::Orientation { face: face(x)? }
                    }
                    LocalUnclassified::OutOfRangeFaces { faces: [x, y] } => {
                        Unclassified::OutOfRangeFaces {
                            faces: [face(x)?, face(y)?],
                        }
                    }
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            events,
            unclassified,
        })
    }
}

/// Why the kernel's face move whose blends follow ([`OffsetFacesExecutive`], a face offset's or
/// a draft's) refused, as the operation's error, where it refused (`None` for a failure of its
/// own, to be mapped from its status): where the kernel says why the blends cannot follow,
/// the refusal says it too.
#[must_use]
fn faces_move_refused(exec: &OffsetFacesExecutive) -> Option<Error> {
    let why = exec.reason().trim();
    let not_followed = |exact: bool, bare: Error| {
        if why.is_empty() {
            bare
        } else {
            Error::BlendsNotFollowed {
                exact,
                why: why.to_owned(),
            }
        }
    };
    Some(match exec.refusal() {
        OffsetFacesRefusal::NoRoom => Error::NoRoom,
        OffsetFacesRefusal::Unsupported | OffsetFacesRefusal::NotPutBack => not_followed(
            false,
            Error::Unsupported("a blend on a moved face cannot be taken off and put back"),
        ),
        OffsetFacesRefusal::NotExact => not_followed(true, Error::NotExact),
        OffsetFacesRefusal::NoEffect => Error::NoEffect,
        OffsetFacesRefusal::None => return None,
    })
}

/// The sheet `body` thickened by `thickness` along its normals, or (`symmetric`) half each way,
/// begun from a side where no face is lost: a closed manifold solid ([`Expect::SOLID`] under the
/// plain call's contract, [`finish_closed`]; [`Error::NotSolid`] if not). Its walls are offset
/// surfaces, often with no
/// NURBS form, so no proof of the volume's sign is asked for.
///
/// # Errors
/// [`Error::Argument`] for a thickness not finite, zero or past 1e6, or a body that is a
/// manifold solid; [`Error::NotSolid`] for a symmetric wall on a sheet with a cone's tip on its
/// rim, or that half the thickness back folds onto one; the kernel's refusals; those of [`finish_closed`].
pub fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Result<()> {
    thicken_with(body, thickness, symmetric, false, ShellRules::Usual)
}

/// [`thicken`] with the sheet's rim edges first cut at their joints ([`has_rim_joints`]), so each
/// stretch between two joints gets a side wall of its own: for a caller whose check refuses the
/// one wall along the whole edge. That wall is ruled between the edge and its offset, which need
/// not run at the same pace, and it can then turn sharply at a joint the edge itself passes
/// smoothly.
///
/// # Errors
/// Those of [`thicken`]; [`Error::NoEffect`] where no rim edge has a joint to cut at.
pub fn thicken_by_joints(body: &Body, thickness: f64, symmetric: bool) -> Result<()> {
    thicken_with(body, thickness, symmetric, true, ShellRules::Usual)
}

/// Whether a rim edge (one face only) of `body` is a B-spline of degree two or more with a
/// joint inside it: a knot of multiplicity its degree or more, where one span's Bezier piece ends
/// and the next begins.
///
/// # Errors
/// The kernel's: edges or curves that cannot be read.
pub fn has_rim_joints(body: &Body) -> Result<bool> {
    read_body("has_rim_joints", body, |k, b| {
        Ok(!rim_joints(k, b)?.is_empty())
    })
}

/// The points of `b`'s rim edges at the joints [`has_rim_joints`] tells of, each with its edge.
fn rim_joints(k: &Kernel, b: &Brep) -> solidcore::Result<Vec<(EdgeId, solidcore::math::Point3)>> {
    let mut joints = Vec::new();
    for e in solidcore::topology::brep::p1::edges(b, None)? {
        if !solidcore::topology::edgeuse::p1::edge_is_lamina(b, e)? {
            continue;
        }
        let Some(curve) = solidcore::topology::edge::curve(b, e)? else {
            continue;
        };
        if !matches!(curve.kind(), CurveKind::BSpline(_)) {
            continue;
        }
        let degree = curve.degree()?;
        if degree < 2 {
            continue;
        }
        let used = solidcore::topology::edge::interval(b, e)?;
        let (knots, multiplicities) = curve.knots(k, None)?;
        for (&t, &m) in knots.iter().zip(&multiplicities) {
            if m >= degree && t > used.min() && t < used.max() {
                joints.push((e, curve.evaluate_point(k, t)?));
            }
        }
    }
    Ok(joints)
}

/// [`thicken`] with the sheet's trims lifted onto its planes exactly
/// ([`Kernel::with_exact_plane_lift`]), for a sheet that [`thicken`] or a check of its result
/// refuses: on a flat sheet tens of metres wide the fitted lift can leave a gap (#34865). The
/// walls can come out in fewer faces than [`thicken`]'s, so it is no replacement for it.
///
/// # Errors
/// Those of [`thicken`].
pub fn thicken_lifting_exactly(body: &Body, thickness: f64, symmetric: bool) -> Result<()> {
    thicken_sheet(body, thickness, symmetric, false, ShellRules::Usual, true)
}

/// [`thicken`], or (`by_joints`) [`thicken_by_joints`], its offsets made by `rules`.
/// [`ShellRules::TouchingWalls`] is for a sheet the usual rules gave no wall that stands: where
/// two faces touch at an end of the edge between them, their offsets' crossing runs straight
/// through that point instead of turning there onto another branch
/// (tangency-labs/solidcraft#41241).
///
/// # Errors
/// Those of [`thicken`] and [`thicken_by_joints`]; [`Error::Unsupported`] by
/// [`ShellRules::TouchingWalls`] for a sheet they thicken as the usual rules do
/// ([`Body::faces_touch_at_edge_end`]), and by [`ShellRules::ClosingHairs`], which are a shell's.
pub fn thicken_with(
    body: &Body,
    thickness: f64,
    symmetric: bool,
    by_joints: bool,
    rules: ShellRules,
) -> Result<()> {
    thicken_sheet(body, thickness, symmetric, by_joints, rules, false)
}

/// [`thicken_with`], or (`exact`) [`thicken_lifting_exactly`].
fn thicken_sheet(
    body: &Body,
    thickness: f64,
    symmetric: bool,
    by_joints: bool,
    rules: ShellRules,
    exact: bool,
) -> Result<()> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    let in_halves = std::cell::Cell::new(false);
    let run = |k: &mut Kernel, b: &mut Brep| {
        thicken_brep(k, b, thickness, symmetric, by_joints, &in_halves)
    };
    let made = with_body("SmApiShellBrepFull", body, |k, b| match rules {
        ShellRules::Usual if exact => k.with_exact_plane_lift(|k| run(k, b)),
        ShellRules::Usual => run(k, b),
        ShellRules::TouchingWalls if faces_touch_at_edge_end(k, b)? => {
            k.with_touching_wall_rules(|k| run(k, b))
        }
        ShellRules::TouchingWalls => Ok(Err(Error::Unsupported(
            "the rules for touching walls, on a sheet with no faces that touch at an edge's end",
        ))),
        ShellRules::ClosingHairs => Ok(Err(Error::Unsupported(
            "the rules for closing hairs, on a sheet: they are a shell's",
        ))),
    })?;
    if in_halves.get() {
        return thicken_in_halves(body, thickness, by_joints, rules, exact);
    }
    made
}

/// [`thicken_with`] on the kernel, by the rules it has. A symmetric wall that must begin from the
/// sheet itself ([`SymmetricFrom::Sheet`]) sets `in_halves` and leaves `b` as it is.
fn thicken_brep(
    k: &mut Kernel,
    b: &mut Brep,
    thickness: f64,
    symmetric: bool,
    by_joints: bool,
    in_halves: &std::cell::Cell<bool>,
) -> solidcore::Result<Result<()>> {
    if is_manifold_solid(b)? {
        return Ok(Err(Error::Argument));
    }
    // read inside the edit, so that it is read of the sheet that is thickened
    #[allow(
        clippy::float_arithmetic,
        reason = "the same symmetric wall begun from its other side: a sign"
    )]
    let thickness = if symmetric {
        match symmetric_from(k, b, thickness)? {
            SymmetricFrom::Behind => thickness,
            SymmetricFrom::Front => -thickness,
            SymmetricFrom::Sheet => {
                in_halves.set(true);
                return Ok(Err(Error::NoEffect));
            }
        }
    } else {
        thickness
    };
    if by_joints {
        let joints: Vec<_> = rim_joints(k, b)?
            .into_iter()
            .map(|(e, p)| (e, KernelCutAt::Point(p)))
            .collect();
        if !cut_edges(k, b, &joints)?.made {
            return Ok(Err(Error::NoEffect));
        }
    }
    // a thickened sheet must be a closed solid, whatever the sheet
    let expect = Expect::SOLID;
    #[allow(
        clippy::float_arithmetic,
        reason = "half the asked thickness back for a symmetric thicken: a choice of parameter"
    )]
    let back = -0.5 * thickness;
    // (solidcraft#13618) the sheet as given, for its two halves should the one wall fail
    let mut given = None;
    if symmetric {
        // (solidcraft#36969) half of the wall lies on the side where the offset folds at a
        // cone's tip, so a sheet with such a tip on its rim is refused before it is moved
        for f in b.face_list().to_vec() {
            if cone_tip_on_rim(k, b, f)?.is_some() {
                return Ok(Err(Error::NotSolid));
            }
        }
        match offset_brep_simple(k, b, offset_options(back)) {
            Ok(moved) => given = Some(std::mem::replace(b, moved)),
            Err(e) if e.is_cancelled() => return Err(e),
            // the move itself can be refused where each half builds
            Err(e) => {
                return match thicken_by_halves(k, Some(b), back, expect)? {
                    Some(solid) => {
                        *b = solid;
                        Ok(Ok(()))
                    }
                    None => Ok(Err(status(e, &in_list(b)))),
                }
            }
        }
        // the move can also fold a sheet cut short of a tip onto one
        for f in b.face_list().to_vec() {
            if cone_tip_on_rim(k, b, f)?.is_some() {
                return Ok(Err(Error::NotSolid));
            }
        }
    }
    match shell_brep_full(k, b, thickness, &[]) {
        Ok(made) => match replace_wall(k, b, made, expect)? {
            Err(refused) if !symmetric => {
                if thicken_back_from_moved(k, b, thickness, expect)? {
                    Ok(Ok(()))
                } else {
                    Ok(Err(refused))
                }
            }
            Err(refused) => match thicken_by_halves(k, given.as_ref(), back, expect)? {
                Some(solid) => {
                    *b = solid;
                    Ok(Ok(()))
                }
                None => Ok(Err(refused)),
            },
            Ok(()) => Ok(Ok(())),
        },
        Err(e) if thickness > 0.0 && extended_face_collapses(&e) => {
            // (solidcraft#13704) a face whose offset collapses (a bend thickened to its axis
            // or past it, a half sphere to its centre) is mated across only by an inward
            // move: the same solid is the sheet turned over and thickened against its new
            // normals, which is tried once; the sheet is turned back when that fails too. A
            // symmetric wall begun outside a bend is thickened back over it the same way,
            // whichever side of the sheet is its front (#42734)
            turn_over_sheet(k, b)?;
            #[allow(
                clippy::float_arithmetic,
                reason = "the same thickness against the turned sheet's normals: a sign"
            )]
            let against = -thickness;
            match shell_brep_full(k, b, against, &[]) {
                Ok(made) => replace_wall(k, b, made, expect),
                Err(again) if again.is_cancelled() => Err(again),
                Err(_) => {
                    turn_over_sheet(k, b)?;
                    Ok(Err(status(e, &in_list(b))))
                }
            }
        }
        Err(e) if e.is_cancelled() => Err(e),
        Err(e) => match thicken_by_halves(k, given.as_ref(), back, expect)? {
            Some(solid) => {
                *b = solid;
                Ok(Ok(()))
            }
            None => Ok(Err(status(e, &in_list(b)))),
        },
    }
}

/// Where a symmetric thicken begins.
enum SymmetricFrom {
    /// The sheet moved back by half, then thickened forward.
    Behind,
    /// The sheet moved forward by half, then thickened back.
    Front,
    /// The sheet itself, half a wall on each side.
    Sheet,
}

/// Where the symmetric wall of `thickness` on the sheet `b` begins. A sheet moved in past a
/// bend's radius has no bend any more, and a wall begun from it has a sharp corner on the other
/// side too, where the bend's round belongs (#42734). So the wall begins behind the sheet only
/// where that move leaves out no face, else in front of it, and where each move leaves out one
/// (bends both ways, as in a Z) from the sheet itself.
///
/// # Errors
/// Those of the topology queries and of [`offset_leaves_out_a_face`].
fn symmetric_from(k: &mut Kernel, b: &Brep, thickness: f64) -> solidcore::Result<SymmetricFrom> {
    #[allow(
        clippy::float_arithmetic,
        reason = "half the asked thickness each way for a symmetric thicken: a choice of parameter"
    )]
    let (back, front) = (-0.5 * thickness, 0.5 * thickness);
    // a sheet with a cone's tip on its rim is refused as ever
    for &f in b.face_list() {
        if cone_tip_on_rim(k, b, f)?.is_some() {
            return Ok(SymmetricFrom::Behind);
        }
    }
    if !offset_leaves_out_a_face(k, b, back)? {
        return Ok(SymmetricFrom::Behind);
    }
    Ok(if offset_leaves_out_a_face(k, b, front)? {
        SymmetricFrom::Sheet
    } else {
        SymmetricFrom::Front
    })
}

/// The sheet `body` thickened by half of `thickness` on each side, the two walls joined over the
/// sheet between them. `body` stays as it was where either wall or their union is refused, and
/// where the work is cancelled before the wall is put in its place.
///
/// # Errors
/// Those of [`thicken`], one-sided, and of [`crate::boolean::boolean`]; [`Error::Cancelled`];
/// [`Error::ChangedMeanwhile`] for a sheet changed since the walls were begun.
fn thicken_in_halves(
    body: &Body,
    thickness: f64,
    by_joints: bool,
    rules: ShellRules,
    exact: bool,
) -> Result<()> {
    #[allow(
        clippy::float_arithmetic,
        reason = "half the asked thickness each way for a symmetric thicken: a choice of parameter"
    )]
    let (back, front) = (-0.5 * thickness, 0.5 * thickness);
    let (ahead, seen) = body.copy_counted()?;
    let behind = ahead.copy()?;
    thicken_sheet(&ahead, front, false, by_joints, rules, exact)?;
    thicken_sheet(&behind, back, false, by_joints, rules, exact)?;
    let made =
        crate::boolean::boolean(ahead, behind, crate::BooleanOp::Union)?.ok_or(Error::Empty)?;
    // a union may keep solids that only touch: a thickened sheet is one wall
    if !read_body("SmApiShellBrepFull", &made, |_, b| is_manifold_solid(b))? {
        return Err(Error::NotSolid);
    }
    if crate::cancel::is_cancelled() {
        return Err(Error::Cancelled);
    }
    if !body.take_from_unchanged(&made, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(())
}

/// The symmetric wall of the sheet `given` (`None` for a one-sided thicken, which has none) as
/// two walls of half the thickness, one on each side of the sheet, united across it
/// (tangency-labs/solidcraft#13618). For a sheet whose move back, or whose one
/// wall from its moved copy, is refused:
/// a sheet of several curved faces is moved onto offsets of its faces, whose edges carry the
/// offsets' fit, and the walls' own offsets then need not meet there within what the
/// construction can prove. The halves both start from the sheet's own faces and edges. `back` is
/// half the thickness, against the normals. `None` where a half or their union gives no closed
/// solid, or one that fails the validity check in more than the sheet does, for the caller's own
/// refusal: at a corner of a fraction of a degree the halves' rims lie almost on each other, and
/// a body with such a face, given as built, kept SolidCraft from building the wall face by face
/// (solidcraft#43257).
///
/// # Errors
/// Cancellation, and those of the topology test and the validity check on a wall made.
fn thicken_by_halves(
    k: &mut Kernel,
    given: Option<&Brep>,
    back: f64,
    expect: Expect,
) -> solidcore::Result<Option<Brep>> {
    let Some(given) = given else {
        return Ok(None);
    };
    let Some(behind) = thicken_half(k, given, back, expect)? else {
        return Ok(None);
    };
    #[allow(
        clippy::float_arithmetic,
        reason = "the same half along the normals: a sign"
    )]
    let front = -back;
    let Some(mut solid) = thicken_half(k, given, front, expect)? else {
        return Ok(None);
    };
    match solidcore::boolean::api_brep::boolean_union(k, std::mem::take(&mut solid), behind) {
        Ok(joined) => {
            let stands = replace_closed(k, &mut solid, joined, expect)?.is_ok()
                && !fails_beyond(k, &solid, given)?;
            Ok(stands.then_some(solid))
        }
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Whether `made` fails the validity check in more than `given`, the body it was made from, does.
/// `false` where the check can't be run ([`level2`](crate::body::level2)).
///
/// # Errors
/// The kernel's from the check, a cancellation among them.
fn fails_beyond(k: &mut Kernel, made: &Brep, given: &Brep) -> solidcore::Result<bool> {
    let mut check = |b: &Brep| {
        let mut copy = b.clone_standing_for_self_keeping_definitions()?;
        crate::body::level2(k, &mut copy)
    };
    let Some(now) = check(made)?.filter(|c| c.failures().next().is_some()) else {
        return Ok(false);
    };
    Ok(check(given)?.is_none_or(|before| !now.failures_beyond(&before).is_empty()))
}

/// One wall of [`thicken_by_halves`]: a copy of `given` thickened by `half` to one side, directly
/// or from its moved copy ([`thicken_back_from_moved`]). `None` where neither gives a closed solid.
///
/// # Errors
/// Those of [`thicken_by_halves`].
fn thicken_half(
    k: &mut Kernel,
    given: &Brep,
    half: f64,
    expect: Expect,
) -> solidcore::Result<Option<Brep>> {
    let mut wall = given.clone_standing_for_self_keeping_definitions()?;
    match shell_brep_full(k, &wall, half, &[]) {
        Ok(made) => {
            let closed = replace_closed(k, &mut wall, made, expect)?.is_ok()
                || thicken_back_from_moved(k, &mut wall, half, expect)?;
            Ok(closed.then_some(wall))
        }
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// A sheet whose one-sided thicken leaves no closed solid, built from the other side: its faces
/// moved as one sheet by `thickness` ([`construct_offset_sheet`]) and that sheet thickened back
/// by as much (tangency-labs/solidcraft#37149: where a sharp seam is not square to the sheet's
/// side edges, the moved sheet has the short edge at the seam's end that the direct thicken has
/// no wall on). Only for a sheet that turns sharply. `true` where `b` is now the closed solid;
/// `false` where this way gives none either, for the caller's own refusal.
///
/// # Errors
/// Cancellation, and those of the sharpness test's topology and of closing the result.
fn thicken_back_from_moved(
    k: &mut Kernel,
    b: &mut Brep,
    thickness: f64,
    expect: Expect,
) -> solidcore::Result<bool> {
    let options = solidcore::offset::construction::mitres::MitreOptions::default();
    match sheet_meets_sharply(k, b, thickness, &options) {
        Ok(true) => {}
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(false) | Err(_) => return Ok(false),
    }
    let moved = match construct_offset_sheet(k, b, thickness, &ConstructionOptions::default()) {
        Ok(moved) => moved,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    #[allow(
        clippy::float_arithmetic,
        reason = "the same thickness back from the moved sheet: a sign"
    )]
    let back = -thickness;
    match shell_brep_full(k, &moved, back, &[]) {
        Ok(mut made) => {
            // (the moved sheet's edges are new and carry nothing of `b`'s, so without this
            // the walls would not be known by the edges they stand on)
            carry_edge_attributes(k, b, &mut made)?;
            Ok(replace_wall(k, b, made, expect)?.is_ok())
        }
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// Whether `e` is the extended offset's refusal of a face whose offset collapses to no surface
/// ([`OffsetFailure::ExtendedFaceCollapses`]): an outward move does not mate across such a face.
fn extended_face_collapses(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::ExtendedFaceCollapses { .. }))
    )
}

/// The closed single-shell sheet `body` thickened into a hollow two-shell solid by `thickness`
/// along its faces' normals (negative: against them), or (`symmetric`) half each way: the outer
/// shell faces outward and the inner shell faces into the cavity.
///
/// # Errors
/// [`Error::Argument`] for a thickness not finite, zero or past 1e6, or a body that is not a
/// closed manifold single-shell sheet (an open sheet, a multi-lump body, or one that already has
/// an inner void); [`Error::NoRoom`] when an inward offset leaves no cavity inside the sheet; the
/// kernel's refusals (folds, collapses, unsound offsets); those of [`finish_closed`].
pub fn thicken_closed(body: &Body, thickness: f64, symmetric: bool) -> Result<()> {
    if !distance_ok(thickness) {
        return Err(Error::Argument);
    }
    with_body("ThickenClosed", body, |k, b| {
        let (mut work, flipped) = match orient_closed_sheet_outward(k, b) {
            Ok(Some(oriented)) => oriented,
            Ok(None) => return Ok(Err(Error::Argument)),
            Err(e) => return Ok(Err(status(e, &in_list(b)))),
        };
        let expect = Expect::SOLID;
        let made = if symmetric {
            #[allow(
                clippy::float_arithmetic,
                reason = "half the asked thickness for each side of a symmetric closed thicken"
            )]
            let half = 0.5 * thickness.abs();
            if let Err(e) = bare_room(k, &mut work, &[], half)? {
                return Ok(Err(e));
            }
            thicken_closed_symmetric(k, &work, half)
        } else {
            #[allow(
                clippy::float_arithmetic,
                reason = "sign flip when an inward-facing closed sheet is oriented outward"
            )]
            let effective = if flipped { -thickness } else { thickness };
            if effective < 0.0 {
                #[allow(
                    clippy::float_arithmetic,
                    reason = "inward wall thickness for the room test: a sign, not geometry"
                )]
                let inward = -effective;
                if let Err(e) = bare_room(k, &mut work, &[], inward)? {
                    return Ok(Err(e));
                }
            }
            let options = ShellOptions {
                offset: offset_options(effective),
                create_offset_solid: true,
                merge_sheet_side_walls: true,
            };
            shell_brep_simple(k, &work, options, &[])
        };
        match made {
            Ok(hollow) => replace_wall(k, b, hollow, expect),
            Err(e) => Ok(Err(status(e, &in_list(b)))),
        }
    })?
}

/// Every face of the sheet `body` moved onto its surface's offset by `distance` along its
/// normal; faces that close into a solid (a sphere's one face, a block's six) give the offset
/// solid.
///
/// # Errors
/// [`Error::Argument`] for a distance not finite, zero or past 1e6; [`Error::Empty`] for a
/// result without faces (a sphere moved in to its centre); the kernel's refusals.
pub fn offset_sheet(body: &Body, distance: f64) -> Result<()> {
    offset_sheet_with(body, distance, Contract::Proved)
}

/// [`offset_sheet`] under `contract`. [`Contract::Proved`] is [`offset_sheet`]'s own: a closed
/// input proved a valid solid facing out, and its result proved so too. Under
/// [`Contract::Closed`] a closed input counts as a solid by its topology and the result is
/// given by the topology test alone ([`finish_closed`]), for a caller that checks the result
/// itself: no proof is made of either.
///
/// # Errors
/// Those of [`offset_sheet`], the result's under `contract`.
pub fn offset_sheet_with(body: &Body, distance: f64, contract: Contract) -> Result<()> {
    if !distance_ok(distance) {
        return Err(Error::Argument);
    }
    with_body_proof("SmApiOffsetBrepFull", body, |k, b, proof, kept| {
        let expect = Expect::under(k, b, proof, contract)?;
        match offset_brep_simple(k, b, offset_options(distance)) {
            Ok(made) => match contract {
                Contract::Proved => replace_keeping(k, b, made, expect, kept),
                Contract::Closed => replace_closed(k, b, made, expect),
            },
            Err(e) => Ok(Err(sheet_status(e, &in_list(b)))),
        }
    })?
}

/// The faces of the sheet `body` moved by `distance` along their normals as one sheet
/// (tangency-labs/solidcraft#32027): faces meeting across a sharp edge extended until their
/// offsets meet, or trimmed where they cross, each face on its source's exact (or certified)
/// offset ([`construct_offset_sheet`], the `d` side of the one-sided thicken from `0` to
/// `distance`). Faces that close (a block's six) give the offset solid. Each face of the result
/// carries its source face's attributes (an application's provenance). Under `contract`, as
/// [`offset_sheet_with`].
///
/// The body's faces must face one way across their shared edges (the caller turns them, as for
/// a thicken).
///
/// # Errors
/// [`Error::Argument`] for a distance not finite, zero or past 1e6; [`Error::OffsetRefused`]
/// with [`OffsetRefusal::SheetFaceVanishes`] (the face named), [`OffsetRefusal::SheetOffsetEmpty`]
/// [`OffsetRefusal::SheetNonManifold`] (the edge named),
/// [`OffsetRefusal::SheetClosedBesideOpen`] (a face of the closed set named) or
/// [`OffsetRefusal::SheetNotJoined`] (the construction could not close the joined offset: what it
/// found, the face and edge beside it named; a caller moves the faces apart); the
/// construction's other refusals.
pub fn offset_sheet_joined(body: &Body, distance: f64, contract: Contract) -> Result<()> {
    if !distance_ok(distance) {
        return Err(Error::Argument);
    }
    with_body_proof("offset::offset_sheet_joined", body, |k, b, proof, kept| {
        let expect = Expect::under(k, b, proof, contract)?;
        match construct_offset_sheet(k, b, distance, &ConstructionOptions::default()) {
            Ok(made) => match contract {
                Contract::Proved => replace_keeping(k, b, made, expect, kept),
                Contract::Closed => replace_closed(k, b, made, expect),
            },
            Err(e) => Ok(Err(status(e, &in_lists(b)))),
        }
    })?
}

/// Whether two faces of `body` turn sharply across an edge they share, for an offset by
/// `distance`: as the construction's Stage S2 classifies the edge
/// ([`sheet_meets_sharply`]: a sampled witness, else its whole-edge tangency proof on the
/// offsets at `distance`), read on a copy. A sheet with such an edge is one
/// [`offset_sheet_joined`] joins; one without is all smooth or single faces, which a
/// face-by-face offset sews (tangency-labs/solidcraft#32027).
///
/// # Errors
/// [`Error::Argument`] for a distance not finite, zero or past 1e6; the construction's S1
/// refusals for the faces at `distance` (a face that folds); the kernel's.
pub fn sheet_turns_sharply(body: &Body, distance: f64) -> Result<bool> {
    if !distance_ok(distance) {
        return Err(Error::Argument);
    }
    let options = solidcore::offset::construction::mitres::MitreOptions::default();
    read_body("offset::sheet_turns_sharply", body, |k, b| {
        let mut work = b.clone_standing_for_self_keeping_definitions()?;
        Ok(
            match sheet_meets_sharply(k, &mut work, distance, &options) {
                Ok(sharp) => Ok(sharp),
                Err(e) => Err(status(e, &in_lists(b))),
            },
        )
    })?
}

/// A face's or edge's index among the faces or edges of `b`, for a call that takes no
/// [`Order`]; a vertex is unnamed.
fn in_lists(b: &Brep) -> impl Fn(EntityRef) -> Option<RecordEntity> + '_ {
    move |e| match e {
        EntityRef::Face(f) => position(b.face_list(), f).map(RecordEntity::Face),
        EntityRef::Edge(x) => position(b.edge_list(), x).map(RecordEntity::Edge),
        _ => None,
    }
}

/// A sheet offset's kernel error as the operation's ([`status`]). The kernel's sheet offset
/// reports a face it could not offset as a generic failure that keeps the face's own refusal as
/// its cause (`collapse_offset_status`), which [`status`] reads as a bare status. Where the
/// error itself is no offset refusal, the first one in its chain of causes is the answer
/// (solidcraft#32051: a face offset past its radius of curvature said "status 1001", not that it
/// folds and the largest distance that works).
fn sheet_status(e: SolidError, index: &dyn Fn(EntityRef) -> Option<RecordEntity>) -> Error {
    if typed(&e, index).is_some() {
        return status(e, index);
    }
    match core::iter::successors(e.cause(), |c| c.cause()).find_map(|c| typed(c, index)) {
        Some(r) => crate::session::noted(&e, r),
        None => status(e, index),
    }
}

/// The closed solid `body` grown by `distance` along its faces' outward normals (negative:
/// shrunk): the convex edges extended until the moved faces meet, or (`round`) rounded with
/// `distance` as the radius, which leaves every point of the result's surface `distance` from
/// the body's (`SmApiOffsetBrepFull` with the results merged). A solid gives a closed manifold solid
/// (the plain call's contract, [`finish_closed`]: its faces are offset surfaces, as
/// [`thicken`]'s are).
///
/// A solid grown outward contains the one it came from, so a result that leaves a vertex of
/// `body` outside and is smaller than `body` is refused, not returned.
///
/// # Errors
/// [`Error::Argument`] for a distance not finite, zero or past 1e6, or a body that is not a
/// closed manifold solid; [`Error::Empty`] for a body moved in so far that nothing of it is left;
/// the kernel's refusals; those of [`finish_closed`]; [`Error::Refused`] for a grown body that
/// does not contain `body`.
pub fn offset_solid(body: &Body, distance: f64, round: bool) -> Result<()> {
    if !distance_ok(distance) {
        return Err(Error::Argument);
    }
    with_body("SmApiOffsetBrepFull", body, |k, b| {
        if !is_manifold_solid(b)? {
            return Ok(Err(Error::Argument));
        }
        let corners = if distance > 0.0 {
            vertex_points(b)?
        } else {
            Vec::new()
        };
        let options = OffsetOptions {
            extend_convex_edges: !round,
            ..offset_options(distance)
        };
        let mut outset = |k: &mut Kernel, x: &mut Brep| match offset_by_shell(k, x, options) {
            Ok(Some(made)) => Ok(made),
            Ok(None) => offset_brep_simple(k, x, options),
            Err(e) => Err(e),
        };
        let made = match torus_grown_past_its_hole(k, b, distance) {
            Ok(Some(made)) => Ok(made),
            Ok(None) => match offset_with_pinched_rims(k, b, distance, round, &mut outset) {
                Ok(Some(made)) => Ok(made),
                Ok(None) => outset(k, b),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        // (solidcore#3762) a sharp inset refused where a neck narrower than two insets joins
        // two heads: each head's inset, the neck cut out first. So too where nothing was left
        // (solidcraft#39494): the merge can close the neck, turned inside out, and not the heads
        let nothing_made = match &made {
            Err(e) => !e.is_cancelled(),
            Ok(inset) => inset.face_list().is_empty(),
        };
        let made = if nothing_made && !round && distance < 0.0 {
            match inset_cutting_necks(k, b, options) {
                Ok(Some(inset)) => Ok(inset),
                Err(again) if again.is_cancelled() => Err(again),
                _ => made,
            }
        } else {
            made
        };
        match made {
            Ok(mut made) => {
                // Very near the new surface a corner can be placed on its wrong side, so the
                // volumes have to say it too: a grown body is never the smaller one.
                if leaves_outside(k, &made, &corners)
                    && brep_volume_default(k, &mut made, 1e-6)? < brep_volume_default(k, b, 1e-6)?
                {
                    return Ok(Err(Error::Refused {
                        operation: "offset",
                        reason: "the grown body does not contain the body it was grown from",
                    }));
                }
                // (the nets are made at the tolerances the faces state once a runaway offset
                // fit has raised the body's, as [`replace_closed`] states them)
                solidcore::topology::face::p3::raise_faces_to_body_tolerance(&mut made)?;
                if let Err(e) = seams_onto_written_nets(k, &mut made) {
                    return Ok(Err(status(e, &|_| None)));
                }
                replace_closed(k, b, made, Expect::SOLID)
            }
            Err(e) => Ok(Err(status(e, &in_list(b)))),
        }
    })?
}

/// The faces of the grown body `made` that hold an implicit offset and have a seam edge, each
/// given the net SolidCraft's writer of its flat arrays writes for it
/// ([`written_net::written_face_surface`]) as a plain net, and its seam edge put on that net's
/// seam. Such a face's seam edge was lifted from the exact offset, so it lies within the face's
/// tolerance of the written net but not on the net's seam, and the check of the body read back
/// from those arrays refuses a vertex an edge leaves beside the seam (`SmFace` test #36, "Face
/// Near missing Seam"). A face with no seam edge has no such edge: it stays the implicit offset,
/// written as before. So does a face whose seam edge would get a curve on the net that the
/// body's check refuses ([`seam_passes_on_net`], asked of each face before anything is changed).
/// `Body::to_record` writes the faces changed here as the plain nets they
/// now are, without the offset as their definition. `made`'s faces must state the tolerances
/// that writer states ([`solidcore::topology::face::p3::raise_faces_to_body_tolerance`]).
///
/// # Errors
/// The kernel's: a net that cannot be made within the face's tolerance (the flat arrays could
/// not be written either), and those of the swap and of the seam's curve.
fn seams_onto_written_nets(k: &mut Kernel, made: &mut Brep) -> solidcore::Result<()> {
    let seamed = seamed_implicit_offset_faces(made)?;
    if seamed.is_empty() {
        return Ok(());
    }
    let record =
        written_net::record_tolerance(made, written_net::max_zone_tol(made).map_err(|(_, e)| e)?);
    let mut nets = Vec::with_capacity(seamed.len());
    for f in seamed {
        // (a face of `seamed` has a surface, an implicit offset; one without would have no
        // net, the defect below)
        let net = match made.face(f)?.surface.as_ref() {
            Some(surface) => written_net::written_face_surface(k, made, f, surface, record)
                .map_err(|(_, e)| e)?,
            None => None,
        };
        let mut net = net.ok_or_else(|| {
            solidcore::error::Failure::new(
                "offset_solid",
                OffsetFailure::Defect {
                    why: "the fit of a face's offset surface gave no surface",
                },
            )
            .into_error()
        })?;
        if !seam_passes_on_net(k, made, f, &net)? {
            continue;
        }
        // The flat arrays hold the net alone, so the body read back from them has no
        // definition on this face. Kept here, `Body::to_record` would write the face with the
        // offset as its definition, which is no plain net to Edit Face
        // (`surface_cvs::untrimmed_face` refuses it).
        net.clear_definition();
        nets.push((f, net));
    }
    if nets.is_empty() {
        return Ok(());
    }
    seamed_faces_onto_nets_simple(k, made, nets)
}

/// Where each vertex of `b` lies.
fn vertex_points(b: &Brep) -> solidcore::Result<Vec<[f64; 3]>> {
    b.vertex_list()
        .iter()
        .map(|&v| {
            let p = b.vertex(v)?.point;
            Ok([p.x, p.y, p.z])
        })
        .collect()
}

/// Whether the kernel places any of `points` in empty space of `b` (outside it, or in a
/// cavity of it). A point it cannot place is no proof of that.
fn leaves_outside(k: &Kernel, b: &Brep, points: &[[f64; 3]]) -> bool {
    !points.is_empty()
        && locate_points(k, b, points).into_iter().any(|at| {
            matches!(
                at,
                Ok(Located::InRegion {
                    material: Some(false),
                    ..
                })
            )
        })
}

/// The largest draft angle a draft takes, radians, not included (SolidCraft's: a turn short of
/// square to the pull, where a face's line on the neutral plane would carry it off to infinity).
const MAX_DRAFT_ANGLE: f64 = 1.569_796_326_794_896_6;

/// The farthest a neutral plane's origin may lie from the origin along each axis.
const MAX_NEUTRAL_ORIGIN: f64 = 1e9;

/// Marks each face of `picked` as moved, with the kernel's draft mark ([`ids::DRAFT_MOVED`]): the
/// mark rides on the face, copied to what the kernel's local operation makes of it
/// (`Behavior::Copy`), so a face the operation keeps or replaces still carries it. A merge keeping an unpicked face over a picked one hands that
/// survivor the mark, as SolidCraft's marks do.
fn mark_moved(b: &mut Brep, picked: &[FaceId]) -> solidcore::Result<()> {
    for &f in picked {
        b.add_attribute(
            EntityRef::Face(f),
            Attribute::long(ids::DRAFT_MOVED, 0, Behavior::Copy),
        )?;
    }
    Ok(())
}

/// Gives every face of `b` that has an edge use without a UV trim curve all its UV trim
/// curves, made for the face at once (the kernel's `CreateUVTrimCurves`), so the drops of a
/// loop's edge uses meet where its edges do; faces whose edge uses all have one are left as
/// they are. Dropped one edge use at a time instead (`GetOrCreateUVTrimCurve`), the curves of a
/// loop can end a few millionths apart in UV at a vertex they share, and the local operation
/// widens that into a gap the body it builds fails (#26774).
///
/// # Errors
/// The kernel's, from the topology queries and the curves' drops.
fn complete_uv_trims(k: &Kernel, b: &mut Brep) -> solidcore::Result<()> {
    use solidcore::topology::edgeuse::p1 as eu1;
    for f in b.face_list().to_vec() {
        let mut missing = false;
        for e in solidcore::topology::face::p4::edges(b, f, None, false, None)? {
            for u in solidcore::topology::edge::edgeuses(b, e, None, None)? {
                if eu1::face(b, u)? == Some(f) && eu1::uv_trim_curve(b, u)?.0.is_none() {
                    missing = true;
                }
            }
        }
        if missing {
            solidcore::topology::face::p3::create_uv_trim_curves(k, b, f, true, None)?;
        }
    }
    Ok(())
}

/// Whether any face of `b` carries the draft's mark; every such mark removed, so none
/// outlives the call.
fn moved_faces(b: &mut Brep) -> solidcore::Result<bool> {
    let mut moved = false;
    for f in b.face_list().to_vec() {
        let e = EntityRef::Face(f);
        let marks: Vec<_> = b
            .entity_attributes(e)
            .into_iter()
            .filter(|(_, a)| a.attribute_id() == ids::DRAFT_MOVED)
            .map(|(h, _)| h)
            .collect();
        moved = moved || !marks.is_empty();
        for h in marks {
            b.remove_attribute(e, h)?;
        }
    }
    Ok(moved)
}

/// A face the kernel cannot draft, as the operation's error: a pull in the neutral plane is
/// the draft's own argument ([`Error::Argument`]); a cone that would close within the face, a
/// neutral plane at or past its apex, and a plane's draft angle past what its hinge or a right
/// angle allows (naming the largest the face can turn by) are geometric refusals
/// ([`Error::OffsetRefused`]); any other refusal names what the face is
/// ([`Error::Unsupported`]).
fn draft_refused(r: DraftRefusal) -> Error {
    match r {
        DraftRefusal::PullInNeutralPlane => Error::Argument,
        DraftRefusal::ConeCloses => Error::OffsetRefused {
            face: None,
            why: OffsetRefusal::DraftConeCloses,
        },
        DraftRefusal::NeutralPlanePastApex => Error::OffsetRefused {
            face: None,
            why: OffsetRefusal::DraftNeutralPlanePastApex,
        },
        DraftRefusal::NotPlaneOrCone => {
            Error::Unsupported("a drafted face is neither a plane nor a cone or cylinder")
        }
        DraftRefusal::PlaneAcrossPull => Error::Unsupported(
            "a drafted plane is square to the pull: a top or floor has no side to lean",
        ),
        DraftRefusal::PlaneParallelToNeutral => Error::Unsupported(
            "a drafted plane is parallel, or too near parallel, to the neutral plane: it has no \
             line on it to turn about",
        ),
        DraftRefusal::LeanPastSquare { largest } => Error::OffsetRefused {
            face: None,
            why: OffsetRefusal::DraftLeansPastSquare { largest },
        },
        DraftRefusal::HingeAlongPull => {
            Error::Unsupported("a drafted plane meets the neutral plane along the pull")
        }
        DraftRefusal::AngleBeyondHinge { largest } => Error::OffsetRefused {
            face: None,
            why: OffsetRefusal::DraftBeyondHinge { largest },
        },
        DraftRefusal::AxisNotAlongPull => {
            Error::Unsupported("a drafted cone or cylinder's axis is not along the pull")
        }
        DraftRefusal::AxisInNeutralPlane => {
            Error::Unsupported("a drafted cone or cylinder's axis is parallel to the neutral plane")
        }
        DraftRefusal::SenseNotProved => Error::Unsupported(
            "whether a drafted cone or cylinder faces away from its axis is not proved",
        ),
        DraftRefusal::NotExtrusionAlongPull => {
            Error::Unsupported("a drafted face is not an extrusion along the pull")
        }
        DraftRefusal::NeutralNotAcrossPull => Error::Unsupported(
            "the neutral plane of a drafted extrusion's side does not run across the pull",
        ),
        DraftRefusal::WallFolds => Error::Unsupported(
            "a drafted side would fold: the draft moves its outline past where it curves most              tightly",
        ),
        DraftRefusal::WallNotCertified => {
            Error::Unsupported("a drafted side's wall is not certified within the tolerance")
        }
    }
}

/// The kernel's draft for [`draft`]'s arguments.
///
/// # Errors
/// [`Error::Argument`] for those [`draft`] refuses.
fn kernel_draft(
    neutral_origin: [f64; 3],
    neutral_normal: [f64; 3],
    pull: [f64; 3],
    angle: f64,
) -> Result<Draft> {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    if angle == 0.0
        || angle.abs().partial_cmp(&MAX_DRAFT_ANGLE) != Some(std::cmp::Ordering::Less)
        || !neutral_origin.iter().all(|x| x.abs() <= MAX_NEUTRAL_ORIGIN)
    {
        return Err(Error::Argument);
    }
    Draft::new(v(neutral_origin), v(neutral_normal), v(pull), angle).map_err(|_| Error::Argument)
}

/// The flat face [`draft`] makes of one, each a point of it and its normal out of its body (a unit
/// normal comes back), about a neutral plane given alike. For a solid built from its planes, whose
/// drafted faces may meet before the faces between them end, where [`draft`] has no body to give.
///
/// # Errors
/// Those of [`draft`] for its neutral plane, pull and angle, and for a plane it cannot turn.
pub fn drafted_plane(
    [origin, normal]: [[f64; 3]; 2],
    [neutral_origin, neutral_normal]: [[f64; 3]; 2],
    pull: [f64; 3],
    angle: f64,
) -> Result<[[f64; 3]; 2]> {
    let the_draft = kernel_draft(neutral_origin, neutral_normal, pull, angle)?;
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let normal = unit_direction(v(normal)).map_err(|_| Error::Argument)?;
    let d = plane_draft(v(origin), normal, &the_draft).map_err(draft_refused)?;
    Ok([d.hinge, d.normal].map(|p| [p.x, p.y, p.z]))
}

/// The faces of the solid `body` with record indices `faces` (through `order`, its record's
/// [`Order`]) drafted by `angle` radians about the neutral plane through `neutral_origin` with
/// normal `neutral_normal`, so that they lean in going along `pull` (a negative angle leans
/// them out): a plane not square to the pull turns about the line where it meets the neutral
/// plane, the angle added to its own lean, a cone or cylinder about the pull about its circle
/// on it ([`draft_surfaces`]), and the faces around them are extended or trimmed to meet them.
/// The tangent blends on the drafted faces follow them, as they follow [`offset_faces`]: taken
/// off, the faces drafted, put back at their sizes ([`OffsetFacesExecutive::move_onto`]). A
/// round drafted with the two flat walls it is tangent to, whose radius reaches zero within the
/// walls, ends in its cone's apex, and the walls meet in a sharp edge from there on
/// (solidcraft#37939).
///
/// # Errors
/// [`Error::Argument`] for a neutral normal or pull not finite or not longer than 1e-12 (the
/// kernel's [`Draft::new`]), an angle zero, not finite or not below 1.5697963267948966 across, a
/// neutral origin past 1e9 on an axis, no faces, an index past the faces, repeated or naming a
/// face the body does not have, a body that is not a closed manifold solid, or a pull in the
/// neutral plane for a plane face;
/// [`Error::Unsupported`] for a face the kernel cannot draft (what it is), or a face drafted past
/// where its neighbours meet; [`Error::NoEffect`] for a draft that moved no face; those of
/// [`faces_move_refused`] for blends that cannot follow;
/// [`Error::OffsetRefused`] for a face the kernel refuses with a reason (a drafted cone that
/// would close within the face: [`OffsetRefusal::DraftConeCloses`]; a neutral plane at or past a
/// cone's apex: [`OffsetRefusal::DraftNeutralPlanePastApex`]; a drafted cone that would reach a
/// cavity's wall: [`OffsetRefusal::DraftClosesWall`], the largest angle that keeps the wall);
/// [`Error::DraftCutsThrough`] for a draft the kernel refuses whose drafted face would cut
/// through a face it does not meet ([`drafted_through`]), whatever stage of the local operation
/// then refuses; the kernel's other errors, its typed refusals passed on as they are;
/// those of the plain call's result contract ([`Contract::Closed`]: [`finish_closed`]).
pub fn draft(
    body: &Body,
    order: &Order,
    faces: &[usize],
    neutral_origin: [f64; 3],
    neutral_normal: [f64; 3],
    pull: [f64; 3],
    angle: f64,
) -> Result<()> {
    draft_with(
        body,
        order,
        faces,
        neutral_origin,
        neutral_normal,
        pull,
        angle,
        Contract::Closed,
    )
}

/// [`draft`] under `contract`: [`Contract::Proved`] takes only a body proved valid and facing
/// out ([`Error::Argument`] otherwise) and proves the result
/// ([`Error::NotSolidBecause`] naming the test it fails).
///
/// # Errors
/// Those of [`draft`], the result's under `contract`.
#[allow(
    clippy::too_many_arguments,
    reason = "the draft's own arguments and the contract every operation's _with call takes"
)]
pub fn draft_with(
    body: &Body,
    order: &Order,
    faces: &[usize],
    neutral_origin: [f64; 3],
    neutral_normal: [f64; 3],
    pull: [f64; 3],
    angle: f64,
    contract: Contract,
) -> Result<()> {
    let the_draft = kernel_draft(neutral_origin, neutral_normal, pull, angle)?;
    if faces.is_empty() {
        return Err(Error::Argument);
    }
    let drafted = with_body_proof("Draft", body, |k, b, proof, kept| {
        let picked = match faces_of(b, order, faces) {
            Ok(f) => f,
            Err(e) => return Ok(Err(e)),
        };
        let expect = Expect::under(k, b, proof, contract)?;
        if !expect.solid() {
            return Ok(Err(Error::Argument));
        }
        complete_uv_trims(k, b)?;
        // (solidcraft#33728) the lumps the draft does not touch: apart for the draft, joined
        // back after, so a side drafted into another lump makes one solid with it
        let rest = solidcore::offset::offset_faces::lumps::other_lumps_apart(k, b, &picked)?;
        let surfaces = match draft_surfaces(k, b, &picked, &the_draft) {
            Ok(Ok(s)) => s,
            Ok(Err(r)) => return Ok(Err(draft_refused(r))),
            Err(e) => return Ok(Err(status(e, &in_order(order)))),
        };
        // the marks live for this call only: put on the picked faces, read and removed once the
        // kernel has moved them (a refused call puts the body back as it came in, unmarked)
        // a face the drafted faces would cut through (a hole's wall within the draft of the
        // side), read before the kernel edits the body and named if it then refuses; best
        // effort: a check that fails itself leaves the kernel's own refusal, and never refuses
        // a draft the kernel builds
        let through = drafted_through(k, b, &picked, &surfaces).ok().flatten();
        mark_moved(b, &picked)?;
        // the tangent blends on the drafted faces follow them: taken off, the faces drafted,
        // put back (the kernel's face move whose blends follow; with none, the local operation)
        let mut exec = OffsetFacesExecutive::new();
        if let Err(e) = exec.move_draft_onto(k, b, &picked, surfaces) {
            if let Some(refused) = faces_move_refused(&exec) {
                return Ok(Err(refused));
            }
            // a drafted face that would cut through a face it does not meet is why the local
            // operation fails, whatever stage of it then refuses (an edge of the offset closing
            // to nothing, a bare status): that face is named; a cancelled call stays cancelled
            let refusal = if through.is_none()
                && exec.followed_blends() == 0
                && e.failure().is_some_and(|f| {
                    matches!(
                        f.reason,
                        Reason::Defeature(
                            solidcore::error::defeature::DefeatureFailure::NotEnclosed { .. }
                        )
                    )
                }) {
                crate::session::noted(
                    &e,
                    Error::Refused {
                        operation: "draft",
                        reason:
                            "the faces around the draft could not be extended to close the opening",
                    },
                )
            } else {
                status(e, &in_order(order))
            };
            return Ok(Err(match (refusal, through) {
                (Error::Cancelled, _) => Error::Cancelled,
                (_, Some(t)) => Error::DraftCutsThrough {
                    at: [t.at.x, t.at.y, t.at.z],
                    depth: t.depth,
                },
                // a bare status once blends were found to follow the faces: the kernel failed
                // moving the faces with those blends off (#25310), which names the reason
                (e, None) if e.is_generic_kernel_failure() && exec.followed_blends() > 0 => {
                    Error::BlendsNotFollowed {
                        exact: false,
                        why: "the drafted faces could not be moved with their blends taken off"
                            .to_owned(),
                    }
                }
                (refused, None) => refused,
            }));
        }
        if !moved_faces(b)? {
            return Ok(Err(Error::NoEffect));
        }
        let mut drafted = std::mem::take(b);
        if let Some(rest) = rest {
            drafted = match solidcore::boolean::api_brep::boolean_union(k, drafted, rest) {
                Ok(joined) => joined,
                Err(e) => return Ok(Err(status(e, &in_order(order)))),
            };
        }
        Ok(
            finish_under(k, drafted, expect, contract)?.map(|(r, outward)| {
                *b = r;
                *kept = Proof::proved(outward);
            }),
        )
    })?;
    // (solidcraft#37939) a round picked with its two walls whose cone ends in its apex part way
    // up: the walls meet in a sharp edge from there on
    if matches!(
        drafted,
        Err(Error::OffsetRefused {
            why: OffsetRefusal::DraftConeCloses,
            ..
        })
    ) && run_out::draft_past_apexes(body, order, faces, &the_draft, contract)?
    {
        return Ok(());
    }
    drafted
}

mod run_out;
mod surface;
pub use surface::offset_surface;

#[cfg(test)]
mod tests;
