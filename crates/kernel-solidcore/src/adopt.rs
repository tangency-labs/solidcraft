//! A body another kernel made, adopted as solidcore names its own: the router asks a registered
//! kernel (`crates/kernel`'s `held_kernel`) for an operation and hands what it made here, so the
//! body carries the history, construction sources and names solidcore gives the same operation.
//! Nothing here chooses or names a kernel; each function takes the held body it is given.

use std::sync::Arc;

use solidcore_record::{Plane, Region2, Vec3};
use solidcraft_kernel_api::{BoolOp, ExtrudeSides, HeldBody, HeldSplitTool, Primitive};

use crate::SplitTool;

use crate::Result;
use crate::body::Body;

/// `made`, held, and what its kernel has to say about it given to the work under way
/// ([`solidcraft_kernel_api::asked::noting`]).
fn taken(made: Arc<dyn HeldBody>) -> Body {
    let notes = made.notes();
    for note in &notes {
        let at: String = note.at.iter().map(|place| format!(" [{place}]")).collect();
        log::info!("{} notes on the body it made: {}{at}", made.backend(), note.text);
    }
    solidcraft_kernel_api::asked::noted(notes);
    Body::held(made)
}

/// What a registered kernel's own reader read of a STEP file ([`solidcraft_kernel_api::StepImporter`]):
/// each body as [`made_from_nothing`], in the file's colours, with its faces' places in the file in the
/// order this crate numbers the faces. A part of triangles is a mesh body.
///
/// # Errors
/// A body's history does not check, or its faces are not each named once: also where its kernel gives
/// no topology to name them by.
pub fn imported(read: solidcraft_kernel_api::HeldImport) -> Result<crate::StepImport> {
    use solidcraft_kernel_api::ReadForm;
    let paints: Vec<Option<crate::Paint>> = read.bodies.iter().map(|b| b.body.paint.clone()).collect();
    let mut import = read.with_bodies(crate::ImportChecks::default(), |body| match body.form {
        ReadForm::Held(held) => made_from_nothing(held),
        ReadForm::Mesh { points, triangles } => crate::mesh_body(&points, &triangles),
    })?;
    for (b, mut paint) in import.bodies.iter_mut().zip(paints) {
        if b.body.is_mesh() {
            b.body = crate::step_in::looking(b.body.clone(), b.color, paint, b.source_item, &b.face_origin);
            continue;
        }
        let unnamed = |kernel: solidcraft_kernel_api::BackendId| {
            crate::KernelError::Internal(format!("{kernel} doesn't say of each face of {} where it is in the file", b.name))
        };
        let Some(held) = b.body.held_body() else { return Err(unnamed(solidcraft_kernel_api::BackendId("a kernel"))) };
        let topology = held.topology().transpose()?.ok_or_else(|| unnamed(held.backend()))?;
        let listed: std::collections::HashMap<u64, usize> = topology.faces.iter().enumerate().map(|(at, face)| (face.id, at)).collect();
        let all: Vec<usize> = (0..topology.faces.len()).collect();
        let order = b.body.held_face_ids(held.backend().0, &all).map(|ids| ids.iter().filter_map(|id| listed.get(id).copied()).collect::<Vec<_>>());
        let named = b.face_origin.len() == all.len() && b.face_numbers.as_ref().is_none_or(|n| n.len() == all.len());
        let order = order.filter(|order| named && order.len() == all.len()).ok_or_else(|| unnamed(held.backend()))?;
        b.face_origin = order.iter().filter_map(|&at| b.face_origin.get(at).copied()).collect();
        b.face_numbers = b.face_numbers.as_ref().map(|numbers| order.iter().filter_map(|&at| numbers.get(at).copied()).collect());
        let place: std::collections::HashMap<usize, usize> = order.iter().enumerate().map(|(here, &there)| (there, here)).collect();
        for face in paint.iter_mut().flat_map(|paint| &mut paint.faces) {
            face.face = *place.get(&face.face).ok_or_else(|| unnamed(held.backend()))?;
        }
        b.body = crate::step_in::looking(b.body.clone(), b.color, paint, b.source_item, &b.face_origin);
    }
    Ok(import)
}

