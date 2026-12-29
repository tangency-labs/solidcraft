// Written for solidcorex. Apache-2.0.
//! A body record as a kernel draft, by the kernel's checked constructors (research 86 §7,
//! `IS2`).
//!
//! [`build`] validates the record ([`Brep::validate`](crate::record::Brep::validate)), makes
//! every curve and surface ([`curve`], [`surface`]) and adds each entity to a
//! [`Draft`] in the record's order, so a record position is the entity's id
//! ([`Index`]): vertices, edges (each its curve over its interval, ends at the vertices), then
//! regions, shells and faces. It returns the draft unfinished: finishing it ([`Draft::finish`])
//! runs the kernel's structure and geometry checks, which is the opening's decision (`IS3`).
//!
//! What the record is mapped to, and what the kernel gives where the record is silent:
//!
//! - **Regions and shells.** Region 0 is the kernel's outside. A closed shell (listed by two
//!   regions) is two kernel shells, one in the region it encloses and one in the region around
//!   it; an open, wire or vertex shell is one, an open shell in pieces that share no vertex
//!   one per piece ([`Draft::split_sheets`]). A face's two sides are those shells: its normal
//!   side is the region that is not material (the surrounding one for a solid, the void for a
//!   void), as the pin's `to_kernel` has it, turned by the oriented face's `forward`.
//! - **Loops.** Loops are kept as written, relative to the surface's natural normal; the first
//!   is the outer one. A vertex loop off any pole is a loop of one collapsed edge at that
//!   vertex.
//! - **Poles** (86 IS3). Where a loop passes a pole of its sphere, cone or horn torus (a
//!   joint of two uses at a vertex within reach of the pole), the kernel's loop runs along
//!   the pole's line in uv: the build inserts a collapsed edge at that vertex, as `scx-step`
//!   does, and inserts one wherever the exact writer asks for it
//!   ([`PcurveWriteError::PoleNeedsEdge`]). A vertex loop at a pole that an edge loop of the
//!   face passes through is that joint's collapsed edge, so it is not added again; one at a
//!   pole no loop passes would need a seam the record does not have and is refused
//!   ([`BuildCause::PoleVertexLoop`], unsupported). The collapsed edges the build adds are not
//!   record entities: [`Index`] does not name them.
//! - **Pcurves.** The record's pcurves are in the uv of its surface's form: a conic's NURBS
//!   form, a plane's `origin + u a + v b`, a spline's own knots. On a face the kernel holds as
//!   an analytic kind, that is not the kernel's uv, so the record's are not read: each use gets
//!   the kernel's exact pcurve from its edge and the surface ([`Draft::exact_loops`]), as
//!   `scx-step` does for a file's `PCURVE`s. A use with no exact pcurve (an edge that is a
//!   spline) is fitted ([`Draft::fitted_loops`]) under the caller's budget, and on a face whose
//!   geometry is a spline the record's own pcurve is handed to the fitter ([`Given`]) for each
//!   use whose edge has no form: there the record's uv is the kernel's and the edge's
//!   parameter the record's. Finishing the draft checks every pcurve against its edge. The
//!   record's structure check has already seen that each pcurve runs over its edge's interval.
//! - **Tolerances** (86 IS3). An edge's or vertex's tolerance `t` is the diameter of the zone
//!   it is within (the pin's `zone_tolerance`): where `t / 2` is past the [`Document`]'s zone
//!   (by more than rounding, [`ROUNDING`]) it is the entity's recorded accuracy,
//!   [`Basis::Stated`] (taken from the file, not measured); otherwise the entity is within the
//!   resolution. The body's tolerance has no kernel field (the resolution is the caller's
//!   document); a form is proved on its label within it (a face) or the edge's. Pcurves carry
//!   no bound of their own.
//! - **Definitions.** A face whose record is a ball patch, a placed revolution or a blend
//!   keeps its form as the geometry, and its record is returned in [`Built::stored`] so the
//!   definition is not lost (86 Q13). An offset is built by its definition ([`geom`]), with the
//!   record's net as its net. An intersection curve has no constructor from its leader and is
//!   refused.

mod error;
mod geom;

use std::collections::BTreeMap;
use std::sync::Arc;

use scx_brep::op::{Proofs, Raise};
use scx_brep::{
    Document, Draft, EdgeGeom, EdgeId, EdgeShape, EdgeUse, Entity, FaceId, FaceRecord, FittedUse,
    Given, LoopRecord, PcurveWriteError, RegionId, ReverseError, ShellId, ShellRecord,
    TransformError, UseGeom, VertexId, VertexRecord,
};
use scx_curve::{Curve, Curve2};
use scx_num::budget::{Budget, Stop};
use scx_num::cert::{Basis, Owed, Recorded};
use scx_num::extent1d::Extent1d;
use scx_num::frame::Sense;
use scx_num::units::{Accuracy, Length, Resolution};
use scx_num::vector2d::Point2;
use scx_num::vector3d::Point3;
use scx_nurbs::{Approach, KnotVector, NurbsCurve};
use scx_surface::{
    Aim, Bracket, GapError, Short, Surface, SurfaceError, TOL_GAP_GAIN, curve_surface_gap_then,
    pcurve_edge_gap, pcurve_of,
};

use crate::open::Trust;
use crate::record::{self, Brep, Loop, Shell, Site, StructureCause};

pub use error::{BuildCause, BuildError};
pub use geom::{EdgeCurve, Kept, Why};

/// An edge's curve and interval as the kernel's: see the [module](self) for what is proved.
///
/// # Errors
///
/// [`BuildError`] at [`Site::Body`] for a curve whose numbers the kernel refuses, a form that is
/// not its label, or an intersection curve.
pub fn curve(edge: &record::Edge, allowance_mm: f64) -> Result<EdgeCurve, BuildError> {
    geom::edge_curve(edge, allowance_mm).map_err(|c| BuildError::at(Site::Body, c))
}

/// A face's surface as the kernel's, and whether its form is its geometry.
///
/// # Errors
///
/// As [`curve`], for a face.
pub fn surface(face: &record::Face, allowance_mm: f64) -> Result<(Surface, Kept), BuildError> {
    geom::surface(face, allowance_mm, &mut Budget::unlimited(), &Stop::new())
        .map_err(|c| BuildError::at(Site::Body, c))
}

