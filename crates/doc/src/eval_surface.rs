//! Evaluation of the surface features: Patch, Stitch, Thicken, Trim, Extend, Surface Extrude,
//! Revolve, Sweep and Loft, Offset, Ruled, Untrim, Unstitch and Reverse Normal (kernel `surfaces`,
//! `surface_offset`, `surface_ruled`, `surface_untrim`).

use super::edge_picks::{Doubts, Held, Redefined, followed, kept_at};
use super::*;
use crate::persistent_name::by_number;
use crate::{FaceAt, FilletTrim, RuledCorners, RuledMode, SheetSection, UntrimFace};
use cad_values::Seg2;

/// Qualify the portable result, which can differ from the native body checked
/// before export. A bad edge lift must leave the source and timeline intact.
fn qualify_refined_thicken(body: &Body) -> Result<()> {
    if body.is_surface() || body.is_mesh() {
        return Err(DocError::Invalid("Thicken did not produce a closed solid from the refined Form".into()));
    }
    let validity = kernel::validity(body);
    if let Err(error) = validity.record {
        return Err(DocError::Invalid(format!("Thicken produced an invalid solid from the refined Form ({error})")));
    }
    match validity.smlib {
        Some(kernel::SmlibCheck::Valid) => Ok(()),
        Some(kernel::SmlibCheck::Invalid(error)) => {
            Err(DocError::Invalid(format!("Thicken produced an invalid solid from the refined Form ({error})")))
        }
        Some(kernel::SmlibCheck::NotSupported(error)) => {
            Err(DocError::Invalid(format!("Thicken could not validate the refined Form solid ({error})")))
        }
        None => Err(DocError::Invalid("Thicken could not validate the refined Form solid".into())),
    }
}

/// How long [`walls_open_where_faces_meet`] tries the faces of a sheet: no more are tried after it.
/// Shorter in the browser, where the work holds up the page and nothing can cancel it.
const FACES_TRIED_FOR: web_time::Duration = web_time::Duration::from_millis(if cfg!(target_arch = "wasm32") { 300 } else { 2000 });

thread_local! {
    /// The limit in place of [`FACES_TRIED_FOR`] ([`trying_faces_for`]).
    static TRIED_FOR: std::cell::Cell<web_time::Duration> = const { std::cell::Cell::new(FACES_TRIED_FOR) };
    /// The [`Wording`] this thread's work is in: whether it leaves the tries to a later run, and
    /// what a refusal went without.
    static WORDING: std::cell::Cell<(bool, Untried)> = const { std::cell::Cell::new((false, Untried::Nothing)) };
}

/// The tries a refusal was worded without ([`Wording`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Untried {
    Nothing,
    /// All, left to a later run.
    LeftOut,
    /// Those there was no time for.
    CutShort,
}

/// Runs `f` with the faces of a refused sheet tried for `limit` at most, for tests of the limit.
#[doc(hidden)]
pub fn trying_faces_for<R>(limit: web_time::Duration, f: impl FnOnce() -> R) -> R {
    struct Restore(web_time::Duration);
    impl Drop for Restore {
        fn drop(&mut self) {
            TRIED_FOR.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(TRIED_FOR.with(|c| c.replace(limit)));
    f()
}

/// While it lives, whether this thread's work words a refusal in full, which can take tries of its
/// own ([`walls_open_where_faces_meet`]). A preview's first pass leaves them to the certified pass
/// that follows once the inputs stand still, and which new inputs stop.
#[must_use = "the scope ends when the value is dropped"]
pub(super) struct Wording((bool, Untried));

impl Wording {
    pub(super) fn left_to_a_later_run(later: bool) -> Self {
        Self(WORDING.with(|c| c.replace((later, Untried::Nothing))))
    }

    /// Whether a refusal left its tries to a later run, which may say more: it is not kept.
    pub(super) fn left_out(&self) -> bool {
        WORDING.with(std::cell::Cell::get).1 == Untried::LeftOut
    }

    /// Whether the time for a refusal's tries ran out. It is kept while the inputs are the same, as
    /// another run would take as long again, but not saved ([`FeatureResult::tries_cut`]).
    pub(super) fn cut_short(&self) -> bool {
        WORDING.with(std::cell::Cell::get).1 == Untried::CutShort
    }
}

impl Drop for Wording {
    fn drop(&mut self) {
        WORDING.with(|c| c.set(self.0));
    }
}

/// Notes a refusal worded without all its tries ([`Wording`]).
fn worded_without(tries: Untried) {
    WORDING.with(|c| c.set((c.get().0, tries)));
}

/// What a refused Thicken says first where the walls of a stitched sheet's faces don't close.
const WALLS_DO_NOT_CLOSE: &str = "Thicken can't close the wall where the stitched faces meet.";

/// What it says first where the kernel gives another reason or none, and alone where nothing helps.
const NO_CLOSED_WALL: &str = "Thicken can't make a closed wall of this sheet.";

/// How the way out begins that the kernel's refusal names for a sheet of flat and cylindrical faces.
const THICKENED_ONE_BY_ONE: &str = "Unstitch the surface, thicken its faces one by one";

/// `refused`, the refusal to thicken the stitched sheet `sheet`, in plain words where its walls
/// don't close or the kernel fails for a reason of its own (no size, input or face to change), with
/// what to do about it where that helps. The kernel's own way out is kept
/// ([`THICKENED_ONE_BY_ONE`]). On other sheets: taken apart, the faces thicken. Each of them is
/// tried, with the kernel's check, so the advice always works; it is left out where one doesn't
/// thicken alone either, or where they can't all be tried in [`FACES_TRIED_FOR`] (that refusal
/// isn't saved, [`Wording`]). The kernel's own words go to the log. Any other refusal is returned as it is.
fn walls_open_where_faces_meet(feature: &str, sheet: &Body, thickness: f64, symmetric: bool, refused: kernel::KernelError) -> kernel::KernelError {
    use kernel::OffsetCause::{LoopGap, NotManifold};
    // (read first: the faces tried below may fail in the kernel with codes of their own)
    let code = kernel::failure::code_for(&refused);
    let gap = matches!(&refused, kernel::KernelError::Wrapper { error, .. } if matches!(error.offset, Some(LoopGap | NotManifold)));
    let open = gap || code.as_ref().is_some_and(kernel::failure::not_a_closed_solid);
    // (a refusal that names a size or an input is no `Wrapper`, or is the offset's own and says so)
    let unnamed = matches!(&refused, kernel::KernelError::Wrapper { error, .. } if error.offset.is_none())
        && code.as_ref().is_none_or(|c| c.operation != "OffsetRefused");
    if !(open || unnamed) || !sheet.is_surface() || sheet.face_count() < 2 {
        return refused;
    }
    // This refusal is dropped for a certified run's, which says it.
    if kernel::rigor::certified_retry_follows() {
        kernel::rigor::worded_by_rigor();
        return refused;
    }
    let first = if open { WALLS_DO_NOT_CLOSE } else { NO_CLOSED_WALL };
    // Flat and cylindrical faces have a better way out, one solid, which the kernel names itself.
    if let kernel::KernelError::Wrapper { note, .. } = &refused
        && let Some((_, way)) = note.split_once(THICKENED_ONE_BY_ONE)
    {
        let words = format!("{first} {THICKENED_ONE_BY_ONE}{way}.");
        log::warn!("Thicken `{feature}`: {refused}");
        return kernel::failure::with_code(kernel::KernelError::Failed(words), code);
    }
    if WORDING.with(std::cell::Cell::get).0 {
        worded_without(Untried::LeftOut);
        return refused;
    }
    let (began, limit) = (web_time::Instant::now(), TRIED_FOR.with(std::cell::Cell::get));
    let each_thickens = kernel::unstitch(sheet, &[]).and_then(|(faces, _)| {
        for face in &faces {
            if began.elapsed() >= limit {
                worded_without(Untried::CutShort);
                return Ok(false);
            }
            // (checked at once: a check left to the feature's end would come after the advice)
            kernel::validating(kernel::Validation::EachStep, || kernel::thicken(face, thickness, symmetric)).0?;
        }
        Ok(true)
    });
    let words = match each_thickens {
        Err(stopped @ kernel::KernelError::Stopped(_)) => return stopped,
        Ok(true) => {
            format!(
                "{first} Use Unstitch on the sheet, then thicken the pieces together in one Thicken. \
                 Each face then gets its own wall, so the walls can overlap or leave a gap where the faces meet."
            )
        }
        Ok(false) | Err(_) => NO_CLOSED_WALL.into(),
    };
    log::warn!("Thicken `{feature}`: {refused}");
    kernel::failure::with_code(kernel::KernelError::Failed(words), code)
}

/// Prefer the two-sided history for a new symmetric wall. Direct thickening
/// can build a valid solid while giving both offset skins the same origin,
/// leaving neither skin with an unambiguous persistent face name.
pub fn refined_symmetric_uses_half_walls(body: &Body, thickness: f64) -> Result<bool> {
    if !body.is_surface() {
        return Err(DocError::Invalid("Thicken requires an open refined Form surface".into()));
    }
    if let Ok((wall, _)) = kernel::thicken_opposite_sides(body, thickness)
        && qualify_refined_thicken(&wall).is_ok()
    {
        return Ok(true);
    }
    qualify_refined_thicken(&kernel::thicken(body, thickness, true)?)?;
    Ok(false)
}

fn trace_half_walls(source: &Traced, thickness: f64) -> Result<Traced> {
    let (wall, side_history) = kernel::thicken_opposite_sides(&source.body, thickness)?;
    qualify_refined_thicken(&wall)?;
    let lineage = source.lineage.as_ref().and_then(|input| crate::lineage::Lineage::from_history(side_history, &[input, input]));
    Ok(Traced { body: wall, lineage, recipe: None })
}

/// Sew two saved Form producers while retaining both editable sources.
pub(super) fn eval_refined_weld(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    feature: &Feature,
    state: &mut ModelState,
    history: &[FeatureResult],
) -> Result<()> {
    let invalid = |why: &str| DocError::Invalid(why.into());
    let FeatureKind::Stitch { bodies, tolerance, form_seam: Some(seam), .. } = &feature.kind else {
        return Err(invalid("expected a qualified refined Weld"));
    };
    let [first_name, second_name] = bodies.as_slice() else {
        return Err(invalid("refined Weld needs exactly two source bodies"));
    };
    if first_name == second_name || val(vals, tolerance, Kind::Length)? != 0.0 {
        return Err(invalid("refined Weld requires distinct source bodies and its fixed sewing tolerance"));
    }
    let prior = &*state;
    let source = |id: crate::FeatureId, name: &crate::BodyName| {
        let producer = doc
            .feature(id.0)
            .filter(|source| source.component == feature.component)
            .ok_or_else(|| invalid("refined Weld sources must be in the same component as the seam"))?;
        let FeatureKind::Form { tolerance, operation: Operation::NewBody, .. } = &producer.kind else {
            return Err(invalid("refined Weld requires unchanged standalone Form producers"));
        };
        let result = history
            .iter()
            .find(|r| r.id == id.0 && !r.skipped && !r.stale && r.error.is_none())
            .ok_or_else(|| invalid("refined Weld source is unavailable before the seam"))?;
        let mut bodies = result.state.bodies.iter().filter(|body| body.feature == id.0);
        let original = bodies.next().filter(|_| bodies.next().is_none()).ok_or_else(|| invalid("refined Weld source produced an ambiguous body"))?;
        let current = prior.bodies.iter().find(|body| body.name == name.0).ok_or_else(|| invalid("refined Weld source body is missing"))?;
        if current.feature != id.0
            || current.component != feature.component
            || original.component != feature.component
            || current.source_name.is_some()
            || current.transferred
            || current.source_transform != original.source_transform
            || current.support_frame() != original.support_frame()
            || !current.body.same(&original.body)
        {
            return Err(invalid("refined Weld source body changed between its Form feature and the seam"));
        }
        Ok((current, val(vals, tolerance, Kind::Length)?))
    };
    let [first, second] = seam.sources();
    let (a, a_tolerance) = source(first, first_name)?;
    let (b, b_tolerance) = source(second, second_name)?;
    let prepared = crate::forms::prepare_refined_weld(doc, seam, [a_tolerance, b_tolerance])?;
    if !prepared.matches_operands([&a.body, &b.body]) {
        return Err(invalid("refined Weld qualified records do not match the evaluated Form bodies"));
    }
    let name = a.name.clone();
    let traced = Traced::step(prepared.body, &[&a.traced(), &b.traced()]);
    if traced.lineage.is_none() {
        return Err(invalid("refined Weld could not retain both source body lineages"));
    }
    let result = a.remade(traced);
    let slot = state.bodies.find_mut(|body| body.name == name).ok_or_else(|| invalid("missing first refined Weld body"))?;
    *slot = result;
    state.bodies.retain(|body| body.name != second_name.0);
    Ok(())
}

pub(super) fn eval(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
    sides: &SeamSides,
) -> Result<()> {
    match &f.kind {
        FeatureKind::Patch { sketch, profiles, profiles_3d, loops_3d, spatial_loops, facets, body, edges, crown, continuity, points, shown_pick } => {
            let mut made = Vec::new();
            // The tangent corners of each patch of `made`, none past its end.
            let mut tangent_corners = Vec::new();
            if let Some(sk) = sketch {
                let ss = super::require_sketch(doc, st, sk.0, "sketch")?;
                // An empty index list means the caller asked only for 3D loops (#741).
                if !matches!(profiles, ProfileSel::Indices { indices } if indices.is_empty()) {
                    let regions = solidcraft_sketch::merge_regions(&select_profiles(ss, profiles)?);
                    let curves = crate::config::ExactSketchCurves::new(ss);
                    for r in &regions {
                        let (patch, from) = kernel::patch_region_from(&ss.plane, r)?;
                        let anchor = patch_anchor(&patch, &ss.plane, r, &curves);
                        let along = f.edges_along.then(|| {
                            let segment = |[on, at]: [usize; 2]| r.loops().nth(on)?.segs.get(at);
                            // As an extrusion's wall is named: of several curves, by the first.
                            let curve = |s: &Seg2| curves.find_all_along(s).into_iter().next().or_else(|| curves.find_free_form(s));
                            crate::patch_edges::along_curves(f.id, from.into_iter().map(|at| segment(at).and_then(curve)))
                        });
                        made.push((patch, anchor, None, along.flatten()));
                    }
                }
                for (k, (i, found)) in profiles_3d.iter().zip(crate::patch_loops(ss, profiles_3d, loops_3d)).enumerate() {
                    let named = loops_3d.get(k).filter(|l| l.names(ss.feature, *i));
                    let (at, p) = found.and_then(|at| Some((at, ss.profiles_3d.get(at)?))).ok_or_else(|| no_planar_loop(ss, *i, named))?;
                    if named.is_some_and(|l| crate::patch_loop_mostly_new(ss, l, at)) {
                        append_warning(
                            warning,
                            format!(
                                "most of the loop of this patch was drawn again in sketch `{}`: it uses the only loop there that fits; if that is another one, edit the patch and pick its boundary again",
                                ss.name
                            ),
                        );
                    }
                    let (patch, from) = kernel::patch_region_from(&p.plane, &p.region)?;
                    let curve = |[on, at]: [usize; 2]| p.segment_curves.get(on)?.get(at).cloned();
                    let along = f.edges_along.then(|| crate::patch_edges::along_curves(f.id, from.into_iter().map(curve)));
                    made.push((patch, None, facets.get(k), along.flatten()));
                }
                let spatial = loop_3d_patches(doc, ss, f.component, spatial_loops, *crown)?;
                for (j, (patch, curves)) in spatial.into_iter().enumerate() {
                    let along = f.edges_along.then(|| crate::patch_edges::along_curves(f.id, curves));
                    made.push((patch, None, facets.get(profiles_3d.len() + j), along.flatten()));
                }
            }
            if !edges.is_empty() {
                // A design may carry an order the fill does not build yet: refused, not built lower.
                for g in std::iter::once(continuity.all).chain(continuity.edges.iter().map(|e| e.g)) {
                    kernel::built_by(g, kernel::Construction::Patch).map_err(kernel::KernelError::from)?;
                }
                // In the feature's component whatever frame the loop is found in below: a picked face
                // is read from the model as it is kept.
                let mut planes = Vec::new();
                for side in continuity.edges.iter().filter_map(|e| e.mirror.as_ref()) {
                    planes.push(mirror_plane(doc, vals, st, f, side).map_err(|e| DocError::Invalid(format!("an edge's mirror plane: {e}")))?);
                }
                let patches = from_shown(doc, st, f, *shown_pick, |st| {
                    let i = body_at(st, body, &crate::plain(edges))?;
                    let b = st.bodies.get(i).ok_or_else(|| DocError::Invalid("body".into()))?;
                    // The picks where their edges are now (#33103): the loop's, then the edges
                    // with a continuity of their own.
                    let on = patch_pick_bodies(st, i);
                    let own: Vec<crate::Position> = continuity.edges.iter().map(|e| e.edge).collect();
                    let mut doubts = Doubts::default();
                    let (held, own_held) = (Held::of(f, 0, edges.len()), Held::of(f, edges.len(), own.len()));
                    let (edges, own) = (followed(&on, held, edges, &mut doubts)?, followed(&on, own_held, &own, &mut doubts)?);
                    doubts.say(warning);
                    let mirrored = continuity.edges.iter().zip(&own).filter(|(e, _)| e.mirror.is_some()).map(|(_, at)| *at);
                    let mirrors = mirrored.zip(planes).collect();
                    let spec = kernel::PatchSpec {
                        continuity: continuity.all,
                        edges: continuity.edges.iter().zip(own).filter(|(e, _)| e.mirror.is_none()).map(|(e, at)| (at, e.g)).collect(),
                        mirrors,
                        points: crate::plain(points),
                        crown: *crown,
                    };
                    // The loop's picks may also lie on the other surfaces (#23659): the kernel
                    // sews the ones they lie on to the named body for the fill. Loops apart from
                    // each other are a patch each (#15922).
                    let others = st.bodies.iter().enumerate().filter(|(k, o)| *k != i && o.body.is_surface()).map(|(_, o)| &o.body);
                    let bodies: Vec<&kernel::Body> = std::iter::once(&b.body).chain(others).collect();
                    Ok(kernel::patch_loops_across(&bodies, &edges, &spec)?)
                })?;
                say_tangent_corners(patches.iter().map(|(_, report)| report.tangent_corners).sum(), warning);
                tangent_corners.resize(made.len(), 0);
                for (patch, report) in patches {
                    tangent_corners.push(report.tangent_corners);
                    note_past_loop(warning, "patch", &report);
                    made.push((patch, None, None, None));
                }
            }
            if made.is_empty() {
                return Err(DocError::Invalid("a patch needs a sketch region, a 3D sketch loop, or a loop of edges".into()));
            }
            // Each fill has the name slot of its pick (#42077), and takes its tangent corners along.
            tangent_corners.resize(made.len(), 0);
            let made: Vec<_> = made.into_iter().zip(tangent_corners).collect();
            let picked = crate::pick_slots::of_profiles(st, f, made.len());
            let (made, slots) = match &picked {
                Some(picked) => picked.sorted(made),
                None => (made, Vec::new()),
            };
            for (k, ((b, rim_anchor, facet, along), tangent_corners)) in made.into_iter().enumerate() {
                let name = new_name(st, f, slots.get(k).copied().unwrap_or(k));
                let traced = match facet {
                    Some(curves) if b.face_count() == 1 && !curves.is_empty() => {
                        crate::lineage::Traced::made(b, Some(vec![vec![format!("loop:{}", curves.join("+"))]]))
                    }
                    _ => numbered(b),
                };
                let mut patch = ModelBody { rim_anchor, tangent_corners, ..ModelBody::traced_new(name, traced, f.id) };
                patch.names = patch.names.running_along(along);
                st.bodies.push(patch);
            }
            if let Some(picked) = picked {
                picked.note(f, st);
            }
            Ok(())
        }
        FeatureKind::Stitch { bodies, body_features, tolerance, allow_open, stays_surface, form_seam: None, faces_one_way } => {
            let tol = val(vals, tolerance, Kind::Length)?;
            let resolved_bodies = resolve_body_inputs(doc, st, f, bodies, body_features, warning)?;
            let idx: Vec<usize> = resolved_bodies
                .iter()
                .map(|n| st.bodies.iter().position(|b| &b.name == n).ok_or_else(|| DocError::Unknown(format!("body `{n}`"))))
                .collect::<Result<_>>()?;
            let Some(&first) = idx.first() else { return Err(DocError::Invalid("pick the surfaces to stitch".into())) };
            let Some(mb) = st.bodies.get(first).cloned() else { return Err(DocError::Invalid("body".into())) };
            // The result is kept in the first body's frame, so each other body is sewn where it is
            // shown from there, as Trim's cutting body is (a body is kept in its own frame, and
            // placed by its offset when it has one). A result made from another component is kept
            // as transferred, without an offset of its own: the first body's offset is then taken
            // into the result as the others' are.
            let transferred = mb.transferred || mb.component != f.component;
            let baked = transferred && doc.model_body_offset(&mb).is_some();
            let (sewn, sources, distance) = {
                let placed: Vec<Option<kernel::Body>> = idx
                    .iter()
                    .map(|&i| match st.bodies.get(i).filter(|_| baked || i != first) {
                        Some(b) => shown_from(doc, &mb, b, baked)?.map(|m| kernel::transform_matrix(&b.body, m)).transpose().map_err(Into::into),
                        None => Ok(None),
                    })
                    .collect::<Result<_>>()?;
                let refs: Vec<&kernel::Body> =
                    idx.iter().zip(&placed).filter_map(|(&i, p)| p.as_ref().or_else(|| st.bodies.get(i).map(|b| &b.body))).collect();
                let surfaces: Vec<bool> = idx.iter().map(|&i| st.bodies.get(i).is_some_and(ModelBody::is_surface)).collect();
                let sewn =
                    stitched(&resolved_bodies, &refs, stays_surface.then_some(&surfaces), tol, |bodies| match (*stays_surface, *faces_one_way) {
                        (true, one_way) => kernel::stitch_as_surface(bodies, tol, true, one_way),
                        (false, true) => kernel::stitch_sheets_at_requested_tolerance(bodies, tol),
                        (false, false) => kernel::stitch_at_requested_tolerance(bodies, tol),
                    })?;
                let distance = kernel::stitch_distance(&refs, tol);
                // The kernel's history is over the bodies in this order, each as it was sewn, so a
                // face keeps the name it had on its own body (#20633). A Stitch saved before #40540
                // (`Feature::geometry_face_names`, #44858) is named from geometry, as its stored
                // names mean.
                let sources = (!f.geometry_face_names).then(|| {
                    idx.iter()
                        .zip(placed)
                        .filter_map(|(&i, p)| {
                            let kept = st.bodies.get(i)?.traced();
                            Some(match p {
                                Some(moved) => Traced::step(moved, &[&kept]),
                                None => kept,
                            })
                        })
                        .collect::<Vec<Traced>>()
                });
                (sewn, sources, distance)
            };
            let mut consumed = vec![false; st.bodies.len()];
            for &i in &idx {
                if let Some(flag) = consumed.get_mut(i) {
                    *flag = true;
                }
            }
            let (name, creator) = match f.body_names.first().map(|n| n.trim()).filter(|n| !n.is_empty()) {
                Some(requested) => {
                    let name = {
                        let surviving_taken = |candidate: &str| {
                            st.bodies.iter().enumerate().any(|(j, b)| !consumed.get(j).copied().unwrap_or(false) && b.name == candidate)
                        };
                        if !surviving_taken(requested) {
                            requested.to_string()
                        } else {
                            (2..).map(|k| format!("{requested} ({k})")).find(|n| !surviving_taken(n)).unwrap_or_else(|| requested.to_string())
                        }
                    };
                    if let Some(number) =
                        name.strip_prefix("Body").filter(|_| crate::is_counted_body_name(&name)).and_then(|d| d.parse::<usize>().ok())
                    {
                        st.body_counter = st.body_counter.max(number);
                    }
                    (name, f.id)
                }
                None => (mb.name, mb.feature),
            };
            let open = sewn.open_edge_count()?;
            if open > 0 && !*allow_open {
                append_warning(warning, format!("Stitch result `{name}` remains open (boundary edges: {open})."));
                note_shared_edges(&sewn, distance, warning)?;
            }
            let mut out = match sources {
                Some(sources) => ModelBody::traced_new(name, Traced::step(sewn, &sources.iter().collect::<Vec<_>>()), creator),
                None => ModelBody::new(name, sewn, creator),
            };
            // Sewn closed, the result is a solid unless the Stitch keeps it a surface body.
            out.sheet = *stays_surface;
            out.component = mb.component;
            out.transferred = transferred;
            out.source_name = mb.source_name;
            out.source_transform = mb.source_transform.clone();
            if let Some(slot) = st.bodies.get_mut(first) {
                *slot = out;
            }
            // The others are now part of the first.
            let mut j = 0;
            st.bodies.retain(|_| {
                let keep = j == first || !consumed.get(j).copied().unwrap_or(false);
                j += 1;
                keep
            });
            Ok(())
        }
        FeatureKind::Thicken {
            bodies,
            body_features,
            thickness,
            varying,
            places_on: _,
            distances_saved_with: _,
            symmetric,
            form_half_walls,
            form_planar_walls,
            operation,
            targets,
            target_features,
        } => {
            let t = val(vals, thickness, Kind::Length)?;
            // A thickness that varies across the sheet (#34045): `t` at `from`, the next one at `to`.
            let varying = match varying {
                Some(places) => {
                    let ([from, to], next) = places.two(crate::VARYING_THICKNESS_PLACES).map_err(|e| DocError::Invalid(format!("Thicken: {e}")))?;
                    Some((from, to, val(vals, next, Kind::Length)?))
                }
                None => None,
            };
            if form_half_walls.as_ref().is_some_and(|saved| saved.len() != bodies.len() || !*symmetric)
                || form_planar_walls.as_ref().is_some_and(|saved| saved.len() != bodies.len())
            {
                return Err(DocError::Invalid("Thicken has invalid saved source constructions".into()));
            }
            let resolved_bodies = resolve_body_inputs(doc, st, f, bodies, body_features, warning)?;
            // The places are kept on one sheet: from there they go where it is shown from the
            // feature's component, which is where the slab is made below. Other sheets may be left
            // when a feature that makes some is suppressed, but the places are nowhere without theirs.
            let placed = match crate::sheet_of_places(&f.kind) {
                Some(sheet) => Some(source_shown(doc, st, f, sheet).map_err(|why| match why {
                    DocError::Unknown(_) if !body_features.is_empty() => DocError::Invalid(crate::sheet_of_places_gone(sheet)),
                    why => why,
                })?),
                None => None,
            };
            let varying = varying.map(|(from, to, next)| (where_shown(placed.as_ref(), from), where_shown(placed.as_ref(), to), next));
            let resolved_targets = if *operation == Operation::NewBody {
                crate::plain(targets)
            } else {
                resolve_target_inputs(doc, st, f, targets, target_features, warning)?
            };
            let saved_for = |choices: &Option<Vec<bool>>, name: &crate::BodyName, index: usize| {
                let slot = if body_features.is_empty() { Some(index) } else { bodies.iter().position(|b| b == name) };
                slot.and_then(|j| choices.as_ref()?.get(j).copied()).unwrap_or(false)
            };
            let mut tools = Vec::new();
            for (index, n) in resolved_bodies.iter().enumerate() {
                let b = st.body(n).cloned().ok_or_else(|| DocError::Unknown(format!("body `{n}`")))?;
                // The slab is made in the feature's component frame (a new body is kept there, and
                // the targets of a cut or join are moved to meet it), so a sheet kept in another
                // component's frame is brought into it first.
                let b = {
                    let frame = doc.component_transform(f.component);
                    let inverse = crate::mat_inverse(&frame)
                        .ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
                    let moved = crate::eval::body_frame_in(doc, f.component, &frame, &inverse, &[], &b);
                    let mut framed =
                        st.body_in_frame(&b, &moved).map_err(|e| DocError::Invalid(format!("body `{n}` cannot be moved into the frame: {e}")))?;
                    // A closed surface is a sheet only by this flag, which a move keeps. It is kept
                    // here and not in `body_in_frame`, which other features read bodies through.
                    framed.sheet = b.sheet;
                    framed
                };
                let form = doc.feature(b.feature).and_then(|feature| match &feature.kind {
                    FeatureKind::Form { definition, .. } => Some(definition),
                    _ => None,
                });
                let refined_form = form.is_some_and(|definition| definition.hierarchy.is_some());
                if refined_form && !b.body.is_surface() {
                    return Err(DocError::Invalid("Thicken requires an open refined Form surface".into()));
                }
                if !b.body.is_mesh() && !b.is_surface() {
                    return Err(DocError::Invalid(format!(
                        "`{n}` is a solid, not a surface body: use Shell for a hollow solid, or Unstitch it into surfaces first"
                    )));
                }
                let source = b.traced();
                let planar = saved_for(form_planar_walls, n, index);
                let halves = saved_for(form_half_walls, n, index);
                let traced = if let Some((from, to, next)) = varying {
                    if form.is_some() {
                        return Err(DocError::Invalid("not supported yet: a thickness that varies across a Form surface; give one thickness".into()));
                    }
                    Traced::step(kernel::thicken_tapered(&source.body, from, t, to, next, *symmetric)?, &[&source])
                } else if planar {
                    if halves || form.is_none() {
                        return Err(DocError::Invalid("Thicken has invalid saved source constructions".into()));
                    }
                    let (body, history) = crate::forms::build_planar_wall(&source.body, t, *symmetric)?;
                    let lineage = source.lineage.as_ref().and_then(|input| crate::lineage::Lineage::from_history(history, &[input, input]));
                    Traced { body, lineage, recipe: None }
                } else if halves {
                    trace_half_walls(&source, t)?
                } else {
                    // Half each way is an offset of an offset, which the kernel writes back only by a
                    // dense fit: with a second fit's patches that took over 25 minutes.
                    let (b, note) = if *symmetric {
                        (b, String::new())
                    } else {
                        let (b, _, note) = super::form_offset::for_offset(doc, vals, b, Vec::new())?;
                        (b, note)
                    };
                    let source = b.traced();
                    let thickened = kernel::thicken(&source.body, t, *symmetric)
                        .map_err(|e| kernel::failure::and_said(walls_open_where_faces_meet(&f.name, &source.body, t, *symmetric, e), &note))?;
                    if refined_form && let Err(original) = qualify_refined_thicken(&thickened) {
                        if !*symmetric || form_half_walls.is_some() {
                            return Err(original);
                        }
                        trace_half_walls(&source, t)
                            .map_err(|fallback| DocError::Invalid(format!("{original}; could not join the two half walls ({fallback})")))?
                    } else {
                        Traced::step(thickened, &[&source])
                    }
                };
                if (planar || refined_form) && traced.lineage.is_none() {
                    return Err(DocError::Invalid("Thicken could not retain exact history from the Form".into()));
                }
                tools.push(traced);
            }
            if tools.is_empty() {
                return Err(DocError::Invalid("pick the surfaces to thicken".into()));
            }
            warn_empty_cut(st, f, *operation, "a body", warning, |st| apply_traced(doc, st, f, tools, *operation, &resolved_targets))
        }
        FeatureKind::SurfaceFillet { a, b, trim, extend, hold: Some(line), section, picks_on_bodies, .. } => {
            if *section != crate::SurfaceFilletType::Constant {
                return Err(DocError::Invalid("Surface Fillet: a round along a hold line is circular: leave its type constant".into()));
            }
            // The surface the two are sewn onto, `a` or, where `a` is a solid, `b` (`round_seam`):
            // `a`'s face is sewn first or second, and the round is made in that body's own frame.
            let solid = st.bodies.iter().any(|m| m.name == a.body.0 && !m.body.is_surface());
            let body = |x: &FaceAt| st.body(&x.body).cloned().ok_or_else(|| DocError::Unknown(format!("body `{}`", x.body)));
            let body_a = body(a)?;
            let onto = if solid { body(b)? } else { body_a.clone() };
            // `a`'s point where the round is made, and from the feature's frame, where the line is.
            let into_onto = into_body_frame(doc, f.component, &onto)?;
            let at = if *picks_on_bodies && solid {
                shown_from(doc, &onto, &body_a, false)?.map_or(a.point.0, |m| crate::apply_point(&m, a.point.0))
            } else {
                a.point.0
            };
            let near = match &into_onto {
                Some(m) => crate::apply_point(
                    &crate::mat_inverse(m).ok_or_else(|| DocError::Invalid(format!("body `{}`'s frame cannot be inverted", onto.name)))?,
                    at,
                ),
                None => at,
            };
            // The hold line as the points the round meets `a` along, from the feature's frame.
            let mut line = super::rail_polylines_within(doc, st, std::slice::from_ref(line), f.component, near, HOLD_LINE_CHORD, &[])?
                .into_iter()
                .next()
                .unwrap_or_default();
            if line.len() < 2 {
                return Err(DocError::Invalid("Surface Fillet: the hold line needs its curves".into()));
            }
            if let Some(m) = &into_onto {
                for p in &mut line {
                    *p = crate::apply_point(m, *p);
                }
            }
            let first = usize::from(solid);
            let round = |body: &kernel::Body, seams: &[Vec<Vec3>], _whole: bool| match seams {
                [seam] => Ok(kernel::fillet_hold_line(body, seam, &line, first, at)?),
                _ => Err(DocError::Invalid(format!(
                    "Surface Fillet: a hold line rounds one seam, and these surfaces meet along {}: trim them so they meet along one",
                    seams.len()
                ))),
            };
            round_seam_where_shown(doc, st, f, [a, b], *picks_on_bodies, *trim, *extend, &round, sides)
        }
        FeatureKind::SurfaceFillet { a, b, radius, trim, extend, hold: None, section, picks_on_bodies } => {
            let r = val(vals, radius, Kind::Length)?;
            if !(r.is_finite() && r > 0.0) {
                return Err(DocError::Invalid("Surface Fillet: the radius must be positive".into()));
            }
            // As Fillet builds it, so the round's face is named after the two faces it replaces.
            // Where a seam turns at a sharp edge of one surface, the rounds run on and meet in a
            // mitre, which carries that edge on through them: the edge is not rounded.
            // A chord or curvature-continuous round is Fillet's own of that type.
            let section = *section;
            let round = |body: &kernel::Body, seams: &[Vec<Vec3>], _whole: bool| -> Result<kernel::Body> {
                let edges = seams.concat();
                Ok(match section {
                    crate::SurfaceFilletType::Constant => kernel::fillet_removing(body, &edges, r, kernel::FilletTurn::Mitre)?.0,
                    crate::SurfaceFilletType::Chord => kernel::fillet_chord(body, &edges, r)?,
                    crate::SurfaceFilletType::Curvature => kernel::fillet_g2(body, &edges, r)?,
                })
            };
            round_seam_where_shown(doc, st, f, [a, b], *picks_on_bodies, *trim, *extend, &round, sides)
        }
        FeatureKind::SurfaceChamfer { a, b, distance, distance2, angle, reference, flip, trim, extend, picks_on_bodies, up } => {
            let d = val(vals, distance, Kind::Length)?;
            if !(d.is_finite() && d > 0.0) {
                return Err(DocError::Invalid("Surface Chamfer: the distance must be positive".into()));
            }
            let by_up = f.kind.chamfers_by_up();
            if by_up && up.is_some_and(|up| !crate::is_direction(up)) {
                return Err(DocError::Invalid("Surface Chamfer: the up saved with it is not a direction: pick one of its surfaces again".into()));
            }
            // A surface is sewn before a solid's faces ([`round_to_faces`]), otherwise `a` before `b`
            // ([`mutual_trim`]).
            let place_of_a = usize::from(!st.body(&a.body).is_some_and(|m| m.body.is_surface()));
            let sewn_from = match reference {
                crate::ChamferReference::Upward => None,
                crate::ChamferReference::First => Some(place_of_a),
                crate::ChamferReference::Second => Some(1 - place_of_a),
            };
            // `up` is in the frame the two are cut in, as the sewn body is.
            let first = kernel::FirstFace { along: up.map(|[x, y, z]| Vec3::new(x, y, z)), flip: *flip, sewn_from };
            let bevel = |body: &kernel::Body, seams: &[Vec<Vec3>], whole: bool| {
                if by_up && whole {
                    one_reference_along_each_seam(body, seams, first)?;
                }
                super::chamfer_with(vals, body, &seams.concat(), d, distance2, angle, first)
            };
            // what an earlier chamfer on this thread noted is not this one's
            let _ = kernel::take_narrow_rim_chamfer();
            round_seam_where_shown(doc, st, f, [a, b], *picks_on_bodies, *trim, *extend, &bevel, sides)?;
            if let Some([width, asked]) = kernel::take_narrow_rim_chamfer() {
                append_warning(warning, narrow_chamfer_note(width, asked));
            }
            Ok(())
        }
        FeatureKind::SurfaceTrim {
            body,
            plane,
            tool,
            tool_body,
            keep,
            keep_more,
            curves,
            with,
            keep_with,
            with_more,
            keep_with_more,
            stitch,
            extend,
        } => {
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            let picks: Vec<Vec3> = std::iter::once(keep.0).chain(keep_more.iter().map(|p| p.0)).collect();
            let keeps = if keep_more.is_empty() { kernel::TrimKeep::Side(keep.0) } else { kernel::TrimKeep::Regions(&picks) };
            if let Some(other) = with {
                if !with_more.is_empty() {
                    let picks_with: Vec<Vec<Vec3>> =
                        std::iter::once(crate::plain(keep_with)).chain(keep_with_more.iter().map(|k| crate::plain(k))).collect();
                    let others: Vec<(&str, &[Vec3])> = std::iter::once(other)
                        .chain(with_more)
                        .map(|n| &**n)
                        .zip(picks_with.iter().map(Vec::as_slice).chain(std::iter::repeat(&[][..])))
                        .collect();
                    let distance = several_trim(doc, st, i, &picks, &others, *stitch, *extend, sides)?;
                    return note_trim_stitched(st, body, distance, warning);
                }
                let distance = mutual_trim(doc, st, i, other, keeps, &crate::plain(keep_with), *stitch, *extend, sides)?;
                return note_trim_stitched(st, body, distance, warning);
            }
            // A tool face, a cutting sheet and curves are read where they are shown from this
            // feature's component, so the sheet is cut there too (with its points to keep), and
            // its piece goes back to the frame it is kept in. A cutting plane is already in the
            // sheet's own frame.
            let placed = if tool_body.is_some() || tool.is_some() || curves.is_some() {
                let frame = doc.component_transform(f.component);
                let inv =
                    crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
                let m = crate::eval::body_frame_in(doc, f.component, &frame, &inv, &[], &mb);
                (!crate::is_identity(&m)).then_some(m)
            } else {
                None
            };
            let shown_picks: Vec<Vec3> = match placed {
                Some(m) => picks.iter().map(|p| crate::apply_point(&m, *p)).collect(),
                None => picks.clone(),
            };
            let keeps = match (placed, keeps) {
                (Some(_), _) if keep_more.is_empty() => kernel::TrimKeep::Side(shown_picks.first().copied().unwrap_or(keep.0)),
                (Some(_), _) => kernel::TrimKeep::Regions(&shown_picks),
                (None, keeps) => keeps,
            };
            let shown_sheet;
            let sheet: &kernel::Body = match placed {
                Some(m) => {
                    shown_sheet = kernel::transform_matrix(&mb.body, m)?;
                    &shown_sheet
                }
                None => &mb.body,
            };
            // A cutting body or tool face is used where it is shown: the model as seen from this
            // feature's component, as Revolve's To does (a body is kept in its own component's frame).
            let tst = if tool_body.is_some() || tool.is_some() {
                crate::eval::state_in_frame(doc, st, f.component)?
            } else {
                std::borrow::Cow::Borrowed(&*st)
            };
            // What the trimmed faces are pieces of: the body, or its closed surface emptied for the cut.
            let mut source = mb.traced();
            let trimmed = match (tool_body, tool, curves) {
                (Some(name), None, None) => {
                    if name == body {
                        return Err(DocError::Invalid("the cutting body must be another body".into()));
                    }
                    let tb = tst.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
                    let emptied = emptied_where_closed(&mb, sheet)?;
                    if let Some(empty) = &emptied {
                        source = Traced::step(empty.clone(), &[&source]);
                    }
                    kernel::trim_sheet_keep(emptied.as_ref().unwrap_or(sheet), &tb.body, keeps)?
                }
                (Some(_), _, _) => return Err(DocError::Invalid("give a cutting body, a tool face or curves, not several tools".into())),
                (None, Some(t), _) => {
                    let tb = tst.body(&t.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", t.body)))?;
                    let (_, face) = tb
                        .body
                        .nearest_face(t.point.0)
                        .filter(|(distance, _)| *distance <= crate::appearance::pick_tolerance(tb))
                        .ok_or_else(|| DocError::Invalid(format!("no face of `{}` at the tool point", t.body)))?;
                    kernel::trim_keep(sheet, &kernel::SplitTool::Face { body: &tb.body, face }, keeps)?
                }
                (None, None, Some(c)) => {
                    let ss = super::require_sketch(doc, st, c.sketch.0, "sketch")?;
                    let ss = sketch_in_feature_frame(doc, ss, f.component)?;
                    let ids: Vec<String> = if c.curves.is_empty() {
                        ss.sketch.curves.iter().filter(|k| !k.construction).map(|k| k.id.clone()).collect()
                    } else {
                        c.curves.clone()
                    };
                    let chains = curve_chains(&ss, &ids)?;
                    if chains.is_empty() {
                        return Err(DocError::Invalid(format!("sketch `{}` has no curves to trim with", ss.name)));
                    }
                    if c.face_normal {
                        kernel::trim_dropped_keep(sheet, &ss.plane, &chains, keeps)?
                    } else {
                        let one_curve =
                            if c.whole_curves { crate::config::ExactSketchCurves::new(&ss).one_curve(&ss.sketch, &chains) } else { Vec::new() };
                        kernel::trim_keep(
                            sheet,
                            &kernel::SplitTool::Curves { plane: ss.plane, curves: chains, along: c.direction.map(|d| d.0), one_curve },
                            keeps,
                        )?
                    }
                }
                (None, None, None) => {
                    kernel::trim_keep(sheet, &kernel::SplitTool::Plane(doc.resolve_plane_in(vals, plane, 0, f.component, Some(st))?), keeps)?
                }
            };
            let made = Traced::step(trimmed, &[&source]);
            let made = if tool_body.is_some() { filled_where_still_closed(&mb, made)? } else { made };
            // The move back is a step of its own: it records the faces against the trim's, not
            // against the sheet's.
            let made = match placed {
                Some(m) => {
                    let back = crate::mat_inverse(&m).ok_or_else(|| DocError::Invalid(format!("body `{body}`'s placement cannot be inverted")))?;
                    Traced::step(kernel::transform_matrix(&made.body, back)?, &[&made])
                }
                None => made,
            };
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = mb.remade(made);
            }
            Ok(())
        }
        FeatureKind::SurfaceInset { body, distance, keep } => {
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            if !mb.body.is_surface() {
                return Err(DocError::Invalid(format!("Inset Surface: `{body}` is not a surface body")));
            }
            let d = val(vals, distance, Kind::Length)?;
            if !(d.is_finite() && d > 0.0) {
                return Err(DocError::Invalid("Inset Surface: the distance must be more than 0".into()));
            }
            // The offsets fit as Offset Curve's do by default (0.01 mm), closer on a small sheet
            // (1/2000 of its size) and for a small distance (a hundredth of it), at least 10 nm.
            let tolerance = 0.01f64.min(mb.body.size() * 5e-4).min(d * 1e-2).max(1e-5);
            let made = kernel::inset_face(&mb.body, 0, d, &crate::plain(keep), tolerance)?;
            let made = Traced::step(made, &[&mb.traced()]);
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = mb.remade(made);
            }
            Ok(())
        }
        FeatureKind::SurfaceExtend {
            body,
            edges,
            distance,
            mode,
            angle,
            face,
            up_to,
            neighbours,
            stays_surface,
            extend_target,
            picks_on_bodies,
            ..
        } => {
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            let mode = match mode {
                crate::ExtendMode::Natural => kernel::ExtendMode::Natural,
                crate::ExtendMode::Tangent => kernel::ExtendMode::Tangent,
                crate::ExtendMode::Curvature => kernel::ExtendMode::Curvature,
                crate::ExtendMode::Law => kernel::ExtendMode::Law,
            };
            // Law only (0: tangent to the surface); the other modes keep no angle.
            let angle = match angle {
                Some(a) => val(vals, a, Kind::Angle)?,
                None => 0.0,
            };
            if *extend_target && !matches!(up_to, Some(crate::ExtendTo::Body(_))) {
                return Err(DocError::Invalid("only an extension up to a whole body grows the body it extends up to".into()));
            }
            // The sheet is extended in its own frame, where its edges are picked (#32918), so the
            // picks follow it when its part moves and the source keeps its net bit for bit. A body
            // or face it extends up to is read where it is shown from the sheet: moved into the
            // sheet's frame, as a mutual trim's other surface is (`shown_from`), its face picked on
            // it there. A plane given by its place is already in the sheet's frame, as Trim's
            // cutting plane is; one the design names is found in the feature's component and taken
            // into the sheet's frame.
            let sheet = &mb.body;
            // What is kept in the frame of the feature's component is taken from there into the
            // frame of body `b`, so the design reads it where it was given. The matrix that does
            // it; none where the two frames are one.
            let from_feature = |b: &ModelBody| -> Result<Option<crate::Mat>> {
                let frame = doc.component_transform(f.component);
                let inverse =
                    crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
                let placed = crate::eval::body_frame_in(doc, f.component, &frame, &inverse, &[], b);
                if crate::is_identity(&placed) {
                    return Ok(None);
                }
                crate::mat_inverse(&placed).map(Some).ok_or_else(|| DocError::Invalid(format!("body `{}`'s placement cannot be inverted", b.name)))
            };
            // Saved before #32918, every point is kept in the frame of the feature's component.
            let saved_in = |b: &ModelBody| -> Result<Option<crate::Mat>> { if *picks_on_bodies { Ok(None) } else { from_feature(b) } };
            let into_sheet = saved_in(&mb)?;
            // The picks where their edges are now (#37145).
            let mut doubts = Doubts::default();
            let edges: Vec<Vec3> = match into_sheet {
                Some(m) => edges.iter().map(|p| crate::apply_point(&m, p.0)).collect(),
                None => followed(&[&mb], Held::of(f, 0, edges.len()).of_free_edges(), edges, &mut doubts)?,
            };
            doubts.refuse_gone(&mb)?;
            doubts.say(warning);
            // A law strip's reference face is kept with its edges, in the sheet's frame.
            let reference = face.map(|p| match into_sheet {
                Some(m) => crate::apply_point(&m, p.0),
                None => p.0,
            });
            let at = |limit| kernel::ExtendOptions { mode, limit, neighbours: *neighbours, angle, face: reference };
            let target = |name: &str| -> Result<(ModelBody, ModelBody, Option<crate::Mat>)> {
                let own = st.body(name).cloned().ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
                let placed = shown_from(doc, &mb, &own, false)?;
                let shown = match &placed {
                    Some(m) => st.body_in_frame(&own, m)?,
                    None => own.clone(),
                };
                Ok((own, shown, placed))
            };
            let (out, notes) = match up_to {
                None => {
                    let d = val(vals, distance, Kind::Length)?;
                    let (out, notes) = kernel::extend_surface_noted(sheet, &edges, &at(kernel::ExtendLimit::Distance(d)))?;
                    // Never silent: an edge whose distance is met at its side's middle only, an
                    // extension that could not be checked for running back through its face.
                    say_distance_notes(&notes, d, &f.name, warning);
                    (out, notes)
                }
                Some(crate::ExtendTo::Bounds) => {
                    let (out, notes) = kernel::extend_surface_noted(sheet, &edges, &at(kernel::ExtendLimit::Bounds))?;
                    // Never silent: a face that could not be sewn back to the faces beside it.
                    for said in notes.iter().filter_map(left_apart) {
                        super::append_warning(warning, said);
                    }
                    (out, notes)
                }
                Some(crate::ExtendTo::EachOther) => (kernel::extend_surface(sheet, &edges, &at(kernel::ExtendLimit::EachOther))?, Vec::new()),
                Some(crate::ExtendTo::Plane(plane)) => {
                    // A plane given by its place is kept in the sheet's frame; one the design
                    // names (a construction plane, an origin plane, a datum: [`crate::PlaneRef::found_in_component`])
                    // is found again in the feature's component, so it follows its edits, and
                    // taken from there into the sheet's frame.
                    let into_sheet = if plane.found_in_component() { from_feature(&mb)? } else { into_sheet };
                    // A construction plane of another component is resolved where its own
                    // component places it, then read in the feature's (the saved name kept).
                    let named = crate::eval::construction_planes_in_frame(doc, st, f.component, plane)?;
                    let plane = doc.resolve_plane_in(vals, &named, 0, f.component, Some(st))?;
                    let plane = match into_sheet {
                        Some(m) => crate::map_plane(&m, &plane)
                            .ok_or_else(|| DocError::Invalid("the plane cannot be taken into the sheet's frame".into()))?,
                        None => plane,
                    };
                    let tool = kernel::SplitTool::Plane(plane);
                    kernel::extend_surface_noted(sheet, &edges, &at(kernel::ExtendLimit::UpTo(&tool)))?
                }
                Some(crate::ExtendTo::Body(name)) => {
                    if name == body {
                        return Err(DocError::Invalid("a surface can't extend up to itself".into()));
                    }
                    let (own, shown, placed) = target(name)?;
                    if *extend_target {
                        // The target's faces the extension stops on grow to meet it (#31077): the
                        // target is changed in place, under its name, and the grown body goes back
                        // into its own frame.
                        let j = st.bodies.iter().position(|b| &b.name == name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
                        let limit = at(kernel::ExtendLimit::UpToBody(&shown.body));
                        let (out, grown) = kernel::extend_surface_growing_target(sheet, &edges, &limit)?;
                        if let Some(grown) = grown {
                            let grown = match placed {
                                Some(m) => {
                                    let back = crate::mat_inverse(&m)
                                        .ok_or_else(|| DocError::Invalid(format!("body `{name}`'s placement cannot be inverted")))?;
                                    kernel::transform_matrix(&grown, back)?
                                }
                                None => grown,
                            };
                            if let Some(slot) = st.bodies.get_mut(j) {
                                *slot = own.remade(Traced::step(grown, &[&own.traced()]));
                            }
                        }
                        (out, Vec::new())
                    } else {
                        let (out, notes) = kernel::extend_surface_noted(sheet, &edges, &at(kernel::ExtendLimit::UpToBody(&shown.body)))?;
                        for n in &notes {
                            if let kernel::ExtendNote::EndUnchecked { why } | kernel::ExtendNote::EndsPastBody { unchecked: Some(why), .. } = n {
                                log::warn!("Surface Extend `{}`: the end could not all be measured against `{name}`: {why}", f.name);
                            }
                            if let Some(said) = ends_past_body(n, name) {
                                append_warning(warning, said);
                            }
                        }
                        (out, notes)
                    }
                }
                Some(crate::ExtendTo::Face(t)) => {
                    let (own, shown, placed) = target(&t.body)?;
                    // The face is picked on the target as it is cut with, moved into the sheet's
                    // frame, at its point taken there from the target's own frame: a move that
                    // builds the body again (a blend's or sweep's surface turned) may number its
                    // faces differently.
                    let point = match saved_in(&own)? {
                        Some(m) => crate::apply_point(&m, t.point.0),
                        None => t.point.0,
                    };
                    let point = match placed {
                        Some(m) => crate::apply_point(&m, point),
                        None => point,
                    };
                    let face = crate::appearance::face_index_at(&shown, point)
                        .ok_or_else(|| DocError::Invalid(format!("no face of `{}` at the target point", t.body)))?;
                    let tool = kernel::SplitTool::Face { body: &shown.body, face };
                    kernel::extend_surface_noted(sheet, &edges, &at(kernel::ExtendLimit::UpTo(&tool)))?
                }
            };
            // Never silent: a tangent extension that bends with the surface says so.
            for said in notes.iter().filter_map(tangent_bends) {
                append_warning(warning, said);
            }
            // A law strip off edges between two faces is a new body; the body it leaves is not
            // changed (#35407). It is built in the sheet's frame, where the new body is kept only
            // when that is the feature's own.
            if notes.contains(&kernel::ExtendNote::StandsAlone) {
                // Placed apart as the evaluation cache sees it: a move too small to change the
                // cache key keeps the strip as a rebuild from scratch would.
                // The placement itself, multiplied out and rounded as the key does it.
                let frame = doc.component_transform(f.component);
                let inverse =
                    crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
                let component = doc.component_transform(doc.model_body_component(&mb));
                if !crate::eval::placement_reads_as_identity(&crate::eval::keyed_placement(doc, &inverse, &component, &mb)) {
                    return Err(DocError::Invalid(
                        "not supported yet: an Angle strip off edges between two faces of a body placed apart from this feature's component".into(),
                    ));
                }
                // Never silent: which face the strip leaves, where the picks don't settle it.
                for said in notes.iter().filter_map(|n| face_taken(n, body, f.component != 0)) {
                    append_warning(warning, said);
                }
                let made = Traced::step(out, &[&mb.traced()]);
                let name = new_name(st, f, 0);
                st.bodies.push(ModelBody::traced_new(name, made, f.id));
                stays_a_surface(st, true);
                return Ok(());
            }
            // Nor a sheet that a side of this one lay on and no longer does (#37159).
            for beside in sheets_beside(doc, st, &mb, &FeatureComponents::new(doc)) {
                if let Some(part) = kernel::side_parted(sheet, &edges, &out, &beside.body)? {
                    append_warning(warning, side_comes_away(&part, body, &beside.name));
                }
            }
            // Never silent: an extension that runs through another face of the sheet is built, as
            // it may be trimmed afterwards, and says where (#39926).
            if let Some(said) = runs_through_the_sheet(&kernel::extension_crossings(sheet, &out)?) {
                append_warning(warning, said);
            }
            // A further extension finds its side by its place around the rim, as this one did.
            let rim_anchor = crate::naming::kept_rim_anchor(&mb, &out);
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = ModelBody { sheet: mb.sheet || *stays_surface, rim_anchor, ..ModelBody::new(mb.name, out, mb.feature) };
            }
            Ok(())
        }
        FeatureKind::SurfaceBlend { from, to, continuity, bulge, align, seam, stitch } => {
            // Each rim is found where its body is shown, as Trim's cutting body is: the model as
            // seen from this feature's component (a body is kept in its own frame).
            let (a, b) = {
                let tst = crate::eval::state_in_frame(doc, st, f.component)?;
                let a = tst.body(&from.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", from.body)))?.body.clone();
                let b = tst.body(&to.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", to.body)))?.body.clone();
                (a, b)
            };
            if from.edges.is_empty() || to.edges.is_empty() {
                return Err(DocError::Invalid("a blend needs a chain of edges at each end".into()));
            }
            let (made, gap) = kernel::blend_between(
                &a,
                &crate::plain(&from.edges),
                &b,
                &crate::plain(&to.edges),
                *continuity,
                *bulge,
                align.map(|[p, q]| [p.0, q.0]),
                seam.map(|[p, q]| [p.0, q.0]),
                BLEND_STATIONS,
                *stitch,
            )?;
            if gap > kernel::api::modelling::BLEND_FIT {
                *warning = Some(format!("the blend's boundary lies up to {gap:.4} mm from the edges it was built on"));
            }
            let name = new_name(st, f, 0);
            // A stitched blend takes the place of both bodies it joins; otherwise it is a new
            // surface body of its own.
            if *stitch {
                let gone = [from.body.0.clone(), to.body.0.clone()];
                st.bodies.retain(|x| !gone.contains(&x.name));
            }
            st.bodies.push(ModelBody::new(name, made, f.id));
            Ok(())
        }
        FeatureKind::SurfaceBoundary { sketch, curves, orders, crown, samples, omit_construction } => {
            let ss = sketch_in_feature_frame(doc, super::require_sketch(doc, st, sketch.0, "sketch")?, f.component)?;
            let (curves, orders) = boundary_curves(&ss, curves, orders, *omit_construction)?;
            // Two curves are the two sides of a bridge. Three or four run round a loop: the Coons
            // patch of the loop, which lies in the sketch's plane with them, so every order holds.
            // A crown raises it to a smooth dome on the same edges, keeping the plane along them to
            // the highest order asked for, so every order still holds (#34060, #37200).
            let body = if curves.len() >= 3 {
                let flat = loop_patch(&ss, curves)?;
                if *crown == 0.0 { flat } else { kernel::crown_loop_sheet(&flat, *crown, orders)? }
            } else {
                let boundaries = boundary_frames(&ss, curves, orders, *samples)?;
                kernel::boundary_patch(&boundaries, *crown, *samples)?
            };
            push_sheet(st, f, numbered(body));
            Ok(())
        }
        FeatureKind::SurfaceTspline { definition, attached, sewn, start: Some(start) } => {
            // A fill: its sides follow its rim, so it saves no attached sides of its own.
            if !attached.is_empty() {
                return Err(DocError::Invalid(format!("{}: a fill's sides follow its rim, so it saves no attached sides", f.name)));
            }
            // The start worked out again from the rim, each free point moved by its saved offset,
            // the locked points fitted to the rim; with Join, sewn into the rim's body.
            let made = crate::tspline_surface::build_fill(doc, st, f.component, &f.name, definition, start, sewn.as_ref())?;
            if let Some(note) = crate::tspline_surface::fill_note(&made, start) {
                *warning = Some(note);
            }
            if !made.joined {
                push_sheet(st, f, numbered(made.form));
                return Ok(());
            }
            // Joined: the sewn body takes the rim's body's place under its name, its faces named
            // through the fill's history (the body's kept, the fill's made by this feature). It was
            // built where the body is shown from the feature's component, so that must be where
            // the body is.
            let target = start
                .target(sewn.as_ref())
                .ok_or_else(|| DocError::Invalid(format!("{}: the saved start names no body: it is malformed", f.name)))?;
            let i = st.bodies.iter().position(|b| &b.name == target).ok_or_else(|| DocError::Unknown(format!("body `{target}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            let frame = doc.component_transform(f.component);
            let inv = crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
            if !crate::is_identity(&super::body_frame_in(doc, f.component, &frame, &inv, &[], &mb)) {
                return Err(DocError::Invalid(format!(
                    "{}: the fill is in another component than `{target}`, so it can't be joined to it. Tip: set Join off, or fill the opening in the component that holds `{target}`.",
                    f.name
                )));
            }
            let closed = made.closed;
            let nb = crate::lineage::Traced::step(made.form, &[&mb.traced()]);
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = mb.remade(nb);
                // A fill that closes a sheet makes it a solid, as a stitch that closes one does.
                if closed {
                    slot.sheet = false;
                }
            }
            Ok(())
        }
        FeatureKind::SurfaceTspline { definition, attached, sewn, .. } => {
            // Only a fill is sewn into a body: `sewn` without its `start` is malformed.
            if sewn.is_some() {
                return Err(DocError::Invalid(format!("{}: the saved T-spline is sewn into a body but has no fill start: it is malformed", f.name)));
            }
            if attached.is_empty() {
                // The saved T-spline is checked as it is read (the file is untrusted), then built
                // exactly as one face: its grid lines carried across give one tensor B-spline.
                // A star point whose ring is degenerate has no certified tangent plane: the sheet
                // builds, and the feature's note says so, from the same build.
                let (sheet, note) = definition.sheet_noted()?;
                push_sheet(st, f, numbered(sheet));
                if let Some(note) = note {
                    *warning = Some(note);
                }
            } else {
                // Attached sides meet their chains, found where their bodies are shown from this
                // feature's component; the locked rows are fitted again, so the sheet follows a
                // chain that moved. A side met only as measured, or whose thin
                // band has no room, says so in the feature's note.
                let made = crate::tspline_surface::build_attached(doc, st, f.component, definition, attached)?;
                if let Some(note) = crate::tspline_surface::attached_note(attached, &made.seams) {
                    *warning = Some(note);
                }
                push_sheet(st, f, numbered(made.form));
            }
            Ok(())
        }
        FeatureKind::SurfaceNetwork { u, v, operation, omit_construction } => {
            if !matches!(operation, crate::Operation::NewBody | crate::Operation::Join) {
                return Err(DocError::Invalid("a boundary surface is a new body or joins the body of its edges".into()));
            }
            if *omit_construction {
                refuse_construction_network(doc, st, &[u.as_slice(), v.as_slice()])?;
            }
            let mut doubts = Doubts::default();
            let us = network_sources(doc, vals, st, f, u, ("U", 0), &mut doubts)?;
            let vs = network_sources(doc, vals, st, f, v, ("V", u.iter().map(|c| c.edges.len()).sum()), &mut doubts)?;
            doubts.say(warning);
            let (made, notes) = kernel::boundary_surface_noted(&network_curves(&us), &network_curves(&vs))?;
            for note in &notes {
                append_warning(warning, boundary_notice(note));
            }
            if *operation == crate::Operation::Join {
                // Into the body of the first curve picked on a body's edges.
                let target = u
                    .iter()
                    .chain(v)
                    .find_map(|c| c.body.clone())
                    .ok_or_else(|| DocError::Invalid("join needs a curve on a body's edges: the surface is sewn into that body".into()))?;
                let i = st.bodies.iter().position(|b| b.name == target).ok_or_else(|| DocError::Unknown(format!("body `{target}`")))?;
                let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
                let joined = kernel::boundary_join(&mb.body, &made)?;
                if let Some(slot) = st.bodies.get_mut(i) {
                    *slot = ModelBody::new(mb.name, joined, mb.feature);
                }
                return Ok(());
            }
            // Its face named by its place from history, so a sketch on a flat one keeps it. One saved
            // before that (`Feature::network_face_history`) is named from geometry, as its stored
            // names mean.
            if f.network_face_history {
                push_sheet(st, f, numbered(made));
            } else {
                let name = new_name(st, f, 0);
                st.bodies.push(ModelBody::new(name, made, f.id));
            }
            Ok(())
        }
        FeatureKind::SurfaceMatch { body, faces, target, edges, order, mirror, turned_side, keep_other_faces } => {
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            let own = st.body(target).cloned().ok_or_else(|| DocError::Unknown(format!("body `{target}`")))?;
            if edges.is_empty() {
                return Err(DocError::Invalid("a match needs a chain of the target's edges".into()));
            }
            // Picked by a point on the face; without picks, the body's first face.
            let picked: Vec<cad_values::Vec3> = if faces.is_empty() {
                let faces = mb.body.faces(mb.body.size() * 1e-2)?;
                let first = faces.first().ok_or_else(|| DocError::Invalid(format!("`{body}` has no face to match")))?.centroid;
                // Among several faces a point inside the first: its centroid may lie in a hole
                // that another face fills. A match saved before goes by the centroid, as it did.
                let inside = if *keep_other_faces && faces.len() > 1 { mb.body.point_inside_face(0) } else { Ok(first) };
                vec![match inside {
                    Ok(p) => p,
                    Err(e @ kernel::KernelError::Stopped(_)) => return Err(e.into()),
                    Err(_) => first,
                }]
            } else {
                crate::plain(faces)
            };
            // Read the target where it is shown from `body`, taking its saved edge picks with it
            // (#36313).
            let placed = shown_from(doc, &mb, &own, false)?;
            let (tb, edge_points) = match &placed {
                Some(m) => (st.body_in_frame(&own, m)?.body, edges.iter().map(|p| crate::apply_point(m, p.0)).collect::<Vec<_>>()),
                None => (own.body.clone(), crate::plain(edges)),
            };
            // A trim at the kept side the match could not keep is named in the warning: the face
            // is rebuilt without it, as before such trims were carried (#34302). So is a face of
            // the sheet no longer joined to the rebuilt one, or crossed by it (#36287).
            let seam = match mirror {
                Some(side) => kernel::MatchSeam::Mirror(
                    mirror_plane(doc, vals, st, f, side).map_err(|e| DocError::Invalid(format!("the match's mirror plane: {e}")))?,
                ),
                None => kernel::MatchSeam::Continue(*order),
            };
            let (made, lost) = kernel::match_surface(&mb.body, &picked, &tb, &edge_points, seam, *turned_side, *keep_other_faces)?;
            if let Some(lost) = lost {
                append_warning(warning, lost);
            }
            // A match saved before the other faces were kept still gives the rebuilt face alone.
            let gone = mb.body.face_count().saturating_sub(made.face_count());
            if !*keep_other_faces && gone > 0 {
                append_warning(
                    warning,
                    format!(
                        "Match keeps only the face it rebuilds, as matches saved by earlier versions do: `{body}` loses its other faces ({gone}). To keep them, make the match again, or edit it with `keep_other_faces: true` in a script. An Edit Face made on the rebuilt face may then have to be made again."
                    ),
                );
            }
            // A match rebuilds the face in place: the body keeps its name, and whatever meets it
            // downstream still finds it. Sewn to the sheet's other faces it may close them (matched
            // onto the sheet's own rim): still a surface body, no solid until Stitch makes it one.
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = ModelBody { sheet: mb.sheet || !made.is_surface(), ..ModelBody::new(mb.name, made, mb.feature) };
            }
            Ok(())
        }
        FeatureKind::SurfaceFair { body, faces, strength, iterations, keep_edges, tolerance } => {
            let tol = val(vals, tolerance, Kind::Length)?;
            let opts = kernel::FairOptions::new(*strength, *iterations as usize, *keep_edges, tol)?;
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            // Picked by a point on the face; without picks, every face of the body.
            let mut picked: Vec<usize> = Vec::new();
            if faces.is_empty() {
                picked.extend(0..mb.body.face_count());
            } else {
                for p in faces {
                    let fi =
                        crate::appearance::face_index_at(&mb, p.0).ok_or_else(|| DocError::Invalid(format!("Fair: no face of {body} at {}", p.0)))?;
                    if !picked.contains(&fi) {
                        picked.push(fi);
                    }
                }
            }
            if picked.is_empty() {
                return Err(DocError::Invalid("the body has no faces to fair".into()));
            }
            // The face keeps every edge it had: only the surface between them is faired. The
            // energy before and after goes into the feature's warning, so the reply can say how
            // much the face moved.
            let (faired, report) = kernel::fair_faces(&mb.body, &picked, &opts)?;
            *warning = Some(format!(
                "faired {} face(s): energy {:.6} → {:.6} in {} step(s), control points moved up to {:.4} mm",
                picked.len(),
                report.energy_before,
                report.energy_after,
                report.steps,
                report.movement
            ));
            if report.held_faces > 0 {
                append_warning(warning, "Some faces stayed as they were: their edges hold every control point.".into());
            }
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = ModelBody { sheet: mb.sheet, ..ModelBody::new(mb.name, faired, mb.feature) };
            }
            Ok(())
        }
        FeatureKind::SurfaceMorph {
            body,
            faces,
            base,
            base_face,
            control,
            control_face,
            projection,
            map_mode,
            scale,
            tolerance,
            flip_u,
            flip_v,
            swap_uv,
            keep_original,
        } => {
            let scale_val = val(vals, scale, Kind::Unitless)?;
            let tol = val(vals, tolerance, Kind::Length)?;
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else {
                return Err(DocError::Invalid("body".into()));
            };
            let base_mb = st.body(base).cloned().ok_or_else(|| DocError::Unknown(format!("body `{base}`")))?;
            let control_mb = st.body(control).cloned().ok_or_else(|| DocError::Unknown(format!("body `{control}`")))?;

            // Resolve face picks in each operand's own frame before moving into a common frame.
            let mut picked_faces: Vec<usize> = Vec::new();
            for p in faces {
                let fi =
                    crate::appearance::face_index_at(&mb, p.0).ok_or_else(|| DocError::Invalid(format!("Morph: no face of {body} at {}", p.0)))?;
                if !picked_faces.contains(&fi) {
                    picked_faces.push(fi);
                }
            }

            let base_fi = match base_face {
                Some(p) => crate::appearance::face_index_at(&base_mb, p.0)
                    .ok_or_else(|| DocError::Invalid(format!("Morph: no face of {base} at {}", p.0)))?,
                None => 0,
            };
            let control_fi = match control_face {
                Some(p) => crate::appearance::face_index_at(&control_mb, p.0)
                    .ok_or_else(|| DocError::Invalid(format!("Morph: no face of {control} at {}", p.0)))?,
                None => 0,
            };

            // Bring target, base, and control into the destination body's frame so offsets and
            // component placements on any operand are respected and Keep Original keeps placement.
            let body_world = |b: &ModelBody| -> crate::Mat {
                let m = doc.component_transform(doc.model_body_component(b));
                doc.model_body_offset(b).map(|o| crate::mat_mul(&m, o)).unwrap_or(m)
            };
            let dest_world = if *keep_original { doc.component_transform(f.component) } else { body_world(&mb) };
            let inv_dest =
                crate::mat_inverse(&dest_world).ok_or_else(|| DocError::Invalid("Morph: destination placement cannot be inverted".into()))?;
            let in_dest = |b: &ModelBody| -> Result<kernel::Body> {
                let bw = body_world(b);
                if bw == dest_world {
                    return Ok(b.body.clone());
                }
                let rel = crate::mat_mul(&inv_dest, &bw);
                if crate::is_identity(&rel) {
                    Ok(b.body.clone())
                } else {
                    st.body_in_frame(b, &rel)
                        .map(|moved| moved.body)
                        .map_err(|e| DocError::Invalid(format!("Morph: body `{}` cannot be moved into frame: {e}", b.name)))
                }
            };
            let target_body = in_dest(&mb)?;
            let base_body = in_dest(&base_mb)?;
            let control_body = in_dest(&control_mb)?;

            let opts = kernel::MorphOptions {
                projection: match *projection {
                    crate::MorphProjection::Normal => kernel::MorphProjection::Normal,
                    crate::MorphProjection::Direction { dir } => {
                        // Stored in the feature's frame; the bodies are in the destination's.
                        let from = doc.component_transform(f.component);
                        let dir = if from == dest_world {
                            cad_values::Vec3::new(dir.x, dir.y, dir.z)
                        } else {
                            crate::apply_vector(&crate::mat_mul(&inv_dest, &from), cad_values::Vec3::new(dir.x, dir.y, dir.z))
                        };
                        kernel::MorphProjection::Direction([dir.x, dir.y, dir.z])
                    }
                },
                map_mode: match *map_mode {
                    crate::MorphMapMode::NormalToNormal => kernel::MorphMapMode::NormalToNormal,
                    crate::MorphMapMode::Translate => kernel::MorphMapMode::Translate,
                },
                scale: scale_val,
                flip_u: *flip_u,
                flip_v: *flip_v,
                swap_uv: *swap_uv,
                tolerance: tol,
                faces: if picked_faces.is_empty() { None } else { Some(picked_faces) },
            };
            let morphed = kernel::morph_surface(&target_body, &base_body, base_fi, &control_body, control_fi, &opts)?;

            if *keep_original {
                let name = new_name(st, f, 0);
                st.bodies.push(ModelBody { sheet: mb.sheet, ..ModelBody::new(name, morphed, f.id) });
            } else if let Some(slot) = st.bodies.get_mut(i) {
                *slot = ModelBody { sheet: mb.sheet, component: mb.component, ..ModelBody::new(mb.name, morphed, mb.feature) };
            }
            Ok(())
        }
        FeatureKind::SurfaceExtrude { sketch, profiles, curves, extent, to_next, whole_curves, omit_construction } => {
            let ss = constructor_profile_in_frame(doc, super::require_sketch(doc, st, sketch.0, "sketch")?, f)?;
            if extent.through_all || extent.through_all2 || extent.to2.is_some() || extent.symmetric_offset {
                return Err(DocError::Invalid("not supported yet: a surface extrude through all, or with symmetric offset".into()));
            }
            // A surface extrude says To Next by its own flag, never the solid extrude's extent one.
            if extent.to_next {
                return Err(DocError::Invalid("a surface extrude saves To Next as `to_next` on the feature, not in its extent".into()));
            }
            if extent.taper2.is_some() {
                return Err(DocError::Invalid("not supported yet: a second taper (`taper2`) on a surface extrude".into()));
            }
            if extent.profile_offset.is_some() {
                return Err(DocError::Invalid("not supported yet: a profile offset on a surface extrude; offset the curves in the sketch".into()));
            }
            if *to_next && extent.to.is_some() {
                return Err(DocError::Invalid("a surface extrude goes To Next or To Object, not both".into()));
            }
            let from = if extent.from.is_some() {
                sheet_from(doc, vals, f, st, &ss, &sheet_chains(&ss, profiles.as_ref(), curves, *omit_construction)?, extent)?
            } else {
                0.0
            };
            let off = from + extent.start_offset.as_deref().map(|e| val(vals, e, Kind::Length)).transpose()?.unwrap_or(0.0);
            // A taper of 0 is the straight sheet, as it is a straight solid extrude.
            let taper = extent.taper.as_deref().map(|e| val(vals, e, Kind::Angle)).transpose()?.filter(|t| *t != 0.0);
            if let Some(taper) = taper {
                if extent.to.is_some() || *to_next || extent.distance2.is_some() || extent.direction == crate::Direction::Symmetric {
                    return Err(DocError::Invalid(
                        "not supported yet: a surface extrude with a taper to an object, to next, two-sided or symmetric".into(),
                    ));
                }
                // The profile is the section at the start (the sketch plane moved by the start
                // offset); the walls lean from there to the far end.
                let d = val(vals, &extent.distance, Kind::Length)?;
                let reach = if extent.direction == crate::Direction::Negative { -d } else { d };
                extrude_within_reach([off, off + reach])?;
                let regions = tapered_sheet_regions(&ss, profiles.as_ref(), curves, *omit_construction)?;
                let mut notes = Vec::new();
                let corners = regions
                    .iter()
                    .map(|r| match extent.corner {
                        Some(c) => Ok(c),
                        None => draft_corner_for(&ss, r, reach.abs(), taper, &mut notes),
                    })
                    .collect::<Result<Vec<_>>>()?;
                for note in notes {
                    append_warning(warning, note);
                }
                let walls = |regions: &[Region2], corners: &[kernel::DraftCorner]| {
                    kernel::extrude_sheet_tapered(&ss.plane, regions, corners, off, off + reach, taper).map_err(DocError::from)
                };
                // Each profile is built alone first, to tell which one is refused or comes out
                // short: in the one sheet of several the farthest hides the others.
                let mut each = Vec::with_capacity(regions.len());
                for (k, (region, corner)) in regions.chunks(1).zip(corners.chunks(1)).enumerate() {
                    each.push(walls(region, corner).map_err(|e| super::refused_draft(e, None, k, &regions))?);
                }
                let drafted = super::DraftedProfiles { ss: &ss, regions: &regions, closed: &[], corner: extent.corner };
                let distance = super::TaperReach::Distance(reach.abs());
                for note in drafted.short_notes(&each, &ss.plane.offset(off), reach.signum(), taper, distance) {
                    append_warning(warning, note);
                }
                let body = match <[Body; 1]>::try_from(each) {
                    Ok([only]) => only,
                    Err(_) => walls(&regions, &corners)?,
                };
                let chains: Vec<Vec<Seg2>> = regions.into_iter().flat_map(|r| std::iter::once(r.outer).chain(r.holes)).map(|lp| lp.segs).collect();
                push_sheet(st, f, crate::lineage::ChainRoles { sketch: &ss, chains: &chains }.tool(body));
                return Ok(());
            }
            let chains = sheet_chains(&ss, profiles.as_ref(), curves, *omit_construction)?;
            let mut base = off;
            let body = match extent.to {
                Some(to) => sheet_to_object(doc, vals, f, st, &ss, &chains, extent, to.0, off, *whole_curves)?,
                None if *to_next => sheet_to_next(doc, f, st, &ss, &chains, extent, off, *whole_curves)?,
                None => {
                    let d = val(vals, &extent.distance, Kind::Length)?;
                    let (a, b) = extent_sides(vals, extent, d, extent.direction, None)?;
                    extrude_within_reach([a + off, b + off])?;
                    base = a.min(b) + off;
                    sheet_walls(&ss, &chains, a + off, b + off, *whole_curves)?
                }
            };
            // The face already names its source curve. Its copy on the base plane is
            // always the first side, including when the curve turns past a coordinate axis.
            let rim_anchor =
                chains.first().and_then(|chain| chain.first()).and_then(|seg| source_edge(&body, &ss.plane.offset(base), seg, "base".into()));
            let traced = crate::lineage::ChainRoles { sketch: &ss, chains: &chains }.tool(body);
            let name = new_name(st, f, 0);
            st.bodies.push(ModelBody { rim_anchor, ..ModelBody::traced_new(name, traced, f.id) });
            Ok(())
        }
        FeatureKind::SurfaceRevolve {
            sketch,
            profiles,
            curves,
            axis,
            angle,
            angle2,
            symmetric,
            faced,
            stays_surface,
            whole_curves,
            omit_construction,
        } => {
            let ss = constructor_profile_in_frame(doc, super::require_sketch(doc, st, sketch.0, "sketch")?, f)?;
            let (o, d) = revolve_axis(
                Some(doc),
                f.component,
                vals,
                &ss,
                axis,
                &*super::axis_state(doc, st, f.component, axis)?,
                &|id| construction_axis_unreversed_in(doc, st, id, f.component),
                &|owner, curve| {
                    if owner == sketch.0 {
                        return sketch_line_world(&ss, curve);
                    }
                    let solved = super::require_sketch(doc, st, owner, "sketch")?;
                    sketch_line_world(&sketch_in_feature_frame(doc, solved, f.component)?, curve)
                },
            )?;
            let a = val(vals, angle, Kind::Angle)?;
            let (start, sweep) = match (angle2, symmetric) {
                (Some(a2), _) => {
                    let a2 = val(vals, a2, Kind::Angle)?;
                    (-a2, a + a2)
                }
                (None, true) => (-a / 2.0, a),
                (None, false) => (0.0, a),
            };
            let chains = sheet_chains(&ss, profiles.as_ref(), curves, *omit_construction)?;
            let body = if *faced && *whole_curves {
                let one = one_curve(&ss);
                kernel::revolve_sheet_whole_curves(&ss.plane, &chains, o, d, start, sweep, &|s, t| one.joins(s, t))?
            } else if *faced {
                kernel::revolve_sheet(&ss.plane, &chains, o, d, start, sweep)?
            } else {
                kernel::revolve_sheet_legacy_sides(&ss.plane, &chains, o, d, start, sweep)?
            };
            push_sheet(st, f, crate::lineage::ChainRoles { sketch: &ss, chains: &chains }.tool(body));
            stays_a_surface(st, *stays_surface);
            Ok(())
        }
        FeatureKind::Unstitch { body, faces, edges } => {
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            let (mut pieces, mut rest) = match (faces.is_empty(), edges.is_empty()) {
                (_, true) => kernel::unstitch(&mb.body, &crate::plain(faces))?,
                (true, false) => kernel::unstitch_edges(&mb.body, &crate::plain(edges))?,
                (false, false) => return Err(DocError::Invalid(crate::UNSTITCH_FACES_OR_EDGES.into())),
            };
            if faces.is_empty() {
                order_unstitch_pieces(&mb, f, &mut pieces, &mut rest);
            }
            // Each piece of a whole body has the name of the face it is made from (#46046).
            let by_face = (!f.pieces_by_face.is_empty())
                .then(|| {
                    let from: Vec<Option<usize>> = pieces.iter().map(only_source_face).collect();
                    crate::piece_faces::piece_names(doc, st, f, &crate::naming::names(&mb), &from)
                })
                .flatten();
            let source = mb.traced();
            // The faces left keep the body's name; each face taken out is a new surface body.
            let insert_at = match rest {
                Some(rest) => {
                    if let Some(slot) = st.bodies.get_mut(i) {
                        *slot = mb.remade(source.then(rest));
                    }
                    i + 1
                }
                None => {
                    st.bodies.remove(i);
                    i
                }
            };
            let count = pieces.len();
            // Each face has the name slot of its pick (#42077).
            let picked = crate::pick_slots::of_faces(&mb.body, f, count);
            let (pieces, slots) = match &picked {
                Some(picked) => picked.sorted(pieces),
                None => (pieces, Vec::new()),
            };
            for (k, piece) in pieces.into_iter().enumerate() {
                let name = match by_face.as_ref().and_then(|names| names.get(k)) {
                    Some(name) => name.clone(),
                    None => new_name(st, f, slots.get(k).copied().unwrap_or(k)),
                };
                // Keep each unstitched face in the source body's component and frame so
                // unstitching (and re-stitching) doesn't pull a subcomponent body to root.
                let mut out = ModelBody::traced_new(name, source.then(piece), f.id);
                out.component = mb.component;
                out.transferred = mb.transferred || mb.component != f.component;
                out.source_transform = mb.source_transform.clone();
                st.bodies.push(out);
            }
            if let Some(picked) = picked {
                picked.note(f, st);
            }
            // Keep the unstitched pieces at the source body's slot so re-stitching them
            // preserves the body's rank in `st.bodies`.
            if count > 0
                && let Some(tail) = st.bodies.get_mut(insert_at..)
                && count <= tail.len()
            {
                tail.rotate_right(count);
            }
            Ok(())
        }
        FeatureKind::ReverseNormal { body, faces } => {
            let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            // A closed surface made in the design has a record that holds material (#40402).
            let turned = mb.traced().then(kernel::reverse_faces(mb.exchange_body()?.as_ref(), &crate::plain(faces))?);
            let rim_anchor = crate::naming::kept_rim_anchor(&mb, &turned.body);
            if let Some(slot) = st.bodies.get_mut(i) {
                *slot = ModelBody { rim_anchor, ..mb.remade(turned) };
            }
            Ok(())
        }
        FeatureKind::SurfaceSweep {
            sketch,
            profiles,
            curves,
            path_sketch,
            path,
            path_body,
            path_edges,
            orientation,
            twist,
            scale,
            rails,
            rail_fit,
            spline_as_samples,
            stays_surface,
            whole_curves,
            omit_construction,
            edge_path_stays,
        } => {
            let ss = super::require_sketch(doc, st, sketch.0, "sketch")?;
            // The path is a chain of a body's edges (#2216) or the curves of a sketch.
            if let Some(body) = path_body {
                // The profile joins the path where both are shown: in the feature's frame, as
                // `edge_path_segments` reads the path's body (#31386).
                let profile = super::sketch_in_feature_frame(doc, ss, f.component)?;
                let ss = &profile;
                let chains = sheet_chains(ss, profiles.as_ref(), curves, *omit_construction)?;
                // The path runs on from the end nearest the middle of the curves.
                let pts: Vec<Vec2> = chains.iter().flatten().flat_map(|s| s.polyline(1e-2)).collect();
                let start = ss.plane.to_world(pts.iter().fold(Vec2::default(), |a, p| a + *p) * (1.0 / pts.len().max(1) as f64));
                let segs = crate::eval::edge_path_segments(doc, st, f.component, body, path_edges, &f.edge_names, start, Some(&ss.plane))?;
                let path_start = segs.first().map(kernel::PathSeg::start).unwrap_or(start);
                let turn = super::sweep_faces::turn(doc, st, vals, f.component, orientation, twist.as_ref(), PathOn::Segs(&segs))?;
                let planes = [crate::eval::rail_plane(&ss.plane)];
                let body = crate::eval::along_rails(doc, st, rails, f.component, path_start, &planes, |rails| {
                    let ctl = crate::eval::sweep_control(vals, &turn, scale, rails, *rail_fit)?;
                    sheet_swept(ss, &chains, &segs, &ctl, *whole_curves)
                })?;
                let traced = crate::lineage::ChainRoles { sketch: ss, chains: &chains }.tool(body);
                push_sheet(st, f, traced);
                stays_a_surface(st, *stays_surface && *edge_path_stays);
                return Ok(());
            }
            let ps = super::require_sketch(doc, st, path_sketch.0, "sketch")?;
            // As Sweep: a 3D path sketch is followed in the feature's frame, the curves with it.
            let profile;
            let ss = if !ps.sketch.wires.is_empty() {
                profile = profile_in_frame(doc, ss, f.component)?;
                &profile
            } else {
                ss
            };
            let mapped = path_in_frame(doc, ps, f.component)?;
            let ps = mapped.as_ref();
            let chains = sheet_chains(ss, profiles.as_ref(), curves, *omit_construction)?;
            // The path runs on from the end nearest the middle of the curves.
            let pts: Vec<Vec2> = chains.iter().flatten().flat_map(|s| s.polyline(1e-2)).collect();
            let start = ss.plane.to_world(pts.iter().fold(Vec2::default(), |a, p| a + *p) * (1.0 / pts.len().max(1) as f64));
            let planes = [crate::eval::rail_plane(&ss.plane)];
            let body = match path_points(&curves_in(ps, path), start)? {
                Some(path) => {
                    let pts = kernel::point_path_points(&path);
                    let path_start = pts.first().copied().unwrap_or(start);
                    let samples = spline_as_samples.then(|| kernel::PointPath::polyline(pts.clone()));
                    let on = PathOn::Points(samples.as_ref().unwrap_or(&path));
                    let turn = super::sweep_faces::turn(doc, st, vals, f.component, orientation, twist.as_ref(), on)?;
                    crate::eval::along_rails(doc, st, rails, f.component, path_start, &planes, |rails| {
                        let ctl = crate::eval::sweep_control(vals, &turn, scale, rails, *rail_fit)?;
                        Ok(if *spline_as_samples {
                            kernel::sweep_sheet_points_with(&ss.plane, &chains, &pts, &ctl)?
                        } else if *whole_curves {
                            let one = one_curve(ss);
                            kernel::sweep_sheet_point_path_whole_curves(&ss.plane, &chains, &path, &ctl, &|s, t| one.joins(s, t))?
                        } else {
                            kernel::sweep_sheet_point_path_with(&ss.plane, &chains, &path, &ctl)?
                        })
                    })?
                }
                None => {
                    let segs = path_segments_at(&curves_in(ps, path), start, Some(&ss.plane))?;
                    let path_start = segs.first().map_or(start, kernel::PathSeg::start);
                    let turn = super::sweep_faces::turn(doc, st, vals, f.component, orientation, twist.as_ref(), PathOn::Segs(&segs))?;
                    crate::eval::along_rails(doc, st, rails, f.component, path_start, &planes, |rails| {
                        let ctl = crate::eval::sweep_control(vals, &turn, scale, rails, *rail_fit)?;
                        sheet_swept(ss, &chains, &segs, &ctl, *whole_curves)
                    })?
                }
            };
            let traced = crate::lineage::ChainRoles { sketch: ss, chains: &chains }.tool(body);
            push_sheet(st, f, traced);
            stays_a_surface(st, *stays_surface);
            Ok(())
        }
        FeatureKind::SurfaceLoft {
            sections,
            continuity,
            crown,
            rails,
            rail_fit,
            adapt_guide,
            guide_alignment,
            centerline,
            merge_tangent,
            faced,
            stays_surface,
            connectors,
            leave,
            sampled_ends,
            sampled_sections,
            keep_between,
            rails_leaning,
            measured_spacing,
            omit_construction,
            measured_ends,
            steady_halves,
        } => {
            // How its sections are spaced (#33625): a loft saved before keeps the spacing it had.
            let homogeneous_spacing = !*measured_spacing;
            use kernel::Continuity::{G0, G1};
            let keep_between = loft_keep_between(*keep_between, sections.len())?;
            // Kept between two sections: only where the walls are skinned through the sections
            // exactly, each section a line of its walls' surfaces.
            let blended = |why: &str| -> Result<()> {
                match keep_between {
                    Some(_) => Err(DocError::Invalid(format!(
                        "this surface loft cannot stop at an inner section: {why}, so the sections are not lines of its walls"
                    ))),
                    None => Ok(()),
                }
            };
            let in_space = sections.iter().any(|s| section_in_space(st, s));
            let sketch_only = sections.iter().all(|s| s.body.is_none());
            let planar = !in_space && sketch_only;
            // Connectors and end angles (#16528) go where the plain loft does: planar sketch
            // sections, both ends g0.
            let leaving = crate::LoftEndLeave::any_set(leave);
            if *merge_tangent && (centerline.is_some() || !planar || !rails.is_empty() || *continuity != [G0; 2]) {
                return Err(DocError::Invalid("merging tangent edges needs planar sketch sections, G0 ends and no guide".into()));
            }
            // Connectors on sections drawn in 3D sketches (#34055) pair as on planar ones: both
            // ends g0, no rails and no end angles there yet.
            let space_connected = !planar && sketch_only && !leaving && rails.is_empty() && *continuity == [G0, G0];
            if !connectors.is_empty() || leaving {
                if !planar && !space_connected {
                    return Err(DocError::Invalid(
                        "not supported yet: connectors, end angles or strengths on a surface loft through 3D sketch curves or a body's edges".into(),
                    ));
                }
                if leaving && let Some(end) = continuity.iter().position(|c| *c != G0) {
                    let which = if end == 0 { "first" } else { "last" };
                    return Err(DocError::Invalid(format!(
                        "an end angle or strength needs both ends of the surface loft at g0, and the {which} end is above it: set it to g0, or set both ends back to angle 0 and strength 1"
                    )));
                }
                if !connectors.is_empty() && *continuity != [G0, G0] {
                    return Err(DocError::Invalid("not supported yet: loft connectors on a surface loft whose ends are above g0".into()));
                }
                if leaving && !rails.is_empty() {
                    return Err(DocError::Invalid(
                        "a loft that follows guide rails takes no end angle or strength: remove the rails, or set both ends back to angle 0 and strength 1"
                            .into(),
                    ));
                }
            }
            // A centerline (#7754): the walls of the solid loft along it, without its two ends.
            if let Some(line) = centerline {
                // The command refuses these together, so only a file edited by hand holds both:
                // said, not built without the connectors.
                if !connectors.is_empty() || leaving {
                    return Err(DocError::Invalid(
                        "a surface loft along a centerline takes no connectors, end angle or strength: remove them, or the centerline".into(),
                    ));
                }
                if keep_between.is_some() {
                    return Err(DocError::Invalid(
                        "not supported yet: keeping the part between two sections of a surface loft along a centerline: keep the whole loft, or remove the centerline"
                            .into(),
                    ));
                }
                return surface_loft_along_centerline(
                    doc,
                    st,
                    f,
                    sections,
                    line,
                    planar,
                    rails,
                    *continuity,
                    *stays_surface,
                    homogeneous_spacing,
                    *omit_construction,
                );
            }
            if space_connected && !connectors.is_empty() {
                let (secs, joins) = space_loft_sections(doc, st, f, sections, *omit_construction)?;
                let points = space_connector_points(doc, st, f, sections, connectors, *omit_construction)?;
                let body = kernel::loft_sheet_space_connected(&secs, &joins, &points, *faced, homogeneous_spacing, *steady_halves)
                    .map_err(space_connected_failure)?;
                let body = loft_kept_between(body, keep_between, &secs)?;
                let name = new_name(st, f, 0);
                st.bodies.push(ModelBody::new(name, body, f.id));
                stays_a_surface(st, *stays_surface);
                return Ok(());
            }
            let at_g0 = *continuity == [G0, G0];
            let plain = planar && at_g0;
            // Ends above g0 through planar sketch sections are square to the sections' planes,
            // exactly, as a solid loft's (#20545); designs saved before keep their sampled ends.
            // A section that is one straight run has no plane of its own for solidcore's square
            // end to take, so a loft with one keeps the ends it always had.
            if planar && !plain && !*sampled_ends && rails.is_empty() {
                let mut secs = Vec::with_capacity(sections.len());
                let mut sketches = Vec::with_capacity(sections.len());
                let mut joins = Vec::with_capacity(sections.len());
                for (i, sec) in sections.iter().enumerate() {
                    let raw = loft_section_sketch(doc, st, sec)?;
                    let (ss, chain) = planar_loft_section(doc, raw, f, sec, *omit_construction).map_err(|e| in_loft_section(e, i, raw))?;
                    joins.push(section_joins(&ss, &chain));
                    secs.push((ss.plane, chain));
                    sketches.push(ss);
                }
                if secs.iter().all(|(_, chain)| kernel::loft_section_spans_plane(chain)) {
                    let body = kernel::loft_sheet_square_ends(
                        &secs,
                        &joins,
                        *faced,
                        *continuity,
                        *crown,
                        homogeneous_spacing,
                        !*measured_ends,
                        *steady_halves,
                    )?;
                    let body = planar_loft_kept_between(body, keep_between, &secs)?;
                    let loops: Vec<cad_values::Loop2> = secs.iter().map(|(_, c)| cad_values::Loop2 { segs: c.clone() }).collect();
                    let traced = crate::lineage::SectionRoles {
                        sections: sketches.iter().zip(&loops).map(|(s, lp)| (crate::lineage::SectionCurves::Sketch(s), vec![lp])).collect(),
                    }
                    .tool(body);
                    push_sheet(st, f, traced);
                    stays_a_surface(st, *stays_surface);
                    return Ok(());
                }
            }
            // Sections drawn in a 3D sketch, both ends g0: the loft runs through their own curves,
            // exactly, with guide rails or without (#32055), open or closed (#32025). A loft saved
            // before that, with no rails, keeps its sampled blend (`sampled_sections`), so what
            // refers to its faces and edges still finds them; closed sections the blend never
            // built, so they are lofted exactly however the loft was saved.
            let space = if at_g0 && ((in_space && sketch_only) || (!sketch_only && !rails.is_empty())) {
                Some(space_loft_sections(doc, st, f, sections, *omit_construction)?)
            } else {
                None
            };
            let closed = space.as_ref().is_some_and(|(secs, _)| secs.iter().any(kernel::space_loft_section_closed));
            let space_exact = space.is_some() && (!rails.is_empty() || !*sampled_sections || closed);
            let tangent_end = match *continuity {
                [G1, G0] if planar && sections.len() == 2 => Some((0, crown[0])),
                [G0, G1] if planar && sections.len() == 2 => Some((1, crown[1])),
                _ => None,
            };
            if !at_g0 && !rails.is_empty() {
                if !rail_fit.is_scale() {
                    return Err(DocError::Invalid("a guided G1/G2 surface loft needs Scale guide fit".into()));
                }
                blended("with a guide rail and an end at G1 or G2 it is fitted through its sections")?;
                let alignment = (*adapt_guide, *guide_alignment);
                let (body, notes) = guided_continuity_loft(doc, st, f, sections, *continuity, *crown, rails, alignment, *omit_construction)?;
                for note in &notes {
                    append_warning(warning, boundary_notice(note));
                }
                push_sheet(st, f, numbered(body));
                stays_a_surface(st, *stays_surface);
                return Ok(());
            }
            if let Some((secs, joins)) = space.filter(|_| space_exact) {
                let start = secs
                    .first()
                    .and_then(|s| match s {
                        kernel::SpaceLoftSection::Planar { plane, segs } => segs.first().map(|seg| plane.to_world(seg.start())),
                        kernel::SpaceLoftSection::Space(path) => kernel::point_path_points(path).first().copied(),
                        kernel::SpaceLoftSection::Edges { start, .. } => Some(*start),
                    })
                    .unwrap_or_default();
                let unrailed = rails.is_empty();
                // The exact loft has no crown (both ends g0), but the sampled blend this used to
                // be refused a stored crown out of its range: a file that says one still is.
                if unrailed && !crown.iter().all(|c| c.is_finite() && (-0.9..=3.0).contains(c)) {
                    return Err(DocError::Invalid("a loft's crown must be between -0.9 and 3".into()));
                }
                // The loft through the sections' own curves.
                let planes: Vec<_> = secs
                    .iter()
                    .filter_map(|s| match s {
                        kernel::SpaceLoftSection::Planar { plane, .. } => Some(crate::eval::rail_plane(plane)),
                        kernel::SpaceLoftSection::Space(_) | kernel::SpaceLoftSection::Edges { .. } => None,
                    })
                    .collect();
                let fit = crate::eval::loft_rail_fit(*rail_fit, *rails_leaning, rails.len());
                let made = crate::eval::along_rails(doc, st, rails, f.component, start, &planes, |rails| {
                    // The pieces of one drawn curve are one curve for the loft (#17014).
                    Ok(if *faced {
                        kernel::loft_sheet_space_with_rails_joined(&secs, &joins, &rails, fit, homogeneous_spacing, *steady_halves)?
                    } else {
                        kernel::loft_sheet_space_with_rails_legacy_sides(&secs, &joins, &rails, fit, homogeneous_spacing, *steady_halves)?
                    })
                });
                let body = match made {
                    Ok(body) => body,
                    // With rails main refused what the exact loft refuses, and still does. The
                    // blend refuses closed sections: theirs is the exact loft's answer.
                    Err(e) if !unrailed || closed => return Err(e),
                    // Without rails main blended open sections: wherever the exact loft has no
                    // answer, the blend still builds them, saying why. A stop is passed on.
                    Err(e) => {
                        let note = space_loft_blend_note(e)?;
                        blended(&note)?;
                        loft_blend(st, f, sections, *continuity, *crown, doc, *omit_construction)?;
                        append_warning(
                            warning,
                            format!(
                                "{note}: the surface is blended through {BLEND_STATIONS} points sampled along each section and may round its corners"
                            ),
                        );
                        stays_a_surface(st, *stays_surface);
                        return Ok(());
                    }
                };
                let body = loft_kept_between(body, keep_between, &secs)?;
                let name = new_name(st, f, 0);
                st.bodies.push(ModelBody::new(name, body, f.id));
                stays_a_surface(st, *stays_surface);
                return Ok(());
            }
            if !plain && tangent_end.is_none() {
                blended("its sections are blended through points sampled along them")?;
                let mut mixed = None;
                if !sketch_only
                    && let Some((body, corners)) = closed_edge_loft(st, f, sections, *continuity, *crown, doc, *omit_construction, &mut mixed)?
                {
                    if corners {
                        append_warning(
                            warning,
                            format!(
                                "a section has corners: the surface runs through at least {BLEND_STATIONS} points of each section and may round them. The sections pair by position along their length, not corner to corner"
                            ),
                        );
                    }
                    let name = new_name(st, f, 0);
                    st.bodies.push(ModelBody::new(name, body, f.id));
                    stays_a_surface(st, *stays_surface);
                    return Ok(());
                }
                loft_blend(st, f, sections, *continuity, *crown, doc, *omit_construction)?;
                if let Some(note) = mixed {
                    append_warning(warning, note);
                }
                stays_a_surface(st, *stays_surface);
                return Ok(());
            }
            let mut secs = Vec::with_capacity(sections.len());
            let mut sketches = Vec::with_capacity(sections.len());
            let mut joins = Vec::with_capacity(sections.len());
            for (i, sec) in sections.iter().enumerate() {
                let raw = loft_section_sketch(doc, st, sec)?;
                let (ss, chain) = planar_loft_section(doc, raw, f, sec, *omit_construction).map_err(|e| in_loft_section(e, i, raw))?;
                joins.push(section_joins(&ss, &chain));
                secs.push((ss.plane, chain));
                sketches.push(ss);
            }
            let body = if let Some((at, end_crown)) = tangent_end {
                let pair: &[(Plane, Vec<Seg2>); 2] =
                    secs.as_slice().try_into().map_err(|_| DocError::Invalid("a G1 loft needs two sections".into()))?;
                if !pair.iter().all(|(_, chain)| kernel::loft_section_closed(chain)) {
                    // Open sections still use the frame construction. A closed pair,
                    // on the other hand, must never be rebuilt from sampled points.
                    blended("its sections are blended through points sampled along them")?;
                    loft_blend(st, f, sections, *continuity, *crown, doc, *omit_construction)?;
                    stays_a_surface(st, *stays_surface);
                    return Ok(());
                }
                kernel::loft_sheet_planar_g1(pair, at, end_crown, *faced)?
            } else {
                // The rails run from the end at the first section.
                let start = secs.first().and_then(|(p, c)| c.first().map(|seg| p.to_world(seg.start()))).unwrap_or_default();
                let planes: Vec<_> = secs.iter().map(|(p, _)| crate::eval::rail_plane(p)).collect();
                let fit = crate::eval::loft_rail_fit(*rail_fit, *rails_leaning, rails.len());
                let shaped: Vec<super::loft_shape::ShapeSection> =
                    sketches.iter().zip(&secs).map(|(ss, (_, chain))| super::loft_shape::ShapeSection { ss, segs: chain.as_slice() }).collect();
                let shape = kernel::LoftShape {
                    homogeneous_spacing,
                    steady_halves: *steady_halves,
                    ..super::loft_shape::kernel_shape(connectors, leave, &shaped)?
                };
                // The pieces of one drawn curve are one curve for the loft (#17014); with `faced`
                // off, each wall along its skinned surface's normal, as designs saved before it.
                if *merge_tangent {
                    kernel::loft_sheet_merge_tangent(&secs, &joins, *faced, &shape)?
                } else {
                    crate::eval::along_rails(doc, st, rails, f.component, start, &planes, |rails| {
                        Ok(kernel::loft_sheet_shaped(&secs, &joins, &rails, fit, *faced, &shape)?)
                    })?
                }
            };
            let body = planar_loft_kept_between(body, keep_between, &secs)?;
            // Each wall named by the section curves it runs between, as a loft's sides are.
            let loops: Vec<cad_values::Loop2> = secs.iter().map(|(_, c)| cad_values::Loop2 { segs: c.clone() }).collect();
            let traced = crate::lineage::SectionRoles {
                sections: sketches.iter().zip(&loops).map(|(s, lp)| (crate::lineage::SectionCurves::Sketch(s), vec![lp])).collect(),
            }
            .tool(body);
            push_sheet(st, f, traced);
            stays_a_surface(st, *stays_surface);
            Ok(())
        }
        FeatureKind::SurfaceOffset { faces, body, distance, chain, tolerance, stays_surface, shown_pick, picks_on_bodies, corners } => {
            let d = val(vals, distance, Kind::Length)?;
            let tol = match tolerance {
                Some(t) => val(vals, t, Kind::Length)?,
                None => 0.01,
            };
            // a design saved before `corners` moves each face on its own, as it always did (#32027)
            let corners = corners.unwrap_or(kernel::OffsetCorners::Apart);
            let placed = body.as_ref().filter(|_| *picks_on_bodies).map(|b| source_shown(doc, st, f, b)).transpose()?;
            let faces: Vec<Vec3> = crate::plain(faces).into_iter().map(|p| where_shown(placed.as_ref(), p)).collect();
            let (made, kept_apart, cross) = from_shown(doc, st, f, *shown_pick, |st| {
                let i = body_at(st, body, &faces)?;
                let Some(mb) = st.bodies.get(i) else { return Err(DocError::Invalid("body".into())) };
                let picks = if *chain { smooth_chain(mb, &faces) } else { faces.clone() };
                let mut picked: Vec<usize> = Vec::new();
                for p in &picks {
                    let fi = crate::appearance::face_index_at(mb, *p)
                        .ok_or_else(|| DocError::Invalid(format!("Offset: no face of {} at {p}", mb.name)))?;
                    if !picked.contains(&fi) {
                        picked.push(fi);
                    }
                }
                let (moved, kept_apart) = kernel::offset_surface_with(&mb.body, &picked, d, tol, corners)?;
                // Joined, two faces that share no corner can still move through each other: said,
                // and built as it always was (#40106). Moved apart, faces may cross as asked.
                let cross = if d != 0.0 && corners == kernel::OffsetCorners::Extended {
                    match kernel::offsets_that_cross(&mb.body, &moved) {
                        Ok(cross) => cross.map(|c| offsets_cross(&c, &mb.name)),
                        Err(e @ kernel::KernelError::Stopped(_)) => return Err(e.into()),
                        Err(e) => {
                            log::warn!("Surface Offset `{}`: its faces could not be compared for crossing each other: {e}", f.name);
                            None
                        }
                    }
                } else {
                    None
                };
                Ok((Traced::step(moved, &[&mb.traced()]), kept_apart, cross))
            })?;
            // faces extended corners could not join move apart: never silently (#32027)
            for note in kept_apart {
                append_warning(warning, format!("Offset: {note}"));
            }
            if let Some(cross) = cross {
                append_warning(warning, format!("Offset: {cross}"));
            }
            let name = new_name(st, f, 0);
            st.bodies.push(ModelBody::traced_new(name, made, f.id));
            stays_a_surface(st, *stays_surface);
            Ok(())
        }
        FeatureKind::SurfaceMidsurface {
            body,
            faces,
            max_thickness,
            min_thickness,
            min_aspect,
            carry_holes,
            suppress_holes_below,
            stitch,
            remove_original,
            tolerance,
            bridge_root_fillets,
            faces_one_way,
        } => {
            use crate::midsurface as mid;
            let max = val(vals, max_thickness, Kind::Length)?;
            let min = match min_thickness {
                Some(e) => val(vals, e, Kind::Length)?,
                None => 0.0,
            };
            let below = match suppress_holes_below {
                Some(e) => val(vals, e, Kind::Length)?,
                None => 0.0,
            };
            let picks: Vec<Vec3> = crate::plain(faces);
            let (pairs, rest) = picks.as_chunks::<2>();
            if picks.is_empty() || !rest.is_empty() {
                return Err(DocError::Invalid("Midsurface: `faces` must hold two points for each pair of faces".into()));
            }
            let points: Vec<[[f64; 3]; 2]> = pairs.iter().map(|[a, b]| [[a.x, a.y, a.z], [b.x, b.y, b.z]]).collect();
            let i = body_at(st, body, &picks)?;
            let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
            // The sheets are built in the solid's frame and placed with this feature's component,
            // so the solid must be in it, as a reduced mesh's source must.
            if doc.model_body_component(&mb) != f.component {
                return Err(DocError::Invalid("Midsurface: activate the solid's component before building its midsurface".into()));
            }
            // No tolerance stored: each freeform wall's own default. A stored one must stay a
            // length above 0 (a parameter edit can make it 0, which is not the default).
            let mid_tolerance = match tolerance {
                Some(e) => {
                    let t = val(vals, e, Kind::Length)?;
                    if !(t.is_finite() && t > 0.0) {
                        return Err(DocError::Invalid(format!("Midsurface: the tolerance must be a length above 0, not {t}")));
                    }
                    t
                }
                None => 0.0,
            };
            let defaults = mid::Options::default();
            let opts = mid::Options {
                min_thickness: min,
                max_thickness: max,
                min_aspect: min_aspect.unwrap_or(defaults.min_aspect),
                mid_tolerance,
                ..defaults
            };
            let build = mid::Build { carry_holes: *carry_holes, suppress_holes_below: below };
            let mid::Built { bodies, notes, numbers } =
                mid::build_at(&mb.body, &opts, &points, &build, *stitch, *faces_one_way, *bridge_root_fillets)?;
            // The sheets are read in the solid's own frame: a placement the solid has (a body
            // offset) goes with them, as a reduced mesh's does, unless the new body has its own.
            let source_offset = doc.model_body_offset(&mb).copied();
            for (k, made) in bodies.into_iter().enumerate() {
                let name = new_name(st, f, k);
                let made = match source_offset.filter(|_| !doc.body_offsets.contains_key(&name)) {
                    Some(offset) => kernel::transform_matrix(&made, offset)?,
                    None => made,
                };
                let made = match &numbers {
                    Some(n) => crate::lineage::numbered_rebuilt_as(made, f.id, &n.iter().map(|k| format!("face:{k}")).collect::<Vec<_>>()),
                    None => Traced::step(made, &[&mb.traced()]),
                };
                st.bodies.push(ModelBody::traced_new(name, made, f.id));
            }
            if *remove_original {
                // The records tied to the solid go with it, as a boolean's do.
                st.bodies.retain(|b| b.name != mb.name);
                st.threads.retain(|t| t.body != mb.name);
                st.surface_sheets.retain(|s| s.body != mb.name);
            }
            // Never silent: what the sheets leave out is the feature's warning.
            if !notes.is_empty() {
                *warning = Some(format!("Midsurface: {}", notes.join("; ")));
            }
            Ok(())
        }
        FeatureKind::SurfaceRuled {
            body,
            edges,
            distance,
            mode,
            angle,
            direction,
            flip,
            corners,
            face,
            far,
            stays_surface,
            shown_pick,
            picks_on_bodies,
            chain_side,
        } => {
            let d = val(vals, distance, Kind::Length)?;
            let mode = match mode {
                RuledMode::Normal => kernel::RuledMode::Normal,
                RuledMode::Tangent => kernel::RuledMode::Tangent,
                RuledMode::Angle => {
                    let a = angle.as_ref().ok_or_else(|| DocError::Invalid("a ruled surface at an angle needs `angle`".into()))?;
                    kernel::RuledMode::Angle { angle: val(vals, a, Kind::Angle)?, reference: direction.map(Vec3::from) }
                }
                RuledMode::Direction => kernel::RuledMode::Direction(
                    direction.map(Vec3::from).ok_or_else(|| DocError::Invalid("a ruled surface along a direction needs `direction`".into()))?,
                ),
            };
            let corners = match corners {
                RuledCorners::Mitre => kernel::RuledCorners::Mitre,
                RuledCorners::Round => kernel::RuledCorners::Round,
            };
            let placed = if *picks_on_bodies { Some(source_shown(doc, st, f, body)?) } else { None };
            let shown = |points: &[crate::Position]| -> Vec<Vec3> { points.iter().map(|p| where_shown(placed.as_ref(), p.0)).collect() };
            let chain_side = chain_side
                .map(|s| (where_shown(placed.as_ref(), s.point.0), placed.as_ref().map_or(s.tangent.0, |m| crate::apply_vector(m, s.tangent.0))));
            let r = kernel::Ruled { distance: d, mode, flip: *flip, corners, face: face.map(|p| where_shown(placed.as_ref(), p.0)), chain_side };
            let handles: Vec<Option<Vec<Vec3>>> = far.iter().map(|h| h.as_ref().map(|pts| shown(pts))).collect();
            let edges = shown(edges);
            let notes = std::cell::RefCell::new(Vec::new());
            let made = from_shown(doc, st, f, *shown_pick, |st| {
                let mb = st.body(body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
                let (strip, said) = kernel::ruled_surface_noted(&mb.body, &edges, &r, &handles)?;
                notes.replace(said);
                Ok(Traced::step(strip, &[&mb.traced()]))
            })?;
            // Never silent: a strip that can't be as wide as asked all along its edge (#40871).
            for said in notes.take().iter().filter_map(|n| ruled_note(n, d)) {
                super::append_warning(warning, said);
            }
            let name = new_name(st, f, 0);
            st.bodies.push(ModelBody::traced_new(name, made, f.id));
            stays_a_surface(st, *stays_surface);
            Ok(())
        }
        FeatureKind::SurfaceUntrim { holes, outer, full, in_place, .. } => {
            let outer = match (*outer, *full) {
                (true, true) => kernel::UntrimOuter::Full,
                (o, _) => o.into(),
            };
            // Each face where it is looked for: one kept on its body where the body is shown, as the
            // copy is made from there; one untrimmed where it is on the body as it is.
            let mut picks = f.kind.untrim_faces();
            let mut first = None;
            for (k, pick) in picks.iter_mut().enumerate() {
                let replace = *in_place && st.bodies.iter().find(|b| b.name == pick.body).is_some_and(|b| b.body.is_surface());
                let placed = if pick.picks_on_bodies && !replace { Some(source_shown(doc, st, f, &pick.body)?) } else { None };
                pick.point.0 = where_shown(placed.as_ref(), pick.point.0);
                if k == 0 {
                    first = placed;
                }
            }
            // (the holes are the first face's)
            let holes = holes.as_ref().map(|points| points.iter().map(|p| where_shown(first.as_ref(), p.0)).collect());
            let ask = UntrimAsk { holes, outer, in_place: *in_place };
            untrim_faces(doc, st, f, &picks, &ask, warning)
        }
        _ => Err(DocError::Invalid("not a surface feature".into())),
    }
}

/// What an Untrim asks of each of its faces.
struct UntrimAsk {
    /// Points on the holes to take away; `None`: every hole.
    holes: Option<Vec<Vec3>>,
    outer: kernel::UntrimOuter,
    in_place: bool,
}

/// Untrim's faces `picks` (its `face`, then its `additional_faces`, #34052), each untrimmed as
/// [`UntrimAsk`] says. A surface body's faces are untrimmed where they are when asked, one after
/// another on the body (each followed by the kernel's history of the untrims so far, refused where
/// that doesn't lead to one face), and the body replaced once; any other face is copied out as a new
/// surface body of its own, named in pick order, from the model its own pick was made in
/// ([`UntrimFace::shown_pick`]; the point of one kept on its body is given there too), as an Untrim
/// of that face alone would make it. A pick on a face
/// already picked untrims it once, said so. Every result is made before the model changes: a face
/// that can't be untrimmed fails the feature, named, and nothing of it is kept.
fn untrim_faces(doc: &Document, st: &mut ModelState, f: &Feature, picks: &[UntrimFace], ask: &UntrimAsk, warning: &mut Option<String>) -> Result<()> {
    let several = picks.len() > 1;
    // A face's failure, with several faces, says which face, keeping its kind (a refusal stays a
    // refusal, a failure a failure); a stop, a panic and any other error pass on as they are.
    let named = |pick: &UntrimFace, e: DocError| -> DocError {
        if !several {
            return e;
        }
        let at = format!("Untrim: the face of `{}` at {}", pick.body, pick.point.0);
        match e {
            DocError::Kernel(kernel::KernelError::Invalid(why)) => DocError::Kernel(kernel::KernelError::Invalid(format!("{at}: {why}"))),
            DocError::Kernel(kernel::KernelError::Failed(why)) => DocError::Kernel(kernel::KernelError::Failed(format!("{at}: {why}"))),
            DocError::Invalid(why) => DocError::Invalid(format!("{at}: {}", why.trim_start_matches("Untrim: "))),
            e => e,
        }
    };
    let find = |mb: &ModelBody, pick: &UntrimFace| -> Result<usize> {
        crate::appearance::face_index_at(mb, pick.point.0)
            .ok_or_else(|| DocError::Invalid(format!("Untrim: no face of {} at {}", mb.name, pick.point.0)))
    };
    // Full on a face that isn't held as a cylinder, cone, sphere or torus restores its span:
    // said so (#34053).
    let mut span_only: Vec<UntrimFace> = Vec::new();
    let mut again: Vec<&UntrimFace> = Vec::new();
    let mut one = |mb: &ModelBody, fi: usize, pick: &UntrimFace, replace: bool| -> Result<kernel::Body> {
        if ask.outer == kernel::UntrimOuter::Full {
            // as the kernel decides: a face held as its analytic cylinder, cone, sphere or
            // torus, not a spline found to be one
            use kernel::FaceSurface as S;
            let analytic =
                matches!(kernel::face_surface(&mb.body, fi), Some(S::Cylinder { .. } | S::Cone { .. } | S::Sphere { .. } | S::Torus { .. }));
            if !analytic || kernel::face_label(&mb.body, fi) == kernel::FaceLabel::Spline {
                span_only.push(pick.clone());
            }
        }
        let which = match &ask.holes {
            None => kernel::UntrimHoles::All,
            Some(points) => kernel::UntrimHoles::At(points),
        };
        Ok(kernel::untrim(&mb.body, fi, which, ask.outer, replace)?)
    };
    // The surface bodies untrimmed where they are, in the order first picked, each with its
    // picks; every other pick is copied out.
    let mut in_place: Vec<(usize, Vec<&UntrimFace>)> = Vec::new();
    let mut copied: Vec<&UntrimFace> = Vec::new();
    for pick in picks {
        let i = st.bodies.iter().position(|b| b.name == pick.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", pick.body)))?;
        if !(ask.in_place && st.bodies.get(i).is_some_and(|b| b.body.is_surface())) {
            copied.push(pick);
        } else if let Some((_, on)) = in_place.iter_mut().find(|(at, _)| *at == i) {
            on.push(pick);
        } else {
            in_place.push((i, vec![pick]));
        }
    }
    // Untrimmed where they are: each body kept stays in its own frame.
    let mut remade: Vec<(usize, ModelBody)> = Vec::new();
    for (i, on) in &in_place {
        let Some(mb) = st.bodies.get(*i) else { return Err(DocError::Invalid("body".into())) };
        // Which picks are on one face is told on the body before any is untrimmed: each kept pick
        // with its face there.
        let mut kept: Vec<(&UntrimFace, usize)> = Vec::new();
        for &pick in on {
            let fi = find(mb, pick).map_err(|e| named(pick, e))?;
            if kept.iter().any(|(_, k)| *k == fi) {
                again.push(pick);
            } else {
                kept.push((pick, fi));
            }
        }
        let mut current = mb.clone();
        // The faces of `mb` each face of `current` came from, by the history of the untrims so far
        // (none: an untrim gave none). A pick's face is followed by it alone, never by its name,
        // which the bodies made on the way don't have, or the pick's point, which an outer boundary
        // restored may have grown another face over.
        let mut from: Option<Vec<Vec<usize>>> = Some((0..mb.body.face_count()).map(|k| vec![k]).collect());
        // The one face of `current` that came from the face `at` of `mb`; none where there is no
        // history, none did, or several did.
        let resolve = |from: &Option<Vec<Vec<usize>>>, at: usize| -> Option<usize> {
            let mut now = from.as_ref()?.iter().enumerate().filter(|(_, faces)| faces.contains(&at)).map(|(k, _)| k);
            now.next().filter(|_| now.next().is_none())
        };
        // A pick whose face can't be followed is refused, never left out without a word.
        let lost = |pick: &UntrimFace| {
            named(
                pick,
                DocError::Invalid("Untrim: the face can't be found again once the faces before it are untrimmed: untrim it on its own".into()),
            )
        };
        // the faces of `mb` untrimmed so far
        let mut done: Vec<usize> = Vec::new();
        for (pick, at) in kept {
            let Some(fi) = resolve(&from, at) else {
                return Err(lost(pick));
            };
            if done.iter().any(|&k| resolve(&from, k) == Some(fi)) {
                return Err(lost(pick));
            }
            let made = one(&current, fi, pick, true).map_err(|e| named(pick, e))?;
            from = from.as_ref().zip(made.history()).map(|(from, history)| {
                let origins = |f: &kernel::history::FaceProv| -> Vec<usize> {
                    f.origins
                        .iter()
                        .filter_map(|o| match *o {
                            kernel::history::FaceOrigin::Face { operand: 0, face } => from.get(face),
                            _ => None,
                        })
                        .flatten()
                        .copied()
                        .collect()
                };
                history.faces.iter().map(origins).collect()
            });
            current = current.remade(current.traced().then(made));
            done.push(at);
        }
        remade.push((*i, current));
    }
    // Copied out: new sheets made in this feature's frame, in pick order, each from the model its
    // own pick was made in.
    let mut made: Vec<Traced> = Vec::new();
    {
        let modelled: &ModelState = st;
        let shown = if copied.iter().any(|pick| pick.shown_pick) { Some(crate::eval::state_in_frame(doc, modelled, f.component)?) } else { None };
        // The faces copied so far, as the bodies are modelled: a body may number its faces otherwise
        // where it is shown (the kernel makes some anew to move them), so two picks of one body in
        // different frames are told apart on the modelled one, each point taken back to it.
        let mut seen: Vec<(&str, Option<usize>)> = Vec::new();
        for &pick in &copied {
            let from = shown.as_deref().filter(|_| pick.shown_pick).unwrap_or(modelled);
            let mb = from.body(&pick.body).ok_or_else(|| DocError::Unknown(format!("body `{}`", pick.body)))?;
            let fi = find(mb, pick).map_err(|e| named(pick, e))?;
            let on_model = match modelled.body(&pick.body).filter(|_| pick.shown_pick) {
                Some(own) => crate::mat_inverse(&crate::eval::shown_in_frame(doc, f.component, own)?)
                    .and_then(|back| crate::appearance::face_index_at(own, crate::apply_point(&back, pick.point.0))),
                None => Some(fi),
            };
            if on_model.is_some() && seen.contains(&(pick.body.as_ref(), on_model)) {
                again.push(pick);
                continue;
            }
            seen.push((pick.body.as_ref(), on_model));
            let copy = one(mb, fi, pick, false).map_err(|e| named(pick, e))?;
            made.push(mb.traced().then(copy));
        }
    }
    for (i, body) in remade {
        if let Some(slot) = st.bodies.get_mut(i) {
            *slot = body;
        }
    }
    // Named in the order made, as the session pins the names of a feature's bodies: a repeat
    // pick makes no body and takes no name.
    for (k, made) in made.into_iter().enumerate() {
        let name = new_name(st, f, k);
        st.bodies.push(ModelBody::traced_new(name, made, f.id));
    }
    for pick in again {
        append_warning(warning, format!("Untrim: `{}` at {} picks a face already picked: it is untrimmed once.", pick.body, pick.point.0));
    }
    for pick in span_only {
        append_warning(
            warning,
            if several {
                format!(
                    "Untrim: the face of `{}` at {} isn't held as a cylinder, cone, sphere or torus, so its full outer boundary is restored to the face's span.",
                    pick.body, pick.point.0
                )
            } else {
                "Untrim: the face isn't held as a cylinder, cone, sphere or torus, so a full outer boundary is restored to the face's span."
                    .to_string()
            },
        );
    }
    Ok(())
}

/// A Surface Loft's `keep_between` checked against its `count` sections: `None` for none, or
/// for the first and the last section (the whole loft, nothing to cut).
fn loft_keep_between(keep: Option<[usize; 2]>, count: usize) -> Result<Option<[usize; 2]>> {
    match keep {
        None => Ok(None),
        Some([a, b]) if a < b && b < count => Ok(((a, b) != (0, count - 1)).then_some([a, b])),
        Some([a, b]) => Err(DocError::Invalid(format!(
            "a surface loft keeps the part between two of its {count} sections, the first before the second, counted from 0: not sections {a} and {b}"
        ))),
    }
}

/// `body`, a loft through the sections `secs`, kept between the two `keep` names.
fn loft_kept_between(body: kernel::Body, keep: Option<[usize; 2]>, secs: &[kernel::SpaceLoftSection]) -> Result<kernel::Body> {
    match keep {
        Some(keep) => Ok(kernel::loft_sheet_relimited(&body, secs, keep)?),
        None => Ok(body),
    }
}

/// [`loft_kept_between`] for a loft through planar sections.
fn planar_loft_kept_between(body: kernel::Body, keep: Option<[usize; 2]>, secs: &[(Plane, Vec<Seg2>)]) -> Result<kernel::Body> {
    if keep.is_none() {
        return Ok(body);
    }
    let sections: Vec<kernel::SpaceLoftSection> =
        secs.iter().map(|(plane, segs)| kernel::SpaceLoftSection::Planar { plane: *plane, segs: segs.clone() }).collect();
    loft_kept_between(body, keep, &sections)
}

/// A surface extrude to a curved or slanted face runs its walls out further, each time
/// [`SHEET_REACH_GROWTH`] times as far, looking for where they meet the face's surface, until they
/// reach the extrusion limit. The count only guards against a reach that doesn't grow.
const SHEET_REACH_TRIES: usize = 64;
const SHEET_REACH_GROWTH: f64 = 8.0;

/// The walls of `chains` on `ss`'s plane extruded from `a` to `b` along its normal. With
/// `whole_curves` each run of spans of one spline or ellipse is one wall, as Extrude's solid walls
/// are (#11687): a fit spline through five points made four faces, each joint between two an
/// edge. A Surface Extrude saved before keeps a wall per span, so its stored face names resolve.
pub(super) fn sheet_walls(ss: &SolvedSketch, chains: &[Vec<Seg2>], a: f64, b: f64, whole_curves: bool) -> Result<kernel::Body> {
    if !whole_curves {
        return Ok(kernel::extrude_sheet(&ss.plane, chains, a, b)?);
    }
    let one = one_curve(ss);
    Ok(kernel::extrude_sheet_whole_curves(&ss.plane, chains, a, b, &|s, t| one.joins(s, t))?)
}

/// The walls of `chains` on `ss`'s plane swept along `path` with the sweep options `ctl`; with
/// `whole_curves` each run of spans of one spline or ellipse is one wall, as [`sheet_walls`]
/// extrudes it.
fn sheet_swept(
    ss: &SolvedSketch,
    chains: &[Vec<Seg2>],
    path: &[kernel::PathSeg],
    ctl: &kernel::SweepOptions,
    whole_curves: bool,
) -> Result<kernel::Body> {
    if !whole_curves {
        return Ok(kernel::sweep_sheet_with(&ss.plane, chains, path, ctl)?);
    }
    let one = one_curve(ss);
    Ok(kernel::sweep_sheet_whole_curves(&ss.plane, chains, path, ctl, &|s, t| one.joins(s, t))?)
}

/// Which segments of `ss`'s profile are pieces of one curve: the Bezier spans of one spline or
/// ellipse ([`OneCurve::joins`]).
fn one_curve(ss: &SolvedSketch) -> OneCurve<'_> {
    OneCurve(crate::config::ExactSketchCurves::new(ss))
}

/// The free-form curves of a sketch, to tell which of its profile's segments are spans of one.
struct OneCurve<'a>(crate::config::ExactSketchCurves<'a>);

impl OneCurve<'_> {
    /// `s` and `t` are spans of the same spline or ellipse.
    fn joins(&self, s: &Seg2, t: &Seg2) -> bool {
        self.0.find_free_form(s).is_some_and(|id| self.0.find_free_form(t).is_some_and(|other| other == id))
    }
}

/// The level a surface extrude From Object starts at, found as a solid extrude's is
/// (`from_object`). A wall starts on a plane parallel to the sketch, so a face or plane at a
/// slant to it, and a face that is not flat, are refused.
fn sheet_from(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    ss: &SolvedSketch,
    chains: &[Vec<Seg2>],
    extent: &crate::Extent,
) -> Result<f64> {
    let regions: Vec<Region2> = chains.iter().map(|c| Region2 { outer: cad_values::Loop2 { segs: c.clone() }, holes: Vec::new() }).collect();
    let tst = state_in_frame_pinned_to(doc, st, f.component, &extent.picked_placements)?;
    // The face names follow `face_points`: To, then From.
    let name = f.face_names.get(usize::from(extent.named_picks()[0])).map(String::as_str);
    let ctx = crate::construct::Ctx { doc, vals, st: &tst, depth: 0, component: f.component };
    let from = from_object(&ctx, name, extent, &ss.plane, profiles_middle(&ss.plane, &regions), &regions)?;
    if from.slanted.is_some() {
        return Err(DocError::Invalid(
            "not supported yet: a surface extrude from a face or plane at a slant to the sketch; pick one parallel to the sketch or a point".into(),
        ));
    }
    let curved = from.face.filter(|&face| square_face_level(&tst, face, &ss.plane).is_none()).is_some_and(|(bi, fi)| {
        tst.bodies.get(bi).is_some_and(|b| !matches!(kernel::face_surface(&b.body, fi), Some(kernel::FaceSurface::Plane { .. })))
    });
    if curved {
        return Err(DocError::Invalid(
            "not supported yet: a surface extrude from a curved face; pick a flat face or plane parallel to the sketch, or a point".into(),
        ));
    }
    Ok(from.level)
}

/// A surface extrude that ends at the face, vertex or point at `to` (To Object), starting `start`
/// along the sketch normal. A point, a vertex or a flat face square to the extrusion sets the
/// length, moved past it by the To offset. Any other face (curved, or flat at a slant): the walls
/// run past the body that face belongs to and are trimmed where they meet the face's surface,
/// extended, keeping the pieces joined to the sketch. A wall that never meets that surface is
/// refused, not left running past it.
#[allow(clippy::too_many_arguments)]
fn sheet_to_object(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    ss: &SolvedSketch,
    chains: &[Vec<Seg2>],
    extent: &crate::Extent,
    to: Vec3,
    start: f64,
    whole_curves: bool,
) -> Result<kernel::Body> {
    let plane = &ss.plane;
    let n = plane.normal();
    // The target is measured where it stood when it was picked, as a solid extrude's is.
    let tst = state_in_frame_pinned_to(doc, st, f.component, &extent.picked_placements)?;
    let face =
        object_face_at_level(&tst, f.face_names.first().map(String::as_str), to, plane).filter(|face| !on_edge_without_cap(&tst, *face, to, n));
    let to_offset = extent.to_offset.as_deref().map(|e| val(vals, e, Kind::Length)).transpose()?.unwrap_or(0.0);
    let curved = face.filter(|_| curved_face(&tst, face, Some(n)).is_some());
    let Some((fi, target)) = curved.and_then(|(bi, fi)| Some((fi, tst.bodies.get(bi)?))) else {
        // A point, or a face whose level is one number.
        let level = match face.and_then(|face| square_face_level(&tst, face, plane)) {
            Some(square) => square.level,
            None => level_along(plane, to),
        };
        // Past the object by the offset, in the direction travelled.
        let end = level + if level >= start { to_offset } else { -to_offset };
        if (end - start).abs() < 1e-9 {
            return Err(DocError::Invalid("the To object is where the surface extrude starts".into()));
        }
        let (a, b) = extent_sides(vals, extent, end - start, crate::Direction::Positive, None)?;
        return sheet_walls(ss, chains, a + start, b + start, whole_curves);
    };
    if to_offset.abs() > 1e-9 {
        return Err(DocError::Invalid("not supported yet: a To offset on a surface extrude to a curved or slanted face".into()));
    }
    if extent.distance2.is_some() {
        return Err(DocError::Invalid("not supported yet: a second side on a surface extrude to a curved or slanted face".into()));
    }
    // The picked point lies on the face, so its level says which way the face is.
    let toward = if level_along(plane, to) >= start { 1.0 } else { -1.0 };
    // Each wall's start: a point on each chain at the start level picks the pieces to keep.
    let start_plane = plane.offset(start);
    let keep: Vec<Vec3> = chains.iter().filter_map(|c| c.first()).map(|s| start_plane.to_world(s.start())).collect();
    let tool = kernel::SplitTool::Face { body: &target.body, face: fi };
    // First past the whole target body. The face's surface runs on past the body, though (a
    // slanted plane), so a wall beside the body can meet it further out: while a wall still
    // runs to the far end, or none crosses the surface, the walls run out further.
    // The last try runs the walls out to just short of the extrusion limit.
    let limit = MAX_EXTRUDE_REACH - 1.0 - toward * start;
    let mut reach = through_all_distance(&tst, plane, start, std::slice::from_ref(&target.name))?;
    for tries_left in (0..SHEET_REACH_TRIES).rev() {
        let far = start + toward * reach;
        extrude_within_reach([start, far])?;
        let long = sheet_walls(ss, chains, start.min(far), start.max(far), whole_curves)?;
        let last = tries_left == 0 || reach >= limit;
        // Every wall has to be cut short of its far corners: a face as wide as one wall alone is
        // continued to the others.
        let far_plane = plane.offset(far);
        let off: Vec<Vec3> = chains.iter().flatten().flat_map(|s| [s.start(), s.end()]).map(|p| far_plane.to_world(p)).collect();
        let kept = match kernel::trim_keep(&long, &tool, kernel::TrimKeep::CutOff { at: &keep, off: &off }) {
            Ok(kept) => kept,
            Err(_) if !last => {
                reach = (reach * SHEET_REACH_GROWTH).min(limit);
                continue;
            }
            Err(e) => return Err(DocError::Invalid(format!("the surface extrude never meets the To face's surface ({e})"))),
        };
        // A wall that never met the surface still runs out to `far`; `reach` runs at least 1 past
        // the target body, so a kept wall ending within half of that met it.
        let [low, high] = kernel::levels_along(&kept, plane)?;
        let furthest = if toward > 0.0 { high } else { -low };
        if furthest <= toward * far - 0.5 {
            return Ok(kept);
        }
        if last {
            break;
        }
        reach = (reach * SHEET_REACH_GROWTH).min(limit);
    }
    Err(DocError::Invalid("part of the surface extrude never meets the To face's surface".into()))
}

/// A surface extrude To Next, starting `start` along the sketch normal: each wall runs one way
/// (`extent.direction`: positive along the normal, negative against it) until it first meets a
/// body, any face of a solid or surface body as it is ([`kernel::stop_at_bodies`]). A wall that
/// meets no body is refused, as To Object refuses one that never meets its face, and so is a
/// symmetric or two-sided To Next.
#[allow(clippy::too_many_arguments)]
fn sheet_to_next(
    doc: &Document,
    f: &Feature,
    st: &ModelState,
    ss: &SolvedSketch,
    chains: &[Vec<Seg2>],
    extent: &crate::Extent,
    start: f64,
    whole_curves: bool,
) -> Result<kernel::Body> {
    if extent.direction == crate::Direction::Symmetric || extent.distance2.is_some() {
        return Err(DocError::Invalid("not supported yet: a surface extrude To Next to both sides (symmetric or a second side)".into()));
    }
    let plane = &ss.plane;
    let toward = if extent.direction == crate::Direction::Negative { -1.0 } else { 1.0 };
    // The bodies as this feature's component sees them, as To Object measures its target. A
    // component's envelope only stands in for its contents: it stops nothing.
    let tst = state_in_frame_pinned_to(doc, st, f.component, &extent.picked_placements)?;
    let bodies: Vec<&kernel::Body> = super::to_next_bodies(&tst).into_iter().filter_map(|i| tst.bodies.get(i)).map(|b| &b.body).collect();
    if bodies.is_empty() {
        return Err(DocError::Invalid("a surface extrude To Next needs a body in its way, and the model has none".into()));
    }
    // Past every body, so a wall that meets none still runs to the far end.
    let reach = through_all_distance(&tst, plane, start, &[])?;
    let far = start + toward * reach;
    extrude_within_reach([start, far])?;
    let long = sheet_walls(ss, chains, start.min(far), start.max(far), whole_curves)?;
    // A corner of each chain's wall at the start picks the pieces to keep.
    let start_plane = plane.offset(start);
    let starts: Vec<Vec3> = chains.iter().filter_map(|c| c.first()).map(|s| start_plane.to_world(s.start())).collect();
    let (kept, met) = kernel::stop_at_bodies(&long, &bodies, &starts, plane.normal() * toward)?;
    // `reach` runs at least 1 past every body, so a wall that met one ends within half of it.
    let [low, high] = kernel::levels_along(&kept, plane)?;
    let furthest = if toward > 0.0 { high } else { -low };
    if !met || furthest > toward * far - 0.5 {
        return Err(DocError::Invalid("part of the surface extrude To Next meets no body".into()));
    }
    Ok(kept)
}

/// A surface builder's body, added to the model with what its faces came from.
/// The body a surface feature just made is a surface body even where its shells close, when the
/// feature says so (`stays_surface`, #21969); without it (designs saved before), a result that
/// closes is a solid, as it always was.
fn stays_a_surface(st: &mut ModelState, stays_surface: bool) {
    if stays_surface && let Some(made) = st.bodies.last_mut() {
        made.sheet = true;
    }
}

/// The builder can reorder the edges when it makes the record. Locate the input segment on
/// that record once, using a point inside the segment, never the pick from an earlier build.
fn source_edge(body: &Body, plane: &Plane, seg: &Seg2, source: String) -> Option<Arc<crate::naming::RimAnchor>> {
    if body.face_count() != 1 || body.edge_count() < 3 {
        return None;
    }
    let at = plane.to_world(seg.point_at(0.5));
    let (distance, edge) = kernel::comb_edge_near(body, at).ok()??;
    (distance <= body.tolerance()).then(|| Arc::new(crate::naming::RimAnchor { source, edge, turned: false }))
}

/// Anchor a patch to the first sketch id that contributes exactly one boundary segment.
/// Merging profiles can split a curve or remove it altogether. Never choose between two
/// pieces of the same curve by their location or the order the profile builder returned.
fn patch_anchor(
    body: &Body,
    plane: &Plane,
    region: &Region2,
    curves: &crate::config::ExactSketchCurves<'_>,
) -> Option<Arc<crate::naming::RimAnchor>> {
    if !region.holes.is_empty() || region.outer.segs.len() < 3 {
        return None;
    }
    let mut sources = BTreeMap::new();
    for seg in &region.outer.segs {
        if let Some(id) = curves.find(seg).or_else(|| curves.find_free_form(seg)) {
            sources.entry(id).and_modify(|unique| *unique = None).or_insert(Some(seg));
        }
    }
    let (id, seg) = sources.into_iter().find_map(|(id, seg)| Some((id, seg?)))?;
    source_edge(body, plane, seg, id)
}

/// A surface the feature built whose faces have no role of their own (a Patch, a Boundary Surface
/// through a loop or a curve network): each face named by its place in it (`face:<k>`), the name
/// geometry gives a face that lies on no other body, but from exact history, so a sketch on a flat
/// one finds it again when the surface is rebuilt (#5054).
fn numbered(body: kernel::Body) -> crate::lineage::Traced {
    let roles = (0..body.face_count()).map(|k| vec![format!("face:{k}")]).collect();
    crate::lineage::Traced::made(body, Some(roles))
}

fn push_sheet(st: &mut ModelState, f: &Feature, traced: crate::lineage::Traced) {
    let name = new_name(st, f, 0);
    st.bodies.push(ModelBody::traced_new(name, traced, f.id));
}

/// The most curves one direction of a network may list (the kernel's own cap).
const MAX_NETWORK_CURVES: usize = solidcraft_kernel::MAX_NETWORK_CURVES;

/// A loop of three or four sketch curves as one patch: four give the Coons patch of opposite pairs
/// (the first and third one way, the second and fourth the other); three collapse the side
/// opposite the first curve to the corner where the other two meet.
fn loop_patch(ss: &SolvedSketch, curves: &[String]) -> Result<kernel::Body> {
    // Each side with the curve that names it.
    let mut sides: Vec<(&String, Vec<Seg2>)> = Vec::with_capacity(curves.len());
    for id in curves {
        let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("sketch curve `{id}`")))?;
        let segs = ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci));
        if segs.is_empty() {
            return Err(DocError::Invalid(format!("curve `{id}` has no geometry to build on")));
        }
        sides.push((id, segs));
    }
    // More than four: a side a Break cut into pieces is one side still.
    while sides.len() > 4 {
        let found = sides.windows(2).position(|w| match w {
            [(_, a), (_, b)] => a.last().zip(b.first()).is_some_and(|(a, b)| carries_on(a, b)),
            _ => false,
        });
        let Some(i) = found else { break };
        let (_, next) = sides.remove(i + 1);
        if let Some((_, segs)) = sides.get_mut(i) {
            segs.extend(next);
        }
    }
    let side = |k: usize| -> Result<kernel::BoundaryCurve<'static>> {
        let Some((id, segs)) = sides.get(k) else { return Err(DocError::Invalid("a boundary curve is missing".into())) };
        Ok(kernel::BoundaryCurve {
            label: format!("curve `{id}`"),
            source: kernel::CurveSource::Sketch { plane: ss.plane, segs: segs.clone() },
            continuity: kernel::Continuity::G0,
            strength: 1.0,
        })
    };
    match sides.len() {
        4 => Ok(kernel::boundary_surface(&[side(0)?, side(2)?], &[side(1)?, side(3)?])?),
        3 => {
            // The corner the second and third curves share, whichever way each was drawn.
            let ends = |k: usize| -> Option<[Vec2; 2]> {
                let (_, c) = sides.get(k)?;
                Some([c.first()?.start(), c.last()?.end()])
            };
            let (Some(b), Some(c)) = (ends(1), ends(2)) else { return Err(DocError::Invalid("a boundary curve is missing".into())) };
            let mut best = (f64::INFINITY, Vec2::new(0.0, 0.0));
            for p in b {
                for q in c {
                    if p.dist(q) < best.0 {
                        best = (p.dist(q), (p + q) * 0.5);
                    }
                }
            }
            let apex = kernel::BoundaryCurve {
                label: "the corner opposite the first curve".into(),
                source: kernel::CurveSource::Point(ss.plane.to_world(best.1)),
                continuity: kernel::Continuity::G0,
                strength: 1.0,
            };
            Ok(kernel::boundary_surface(&[side(0)?, apex], &[side(1)?, side(2)?])?)
        }
        _ => Err(DocError::Invalid("a loop patch takes three or four curves".into())),
    }
}

/// Why a Patch finds no planar 3D loop `i` of `ss`, saved with the curves `named` or by its index
/// alone: there is none, its curves are gone, or it lies in no plane (a planar loop bent since it was
/// picked, which is not patched unasked).
fn no_planar_loop(ss: &SolvedSketch, i: usize, named: Option<&crate::Loop3d>) -> DocError {
    let loops = ss.closed_3d_loops();
    let bent = match named {
        Some(l) => loops.made_of(&l.curves).is_some_and(|(_, l)| matches!(l, solidcraft_sketch::ClosedLoop3D::Spatial(_))),
        None => loops.get(i).is_some(),
    };
    DocError::Invalid(if bent {
        format!("sketch {} has no 3D profile {i} that lies in a plane any more: pick the patch's loop again with `profiles_3d`", ss.feature)
    } else if named.is_some() {
        format!("a 3D loop of this patch is no longer in sketch `{}`: edit the patch and pick its boundary again", ss.name)
    } else {
        format!("sketch {} has no 3D profile {i}", ss.feature)
    })
}

/// The patches of the closed 3D loops of `ss` made of the curves `loops` lists (`spatial_loops` of a
/// Patch, #34059): each one fitted face whose edges are the loop's curves, read in the frame of
/// component `component`, each exact as a path through 3D sketch curves reads it, its middle filled
/// by `crown` as a fitted patch on edges is (a loop moved into a plane since it was picked gives
/// that plane). Refused by name when a loop's curves no longer close a loop of their own, or
/// close one that uses only part of them (two that cross in a plane). With each, by its edges, the
/// curve the edge is.
fn loop_3d_patches(
    doc: &Document,
    ss: &SolvedSketch,
    component: u64,
    loops: &[Vec<String>],
    crown: f64,
) -> Result<Vec<(kernel::Body, Vec<Option<String>>)>> {
    if loops.is_empty() {
        return Ok(Vec::new());
    }
    let listed = ss.closed_3d_loops();
    let mapped = path_in_frame(doc, ss, component)?;
    loops
        .iter()
        .map(|ids| {
            let refused = |why: &str| {
                DocError::Invalid(format!(
                    "{} has no closed 3D loop of the curves {} any more ({why}): pick the patch's loop again with `profiles_3d`",
                    ss.name,
                    ids.join(", ")
                ))
            };
            let (_, found) = listed.made_of(ids).ok_or_else(|| refused("one is gone, another curve joins them, or they cross"))?;
            if !found.whole() {
                return Err(refused("they cross"));
            }
            let (path, order) = path_points_from(&curves_in(&mapped, found.curves()), Vec3::new(f64::NAN, f64::NAN, f64::NAN))?
                .ok_or_else(|| DocError::Invalid("a 3D loop needs a 3D sketch curve".into()))?;
            let (patch, from) = kernel::patch_path_from(&path, crown)?;
            let curve = |piece: usize| found.curves().get(order.get(piece)?.0).cloned();
            Ok((patch, from.into_iter().map(|piece| piece.and_then(curve)).collect()))
        })
        .collect()
}

/// `b` carries on from the end of `a` along the same line or the same circle.
fn carries_on(a: &Seg2, b: &Seg2) -> bool {
    match (a, b) {
        (Seg2::Arc { center: c, radius: r, sweep: s, .. }, Seg2::Arc { center: d, radius: q, sweep: t, .. }) => {
            c.dist(*d) <= 1e-9 && (r - q).abs() <= 1e-9 && s * t > 0.0 && chain_ends_meet(a.end(), b.start())
        }
        _ => cad_geom::numbered::continues_straight(a, b),
    }
}

/// A network curve resolved in the feature's frame, owning what it is built from.
enum NetSource {
    Sketch(cad_values::Plane, Vec<Seg2>),
    Path(kernel::PointPath),
    Edges(kernel::Body, Vec<Vec3>),
    Point(Vec3),
    /// A curve in a mirror plane, with the plane where one is picked.
    Mirrored(Box<NetSource>, Option<cad_values::Plane>),
}

/// The bodies a patch's picked edges are looked for on: the body named or picked (`first`), then
/// the other surfaces, which its loop may run over (#23659).
fn patch_pick_bodies(st: &ModelState, first: usize) -> Vec<&ModelBody> {
    let others = st.bodies.iter().enumerate().filter(|(k, o)| *k != first && o.body.is_surface()).map(|(_, o)| o);
    st.bodies.get(first).into_iter().chain(others).collect()
}

/// What a patch on a loop of edges, a boundary surface through edges or an extension keeps of the
/// edges picked for it in `st` (the model before it), so they are found again when a change before
/// it moves them (#33103): where each is (`Feature::edge_refs`, #37158) and its name
/// (`Feature::edge_names`), one of each a pick. A patch: its loop's edges, then the edges with a
/// continuity of their own. A boundary surface: the edges of its U curves, then of its V curves.
/// `component` and `exact_box_pick` are the feature's. `old` is the feature this one is made again from
/// ([`Redefined`]). Both empty for every other kind, and where no pick has a name.
pub fn surface_edge_picks(
    doc: &Document,
    st: &ModelState,
    component: u64,
    kind: &FeatureKind,
    exact_box_pick: bool,
    old: Option<&Feature>,
) -> (Vec<EdgeRef>, Vec<String>) {
    // On the body a saved patch finds by its picks, as it is built.
    let saved = exact_box_pick.then(|| ModelState { exact_box_pick, ..st.clone() });
    let st = saved.as_ref().unwrap_or(st);
    let old = old.map(Redefined::of);
    let mut kept = Vec::new();
    // The next picks, given on `body` and looked for on the bodies `on`.
    let mut keep = |on: &[&ModelBody], body: Option<&crate::BodyName>, picks: &[crate::Position]| {
        let mut fresh = kept_at(on, picks);
        if let Some(old) = &old {
            old.keep(on, body, kept.len(), picks, &mut fresh);
        }
        kept.extend(fresh);
    };
    match kind {
        FeatureKind::Patch { body, edges, continuity, shown_pick, .. } if !edges.is_empty() => {
            // In the model the picks were made in, as the patch is built ([`from_shown`]).
            let shown = if *shown_pick { crate::eval::state_in_frame(doc, st, component).ok() } else { None };
            let st = shown.as_deref().unwrap_or(st);
            let Ok(first) = body_at(st, body, &crate::plain(edges)) else { return Default::default() };
            let on = patch_pick_bodies(st, first);
            let own: Vec<crate::Position> = continuity.edges.iter().map(|e| e.edge).collect();
            keep(&on, body.as_ref(), edges);
            keep(&on, body.as_ref(), &own);
        }
        FeatureKind::SurfaceNetwork { u, v, .. } => {
            for c in u.iter().chain(v) {
                let on = c.body.as_ref().and_then(|name| st.body(name));
                keep(on.as_slice(), c.body.as_ref(), &c.edges);
            }
        }
        // Only picks kept on the sheet itself: older ones are in the component's frame (#32918).
        FeatureKind::SurfaceExtend { body, edges, picks_on_bodies: true, .. } => keep(st.body(body).as_slice(), Some(body), edges),
        _ => {}
    }
    picks_to_keep(kept)
}

/// A plain outer tie or the first draft's rim number, without a source id. A tie inside
/// a nested face name does not number the picked edge.
fn numbered_pick(name: &str) -> bool {
    let base = crate::piece_names::strip_edge_number(name);
    base != name && !base.rsplit_once("#[rim:").is_some_and(|(_, rim)| rim.contains(':'))
}

impl Feature {
    /// Remember when numbering is the supported scheme for a newly picked or settled
    /// extension (for example on a cylinder). Only older numbered picks need a first look.
    /// The picks `old`, the feature before an edit, had are as settled as they were. For others a
    /// later opening still has to look where the model `lacks_anchors` ([`Model::lacks_rim_anchors`]).
    pub fn settle_extension_names(&mut self, old: Option<&Feature>, lacks_anchors: bool) {
        let numbered = match old.map(|old| (&old.edge_names, &old.kind)) {
            Some((names, FeatureKind::SurfaceExtend { numbered_edges, .. })) if *names == self.edge_names => *numbered_edges,
            _ => !lacks_anchors && self.edge_names.iter().any(|n| numbered_pick(n)),
        };
        if let FeatureKind::SurfaceExtend { numbered_edges, .. } = &mut self.kind {
            *numbered_edges = numbered;
        }
    }
}

/// The sheet whose numbered edge needs resolving before the first edit.
fn unsettled_extension_body(f: &Feature) -> Option<&str> {
    if f.suppressed {
        return None;
    }
    let FeatureKind::SurfaceExtend { body, picks_on_bodies: true, numbered_edges: false, .. } = &f.kind else { return None };
    f.edge_names.iter().any(|n| numbered_pick(n)).then_some(body)
}

impl Document {
    pub(super) fn has_unsettled_extensions(&self) -> bool {
        self.features.iter().any(|f| unsettled_extension_body(f).is_some())
    }

    /// These picks need the state before their feature, even on a final-only cache load.
    pub(super) fn has_unsettled_sheet_picks(&self) -> bool {
        self.has_unsettled_extensions()
            || self.features.iter().any(|f| matches!(f.kind, FeatureKind::SheetFold { stays: None, .. } | FeatureKind::SheetJog { stays: None, .. }))
    }

    /// Settle picks that need the evaluated sheet when opening an older design. A plain
    /// numbered side only tells us which side it means *before* the next resize. Give it
    /// the rim name of that same edge, never a different edge nearer the old point. One that may
    /// not be the edge picked any more (#37158) keeps its number and its place, and so its warning.
    /// A model without its sheets' anchors ([`Model::lacks_rim_anchors`]) settles no extension: a
    /// later opening does.
    pub fn with_settled_sheet_picks(&self, model: &Model) -> Option<Document> {
        if !self.has_unsettled_sheet_picks() {
            return None;
        }
        let mut out = self.with_fold_sides(model);
        if model.lacks_rim_anchors() {
            return out;
        }
        for (i, f) in self.features.iter().enumerate() {
            let Some(body) = unsettled_extension_body(f) else { continue };
            let Some(result) = model.results.get(i) else { continue };
            if result.id != f.id || result.skipped || result.stale || result.is_unkept() || result.error.is_some() {
                continue;
            }
            let before = model.state_before(f.id);
            let Some(sheet) = before.body(body) else { continue };
            let lasting = super::edge_picks::lasting_names(sheet, f, numbered_pick);
            let Some(settled) = out.get_or_insert_with(|| self.clone()).features.get_mut(i) else { continue };
            for (name, new) in settled.edge_names.iter_mut().zip(lasting) {
                if let Some(new) = new {
                    *name = new;
                }
            }
            settled.settle_extension_names(None, false);
        }
        out
    }
}

/// What a patch by edges keeps of its picks once `old` is redefined as `kind`, whose picks have the places and
/// names `fresh` where they lie now ([`surface_edge_picks`]). A loop sent as it was saved is the loop the patch had
/// (#41739): its points are where the edges were when they were picked, and another edge may lie there
/// by now. It is the whole list or nothing: one saved point alone may be a new pick of another edge.
/// Each pick of such a loop has the name it had, and with it the place (#37158), while an edge of `st`
/// (the model before the feature) still answers to the name. An edge with a continuity of its own has
/// those of the loop's pick at its point, or the ones it had there. Every other pick, and every other
/// kind, has its `fresh` ones, which a pick whose edge still lies there has kept already.
pub fn patch_picks_kept(
    doc: &Document,
    st: &ModelState,
    component: u64,
    old: &Feature,
    kind: &FeatureKind,
    fresh: (Vec<EdgeRef>, Vec<String>),
) -> (Vec<EdgeRef>, Vec<String>) {
    let (FeatureKind::Patch { body: was_on, edges: was, continuity: had, .. }, FeatureKind::Patch { body, edges, continuity, shown_pick, .. }) =
        (&old.kind, kind)
    else {
        return fresh;
    };
    let same = |a: &crate::Position, b: &crate::Position| a.0.dist(b.0) < 1e-9;
    let as_saved = !edges.is_empty() && edges.len() == was.len() && edges.iter().zip(was).all(|(a, b)| same(a, b));
    if !as_saved || (was_on.is_some() && body.is_some() && was_on != body) {
        return fresh;
    }
    let shown = if *shown_pick { crate::eval::state_in_frame(doc, st, component).ok() } else { None };
    let st = shown.as_deref().unwrap_or(st);
    let Ok(first) = body_at(st, body, &crate::plain(edges)) else { return fresh };
    let on = patch_pick_bodies(st, first);
    let found = |b: &ModelBody, name: &str, at: &crate::Position| !name.is_empty() && crate::naming::find_edge(b, name, at.0).is_ok();
    // A body named only now, that none of the loop's edges are on, is a new pick.
    let on_first = |b: &&ModelBody| old.edge_names.iter().zip(was).any(|(name, at)| found(b, name, at));
    if was_on != body && !on.first().is_some_and(on_first) {
        return fresh;
    }
    // What the feature had of its pick `i`, the loop's picks first.
    let kept = |i: usize, at: &crate::Position| old.edge_pick(i).filter(|(_, name)| on.iter().any(|b| found(b, name, at)));
    let anew = |k: usize| (fresh.0.get(k).cloned().unwrap_or(EdgeRef::NONE), fresh.1.get(k).cloned().unwrap_or_default());
    let mut picks: Vec<(EdgeRef, String)> = edges.iter().enumerate().map(|(k, at)| kept(k, at).unwrap_or_else(|| anew(k))).collect();
    for (k, e) in continuity.edges.iter().enumerate() {
        let of_loop = || edges.iter().position(|at| same(at, &e.edge)).and_then(|i| kept(i, &e.edge));
        let of_own = || had.edges.iter().position(|w| same(&w.edge, &e.edge)).and_then(|i| kept(was.len() + i, &e.edge));
        picks.push(of_loop().or_else(of_own).unwrap_or_else(|| anew(edges.len() + k)));
    }
    picks_to_keep(picks)
}

/// A network curve resolved: its label, its source, its continuity and its tangent strength.
type Resolved = (String, NetSource, kernel::Continuity, f64);

/// The curves of one direction of a network, resolved: each one sketch chain, 3D sketch chain,
/// edge chain or point, labelled `U1`, `U2`, … (with `dir` "U") for messages, with its
/// continuity and its tangent strength (1 where none is given). `first_pick` is where this
/// direction's picked edges begin in what the feature keeps of them ([`surface_edge_picks`]).
fn network_sources(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    list: &[crate::NetworkCurve],
    (dir, first_pick): (&str, usize),
    doubts: &mut Doubts,
) -> Result<Vec<Resolved>> {
    if list.len() > MAX_NETWORK_CURVES {
        return Err(DocError::Invalid(format!("at most {MAX_NETWORK_CURVES} curves each way")));
    }
    let mut out = Vec::with_capacity(list.len());
    let mut next_pick = first_pick;
    for (k, c) in list.iter().enumerate() {
        let held = Held::of(f, next_pick, c.edges.len());
        next_pick += c.edges.len();
        let label = format!("{dir}{}", k + 1);
        let given = [c.sketch.is_some() || !c.curves.is_empty(), c.body.is_some() || !c.edges.is_empty(), c.point.is_some()];
        if given.iter().filter(|g| **g).count() != 1 {
            return Err(DocError::Invalid(format!("{label} must be sketch curves, a body's edges or a point")));
        }
        let source = if let Some(p) = c.point {
            NetSource::Point(p.0)
        } else if let Some(name) = &c.body {
            if c.edges.is_empty() {
                return Err(DocError::Invalid(format!("{label} needs points on the edges of {name}")));
            }
            let b = st.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
            NetSource::Edges(b.body.clone(), followed(&[b], held, &c.edges, doubts)?)
        } else {
            let sk = c.sketch.ok_or_else(|| DocError::Invalid(format!("{label} needs the sketch its curves are in")))?;
            if c.curves.is_empty() || c.curves.len() > MAX_CHAIN_CURVES {
                return Err(DocError::Invalid(format!("{label} needs 1 to {MAX_CHAIN_CURVES} curves of its sketch")));
            }
            let raw = super::require_sketch(doc, st, sk.0, "sketch")?;
            // 3D sketch curves are followed through their points; planar ones exactly.
            let mapped = path_in_frame(doc, raw, f.component)?;
            match path_points(&curves_in(mapped.as_ref(), &c.curves), Vec3::new(f64::NAN, f64::NAN, f64::NAN))? {
                Some(path) => NetSource::Path(path),
                None => {
                    let ss = sketch_in_feature_frame(doc, raw, f.component)?;
                    let mut chains = curve_chains(&ss, &c.curves)?.into_iter();
                    let (Some(chain), None) = (chains.next(), chains.next()) else {
                        return Err(DocError::Invalid(format!("{label}: its curves must meet end to end in one chain")));
                    };
                    NetSource::Sketch(ss.plane, chain)
                }
            }
        };
        let strength = match &c.strength {
            Some(e) => val(vals, e, Kind::Unitless).map_err(|err| DocError::Invalid(format!("{label}: tangent strength: {err}")))?,
            None => 1.0,
        };
        let source = match &c.mirror {
            Some(side) => {
                let plane = mirror_plane(doc, vals, st, f, side).map_err(|e| DocError::Invalid(format!("{label}: its mirror plane: {e}")))?;
                NetSource::Mirrored(Box::new(source), plane)
            }
            None => source,
        };
        out.push((label, source, c.continuity, strength));
    }
    Ok(out)
}

/// The plane of a mirror side in the frame of the feature's component, where its curves are; `None`
/// for the plane the edge lies in itself.
fn mirror_plane(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    side: &crate::MirrorSide,
) -> Result<Option<cad_values::Plane>> {
    side.plane.as_ref().map(|plane| plane_in_component(doc, vals, st, f.component, plane)).transpose()
}

/// Where `plane` is in the frame of `component`, whose feature names it: a construction plane of
/// another component where that one puts it, and a picked face where its body has it in `st`, the
/// model as it is kept.
///
/// # Errors
/// A plane that is gone, or a face that cannot be found on its body.
pub fn plane_in_component(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    component: u64,
    plane: &PlaneRef,
) -> Result<cad_values::Plane> {
    if let Some(anchor) = crate::face_anchor::plane_face_anchor(plane) {
        let framed = crate::anchor_frame::state_for_face_anchor_only(doc, st, anchor, component)?;
        return doc.resolve_attached_plane(vals, plane, component, st, &framed);
    }
    let named = crate::eval::construction_planes_in_frame(doc, st, component, plane)?;
    doc.resolve_plane_in(vals, &named, 0, component, Some(st))
}

/// What Boundary Surface says of a side whose tangent, at its full length, turns the surface back
/// over itself (#37172): the strength it was built with there, or that Stitch will refuse it.
pub fn boundary_notice(note: &kernel::BoundaryNote) -> String {
    match note {
        kernel::BoundaryNote::Eased { label, strength } => format!(
            "Boundary Surface: the tangent across {label} is shortened to strength {strength:.4}, \
             because at full length the surface would turn back over itself there"
        ),
        kernel::BoundaryNote::TurnsBack { label } => format!(
            "Boundary Surface: the surface turns back over itself near {label}, so Stitch refuses it: \
             try another tangent strength or continuity there"
        ),
    }
}

/// The kernel's source of a resolved one (borrowing its body).
fn curve_source(source: &NetSource) -> kernel::CurveSource<'_> {
    match source {
        NetSource::Sketch(plane, segs) => kernel::CurveSource::Sketch { plane: *plane, segs: segs.clone() },
        NetSource::Path(path) => kernel::CurveSource::Path(path),
        NetSource::Edges(body, at) => kernel::CurveSource::Edges { body, at: at.clone() },
        NetSource::Point(p) => kernel::CurveSource::Point(*p),
        NetSource::Mirrored(curve, plane) => kernel::CurveSource::Mirrored { curve: Box::new(curve_source(curve)), plane: *plane },
    }
}

/// One side of a boundary surface that was asked to be tangent to the faces beside it or to have
/// their curvature, and how it meets them ([`Model::boundary_sides`]).
pub struct BoundarySide {
    /// The curve's label, as messages name it: `U1`, `V2`.
    pub curve: String,
    /// The body its edges are picked on.
    pub body: String,
    /// What was asked for there.
    pub continuity: kernel::Continuity,
    /// The body the surface is, or went into with Join: the seams' places are in its frame.
    pub made: String,
    /// The seam along each of its edges between the surface's corners, as `inspect.continuity`
    /// reports one.
    pub report: kernel::ContinuityReport,
}

impl Model {
    /// How the boundary surface feature `id` made meets the faces beside its sides with tangent or
    /// curvature continuity (#40199): the gap, the angle and the curvature difference along each,
    /// measured on the surface as built, at `inspect.continuity`'s stations and tolerances. The
    /// curves are resolved again on the bodies as they are just before the feature. Empty for any
    /// other feature, one that failed, is suppressed or rolled back, and a boundary with no such
    /// side.
    pub fn boundary_sides(&self, doc: &Document, id: u64) -> Result<Vec<BoundarySide>> {
        let (Some(at), Some(result)) = (doc.features.iter().position(|f| f.id == id), self.result(id)) else { return Ok(Vec::new()) };
        let Some(f) = doc.features.get(at) else { return Ok(Vec::new()) };
        let FeatureKind::SurfaceNetwork { u, v, operation, .. } = &f.kind else { return Ok(Vec::new()) };
        if !result.stands() || u.iter().chain(v).all(|c| c.continuity == kernel::Continuity::G0) {
            return Ok(Vec::new());
        }
        let made = if *operation == crate::Operation::Join {
            // joined into the body of the first curve picked on a body's edges
            u.iter().chain(v).find_map(|c| c.body.as_ref()).and_then(|name| result.state.body(name))
        } else {
            result.state.bodies.iter().find(|b| b.feature == id)
        };
        let Some(made) = made else { return Ok(Vec::new()) };
        let st = self.state_before(id);
        let vals = doc.evaluation_values();
        let mut doubts = Doubts::default();
        let us = network_sources(doc, &vals, &st, f, u, ("U", 0), &mut doubts)?;
        let vs = network_sources(doc, &vals, &st, f, v, ("V", u.iter().map(|c| c.edges.len()).sum()), &mut doubts)?;
        let (us, vs) = (network_curves(&us), network_curves(&vs));
        let mut out = Vec::new();
        for (curve, given) in us.iter().chain(&vs).zip(u.iter().chain(v)) {
            if curve.continuity == kernel::Continuity::G0 {
                continue;
            }
            let tolerances = kernel::ContinuityTolerances::default();
            let Some(report) = kernel::boundary_side_seams(&made.body, curve, kernel::DEFAULT_SAMPLES, tolerances)? else { continue };
            let body = given.body.as_ref().map(ToString::to_string).unwrap_or_default();
            out.push(BoundarySide { curve: curve.label.clone(), body, continuity: curve.continuity, made: made.name.clone(), report });
        }
        Ok(out)
    }
}

/// The kernel's curves over resolved sources (borrowing their bodies).
fn network_curves(sources: &[Resolved]) -> Vec<kernel::BoundaryCurve<'_>> {
    sources
        .iter()
        .map(|(label, src, g, strength)| kernel::BoundaryCurve {
            label: label.clone(),
            source: curve_source(src),
            continuity: *g,
            strength: *strength,
        })
        .collect()
}

/// The boundaries `surface.boundary` builds its patch from: each picked curve's own stations in
/// the sketch's frame, every one of them leaving the boundary square into the loop — the direction
/// from the curve towards the middle of the loop, taken across its tangent — over the plane the
/// curve lies in (so a chain of planar curves makes a flat patch, and a network that is not
/// coplanar is followed as the plane through the curve's own tangent). `orders` sets how much of
/// that plane each side repeats.
fn boundary_frames(
    ss: &SolvedSketch,
    curves: &[String],
    orders: &[solidcraft_kernel::Continuity],
    samples: usize,
) -> Result<Vec<solidcraft_kernel::Boundary>> {
    use solidcraft_kernel::{Boundary, Frame};
    // The stations along each curve, evenly in its own arclength, so every side carries the same
    // number of frames and the patch's net is square.
    let mut sides: Vec<Vec<cad_values::Vec3>> = Vec::with_capacity(curves.len());
    for id in curves {
        let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("sketch curve `{id}`")))?;
        let pieces = ss.sketch.exact_pieces(ci);
        if pieces.is_empty() {
            return Err(DocError::Invalid(format!("curve `{id}` has no exact geometry to build on")));
        }
        let lengths: Vec<f64> = pieces.iter().map(Seg2::length).collect();
        let total: f64 = lengths.iter().sum();
        if !total.is_finite() || total <= 1e-9 {
            return Err(DocError::Invalid(format!("curve `{id}` has no length")));
        }
        let mut pts = Vec::with_capacity(samples);
        let (mut used, mut at) = (0.0, 0usize);
        for k in 0..samples {
            let want = total * k as f64 / (samples.saturating_sub(1)).max(1) as f64;
            while at + 1 < pieces.len() && used + lengths[at] < want {
                used += lengths[at];
                at += 1;
            }
            let (Some(piece), Some(len)) = (pieces.get(at), lengths.get(at)) else { return Err(DocError::Invalid("boundary piece".into())) };
            let t = ((want - used) / len.max(1e-12)).clamp(0.0, 1.0);
            pts.push(ss.plane.to_world(piece.point_at(t)));
        }
        sides.push(pts);
    }
    // The middle of the loop, so every side leaves towards the inside of the patch.
    let count = sides.iter().map(Vec::len).sum::<usize>().max(1) as f64;
    let centre = sides.iter().flatten().fold(cad_values::Vec3::ZERO, |a, p| a + *p) * (1.0 / count);
    let mut out = Vec::with_capacity(sides.len());
    for (side, pts) in sides.iter().enumerate() {
        let mut frames = Vec::with_capacity(pts.len());
        for (i, p) in pts.iter().enumerate() {
            // The tangent from the stations on either side, one-sided at the ends (where the side
            // only has one neighbour).
            let before = if i == 0 { *p } else { pts[i - 1] };
            let after = if i + 1 == pts.len() { *p } else { pts[i + 1] };
            let tangent = (after - before).normalized().ok_or_else(|| DocError::Invalid("a boundary curve has a stationary station".into()))?;
            let across = centre - *p;
            let leave = (across - tangent * across.dot(tangent))
                .normalized()
                .ok_or_else(|| DocError::Invalid("a boundary runs through the middle of the loop: no patch can leave it".into()))?;
            frames.push(Frame { p: *p, leave, bend: Vec3::ZERO, bend_change: Vec3::ZERO });
        }
        out.push(Boundary { frames, order: orders.get(side).copied().unwrap_or(solidcraft_kernel::Continuity::G1) });
    }
    Ok(out)
}

/// Which sides a mutual trim of a feature (Surface Trim, Surface Fillet and Chamfer) extends a
/// surface that stops short at, and what it made of those besides the one nearest the other.
/// `super::eval_feature` evaluates the feature at every side, adds what is told here to its
/// warning, and evaluates a Fillet or Chamfer again at the nearest side alone where the seams of
/// them all can't be blended.
pub(super) struct SeamSides {
    take: kernel::ShortSides,
    further: std::cell::RefCell<Vec<kernel::FurtherSide>>,
    /// Whether any trim let the nearest side go, a try for the picked face alone included.
    let_go: std::cell::Cell<bool>,
    /// The gap measured beside a side the last trim extended ([`extension_gap`]).
    gap: std::cell::RefCell<Option<ExtensionGap>>,
    /// What is said of the ends that a trim of several surfaces kept and could not extend
    /// ([`meet_with_kept_ends`]).
    kept_short: std::cell::RefCell<Vec<String>>,
    /// Whether a refusal of the seams of every side is followed by a try with the nearest alone
    /// ([`Self::then_the_nearest`]).
    nearest_follows: bool,
}

/// An extended side of a surface that ends on nothing of the other ([`extension_gap`]).
struct ExtensionGap {
    /// Which of the two surfaces was extended, as [`kernel::FurtherSide::surface`] names it.
    surface: &'static str,
    /// The name of its body.
    name: String,
    /// What the feature says of the gap: a note for each side of the other beside it.
    notes: Vec<String>,
    /// Whether a side of the other that the gap is measured to is one it was cut along: that cut
    /// has no edge to meet, which is what a side left short of a cut ([`kernel::OtherThere::Cut`])
    /// is told for.
    to_a_cut: bool,
}

impl ExtensionGap {
    /// What is still to be said of `side`, left short of the cut this gap is measured to: why the
    /// surface isn't extended there. The gap itself is told already.
    fn reason(&self, side: &kernel::FurtherSide) -> Option<String> {
        let why = side.left_short.as_ref()?;
        let at = side.at.map_or_else(|| "another side".to_string(), |p| format!("its side at {}", seam_point(p)));
        Some(format!("`{}` is not extended at {at} as well: {why}", self.name))
    }
}

impl SeamSides {
    pub(super) fn new(take: kernel::ShortSides) -> Self {
        Self {
            take,
            further: std::cell::RefCell::default(),
            let_go: std::cell::Cell::default(),
            gap: std::cell::RefCell::default(),
            kept_short: std::cell::RefCell::default(),
            nearest_follows: false,
        }
    }

    /// Every side, for a caller that tries the nearest alone where their seams are refused.
    pub(super) fn then_the_nearest() -> Self {
        Self { nearest_follows: true, ..Self::new(kernel::ShortSides::Every) }
    }

    /// Whether a refusal of the seams of the sides trimmed is followed by a try with the nearest
    /// side alone: a note then quotes it at most ([`Self::left_short_for`]).
    fn nearest_is_next(&self) -> bool {
        self.nearest_follows && !self.let_go.get() && !self.further.borrow().is_empty()
    }

    /// Forgets the sides a step of a trim of several surfaces left short that are not in what it
    /// kept (`kept`): extended by a later step ([`meet_with_kept_ends`]), or cut away.
    fn only_left_in(&self, kept: &[KeptCells]) -> Result<()> {
        let mut still = Vec::new();
        for side in self.further.borrow().iter() {
            let gone = match side.at.filter(|_| side.left_short.is_some()) {
                Some(at) => !on_a_free_edge(kept, at)?,
                None => false,
            };
            if !gone {
                still.push(side.clone());
            }
        }
        *self.further.borrow_mut() = still;
        Ok(())
    }

    /// Keeps what is said of the kept ends a trim of several surfaces left short.
    fn kept_short(&self, notes: Vec<String>) {
        *self.kept_short.borrow_mut() = notes;
    }

    /// Keeps what a trim made of the further sides, in place of an earlier try's.
    fn told(&self, further: Vec<kernel::FurtherSide>) {
        self.let_go.set(self.let_go.get() || further.iter().any(|side| side.nearest_let_go));
        *self.further.borrow_mut() = further;
        *self.gap.borrow_mut() = None;
    }

    /// Keeps the gap measured beside a side that the trim last [`told`](Self::told) extended.
    fn measured(&self, gap: Option<ExtensionGap>) {
        *self.gap.borrow_mut() = gap;
    }

    /// Adds what one of a feature's several trims made of the further sides, each side once.
    fn also_told(&self, further: Vec<kernel::FurtherSide>) {
        let mut all = self.further.borrow_mut();
        for side in further {
            if !all.contains(&side) {
                all.push(side);
            }
        }
    }

    /// Whether a trim extended a surface at a side besides the nearest.
    pub(super) fn extended_further(&self) -> bool {
        self.further.borrow().iter().any(|side| side.left_short.is_none())
    }

    /// What the feature says of the gaps its trims leave and of the sides they left short, once it
    /// is built. A gap is told once: where an extended side ends on nothing and the gap is measured
    /// to a cut of the other, a side left short of that cut adds only why it is.
    pub(super) fn notes(&self) -> Vec<String> {
        let gap = self.gap.borrow();
        let short = |side: &kernel::FurtherSide| match gap
            .as_ref()
            .filter(|gap| gap.to_a_cut && gap.surface == side.surface && side.there == kernel::OtherThere::Cut)
        {
            Some(gap) => gap.reason(side),
            None => side.note(),
        };
        let measured = gap.iter().flat_map(|gap| gap.notes.iter().cloned());
        measured.chain(self.further.borrow().iter().filter_map(short)).chain(self.kept_short.borrow().iter().cloned()).collect()
    }

    /// What the feature says where it is built with the nearest side alone because `refused`
    /// refused it with the further sides: that each is left short, and why. `None` where there is
    /// nothing to build otherwise: no further side was found (the trim itself refused, or the
    /// surfaces have none), the nearest side was let go (extended there alone the two don't meet,
    /// so `refused` is the reason to give), or `refused` is no answer about the blend (work that
    /// was stopped or cancelled, or ran out of its allowance, and a failure inside the kernel).
    pub(super) fn left_short_for(&self, refused: &DocError) -> Option<Vec<String>> {
        if halted(refused) {
            return None;
        }
        if self.let_go.get() {
            return None;
        }
        let further = self.further.borrow();
        let why = refused.to_string();
        let why = why.lines().next().unwrap_or_default().trim_start_matches("the operation failed: ").trim_end_matches(':');
        let short = |side: &kernel::FurtherSide| {
            let left_short = side.left_short.clone().or_else(|| Some(format!("extended there too, the seams can't be blended ({why})")));
            kernel::FurtherSide { left_short, ..side.clone() }.note()
        };
        (!further.is_empty()).then(|| further.iter().filter_map(short).collect())
    }
}

/// [`round_seam`] for bodies placed apart. The two are cut and rounded in the frame of the surface
/// that comes first (the only one, where the other body is a solid), so with `picks_on_bodies` the
/// other's point, kept in its own body's frame, is taken there as that body is. The rounds alone
/// (`trim` none) are new bodies of the feature's component, and are moved from that frame into its.
fn round_seam_where_shown(
    doc: &Document,
    st: &mut ModelState,
    f: &Feature,
    [a, b]: [&FaceAt; 2],
    picks_on_bodies: bool,
    trim: FilletTrim,
    extend: bool,
    round: SeamBlend<'_>,
    sides: &SeamSides,
) -> Result<()> {
    let body = |x: &FaceAt| st.body(&x.body).cloned().ok_or_else(|| DocError::Unknown(format!("body `{}`", x.body)));
    let (body_a, body_b) = (body(a)?, body(b)?);
    let b_first = !body_a.body.is_surface();
    let (first, second) = if b_first { (&body_b, &body_a) } else { (&body_a, &body_b) };
    let taken = |x: &FaceAt| -> Result<FaceAt> {
        let placed = if picks_on_bodies { shown_from(doc, first, second, false)? } else { None };
        Ok(FaceAt { body: x.body.clone(), point: crate::Position(placed.map_or(x.point.0, |m| crate::apply_point(&m, x.point.0))) })
    };
    let made = st.bodies.len();
    if b_first {
        round_seam(doc, st, f, [&taken(a)?, b], trim, extend, round, sides)?;
    } else {
        round_seam(doc, st, f, [a, &taken(b)?], trim, extend, round, sides)?;
    }
    if trim != FilletTrim::None {
        return Ok(());
    }
    let frame = doc.component_transform(f.component);
    let inverse = crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
    let placed = crate::eval::body_frame_in(doc, f.component, &frame, &inverse, &[], first);
    if !crate::is_identity(&placed) {
        for slot in st.bodies.iter_mut().skip(made) {
            let round = slot.traced();
            let moved = Traced::step(kernel::transform_matrix(&round.body, placed)?, &[&round]);
            *slot = ModelBody::traced_new(slot.name.clone(), moved, slot.feature);
        }
    }
    Ok(())
}

/// Surface Fillet and Surface Chamfer: the two surfaces of `a` and `b` cut each other (each keeping
/// the side its point is on) and sewn into one body, every seam between them rounded or bevelled
/// by `round` (each surface any number of faces: a seam runs across them, and their own edges are
/// not rounded, [`round_the_seam`]). With `trim` both, the result takes the place of `a`'s body and `b`'s is gone. With
/// `first`, `a`'s body is the cut-back `a` sewn to every round and `b`'s is as it was; with
/// `none`, both are as they were and each round alone is a new surface body. When one of the two is a solid, its face at the point stands in
/// for the second surface and the solid is left as it was ([`round_to_solid_face`]); two solids
/// are refused. A surface that is extended (`extend`) is at `sides`, which is told of the further ones.
fn round_seam(
    doc: &Document,
    st: &mut ModelState,
    f: &Feature,
    [a, b]: [&FaceAt; 2],
    trim: FilletTrim,
    extend: bool,
    round: SeamBlend<'_>,
    sides: &SeamSides,
) -> Result<()> {
    let solid = |x: &FaceAt| st.bodies.iter().find(|m| m.name == x.body.0).is_some_and(|m| !m.body.is_surface());
    match (solid(a), solid(b)) {
        (true, true) => {
            return Err(DocError::Invalid(
                "Surface Fillet and Chamfer: both bodies are solids: one of the two must be a surface body (use Fillet for a solid's edges)".into(),
            ));
        }
        (true, false) => return round_to_solid_face(doc, st, f, b, a, trim, extend, round, sides),
        (false, true) => return round_to_solid_face(doc, st, f, a, b, trim, extend, round, sides),
        (false, false) => {}
    }
    let i = st.bodies.iter().position(|x| x.name == a.body.0).ok_or_else(|| DocError::Unknown(format!("body `{}`", a.body)))?;
    let before = (trim != FilletTrim::Both).then(|| st.clone());
    mutual_trim(doc, st, i, &b.body.0, kernel::TrimKeep::Side(a.point.0), &[b.point.0], true, extend, sides)?;
    // The second body is gone now, so the sewn one may have moved down: find it again by its name.
    let sewn_at = st.bodies.iter().position(|x| x.name == a.body.0).ok_or_else(|| DocError::Invalid("the sewn body is missing".into()))?;
    let Some(sewn) = st.bodies.get(sewn_at).cloned() else { return Err(DocError::Invalid("body".into())) };
    let rounded = {
        // What only words a refusal takes many more blends (a size that fits, each seam alone):
        // it is left out where the refusal isn't the feature's (#44307), but for a failure that
        // only a size that fits tells from one that is too large.
        let _unread = sides.nearest_is_next().then(super::RefusalUnread::quoted);
        round_the_seam(&sewn.traced(), round)?
    };
    let Some(before) = before else {
        // Every trim refuses a point nearer the round than its own surface (`first` and `none`
        // through `rounded_parts` below), before anything is written.
        kernel::check_round_picks(&rounded.body, a.point.0, b.point.0)?;
        if let Some(slot) = st.bodies.get_mut(sewn_at) {
            *slot = ModelBody::traced_new(sewn.name, rounded, sewn.feature);
        }
        return Ok(());
    };
    // `first` and `none`: the pieces of the result, put back on the model as it was.
    let (piece_a, rounds) = kernel::rounded_parts(&rounded.body, a.point.0, b.point.0)?;
    let piece_a = rounded.then(piece_a);
    *st = before;
    if trim == FilletTrim::First {
        let rounds: Vec<Traced> = rounds.into_iter().map(|r| rounded.then(r)).collect();
        let sewn = sewn_to_rounds(&piece_a, &rounds)?;
        let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
        if let Some(slot) = st.bodies.get_mut(i) {
            *slot = ModelBody::traced_new(mb.name, sewn, mb.feature);
        }
    } else {
        push_rounds(st, f, &rounded, rounds);
    }
    Ok(())
}

/// `piece` sewn to every one of `rounds` (the rounds of its seams) into one body.
fn sewn_to_rounds(piece: &Traced, rounds: &[Traced]) -> Result<Traced> {
    let parts: Vec<&Traced> = std::iter::once(piece).chain(rounds).collect();
    let bodies: Vec<&kernel::Body> = parts.iter().map(|t| &t.body).collect();
    let sewn = kernel::stitch(&bodies, 0.0)?;
    Ok(Traced::step(sewn, &parts))
}

/// Each of `rounds` (pieces of `rounded`) alone a new surface body of feature `f` (`trim` none).
/// Several are named as the pieces of one body are (`Lineage::lumps`): when the feature is
/// stamped, `order_lumps` hands out its body names in the order of the rounds' face names, which
/// follow history, not in the order the kernel listed them, which an upstream edit can change.
fn push_rounds(st: &mut ModelState, f: &Feature, rounded: &Traced, rounds: Vec<kernel::Body>) {
    let rounds: Vec<Traced> = if rounds.len() < 2 {
        rounds.into_iter().map(|r| rounded.then(r)).collect()
    } else {
        let lineages = crate::lineage::Lineage::lumps(&rounded.body, rounded.lineage.as_ref(), &rounds);
        rounds.into_iter().zip(lineages).map(|(body, lineage)| Traced { body, lineage, recipe: None }).collect()
    };
    for (k, round) in rounds.into_iter().enumerate() {
        let name = new_name(st, f, k);
        st.bodies.push(ModelBody::traced_new(name, round, f.id));
    }
}

/// A blend of the seams of a body sewn from two surfaces: the body, and each seam's edges, each
/// edge by its middle ([`round_the_seam`]), and whether that is the whole sewn body, not one with
/// its seams' ends set apart; the body with every edge rounded or bevelled.
type SeamBlend<'a> = &'a dyn Fn(&kernel::Body, &[Vec<Vec3>], bool) -> Result<kernel::Body>;

#[cfg(test)]
thread_local! {
    /// Tests: how many times seams were to be blended on this thread, and the failure each blend
    /// then gives (`None`: it is made).
    pub(crate) static SEAM_BLENDS: std::cell::Cell<(usize, Option<fn(String) -> kernel::KernelError>)> = const { std::cell::Cell::new((0, None)) };
    /// Tests: the step after which another way is tried that fails on this thread, and its failure.
    static SEAM_STEP_FAILS: std::cell::Cell<Option<(SeamStep, fn(String) -> kernel::KernelError)>> = const { std::cell::Cell::new(None) };
}

/// The steps a test can make fail ([`SEAM_STEP_FAILS`]).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum SeamStep {
    /// The round onto the picked face of a solid alone.
    OneFace,
    /// Telling the faces of the solid the seam runs across.
    CrossedFaces,
    /// The blend with the seams' ends set apart.
    EndsApart,
}

/// Fails where a test makes `step` fail.
#[cfg(test)]
fn forced_to_fail(step: SeamStep) -> Result<()> {
    match SEAM_STEP_FAILS.get() {
        Some((at, fails)) if at == step => Err(DocError::Kernel(fails("forced by a test".into()))),
        _ => Ok(()),
    }
}

/// Every seam of `sewn` (two surfaces sewn along the edges where they were cut, by a stitch whose
/// history it carries) rounded or bevelled by `round`, all in one blend, so that each trim makes
/// the same rounds. A seam is a chain of the edges between a face of one surface and a face of
/// the other ([`kernel::sewn_seams`]), so it runs across as many faces of each as it meets, one
/// round face per edge; the surfaces' own edges (where two faces of one surface meet) are not
/// rounded. Refused when they share no edge. When the seams don't blend together, the refusal
/// names the first seam whose blend does not fit alone, or says that each fits alone but not
/// with the others.
fn round_the_seam(sewn: &Traced, round: SeamBlend<'_>) -> Result<Traced> {
    #[cfg(test)]
    if let Some(e) = SEAM_BLENDS.with(|b| {
        let (made, fails) = b.get();
        b.set((made + 1, fails));
        fails
    }) {
        return Err(DocError::Kernel(e("forced by a test".into())));
    }
    let seams = kernel::sewn_seams(&sewn.body)?;
    if seams.is_empty() {
        return Err(DocError::Invalid("Surface Fillet and Chamfer: the two surfaces don't meet along an edge".into()));
    }
    let mut picks: Vec<Vec<Vec3>> = Vec::with_capacity(seams.len());
    for seam in seams {
        let mut middles = Vec::with_capacity(seam.len());
        for k in seam {
            let Some(p) = kernel::edge_middle(&sewn.body, k)? else {
                return Err(DocError::Invalid("Surface Fillet and Chamfer: a seam has no middle".into()));
            };
            middles.push(p);
        }
        picks.push(middles);
    }
    let rounded = match round(&sewn.body, &picks, true) {
        Ok(rounded) => rounded,
        Err(e) if stopped(&e) || !does_not_fit(&e) => return Err(e),
        Err(e) => {
            // The code of the blend as it is, before the try below fails with its own.
            let code = match &e {
                DocError::Kernel(k) => kernel::failure::code_for(k),
                _ => None,
            };
            let e = match with_seam_ends_apart(&sewn.body, round, &picks) {
                Ok(Some(rounded)) => return Ok(sewn.then(rounded.with_preserved_planar_sources(&sewn.body)?)),
                Err(e) if halted(&e) => return Err(e),
                Ok(None) => e,
                // The failure that stands is the blend's as it is, with its own code.
                Err(_) => match e {
                    DocError::Kernel(k) => {
                        if code.is_none() {
                            kernel::failure::clear();
                        }
                        DocError::Kernel(kernel::failure::with_code(k, code))
                    }
                    other => other,
                },
            };
            return Err(match e {
                together if picks.len() > 1 && does_not_fit(&together) && super::REFUSAL_READ.get() == super::RefusalRead::Told => {
                    seam_that_does_not_fit(&sewn.body, round, &picks, together)
                }
                e => e,
            });
        }
    };
    // The round blends an edge this feature made (the seam), so the sewn body is a stage of the
    // feature: its faces and edges are named first, and the round is named after the faces beside it.
    Ok(sewn.then(rounded.with_preserved_planar_sources(&sewn.body)?))
}

/// The blend `round` of `picks` on `sewn` where a seam ends partway along an edge of one of the
/// surfaces (a wall standing on a larger floor, #32433), which the blend refuses as it is: the
/// faces that run on past the seam's ends split there and set aside, the rest blended, and the
/// pieces sewn back and joined again ([`kernel::seam_ends_set_apart`]). `None` where no face runs
/// on past a seam's end, or a split would cross a seam. Tried only once the blend of `sewn` as it is has failed, so a seam that
/// blends as it is keeps its result. Its own refusal is never told (the first one stands), so no
/// size that fits is searched for it.
fn with_seam_ends_apart(sewn: &kernel::Body, round: SeamBlend<'_>, picks: &[Vec<Vec3>]) -> Result<Option<kernel::Body>> {
    #[cfg(test)]
    forced_to_fail(SeamStep::EndsApart)?;
    let Some(apart) = kernel::seam_ends_set_apart(sewn)? else { return Ok(None) };
    let blended = {
        let _unread = super::RefusalUnread::new();
        round(&apart.kept, picks, false)?
    };
    Ok(Some(kernel::seam_ends_rejoined(&apart, &blended)?))
}

/// Whether `e` says a blend does not build (too large, or failed in the kernel), as opposed to a
/// bad parameter, a cancelled evaluation or anything else, which no seam is to blame for.
fn does_not_fit(e: &DocError) -> bool {
    matches!(e, DocError::Kernel(kernel::KernelError::TooLarge(_) | kernel::KernelError::Failed(_) | kernel::KernelError::Wrapper { .. }))
        && !kernel::watch::cancelled()
}

/// `e` with its reason reworded by `say`, of the same kind (a refusal as too large stays one, so
/// what reads its largest fit still finds it; a failed call of the kernel's wrapper, said in the
/// same words as a failure, becomes a failure in the new words).
fn reworded(e: DocError, say: impl FnOnce(&str) -> String) -> DocError {
    match e {
        DocError::Kernel(kernel::KernelError::TooLarge(why)) => DocError::Kernel(kernel::KernelError::TooLarge(say(&why))),
        DocError::Kernel(failed @ (kernel::KernelError::Failed(_) | kernel::KernelError::Wrapper { .. })) => {
            DocError::Kernel(kernel::KernelError::Failed(say(&failed.failed_words().unwrap_or_default())))
        }
        other => DocError::Invalid(say(&other.to_string())),
    }
}

/// The refusal when the blends of several seams (`seams`, each its edges' middles) don't build
/// together (`together`, which [`does_not_fit`]): the first seam whose blend does not build
/// alone, named by its first edge's middle, with `together`'s reason after it (its largest fit, if it names
/// one, is for all the seams; the seam's own is left out, and not searched for then); or else that each builds alone but
/// not all together. Either keeps `together`'s failure code, read before the seams are tried
/// alone (their failures replace the kernel's last one), so the feature's failure keeps the code
/// of the blend it made; where `together` had none, it has none (not a seam's tried alone). A
/// blend tried alone that fails for another reason (a cancel) is returned as it is, with its own
/// code.
fn seam_that_does_not_fit(sewn: &kernel::Body, round: SeamBlend<'_>, seams: &[Vec<Vec3>], together: DocError) -> DocError {
    // The code of the blend of all the seams, before a blend tried alone fails and leaves its own.
    let code = match &together {
        DocError::Kernel(e) => kernel::failure::code_for(e),
        _ => None,
    };
    let fit_told = matches!(&together, DocError::Kernel(kernel::KernelError::TooLarge(why)) if kernel::names_largest_fit(why));
    let blended_alone = |seam: &Vec<Vec3>| {
        if fit_told {
            let _unread = super::RefusalUnread::new();
            match round(sewn, std::slice::from_ref(seam), true) {
                // Another failure's words may come from the search: it is made again with it.
                Err(DocError::Kernel(kernel::KernelError::Failed(_) | kernel::KernelError::Wrapper { .. })) => {}
                blended => return blended,
            }
        }
        round(sewn, std::slice::from_ref(seam), true)
    };
    let n = seams.len();
    let mut misfit = None;
    for seam in seams {
        let Some(p) = seam.first() else { continue };
        match blended_alone(seam) {
            Ok(_) => {}
            Err(alone) if does_not_fit(&alone) => {
                let alone = match alone {
                    DocError::Kernel(kernel::KernelError::TooLarge(why)) => kernel::without_fit_note(&why),
                    DocError::Kernel(failed @ (kernel::KernelError::Failed(_) | kernel::KernelError::Wrapper { .. })) => {
                        kernel::without_fit_note(&failed.failed_words().unwrap_or_default())
                    }
                    other => other.to_string(),
                };
                misfit = Some((seam_point(*p), alone));
                break;
            }
            Err(other) => return other,
        }
    }
    let said = match misfit {
        Some((at, alone)) => reworded(together, |why| {
            format!("Surface Fillet and Chamfer: the blend of the seam through {at} mm does not fit ({alone}); all {n} seams together: {why}")
        }),
        None => reworded(together, |why| {
            format!("Surface Fillet and Chamfer: the blends of the {n} seams don't build together, though each builds alone: {why}")
        }),
    };
    match said {
        DocError::Kernel(e) => {
            if code.is_none() {
                // No later lookup is to find a seam's own failure in the reworded words.
                kernel::failure::clear();
            }
            DocError::Kernel(kernel::failure::with_code(e, code))
        }
        other => other,
    }
}

/// `p` as a seam is named by it in a refusal: `[x, y, z]`, each to a thousandth of a mm, without a
/// minus sign on a coordinate that rounds to zero.
pub(super) fn seam_point(p: Vec3) -> String {
    let mm = |v: f64| super::show_mm((v * 1000.0).round() / 1000.0 + 0.0);
    format!("[{}, {}, {}]", mm(p.x), mm(p.y), mm(p.z))
}

/// A two-sided Surface Chamfer (`distance` along the reference surface, `distance2` or `angle` on
/// the other) whose `reference` is upward, of the seams of `sewn` (each its edges' middles),
/// refused where the reference surface would change partway along a seam. The reference is chosen at each edge by `first` (the
/// face whose normal there points most upward, the design's +Z when the chamfer was made, most
/// downward with `flip`, as the chamfer builds it: [`kernel::sewn_seam_changing_chamfer_side`]);
/// along a seam that crosses faces leaning in turn more and less than the other surface's, it
/// would be one surface at some edges and the other at the rest, the two distances swapping sides
/// partway along. Which way a sewn face points is the stitch's choice, so such a swap is no result
/// to build: the seam is refused, naming it, and an equal bevel (`distance` alone) builds it, as
/// does a `reference` that names the surface.
fn one_reference_along_each_seam(sewn: &kernel::Body, seams: &[Vec<Vec3>], first: kernel::FirstFace) -> Result<()> {
    let Some(k) = kernel::sewn_seam_changing_chamfer_side(sewn, seams, first)? else { return Ok(()) };
    let at = seams.get(k).and_then(|seam| seam.first()).map(|p| seam_point(*p)).unwrap_or_default();
    let way = if first.flip { "downward (-Z)" } else { "upward (+Z)" };
    Err(DocError::Invalid(format!(
        "Surface Chamfer: along the seam through {at} mm the reference surface (the one whose normal points most {way}, chosen at each \
         edge of the seam) is one surface at some edges and the other at the rest, so the two distances would swap sides partway along \
         the seam: give `distance` alone for an equal bevel, which builds it, or set `reference` to first or second"
    )))
}

/// Surface Fillet and Chamfer between a surface body (`sheet`) and a face of a solid body
/// (`solid`, the face its point is on). The face is copied out of the solid, and the copy and the
/// surface cut each other (each keeping the side its point is on), are sewn and every seam
/// rounded as between two surfaces. The solid is not changed. With `trim` both or first (alike
/// for this pair: the solid is never cut) the surface's body is the cut-back surface sewn to every
/// round; with `none` the surface is as it was and each round alone is a new surface body.
///
/// Where that face alone does not build (the seam runs on across an edge of the face onto
/// others), every face of the solid the seam runs across is taken instead
/// ([`kernel::faces_crossed_from`]: the picked face and the faces the surface cuts joined to it),
/// and the round runs across them as it does across a surface's faces, meeting in a mitre where
/// the seam turns at a sharp edge of the solid. What builds from the one face is never changed.
/// Where the surface or the faces run on past the other, the round ends partway along the seam.
fn round_to_solid_face(
    doc: &Document,
    st: &mut ModelState,
    f: &Feature,
    sheet: &FaceAt,
    solid: &FaceAt,
    trim: FilletTrim,
    extend: bool,
    round: SeamBlend<'_>,
    sides: &SeamSides,
) -> Result<()> {
    let i = st.bodies.iter().position(|x| x.name == sheet.body.0).ok_or_else(|| DocError::Unknown(format!("body `{}`", sheet.body)))?;
    let Some(sb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let Some(solid_body) = st.bodies.iter().find(|x| x.name == solid.body.0).cloned() else {
        return Err(DocError::Unknown(format!("body `{}`", solid.body)));
    };
    // The solid's face is taken where it is shown from the surface's body (see `mutual_trim`).
    let solid_shown = match shown_from(doc, &sb, &solid_body, false)? {
        Some(m) => Traced::step(kernel::transform_matrix(&solid_body.body, m)?, &[&solid_body.traced()]),
        None => solid_body.traced(),
    };
    let face = Traced::step(kernel::copy_faces(&solid_shown.body, &[solid.point.0])?, &[&solid_shown]);
    let mut onto_one_face = || {
        #[cfg(test)]
        forced_to_fail(SeamStep::OneFace)?;
        round_to_faces(st, f, i, &sb, sheet, solid, &face, trim, extend, false, round, sides)
    };
    let one_face = match onto_one_face() {
        Ok(true) => return Ok(()),
        Ok(false) => None,
        Err(e) if halted(&e) => return Err(e),
        Err(e) => Some(e),
    };
    // The faces the seam runs across, when it runs on past the picked face's edges. Where there
    // are any, the seam is theirs, and what refuses the round across them (a radius too large) is
    // the reason. Where there are none, or they can't be told, the seam is the one face's: its
    // refusal stands, or the round ends partway along the longer cut edge.
    let crossed_faces = || {
        #[cfg(test)]
        forced_to_fail(SeamStep::CrossedFaces)?;
        kernel::faces_crossed_from(&solid_shown.body, &sb.body, solid.point.0, sheet.point.0, extend, sides.take).map_err(DocError::from)
    };
    let crossed = if solid_shown.body.face_count() < 2 {
        None
    } else {
        match crossed_faces() {
            Ok(crossed) => crossed.map(|(faces, further)| {
                // What refuses the round across these faces may be the further side they were taken for.
                further.into_iter().for_each(|side| sides.told(vec![side]));
                faces
            }),
            Err(e) if halted(&e) => return Err(e),
            Err(_) => None,
        }
    };
    if crossed.as_ref().is_some_and(|faces| !faces.is_surface()) {
        // Every face of the solid: the copy closes, and two surfaces are what cut each other.
        return Err(one_face.unwrap_or_else(|| {
            DocError::Invalid(format!(
                "Surface Fillet and Chamfer: `{}` runs across every face of `{}`, which is not supported yet: split one of its faces off the \
                 seam, or convert the solid's faces to a surface",
                sheet.body, solid.body
            ))
        }));
    }
    let faces = match (crossed, one_face) {
        (Some(faces), _) => Traced::step(faces, &[&solid_shown]),
        (None, Some(e)) => return Err(e),
        (None, None) => face,
    };
    round_to_faces(st, f, i, &sb, sheet, solid, &faces, trim, extend, true, round, sides).map(|_| ())
}

/// [`round_to_solid_face`] with `faces` (copied out of the solid, the face at `solid`'s point
/// among them) as the second surface: the surface body at `i` (`sb`, picked at `sheet`) and the
/// faces cut each other, are sewn and rounded, and the result is written to `st` (nothing is
/// written where it is refused). `false`, and nothing written, where they are not sewn along whole
/// edges and `partway` does not let the round end there. Refused too where a further side of the
/// surface is left short of several faces that are cut along it ([`SeamSides`]): some may be there
/// for that side alone. (Where they aren't cut there, none was taken for it.)
fn round_to_faces(
    st: &mut ModelState,
    f: &Feature,
    i: usize,
    sb: &ModelBody,
    sheet: &FaceAt,
    solid: &FaceAt,
    faces: &Traced,
    trim: FilletTrim,
    extend: bool,
    partway: bool,
    round: SeamBlend<'_>,
    sides: &SeamSides,
) -> Result<bool> {
    let refused = |why: &str| {
        DocError::Invalid(format!(
            "Surface Fillet and Chamfer: `{}` doesn't meet the face of `{}` along whole edges{why}: the surface must reach across the \
             face where they meet, each cut ending where the face's does (trim the surface to the face first)",
            sheet.body, solid.body
        ))
    };
    /// Largest gap (mm) between a solid's face and a surface that `extend` may still bridge across
    /// the solid's copied face (rounded dimensions and imported geometry), provided the round
    /// itself lands on the solid's real face.
    const MAX_SOLID_FACE_GAP_MM: f64 = 0.01;
    let short_refusal = |gap: f64| {
        let shown = if gap >= 0.001 { (gap * 1000.0).round() / 1000.0 } else { gap };
        DocError::Invalid(format!(
            "Surface Fillet and Chamfer: the face of `{}` ends {} mm before it reaches `{}`: a solid's face can't be extended to meet a \
             surface. Close the gap between them first.",
            solid.body,
            super::show_mm(shown + 0.0),
            sheet.body
        ))
    };
    let max_gap = if extend { MAX_SOLID_FACE_GAP_MM } else { 0.0 };
    let keeps = [kernel::TrimKeep::Side(sheet.point.0), kernel::TrimKeep::Side(solid.point.0)];
    let (ts, tf, further, extended_second) =
        match kernel::mutual_trim_extending_first(&sb.body, &faces.body, keeps[0], keeps[1], extend, max_gap, sides.take)? {
            kernel::SecondTrim::Trimmed { a, b, further, extended_second } => (a, b, further, extended_second),
            kernel::SecondTrim::Short { gap } => return Err(short_refusal(gap)),
        };
    let left_short = further.iter().filter(|side| side.there == kernel::OtherThere::Cut).find_map(kernel::FurtherSide::note);
    sides.told(further);
    if let Some(why) = left_short.filter(|_| faces.body.face_count() > 1) {
        return Err(DocError::Invalid(why));
    }
    let (ts, tf) = (Traced::step(ts, &[&sb.traced()]), Traced::step(tf, &[faces]));
    // Sewn along whole edges, every cut edge is sewn to the other's along all its length. A
    // surface narrower or wider than the faces leaves part of the longer cut edge free (the
    // stitch split it where the other's ends lie). No seam at all is two that don't meet.
    let sewn = kernel::stitch(&[&ts.body, &tf.body], 0.0)?;
    if kernel::sewn_seams(&sewn)?.is_empty() {
        return Err(refused(""));
    }
    let whole = kernel::sewn_along_whole_edges(&sewn)?;
    if !whole && !partway {
        return Ok(false);
    }
    let sewn = Traced::step(sewn, &[&ts, &tf]);
    // Where the surface or the faces run on past the other, the round ends partway along the seam,
    // as on a larger floor ([`round_the_seam`]); where that round does not build, the refusal says
    // they do not meet along whole edges.
    let rounded = match round_the_seam(&sewn, round) {
        Ok(rounded) => rounded,
        Err(e) if whole || stopped(&e) || !does_not_fit(&e) => return Err(e),
        Err(_) => return Err(refused(", and its round can't end partway along the seam there")),
    };
    if let Some(gap) = extended_second
        && !kernel::rounded_parts_land_on_faces(&rounded.body, sheet.point.0, solid.point.0, &tf.body, &faces.body)?
    {
        return Err(short_refusal(gap));
    }
    let (piece, blends) = kernel::rounded_parts(&rounded.body, sheet.point.0, solid.point.0)?;
    let piece = rounded.then(piece);
    if trim == FilletTrim::None {
        push_rounds(st, f, &rounded, blends);
        return Ok(true);
    }
    let blends: Vec<Traced> = blends.into_iter().map(|b| rounded.then(b)).collect();
    let joined = sewn_to_rounds(&piece, &blends)?;
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = ModelBody::traced_new(sb.name.clone(), joined, sb.feature);
    }
    Ok(true)
}

/// `shown` (the body `b`, or a copy of it placed elsewhere) with nothing inside
/// ([`kernel::as_surface`]) where `b` is a surface with a shell that closes on itself, alone or
/// beside open ones, as a trim by a whole surface needs it; `None` where every shell is open or
/// empty already, or it is a mesh, which the kernel answers for itself. A surface feature's closed
/// result is a surface body by the model's word alone ([`ModelBody::sheet`]): the kernel holds it
/// as a solid. A body that is a solid to the model too is refused: Trim makes no open shell of it.
fn emptied_where_closed(b: &ModelBody, shown: &kernel::Body) -> Result<Option<kernel::Body>> {
    if shown.is_mesh() || shown.material_region_count() == 0 {
        return Ok(None);
    }
    if !b.is_surface() {
        return Err(DocError::Invalid(format!("`{}` is a solid: Trim takes a surface body (Split Body cuts a solid)", b.name)));
    }
    Ok(Some(kernel::as_surface(shown)?))
}

/// `shown`, `b` as a mutual trim cuts it, as [`emptied_where_closed`] gives it.
fn trimmed_as_a_surface(b: &ModelBody, shown: Traced) -> Result<Traced> {
    Ok(match emptied_where_closed(b, &shown.body)? {
        Some(empty) => Traced::step(empty, &[&shown]),
        None => shown,
    })
}

/// `made`, what a trim kept of `b`, where `b` was emptied for it ([`emptied_where_closed`]): the
/// shells of it that still close (one the cut missed, or one with every piece kept) held round
/// material again, as `b`'s were.
fn filled_where_still_closed(b: &ModelBody, made: Traced) -> Result<Traced> {
    if b.body.is_mesh() || b.body.material_region_count() == 0 || made.body.topology().open_face_shells().len() == made.body.shell_count() {
        return Ok(made);
    }
    Ok(Traced::step(kernel::fill_closed_shells(&made.body)?, &[&made]))
}

/// An extension reaches the other sheet's plane, which may be empty there.
/// Measure against the kept rim in the common frame. The input must have
/// been strictly short of the plane, so a cut or a pre-existing end is quiet.
/// What to say of the gap, with the places on `target` it is measured to.
fn extension_warnings(before: &Body, grown: &Body, target: &Body, name: &str, other: &str) -> Option<(Vec<String>, Vec<Vec3>)> {
    use cad_geom::plane_geom::{gap_of_levels, gaps_beside_segment, segment_on_plane};

    let plane = target.planar_face(0)?;
    let tol = grown.tolerance().max(target.tolerance());
    let [low, high] = kernel::levels_along(before, &plane).ok()?;
    if gap_of_levels(low, high).0 <= tol {
        return None;
    }
    let faces: Vec<_> = (0..target.face_count()).collect();
    if let [first, others @ ..] = faces.as_slice()
        && !others.is_empty()
        && target.faces_flush_with(*first, others).ok()?.len() != others.len()
    {
        return None;
    }
    let mut ends = (0..grown.edge_count()).filter_map(|i| {
        let line = grown.edge_line(i)?;
        let ends = [line.start, line.end];
        segment_on_plane(&plane, ends, tol).then_some((i, ends))
    });
    let (edge, end) = ends.next()?;
    if ends.next().is_some() {
        return None;
    }
    let mut lines = Vec::new();
    let mut curves = Vec::new();
    for i in target.rim_edges(&faces).ok()? {
        if let Some(line) = target.edge_line(i) {
            lines.push([line.start, line.end]);
        } else {
            curves.push(target.edge_exact(i)?);
        }
    }
    let gaps = gaps_beside_segment(
        &plane,
        end,
        &lines,
        tol,
        |at, along| kernel::levels_along_direction(target, at, along).ok(),
        |section| curves.iter().map(|e| kernel::curves::plane_section(e.parameters(), e.interval, section).ok()).collect(),
        |points| Some(target.points_within_faces(points, tol).ok()?.into_iter().any(|hit| hit)),
    )?;
    let short = |(at, gap)| format!("the side of `{other}` at {} stops {} mm short of extended `{name}`", seam_point(at), show_mm(gap));
    if !gaps.is_empty() {
        let places = gaps.iter().map(|(at, _)| *at).collect();
        return Some((gaps.into_iter().map(short).collect(), places));
    }
    // The end has no supported stretch. A nearest point can locate an
    // isolated contact or measure the separation beyond the sheet's span.
    let (note, places) = match target.closest_to_edge_of(&faces, &[], grown, edge).ok().flatten() {
        Some(near) if near.distance <= tol => {
            (format!("extended `{name}` touches `{other}` only at {}, leaving an open gap", seam_point(near.to.into())), Vec::new())
        }
        Some(near) if near.distance.is_finite() => (short((near.to.into(), near.distance)), vec![near.to.into()]),
        _ => (format!("there is an open gap between extended `{name}` and `{other}`"), Vec::new()),
    };
    Some((vec![note], places))
}

/// The gap beside the side at which `surface` (the body `name`, `before` the trim and `grown` by it)
/// was extended, where that ends on nothing of the other, `whole` before the trim and `target` as
/// the trim keeps it ([`extension_warnings`]).
fn extension_gap(surface: &'static str, [before, grown]: [&Body; 2], [whole, target]: [&Body; 2], name: &str, other: &str) -> Option<ExtensionGap> {
    let (notes, places) = extension_warnings(before, grown, target, name, other)?;
    let tol = grown.tolerance().max(target.tolerance());
    // Where that can't be measured, both are told, which hides nothing.
    let to_a_cut = on_its_cuts(whole, target, &places, tol).unwrap_or(false);
    Some(ExtensionGap { surface, name: name.to_string(), notes, to_a_cut })
}

/// Whether one of `places` lies, within `tol`, on an edge that `kept`, what a trim kept of `whole`,
/// was cut along: one of its rim whose middle is off the rim of `whole`. The end of a cut counts.
fn on_its_cuts(whole: &Body, kept: &Body, places: &[Vec3], tol: f64) -> kernel::Result<bool> {
    let rim = |b: &Body| b.rim_edges(&(0..b.face_count()).collect::<Vec<_>>());
    let near = |b: &Body, edges: &[usize], p: Vec3| -> kernel::Result<bool> {
        Ok(!edges.is_empty() && b.closest_to_point(&[], edges, p.into())?.is_some_and(|near| near.distance <= tol))
    };
    let sides = rim(whole)?;
    let mut cuts = Vec::new();
    for edge in rim(kept)? {
        if let Some(middle) = kernel::edge_middle(kept, edge)?
            && !near(whole, &sides, middle)?
        {
            cuts.push(edge);
        }
    }
    for p in places {
        if near(kept, &cuts, *p)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Mutual Trim: the body at `i` and `other` trimmed by each other (each keeping its picks), the
/// kept pieces sewn into the first when `stitch`; their faces named after the faces they are
/// pieces of. One that stops short is extended (`extend`) at `sides`, which is told what came of
/// those besides the nearest.
/// Sewn, they are the body a Stitch of the kept pieces makes, refused only where they meet along no edge
/// ([`meet_along_an_edge`]). Gives the distance their edges were paired at, `None` when they are not
/// sewn.
fn mutual_trim(
    doc: &Document,
    st: &mut ModelState,
    i: usize,
    other: &str,
    keeps: kernel::TrimKeep,
    keep_with: &[Vec3],
    stitch: bool,
    extend: bool,
    sides: &SeamSides,
) -> Result<Option<f64>> {
    let j = st.bodies.iter().position(|b| b.name == other).ok_or_else(|| DocError::Unknown(format!("body `{other}`")))?;
    if i == j {
        return Err(DocError::Invalid("a surface can't trim itself: pick another surface".into()));
    }
    let (Some(a), Some(b)) = (st.bodies.get(i).cloned(), st.bodies.get(j).cloned()) else { return Err(DocError::Invalid("body".into())) };
    let keeps_with = match keep_with {
        [] => return Err(DocError::Invalid(format!("pick the side of `{other}` to keep"))),
        [p] => kernel::TrimKeep::Side(*p),
        ps => kernel::TrimKeep::Regions(ps),
    };
    // The other surface is cut where it is shown from the first's body, whose geometry is kept in
    // its component's frame and placed by its own offset; its kept piece goes back where it was.
    let placed = shown_from(doc, &a, &b, false)?;
    let shown = match placed {
        Some(m) => Traced::step(kernel::transform_matrix(&b.body, m)?, &[&b.traced()]),
        None => b.traced(),
    };
    let (first, shown) = (trimmed_as_a_surface(&a, a.traced())?, trimmed_as_a_surface(&b, shown)?);
    let (ta, tb, further) = kernel::mutual_trim_noted(&first.body, &shown.body, keeps, keeps_with, extend, sides.take)?;
    sides.told(further);
    let (ta, tb) = (filled_where_still_closed(&a, Traced::step(ta, &[&first]))?, filled_where_still_closed(&b, Traced::step(tb, &[&shown]))?);
    if stitch {
        let pair = [&ta.body, &tb.body];
        let sewn = kernel::stitch(&pair, 0.0)?;
        let distance = kernel::stitch_distance(&pair, 0.0);
        if !meet_along_an_edge(&sewn, distance, ta.body.edge_count() + tb.body.edge_count())? {
            return Err(DocError::Invalid("the trimmed surfaces don't meet along an edge: they can't be stitched".into()));
        }
        let sewn = Traced::step(sewn, &[&ta, &tb]);
        if let Some(slot) = st.bodies.get_mut(i) {
            *slot = ModelBody::traced_new(a.name, sewn, a.feature);
        }
        st.bodies.retain(|x| x.name != other);
        Ok(Some(distance))
    } else {
        if extend {
            // Each is asked of the other. Both answer only where both are flat and each was extended
            // to the other's plane: the two sides then lie on the one line the planes share, and the
            // gap between them is one, told of the first.
            let (of_a, of_b) = ([&first.body, &ta.body], [&shown.body, &tb.body]);
            let gap = extension_gap("first", of_a, of_b, &a.name, &b.name);
            sides.measured(gap.or_else(|| extension_gap("second", of_b, of_a, &b.name, &a.name)));
        }
        let tb = match placed {
            Some(m) => {
                let back = crate::mat_inverse(&m).ok_or_else(|| DocError::Invalid(format!("body `{other}`'s placement cannot be inverted")))?;
                Traced::step(kernel::transform_matrix(&tb.body, back)?, &[&tb])
            }
            None => tb,
        };
        if let Some(slot) = st.bodies.get_mut(i) {
            *slot = ModelBody { sheet: a.sheet, ..ModelBody::traced_new(a.name, ta, a.feature) };
        }
        if let Some(slot) = st.bodies.get_mut(j) {
            *slot = ModelBody { sheet: b.sheet, ..ModelBody::traced_new(b.name, tb, b.feature) };
        }
        Ok(None)
    }
}

/// What a mutual trim keeps of a surface, by its points: the side of one, the regions of several.
fn keep_of(picks: &[Vec3]) -> kernel::TrimKeep<'_> {
    match picks {
        [p] => kernel::TrimKeep::Side(*p),
        ps => kernel::TrimKeep::Regions(ps),
    }
}

/// Mutual Trim of three or more surfaces (#34049): the body at `i` (keeping `keep`) and each of
/// `others` (keeping its points) trimmed by every other, as [`mutual_trim`] trims two. Each is
/// cut in turn by each other surface as it was before the feature, never by one already cut, so
/// no order between them is chosen: three sheets meeting at a corner each keep their quarter.
/// One point keeps its side of every cut. Several keep the regions they are in after all the
/// cuts ([`kept_cells`]), not after each one alone. With `extend`, what the cuts left that no longer
/// reaches another surface is then extended to it ([`meet_with_kept_ends`]). With `stitch`, the kept pieces are sewn
/// into the first, and the others are then gone; refused unless every surface joins the rest
/// along an edge ([`all_joined`]). Each other surface is cut where it is shown from the first's
/// body, and its kept piece goes back where it was. Gives the distance the pieces' edges were
/// paired at, `None` when they are not sewn.
fn several_trim(
    doc: &Document,
    st: &mut ModelState,
    i: usize,
    keep: &[Vec3],
    others: &[(&str, &[Vec3])],
    stitch: bool,
    extend: bool,
    sides: &SeamSides,
) -> Result<Option<f64>> {
    let Some(a) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    // Every surface: its slot, the body, where it is shown from the first (none: in place), the
    // body as shown, and its points to keep.
    let mut members = vec![(i, a.clone(), None, trimmed_as_a_surface(&a, a.traced())?, keep)];
    for (name, picks) in others {
        let j = st.bodies.iter().position(|b| b.name == *name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
        if members.iter().any(|m| m.0 == j) {
            return Err(DocError::Invalid(format!("`{name}` is named twice: a surface can't trim itself")));
        }
        if picks.is_empty() {
            return Err(DocError::Invalid(format!("pick the side of `{name}` to keep")));
        }
        let Some(b) = st.bodies.get(j).cloned() else { return Err(DocError::Invalid("body".into())) };
        let placed = shown_from(doc, &a, &b, false)?;
        let shown = match placed {
            Some(m) => Traced::step(kernel::transform_matrix(&b.body, m)?, &[&b.traced()]),
            None => b.traced(),
        };
        let shown = trimmed_as_a_surface(&b, shown)?;
        members.push((j, b, placed, shown, *picks));
    }
    let mut trimmed = Vec::with_capacity(members.len());
    for (k, (_, _, _, shown, picks)) in members.iter().enumerate() {
        let tools: Vec<(&Traced, &[Vec3])> = members.iter().enumerate().filter(|(l, _)| *l != k).map(|(_, m)| (&m.3, m.4)).collect();
        trimmed.push(kept_cells(shown, picks, &tools, extend, sides)?);
    }
    if extend && sides.take == kernel::ShortSides::Every {
        let names: Vec<&str> = members.iter().map(|m| m.1.name.as_str()).collect();
        let picks: Vec<&[Vec3]> = members.iter().map(|m| m.4).collect();
        cut_by_further_ends(&mut trimmed, &picks)?;
        meet_with_kept_ends(&mut trimmed, &names, sides)?;
        sides.only_left_in(&trimmed)?;
    }
    let trimmed = trimmed.into_iter().map(KeptCells::sewn).collect::<Result<Vec<Traced>>>()?;
    if stitch {
        if !all_joined(&trimmed)? {
            return Err(DocError::Invalid("the trimmed surfaces don't all meet along edges: they can't be stitched into one".into()));
        }
        let bodies: Vec<&kernel::Body> = trimmed.iter().map(|t| &t.body).collect();
        let sewn = kernel::stitch(&bodies, 0.0)?;
        let parts: Vec<&Traced> = trimmed.iter().collect();
        let sewn = Traced::step(sewn, &parts);
        if let Some(slot) = st.bodies.get_mut(i) {
            *slot = ModelBody::traced_new(a.name.clone(), sewn, a.feature);
        }
        let gone: Vec<String> = members.iter().skip(1).map(|m| m.1.name.clone()).collect();
        st.bodies.retain(|x| !gone.contains(&x.name));
        return Ok(Some(kernel::stitch_distance(&bodies, 0.0)));
    }
    for ((j, b, placed, _, _), cut) in members.into_iter().zip(trimmed) {
        let cut = filled_where_still_closed(&b, cut)?;
        let cut = match placed {
            Some(m) => {
                let back = crate::mat_inverse(&m).ok_or_else(|| DocError::Invalid(format!("body `{}`'s placement cannot be inverted", b.name)))?;
                Traced::step(kernel::transform_matrix(&cut.body, back)?, &[&cut])
            }
            None => cut,
        };
        if let Some(slot) = st.bodies.get_mut(j) {
            *slot = ModelBody { sheet: b.sheet, ..ModelBody::traced_new(b.name, cut, b.feature) };
        }
    }
    Ok(None)
}

/// `shown` cut by each of `tools` (each with the points it keeps), keeping `picks` of it. One
/// point keeps its side of each cut. Several keep the regions they lie in once every cut is
/// made: a region is parted only where one cut runs (the kernel's mutual trim), so cutting all
/// of `shown` in turn with every point would join again, at the next cut, the pieces an earlier
/// cut parted. Instead each point is carried through all the cuts alone, keeping only its own
/// region each time, and the pieces the points end on are sewn into one body. A point on a
/// piece another point already ended on adds nothing.
///
/// Whether the surface meets a tool is asked of all of it, not of the piece the cuts before left:
/// a piece the next tool passes by stays as it is (#41914). So with `extend` a surface that stops
/// short of a tool, or a tool that stops short of it, is extended before the first cut, and the
/// extension is cut with the rest. One that can't be extended whole is extended from the piece
/// left, and that extension is then cut again by the tools before.
fn kept_cells<'a>(shown: &Traced, picks: &'a [Vec3], tools: &[(&Traced, &'a [Vec3])], extend: bool, sides: &SeamSides) -> Result<KeptCells<'a>> {
    let drawn = shown.clone();
    let mut shown = shown.clone();
    let mut tools: Vec<(Traced, &'a [Vec3])> = tools.iter().map(|(tool, tool_picks)| ((*tool).clone(), *tool_picks)).collect();
    if extend {
        for (tool, tool_picks) in &mut tools {
            let ([own, other], further) = kernel::extended_to_meet(&shown.body, &tool.body, keep_of(picks), keep_of(tool_picks), sides.take)?;
            sides.also_told(further);
            if let Some(own) = own {
                shown = Traced::step(own, &[&shown]);
            }
            if let Some(other) = other {
                *tool = Traced::step(other, &[&*tool]);
            }
        }
    }
    let cut_through = |keep: kernel::TrimKeep<'_>| -> Result<Traced> {
        let mut cut = shown.clone();
        for (k, (tool, tool_picks)) in tools.iter().enumerate() {
            let (kept, extended, further) =
                kernel::mutual_trim_part(&cut.body, &shown.body, &tool.body, keep, keep_of(tool_picks), extend, sides.take)?;
            sides.also_told(further);
            cut = Traced::step(kept, &[&cut]);
            for (before, before_picks) in tools.iter().take(if extended && extend { k } else { 0 }) {
                let (kept, _, _) = kernel::mutual_trim_part(&cut.body, &shown.body, &before.body, keep, keep_of(before_picks), false, sides.take)?;
                cut = Traced::step(kept, &[&cut]);
            }
        }
        Ok(cut)
    };
    if picks.len() <= 1 {
        let cells = vec![(cut_through(keep_of(picks))?, keep_of(picks))];
        return Ok(KeptCells { drawn, shown, tools, cells });
    }
    // Within a few millionths of the surface's size, a point lies on a piece already kept.
    let tolerance = 4e-6 * shown.body.size().max(1e-9);
    let mut cells: Vec<(Traced, kernel::TrimKeep<'a>)> = Vec::new();
    for p in picks {
        let on_a_cell =
            cells.iter().any(|(c, _)| (0..c.body.face_count()).any(|f| matches!(c.body.point_lies_on_face(f, *p, tolerance), Ok(Some(_)))));
        if !on_a_cell {
            let keep = kernel::TrimKeep::Regions(std::slice::from_ref(p));
            cells.push((cut_through(keep)?, keep));
        }
    }
    Ok(KeptCells { drawn, shown, tools, cells })
}

/// What the cuts of a [`several_trim`] kept of one of its surfaces ([`kept_cells`]).
struct KeptCells<'a> {
    /// The surface as it was before the trim.
    drawn: Traced,
    /// The surface as it was cut: with `extend`, extended.
    shown: Traced,
    /// The others as they cut it, in the order of the trim, each with the points it keeps.
    tools: Vec<(Traced, &'a [Vec3])>,
    /// The pieces, each with what it was kept by.
    cells: Vec<(Traced, kernel::TrimKeep<'a>)>,
}

impl KeptCells<'_> {
    /// The pieces sewn into one body.
    fn sewn(mut self) -> Result<Traced> {
        match self.cells.len() {
            0 | 1 => self.cells.pop().map(|(cell, _)| cell).ok_or_else(|| DocError::Invalid("pick the side of the surface to keep".into())),
            _ => {
                let bodies: Vec<&kernel::Body> = self.cells.iter().map(|(c, _)| &c.body).collect();
                let sewn = kernel::stitch(&bodies, 0.0)?;
                let parts: Vec<&Traced> = self.cells.iter().map(|(c, _)| c).collect();
                Ok(Traced::step(sewn, &parts))
            }
        }
    }

    /// Cuts each piece again by `tool`, which keeps `keep`, where it can: gives the last refusal.
    fn cut_again(&mut self, tool: &kernel::Body, keep: kernel::TrimKeep<'_>) -> Result<Option<DocError>> {
        let mut refused = None;
        for (cell, own) in &mut self.cells {
            let again = kernel::mutual_trim_part(&cell.body, &self.shown.body, tool, *own, keep, false, kernel::ShortSides::Nearest);
            match again.map_err(DocError::from) {
                Ok((made, ..)) => *cell = Traced::step(made, &[&*cell]),
                Err(e) if stopped(&e) => return Err(e),
                Err(e) => refused = Some(e),
            }
        }
        Ok(refused)
    }

    /// Takes `grown`, the piece `cell` extended to meet the tool `met`, cut again by every other
    /// tool, which it can have run through; or (`of_drawn`) the surface as drawn extended there, cut
    /// by them all for that piece. Gives why where that can't be done: the piece then stays as it was.
    fn take(&mut self, cell: usize, (grown, of_drawn): (kernel::Body, bool), met: usize) -> Result<Option<String>> {
        let Some((was, keep)) = self.cells.get(cell).cloned() else { return Ok(None) };
        let mut cut = Traced::step(grown, &[if of_drawn { &self.drawn } else { &was }]);
        let sheet = if of_drawn { cut.clone() } else { self.shown.clone() };
        for (tool, tool_picks) in self.tools.iter().enumerate().filter(|(k, _)| of_drawn || *k != met).map(|(_, tool)| tool) {
            let again = kernel::mutual_trim_part(&cut.body, &sheet.body, &tool.body, keep, keep_of(tool_picks), false, kernel::ShortSides::Nearest);
            match again.map_err(DocError::from) {
                Ok((kept, ..)) => cut = Traced::step(kept, &[&cut]),
                Err(e) if stopped(&e) => return Err(e),
                Err(e) => return Ok(Some(format!("extended there, it can't be cut again: {e}"))),
            }
        }
        if let Some(slot) = self.cells.get_mut(cell) {
            slot.0 = cut;
        }
        Ok(None)
    }
}

/// Extends what the cuts kept of each surface of a [`several_trim`] (`kept`, the bodies `names`)
/// to each other surface it no longer reaches ([`kernel::kept_ends_to_meet`], #42906): the whole
/// surface reached it, by an end that was cut away, and the end that is kept stops short. Each pair
/// of pieces is asked, and once more while pieces are still extended, as one extended can be what
/// another comes down on. An end that can't be extended is said, not left short in silence.
fn meet_with_kept_ends(kept: &mut [KeptCells], names: &[&str], sides: &SeamSides) -> Result<()> {
    for turn in 1..=kept.len() {
        let (mut extended, mut short) = (false, Vec::new());
        for a in 0..kept.len() {
            for b in a + 1..kept.len() {
                extended |= pair_with_kept_ends(kept, [a, b], names, &mut short)?;
            }
        }
        if !extended || turn == kept.len() {
            sides.kept_short(short);
            break;
        }
    }
    Ok(())
}

/// Cuts the pieces of every other surface of `kept` again by piece `cell` of `own`, extended to meet
/// `met`: a surface whose faces lie on several surfaces cuts only where it reaches, so what the
/// extension reaches is not cut there yet. One on a single surface cuts with all of it, extended,
/// and has. Gives why where a piece of `met` can't be cut; any other the extension need not reach.
fn cut_by_the_extended(kept: &mut [KeptCells], own: usize, cell: usize, met: usize) -> Result<Option<String>> {
    let Some(of) = kept.get(own).filter(|of| of.shown.body.face_count() > 1) else { return Ok(None) };
    let Some((by, keep)) = of.cells.get(cell).cloned() else { return Ok(None) };
    let mut why = None;
    for (k, x) in kept.iter_mut().enumerate().filter(|(k, _)| *k != own) {
        let refused = x.cut_again(&by.body, keep)?;
        if k == met {
            why = refused.map(|e| format!("it can't be cut where the other is extended to it: {e}"));
        }
    }
    Ok(why)
}

/// Cuts the pieces of each surface of `kept` by the further ends of every other one of several faces
/// ([`kernel::further_ends`]), before any piece is asked what it reaches. An end cut away counts as
/// well: it cuts the others all the same.
fn cut_by_further_ends(kept: &mut [KeptCells], picks: &[&[Vec3]]) -> Result<()> {
    for own in 0..kept.len() {
        for other in (0..kept.len()).filter(|other| *other != own) {
            let (Some(of), Some(cut)) = (kept.get(own), kept.get(other)) else { continue };
            if of.shown.body.face_count() == 1 {
                continue;
            }
            let ends = match kernel::further_ends(&of.shown.body, &of.drawn.body, &cut.shown.body).map_err(DocError::from) {
                Ok(ends) => ends,
                Err(e) if stopped(&e) => return Err(e),
                // The trim is made without them.
                Err(_) => continue,
            };
            for end in ends {
                if let Some(cut) = kept.get_mut(other) {
                    cut.cut_again(&end, keep_of(picks.get(own).copied().unwrap_or_default()))?;
                }
            }
        }
    }
    Ok(())
}

/// Whether `at` lies on a free edge of one of the pieces of `kept`.
fn on_a_free_edge(kept: &[KeptCells], at: Vec3) -> Result<bool> {
    for (cell, _) in kept.iter().flat_map(|x| &x.cells) {
        let topology = cell.body.topology();
        for edge in (0..topology.edge_count()).filter(|e| topology.edge_faces(*e).len() == 1) {
            // (where the kernel can't tell, the side stays told)
            let gap = unless_stopped(kernel::edge_distance(&cell.body, edge, at).map_err(DocError::from))?;
            if gap.is_none_or(|gap| gap.is_some_and(|d| d <= 4e-6 * cell.body.size().max(1e-9))) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// One pair of surfaces of [`meet_with_kept_ends`]: whether a piece of one was extended. `short` is
/// given what is said of each end that can't be.
fn pair_with_kept_ends(kept: &mut [KeptCells], [a, b]: [usize; 2], names: &[&str], short: &mut Vec<String>) -> Result<bool> {
    let count = |kept: &[KeptCells], k: usize| kept.get(k).map_or(0, |x| x.cells.len());
    let mut any = false;
    for cell_a in 0..count(kept, a) {
        for cell_b in 0..count(kept, b) {
            let (Some(of_a), Some(of_b)) = (kept.get(a), kept.get(b)) else { continue };
            let (Some((part_a, _)), Some((part_b, _))) = (of_a.cells.get(cell_a), of_b.cells.get(cell_b)) else { continue };
            let met =
                kernel::kept_ends_to_meet([&part_a.body, &of_a.shown.body, &of_a.drawn.body], [&part_b.body, &of_b.shown.body, &of_b.drawn.body])
                    .map_err(DocError::from);
            let mut say = |own: usize, other: usize, at: Option<Vec3>, why: String| {
                let (Some(own), Some(other)) = (names.get(own), names.get(other)) else { return };
                let at = at.map_or_else(|| "an end of it".to_string(), |p| format!("its end at {}", seam_point(p)));
                let note = format!("`{own}` is not extended to meet `{other}`: {at} is left short: {why}");
                if !short.contains(&note) {
                    short.push(note);
                }
            };
            let (grown, told) = match met {
                Ok(met) => met,
                Err(e) if stopped(&e) => return Err(e),
                // The trim is made: only how these two pieces lie can't be told.
                Err(e) => {
                    say(a, b, None, format!("how the two lie can't be measured: {e}"));
                    continue;
                }
            };
            for side in told {
                let (own, other) = if side.surface == "first" { (a, b) } else { (b, a) };
                if let Some(why) = side.left_short {
                    say(own, other, side.at, why);
                }
            }
            for (body, own, cell, other) in grown.into_iter().zip([(a, cell_a, b), (b, cell_b, a)]).filter_map(|(g, (o, c, x))| Some((g?, o, c, x))) {
                // A surface's tools are the others in order, itself left out.
                let met = if other > own { other - 1 } else { other };
                match kept.get_mut(own).map(|x| x.take(cell, body, met)).transpose()?.flatten() {
                    None => {
                        any = true;
                        if let Some(why) = cut_by_the_extended(kept, own, cell, other)? {
                            say(other, own, None, why);
                        }
                    }
                    Some(why) => say(own, other, None, why),
                }
            }
        }
    }
    Ok(any)
}

/// Adds to a Stitch's warning, which has just said that `sewn` is open, the faces left apart where
/// an edge already joins two others ([`left_at_shared_edges`]).
pub(super) fn note_shared_edges(sewn: &Body, distance: f64, warning: &mut Option<String>) -> Result<()> {
    if let (Some(left), Some(said)) = (left_at_shared_edges(sewn, distance)?, warning.as_mut()) {
        said.push(' ');
        said.push_str(&left);
    }
    Ok(())
}

/// What a stitch says of the faces of `sewn` (its result, whose edges it paired at `distance`:
/// [`kernel::stitch_distance`]) left apart where an edge already joins two others
/// ([`kernel::Body::edges_on_shared_edges`]): how many edges, and the middle of the first, in the
/// frame the body is kept in, as other warnings give their points. `None` where there are none.
/// Only words: also `None` where the kernel can't tell, and only work that was stopped is an error.
fn left_at_shared_edges(sewn: &Body, distance: f64) -> Result<Option<String>> {
    let on = unless_stopped(sewn.edges_on_shared_edges(distance).map_err(DocError::from))?.unwrap_or_default();
    let Some(&first) = on.first() else { return Ok(None) };
    let at = unless_stopped(kernel::edge_middle(sewn, first).map_err(DocError::from))?.flatten();
    Ok(at.map(|at| crate::stitch_text::stitch_shared_edges(on.len(), at)))
}

/// Says in `warning` where a Trim that sewed its surfaces, their edges paired at `distance`, into
/// the body `name` left faces apart ([`left_at_shared_edges`]), as a Stitch of the same pieces does.
fn note_trim_stitched(st: &ModelState, name: &str, distance: Option<f64>, warning: &mut Option<String>) -> Result<()> {
    if let (Some(distance), Some(sewn)) = (distance, st.body(name))
        && let Some(left) = left_at_shared_edges(&sewn.body, distance)?
    {
        append_warning(warning, left);
    }
    Ok(())
}

/// `answer`, or `None` for an error; work that was stopped ([`stopped`]) is passed on.
fn unless_stopped<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if stopped(&e) => Err(e),
        Err(_) => Ok(None),
    }
}

/// Whether two of the surfaces sewn into `sewn`, their edges paired at `distance`
/// ([`kernel::stitch_distance`]), meet along an edge: one the stitch joined them at
/// ([`kernel::sewn_seams`]), or one of either that lies whole along an edge which already joins two
/// faces, so that it has no room for a third ([`kernel::sewn_beside_shared_edge`]): the middle of a
/// sheet, or a seam of it. `edges` is how many edges the surfaces had: where the stitch's history
/// can't say which faces came from which, fewer edges than that is a join.
fn meet_along_an_edge(sewn: &Body, distance: f64, edges: usize) -> Result<bool> {
    // Counting edges misses a join where one cut is longer than the other: the stitch splits the
    // longer one where the shorter ends, and the sewn body then has more edges than the two had
    // (#32972).
    let joined = match kernel::sewn_seams(sewn) {
        Ok(seams) => !seams.is_empty(),
        Err(_) => sewn.edge_count() < edges,
    };
    Ok(joined || unless_stopped(kernel::sewn_beside_shared_edge(sewn, distance).map_err(DocError::from))?.flatten().is_some())
}

/// Whether the trimmed surfaces `trimmed` all join into one by their edges: two join when the
/// stitch of those two alone says they meet along an edge ([`meet_along_an_edge`]). Every surface
/// must be reached from the first through such joins. A seam count over all of them at once can't
/// say this: seams that meet at a corner (three sheets closing it) are one seam there, and several
/// seams between the same two leave the rest unjoined.
fn all_joined(trimmed: &[Traced]) -> Result<bool> {
    let n = trimmed.len();
    let mut reached = vec![false; n];
    let mut queue = vec![0];
    if let Some(r) = reached.first_mut() {
        *r = true;
    }
    while let Some(k) = queue.pop() {
        for l in 0..n {
            if reached.get(l).copied().unwrap_or(true) {
                continue;
            }
            let (Some(a), Some(b)) = (trimmed.get(k), trimmed.get(l)) else { continue };
            let pair = [&a.body, &b.body];
            let sewn = kernel::stitch(&pair, 0.0)?;
            if meet_along_an_edge(&sewn, kernel::stitch_distance(&pair, 0.0), a.body.edge_count() + b.body.edge_count())? {
                if let Some(r) = reached.get_mut(l) {
                    *r = true;
                }
                queue.push(l);
            }
        }
    }
    Ok(reached.iter().all(|r| *r))
}

/// Adds to `warning` that a patch is only tangent near `corners` of its corners where curvature
/// was asked ([`kernel::PatchReport::tangent_corners`]): never silent.
fn say_tangent_corners(corners: usize, warning: &mut Option<String>) {
    if corners > 0 {
        let plural = if corners == 1 { "corner" } else { "corners" };
        append_warning(
            warning,
            format!(
                "Curvature (G2) can't be met at {corners} {plural} where an edge asked only for position (G0) curves differently from the face beside it; the patch is tangent (G1) there."
            ),
        );
    }
}

/// Builds a new sheet from the model its picks were made in: with `shown_pick`, the bodies where
/// they are shown from `f`'s component, where the new sheet is kept, as a blend's are (#31349);
/// else each where it is modelled.
fn from_shown<T>(doc: &Document, st: &ModelState, f: &Feature, shown_pick: bool, build: impl FnOnce(&ModelState) -> Result<T>) -> Result<T> {
    if shown_pick { build(&*crate::eval::state_in_frame(doc, st, f.component)?) } else { build(st) }
}

/// `bodies` (called `names`) sewn by `sew` at `tol` (0: none given). Refused where two solids share
/// material: sewing only joins surfaces along their edges, so it would leave both skins in one body
/// that runs through itself, the shared part counted twice (#38986). Solids that touch, if a hair
/// into each other, stand apart or lie loose in another's void are sewn. `surfaces` is given when
/// the result stays a surface body, and says which of `bodies` are surface bodies, closed ones too:
/// none of those holds material, and neither does the result, so they may cross.
pub(super) fn stitched(
    names: &[crate::BodyName],
    bodies: &[&kernel::Body],
    surfaces: Option<&Vec<bool>>,
    tol: f64,
    sew: impl FnOnce(&[&kernel::Body]) -> kernel::Result<kernel::Body>,
) -> Result<kernel::Body> {
    let is_surface = |k: usize| surfaces.is_some_and(|s| s.get(k).copied().unwrap_or(false));
    let (at, compared): (Vec<usize>, Vec<&kernel::Body>) = bodies.iter().copied().enumerate().filter(|(k, _)| !is_surface(*k)).unzip();
    if let Some([i, j]) = kernel::first_overlap(&compared, tol)? {
        let name = |k: usize| at.get(k).and_then(|k| names.get(*k)).map_or("", |n| n.0.as_str());
        return Err(DocError::Invalid(format!(
            "`{}` and `{}` are solids that overlap, so stitching them would make a body that runs through itself: use Combine with Join instead",
            name(i),
            name(j)
        )));
    }
    let made = sew(bodies)?;
    // Surfaces that close make solids of their own.
    if surfaces.is_none() && bodies.iter().any(|b| b.is_surface()) && kernel::pieces_overlap(&made, tol)? {
        return Err(DocError::Invalid(
            "the surfaces close into solids that overlap, so stitching them would make a body that runs through itself: \
             stitch the surfaces of each solid on their own, then use Combine with Join"
                .into(),
        ));
    }
    Ok(made)
}

/// Where body `name`, or a piece split from it, is shown from `f`'s component: what takes a pick kept
/// in the body's own frame (`picks_on_bodies`, #41126) to the model [`from_shown`] builds from.
fn source_shown(doc: &Document, st: &ModelState, f: &Feature, name: &str) -> Result<crate::Mat> {
    let Some(body) = st.body(name).or_else(|| st.bodies.iter().find(|b| b.split_from.as_deref() == Some(name))) else {
        return Err(DocError::Unknown(format!("body `{name}`")));
    };
    let frame = doc.component_transform(f.component);
    let inverse = crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
    Ok(crate::eval::body_frame_in(doc, f.component, &frame, &inverse, &[], body))
}

/// The pick `p` where [`source_shown`] shows it; as it is kept without a placement.
fn where_shown(placed: Option<&crate::Mat>, p: Vec3) -> Vec3 {
    placed.map_or(p, |m| crate::apply_point(m, p))
}

/// Keeps a Ruled Surface's strip normal on the same side when an edit changes its `edges`
/// (adding, removing or reordering edges on the same source body, #43662).
///
/// - When `edges` (and pick framing) did not change on the same body, preserves `before`'s
///   `chain_side` (`None` stays `None`, `Some(...)` stays `Some(...)`).
/// - When `edges` changed on the same body and at least one edge stays, saves one staying edge's
///   own pick and effective chain traversal direction before the edit in `after`'s storage frame.
/// - When `body` changed or no edge stays in common, clears `chain_side` to `None`.
pub fn keep_ruled_chain_side(doc: &Document, st: &ModelState, before: &Feature, after: &mut Feature) {
    let next = {
        let (
            FeatureKind::SurfaceRuled {
                body: old_body,
                edges: old_edges,
                shown_pick: old_shown,
                picks_on_bodies: old_on_body,
                chain_side: old_side,
                ..
            },
            FeatureKind::SurfaceRuled { body: new_body, edges: new_edges, shown_pick: new_shown, picks_on_bodies: new_on_body, .. },
        ) = (&before.kind, &after.kind)
        else {
            return;
        };
        if old_body != new_body {
            None
        } else if old_edges == new_edges && old_shown == new_shown && old_on_body == new_on_body {
            *old_side
        } else if let Some(mb) = st.body(old_body) {
            let placed_for = |f: &Feature, shown_pick: bool, on_body: bool| -> Option<crate::Mat> {
                (shown_pick && !on_body).then(|| source_shown(doc, st, f, old_body).ok()).flatten()
            };
            let old_placed = placed_for(before, *old_shown, *old_on_body);
            let new_placed = placed_for(after, *new_shown, *new_on_body);
            let to_model_pt = |placed: Option<&crate::Mat>, p: Vec3| -> Option<Vec3> {
                match placed {
                    Some(m) => crate::mat_inverse(m).map(|inv| crate::apply_point(&inv, p)),
                    None => Some(p),
                }
            };
            let to_model_vec = |placed: Option<&crate::Mat>, v: Vec3| -> Option<Vec3> {
                match placed {
                    Some(m) => crate::mat_inverse(m).map(|inv| crate::apply_vector(&inv, v)),
                    None => Some(v),
                }
            };
            let old_edges_m = old_edges.iter().map(|p| to_model_pt(old_placed.as_ref(), p.0)).collect::<Option<Vec<_>>>();
            let new_edges_m = new_edges.iter().map(|p| to_model_pt(new_placed.as_ref(), p.0)).collect::<Option<Vec<_>>>();
            let old_side_m =
                old_side.and_then(|s| Some((to_model_pt(old_placed.as_ref(), s.point.0)?, to_model_vec(old_placed.as_ref(), s.tangent.0)?)));
            match (old_edges_m, new_edges_m) {
                (Some(old_m), Some(new_m)) => match kernel::ruled_chain_edge_direction(&mb.body, &old_m, old_side_m, &new_m) {
                    Ok(Some((p_m, t_m))) => {
                        let p_saved = new_placed.as_ref().map_or(p_m, |m| crate::apply_point(m, p_m));
                        let t_saved = new_placed.as_ref().map_or(t_m, |m| crate::apply_vector(m, t_m));
                        Some(crate::RuledChainSide { point: crate::Position(p_saved), tangent: crate::Dir(t_saved) })
                    }
                    _ => None,
                },
                _ => None,
            }
        } else {
            *old_side
        }
    };
    if let FeatureKind::SurfaceRuled { chain_side, .. } = &mut after.kind {
        *chain_side = next;
    }
}

/// How near the points a hold line is read at keep to its curves, in mm: its law is then held to
/// them within 0.001 mm ([`kernel::fillet_hold_line`]).
const HOLD_LINE_CHORD: f64 = 1e-4;

/// The map from component `comp`'s frame to the one `body` is kept in, where it is shown (its
/// component's placement and its own offset taken out); `None` where they are one frame.
fn into_body_frame(doc: &Document, comp: u64, body: &ModelBody) -> Result<Option<crate::Mat>> {
    if doc.occurrences.is_empty() && doc.body_offsets.is_empty() {
        return Ok(None);
    }
    let frame = doc.component_transform(comp);
    let inv = crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {comp}'s frame cannot be inverted")))?;
    let placed = crate::eval::body_frame_in(doc, comp, &frame, &inv, &[], body);
    let m = crate::mat_inverse(&placed).ok_or_else(|| DocError::Invalid(format!("body `{}`'s placement cannot be inverted", body.name)))?;
    Ok((!crate::is_identity(&m)).then_some(m))
}

/// How `body` is placed to be shown from the frame `first` is kept in: its component's placement
/// relative to `first`'s, then its own offset, with `first`'s offset taken back out (as
/// [`crate::eval::state_in_frame`] places each body, from where `first` is kept). Two bodies
/// with the same offset in one component are where they are kept. With `component_frame`, from
/// `first`'s component's frame instead, `first`'s offset left in. `None` where it is shown as it
/// is kept.
pub(super) fn shown_from(doc: &Document, first: &ModelBody, body: &ModelBody, component_frame: bool) -> Result<Option<crate::Mat>> {
    if doc.occurrences.is_empty() && doc.body_offsets.is_empty() {
        return Ok(None);
    }
    let comp = doc.model_body_component(first);
    let frame = doc.component_transform(comp);
    let inv = crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {comp}'s frame cannot be inverted")))?;
    let shown = crate::eval::body_frame_in(doc, comp, &frame, &inv, &[], body);
    let m = if component_frame {
        shown
    } else {
        let own = crate::eval::body_frame_in(doc, comp, &frame, &inv, &[], first);
        let back = crate::mat_inverse(&own).ok_or_else(|| DocError::Invalid(format!("body `{}`'s offset cannot be inverted", first.name)))?;
        crate::mat_mul(&back, &shown)
    };
    Ok((!crate::is_identity(&m)).then_some(m))
}

/// Why a pick of curves built nothing when every one of them is construction geometry.
const CONSTRUCTION_ONLY: &str = "nothing was built: every picked curve is construction geometry, and a construction curve does not become a surface";

/// Why a boundary was not built when one of its sides is construction geometry. Dropping that
/// side would pair the ones that remain into a different patch, so the boundary is refused.
const CONSTRUCTION_BOUNDARY: &str = "nothing was built: a construction curve does not become a surface, so it cannot be a side of this boundary";

/// The curves a surface feature will build from. With `omit`, a planar construction curve is
/// left out. An unknown id and a 3D wire stay, so the chain builder still reports a missing
/// curve the way it does when construction curves are kept.
struct CurvePick {
    ids: Vec<String>,
    /// Every named curve exists on the sketch and is construction geometry.
    all_construction: bool,
}

fn curve_pick(ss: &SolvedSketch, ids: &[String], omit: bool) -> CurvePick {
    if !omit {
        return CurvePick { ids: ids.to_vec(), all_construction: false };
    }
    let mut kept = Vec::new();
    let mut construction = 0;
    let mut other = 0;
    for id in ids {
        match ss.sketch.curve_index(id) {
            Some(ci) if ss.sketch.curves.get(ci).is_some_and(|curve| curve.construction) => construction += 1,
            _ => {
                other += 1;
                kept.push(id.clone());
            }
        }
    }
    CurvePick { ids: kept, all_construction: construction > 0 && other == 0 }
}

fn no_surface_curves(pick: &CurvePick) -> DocError {
    if pick.all_construction { DocError::Invalid(CONSTRUCTION_ONLY.into()) } else { DocError::Invalid("pick the profiles or curves".into()) }
}

/// The curves of one loft section after construction curves are left out. A section that names
/// only those has nothing to loft.
fn section_curve_ids(ss: &SolvedSketch, curves: &[String], omit: bool) -> Result<Vec<String>> {
    let pick = curve_pick(ss, curves, omit);
    if pick.all_construction {
        return Err(DocError::Invalid(CONSTRUCTION_ONLY.into()));
    }
    Ok(pick.ids)
}

/// The curves and orders of a boundary loop. Construction curves are not sides of a new
/// boundary: a loop of only those says so, and a loop that mixes them in is refused rather than
/// rebuilt from the sides that remain.
fn boundary_curves<'a>(
    ss: &SolvedSketch,
    curves: &'a [String],
    orders: &'a [kernel::Continuity],
    omit: bool,
) -> Result<(&'a [String], &'a [kernel::Continuity])> {
    if !omit {
        return Ok((curves, orders));
    }
    let pick = curve_pick(ss, curves, true);
    if pick.all_construction {
        return Err(DocError::Invalid(CONSTRUCTION_ONLY.into()));
    }
    if pick.ids.len() != curves.len() {
        return Err(DocError::Invalid(CONSTRUCTION_BOUNDARY.into()));
    }
    Ok((curves, orders))
}

/// A network whose construction curves are left out. A point or a body's edges is ordinary
/// geometry. An unknown sketch id stays, so the builder still reports a missing curve when no
/// construction curve was involved. A network of only construction curves says why nothing was
/// built. One that mixes them with anything else is refused: dropping a curve would build a
/// different patch.
fn refuse_construction_network(doc: &Document, st: &ModelState, lists: &[&[crate::NetworkCurve]]) -> Result<()> {
    let mut construction = 0usize;
    let mut other = 0usize;
    for curve in lists.iter().copied().flatten() {
        if curve.point.is_some() || curve.body.is_some() || !curve.edges.is_empty() {
            other += 1;
            continue;
        }
        let Some(sketch) = curve.sketch else {
            other += curve.curves.len().max(1);
            continue;
        };
        let Ok(ss) = super::require_sketch(doc, st, sketch.0, "sketch") else {
            other += curve.curves.len().max(1);
            continue;
        };
        if curve.curves.is_empty() {
            other += 1;
            continue;
        }
        for id in &curve.curves {
            match ss.sketch.curve_index(id) {
                Some(ci) if ss.sketch.curves.get(ci).is_some_and(|drawn| drawn.construction) => construction += 1,
                _ => other += 1,
            }
        }
    }
    if construction > 0 && other == 0 {
        return Err(DocError::Invalid(CONSTRUCTION_ONLY.into()));
    }
    if construction > 0 {
        return Err(DocError::Invalid(CONSTRUCTION_BOUNDARY.into()));
    }
    Ok(())
}

/// What a surface builder sweeps: the boundary loops of the picked profiles, then the picked
/// curves chained end to end. With `omit_construction`, a construction curve is left out.
fn sheet_chains(ss: &SolvedSketch, profiles: Option<&ProfileSel>, curves: &[String], omit_construction: bool) -> Result<Vec<Vec<Seg2>>> {
    let pick = curve_pick(ss, curves, omit_construction);
    let mut chains: Vec<Vec<Seg2>> = Vec::new();
    if let Some(sel) = profiles {
        let regions = select_profiles(ss, sel).map_err(|e| if curves.is_empty() { or_open_curves(ss, e) } else { e })?;
        for r in solidcraft_sketch::merge_regions(&regions) {
            chains.extend(std::iter::once(r.outer).chain(r.holes).map(|lp| lp.segs));
        }
    }
    chains.extend(curve_chains(ss, &pick.ids)?);
    if chains.is_empty() {
        return Err(no_surface_curves(&pick));
    }
    Ok(chains)
}

/// The refusal `e` of a sketch whose profiles a surface builder was to take. Where the sketch has
/// open curves and no profile, it goes on to say that a surface can be built from those curves:
/// they are taken only when they are picked.
fn or_open_curves(ss: &SolvedSketch, e: DocError) -> DocError {
    match e {
        DocError::Invalid(why) if ss.profiles.is_empty() && !ss.ends.open.is_empty() => {
            DocError::Invalid(format!("{why}; to build the surface from the sketch's open curves, list their ids in `curves`"))
        }
        e => e,
    }
}

/// What a tapered surface extrude sweeps: the picked profiles, then each chain of the picked
/// curves as a profile of its own. A chain that does not close is refused: its wall would have no
/// inside to lean from.
fn tapered_sheet_regions(ss: &SolvedSketch, profiles: Option<&ProfileSel>, curves: &[String], omit_construction: bool) -> Result<Vec<Region2>> {
    let pick = curve_pick(ss, curves, omit_construction);
    let mut regions: Vec<Region2> = Vec::new();
    if let Some(sel) = profiles {
        regions.extend(solidcraft_sketch::merge_regions(&select_profiles(ss, sel)?));
    }
    for chain in curve_chains(ss, &pick.ids)? {
        if !chain.first().zip(chain.last()).is_some_and(|(first, last)| chain_ends_meet(first.start(), last.end())) {
            return Err(DocError::Invalid(
                "a taper needs a closed profile: the picked curves do not close into a loop (extrude them without a taper, or close them)".into(),
            ));
        }
        regions.push(Region2 { outer: cad_values::Loop2 { segs: chain }, holes: Vec::new() });
    }
    if regions.is_empty() {
        return Err(no_surface_curves(&pick));
    }
    Ok(regions)
}

/// Whether two ends of sketch curves are one point, as [`curve_chains`] joins them.
fn chain_ends_meet(p: Vec2, q: Vec2) -> bool {
    p.dist(q) <= 1e-6
}

/// Most sketch curves one feature chains.
const MAX_CHAIN_CURVES: usize = 1000;
/// Stations a blend samples each of its two boundaries at: enough that the boundary it fits is
/// within a small part of a thousandth of the chain's length of the edges it was built on. A
/// surface loft blended through them (where it has no exact construction yet, and where a design
/// keeps the result it was saved with) rounds a section's corners and runs past it between
/// stations, and a section with more corners than stations loses detail.
const BLEND_STATIONS: usize = 41;

/// All of a chain, as the shares of its length a part lies between.
const WHOLE: [f64; 2] = [0.0, 1.0];

/// The sketch curves `ids` (free-form ones exactly where they can be) grouped into chains of segments that meet end to end, each oriented
/// to run one way. Curves are joined greedily at their free ends: where three meet, one of them
/// starts a chain of its own.
pub(super) fn curve_chains(ss: &SolvedSketch, ids: &[String]) -> Result<Vec<Vec<Seg2>>> {
    if ids.len() > MAX_CHAIN_CURVES {
        return Err(DocError::Invalid(format!("at most {MAX_CHAIN_CURVES} curves")));
    }
    let mut pieces: std::collections::VecDeque<Vec<Seg2>> = ids
        .iter()
        .map(|id| {
            let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("curve `{id}`")))?;
            Ok(ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci)))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect();
    let reversed = |p: Vec<Seg2>| -> Vec<Seg2> { p.iter().rev().map(Seg2::reversed).collect() };
    let near = chain_ends_meet;
    let mut chains = Vec::new();
    while let Some(mut chain) = pieces.pop_front() {
        while let (Some(head), Some(tail)) = (chain.first().map(Seg2::start), chain.last().map(Seg2::end)) {
            if near(head, tail) {
                break;
            }
            let ends = |p: &Vec<Seg2>| p.first().map(Seg2::start).zip(p.last().map(Seg2::end));
            let Some(i) = pieces.iter().position(|p| ends(p).is_some_and(|(s, e)| near(s, tail) || near(e, tail) || near(s, head) || near(e, head)))
            else {
                break;
            };
            let Some(p) = pieces.remove(i) else { break };
            let Some((s, e)) = ends(&p) else { continue };
            if near(s, tail) {
                chain.extend(p);
            } else if near(e, tail) {
                chain.extend(reversed(p));
            } else if near(e, head) {
                chain = p.into_iter().chain(chain).collect();
            } else {
                chain = reversed(p).into_iter().chain(chain).collect();
            }
        }
        chains.push(chain);
    }
    Ok(chains)
}

/// Whether a loft section names a curve of a 3D sketch (a wire), not only planar curves.
pub(super) fn section_in_space(st: &ModelState, sec: &SheetSection) -> bool {
    sec.body.is_none() && st.sketch(sec.sketch.0).is_some_and(|ss| sec.curves.iter().any(|id| ss.sketch.wire_index(id).is_some()))
}

pub(super) fn loft_section_sketch<'a>(doc: &Document, st: &'a ModelState, sec: &SheetSection) -> Result<&'a SolvedSketch> {
    super::require_sketch(doc, st, sec.sketch.0, "sketch")
}

fn loft_section_chain_error() -> DocError {
    DocError::Invalid("its curves do not form one chain: pick one profile, or curves that meet end to end".into())
}

/// The refusal `e` of a surface loft's section, saying which one it is: `i`, its place in the
/// list from 0, shown from 1, and its sketch `ss`.
pub(super) fn in_loft_section(e: DocError, i: usize, ss: &SolvedSketch) -> DocError {
    match e {
        DocError::Invalid(why) => DocError::Invalid(format!("loft section {} (sketch `{}`): {why}", i.saturating_add(1), ss.name)),
        e => e,
    }
}

/// Which pieces of a section's chain come from the same drawn sketch curve as the piece before
/// them (piece 0 of a closed chain as the last): the free-form curve (spline, ellipse, conic)
/// each is a piece of, as Extrude finds it for a whole side. A piece two curves share, or a line
/// or an arc, joins nothing.
pub(crate) fn section_joins(ss: &SolvedSketch, chain: &[Seg2]) -> Vec<bool> {
    let curves = crate::config::ExactSketchCurves::new(ss);
    let ids: Vec<Option<String>> = chain.iter().map(|s| curves.find_free_form(s)).collect();
    let n = ids.len();
    (0..n)
        .map(|i| {
            let before = if i == 0 { n.checked_sub(1) } else { Some(i - 1) };
            match (before.and_then(|j| ids.get(j)), ids.get(i)) {
                (Some(Some(a)), Some(Some(b))) => a == b && n > 1,
                _ => false,
            }
        })
        .collect()
}

/// The profiles a planar section takes: with neither profiles nor curves named, every one.
fn section_profiles(sec: &SheetSection) -> Option<&ProfileSel> {
    match (&sec.profiles, sec.curves.is_empty()) {
        (None, true) => Some(&ProfileSel::All),
        (p, _) => p.as_ref(),
    }
}

/// Which pieces of a planar section's `chain` are the chord after the piece before on one drawn
/// curve (piece 0 of a closed chain: after the last): one its sketch `ss` gives no exact pieces of
/// ([`solidcraft_sketch::Sketch::exact_segs`]), only the lines between points on it. Those lines
/// turn at their joints where the curve does not. Only the curves section `sec` takes count: a line
/// drawn over a chord of another curve is a line.
fn section_chords(ss: &SolvedSketch, sec: &SheetSection, chain: &[Seg2], omit_construction: bool) -> Result<Vec<bool>> {
    let sketch = &ss.sketch;
    let mut taken: std::collections::HashSet<String> = curve_pick(ss, &sec.curves, omit_construction).ids.into_iter().collect();
    if let Some(sel) = section_profiles(sec) {
        taken.extend(super::selected_profiles(ss, sel)?.iter().flat_map(|p| p.outer_curves.iter().cloned()));
    }
    // Each chord's ends, one way round, to its curve and its place along it.
    let key = |a: Vec2, b: Vec2| [a.x, a.y, b.x, b.y].map(f64::to_bits);
    let mut drawn = std::collections::HashMap::new();
    for (ci, curve) in sketch.curves.iter().enumerate() {
        if !taken.contains(&curve.id) || !curve.kind.is_freeform() || sketch.exact_segs(ci).is_some() {
            continue;
        }
        for (i, s) in sketch.segs(ci).iter().enumerate() {
            drawn.insert(key(s.start(), s.end()), (ci, i));
        }
    }
    if drawn.is_empty() {
        return Ok(Vec::new());
    }
    let place = |s: &Seg2| match s {
        Seg2::Line { a, b } => drawn.get(&key(*a, *b)).or_else(|| drawn.get(&key(*b, *a))).copied(),
        _ => None,
    };
    let places: Vec<Option<(usize, usize)>> = chain.iter().map(place).collect();
    let before = places.iter().cycle().skip(places.len().saturating_sub(1));
    // The two ends of a drawn curve are not next to each other on it: where it closes it may turn.
    Ok(places
        .iter()
        .zip(before)
        .map(|(here, before)| matches!((before, here), (Some((a, i)), Some((b, j))) if a == b && i.abs_diff(*j) == 1))
        .collect())
}

/// A planar section before any sampling, in the consuming loft's component frame.
fn planar_loft_section(
    doc: &Document,
    raw: &SolvedSketch,
    f: &Feature,
    sec: &SheetSection,
    omit_construction: bool,
) -> Result<(SolvedSketch, Vec<Seg2>)> {
    planar_loft_section_in(doc, raw, f.component, sec, omit_construction)
}

/// [`planar_loft_section`] for a loft in `component`.
pub(super) fn planar_loft_section_in(
    doc: &Document,
    raw: &SolvedSketch,
    component: u64,
    sec: &SheetSection,
    omit_construction: bool,
) -> Result<(SolvedSketch, Vec<Seg2>)> {
    let ss = sketch_in_feature_frame(doc, raw, component)?;
    let profiles = section_profiles(sec);
    let mut chains = sheet_chains(&ss, profiles, &sec.curves, omit_construction)?.into_iter();
    let (Some(chain), None) = (chains.next(), chains.next()) else {
        // One profile and nothing else is more than one chain only by its holes.
        if let (Some(sel), true) = (profiles, sec.curves.is_empty())
            && solidcraft_sketch::merge_regions(&select_profiles(&ss, sel)?).len() == 1
        {
            return Err(DocError::Invalid(
                "its profile has a hole: pick a profile without a hole, or use Loft, which makes a solid and takes profiles with holes".into(),
            ));
        }
        return Err(loft_section_chain_error());
    };
    Ok((ss, chain))
}

/// A guided blend is a curve network, with the original guide curves crossing the
/// sections. The network fitter samples the G1/G2 derivative residuals within each span.
/// The whole-edge position bound does not certify tangent or curvature error between samples.
fn guided_continuity_loft(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    sections: &[SheetSection],
    continuity: [kernel::Continuity; 2],
    crown: [f64; 2],
    rails: &[crate::SweepRail],
    alignment: (bool, Option<[bool; 2]>),
    omit_construction: bool,
) -> Result<(kernel::Body, Vec<kernel::BoundaryNote>)> {
    let (resolved, path) = guided_loft_inputs(doc, st, f, sections, continuity, crown, rails, alignment, omit_construction)?;
    let guide = kernel::BoundaryCurve {
        label: "Guide".into(),
        source: kernel::CurveSource::ExactPath(&path),
        continuity: kernel::Continuity::G0,
        strength: 1.0,
    };
    Ok(kernel::boundary_surface_noted(&network_curves(&resolved), &[guide])?)
}

/// Display points of the exact adapted rail, resolved from the state before the loft.
pub fn adapted_loft_guide(doc: &Document, st: &ModelState, f: &Feature) -> Result<Option<Vec<Vec3>>> {
    let FeatureKind::SurfaceLoft { sections, continuity, crown, rails, adapt_guide, guide_alignment, omit_construction, .. } = &f.kind else {
        return Ok(None);
    };
    if !guide_alignment.map_or(*adapt_guide, |ends| ends.contains(&true)) {
        return Ok(None);
    }
    let (_, path) = guided_loft_inputs(doc, st, f, sections, *continuity, *crown, rails, (*adapt_guide, *guide_alignment), *omit_construction)?;
    Ok(Some(kernel::point_path_points(&path)))
}

/// Edge picks are in the loft's frame. Place the bodies once for all sections,
/// leaving sketch-only lofts free of unrelated component transformations.
fn loft_section_bodies<'a>(doc: &Document, st: &'a ModelState, f: &Feature, sections: &[SheetSection]) -> Result<std::borrow::Cow<'a, ModelState>> {
    if sections.iter().any(|section| section.body.is_some()) {
        crate::eval::state_in_frame(doc, st, f.component)
    } else {
        Ok(std::borrow::Cow::Borrowed(st))
    }
}

fn guided_loft_inputs(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    sections: &[SheetSection],
    continuity: [kernel::Continuity; 2],
    crown: [f64; 2],
    rails: &[crate::SweepRail],
    alignment: (bool, Option<[bool; 2]>),
    omit_construction: bool,
) -> Result<(Vec<Resolved>, kernel::PointPath)> {
    use kernel::Continuity::{G0, G1, G2};
    let shown = loft_section_bodies(doc, st, f, sections)?;
    let mut resolved = Vec::with_capacity(sections.len());
    for (index, section) in sections.iter().enumerate() {
        let label = format!("Section {}", index + 1);
        let order = if index == 0 {
            continuity[0]
        } else if index + 1 == sections.len() {
            continuity[1]
        } else {
            G0
        };
        if !matches!(order, G0 | G1 | G2) {
            return Err(DocError::Invalid(format!("{label}: guided surface lofts support G0, G1 and G2")));
        }
        let source = if let Some(name) = section.body.as_deref() {
            let b = shown.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
            NetSource::Edges(b.body.clone(), crate::plain(&section.edges))
        } else {
            if order != G0 {
                return Err(DocError::Invalid(format!("{label}: G1 and G2 need an open edge of a surface")));
            }
            let raw = loft_section_sketch(doc, st, section)?;
            if section_in_space(st, section) {
                if section.profiles.is_some() {
                    return Err(in_loft_section(loft_section_chain_error(), index, raw));
                }
                let mapped = path_in_frame(doc, raw, f.component)?;
                let ids = section_curve_ids(raw, &section.curves, omit_construction).map_err(|e| in_loft_section(e, index, raw))?;
                let path = path_points(&curves_in(mapped.as_ref(), &ids), Vec3::new(f64::NAN, f64::NAN, f64::NAN))
                    .and_then(|path| path.ok_or_else(loft_section_chain_error))
                    .map_err(|e| in_loft_section(e, index, raw))?;
                NetSource::Path(path)
            } else {
                let (ss, chain) = planar_loft_section(doc, raw, f, section, omit_construction).map_err(|e| in_loft_section(e, index, raw))?;
                NetSource::Sketch(ss.plane, chain)
            }
        };
        // The network scales its first derivative by strength and its normal second
        // derivative by strength squared, preserving the selected continuity.
        let strength = match order {
            G0 => 1.0,
            _ if index == 0 => 1.0 + crown[0],
            _ => 1.0 + crown[1],
        };
        if !strength.is_finite() || !(kernel::MIN_TANGENT_STRENGTH - f64::EPSILON..=kernel::MAX_TANGENT_STRENGTH).contains(&strength) {
            return Err(DocError::Invalid(format!("{label}: guided loft bulge must be between -0.9 and 2")));
        }
        let strength = strength.max(kernel::MIN_TANGENT_STRENGTH);
        resolved.push((label, source, order, strength));
    }
    // Multiple crossing curves bound a network and can trim the section ends. The loft
    // must keep each section whole.
    let [rail] = rails else {
        return Err(DocError::Invalid("a G1/G2 surface loft supports one guide rail".into()));
    };
    let curves = &super::rail_curves(doc, st, rail, f.component)?;
    let start = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
    let path = match path_points(curves, start)? {
        Some(path) => path,
        None => kernel::PointPath { pieces: vec![kernel::PointPiece::Spans(super::path_segments_at(curves, start, None)?)] },
    };
    let path = match alignment {
        (_, Some(ends)) if ends.contains(&true) => kernel::align_boundary_guide(&path, &network_curves(&resolved), ends)?,
        (true, None) => kernel::adapt_boundary_guide(&path, &network_curves(&resolved))?,
        _ => path,
    };
    Ok((resolved, path))
}

/// Whether sections `a` and `b` of a surface loft in `component` are one: picked in the same
/// words, or picks of one sketch that come to the same chain there, as the loft reads them. Each
/// comes with its own loft's `omit_construction`: the same words are another chain where one loft
/// leaves a construction curve out and the other builds it.
pub(super) fn same_sheet_section(
    doc: &Document,
    st: &ModelState,
    component: u64,
    (a, omit_a): (&SheetSection, bool),
    (b, omit_b): (&SheetSection, bool),
) -> bool {
    // (a body's edges are never construction)
    if a == b && (omit_a == omit_b || a.body.is_some()) {
        return true;
    }
    if a.sketch != b.sketch || a.body.is_some() || b.body.is_some() {
        return false;
    }
    match (section_in_space(st, a), section_in_space(st, b)) {
        (true, true) => {
            let path = |sec: &SheetSection, omit| {
                let curves = section_curve_ids(loft_section_sketch(doc, st, sec).ok()?, &sec.curves, omit).ok()?;
                let built = SheetSection { curves, ..sec.clone() };
                space_section_path(doc, st, component, &built).ok().map(|(path, _)| path)
            };
            path(a, omit_a).is_some_and(|p| path(b, omit_b) == Some(p))
        }
        (false, false) => {
            let chain = |sec: &SheetSection, omit| {
                planar_loft_section_in(doc, loft_section_sketch(doc, st, sec).ok()?, component, sec, omit).ok().map(|(_, chain)| chain)
            };
            chain(a, omit_a).is_some_and(|c| chain(b, omit_b) == Some(c))
        }
        _ => false,
    }
}

/// The error of a Surface Loft with connectors through 3D sketch sections in the user's words. A
/// loft the kernel fails on is blended when it has no connectors ([`space_loft_blend_note`]), but
/// the blend takes none, so what failed and what to do is said here. Its refusals, which say so
/// themselves, and a stop are passed on.
fn space_connected_failure(e: kernel::KernelError) -> DocError {
    let refused = e.failed_words().is_none_or(|why| why.starts_with("not supported yet"));
    DocError::Kernel(if refused || matches!(e, kernel::KernelError::Stopped(_)) {
        e
    } else {
        e.failed_and("; the loft through the sections' own curves failed, and connectors need it: move or remove a connector, or redraw the sections so that their curves meet exactly")
    })
}

/// A Surface Loft along a centerline (#7754): the walls of the solid loft through `sections`
/// along the centerline `line` (as [`FeatureKind::Loft`]'s centerline builds it, #20229), without
/// its two ends, each wall named as a loft's. The sections are closed planar sketch chains and
/// both ends `g0`; anything else is refused, saying which (a centerline is new to a surface loft,
/// so no design main builds is refused). `homogeneous_spacing` as
/// [`kernel::LoftShape::homogeneous_spacing`].
#[allow(clippy::too_many_arguments)]
fn surface_loft_along_centerline(
    doc: &Document,
    st: &mut ModelState,
    f: &Feature,
    sections: &[SheetSection],
    line: &crate::SweepRail,
    planar: bool,
    rails: &[crate::SweepRail],
    continuity: [kernel::Continuity; 2],
    stays_surface: bool,
    homogeneous_spacing: bool,
    omit_construction: bool,
) -> Result<()> {
    if !planar {
        return Err(DocError::Invalid("not supported yet: a centerline on a surface loft through 3D sketch curves or a body's edges".into()));
    }
    if !rails.is_empty() {
        return Err(DocError::Invalid("not supported yet: a surface loft with both a centerline and guide rails".into()));
    }
    if continuity != [kernel::Continuity::G0; 2] {
        return Err(DocError::Invalid("not supported yet: a surface loft along a centerline whose ends are above g0".into()));
    }
    let mut sketches = Vec::with_capacity(sections.len());
    let mut outlines: Vec<(Plane, cad_values::Loop2)> = Vec::with_capacity(sections.len());
    for sec in sections {
        let (ss, chain) = planar_loft_section(doc, loft_section_sketch(doc, st, sec)?, f, sec, omit_construction)?;
        if !kernel::loft_section_closed(&chain) {
            return Err(DocError::Invalid("not supported yet: an open section in a surface loft along a centerline".into()));
        }
        outlines.push((ss.plane, cad_values::Loop2 { segs: chain }));
        sketches.push(ss);
    }
    // The centerline runs from its end nearest the first section, as a solid loft's does.
    let start = outlines.first().map(|(p, lp)| p.to_world(lp.centroid())).unwrap_or_default();
    // A 3D sketch's curves as they are, not the polyline through their points (a centerline is
    // new to a surface loft, so no design main builds changes).
    let path = super::centerline_segments(doc, st, line, f.component, start, super::SpaceCurves::Exact)?;
    let body = kernel::loft_sheet_along_centerline(&outlines, &path, homogeneous_spacing)?;
    let traced = crate::lineage::SectionRoles {
        sections: sketches.iter().zip(&outlines).map(|(s, (_, lp))| (crate::lineage::SectionCurves::Sketch(s), vec![lp])).collect(),
    }
    .tool(body);
    push_sheet(st, f, traced);
    stays_a_surface(st, stays_surface);
    Ok(())
}

/// Whether `e` is work that was stopped (a cancel, out of fuel) rather than an answer about the
/// input: it is passed on, never tried another way.
pub(super) fn stopped(e: &DocError) -> bool {
    matches!(e, DocError::Kernel(kernel::KernelError::Stopped(_)))
        || kernel::stop_token().is_some_and(|token| token.is_cancelled())
        || kernel::watch::cancelled()
        || crate::progress::cancelled()
}

/// Whether `e` is no answer about the input: work that was [`stopped`], or a failure inside the
/// kernel (a defect, never a refusal to try another way after).
fn halted(e: &DocError) -> bool {
    stopped(e) || matches!(e, DocError::Kernel(kernel::KernelError::Internal(_)))
}

/// Why a Surface Loft through 3D sketch sections without guide rails is blended after all, as
/// its warning says it, from the error `e` of the loft through the sections' own curves (#32055).
/// Main blended every such loft, so any refusal of the exact loft falls back to the blend; work
/// that was stopped (a cancel, out of fuel) is no answer about the sections and is passed on.
fn space_loft_blend_note(e: DocError) -> Result<String> {
    match e {
        e if stopped(&e) => Err(e),
        // Past its size limits: a section of more than 4096 pieces, or more curves in all than
        // the skin takes.
        DocError::Kernel(kernel::KernelError::TooLarge(why)) => Ok(format!("the sections are too large to loft through their own curves ({why})")),
        // A strip with no area (a section moved along its own straight piece).
        DocError::Kernel(kernel::KernelError::DegenerateStrip { section, curve, column }) => {
            // A skin through three or more sections passes through the whole column.
            let which = if column {
                format!("curve {} of every section", curve.saturating_add(1))
            } else {
                format!("curve {} of sections {} and {}", curve.saturating_add(1), section.saturating_add(1), section.saturating_add(2))
            };
            Ok(format!("{which} lies on one straight line, so the loft through the sections' own curves would have a strip with no area"))
        }
        e => Ok(format!("the loft through the sections' own curves failed ({e})")),
    }
}

/// Whether surface loft `loft` faces its walls the other way now than when it was blended through
/// sampled points and numbered its one wall (#22855). [`loft_blend`] runs from section to section along
/// u and along each section's curves along v, so its wall faced the way to the next section crossed
/// with the first section's direction, whatever `faced` says. A loft built from the sections' own
/// curves faces as `faced` has it: that direction crossed with the first sketch's normal, or out of
/// closed sections. A later step that turns a wall over turned the old one too, so it changes nothing
/// here. `None` where that can't be told: another feature, a loft saved before `faced` (it may have had
/// walls of the older plain loft), one along a centerline, sections from edges or 3D sketches (the
/// blend could turn those), a second section that isn't all on one side of the first one's plane, or
/// a loft whose wall may not leave the section it is faced at towards the next one ([`leaves_ahead`]).
pub(crate) fn blended_loft_wall_turned(doc: &Document, st: &ModelState, component: u64, loft: u64) -> Option<bool> {
    let FeatureKind::SurfaceLoft { sections, faced: true, centerline: None, omit_construction, continuity, crown, .. } = &doc.feature(loft)?.kind
    else {
        return None;
    };
    if sections.iter().any(|sec| sec.body.is_some() || section_in_space(st, sec)) {
        return None;
    }
    let chain = |sec: &SheetSection| planar_loft_section_in(doc, loft_section_sketch(doc, st, sec).ok()?, component, sec, *omit_construction).ok();
    let sections = sections.iter().map(chain).collect::<Option<Vec<_>>>()?;
    let [(first, start), (next, end), ..] = sections.as_slice() else { return None };
    let points =
        |ss: &SolvedSketch, chain: &[Seg2]| -> Vec<Vec3> { chain.iter().flat_map(|seg| seg.polyline(1e-2)).map(|p| ss.plane.to_world(p)).collect() };
    let (from, to) = (points(first, start), points(next, end));
    let ahead = cad_geom::facing::all_ahead(&first.plane, &to, 1e-6)?;
    if !leaves_ahead([&first.plane, &next.plane], [&from, &to], sections.len(), *continuity, *crown) {
        return None;
    }
    let closed = sections.iter().all(|(_, chain)| kernel::loft_section_closed(chain));
    let backwards = closed && cad_values::Loop2 { segs: start.clone() }.signed_area() < 0.0;
    Some(ahead != backwards)
}

/// Whether the wall of a loft surely leaves its first and its last section towards the section next to
/// it, whichever of the two it is faced at. An end above g0 does, square to its plane, and so do the
/// straight ways between two sections with both ends at g0. An end at g0 across from one of order `n`
/// and weight `w` leaves with `(n + 1) D - n w |D| N` for the way `D` to the joined point and the
/// normal `N` towards it: on a flat, wide loft that starts off backwards. Past two sections it runs as
/// the skin bends, which isn't told here.
fn leaves_ahead(planes: [&Plane; 2], points: [&[Vec3]; 2], sections: usize, continuity: [kernel::Continuity; 2], crown: [f64; 2]) -> bool {
    let [a, b] = continuity.map(kernel::Continuity::order);
    let (order, weight) = match (a, b) {
        (0, 0) => return sections == 2,
        (0, n) => (n as f64, 1.0 + crown[1]),
        (n, 0) => (n as f64, 1.0 + crown[0]),
        _ => return true,
    };
    let share = order * weight / (order + 1.0);
    let ([pa, pb], [from, to]) = (planes, points);
    sections == 2 && cad_geom::facing::runs_off(pa, from, to, share) && cad_geom::facing::runs_off(pb, to, from, share)
}

/// A multi-section blend: every section as frames, a body's end held past G0 read off the face its
/// edge chain bounds, and the first and last leaving with `continuity` where the caller asks for it.
fn loft_blend(
    st: &mut ModelState,
    f: &Feature,
    sections: &[SheetSection],
    continuity: [kernel::Continuity; 2],
    crown: [f64; 2],
    doc: &Document,
    omit_construction: bool,
) -> Result<()> {
    /// One section: a chain of sketch curves (in its plane, or of a 3D sketch) as its points in
    /// space, or a body's edge chain.
    enum Piece {
        Points(Vec<cad_values::Vec3>),
        Body(Box<kernel::Body>, Vec<cad_values::Vec3>),
    }
    let mut pieces = Vec::with_capacity(sections.len());
    let mut centres = Vec::with_capacity(sections.len());
    for (i, sec) in sections.iter().enumerate() {
        if let Some(name) = sec.body.as_deref() {
            if sec.edges.is_empty() {
                return Err(DocError::Invalid("a loft section picked from a body needs a chain of its edges".into()));
            }
            let n = sec.edges.len() as f64;
            centres.push(sec.edges.iter().fold(cad_values::Vec3::ZERO, |a, p| a + **p) * (1.0 / n));
            // The edges are taken where their body is shown, as a sweep's path edges are: the
            // model as seen from this feature's component (a body is kept in its own frame).
            let shown = crate::eval::state_in_frame(doc, st, f.component)?;
            let b = shown.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?.body.clone();
            pieces.push(Piece::Body(Box::new(b), crate::plain(&sec.edges)));
            continue;
        }
        let raw = loft_section_sketch(doc, st, sec)?;
        let pts: Vec<Vec3> = if section_in_space(st, sec) {
            // 3D sketch curves are followed through their points, as a boundary surface's u and v
            // curves are.
            if sec.profiles.is_some() {
                return Err(in_loft_section(loft_section_chain_error(), i, raw));
            }
            let mapped = path_in_frame(doc, raw, f.component)?;
            let ids = section_curve_ids(raw, &sec.curves, omit_construction).map_err(|e| in_loft_section(e, i, raw))?;
            let path = path_points(&curves_in(mapped.as_ref(), &ids), Vec3::new(f64::NAN, f64::NAN, f64::NAN))
                .and_then(|path| path.ok_or_else(loft_section_chain_error))
                .map_err(|e| in_loft_section(e, i, raw))?;
            kernel::point_path_points(&path)
        } else {
            let (ss, chain) = planar_loft_section(doc, raw, f, sec, omit_construction).map_err(|e| in_loft_section(e, i, raw))?;
            chain.iter().flat_map(|s| s.polyline(1e-2)).map(|p| ss.plane.to_world(p)).collect()
        };
        centres.push(pts.iter().fold(cad_values::Vec3::ZERO, |a, p| a + *p) * (1.0 / pts.len().max(1) as f64));
        pieces.push(Piece::Points(pts));
    }
    // Each section leaves towards the one after it; the last one leaves back into the blend.
    let stations = BLEND_STATIONS;
    let last = pieces.len().saturating_sub(1);
    // Only an end held past G0 leaves through a body's face; the others are held by position alone.
    let held = |i: usize| {
        let end = if i == 0 { continuity.first() } else { continuity.last().filter(|_| i == last) };
        end.is_some_and(|g| *g != kernel::Continuity::G0)
    };
    // The frames of section `i` on each of the parts of it, a part running between two shares of
    // its length.
    let section = |i: usize, centres: &[Vec3], through_face: bool, parts: &[[f64; 2]]| -> Result<Vec<Vec<kernel::Frame>>> {
        let (from, to) = if i < last { (i, i + 1) } else { (last, last.saturating_sub(1)) };
        let leave = match (centres.get(from), centres.get(to)) {
            (Some(a), Some(b)) => *b - *a,
            _ => cad_values::Vec3::ZERO,
        };
        Ok(match pieces.get(i) {
            Some(Piece::Body(b, edges)) if through_face => kernel::loft_blend::section_frames_in_parts(b, edges, leave, stations, parts)?,
            Some(Piece::Body(b, edges)) => kernel::loft_blend::section_positions_in_parts(b, edges, leave, stations, parts)?,
            Some(Piece::Points(pts)) => parts.iter().map(|part| point_frames(pts, leave, stations, *part)).collect::<Result<_>>()?,
            None => Vec::new(),
        })
    };
    // Where the chain of an end held past G0 passes from one of its body's faces to the next: the
    // loft is made in strips there, one along each face (#41717).
    let breaks = |i: usize| -> Result<Vec<f64>> {
        match pieces.get(i) {
            Some(Piece::Body(b, edges)) if held(i) => Ok(kernel::loft_blend::face_breaks(b, edges)?),
            _ => Ok(Vec::new()),
        }
    };
    let (first_breaks, last_breaks) = (breaks(0)?, breaks(last)?);
    let in_strips = !(first_breaks.is_empty() && last_breaks.is_empty());
    let mut frames: Vec<Vec<kernel::Frame>> =
        (0..pieces.len()).map(|i| Ok(section(i, &centres, held(i) && !in_strips, &[WHOLE])?.pop().unwrap_or_default())).collect::<Result<_>>()?;
    // A body's edge chain and a 3D sketch chain run the way their edges or curves are listed
    // and joined, not the way a planar section is drawn, so each open section is turned to run
    // the way the section before it does, as the plain loft turns its open sections. A closed
    // one would need its winding and seam matched, as the plain loft does: refused here in a
    // loft through 3D sketch curves (the exact loft takes them, both ends g0, #32025), and left
    // as it is otherwise.
    let end = |f: Option<&kernel::Frame>| f.map_or([f64::NAN; 3], |f| f.p.into());
    let ends: Vec<[[f64; 3]; 2]> = frames.iter().map(|s| [end(s.first()), end(s.last())]).collect();
    let turns = match solidcraft_kernel::sections::open_section_turns(&ends) {
        Ok(turns) => turns,
        Err(solidcraft_kernel::sections::TurnRefusal::Closed(_)) if !sections.iter().any(|s| section_in_space(st, s)) => Vec::new(),
        Err(solidcraft_kernel::sections::TurnRefusal::Closed(_)) => {
            return Err(DocError::Invalid("not supported yet: a closed section in a loft through 3D sketch curves".into()));
        }
        Err(e) => return Err(DocError::Invalid(e.to_string())),
    };
    let body = if in_strips {
        // The way from one section to the next, between the middles of their evenly spaced
        // stations: the middle of a section's picks or of a curve's points lies towards where there
        // are more of them, and a loft straight on from the faces would leave at a slant.
        let centres: Vec<Vec3> = frames.iter().map(|s| cad_geom::vector::mean_point(s.iter().map(|f| f.p.into())).into()).collect();
        let turned: Vec<bool> = (0..pieces.len()).map(|i| turns.get(i).copied().unwrap_or(false)).collect();
        let mut strips: Vec<Vec<Vec<kernel::Frame>>> = Vec::new();
        for (i, (parts, turn)) in kernel::loft_blend::strip_parts([&first_breaks, &last_breaks], &turned).iter().zip(&turned).enumerate() {
            for (j, mut part) in section(i, &centres, held(i), parts)?.into_iter().enumerate() {
                if *turn {
                    part.reverse();
                }
                match strips.get_mut(j) {
                    Some(strip) => strip.push(part),
                    None => strips.push(vec![part]),
                }
            }
        }
        kernel::loft_blend_strips(&strips, continuity, crown, stations)?
    } else {
        for (these, turn) in frames.iter_mut().zip(turns) {
            if turn {
                these.reverse();
            }
        }
        kernel::loft_blend(&frames, continuity, crown, stations)?
    };
    let name = new_name(st, f, 0);
    st.bodies.push(ModelBody::new(name, body, f.id));
    Ok(())
}

/// The surface through sections that all close, one of them at least a body's edges, and whether
/// one has a corner. `None` where a section is open: they are blended as they are drawn, and where
/// another section closes, `mixed` gets what to say of it.
///
/// # Errors
/// An open section beside a closed one where a section is drawn in a 3D sketch: `loft_blend` does
/// not take those together.
fn closed_edge_loft(
    st: &ModelState,
    f: &Feature,
    sections: &[SheetSection],
    continuity: [kernel::Continuity; 2],
    crown: [f64; 2],
    doc: &Document,
    omit_construction: bool,
    mixed: &mut Option<String>,
) -> Result<Option<(Body, bool)>> {
    /// A section read: a body with the points picked on its edges, or a sketch's curves with
    /// [`section_chords`] of a planar one.
    enum Read {
        Edges(Body, Vec<Vec3>),
        Curves(kernel::SpaceLoftSection, Vec<bool>),
    }
    // The edges are taken where their body is shown, as `loft_blend` takes them.
    let shown = crate::eval::state_in_frame(doc, st, f.component)?;
    let mut read = Vec::with_capacity(sections.len());
    let mut closed = Vec::with_capacity(sections.len());
    for (i, sec) in sections.iter().enumerate() {
        let Some(name) = sec.body.as_deref() else {
            let (section, _) = space_loft_section(doc, st, f, i, sec, omit_construction)?;
            let chords = match &section {
                kernel::SpaceLoftSection::Planar { segs, .. } => section_chords(loft_section_sketch(doc, st, sec)?, sec, segs, omit_construction)?,
                kernel::SpaceLoftSection::Space(_) | kernel::SpaceLoftSection::Edges { .. } => Vec::new(),
            };
            closed.push(kernel::space_loft_section_closed(&section));
            read.push(Read::Curves(section, chords));
            continue;
        };
        if sec.edges.is_empty() {
            return Err(DocError::Invalid("a loft section picked from a body needs a chain of its edges".into()));
        }
        let body = shown.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?.body.clone();
        let edges = crate::plain(&sec.edges);
        closed.push(kernel::loft_blend::section_closes(&body, &edges)?);
        read.push(Read::Edges(body, edges));
    }
    let Some(first_closed) = closed.iter().position(|c| *c) else { return Ok(None) };
    // A closed section makes it a loft of closed sections, so a run of curves that ends within a
    // joint's gap of its start is one too. Without one such a run is open, as it always was.
    for (closed, r) in closed.iter_mut().zip(&read) {
        if let Read::Curves(section, _) = r {
            *closed = *closed || kernel::space_loft_section_meets(section);
        }
    }
    // An open section has no place round a closed one to start at. `loft_blend` joins the pair
    // from where each is drawn, but not with a section of a 3D sketch: refused here, where the
    // sections can be named.
    if let Some(first_open) = closed.iter().position(|c| !*c) {
        let which = format!("section {} is open and section {} is closed", first_open.saturating_add(1), first_closed.saturating_add(1));
        if sections.iter().any(|s| section_in_space(st, s)) {
            return Err(DocError::Invalid(format!(
                "the loft sections must be all open or all closed: {which}. Close the open curve, or pick open curves for every section"
            )));
        }
        *mixed = Some(format!("{which}, so the surface does not go all the way round. Close the open curve to make it go all the way round"));
        return Ok(None);
    }
    let taken: Vec<kernel::ClosedLoftSection<'_, Body>> = read
        .iter()
        .map(|r| match r {
            Read::Edges(body, edges) => kernel::ClosedLoftSection::Edges { body, edges },
            Read::Curves(section, chords) => kernel::ClosedLoftSection::Curves { section, chords },
        })
        .collect();
    Ok(Some(kernel::closed_loft(&taken, continuity, crown, BLEND_STATIONS)?))
}

/// A loft's sections as the loft through 3D sketch curves takes them: a 3D sketch chain as its
/// path, a planar one as its chain in its sketch's plane, with which of its pieces come from the
/// drawn curve of the piece before (a 3D chain's are its path's own).
fn space_loft_sections(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    sections: &[SheetSection],
    omit_construction: bool,
) -> Result<(Vec<kernel::SpaceLoftSection>, Vec<Vec<bool>>)> {
    let shown = loft_section_bodies(doc, st, f, sections)?;
    let mut secs = Vec::with_capacity(sections.len());
    let mut joins = Vec::with_capacity(sections.len());
    for (i, sec) in sections.iter().enumerate() {
        if let Some(name) = sec.body.as_deref() {
            let body = shown.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
            secs.push(kernel::loft_edge_section(&body.body, &crate::plain(&sec.edges))?);
            joins.push(Vec::new());
            continue;
        }
        let (section, joined) = space_loft_section(doc, st, f, i, sec, omit_construction)?;
        secs.push(section);
        joins.push(joined);
    }
    Ok((secs, joins))
}

/// One section of [`space_loft_sections`], section `i` of its loft (from 0), a sketch's.
fn space_loft_section(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    i: usize,
    sec: &SheetSection,
    omit_construction: bool,
) -> Result<(kernel::SpaceLoftSection, Vec<bool>)> {
    let raw = loft_section_sketch(doc, st, sec)?;
    if !section_in_space(st, sec) {
        let (ss, chain) = planar_loft_section(doc, raw, f, sec, omit_construction).map_err(|e| in_loft_section(e, i, raw))?;
        let joins = section_joins(&ss, &chain);
        return Ok((kernel::SpaceLoftSection::Planar { plane: ss.plane, segs: chain }, joins));
    }
    if sec.profiles.is_some() {
        return Err(in_loft_section(loft_section_chain_error(), i, raw));
    }
    let mapped = path_in_frame(doc, raw, f.component)?;
    let ids = section_curve_ids(raw, &sec.curves, omit_construction).map_err(|e| in_loft_section(e, i, raw))?;
    let path = path_points(&curves_in(mapped.as_ref(), &ids), Vec3::new(f64::NAN, f64::NAN, f64::NAN))
        .and_then(|path| path.ok_or_else(loft_section_chain_error))
        .map_err(|e| in_loft_section(e, i, raw))?;
    Ok((kernel::SpaceLoftSection::Space(path), Vec::new()))
}

/// A loft section drawn in a 3D sketch as the loft through 3D sketch curves takes it, in the
/// frame of `component`: the path of its curves end to end, and for each piece of the path the
/// curve it is and whether the path runs against that curve's drawn direction (the one a
/// connector's point on it is stored in).
///
/// # Errors
/// A section that is not one chain of curves meeting end to end, or names a curve its sketch
/// does not have.
pub(super) fn space_section_path(
    doc: &Document,
    st: &ModelState,
    component: u64,
    sec: &SheetSection,
) -> Result<(kernel::PointPath, Vec<(String, bool)>)> {
    if sec.profiles.is_some() {
        return Err(loft_section_chain_error());
    }
    let raw = loft_section_sketch(doc, st, sec)?;
    let mapped = path_in_frame(doc, raw, component)?;
    let nowhere = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
    let (path, from) = super::path_points_from(&curves_in(mapped.as_ref(), &sec.curves), nowhere)?.ok_or_else(loft_section_chain_error)?;
    let curves = from.into_iter().filter_map(|(c, reversed)| Some((sec.curves.get(c)?.clone(), reversed))).collect();
    Ok((path, curves))
}

/// Each of a surface loft's `connectors` as a point on every section (#34055), in space and as the
/// piece of the section it is on and the fraction of that piece (#36244), for
/// [`kernel::loft_sheet_space_connected`]: on a section drawn in a 3D sketch, the point of its
/// curve at the fraction `at` of that curve's parameter, in the curve's drawn direction (each
/// span of the curve an equal share, as on a planar curve of several pieces); on a sketch curve
/// drawn on its plane, whether the rest of its section is or not, as a planar loft places it.
///
/// # Errors
/// A connector without one point a section or a point outside 0 to 1;
/// [`DocError::LoftConnectorLost`] for a point whose curve the section no longer has.
fn space_connector_points(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    sections: &[SheetSection],
    connectors: &[crate::LoftConnector],
    omit_construction: bool,
) -> Result<Vec<Vec<kernel::SpaceLoftPoint>>> {
    let mut out = Vec::with_capacity(connectors.len());
    for (c, connector) in connectors.iter().enumerate() {
        if connector.points.len() != sections.len() {
            return Err(DocError::Invalid(format!(
                "loft connector {} has {} points: it needs one on each of the {} sections, in order",
                c + 1,
                connector.points.len(),
                sections.len()
            )));
        }
        let mut points = Vec::with_capacity(sections.len());
        for (s, (point, sec)) in connector.points.iter().zip(sections).enumerate() {
            if !(point.at.is_finite() && (0.0..=1.0).contains(&point.at)) {
                return Err(DocError::Invalid(format!("loft connector {}'s point on section {} must be at a fraction from 0 to 1", c + 1, s + 1)));
            }
            let id = &point.curve;
            let lost = || DocError::LoftConnectorLost { connector: c, section: s, what: format!("curve `{id}`") };
            if !sec.curves.iter().any(|k| k == id) {
                return Err(lost());
            }
            let raw = loft_section_sketch(doc, st, sec)?;
            let on_plane = |ss: &SolvedSketch| {
                let ci = ss.sketch.curve_index(id).ok_or_else(lost)?;
                let p = super::loft_shape::on_curve(&super::loft_shape::curve_pieces(ss, ci), point.at).ok_or_else(lost)?;
                Ok::<_, DocError>(ss.plane.to_world(p))
            };
            let placed = if section_in_space(st, sec) {
                let mapped = path_in_frame(doc, raw, f.component)?;
                // A section in space can run on over curves drawn on its sketch's own plane.
                let at = if mapped.sketch.wire_index(id).is_some() {
                    let path = path_points(&curves_in(mapped.as_ref(), std::slice::from_ref(id)), Vec3::new(f64::NAN, f64::NAN, f64::NAN))?
                        .ok_or_else(lost)?;
                    kernel::space_loft_curve_point(&path, point.at)?.ok_or_else(lost)?
                } else {
                    on_plane(mapped.as_ref())?
                };
                let (_, curves) = space_section_path(doc, st, f.component, sec)?;
                let piece = curves.iter().position(|(k, _)| k == id).ok_or_else(lost)?;
                let against = curves.get(piece).is_some_and(|(_, against)| *against);
                kernel::SpaceLoftPoint { at, piece, fraction: if against { 1.0 - point.at } else { point.at } }
            } else {
                let (ss, segs) = planar_loft_section(doc, raw, f, sec, omit_construction)?;
                let at = on_plane(&ss)?;
                let place = super::loft_shape::resolved(c, s, point, &super::loft_shape::ShapeSection { ss: &ss, segs: &segs }, connector.nearest)?;
                kernel::SpaceLoftPoint { at, piece: place.piece, fraction: place.fraction }
            };
            points.push(placed);
        }
        out.push(points);
    }
    Ok(out)
}

/// The frames of a chain given by its points in space, at `stations` stations of even arc
/// length on the part of it `between` two shares of its length (solidcore's `point_frames`): a sketch has no face behind it, so the surface leaves
/// along the run with no curvature to repeat there.
fn point_frames(pts: &[Vec3], leave: Vec3, stations: usize, between: [f64; 2]) -> Result<Vec<kernel::Frame>> {
    let pts: Vec<[f64; 3]> = pts.iter().map(|&p| p.into()).collect();
    let frames = solidcraft_kernel::sections::point_frames(&pts, leave.into(), stations, between).map_err(|e| DocError::Invalid(e.to_string()))?;
    Ok(frames
        .into_iter()
        .map(|f| kernel::Frame { p: f.p.into(), leave: f.leave.into(), bend: f.bend.into(), bend_change: f.bend_change.into() })
        .collect())
}

/// What Surface Offset says of two faces of `body` it moved through each other (#40106), numbered
/// as [`crate::face_numbers`] numbers them, with a place on the crossing to a thousandth of a mm.
fn offsets_cross(c: &kernel::OffsetsCross, body: &str) -> String {
    // Without a minus sign on a value that rounds to zero.
    let mm = |v: f64| super::show_mm((v * 1000.0).round() / 1000.0 + 0.0);
    format!(
        "the offsets of {} of `{body}` cross each other at [{}, {}, {}] and are not trimmed there: a shorter distance keeps them apart",
        crate::face_numbers::faces(&c.faces),
        mm(c.at.x),
        mm(c.at.y),
        mm(c.at.z)
    )
}

/// The other sheets kept in the frame of the sheet `of` (in its component, moved as it is), which
/// a side of it may lie on: they are read as they are. The feature's placement key reads the same
/// ones ([`crate::eval`], `placement_digest`), for each extension of a walk that evaluates none, so
/// a body's component comes from the walk's `components`, never from a search of the timeline.
pub(super) fn sheets_beside<'a>(doc: &Document, st: &'a ModelState, of: &ModelBody, components: &FeatureComponents) -> Vec<&'a ModelBody> {
    let component_of = |b: &ModelBody| doc.model_body_component_with(b, |id| components.component(doc, id));
    // In one component, two bodies are shown apart only by moves of their own.
    let moved = |b: &ModelBody| doc.model_body_offset(b).copied().unwrap_or(crate::IDENTITY);
    let Some(back) = crate::mat_inverse(&moved(of)) else { return Vec::new() };
    let component = component_of(of);
    st.bodies
        .iter()
        .filter(|b| b.name != of.name && component_of(b) == component)
        .filter(|b| crate::is_identity(&crate::mat_mul(&back, &moved(b))) && b.body.is_surface())
        .collect()
}

/// What Surface Extend says where the extended sheet `sheet` has come away from the sheet
/// `beside` that a side of it lay on ([`kernel::side_parted`], #37159): where, to a thousandth of a mm, and
/// what to do if the two should stay together. The extension is built as asked.
fn side_comes_away(part: &kernel::SidePart, sheet: &str, beside: &str) -> String {
    let mm = |v: f64| super::show_mm((v * 1000.0).round() / 1000.0 + 0.0);
    let gap = if part.gap < 0.001 { "less than 0.001".to_string() } else { mm(part.gap) };
    let at = part.at;
    format!(
        "`{sheet}` no longer meets `{beside}` along its extended side: at [{}, {}, {}] it is {gap} mm away. \
         To keep them together, extend `{sheet}` before it is trimmed to `{beside}`",
        mm(at.x),
        mm(at.y),
        mm(at.z)
    )
}

/// What a Surface Extend says of a tangent extension that could not run off flat and follows
/// the surface instead (#31971); nothing of another note.
fn tangent_bends(n: &kernel::ExtendNote) -> Option<String> {
    match n {
        kernel::ExtendNote::TangentFollowsSurface => Some(format!("Surface Extend: {}.", kernel::TANGENT_FOLLOWS_THE_SURFACE)),
        _ => None,
    }
}

/// What a Surface Extend says of a law strip off an edge between two faces of `body` with no
/// reference face given ([`kernel::ExtendNote::ReferenceFaceTaken`]): the face it leaves and how
/// to use the other, each by a point on it, in the body's own frame: the design's, but for a body
/// `in_part` (a component other than the root), of which it says so. Nothing of another note.
fn face_taken(n: &kernel::ExtendNote, body: &str, in_part: bool) -> Option<String> {
    let kernel::ExtendNote::ReferenceFaceTaken { points } = n else { return None };
    let lies = format!("Surface Extend: a picked edge lies between two faces of `{body}`, and no `face` says which the strip leaves");
    let Some((taken, other)) = points else {
        return Some(format!(
            "{lies}. It leaves one of them, its angle measured from that face; to choose, set `face` to a point on the one you want."
        ));
    };
    // Not taken into the design's frame here: moving the part doesn't evaluate the feature again,
    // so points in that frame would go stale.
    let frame = if in_part { " Both points are in the part's own coordinates; `face` takes the design's." } else { "" };
    Some(format!(
        "{lies}. It leaves the one at {taken}, its angle measured from that face. To use the other, set `face` to a point on it, such as {other}.{frame}"
    ))
}

/// What a Surface Extend up to the whole body `target` says where it ends past that body
/// ([`kernel::ExtendNote::EndsPastBody`]): a point of the end that stays free and how far from the
/// body it runs at the least, since only places along it are measured: in whole thousandths of a mm,
/// left out under one. Where not all of the end could be measured, that too. Or that none of it could
/// ([`kernel::ExtendNote::EndUnchecked`]). The kernel's reasons are left to the log. Nothing of
/// another note.
fn ends_past_body(n: &kernel::ExtendNote, target: &str) -> Option<String> {
    let (at, farthest, edges, whole) = match n {
        kernel::ExtendNote::EndsPastBody { at, farthest, edges, unchecked } => (at, farthest, edges, unchecked.is_none()),
        kernel::ExtendNote::EndUnchecked { .. } => {
            return Some(format!(
                "Surface Extend: the extension was not checked for ending past `{target}` (its end could not be measured against that body): \
                 look along it for an edge that stays open"
            ));
        }
        _ => return None,
    };
    // Rounded down, where a measuring error of 1e-6 mm under a whole thousandth counts as that one.
    let far = (farthest * 1000.0 + 1e-3).floor() / 1000.0;
    let far = if far > 0.0 { format!(", at least {} mm from the body at its farthest", super::show_mm(far)) } else { String::new() };
    let place = match edges {
        0 | 1 => format!("near {} mm", seam_point(*at)),
        n => format!("at {n} edges{}, the first near {} mm", if whole { "" } else { " or more" }, seam_point(*at)),
    };
    let rest = if whole { "" } else { ". Its end could not all be measured against that body: look along it for other open edges" };
    Some(format!(
        "Surface Extend: the extension ends past `{target}` {place}: it stops on the surface of `{target}`, extended{far}, and its edge stays \
         open there{rest}"
    ))
}

/// What Surface Extend says of an extension that runs through other faces of its own sheet at
/// `at`, points in the sheet's frame, to a thousandth of a mm: the first three places, and how
/// many more there are. Nothing where there is none.
fn runs_through_the_sheet(at: &[Vec3]) -> Option<String> {
    const NAMED: usize = 3;
    let mm = |v: f64| super::show_mm((v * 1000.0).round() / 1000.0 + 0.0);
    let named: Vec<String> = at.iter().take(NAMED).map(|p| format!("[{}, {}, {}]", mm(p.x), mm(p.y), mm(p.z))).collect();
    if named.is_empty() {
        return None;
    }
    let more = at.len() - named.len();
    let more = if more > 0 { format!(" and {more} more places") } else { String::new() };
    Some(format!("the extension runs through the sheet's own surface at {}{more}: trim it there, or extend it less far", named.join(", ")))
}

/// What Surface Extend says about an edge whose distance `d` is met at the middle of its side
/// only ([`kernel::ExtendNote::MiddleOnly`]), naming the edge by the point picked on it to a
/// thousandth of a mm; nothing for a note it does not know.
fn middle_only(n: &kernel::ExtendNote, d: f64) -> Option<String> {
    // Shown to a thousandth of a mm, without a minus sign on a value that rounds to zero.
    let mm = |v: f64| super::show_mm((v * 1000.0).round() / 1000.0 + 0.0);
    match n {
        kernel::ExtendNote::MiddleOnly { at, uniform_up_to, why } => {
            let said = format!("the edge at [{}, {}, {}] is extended {} mm at its middle only ({why})", mm(at.x), mm(at.y), mm(at.z), mm(d));
            Some(match uniform_up_to {
                Some(up_to) => format!("{said}: the surface can be extended the same distance all along that edge up to {} mm", mm(*up_to)),
                None => format!("{said}: the surface can't be extended {} mm all along that edge", mm(d)),
            })
        }
        _ => None,
    }
}

/// What Ruled Surface says of a strip `d` wide that can't be that far out from its edge all along
/// ([`kernel::RuledNote`]), naming the edge by a point on it to a thousandth of a mm; nothing for
/// a note it does not know. The widest strip is rounded down, so it builds when typed.
fn ruled_note(n: &kernel::RuledNote, d: f64) -> Option<String> {
    let mm = |v: f64| super::show_mm((v * 1000.0).round() / 1000.0 + 0.0);
    let at = |p: &Vec3| format!("[{}, {}, {}]", mm(p.x), mm(p.y), mm(p.z));
    match n {
        kernel::RuledNote::Folds { at: tightest, up_to } => {
            let widest = (up_to * 1000.0).floor() / 1000.0;
            let said = format!(
                "the strip folds over itself, so it is not {} mm wide all along: its edge bends too tightly for that at {}",
                super::show_mm(d),
                at(tightest)
            );
            Some(if widest > 0.0 { format!("{said}. Up to {} mm fits there", super::show_mm(widest)) } else { said })
        }
        kernel::RuledNote::CrossesItself { at: middle } => Some(format!(
            "the strip along the edge through {} is {} mm wide and runs into itself, so it may not be that wide all along: try a shorter distance",
            at(middle),
            super::show_mm(d)
        )),
        kernel::RuledNote::SideNotFound { at: saved } => Some(format!(
            "the saved side reference at {} was not found on the ruled surface's edge chain, so the strip fell back to its natural side and may have turned over",
            at(saved)
        )),
        _ => None,
    }
}

/// What Surface Extend says about an extension that could not be checked for running back
/// through the face it extends ([`kernel::ExtendNote::SelfCrossingUnchecked`], #34464): it is
/// built as asked, and the user is told it was not checked and what to do. The kernel's reason
/// (an SMLib check's text) is not the user's: it goes to the log ([`say_distance_notes`],
/// #35352, #35483). Nothing for another note.
fn self_crossing_unchecked(n: &kernel::ExtendNote) -> Option<String> {
    match n {
        kernel::ExtendNote::SelfCrossingUnchecked { .. } => Some(
            "the extension was not checked for running back through the face it extends (the check could not be made on this surface): \
             look it over, and if it does run back through the face, extend it a shorter distance, or in another mode"
                .to_string(),
        ),
        _ => None,
    }
}

/// What Surface Extend says of a face back on its bounds that is left apart from the faces it
/// was sewn to ([`kernel::ExtendNote::BoundsLeftApart`], #34039), and why, in the user's terms: a
/// failure in the kernel's words is for the log. Nothing for another note.
fn left_apart(n: &kernel::ExtendNote) -> Option<String> {
    let kernel::ExtendNote::BoundsLeftApart { why } = n else { return None };
    let why = match why {
        kernel::BoundsApart::Parted => "no longer meets the faces beside it along the edges they shared",
        kernel::BoundsApart::LiesAlong => "would lie along an edge of a face it was not sewn to there",
        kernel::BoundsApart::HeldByACorner => {
            "could not be sewn back to the faces beside it without letting go of a face held to the others by a corner alone"
        }
        kernel::BoundsApart::NotSewn { why } => {
            log::debug!("Surface Extend: the face was not sewn back: {why}");
            "could not be sewn back to the faces beside it"
        }
    };
    Some(format!("the face is back on its bounds but {why}, so it is left apart from the other faces, its edges open"))
}

/// Adds to `warning` what the notes of the Surface Extend `feature`, extended a distance `d`,
/// say: each edge met at its side's middle only ([`middle_only`]), and once, however many faces
/// it was missed on, that the self-crossing check could not be made ([`self_crossing_unchecked`]).
/// The kernel's reason for each check not made goes to the log, under the feature's name.
fn say_distance_notes(notes: &[kernel::ExtendNote], d: f64, feature: &str, warning: &mut Option<String>) {
    let mut unchecked_said = false;
    for n in notes {
        if let kernel::ExtendNote::SelfCrossingUnchecked { why } = n {
            log::warn!("Surface Extend `{feature}`: the check for running back through the extended face could not be made: {why}");
        }
        let said = match middle_only(n, d) {
            Some(said) => Some(said),
            None if unchecked_said => None,
            None => self_crossing_unchecked(n).inspect(|_| unchecked_said = true),
        };
        if let Some(said) = said {
            super::append_warning(warning, said);
        }
    }
}

/// Exact geometric tie-breaker for [`order_unstitch_pieces`]: quantized bounding-box centre and
/// extents relative to the group's shared minimum corner (1e-4 mm, so whole-model translations
/// never cross grid lines and symmetric faces differing only by floating-point noise tie cleanly
/// on their shared coordinate), followed by exact bit-ordered relative extents.
#[derive(Clone, Copy)]
struct UnstitchGeomKey {
    has_bounds: bool,
    center_q: [i64; 3],
    min_q: [i64; 3],
    max_q: [i64; 3],
    exact: [f64; 6],
}

impl UnstitchGeomKey {
    fn of(bounds: Option<solidcraft_geom::Aabb3>, origin: Vec3) -> Self {
        let q = |v: f64| -> i64 {
            if !v.is_finite() {
                return 0;
            }
            let scaled = (v * 1e4).round();
            if scaled >= i64::MAX as f64 {
                i64::MAX
            } else if scaled <= i64::MIN as f64 {
                i64::MIN
            } else {
                scaled as i64
            }
        };
        match bounds {
            Some(b) => {
                let c = b.center() - origin;
                let lo = b.min - origin;
                let hi = b.max - origin;
                Self {
                    has_bounds: true,
                    center_q: [q(c.x), q(c.y), q(c.z)],
                    min_q: [q(lo.x), q(lo.y), q(lo.z)],
                    max_q: [q(hi.x), q(hi.y), q(hi.z)],
                    exact: [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z],
                }
            }
            None => Self { has_bounds: false, center_q: [0; 3], min_q: [0; 3], max_q: [0; 3], exact: [0.0; 6] },
        }
    }
}

impl PartialEq for UnstitchGeomKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for UnstitchGeomKey {}

impl PartialOrd for UnstitchGeomKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for UnstitchGeomKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (!self.has_bounds)
            .cmp(&!other.has_bounds)
            .then_with(|| self.center_q.cmp(&other.center_q))
            .then_with(|| self.min_q.cmp(&other.min_q))
            .then_with(|| self.max_q.cmp(&other.max_q))
            .then_with(|| self.exact.iter().zip(&other.exact).fold(std::cmp::Ordering::Equal, |acc, (a, b)| acc.then_with(|| a.total_cmp(b))))
    }
}

/// Finite exact bounding box of `piece`, or `None` if unavailable or non-finite.
fn unstitch_piece_bounds(piece: &kernel::Body) -> Option<solidcraft_geom::Aabb3> {
    piece.exact_bounds().ok().filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite())
}

/// The face of its source body that `piece`, one face taken out of it, was.
fn only_source_face(piece: &kernel::Body) -> Option<usize> {
    let history = piece.history()?;
    let mut from = history.faces.iter().flat_map(|prov| &prov.origins).filter_map(|origin| match *origin {
        kernel::history::FaceOrigin::Face { operand: 0, face } => Some(face),
        _ => None,
    });
    from.next().filter(|_| from.next().is_none())
}

/// First non-fallback face name carried by `piece` from its source body `source_names`, in the order
/// the names were made in (`persistent_name::by_number`).
fn unstitch_real_face_name(piece: &kernel::Body, source_names: &[String]) -> Option<String> {
    piece
        .history()?
        .faces
        .iter()
        .flat_map(|prov| &prov.origins)
        .filter_map(|origin| match *origin {
            kernel::history::FaceOrigin::Face { operand: 0, face } => source_names.get(face),
            _ => None,
        })
        .filter(|name| !name.contains(":face:"))
        .min_by(|a, b| by_number(a).cmp(&by_number(b)))
        .cloned()
}

/// Order the pieces of an Unstitch that took no explicit face picks by each piece's own face name
/// (or exact bounds when faces carry only fallback index names), independent of how earlier steps
/// stored the body's faces (#42831).
fn order_unstitch_pieces(mb: &ModelBody, f: &Feature, pieces: &mut Vec<kernel::Body>, rest: &mut Option<kernel::Body>) {
    if pieces.len() <= 1 && rest.is_none() {
        return;
    }
    let source_names = crate::naming::face_names(mb);
    let sort_group = |bodies: Vec<kernel::Body>| -> Vec<kernel::Body> {
        let bounds: Vec<Option<solidcraft_geom::Aabb3>> = bodies.iter().map(unstitch_piece_bounds).collect();
        let group_box = bounds.iter().flatten().copied().fold(solidcraft_geom::Aabb3::EMPTY, |acc, b| acc.union(&b));
        let origin = if group_box.is_empty() { Vec3::ZERO } else { group_box.min };
        let mut keyed: Vec<_> = bodies
            .into_iter()
            .zip(bounds)
            .map(|(p, b)| {
                let name = unstitch_real_face_name(&p, &source_names);
                ((name.is_none(), name, UnstitchGeomKey::of(b, origin)), p)
            })
            .collect();
        keyed.sort_by(|((a_none, a_name, a_place), _), ((b_none, b_name, b_place), _)| {
            let by_name = || a_name.as_deref().map(by_number).cmp(&b_name.as_deref().map(by_number));
            a_none.cmp(b_none).then_with(by_name).then_with(|| a_place.cmp(b_place))
        });
        keyed.into_iter().map(|(_, p)| p).collect()
    };
    match rest.take() {
        None => {
            *pieces = sort_group(std::mem::take(pieces));
        }
        Some(rest_body) if pieces.is_empty() => {
            *rest = Some(rest_body);
        }
        Some(rest_body) if mb.body.shell_count() == 1 => {
            let mut all = Vec::with_capacity(pieces.len() + 1);
            all.push(rest_body);
            all.extend(std::mem::take(pieces));
            let mut all = sort_group(all);
            if let Some((_, kept_key)) = f.name_kept_by.as_deref().and_then(|r| r.first()) {
                let slot = kept_key.strip_prefix("piece:").and_then(|s| s.parse::<usize>().ok()).filter(|&k| k < all.len()).or_else(|| {
                    let mut matches = all.iter().enumerate().filter_map(|(idx, p)| {
                        let has = p.history().is_some_and(|h| {
                            h.faces
                                .iter()
                                .flat_map(|prov| &prov.origins)
                                .filter_map(|origin| match *origin {
                                    kernel::history::FaceOrigin::Face { operand: 0, face } => source_names.get(face),
                                    _ => None,
                                })
                                .any(|n| n == kept_key)
                        });
                        has.then_some(idx)
                    });
                    matches.next().filter(|_| matches.next().is_none())
                });
                if let Some(slot) = slot
                    && let Some(prefix) = all.get_mut(..=slot)
                {
                    prefix.rotate_right(1);
                }
            }
            let mut iter = all.into_iter();
            *rest = iter.next();
            *pieces = iter.collect();
        }
        Some(rest_body) => {
            *rest = Some(rest_body);
            *pieces = sort_group(std::mem::take(pieces));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Surface Fillet, extended, of a shelf z = −1 from x = −1 to 8, picked at x = 4, in a V
    /// (−3, 3), (0, −5), (20, 3) short of it at both ends (x, z along y = 2…8), by radius `r`, each
    /// blend failing with `fails` where given: what it came to, its warning, and how many times its
    /// seams were blended.
    fn shelf_in_a_vee(r: &str, fails: Option<fn(String) -> kernel::KernelError>) -> (Result<()>, String, usize) {
        let round = |a, b| FeatureKind::SurfaceFillet {
            a,
            b,
            radius: r.into(),
            trim: FilletTrim::Both,
            extend: true,
            hold: None,
            section: crate::SurfaceFilletType::Constant,
            picks_on_bodies: true,
        };
        let (made, warning, blends) = blended_shelf_in_a_vee([-1.0, 8.0], [2.0, 8.0], round, fails);
        (made.map(|_| ()), warning, blends)
    }

    /// [`shelf_in_a_vee`] with the shelf from x = `from` to `to` and y = `front` to `back`, and the
    /// feature `blend` of the two picks; the area (mm²) of what it built.
    fn blended_shelf_in_a_vee(
        ends: [f64; 2],
        across: [f64; 2],
        blend: impl FnOnce(FaceAt, FaceAt) -> FeatureKind,
        fails: Option<fn(String) -> kernel::KernelError>,
    ) -> (Result<f64>, String, usize) {
        blended_shelf(lines(&[(-3.0, 3.0), (0.0, -5.0), (20.0, 3.0)]), flat_shelf(ends, across), [(4.0, -1.0), (0.2, -4.92)], blend, fails)
    }

    /// The lines through `points`, one after the other.
    fn lines(points: &[(f64, f64)]) -> Vec<Seg2> {
        let at: Vec<Vec2> = points.iter().map(|(x, z)| Vec2::new(*x, *z)).collect();
        at.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect()
    }

    /// The sheet z = −1 from x = `from` to `to` and y = `front` to `back`.
    fn flat_shelf([from, to]: [f64; 2], [front, back]: [f64; 2]) -> kernel::Body {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        kernel::extrude_sheet(&xz, &[lines(&[(from, -1.0), (to, -1.0)])], -back, -front).unwrap()
    }

    /// [`blended_shelf_in_a_vee`] of a `shelf` in the channel `walls` (x, z along y = 2…8), each
    /// picked at y = 5 (x, z).
    fn blended_shelf(
        walls: Vec<Seg2>,
        shelf: kernel::Body,
        picks: [(f64, f64); 2],
        blend: impl FnOnce(FaceAt, FaceAt) -> FeatureKind,
        fails: Option<fn(String) -> kernel::KernelError>,
    ) -> (Result<f64>, String, usize) {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let mut st = ModelState::default();
        st.bodies.push(ModelBody::new("Shelf".into(), shelf, 0));
        st.bodies.push(ModelBody::new("Vee".into(), kernel::extrude_sheet(&xz, &[walls], -8.0, -2.0).unwrap(), 0));
        let at = |body: &str, (x, z): (f64, f64)| FaceAt { body: body.into(), point: crate::Position(Vec3::new(x, 5.0, z)) };
        let (a, b) = (at("Shelf", picks[0]), at("Vee", picks[1]));
        let mut doc = Document::default();
        let id = doc.add_feature(blend(a, b), None).unwrap();
        let f = doc.feature(id).unwrap().clone();
        let (mut warning, empty) = (None, ModelState::default());
        let history = ReplayHistory { doc: &doc, results: &[], empty: &empty, read_slots: &[] };
        SEAM_BLENDS.with(|b| b.set((0, fails)));
        let made = eval_feature(&doc, &BTreeMap::new(), &f, &mut st, &mut warning, &mut None, &mut None, false, None, None, None, &history, None);
        let blends = SEAM_BLENDS.with(|b| b.replace((0, None))).0;
        let area = |()| st.bodies.iter().map(|b| kernel::measure(&b.body).unwrap().area).sum();
        (made.map(area), warning.unwrap_or_default(), blends)
    }

    /// A Surface Chamfer with Extend, equal or by its second distance (mm).
    fn bevel(distance: &str, distance2: Option<&str>) -> impl FnOnce(FaceAt, FaceAt) -> FeatureKind {
        let (distance, distance2) = (distance.into(), distance2.map(crate::Expr::from));
        |a, b| FeatureKind::SurfaceChamfer {
            a,
            b,
            distance,
            distance2,
            angle: None,
            reference: crate::ChamferReference::default(),
            flip: false,
            trim: FilletTrim::Both,
            extend: true,
            picks_on_bodies: true,
            up: None,
        }
    }

    /// [`blended_shelf_in_a_vee`] with a chamfer of 5 mm along both ends of the shelf, too large for
    /// the wall below its end x = −1.5, from (−1.5, −1) to (0, −5): 4.272 long. The searches made
    /// for the largest chamfer that fits, in place of the blends.
    fn chamfered_shelf_in_a_vee(ends: [f64; 2], across: [f64; 2]) -> (Result<f64>, String, usize) {
        let wall = cad_geom::det::hypot(1.5, 4.0);
        assert!((wall - 4.272).abs() < 1e-5, "{wall}");
        super::super::CHAMFER_FIT_SEARCHES.set(0);
        let (made, warning, _) = blended_shelf_in_a_vee(ends, across, bevel("5", None), None);
        (made, warning, super::super::CHAMFER_FIT_SEARCHES.get())
    }

    /// Where the ends of the shelf are too short, both are extended, and the nearer end alone where
    /// their seams don't blend: the refusal of both is not worded further, so no size that fits is
    /// searched for it (#44307), which builds up to 22 more chamfers.
    /// - The end x = 10 is nearer, and builds alone: its note quotes the refusal as it came.
    /// - The end x = −1.5 is nearer: refused alone too, and that refusal names the size.
    #[test]
    fn a_refusal_the_nearer_end_follows_looks_for_no_size() {
        let (made, warning, searches) = chamfered_shelf_in_a_vee([1.0, 9.9], [2.0, 8.0]);
        let note = "the seams can't be blended (the chamfer is larger than the faces beside its edges allow, at the edge at (-1.500, 5.000, -1.000)";
        assert!(made.is_ok() && warning.contains("its side at (1.000, 5.000, -1.000)") && warning.contains(note), "{made:?} {warning}");
        assert_eq!(searches, 0, "{warning}");

        let (made, warning, searches) = chamfered_shelf_in_a_vee([-1.0, 8.0], [2.0, 8.0]);
        let refused = made.unwrap_err().to_string();
        assert!(refused.contains("the largest distance that fits is 4.272 mm") && !refused.contains("seams together"), "{refused}");
        assert!(warning.is_empty() && searches == 1, "{warning} {searches}");
    }

    /// The refusal of a shelf that runs on past both walls is told, for there is no nearer end: it
    /// names the seam that doesn't fit and the size that does, searched for once: the seam's own is
    /// left out of the words, so none is looked for (#44307). Where the shelf is narrower than the
    /// walls, its seams end partway along them and no size builds: one search for the two ends
    /// together, and one for the first that doesn't build alone, for its words; none for the two
    /// with the walls beside them set apart, whose refusal is never told.
    #[test]
    fn a_refusal_that_is_told_names_its_seam_and_the_size_that_fits() {
        let (made, _, searches) = chamfered_shelf_in_a_vee([-2.5, 12.0], [2.0, 8.0]);
        let refused = made.unwrap_err().to_string();
        assert!(refused.contains("the blend of the seam through [-1.5, 5, -1] mm does not fit ("), "{refused}");
        assert!(refused.contains("all 2 seams together: ") && refused.contains("the largest distance that fits is 4.272 mm"), "{refused}");
        assert_eq!(searches, 1, "for the two ends together");

        let (made, _, searches) = chamfered_shelf_in_a_vee([-2.5, 12.0], [3.0, 7.0]);
        assert!(made.is_err() && searches == 2, "{made:?} {searches}");
    }

    /// #44307: in a channel with an upright wall x = −4 and a round one, radius 5 about (0, 0), the
    /// blend of 5 mm at both ends of a shelf fails inside the kernel (status 1001), and at the
    /// upright wall alone, its nearer end, it is refused as too large. Neither is the last word of a
    /// fast run: the certified run after it may build both ends, so it is to follow.
    #[test]
    fn a_first_try_that_fails_inside_the_blend_is_left_to_the_certified_run() {
        let floor = -4.330127018922192;
        let mut walls = lines(&[(-4.0, 1.0), (-4.0, floor), (-2.5, floor)]);
        walls.push(Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 240_f64.to_radians(), sweep: 130_f64.to_radians() });
        for distance2 in [None, Some("5")] {
            let retry = kernel::rigor::CertifiedRetry::follows(true);
            let (made, ..) = kernel::with_rigor(kernel::rigor::Rigor::Fast, || {
                let shelf = flat_shelf([-3.9, 4.3], [2.0, 8.0]);
                blended_shelf(walls.clone(), shelf, [(1.0, -1.0), (-2.2, -4.49)], bevel("5", distance2), None)
            });
            assert!(matches!(&made, Err(DocError::Kernel(kernel::KernelError::TooLarge(_)))), "{distance2:?}: {made:?}");
            assert!(retry.worded_by_rigor(), "{distance2:?}: {made:?}");
        }
    }

    /// With "Certify geometry" on, a chamfer too large for both ends can fail inside the kernel
    /// (status 1001), and only the search tells that it is too large. Where the nearer end builds,
    /// the note quotes that refusal, and one search is made (#44307).
    /// - 3.2 mm in a half pipe of radius 5 about (0, 0), on a sheet that slopes from z = −1 to −3.
    /// - 3 by 5 mm on the shelf in a V.
    #[test]
    fn a_first_try_that_fails_inside_the_blend_is_quoted_as_too_large() {
        use std::f64::consts::PI;
        let yz = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let slope = kernel::extrude_sheet(&yz, &[lines(&[(2.0, -1.0), (8.0, -3.0)])], -3.5, 3.4).unwrap();
        let pipe = vec![Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: PI, sweep: PI }];
        let certified = |made: &dyn Fn() -> (Result<f64>, String, usize)| {
            super::super::CHAMFER_FIT_SEARCHES.set(0);
            let (made, warning, _) = kernel::with_rigor(kernel::rigor::Rigor::Certified, made);
            assert!(made.is_ok(), "{made:?}");
            (warning, super::super::CHAMFER_FIT_SEARCHES.get())
        };
        let says = |fits: &str| format!("the seams can't be blended (the chamfer is larger than the faces beside its edges allow; {fits})");

        let (warning, searches) = certified(&|| blended_shelf(pipe.clone(), slope.clone(), [(-1.5, -2.0), (0.0, -5.0)], bevel("3.2", None), None));
        assert!(warning.contains(&says("the largest distance that fits is 1.362 mm")) && searches == 1, "{warning} {searches}");
        let (warning, searches) = certified(&|| blended_shelf_in_a_vee([1.0, 9.9], [2.0, 8.0], bevel("3", Some("5")), None));
        assert!(warning.contains(&says("it builds at 0.854 times the distances given")) && searches == 1, "{warning} {searches}");
    }

    /// Only a blend that is refused is made again at the nearest side alone (#36215): not one that
    /// builds (radius 1), nor one whose work was stopped or that failed inside the kernel, which
    /// are passed on. The round of 1.16 at the far end, at an angle
    /// atan2(8, 20), takes 5.193 × 1.16 = 6.02 of the shelf from x = 10 and covers its pick, so it is made at the near end, saying so; where that is refused too, its
    /// refusal is the feature's.
    #[test]
    fn only_a_refused_blend_of_every_side_is_made_again_at_the_nearest() {
        let (made, warning, blends) = shelf_in_a_vee("1", None);
        assert!(made.is_ok() && warning.is_empty() && blends == 1, "{made:?} {warning} {blends}");
        let (made, warning, blends) = shelf_in_a_vee("1.16", None);
        assert!(made.is_ok() && blends == 2, "{made:?} {blends}");
        assert!(warning.contains("its side at (8.000, 5.000, -1.000)") && warning.contains("the seams can't be blended ("), "{warning}");
        let (made, _, blends) = shelf_in_a_vee("1", Some(kernel::KernelError::Failed));
        assert!(matches!(made, Err(DocError::Kernel(kernel::KernelError::Failed(_)))) && blends == 2, "{made:?} {blends}");
        for passed_on in [kernel::KernelError::Stopped as fn(String) -> kernel::KernelError, kernel::KernelError::Internal] {
            let (made, warning, blends) = shelf_in_a_vee("1", Some(passed_on));
            let want = passed_on("forced by a test".into());
            assert!(matches!(&made, Err(DocError::Kernel(e)) if *e == want) && warning.is_empty() && blends == 1, "{made:?} {warning} {blends}");
        }
    }

    /// A Surface Fillet of radius 2 of a sheet in x = 0, y from `from` to `to`, standing on the top
    /// z = 0 of a box y 0…10, picked at y = 3; the top `split` at y = 5 or in one face.
    fn sheet_on_a_box([from, to]: [f64; 2], split: bool) -> Result<()> {
        let mut st = ModelState::default();
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let up = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 10.0) }];
        let sheet = kernel::extrude_sheet(&xz, &[up], -to, -from).unwrap();
        st.bodies.push(ModelBody::new("S".into(), sheet, 0));
        let mut solid = kernel::box_solid(Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 10.0, 0.0)).unwrap();
        if split {
            let top = solid.face_at_point(Vec3::new(5.0, 3.0, 0.0)).unwrap().unwrap();
            let across = Plane::new(Vec3::new(0.0, 5.0, 0.0), Vec3::X, Vec3::Z).unwrap();
            solid = kernel::split_faces(&solid, &[top], &kernel::SplitTool::Plane(across)).unwrap();
        }
        st.bodies.push(ModelBody::new("Box".into(), solid, 0));
        let at = |body: &str, x: f64, z: f64| FaceAt { body: body.into(), point: crate::Position(Vec3::new(x, 3.0, z)) };
        let (a, b) = (at("S", 0.0, 6.0), at("Box", 5.0, 0.0));
        let mut doc = Document::default();
        let id = doc
            .add_feature(
                FeatureKind::SurfaceFillet {
                    a,
                    b,
                    radius: "2".into(),
                    trim: FilletTrim::Both,
                    extend: false,
                    hold: None,
                    section: crate::SurfaceFilletType::Constant,
                    picks_on_bodies: true,
                },
                None,
            )
            .unwrap();
        let f = doc.feature(id).unwrap().clone();
        let empty = ModelState::default();
        let history = ReplayHistory { doc: &doc, results: &[], empty: &empty, read_slots: &[] };
        eval_feature(&doc, &BTreeMap::new(), &f, &mut st, &mut None, &mut None, &mut None, false, None, None, None, &history, None)
    }

    /// A failure inside the kernel stays one where the round would end partway along the seam
    /// (#32433, #36215): a sheet y −5…15 runs on past the top of a box at both ends. There an
    /// ordinary refusal of the round says it can't end partway, and a failure inside the kernel or a
    /// stop is passed on as it is.
    #[test]
    fn a_failure_inside_the_kernel_is_no_refusal_of_a_round_that_ends_partway() {
        let made = |fails: fn(String) -> kernel::KernelError| {
            SEAM_BLENDS.with(|b| b.set((0, Some(fails))));
            let made = sheet_on_a_box([-5.0, 15.0], false);
            SEAM_BLENDS.with(|b| b.set((0, None)));
            made
        };
        let refused = made(kernel::KernelError::Failed);
        assert!(matches!(&refused, Err(e) if e.to_string().contains("can't end partway along the seam there")), "{refused:?}");
        for passed_on in [kernel::KernelError::Stopped as fn(String) -> kernel::KernelError, kernel::KernelError::Internal] {
            let made = made(passed_on);
            assert!(matches!(&made, Err(DocError::Kernel(e)) if *e == passed_on("forced by a test".into())), "{made:?}");
        }
    }

    /// Each step of a round onto a solid that has another way after it goes on only where it is
    /// refused (#36215); a failure inside the kernel and a stop are passed on as they are.
    /// - The picked face alone, the front half (y 0…5) of a split top: refused, the round is made
    ///   across both halves.
    /// - Which faces the seam runs across, for a sheet that runs on past the top at both ends:
    ///   refused, the round is made on the picked face, ending partway along the seam.
    /// - The blend of that seam with its ends set apart, made because the blend of the seam as it
    ///   is is refused: refused too, the round can't end partway.
    #[test]
    fn only_a_refused_step_of_a_round_onto_a_solid_is_followed_by_another_way() {
        let cases = [
            (SeamStep::OneFace, [0.0, 10.0], true, None),
            (SeamStep::CrossedFaces, [-5.0, 15.0], false, None),
            (SeamStep::EndsApart, [-5.0, 15.0], false, Some("can't end partway along the seam there")),
        ];
        for (step, along, split, refusal) in cases {
            let made = |fails: fn(String) -> kernel::KernelError| {
                SEAM_STEP_FAILS.set(Some((step, fails)));
                let made = sheet_on_a_box(along, split);
                SEAM_STEP_FAILS.set(None);
                made
            };
            let refused = made(kernel::KernelError::Failed);
            let as_wanted = match (&refused, refusal) {
                (Ok(()), None) => true,
                (Err(e), Some(why)) => e.to_string().contains(why),
                _ => false,
            };
            assert!(as_wanted, "{step:?}: {refused:?}");
            for passed_on in [kernel::KernelError::Stopped as fn(String) -> kernel::KernelError, kernel::KernelError::Internal] {
                let made = made(passed_on);
                assert!(matches!(&made, Err(DocError::Kernel(e)) if *e == passed_on("forced by a test".into())), "{step:?}: {made:?}");
            }
        }
    }

    /// #34464, #35352: an extension the self-crossing check could not be made on is built and
    /// said after a warning already said, in a plain sentence with none of the kernel's reason
    /// (SMLib's check output, here with its `SmTrimmingTools` test name), which goes to the log;
    /// said once however many faces it was missed on; the other note is not taken for it.
    #[test]
    fn an_extension_not_checked_against_its_own_face_says_so() {
        let why = "SMLib split face: SMLib's check refuses the result: 2 failed tests: SmTrimmingTools::Test #1 UVEdge/UVEdge Gap";
        let n = kernel::ExtendNote::SelfCrossingUnchecked { why: why.into() };
        let mut warning = Some("earlier".to_string());
        say_distance_notes(&[n.clone(), n.clone()], 20.0, "Extend1", &mut warning);
        let said = warning.unwrap_or_default();
        assert!(!said.contains("SmTrimmingTools") && !said.contains("SMLib"), "the kernel's reason is shown: {said}");
        let sentence = "the extension was not checked for running back through the face it extends (the check could not be made on this surface): \
                        look it over, and if it does run back through the face, extend it a shorter distance, or in another mode";
        assert_eq!(self_crossing_unchecked(&n).as_deref(), Some(sentence));
        assert_eq!(said, format!("earlier; {sentence}"));
        assert_eq!(middle_only(&n, 20.0), None);
        let other = kernel::ExtendNote::MiddleOnly { at: Vec3::new(0.0, 0.0, 0.0), uniform_up_to: None, why: String::new() };
        assert_eq!(self_crossing_unchecked(&other), None);
        let mut alone = None;
        say_distance_notes(&[other.clone(), n], 20.0, "Extend1", &mut alone);
        assert_eq!(alone, Some(format!("{}; {sentence}", middle_only(&other, 20.0).unwrap_or_default())));
    }

    /// An extension that ends past the body it extends up to is said with the target's name, a point
    /// of its free end and how far from the body that end runs at the least; with several free ends
    /// their number. The distance is of the places measured, so it is rounded down and never told as
    /// the most: 0.353553, measured in a triangular hole where the end runs 0.414214 from the body, is
    /// "at least 0.353"; 5 less an error of 1e-9 is 5; less than a thousandth is not told. An end
    /// measured in part says so, and one that could not be measured is said to be unchecked, both
    /// without the kernel's words. Another note says nothing of it.
    #[test]
    fn an_extension_that_ends_past_its_target_says_where() {
        let past = |farthest, edges, unchecked| kernel::ExtendNote::EndsPastBody { at: Vec3::new(45.0, 17.5, -0.0001), farthest, edges, unchecked };
        let note = |edges| past(5.0004, edges, None);
        let end = "it stops on the surface of `F`, extended, at least 5 mm from the body at its farthest, and its edge stays open there";
        assert_eq!(ends_past_body(&note(1), "F"), Some(format!("Surface Extend: the extension ends past `F` near [45, 17.5, 0] mm: {end}")));
        assert_eq!(
            ends_past_body(&note(2), "F"),
            Some(format!("Surface Extend: the extension ends past `F` at 2 edges, the first near [45, 17.5, 0] mm: {end}"))
        );
        for (farthest, said) in
            [(0.353553, "extended, at least 0.353 mm from"), (5.0 - 1e-9, "extended, at least 5 mm from"), (0.0002, "extended, and its")]
        {
            let w = ends_past_body(&past(farthest, 1, None), "F").unwrap_or_default();
            assert!(w.contains(said) && !w.contains("up to"), "{farthest}: {w}");
        }
        let rest = "Its end could not all be measured against that body: look along it for other open edges";
        for (edges, place) in [(1, "near"), (2, "at 2 edges or more, the first near")] {
            let part = past(5.0004, edges, Some("SMLib stop: no point found".into()));
            let said = format!("Surface Extend: the extension ends past `F` {place} [45, 17.5, 0] mm: {end}. {rest}");
            assert_eq!(ends_past_body(&part, "F"), Some(said));
        }
        assert_eq!(ends_past_body(&kernel::ExtendNote::TangentFollowsSurface, "F"), None);
        let unchecked = kernel::ExtendNote::EndUnchecked { why: "SMLib stop: no point found".into() };
        assert_eq!(
            ends_past_body(&unchecked, "F").as_deref(),
            Some(
                "Surface Extend: the extension was not checked for ending past `F` (its end could not be measured against that body): \
                 look along it for an edge that stays open"
            )
        );
        assert_eq!(tangent_bends(&unchecked), None);
        assert_eq!(tangent_bends(&note(1)), None);
    }

    /// #40871: a ruled strip wider than its edge's tightest bend says so, with the widest that
    /// fits rounded down; so does a flat one that runs into itself.
    #[test]
    fn a_ruled_strip_that_folds_says_so() {
        let at = Vec3::new(10.0, 7.99999, -0.0001);
        assert_eq!(
            ruled_note(&kernel::RuledNote::Folds { at, up_to: 4.16679 }, 6.0).as_deref(),
            Some(
                "the strip folds over itself, so it is not 6 mm wide all along: its edge bends too tightly for that at [10, 8, 0]. Up to 4.166 mm fits there"
            )
        );
        assert_eq!(
            ruled_note(&kernel::RuledNote::Folds { at, up_to: 0.0004 }, 6.0).as_deref(),
            Some("the strip folds over itself, so it is not 6 mm wide all along: its edge bends too tightly for that at [10, 8, 0]")
        );
        assert_eq!(
            ruled_note(&kernel::RuledNote::CrossesItself { at }, 6.5).as_deref(),
            Some(
                "the strip along the edge through [10, 8, 0] is 6.5 mm wide and runs into itself, so it may not be that wide all along: try a shorter distance"
            )
        );
    }

    /// #40106: two offsets that cross are named by the numbers a person reads and the indices a
    /// script takes, with the body and the place.
    #[test]
    fn offsets_that_cross_are_named_with_the_place() {
        let c = kernel::OffsetsCross { faces: [0, 2], at: Vec3::new(-0.0001, 40.31139, 5.0) };
        assert_eq!(
            offsets_cross(&c, "P"),
            "the offsets of faces 1, 3 (indices 0, 2) of `P` cross each other at [0, 40.311, 5] and are not trimmed there: a shorter distance keeps them apart"
        );
    }

    /// #34039: a face back on its bounds and left apart is said to be, with why; a failure in the
    /// kernel's words is not shown. Another note is not taken for it.
    #[test]
    fn a_face_left_apart_on_its_bounds_says_why() {
        let said = |why| left_apart(&kernel::ExtendNote::BoundsLeftApart { why });
        for (why, words) in [
            (kernel::BoundsApart::Parted, "no longer meets the faces beside it along the edges they shared"),
            (kernel::BoundsApart::LiesAlong, "would lie along an edge of a face it was not sewn to there"),
            (
                kernel::BoundsApart::HeldByACorner,
                "could not be sewn back to the faces beside it without letting go of a face held to the others by a corner alone",
            ),
            (kernel::BoundsApart::NotSewn { why: "SMLib stitch: status 7".into() }, "could not be sewn back to the faces beside it"),
        ] {
            let want = format!("the face is back on its bounds but {words}, so it is left apart from the other faces, its edges open");
            assert_eq!(said(why), Some(want));
        }
        assert_eq!(left_apart(&kernel::ExtendNote::TangentFollowsSurface), None);
    }

    /// #39926: the places are named to a thousandth of a mm, three at the most.
    #[test]
    fn an_extension_through_its_own_sheet_says_where() {
        assert_eq!(runs_through_the_sheet(&[]), None);
        let p = Vec3::new(11.92157, -18.75, -0.0001);
        let one = "the extension runs through the sheet's own surface at [11.922, -18.75, 0]: trim it there, or extend it less far";
        assert_eq!(runs_through_the_sheet(&[p]).as_deref(), Some(one));
        let five = runs_through_the_sheet(&[p; 5]).unwrap_or_default();
        assert!(five.contains("0] and 2 more places: trim it there") && five.matches('[').count() == 3, "{five}");
    }

    /// #32916: an edge whose distance is met at its side's middle only is said, with how far
    /// the same distance all along it builds where the kernel names that.
    #[test]
    fn an_extension_met_at_the_middle_only_says_so() {
        let at = Vec3::new(30.0, 120.0, -0.0001);
        let why = "the edge's offset across the surface folds over itself".to_string();
        let named = kernel::ExtendNote::MiddleOnly { at, uniform_up_to: Some(12.3456), why: why.clone() };
        assert_eq!(
            middle_only(&named, 20.1 + 0.2).as_deref(),
            Some(
                "the edge at [30, 120, 0] is extended 20.3 mm at its middle only (the edge's offset across the surface folds over itself): the surface can be extended the same distance all along that edge up to 12.346 mm"
            )
        );
        let unnamed = kernel::ExtendNote::MiddleOnly { at, uniform_up_to: None, why };
        assert_eq!(
            middle_only(&unnamed, 20.0).as_deref(),
            Some(
                "the edge at [30, 120, 0] is extended 20 mm at its middle only (the edge's offset across the surface folds over itself): the surface can't be extended 20 mm all along that edge"
            )
        );
        // after a warning already said, not over it
        let mut warning = Some("earlier".to_string());
        if let Some(said) = middle_only(&unnamed, 20.0) {
            super::super::append_warning(&mut warning, said);
        }
        assert!(warning.as_deref().is_some_and(|w| w.starts_with("earlier; the edge at")), "{warning:?}");
    }

    /// Two picks of one body in different frames are told apart by the face they are on, not by its
    /// number in each frame. A 40 × 20 × 10 box in a part shown 100 along x, its shown body
    /// numbered otherwise (the box turned by 180° about its middle, which is the same box with the
    /// numbers of its ends swapped, as a move that makes a body anew may leave it). The end at
    /// x = 0, picked where it is modelled, and the other one, picked where it is shown at x = 140,
    /// have one number and are two copies, 20 · 10 = 200 each, at x = 0 and x = 140. The end at
    /// x = 0 picked in both frames has two numbers and is copied once, said so.
    #[test]
    fn untrim_tells_picks_of_one_body_in_two_frames_apart_by_their_face() {
        let at = |x: f64, y: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, 0.0, 1.0]];
        let mut doc = Document::new("frames");
        let part = doc.add_component(Some("Part"), 0).unwrap();
        doc.occurrences.last_mut().unwrap().transform = at(100.0, 0.0);
        let face = |x: f64, shown_pick: bool| UntrimFace {
            body: "Box".into(),
            point: crate::Position(Vec3::new(x, 10.0, 5.0)),
            shown_pick,
            picks_on_bodies: false,
        };
        let mut own = ModelBody::new("Box".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap(), 0);
        (own.component, own.transferred) = (part, true);
        let turned = [[-1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [140.0, 20.0, 0.0, 1.0]];
        let shown = ModelBody::new("Box".into(), kernel::transform_matrix(&own.body, turned).unwrap(), 0);
        let number = |body: &ModelBody, x: f64| crate::appearance::face_index_at(body, Vec3::new(x, 10.0, 5.0)).unwrap();
        assert_eq!(number(&own, 0.0), number(&shown, 140.0));
        assert_ne!(number(&own, 0.0), number(&shown, 100.0));
        let moved = std::sync::Arc::new(std::sync::Mutex::new(crate::eval::FrameBodies::default()));
        moved.lock().unwrap().keep(&own, &at(100.0, 0.0), &shown);
        let ask = UntrimAsk { holes: Some(Vec::new()), outer: kernel::UntrimOuter::Span, in_place: false };
        for (picks, copies) in [
            ([face(0.0, false), face(140.0, true)], vec![0.0, 140.0]),
            ([face(140.0, true), face(0.0, false)], vec![140.0, 0.0]),
            ([face(0.0, false), face(100.0, true)], vec![0.0]),
            ([face(100.0, true), face(0.0, false)], vec![100.0]),
        ] {
            let mut design = doc.clone();
            let [first, second] = picks.clone();
            let kind = FeatureKind::SurfaceUntrim {
                face: FaceAt { body: first.body, point: first.point },
                holes: Some(Vec::new()),
                additional_faces: vec![second],
                outer: true,
                full: false,
                in_place: false,
                shown_pick: first.shown_pick,
                picks_on_bodies: false,
            };
            design.add_feature(kind, None).unwrap();
            let f = design.features.last().unwrap().clone();
            let mut st = ModelState { bodies: vec![own.clone()].into(), frame_bodies: std::sync::Arc::downgrade(&moved), ..ModelState::default() };
            let mut warning = None;
            untrim_faces(&design, &mut st, &f, &picks, &ask, &mut warning).unwrap();
            let made: Vec<(f64, f64)> = st.bodies[1..].iter().map(|b| kernel::measure(&b.body).unwrap()).map(|m| (m.bbox.min.x, m.area)).collect();
            assert_eq!(made.len(), copies.len(), "{picks:?}: {made:?}");
            for ((x, area), want) in made.iter().zip(&copies) {
                assert!((x - want).abs() < 1e-6 && (area - 200.0).abs() < 1e-6, "{picks:?}: {made:?}");
            }
            assert_eq!(warning.is_some_and(|w: String| w.contains("already picked")), copies.len() == 1, "{picks:?}");
        }
    }

    fn too_large(why: &str) -> DocError {
        DocError::Kernel(kernel::KernelError::TooLarge(why.into()))
    }

    /// A blend that fails as too large for the picks `refuse` says no to (every seam's edges'
    /// middles), naming its own largest fit, and builds (the body back) otherwise.
    fn blend_refusing(refuse: impl Fn(&[Vec3]) -> bool) -> impl Fn(&kernel::Body, &[Vec<Vec3>], bool) -> Result<kernel::Body> {
        move |body, seams, _| {
            if refuse(&seams.concat()) { Err(too_large("the radius is too large; the largest radius that fits is 9 mm")) } else { Ok(body.clone()) }
        }
    }

    /// Each pick a seam of its own (one edge, by its middle).
    fn one_edge_seams(picks: &[Vec3]) -> Vec<Vec<Vec3>> {
        picks.iter().map(|p| vec![*p]).collect()
    }

    /// A Surface Loft through 3D sketch sections without rails falls back to main's blend on any
    /// refusal of its exact loft, saying why in words that end in the refusal's own (#32055), but
    /// never on a stop: a cancelled or out-of-fuel loft is passed on as the same error, unread.
    #[test]
    fn a_space_loft_is_blended_on_any_refusal_but_not_on_a_stop() {
        let stop = DocError::Kernel(kernel::KernelError::Stopped("cancelled".into()));
        let passed = space_loft_blend_note(stop.clone()).unwrap_err();
        assert_eq!(passed.to_string(), stop.to_string());
        assert!(matches!(passed, DocError::Kernel(kernel::KernelError::Stopped(_))), "{passed:?}");
        let other = space_loft_blend_note(DocError::Kernel(kernel::KernelError::Failed("solidcore failed (status 1001)".into()))).unwrap();
        assert_eq!(other, "the loft through the sections' own curves failed (the operation failed: solidcore failed (status 1001))");
        let invalid = space_loft_blend_note(DocError::Invalid("a loft section has no curves".into())).unwrap();
        assert_eq!(invalid, "the loft through the sections' own curves failed (a loft section has no curves)");
        let large = space_loft_blend_note(too_large("a loft section takes at most 4096 pieces, this one has 4491")).unwrap();
        assert_eq!(
            large,
            "the sections are too large to loft through their own curves (a loft section takes at most 4096 pieces, this one has 4491)"
        );
        let strip = space_loft_blend_note(DocError::Kernel(kernel::KernelError::DegenerateStrip { section: 0, curve: 1, column: false })).unwrap();
        assert_eq!(
            strip,
            "curve 2 of sections 1 and 2 lies on one straight line, so the loft through the sections' own curves would have a strip with no area"
        );
        let column = space_loft_blend_note(DocError::Kernel(kernel::KernelError::DegenerateStrip { section: 0, curve: 0, column: true })).unwrap();
        assert_eq!(
            column,
            "curve 1 of every section lies on one straight line, so the loft through the sections' own curves would have a strip with no area"
        );
    }

    /// Several seams that don't blend together (#24347): the refusal names the first seam whose
    /// blend does not fit alone, by its middle to a thousandth of a mm (no "-0" for a coordinate
    /// a hair below zero), without that seam's own largest fit but with the one for all the seams,
    /// and stays a refusal as too large; when each fits alone, it says so.
    #[test]
    fn seams_that_do_not_blend_together_are_named() {
        let body = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let picks = one_edge_seams(&[Vec3::new(-4.0, 3.0, -0.0004), Vec3::new(4.0, 2.9996, 0.25)]);
        let together = || too_large("the radius is too large; the largest radius that fits is 1.2 mm");
        let second = blend_refusing(|p| p.iter().any(|q| q.x > 0.0));
        let err = seam_that_does_not_fit(&body, &second, &picks, together());
        assert!(matches!(err, DocError::Kernel(kernel::KernelError::TooLarge(_))), "{err:?}");
        let err = err.to_string();
        assert!(err.contains("the blend of the seam through [4, 3, 0.25] mm does not fit (the radius is too large)"), "{err}");
        assert!(
            err.contains("all 2 seams together: the radius is too large; the largest radius that fits is 1.2 mm") && !err.contains("9 mm"),
            "{err}"
        );
        let first = blend_refusing(|p| p.iter().any(|q| q.x < 0.0));
        let err = seam_that_does_not_fit(&body, &first, &picks, together()).to_string();
        assert!(err.contains("the seam through [-4, 3, 0] mm"), "{err}");
        let only_together = blend_refusing(|p| p.len() > 1);
        let err = seam_that_does_not_fit(&body, &only_together, &picks, together()).to_string();
        assert!(err.contains("the blends of the 2 seams don't build together, though each builds alone: the radius is too large"), "{err}");
    }

    /// Only a blend that does not build is put down to a seam: a bad parameter or an expression
    /// is not (it is returned as it is, naming no seam).
    #[test]
    fn only_a_blend_that_does_not_build_is_put_down_to_a_seam() {
        assert!(does_not_fit(&too_large("too large")));
        assert!(does_not_fit(&DocError::Kernel(kernel::KernelError::Failed("blend".into()))));
        // A failed call of the kernel's wrapper (the blend failed in SMLib) is a blend that does
        // not build too, and naming its seam keeps the wrapper's words.
        let wrapper = || {
            let error = kernel::api::CallError { words: "the blend failed (status 1001)".into(), operation_failed: true, offset: None, face: None };
            DocError::Kernel(kernel::KernelError::Wrapper { call: "SMLib fillet: operation".into(), error, note: String::new() })
        };
        assert!(does_not_fit(&wrapper()));
        let body = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let picks = one_edge_seams(&[Vec3::new(-4.0, 3.0, 0.0), Vec3::new(4.0, 3.0, 0.0)]);
        let fails = |b: &kernel::Body, p: &[Vec<Vec3>], _: bool| if p.iter().flatten().any(|q| q.x > 0.0) { Err(wrapper()) } else { Ok(b.clone()) };
        let err = seam_that_does_not_fit(&body, &fails, &picks, wrapper()).to_string();
        assert!(err.contains("the seam through [4, 3, 0] mm does not fit (SMLib fillet: operation: the blend failed (status 1001))"), "{err}");
        assert!(!does_not_fit(&DocError::Invalid("chamfer sizes must be positive".into())));
        assert!(!does_not_fit(&DocError::Expr("no parameter `d2`".into())));
    }

    /// The refusal for several seams keeps the failure code of the blend of them all, though the
    /// blends tried alone fail after it with codes of their own: the feature's failure keeps the
    /// code of the call it made (#24567's review). A blend tried alone that fails for another
    /// reason is returned with its own code.
    #[test]
    fn a_refusal_across_seams_keeps_the_code_of_the_blend_of_them_all() {
        kernel::failure::clear();
        let code =
            |kind: u16, operation: &str| kernel::ErrorCode { call: "blend".into(), kind, operation: operation.into(), class: "refusal".into() };
        let coded = |e: kernel::KernelError, c: kernel::ErrorCode| DocError::Kernel(kernel::failure::with_code(e, Some(c)));
        let code_of = |e: &DocError| match e {
            DocError::Kernel(e) => kernel::failure::code_for(e),
            _ => None,
        };
        let (all, alone, other) = (code(6, "blend::all_seams"), code(7, "blend::one_seam"), code(8, "blend::bad_input"));
        // Refused as too large, or failed in the kernel's wrapper (reworded as a failure).
        let refused = || coded(kernel::KernelError::TooLarge("the radius is too large; the largest radius that fits is 1.2 mm".into()), all.clone());
        let wrapper = || {
            let error = kernel::api::CallError { words: "the blend failed (status 1001)".into(), operation_failed: true, offset: None, face: None };
            coded(kernel::KernelError::Wrapper { call: "SMLib fillet: operation".into(), error, note: String::new() }, all.clone())
        };
        let body = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let picks = one_edge_seams(&[Vec3::new(-4.0, 3.0, 0.0), Vec3::new(4.0, 3.0, 0.0)]);
        // The seam on the side `x > 0` says (the second, or the first) does not fit alone either,
        // with its own code; or every seam fits alone.
        let failing_where = |right: bool| {
            let alone = alone.clone();
            move |b: &kernel::Body, p: &[Vec<Vec3>], _: bool| {
                if p.iter().flatten().any(|q| (q.x > 0.0) == right) {
                    Err(coded(kernel::KernelError::TooLarge("the radius is too large; the largest radius that fits is 9 mm".into()), alone.clone()))
                } else {
                    Ok(b.clone())
                }
            }
        };
        let (second, first) = (failing_where(true), failing_where(false));
        let each_alone = |b: &kernel::Body, _: &[Vec<Vec3>], _: bool| Ok(b.clone());
        for together in [&refused as &dyn Fn() -> DocError, &wrapper] {
            for (round, says) in [
                (&second as SeamBlend<'_>, "the seam through [4, 3, 0] mm"),
                (&first, "the seam through [-4, 3, 0] mm"),
                (&each_alone, "each builds alone"),
            ] {
                let err = seam_that_does_not_fit(&body, round, &picks, together());
                assert!(err.to_string().contains(says), "{err}");
                assert!(matches!(&err, DocError::Kernel(kernel::KernelError::TooLarge(_) | kernel::KernelError::Failed(_))), "{err:?}");
                assert_eq!(code_of(&err), Some(all.clone()), "{err}");
            }
        }
        // A blend of them all with no code of its own takes none, not a seam's tried alone.
        let uncoded = || too_large("the radius is too large; the largest radius that fits is 1.2 mm");
        let err = seam_that_does_not_fit(&body, &second, &picks, uncoded());
        assert_eq!(code_of(&err), None, "{err}");
        // A blend tried alone that is refused for its input, not its size: returned with its code.
        let bad = |b: &kernel::Body, p: &[Vec<Vec3>], _: bool| {
            if p.len() == 1 { Err(coded(kernel::KernelError::Invalid("bad input".into()), other.clone())) } else { Ok(b.clone()) }
        };
        let err = seam_that_does_not_fit(&body, &bad, &picks, refused());
        assert!(matches!(&err, DocError::Kernel(kernel::KernelError::Invalid(why)) if why == "bad input"), "{err:?}");
        assert_eq!(code_of(&err), Some(other.clone()));
        kernel::failure::clear();
    }

    /// A wall 2 thick (a 30 x 2 x 10 box) and the middles of its two top edges, whose fillet of
    /// radius 1.5 fails in the kernel (the two rounds overlap on the top, 2 wide), which records
    /// its code.
    fn thin_wall() -> (kernel::Body, [Vec3; 2]) {
        let body = kernel::box_solid(Vec3::ZERO, Vec3::new(30.0, 2.0, 10.0)).unwrap();
        (body, [Vec3::new(15.0, 0.0, 10.0), Vec3::new(15.0, 2.0, 10.0)])
    }

    /// A seam's blend tried alone that fails in the kernel after the blend of all the seams, as
    /// that one did (the same fillet again): its failure, an error of its own, replaces the
    /// kernel's record of the first.
    fn fails_again(b: &kernel::Body, _: &[Vec<Vec3>], _: bool) -> Result<kernel::Body> {
        Ok(kernel::fillet(b, &thin_wall().1, 1.5)?)
    }

    /// As above, with the code the kernel itself records for its last failed call (none kept by
    /// hand): the fillet of both top edges of the thin wall fails, then a seam's blend tried
    /// alone fails after it. The feature's failure code is the one the kernel recorded for the
    /// fillet of both (without the code read first: none, as the reworded refusal is no error
    /// the kernel's last failure was kept with).
    #[test]
    fn a_refusal_across_seams_keeps_the_kernels_code_of_the_blend_of_them_all() {
        kernel::failure::clear();
        let (body, picks) = thin_wall();
        let together = kernel::fillet(&body, &picks, 1.5).unwrap_err();
        let all = kernel::failure::last().expect("the fillet of both edges records its code");
        assert_eq!(kernel::failure::code_for(&together), Some(all.clone()), "{together:?}");
        let err = seam_that_does_not_fit(&body, &fails_again, &one_edge_seams(&picks), DocError::Kernel(together));
        assert!(err.to_string().contains("the seam through [15, 0, 10] mm does not fit"), "{err}");
        assert_eq!(super::super::feature_failure_code(&err), Some(all), "{err}");
        kernel::failure::clear();
    }

    /// A refusal of all the seams that carried no code takes none, though its words hold those
    /// of the seam's blend tried alone, whose code the kernel recorded last.
    #[test]
    fn a_refusal_across_seams_without_a_code_takes_none_of_a_seam_tried_alone() {
        kernel::failure::clear();
        let (body, picks) = thin_wall();
        let uncoded = DocError::Kernel(kernel::KernelError::TooLarge("the rounds don't fit together".into()));
        let err = seam_that_does_not_fit(&body, &fails_again, &one_edge_seams(&picks), uncoded);
        assert!(err.to_string().contains("the seam through [15, 0, 10] mm does not fit"), "{err}");
        assert_eq!(super::super::feature_failure_code(&err), None, "{err}");
        kernel::failure::clear();
    }

    /// A variable round of two edges that neither one blend after the other nor one blend of both
    /// builds (#29650): the failure is the first blend's, in its words and with its code, though
    /// the blend of both fails in the kernel after it.
    #[test]
    fn a_variable_round_of_two_edges_keeps_the_first_blends_failure() {
        kernel::failure::clear();
        let (body, picks) = thin_wall();
        let start = Vec3::new(0.0, 0.0, 10.0);
        let law = kernel::RadiusSpline::of_points(&[(0.0, 2.5), (1.0, 3.0)], false).unwrap();
        let input = Traced::unnamed(body.clone());
        let first = law_in_turns(input.clone(), &picks, start, &law, false, &mut None).expect_err("wider than the wall");
        let code = super::super::feature_failure_code(&first);
        assert!(code.is_some(), "{first}");
        kernel::failure::clear();
        assert!(law_in_one_blend(&body, &picks, start, &law, false).is_err(), "wider than the wall");
        kernel::failure::clear();
        let err = law_by_law(input, &picks, start, &law, false, &mut None).expect_err("wider than the wall");
        assert_eq!(err.to_string(), first.to_string());
        assert_eq!(super::super::feature_failure_code(&err), code, "{err}");
        kernel::failure::clear();
    }

    /// Where both build, two edges that don't meet come to the same body in one blend as one after
    /// the other (#29650): the same volume and faces, each edge with its own whole law.
    #[test]
    fn a_variable_round_of_two_edges_in_one_blend_is_the_one_in_turns() {
        let (body, picks) = thin_wall();
        let start = Vec3::new(0.0, 0.0, 10.0);
        let law = kernel::RadiusSpline::of_points(&[(0.0, 0.3), (1.0, 0.6)], false).unwrap();
        let (turns, _) = law_in_turns(Traced::unnamed(body.clone()), &picks, start, &law, false, &mut None).unwrap();
        let one = law_in_one_blend(&body, &picks, start, &law, false).unwrap().expect("two chains");
        let volume = |b: &kernel::Body| kernel::measure(b).unwrap().volume;
        assert!((volume(&one) - volume(&turns)).abs() < 1e-9, "{} against {}", volume(&one), volume(&turns));
        assert_eq!(one.face_count(), turns.face_count());
    }

    /// Lines drawn over two chords of a spline known only by points keep their corner: the spline
    /// is no part of the section. Picked itself, by curve or as a profile, its joints are none.
    #[test]
    fn only_a_section_s_own_curves_have_chords() {
        use solidcraft_sketch::CurveKind;
        let mut sketch = solidcraft_sketch::Sketch::default();
        // a weighted cubic that is no conic has no exact pieces
        let pts: Vec<usize> = (0..4)
            .map(|i| {
                let a = f64::from(i);
                sketch.add_point(Vec2::new(40.0 * a.det_cos(), 40.0 * a.det_sin()), None).unwrap()
            })
            .collect();
        let ends = (pts[0], pts[3]);
        let nurbs = solidcraft_sketch::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 0.5, 1.0] };
        let kind = CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() };
        let spline = sketch.add_curve(kind, Some("spline")).unwrap();
        sketch.add_line_pts(ends.1, ends.0, Some("base")).unwrap();
        let count = sketch.segs(spline).len();
        assert!(sketch.exact_segs(spline).is_none() && count > 12, "{count} chords");
        let solved = |sketch: &solidcraft_sketch::Sketch| SolvedSketch {
            feature: 1,
            name: "S".into(),
            plane: Plane::XY,
            sketch: sketch.clone(),
            report: solidcraft_sketch::solve(&mut sketch.clone()),
            profiles: solidcraft_sketch::find_profiles(sketch),
            profiles_3d: Vec::new(),
            ends: Default::default(),
            guessed_side_names: false,
        };
        let smooth = |ss: &SolvedSketch, profiles: Option<ProfileSel>, curves: &[&str]| {
            let curves = curves.iter().map(|c| c.to_string()).collect();
            let sec = SheetSection { sketch: crate::SketchId(1), profiles, curves, body: None, edges: Vec::new() };
            let chains = sheet_chains(ss, section_profiles(&sec), &sec.curves, false).unwrap();
            section_chords(ss, &sec, &chains[0], false).unwrap().into_iter().filter(|c| *c).count()
        };
        let alone = solved(&sketch);
        assert_eq!(smooth(&alone, None, &["spline", "base"]), count - 1);
        assert_eq!(smooth(&alone, None, &[]), count - 1, "every profile");
        assert_eq!(smooth(&alone, Some(ProfileSel::Indices { indices: vec![0] }), &[]), count - 1);

        let (one, two) = (sketch.segs(spline)[5], sketch.segs(spline)[6]);
        let corners = [one.start(), one.end(), two.end()].map(|p| sketch.add_point(p, None).unwrap());
        for (i, id) in ["first", "second", "third"].into_iter().enumerate() {
            sketch.add_line_pts(corners[i], corners[(i + 1) % 3], Some(id)).unwrap();
        }
        assert_eq!(smooth(&solved(&sketch), None, &["first", "second", "third"]), 0);
    }

    /// Each side of a sheet keeps its name when the sheet is read in another frame, turned or mirrored,
    /// though the move may number the edges anew and run round them the other way (#40131). Five sides,
    /// none the mirror image of another.
    #[test]
    fn a_sheet_in_another_frame_keeps_the_names_of_its_sides() {
        let corners = [[0.0, 0.0], [90.0, 5.0], [100.0, 40.0], [60.0, 70.0], [-10.0, 50.0]].map(|[x, y]| Vec2::new(x, y));
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let body = kernel::patch_region(&plane, &Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }).unwrap();
        let rim_anchor = source_edge(&body, &plane, &Seg2::Line { a: corners[1], b: corners[2] }, "l2".into());
        assert!(rim_anchor.is_some());
        let sheet = ModelBody { rim_anchor, ..ModelBody::traced_new("Sheet".into(), numbered(body), 7) };
        let turned = crate::rigid(Vec3::new(5.0, -3.0, 11.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 2.0), 2.0);
        let mirrored = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [4.0, 0.0, 0.0, 1.0]];
        for m in [turned, mirrored, crate::mat_mul(&turned, &mirrored)] {
            let placed = ModelBody::new("Sheet".into(), kernel::transform_matrix(&sheet.body, m).unwrap(), 7);
            let framed = super::super::in_frame(&sheet, &m, &placed);
            let moved = super::super::moved_in_place(&sheet, placed.body.clone(), &m);
            for there in [&framed, &moved] {
                for edge in 0..5 {
                    let name = crate::naming::edge_name_index(&sheet).rim_name(edge).unwrap().clone();
                    let now = crate::naming::edge_name_index(there).find_exact(&name).unwrap_or_else(|| panic!("{name} is lost in {m:?}"));
                    let was = crate::apply_point(&m, kernel::edge_middle(&sheet.body, edge).unwrap().unwrap());
                    let at = kernel::edge_middle(&there.body, now).unwrap().unwrap();
                    assert!(at.dist(was) < 1e-9, "{name}: {at:?}, not {was:?}");
                }
            }
        }
    }

    /// #41737: `round_the_seam` tries `with_seam_ends_apart` (which skips whole-body reference
    /// checks) only when the blend failed to fit, never when the whole-body check refused the
    /// input as invalid (such as a two-distance chamfer whose reference swaps sides along a seam).
    #[test]
    fn round_the_seam_does_not_bypass_invalid_refusal_via_seam_ends_apart() {
        let rect = |u0: f64, v0: f64, u1: f64, v1: f64| Region2 {
            outer: cad_values::Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]),
            holes: Vec::new(),
        };
        let floor = kernel::patch_region(&Plane::XY, &rect(-10.0, -5.0, 30.0, 5.0)).unwrap();
        let wall = kernel::patch_region(&Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }, &rect(0.0, 0.0, 20.0, 10.0)).unwrap();
        let (tf, tw) = kernel::mutual_trim(
            &floor,
            &wall,
            kernel::TrimKeep::Side(Vec3::new(10.0, 3.0, 0.0)),
            kernel::TrimKeep::Side(Vec3::new(10.0, 0.0, 5.0)),
            false,
        )
        .unwrap();
        let sewn = kernel::stitch(&[&tf, &tw], 0.0).unwrap();
        // Confirm `seam_ends_set_apart` would actually split this sewn body if reached.
        assert!(kernel::seam_ends_set_apart(&sewn).unwrap().is_some());
        let traced = Traced::unnamed(sewn);
        let called_apart = std::cell::Cell::new(false);
        let refuse_whole = |body: &kernel::Body, _seams: &[Vec<Vec3>], whole: bool| {
            if whole {
                Err(DocError::Invalid("reference swaps sides".into()))
            } else {
                called_apart.set(true);
                Ok(body.clone())
            }
        };
        let err = round_the_seam(&traced, &refuse_whole).unwrap_err();
        assert!(!called_apart.get(), "with_seam_ends_apart must not run on DocError::Invalid");
        assert!(matches!(err, DocError::Invalid(ref why) if why == "reference swaps sides"), "{err:?}");
    }
}