/// What the kernels say of the bodies of `import`, given to the work under way again: a reading that is
/// kept and taken a second time says it to that work too.
pub fn noted_again(import: &crate::StepImport) {
    solidcraft_kernel_api::asked::noted(import.bodies.iter().filter_map(|b| b.body.held_body()).flat_map(|held| held.notes()).collect());
}

/// A body the registered kernel made from no operands, held, with its history renumbered and
/// checked over none.
pub fn made_from_nothing(made: Arc<dyn HeldBody>) -> Result<Body> {
    let result = taken(made);
    match result.kernel_history(Some(&[])) {
        Some(Ok(history)) => result.with_history(history, &[]),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    }
}

/// A body the registered kernel made from `body` (a fillet of it, say), held, with its history
/// renumbered and checked over `[body]`: through the import's ids when the kernel imported
/// `body` for the operation ([`import`]).
///
/// # Errors
/// The history the kernel gives does not check.
pub fn made_from(made: Arc<dyn HeldBody>, body: &Body) -> Result<Body> {
    let result = taken(made);
    match result.kernel_history(Some(&[body])) {
        Some(Ok(history)) => result.with_history(history, &[body]),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    }
    .map(|made| made.inherit_split_lines(&[body]))
}

/// A body the registered kernel made from `body` in a later step of the operation that made `body`
/// itself from no operands (a loft kept between two of its sections), held, with its history
/// carried back to what `body` was made from, as solidcore's own step has it.
///
/// # Errors
/// The history the kernel gives does not check.
pub fn made_on(made: Arc<dyn HeldBody>, body: &Body) -> Result<Body> {
    Ok(crate::record::after(made_from(made, body)?, body, &[]))
}

/// A body the registered kernel made from all of `bodies` (a stitch of them, say), held, with its
/// history renumbered and checked over `bodies`.
///
/// # Errors
/// The history the kernel gives does not check.
pub fn made_of(made: Arc<dyn HeldBody>, bodies: &[&Body]) -> Result<Body> {
    let result = taken(made);
    match result.kernel_history(Some(bodies)) {
        Some(Ok(history)) => result.with_history(history, bodies),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    }
    .map(|made| made.inherit_split_lines(bodies))
}

/// What the registered kernel found for `prism` run To Next among those of `bodies` it was asked
/// about (`given`: their positions in `bodies`, least first), as [`crate::extrude_to_next`] gives it:
/// every body by its position in `bodies` and every face by its index, and the kept solid's history
/// over `[prism, bodies…]`, all of them.
///
/// # Errors
/// The kernel names a body it was not asked about or a face that body doesn't have, or the history
/// it gives does not check.
pub fn to_next(
    found: solidcraft_kernel_api::HeldToNextEnd,
    kernel: &str,
    prism: &Body,
    bodies: &[&Body],
    given: &[usize],
) -> Result<crate::ToNextEnd> {
    use crate::ToNextEnd;
    use solidcraft_kernel_api::HeldToNextEnd as Found;
    let position = |k: usize| {
        given.get(k).copied().ok_or_else(|| crate::KernelError::Failed(format!("the kernel {kernel} names a body To Next that it was not given")))
    };
    let on = |k: usize, id: u64| {
        let at = position(k)?;
        let face = bodies.get(at).and_then(|body| (0..body.face_count()).find(|&f| face_ids(body, kernel, &[f]).is_some_and(|ids| ids == [id])));
        face.map(|face| (at, face))
            .ok_or_else(|| crate::KernelError::Failed(format!("the kernel {kernel} names a face To Next that its body doesn't have")))
    };
    Ok(match found {
        Found::Stopped { body, hit, inside } => {
            let asked: Vec<&Body> = std::iter::once(prism).chain(given.iter().filter_map(|&at| bodies.get(at).copied())).collect();
            let all: Vec<&Body> = std::iter::once(prism).chain(bodies.iter().copied()).collect();
            let mut kept = Body::held(body).with_color(prism.color());
            if let Some(history) = kept.kernel_history(Some(&asked)) {
                // Operand 0 is the prism, the others the bodies the kernel was given.
                let operand = |k: usize| k.checked_sub(1).and_then(|k| given.get(k)).map_or(k, |at| at + 1);
                let history = history?;
                let history = crate::history::History {
                    operands: all.len(),
                    faces: history
                        .faces
                        .into_iter()
                        .map(|f| crate::history::FaceProv { origins: f.origins.into_iter().map(|o| o.map_operand(operand)).collect(), ..f })
                        .collect(),
                    edges: history
                        .edges
                        .into_iter()
                        .map(|e| crate::history::EdgeProv { origins: e.origins.iter().map(|o| o.map_operand(operand)).collect(), ..e })
                        .collect(),
                };
                kept = kept.with_history(history, &all)?;
            }
            ToNextEnd::Stopped { body: Box::new(kept), hit: hit.into_iter().map(position).collect::<Result<_>>()?, inside }
        }
        Found::Missed { near } => ToNextEnd::Missed { near },
        Found::RunsOnPast { body, face } => {
            let (body, face) = on(body, face)?;
            ToNextEnd::RunsOnPast { body, face }
        }
        Found::Unproved { body, face } => {
            let (body, face) = on(body, face)?;
            ToNextEnd::Unproved { body, face }
        }
        Found::Mixed => ToNextEnd::Mixed,
        Found::NoBody => ToNextEnd::NoBody,
    })
}

