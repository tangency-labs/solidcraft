//! Not upstream (#24625): an inset shell's step along a round tangent to an open face, carried
//! on past an edge where the round's offset and another neighbour's part.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`OffsetExecutive::open_lens_candidates`] | none |
//! | [`OffsetExecutive::note_open_lenses`] | none |
//! | [`OffsetExecutive::rebuild_around_open_lenses`] | none |
//!
//! **The event.** An open face O, a neighbour N1 tangent to it along their edges (a round on
//! a top's edge; the shell steps down from O to N1's offset along them), and a neighbour N2
//! that meets N1 along an edge E whose two ends A and B are where O, N1 and N2 meet, and only
//! they (a boss on the top that crosses the round's tangent edge, its wall meeting the round).
//! Where the shell moves N1 and N2 in by the wall, their offsets no longer meet: E has no
//! offset (its two offsets part, `note_open_lenses`). The offset has no corner at A or B:
//! the step from O down to N1's offset runs on past E along the tangent curve, and O's edges
//! with N2 close on themselves (their trim takes their whole curve, `whole_across_open_lens`):
//! O's offset has a loop more than O has. This is the "loops touch or cross" event of an
//! offset (`docs/offset-and-shell.md` §5.1) at an opening: the tangent curve and N2's foot
//! crossed in the input and are apart in the offset.
//!
//! **How it is decided.** From the topology (`open_lens`) and E's own mating: E's offsets
//! were not mated, or both its trim's ends were the drops of A and B (no neighbour's offset
//! reaches it at either end).
//!
//! **What is built.** Once every edge is mated (O's edges with N1 hold their step for this,
//! `open_lens_steps`; O's edges with N2, held until E is decided, take their whole curves):
//! - O's offset rebuilt: its loop through A and B with the tangent curve's stretch from A to
//!   B in place of O's edges with N2, which make a loop of their own;
//! - N1's offset rebuilt: E replaced by that stretch, and O's edges with N1 by their own
//!   curves, moved to N1's offset (by the wall along O's normal, which is N1's along a
//!   tangent edge);
//! - N2's offset rebuilt without E;
//! - the step: one face per stretch, swept from O's plane down to N1's offset, as the step
//!   along a tangent edge between an open face and a kept face is.
//!
//! Each offset face is rebuilt on its own surface from its loops' curves
//! (`make_face_with_curve_owners`), as a face whose loops cross is (`crossing_loops`), and
//! takes the old face's places in the maps. The merge joins them.
//!
//! Deviations: none (no upstream counterpart). No recursion; every loop is bounded by its
//! face's edge uses.

use std::collections::{BTreeMap, BTreeSet};

use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::NotifyOperation;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::offset::offset_geometry_creation::b_spline_with_nurb;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3::{delete_face_with_body_identity, DeleteFaceOptions};
use crate::topology::brep::p7::{make_face_with_curve_owners, FaceCurvesInput};
use crate::topology::edge::{self, NotificationStores, NotifyState};
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::face::p2 as face2;
use crate::topology::topology;
use crate::topology::{vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::open_lens";

fn missing(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// One curve of a rebuilt loop: its 3D curve, its UV curve on the rebuilt face's surface,
/// its orientation in the loop, and the source edge uses it stands for.
pub(super) struct Slot {
    pub(super) curve: Curve,
    pub(super) uv: Option<Curve>,
    pub(super) orientation: OrientType,
    pub(super) sources: Vec<EdgeuseId>,
    /// Oriented to start where the slot before it ends (a lens's arc put in a loop).
    pub(super) chain: bool,
    /// The UV curve of the edge this slot's curve replaces, where it runs along a
    /// periodic surface's seam: the branch of its drop on that side is taken.
    pub(super) near: Option<Curve>,
    /// The whole of the closed curve the slot's edge lies on (an offset edge's), where it is
    /// closed.
    pub(super) whole: Option<Curve>,
    /// The points of the slot's edge's two vertices (an offset edge's), where its curve may
    /// not reach them yet (an edge whose trim was held).
    pub(super) vertices: Option<[Point3; 2]>,
}

/// An offset face's loop as it stands: each edge use a slot, with the source edge it is the
/// offset of.
pub(super) type OffsetLoop = Vec<(Slot, Option<EdgeId>)>;

/// Each loop occurrence on the rebuilt face's first side, with its source uses.
/// A seam has two occurrences on that side, though both own the same edge.
type UseSources = Vec<(EdgeuseId, Vec<EdgeuseId>)>;

/// A slot's UV branch and loop direction, kept through face construction.
struct SlotSource {
    at: Point3,
    along: Vec3,
    sources: Vec<EdgeuseId>,
}

/// The curve of edge `e` of `b` trimmed to the edge's interval.
fn edge_arc(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Curve> {
    let mut c = edge::curve(b, e)?
        .ok_or_else(|| missing("edge without curve"))?
        .copy(k)?;
    let mut ivl = edge::interval(b, e)?;
    c.trim(k, &mut ivl, TrimMode::Notify)?;
    Ok(c)
}

/// `c` moved by `v`.
fn moved(k: &Kernel, c: &Curve, v: Vec3) -> Result<Curve> {
    let mut m = c.copy(k)?;
    let mut by = Axis2Placement::default();
    by.translate(v);
    m.transform(k, &by, None)?;
    Ok(m)
}

/// The two ends of `c` as `o` orients it.
pub(super) fn ends(k: &Kernel, c: &Curve, o: OrientType) -> Result<(Point3, Point3)> {
    let ivl = c.natural_interval();
    let a = c.evaluate_point(k, ivl.min())?;
    let b = c.evaluate_point(k, ivl.max())?;
    Ok(if o == OrientType::Same {
        (a, b)
    } else {
        (b, a)
    })
}

/// The orientation that runs `arc` the way `old`'s curve runs in its loop, read from their
/// tangents at their middles (an arc put in place of an edge that runs along it).
pub(super) fn orient_like(k: &Kernel, arc: &Curve, old: &Slot) -> Result<OrientType> {
    let tangent = |c: &Curve| -> Result<Vec3> {
        let ivl = c.natural_interval();
        c.evaluate(k, ivl.evaluate(0.5), 1, true, true)?
            .get(1)
            .copied()
            .ok_or_else(|| missing("curve without tangent"))
    };
    let along = tangent(&old.curve)?;
    let along = if old.orientation == OrientType::Same {
        along
    } else {
        along * -1.0
    };
    Ok(if tangent(arc)?.dot(along) >= 0.0 {
        OrientType::Same
    } else {
        OrientType::Opposite
    })
}

/// Straight `c` with its end nearer the plane through `on` normal to `n` carried on to that
/// plane (an edge along a column's ruling that the lens's offset cut short of the open
/// face's plane).
///
/// # Errors
///
/// [`SolidError::Unsupported`] for a curve that is not straight or runs along the plane;
/// those of the evaluations and of the segment's construction.
fn carried_to_plane(k: &Kernel, c: &Curve, on: Point3, n: Vec3) -> Result<Curve> {
    let ivl = c.natural_interval();
    let a = c.evaluate_point(k, ivl.min())?;
    let b = c.evaluate_point(k, ivl.max())?;
    if c.is_line(k, 10, 1e-9 * (1.0 + a.max_dimension()))?
        .is_none()
    {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "an edge cut short past a parted edge that is not straight is not carried on \
                     to the plane yet",
        });
    }
    let da = (a - on).dot(n);
    let db = (b - on).dot(n);
    let run = db - da;
    if run.abs() <= f64::EPSILON * (1.0 + da.abs().max(db.abs())) {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "an edge cut short past a parted edge runs along the plane",
        });
    }
    // the point where the line through a and b meets the plane
    let t = -da / run;
    let hit = a + (b - a) * t;
    let (start, end) = if da.abs() <= db.abs() {
        (hit, b)
    } else {
        (a, hit)
    };
    Ok(Curve::from(BSplineCurve::create_line_segment(
        3, start, end,
    )?))
}