/// The bound a record stores for an offset face whose definition is `definition` and whose net
/// (its form, the face's `nurbs`) is `net` (pin `blend_definition::offset_bound`, which
/// SolidCraft calls when it moves a record's numbers itself): the bound this reader proves on
/// these very numbers ([`surface`]'s offset, [`scx_surface::Offset::from_net`]), so a record
/// moved outside the kernel, its numbers moved by the mover's own rounding, reads back as
/// stored. It is the definition's stated bound where the moved numbers prove within it, and
/// the proof's own, tighter than any point surely past, where they do not; the pin re-proves
/// from scratch in both cases. Either way the reader takes it.
///
/// # Errors
///
/// [`BuildError`] at [`Site::Body`]: [`BuildCause::Structure`] for a net that is no spline,
/// [`BuildCause::Offset`] for a definition its net is surely not within (the stated bound
/// broken by a point surely past it), a net past the base's domain, or a fold; and the
/// causes of making the base and the net from their numbers.
pub fn offset_bound(
    definition: &record::blend::OffsetDefinitionRecord,
    net: &record::Surface,
) -> Result<f64, BuildError> {
    geom::offset_bound(definition, net, &mut Budget::unlimited(), &Stop::new())
        .map_err(|c| BuildError::at(Site::Body, c))
}

/// Where each record entity went: the id of the entity at each record position.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    /// Regions; the first is [`RegionId::OUTSIDE`].
    pub regions: Vec<RegionId>,
    /// Shells.
    pub shells: Vec<ShellIds>,
    /// Faces.
    pub faces: Vec<FaceId>,
    /// Edges (collapsed edges the build adds for vertex loops and poles come after them,
    /// unnamed).
    pub edges: Vec<EdgeId>,
    /// Vertices.
    pub vertices: Vec<VertexId>,
}

/// The kernel shells of one record shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShellIds {
    /// The shell in the region the record shell encloses (a closed shell), or the one shell
    /// of an open, wire or vertex shell, in its region: of an open shell in pieces, the first
    /// piece's (the shell of each other piece is after the record's shells, unnamed).
    pub inside: ShellId,
    /// A closed shell's other shell, in the region around it.
    pub outside: Option<ShellId>,
}

/// A face whose surface is its form, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormFace {
    /// The face's position in the record.
    pub face: u32,
    /// Why.
    pub why: Why,
}

/// A face's definition kept as data.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    /// The face's position in the record.
    pub face: u32,
    /// Its record surface: a ball patch, a placed revolution, a blend or a sweep.
    pub surface: record::Surface,
}

/// A record built into a draft.
#[derive(Debug)]
pub struct Built {
    /// The draft, not yet finished.
    pub draft: Draft,
    /// Where each record entity went.
    pub index: Index,
    /// The faces whose geometry is their form.
    pub forms: Vec<FormFace>,
    /// The faces (positions in the record) built on their exact kind whose side against
    /// their form's normals was proved with a stated exception, each with what it left
    /// unread ([`Kept::Exact`], row `PF2537`).
    pub owed: Vec<(u32, Owed)>,
    /// The definitions kept as data.
    pub stored: Vec<Stored>,
    /// Each use the fitter wrote a pcurve for, with its face's position in the record.
    pub fitted: Vec<(u32, FittedUse)>,
    /// Under [`Trust::Heal`], each vertex a curve end stands off past the reaches, raised to
    /// the gap measured, each edge whose curve stands off a face's surface past its reach,
    /// raised to the miss measured, and each face one of whose record pcurves stands off its edge past
    /// the edge's reach, with that use's bound raised to the gap measured (both
    /// [`Basis::Measured`]; see [`build_as`]); empty under [`Trust::Exact`].
    pub raised: Vec<Raise>,
    /// The faces (positions in the record) an open shell uses backward, turned over so that
    /// each one's front is the record's side ([`Draft::turn_over`]): their surfaces are the
    /// record's reversed along `v`, so a definition kept for one ([`Built::stored`]) is the
    /// record's, not turned. Empty under [`Layout::Sheets`], which does not read `forward`.
    pub turned: Vec<u32>,
}

/// A tolerance's half within this much (relative) of the document's zone is the zone: the
/// record's `2.0000000001e-5` is the default zone's diameter, written with rounding.
pub const ROUNDING: f64 = 1e-6;

/// The recorded accuracy of an entity whose record tolerance is `tolerance` (a diameter, mm)
/// in a document whose zone is `zone` mm: `None` within the zone, otherwise `tolerance / 2`,
/// [`Basis::Stated`].
#[must_use]
pub fn stated(tolerance: f64, zone: f64) -> Option<Arc<Recorded>> {
    let half = 0.5 * tolerance;
    if half.is_nan() || half <= zone * (1.0 + ROUNDING) {
        return None;
    }
    Accuracy::new(Length::from_mm(half)).map(|acc| {
        Arc::new(Recorded {
            acc,
            basis: Basis::Stated,
        })
    })
}

/// The error for a position the record's tables do not hold: the structure check has seen that
/// every one does, so this is the type's way of not indexing.
fn missing(site: Site) -> BuildError {
    BuildError::at(site, BuildCause::Structure(StructureCause::Reference))
}

fn at<T: Copy>(table: &[T], i: u32, site: Site) -> Result<T, BuildError> {
    table.get(i as usize).copied().ok_or_else(|| missing(site))
}

fn full(site: Site) -> impl Fn(scx_brep::TableFull) -> BuildError {
    move |e| BuildError::at(site, BuildCause::TableFull(e))
}

/// Which shell lists what: the shells' kernel ids and how each face is used.
struct Plan {
    /// Per shell: the regions listing it, with whether it is that region's outer shell.
    listed: Vec<Vec<(usize, bool)>>,
}

fn plan(body: &Brep) -> Plan {
    let mut listed = vec![Vec::new(); body.shells.len()];
    for (r, region) in body.regions.iter().enumerate() {
        for (k, &s) in region.shells.iter().enumerate() {
            if let Some(l) = listed.get_mut(s as usize) {
                l.push((r, r > 0 && k == 0));
            }
        }
    }
    Plan { listed }
}

/// How the record's regions and shells become the draft's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// As the record has them: see the [module](self).
    Record,
    /// Every shell an open shell of the outside, each face with that shell on both sides and
    /// its `forward` not read: the sheets a heal stitches and orients (86 IS3). The faces,
    /// edges and vertices get the same ids as in [`Layout::Record`]. The record is checked but
    /// for where its shells sit among its regions.
    Sheets,
}

