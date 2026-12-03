//! Not upstream (#24625): the offset round a face on an open face's plane whose offset is
//! empty, rebuilt with the circle it interrupted whole.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`OffsetExecutive::rebuild_around_open_lenses`] | none |
//!
//! **The event.** A face P on an open face O's plane, facing the other way, bounded by two
//! runs of edges, one along a neighbour N1 tangent to O, one along another neighbour N2 (a
//! boss's underside where the boss overhangs a round falling away from the top it stands on;
//! `empty_lens::open_lens`), whose inset offset is empty (`note_open_lenses`). P's offset has
//! no corners: the step down from O to N1's offset runs on under P all round the circle that
//! O's edges with N1 and P's edge with N1 make, and O's edges with N2 close on themselves
//! (their trim takes their whole curve, `whole_across_open_lens`): O's offset has two loops
//! where O had one.
//!
//! **What is built.** Once every edge is mated (O's edges with N1 hold their step for this,
//! `open_lens_steps`; P's offsets are gone, `eliminate_empty_lenses`):
//! - O's offset rebuilt: its loop through the lens with O's edges with N1 and P's edges with
//!   N1 in place of O's edges with N2, which make a loop of their own;
//! - N1's offset rebuilt: its loop through the lens with those edges' arcs moved to N1's
//!   offset (by the offset distance along O's normal, which is N1's along a tangent edge);
//! - N2's offset rebuilt: its loop through the lens without P's edges with N2, O's edge with
//!   N2 the whole of its closed curve;
//! - the step: one face per arc, swept from the arc on O's plane down to its copy on N1's
//!   offset, as the step along a tangent edge between an open face and a kept face is.
//!
//! Each offset face is rebuilt on its own surface from its loops' curves
//! (`make_face_with_curve_owners`), as a face whose loops cross is
//! (`crossing_loops`), and takes the old face's places in the maps. The merge joins them.
//!
//! Deviations: none (no upstream counterpart). No recursion; every loop is bounded by its
//! face's edge uses.

use std::collections::BTreeSet;

use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::offset::offset_geometry_creation::b_spline_with_nurb;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::brep::p3::{delete_face_with_body_identity, DeleteFaceOptions};
use crate::topology::brep::p7::{make_face_with_curve_owners, FaceCurvesInput};
use crate::topology::edge::{self, NotificationStores, NotifyState};
use crate::topology::edgeuse::{p1 as eu, p3 as eu3};
use crate::topology::face::p2 as face2;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::open_lens";

