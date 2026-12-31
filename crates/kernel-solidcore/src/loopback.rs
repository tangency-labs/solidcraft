//! The loopback kernel: solidcore, held as if it were another kernel (`docs/design/kernel-layer.md`
//! §4, §12 "Decoupling stages").
//!
//! Only builds with the `backend-loopback` feature have this module, and no build we ship turns
//! it on. In such a build, `SOLIDCRAFT_KERNEL=loopback` holds every solid body solidcore makes
//! ([`hold`]) behind the held-body handle ([`crate::Body::held`]'s cell), the way a body another
//! kernel made is held: the body keeps its own form (here, solidcore's body made again from
//! what solidcore's adapter exports, the record and the history: [`Loopback::of`]), answers
//! what a viewport asks from that form, and its record is made only when something reads it. Every
//! such read is counted by the line that asked ([`crate::record_reads`]).
//!
//! That makes two measurements possible with no second kernel:
//!
//! - the naming corpus and the app's tests under loopback must give what they give on solidcore,
//!   which proves the held path (display, picking, the lazy record) loses nothing;
//! - [`crate::record_reads`] after a run shows which callers still read the record of a body
//!   another kernel holds: the work the decoupling stages have left.
//!
//! With `SOLIDCRAFT_LOOPBACK_OPERATIONS=1` as well, the loopback's operations ([`LoopbackKernel`])
//! are registered as the kernel the router asks first ([`operations_on`]), so every operation it
//! takes runs through a registered kernel's path and its results must equal solidcore's too.
//!
//! Without the variable, a build with the feature makes the very same bodies as one without it.

use std::sync::{Arc, OnceLock};

use solidcraft_kernel_api::body_values::{Penetration, UseCurveInfo};
use solidcraft_kernel_api::{BackendError, BackendId, ClassifiedPoint, Exported, FaceHit, HeldBody, HeldCurve, HeldMesh, HeldPlane, HeldSurface};

use crate::blend::with_blend_choices;
use crate::body::Body;

/// The loopback kernel's name, as `SOLIDCRAFT_KERNEL` spells it and as its held bodies report
/// their kernel.
pub const NAME: &str = "loopback";

/// Whether `SOLIDCRAFT_KERNEL=loopback` asks for every solid body to be held by the loopback
/// kernel; read once.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("SOLIDCRAFT_KERNEL").is_ok_and(|v| v.trim() == NAME);
        if on {
            log::info!("SOLIDCRAFT_KERNEL={NAME}: every solid body is held by the loopback kernel; its record is made when read");
        }
        on
    })
}

/// The variable that, beside `SOLIDCRAFT_KERNEL=loopback`, also registers the loopback's
/// operations ([`LoopbackKernel`]) as the kernel the router asks first, as the composition root
/// registers another kernel: `SOLIDCRAFT_LOOPBACK_OPERATIONS=1`.
pub const OPERATIONS_ENV: &str = "SOLIDCRAFT_LOOPBACK_OPERATIONS";

/// Whether the loopback's operations are registered ([`OPERATIONS_ENV`], with [`on`]), so a run
/// (the naming corpus, the kernel rig) takes the whole path a registered kernel's results take:
/// the router asking it, the result held, its history renumbered and checked. Without it the
/// loopback holds solidcore's results but no operation asks it first. Read once.
pub fn operations_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var(OPERATIONS_ENV).is_ok_and(|v| v.trim() == "1"))
}

/// `body`, held by the loopback kernel when `SOLIDCRAFT_KERNEL=loopback` asks for it ([`on`]),
/// else `body` itself.
pub(crate) fn maybe_hold(body: Body) -> Body {
    if on() { hold(body) } else { body }
}

/// `body` held by the loopback kernel: behind the held-body handle, the loopback's own form of it
/// ([`Loopback::of`]), its record made (and counted) when read. A mesh body, a body with no faces and a body already held are
/// returned as they are.
pub fn hold(body: Body) -> Body {
    if body.is_mesh() || body.held_body().is_some() || body.record.lazy().is_some() || body.record().faces.is_empty() {
        return body;
    }
    // Its size, face sources and measured values stay the body's own, so the held body measures
    // and names as the body does. Its forms and meshes do not: they are made of its record, so
    // the held body makes its own from its record once read, counted. Its history is the one the
    // kernel gives in its own ids, renumbered by the router as another kernel's would be.
    let form = Loopback::of(&body);
    let mut held = Body {
        record: crate::body::RecordCell::Held(Arc::new(crate::held::HeldCell::new(Arc::new(form)))),
        smlib: Arc::default(),
        ops: Arc::default(),
        outline: Arc::default(),
        meshes: None,
        display_of: None,
        history: None,
        ..body
    };
    // The operands were solidcore's or the loopback's, numbered by their record indices.
    held.history = match held.kernel_history(None) {
        None => None,
        Some(Ok(h)) => Some(Arc::new(h)),
        Some(Err(e)) => {
            log::error!("loopback: the history of a held body does not renumber ({e}); it has none");
            None
        }
    };
    held
}

/// solidcore's own body behind `body`, when the loopback kernel holds it ([`Body::own`]).
pub(crate) fn own(body: &Body) -> Option<&Body> {
    body.held_body()?.as_any().downcast_ref::<Loopback>().map(|l| &l.body)
}

/// `body` as solidcore's own body again, when the loopback kernel holds it ([`hold`]); else
/// `body` itself. The form [`own`] finds is the body as it was when held: solidcore holds a body
/// as soon as it makes it ([`Body`]'s `made`), and an operation then sets what it knows of its
/// result (its history, its faces' construction sources, its rounds) on the held body. So the
/// body comes back with its own form's record and forms, and everything else the held body's.
pub(crate) fn unhold(body: Body) -> Body {
    let Some(form) = own(&body).cloned() else { return body };
    Body { record: form.record, smlib: form.smlib, ops: form.ops, outline: form.outline, meshes: form.meshes, display_of: form.display_of, ..body }
}

/// The loopback kernel as the composition root hands it to the router
/// ([`solidcraft_kernel_api::HeldKernel`]): each operation it takes runs solidcore's on its own
/// form of the bodies and holds the result, so a registered kernel's whole path (the router
/// asking it, the result held, its history renumbered) is exercised on solidcore's results.
#[derive(Debug, Default)]
pub struct LoopbackKernel;

impl LoopbackKernel {
    /// `body`'s own form, when the loopback holds it.
    fn own(body: &dyn HeldBody) -> Option<&Body> {
        body.as_any().downcast_ref::<Loopback>().map(|l| &l.body)
    }

    /// `made` (solidcore's result on the loopback's own forms) held by the loopback. A result
    /// the loopback already holds (with `SOLIDCRAFT_KERNEL=loopback` every body solidcore makes
    /// is) is its own form again.
    fn held(made: crate::Result<Body>) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(made.map(Self::hold_made).map_err(BackendError::from))
    }

    /// [`LoopbackKernel::held`] for a blend and the picks whose edges it removed.
    #[allow(clippy::type_complexity)]
    fn held_removing(
        made: crate::Result<(Body, Vec<solidcore_record::Vec3>)>,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<solidcore_record::Vec3>), BackendError>> {
        Some(made.map(|(body, gone)| (Self::hold_made(body), gone)).map_err(BackendError::from))
    }

    /// [`LoopbackKernel::held`] for several bodies.
    fn held_each(made: crate::Result<Vec<Body>>) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        Some(made.map(|bodies| bodies.into_iter().map(Self::hold_made).collect()).map_err(BackendError::from))
    }

    /// [`LoopbackKernel::held`] for a body from profiles, the refusal in solidcore's words.
    fn held_profile(made: Result<Body, solidcraft_kernel_api::ProfileRefused>) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(made.map(Self::hold_made).map_err(|e| BackendError::Failed(e.0)))
    }

    /// The loopback's face ids as record indices (its ids are its record's indices).
    fn indices(ids: &[u64]) -> Option<Vec<usize>> {
        ids.iter().map(|&id| usize::try_from(id).ok()).collect()
    }

    /// A split tool as solidcore takes it: a face tool's body the loopback's own form. `None`
    /// for a face of a body the loopback does not hold.
    fn tool<'a>(tool: &solidcraft_kernel_api::HeldSplitTool<'a>) -> Option<crate::SplitTool<'a>> {
        use solidcraft_kernel_api::HeldSplitTool;
        Some(match *tool {
            HeldSplitTool::Plane(p) => crate::SplitTool::Plane(p),
            HeldSplitTool::Face { body, face } => crate::SplitTool::Face { body: Self::own(body)?, face: usize::try_from(face).ok()? },
            HeldSplitTool::Curves { plane, curves, along, one_curve } => {
                crate::SplitTool::Curves { plane, curves: curves.to_vec(), along, one_curve: one_curve.to_vec() }
            }
            HeldSplitTool::Curves3d { wires } => crate::SplitTool::Curves3d { wires: wires.to_vec() },
        })
    }

    /// One body solidcore made on the loopback's own forms, held by the loopback. With
    /// `SOLIDCRAFT_KERNEL=loopback` solidcore's result is held already: it is held as solidcore
    /// finished it ([`unhold`]), never as the form it was first held in, which lacks what the
    /// operation set after (its history, so the router renumbers none and the result's faces are
    /// named from geometry).
    ///
    /// The result crosses as any body does ([`Loopback::of`]), but what solidcore knows of its
    /// own results and no interface carries stays on the loopback's form, as another kernel keeps
    /// its own state on the bodies it made: the rounds a later round re-blends at a corner where
    /// they meet, and the lines faces were split along on purpose, which keep solidcore from
    /// merging the coplanar pieces back (another kernel keeps such faces apart by itself). The
    /// faces built fast and not proved yet cross with the record ([`round_trip`]).
    fn hold_made(body: Body) -> Arc<dyn HeldBody> {
        let made = unhold(body);
        let Loopback { body: form } = Loopback::of(&made);
        Arc::new(Loopback {
            body: Body { rounds: made.rounds, splits: made.splits, regularization_protected: made.regularization_protected, ..form },
        })
    }
}

impl solidcraft_kernel_api::HeldKernel for LoopbackKernel {
    /// The loopback is solidcore behind the held interface: it builds what solidcore builds.
    fn continuity_levels(&self, by: solidcraft_kernel_api::Construction) -> solidcraft_kernel_api::ContinuityLevels {
        crate::continuity_order::solidcore_levels(by)
    }

    fn backend(&self) -> solidcraft_kernel_api::BackendId {
        solidcraft_kernel_api::BackendId(NAME)
    }

    /// A body from its record alone, as another kernel imports one: what a route that sends
    /// single operations here (`SOLIDCRAFT_KERNEL_ROUTE=fillet=loopback`) runs them on. Only the
    /// record crosses (nothing solidcore keeps beside it: its faces' construction sources, its
    /// rounds), so the run measures what the exchange format carries. Its ids are its record's
    /// indices.
    fn import(&self, exported: &Exported) -> Option<Result<solidcraft_kernel_api::Imported, BackendError>> {
        let body = match Body::from_record_unheld(exported.record.clone()) {
            Ok(body) => body,
            Err(e) => return Some(Err(e.into())),
        };
        let ids = |n: usize| (0u64..).take(n).collect::<Vec<u64>>();
        let (faces, edges) = (ids(body.record().faces.len()), ids(body.record().edges.len()));
        Some(Ok(solidcraft_kernel_api::Imported { body: Arc::new(Loopback { body }), faces, edges }))
    }

    /// Its ids are its record's indices, as [`Self::import`]'s.
    fn from_neutral(&self, given: &solidcraft_kernel_api::NeutralBody) -> Option<Result<solidcraft_kernel_api::HandedOver, BackendError>> {
        let read = crate::neutral::from_neutral(given).map_err(BackendError::from);
        Some(read.map(|crossed| crossed.map(|body| Arc::new(Loopback { body }) as Arc<dyn HeldBody>)))
    }