pub(super) fn flip(o: OrientType) -> OrientType {
    if o == OrientType::Same {
        OrientType::Opposite
    } else {
        OrientType::Same
    }
}

fn between(faces: &[FaceId], a: FaceId, b: FaceId) -> bool {
    faces.len() == 2 && faces.contains(&a) && faces.contains(&b)
}

/// Not upstream (#24625): an edge where an open face's tangent step and another neighbour may
/// part (see the module notes).
pub(super) struct OpenLens {
    /// The edge E.
    pub(super) edge: EdgeId,
    /// The open face.
    pub(super) open: FaceId,
    /// E's two ends.
    pub(super) vertices: [VertexId; 2],
    /// E's two faces.
    pub(super) neighbours: [FaceId; 2],
}

impl OpenLens {
    /// Whether `edge` of `original` runs between E's two ends and is not E: its trim waits
    /// for E's to be decided.
    pub(super) fn spans(&self, original: &Brep, edge: EdgeId) -> Result<bool> {
        if edge == self.edge {
            return Ok(false);
        }
        let (Some(a), Some(b)) = (
            edge::start_vertex(original, edge)?,
            edge::end_vertex(original, edge)?,
        ) else {
            return Ok(false);
        };
        Ok(a != b && self.vertices.contains(&a) && self.vertices.contains(&b))
    }
}

/// The faces of `original` at vertex `v`, sorted, each once.
fn faces_at(original: &Brep, v: VertexId) -> Result<Vec<FaceId>> {
    let mut faces = vertex::faces(original, v)?;
    faces.sort_unstable();
    faces.dedup();
    Ok(faces)
}

/// The plane face `f` of `b` lies on, by a point and its unit normal facing out of the body;
/// `None` for a face on any other surface.
pub(super) fn outward_plane(b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let (point, normal, _) = plane.is_planar();
    let Ok(normal) = normal.unitize() else {
        return Ok(None);
    };
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let out = match eu::faceuse_orientation(b, fu)? {
        OrientType::Same => normal,
        _ => normal * -1.0,
    };
    Ok(Some((point, out)))
}

/// Edge `e` of `original` as an [`OpenLens`]: an open edge between two faces neither of which
/// is in `open`, whose two ends are each where those two faces and one face of `open` on a
/// plane meet, and only they, the same open face at both. `None` for any other edge.
fn open_lens(original: &Brep, e: EdgeId, open: &[FaceId]) -> Result<Option<OpenLens>> {
    let faces = edge::faces(original, e, None)?;
    let [n1, n2] = faces.as_slice() else {
        return Ok(None);
    };
    if n1 == n2 || open.contains(n1) || open.contains(n2) {
        return Ok(None);
    }
    let (Some(a), Some(b)) = (
        edge::start_vertex(original, e)?,
        edge::end_vertex(original, e)?,
    ) else {
        return Ok(None);
    };
    if a == b {
        return Ok(None);
    }
    let mut o = None;
    for v in [a, b] {
        let at = faces_at(original, v)?;
        let others: Vec<FaceId> = at.iter().copied().filter(|f| f != n1 && f != n2).collect();
        let ([one], 3) = (others.as_slice(), at.len()) else {
            return Ok(None);
        };
        if !open.contains(one) || o.is_some_and(|o| o != *one) {
            return Ok(None);
        }
        o = Some(*one);
    }
    let Some(o) = o else {
        return Ok(None);
    };
    if outward_plane(original, o)?.is_none() {
        return Ok(None);
    }
    Ok(Some(OpenLens {
        edge: e,
        open: o,
        vertices: [a, b],
        neighbours: [*n1, *n2],
    }))
}

impl OffsetExecutive {
    /// Not upstream (#24625): the edges of `original` that may be [`OpenLens`]es, in an inset
    /// shell, whose two faces both move: decided once they are mated (`note_open_lenses`).
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub(super) fn open_lens_candidates(&self, original: &Brep) -> Result<Vec<OpenLens>> {
        let mut found = Vec::new();
        if !self.inset() || self.shell_faces().is_empty() {
            return Ok(found);
        }
        let open = self.shell_faces().to_vec();
        for e in bp1::edges(original, None)? {
            let Some(lens) = open_lens(original, e, &open)? else {
                continue;
            };
            if lens.neighbours.iter().any(|n| self.is_collapsed_face(*n)) {
                continue;
            }
            found.push(lens);
        }
        Ok(found)
    }