fn missing(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// One curve of a rebuilt loop: its 3D curve, its UV curve on the rebuilt face's surface,
/// its orientation in the loop, and the source edge uses it stands for.
struct Slot {
    curve: Curve,
    uv: Option<Curve>,
    orientation: OrientType,
    sources: Vec<EdgeuseId>,
    /// Oriented to start where the slot before it ends (a lens's arc put in a loop).
    chain: bool,
    /// The UV curve of the edge this slot's curve replaces, where it runs along a
    /// periodic surface's seam: the branch of its drop on that side is taken.
    near: Option<Curve>,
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
fn ends(k: &Kernel, c: &Curve, o: OrientType) -> Result<(Point3, Point3)> {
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
fn orient_like(k: &Kernel, arc: &Curve, old: &Slot) -> Result<OrientType> {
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
            reason: "an edge cut short by a lens on an open face's plane that is not straight is \
                     not carried on to the plane yet",
        });
    }
    let da = (a - on).dot(n);
    let db = (b - on).dot(n);
    let run = db - da;
    if run.abs() <= f64::EPSILON * (1.0 + da.abs().max(db.abs())) {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "an edge cut short by a lens on an open face's plane runs along the plane",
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

fn flip(o: OrientType) -> OrientType {
    if o == OrientType::Same {
        OrientType::Opposite
    } else {
        OrientType::Same
    }
}

fn between(faces: &[FaceId], a: FaceId, b: FaceId) -> bool {
    faces.len() == 2 && faces.contains(&a) && faces.contains(&b)
}

impl OffsetExecutive {
    /// Not upstream (#24625): rebuilds the offsets round every lens on an open face's plane
    /// whose offset is empty (see the module notes). Run once every edge is mated and the
    /// lenses' offsets are gone, before the loop gaps are closed.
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
        lens: FaceId,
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
        let (on_open, out) = super::empty_lens::outward_plane(original, open)?
            .ok_or_else(|| missing("open face not on a plane"))?;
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
        let mut lens_arcs: BTreeSet<EdgeId> = BTreeSet::new();
        let mut lens_column: BTreeSet<EdgeId> = BTreeSet::new();
        for e in crate::topology::face::p4::edges(original, lens, None, false, None)? {
            let fs = edge::faces(original, e, None)?;
            if between(&fs, lens, tangent) {
                lens_arcs.insert(e);
            } else if between(&fs, lens, column) {
                lens_column.insert(e);
            }
        }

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
                        let curve = edge_arc(kernel, original, e)?;
                        let orientation = orient_like(kernel, &curve, &slot)?;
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
                            for &le in &lens_arcs {
                                outer.push(Slot {
                                    curve: edge_arc(kernel, original, le)?,
                                    uv: None,
                                    orientation: OrientType::Same,
                                    sources: Vec::new(),
                                    chain: true,
                                    near: None,
                                });
                            }
                        }
                    }
                    _ => outer.push(slot),
                }
            }
            chain_orientations(kernel, &mut outer)?;
            o_loops.push(outer);
        }
        if inner.len() != 1 {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a lens on an open face's plane whose column side is more than one edge \
                         of the open face is not built yet",
            });
        }
        o_loops.push(inner);
        self.replace_offset_face(kernel, o_face, o_loops, notifications)?;

        // the tangent neighbour's offset: the arcs moved down to it, the lens's ones included
        let t_face = self.offset_face_of(original, tangent)?;
        let mut t_loops = Vec::new();
        for slots in self.offset_loops(kernel, original, t_face)? {
            let mut out_slots = Vec::new();
            for (slot, e) in slots {
                match e {
                    Some(e) if arc_edges.contains(&e) || lens_arcs.contains(&e) => {
                        let curve = moved(kernel, &edge_arc(kernel, original, e)?, down)?;
                        let orientation = orient_like(kernel, &curve, &slot)?;
                        out_slots.push(Slot {
                            curve,
                            uv: None,
                            orientation,
                            chain: lens_arcs.contains(&e),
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

        // the column neighbour's offset: without the lens's edges, the open face's edge whole,
        // and its edges that ended on the lens's column side (at a vertex of the column's own,
        // a seam's end, where the lens's offset cut them) carried on to the open face's plane
        let mut lens_ends: BTreeSet<VertexId> = BTreeSet::new();
        for &e in &lens_arcs {
            lens_ends.extend(edge::start_vertex(original, e)?);
            lens_ends.extend(edge::end_vertex(original, e)?);
        }
        let mut cut_on_lens: BTreeSet<VertexId> = BTreeSet::new();
        for &e in &lens_column {
            for v in [
                edge::start_vertex(original, e)?,
                edge::end_vertex(original, e)?,
            ]
            .into_iter()
            .flatten()
            {
                if !lens_ends.contains(&v) {
                    cut_on_lens.insert(v);
                }
            }
        }
        let c_face = self.offset_face_of(original, column)?;
        let mut c_loops = Vec::new();
        for slots in self.offset_loops(kernel, original, c_face)? {
            let mut kept: Vec<Slot> = Vec::new();
            for (slot, e) in slots {
                let Some(e) = e else {
                    kept.push(slot);
                    continue;
                };
                if lens_column.contains(&e) {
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
            start_closed_curves_at_neighbours(kernel, &mut kept)?;
            c_loops.push(kept);
        }
        self.replace_offset_face(kernel, c_face, c_loops, notifications)?;

        // the step: one face per arc, from the open face's plane down to the tangent
        // neighbour's offset
        for &e in arc_edges.iter().chain(lens_arcs.iter()) {
            let arc = edge_arc(kernel, original, e)?;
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
    fn offset_face_of(&self, original: &Brep, f: FaceId) -> Result<FaceId> {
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
    fn offset_loops(
        &mut self,
        kernel: &mut Kernel,
        original: &Brep,
        g: FaceId,
    ) -> Result<Vec<Vec<(Slot, Option<EdgeId>)>>> {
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
    fn replace_offset_face(
        &mut self,
        kernel: &mut Kernel,
        old: FaceId,
        loops: Vec<Vec<Slot>>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let mut b = self
            .take_offset_brep()
            .ok_or_else(|| missing("no offset B-rep"))?;
        let r = self.rebuild_face_in(kernel, &mut b, old, loops, notifications);
        self.set_offset_brep(b);
        let (new_face, owned) = r?;

        // the new face takes the old one's places
        for source in self.faceuse_to_faces.firsts(old) {
            self.faceuse_to_faces.remove_pair(source, old)?;
            self.faceuse_to_faces.relate_pair(source, new_face)?;
        }
        for source in self.edge_to_faces.firsts(old) {
            self.edge_to_faces.remove_pair(source, old)?;
            self.edge_to_faces.relate_pair(source, new_face)?;
        }
        for source in self.vertex_to_faces.firsts(old) {
            self.vertex_to_faces.remove_pair(source, old)?;
            self.vertex_to_faces.relate_pair(source, new_face)?;
        }
        let b = self
            .offset_brep_mut()
            .ok_or_else(|| missing("no offset B-rep"))?;
        let mut gone = Vec::new();
        for e in crate::topology::face::p4::edges(b, old, None, false, None)? {
            gone.extend(edge::edgeuses(b, e, None, None)?);
        }
        let mut new_uses = Vec::new();
        for (edge_id, sources) in owned {
            for nu in edge::edgeuses(b, edge_id, None, None)? {
                if eu::face(b, nu)? == Some(new_face) {
                    new_uses.push((sources.clone(), nu));
                }
            }
        }
        for u in gone {
            for source in self.edgeuse_to_edgeuses.firsts(u) {
                self.edgeuse_to_edgeuses.remove_pair(source, u)?;
            }
        }
        for (sources, nu) in new_uses {
            for src in sources {
                self.edgeuse_to_edgeuses.relate_pair(src, nu)?;
            }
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
        Ok(())
    }

    /// Builds in `b` the face on `old`'s surface with `loops`, dropping onto that surface
    /// each slot's curve that has no UV curve; the face, and each edge made with the
    /// source edge uses it stands for.
    fn rebuild_face_in(
        &mut self,
        kernel: &mut Kernel,
        b: &mut Brep,
        old: FaceId,
        loops: Vec<Vec<Slot>>,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<(FaceId, Vec<(EdgeId, Vec<EdgeuseId>)>)> {
        let surface = b
            .face(old)?
            .surface
            .as_ref()
            .ok_or_else(|| missing("offset face without surface"))?
            .copy(kernel)?;
        let uv_domain = b.face(old)?.uv_domain;
        let tol = b.tolerance();
        let mut input = FaceCurvesInput::default();
        let mut curves_3d = Vec::new();
        let mut uv_curves = Vec::new();
        let mut sources = Vec::new();
        for slots in loops {
            input.loops.push(slots.len());
            for slot in slots {
                let uv = match slot.uv {
                    Some(uv) => uv,
                    None => {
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
                    }
                };
                curves_3d.push(Some(slot.curve));
                uv_curves.push(uv);
                input.orientations.push(slot.orientation);
                sources.push(slot.sources);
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
        let made = NotifyState::from_kernel_stores(&mut stores).with_kernel_env(
            kernel,
            |kernel, env| {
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
            },
        )?;
        let face = made.face.ok_or_else(|| missing("no face made"))?;
        let owned = owners
            .into_iter()
            .zip(sources)
            .filter_map(|(o, s)| o.map(|e| (e, s)))
            .collect();
        Ok((face, owned))
    }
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
        reason: "an arc round a lens on an open face's plane does not drop onto its offset \
                 surface in one piece",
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

/// Orients each slot of `slots` marked `chain` (a lens's arc put in a loop) so that it
/// starts where the slot before it ends.
fn chain_orientations(k: &Kernel, slots: &mut [Slot]) -> Result<()> {
    let count = slots.len();
    for i in 0..count {
        if !slots.get(i).is_some_and(|s| s.chain) {
            continue;
        }
        let prev = (i + count - 1) % count;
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
fn start_closed_curves_at_neighbours(k: &Kernel, slots: &mut Vec<Slot>) -> Result<()> {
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