/// A straight wall the registered kernel made ([`solidcraft_kernel_api::HeldKernel::straight_wall`]),
/// held, with what each of its faces is, in face order. It has no history: these say what its faces
/// are.
///
/// # Errors
/// The kernel doesn't say what each face is, once.
pub fn wall(made: &solidcraft_kernel_api::HeldWall, kernel: &str) -> Result<(Body, Vec<cad_geom::plane_geom::WallFace>)> {
    let body = Body::held(made.wall.clone());
    let what = |f: usize| {
        let ids = face_ids(&body, kernel, &[f])?;
        let mut named = made.faces.iter().filter(|(id, _)| ids == [*id]);
        let (_, face) = named.next()?;
        named.next().is_none().then_some(*face)
    };
    let faces = (0..body.face_count()).map(what).collect::<Option<Vec<_>>>();
    match faces.filter(|faces| faces.len() == made.faces.len()) {
        Some(faces) => Ok((body, faces)),
        None => Err(crate::KernelError::Failed(format!("the kernel {kernel} doesn't say what each face of a wall is, once"))),
    }
}

/// Another kernel's join of `bodies` (apart from each other) into one body of several pieces
/// (`made`), adopted as [`made_of`], with what solidcore's join keeps on its result: each face's
/// construction source and whether it is unchecked, from the face of the piece it is (by the
/// history), and the pieces' regularization protection. `with_history` keeps the history after, as
/// solidcore's join of a union keeps it ([`crate::join_apart`]); solidcore's plain join of pieces
/// keeps none ([`crate::ops::join_pieces`]), so the result names its faces as solidcore's does.
///
/// # Errors
/// The history the kernel gives does not check.
pub fn joined_pieces(made: Arc<dyn HeldBody>, bodies: &[&Body], with_history: bool) -> Result<Body> {
    use crate::history::FaceOrigin;
    let mut body = made_of(made, bodies)?;
    body.regularization_protected = bodies.iter().any(|b| b.regularization_protected);
    if bodies.iter().any(|b| b.face_sources().is_some()) {
        let sources = body.history().map(|history| {
            let source = |f: usize| match history.faces.get(f).map(|p| p.origins.as_slice()) {
                Some([FaceOrigin::Face { operand, face }]) => bodies.get(*operand)?.face_sources()?.get(*face)?.clone(),
                _ => None,
            };
            (0..body.face_count()).map(source).collect::<Vec<_>>()
        });
        match sources {
            Some(sources) if sources.iter().any(Option::is_some) => body = body.with_face_sources(Some(Arc::new(sources))),
            Some(_) => {}
            None => log::warn!("join pieces: the registered kernel gives no history; the faces have no construction sources"),
        }
    }
    if let Some(unchecked) = body.history().map(|h| crate::rigor::unchecked_from(h, bodies)) {
        body = body.with_unchecked_faces(unchecked);
    }
    if !with_history {
        body.history = None;
        body.rounds = None;
    }
    Ok(body)
}