    /// Not upstream (#24625): notes each of `candidates` whose two offsets part: E's offsets
    /// were not mated, or both ends of its trim were the drops of its ends. Its ends and its
    /// ring are kept for the edges between them and for the rebuild. Run once the candidates
    /// are mated, before the edges between their ends.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub(super) fn note_open_lenses(
        &mut self,
        original: &Brep,
        candidates: &[OpenLens],
    ) -> Result<()> {
        for lens in candidates {
            let uses = edge::edgeuses(original, lens.edge, None, None)?;
            let parted = uses.iter().all(|u| !self.mated_edgeuses.contains(u));
            let [a, b] = lens.vertices;
            let dropped = |v: VertexId| uses.iter().any(|u| self.dropped_ends.contains(&(*u, v)));
            if !(parted || (dropped(a) && dropped(b))) {
                continue;
            }
            self.open_lens_vertices.extend(lens.vertices);
            self.open_lens_rings
                .push((lens.edge, lens.open, lens.neighbours));
        }
        Ok(())
    }

    /// Not upstream (#24625): whether the edge of source uses `edgeuse` and `radial` lies
    /// between the open face of a noted [`OpenLens`] and one of its neighbours.
    ///
    /// # Errors
    ///
    /// Those of the topology queries.
    pub(super) fn around_open_lens(
        &self,
        original: &Brep,
        edgeuse: EdgeuseId,
        radial: EdgeuseId,
    ) -> Result<bool> {
        if self.open_lens_rings.is_empty() {
            return Ok(false);
        }
        let (Some(a), Some(b)) = (eu::face(original, edgeuse)?, eu::face(original, radial)?) else {
            return Ok(false);
        };
        Ok(self
            .open_lens_rings
            .iter()
            .any(|(_, o, ns)| (a == *o && ns.contains(&b)) || (b == *o && ns.contains(&a))))
    }

    /// Not upstream (#24625): rebuilds the offsets round every noted [`OpenLens`] (see the
    /// module notes). Run once every edge is mated, before the loop gaps are closed.
    ///
    /// # Errors
    ///
    /// Those of the face builds, the drops of the arcs onto the offset surfaces, the sweeps
    /// and the deletions; [`SolidError::Unsupported`] where the open face's edges with the
    /// second neighbour are not one edge (a split column is not built yet).
    pub(super) fn rebuild_around_open_lenses(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let rings = self.open_lens_rings.clone();
        for (lens, open, neighbours) in rings {
            self.rebuild_around_open_lens(kernel, original, lens, open, neighbours, notifications)?;
        }
        Ok(())
    }

    fn rebuild_around_open_lens(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        lens: EdgeId,
        open: FaceId,
        neighbours: [FaceId; 2],
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        // the tangent neighbour: the one whose edges with the open face held their step
        let mut tangent = None;
        for &(u, r) in &self.open_lens_steps {
            let (Some(a), Some(b)) = (eu::face(original, u)?, eu::face(original, r)?) else {
                continue;
            };
            for n in neighbours {
                if (a == open && b == n) || (b == open && a == n) {
                    tangent = Some(n);
                }
            }
        }
        let Some(tangent) = tangent else {
            return Ok(());
        };
        let column = if neighbours[0] == tangent {
            neighbours[1]
        } else {
            neighbours[0]
        };
        let (on_open, out) =
            outward_plane(original, open)?.ok_or_else(|| missing("open face not on a plane"))?;
        let down = out * (-self.offset_distance().abs());

        // the arcs round the circle on the open face's plane: the open face's edges with the
        // tangent neighbour and the lens's; the open face's edges with the column neighbour
        let mut arc_edges: BTreeSet<EdgeId> = BTreeSet::new();
        let mut column_edges: BTreeSet<EdgeId> = BTreeSet::new();
        for e in crate::topology::face::p4::edges(original, open, None, false, None)? {
            let fs = edge::faces(original, e, None)?;
            if between(&fs, open, tangent) {
                arc_edges.insert(e);
            } else if between(&fs, open, column) {
                column_edges.insert(e);
            }
        }
        let (Some(a), Some(b)) = (
            edge::start_vertex(original, lens)?,
            edge::end_vertex(original, lens)?,
        ) else {
            return Err(missing("edge without vertex"));
        };
        let gap = gap_between(kernel, original, &arc_edges, a, b)?;
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let mut stretches: Vec<(EdgeId, Curve)> = Vec::new();

        // the open face's offset: the arcs, with the lens's in place of the column's edges,
        // and the column's edges a loop of their own
        let o_face = self.offset_face_of(original, open)?;
        let mut o_loops = Vec::new();
        let mut inner = Vec::new();
        for slots in self.offset_loops(kernel, original, o_face)? {
            let touches = slots.iter().any(|(_, e)| {
                e.is_some_and(|e| arc_edges.contains(&e) || column_edges.contains(&e))
            });
            if !touches {
                o_loops.push(slots.into_iter().map(|(s, _)| s).collect());
                continue;
            }
            let mut outer = Vec::new();
            let mut lens_put = false;
            for (slot, e) in slots {
                match e {
                    Some(e) if arc_edges.contains(&e) => {
                        let curve = piece_stretch(kernel, original, e, &slot, [a, b], zero)?;
                        let orientation = orient_like(kernel, &curve, &slot)?;
                        stretches.push((e, curve.copy(kernel)?));
                        outer.push(Slot {
                            curve,
                            uv: None,
                            orientation,
                            ..slot
                        });
                    }
                    Some(e) if column_edges.contains(&e) => {
                        inner.push(slot);
                        if !lens_put {
                            lens_put = true;
                            outer.push(Slot {
                                curve: gap.copy(kernel)?,
                                uv: None,
                                orientation: OrientType::Same,
                                sources: Vec::new(),
                                chain: true,
                                near: None,
                                whole: None,
                                vertices: None,
                            });
                        }
                    }
                    _ => outer.push(slot),
                }
            }
            chain_orientations(kernel, &mut outer)?;
            o_loops.push(outer);
        }
        if inner.len() > 1 {
            inner = vec![whole_of(kernel, inner, original.tolerance())?];
        }
        if inner.len() != 1 {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason:
                    "an open face whose edges with the neighbour across a parted edge are more \
                         than one is not built yet",
            });
        }
        o_loops.push(inner);
        self.replace_offset_face(kernel, o_face, o_loops, notifications)?;

        // the tangent neighbour's offset: the arcs moved down to it, the stretch across E in
        // E's place
        let t_face = self.offset_face_of(original, tangent)?;
        let mut t_loops = Vec::new();
        for slots in self.offset_loops(kernel, original, t_face)? {
            let mut out_slots = Vec::new();
            for (slot, e) in slots {
                match e {
                    Some(e) if arc_edges.contains(&e) => {
                        let curve = piece_stretch(kernel, original, e, &slot, [a, b], down)?;
                        let orientation = orient_like(kernel, &curve, &slot)?;
                        out_slots.push(Slot {
                            curve,
                            uv: None,
                            orientation,
                            ..slot
                        });
                    }
                    Some(e) if e == lens => {
                        out_slots.push(Slot {
                            curve: moved(kernel, &gap, down)?,
                            uv: None,
                            chain: true,
                            ..slot
                        });
                    }
                    _ => out_slots.push(slot),
                }
            }
            chain_orientations(kernel, &mut out_slots)?;
            t_loops.push(out_slots);
        }
        self.replace_offset_face(kernel, t_face, t_loops, notifications)?;

        // the column neighbour's offset: without E, the open face's edges with it whole, and
        // its edges that ended at a vertex of E's own (none where E runs from A to B alone)
        // carried on to the open face's plane
        let lens_column: BTreeSet<EdgeId> = [lens].into_iter().collect();
        let cut_on_lens: BTreeSet<VertexId> = BTreeSet::new();
        let c_face = self.offset_face_of(original, column)?;
        let mut c_loops = Vec::new();
        for slots in self.offset_loops(kernel, original, c_face)? {
            let mut kept: Vec<Slot> = Vec::new();
            let mut pieces: Vec<Slot> = Vec::new();
            let mut pieces_at: Option<usize> = None;
            for (slot, e) in slots {
                let Some(e) = e else {
                    kept.push(slot);
                    continue;
                };
                if lens_column.contains(&e) {
                    continue;
                }
                if column_edges.contains(&e) {
                    pieces.push(slot);
                    if pieces_at.is_none() {
                        pieces_at = Some(kept.len());
                    }
                    continue;
                }
                let at_cut = [
                    edge::start_vertex(original, e)?,
                    edge::end_vertex(original, e)?,
                ]
                .into_iter()
                .flatten()
                .any(|v| cut_on_lens.contains(&v));
                if at_cut {
                    let near = slot.uv.as_ref().map(|u| u.copy(kernel)).transpose()?;
                    kept.push(Slot {
                        curve: carried_to_plane(kernel, &slot.curve, on_open, out)?,
                        uv: None,
                        near,
                        ..slot
                    });
                } else {
                    kept.push(slot);
                }
            }
            if let Some(at) = pieces_at {
                let one = if pieces.len() == 1 {
                    pieces
                        .into_iter()
                        .next()
                        .ok_or_else(|| missing("no piece"))?
                } else {
                    whole_of(kernel, pieces, original.tolerance())?
                };
                // the pieces' one slot where the first of them was
                let mut one = Some(one);
                let mut placed = Vec::new();
                for (i, slot) in kept.into_iter().enumerate() {
                    if i == at {
                        placed.extend(one.take());
                    }
                    placed.push(slot);
                }
                placed.extend(one.take());
                kept = placed;
            }
            start_closed_curves_at_neighbours(kernel, &mut kept)?;
            c_loops.push(kept);
        }
        self.replace_offset_face(kernel, c_face, c_loops, notifications)?;

        // the step: one face per arc, from the open face's plane down to the tangent
        // neighbour's offset
        stretches.push((lens, gap));
        for (e, arc) in stretches {
            let mut spline =
                b_spline_with_nurb(kernel, &arc)?.ok_or_else(|| missing("arc with no B-spline"))?;
            let surface = Surface::from(BSplineSurface::create_linear_sweep(&mut spline, down)?);
            let key_of = notifications.result_key_of;
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of,
            };
            let face = self.make_cap_face(
                kernel,
                surface,
                Vec::new(),
                Vec::new(),
                &[],
                &mut NotifyState::from_kernel_stores(&mut stores),
            )?;
            self.push_closing_face(face);
            self.relate_edge_face(e, face);
        }
        Ok(())
    }

    /// The one offset face of `original`'s face `f`.
    pub(super) fn offset_face_of(&self, original: &Brep, f: FaceId) -> Result<FaceId> {
        let (same, opposite) = face2::faceuses(original, f)?;
        let mut found = Vec::new();
        for fu in [same, opposite].into_iter().flatten() {
            for g in self.faceuse_to_faces.seconds(fu) {
                if !found.contains(&g) {
                    found.push(g);
                }
            }
        }
        match found.as_slice() {
            [g] => Ok(*g),
            _ => Err(missing("face without one offset face")),
        }
    }

    /// The loops of offset face `g` as they stand, each edge use a slot with the source
    /// edge it is the offset of (`None` for an edge of no source).
    pub(super) fn offset_loops(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        g: FaceId,
    ) -> Result<Vec<OffsetLoop>> {
        let mut uses_by_loop = Vec::new();
        {
            let b = self
                .offset_brep_mut()
                .ok_or_else(|| missing("no offset B-rep"))?;
            let fu = b
                .face(g)?
                .faceuse
                .ok_or_else(|| missing("offset face without use"))?;
            for lu in eu::faceuse_loopuses(b, fu, false, None)? {
                uses_by_loop.push(eu::loopuse_edgeuses(b, lu)?);
            }
        }
        let mut loops = Vec::new();
        for uses in uses_by_loop {
            let mut slots = Vec::new();
            for ou in uses {
                let mut sources = self.edgeuse_to_edgeuses.firsts(ou);
                if sources.is_empty() {
                    let b = self
                        .offset_brep_mut()
                        .ok_or_else(|| missing("no offset B-rep"))?;
                    if let Some(m) = eu::mate(b, ou)? {
                        sources = self.edgeuse_to_edgeuses.firsts(m);
                    }
                }
                let mut source_edge = None;
                for &src in &sources {
                    if let Some(e) = eu::edge(original, src)? {
                        source_edge = Some(e);
                    }
                }
                let b = self
                    .offset_brep_mut()
                    .ok_or_else(|| missing("no offset B-rep"))?;
                let e = eu::edge(b, ou)?.ok_or_else(|| missing("offset edge use without edge"))?;
                let curve = edge_arc(kernel, b, e)?;
                let whole = match edge::curve(b, e)? {
                    Some(c) => {
                        let ivl = c.natural_interval();
                        if c.is_closed(kernel, &ivl, b.tolerance())? {
                            Some(c.copy(kernel)?)
                        } else {
                            None
                        }
                    }
                    None => None,
                };
                let vertices = match (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) {
                    (Some(v0), Some(v1)) => Some([b.vertex(v0)?.point, b.vertex(v1)?.point]),
                    _ => None,
                };
                eu3::get_or_create_uv_trim_curve(kernel, b, ou, false, false, true)?.status?;
                let mut uv = eu::uv_trim_curve(b, ou)?
                    .0
                    .cloned()
                    .ok_or_else(|| missing("offset edge use without UV curve"))?;
                let mut ivl = edge::interval(b, e)?;
                uv.trim(kernel, &mut ivl, TrimMode::Notify)?;
                slots.push((
                    Slot {
                        curve,
                        uv: Some(uv),
                        orientation: eu::orientation(b, ou)?,
                        sources,
                        chain: false,
                        near: None,
                        whole,
                        vertices,
                    },
                    source_edge,
                ));
            }
            loops.push(slots);
        }
        Ok(loops)
    }

    /// Replaces offset face `old` by a face on its surface with `loops`, which takes its
    /// places in the maps; `old` goes with its edges.
    pub(super) fn replace_offset_face(
        &mut self,
        kernel: &mut Kernel,
        old: FaceId,
        loops: Vec<Vec<Slot>>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        self.replace_offset_face_on(kernel, old, None, loops, notifications)
            .map(|_| ())
    }

    /// [`Self::replace_offset_face`] on `on`, a surface and its parameters' domain, where
    /// given, in place of the old face's (solidcraft#18252: a recess's wall rebuilt on its
    /// whole cylinder, past the extension the old face was given).
    pub(super) fn replace_offset_face_on(
        &mut self,
        kernel: &mut Kernel,
        old: FaceId,
        on: Option<(Surface, Extent2d)>,
        loops: Vec<Vec<Slot>>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<FaceId> {
        let faces = self.split_offset_face_on(kernel, old, on, vec![loops], notifications)?;
        faces
            .into_iter()
            .next()
            .ok_or_else(|| missing("no face made"))
    }

    /// [`Self::replace_offset_face_on`] by one face for each of `pieces` (its loops), all on
    /// the same surface (solidcraft#33621: a face that went round its seam, cut across, is
    /// the two pieces the seam parts, which share it as an edge). Each new face takes the old
    /// face's places in the maps.
    pub(super) fn split_offset_face_on(
        &mut self,
        kernel: &mut Kernel,
        old: FaceId,
        mut on: Option<(Surface, Extent2d)>,
        pieces: Vec<Vec<Vec<Slot>>>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<Vec<FaceId>> {
        let mut b = self
            .take_offset_brep()
            .ok_or_else(|| missing("no offset B-rep"))?;
        let mut made = Vec::new();
        let mut failed = None;
        let count = pieces.len();
        for (i, loops) in pieces.into_iter().enumerate() {
            // (the last piece takes the surface, each other one a copy)
            let piece_on = if i + 1 == count {
                on.take()
            } else {
                match &on {
                    Some((surface, domain)) => match surface.copy(kernel) {
                        Ok(copy) => Some((copy, *domain)),
                        Err(e) => {
                            failed = Some(e);
                            break;
                        }
                    },
                    None => None,
                }
            };
            match rebuild_face_in(kernel, &mut b, old, piece_on, loops, notifications) {
                Ok(m) => made.push(m),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        self.set_offset_brep(b);
        if let Some(e) = failed {
            return Err(e);
        }
        let new_faces: Vec<FaceId> = made.iter().map(|(f, _)| *f).collect();

        // the new faces take the old one's attributes (a draft's mark of a moved face, the
        // names the caller gave it) and its places
        for &new_face in &new_faces {
            let key_of = notifications.result_key_of;
            let mut stores = NotificationStores {
                records: &mut *notifications.records,
                attributes: &mut *notifications.attributes,
                key_of,
            };
            NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |_, env| {
                topology::notify(
                    env.records,
                    env.attributes,
                    env.context.as_deref_mut(),
                    NotifyOperation::Copy,
                    key_of(EntityRef::Face(old)),
                    Some(key_of(EntityRef::Face(new_face))),
                    None,
                    None,
                )
            })?;
        }
        for source in self.faceuse_to_faces.firsts(old) {
            self.faceuse_to_faces.remove_pair(source, old)?;
            for &new_face in &new_faces {
                self.faceuse_to_faces.relate_pair(source, new_face)?;
            }
        }
        for source in self.edge_to_faces.firsts(old) {
            self.edge_to_faces.remove_pair(source, old)?;
            for &new_face in &new_faces {
                self.edge_to_faces.relate_pair(source, new_face)?;
            }
        }
        for source in self.vertex_to_faces.firsts(old) {
            self.vertex_to_faces.remove_pair(source, old)?;
            for &new_face in &new_faces {
                self.vertex_to_faces.relate_pair(source, new_face)?;
            }
        }
        let b = self
            .offset_brep_mut()
            .ok_or_else(|| missing("no offset B-rep"))?;
        let mut gone = Vec::new();
        for e in crate::topology::face::p4::edges(b, old, None, false, None)? {
            gone.extend(edge::edgeuses(b, e, None, None)?);
        }
        // Each source keeps its face side (first face use or the other).
        // The slot identifies one loop occurrence there, including on a seam.
        let old_first = b.face(old)?.faceuse;
        let mut gone_sides = Vec::new();
        for &u in &gone {
            if eu::face(b, u)? == Some(old) {
                gone_sides.push((u, side_of(b, u)? == old_first));
            }
        }
        let mut new_sides = Vec::new();
        for (_, owned) in made {
            for (nu, sources) in owned {
                let mate =
                    eu::mate(b, nu)?.ok_or_else(|| missing("a rebuilt edge use has no mate"))?;
                new_sides.push((nu, sources.clone(), true));
                new_sides.push((mate, sources, false));
            }
        }
        let mut on_first: BTreeMap<EdgeuseId, bool> = BTreeMap::new();
        for (u, side) in gone_sides {
            for source in self.edgeuse_to_edgeuses.firsts(u) {
                on_first.insert(source, side);
            }
        }
        let mut new_uses = Vec::new();
        for (nu, sources, first) in new_sides {
            for src in sources {
                let side = on_first
                    .get(&src)
                    .copied()
                    .ok_or_else(|| missing("a rebuilt edge's source had no offset on the face"))?;
                if side == first {
                    new_uses.push((src, nu));
                }
            }
        }
        for u in gone {
            for source in self.edgeuse_to_edgeuses.firsts(u) {
                self.edgeuse_to_edgeuses.remove_pair(source, u)?;
            }
        }
        for (src, nu) in new_uses {
            self.edgeuse_to_edgeuses.relate_pair(src, nu)?;
        }
        let mut b = self
            .take_offset_brep()
            .ok_or_else(|| missing("no offset B-rep"))?;
        let body = notifications.result_brep;
        let key_of = notifications.result_key_of;
        let mut stores = NotificationStores {
            records: &mut *notifications.records,
            attributes: &mut *notifications.attributes,
            key_of,
        };
        let r =
            NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |kernel, env| {
                delete_face_with_body_identity(
                    kernel,
                    &mut b,
                    env,
                    old,
                    DeleteFaceOptions {
                        delete_edges_vertices: true,
                        do_region_nesting: true,
                        region_to_keep: None,
                    },
                    body,
                )
            });
        self.set_offset_brep(b);
        r?;
        Ok(new_faces)
    }
}

/// The face use edge use `u` of `b` lies in.
fn side_of(b: &Brep, u: EdgeuseId) -> Result<Option<crate::topology::FaceuseId>> {
    match eu::loopuse(b, u)? {
        Some(lu) => crate::topology::loopuse::faceuse(b, lu),
        None => Ok(None),
    }
}

/// The stretch of the curve of `original`'s edge `e` (an open face's edge along the tangent
/// neighbour) that its offset `slot` stands for, moved by `shift`: at an end of `e` that is one
/// of `lens_ends` the curve runs to that end (moved), at its other end to where `slot` ends
/// there (its offset vertex, settled by the faces beside it). Each end is placed on the curve
/// by its drop.
///
/// # Errors
///
/// Those of the drops, the trim and the move; [`SolidError::InvalidInput`] for an edge
/// without its curve or vertices.
fn piece_stretch(
    k: &Kernel,
    original: &Brep,
    e: EdgeId,
    slot: &Slot,
    lens_ends: [VertexId; 2],
    shift: Vec3,
) -> Result<Curve> {
    let c = edge::curve(original, e)?.ok_or_else(|| missing("edge without curve"))?;
    let (Some(v0), Some(v1)) = (
        edge::start_vertex(original, e)?,
        edge::end_vertex(original, e)?,
    ) else {
        return Err(missing("edge without vertex"));
    };
    let (s0, s1) = match slot.vertices {
        Some([p, q]) => (p, q),
        None => ends(k, &slot.curve, OrientType::Same)?,
    };
    let mut params = Vec::new();
    for v in [v0, v1] {
        let at = original.vertex(v)?.point;
        let target = if lens_ends.contains(&v) {
            at
        } else {
            // the slot's vertex nearer the vertex's own place moved, brought back to the curve
            let moved_at = at + shift;
            let near = if s0.distance(moved_at) <= s1.distance(moved_at) {
                s0
            } else {
                s1
            };
            near - shift
        };
        let ivl = c.natural_interval();
        let dropped = c.drop_point(
            k,
            &ivl,
            target,
            None,
            f64::MAX,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success {
            return Err(missing("a stretch's end does not drop onto its curve"));
        }
        params.push(dropped.parameter);
    }
    let (lo, hi) = match params.as_slice() {
        [p, q] => (p.min(*q), p.max(*q)),
        _ => return Err(missing("a stretch without two ends")),
    };
    let mut stretch = c.copy(k)?;
    let mut ivl = Extent1d::from_min_max(lo, hi);
    stretch.trim(k, &mut ivl, TrimMode::Notify)?;
    moved(k, &stretch, shift)
}

/// One slot for `pieces`, offset edges that lie on one closed curve (the column's edges with
/// the open face, cut at a vertex of the column's own): that whole curve (an arc's whole
/// circle, within `tol`), run the way the first piece runs, standing for all their sources.
///
/// # Errors
///
/// [`SolidError::Unsupported`] where the pieces' curve is not closed; those of the tangents.
fn whole_of(k: &Kernel, pieces: Vec<Slot>, tol: f64) -> Result<Slot> {
    let mut iter = pieces.into_iter();
    let Some(first) = iter.next() else {
        return Err(missing("no pieces"));
    };
    let whole = match first.whole.as_ref() {
        Some(c) => Some(c.copy(k)?),
        // an arc's whole circle
        None => match first.curve.is_arc(k, 10, tol)? {
            Some((frame, radius, _, _)) => Some(Curve::from(BSplineCurve::create_circle_segment(
                3,
                &frame,
                radius,
                0.0,
                360.0,
                NurbCircleParam::Quadratic,
            )?)),
            None => None,
        },
    };
    let Some(whole) = whole else {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "an open face's edges with the neighbour across a parted edge do not lie \
                     on one closed curve",
        });
    };
    let orientation = orient_like(k, &whole, &first)?;
    let mut sources = first.sources.clone();
    for p in iter {
        sources.extend(p.sources);
    }
    Ok(Slot {
        curve: whole,
        uv: None,
        orientation,
        sources,
        chain: false,
        near: first.near,
        whole: None,
        vertices: None,
    })
}

