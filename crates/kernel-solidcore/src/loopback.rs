//! The loopback kernel: solidcore, held as if it were another kernel (`docs/design/kernel-layer.md`
//! §4, §12 "Decoupling stages").
//!
//! Only builds with the `backend-loopback` feature have this module, and no build we ship turns
//! it on. In such a build, `SOLIDCRAFT_KERNEL=loopback` holds every solid body solidcore makes
//! ([`hold`]) behind the held-body handle ([`crate::Body::held`]'s cell), the way a body another
//! kernel made is held: the body keeps its own form (here, solidcore's body), answers what a
//! viewport asks from that form, and its record is made only when something reads it. Every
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

use solidcraft_kernel_api::{BackendError, BackendId, ClassifiedPoint, Exported, FaceHit, HeldBody, HeldCurve, HeldMesh, HeldPlane, HeldSurface};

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

/// `body` held by the loopback kernel: the same body behind the held-body handle, its record
/// made (and counted) when read. A mesh body, a body with no faces and a body already held are
/// returned as they are.
pub fn hold(body: Body) -> Body {
    if body.is_mesh() || body.held_body().is_some() || body.record.lazy().is_some() || body.record().faces.is_empty() {
        return body;
    }
    // Its size, face sources and measured values stay the body's own, so the held body measures
    // and names as the body does. Its forms and meshes do not: they are made of its record, so
    // the held body makes its own from its record once read, counted. Its history is the one the
    // kernel gives in its own ids, renumbered by the router as another kernel's would be.
    let form = Loopback { body: body.clone() };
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

    /// [`LoopbackKernel::held`] for several bodies.
    fn held_each(made: crate::Result<Vec<Body>>) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        Some(made.map(|bodies| bodies.into_iter().map(Self::hold_made).collect()).map_err(BackendError::from))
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
            HeldSplitTool::Curves { plane, curves, along } => crate::SplitTool::Curves { plane, curves: curves.to_vec(), along },
            HeldSplitTool::Curves3d { wires } => crate::SplitTool::Curves3d { wires: wires.to_vec() },
        })
    }

    /// One body solidcore made on the loopback's own forms, held by the loopback. With
    /// `SOLIDCRAFT_KERNEL=loopback` solidcore's result is held already: it is held as solidcore
    /// finished it ([`unhold`]), never as the form it was first held in, which lacks what the
    /// operation set after (its history, so the router renumbers none and the result's faces are
    /// named from geometry).
    fn hold_made(body: Body) -> Arc<dyn HeldBody> {
        Arc::new(Loopback { body: unhold(body) })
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

    /// A solidcore body, from its record alone, as another kernel imports one: what a route
    /// that sends single operations here (`SOLIDCRAFT_KERNEL_ROUTE=fillet=loopback`) runs them on.
    /// Only the record crosses (nothing solidcore keeps beside it: its faces' construction
    /// sources, its rounds), so the run measures what the exchange format carries. Its ids are
    /// its record's indices.
    fn import(&self, exported: &Exported) -> Option<Result<solidcraft_kernel_api::Imported, BackendError>> {
        let body = match Body::from_record_unheld(exported.record.clone()) {
            Ok(body) => body,
            Err(e) => return Some(Err(e.into())),
        };
        let ids = |n: usize| (0u64..).take(n).collect::<Vec<u64>>();
        let (faces, edges) = (ids(body.record().faces.len()), ids(body.record().edges.len()));
        Some(Ok(solidcraft_kernel_api::Imported { body: Arc::new(Loopback { body }), faces, edges }))
    }

    fn primitive(&self, p: &solidcraft_kernel_api::Primitive) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        use solidcraft_kernel_api::Modelling as _;
        Self::held(crate::backend::Solidcore.primitive(p))
    }

    fn fillet(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        turn: solidcraft_kernel_api::FilletTurn,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(match turn {
            solidcraft_kernel_api::FilletTurn::Mitre => crate::fillet(own, edges, radius),
            _ => return None,
        })
    }

    fn fillet_removing(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        turn: solidcraft_kernel_api::FilletTurn,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<solidcore_record::Vec3>), BackendError>> {
        let (made, gone) = match crate::fillet_removing(Self::own(body)?, edges, radius, turn) {
            Ok((made, gone)) => (Ok(made), gone),
            Err(e) => (Err(e), Vec::new()),
        };
        Some(Self::held(made)?.map(|b| (b, gone)))
    }

    fn fillet_each(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radii: &[f64],
        turn: solidcraft_kernel_api::FilletTurn,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_each(Self::own(body)?, edges, radii, turn))
    }

    fn chamfer_sides(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        flip: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::chamfer_sides(Self::own(body)?, edges, d1, side, flip))
    }

    fn fillet_setback(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        setbacks: &[(solidcore_record::Vec3, f64)],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_setback(Self::own(body)?, edges, radius, setbacks))
    }

    fn chamfer_carrying_face(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        distance: f64,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::chamfer_carrying_face(Self::own(body)?, edges, distance))
    }

    fn chamfer_sides_carrying_face(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        d1: f64,
        side: solidcraft_kernel_api::ChamferSide,
        flip: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::chamfer_sides_carrying_face(Self::own(body)?, edges, d1, side, flip))
    }

    fn fillet_variable(
        &self,
        body: &dyn HeldBody,
        edge_at: solidcore_record::Vec3,
        start: solidcore_record::Vec3,
        law: &solidcraft_kernel_api::RadiusLaw,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_variable_spline(Self::own(body)?, edge_at, start, &law.clone().into()))
    }

    fn fillet_variable_chain(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        start: solidcore_record::Vec3,
        law: &solidcraft_kernel_api::RadiusLaw,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_variable_spline_chain(Self::own(body)?, edges, start, &law.clone().into()))
    }

    fn fillet_tapered(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
    ) -> Option<Result<(Arc<dyn HeldBody>, Vec<Option<solidcraft_kernel_api::EdgeTaper>>), BackendError>> {
        let made = crate::fillet_tapered(Self::own(body)?, edges, radius).map(|(made, tapers)| {
            let tapers = tapers.into_iter().map(|t| t.map(|t| solidcraft_kernel_api::EdgeTaper { start: t.start, law: (&t.spline).into() }));
            (Self::hold_made(made), tapers.collect())
        });
        Some(made.map_err(BackendError::from))
    }

    fn fillet_chord(&self, body: &dyn HeldBody, edges: &[solidcore_record::Vec3], chord: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_chord(Self::own(body)?, edges, chord))
    }

    fn fillet_g2(&self, body: &dyn HeldBody, edges: &[solidcore_record::Vec3], radius: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_g2(Self::own(body)?, edges, radius))
    }

    fn fillet_g2_corners(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        radius: f64,
        setbacks: &[(solidcore_record::Vec3, f64)],
        curvature: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        let own = Self::own(body)?;
        Self::held(if curvature {
            crate::fillet_g2_with_g2_corners(own, edges, radius, setbacks)
        } else {
            crate::fillet_g2_corners(own, edges, radius, setbacks)
        })
    }

    fn fillet_two_distances(
        &self,
        body: &dyn HeldBody,
        edges: &[solidcore_record::Vec3],
        distances: [f64; 2],
        flip: bool,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_two_distances(Self::own(body)?, edges, distances, flip))
    }

    fn fillet_radii(&self, body: &dyn HeldBody, edges: &[(solidcore_record::Vec3, f64)]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::fillet_radii(Self::own(body)?, edges))
    }

    fn chamfer_vertices(
        &self,
        body: &dyn HeldBody,
        vertices: &[solidcore_record::Vec3],
        distances: [f64; 3],
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::chamfer_vertices(Self::own(body)?, vertices, distances))
    }

    fn chamfer(&self, body: &dyn HeldBody, edges: &[solidcore_record::Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::chamfer(Self::own(body)?, edges, distance))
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
        let made = crate::sweep_api::segs(path)
            .and_then(|path| crate::held_kernel::bypassed(|| crate::sweep_sheet_with(plane, chains, &path, &crate::sweep_api::control(options))));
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

    fn copy_faces(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::copy_faces(Self::own(body)?, at))
    }

    fn extend_edges(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3], distance: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::extend(Self::own(body)?, at, distance))
    }

    fn patch_edges(&self, body: &dyn HeldBody, at: &[solidcore_record::Vec3]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Self::held(crate::patch_edges(Self::own(body)?, at))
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
        use solidcore_ops::morph::{MorphMapMode, MorphOptions, MorphProjection};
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

    fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
        let curve = usize::try_from(edge).ok().and_then(|e| self.body.edge_curve(e));
        Some(
            curve.map(|c| Box::new(LoopbackCurve(c)) as Box<dyn HeldCurve>).ok_or_else(|| BackendError::Invalid(format!("no curve for edge {edge}"))),
        )
    }

    fn store(&self) -> Option<Result<solidcraft_kernel_api::StoredBody, BackendError>> {
        // Only the kernel's part: the shape. What the app keeps on a body (colour, paint, face
        // splits and sources, history, measured size) the router stores beside it from the body
        // it holds; the copy made at hold time may carry other values of them.
        let shape = Body {
            color: None,
            paint: None,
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

    fn face_exact(&self, face: u64) -> Option<Result<solidcraft_kernel_api::FaceExact, BackendError>> {
        let exact = usize::try_from(face).ok().and_then(|f| self.body.face_exact(f));
        Some(exact.ok_or_else(|| BackendError::Invalid(format!("no face {face}"))))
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

    fn moved(&self, matrix: [[f64; 4]; 4]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        // solidcore's own placed copy: its record moved when first read, and only when solidcore
        // moves it exactly ([`Body::moved_lazily`]); else the router moves the record.
        let motion = crate::placement::Rigid::of_matrix(&matrix)?;
        let body = self.body.moved_lazily(motion, matrix)?;
        Some(Ok(Arc::new(Loopback { body })))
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

    fn classify(&self, _point: [f64; 3]) -> Option<Result<ClassifiedPoint, BackendError>> {
        // solidcore's classification names no face for a point on the boundary, which a held
        // answer must: the record answers instead (counted).
        None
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
        assert_eq!(
            held.raycast_face(Vec3::new(5.0, 5.0, 100.0), Vec3::new(0.0, 0.0, -1.0)),
            solid.raycast_face(Vec3::new(5.0, 5.0, 100.0), Vec3::new(0.0, 0.0, -1.0))
        );
        assert!(!held.is_surface());
        let given = held.held_body().and_then(|h| h.topology()).unwrap().unwrap();
        assert_eq!(crate::topology::canonical(&given).unwrap().0, crate::topology::record_topology(solid.record()));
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
    /// first guess is the axis itself). No edge reads the record.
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

    /// The evaluation cache weighs a held body by the topology its kernel gives, as solidcore
    /// weighs it by its record, with no record made.
    #[test]
    fn a_held_body_is_weighed_by_its_topology_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(drilled.clone());
        assert_eq!(held.retained_bytes(), drilled.retained_bytes());
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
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
    /// exact curves it gives, the cylinder it gives with its side from the mesh) as solidcore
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

    /// Exact face and edge queries of a held body ([`crate::query::Query::of`]) read the loopback's
    /// own form, as solidcore's: the same faces at a point and the same edge points, with no
    /// record made.
    #[test]
    fn a_held_body_answers_exact_queries_on_its_own_form_with_no_record() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed(), &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = hold(Body::from_record_unheld(drilled.record().clone()).unwrap());
        let (q, solid) = (crate::query::Query::of(&held), crate::query::Query::of(&drilled));
        for p in [Vec3::new(8.0, 5.0, 10.0), Vec3::new(0.0, 10.0, 15.0), Vec3::new(10.0, 20.0, 30.0)] {
            assert_eq!(q.faces_at(p, 1e-6), solid.faces_at(p, 1e-6), "at {p:?}");
        }
        for e in 0..drilled.edge_count() {
            assert_eq!(q.edge_points(e, 1e-3), solid.edge_points(e, 1e-3), "edge {e}");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With the loopback registered as the kernel the router asks first, a fillet, a chamfer and
    /// a shell of a body it holds are made by it (solidcore's on its own form), held by it, and carry
    /// the history solidcore gives the same operation, renumbered through its topology; no
    /// record of the operand is made.
    #[test]
    fn a_registered_kernel_rounds_chamfers_and_shells_the_bodies_it_holds() {
        let edge = [Vec3::new(5.0, 0.0, 0.0)];
        let solid = boxed();
        let want_fillet = crate::fillet(&solid, &edge, 2.0).unwrap();
        let want_chamfer = crate::chamfer(&solid, &edge, 2.0).unwrap();
        let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
        let (rounded, chamfered) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (crate::fillet(&held, &edge, 2.0).unwrap(), crate::chamfer(&held, &edge, 2.0).unwrap())
        });
        let turn = solidcraft_kernel_api::FilletTurn::Mitre;
        let want_each = crate::fillet_each(&solid, &edge, &[1.5], turn).unwrap();
        let want_removing = crate::fillet_removing(&solid, &edge, 2.0, turn).unwrap().0;
        let side = solidcraft_kernel_api::ChamferSide::Distance(1.0);
        let want_sides = crate::chamfer_sides(&solid, &edge, 2.0, side, false).unwrap();
        // Three rounds meeting at a corner, set back from it.
        let corner_edges = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 0.0, 15.0)];
        let corner = [(Vec3::new(0.0, 0.0, 0.0), 3.0)];
        let want_setback = crate::fillet_setback(&solid, &corner_edges, 2.0, &corner).unwrap();
        let want_carrying = crate::chamfer_carrying_face(&solid, &edge, 2.0).unwrap();
        let want_sides_carrying = crate::chamfer_sides_carrying_face(&solid, &edge, 2.0, side, false).unwrap();
        let (setback, carrying, sides_carrying) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                crate::fillet_setback(&held, &corner_edges, 2.0, &corner).unwrap(),
                crate::chamfer_carrying_face(&held, &edge, 2.0).unwrap(),
                crate::chamfer_sides_carrying_face(&held, &edge, 2.0, side, false).unwrap(),
            )
        });
        let (each, removing, sides) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                crate::fillet_each(&held, &edge, &[1.5], turn).unwrap(),
                crate::fillet_removing(&held, &edge, 2.0, turn).unwrap().0,
                crate::chamfer_sides(&held, &edge, 2.0, side, false).unwrap(),
            )
        });
        // A radius that varies along the edge, alone and as a chain; a tapered and a chord round.
        let law = crate::RadiusSpline { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], radii: vec![1.0, 2.5] };
        let start = Vec3::new(0.0, 0.0, 0.0);
        let want_variable = crate::fillet_variable_spline(&solid, edge[0], start, &law).unwrap();
        let want_chain = crate::fillet_variable_spline_chain(&solid, &edge, start, &law).unwrap();
        let want_tapered = crate::fillet_tapered(&solid, &edge, 2.0).unwrap();
        let want_chord = crate::fillet_chord(&solid, &edge, 3.0).unwrap();
        let (variable, chain, tapered, chord) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                crate::fillet_variable_spline(&held, edge[0], start, &law).unwrap(),
                crate::fillet_variable_spline_chain(&held, &edge, start, &law).unwrap(),
                crate::fillet_tapered(&held, &edge, 2.0).unwrap(),
                crate::fillet_chord(&held, &edge, 3.0).unwrap(),
            )
        });
        assert_eq!(tapered.1, want_tapered.1, "fillet_tapered: the tapers solidcore gives");
        // G2 rounds (alone, and meeting at a corner as G2 patches set back), two distances, a
        // radius per edge, a corner cut off. (Curvature sections meeting at that corner as a G2
        // patch, the same kernel call with `curvature`, solidcore refuses on this box's corner.)
        let want_g2 = crate::fillet_g2(&solid, &edge, 2.0).unwrap();
        let want_g2_corners = crate::fillet_g2_corners(&solid, &corner_edges, 2.0, &corner).unwrap();
        let want_two = crate::fillet_two_distances(&solid, &edge, [1.0, 2.0], false).unwrap();
        let radii = [(corner_edges[0], 1.0), (corner_edges[1], 1.5)];
        let want_radii = crate::fillet_radii(&solid, &radii).unwrap();
        let want_vertex = crate::chamfer_vertices(&solid, &[corner[0].0], [1.0, 2.0, 3.0]).unwrap();
        let (g2, g2_corners, two, per_edge, vertex) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                crate::fillet_g2(&held, &edge, 2.0).unwrap(),
                crate::fillet_g2_corners(&held, &corner_edges, 2.0, &corner).unwrap(),
                crate::fillet_two_distances(&held, &edge, [1.0, 2.0], false).unwrap(),
                crate::fillet_radii(&held, &radii).unwrap(),
                crate::chamfer_vertices(&held, &[corner[0].0], [1.0, 2.0, 3.0]).unwrap(),
            )
        });
        let want_shell = crate::shell(&solid, &[Vec3::new(5.0, 10.0, 30.0)], 1.0).unwrap();
        let shelled = crate::held_kernel::with(Arc::new(LoopbackKernel), || crate::shell(&held, &[Vec3::new(5.0, 10.0, 30.0)], 1.0).unwrap());
        for (what, got, want) in [
            ("fillet", &rounded, &want_fillet),
            ("chamfer", &chamfered, &want_chamfer),
            ("shell", &shelled, &want_shell),
            ("fillet_each", &each, &want_each),
            ("fillet_removing", &removing, &want_removing),
            ("chamfer_sides", &sides, &want_sides),
            ("fillet_setback", &setback, &want_setback),
            ("chamfer_carrying_face", &carrying, &want_carrying),
            ("chamfer_sides_carrying_face", &sides_carrying, &want_sides_carrying),
            ("fillet_variable", &variable, &want_variable),
            ("fillet_variable_chain", &chain, &want_chain),
            ("fillet_tapered", &tapered.0, &want_tapered.0),
            ("fillet_chord", &chord, &want_chord),
            ("fillet_g2", &g2, &want_g2),
            ("fillet_g2_corners", &g2_corners, &want_g2_corners),
            ("fillet_two_distances", &two, &want_two),
            ("fillet_radii", &per_edge, &want_radii),
            ("chamfer_vertices", &vertex, &want_vertex),
        ] {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// A body solidcore made and the loopback does not hold (no `SOLIDCRAFT_KERNEL=loopback`), sent
    /// to the loopback for a fillet, a chamfer and a shell, as a route of single operations does:
    /// imported once from its record and kept with the body for all three, and each result held
    /// by the loopback with the history solidcore gives the same operation, renumbered over the
    /// operand's record through the import's ids.
    #[test]
    fn a_routed_kernel_imports_a_solidcore_operand_once_and_its_results_name_as_solidcore() {
        let edge = [Vec3::new(5.0, 0.0, 0.0)];
        let top = [Vec3::new(5.0, 10.0, 30.0)];
        let solid = boxed();
        assert!(solid.held_body().is_none());
        let want =
            [crate::fillet(&solid, &edge, 2.0).unwrap(), crate::chamfer(&solid, &edge, 2.0).unwrap(), crate::shell(&solid, &top, 1.0).unwrap()];
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            let first = crate::fillet(&solid, &edge, 2.0).unwrap();
            let kept = crate::held::imports::get(NAME, &solid.record).and_then(Result::ok).flatten().expect("imported");
            let rest = [crate::chamfer(&solid, &edge, 2.0).unwrap(), crate::shell(&solid.clone(), &top, 1.0).unwrap()];
            let again = crate::held::imports::get(NAME, &solid.record).and_then(Result::ok).flatten().expect("kept");
            assert!(Arc::ptr_eq(&kept, &again), "one import serves every operation on the body and its clones");
            [first, rest[0].clone(), rest[1].clone()]
        });
        for (what, got, want) in [("fillet", &got[0], &want[0]), ("chamfer", &got[1], &want[1]), ("shell", &got[2], &want[2])] {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered through the import");
        }
        // A copy whose record was replaced (an equal record, but another one) finds none kept.
        let other = Body { record: crate::body::RecordCell::Ready(Arc::new(solid.record().clone())), ..solid.clone() };
        assert!(crate::held::imports::get(NAME, &other.record).is_none());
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

    /// A body another kernel holds, standing in for one: solidcore's body behind another name,
    /// giving only what any kernel gives (its record in canonical order, its topology).
    #[derive(Debug)]
    struct Elsewhere(Body);

    impl HeldBody for Elsewhere {
        fn backend(&self) -> BackendId {
            BackendId("elsewhere")
        }
        fn export(&self) -> Result<Exported, BackendError> {
            Ok(Exported { record: self.0.record().clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
            Some(Ok(crate::topology::of_record(self.0.record.topology())))
        }
    }

    /// A body another kernel holds, sent to the loopback for a fillet, as a route of two kernels
    /// does: imported once from the record its kernel exports (in canonical order), and the
    /// result held by the loopback with the history solidcore gives the same fillet.
    #[test]
    fn a_routed_kernel_imports_a_body_another_kernel_holds_and_its_results_name_as_solidcore() {
        let edge = [Vec3::new(5.0, 0.0, 0.0)];
        let solid = boxed();
        let elsewhere = Body::held(Arc::new(Elsewhere(solid.clone())));
        let want = crate::fillet(&solid, &edge, 2.0).unwrap();
        let (got, again) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            let got = crate::fillet(&elsewhere, &edge, 2.0).unwrap();
            let kept = crate::held::imports::of(NAME, &elsewhere.record).expect("imported");
            let again = crate::chamfer(&elsewhere.clone(), &edge, 2.0).unwrap();
            assert!(Arc::ptr_eq(&kept, &crate::held::imports::of(NAME, &elsewhere.record).expect("kept")), "imported once");
            (got, again)
        });
        assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "the loopback holds the result");
        assert!(again.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "and the chamfer's");
        assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()));
        assert_eq!(got.history(), want.history(), "solidcore's history, renumbered through the import");
        assert_eq!(elsewhere.held_record_reads().map(|(made, _)| made), Some(true), "its record was exported for the import");
    }

    /// A split by a face of a sheet the loopback does not hold (solidcore's) imports the sheet
    /// too, so the loopback makes the split: the same parts, with the same history, as
    /// solidcore's split.
    #[test]
    fn a_routed_split_imports_the_sheet_of_its_face_tool() {
        let solid = crate::box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 30.0)).unwrap();
        let tube = crate::cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 40.0).unwrap();
        let side = tube.record().faces.iter().position(|f| matches!(f.surface, solidcore_record::brep::Surface::Cylinder { .. })).expect("a side");
        let tool = crate::SplitTool::Face { body: &tube, face: side };
        let want = crate::split_body(&solid, &tool).unwrap();
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            let got = crate::split_body(&solid, &tool).unwrap();
            assert!(crate::held::imports::of(NAME, &tube.record).is_some(), "the tool's body was imported");
            got
        });
        assert_eq!(got.len(), want.len());
        for (got, want) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "the loopback made the split");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()));
            assert_eq!(got.history(), want.history());
        }
    }

    /// A fillet the loopback fails and solidcore's rerun refuses too (at a point on no edge) is
    /// counted as a refusal both make, not as a fallback to solidcore.
    #[test]
    fn a_failure_solidcore_refuses_too_is_a_refusal_not_a_fallback() {
        use solidcraft_kernel_api::asked::{counts, fallbacks};
        let refused = || counts().into_iter().find(|((op, by), _)| op == "fillet" && by == NAME).map_or(0, |(_, c)| c.refused_too);
        let fell = || fallbacks().into_iter().find(|(what, _)| what == "fillet: loopback failed").map_or(0, |(_, n)| n);
        let solid = hold(boxed());
        let (refused_before, fell_before) = (refused(), fell());
        crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            assert!(crate::fillet(&solid, &[Vec3::new(100.0, 100.0, 100.0)], 2.0).is_err(), "neither makes it");
        });
        assert!(refused() > refused_before, "counted as refused by solidcore too");
        assert_eq!(fell(), fell_before, "and not as a fallback");
    }

    /// With the loopback registered, face operations on a body it holds (offset, move, draft)
    /// are made by it, held by it, with solidcore's faces and history renumbered.
    #[test]
    fn a_registered_kernel_moves_and_drafts_faces_of_the_bodies_it_holds() {
        use solidcore_record::Plane;
        let solid = boxed();
        let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
        let top = [Vec3::new(5.0, 10.0, 30.0)];
        let side = [Vec3::new(10.0, 10.0, 15.0)];
        let make = |b: &Body| {
            (
                crate::offset_faces(b, &top, 2.0).unwrap(),
                crate::transform_face(b, top[0], Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 0.0).unwrap(),
                crate::draft(b, &side, &Plane::XY, Vec3::new(0.0, 0.0, 1.0), 0.05).unwrap(),
            )
        };
        let (want_offset, want_moved, want_draft) = make(&solid);
        let (offset, moved, drafted) = crate::held_kernel::with(Arc::new(LoopbackKernel), || make(&held));
        for (what, got, want) in [("offset_faces", &offset, &want_offset), ("transform_face", &moved, &want_moved), ("draft", &drafted, &want_draft)]
        {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With the loopback registered, surface operations on bodies it holds (faces copied out,
    /// taken apart, deleted, turned over, an edge extended, a hole patched, pieces sewn back) are
    /// made by it, held by it, with solidcore's faces and history renumbered.
    #[test]
    fn a_registered_kernel_works_the_surfaces_it_holds() {
        let solid = boxed();
        let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
        let top = [Vec3::new(5.0, 10.0, 30.0)];
        // The top face's edge at y = 0, and the edges around the top once it is deleted.
        let top_edge = [Vec3::new(5.0, 0.0, 30.0)];
        let rim = [Vec3::new(5.0, 0.0, 30.0), Vec3::new(10.0, 10.0, 30.0), Vec3::new(5.0, 20.0, 30.0), Vec3::new(0.0, 10.0, 30.0)];
        let make = |b: &Body| {
            let sheet = crate::copy_faces(b, &top).unwrap();
            let (pieces, rest) = crate::unstitch(b, &top).unwrap();
            let rest = rest.unwrap();
            let opened = crate::remove_faces(b, &[b.face_at(top[0], 1e-6).unwrap()]).unwrap();
            let patched = crate::patch_edges(&opened, &rim).unwrap();
            let turned = crate::reverse_faces(&sheet, &[]).unwrap();
            let wider = crate::extend(&sheet, &top_edge, 2.0).unwrap();
            let sewn = crate::stitch(&[&pieces[0], &rest], 0.0).unwrap();
            vec![
                ("copy_faces", sheet),
                ("unstitch piece", pieces.into_iter().next().unwrap()),
                ("unstitch rest", rest),
                ("patch_edges", patched),
                ("remove_faces", opened),
                ("reverse_faces", turned),
                ("extend", wider),
                ("stitch", sewn),
            ]
        };
        // Sheets made from profiles: a line extruded, and turned a quarter and a whole turn.
        let sheets = || {
            use solidcore_record::{Plane, Seg2, Vec2};
            let line = vec![Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(5.0, 10.0) }];
            vec![
                ("extrude_sheet", crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 10.0).unwrap()),
                ("revolve_sheet", crate::revolve_sheet(&Plane::XY, std::slice::from_ref(&line), Vec2::ZERO, Vec2::Y, 0.0, 1.5).unwrap()),
                (
                    "sweep_sheet",
                    crate::sweep_sheet(
                        &Plane::XY,
                        std::slice::from_ref(&line),
                        &[crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 10.0) }],
                    )
                    .unwrap(),
                ),
                (
                    "loft_sheet",
                    crate::loft_sheet(&[
                        (Plane::XY, line.clone()),
                        (
                            Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY },
                            vec![Seg2::Line { a: Vec2::new(8.0, 0.0), b: Vec2::new(8.0, 10.0) }],
                        ),
                    ])
                    .unwrap(),
                ),
                (
                    "revolve_sheet_legacy_sides",
                    crate::revolve_sheet_legacy_sides(&Plane::XY, std::slice::from_ref(&line), Vec2::ZERO, Vec2::Y, 0.0, std::f64::consts::TAU)
                        .unwrap(),
                ),
            ]
        };
        let mut want = make(&solid);
        want.extend(sheets());
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            let mut got = make(&held);
            got.extend(sheets());
            got
        });
        assert_eq!(got.len(), want.len());
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With the loopback registered, splits of a body it holds (its faces, the body into parts,
    /// by a plane or by a face of another body it holds) are made by it, held by it, with
    /// solidcore's faces, parts and history renumbered, and the face map read from that history.
    #[test]
    fn a_registered_kernel_splits_the_bodies_it_holds() {
        use solidcore_record::Plane;
        let solid = boxed();
        let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
        let at = Plane { origin: Vec3::new(0.0, 0.0, 12.0), ..Plane::XY };
        let plane = crate::SplitTool::Plane(at);
        // The faces the plane crosses: the four sides.
        let sides: Vec<usize> = (0..solid.face_count()).filter(|&f| crate::split_faces(&solid, &[f], &plane).is_ok()).collect();
        assert_eq!(sides.len(), 4);
        let cutter = crate::box_solid(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(15.0, 25.0, 12.0)).unwrap();
        let top = (0..cutter.face_count())
            .find(|&f| crate::split_body(&solid, &crate::SplitTool::Face { body: &cutter, face: f }).is_ok_and(|p| p.len() == 2))
            .expect("a face of the cutter cuts the box");
        let held_cutter = hold(Body::from_record_unheld(cutter.record().clone()).unwrap());
        let want_faces = crate::split_faces_with_map(&solid, &sides, &plane).unwrap();
        let want_parts = crate::split_body(&solid, &plane).unwrap();
        let want_by_face = crate::split_body(&solid, &crate::SplitTool::Face { body: &cutter, face: top }).unwrap();
        let (got_faces, got_parts, got_by_face) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                crate::split_faces_with_map(&held, &sides, &plane).unwrap(),
                crate::split_body(&held, &plane).unwrap(),
                crate::split_body(&held, &crate::SplitTool::Face { body: &held_cutter, face: top }).unwrap(),
            )
        });
        let ours = |b: &Body| b.held_body().is_some_and(|b| b.as_any().is::<Loopback>());
        assert!(ours(&got_faces.0), "split_faces: the loopback holds the result");
        assert_eq!(got_faces.0.face_count(), want_faces.0.face_count());
        assert_eq!(got_faces.0.history(), want_faces.0.history(), "split_faces: solidcore's history, renumbered");
        assert_eq!(got_faces.1, want_faces.1, "split_faces: the face map, read from the history");
        for (what, got, want) in [("split_body by a plane", &got_parts, &want_parts), ("split_body by a face", &got_by_face, &want_by_face)] {
            assert_eq!(got.len(), want.len(), "{what}");
            for (g, w) in got.iter().zip(want) {
                assert!(ours(g), "{what}: the loopback holds each part");
                assert_eq!((g.face_count(), g.edge_count()), (w.face_count(), w.edge_count()), "{what}");
                assert_eq!(g.history(), w.history(), "{what}: solidcore's history, renumbered");
            }
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }

    /// With the loopback registered, a split that leaves faces the tool misses whole, a blend
    /// between edge chains of two bodies it holds, a cap closing a rim on a face of another body
    /// it holds and a morph from one sheet it holds onto another are made by it, held by it, with
    /// solidcore's faces, history, missed faces and boundary gap.
    #[test]
    fn a_registered_kernel_splits_where_crossed_blends_caps_on_a_face_and_morphs() {
        use solidcore_record::Plane;
        let solid = boxed();
        let held = hold(Body::from_record_unheld(solid.record().clone()).unwrap());
        let plane = crate::SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 12.0), ..Plane::XY });
        let every: Vec<usize> = (0..solid.face_count()).collect();
        // Two 40-long boxes 10 apart in y, the second 5 higher: the blend from the first's top
        // rim to the second's.
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 10.0, 10.0)).unwrap();
        let b = crate::box_solid(Vec3::new(0.0, 20.0, 5.0), Vec3::new(40.0, 30.0, 15.0)).unwrap();
        let held_of = |x: &Body| hold(Body::from_record_unheld(x.record().clone()).unwrap());
        let (held_a, held_b) = (held_of(&a), held_of(&b));
        let blend = |a: &Body, b: &Body, stitch: bool| {
            crate::blend_between(
                a,
                &[Vec3::new(20.0, 10.0, 10.0)],
                b,
                &[Vec3::new(20.0, 20.0, 15.0)],
                [crate::Continuity::G1, crate::Continuity::G2],
                [0.0, 0.0],
                None,
                None,
                9,
                stitch,
            )
            .unwrap()
        };
        // The box with its top deleted, capped again on the box's own top face.
        let top_at = Vec3::new(5.0, 10.0, 30.0);
        let rim = [Vec3::new(5.0, 0.0, 30.0), Vec3::new(10.0, 10.0, 30.0), Vec3::new(5.0, 20.0, 30.0), Vec3::new(0.0, 10.0, 30.0)];
        let top = solid.face_at(top_at, 1e-6).unwrap();
        let cap = |opened: &Body, support: &Body| crate::patch_edges_on_face(opened, &rim, support, top, 1e-6).unwrap();
        let opened = crate::remove_faces(&solid, &[top]).unwrap();
        // A 10 x 10 x 2 block morphed from a square sheet on z = 0 onto the same square at z = 5.
        let sheet_at = |z: f64| {
            use solidcore_record::{Loop2, Region2, Vec2};
            let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
            crate::patch_region(&Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY }, &Region2 { outer: square, holes: vec![] }).unwrap()
        };
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let (low, high) = (sheet_at(0.0), sheet_at(5.0));
        let morph_options = solidcore_ops::morph::MorphOptions { tolerance: 0.05, ..Default::default() };
        let morph = |block: &Body, low: &Body, high: &Body| crate::morph_surface(block, low, 0, high, 0, &morph_options).unwrap();
        let want_morph = morph(&block, &low, &high);
        let (held_block, held_low, held_high) = (held_of(&block), held_of(&low), held_of(&high));
        let want_split = crate::split_faces_where_crossed(&solid, &every, &plane).unwrap();
        let want_blend = [blend(&a, &b, false), blend(&a, &b, true)];
        let want_cap = cap(&opened, &solid);
        let (got_split, got_blend, got_cap, got_morph) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            let opened = crate::remove_faces(&held, &[top]).unwrap();
            (
                crate::split_faces_where_crossed(&held, &every, &plane).unwrap(),
                [blend(&held_a, &held_b, false), blend(&held_a, &held_b, true)],
                cap(&opened, &held),
                morph(&held_block, &held_low, &held_high),
            )
        });
        let ours = |b: &Body| b.held_body().is_some_and(|b| b.as_any().is::<Loopback>());
        assert!(ours(&got_split.0), "split where crossed: the loopback holds the result");
        assert_eq!(got_split.0.face_count(), want_split.0.face_count());
        assert_eq!(got_split.0.history(), want_split.0.history(), "split where crossed: solidcore's history, renumbered");
        assert_eq!((&got_split.1, &got_split.2), (&want_split.1, &want_split.2), "split where crossed: the face map and the faces missed");
        assert_eq!(want_split.2.len(), 2, "the plane misses the top and the bottom");
        for (what, (got, got_gap), (want, want_gap)) in [("blend", &got_blend[0], &want_blend[0]), ("blend stitched", &got_blend[1], &want_blend[1])]
        {
            assert!(ours(got), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
            assert_eq!(got_gap, want_gap, "{what}: the boundary gap");
        }
        assert!(ours(&got_cap), "cap on a face: the loopback holds the result");
        assert_eq!((got_cap.face_count(), got_cap.edge_count()), (want_cap.face_count(), want_cap.edge_count()));
        assert_eq!(got_cap.history(), want_cap.history(), "cap on a face: solidcore's history, renumbered");
        assert!(ours(&got_morph), "morph: the loopback holds the result");
        assert_eq!((got_morph.face_count(), got_morph.edge_count()), (want_morph.face_count(), want_morph.edge_count()));
        let bounds = |b: &Body| crate::measure(b).unwrap().bbox;
        let (got_box, want_box) = (bounds(&got_morph), bounds(&want_morph));
        assert!((got_box.min.z - want_box.min.z).abs() < 1e-9 && (want_box.min.z - 5.0).abs() < 0.1, "morph: the block raised 5: {got_box:?}");
        for body in [&held, &held_a, &held_b, &held_block, &held_low, &held_high] {
            assert!(!body.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
        }
    }

    /// With the loopback registered, sweeps (along a path, along a helix) and lofts (of loops, of
    /// regions, to a point, to a dome) are made by it and held by it, with the faces and the
    /// history solidcore gives the same operation.
    #[test]
    fn a_registered_kernel_sweeps_and_lofts() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        use solidcraft_geom::prelude::*;
        let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)]);
        let region = Region2 { outer: square.clone(), holes: Vec::new() };
        let path = [crate::PathSeg::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(0.0, 0.0, 10.0) }];
        let top = Plane::from_normal(Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let sections =
            [(plane, square.clone()), (top, Loop2::polygon(&[Vec2::new(1.0, 1.0), Vec2::new(3.0, 1.0), Vec2::new(3.0, 3.0), Vec2::new(1.0, 3.0)]))];
        let apex = Vec3::new(2.0, 2.0, 8.0);
        let make = || {
            [
                crate::sweep(&plane, &region, &path).unwrap(),
                crate::loft(&sections).unwrap(),
                crate::sweep_helix(
                    &plane,
                    &Region2 { outer: Loop2::circle(Vec2::new(10.0, 0.0), 1.0), holes: Vec::new() },
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(0.0, 1.0, 0.0),
                    4.0,
                    1.5,
                )
                .unwrap(),
                crate::loft_regions(&[(plane, region.clone()), (top, region.clone())]).unwrap(),
                crate::loft_to_point(&plane, &square, apex).unwrap(),
                crate::loft_to_point_tangent(&plane, &square, apex).unwrap(),
            ]
        };
        let want = make();
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), make);
        let names = ["sweep", "loft", "sweep_helix", "loft_regions", "loft_to_point", "loft_to_point_tangent"];
        for ((what, got), want) in names.iter().zip(&got).zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
    }

    /// With the loopback registered, an extrusion of two regions apart (two bodies), the merged
    /// material of two overlapping ones and a tapered extrusion are made by it and held by it,
    /// with the faces and the history solidcore gives the same operation.
    #[test]
    fn a_registered_kernel_extrudes() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        use solidcraft_geom::prelude::*;
        let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let square = |x: f64, y: f64| Region2 {
            outer: Loop2::polygon(&[Vec2::new(x, y), Vec2::new(x + 4.0, y), Vec2::new(x + 4.0, y + 4.0), Vec2::new(x, y + 4.0)]),
            holes: Vec::new(),
        };
        let apart = [square(0.0, 0.0), square(10.0, 0.0)];
        let overlapping = [square(0.0, 0.0), square(2.0, 2.0)];
        let make = || {
            (
                crate::extrude(&plane, &apart, 0.0, 5.0).unwrap(),
                crate::extrude_planar_regions(&plane, &overlapping, 0.0, 5.0).unwrap(),
                crate::extrude_tapered(&plane, &apart[0], 5.0, 1.0, 0.1, solidcraft_kernel_api::DraftCorner::default()).unwrap(),
            )
        };
        let (want_apart, want_material, want_tapered) = make();
        let (got_apart, got_material, got_tapered) = crate::held_kernel::with(Arc::new(LoopbackKernel), make);
        assert_eq!((got_apart.len(), want_apart.len()), (2, 2), "one body per region apart");
        let pairs = got_apart.iter().zip(&want_apart).map(|(g, w)| ("extrude", g, w));
        for (what, got, want) in pairs.chain([("extrude_material", &got_material, &want_material), ("extrude_tapered", &got_tapered, &want_tapered)])
        {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.exact_bounds().unwrap(), want.exact_bounds().unwrap(), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
    }

    /// With the loopback registered, its extrusions carry the construction sources solidcore
    /// gives its own (each wall's drawn segment, a line's wall plane, each cap's region), read
    /// from the history it gives: a square with a round hole, a circle, and sides of collinear
    /// lines swept whole.
    #[test]
    fn a_registered_kernels_extrusions_carry_construction_sources() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 3.0), ..Plane::XY };
        let holed = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![Loop2::circle(Vec2::new(5.0, 5.0), 2.0)],
        };
        let disc = Region2 { outer: Loop2::circle(Vec2::new(30.0, 0.0), 3.0), holes: Vec::new() };
        // A bottom side drawn as two lines in a row.
        let split_side = Region2 {
            outer: Loop2::polygon(&[Vec2::new(50.0, 0.0), Vec2::new(53.0, 0.0), Vec2::new(56.0, 0.0), Vec2::new(56.0, 4.0), Vec2::new(50.0, 4.0)]),
            holes: Vec::new(),
        };
        let regions = [holed, disc, split_side];
        let make = || {
            (
                crate::extrude(&plane, &regions, 0.0, 5.0).unwrap(),
                crate::extrude_whole_sides(&plane, &regions[2..], -1.0, 4.0, &|_, _| false).unwrap(),
            )
        };
        let (want, want_whole) = make();
        let (got, got_whole) = crate::held_kernel::with(Arc::new(LoopbackKernel), make);
        assert_eq!(got.len(), 3);
        for (what, got, want) in got.iter().zip(&want).map(|(g, w)| ("extrude", g, w)).chain([("extrude whole sides", &got_whole[0], &want_whole[0])])
        {
            assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
            assert!(want.face_sources().is_some_and(|s| s.iter().all(Option::is_some)), "{what}: solidcore names every face");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: solidcore's construction sources");
        }
    }

    /// With the loopback registered, its primitives carry the history and construction sources
    /// solidcore gives its own: a box whose far corner is a sum that does not come out exact
    /// (`2.4 + 4.0`, whose top face the kernel puts at 6.3999999999999995), a cylinder and a
    /// sphere. A box cut from a lid flush with its top then names its faces as solidcore's does.
    #[test]
    fn a_registered_kernels_primitives_carry_construction_sources() {
        let v = Vec3::new;
        let make = || {
            let lid = crate::box_solid(v(100.0, 0.0, 0.0), v(176.8, 89.3, 2.4)).unwrap();
            let window = crate::box_solid(v(127.4, 84.0, 2.4), v(127.4 + 22.0, 84.0 + 6.0, 2.4 + 4.0)).unwrap();
            let cut = crate::boolean(&lid, &window, crate::BoolOp::Cut).unwrap().unwrap();
            let rod = crate::cylinder(v(1.0, 2.0, 0.3), v(0.0, 0.6, 0.8), 1.7, 9.1).unwrap();
            let ball = crate::sphere(v(0.1, 0.2, 0.3), 2.9).unwrap();
            [window, cut, rod, ball]
        };
        let want = make();
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), make);
        for (what, got, want) in ["box", "cut flush", "cylinder", "sphere"].into_iter().zip(&got).zip(&want).map(|((w, g), x)| (w, g, x)) {
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: solidcore's construction sources");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history");
        }
        assert!(got[0].held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "the loopback holds the box");
        assert!(want[0].face_sources().is_some_and(|s| s.iter().all(Option::is_some)), "solidcore names every face of its box");
    }

    /// With the loopback registered, a revolution (a part turn and a full turn, as drawn and
    /// with arcs joined) is made by it and held by it, with the faces and the history solidcore
    /// gives the same operation.
    #[test]
    fn a_registered_kernel_revolves() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let plane = Plane::XZ;
        let profile = Region2 {
            outer: Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 3.0), Vec2::new(2.0, 3.0)]),
            holes: Vec::new(),
        };
        let (o, d) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0));
        let make = || {
            vec![
                ("quarter", crate::revolve(&plane, std::slice::from_ref(&profile), o, d, std::f64::consts::FRAC_PI_2).unwrap()),
                ("whole", crate::revolve_whole(&plane, std::slice::from_ref(&profile), o, d, std::f64::consts::TAU).unwrap()),
                ("joining arcs", crate::revolve_joining_arcs(&plane, std::slice::from_ref(&profile), o, d, 1.0).unwrap()),
            ]
        };
        let want = make();
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), make);
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert_eq!(got.len(), want.len(), "{what}");
            for (got, want) in got.iter().zip(want) {
                assert!(got.held_body().is_some_and(|b| b.as_any().is::<Loopback>()), "{what}: the loopback holds the result");
                assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
                assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
            }
        }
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
    /// renumbers none and the model names its faces from geometry.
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
        assert_eq!(form.face_sources.as_deref(), Some(&*sources));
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

    #[test]
    fn a_body_held_already_is_held_as_it_is() {
        let held = hold(boxed());
        let again = hold(held.clone());
        assert!(again.same(&held));
    }
}