/// A morph's options as the kernel interface spells them, `faces` the kernel's ids of the target
/// faces it moves (none: every face).
pub fn held_morph(options: &solidcraft_kernel_api::op_values::MorphOptions, faces: Option<Vec<u64>>) -> solidcraft_kernel_api::HeldMorph {
    use solidcraft_kernel_api::op_values::{MorphMapMode, MorphProjection};
    solidcraft_kernel_api::HeldMorph {
        along: match options.projection {
            MorphProjection::Normal => None,
            MorphProjection::Direction(d) => Some(d),
        },
        translate: matches!(options.map_mode, MorphMapMode::Translate),
        scale: options.scale,
        flip_u: options.flip_u,
        flip_v: options.flip_v,
        swap_uv: options.swap_uv,
        tolerance: options.tolerance,
        faces,
    }
}

/// Another kernel's shell of `body` (`open` faces, `thickness`), adopted as [`made_from`], with
/// what solidcore's shell keeps on its result beside the shape (`polyhedron::shell`), read from
/// the body and the result's faces: the lines its faces were split along on purpose, and the outer
/// and inner shell roles of its planar walls.
///
/// # Errors
/// The history the kernel gives does not check, or the walls' roles do not read.
pub fn shell(body: &Body, open: &[Vec3], thickness: f64, made: Arc<dyn HeldBody>) -> Result<Body> {
    made_from(made, body)?.inherit_split_lines(&[body]).with_shell_planar_sources(body, thickness, open)
}

/// The pieces another kernel made of `body` (a split's parts), each adopted as [`made_from`].
///
/// # Errors
/// A piece's history does not check.
pub fn pieces(made: Vec<Arc<dyn HeldBody>>, body: &Body) -> Result<Vec<Body>> {
    made.into_iter().map(|m| made_from(m, body)).collect()
}

/// What solidcore's record of `body` does not hold of it, by its own face and edge indices, where its
/// kernel gives no record and solidcore read it from the neutral model: a round that crossed as its
/// spline, say. Nothing before the record is first read, and for any other body.
pub fn record_not_kept(body: &Body) -> &[solidcraft_kernel_api::NotKept] {
    match &body.record {
        crate::body::RecordCell::Held(cell) => cell.not_kept(),
        crate::body::RecordCell::Ready(_) | crate::body::RecordCell::Moved(_) => &[],
    }
}

/// A body a kernel took over for an operation the route sends it ([`import`]), from its record or
/// from the neutral model: the body as that kernel holds it. Kept with the record it came from while
/// that lives, so the result's history ([`made_from`] and the rest) and the faces an operation names
/// ([`face_ids`]) read the import's ids of the record's faces and edges.
#[derive(Clone, Debug)]
pub struct Import(Arc<crate::held::Exchanged>);

impl Import {
    /// The body as the kernel holds it, to ask it for the operation.
    pub fn held(&self) -> &dyn HeldBody {
        &*self.0.cell.body
    }

    /// What did not cross whole, by the body's own face and edge indices: a round that crossed as
    /// its spline, say. Nothing for a body imported from its record.
    pub fn not_kept(&self) -> &[solidcraft_kernel_api::NotKept] {
        &self.0.not_kept
    }
}