/// The one UV curve of `branches`, a curve's drop onto a surface; where it drops to more
/// (along a periodic surface's seam, one branch at each end of the period), the one whose
/// middle is nearest `near`'s.
///
/// # Errors
///
/// [`SolidError::Unsupported`] for no branch, or more than one and nothing to choose by.
fn nearest_branch(k: &Kernel, branches: Vec<Curve>, near: Option<&Curve>) -> Result<Curve> {
    let unsupported = || SolidError::Unsupported {
        operation: OP,
        reason: "a stretch carried past a parted edge does not drop onto its offset surface \
                 in one piece",
    };
    if branches.len() == 1 {
        return branches.into_iter().next().ok_or_else(unsupported);
    }
    let Some(near) = near else {
        return Err(unsupported());
    };
    let middle = |c: &Curve| -> Result<Point3> {
        let ivl = c.natural_interval();
        c.evaluate_point(k, ivl.evaluate(0.5))
    };
    let target = middle(near)?;
    let mut best: Option<(f64, Curve)> = None;
    for b in branches {
        let d = middle(&b)?.distance(target);
        if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, b));
        }
    }
    best.map(|(_, c)| c).ok_or_else(unsupported)
}

/// The stretch from `a` to `b` (E's ends) of the tangent curve that the open face's edges
/// with the tangent neighbour, `arc_edges`, lie on: a straight segment where they are
/// straight.
///
/// # Errors
///
/// [`SolidError::Unsupported`] where they are not straight (a circle's stretch is not
/// built yet); those of the evaluations and of the segment's construction.
fn gap_between(
    k: &Kernel,
    original: &Brep,
    arc_edges: &BTreeSet<EdgeId>,
    a: VertexId,
    b: VertexId,
) -> Result<Curve> {
    let pa = original.vertex(a)?.point;
    let pb = original.vertex(b)?.point;
    let Some(&first) = arc_edges.iter().next() else {
        return Err(missing(
            "open face without edges along the tangent neighbour",
        ));
    };
    let c = edge::curve(original, first)?.ok_or_else(|| missing("edge without curve"))?;
    let tol = original.tolerance();
    if c.is_line(k, 10, tol)?.is_none() {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a step along a curved tangent edge carried on past an edge where the \
                     offsets part is not built yet",
        });
    }
    Ok(Curve::from(BSplineCurve::create_line_segment(3, pa, pb)?))
}