    fn primitive(&self, p: &solidcraft_kernel_api::Primitive) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.primitive(p))
    }

    fn boolean(&self, a: &dyn HeldBody, b: &dyn HeldBody, op: crate::BoolOp) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        let made = crate::backend::Solidcore.boolean(Self::own(a)?, Self::own(b)?, op);
        Some(made.map(|left| left.map(Self::hold_made)).map_err(BackendError::from))
    }

    fn union_all(&self, bodies: &[&dyn HeldBody]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own: Vec<&Body> = bodies.iter().map(|b| Self::own(*b)).collect::<Option<_>>()?;
        Self::held(crate::union_all(&own))
    }

    fn fillet(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        turn: solidcraft_kernel_api::FilletTurn,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(match turn {
            solidcraft_kernel_api::FilletTurn::Mitre => with_blend_choices(choices, || crate::fillet(own, edges, radius)),
            _ => return None,
        })
    }

    fn fillet_removing(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        turn: solidcraft_kernel_api::FilletTurn,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<solidcore_record::Vec3>), BackendError>> {
        let own = Self::own(body)?;
        Self::held_removing(with_blend_choices(choices, || crate::fillet_removing(own, edges, radius, turn)))
    }

    fn fillet_each(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radii: &[f64],
        turn: solidcraft_kernel_api::FilletTurn,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_each(own, edges, radii, turn)))
    }

    fn chamfer_sides(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        flip: bool,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::chamfer_sides(own, edges, d1, side, flip)))
    }

    fn chamfer_end(&self, body: &dyn HeldBody, end: &solidcraft_kernel_api::EndChamfer) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::chamfer_end(Self::own(body)?, end))
    }

    fn fillet_setback(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        setbacks: &[(solidcore_record::Vec3, f64)],
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_setback(own, edges, radius, setbacks)))
    }

    fn chamfer_carrying_face(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        distance: f64,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::chamfer_carrying_face(own, edges, distance)))
    }

    fn chamfer_sides_carrying_face(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        first: solidcraft_kernel_api::FirstFace,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::chamfer_sides_carrying_face(own, edges, d1, side, first)))
    }

    fn fillet_variable(
        &self,
        body: &dyn HeldBody,
        edge_at: solidcore_record::Vec3,
        start: solidcore_record::Vec3,
        law: &solidcraft_kernel_api::op_values::RadiusSpline,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_variable_spline(own, edge_at, start, law)))
    }

    fn fillet_variable_chain(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        start: solidcore_record::Vec3,
        law: &solidcraft_kernel_api::op_values::RadiusSpline,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_variable_spline_chain(own, edges, start, law)))
    }

    fn fillet_variable_chains(
        &self,
        body: &dyn HeldBody,
        chains: &[Vec<solidcore_record::Vec3>],
        start: solidcore_record::Vec3,
        law: &solidcraft_kernel_api::op_values::RadiusSpline,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_variable_spline_chains(own, chains, start, law)))
    }

    fn fillet_tapered(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<Option<solidcraft_kernel_api::op_values::Taper>>), BackendError>> {
        let own = Self::own(body)?;
        let made = with_blend_choices(choices, || crate::fillet_tapered(own, edges, radius)).map(|(made, tapers)| (Self::hold_made(made), tapers));
        Some(made.map_err(BackendError::from))
    }

    fn fillet_chord(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        chord: f64,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<solidcore_record::Vec3>), BackendError>> {
        let own = Self::own(body)?;
        Self::held_removing(with_blend_choices(choices, || crate::fillet_chord_removing(own, edges, chord)))
    }

    fn fillet_g2(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_g2(own, edges, radius)))
    }

    fn fillet_g2_corners(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        setbacks: &[(solidcore_record::Vec3, f64)],
        curvature: bool,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<solidcore_record::Vec3>), BackendError>> {
        let own = Self::own(body)?;
        Self::held_removing(with_blend_choices(choices, || {
            if curvature {
                crate::fillet_g2_with_g2_corners_removing(own, edges, radius, setbacks)
            } else {
                crate::fillet_g2_corners_removing(own, edges, radius, setbacks)
            }
        }))
    }

    fn fillet_two_distances(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        distances: [f64; 2],
        flip: bool,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_two_distances(own, edges, distances, flip)))
    }

    fn fillet_radii(
        &self,
        body: &dyn HeldBody,
        edges: &[(solidcore_record::Vec3, f64)],
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::fillet_radii(own, edges)))
    }

    fn chamfer_vertices(
        &self,
        body: &dyn HeldBody,
        vertices: &[solidcore_record::Vec3],
        distances: [f64; 3],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::chamfer_vertices(Self::own(body)?, vertices, distances))
    }

    fn chamfer(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        distance: f64,
        choices: &solidcraft_kernel_api::BlendChoices,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(with_blend_choices(choices, || crate::chamfer(own, edges, distance)))
    }

    fn shell(&self, body: &dyn HeldBody, open: &[solidcore_record::Vec3], thickness: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::shell(Self::own(body)?, open, thickness))
    }

    fn extrude_sheet(
        &self,
        plane: &solidcore_record::Plane,
        chains: &[Vec<solidcore_record::Seg2>],
        start: f64,
        end: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| crate::extrude_sheet(plane, chains, start, end)))
    }

    fn revolve_sheet(
        &self,
        plane: &solidcore_record::Plane,
        chains: &[Vec<solidcore_record::Seg2>],
        axis: solidcraft_kernel_api::Axis2,
        start: f64,
        sweep: f64,
        faced: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| {
            if faced {
                crate::revolve_sheet(plane, chains, axis.origin, axis.dir, start, sweep)
            } else {
                crate::revolve_sheet_legacy_sides(plane, chains, axis.origin, axis.dir, start, sweep)
            }
        }))
    }

    fn sweep_sheet(
        &self,
        plane: &solidcore_record::Plane,
        chains: &[Vec<solidcore_record::Seg2>],
        path: &[solidcraft_kernel_api::PathSpan],
        options: &solidcraft_kernel_api::SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let made =
            crate::sweep_api::segs(path).and_then(|path| crate::held_kernel::bypassed(|| crate::sweep_sheet_with(plane, chains, &path, options)));
        Self::held(made)
    }

    fn loft_sheet(
        &self,
        sections: &[(solidcore_record::Plane, Vec<solidcore_record::Seg2>)],
        rails: &[Vec<solidcore_record::Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| crate::loft_sheet_with_rails(sections, rails, fit)))
    }

    fn as_surface(&self, body: &dyn HeldBody) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::as_surface(Self::own(body)?))
    }

    fn copy_faces(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::copy_faces(Self::own(body)?, at))
    }

    fn extend_edges(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::extend(Self::own(body)?, at, distance))
    }

    fn patch_edges(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::patch_edges(Self::own(body)?, at))
    }

    fn patch_edges_with(
        &self,
        body: &dyn HeldBody,
        at: &[solidcore_record::Vec3],
        spec: &crate::PatchSpec,
    ) -> Option<Result<(Arc<dyn HeldBody>, crate::PatchReport), BackendError>> {
        let made = crate::patch_edges_report(Self::own(body)?, at, spec);
        Some(made.map(|(patch, report)| (Self::hold_made(patch), report)).map_err(BackendError::from))
    }

    fn remove_faces(&self, body: &dyn HeldBody, faces: &[u64]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let faces = Self::indices(faces)?;
        Self::held(crate::remove_faces(Self::own(body)?, &faces))
    }

    fn reverse_faces(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::reverse_faces(Self::own(body)?, at))
    }

    fn unstitch(
        &self,
        body: &dyn HeldBody,
        at: &[solidcore_record::Vec3],
    ) -> Option<Result<(Vec<Arc<dyn HeldBody>>, Option<Arc<dyn HeldBody>>), BackendError>> {
        let made = crate::surfaces::unstitch(Self::own(body)?, at);
        Some(made.map(|(pieces, rest)| (pieces.into_iter().map(Self::hold_made).collect(), rest.map(Self::hold_made))).map_err(BackendError::from))
    }

    fn stitch(&self, bodies: &[&dyn HeldBody], tol: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own: Vec<&Body> = bodies.iter().map(|b| Self::own(*b)).collect::<Option<_>>()?;
        Self::held(crate::stitch(&own, tol))
    }

    fn join_pieces(&self, bodies: &[&dyn HeldBody]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own: Vec<Body> = bodies.iter().map(|b| Self::own(*b).cloned()).collect::<Option<_>>()?;
        match crate::join_apart(&own) {
            Ok(made) => Self::held(Ok(made?)),
            Err(e) => Some(Err(BackendError::from(e))),
        }
    }

    fn thicken(&self, body: &dyn HeldBody, thickness: f64, symmetric: bool) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::thicken(Self::own(body)?, thickness, symmetric))
    }

    fn offset_faces(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::offset_faces(Self::own(body)?, at, distance))
    }

    fn transform_face(
        &self,
        body: &dyn HeldBody,
        at: solidcore_record::Vec3,
        translate: solidcore_record::Vec3,
        origin: solidcore_record::Vec3,
        axis: solidcore_record::Vec3,
        angle: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::transform_face(Self::own(body)?, at, translate, origin, axis, angle))
    }

    fn draft(
        &self,
        body: &dyn HeldBody,
        faces: &[solidcore_record::Vec3],
        neutral: &solidcore_record::Plane,
        pull: solidcore_record::Vec3,
        angle: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::draft(Self::own(body)?, faces, neutral, pull, angle))
    }

    fn split_faces(
        &self,
        body: &dyn HeldBody,
        faces: &[u64],
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let faces = Self::indices(faces)?;
        Self::held(crate::split_faces(Self::own(body)?, &faces, &Self::tool(tool)?))
    }

    fn split_faces_where_crossed(
        &self,
        body: &dyn HeldBody,
        faces: &[u64],
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<u64>), BackendError>> {
        let faces = Self::indices(faces)?;
        let made = crate::splitface::split_faces_where_crossed(Self::own(body)?, &faces, &Self::tool(tool)?);
        // The loopback's face ids are its record's indices.
        Some(made.map(|(b, _, missed)| (Self::hold_made(b), missed.into_iter().map(|f| f as u64).collect())).map_err(BackendError::from))
    }

    #[allow(clippy::too_many_arguments)]
    fn blend_between(
        &self,
        a: &dyn HeldBody,
        picks_a: &[solidcore_record::Vec3],
        b: &dyn HeldBody,
        picks_b: &[solidcore_record::Vec3],
        orders: [u8; 2],
        crown: [f64; 2],
        align: Option<[solidcore_record::Vec3; 2]>,
        seam: Option<[solidcore_record::Vec3; 2]>,
        samples: usize,
    ) -> Option<Result<(Arc<dyn HeldBody>, f64), BackendError>> {
        let order = |o: u8| crate::Continuity::from_order(usize::from(o)).ok_or_else(|| BackendError::Invalid(format!("no continuity of order {o}")));
        let orders = match (order(orders[0]), order(orders[1])) {
            (Ok(x), Ok(y)) => [x, y],
            (Err(e), _) | (_, Err(e)) => return Some(Err(e)),
        };
        let made = crate::bridge::blend_between(Self::own(a)?, picks_a, Self::own(b)?, picks_b, orders, crown, align, seam, samples, false);
        Some(made.map(|(blend, gap)| (Self::hold_made(blend), gap)).map_err(BackendError::from))
    }

    fn patch_edges_on_face(
        &self,
        body: &dyn HeldBody,
        at: &[solidcore_record::Vec3],
        support: &dyn HeldBody,
        face: u64,
        tolerance: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::patch_edges_on_face(Self::own(body)?, at, Self::own(support)?, usize::try_from(face).ok()?, tolerance))
    }

    fn morph(
        &self,
        target: &dyn HeldBody,
        base: &dyn HeldBody,
        base_face: u64,
        control: &dyn HeldBody,
        control_face: u64,
        options: &solidcraft_kernel_api::HeldMorph,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::op_values::{MorphMapMode, MorphOptions, MorphProjection};
        let options = MorphOptions {
            projection: options.along.map_or(MorphProjection::Normal, MorphProjection::Direction),
            map_mode: if options.translate { MorphMapMode::Translate } else { MorphMapMode::NormalToNormal },
            scale: options.scale,
            flip_u: options.flip_u,
            flip_v: options.flip_v,
            swap_uv: options.swap_uv,
            tolerance: options.tolerance,
            faces: match &options.faces {
                Some(f) => Some(Self::indices(f)?),
                None => None,
            },
        };
        let (base_face, control_face) = (usize::try_from(base_face).ok()?, usize::try_from(control_face).ok()?);
        Self::held(crate::morph_surface(Self::own(target)?, Self::own(base)?, base_face, Self::own(control)?, control_face, &options))
    }

    fn split_body(
        &self,
        body: &dyn HeldBody,
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        Self::held_each(crate::split_body(Self::own(body)?, &Self::tool(tool)?))
    }

    fn split_body_by_faces(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
        faces: &[u64],
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        let (face, faces) = (usize::try_from(face).ok()?, Self::indices(faces)?);
        Self::held_each(crate::split_body_by_faces(Self::own(body)?, Self::own(sheet)?, face, &faces))
    }

    fn split_sheet_where_it_cuts(&self, body: &dyn HeldBody, sheet: &dyn HeldBody) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        let made = crate::split_sheet_where_it_cuts(Self::own(body)?, Self::own(sheet)?);
        Some(made.map(|parts| parts.map(|p| p.into_iter().map(Self::hold_made).collect())).map_err(BackendError::from))
    }

    fn offset_tool(
        &self,
        body: &dyn HeldBody,
        faces: Option<&[solidcore_record::Vec3]>,
        distance: f64,
        round: Option<f64>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::offset_tool(Self::own(body)?, faces, distance, round))
    }

    fn split_body_by_sheet_where_it_cuts(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
    ) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        let made = crate::split_body_by_sheet_where_it_cuts(Self::own(body)?, Self::own(sheet)?, usize::try_from(face).ok()?);
        Some(made.map(|parts| parts.map(|p| p.into_iter().map(Self::hold_made).collect())).map_err(BackendError::from))
    }

    fn trim_keep(
        &self,
        body: &dyn HeldBody,
        tool: &solidcraft_kernel_api::HeldSplitTool<'_>,
        keep: solidcraft_kernel_api::TrimKeep<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::trim_keep(Self::own(body)?, &Self::tool(tool)?, keep))
    }

    fn untrim(
        &self,
        body: &dyn HeldBody,
        face: u64,
        holes: solidcraft_kernel_api::UntrimHoles<'_>,
        outer: bool,
        in_place: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::untrim(Self::own(body)?, usize::try_from(face).ok()?, holes, outer, in_place))
    }

    fn offset_surface(&self, body: &dyn HeldBody, faces: &[u64], distance: f64, tolerance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::surfaces::offset_faces_as_stitched(Self::own(body)?, &Self::indices(faces)?, distance, tolerance))
    }

    fn mutual_trim(
        &self,
        a: &dyn HeldBody,
        b: &dyn HeldBody,
        keep_a: solidcraft_kernel_api::TrimKeep<'_>,
        keep_b: solidcraft_kernel_api::TrimKeep<'_>,
        extend: bool,
    ) -> Option<Result<(Arc<dyn HeldBody>, Arc<dyn HeldBody>), BackendError>> {
        let made = crate::mutual_trim(Self::own(a)?, Self::own(b)?, keep_a, keep_b, extend);
        Some(made.map(|(ta, tb)| (Self::hold_made(ta), Self::hold_made(tb))).map_err(BackendError::from))
    }

    fn mutual_trim_extending_first(
        &self,
        a: &dyn HeldBody,
        b: &dyn HeldBody,
        keep_a: solidcraft_kernel_api::TrimKeep<'_>,
        keep_b: solidcraft_kernel_api::TrimKeep<'_>,
        extend_a: bool,
        max_second_gap: f64,
    ) -> Option<Result<solidcraft_kernel_api::op_values::SecondTrim<Arc<dyn HeldBody>>, BackendError>> {
        let made =
            crate::mutual_trim_extending_first(Self::own(a)?, Self::own(b)?, keep_a, keep_b, extend_a, max_second_gap, crate::ShortSides::Nearest);
        Some(
            made.map(|trim| match trim {
                crate::SecondTrim::Trimmed { a, b, further, extended_second } => {
                    solidcraft_kernel_api::op_values::SecondTrim::Trimmed { a: Self::hold_made(a), b: Self::hold_made(b), further, extended_second }
                }
                crate::SecondTrim::Short { gap } => solidcraft_kernel_api::op_values::SecondTrim::Short { gap },
            })
            .map_err(BackendError::from),
        )
    }

    fn revolve_curves(
        &self,
        profile: &[solidcraft_kernel_api::ProfileCurve],
        origin: [f64; 3],
        axis: [f64; 3],
        angle: f64,
        cap: bool,
        place: Option<&solidcraft_kernel_api::affine::Matrix>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Profiles as _;
        Self::held_profile(crate::backend::Solidcore.revolve_curves(profile, origin, axis, angle, cap, place))
    }

    fn extrude_curves(
        &self,
        profile: &[solidcraft_kernel_api::ProfileCurve],
        direction: [f64; 3],
        distance: f64,
        cap: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Profiles as _;
        Self::held_profile(crate::backend::Solidcore.extrude_curves(profile, direction, distance, cap))
    }

    fn planar_faces(&self, loops: &[solidcraft_kernel_api::ProfileCurve]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Profiles as _;
        Self::held_profile(crate::backend::Solidcore.planar_faces(loops))
    }

    fn ball(
        &self,
        center: [f64; 3],
        radius: f64,
        place: Option<&solidcraft_kernel_api::affine::Matrix>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Profiles as _;
        Self::held_profile(crate::backend::Solidcore.ball(center, radius, place))
    }

    fn sweep(
        &self,
        plane: &solidcore_record::Plane,
        region: &solidcore_record::Region2,
        path: &[solidcraft_kernel_api::PathSpan],
        options: &solidcraft_kernel_api::SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.sweep(plane, region, path, options, solidcraft_kernel_api::ExtrudeSides::AsDrawn))
    }

    fn extrude(
        &self,
        plane: &solidcore_record::Plane,
        regions: &[solidcore_record::Region2],
        start: f64,
        end: f64,
        sides: solidcraft_kernel_api::ExtrudeSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Some(
            crate::backend::Solidcore
                .extrude(plane, regions, start, end, sides)
                .map(|bodies| bodies.into_iter().map(Self::hold_made).collect())
                .map_err(BackendError::from),
        )
    }

    fn extrude_material(
        &self,
        plane: &solidcore_record::Plane,
        regions: &[solidcore_record::Region2],
        start: f64,
        end: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.extrude_material(plane, regions, start, end))
    }

    fn extrude_tapered(
        &self,
        plane: &solidcore_record::Plane,
        region: &solidcore_record::Region2,
        taper: &solidcraft_kernel_api::Taper,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.extrude_tapered(plane, region, taper))
    }

    fn revolve(
        &self,
        plane: &solidcore_record::Plane,
        regions: &[solidcore_record::Region2],
        axis: solidcraft_kernel_api::Axis2,
        angle: f64,
        whole: bool,
        sides: solidcraft_kernel_api::RevolveSides<'_>,
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Some(
            crate::backend::Solidcore
                .revolve(plane, regions, axis, angle, whole, sides)
                .map(|bodies| bodies.into_iter().map(Self::hold_made).collect())
                .map_err(BackendError::from),
        )
    }

    fn sweep_points(
        &self,
        plane: &solidcore_record::Plane,
        region: &solidcore_record::Region2,
        path: &solidcraft_kernel_api::PointPath,
        options: &solidcraft_kernel_api::SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.sweep_points(plane, region, path, options))
    }

    fn mirror_symmetric(
        &self,
        parts: &[&dyn HeldBody],
        origin: solidcore_record::Vec3,
        normal: solidcore_record::Vec3,
    ) -> Option<Result<bool, BackendError>> {
        let own: Vec<&Body> = parts.iter().map(|b| Self::own(*b)).collect::<Option<_>>()?;
        Some(crate::ops::mirror_symmetric(&own, origin, normal).map_err(BackendError::from))
    }

    fn sweep_helix(
        &self,
        plane: &solidcore_record::Plane,
        region: &solidcore_record::Region2,
        helix: &solidcraft_kernel_api::Helix<'_>,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.sweep_helix(plane, region, helix))
    }

    fn loft_regions(&self, sections: &[(solidcore_record::Plane, solidcore_record::Region2)]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.loft_regions(sections))
    }

    fn loft_to_point(
        &self,
        plane: &solidcore_record::Plane,
        section: &solidcore_record::Loop2,
        apex: solidcore_record::Vec3,
        rails: &[Vec<solidcore_record::Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.loft_to_point(plane, section, apex, rails, fit))
    }

    fn loft_to_point_tangent(
        &self,
        plane: &solidcore_record::Plane,
        section: &solidcore_record::Loop2,
        apex: solidcore_record::Vec3,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.loft_to_point_tangent(plane, section, apex))
    }

    fn loft(
        &self,
        sections: &[(solidcore_record::Plane, solidcore_record::Loop2)],
        rails: &[Vec<solidcore_record::Vec3>],
        fit: solidcraft_kernel_api::RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.loft(sections, rails, fit))
    }

    fn loft_along_centerline(
        &self,
        sections: &[(solidcore_record::Plane, solidcore_record::Loop2)],
        centerline: &[solidcraft_kernel_api::PathSpan],
        homogeneous_spacing: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let made = crate::sweep_api::segs(centerline)
            .and_then(|path| crate::held_kernel::bypassed(|| crate::loft_along_centerline(sections, &path, homogeneous_spacing)));
        Self::held(made)
    }

    fn loft_shaped(
        &self,
        sections: &[(solidcore_record::Plane, solidcore_record::Loop2)],
        joins: &[bool],
        rails: &[Vec<solidcore_record::Vec3>],
        fit: solidcraft_kernel_api::RailFit,
        shape: &solidcraft_kernel_api::op_values::LoftShape,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| crate::loft_with_rails_shaped(sections, joins, rails, fit, shape)))
    }

    fn loft_regions_shaped(
        &self,
        sections: &[(solidcore_record::Plane, solidcore_record::Region2)],
        joins: &[bool],
        shape: &solidcraft_kernel_api::op_values::LoftShape,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| crate::loft_regions_shaped(sections, joins, shape)))
    }

    fn loft_sheet_shaped(
        &self,
        sections: &[(solidcore_record::Plane, Vec<solidcore_record::Seg2>)],
        joins: &[Vec<bool>],
        rails: &[Vec<solidcore_record::Vec3>],
        fit: solidcraft_kernel_api::RailFit,
        faced: bool,
        shape: &solidcraft_kernel_api::op_values::LoftShape,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| crate::loft_sheet_shaped(sections, joins, rails, fit, faced, shape)))
    }

    fn loft_sheet_square_ends(
        &self,
        sections: &[(solidcore_record::Plane, Vec<solidcore_record::Seg2>)],
        joins: &[Vec<bool>],
        faced: bool,
        crown: [f64; 2],
        shape: &solidcraft_kernel_api::op_values::LoftShape,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let (spacing, ends, steady) = (shape.homogeneous_spacing, shape.control_point_ends, shape.steady_halves);
        let make = || crate::loft_sheet_square_ends(sections, joins, faced, shape.continuity, crown, spacing, ends, steady);
        Self::held(crate::held_kernel::bypassed(make))
    }

    fn loft_sheet_planar_g1(
        &self,
        sections: &[(solidcore_record::Plane, Vec<solidcore_record::Seg2>); 2],
        tangent_at: usize,
        crown: f64,
        faced: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| crate::loft_sheet_planar_g1(sections, tangent_at, crown, faced)))
    }

    fn loft_sheet_space(
        &self,
        sections: &[solidcraft_kernel_api::op_values::SpaceLoftSection],
        joins: &[Vec<bool>],
        guides: solidcraft_kernel_api::op_values::SpaceLoftGuides<'_>,
        faced: bool,
        homogeneous_spacing: bool,
        steady_halves: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::op_values::SpaceLoftGuides;
        Self::held(crate::held_kernel::bypassed(|| match guides {
            SpaceLoftGuides::Rails { rails, fit } if faced => {
                crate::loft_sheet_space_with_rails_joined(sections, joins, rails, fit, homogeneous_spacing, steady_halves)
            }
            SpaceLoftGuides::Rails { rails, fit } => {
                crate::loft_sheet_space_with_rails_legacy_sides(sections, joins, rails, fit, homogeneous_spacing, steady_halves)
            }
            SpaceLoftGuides::Connectors(connectors) => {
                crate::loft_sheet_space_connected(sections, joins, connectors, faced, homogeneous_spacing, steady_halves)
            }
        }))
    }

    fn loft_blend(
        &self,
        strips: &[Vec<Vec<solidcraft_kernel_api::op_values::Frame>>],
        orders: [solidcraft_kernel_api::Continuity; 2],
        crown: [f64; 2],
        samples: usize,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::held_kernel::bypassed(|| match strips {
            [sections] => crate::loft_blend(sections, orders, crown, samples),
            // Without the sewing's history: the strips aren't operands of the loft.
            strips => crate::loft_blend_strips(strips, orders, crown, samples).map(Body::without_history),
        }))
    }

    fn closed_loft(
        &self,
        sections: &[solidcraft_kernel_api::HeldClosedLoftSection<'_>],
        orders: [solidcraft_kernel_api::Continuity; 2],
        crown: [f64; 2],
        samples: usize,
    ) -> Option<Result<(Arc<dyn HeldBody>, bool), BackendError>> {
        use crate::ClosedLoftSection::{Curves, Edges};
        let own = sections
            .iter()
            .map(|section| match section {
                Edges { body, edges } => Self::own(*body).map(|body| Edges { body, edges }),
                Curves { section, chords } => Some(Curves { section, chords }),
            })
            .collect::<Option<Vec<_>>>()?;
        let made = crate::held_kernel::bypassed(|| crate::closed_loft(&own, orders, crown, samples));
        Some(made.map(|(body, corners)| (Self::hold_made(body), corners)).map_err(BackendError::from))
    }

    fn prism_to_next(
        &self,
        prism: &dyn HeldBody,
        ends: Option<&solidcraft_kernel_api::HeldPrismEnds>,
        bodies: &[&dyn HeldBody],
        along: solidcore_record::Vec3,
        keep_inside: bool,
    ) -> Option<Result<solidcraft_kernel_api::HeldToNextEnd, BackendError>> {
        use crate::ToNextEnd;
        use solidcraft_kernel_api::HeldToNextEnd as Found;
        let bodies = bodies.iter().map(|b| Self::own(*b)).collect::<Option<Vec<_>>>()?;
        // The loopback's ids are its record's indices.
        let ends = match ends {
            Some(e) => {
                Some(solidcore_ops::stop::PrismEnds { start: Self::indices(&e.start)?, far: Self::indices(&e.far)?, tip: Self::indices(&e.tip)? })
            }
            None => None,
        };
        let found = crate::surface_trim::prism_to_next(Self::own(prism)?, ends.as_ref(), &bodies, along, keep_inside);
        let held = |end| match end {
            ToNextEnd::Stopped { body, hit, inside } => Found::Stopped { body: Self::hold_made(*body), hit, inside },
            ToNextEnd::Missed { near } => Found::Missed { near },
            ToNextEnd::RunsOnPast { body, face } => Found::RunsOnPast { body, face: face as u64 },
            ToNextEnd::Unproved { body, face } => Found::Unproved { body, face: face as u64 },
            ToNextEnd::Mixed => Found::Mixed,
            ToNextEnd::NoBody => Found::NoBody,
        };
        Some(found.map(held).map_err(BackendError::from))
    }

    fn straight_wall(
        &self,
        wall: &cad_geom::plane_geom::DirectedWall,
        travel: f64,
        thickness: f64,
        draft: Option<(solidcore_record::Vec3, f64)>,
    ) -> Option<Result<solidcraft_kernel_api::HeldWall, BackendError>> {
        let made = crate::surface_trim::straight_wall(wall, travel, thickness, draft).map(|made| solidcraft_kernel_api::HeldWall {
            wall: Self::hold_made(made.body),
            faces: (0..).zip(made.faces).collect(),
            tip: made.ends.tip.into_iter().map(|e| e as u64).collect(),
        });
        Some(made.map_err(BackendError::from))
    }

    fn stop_at_bodies(
        &self,
        walls: &dyn HeldBody,
        bodies: &[&dyn HeldBody],
        starts: &[solidcore_record::Vec3],
        along: solidcore_record::Vec3,
    ) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        let bodies = bodies.iter().map(|b| Self::own(*b)).collect::<Option<Vec<_>>>()?;
        let made = crate::stop_at_bodies(Self::own(walls)?, &bodies, starts, along);
        Some(made.map(|(kept, met)| met.then(|| Self::hold_made(kept))).map_err(BackendError::from))
    }

    fn face_split_if_on_face(
        &self,
        tool: &dyn HeldBody,
        target: &dyn HeldBody,
        face: u64,
        near: solidcore_record::Vec3,
        plane: &solidcraft_kernel_api::Plane,
        start: f64,
        far: f64,
    ) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        let made = crate::face_split_if_on_face(Self::own(tool)?, Self::own(target)?, usize::try_from(face).ok()?, near, plane, start, far);
        Some(made.map(|parts| parts.map(|p| p.into_iter().map(Self::hold_made).collect())).map_err(BackendError::from))
    }

    fn loft_sheet_relimited(
        &self,
        body: &dyn HeldBody,
        sections: &[solidcraft_kernel_api::op_values::SpaceLoftSection],
        keep: [usize; 2],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(crate::held_kernel::bypassed(|| crate::surfaces::loft_sheet_cut_back(own, sections, keep)))
    }
}