/// The body as a draft, its regions and shells as the record has them, every pcurve as
/// written ([`build_as`] with [`Layout::Record`] and [`Trust::Exact`]).
///
/// # Errors
///
/// As [`build_as`].
pub fn build(
    body: &Brep,
    doc: &Document,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<Built, BuildError> {
    build_as(
        body,
        Layout::Record,
        Trust::Exact,
        Proofs::Prove,
        doc,
        budget,
        stop,
    )
}

/// The body as a draft, its regions and shells laid out as `layout` says.
///
/// Fitting a pcurve is work: it is charged to `budget` and polled against `stop`.
///
/// A record pcurve (a spline face's own trim, kept as the pin's glue keeps it) whose image
/// stands off its edge's curve past the edge's reach is refused under [`Trust::Exact`]
/// ([`PcurveWriteError::PastReach`]). Under [`Trust::Heal`] it is decided once, as the heal
/// decides a pcurve the checks find off its edge (86 R22): that use's bound is the gap
/// measured, the certified bracket's upper end, [`Basis::Measured`], and the raise is
/// reported on its face ([`Built::raised`]). The pin holds such a trim to its edge's stored
/// tolerance; the record states none past the zone. Under [`Trust::Heal`] a curve end off its
/// vertex past the reaches raises the vertex to the gap measured before any face is written
/// (the finish's raise, made first so that the loops meeting there close: PF2472), and an edge
/// whose curve stands off a face's surface past its reach has its accuracy raised to the miss
/// measured before that face is written, the use then projected within it (PF2474); a kept
/// trim's edge has its accuracy restated from its curve's certified distance from the surface
/// as the pin's healer restates it, so its trim is then held to that reach (PF2240).
///
/// `proofs` is the fitting writer's ([`Draft::fitted_loops`]): under [`Proofs::Defer`] a kept
/// trim seen well inside its tube, and a fit's span seen well inside its aim, state twice the
/// distance seen, recorded `Deferred { PcurveEdgeGap }`, and skip the search (PF2481); a trim
/// seen nearer its tube is searched as under Prove, so a `PastReach` refusal is always proved.
///
/// # Errors
///
/// [`BuildError`]: the record is not well formed ([`BuildCause::Structure`]), a curve or
/// surface does not build, a pcurve cannot be written, a sheet's face is used backward or a face
/// is used by two shells (both [`Unsupported`](scx_num::error::ErrorKind::Unsupported)), or a
/// vertex loop stands at a pole no loop passes ([`BuildCause::PoleVertexLoop`]).
pub fn build_as(
    body: &Brep,
    layout: Layout,
    trust: Trust,
    proofs: Proofs,
    doc: &Document,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<Built, BuildError> {
    let sheets = layout == Layout::Sheets;
    if sheets {
        body.validate_sheets()?;
    } else {
        body.validate()?;
    }
    let zone = doc.resolution().zone().mm();
    let mut draft = Draft::new();
    let mut index = Index::default();

    for (i, v) in body.vertices.iter().enumerate() {
        let mut rec = VertexRecord::new(p3(v.point));
        rec.accuracy = stated(v.tolerance, zone);
        let id = draft
            .add_vertex(rec)
            .map_err(full(Site::Vertex(i as u32)))?;
        index.vertices.push(id);
    }
    let mut ends: BTreeMap<EdgeId, [VertexId; 2]> = BTreeMap::new();
    let mut intervals: Vec<Extent1d> = Vec::with_capacity(body.edges.len());
    for (i, e) in body.edges.iter().enumerate() {
        let site = Site::Edge(i as u32);
        let made = geom::edge_curve(e, e.tolerance).map_err(|c| BuildError::at(site, c))?;
        let [a, z] = e.vertices;
        let vs = [at(&index.vertices, a, site)?, at(&index.vertices, z, site)?];
        let mut rec = EdgeGeom::new(
            EdgeShape::Curve {
                curve: made.curve,
                interval: made.interval,
            },
            vs,
        );
        rec.accuracy = stated(e.tolerance, zone);
        let id = draft.add_edge(rec).map_err(full(site))?;
        ends.insert(id, vs);
        index.edges.push(id);
        intervals.push(made.interval);
    }
    // Under a heal, a curve end off its vertex is decided before any loop meeting there is
    // written (PF2472): the exact writer holds each joint to its ends' reaches, so a vertex
    // the finish would raise refuses its faces first, `LoopOpen`.
    let mut raised = if trust == Trust::Heal {
        raise_ends(&mut draft, &index.edges, *doc)
    } else {
        Vec::new()
    };

    // Regions: the first is the outside already in the draft.
    index.regions.push(RegionId::OUTSIDE);
    for (r, region) in body.regions.iter().enumerate().skip(1) {
        if sheets {
            break;
        }
        let id = draft
            .add_region(!region.void)
            .map_err(full(Site::Region(r as u32)))?;
        index.regions.push(id);
    }

    // Shells: a closed shell is one in each region that lists it.
    let plan = plan(body);
    for (s, shell) in body.shells.iter().enumerate() {
        let site = Site::Shell(s as u32);
        let listed = plan.listed.get(s).ok_or_else(|| missing(site))?;
        let one = [(0usize, false)];
        let listed: &[(usize, bool)] = if sheets { &one } else { listed };
        let mut make = |region: usize| -> Result<ShellId, BuildError> {
            let region_id = index
                .regions
                .get(region)
                .copied()
                .ok_or_else(|| missing(site))?;
            let mut rec = ShellRecord::new(region_id);
            if listed.len() == 1 || listed.iter().any(|&(r, outer)| r == region && outer) {
                let edges = |list: &[u32]| -> Result<Vec<EdgeId>, BuildError> {
                    list.iter().map(|&e| at(&index.edges, e, site)).collect()
                };
                match shell {
                    Shell::Faces { wires, .. } => rec.wires = edges(wires)?,
                    Shell::Wire { edges: list } => rec.wires = edges(list)?,
                    Shell::Vertex { vertex } => {
                        rec.lone_vertices = vec![at(&index.vertices, *vertex, site)?];
                    }
                }
            }
            draft.add_shell(rec).map_err(full(site))
        };
        let ids = if let [a, b] = listed {
            // Inside first: the region it is the outer shell of.
            let (inside, other) = if a.1 { (a.0, b.0) } else { (b.0, a.0) };
            let i = make(inside)?;
            let o = make(other)?;
            ShellIds {
                inside: i,
                outside: Some(o),
            }
        } else {
            let (region, _) = *listed.first().ok_or_else(|| missing(site))?;
            ShellIds {
                inside: make(region)?,
                outside: None,
            }
        };
        index.shells.push(ids);
    }

    // Each face's uses: the shells and their senses.
    let mut uses: Vec<Vec<(usize, bool)>> = vec![Vec::new(); body.faces.len()];
    for (s, shell) in body.shells.iter().enumerate() {
        if let Shell::Faces { faces, .. } = shell {
            for f in faces {
                if let Some(u) = uses.get_mut(f.face as usize) {
                    u.push((s, f.forward));
                }
            }
        }
    }

    let mut forms = Vec::new();
    let mut stored = Vec::new();
    let mut fitted = Vec::new();
    let mut turned = Vec::new();
    let mut owed = Vec::new();
    for (fi, f) in body.faces.iter().enumerate() {
        let site = Site::Face(fi as u32);
        let sides = match uses.get(fi).map(Vec::as_slice) {
            Some([(s, _)]) if sheets => {
                let sh = index.shells.get(*s).ok_or_else(|| missing(site))?.inside;
                [sh, sh]
            }
            Some([(s, forward)]) => {
                let (sides, turn) =
                    sides(body, &plan, &index, *s, *forward).ok_or_else(|| missing(site))?;
                if turn {
                    turned.push(fi as u32);
                }
                sides
            }
            _ => return Err(BuildError::at(site, BuildCause::SharedFace)),
        };
        let (surf, kept) =
            geom::surface(f, body.tolerance, budget, stop).map_err(|c| BuildError::at(site, c))?;
        if let Kept::Exact { owed: o } = &kept {
            owed.extend(o.iter().map(|&k| (fi as u32, k)));
        }
        if let Kept::Form(why) = kept {
            forms.push(FormFace {
                face: fi as u32,
                why,
            });
            if matches!(
                f.surface,
                record::Surface::BallPatch { .. }
                    | record::Surface::PlacedRevolution { .. }
                    | record::Surface::Blend { .. }
                    | record::Surface::Sweep { .. }
            ) {
                stored.push(Stored {
                    face: fi as u32,
                    surface: f.surface.clone(),
                });
            }
        }
        let mut all = loops(&index, f, site)?;
        let mut edge_loops: Vec<Vec<(EdgeId, Sense)>> = all
            .iter()
            .filter_map(|l| match l {
                LoopIn::Edges(e) => Some(e.clone()),
                LoopIn::Vertex(..) => None,
            })
            .collect();
        let same_uv =
            matches!(surf, Surface::Nurbs(_)) || matches!(kept, Kept::Defined { same_uv: true });
        let mut given = if same_uv {
            givens(body, &intervals, f, &edge_loops)
        } else {
            Vec::new()
        };
        if matches!(surf, Surface::Nurbs(_)) {
            at_collapsed_sides(
                &mut draft,
                &ends,
                &surf,
                f,
                zone,
                &mut edge_loops,
                &mut given,
                site,
                budget,
                stop,
            )?;
        }
        let poles = poles(&surf);
        if !poles.is_empty() {
            at_poles(
                &mut draft,
                &ends,
                &poles,
                zone,
                &mut edge_loops,
                &mut all,
                site,
            )?;
        }
        if trust == Trust::Heal {
            raise_off_surface(
                &mut draft,
                &surf,
                &edge_loops,
                &given,
                doc.resolution(),
                &mut raised,
            );
        }
        let pc = |c| BuildError::at(site, BuildCause::Pcurve(c));
        let mut heals = Vec::new();
        let face_tol = stated(face_tolerance(body, f), zone).map(|r| r.acc.length());
        let (written, used) = write_loops(
            &mut draft,
            &ends,
            &surf,
            &mut edge_loops,
            (&mut given, face_tol, trust, &mut heals),
            proofs,
            &mut raised,
            *doc,
            budget,
            stop,
        )
        .map_err(|c| match c {
            Written::Pcurve(c) => pc(c),
            Written::Full(e) => BuildError::at(site, BuildCause::TableFull(e)),
        })?;
        fitted.extend(used.into_iter().map(|u| (fi as u32, u)));
        let mut written = written.into_iter();
        let mut records = Vec::with_capacity(all.len());
        for l in &all {
            records.push(match l {
                LoopIn::Edges(_) => written
                    .next()
                    .ok_or_else(|| pc(PcurveWriteError::NoCurveUse { lp: 0 }))?,
                LoopIn::Vertex(v) => {
                    // A vertex loop off any pole: a loop of one collapsed edge there.
                    let c = draft
                        .add_edge(EdgeGeom::new(EdgeShape::Collapsed, [*v, *v]))
                        .map_err(full(site))?;
                    vertex_loop(&draft, &surf, c, *v, budget, stop).map_err(pc)?
                }
            });
        }
        let id = draft
            .add_face(FaceRecord::new(surf, sides, records))
            .map_err(full(site))?;
        index.faces.push(id);
        raised.extend(heals.into_iter().map(|after| Raise {
            entity: id.into(),
            before: Accuracy::ZERO,
            after,
        }));
    }
    // An open shell whose faces share no vertex (a record's shell need not be connected; the
    // pin takes it as it comes) is one kernel shell per piece, in the same region (PF7470).
    // Under `Layout::Sheets` every shell is open and the stitch joins what meets.
    draft
        .split_sheets()
        .map_err(|e| BuildError::at(Site::Body, BuildCause::TableFull(e)))?;
    if let Some(&first) = turned.first() {
        let ids: Vec<FaceId> = turned
            .iter()
            .filter_map(|&fi| index.faces.get(fi as usize).copied())
            .collect();
        draft.turn_over(doc, &ids).map_err(|e| {
            let at = match &e {
                ReverseError::NotSheet { face } => index.faces.iter().position(|f| f == face),
                ReverseError::Pcurve(TransformError::Pcurve { face, .. }) => {
                    index.faces.iter().position(|f| f == face)
                }
                _ => None,
            };
            BuildError::at(
                Site::Face(at.map_or(first, |p| p as u32)),
                BuildCause::BackwardSheetFace {
                    kind: e.kind(),
                    why: e.name(),
                },
            )
        })?;
    }
    Ok(Built {
        draft,
        index,
        forms,
        owed,
        stored,
        fitted,
        raised,
        turned,
    })
}

/// The two sides of a face the shell `s` uses `forward`: `[front, back]`, front the side its
/// natural normal points to, and whether the face is to be turned over once built. An open
/// shell (one region lists it: a sheet's) has the face on both sides; one it uses backward is
/// turned over ([`Draft::turn_over`]), so that its front is the record's side, as the pin's
/// reader turns it (`backward_sheet_faces`, `Brep::sided`, `Body::turn_over_listed`).
fn sides(
    body: &Brep,
    plan: &Plan,
    index: &Index,
    s: usize,
    forward: bool,
) -> Option<([ShellId; 2], bool)> {
    let ids = *index.shells.get(s)?;
    match ids.outside {
        None => Some(([ids.inside, ids.inside], !forward)),
        Some(outside) => {
            // The normal points out of the material: out of a solid region the shell encloses
            // (into the region around it), into a void it encloses.
            let enclosed = plan.listed.get(s)?.iter().find(|l| l.1).map(|l| l.0)?;
            let into_void = body.regions.get(enclosed).is_some_and(|r| r.void);
            let (normal, other) = if into_void {
                (ids.inside, outside)
            } else {
                (outside, ids.inside)
            };
            Some((
                if forward {
                    [normal, other]
                } else {
                    [other, normal]
                },
                false,
            ))
        }
    }
}

/// The poles of a surface: a sphere's two, a cone's apex, a horn torus's centre.
fn poles(s: &Surface) -> Vec<Point3> {
    match s {
        Surface::Sphere(s) => s.poles().iter().map(|p| p.point).collect(),
        Surface::Cone(c) => vec![c.pole().point],
        Surface::Torus(t) => t.pole().map(|p| p.point).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Whether `v` is within its reach (the zone, or its recorded accuracy past it) of a pole.
fn at_pole(draft: &Draft, v: VertexId, poles: &[Point3], zone: f64) -> bool {
    draft.vertex(v).is_some_and(|x| {
        let reach = x.accuracy().map_or(zone, |r| r.acc.length().mm().max(zone));
        poles.iter().any(|&p| (x.point() - p).length() <= reach)
    })
}

/// The vertex a use starts at: its edge's start forward, its end reversed.
fn start(ends: &BTreeMap<EdgeId, [VertexId; 2]>, (e, s): (EdgeId, Sense)) -> Option<VertexId> {
    ends.get(&e)
        .map(|v| if s == Sense::Forward { v[0] } else { v[1] })
}

/// A collapsed edge at each joint of an edge loop at a pole (none beside it already), and the
/// face's vertex loops at poles settled: one an edge loop passes through is dropped (the
/// joint's collapsed edge is it), one no loop passes is refused.
fn at_poles(
    draft: &mut Draft,
    ends: &BTreeMap<EdgeId, [VertexId; 2]>,
    poles: &[Point3],
    zone: f64,
    edge_loops: &mut [Vec<(EdgeId, Sense)>],
    all: &mut Vec<LoopIn>,
    site: Site,
) -> Result<(), BuildError> {
    let mut through: Vec<VertexId> = Vec::new();
    for l in edge_loops.iter_mut() {
        let mut at = 0;
        while at < l.len() {
            let n = l.len();
            let (Some(&here), Some(&before)) = (l.get(at), l.get((at + n - 1) % n)) else {
                break;
            };
            let collapsed = |e: EdgeId| !ends.contains_key(&e);
            if !collapsed(here.0)
                && !collapsed(before.0)
                && let Some(v) = start(ends, here)
                && at_pole(draft, v, poles, zone)
            {
                let c = draft
                    .add_edge(EdgeGeom::new(EdgeShape::Collapsed, [v, v]))
                    .map_err(full(site))?;
                l.insert(at, (c, Sense::Forward));
                through.push(v);
                at += 1;
            }
            at += 1;
        }
        // A loop already through a pole by a collapsed edge of its own (none in a record).
        through.extend(l.iter().filter_map(|&u| start(ends, u)));
    }
    let mut kept = Vec::with_capacity(all.len());
    let mut lp = 0usize;
    for l in all.drain(..) {
        match l {
            LoopIn::Edges(_) => {
                let e = edge_loops.get(lp).cloned().unwrap_or_default();
                lp += 1;
                kept.push(LoopIn::Edges(e));
            }
            LoopIn::Vertex(v) if at_pole(draft, v, poles, zone) => {
                // The joint's collapsed edge stands for it.
                if !through.contains(&v) {
                    return Err(BuildError::at(site, BuildCause::PoleVertexLoop));
                }
            }
            other @ LoopIn::Vertex(_) => kept.push(other),
        }
    }
    *all = kept;
    Ok(())
}

/// Where a spline face's loop joins two uses across a side of its patch that collapses to a
/// point (a triangle written as a degenerate quad: its row of control points all one
/// vertex), the record's uv jumps along that side while its 3-D ends meet. The kernel's loop
/// runs along the side: the build inserts a collapsed edge at that vertex, its pcurve the
/// straight uv segment from where the use before ends to where the next starts, which it
/// checks lies on the surface at that one point (within the vertex's reach). A jump that
/// does not collapse is left to the writer to refuse as before.
#[allow(clippy::too_many_arguments)]
fn at_collapsed_sides(
    draft: &mut Draft,
    ends: &BTreeMap<EdgeId, [VertexId; 2]>,
    surf: &Surface,
    f: &record::Face,
    zone: f64,
    edge_loops: &mut [Vec<(EdgeId, Sense)>],
    given: &mut Vec<Given>,
    site: Site,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<(), BuildError> {
    let record_loops = f.loops.iter().filter_map(|l| match l {
        Loop::Edges { edges } => Some(edges),
        Loop::Vertex { .. } => None,
    });
    for (uses, lp) in record_loops.zip(edge_loops.iter_mut()) {
        // Each use's uv ends, in the loop's direction; none where the record's pcurve is not
        // a spline (the writer then has its own say).
        let uv: Option<Vec<[Point2; 2]>> = uses
            .iter()
            .zip(lp.iter())
            .map(|(u, &(_, sense))| {
                // The spline's own parameter range: its first and last points.
                let Curve2::Nurbs(n) = pcurve(&u.pcurve)? else {
                    return None;
                };
                let d = n.domain();
                let at = |t| {
                    n.point(t, Approach::Above)
                        .ok()
                        .map(|[x, y]| Point2::new(x, y))
                };
                let (a, b) = (at(d.min())?, at(d.max())?);
                Some(if sense == Sense::Forward {
                    [a, b]
                } else {
                    [b, a]
                })
            })
            .collect();
        let Some(uv) = uv else { continue };
        let n = lp.len();
        let mut inserts: Vec<(usize, EdgeId, Point2, Point2)> = Vec::new();
        for k in 0..n {
            let (Some(&here), Some(&next)) = (lp.get(k), lp.get((k + 1) % n)) else {
                continue;
            };
            let (Some(&[_, from]), Some(&[to, _])) = (uv.get(k), uv.get((k + 1) % n)) else {
                continue;
            };
            let gap = (from.x - to.x).abs().max((from.y - to.y).abs());
            if n < 2 || gap <= JUMP {
                continue;
            }
            let (Some(v), Some(_)) = (end(ends, here), start(ends, next)) else {
                continue;
            };
            let Some(vx) = draft.vertex(v) else { continue };
            let reach = vx
                .accuracy()
                .map_or(zone, |r| r.acc.length().mm().max(zone));
            let at = vx.point();
            // The whole segment's image within the reach of the vertex, certified by the gap
            // search against the vertex as a constant curve (EC2b; nine points before). Not
            // proved is not collapsed: the writer refuses the jump as before.
            let (Some(segment), Some(point), Some(unit)) =
                (uv_segment(from, to), constant(at), Extent1d::new(0.0, 1.0))
            else {
                continue;
            };
            let collapses = match pcurve_edge_gap(
                surf,
                &segment,
                &point,
                &unit,
                Aim::Against(reach),
                budget,
                stop,
            ) {
                Ok(b) => b.exceeds(reach) == Some(false),
                Err(GapError::Undecided {
                    why: Short::Exhausted(e),
                    ..
                }) => {
                    return Err(BuildError::at(
                        site,
                        BuildCause::Surface(SurfaceError::Exhausted(e)),
                    ));
                }
                Err(GapError::Undecided {
                    why: Short::Stopped,
                    ..
                }) => {
                    return Err(BuildError::at(
                        site,
                        BuildCause::Surface(SurfaceError::Stopped),
                    ));
                }
                Err(_) => false,
            };
            if !collapses {
                continue;
            }
            let c = draft
                .add_edge(EdgeGeom::new(EdgeShape::Collapsed, [v, v]))
                .map_err(full(site))?;
            inserts.push((k + 1, c, from, to));
        }
        for &(pos, c, from, to) in inserts.iter().rev() {
            lp.insert(pos.min(lp.len()), (c, Sense::Forward));
            if let (Some(pcurve), Some(interval)) = (uv_segment(from, to), Extent1d::new(0.0, 1.0))
            {
                given.push(Given {
                    edge: c,
                    sense: Sense::Forward,
                    pcurve,
                    interval,
                    bound: None,
                });
            }
        }
    }
    Ok(())
}

/// The straight uv segment from `from` to `to` on `[0, 1]`: a collapsed side's pcurve.
fn uv_segment(from: Point2, to: Point2) -> Option<Curve2> {
    let kv = KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).ok()?;
    let line = NurbsCurve::new(kv, vec![[from.x, from.y], [to.x, to.y]], None).ok()?;
    Some(Curve2::Nurbs(Arc::new(line)))
}

/// The curve that stands at `p` over `[0, 1]`: a collapsed side's edge, for its gap.
fn constant(p: Point3) -> Option<Curve> {
    let kv = KnotVector::new(1, vec![0.0, 0.0, 1.0, 1.0]).ok()?;
    let c = NurbsCurve::new(kv, vec![[p.x, p.y, p.z]; 2], None).ok()?;
    Some(Curve::Nurbs(Arc::new(c)))
}

/// A uv jump between two uses past this is a jump the build looks into.
const JUMP: f64 = 1e-6;

/// The vertex a use ends at: its edge's end forward, its start reversed.
fn end(ends: &BTreeMap<EdgeId, [VertexId; 2]>, (e, s): (EdgeId, Sense)) -> Option<VertexId> {
    ends.get(&e)
        .map(|v| if s == Sense::Forward { v[1] } else { v[0] })
}

/// A face's loop as the writer takes it, or a lone vertex.
enum LoopIn {
    Edges(Vec<(EdgeId, Sense)>),
    /// A vertex loop at its vertex.
    Vertex(VertexId),
}

/// A face's loops as edge ids and senses, or vertices.
fn loops(index: &Index, f: &record::Face, site: Site) -> Result<Vec<LoopIn>, BuildError> {
    let mut out = Vec::with_capacity(f.loops.len());
    for l in &f.loops {
        out.push(match l {
            Loop::Edges { edges } => LoopIn::Edges(
                edges
                    .iter()
                    .map(|u| {
                        let sense = if u.forward {
                            Sense::Forward
                        } else {
                            Sense::Reversed
                        };
                        Ok((at(&index.edges, u.edge, site)?, sense))
                    })
                    .collect::<Result<_, BuildError>>()?,
            ),
            Loop::Vertex { vertex } => LoopIn::Vertex(at(&index.vertices, *vertex, site)?),
        });
    }
    Ok(out)
}

/// A vertex loop's record: the one collapsed use standing at the vertex's uv on the surface.
fn vertex_loop(
    draft: &Draft,
    surface: &Surface,
    edge: EdgeId,
    vertex: VertexId,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<LoopRecord, PcurveWriteError> {
    let at = draft
        .vertex(vertex)
        .map(scx_brep::Vertex::point)
        .ok_or_else(|| {
            PcurveWriteError::Absent(scx_brep::Absent {
                entity: vertex.into(),
            })
        })?;
    let foot = surface
        .invert(at, None, None, budget, stop)
        .map_err(|_| PcurveWriteError::Pending { edge })?;
    Ok(LoopRecord::new(vec![EdgeUse::new(
        edge,
        Sense::Forward,
        UseGeom::Point(foot.foot().at),
    )]))
}

/// Each vertex a curve end stands off past the reaches, raised to the gap measured
/// ([`Basis::Measured`]), the edges taken in record order, each end as the finish's edge check
/// meets it ([`Draft::edge_end_off`]): the raise the heal makes at the finish (86 R22,
/// [`crate::open`]), made before the faces' loops are written so that their joints at the
/// vertex hold within its reach. A vertex raised twice keeps one [`Raise`], its first
/// `before` and its last `after`. An end whose gap no accuracy holds is left to the finish,
/// which refuses it.
fn raise_ends(draft: &mut Draft, edges: &[EdgeId], doc: Document) -> Vec<Raise> {
    let mut raised: Vec<Raise> = Vec::new();
    for &e in edges {
        // Each raise puts the end it answers within (its reach is past the gap), so an edge
        // is met at most once per end.
        for _ in 0..2 {
            let Some(scx_brep::GeometryCause::EdgeEndOffVertex { vertex, gap, .. }) =
                draft.edge_end_off(e, &doc)
            else {
                break;
            };
            let Some(after) = Recorded::measured(gap).map(Arc::new) else {
                break;
            };
            let acc = after.acc;
            let Some(rec) = draft.vertex_mut(vertex) else {
                break;
            };
            let before = rec
                .accuracy
                .replace(after)
                .map_or(Accuracy::ZERO, |r| r.acc);
            match raised
                .iter_mut()
                .find(|r| r.entity == Entity::Vertex(vertex))
            {
                Some(r) => r.after = acc,
                None => raised.push(Raise {
                    entity: Entity::Vertex(vertex),
                    before,
                    after: acc,
                }),
            }
        }
    }
    raised
}

/// Each edge of `loops` whose curve stands off `surface` past its reach, its accuracy (the
/// curve's distance from its faces' surfaces) raised to the miss measured, [`Basis::Measured`]
/// (PF2474): decided before the face's loops are written, by the exact writer's own test
/// ([`Draft::off_surface_miss`]), so the writer then projects that use within the raised reach
/// and writes the face once, `OffSurface` staying a plain refusal. A NURBS curve on a NURBS
/// face with a record pcurve `given` keeps that pcurve and is not tested (the writer does not
/// test it either). An edge met again on another face keeps one [`Raise`], its first `before`
/// and its last `after` (each raise is past the reach it had, so past the last).
fn raise_off_surface(
    draft: &mut Draft,
    surface: &Surface,
    loops: &[Vec<(EdgeId, Sense)>],
    given: &[Given],
    res: Resolution,
    raised: &mut Vec<Raise>,
) {
    let mut seen: Vec<EdgeId> = Vec::new();
    for &(e, _) in loops.iter().flatten() {
        if seen.contains(&e) {
            continue;
        }
        seen.push(e);
        let kept = matches!(surface, Surface::Nurbs(_))
            && given.iter().any(|g| g.edge == e)
            && matches!(
                draft.edge(e).and_then(scx_brep::Edge::shape),
                Some(EdgeShape::Curve {
                    curve: Curve::Nurbs(_),
                    ..
                })
            );
        if kept {
            continue;
        }
        // perf: one more exact-pcurve test per distinct edge of each face under a heal (the
        // writer makes it again); Exact pays nothing.
        let Some(miss) = draft.off_surface_miss(e, surface, res) else {
            continue;
        };
        let Some(after) = Recorded::measured(Length::from_mm(miss)).map(Arc::new) else {
            continue;
        };
        let acc = after.acc;
        let Some(rec) = draft.edge_mut(e) else {
            continue;
        };
        let before = rec
            .accuracy
            .replace(after)
            .map_or(Accuracy::ZERO, |r| r.acc);
        match raised.iter_mut().find(|r| r.entity == Entity::Edge(e)) {
            Some(r) => r.after = acc,
            None => raised.push(Raise {
                entity: Entity::Edge(e),
                before,
                after: acc,
            }),
        }
    }
}

/// The accuracy a heal restates the kept edge `e` to (PF2240): where its curve's certified
/// distance from `surface` ([`curve_surface_gap`](scx_surface::curve_surface_gap), the gap
/// the check reads against the edge's reach) is not proved within that reach, the gap
/// searched on to a tenth of that reach, `g` its bracket's upper end, and the accuracy the pin's healer gives
/// an edge for it, `1.1 g - tau_0` (its `calc_gap_zone_tol`, [`TOL_GAP_GAIN`]; `tau_0` the
/// zone), at least `g`. `None` for a curve proved within its reach, and for a gap the search
/// cannot bracket (the writer then decides the use as before).
fn kept_off_surface(
    draft: &Draft,
    e: EdgeId,
    surface: &Surface,
    res: Resolution,
    budget: &mut Budget,
    stop: &Stop,
) -> Option<f64> {
    let view = draft.edge(e)?;
    let EdgeShape::Curve { curve, interval } = view.shape()? else {
        return None;
    };
    let zone = res.zone().mm();
    let re = view
        .accuracy()
        .map_or(zone, |r| r.acc.length().mm().max(zone));
    let past = move |b: Bracket| b.exceeds(re) != Some(false);
    let (first, then) = curve_surface_gap_then(
        curve,
        interval,
        surface,
        Aim::near(re),
        Aim::Width((TOL_GAP_GAIN - 1.0) * re),
        past,
        budget,
        stop,
    )
    .ok()?;
    if !past(first) {
        return None;
    }
    let g = then?.upper();
    Some(g.max(TOL_GAP_GAIN * g - zone))
}

fn p3([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x, y, z)
}

/// Why a face's loops were not written.
enum Written {
    Pcurve(PcurveWriteError),
    Full(scx_brep::TableFull),
}

/// The face's loops written as the exact writer gives them; where it has no closed form, as the
/// fitter does, handed `given`. Where the writer asks for a collapsed edge at a pole joint, one
/// is inserted there (at most once per joint: a joint asked for again is refused). Under
/// [`Trust::Heal`], a given pcurve proved past its edge's reach takes the gap measured as its
/// bound (once per given: a given with a bound is written as it is, so this ends), its
/// accuracy pushed to `heals` ([`build_as`]).
#[allow(clippy::too_many_arguments)]
fn write_loops(
    draft: &mut Draft,
    ends: &BTreeMap<EdgeId, [VertexId; 2]>,
    surface: &Surface,
    loops: &mut [Vec<(EdgeId, Sense)>],
    (given, face, trust, heals): (&mut Vec<Given>, Option<Length>, Trust, &mut Vec<Accuracy>),
    proofs: Proofs,
    raised: &mut Vec<Raise>,
    doc: Document,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<(Vec<LoopRecord>, Vec<FittedUse>), Written> {
    // On a spline face the record's own pcurve of a spline edge is kept (the pin's glue keeps
    // a recorded trim curve), so such a face is written by the fitter, which hands it on.
    let mut fitting = matches!(surface, Surface::Nurbs(_))
        && loops.iter().flatten().any(|&(e, _)| {
            draft
                .edge(e)
                .and_then(scx_brep::Edge::shape)
                .is_some_and(|s| {
                    matches!(
                        s,
                        EdgeShape::Curve {
                            curve: Curve::Nurbs(_),
                            ..
                        }
                    )
                })
        });
    let joints: usize = loops.iter().map(Vec::len).sum();
    let mut inserted = 0usize;
    loop {
        let written = if fitting {
            match face {
                Some(face) => draft
                    .fitted_loops_in_face(surface, loops, given, face, &doc, proofs, budget, stop),
                None => draft.fitted_loops(surface, loops, given, &doc, proofs, budget, stop),
            }
        } else {
            draft
                .exact_loops(surface, loops, &doc)
                .map(|r| (r, Vec::new()))
        };
        match written {
            Ok(r) => return Ok(r),
            Err(PcurveWriteError::NeedsFit { .. }) if !fitting => fitting = true,
            Err(e @ PcurveWriteError::PoleNeedsEdge { lp, at }) if inserted < joints => {
                let l = loops.get_mut(lp).ok_or(Written::Pcurve(e))?;
                let n = l.len().max(1);
                let &u = l.get(at % n).ok_or(Written::Pcurve(e))?;
                let v = start(ends, u).ok_or(Written::Pcurve(e))?;
                let c = draft
                    .add_edge(EdgeGeom::new(EdgeShape::Collapsed, [v, v]))
                    .map_err(Written::Full)?;
                l.insert(at % n, (c, Sense::Forward));
                inserted += 1;
            }
            Err(e @ PcurveWriteError::PastReach { edge, gap }) if trust == Trust::Heal => {
                // A kept trim past its tube where the edge's own curve stands off the surface
                // past its reach (PF2240): the edge's accuracy is restated from that gap, as
                // the pin's healer restates it, and the face written once more; the trim is
                // then held to the raised reach and kept with its certified gap. The check
                // reads that one bound. An edge is restated at most once; past that the use's
                // bound below holds the rest.
                // perf: one certified curve/surface gap per kept trim found past its tube
                // under a heal; Exact and every trim within its tube pay nothing.
                if !raised.iter().any(|r| r.entity == Entity::Edge(edge))
                    && let Some(miss) =
                        kept_off_surface(draft, edge, surface, doc.resolution(), budget, stop)
                    && let Some(after) = Recorded::measured(Length::from_mm(miss)).map(Arc::new)
                    && let Some(rec) = draft.edge_mut(edge)
                    // Never to less than it states: that holds on its other face too (PF7470).
                    && rec.accuracy.as_ref().is_none_or(|r| r.acc < after.acc)
                {
                    let acc = after.acc;
                    let before = rec
                        .accuracy
                        .replace(after)
                        .map_or(Accuracy::ZERO, |r| r.acc);
                    match raised.iter_mut().find(|r| r.entity == Entity::Edge(edge)) {
                        Some(r) => r.after = acc,
                        None => raised.push(Raise {
                            entity: Entity::Edge(edge),
                            before,
                            after: acc,
                        }),
                    }
                    continue;
                }
                // The heal's raise (86 R22): a trim standing off a curve that lies on the
                // surface is taken with the gap the writer measured as its use's bound, and
                // the face written once more with it.
                if !given.iter().any(|g| g.edge == edge) {
                    given.extend(exact_givens(draft, edge, surface, loops, doc.resolution()));
                }
                let g = given
                    .iter_mut()
                    .find(|g| g.edge == edge && g.bound.is_none())
                    .ok_or(Written::Pcurve(e))?;
                let after = Recorded::measured(Length::from_mm(gap.upper()))
                    .map(Arc::new)
                    .ok_or(Written::Pcurve(e))?;
                heals.push(after.acc);
                g.bound = Some(after);
                // The writer reads the bound only from a pcurve it is handed: a face of exact
                // forms alone is not handed any before this (PF7470).
                fitting = true;
            }
            Err(e) => return Err(Written::Pcurve(e)),
        }
    }
}

/// The uses of `edge` in `loops`, each with the exact form the writer finds for it on
/// `surface`: for a heal's bound on a use the record's trim was not handed on for (an offset
/// face whose saved form has its parameters swapped, PF7470). Empty where the edge has none.
fn exact_givens(
    draft: &Draft,
    edge: EdgeId,
    surface: &Surface,
    loops: &[Vec<(EdgeId, Sense)>],
    res: Resolution,
) -> Vec<Given> {
    let Some(EdgeShape::Curve { curve, interval }) =
        draft.edge(edge).and_then(scx_brep::Edge::shape)
    else {
        return Vec::new();
    };
    let Ok(pcurve) = pcurve_of(curve, surface, *interval, res) else {
        return Vec::new();
    };
    loops
        .iter()
        .flatten()
        .filter(|&&(e, _)| e == edge)
        .map(|&(edge, sense)| Given {
            edge,
            sense,
            pcurve: pcurve.clone(),
            interval: *interval,
            bound: None,
        })
        .collect()
}

/// The tolerance (a diameter, mm) of the record face `f`, as the pin's import gives a face its
/// own (`own_tolerances` in its record conversion): the least of its loops' edges' and its
/// vertex loops' vertices' tolerances, at most the body's. A given trim on the face is held to
/// its edge's reach plus half of it ([`Draft::fitted_loops_in_face`]), the pin's Edge test 13.
fn face_tolerance(body: &Brep, f: &record::Face) -> f64 {
    let mut t = body.tolerance;
    for l in &f.loops {
        match l {
            Loop::Edges { edges } => {
                for u in edges {
                    if let Some(e) = body.edges.get(u.edge as usize) {
                        t = t.min(e.tolerance);
                    }
                }
            }
            Loop::Vertex { vertex } => {
                if let Some(v) = body.vertices.get(*vertex as usize) {
                    t = t.min(v.tolerance);
                }
            }
        }
    }
    t
}

/// The record's pcurves of a face whose geometry is a spline, for each use whose edge has no
/// form (the record's parameter is the edge's): its uv is the kernel's.
fn givens(
    body: &Brep,
    intervals: &[Extent1d],
    f: &record::Face,
    loops: &[Vec<(EdgeId, Sense)>],
) -> Vec<Given> {
    let mut out = Vec::new();
    let edge_loops = f.loops.iter().filter_map(|l| match l {
        Loop::Edges { edges } => Some(edges),
        Loop::Vertex { .. } => None,
    });
    for (uses, edges) in edge_loops.zip(loops) {
        for (u, &(edge, sense)) in uses.iter().zip(edges) {
            let (Some(e), Some(&interval)) = (
                body.edges.get(u.edge as usize),
                intervals.get(u.edge as usize),
            ) else {
                continue;
            };
            if e.nurbs.is_some()
                || out
                    .iter()
                    .any(|g: &Given| g.edge == edge && g.sense == sense)
            {
                continue;
            }
            let Some(pcurve) = pcurve(&u.pcurve) else {
                continue;
            };
            out.push(Given {
                edge,
                sense,
                pcurve,
                interval,
                bound: None,
            });
        }
    }
    out
}

/// A record pcurve as the kernel's NURBS curve in uv; `None` where it is not one (the fitter
/// then fits the use).
fn pcurve(c: &record::Curve2) -> Option<Curve2> {
    let n = match c {
        record::Curve2::Spline { knots, points } => {
            let kv =
                KnotVector::new(knots.len().checked_sub(points.len() + 1)?, knots.clone()).ok()?;
            NurbsCurve::new(kv, points.clone(), None).ok()?
        }
        record::Curve2::RationalSpline { knots, homogeneous } => {
            let kv = KnotVector::new(
                knots.len().checked_sub(homogeneous.len() + 1)?,
                knots.clone(),
            )
            .ok()?;
            let weighted = homogeneous.iter().map(|h| [h[0], h[1]]).collect();
            let weights = homogeneous.iter().map(|h| h[2]).collect();
            NurbsCurve::from_homogeneous(kv, weighted, weights).ok()?
        }
    };
    Some(Curve2::Nurbs(Arc::new(n)))
}