/// Builds in `b` the face on `old`'s surface (or on `on`'s surface and domain, where given)
/// with `loops`, dropping onto that surface each slot's curve that has no UV curve; the
/// face, and each loop occurrence made with the source edge uses it stands for.
fn rebuild_face_in(
    kernel: &mut Kernel,
    b: &mut Brep,
    old: FaceId,
    on: Option<(Surface, Extent2d)>,
    loops: Vec<Vec<Slot>>,
    notifications: &mut OffsetNotifications<'_>,
) -> Result<(FaceId, UseSources)> {
    let (surface, uv_domain) = match on {
        Some(on) => on,
        None => (
            b.face(old)?
                .surface
                .as_ref()
                .ok_or_else(|| missing("offset face without surface"))?
                .copy(kernel)?,
            b.face(old)?.uv_domain,
        ),
    };
    let tol = b.tolerance();
    let mut input = FaceCurvesInput::default();
    let mut curves_3d = Vec::new();
    let mut uv_curves = Vec::new();
    let mut sources = Vec::new();
    for slots in loops {
        input.loops.push(slots.len());
        for slot in slots {
            let uv = if let Some(uv) = slot.uv {
                uv
            } else {
                let ivl = slot.curve.natural_interval();
                let dropped = surface.drop_curve::<NoObject>(
                    kernel,
                    &uv_domain,
                    &slot.curve,
                    &ivl,
                    tol,
                    false,
                    None,
                    true,
                )?;
                nearest_branch(kernel, dropped.uv_curves, slot.near.as_ref())?
            };
            let (at, along) = oriented_uv_middle(kernel, &uv, slot.orientation)?;
            curves_3d.push(Some(slot.curve));
            uv_curves.push(uv);
            input.orientations.push(slot.orientation);
            sources.push(SlotSource {
                at,
                along,
                sources: slot.sources,
            });
        }
    }
    input.curves_3d = Some(curves_3d);
    input.uv_curves = Some(uv_curves);
    let region = b.infinite_region();
    let key_of = notifications.result_key_of;
    let mut stores = NotificationStores {
        records: &mut *notifications.records,
        attributes: &mut *notifications.attributes,
        key_of,
    };
    let mut owners = Vec::new();
    let made =
        NotifyState::from_kernel_stores(&mut stores).with_kernel_env(kernel, |kernel, env| {
            make_face_with_curve_owners(
                kernel,
                b,
                region,
                input,
                surface,
                &uv_domain,
                OrientType::Same,
                Some(true),
                &|face| key_of(EntityRef::Face(face)),
                &mut owners,
                env,
            )
        })?;
    let face = made.face.ok_or_else(|| missing("no face made"))?;
    let owned = rebuilt_sources(kernel, b, face, owners, sources)?;
    Ok((face, owned))
}