/// The loopback kernel's version, as it tags the bodies it stores
/// ([`solidcraft_kernel_api::HeldBody::store`]).
const VERSION: &str = concat!("loopback (solidcraft-kernel ", env!("CARGO_PKG_VERSION"), ")");

/// The body the loopback kernel stored as `stored` ([`HeldBody::store`]: solidcore's native file
/// of the body it holds), held by it again. `Err` for another version's.
pub(crate) fn restore(stored: &solidcraft_kernel_api::StoredBody) -> crate::Result<Body> {
    if stored.version != VERSION {
        return Err(crate::KernelError::Invalid(format!("native B-rep: a body of {}, not {VERSION}", stored.version)));
    }
    let body = crate::native::decode_record_body(&stored.bytes, Body::from_record_unheld)?;
    Ok(hold(body))
}

/// A body the loopback kernel holds: solidcore's body, which answers in the record's own
/// numbering, so nothing is renumbered.
#[derive(Debug)]
struct Loopback {
    body: Body,
}

impl Loopback {
    /// The loopback's own form of `body`, made only of what solidcore's adapter exports
    /// ([`solidcraft_kernel_api::Backend::export`]: the record and the history over its operands)
    /// and imported again, as another kernel imports a body it is handed: a body of its own,
    /// sharing nothing with `body` but what the kernel interface carried (no forms, caches, face
    /// sources, rounds or faces left unproved). Everything the loopback answers and makes after is
    /// worked out from that, so a run under it proves the exchange loses nothing.
    ///
    /// A body that doesn't cross is kept as it is and counted as a fallback
    /// ([`crate::held_kernel::fell_back`]), so a run shows it.
    fn of(body: &Body) -> Loopback {
        match round_trip(body) {
            Ok(body) => Loopback { body },
            Err(e) => {
                crate::held_kernel::fell_back(&format!("the loopback's record -> form -> record of a body ({e})"));
                Loopback { body: body.clone() }
            }
        }
    }
}

/// `body` exported by solidcore's adapter and imported again ([`Loopback::of`]), with the faces
/// it was built with and has not proved yet ([`Body::unchecked_faces`]): the application hands
/// those to the kernel with the record whenever it goes in again, so the form's proof
/// ([`HeldBody::prove`]) proves them rather than finding none to prove.
fn round_trip(body: &Body) -> crate::Result<Body> {
    use solidcraft_kernel_api::Backend as _;
    let Exported { record, history } = crate::backend::Solidcore.export(body)?;
    // `Backend::import`, unheld: in this build `Body::from_record` holds what it makes, and the
    // form is solidcore's own body.
    let form = Body::from_record_unheld(record)?;
    Ok(Body { history: history.map(Arc::new), ..form }.with_unchecked_faces(body.unchecked_faces()))
}

/// The loopback's queries: solidcore's record queries of its own body
/// ([`solidcore_ops::query::Query`], the record path's own), ids its record's indices.
struct LoopbackQueries<'a>(solidcore_ops::query::Query<'a>);

impl solidcraft_kernel_api::HeldQueries for LoopbackQueries<'_> {
    fn edge_at(&self, edge: u64, t: f64) -> Option<([f64; 3], [f64; 3])> {
        self.0.edge_at(usize::try_from(edge).ok()?, t).map(|(p, d)| (arr3(p), arr3(d)))
    }

    fn edge_interval(&self, edge: u64) -> Option<[f64; 2]> {
        self.0.edge_interval(usize::try_from(edge).ok()?)
    }

    fn edge_faces(&self, edge: u64) -> Vec<u64> {
        usize::try_from(edge).map(|e| self.0.edge_faces(e).into_iter().map(|f| f as u64).collect()).unwrap_or_default()
    }

    fn edge_is_line(&self, edge: u64) -> bool {
        let curve = usize::try_from(edge).ok().and_then(|e| self.0.record().edges.get(e)).map(|e| &e.curve);
        matches!(curve, Some(solidcore_record::brep::Curve::Line { .. }))
    }

    fn edge_points(&self, edge: u64, sag: f64) -> Option<Vec<(f64, [f64; 3])>> {
        self.0.edge_points(usize::try_from(edge).ok()?, sag).map(|v| v.into_iter().map(|(t, p)| (t, arr3(p))).collect())
    }

    fn outline_stretches(
        &self,
        view: [f64; 3],
        size: f64,
    ) -> Result<Vec<solidcraft_kernel_api::query::OutlineStretch>, solidcraft_kernel_api::query::QueryRefused> {
        self.0
            .outline_stretches(v3(view), size)
            .map(|s| {
                s.into_iter()
                    .map(|s| solidcraft_kernel_api::query::OutlineStretch { edge: s.edge, range: s.range, ends: s.ends, whole: s.whole })
                    .collect()
            })
            .map_err(|e| solidcraft_kernel_api::query::QueryRefused(e.to_string()))
    }

    fn edge_distance(&self, edge: u64, point: [f64; 3], sag: f64) -> Option<f64> {
        self.0.edge_distance(usize::try_from(edge).ok()?, v3(point), sag)
    }

    fn face_uv(&self, face: u64, point: [f64; 3], accept: f64) -> Option<[f64; 2]> {
        self.0.face_uv(usize::try_from(face).ok()?, v3(point), accept)
    }

    fn face_normal(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
        self.0.face_normal(usize::try_from(face).ok()?, uv).map(arr3)
    }

    fn face_contains(&self, face: u64, point: [f64; 3], accept: f64) -> bool {
        usize::try_from(face).is_ok_and(|f| self.0.face_contains(f, v3(point), accept))
    }

    fn faces_at(&self, point: [f64; 3], accept: f64) -> Vec<(f64, u64)> {
        self.0.faces_at(v3(point), accept).into_iter().map(|(d, f)| (d, f as u64)).collect()
    }

    fn faces_against(&self, normal: [f64; 3], samples: &[([f64; 3], [f64; 3])], accept: f64) -> Vec<u64> {
        let samples: Vec<_> = samples.iter().map(|&(p, d)| (v3(p), v3(d))).collect();
        self.0.faces_against(v3(normal), &samples, accept).into_iter().map(|f| f as u64).collect()
    }

    fn ray(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64> {
        self.0
            .ray(v3(origin), v3(direction), accept, reach)
            .map(|hits| hits.into_iter().map(|(t, f, p)| (t, f as u64, arr3(p))).collect())
            .map_err(|f| f as u64)
    }

    fn ray_known(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
        let (hits, untested) = self.0.ray_known(v3(origin), v3(direction), accept, reach);
        (hits.into_iter().map(|(t, f, p)| (t, f as u64, arr3(p))).collect(), untested.map(|f| f as u64))
    }

    fn ray_known_in_segment(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
        let (hits, untested) = self.0.ray_known_in_segment(v3(origin), v3(direction), accept, reach);
        (hits.into_iter().map(|(t, f, p)| (t, f as u64, arr3(p))).collect(), untested.map(|f| f as u64))
    }

    fn cylinder_angle_in_v(&self, face: u64) -> Option<bool> {
        self.0.cylinder_angle_in_v(usize::try_from(face).ok()?)
    }

    fn cylinder_axial_extent(&self, face: u64, tolerance: f64) -> Option<solidcraft_kernel_api::query::AxialExtent> {
        self.0
            .cylinder_axial_extent(usize::try_from(face).ok()?, tolerance)
            .map(|e| solidcraft_kernel_api::query::AxialExtent { range: e.range, within_tolerance: e.within_tolerance })
    }

    fn face_point(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
        self.0.face_point(usize::try_from(face).ok()?, uv).map(arr3)
    }

    fn closest_in_ball_known(&self, center: [f64; 3], radius: f64, accept: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>) {
        let (closest, untested) = self.0.closest_in_ball_known(v3(center), radius, accept);
        (closest.map(|(d, f, p)| (d, f as u64, arr3(p))), untested.into_iter().map(|f| f as u64).collect())
    }

    fn sharp_edge_side(&self, edge: u64, min_angle_rad: f64, accept: f64) -> Option<bool> {
        self.0.sharp_edge_side(usize::try_from(edge).ok()?, min_angle_rad, accept)
    }

    fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(u64, [f64; 2])> {
        self.0.sharp_convex_edges(min_angle_rad, accept).into_iter().map(|(e, span)| (e as u64, span)).collect()
    }

    fn point_near_edges(&self, edges: &[(u64, [f64; 2])], p: [f64; 3], margin: f64) -> bool {
        let mapped: Vec<(usize, [f64; 2])> = edges.iter().filter_map(|&(e, span)| Some((usize::try_from(e).ok()?, span))).collect();
        if mapped.is_empty() {
            return false;
        }
        self.0.point_near_edges(&mapped, v3(p), margin)
    }
}

fn v3(a: [f64; 3]) -> solidcore_record::Vec3 {
    solidcore_record::Vec3::new(a[0], a[1], a[2])
}