/// `body` (solidcore's, or one another kernel holds) imported into `kernel` from its record
/// ([`solidcraft_kernel_api::HeldKernel::import`]), and whether this call made the import. Each
/// body (with its clones, which share its record) is imported into each kernel once, the first
/// time it is asked for, and kept by the record's identity while the record lives
/// ([`crate::held::imports`]). Another kernel's body is imported from the record it exports,
/// which is in canonical order (the body's own face and edge indices), so the import's ids map to
/// those exactly as a solidcore record's do. A kernel that imports no record is handed the body in
/// the neutral model ([`solidcraft_kernel_api::HeldKernel::from_neutral`]), and what did not cross
/// whole is named ([`Import::not_kept`]). `Ok(None)` when the kernel takes neither (or the
/// body has no faces: a mesh); an error when the export or the import failed, panicked or maps
/// the body's faces and edges other than one to one ([`crate::held::Exchanged::of`]). An error is
/// kept as an import is, so the kernel is not asked again; one that was stopped is not. Which
/// kernel to import into, and when, is the router's call.
pub fn import(body: &Body, kernel: &dyn solidcraft_kernel_api::HeldKernel) -> (std::result::Result<Option<Import>, String>, bool) {
    if body.is_mesh() {
        return (Ok(None), false);
    }
    let stopped = std::cell::Cell::new(false);
    let import = || {
        let made = crate::guard("import into a routed kernel", || {
            // Another kernel's body exports its record here (a read, counted where it is made).
            let record = body.record.arc();
            body.record_failed("import into a routed kernel")?;
            let exported = solidcraft_kernel_api::Exported { record: (**record).clone(), history: None };
            if let Some(imported) = solidcraft_kernel_api::asked::bypassed(|| kernel.import(&exported)) {
                return crate::held::Exchanged::of(imported.map_err(crate::crossing::failed)?, record).map(|e| Some(Arc::new(e)));
            }
            let Some(crossed) = crate::crossing::crossed(body, kernel)? else { return Ok(None) };
            let exchanged = crate::held::Exchanged::numbered(crossed.imported, record.faces.len(), record.edges.len())?;
            Ok(Some(Arc::new(crate::held::Exchanged { not_kept: crossed.not_kept, ..exchanged })))
        });
        made.map_err(|e| {
            stopped.set(matches!(e, crate::KernelError::Stopped(_)));
            e.to_string()
        })
    };
    let (made, fresh) = crate::held::imports::imported(kernel.backend().0, &body.record, import);
    if stopped.get() {
        crate::held::imports::forget(kernel.backend().0, &body.record);
    }
    (made.map(|m| m.map(Import)), fresh)
}

/// What `kernel` imported `body` as before ([`import`]), if it did: for tests that an import is
/// made once and kept.
#[doc(hidden)]
pub fn kept_import(body: &Body, kernel: &str) -> Option<Import> {
    crate::held::imports::of(kernel, &body.record).map(Import)
}

/// The ids kernel `kernel` gives faces `faces` of `body` (in `body`'s face order): when it holds
/// the body, or imported it ([`import`]). `None` when it does neither, or its ids do not give them
/// (that kernel cannot take the operation then).
pub fn face_ids(body: &Body, kernel: &str, faces: &[usize]) -> Option<Vec<u64>> {
    body.held_face_ids(kernel, faces)
}

/// `tool` as kernel `kernel` names it ([`HeldSplitTool`]), a face tool's body as `sheet` (the
/// sheet as that kernel holds it, its own or imported): `None` when it is a face of a body that
/// kernel neither holds nor imported, or whose ids do not give the face (the kernel cannot take it
/// then: solidcore splits, counted).
pub fn split_tool<'a>(tool: &'a SplitTool, sheet: Option<&'a dyn HeldBody>, kernel: &str) -> Option<HeldSplitTool<'a>> {
    Some(match tool {
        SplitTool::Plane(p) => HeldSplitTool::Plane(*p),
        SplitTool::Face { body, face } => HeldSplitTool::Face { body: sheet?, face: body.held_face_ids(kernel, &[*face])?.first().copied()? },
        SplitTool::Curves { plane, curves, along, one_curve } => HeldSplitTool::Curves { plane: *plane, curves, along: *along, one_curve },
        SplitTool::Curves3d { wires } => HeldSplitTool::Curves3d { wires },
    })
}