/// The source of each loop occurrence on the first face side. The face constructor makes
/// one edge for the two coincident slots of a seam and names it as the first slot's owner
/// only. So the slots with an owner take their occurrences first, and each occurrence left
/// over on one of those edges (a seam's other side) takes the ownerless slot that runs its
/// way at its place. A degenerate slot has no occurrence and stays without one.
fn rebuilt_sources(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    owners: Vec<Option<EdgeId>>,
    slots: Vec<SlotSource>,
) -> Result<UseSources> {
    let first = b.face(face)?.faceuse;
    // The occurrences of each owning edge, with their place and direction in the loop. A
    // seam's two share the edge and the face use, but lie on different UV branches and run
    // opposite ways.
    let mut open = Vec::new();
    let edges: BTreeSet<EdgeId> = owners.iter().copied().flatten().collect();
    for e in edges {
        for nu in edge::edgeuses(b, e, None, None)? {
            if side_of(b, nu)? != first {
                continue;
            }
            let uv = eu::uv_trim_curve(b, nu)?
                .0
                .ok_or_else(|| missing("a rebuilt edge use has no UV curve"))?;
            let (at, along) = oriented_uv_middle(k, uv, eu::orientation(b, nu)?)?;
            open.push((e, nu, at, along));
        }
    }
    let runs_with = |slot: &SlotSource, along: Vec3| {
        slot.along.dot(along).partial_cmp(&0.0) == Some(core::cmp::Ordering::Greater)
    };
    let mut owned = Vec::new();
    let mut ownerless = Vec::new();
    for (owner, slot) in owners.into_iter().zip(slots) {
        let Some(owner) = owner else {
            ownerless.push(slot);
            continue;
        };
        let nearest = open
            .iter()
            .enumerate()
            .filter(|(_, (e, _, _, along))| *e == owner && runs_with(&slot, *along))
            .map(|(i, (_, _, at, _))| (i, at.distance_squared(slot.at)))
            .min_by(|(_, x), (_, y)| x.total_cmp(y));
        let (i, _) =
            nearest.ok_or_else(|| missing("a rebuilt slot has no matching loop occurrence"))?;
        let (_, nu, _, _) = open.swap_remove(i);
        owned.push((nu, slot.sources));
    }
    for (_, nu, at, along) in open {
        let nearest = ownerless
            .iter()
            .enumerate()
            .filter(|(_, slot)| runs_with(slot, along))
            .map(|(i, slot)| (i, at.distance_squared(slot.at)))
            .min_by(|(_, x), (_, y)| x.total_cmp(y));
        if let Some((i, _)) = nearest {
            owned.push((nu, ownerless.swap_remove(i).sources));
        }
    }
    Ok(owned)
}