fn arr3(v: solidcore_record::Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

impl HeldBody for Loopback {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn export(&self) -> Result<Exported, BackendError> {
        Ok(Exported { record: self.body.record().clone(), history: None })
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn to_neutral(&self) -> Option<Result<solidcraft_kernel_api::NeutralBody, BackendError>> {
        Some(crate::neutral::to_neutral(&self.body).map_err(BackendError::from))
    }

    fn tolerance(&self) -> Option<f64> {
        Some(self.body.tolerance())
    }

    fn bounds(&self) -> Option<[[f64; 3]; 2]> {
        let b = self.body.exact_bounds().ok()?;
        Some([[b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]])
    }

    fn counts(&self) -> Option<(usize, usize)> {
        Some((self.body.face_count(), self.body.edge_count()))
    }

    fn is_sheet(&self) -> Option<bool> {
        Some(self.body.is_surface())
    }

    fn geometry_bytes(&self) -> Option<usize> {
        // Its geometry is its record, charged as solidcore charges its own body's
        // ([`Body::retained_bytes`]): a placed copy by its part's record, unmoved.
        Some(self.body.record.topology().heap_bytes().saturating_add(std::mem::size_of::<solidcore_record::brep::Brep>()))
    }

    fn tessellate(&self, chord: f64, angle: Option<f64>) -> Option<Result<HeldMesh, BackendError>> {
        let made = self.body.mesh(&crate::MeshTolerance { chord, angle });
        Some(made.map(held_mesh).map_err(BackendError::from))
    }

    fn ray(&self, origin: [f64; 3], direction: [f64; 3]) -> Option<Result<Vec<FaceHit>, BackendError>> {
        Some(self.body.face_hits_by_ray(origin, direction).map_err(BackendError::from))
    }

    fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
        // Its topology is its record's, read without moving a placed copy's record (as
        // solidcore's own body reads it, [`Body::topology`]).
        Some(Ok(crate::topology::of_record(self.body.record.topology())))
    }

    fn history(&self) -> Option<Result<solidcraft_kernel_api::HeldHistory, BackendError>> {
        let h = self.body.history()?;
        Some(Ok(solidcraft_kernel_api::HeldHistory {
            operands: h.operands,
            faces: h.faces.iter().cloned().zip(0u64..).map(|(f, id)| (id, f)).collect(),
            edges: h.edges.iter().zip(0u64..).map(|(e, id)| (id, e.origins.clone())).collect(),
        }))
    }

    fn face_surface(&self, face: u64) -> Option<Result<HeldSurface, BackendError>> {
        // Its ids are its record's indices (its topology is its record's).
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        Some(Ok(match crate::surface_kind::face_surface(&self.body, face) {
            Some(s) => crate::surface_kind::to_held(s),
            None => crate::surface_kind::held_label(&self.body, face),
        }))
    }

    fn face_surface_points(&self, face: u64, points: &[[f64; 3]]) -> Option<Result<Vec<Option<[f64; 3]>>, BackendError>> {
        // solidcore's nearest points on its own body; ids are its record's indices.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        Some(self.body.face_surface_points(face, points).map_err(BackendError::from))
    }

    fn vertex_point(&self, vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
        let point = usize::try_from(vertex).ok().and_then(|v| self.body.vertex_point(v));
        Some(point.map(|p| [p.x, p.y, p.z]).ok_or_else(|| BackendError::Invalid(format!("no vertex {vertex}"))))
    }

    fn face_plane(&self, face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        let arr = |v: solidcore_record::Vec3| [v.x, v.y, v.z];
        Some(Ok(self.body.planar_face(face).map(|p| HeldPlane { origin: arr(p.origin), x: arr(p.x), y: arr(p.y) })))
    }

    fn sketch_plane(&self, face: u64) -> Option<Result<Option<HeldPlane>, BackendError>> {
        // solidcore's answer on its own body; ids are its record's indices. Undecided (stopped
        // before it decided) is left to the router.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        let arr = |v: solidcore_record::Vec3| [v.x, v.y, v.z];
        match self.body.sketch_plane_of_face(face) {
            crate::body::SketchPlane::Flat(p) => Some(Ok(Some(HeldPlane { origin: arr(p.origin), x: arr(p.x), y: arr(p.y) }))),
            crate::body::SketchPlane::NotFlat => Some(Ok(None)),
            crate::body::SketchPlane::Undecided => None,
        }
    }

    fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        let curve = usize::try_from(edge).ok().and_then(|e| self.body.edge_curve(e));
        Some(
            curve.map(|c| Box::new(LoopbackCurve(c)) as Box<dyn HeldCurve>).ok_or_else(|| BackendError::Invalid(format!("no curve for edge {edge}"))),
        )
    }

    fn use_curve_info(&self, face: u64, loop_index: usize, use_index: usize) -> Option<UseCurveInfo> {
        self.body.use_curve_info(usize::try_from(face).ok()?, loop_index, use_index)
    }

    fn use_curve_uv(&self, face: u64, loop_index: usize, use_index: usize, parameter: f64) -> Option<[f64; 2]> {
        self.body.use_curve_uv(usize::try_from(face).ok()?, loop_index, use_index, parameter)
    }

    fn store(&self) -> Option<Result<solidcraft_kernel_api::StoredBody, BackendError>> {
        // Only the kernel's part: the shape. What the app keeps on a body (colour, paint, face
        // splits and sources, history, measured size) the router stores beside it from the body
        // it holds; the copy made at hold time may carry other values of them.
        let shape = Body {
            color: None,
            paint: None,
            material: None,
            splits: None,
            face_sources: None,
            regularization_protected: false,
            history: None,
            size: 0.0,
            ..self.body.clone()
        };
        let bytes = crate::native::encode_native_body(&shape).map_err(BackendError::from);
        Some(bytes.map(|bytes| solidcraft_kernel_api::StoredBody { version: VERSION.to_owned(), bytes }))
    }

    fn queries(&self) -> Option<Result<Box<dyn solidcraft_kernel_api::HeldQueries + '_>, BackendError>> {
        // solidcore's record queries on its own body; its ids are its record's indices.
        Some(Ok(Box::new(LoopbackQueries(solidcore_ops::query::Query::new(self.body.record())))))
    }

    fn face_exact(&self, face: u64) -> Option<Result<solidcraft_kernel_api::FaceExact, BackendError>> {
        let exact = usize::try_from(face).ok().and_then(|f| self.body.face_exact(f));
        Some(exact.ok_or_else(|| BackendError::Invalid(format!("no face {face}"))))
    }

    fn face_domain(&self, face: u64) -> Option<Result<[[f64; 2]; 2], BackendError>> {
        let domain = usize::try_from(face).ok().and_then(|f| self.body.face_domain(f));
        Some(domain.ok_or_else(|| BackendError::Invalid(format!("no face {face}"))))
    }

    fn face_sense(&self, face: u64) -> Option<Result<bool, BackendError>> {
        let sense = usize::try_from(face).ok().and_then(|f| self.body.face_sense(f));
        Some(sense.ok_or_else(|| BackendError::Invalid(format!("no side for face {face}"))))
    }

    fn edge_tolerance(&self, edge: u64) -> Option<Result<f64, BackendError>> {
        let t = usize::try_from(edge).ok().and_then(|e| self.body.edge_tolerance(e));
        Some(t.ok_or_else(|| BackendError::Invalid(format!("no edge {edge}"))))
    }

    fn vertex_tolerance(&self, vertex: u64) -> Option<Result<f64, BackendError>> {
        let t = usize::try_from(vertex).ok().and_then(|v| self.body.vertex_tolerance(v));
        Some(t.ok_or_else(|| BackendError::Invalid(format!("no vertex {vertex}"))))
    }

    fn planar_edges_tolerance(&self) -> Option<Result<f64, BackendError>> {
        Some(Ok(self.body.planar_edges_tolerance()))
    }

    fn moved(&self, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        // solidcore's own placed copy: its record moved when first read, and only when solidcore
        // moves it exactly ([`Body::moved_lazily`]); else the router moves the record.
        let motion = crate::placement::Rigid::of_matrix(&matrix)?;
        let body = self.body.moved_lazily(motion, matrix)?;
        Some(Ok(Arc::new(Loopback { body })))
    }

    fn transformed(&self, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        // solidcore's transform of its own body, with its history over it.
        Some(crate::ops::transform_matrix(&self.body, matrix).map(LoopbackKernel::hold_made).map_err(BackendError::from))
    }

    fn check(&self, _faces: Option<&[u64]>, _rigor: solidcraft_kernel_api::Rigor) -> Option<Result<solidcraft_kernel_api::Validity, BackendError>> {
        // solidcore's check of its own form of the body, as a feature's end checks a body it keeps.
        Some(crate::validation::validity(&self.body).map_err(BackendError::from))
    }

    fn prove(&self, faces: Option<&[u64]>) -> Option<Result<Vec<(u64, solidcraft_kernel_api::Certainty)>, BackendError>> {
        // solidcore's proof of its own body's faces built fast; ids are its record's indices.
        let asked: Option<Vec<usize>> = faces.map(|f| f.iter().filter_map(|&id| usize::try_from(id).ok()).collect());
        Some(self.body.prove(asked.as_deref()).map(|p| p.faces.into_iter().map(|(f, c)| (f as u64, c)).collect()).map_err(BackendError::from))
    }

    fn mass(&self) -> Option<Result<solidcraft_kernel_api::HeldMass, BackendError>> {
        // solidcore's integration of its own body, kept on it as for any body it measures.
        let m = crate::measure::measure_mass(&self.body);
        Some(m.map(|m| solidcraft_kernel_api::HeldMass { volume: m.volume, area: m.area, centroid: m.centroid.into() }).map_err(BackendError::from))
    }

    fn face_line_hit(&self, face: u64, through: [f64; 3], direction: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        // solidcore's meeting on its own body; ids are its record's indices.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        let v = |a: [f64; 3]| solidcore_record::Vec3::new(a[0], a[1], a[2]);
        Some(self.body.face_line_hit(face, v(through), v(direction)).map(|hit| hit.map(|p| [p.x, p.y, p.z])).map_err(BackendError::from))
    }

    fn face_square_level(
        &self,
        face: u64,
        direction: [f64; 3],
        origin: [f64; 3],
    ) -> Option<Result<Option<solidcraft_kernel_api::SquareFaceLevel>, BackendError>> {
        // solidcore's answer on its own body; ids are its record's indices.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        let v = |a: [f64; 3]| solidcore_record::Vec3::new(a[0], a[1], a[2]);
        Some(self.body.face_square_level(face, v(direction), v(origin)).map_err(BackendError::from))
    }

    fn face_area(&self, face: u64, accuracy: f64) -> Option<Result<Option<f64>, BackendError>> {
        // solidcore's integration on its own body; ids are its record's indices.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        Some(Ok(crate::topo::own_face_area(&self.body, face, accuracy)))
    }

    fn edges_within(&self, edges: &[u64], angle: f64) -> Option<Result<Vec<Option<bool>>, BackendError>> {
        // solidcore's exact test on its own body; ids are its record's indices.
        let Some(edges) = edges.iter().map(|&id| usize::try_from(id).ok()).collect::<Option<Vec<usize>>>() else {
            return Some(Err(BackendError::Invalid("an edge id past the body's edges".into())));
        };
        Some(crate::blend::edges_within(&self.body, &edges, angle).map_err(BackendError::from))
    }

    fn edge_chain(&self, seeds: &[u64], passed_over: &[u64], angles: solidcraft_kernel_api::ChainAngles) -> Option<Result<Vec<u64>, BackendError>> {
        // solidcore's walk on its own body; ids are its record's indices.
        let index = |ids: &[u64]| ids.iter().map(|&id| usize::try_from(id).ok()).collect::<Option<Vec<usize>>>();
        let (Some(seeds), Some(passed_over)) = (index(seeds), index(passed_over)) else {
            return Some(Err(BackendError::Invalid("an edge id past the body's edges".into())));
        };
        Some(
            crate::blend::chain_walk(&self.body, &seeds, &passed_over, angles)
                .map(|c| c.into_iter().map(|e| e as u64).collect())
                .map_err(BackendError::from),
        )
    }

    fn merge_faces(&self, edges: &[u64]) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        // SMLib's join on its own body, as solidcore joins a body it holds; ids are its record's
        // indices.
        let Some(mut edges) = LoopbackKernel::indices(edges) else {
            return Some(Err(BackendError::Invalid("an edge id past the body's edges".into())));
        };
        edges.sort_unstable();
        edges.dedup();
        let merged = crate::body::planar_regularize::merge_edges(&self.body, &edges);
        Some(
            merged
                .map(|m| m.map(|(body, h)| LoopbackKernel::hold_made(body.with_checked_history(Some(h), &crate::record::counts(&[&self.body])))))
                .map_err(BackendError::from),
        )
    }

    fn face_distances(&self, point: [f64; 3], reach: f64) -> Option<Result<Vec<(u64, f64)>, BackendError>> {
        // solidcore's exact distances on its own body; ids are its record's indices.
        let near = self.body.face_distances_near(solidcore_record::Vec3::from(point), reach);
        Some(near.map(|all| all.into_iter().map(|(f, d)| (f as u64, d)).collect()).map_err(BackendError::from))
    }

    fn meets(&self, other: &dyn HeldBody, tol: f64) -> Option<Result<bool, BackendError>> {
        let other = other.as_any().downcast_ref::<Loopback>()?;
        Some(self.body.meets_exact(&other.body, tol).map_err(BackendError::from))
    }

    fn interiors_disjoint(&self, other: &dyn HeldBody) -> Option<Result<Option<bool>, BackendError>> {
        // solidcore's certified test on the two bodies it holds.
        let other = other.as_any().downcast_ref::<Loopback>()?;
        Some(Ok(crate::distance::interiors_disjoint(&self.body, &other.body)))
    }

    fn penetration(&self, other: &dyn HeldBody, tol: f64, remaining: &mut usize) -> Option<Result<Penetration, BackendError>> {
        let other = other.as_any().downcast_ref::<Loopback>()?;
        Some(crate::distance::penetration(&self.body, &other.body, tol, remaining).map_err(|e| match e {
            crate::KernelError::Stopped(message) => BackendError::Cancelled(message),
            e => BackendError::from(e),
        }))
    }

    fn closest_to_point(&self, point: [f64; 3], faces: &[u64], edges: &[u64]) -> Option<Result<Option<([f64; 3], f64)>, BackendError>> {
        // solidcore's exact nearest point on its own body; ids are its record's indices.
        let (Some(faces), Some(edges)) = (LoopbackKernel::indices(faces), LoopbackKernel::indices(edges)) else {
            return Some(Err(BackendError::Invalid("a face or edge id past the body's".into())));
        };
        let to = if edges.is_empty() { crate::Members::Faces(&faces) } else { crate::Members::Edges(&edges) };
        Some(match crate::distance::point_closest(solidcore_record::Vec3::from(point), &self.body, to) {
            Ok(found) => Ok(found.map(|d| (d.to.into(), d.distance))),
            Err(crate::KernelError::Failed(why)) if why.contains("found no closest point") => Ok(None),
            Err(e) => Err(BackendError::from(e)),
        })
    }

    fn classify(&self, _point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
        // solidcore's classification names no face for a point on the boundary, which a held
        // answer must: the record answers instead (counted).
        None
    }

    fn point_on_face(&self, face: u64, point: [f64; 3], tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        // solidcore's answer on its own body; ids are its record's indices.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        let at = solidcore_record::Vec3::new(point[0], point[1], point[2]);
        Some(self.body.point_lies_on_face(face, at, tolerance).map(|p| p.map(|p| [p.x, p.y, p.z])).map_err(BackendError::from))
    }

    fn point_within_face_outline(&self, face: u64, point: [f64; 3], tolerance: f64) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        // solidcore's answer on its own body; ids are its record's indices.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        let at = solidcore_record::Vec3::new(point[0], point[1], point[2]);
        Some(self.body.point_within_face_outline(face, at, tolerance).map(|p| p.map(|p| [p.x, p.y, p.z])).map_err(BackendError::from))
    }

    fn faces_clear_of_run_on(&self, column: &solidcraft_kernel_api::RunOnColumn) -> Option<Result<bool, BackendError>> {
        // solidcore's proof on its own body.
        let v = |a: [f64; 3]| solidcore_record::Vec3::new(a[0], a[1], a[2]);
        let column_box = solidcraft_geom::Aabb3 { min: v(column.column_min), max: v(column.column_max) };
        Some(Ok(self.body.faces_clear_above_plane_in_box(
            v(column.origin),
            v(column.normal),
            column.radius,
            column.top,
            column_box,
            column.plane_limit,
            column.margin,
        )))
    }

    fn point_classes(&self, points: &[[f64; 3]]) -> Option<Result<Vec<solidcraft_kernel_api::body_values::PointClass>, BackendError>> {
        // solidcore's classification of its own body, all at once: the same as the record's.
        let points: Vec<solidcore_record::Vec3> = points.iter().map(|p| solidcore_record::Vec3::new(p[0], p[1], p[2])).collect();
        Some(self.body.classify_points(&points).map_err(BackendError::from))
    }

    fn face_normal_at(&self, face: u64, point: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
        // solidcore's normal on its own body; ids are its record's indices.
        let Ok(face) = usize::try_from(face) else {
            return Some(Err(BackendError::Invalid(format!("no face {face}"))));
        };
        let at = solidcore_record::Vec3::new(point[0], point[1], point[2]);
        Some(self.body.face_normal_at(face, at).map(|n| n.map(|n| [n.x, n.y, n.z])).map_err(BackendError::from))
    }

    fn material_sides_at(
        &self,
        point: [f64; 3],
        normal: [f64; 3],
    ) -> Option<Result<solidcraft_kernel_api::body_values::MaterialSides, BackendError>> {
        // solidcore's sides on its own body.
        let v = |a: [f64; 3]| solidcore_record::Vec3::new(a[0], a[1], a[2]);
        Some(self.body.material_sides_at(v(point), v(normal)).map_err(BackendError::from))
    }

    fn edge_datum(&self, edge: u64) -> Option<Result<solidcraft_kernel_api::EdgeDatum, BackendError>> {
        // solidcore's datum reading of its own record's edge (ids are its record's indices): only
        // "not straight" and "not a circle" say what the edge is not. Any other refusal (an edge
        // with no length, say) is an error, so the record answers with solidcore's own refusal.
        use solidcraft_kernel_api::datum::DatumRefusal;
        use solidcraft_kernel_api::{DatumRefused, Datums as _};
        let edge = usize::try_from(edge).ok()?;
        let record = self.body.record();
        let refused = |e: DatumRefused| BackendError::Invalid(e.to_string());
        let line = match crate::backend::Solidcore.edge_line(record, edge) {
            Ok(line) => Some(line),
            Err(DatumRefused::Refused(DatumRefusal::NotStraight { .. })) => None,
            Err(e) => return Some(Err(refused(e))),
        };
        let circle = match crate::backend::Solidcore.edge_circle(record, edge) {
            Ok(circle) => Some(circle),
            Err(DatumRefused::Refused(DatumRefusal::NotCircular { .. })) => None,
            Err(e) => return Some(Err(refused(e))),
        };
        Some(Ok(solidcraft_kernel_api::EdgeDatum { line, circle }))
    }

    fn region_contacts(&self) -> Option<Result<Vec<solidcore_record::brep::part::RegionContact>, BackendError>> {
        // solidcore's contacts of its own body's lumps.
        Some(self.body.region_contacts().map_err(BackendError::from))
    }

    fn parts(&self, groups: &[Vec<usize>]) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        // solidcore's parts of its own body, each held by the loopback (history over it).
        Some(self.body.parts(groups).map(|parts| parts.into_iter().map(LoopbackKernel::hold_made).collect()).map_err(BackendError::from))
    }

    fn fire_rays(&self, rays: &[([f64; 3], [f64; 3])]) -> Option<Vec<Result<Option<solidcraft_kernel_api::HeldRayPick>, BackendError>>> {
        // solidcore's rays at its own body; ids are its record's indices.
        let v = |a: [f64; 3]| solidcore_record::Vec3::new(a[0], a[1], a[2]);
        let rays: Vec<(solidcore_record::Vec3, solidcore_record::Vec3)> = rays.iter().map(|&(o, d)| (v(o), v(d))).collect();
        let id = |i: usize| i as u64;
        Some(
            self.body
                .fire_rays(&rays)
                .into_iter()
                .map(|hit| {
                    hit.map(|hit| {
                        hit.map(|h| solidcraft_kernel_api::HeldRayPick {
                            face: id(h.face),
                            edge: h.edge.map(id),
                            vertex: h.vertex.map(id),
                            point: [h.point.x, h.point.y, h.point.z],
                            normal: [h.normal.x, h.normal.y, h.normal.z],
                            depth: h.depth,
                        })
                    })
                    .map_err(BackendError::from)
                })
                .collect(),
        )
    }

    fn point_class(&self, point: [f64; 3]) -> Option<Result<solidcraft_kernel_api::body_values::PointClass, BackendError>> {
        // solidcore's classification of its own body: the same as the record's answer.
        Some(self.body.classify_point(solidcore_record::Vec3::new(point[0], point[1], point[2])).map_err(BackendError::from))
    }
}

/// An edge curve of the loopback's body: solidcore's, in the record's own parameter.
#[derive(Debug)]
struct LoopbackCurve(crate::EdgeCurve);