/// Another kernel's split of `body`'s faces, adopted as [`made_from`], with the face of `body`
/// each face of it came from, read from the history the router renumbered.
///
/// # Errors
/// The history does not check, or does not map each face to one face of the body.
pub fn split_faces(made: Arc<dyn HeldBody>, body: &Body) -> Result<(Body, Vec<usize>)> {
    let split = made_from(made, body)?;
    let map = split_map(&split)?;
    // What solidcore's split keeps beside the shape: the lines the faces were split along, so
    // the pieces stay apart.
    let history = split.history.clone().ok_or_else(|| crate::KernelError::Failed("a held split gives no history to map its faces by".into()))?;
    let split = crate::splitface::with_split_boundary(split, body, &history)?;
    Ok((split, map))
}

/// [`split_faces`] of a split that left whole the faces the tool missed, which the kernel names
/// by its ids (`missed`, each one of `ids`, the ids of `faces`), given back in `body`'s face
/// order.
///
/// # Errors
/// As [`split_faces`], or a face left whole that was not given.
pub fn split_faces_where_crossed(
    made: Arc<dyn HeldBody>,
    missed: &[u64],
    body: &Body,
    faces: &[usize],
    ids: &[u64],
) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    let (split, map) = split_faces(made, body)?;
    let missed = missed
        .iter()
        .map(|m| {
            ids.iter()
                .position(|id| id == m)
                .and_then(|i| faces.get(i).copied())
                .ok_or_else(|| crate::KernelError::Failed("a held split leaves whole a face it was not given".into()))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((split, map, missed))
}

/// Which face of `body` each face of `split` (a split of its faces) came from, read from the
/// history the router renumbered: a piece of a face is Split from it, any other face Kept.
fn split_map(split: &Body) -> Result<Vec<usize>> {
    use crate::history::FaceOrigin;
    let history = split.history().ok_or_else(|| crate::KernelError::Failed("a held split gives no history to map its faces by".into()))?;
    history
        .faces
        .iter()
        .map(|f| match f.origins[..] {
            [FaceOrigin::Face { operand: 0, face }] => Ok(face),
            _ => Err(crate::KernelError::Failed("a held split gives a face that is not one face of the body".into())),
        })
        .collect()
}

/// Several bodies the registered kernel made from no operands (the bodies of a revolution, one
/// per region), each adopted as [`made_from_nothing`].
///
/// # Errors
/// A body's history does not check.
pub fn made_each_from_nothing(made: Vec<Arc<dyn HeldBody>>) -> Result<Vec<Body>> {
    made.into_iter().map(made_from_nothing).collect()
}

/// Another kernel's extrusion of `regions` on `plane` from `start` to `end` (one body per region,
/// in their order), adopted: each body as [`made_from_nothing`], with the construction sources
/// solidcore gives its own extrusion's faces, read from the history the kernel gave
/// ([`crate::smlib_sweeps::extrusion_sources`]). A body with no history, or bodies that are not
/// one per region, keep none (logged): sources are never guessed.
///
/// # Errors
/// A body's history does not check.
pub fn extrusion(
    plane: &Plane,
    regions: &[Region2],
    start: f64,
    end: f64,
    sides: ExtrudeSides<'_>,
    made: Vec<Arc<dyn HeldBody>>,
) -> Result<Vec<Body>> {
    let bodies = made_each_from_nothing(made)?;
    let one_curve = match sides {
        ExtrudeSides::AsDrawn => None,
        ExtrudeSides::Whole(f) => Some(f),
    };
    let plans = match crate::build::extrusion_plans(plane, regions, start, end, one_curve, Ok) {
        Ok(plans) if plans.len() == bodies.len() => plans,
        Ok(plans) => {
            log::warn!("extrude: {} bodies for {} regions from the registered kernel; they have no construction sources", bodies.len(), plans.len());
            return Ok(bodies);
        }
        Err(e) => {
            log::warn!("extrude: the registered kernel's profiles do not plan ({e}); its bodies have no construction sources");
            return Ok(bodies);
        }
    };
    Ok(bodies
        .into_iter()
        .zip(plans)
        .map(|(body, x)| {
            let Some(history) = body.history() else { return body };
            match crate::smlib_sweeps::extrusion_sources(history, plane, &x.pieces, x.region, x.from, x.distance) {
                Ok(sources) => body.with_face_sources(Some(Arc::new(sources))),
                Err(e) => {
                    log::warn!("extrude: the registered kernel's faces have no construction sources ({e})");
                    body
                }
            }
        })
        .collect())
}

/// A cut or an intersection of `a` by a tool `b` apart from it (their boxes, grown by the
/// tolerances, do not meet), as solidcore's boolean has it (`ops::boolean`): a cut leaves the body
/// itself, with everything it carries, an intersection nothing. No kernel is asked to intersect
/// what cannot meet. Only that test says so: a kernel's result whose history keeps every face of
/// the body is still its own answer (a cut by a tool through material cut away already makes its
/// edges again). `None` for a union, or bodies that may meet.
pub fn boolean_apart(a: &Body, b: &Body, op: BoolOp) -> Option<Result<Option<Body>>> {
    if !matches!(op, BoolOp::Cut | BoolOp::Intersect) {
        return None;
    }
    match crate::ops::apart(a, b) {
        Ok(true) => {
            let left = match op {
                BoolOp::Cut => Some(crate::boolean_record::operand(a, 0, &crate::record::counts(&[a, b]))),
                _ => None,
            };
            Some(crate::ops::with_operand_roles(a, b, op, Ok(left)))
        }
        Ok(false) => None,
        Err(e) => Some(Err(e)),
    }
}

/// Another kernel's boolean of `a` and `b` (`made`; `None`: nothing left), adopted: with its
/// history renumbered and checked over `[a, b]`, and what solidcore's boolean keeps on its result
/// beside the shape, read from the operands as the model holds them and the result's history:
/// their regularization protection, the lines their faces were split along on purpose, imported
/// faces' identities and the planar construction and shell roles on supports the result kept.
/// The kernel made the shape from its own forms of the operands, which know none of what the
/// model set on them after.
///
/// # Errors
/// The history the kernel gives does not check.
pub fn boolean(a: &Body, b: &Body, op: BoolOp, made: Option<Arc<dyn HeldBody>>) -> Result<Option<Body>> {
    let Some(made) = made else { return Ok(None) };
    let body = taken(made);
    let body = match body.kernel_history(Some(&[a, b])) {
        Some(Ok(history)) => body.with_history(history, &[a, b])?,
        Some(Err(e)) => return Err(e),
        None => body,
    };
    crate::ops::with_operand_roles(a, b, op, Ok(Some(body)))
}

/// Another kernel's union of `bodies` in one operation (`made`), adopted as [`made_of`], with
/// what solidcore's union keeps on its result beside the shape (`ops::with_union_roles`).
///
/// # Errors
/// The history the kernel gives does not check.
pub fn union_all(made: Arc<dyn HeldBody>, bodies: &[&Body]) -> Result<Body> {
    crate::ops::with_union_roles(made_of(made, bodies)?, bodies)
}

/// Another kernel's primitive `p`, adopted: with the history the kernel gives, renumbered and
/// checked over no operands as any body it makes from nothing, and named as solidcore names its
/// own.
///
/// # Errors
/// The history the kernel gives does not check, or the faces do not name as solidcore's do.
pub fn primitive(p: &Primitive, made: Arc<dyn HeldBody>) -> Result<Body> {
    let body = made_from_nothing(made)?;
    match *p {
        Primitive::Box { a, b } => Ok(with_box_sources(body, a, b)),
        _ => named_primitive(p, body),
    }
}

/// A registered kernel's box from `a` to `b` with the construction sources solidcore gives its
/// own box's faces, each found by the plane the kernel gives it: square to an axis, at the box's
/// low or high end of it within the body's tolerance (a kernel puts a face at the end it reaches:
/// the top of a box from z 2.4 asked 4.0 tall is at 6.3999999999999995, where its corner says
/// 6.4). A box whose faces are not six such planes, one at each end of each axis, keeps none.
fn with_box_sources(body: Body, a: Vec3, b: Vec3) -> Body {
    use solidcraft_geom::prelude::*;
    let (lo, hi) = (a.min(b), a.max(b));
    let tolerance = body.tolerance();
    let along = |v: Vec3| [v.x, v.y, v.z];
    // A box face lies square to the axis its plane does not run along, at the box's low or high
    // end of it.
    let role = |f: usize| {
        let p = body.planar_face(f)?;
        let (x, y, at) = (along(p.x), along(p.y), along(p.origin));
        let axis = (0..3).find(|&k| x[k] == 0.0 && y[k] == 0.0)?;
        let near = |end: Vec3| (at[axis] - along(end)[axis]).abs() <= tolerance;
        let high = match (near(hi), near(lo)) {
            (true, false) => true,
            (false, true) => false,
            _ => return None,
        };
        Some((u8::try_from(axis).ok()?, high))
    };
    let roles: Option<Vec<(u8, bool)>> = (0..body.face_count()).map(role).collect();
    match roles {
        Some(roles) if roles.len() == 6 && roles.iter().collect::<std::collections::HashSet<_>>().len() == 6 => {
            let sources = roles.into_iter().map(|(axis, high)| Some(crate::build::box_face_source(axis, high, lo, hi))).collect();
            body.with_face_sources(Some(std::sync::Arc::new(sources)))
        }
        _ => {
            log::warn!("box: the registered kernel's faces are not a box's six planes; they have no construction sources");
            body
        }
    }
}

/// Another kernel's primitive with the history and construction sources solidcore gives its own:
/// a cylinder's wall and caps, a sphere's or torus's faces swept from its one profile segment. A
/// box or a wedge keeps what came back.
pub fn named_primitive(p: &Primitive, body: Body) -> Result<Body> {
    match *p {
        Primitive::Cylinder { base, axis, radius, height } => {
            let c = crate::build::cylinder_plan(base, axis, radius, height)?;
            crate::smlib_sweeps::name_cylinder(body, &c.plane, c.lo, c.hi, &c.region)
        }
        Primitive::Sphere { .. } | Primitive::Torus { .. } => crate::smlib_sweeps::name_revolved_primitive(body),
        Primitive::Box { .. } | Primitive::Wedge { .. } => Ok(body),
    }
}

/// A sweep path as the kernel interface's plain data, span for span, to ask a kernel with.
pub fn sweep_path(path: &[crate::PathSeg]) -> Vec<solidcraft_kernel_api::PathSpan> {
    crate::sweep_api::spans(path)
}

/// A path through 3D sketch curves as the kernel interface's plain data, piece for piece, to ask
/// a kernel with.
pub fn point_path(path: &crate::PointPath) -> solidcraft_kernel_api::PointPath {
    crate::sweep_api::point_path(path)
}

/// The segments a sweep follows along a path through 3D sketch curves: each spline as its
/// spans, each polyline as the lines between its points.
///
/// # Errors
/// A path with no segment, or one that is not finite.
pub fn point_path_segs(path: &crate::PointPath) -> crate::Result<Vec<crate::PathSeg>> {
    crate::point_path::path_segs(path)
}

/// The lines a sweep follows along a 3D polyline through `points`, repeated points dropped.
///
/// # Errors
/// A path of fewer than 2 or more than 100 000 points, or a point that is not finite.
pub fn polyline_path(points: &[solidcore_record::Vec3]) -> crate::Result<Vec<crate::PathSeg>> {
    let pts = crate::sweep_path::clean(points)?;
    Ok(pts.windows(2).map(|w| crate::PathSeg::Line { a: w[0], b: w[1] }).collect())
}