/// A UV branch's middle and tangent in loop order, independent of its edge's
/// stored parameter direction. The branch is retained by the face constructor;
/// its middle selects an occurrence, not a geometric containment certificate.
fn oriented_uv_middle(k: &Kernel, uv: &Curve, orientation: OrientType) -> Result<(Point3, Vec3)> {
    let interval = uv.natural_interval();
    let pv = uv.evaluate(k, interval.evaluate(0.5), 1, true, true)?;
    let at = pv
        .first()
        .copied()
        .ok_or_else(|| missing("UV curve without point"))?;
    let tangent = pv
        .get(1)
        .copied()
        .ok_or_else(|| missing("UV curve without tangent"))?;
    Ok((
        at,
        if orientation == OrientType::Same {
            tangent
        } else {
            -tangent
        },
    ))
}

/// Orients each slot of `slots` marked `chain` (a lens's arc put in a loop) so that it
/// starts where the slot before it ends.
pub(super) fn chain_orientations(k: &Kernel, slots: &mut [Slot]) -> Result<()> {
    let count = slots.len();
    for i in 0..count {
        if !slots.get(i).is_some_and(|s| s.chain) {
            continue;
        }
        // the slot before, the last one before the first
        let prev = if i == 0 {
            count.saturating_sub(1)
        } else {
            i - 1
        };
        let Some(before) = slots.get(prev) else {
            continue;
        };
        let (_, at) = ends(k, &before.curve, before.orientation)?;
        let Some(slot) = slots.get_mut(i) else {
            continue;
        };
        let (s, e) = ends(k, &slot.curve, OrientType::Same)?;
        slot.orientation = if s.distance(at) <= e.distance(at) {
            OrientType::Same
        } else {
            flip(OrientType::Same)
        };
    }
    Ok(())
}