impl HeldCurve for LoopbackCurve {
    fn interval(&self) -> [f64; 2] {
        self.0.interval()
    }

    fn point(&self, t: f64) -> Option<[f64; 3]> {
        self.0.point(t).map(|p| [p.x, p.y, p.z])
    }

    fn tangent(&self, t: f64) -> Option<[f64; 3]> {
        self.0.tangent(t).map(|p| [p.x, p.y, p.z])
    }

    fn kind(&self) -> solidcraft_kernel_api::HeldCurveKind {
        self.0.kind().to_held()
    }

    fn exact(&self) -> Option<solidcraft_kernel_api::EdgeExact> {
        self.0.exact()
    }
}

/// solidcore's display mesh as a held body's: the same triangles, edges and edge kinds.
fn held_mesh(m: solidcraft_geom::Mesh) -> HeldMesh {
    // Copied as solidcore gave it: no geometry is worked out here.
    let solidcraft_geom::Mesh { positions, normals, triangles, tri_face, edges, edge_faces, seams, smooth_edges, sharp_edges, .. } = m;
    let p = |v: solidcore_record::Vec3| [v.x, v.y, v.z];
    // Its ids are its record's indices (its topology is its record's), so its edges are listed
    // by them.
    let edge_ids = (0u64..).take(edges.len()).collect();
    HeldMesh {
        positions: positions.into_iter().map(p).collect(),
        normals: normals.into_iter().map(p).collect(),
        triangles,
        tri_face: tri_face.into_iter().map(u64::from).collect(),
        edges: edges.into_iter().map(|e| e.into_iter().map(p).collect()).collect(),
        edge_faces: edge_faces.into_iter().map(|fs| fs.into_iter().map(u64::from).collect()).collect(),
        edge_ids,
        seams,
        smooth: smooth_edges,
        sharp: sharp_edges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::Vec3;

    fn boxed() -> Body {
        crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap()
    }

    /// An import is taken only when it maps the record one to one: one id per face and edge, none
    /// twice, each one its body's topology has. Anything else is refused, never matched by guessing.
    #[test]
    fn an_import_that_does_not_map_the_record_one_to_one_is_refused() {
        use solidcraft_kernel_api::HeldKernel;
        let solid = boxed();
        let exported = Exported { record: solid.record().clone(), history: None };
        let good = LoopbackKernel.import(&exported).unwrap().unwrap();
        assert!(crate::held::Exchanged::of(good.clone(), solid.record()).is_ok());
        let mut short = good.clone();
        short.faces.pop();
        let mut twice = good.clone();
        twice.faces[1] = twice.faces[0];
        let mut unknown = good.clone();
        unknown.edges[0] = 999;
        for (what, bad) in [("a face left out", short), ("a face id twice", twice), ("an edge id its topology lacks", unknown)] {
            let e = crate::held::Exchanged::of(bad, solid.record()).expect_err(what);
            assert!(matches!(e, crate::KernelError::Invalid(_)), "{what}: {e}");
        }
    }

    #[test]
    fn a_held_body_is_drawn_counted_and_picked_as_solidcore_draws_it_with_no_record() {
        let solid = boxed();
        let held = hold(solid.clone());
        assert!(held.held_body().is_some_and(|h| h.backend() == BackendId(NAME)));
        let t = crate::display_tolerance(solid.size());
        let (a, b) = (solid.mesh(&t).unwrap(), held.mesh(&t).unwrap());
        assert_eq!(a.positions, b.positions);
        assert_eq!(a.triangles, b.triangles);
        assert_eq!(a.tri_face, b.tri_face);
        assert_eq!(a.edge_faces, b.edge_faces);
        assert_eq!(
            (a.seams.clone(), a.smooth_edges.clone(), a.sharp_edges.clone()),
            (b.seams.clone(), b.smooth_edges.clone(), b.sharp_edges.clone())
        );
        assert_eq!((held.face_count(), held.edge_count()), (6, 12));
        assert_eq!(held.size().to_bits(), solid.size().to_bits(), "the same size, so the same tolerances");
        let planar = held.held_body().and_then(|h| h.planar_edges_tolerance()).unwrap().unwrap();
        assert_eq!(planar.to_bits(), solid.planar_edges_tolerance().to_bits(), "the adapter answers its own tolerance");
        assert_eq!(
            held.raycast_face(Vec3::new(5.0, 5.0, 100.0), Vec3::new(0.0, 0.0, -1.0)),
            solid.raycast_face(Vec3::new(5.0, 5.0, 100.0), Vec3::new(0.0, 0.0, -1.0))
        );
        assert!(!held.is_surface());
        let given = held.held_body().and_then(|h| h.topology()).unwrap().unwrap();
        assert_eq!(crate::topology::canonical(&given).unwrap().0, crate::topology::record_topology(solid.record()));
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// Which edges of a held body join smoothly is the loopback's exact answer
    /// ([`HeldBody::edges_within`]), the same as solidcore's on its own body: a rounded box's
    /// round meets its faces smoothly, its other edges are creases.
    #[test]
    fn a_held_bodys_smooth_joins_are_its_kernels() {
        let rounded = crate::fillet(&boxed(), &[Vec3::new(5.0, 0.0, 30.0)], 2.0).unwrap();
        let held = hold(rounded.clone());
        let edges: Vec<usize> = (0..rounded.edge_count()).collect();
        let want = crate::blend::smooth_joins(&rounded, &edges).unwrap();
        assert!(want.iter().any(|s| *s) && want.iter().any(|s| !*s), "{want:?}");
        assert_eq!(held.held_edges_within(&edges, crate::smooth_edges::ANGLE).map(|g| g.len()), Some(edges.len()), "the loopback answers");
        assert_eq!(crate::blend::smooth_joins(&held, &edges).unwrap(), want);
    }

    /// A held body's tangent chain is the loopback's walk ([`HeldBody::edge_chain`]), the
    /// same chain, points and closing as solidcore's on its own body, and no record of it is
    /// made: a box with its four vertical edges rounded, its top outline picked at one edge.
    #[test]
    fn a_held_bodys_tangent_chain_is_its_kernels_with_no_record() {
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let corners = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0), Vec3::new(40.0, 30.0, 10.0), Vec3::new(0.0, 30.0, 10.0)];
        let rounded = crate::fillet(&block, &corners, 5.0).unwrap();
        let pick = [Vec3::new(20.0, 30.0, 20.0)];
        let (want_edges, want_points) =
            (crate::blend::tangent_chain_edges(&rounded, &pick).unwrap(), crate::blend::tangent_chain(&rounded, &pick).unwrap());
        assert_eq!(want_edges.len(), 8, "the top outline: {want_edges:?}");
        let held = hold(rounded.clone());
        assert_eq!(crate::blend::tangent_chain_edges(&held, &pick).unwrap(), want_edges);
        assert_eq!(crate::blend::tangent_chain(&held, &pick).unwrap(), want_points);
        assert!(crate::blend::tangent_chain_closes(&held, pick[0]).unwrap());
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    #[test]
    fn a_held_body_operates_as_its_record_once_read() {
        let solid = boxed();
        let held = hold(solid.clone());
        assert_eq!(held.record(), solid.record());
        let tool = crate::box_solid(Vec3::new(5.0, 5.0, 5.0), Vec3::new(15.0, 15.0, 15.0)).unwrap();
        let a = crate::boolean(&solid, &tool, crate::BoolOp::Union).unwrap().unwrap();
        let b = crate::boolean(&held, &tool, crate::BoolOp::Union).unwrap().unwrap();
        assert_eq!(a.record(), b.record());
        assert!(held.held_record_reads().is_some_and(|(made, _)| made));
    }

    /// An edge is projected onto a sketch plane from the exact curve, vertices and tolerance
    /// its kernel gives, as solidcore projects it from the record: the same sketch geometry, in
    /// planes it lies in, is parallel to, and is seen edge on or at a slant from. An edge of a
    /// cylinder is read along the cylinder's axis by that face, from the cylinder its kernel
    /// gives, whichever way the axis runs (a hole along z, and one along x where the frame's
    /// first guess is the axis itself). A straight edge reads as the same line. No edge reads
    /// the record.
    #[test]
    fn a_held_edge_projects_as_solidcore_projects_it() {
        let ball = crate::sphere(Vec3::new(1.0, 2.0, 3.0), 4.0).unwrap();
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let across = crate::cylinder(Vec3::new(-1.0, 12.0, 20.0), Vec3::new(1.0, 0.0, 0.0), 2.5, 20.0).unwrap();
        let cross_drilled = crate::boolean(&drilled, &across, crate::BoolOp::Cut).unwrap().unwrap();
        let slant = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 2.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.6, 0.8) };
        let planes = [solidcore_record::Plane::XY, solidcore_record::Plane::XZ, solidcore_record::Plane::YZ, slant];
        for (what, solid) in [("box", boxed()), ("ball", ball), ("drilled box", drilled), ("cross-drilled box", cross_drilled)] {
            let held = hold(solid.clone());
            for e in 0..=solid.edge_count() {
                assert_eq!(held.edge_exact(e), solid.edge_exact(e), "{what}: edge {e}");
                assert_eq!(held.edge_line(e), solid.edge_line(e), "{what}: edge {e}");
                for plane in &planes {
                    let project = |b: &Body| b.projected_edge(plane, e, 1000, 1e6);
                    assert_eq!(project(&held), project(&solid), "{what}: edge {e} in {plane:?}");
                    assert_eq!(held.cylinder_edge_projection(plane, e), solid.cylinder_edge_projection(plane, e), "{what}: edge {e}");
                    assert_eq!(held.end_tangent_circle_projection(plane, e), solid.end_tangent_circle_projection(plane, e), "{what}: edge {e}");
                }
            }
            for plane in &planes {
                let all: Vec<usize> = (0..solid.edge_count()).collect();
                assert_eq!(held.planar_edges(plane, &all), solid.planar_edges(plane, &all), "{what}");
            }
            assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
        }
        // A variable round's end arcs, held as splines, read face on as the circles their ends and
        // end directions give, held as solid alike (3 to 2.9 along the box's 10 mm top front edge:
        // each end keeps within 0.0858 r 0.01^2, under 3e-5, of its ball's circle).
        let round = crate::fillet_variable(&boxed(), Vec3::new(5.0, 0.0, 30.0), Vec3::new(0.0, 0.0, 30.0), 3.0, 2.9).unwrap();
        let held = hold(round.clone());
        let side = solidcore_record::Plane::YZ;
        let read: Vec<_> = (0..round.edge_count())
            .filter_map(|e| {
                let circle = round.end_tangent_circle_projection(&side, e);
                assert_eq!(held.end_tangent_circle_projection(&side, e), circle, "variable round: edge {e}");
                circle
            })
            .collect();
        assert_eq!(read.len(), 2, "both ends of the round read as circles face on: {read:?}");
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "variable round: {:?}", crate::record_reads().sites);
    }

    /// A face's exact surface comes from its kernel, as solidcore reads it from the record, and
    /// compares the same: no face reads the record.
    #[test]
    fn a_held_face_gives_its_exact_surface_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        for (what, solid) in [("box", boxed()), ("drilled box", drilled)] {
            let held = hold(solid.clone());
            for f in 0..=solid.face_count() {
                assert_eq!(held.face_exact(f), solid.face_exact(f), "{what}: face {f}");
            }
            let all = |b: &Body| (0..b.face_count()).filter_map(|f| b.face_exact(f)).collect::<Vec<_>>();
            for (a, b) in all(&held).iter().zip(&all(&solid)) {
                assert!(crate::same_exact_surface(a, b, 1e-9), "{what}");
            }
            assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
        }
    }

    /// A face's box on its surface's parameters comes from its kernel: the record's, unchanged, with
    /// no record made.
    #[test]
    fn a_held_face_gives_its_parameter_box_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let round = crate::fillet_variable(&boxed(), Vec3::new(5.0, 0.0, 30.0), Vec3::new(0.0, 0.0, 30.0), 3.0, 2.9).unwrap();
        for (what, solid) in [("box", boxed()), ("drilled box", drilled), ("variable round", round)] {
            let held = hold(solid.clone());
            for f in 0..=solid.face_count() {
                let domain = solid.face_domain(f);
                assert_eq!(held.face_domain(f), domain, "{what}: face {f}");
                assert_eq!(domain, solid.record().faces.get(f).map(|f| f.domain), "{what}: face {f}");
                assert!(domain.is_none_or(|d| d.iter().all(|[a, b]| a < b)), "{what}: face {f}: {domain:?}");
            }
            assert_eq!(held.face_domain(solid.face_count()), None, "{what}");
            assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
        }
    }

    /// The evaluation cache weighs a held body by the topology its kernel gives and the bytes its
    /// kernel keeps for its geometry, with no record made. The loopback keeps solidcore's body of
    /// the record it was handed, so the held body costs what solidcore's own body of that record
    /// costs (#19629), splines included. Its record is a copy, which holds no spare room in its
    /// lists ([`solidcore_record::brep::Brep::heap_bytes`] counts a list by its capacity), so it
    /// is weighed against solidcore's body of a copy too.
    #[test]
    fn a_held_body_is_weighed_by_its_topology_and_geometry_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        // A variable round's face is a spline: charged its knots and control points, held or not.
        let round = crate::fillet_variable(&boxed(), Vec3::new(5.0, 0.0, 30.0), Vec3::new(0.0, 0.0, 30.0), 3.0, 2.9).unwrap();
        assert!(round.record().faces.iter().any(|f| matches!(
            f.nurbs.as_deref().unwrap_or(&f.surface),
            solidcore_record::brep::Surface::Spline { .. } | solidcore_record::brep::Surface::RationalSpline { .. }
        )));
        for (what, solid) in [("drilled box", drilled), ("variable round", round)] {
            let held = hold(solid.clone());
            let copy = Body::from_record_unheld(solid.record().clone()).unwrap();
            assert_eq!(held.retained_bytes(), copy.retained_bytes(), "{what}");
            assert!(held.retained_bytes() <= solid.retained_bytes(), "{what}");
            assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
        }
    }

    /// A held body's volume, area and centre are the loopback's answer ([`HeldBody::mass`]):
    /// solidcore's integration of its own body, to the bit, for a drilled box.
    #[test]
    fn a_held_bodys_mass_is_solidcores_integration() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let want = crate::measure::measure_mass(&drilled).unwrap();
        let held = hold(drilled);
        let given = held.held_body().and_then(|h| h.mass()).unwrap().unwrap();
        assert_eq!(given.volume.to_bits(), want.volume.to_bits());
        assert_eq!(given.area.to_bits(), want.area.to_bits());
        assert_eq!(given.centroid.map(f64::to_bits), [want.centroid.x, want.centroid.y, want.centroid.z].map(f64::to_bits));
    }

    /// Two faces of a held body on one plane are joined by its kernel ([`HeldBody::merge_faces`]),
    /// as solidcore joins them on its own body: a box with one side split in two, joined back to
    /// the box's six faces, with a history over the split box.
    #[test]
    fn a_held_bodys_faces_on_one_plane_are_joined_by_its_kernel() {
        use solidcraft_geom::prelude::*;
        let block = boxed();
        let on_side = |b: &Body, f: usize| b.planar_face(f).is_some_and(|p| p.normal().dot(Vec3::X) > 0.999);
        let side = (0..block.face_count()).find(|&f| on_side(&block, f)).unwrap();
        let across = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 15.0), ..solidcore_record::Plane::XY };
        let split = crate::split_faces(&block, &[side], &crate::SplitTool::Plane(across)).unwrap();
        assert_eq!(split.face_count(), 7);
        let topology = split.topology();
        let seam: Vec<usize> = (0..split.edge_count())
            .filter(|&e| {
                let faces: Vec<u32> = topology.edge_uses(e).into_iter().flatten().map(|u| u.face).collect();
                faces.len() == 2 && faces.iter().all(|&f| on_side(&split, f as usize))
            })
            .collect();
        assert_eq!(seam.len(), 1, "the split line");
        let (want, _) = crate::body::planar_regularize::merge_edges(&split, &seam).unwrap().expect("solidcore joins them");
        let held = hold(split);
        let made = held.held_body().unwrap().merge_faces(&[seam[0] as u64]).unwrap().unwrap().expect("the loopback joins them");
        let joined = Body::held(made);
        assert_eq!(joined.face_count(), 6);
        assert_eq!(joined.record(), want.record());
        assert!(matches!(joined.kernel_history(Some(&[&held])), Some(Ok(_))), "a history over the split box");
    }

    /// The face a point lies on, and the faces near it, are found on a held body by its kernel's
    /// distances ([`HeldBody::face_distances`]), as solidcore finds them on its own body, with no
    /// record made: a drilled box, at a corner, on its top, on the hole's wall and off the body.
    #[test]
    fn a_held_bodys_faces_at_a_point_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        for p in [Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 15.0, 30.0), Vec3::new(8.0, 5.0, 12.0), Vec3::new(50.0, 50.0, 50.0)] {
            assert_eq!(held.face_at_point(p).unwrap(), drilled.face_at_point(p).unwrap(), "{p:?}");
            assert_eq!(held.faces_within(p, 0.5).unwrap(), drilled.faces_within(p, 0.5).unwrap(), "{p:?}");
            assert_eq!(held.face_within(p, 2.0).unwrap(), drilled.face_within(p, 2.0).unwrap(), "{p:?}");
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// The nearest point of a held body's faces or edges to a point is its kernel's
    /// ([`HeldBody::closest_to_point`]), the same as solidcore's on its own body, with no record
    /// made: a drilled box's hole wall and one of its edges, from inside the hole and outside.
    #[test]
    fn a_held_bodys_nearest_point_is_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let wall = (0..drilled.face_count()).find(|&f| drilled.planar_face(f).is_none()).unwrap();
        let held = hold(drilled.clone());
        for p in [Vec3::new(5.0, 5.0, 12.0), Vec3::new(-4.0, 5.0, 12.0), Vec3::new(12.0, 25.0, 35.0)] {
            for to in [crate::Members::Faces(&[wall]), crate::Members::Edges(&[0, 3])] {
                let want = crate::distance::point_closest(p, &drilled, to).unwrap().unwrap();
                let given = crate::distance::point_closest(p, &held, to).unwrap().unwrap();
                assert_eq!((given.to, given.distance.to_bits()), (want.to, want.distance.to_bits()), "{p:?}");
            }
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// Whether two held bodies overlap is their kernel's certified answer
    /// ([`HeldBody::interiors_disjoint`]), the same as solidcore's on its own bodies, with no
    /// record made: a box against a block overlapping it, one touching it flush, and one apart.
    #[test]
    fn held_bodies_overlap_as_their_kernel_says_with_no_record() {
        let block = |x: f64| crate::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 5.0, 5.0, 5.0)).unwrap();
        let solid = boxed();
        let held = hold(solid.clone());
        for (what, other) in [("overlapping", block(8.0)), ("flush", block(10.0)), ("apart", block(20.0))] {
            let want = crate::distance::interiors_disjoint(&solid, &other);
            assert!(want.is_some(), "{what}: solidcore decides");
            let held_other = hold(other);
            assert_eq!(crate::distance::interiors_disjoint(&held, &held_other), want, "{what}");
            assert_eq!(held_other.held_record_reads(), Some((false, 0)), "{what}: {:?}", crate::record_reads().sites);
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    #[test]
    fn body_contact_between_held_boxes_uses_their_kernel() {
        let held = hold(boxed());
        for (x, expected) in [(9.9, true), (10.001, true), (10.01, false)] {
            let other = crate::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 5.0, 5.0, 5.0)).unwrap();
            let other = hold(other);
            assert_eq!(held.meets(&other).unwrap(), expected, "other starts at x={x}");
            assert_eq!(other.held_record_reads(), Some((false, 0)));
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)));
    }

    #[test]
    fn body_contact_between_held_boxes_keeps_an_undecided_verdict() {
        // The 7 mm diagonal gives the same contact reach as the 0.0014 mm gap.
        let size = Vec3::new(2.0, 3.0, 6.0);
        let corner = Vec3::new(2.0014, 0.0, 0.0);
        let target = hold(crate::box_solid(Vec3::ZERO, size).unwrap());
        let tool = hold(crate::box_solid(corner, corner + size).unwrap());

        let contact = target.meets(&tool);
        assert!(matches!(contact, Err(crate::KernelError::ContactUndecided(_))), "{contact:?}");
        assert_eq!(target.held_record_reads(), Some((false, 0)));
        assert_eq!(tool.held_record_reads(), Some((false, 0)));
    }

    /// A held body mirrored or scaled is its kernel's ([`HeldBody::transformed`]): the same record
    /// as solidcore's transform of its own body, with a history over the held body that checks.
    /// A drilled box mirrored across x = 0 and scaled by 2 along z.
    #[test]
    fn a_held_body_mirrored_or_scaled_is_its_kernels() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let stretch = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        for (what, m) in [("mirror", mirror), ("stretch", stretch)] {
            let want = crate::ops::transform_matrix(&drilled, m).unwrap();
            let held = hold(drilled.clone());
            let made = held.held_body().unwrap().transformed(m).unwrap().unwrap();
            let given = crate::adopt::made_of(made, &[&held]).unwrap();
            assert_eq!(given.record(), want.record(), "{what}");
            assert_eq!(given.history(), want.history(), "{what}: the same history over the body");
        }
    }

    /// #32339: a body adopted from a held kernel's result keeps the lines the body it was made from
    /// was split along on purpose, as solidcore's own operations keep them.
    #[test]
    fn a_body_adopted_from_a_held_result_keeps_the_split_lines_of_its_source() {
        let line = vec![Vec3::new(0.0, 0.0, 15.0), Vec3::new(10.0, 0.0, 15.0)];
        let split = boxed().with_split_lines(Some(Arc::new(vec![line.clone()])));
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let held = hold(boxed());
        let made = held.held_body().unwrap().transformed(identity).unwrap().unwrap();
        let from_one = crate::adopt::made_from(made.clone(), &split).unwrap();
        assert_eq!(from_one.split_keep(), &[line.clone()][..], "made_from");
        let from_many = crate::adopt::made_of(made, &[&split]).unwrap();
        assert_eq!(from_many.split_keep(), &[line][..], "made_of");
    }

    /// A held body's face areas are its kernel's integration ([`HeldBody::face_area`]), the same
    /// as solidcore's on its own body, with no record made: every face of a drilled box.
    #[test]
    fn a_held_bodys_face_areas_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        for f in 0..drilled.face_count() {
            let want = crate::topo::own_face_area(&drilled, f, 1e-2).unwrap();
            assert_eq!(held.held_face_area(f, 1e-2).flatten().map(f64::to_bits), Some(want.to_bits()), "face {f}");
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// What List Faces reads ([`Body::face_area`]) of a held body is its kernel's integration, the
    /// same as solidcore's on its own body, with no record made; past the faces it is none.
    #[test]
    fn list_faces_areas_of_a_held_body_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        for f in 0..drilled.face_count() {
            let want = drilled.face_area(f).unwrap().unwrap();
            assert_eq!(held.face_area(f).unwrap().map(f64::to_bits), Some(want.to_bits()), "face {f}");
        }
        assert_eq!(held.face_area(drilled.face_count()).unwrap(), None);
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// The plane a sketch on a held body's face lies in is its kernel's answer
    /// ([`HeldBody::sketch_plane`]), the same as solidcore's on its own body, with no record made:
    /// every face of a box with a rounded edge (planes and the round, not flat).
    #[test]
    fn a_held_bodys_sketch_planes_are_its_kernels_with_no_record() {
        let rounded = crate::fillet(&boxed(), &[Vec3::new(5.0, 0.0, 30.0)], 2.0).unwrap();
        let held = hold(rounded.clone());
        let mut flat = 0;
        for f in 0..rounded.face_count() {
            let want = rounded.sketch_plane_of_face(f);
            flat += usize::from(matches!(want, crate::body::SketchPlane::Flat(_)));
            assert_eq!(held.sketch_plane_of_face(f), want, "face {f}");
        }
        assert_eq!(flat, rounded.face_count() - 1, "every face but the round");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// A held body's faces met by a line and its faces square to a direction are its kernel's
    /// answers ([`HeldBody::face_line_hit`], [`HeldBody::face_square_level`]), the same as
    /// solidcore's on its own body, with no record made: every face of a drilled box, met by
    /// lines through the hole's axis and off it, along each axis, and its levels along each axis.
    #[test]
    fn a_held_bodys_line_meetings_and_square_levels_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let (mut hits, mut square) = (0, 0);
        for f in 0..drilled.face_count() {
            for through in [Vec3::new(5.0, 5.0, 3.0), Vec3::new(1.5, 2.5, 3.5), Vec3::new(7.0, 5.0, 10.0)] {
                for d in axes {
                    let want = drilled.face_line_hit(f, through, d).unwrap();
                    hits += usize::from(want.is_some());
                    let bits = |p: Option<Vec3>| p.map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
                    assert_eq!(bits(held.face_line_hit(f, through, d).unwrap()), bits(want), "face {f} through {through:?} along {d:?}");
                }
            }
            for d in axes {
                let want = drilled.face_square_level(f, d, Vec3::new(1.0, 2.0, 3.0)).unwrap();
                square += usize::from(want.is_some());
                assert_eq!(held.face_square_level(f, d, Vec3::new(1.0, 2.0, 3.0)).unwrap(), want, "face {f} along {d:?}");
            }
        }
        assert!(hits > 0 && square > 0, "some lines meet faces ({hits}) and some faces are square ({square})");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// The seams a continuity check is asked about, picked on a held body, are the ones solidcore
    /// picks on its own ([`crate::continuity::pick_edges`]), found from the body's topology and
    /// its kernel's edge curves, with no record made: every seam, points on a straight and a
    /// round edge, an index, and a point near no edge.
    #[test]
    fn a_held_bodys_continuity_picks_are_solidcores_with_no_record() {
        use crate::continuity::{EdgePick, pick_edges};
        let rounded = crate::fillet(&boxed(), &[Vec3::new(5.0, 0.0, 30.0)], 2.0).unwrap();
        let held = hold(rounded.clone());
        let picks = [
            vec![],
            vec![EdgePick::Point(Vec3::new(0.0, 10.0, 0.0)), EdgePick::Point(Vec3::new(5.0, 0.0, 28.0))],
            vec![EdgePick::Index(3), EdgePick::Point(Vec3::new(10.0, 20.0, 15.0))],
        ];
        for pick in &picks {
            assert_eq!(pick_edges(&held, pick).unwrap(), pick_edges(&rounded, pick).unwrap(), "{pick:?}");
        }
        let far = [EdgePick::Point(Vec3::new(500.0, 500.0, 500.0))];
        assert_eq!(pick_edges(&held, &far).unwrap_err().to_string(), pick_edges(&rounded, &far).unwrap_err().to_string());
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// Which side of a held body a point lies on (one point or many at once), and where a point
    /// lies on one of its faces, are its kernel's answers ([`HeldBody::point_class`],
    /// [`HeldBody::point_classes`], [`HeldBody::point_on_face`],
    /// [`HeldBody::point_within_face_outline`]), the same as solidcore's on its own body, with no
    /// record made: points inside, outside, in the hole and on the faces of a drilled box.
    #[test]
    fn a_held_bodys_point_classes_and_face_points_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        let points = [
            Vec3::new(1.0, 15.0, 15.0),
            Vec3::new(5.0, 5.0, 15.0),
            Vec3::new(-1.0, 5.0, 5.0),
            Vec3::new(0.0, 15.0, 15.0),
            Vec3::new(8.0, 5.0, 15.0),
            Vec3::new(10.0, 20.0, 30.0),
        ];
        let mut kinds = std::collections::BTreeSet::new();
        for p in points {
            let want = drilled.classify_point(p).unwrap();
            kinds.insert(format!("{want:?}"));
            assert_eq!(held.classify_point(p).unwrap(), want, "{p:?}");
        }
        assert_eq!(kinds.len(), 3, "inside, outside and on the boundary: {kinds:?}");
        // All of them at once ([`HeldBody::point_classes`]): solidcore's batch, in order.
        assert_eq!(held.classify_points(&points).unwrap(), drilled.classify_points(&points).unwrap());
        // On a face, near one, over the hole's mouth: every face's answers are solidcore's.
        let bits = |p: Option<Vec3>| p.map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
        let (mut on, mut within) = (0, 0);
        for f in 0..drilled.face_count() {
            for p in [
                Vec3::new(0.0, 15.0, 15.0),
                Vec3::new(5.0, 5.0, 30.0),
                Vec3::new(8.0, 5.0, 15.0),
                Vec3::new(10.0, 1.0, 1e-7),
                Vec3::new(4.0, 4.0, 0.0),
            ] {
                let want = drilled.point_lies_on_face(f, p, 1e-6).unwrap();
                on += usize::from(want.is_some());
                assert_eq!(bits(held.point_lies_on_face(f, p, 1e-6).unwrap()), bits(want), "on face {f}: {p:?}");
                let want = drilled.point_within_face_outline(f, p, 1e-6).unwrap();
                within += usize::from(want.is_some());
                assert_eq!(bits(held.point_within_face_outline(f, p, 1e-6).unwrap()), bits(want), "within face {f}: {p:?}");
            }
        }
        assert!(on > 0 && within > on, "points on faces ({on}), and over the hole's mouth within its face's outline ({within})");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// Whether a hole's run-on column is clear of every face of a held body is its kernel's proof
    /// ([`HeldBody::faces_clear_of_run_on`]), the same as solidcore's on its own body, with no
    /// record made: a column standing on the box's top is clear, one rising through it is not.
    #[test]
    fn a_held_bodys_run_on_clearance_is_its_kernels_with_no_record() {
        let solid = boxed();
        let held = hold(solid.clone());
        let up = Vec3::new(0.0, 0.0, 1.0);
        let column =
            |o: Vec3, top: f64| solidcraft_geom::Aabb3 { min: Vec3::new(o.x - 2.5, o.y - 2.5, o.z), max: Vec3::new(o.x + 2.5, o.y + 2.5, o.z + top) };
        let cases = [(Vec3::new(5.0, 10.0, 30.0), 20.0, true), (Vec3::new(5.0, 10.0, 10.0), 30.0, false)];
        for (o, top, clear) in cases {
            let want = solid.faces_clear_above_plane_in_box(o, up, 2.0, top, column(o, top), 0.5, 1e-6);
            assert_eq!(want, clear, "solidcore at {o:?}");
            assert_eq!(held.faces_clear_above_plane_in_box(o, up, 2.0, top, column(o, top), 0.5, 1e-6), want, "{o:?}");
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// A held body's face normals are its kernel's ([`HeldBody::face_normal_at`]), the same as
    /// solidcore's on its own body, a refusal too, with no record made: every face of a drilled
    /// box and of a ball at points on and off them (a pole, the ball's centre).
    #[test]
    fn a_held_bodys_face_normals_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let ball = crate::sphere(Vec3::new(30.0, 0.0, 0.0), 4.0).unwrap();
        let bits = |n: Option<Vec3>| n.map(|n| [n.x.to_bits(), n.y.to_bits(), n.z.to_bits()]);
        let (mut normals, mut refused) = (0, 0);
        for (body, points) in [
            (&drilled, vec![Vec3::new(0.0, 15.0, 15.0), Vec3::new(8.0, 5.0, 15.0), Vec3::new(5.0, 5.0, 30.0), Vec3::new(4.0, 4.0, 0.0)]),
            (&ball, vec![Vec3::new(30.0, 0.0, 4.0), Vec3::new(34.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)]),
        ] {
            let held = hold(body.clone());
            for f in 0..body.face_count() {
                for &p in &points {
                    match (body.face_normal_at(f, p), held.face_normal_at(f, p)) {
                        (Ok(want), Ok(got)) => {
                            normals += usize::from(want.is_some());
                            assert_eq!(bits(got), bits(want), "face {f} at {p:?}");
                        }
                        (Err(want), Err(got)) => {
                            refused += 1;
                            assert_eq!(got.to_string(), want.to_string(), "face {f} at {p:?}");
                        }
                        (want, got) => panic!("face {f} at {p:?}: solidcore {want:?}, held {got:?}"),
                    }
                }
            }
            assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
        }
        assert!(normals > 0, "normals found ({normals}; {refused} refused alike)");
    }

    /// Which sides of a plane through a point enter a held body's material is its kernel's answer
    /// ([`HeldBody::material_sides_at`]), the same as solidcore's on its own body, with no record
    /// made: on the faces of a drilled box, in it, outside it and at the hole's wall.
    #[test]
    fn a_held_bodys_material_sides_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        let mut seen = std::collections::BTreeSet::new();
        for p in
            [Vec3::new(5.0, 15.0, 30.0), Vec3::new(5.0, 15.0, 0.0), Vec3::new(1.0, 15.0, 15.0), Vec3::new(-5.0, 0.0, 0.0), Vec3::new(8.0, 5.0, 15.0)]
        {
            for n in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)] {
                let want = drilled.material_sides_at(p, n).unwrap();
                seen.insert((want.negative, want.positive));
                assert_eq!(held.material_sides_at(p, n).unwrap(), want, "{p:?} along {n:?}");
            }
        }
        assert!(seen.len() >= 3, "material on neither, one and both sides: {seen:?}");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// The face nearest a point on a held body, and how far, is found from its kernel's face
    /// distances ([`HeldBody::face_distances`]), the same as solidcore's on its own body, with no
    /// record made: points on, near and away from the faces of a drilled box.
    #[test]
    fn a_held_bodys_face_at_a_point_is_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        let mut found = 0;
        for p in [
            Vec3::new(0.0, 15.0, 15.0),
            Vec3::new(8.0, 5.0, 15.0),
            Vec3::new(10.0, 20.0, 30.0),
            Vec3::new(5.0, 15.0, 30.01),
            Vec3::new(50.0, 50.0, 50.0),
        ] {
            for tol in [1e-3, 0.05] {
                let want = drilled.face_and_dist_at(p, tol);
                found += usize::from(want.is_some());
                assert_eq!(held.face_and_dist_at(p, tol).map(|(d, f)| (d.to_bits(), f)), want.map(|(d, f)| (d.to_bits(), f)), "{p:?} within {tol}");
            }
        }
        assert!(found > 0, "some faces found");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// Many points measured together on a held body (#28832 review) give the faces and
    /// distances [`Body::face_distances_near`] gives each point alone, and the face a point lies
    /// on or lies within reach of, as on solidcore's own body, with no record made: points on,
    /// near and away from the faces of a drilled box, more than one pass's worth.
    #[test]
    fn a_held_bodys_faces_at_many_points_are_each_points_own() {
        use cad_geom::det::DetMath;
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        let mut pts: Vec<Vec3> = (0..80)
            .map(|k: i32| {
                let (t, d) = (f64::from(k) / 80.0 * std::f64::consts::TAU, [0.0, 1e-9, 1e-4, 0.03, 0.5][k as usize % 5]);
                Vec3::new(5.0 + (3.0 + d) * t.det_cos(), 5.0 + (3.0 + d) * t.det_sin(), 30.0 * f64::from(k % 7) / 6.0)
            })
            .collect();
        pts.extend([Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0), Vec3::new(0.0, 15.0, 15.0), Vec3::new(5.0, 15.0, 30.01), Vec3::new(50.0, 50.0, 50.0)]);
        let tol = 0.05;
        let one: Vec<Vec<(usize, f64)>> = pts.iter().map(|p| held.face_distances_near(*p, tol).unwrap()).collect();
        assert_eq!(held.face_distances_near_each(&pts, tol, |near| near).unwrap(), one);
        let at: Vec<Option<usize>> = pts.iter().map(|p| held.face_at_point(*p).unwrap()).collect();
        let near: Vec<Option<(f64, usize)>> = pts.iter().map(|p| held.face_and_dist_at(*p, tol)).collect();
        assert_eq!(held.faces_at_points(&pts).unwrap(), at);
        assert_eq!(held.faces_and_dists_at(&pts, tol).unwrap(), near);
        assert_eq!(at, drilled.faces_at_points(&pts).unwrap());
        assert_eq!(near, drilled.faces_and_dists_at(&pts, tol).unwrap());
        let (on, within) = (at.iter().flatten().count(), near.iter().flatten().count());
        assert!(on > 20 && within > on && within < pts.len(), "{on} on a face, {within} within reach");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// Rays fired at a held body meet it where its kernel says ([`HeldBody::fire_rays`]), the same
    /// as solidcore's at its own body: the face, the edge or vertex passed through, the point,
    /// normal and depth, a miss and an invalid ray's error alike, with no record made.
    #[test]
    fn a_held_bodys_ray_picks_are_its_kernels_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        let down = Vec3::new(0.0, 0.0, -1.0);
        let rays = [
            (Vec3::new(1.0, 15.0, 40.0), down),
            (Vec3::new(5.0, 5.0, 40.0), down),
            (Vec3::new(10.0, 20.0, 40.0), down),
            (Vec3::new(5.0, 20.0, 40.0), down),
            (Vec3::new(-5.0, 5.0, 15.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
        ];
        let want = drilled.fire_rays(&rays);
        let got = held.fire_rays(&rays);
        assert_eq!(got.len(), want.len());
        let (mut hits, mut through) = (0, 0);
        for (i, (got, want)) in got.iter().zip(&want).enumerate() {
            match (got, want) {
                (Ok(got), Ok(want)) => {
                    hits += usize::from(want.is_some());
                    through += usize::from(want.is_some_and(|w| w.edge.is_some() || w.vertex.is_some()));
                    assert_eq!(got, want, "ray {i}");
                }
                (Err(got), Err(want)) => assert_eq!(got.to_string(), want.to_string(), "ray {i}"),
                _ => panic!("ray {i}: held {got:?}, solidcore {want:?}"),
            }
        }
        assert!(hits >= 3 && through >= 1, "faces met ({hits}), an edge or a vertex passed through ({through})");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// A held body of several lumps is cut into its lumps and parts by its kernel
    /// ([`HeldBody::parts`]), each the same as solidcore's cut of its own body: shape, history over
    /// the body and construction sources, with no record of the body made. A position that is not
    /// a lump is refused as solidcore refuses it.
    #[test]
    fn a_held_bodys_lumps_and_parts_are_its_kernels_with_no_record() {
        let v = Vec3::new;
        let rod = crate::cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let a = crate::box_solid(v(50.0, 0.0, 0.0), v(60.0, 10.0, 10.0)).unwrap().with_box_certificate(3).unwrap();
        let b = crate::box_solid(v(100.0, 0.0, 0.0), v(104.0, 4.0, 4.0)).unwrap().with_box_certificate(4).unwrap();
        let body = crate::ops::join_pieces(vec![drilled, a, b]).unwrap().unwrap();
        assert_eq!(body.material_region_count(), 3);
        assert!(body.face_sources().is_some_and(|s| s.iter().any(Option::is_some)), "the boxes' roles");
        let held = hold(body.clone());
        let groups = [vec![2, 0], vec![1]];
        let (got_lumps, got_parts) = (held.lumps().unwrap(), held.parts(&groups).unwrap());
        assert_eq!(held.region_contacts().unwrap(), body.region_contacts().unwrap(), "solidcore's contacts of the lumps");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
        let refused = held.parts(&[vec![3]]).expect_err("no lump 3");
        assert_eq!(refused.to_string(), body.parts(&[vec![3]]).expect_err("no lump 3").to_string());
        let (want_lumps, want_parts) = (body.lumps().unwrap(), body.parts(&groups).unwrap());
        assert_eq!((got_lumps.len(), got_parts.len()), (3, 2));
        for (what, got, want) in got_lumps.iter().chain(&got_parts).zip(want_lumps.iter().chain(&want_parts)).enumerate().map(|(i, (g, w))| (i, g, w))
        {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "piece {what}: the loopback holds it");
            assert_eq!(got.record(), want.record(), "piece {what}: solidcore's shape, to the bit");
            assert_eq!(got.history(), want.history(), "piece {what}: solidcore's history over the body");
            assert_eq!(got.face_sources(), want.face_sources(), "piece {what}: solidcore's construction sources");
            assert_eq!(got.regularization_protected, want.regularization_protected, "piece {what}");
        }
    }

    /// A held body's edge read as a datum by its kernel ([`HeldBody::edge_datum`]): the line of a
    /// straight edge and the circle of a round one, solidcore's to the bit, and neither where the
    /// edge is not one, with no record made.
    #[test]
    fn a_held_bodys_edge_datum_is_its_kernels_with_no_record() {
        use solidcraft_kernel_api::Datums as _;
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        let (mut lines, mut circles) = (0, 0);
        for e in 0..drilled.edge_count() {
            let got = held.held_edge_datum(e).unwrap();
            let line = crate::backend::Solidcore.edge_line(drilled.record(), e).ok();
            let circle = crate::backend::Solidcore.edge_circle(drilled.record(), e).ok();
            assert_eq!((got.line, got.circle), (line, circle), "edge {e}");
            lines += usize::from(line.is_some());
            circles += usize::from(circle.is_some());
        }
        assert!(lines > 0 && circles > 0, "straight and round edges ({lines}, {circles})");
        assert!(held.held_edge_datum(drilled.edge_count()).is_none(), "past the edges: the record answers");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// The model cache stores a held body in its kernel's own form, with no record made, and
    /// reads it back held by that kernel: the same record, colour and size. A body of a kernel
    /// the build does not have, or of another version of it, is not read (the design replays).
    #[test]
    fn a_held_body_is_stored_in_its_kernels_form_and_read_back_held() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap().with_color(Some([0.25, 0.5, 0.75]));
        let held = hold(drilled.clone());
        let bytes = crate::encode_native_body(&held).unwrap();
        assert!(bytes.starts_with(crate::native::HELD_MAGIC));
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        let back = crate::decode_native_body(&bytes).unwrap();
        assert_eq!(back.held_body().map(|b| b.backend()), Some(BackendId(NAME)));
        assert_eq!(back.record(), drilled.record());
        assert_eq!((back.color, back.size), (drilled.color, drilled.size));
        // A solidcore body's file is as it was.
        assert_eq!(
            crate::encode_native_body(&drilled).unwrap(),
            crate::encode_native_body(&crate::decode_native_body(&crate::encode_native_body(&drilled).unwrap()).unwrap()).unwrap()
        );
        // Retagged in place, the same length, so the header still reads.
        let retag = |from: &str, to: &str| {
            assert_eq!(from.len(), to.len());
            let at = bytes.windows(from.len()).position(|w| w == from.as_bytes()).unwrap();
            let mut b = bytes.clone();
            b.splice(at..at + from.len(), to.bytes());
            b
        };
        assert!(crate::decode_native_body(&retag(NAME, "loopbacc")).is_err(), "another kernel's body");
        assert!(crate::decode_native_body(&retag(VERSION, &VERSION.replace(')', "]"))).is_err(), "another version's body");
        assert!(crate::decode_native_body(&retag(VERSION, VERSION)).is_ok());
    }

    /// Saving and opening a design frame it by its bodies' boxes, read their edges and find the hole a
    /// point lies on: a held body answers each from its kernel (its tight box, its edges on the
    /// exact curves it gives, and the cylinder's boundary extent and side) as solidcore
    /// answers from the record, with no record made. Holes along z and along x (the axis turned
    /// to point the way solidcore's reading points it).
    #[test]
    fn a_held_body_is_framed_edged_and_probed_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let across = crate::cylinder(Vec3::new(11.0, 12.0, 20.0), Vec3::new(-1.0, 0.0, 0.0), 2.5, 12.0).unwrap();
        let cross_drilled = crate::boolean(&drilled, &across, crate::BoolOp::Cut).unwrap().unwrap();
        let ball = crate::sphere(Vec3::new(1.0, 2.0, 3.0), 4.0).unwrap();
        let probes = [Vec3::new(8.0, 5.0, 10.0), Vec3::new(5.0, 12.0, 17.5), Vec3::new(10.0, 10.0, 10.0), Vec3::new(5.0, 2.0, 3.0)];
        for (what, solid) in [("box", boxed()), ("ball", ball), ("drilled box", drilled), ("cross-drilled box", cross_drilled)] {
            // Held from a body of its own, so the solidcore body's kept box is not the held one's.
            let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
            let exact = solid.exact_bounds().unwrap();
            assert_eq!(held.outline_bounds(), exact, "{what}: a held body's box is its kernel's tight box");
            assert_eq!(held.exact_bounds().unwrap(), exact, "{what}");
            let tol = (solid.size() * 1e-3).max(1e-3);
            let points = |b: &Body| b.edges(tol).unwrap().into_iter().map(|e| (e.index, e.points, e.mid, e.length.to_bits())).collect::<Vec<_>>();
            assert_eq!(points(&held), points(&solid), "{what}");
            assert_eq!(held.edge_faces_and_points(), solid.edge_faces_and_points(), "{what}");
            for p in probes {
                assert_eq!(crate::cylinder_face_at(&held, p), crate::cylinder_face_at(&solid, p), "{what}: at {p:?}");
            }
            for face in 0..solid.face_count() {
                let expected = crate::cylinder_face(&solid, face);
                assert_eq!(expected.is_some(), matches!(crate::face_surface(&solid, face), Some(crate::FaceSurface::Cylinder { .. })));
                assert_eq!(crate::cylinder_face(&held, face), expected, "{what}: face {face}");
            }
            assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
        }
    }

    /// What naming and picking read of a body's edges: its seams, the pieces that are one edge to
    /// the user, the vertices inside one edge, the counts merged over seams, its edges as lines
    /// and its ray tolerance. A held body answers each from what its kernel gives (topology,
    /// faces' exact surfaces and sides, edges' exact curves, vertex points) as solidcore answers
    /// from the record, with no record made. A ball whose seam splits a slot's arc (#16122) and
    /// a box drilled through.
    #[test]
    fn a_held_body_gives_its_seams_and_whole_edges_with_no_record() {
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 12.5), 12.5).unwrap();
        let slot = crate::box_solid(Vec3::new(-5.0, -20.0, 15.0), Vec3::new(5.0, 20.0, 30.0)).unwrap();
        let slotted = crate::boolean(&ball, &slot, crate::BoolOp::Cut).unwrap().unwrap();
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        for (what, solid) in [("slotted ball", slotted), ("drilled box", drilled)] {
            let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
            let mesh = solidcraft_geom::Mesh::default();
            assert_eq!(crate::seam_flags(&held, &mesh), crate::seam_flags(&solid, &mesh), "{what}");
            for e in 0..solid.edge_count() {
                assert_eq!(crate::whole_edge(&held, e), crate::whole_edge(&solid, e), "{what}: edge {e}");
            }
            assert_eq!(crate::running_on_vertices(&held), crate::running_on_vertices(&solid), "{what}");
            assert_eq!(crate::merged_topology(&held).unwrap(), crate::merged_topology(&solid).unwrap(), "{what}");
            assert_eq!(held.ray_tolerance().to_bits(), solid.ray_tolerance().to_bits(), "{what}");
            let (lines, solid_lines) = (held.edge_lines(), solid.edge_lines());
            for p in [Vec3::new(8.0, 5.0, 10.0), Vec3::new(5.0, 7.0, 21.5), Vec3::new(0.0, 0.0, 0.0)] {
                assert_eq!(lines.nearest(p), solid_lines.nearest(p), "{what}: at {p:?}");
            }
            assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
        }
    }

    /// Exact face and edge queries of a held body (solidcore's
    /// [`solidcraft_kernel_api::Queries::query_of`]) read the loopback's own form, as solidcore's:
    /// the same faces at a point and the same edge points, with no record made.
    #[test]
    fn a_held_body_answers_exact_queries_on_its_own_form_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(Body::from_record_unheld(drilled.record().clone()).unwrap());
        use crate::backend::Solidcore;
        use solidcraft_kernel_api::Queries;
        let (q, solid) = (Solidcore.query_of(&held), Solidcore.query_of(&drilled));
        for p in [Vec3::new(8.0, 5.0, 10.0), Vec3::new(0.0, 10.0, 15.0), Vec3::new(10.0, 20.0, 30.0)] {
            assert_eq!(Solidcore.query_faces_at(&q, p, 1e-6), Solidcore.query_faces_at(&solid, p, 1e-6), "at {p:?}");
        }
        for e in 0..drilled.edge_count() {
            assert_eq!(Solidcore.query_edge_points(&q, e, 1e-3), Solidcore.query_edge_points(&solid, e, 1e-3), "edge {e}");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With the loopback registered, its booleans carry what solidcore's carry beside the shape,
    /// from the operands as the model holds them (the loopback runs them on its own forms, which
    /// know nothing the model set after): the planar roles of certified boxes through a join and
    /// a cut, and a body cut by a tool apart from it kept whole, its construction sources and all.
    /// A cut that takes nothing more though its tool meets the body is the kernel's result, to the
    /// bit, as solidcore's is.
    #[test]
    fn a_registered_kernels_booleans_carry_the_operands_roles() {
        let v = Vec3::new;
        // The boxes as the router makes them: solidcore's own, and with the loopback registered
        // the loopback's, adopted (crates/kernel's modelling.rs).
        let make = |box_solid: &dyn Fn(Vec3, Vec3) -> Body, boolean: &dyn Fn(&Body, &Body, crate::BoolOp) -> Body| {
            let a = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).with_box_certificate(1).unwrap();
            let b = box_solid(v(10.0, 5.0, 0.0), v(30.0, 15.0, 15.0)).with_box_certificate(2).unwrap();
            let far = box_solid(v(50.0, 0.0, 0.0), v(60.0, 10.0, 10.0));
            let flush = box_solid(v(5.0, 5.0, 10.0), v(5.0 + 2.2, 5.0 + 0.6, 10.0 + 0.4)).with_box_certificate(3).unwrap();
            let joined = boolean(&a, &b, crate::BoolOp::Union);
            let cut = boolean(&a, &b, crate::BoolOp::Cut);
            let apart = boolean(&a, &far, crate::BoolOp::Cut);
            let ribbed = boolean(&a, &flush, crate::BoolOp::Union);
            // Cut again by its own tool: nothing more goes, and the kernel's result is the
            // kernel's (its edges made again), not the body as it was.
            let again = boolean(&cut, &b, crate::BoolOp::Cut);
            [joined, cut, apart, ribbed, again]
        };
        let want = make(&|a, b| crate::box_solid(a, b).unwrap(), &|a, b, op| crate::boolean(a, b, op).unwrap().unwrap());
        let adopted = |a, b| {
            use solidcraft_kernel_api::HeldKernel;
            let p = solidcraft_kernel_api::Primitive::Box { a, b };
            crate::adopt::primitive(&p, LoopbackKernel.primitive(&p).unwrap().unwrap()).unwrap()
        };
        // The loopback's boolean as the router asks for it and adopts it.
        let joined = |a: &Body, b: &Body, op| {
            use solidcraft_kernel_api::HeldKernel;
            let made = || {
                let made = LoopbackKernel.boolean(a.held_body().unwrap(), b.held_body().unwrap(), op).unwrap().unwrap();
                crate::adopt::boolean(a, b, op, made)
            };
            crate::adopt::boolean_apart(a, b, op).unwrap_or_else(made).unwrap().unwrap()
        };
        let got = make(&adopted, &joined);
        for (what, got, want) in ["join", "cut", "cut apart", "join flush", "cut again"].into_iter().zip(&got).zip(&want).map(|((w, g), x)| (w, g, x))
        {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert_eq!(got.record(), want.record(), "{what}: solidcore's shape, to the bit");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: solidcore's construction sources");
            assert_eq!(got.regularization_protected, want.regularization_protected, "{what}");
            assert_eq!(got.split_keep(), want.split_keep(), "{what}");
        }
        assert!(want[0].face_sources().is_some_and(|s| s.iter().any(Option::is_some)), "the join keeps the boxes' roles");
        assert!(want[2].face_sources().is_some_and(|s| s.iter().all(Option::is_some)), "the body cut by a tool apart keeps its own");
    }

    /// A placed copy of a held part (an assembly's instance) is moved by its kernel and stays held:
    /// the same box, edges and faces as the part's record moved by solidcore, no record read of
    /// the part or the copy. Moved twice, it is the part moved by both motions.
    #[test]
    fn a_held_part_is_placed_by_its_kernel_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        // Columns: a quarter turn about z, then a shift.
        let turn = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [30.0, -4.0, 2.5, 1.0]];
        let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 100.0, 0.0, 1.0]];
        for (what, solid) in [("box", boxed()), ("drilled box", drilled)] {
            let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
            let placed = crate::transform_matrix(&held, turn).unwrap();
            let placed_twice = crate::transform_matrix(&placed, shift).unwrap();
            assert!(placed.held_body().is_some() && placed_twice.held_body().is_some(), "{what}: a placed copy stays held");
            for (h, m) in [(&placed, turn), (&placed_twice, solidcore_ops::affine::then(&turn, &shift).unwrap())] {
                let s = crate::transform_matrix(&solid, m).unwrap();
                assert_eq!(h.exact_bounds().unwrap(), s.exact_bounds().unwrap(), "{what}");
                assert_eq!(h.face_count(), s.face_count(), "{what}");
                assert_eq!(h.edge_faces_and_points(), s.edge_faces_and_points(), "{what}");
                assert_eq!(h.history().map(|x| x.faces.len()), s.history().map(|x| x.faces.len()), "{what}");
            }
            for b in [&held, &placed, &placed_twice] {
                assert!(!b.held_record_reads().is_some_and(|(made, _)| made), "{what}: {:?}", crate::record_reads().sites);
            }
        }
    }

    /// The check at the end of a feature asks the kernel holding the body: a step's result left
    /// unchecked passes or is refused, naming the step, as solidcore's own body is, with no record
    /// of the result or of its operands read (the operands' only when the result fails). A box
    /// with an edge stored as a cubic that stops half way fails the check (Bad SpeedPt).
    #[test]
    fn a_held_body_is_checked_by_its_kernel_with_no_record() {
        use solidcore_record::brep::Curve;
        let good = boxed();
        let mut record = good.record().clone();
        let edge = &mut record.edges[0];
        let Curve::Line { start, end } = edge.curve else { panic!("a box edge is a line: {:?}", edge.curve) };
        let at = |t: f64| std::array::from_fn::<f64, 3, _>(|i| start[i] + t * (end[i] - start[i]));
        let [t0, t1] = edge.interval;
        let (a, b) = (at(t0), at(t1));
        edge.curve = Curve::Spline { knots: vec![t0, t0, t0, t0, t1, t1, t1, t1], points: vec![a, b, a, b] };
        let bad = Body::from_record_unheld(record).unwrap();
        let operand = hold(Body::from_record_unheld(good.record().clone()).unwrap());
        let held_good = hold(Body::from_record_unheld(good.record().clone()).unwrap()).left_unchecked("SMLib chamfer", &[&operand]);
        assert!(crate::validation::check_kept(&held_good).is_ok());
        assert!(crate::validation::detach_kept(&held_good).run().is_ok());
        let plain = hold(Body::from_record_unheld(good.record().clone()).unwrap());
        assert!(crate::validation::check_kept(&plain).is_ok() && crate::validation::detach_kept(&plain).run().is_ok());
        for b in [&held_good, &operand, &plain] {
            assert!(!b.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        }
        let solid_bad = bad.clone().left_unchecked("SMLib chamfer", &[&good]);
        let held_bad = hold(bad.clone()).left_unchecked("SMLib chamfer", &[&operand]);
        let want = crate::validation::check_kept(&solid_bad).unwrap_err().to_string();
        assert!(want.contains("SMLib chamfer") && want.contains("Bad SpeedPt"), "{want}");
        assert_eq!(crate::validation::check_kept(&held_bad).unwrap_err().to_string(), want);
        let held_bad = hold(bad).left_unchecked("SMLib chamfer", &[&operand]);
        assert_eq!(crate::validation::detach_kept(&held_bad).run().unwrap_err().to_string(), want);
    }

    /// An operation on bodies the loopback kernel holds runs on its own form of them (as a kernel
    /// operates on the bodies it holds): the same result as on solidcore's bodies, and no record
    /// of an operand made for it.
    #[test]
    fn an_operation_on_held_bodies_reads_no_record_of_them() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let held_box = hold(Body::from_record_unheld(boxed().record().clone()).unwrap());
        let held_rod = hold(Body::from_record_unheld(rod.record().clone()).unwrap());
        let made = crate::boolean(&held_box, &held_rod, crate::BoolOp::Cut).unwrap().unwrap();
        let want = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        assert_eq!(made.record(), want.record());
        for b in [&held_box, &held_rod] {
            assert!(!b.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        }
    }

    /// With `SOLIDCRAFT_KERNEL=loopback` solidcore holds a body as soon as it makes it, and the
    /// operation then sets what it knows of the result (its history, its faces' construction
    /// sources) on the held body. The loopback's operations hand over their result as finished,
    /// with its form's record: a result handed over as first held has no history, so the router
    /// renumbers none and the model names its faces from geometry. What crosses is what the
    /// kernel interface exports (the record and the history); the construction sources stay with
    /// the model's body, where the router reads them ([`crate::adopt`]).
    #[test]
    fn a_result_held_while_it_is_made_is_handed_over_finished() {
        use crate::history::BodyHistory as _;
        let made = boxed();
        let history = Arc::new(crate::history::History::identity(&made));
        let sources = Arc::new(vec![
            Some(crate::body::FaceSource::Box { producer: Some(7), axis: 2, high: true, plane: solidcore_record::Plane::XY });
            made.face_count()
        ]);
        let first = hold(Body { history: None, face_sources: None, ..made.clone() });
        assert!(own(&first).is_some_and(|f| f.history.is_none()));
        let finished = Body { history: Some(history.clone()), face_sources: Some(sources.clone()), ..first };
        let handed = LoopbackKernel::hold_made(finished);
        let form = &handed.as_any().downcast_ref::<Loopback>().unwrap().body;
        assert!(form.held_body().is_none(), "solidcore's own body, not held again");
        assert_eq!(form.record(), made.record());
        assert_eq!(form.history.as_deref(), Some(&*history));
        assert!(form.face_sources.is_none(), "face sources don't cross the kernel interface");
        let given = handed.history().unwrap().unwrap();
        assert_eq!(given.faces.len(), made.face_count());
    }

    /// A body a registered kernel made measures its size as solidcore measures its own (its
    /// vertices and points along its edges), not by its box, which is bigger where a face bulges
    /// past its edges: the same size, so the same tolerances and display mesh as solidcore's.
    #[test]
    fn a_held_result_measures_its_size_as_solidcore_does() {
        let shapes = [
            boxed(),
            crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 10.0).unwrap(),
            crate::sphere(Vec3::new(1.0, 2.0, 3.0), 4.0).unwrap(),
            crate::torus(Vec3::new(0.0, 0.0, 0.0), 6.0, 1.5).unwrap(),
        ];
        for made in shapes {
            let held = Body::held(LoopbackKernel::hold_made(made.clone()));
            assert_eq!(held.size().to_bits(), made.size().to_bits(), "{} faces", made.face_count());
        }
    }

    /// The loopback's split of a face, as the router adopts it, keeps what solidcore's own split
    /// keeps beside the shape: the line the face was split along, so the coplanar pieces stay
    /// apart through later rebuilds, as solidcore's do.
    #[test]
    fn a_held_split_keeps_its_pieces_apart_as_solidcores_does() {
        use solidcraft_kernel_api::HeldKernel as _;
        let solid = boxed();
        let held = hold(solid.clone());
        let top = solid.face_at(Vec3::new(5.0, 10.0, 30.0), 1e-6).unwrap();
        let plane = solidcore_record::Plane { origin: Vec3::new(5.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let want = crate::split_faces(&solid, &[top], &crate::SplitTool::Plane(plane)).unwrap();
        let tool = solidcraft_kernel_api::HeldSplitTool::Plane(plane);
        let made = LoopbackKernel.split_faces(held.held_body().unwrap(), &[top as u64], &tool).unwrap().unwrap();
        let (got, map) = crate::adopt::split_faces(made, &held).unwrap();
        assert_eq!((got.face_count(), want.face_count()), (7, 7));
        assert_eq!(map.iter().filter(|&&f| f == top).count(), 2, "the top, in two pieces");
        assert_eq!(want.split_keep().len(), 1, "one line across the top");
        assert_eq!(got.split_keep(), want.split_keep());
        assert!(got.regularization_protected && want.regularization_protected, "an authored boundary");
    }

    /// The loopback's form of a body is what solidcore's adapter exports, imported again: an
    /// equal record and history, and nothing shared with the body it came from.
    #[test]
    fn a_held_body_is_a_record_form_record_round_trip() {
        use crate::history::BodyHistory as _;
        let made = boxed();
        let history = Arc::new(crate::history::History::identity(&made));
        let made = Body { history: Some(history.clone()), ..made };
        made.smlib().unwrap();
        let held = hold(made.clone());
        let form = own(&held).unwrap();
        assert_eq!(form.record(), made.record());
        assert!(!Arc::ptr_eq(form.record.arc(), made.record.arc()), "a copy of the record");
        assert!(!Arc::ptr_eq(&form.smlib, &made.smlib), "forms of its own");
        assert!(form.smlib.get().is_none(), "made from the record when first asked");
        assert_eq!(form.history.as_deref(), Some(&*history));
        assert!(form.face_sources.is_none() && form.rounds.is_none() && form.unchecked.is_none());
        let handed = LoopbackKernel::hold_made(made.clone());
        let handed = &handed.as_any().downcast_ref::<Loopback>().unwrap().body;
        assert_eq!(handed.record(), made.record());
        assert!(!Arc::ptr_eq(handed.record.arc(), made.record.arc()));
    }

    /// A round made by a registered kernel on the rounds it made before, where they meet at a
    /// corner, blends them again as solidcore does (a ring torus, 10 faces): the loopback keeps
    /// what solidcore knows of its own rounds on its form, as a kernel keeps its own state.
    #[test]
    fn a_registered_kernels_later_round_blends_the_corner_its_rounds_left() {
        use solidcraft_kernel_api::{BlendChoices, FilletTurn, HeldKernel as _};
        let bx = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let (a, b, c) = (Vec3::new(20.0, 10.0, 20.0), Vec3::new(10.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 10.0));
        let want = crate::fillet(&crate::fillet(&bx, &[a, b], 2.0).unwrap(), &[c], 3.0).unwrap();
        let ab = LoopbackKernel.fillet(&*LoopbackKernel::hold_made(bx), &[a, b], 2.0, FilletTurn::Mitre, &BlendChoices::default()).unwrap().unwrap();
        let made = LoopbackKernel.fillet(&*ab, &[c], 3.0, FilletTurn::Mitre, &BlendChoices::default()).unwrap().unwrap();
        let made = LoopbackKernel::own(&*made).unwrap();
        assert_eq!(want.face_count(), 10);
        assert_eq!(made.record(), want.record());
    }

    /// Rounds and chamfers handed their choices follow those, not what holds on the thread: the
    /// corner type (a cube's corner of three chamfers, 9 faces in a point and 10 cut off), the
    /// overflow (a round of 3 on a plate 2 thick), a closed cavity 5 under a cube's faces, whose
    /// corner a round of 18 passes by 0.4, and a knife edge chamfered as before.
    #[test]
    fn a_registered_kernels_blends_follow_the_choices_they_are_handed() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_kernel_api::{BlendChoices, BoolOp, ChamferCorner, FilletOverflow, FilletTurn, HeldKernel as _};
        let block = |a: f64, b: Vec3| crate::box_solid(Vec3::new(a, a, a), b).unwrap();
        let round = |of: &Body, at: Vec3, r: f64, choices: &BlendChoices| {
            LoopbackKernel.fillet(&*LoopbackKernel::hold_made(of.clone()), &[at], r, FilletTurn::Mitre, choices).unwrap()
        };
        let plain = BlendChoices::default();

        let cube = block(0.0, Vec3::new(20.0, 20.0, 20.0));
        let corner = [Vec3::new(20.0, 10.0, 20.0), Vec3::new(10.0, 20.0, 20.0), Vec3::new(20.0, 20.0, 10.0)];
        for (around, handed, faces) in [(ChamferCorner::Facet, ChamferCorner::Mitre, 9), (ChamferCorner::Mitre, ChamferCorner::Facet, 10)] {
            let _around = crate::chamfer_corner_scope(around);
            let choices = BlendChoices { chamfer_corner: handed, ..plain };
            let made = LoopbackKernel.chamfer(&*LoopbackKernel::hold_made(cube.clone()), &corner, 2.0, &choices).unwrap().unwrap();
            assert_eq!(LoopbackKernel::own(&*made).unwrap().face_count(), faces, "{handed:?}");
        }

        let plate = block(0.0, Vec3::new(20.0, 20.0, 2.0));
        let edge = Vec3::new(20.0, 10.0, 2.0);
        let [keeping, rolling] = [FilletOverflow::KeepEdges, FilletOverflow::RollPast].map(|overflow| {
            let want = {
                let _asked = crate::fillet_overflow_scope(overflow);
                crate::fillet(&plate, &[edge], 3.0).unwrap()
            };
            let made = round(&plate, edge, 3.0, &BlendChoices { overflow, ..plain }).unwrap();
            assert_eq!(LoopbackKernel::own(&*made).unwrap().record(), want.record(), "{overflow:?}");
            want
        });
        assert_ne!(keeping.record(), rolling.record(), "the two differ here");

        let hollow =
            crate::boolean(&block(0.0, Vec3::new(40.0, 40.0, 40.0)), &block(5.0, Vec3::new(35.0, 35.0, 35.0)), BoolOp::Cut).unwrap().unwrap();
        let edge = Vec3::new(40.0, 20.0, 40.0);
        assert!(round(&hollow, edge, 18.0, &plain).is_ok(), "opens the cavity");
        assert!(round(&hollow, edge, 18.0, &BlendChoices { voids_kept: true, ..plain }).is_err(), "keeps it closed");
        crate::with_voids_kept(|| assert!(round(&hollow, edge, 18.0, &plain).is_ok(), "as handed"));

        // A plate 21 by 10 whose arc of radius 21 runs out tangent into its back at `tip`. As before,
        // the chamfer there is the chord between the contacts of a ball of radius 2, which leaves
        // 9432.157649 (the closed form in solidcore's `chamfer_knife_edge_by_the_ball`).
        let (radius, tip) = (21.0, 62.0 + 1.0 / 6.0);
        let at = Vec2::new;
        let volume = |b: &Body| crate::issue_851_tests::planned_volume(b);
        let outer = Loop2 {
            segs: vec![
                Seg2::Line { a: at(tip, 0.0), b: at(0.0, 0.0) },
                Seg2::Line { a: at(0.0, 0.0), b: at(0.0, -radius) },
                Seg2::Line { a: at(0.0, -radius), b: at(tip - radius, -radius) },
                Seg2::Arc { center: at(tip, -radius), radius, start: std::f64::consts::PI, sweep: -std::f64::consts::FRAC_PI_2 },
            ],
        };
        let knife = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 10.0).unwrap().remove(0);
        let edge = [Vec3::new(tip, 0.0, 5.0)];
        let left = |made: Option<Result<Arc<dyn HeldBody>, BackendError>>| made.unwrap().ok().map(|b| volume(LoopbackKernel::own(&*b).unwrap()));
        let chamfered = |choices: &BlendChoices| left(LoopbackKernel.chamfer(&*LoopbackKernel::hold_made(knife.clone()), &edge, 2.0, choices));
        let now = crate::chamfer(&knife, &edge, 2.0).ok().map(|b| volume(&b));
        let around = crate::chamfers_as_before_scope(true);
        assert_eq!(chamfered(&plain), now, "as handed");
        drop(around);
        let before = chamfered(&BlendChoices { chamfers_as_before: true, ..plain }).unwrap();
        // Read off a mesh within 2e-4 of the arc, which is some 250 mm² here.
        assert!((before - 9_432.157_649).abs() < 0.06, "{before}");
        assert!(now.is_none_or(|now| (now - before).abs() > 1.0), "the two differ here: {now:?}");
    }

    #[test]
    fn held_boxes_return_their_exact_penetration() {
        let size = Vec3::new(10.0, 10.0, 10.0);
        let offset = Vec3::new(8.0, 2.0, 2.0);
        let a = LoopbackKernel::hold_made(crate::box_solid(Vec3::ZERO, size).unwrap());
        let b = LoopbackKernel::hold_made(crate::box_solid(offset, offset + size).unwrap());
        let mut remaining = usize::MAX;
        let depth = a.penetration(&*b, 0.001, &mut remaining).unwrap().unwrap();
        let Penetration::Bracket([lower, upper]) = depth else { panic!("{depth:?}") };
        assert!(lower <= 2.0 && 2.0 <= upper && upper <= lower + 0.001 / 8.0, "{depth:?}");
    }

    /// A face the loopback split stays in two pieces on its own form: Offset Face on one piece
    /// moves that piece alone, as on solidcore's split, not the whole face it came from.
    #[test]
    fn a_loopback_split_keeps_its_pieces_apart_on_its_form() {
        use solidcraft_kernel_api::HeldKernel as _;
        let solid = boxed();
        let top = solid.face_at(Vec3::new(5.0, 10.0, 30.0), 1e-6).unwrap();
        let plane = solidcore_record::Plane { origin: Vec3::new(5.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let want = crate::split_faces(&solid, &[top], &crate::SplitTool::Plane(plane)).unwrap();
        let tool = solidcraft_kernel_api::HeldSplitTool::Plane(plane);
        let made = LoopbackKernel.split_faces(&*LoopbackKernel::hold_made(solid), &[top as u64], &tool).unwrap().unwrap();
        let piece = Vec3::new(2.0, 10.0, 30.0);
        let moved = LoopbackKernel.offset_faces(&*made, &[piece], 2.0).unwrap().unwrap();
        let form = LoopbackKernel::own(&*made).unwrap();
        assert_eq!(form.split_keep(), want.split_keep());
        assert!(form.regularization_protected, "an authored boundary");
        let want_moved = crate::offset_faces(&want, &[piece], 2.0).unwrap();
        assert_eq!(want_moved.face_count(), 8, "the piece stands 2 mm above the rest of the top");
        assert_eq!(LoopbackKernel::own(&*moved).unwrap().record(), want_moved.record());
    }

    /// The faces a body was built with and has not proved yet cross with its record: the
    /// loopback's form has them, held or handed over, and proves them as solidcore proves its own
    /// body.
    #[test]
    fn a_held_body_keeps_the_faces_built_fast() {
        let made = boxed().with_unchecked_faces(vec![0, 2]);
        let want: Vec<(u64, solidcraft_kernel_api::Certainty)> = made.prove(None).unwrap().faces.into_iter().map(|(f, c)| (f as u64, c)).collect();
        let held = hold(made.clone());
        assert_eq!(own(&held).unwrap().unchecked_faces(), [0, 2]);
        let handed = LoopbackKernel::hold_made(made);
        assert_eq!(LoopbackKernel::own(&*handed).unwrap().unchecked_faces(), [0, 2]);
        assert_eq!(handed.prove(None).unwrap().unwrap(), want);
    }

    #[test]
    fn a_body_held_already_is_held_as_it_is() {
        let held = hold(boxed());
        let again = hold(held.clone());
        assert!(again.same(&held));
    }
}