/// Starts each closed curve of `slots` where the slot before it ends (a whole circle put in
/// a loop between other edges): split there into two arcs when it starts elsewhere.
pub(super) fn start_closed_curves_at_neighbours(k: &Kernel, slots: &mut Vec<Slot>) -> Result<()> {
    let count = slots.len();
    if count < 2 {
        return Ok(());
    }
    let mut out: Vec<Slot> = Vec::new();
    let mut prev_end: Option<Point3> = None;
    let old: Vec<Slot> = std::mem::take(slots);
    let last_end = match old.last() {
        Some(s) => Some(ends(k, &s.curve, s.orientation)?.1),
        None => None,
    };
    for slot in old {
        let at = prev_end.or(last_end);
        let ivl = slot.curve.natural_interval();
        let (s, e) = ends(k, &slot.curve, OrientType::Same)?;
        let closed = s.distance(e) <= 1e-9 * (1.0 + s.max_dimension());
        if let (true, Some(at)) = (closed, at) {
            let drop = slot.curve.drop_point(
                k,
                &ivl,
                at,
                None,
                f64::MAX,
                None,
                SolverOperation::Minimize,
            )?;
            let t = drop.parameter;
            let interior = drop.success && t > ivl.min() && t < ivl.max();
            if interior {
                let halves = if slot.orientation == OrientType::Same {
                    [(t, ivl.max()), (ivl.min(), t)]
                } else {
                    [(ivl.min(), t), (t, ivl.max())]
                };
                for (lo, hi) in halves {
                    let mut c = slot.curve.copy(k)?;
                    let mut piece = Extent1d::from_min_max(lo, hi);
                    c.trim(k, &mut piece, TrimMode::Notify)?;
                    let uv = match &slot.uv {
                        Some(uv) => {
                            let mut u = uv.copy(k)?;
                            let mut p = Extent1d::from_min_max(lo, hi);
                            u.trim(k, &mut p, TrimMode::Notify)?;
                            Some(u)
                        }
                        None => None,
                    };
                    out.push(Slot {
                        curve: c,
                        uv,
                        orientation: slot.orientation,
                        sources: slot.sources.clone(),
                        chain: false,
                        near: None,
                        whole: None,
                        vertices: None,
                    });
                }
                prev_end = Some(at);
                continue;
            }
        }
        prev_end = Some(ends(k, &slot.curve, slot.orientation)?.1);
        out.push(slot);
    }
    *slots = out;
    Ok(())
}
