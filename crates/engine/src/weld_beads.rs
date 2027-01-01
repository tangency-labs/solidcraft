//! Weld beads in the view: each saved weld's bead bodies, built from its record on the model as
//! it is now (so they follow moved parts), weld blue. Display only: no timeline feature, no body
//! of the design, never saved. Hiding a weld (its eye in the Welds folder) is not saved either.
//! A weld converted to bodies (`weld.to_bodies`) draws none: its bodies are copies, saved as any.
use crate::Session;
use cad_geom::det::DetMath;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::{WeldPick, WeldSettings};
use solidcraft_doc::weld_build::{BuiltWeld, WeldBuildRefusal, WeldNotice, WeldTask};
use solidcraft_doc::{Mat, ModelBody, ModelState, apply_point};
use solidcraft_geom::Aabb3;
use solidcraft_kernel::api::record::Vec3;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

pub use cad_geom::strip::{Strips, dome, strips};

/// What a bead's own mesh does not tell of how its process's texture lies on it ([`along`]).
pub struct Course {
    /// The path the texture runs along, where the bead's faces do not tell it ([`run_of`]).
    run: Option<cad_geom::strip::Course>,
    /// The parts a deep fillet's root is fused into, each with its box ([`fused_into`]).
    parts: Vec<(Aabb3, Body)>,
}

/// Where the texture of the bead drawn as `mesh` lies, with its `course`. The faces of a root fused
/// into the parts, the curved ones that lie for the most part in them, get none (W137): no process
/// marks the metal in there, and the face over them is laid out as if they were not there.
pub fn along(mesh: &solidcraft_geom::Mesh, course: &Course) -> Strips {
    if let Some(run) = &course.run {
        return cad_geom::strip::along(mesh, run);
    }
    let in_a_part = |p: Vec3| {
        course.parts.iter().any(|(bounds, part)| {
            !apart(bounds, &Aabb3 { min: p, max: p }, 0.0) && part.classify_point(p).is_ok_and(|c| c != solidcraft_kernel::PointClass::Outside)
        })
    };
    cad_geom::strip::strips_without(mesh, |points| 2 * points.iter().filter(|p| in_a_part(**p)).count() > points.len())
}

/// The colour the beads of `settings` are shown in ([`solidcraft_doc::weld_process::bead_colour`]):
/// the weld's own (W68), else the `standard` one, weld blue where none is set.
fn shown_colour(settings: &WeldSettings, standard: Option<[u8; 3]>) -> Option<[f32; 3]> {
    Some(solidcraft_doc::weld_process::bead_colour(settings, standard).map(|c| f32::from(c) / 255.0))
}

/// Give `beads` the colour a weld of `settings` is shown in.
fn paint(beads: &mut Result<Vec<ModelBody>, String>, settings: &WeldSettings, standard: Option<[u8; 3]>) {
    let colour = shown_colour(settings, standard);
    for bead in beads.iter_mut().flatten() {
        bead.body = bead.body.clone().with_color(colour);
    }
}

/// `settings` without what no builder reads: how the beads look (their colour, their texture on or
/// off), the symbol's look and what only its tail or the lists say (W120). Two welds alike in the
/// rest have the same beads, recoloured and not built again.
fn shape_of(settings: &WeldSettings) -> WeldSettings {
    WeldSettings {
        bead_colour: None,
        plain_texture: false,
        symbol_look: None,
        field_weld: false,
        tail_text: None,
        wps: None,
        filler: None,
        ndt: None,
        density: None,
        ..settings.clone()
    }
}

/// The settings of a weld that stands while its look is edited ([`Session::weld_stands`]): `saved`,
/// whose beads it keeps, with the look `asked` for ([`shape_of`]'s fields). The saved numbers stay,
/// so many edits each too small to build again do not add up to a size its beads do not have. A
/// pick keeps its saved name and takes the source asked for with it.
pub(crate) fn look_of(saved: &WeldSettings, asked: &WeldSettings) -> WeldSettings {
    let mut kept = WeldSettings {
        bead_colour: asked.bead_colour,
        plain_texture: asked.plain_texture,
        symbol_look: asked.symbol_look.clone(),
        field_weld: asked.field_weld,
        tail_text: asked.tail_text.clone(),
        wps: asked.wps.clone(),
        filler: asked.filler.clone(),
        ndt: asked.ndt.clone(),
        density: asked.density,
        tangent_chain: asked.tangent_chain,
        ..saved.clone()
    };
    for (group, picks) in &mut kept.picks {
        for (pick, asked) in picks.iter_mut().zip(asked.picks.get(group).into_iter().flatten()) {
            if asked.source.is_some() {
                pick.source = asked.source.clone();
            }
        }
    }
    kept
}

/// Whether `asked`, an edited weld's settings as the Weld panel sends them, are those of `saved` but
/// for its look ([`shape_of`]): the picks' saved names, which the panel does not send, are not
/// compared, and a length only to what its text in the panel rounds away.
fn same_weld(saved: &WeldSettings, asked: &WeldSettings) -> bool {
    use serde_json::Value;
    fn alike(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64().zip(y.as_f64()).is_some_and(|(x, y)| (x - y).abs() <= 1e-4),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| alike(x, y)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, x)| y.get(k).is_some_and(|y| alike(x, y))),
            _ => a == b,
        }
    }
    let plain = |s: &WeldSettings| {
        let mut s = shape_of(s);
        // (a part's edges are picked with their chain already; a sketch's curves are not)
        s.tangent_chain &= s.path.is_some();
        for pick in s.picks.values_mut().flatten() {
            (pick.name, pick.from_edges, pick.source) = (None, None, None);
        }
        serde_json::to_value(s).ok()
    };
    plain(saved).zip(plain(asked)).is_some_and(|(a, b)| alike(&a, &b))
}

/// The beads of the welds, kept while the model and the welds stay as they were.
#[derive(Default)]
pub struct WeldBeads {
    /// Welds whose beads are hidden.
    hidden: BTreeSet<u64>,
    /// The Welds folder's eye is closed: no bead is drawn.
    folder_hidden: bool,
    /// The colour of beads without one of their own ([`Session::set_standard_bead_colour`]).
    standard: Option<[u8; 3]>,
    /// Per weld: what its beads were built from, and the beads or why there are none.
    built: BTreeMap<u64, Built>,
    /// The last world shown with beads: the world, the welds drawn, and the result (the same Arc
    /// while nothing changes, so the view's caches see the same state).
    shown: Option<(Weak<ModelState>, Vec<u64>, Arc<ModelState>)>,
    /// Beads are being built on a thread of their own ([`Session::with_weld_beads_soon`]).
    building: bool,
    /// The beads the weld tool last previewed: the model and the weld they were built from.
    /// Placing exactly that weld on that model takes them as they are ([`Session::keep_weld_preview`]).
    previewed: Kept,
    /// What the builder told of the previewed beads, kept with them when they are placed.
    previewed_notices: Arc<[WeldNotice]>,
    /// The previewed beads being measured off the window thread ([`Session::keep_weld_preview`]),
    /// by their solids.
    measuring: Option<Vec<usize>>,
    /// The beads last measured so, by their solids: their [`region`] and what they touch.
    measured: Option<(Vec<usize>, Reach)>,
    /// The weld the weld tool is still working out, and what can be shown of it so far
    /// ([`Session::keep_weld_draft`]).
    drafted: Kept,
    /// The weld the weld tool last previewed that was refused, on that model, and why
    /// ([`Session::keep_weld_refusal`]).
    refused: Kept,
    refused_why: String,
    /// Welds placed before their beads were worked out.
    early: BTreeSet<u64>,
    /// The beads welds had before the ones in `built`, the newest last, at most one per weld: an
    /// undo takes them back with no build.
    before: Vec<(u64, Built)>,
    /// What the user is still to be told of those.
    news: Vec<WeldNews>,
    /// Welds sized by expressions that cannot take their parameters' values now, each with why
    /// ([`Session::weld_not_following`]).
    not_following: BTreeMap<u64, String>,
}

/// How many welds' beads are kept for an undo ([`WeldBeads::before`]).
const EARLIER: usize = 256;

impl WeldBeads {
    /// Keep `built` as the beads of weld `id`, and the ones it had for an undo.
    fn keep(&mut self, id: u64, built: Built) {
        if let Some(old) = self.built.insert(id, built) {
            self.set_aside(id, old);
        }
    }

    /// Keep `old`, beads weld `id` had, for an undo. (Not an early weld's stand-in, nor the last good
    /// beads of one that does not build.)
    fn set_aside(&mut self, id: u64, old: Built) {
        if old.failed.is_some() || old.region.is_none() || old.beads.is_err() {
            return;
        }
        self.before.retain(|(of, _)| *of != id);
        if self.before.len() >= EARLIER {
            self.before.remove(0);
        }
        self.before.push((id, old));
    }

    /// Let go of the kernel forms of every bead held here (CodeRabbit on #29046: a tab sent to the
    /// background lets go of its beads' forms with its parts'; they come back when used again).
    /// The model's state holds no bead, so the model's own release does not reach them.
    pub(crate) fn take_kernel_forms(&self, out: &mut Vec<solidcraft_kernel::LetGoForm>) {
        for built in self.built.values().chain(self.before.iter().map(|(_, built)| built)) {
            for bead in built.beads.iter().flatten() {
                bead.body.take_kernel_form(out);
            }
        }
        if let Some((_, _, shown)) = &self.shown {
            for b in &shown.bodies {
                b.body.take_kernel_form(out);
            }
        }
        for (_, _, beads) in [&self.previewed, &self.drafted, &self.refused].into_iter().flatten() {
            for bead in beads {
                bead.take_kernel_form(out);
            }
        }
    }
}

/// What became of a weld placed before its beads were worked out, by its name.
#[derive(Clone, Debug, PartialEq)]
pub enum WeldNews {
    Placed(String),
    Ready(String),
    /// Why it has no bead.
    Failed(String, String),
}

/// A weld's boxes ([`region`]) and the parts its beads touch ([`touched`]).
type Reach = (Option<Vec<Aabb3>>, BTreeSet<String>);

/// How many edges previewed beads may have and still be measured as they are placed: more are
/// measured off the window thread, before (W121: Done on one long chain held the window).
const MANY_EDGES: usize = 64;

/// Says the previewed beads are measured when their thread ends, however it ends.
struct Measuring(Arc<Mutex<WeldBeads>>, Vec<usize>);

impl Drop for Measuring {
    fn drop(&mut self) {
        if let Ok(mut held) = self.0.lock()
            && held.measuring.as_ref() == Some(&self.1)
        {
            held.measuring = None;
        }
    }
}

/// The solids of `beads`: the same for beads placed as they were previewed.
fn solids(beads: &[Body]) -> Vec<usize> {
    beads.iter().map(Body::solid_id).collect()
}

/// Beads the weld tool made, with the model and the weld they were made from.
type Kept = Option<(Weak<ModelState>, WeldSettings, Vec<Body>)>;

/// The beads `kept` holds, when they were made for `settings` on `world`, and the `start` picks
/// they were made with. The groove counts (a butt's gap limit is the groove's: a square on a 6 mm
/// gap builds where a V is refused); a start the preview chose afresh does not, which the weld
/// asked for has not got yet.
fn made_for(kept: &Kept, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<(Vec<Body>, Option<Vec<WeldPick>>)> {
    let (built_on, built_from, beads) = kept.as_ref()?;
    let start = built_from.picks.get("start").cloned();
    let same = {
        let mut built_from = shape_of(built_from);
        if !settings.picks.contains_key("start") {
            built_from.picks.remove("start");
        }
        built_from == shape_of(settings)
    };
    // a world placed or evaluated again with every part the very same shape builds the same beads:
    // taken by shape, not only by identity, or Done built them again on the window thread (F9)
    let on_world = |w: Arc<ModelState>| {
        Arc::ptr_eq(&w, world) || (changed(&w, world).is_empty() && solidcraft_doc::weld_path::same_float_path(settings, &w, world))
    };
    (same && built_on.upgrade().is_some_and(on_world)).then(|| (beads.clone(), start))
}

struct Built {
    /// The world the beads were built on or carried to (held: a later world is compared with it).
    model: Arc<ModelState>,
    settings: WeldSettings,
    name: String,
    beads: Result<Vec<ModelBody>, String>,
    /// Why the weld does not build on `model` when `beads` are its last good ones, kept to draw
    /// it (Q24): none when they were built there. Such beads are never converted to bodies.
    failed: Option<String>,
    /// What the builder told of the beads ([`Session::weld_notices`]): the playground lays no
    /// beads on the model, so the model keeps none of them.
    notices: Arc<[WeldNotice]>,
    /// The path its beads' texture runs along ([`course`]).
    course: Option<Arc<Course>>,
    /// The boxes of the weld's parts, its fixed points and its beads on `model` ([`region`]),
    /// measured as the beads are kept, off the window thread when they were built there; `None`:
    /// any change builds the weld again.
    region: Option<Vec<Aabb3>>,
    /// Later worlds already found [`untouched`] for these beads: the view draws an opened
    /// design's own picture, never the world they were built on, and comparing every body of it
    /// for every weld at every frame held the window thread (pg-merge, 17 Dec).
    seen: Vec<Weak<ModelState>>,
    /// The parts of `model` the beads touch besides the picked ones ([`touched`]); the design ties
    /// them ([`solidcraft_doc::Document::weld_touches`]).
    touches: BTreeSet<String>,
}

/// The parts of `model` that the beads of a weld touch, by name, besides the parts its picks name:
/// every weld ties every part its beads touch (18 Dec), a spot picked on its top sheet the sheet
/// under it, a fillet the third part its bead runs onto. A part touches where a point along a
/// bead's edges lies within a built bead's accuracy of its faces or inside it: exact faces, no
/// meshes.
fn touched(settings: &WeldSettings, model: &ModelState, beads: &Result<Vec<ModelBody>, String>) -> BTreeSet<String> {
    let picked: BTreeSet<&str> = settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
    let Ok(beads) = beads else { return BTreeSet::new() };
    let reach = solidcraft_doc::weld_tolerance::ACCURACY;
    let mut out = BTreeSet::new();
    for bead in beads {
        let Ok(around) = bead.body.exact_bounds() else { continue };
        let points: Vec<Vec3> = (0..bead.body.edge_count())
            .filter_map(|e| bead.body.edge_curve(e))
            .flat_map(|c| {
                let span = c.interval();
                let (a, b) = (span[0], span[1]);
                [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().filter_map(move |s| c.point(a + s * (b - a)))
            })
            .collect();
        for part in &model.bodies {
            if out.contains(&part.name) || picked.contains(part.name.as_str()) || part.body.exact_bounds().is_ok_and(|b| apart(&b, &around, reach)) {
                continue;
            }
            let meets = |p: &Vec3| {
                part.body.face_and_dist_at(*p, reach).is_some()
                    || part.body.classify_point(*p).is_ok_and(|c| c == solidcraft_kernel::PointClass::Inside)
            };
            if points.iter().any(meets) {
                out.insert(part.name.clone());
            }
        }
    }
    out
}

/// How many later worlds a weld's beads remember as untouched ([`Built::seen`]).
const SEEN_WORLDS: usize = 4;

/// How far clear of a weld, its parts and its beads a changed part must stay for the weld to be
/// kept as built: twice the reach joints are found within, room for every part a builder looks
/// at beside its picks.
const CLEAR_MM: f64 = 2.0 * solidcraft_doc::weld_joints::DEFAULT_REACH_MM;

/// Whether `built` still holds the beads of its weld on the model `now`: built on it, or on one
/// where every part that changed since (moved, edited, added, removed) stands more than
/// [`CLEAR_MM`] clear of the weld's parts, its fixed points and its beads. Moving one part then
/// builds again only the welds near it (weld playground 4d: a move built every weld again).
fn untouched(built: &Built, now: &Arc<ModelState>) -> bool {
    if Arc::ptr_eq(&built.model, now) {
        return true;
    }
    if !solidcraft_doc::weld_path::same_float_path(&built.settings, &built.model, now) {
        return false;
    }
    let changed = changed(&built.model, now);
    if changed.is_empty() {
        return true;
    }
    let Some(region) = &built.region else { return false };
    changed.iter().all(|c| clear(&c.body, region))
}

/// The bodies that changed from `before` to `now` (moved, edited, added, removed): each as it is
/// now, or as it was where it is gone.
fn changed<'a>(before: &'a ModelState, now: &'a ModelState) -> Vec<&'a ModelBody> {
    // (by name once: asked for every weld after every change)
    let (was, is) = (before.bodies_by_name(), now.bodies_by_name());
    now.bodies
        .iter()
        .filter(|b| was.get(b.name.as_str()).is_none_or(|old| !old.body.same_shape(&b.body)))
        .chain(before.bodies.iter().filter(|b| is.get(b.name.as_str()).is_none_or(|new| !new.body.same_shape(&b.body))))
        .collect()
}

/// Whether `body` stands more than [`CLEAR_MM`] clear of every box of `region`.
fn clear(body: &Body, region: &[Aabb3]) -> bool {
    body.exact_bounds().ok().is_some_and(|c| region.iter().all(|r| apart(r, &c, CLEAR_MM)))
}

/// `built` carried to `now` (#24180, a weldment moved as one): where every part its weld names
/// moved by one rigid motion ([`solidcraft_doc::weld_beads::carried_motion`]) and every other part
/// that changed stands clear of the weld both where it stood and where it goes, its beads moved
/// by that motion, with no build. `None`: build it.
fn carry(built: &Built, now: &Arc<ModelState>, standard: Option<[u8; 3]>) -> Option<Built> {
    let m = solidcraft_doc::weld_beads::carried_motion(&built.settings, &built.model, now)?;
    let (Some(was), Ok(beads)) = (&built.region, &built.beads) else { return None };
    let region: Vec<Aabb3> = was.iter().map(|r| moved_box(r, &m)).collect();
    let parts: BTreeSet<&str> = built.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
    let others = changed(&built.model, now);
    if !others.iter().filter(|b| !parts.contains(b.name.as_str())).all(|b| clear(&b.body, was) && clear(&b.body, &region)) {
        return None;
    }
    // a part the beads lay on that no pick names and the move left standing (SY20: the plate
    // under a moved web, the pick an edge of the web): the beads no longer meet it, built again
    let changed_names: BTreeSet<&str> = others.iter().map(|b| b.name.as_str()).collect();
    let bead_boxes: Vec<Aabb3> = beads.iter().filter_map(|b| b.body.exact_bounds().ok()).collect();
    let left_standing = |b: &&ModelBody| !parts.contains(b.name.as_str()) && !changed_names.contains(b.name.as_str());
    // nor may one stand where the beads go: a build says that they run into it (#24180 W60)
    let bead_boxes: Vec<Aabb3> = bead_boxes.iter().flat_map(|b| [*b, moved_box(b, &m)]).collect();
    if now.bodies.iter().filter(left_standing).any(|b| b.body.exact_bounds().ok().is_none_or(|c| bead_boxes.iter().any(|r| !apart(r, &c, 0.0)))) {
        return None;
    }
    let moved = |b: &ModelBody| {
        solidcraft_kernel::place_matrix(&b.body, m)
            .ok()
            .map(|body| ModelBody::new(b.name.clone(), body.with_color(shown_colour(&built.settings, standard)), 0).drawn_from(b, &m))
    };
    let beads = beads.iter().map(moved).collect::<Option<Vec<_>>>()?;
    let course = built.course.as_ref().map(|c| {
        let run = c.run.as_ref().map(|run| {
            let up = apply_point(&m, run.up) - apply_point(&m, Vec3::ZERO);
            cad_geom::strip::Course { path: run.path.iter().map(|p| apply_point(&m, *p)).collect(), up, half: run.half }
        });
        Arc::new(Course { run, parts: fused_into(&built.settings, now) })
    });
    Some(Built {
        model: now.clone(),
        settings: built.settings.clone(),
        name: built.name.clone(),
        beads: Ok(beads),
        notices: built.notices.clone(),
        failed: built.failed.clone(),
        course,
        region: Some(region),
        seen: Vec::new(),
        touches: built.touches.clone(),
    })
}

/// The path a weld's texture runs along, for a weld whose bead is several bodies and lengths of one
/// run: a seam's. None for the others, whose beads tell it themselves ([`strips`]).
fn run_of(settings: &WeldSettings, model: &ModelState) -> Option<cad_geom::strip::Course> {
    let parts: Vec<(&str, &Body)> = model.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    if settings.weld_type != "seam" {
        return None;
    }
    let (path, up) = solidcraft_doc::weld_build::seam_run(settings, &parts)?;
    let half = settings.size.get("w")? / 2.0;
    Some(cad_geom::strip::Course { path: path.into_iter().map(Vec3::from).collect(), up: up.into(), half })
}

/// The [`Course`] of the weld `settings` on `model`; none where its beads tell all of it themselves.
fn course(settings: &WeldSettings, model: &ModelState) -> Option<Arc<Course>> {
    let (run, parts) = (run_of(settings, model), fused_into(settings, model));
    (run.is_some() || !parts.is_empty()).then(|| Arc::new(Course { run, parts }))
}

/// The parts of `model` the root of the fillet `settings` may lie in, each with its box: those at
/// its picks and beside them. Empty for a weld with no penetration given (s).
fn fused_into(settings: &WeldSettings, model: &ModelState) -> Vec<(Aabb3, Body)> {
    if settings.weld_type != "fillet" || !settings.size.contains_key("s") {
        return Vec::new();
    }
    let picked: BTreeSet<&str> = settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
    let boxed: Vec<(&ModelBody, Aabb3)> = model.bodies.iter().filter_map(|b| Some((b, b.body.exact_bounds().ok()?))).collect();
    let own: Vec<Aabb3> = boxed.iter().filter(|(b, _)| picked.contains(b.name.as_str())).map(|(_, bounds)| *bounds).collect();
    boxed.into_iter().filter(|(_, bounds)| own.iter().any(|o| !apart(o, bounds, CLEAR_MM))).map(|(b, bounds)| (bounds, b.body.clone())).collect()
}

/// The box round box `b` moved by `m`.
fn moved_box(b: &Aabb3, m: &Mat) -> Aabb3 {
    let mut out = Aabb3::EMPTY;
    for x in [b.min.x, b.max.x] {
        for y in [b.min.y, b.max.y] {
            for z in [b.min.z, b.max.z] {
                out.add(apply_point(m, Vec3::new(x, y, z)));
            }
        }
    }
    out
}

/// The boxes a weld of `settings` with `beads` takes on `model`: each picked part's, each fixed
/// point, each bead's. `None` when one cannot be measured, or there is none. Measured once per
/// build: asked on every change, the beads' exact boxes held the window thread (weld playground
/// 4d: 560 boxes, 771 ms, after one part moved).
fn region(settings: &WeldSettings, model: &ModelState, beads: &Result<Vec<ModelBody>, String>) -> Option<Vec<Aabb3>> {
    let bounds = |b: &Body| b.exact_bounds().ok();
    let mut region = Vec::new();
    for pick in settings.picks.values().flatten() {
        match (&pick.body, pick.point) {
            (Some(name), _) => region.push(model.body(name).and_then(|b| bounds(&b.body))?),
            (None, Some(p)) => region.push(Aabb3 { min: p.into(), max: p.into() }),
            (None, None) => return None,
        }
    }
    for bead in beads.iter().flatten() {
        region.push(bounds(&bead.body)?);
    }
    (!region.is_empty()).then_some(region)
}

/// Whether boxes `a` and `b` stand more than `gap` apart along some axis (false for a box that is
/// not finite).
fn apart(a: &Aabb3, b: &Aabb3, gap: f64) -> bool {
    a.min.x > b.max.x + gap
        || b.min.x > a.max.x + gap
        || a.min.y > b.max.y + gap
        || b.min.y > a.max.y + gap
        || a.min.z > b.max.z + gap
        || b.min.z > a.max.z + gap
}

/// How many bead points on a part left standing a carried weld watches, about: enough to see a gap
/// open anywhere along a run, few enough to measure at every step of a drag.
const TOES: usize = 32;

/// How far a point lies from a part's display mesh (`Mesh::nearest`, held without naming the
/// kernel's type: app crates add no path into solidcore).
type Distance = Box<dyn Fn(Vec3) -> f64 + Send + Sync>;

/// A shown weld that a move of some of its parts carries along (weld playground 4f): its beads as
/// last built, drawn moved with the parts, and what tells whether they still meet the parts the
/// move leaves standing.
pub struct CarriedWeld {
    pub beads: Vec<ModelBody>,
    /// Per part left standing: how far points lie from it, and the bead points on it with how far
    /// each lies from it before the move.
    standing: Vec<(Distance, Vec<(Vec3, f64)>)>,
    /// How much further from a part left standing a bead point may go: the weld's gap tolerance.
    gap: f64,
}

impl CarriedWeld {
    /// Whether the beads moved by `motion` still meet the parts left standing: no bead point on
    /// one of them goes more than the weld's gap tolerance further from it (or into it).
    /// Measured on the display meshes: a preview's colour, never the weld's build.
    pub fn fits(&self, motion: &Mat) -> bool {
        self.standing.iter().all(|(part, toes)| toes.iter().all(|(p, rest)| part(apply_point(motion, *p)) - rest <= self.gap))
    }
}

/// The gap past which a weld of `settings` joining `parts` is outside its tolerance: the silent
/// band of its standard (Q135, Q190), or the user's own; infinite where none applies.
fn gap_tolerance(settings: &WeldSettings, parts: &[&ModelBody]) -> f64 {
    use solidcraft_doc::weld_tolerance::{Deviation, Joint, Sizes};
    // shortcut: a tack takes a fillet's band and a laser or beam process (ISO 4063 51, 52) a
    // fusion weld's, whatever joint the builder finds; read the builder's joint when it reports one
    let beam = settings.process.as_deref().is_some_and(|p| p.starts_with("51") || p.starts_with("52"));
    let joint = match settings.weld_type.as_str() {
        "fillet" | "tack" => Joint::Fillet,
        "butt" => Joint::Butt,
        "edge" => Joint::Edge,
        "plug" => Joint::Plug,
        "spot" | "seam" if beam => Joint::Fusion,
        "spot" | "seam" => Joint::Resistance,
        "stud" => Joint::Stud,
        _ => Joint::Surfacing,
    };
    // shortcut: t is the thinnest part's thinnest box side, not its measured wall (a tube's
    // diameter); read the builder's thickness when the bead build reports it
    let t = parts
        .iter()
        .map(|b| {
            let bb = b.mesh_bounds();
            (bb.max.x - bb.min.x).min(bb.max.y - bb.min.y).min(bb.max.z - bb.min.z)
        })
        .fold(f64::INFINITY, f64::min);
    let a = settings.size.get("a").copied().or_else(|| settings.size.get("z").map(|z| z * std::f64::consts::FRAC_1_SQRT_2));
    let sizes = Sizes { t: if t.is_finite() { t } else { 0.0 }, a, ..Sizes::default() };
    let level = solidcraft_doc::weld_build::level(settings);
    settings.tolerance(joint, Deviation::Gap, sizes, level).map_or(f64::INFINITY, |band| band.silent)
}

/// `text`, a weld builder's message with its lengths in mm ("legs of 12.50 mm"), with each length
/// in `unit`, of `mm_per_unit` mm, rounded to as many more places as the unit is larger (item 18,
/// 18 Dec: messages in the design's unit). Unchanged in mm; areas and rates ("mm²", "mm/s") are
/// left as they are.
pub fn in_unit(text: &str, unit: &str, mm_per_unit: f64) -> String {
    if unit == "mm" || !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return text.to_owned();
    }
    // one more place per tenfold (an inch's 25.4 mm: one)
    let more = [1.0, 2.0, 3.0, 4.0].iter().filter(|&&p| mm_per_unit >= 10f64.det_powf(p - 0.5)).count();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(" mm") {
        let (before, after) = rest.split_at(at);
        let tail = &after[" mm".len()..];
        let starts = before.char_indices().rev().take_while(|(_, c)| c.is_ascii_digit() || *c == '.').last().map(|(i, _)| i);
        let length = starts.and_then(|i| before[i..].parse::<f64>().ok().map(|mm| (i, mm)));
        let alone = tail.chars().next().is_none_or(|c| !c.is_alphanumeric() && !matches!(c, '²' | '³' | '/'));
        match length.filter(|_| alone) {
            Some((i, mm)) => {
                let places = before[i..].split_once('.').map_or(0, |(_, f)| f.len()) + more;
                out.push_str(&before[..i]);
                out.push_str(&format!("{:.*} {unit}", places, mm / mm_per_unit));
            }
            None => {
                out.push_str(before);
                out.push_str(" mm");
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// The bead bodies of `settings` among the bodies of `world` (by name), a floating weld's along
/// its sketch there, with what the builder told of them, or why none.
fn build(settings: &WeldSettings, world: &ModelState) -> Result<(Vec<Body>, Arc<[WeldNotice]>), String> {
    if settings.path.is_some() {
        return built(settings, world).map(|built| (built.bodies, built.notices.into())).map_err(|e| e.to_string());
    }
    // a placed weld is found again by its picks' names, as weld.status finds it, so the beads
    // drawn and converted are those of the parts as they are now (SY20, SY21)
    use solidcraft_doc::weld_follow::{WeldStatus, follow_weld};
    let parts: Vec<&ModelBody> = world.bodies.iter().collect();
    let followed = follow_weld(settings, &parts);
    match (followed.status, followed.built) {
        (WeldStatus::Built, Some(built)) => Ok((built.bodies, built.notices.into())),
        (WeldStatus::Lost(why) | WeldStatus::Failed(why) | WeldStatus::Suppressed(why), _) => Err(why),
        (WeldStatus::NoLongerFits { why, .. } | WeldStatus::Ambiguous { why, .. }, _) => Err(why),
        (WeldStatus::Built, None) => Err("it has no bead".into()),
    }
}

/// What the builder tells of the weld `settings` laid on `world`, found again on its parts as its
/// beads are. `None` where it does not build.
pub(crate) fn told_on(settings: &WeldSettings, world: &ModelState) -> Option<Arc<[WeldNotice]>> {
    build(settings, world).ok().map(|(_, notices)| notices)
}

/// [`build`] as the view keeps it: the beads named after weld `name`, and the builder's notices
/// (none when it does not build).
fn build_named(settings: &WeldSettings, world: &ModelState, name: &str) -> (Result<Vec<ModelBody>, String>, Arc<[WeldNotice]>) {
    match build(settings, world) {
        Ok((beads, notices)) => (Ok(named(name, settings, beads)), notices),
        Err(why) => (Err(why), Arc::from([])),
    }
}

/// The weld `settings` describe built on `world`: a floating weld along its sketch path there
/// (T79), any other among its bodies.
fn built(settings: &WeldSettings, world: &ModelState) -> Result<BuiltWeld, WeldBuildRefusal> {
    if settings.path.is_some() {
        return solidcraft_doc::weld_path::build_floating(settings, world);
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::build_weld(settings, &parts)
}

/// The beads of `settings` on the model `world` (the slow half of [`Session::weld_preview`], which
/// may run off the window thread).
pub fn build_weld_preview(settings: &WeldSettings, world: &ModelState) -> Result<Vec<Body>, String> {
    build_weld_preview_noted(settings, world).map(|(beads, _)| beads)
}

/// [`build_weld_preview`] with what the weld tool tells the user about the weld that built (a
/// size that did not fit and was made smaller, say), in words.
pub fn build_weld_preview_noted(settings: &WeldSettings, world: &ModelState) -> Result<(Vec<Body>, Vec<String>), String> {
    built(settings, world)
        .map(|built| {
            let notes = built.notices.iter().filter_map(solidcraft_doc::weld_build::WeldNotice::text).collect();
            (built.bodies, notes)
        })
        .map_err(|e| e.to_string())
}

/// `built` with the display mesh of each bead made here, off the window thread, and kept with the
/// solid: the preview, the placed bead and each recolouring are drawn from it, where each made its
/// own on the window thread. The beads stay the solids they are.
fn drawn_ahead(mut built: BuiltWeld) -> BuiltWeld {
    for bead in &mut built.bodies {
        *bead = bead.keeping_meshes();
        ModelBody::new(String::new(), bead.clone(), 0).make_drawn();
    }
    built
}

/// A weld's preview ([`build_weld_preview_saving`]).
#[derive(Clone, Default)]
pub struct WeldPreview {
    pub beads: Vec<Body>,
    /// The path their texture runs along, for a weld of several bodies ([`Session::weld_course`]).
    pub course: Option<Arc<Course>>,
    /// The builder's notices, as text.
    pub notes: Vec<String>,
    /// The builder's notices themselves, kept with the beads when they are placed
    /// ([`Session::keep_weld_preview`]).
    pub notices: Arc<[WeldNotice]>,
    /// The length of the weld's path where its builder tells it (6a, the panel's Length section).
    pub path_length: Option<f64>,
    /// The straight run a From/To is laid along, from the end its start is measured from (6a,
    /// the From/To drag arrows).
    pub path_run: Option<[[f64; 3]; 2]>,
    /// The same for a floating weld's path that turns: points along it, each with how far along it
    /// is (mm); empty for the others.
    pub path_course: Vec<(f64, [f64; 3])>,
    /// The lengths of an intermittent row in space, one entry per side built, with the run they
    /// are laid along from the end they are measured from (6d, picked and dragged in the view).
    pub sections: Vec<([[f64; 3]; 2], Vec<solidcraft_doc::weld_fillet::PlacedSection>)>,
    /// The path's corners the Weld panel draws to be clicked (pg2 W2): each one's point, how it
    /// turns (one of [`solidcraft_doc::weld::CORNERS`]), whether it can turn another way, and
    /// whether rounded is one of its ways (W128).
    pub corners: Vec<([f64; 3], &'static str, bool, bool)>,
}

/// [`build_weld_preview_noted`], saving in `settings` the start its From/To or intermittent
/// lengths chose afresh (a `start` pick, T345), for OK to place with the weld; with what the
/// builder tells of the weld's path.
pub fn build_weld_preview_saving(settings: &mut WeldSettings, world: &ModelState) -> Result<WeldPreview, String> {
    let built = built_saving_start(settings, world);
    preview_of(built.map(drawn_ahead), settings, world)
}

/// [`build_weld_preview_adding`] for the request `task` of the open Weld panel: a newer request
/// stops a fillet's curved beads, and they are cut from the ones [`weld_stand_in_for`] sewed. A weld
/// along a path is kept whole between requests, so that a dragged From/To arrow only cuts it (W126).
pub fn build_weld_preview_for(
    task: &WeldTask,
    settings: &mut WeldSettings,
    world: &Arc<ModelState>,
    last: Option<&(WeldSettings, Arc<ModelState>, WeldPreview)>,
) -> Result<WeldPreview, String> {
    if !matches!(settings.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam") || settings.path.is_some() {
        return build_weld_preview_adding(settings, world, last);
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let built = task.build_saving_start(settings, &parts);
    preview_of(built.map(drawn_ahead), settings, world)
}

/// What the Weld panel shows of `built`, the weld `settings` on the model `world`.
fn preview_of(built: Result<BuiltWeld, WeldBuildRefusal>, settings: &WeldSettings, world: &ModelState) -> Result<WeldPreview, String> {
    built
        .map(|built| WeldPreview {
            course: course(settings, world),
            notes: built.notices.iter().filter_map(WeldNotice::text).collect(),
            path_length: built.notices.iter().find_map(|n| match n {
                WeldNotice::PathLength { length } => Some(*length),
                _ => None,
            }),
            path_run: built.notices.iter().find_map(|n| match n {
                WeldNotice::PathRun { ends } => Some(*ends),
                _ => None,
            }),
            path_course: built
                .notices
                .iter()
                .find_map(|n| match n {
                    WeldNotice::PathCourse { points } => Some(points.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
            sections: built
                .notices
                .iter()
                .filter_map(|n| match n {
                    WeldNotice::Sections { run, sections } => Some((*run, sections.clone())),
                    _ => None,
                })
                .collect(),
            corners: built
                .notices
                .iter()
                .filter_map(|n| match *n {
                    WeldNotice::Corner { at, corners, swaps, rounds } => Some((at, corners, swaps, rounds)),
                    _ => None,
                })
                .collect(),
            beads: built.bodies,
            notices: built.notices.into(),
        })
        .map_err(|e| e.to_string())
}

/// A ghost corner of the Weld panel's preview (pg2 W2): the corner's point, the piece of bead a
/// click there would give, and that piece's edges as lines, which the view draws dashed.
pub struct CornerGhost {
    pub at: [f64; 3],
    pub body: Body,
    pub edges: Vec<Vec<[f64; 3]>>,
}

/// How far (mm) a ghost corner's edge lines may stray from its edges.
const GHOST_EDGE_TOLERANCE: f64 = 0.05;

/// The ghost of each corner `(at, turns to)` of the weld `settings` on the model `world`
/// ([`solidcraft_doc::weld_build::corner_ghosts`]). Slow like the preview: for a thread of its own.
pub fn weld_corner_ghosts(settings: &WeldSettings, world: &ModelState, turned: &[([f64; 3], &str)]) -> Vec<CornerGhost> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::corner_ghosts(settings, &parts, turned)
        .into_iter()
        .map(|(at, body)| {
            let lines = body.edge_polylines(GHOST_EDGE_TOLERANCE).unwrap_or_default();
            let edges = lines.into_iter().map(|line| line.into_iter().map(|p| [p.x, p.y, p.z]).collect()).collect();
            CornerGhost { at, body, edges }
        })
        .collect()
}

/// [`build_weld_preview_saving`], where `last` (a preview, the weld and the model it was built
/// from) is this spot weld with fewer spots on this model: its beads as they are and only the
/// spots `settings` adds built ([`solidcraft_doc::weld_build::spots_added`]), so a click builds
/// one spot, not all of them again. A note the added spots repeat is told once.
pub fn build_weld_preview_adding(
    settings: &mut WeldSettings,
    world: &Arc<ModelState>,
    last: Option<&(WeldSettings, Arc<ModelState>, WeldPreview)>,
) -> Result<WeldPreview, String> {
    let reuse = last
        .filter(|(_, model, _)| Arc::ptr_eq(model, world))
        .and_then(|(before, _, shown)| Some((solidcraft_doc::weld_build::spots_added(before, settings)?, shown)));
    let Some((mut alone, shown)) = reuse else {
        return build_weld_preview_saving(settings, world);
    };
    let added = build_weld_preview_saving(&mut alone, world)?;
    let mut notes = shown.notes.clone();
    notes.extend(added.notes.into_iter().filter(|n| !shown.notes.contains(n)));
    // the added spots numbered on after the ones shown, for the panel's Instances (pg2-4)
    let mut sections = shown.sections.clone();
    for (run, more) in added.sections {
        match sections.first_mut() {
            Some((shown_run, spots)) => {
                let count = u32::try_from(spots.len()).unwrap_or(u32::MAX);
                shown_run[1] = run[1];
                spots.extend(more.into_iter().map(|s| solidcraft_doc::weld_fillet::PlacedSection { number: s.number.saturating_add(count), ..s }));
            }
            None => sections.push((run, more)),
        }
    }
    let notices = shown.notices.iter().chain(added.notices.iter()).cloned().collect();
    Ok(WeldPreview { beads: shown.beads.iter().cloned().chain(added.beads).collect(), notes, notices, sections, ..WeldPreview::default() })
}

/// [`build`], saving in `settings` the start it chose afresh ([`build_weld_preview_saving`]), with
/// the builder's notices in words, as the Weld panel's preview tells them, and as they are.
pub(crate) fn build_saving_start(settings: &mut WeldSettings, world: &ModelState) -> Result<(Vec<Body>, Vec<String>, Arc<[WeldNotice]>), String> {
    built_saving_start(settings, world)
        .map(|built| {
            let notes = built.notices.iter().filter_map(WeldNotice::text).collect();
            (built.bodies, notes, built.notices.into())
        })
        .map_err(|e| e.to_string())
}

/// [`built`], saving in `settings` the start it chose afresh; a floating weld has none to choose.
fn built_saving_start(settings: &mut WeldSettings, world: &ModelState) -> Result<BuiltWeld, WeldBuildRefusal> {
    if settings.path.is_some() {
        return solidcraft_doc::weld_path::build_floating(settings, world);
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::build_saving_start(settings, &parts)
}

/// The shape of the groove a butt weld of `settings` lies in, as the two plates are cut on the
/// model `world` (one of [`solidcraft_doc::weld::GROOVES`]); `None` for another weld type or
/// picks that name no pair of plates. Slow like the preview: for a thread of its own.
pub fn weld_groove_shape(settings: &WeldSettings, world: &ModelState) -> Option<&'static str> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::groove_shape_of(settings, &parts)
}

/// A quick stand-in for the beads of `settings` on the model `world`, shown while their exact
/// build runs ([`solidcraft_doc::weld_build::stand_in`]); `None` for a weld that builds quickly.
pub fn weld_stand_in(settings: &WeldSettings, world: &ModelState) -> Option<Vec<Body>> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::stand_in(settings, &parts)
}

/// [`weld_stand_in`] for the request `task` of the open Weld panel: a fillet's curved beads as sewn,
/// not yet cut off at the other parts, where the curved builder takes it.
pub fn weld_stand_in_for(task: &WeldTask, settings: &WeldSettings, world: &ModelState) -> Option<Vec<Body>> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    task.draft_beads(settings, &parts).map(|(beads, _)| beads).or_else(|| weld_stand_in(settings, world))
}

/// `ask`, the Weld panel's questions about one weld on the model `world` and its build, with what
/// they read of the parts kept between them ([`solidcraft_doc::weld_build::asked_once`]).
pub fn asked_once<R>(world: &ModelState, ask: impl FnOnce() -> R) -> R {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::asked_once(&parts, ask)
}

/// Whether a fillet weld of `settings` runs closed round its joint on the model `world` (a ring
/// round a stud, a rod or a tube, or edges picked all the way round, W127): all around by itself,
/// with no ends. `notices` are what its builder tells of it: edges picked all the way round are not
/// all around where one of them has no bead. False for another weld type. For a thread of its own,
/// like the preview.
pub fn weld_runs_closed(settings: &WeldSettings, world: &ModelState, notices: &[WeldNotice]) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::fillet_runs_closed(settings, &parts)
        || (!solidcraft_doc::weld_build::sides_left_out(notices) && solidcraft_doc::weld_build::fillet_picks_closed(settings, &parts))
        || solidcraft_doc::weld_build::crossing_runs_closed(settings, &parts)
}

/// Whether the picks of `settings` name a curved joint on the model `world`, one the curved bead
/// builder takes ([`solidcraft_doc::weld_build::curved::by_picks`]): quick enough for the window
/// thread.
pub fn weld_goes_curved(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::curved::by_picks(settings, &parts)
}

/// Why a weld of `settings` has no other side on the model `world`, for the Weld panel to grey
/// Other side and Both with ([`solidcraft_doc::weld_build::no_other_side`]); `None` where it has
/// one. For a thread of its own, like the preview.
pub fn weld_no_other_side(settings: &WeldSettings, world: &ModelState) -> Option<&'static str> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::no_other_side(settings, &parts)
}

/// Whether All around would give a fillet of `settings` nothing more on the model `world`
/// ([`solidcraft_doc::weld_build::no_way_around`]): the Weld panel does not offer it (W116). For a
/// thread of its own, like the preview.
pub fn weld_no_way_around(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::no_way_around(settings, &parts)
}

/// Whether a butt weld of `settings` joins a T whose stem is cut from one face only on the model
/// `world` ([`solidcraft_doc::weld_build::t_cut_one_face`]): its side is offered, Both greyed.
/// For a thread of its own, like the preview.
pub fn weld_t_cut_one_face(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::t_cut_one_face(settings, &parts)
}

/// Whether a seam weld of `settings` is a stake weld on the model `world`: its pick on a skin
/// with a web standing under it ([`solidcraft_doc::weld_build::seam_is_stake`]). False for
/// another weld type. For a thread of its own, like the preview.
pub fn weld_is_stake(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::seam_is_stake(settings, &parts)
}

/// The size a stake weld's symbol carries on the model `world`: its width at the faying surface
/// ([`solidcraft_doc::weld_build::stake_size`]). None for another weld, or a stake weld with no
/// width yet. For a thread of its own, like the preview.
pub fn weld_stake_size(settings: &WeldSettings, world: &ModelState) -> Option<f64> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::stake_size(settings, &parts)
}

/// `beads` as the view's bodies of the weld named `name`, in its colour: "W1 fillet 1".
fn named(name: &str, settings: &WeldSettings, beads: Vec<Body>) -> Vec<ModelBody> {
    // (the standard colour is given as they are kept, [`paint`])
    let (kind, colour) = (&settings.weld_type, shown_colour(settings, None));
    beads.into_iter().enumerate().map(|(k, bead)| ModelBody::new(format!("{name} {kind} {}", k + 1), bead.with_color(colour), 0)).collect()
}

/// A weld whose beads have to be built again: on another model, or with other settings.
#[derive(Clone)]
struct Stale {
    id: u64,
    settings: WeldSettings,
    name: String,
}

/// Keep `beads`, built for `weld` on the model `model`, with the parts they touch there
/// ([`touched`], worked out before the lock is taken). The beads the weld was placed with stay
/// when they cannot be rebuilt.
fn keep_rebuilt(
    held: &mut WeldBeads,
    weld: Stale,
    (mut beads, mut notices): (Result<Vec<ModelBody>, String>, Arc<[WeldNotice]>),
    mut touches: BTreeSet<String>,
    model: &Arc<ModelState>,
) {
    let mut failed = None;
    let early = held.early.remove(&weld.id);
    if early {
        held.news.push(match &beads {
            Ok(_) => WeldNews::Ready(weld.name.clone()),
            Err(why) => WeldNews::Failed(weld.name.clone(), why.clone()),
        });
    }
    // (what an early weld shows so far is no bead to fall back on)
    if beads.is_err()
        && !early
        && let Some(kept) = held.built.remove(&weld.id)
        && kept.settings == weld.settings
        && kept.name == weld.name
        && kept.beads.as_ref().is_ok_and(|v| !v.is_empty())
    {
        failed = beads.err();
        (beads, notices) = (kept.beads, kept.notices);
        touches = touched(&weld.settings, model, &beads);
    }
    if held.standard.is_some() {
        paint(&mut beads, &weld.settings, held.standard);
    }
    let region = region(&weld.settings, model, &beads);
    let course = course(&weld.settings, model);
    held.keep(
        weld.id,
        Built { model: model.clone(), settings: weld.settings, name: weld.name, beads, notices, course, region, failed, seen: Vec::new(), touches },
    );
}

/// Says the build off the window thread is over when its thread ends, however it ends.
struct Building(Arc<Mutex<WeldBeads>>);

impl Drop for Building {
    fn drop(&mut self) {
        if let Ok(mut held) = self.0.lock() {
            held.building = false;
            held.shown = None;
        }
    }
}

/// Build the beads of `stale` on `world` (the session's model `model` as the view draws it) on a
/// thread of their own, each kept in `shared` as it is ready. False where no thread can be
/// started (the web build): the caller then builds them in place.
fn start_building(shared: &Arc<Mutex<WeldBeads>>, world: &Arc<ModelState>, model: &Arc<ModelState>, stale: &[Stale]) -> bool {
    let (shared, world, model) = (shared.clone(), world.clone(), model.clone());
    let stale = stale.to_vec();
    let all = move || {
        let done = Building(shared);
        // (as many turns as welds: one whose build breaks off takes no thread from the others)
        let turns: Vec<usize> = (0..stale.len()).collect();
        let next = Mutex::new(stale.into_iter());
        let work = |_: &usize| {
            for weld in std::iter::from_fn(|| next.lock().ok()?.next()) {
                let beads = build_named(&weld.settings, &world, &weld.name);
                // the beads' boxes measured here, kept in the bodies, not under the lock the window
                // thread waits on ([`region`])
                for bead in beads.0.iter().flatten() {
                    let _ = bead.body.exact_bounds();
                    // (and the mesh they are drawn from, which the window thread made)
                    bead.make_drawn();
                }
                // (nor the parts they touch: a long chain's edges against every part near it, W121)
                let touches = touched(&weld.settings, &model, &beads.0);
                let Ok(mut held) = done.0.lock() else { return };
                keep_rebuilt(&mut held, weld, beads, touches, &model);
                held.shown = None;
            }
        };
        solidcraft_kernel::for_each_on_threads(&turns, solidcraft_doc::weld_follow::weld_workers(), work);
    };
    solidcraft_kernel::kernel_thread("weld-beads").spawn(solidcraft_kernel::held_kernel::carrying(all)).is_ok()
}

impl Session {
    /// Keep `beads`, built on `world` as weld `id` was placed, as its beads in the view: they are
    /// drawn as they are, and stay when a later rebuild on the view's model fails (weld playground:
    /// the bead seen at OK is the bead drawn).
    pub(crate) fn keep_weld_beads(&self, id: u64, world: &Arc<ModelState>, beads: Vec<Body>, notices: Arc<[WeldNotice]>) {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id) else { return };
        let name = weld.name();
        let placed = solids(&beads);
        let mut beads = Ok(named(&name, &weld.settings, beads));
        let model = world.clone();
        let measured = self.weld_beads.lock().ok().and_then(|mut held| held.measured.take_if(|(of, _)| *of == placed));
        let (region, touches) = match measured {
            Some((_, reach)) => reach,
            None => (region(&weld.settings, &model, &beads), touched(&weld.settings, &model, &beads)),
        };
        let course = course(&weld.settings, &model);
        if let Ok(mut held) = self.weld_beads.lock() {
            if held.standard.is_some() {
                paint(&mut beads, &weld.settings, held.standard);
            }
            held.keep(
                id,
                Built { model, settings: weld.settings.clone(), name, beads, notices, course, region, failed: None, seen: Vec::new(), touches },
            );
            held.shown = None;
        }
    }

    /// `text`, a weld builder's message, in the design's unit ([`in_unit`]).
    pub fn weld_text(&self, text: &str) -> String {
        let unit = solidcraft_doc::expr::length_unit_or_mm(&self.doc.units);
        in_unit(text, unit, solidcraft_doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale))
    }

    /// What weld `id`'s builder told of it when its beads were last built or placed in this
    /// session (#24180 W19: the notices the Weld panel words, the passes `weld.export` reads).
    /// `None` when it has no beads built from its settings as they are.
    pub fn weld_notices(&self, id: u64) -> Option<Arc<[WeldNotice]>> {
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&id).filter(|b| b.beads.is_ok() && shape_of(&b.settings) == shape_of(&weld.settings))?;
        // a weld placed before its beads were worked out tells nothing until they are
        (!held.early.contains(&id)).then(|| built.notices.clone())
    }

    /// What weld `id`'s builder told of it, where this session holds beads that built from its
    /// settings as they are, on `world` or one [`untouched`] since: `weld.status` reads the weld
    /// from them instead of building it again (item 20: a second status took as long as the
    /// first). `None` otherwise, and where those beads did not build.
    pub(crate) fn weld_built_on(&self, id: u64, world: &Arc<ModelState>) -> Option<Arc<[WeldNotice]>> {
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        let held = self.weld_beads.lock().ok()?;
        if held.early.contains(&id) {
            return None;
        }
        // (the last good beads of a weld that does not build now are no bead of it)
        let built = held.built.get(&id).filter(|b| b.beads.is_ok() && b.failed.is_none() && b.settings == weld.settings)?;
        untouched(built, world).then(|| built.notices.clone())
    }

    /// Keep `beads`, built off the window thread as the preview of `settings` on `world`, with
    /// what its builder told of them: placing exactly that weld on that model (OK in the weld
    /// tool) then takes them as they are, and the bead is not built a second time on the window
    /// thread.
    pub fn keep_weld_preview(&self, settings: WeldSettings, world: &Arc<ModelState>, beads: Vec<Body>, notices: Arc<[WeldNotice]>) {
        let many = beads.iter().map(Body::edge_count).sum::<usize>() > MANY_EDGES;
        let of = solids(&beads);
        let long = many.then(|| (settings.clone(), beads.clone()));
        if let Ok(mut held) = self.weld_beads.lock() {
            held.previewed = Some((Arc::downgrade(world), settings, beads));
            held.previewed_notices = notices;
            held.drafted = None;
            held.refused = None;
            held.measuring = many.then(|| of.clone());
            // (known by their solids' addresses, which a later bead may be given again)
            held.measured = None;
        }
        let Some((settings, beads)) = long else { return };
        // (with no thread to be had, the guard dropped with the closure says it is over)
        let (done, world) = (Measuring(self.weld_beads.clone(), of), world.clone());
        let _ = std::thread::Builder::new().name("weld-reach".into()).spawn(solidcraft_kernel::held_kernel::carrying(move || {
            let beads = Ok(named("", &settings, beads));
            let reach = (region(&settings, &world, &beads), touched(&settings, &world, &beads));
            if let Ok(mut held) = done.0.lock()
                && held.measuring.as_ref() == Some(&done.1)
            {
                held.measured = Some((done.1.clone(), reach));
            }
        }));
    }

    /// Whether the previewed beads are still being measured ([`Session::keep_weld_preview`]):
    /// placing them now would measure them on the window thread.
    pub fn weld_preview_measuring(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.measuring.is_some())
    }

    /// Whether weld `id` is `settings` as it stands but for its look ([`same_weld`]), its beads
    /// built from it and current on `world`: nothing of it is to be built (W120).
    pub(crate) fn weld_stands(&self, id: u64, settings: &WeldSettings, world: &Arc<ModelState>) -> bool {
        self.standing_beads(id, settings, world).is_some()
    }

    fn standing_beads(&self, id: u64, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<BuiltWeld> {
        let weld = self.doc.welds.iter().find(|w| w.id == id).filter(|w| same_weld(&w.settings, settings))?;
        let held = self.weld_beads.lock().ok()?;
        if held.early.contains(&id) {
            return None;
        }
        let built = held.built.get(&id).filter(|b| b.failed.is_none() && shape_of(&b.settings) == shape_of(&weld.settings))?;
        let beads = built.beads.as_ref().ok().filter(|beads| !beads.is_empty() && untouched(built, world))?;
        Some(BuiltWeld { bodies: beads.iter().map(|b| b.body.clone()).collect(), notices: built.notices.to_vec() })
    }

    /// The preview of weld `id` opened to be edited, while the panel changes only its look: the
    /// beads it has ([`Session::weld_stands`]). `None` where it has to be built.
    pub fn standing_weld_preview(&self, id: u64, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<WeldPreview> {
        preview_of(Ok(self.standing_beads(id, settings, world)?), settings, world).ok()
    }

    /// Weld `id`, edited in its look only, keeps its beads in the look it has now.
    pub(crate) fn restyle_weld(&self, id: u64) {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id) else { return };
        let Ok(mut held) = self.weld_beads.lock() else { return };
        let held = &mut *held;
        if let Some(built) = held.built.get_mut(&id) {
            built.settings = weld.settings.clone();
            paint(&mut built.beads, &built.settings, held.standard);
            held.shown = None;
        }
    }

    /// Say that the weld `settings` on `world` is being worked out off the window thread, with
    /// `beads` to show until then: placing it meanwhile does not wait, and the view builds its
    /// beads in the background ([`Session::take_weld_news`]).
    pub fn keep_weld_draft(&self, settings: WeldSettings, world: &Arc<ModelState>, beads: Vec<Body>) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.drafted = Some((Arc::downgrade(world), settings, beads));
        }
    }

    /// What can be shown by now of the weld being worked out ([`Session::keep_weld_draft`]).
    pub fn show_weld_draft(&self, beads: &[Body]) {
        if let Ok(mut held) = self.weld_beads.lock()
            && let Some((.., shown)) = &mut held.drafted
        {
            *shown = beads.to_vec();
        }
    }

    /// No weld is being worked out any more.
    pub fn drop_weld_draft(&self) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.drafted = None;
        }
    }

    /// What [`Session::keep_weld_draft`] kept, when it is for `settings` on `world`.
    pub(crate) fn drafted_weld_beads(&self, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<Vec<Body>> {
        made_for(&self.weld_beads.lock().ok()?.drafted, settings, world).map(|(beads, _)| beads)
    }

    /// Keep why the preview of `settings` on `world` was refused: placing exactly that weld on
    /// that model is refused with it, not built again on the window thread (F9: Done held the
    /// window 6-21 s only to be refused).
    pub fn keep_weld_refusal(&self, settings: WeldSettings, world: &Arc<ModelState>, why: String) {
        if let Ok(mut held) = self.weld_beads.lock() {
            (held.refused, held.refused_why) = (Some((Arc::downgrade(world), settings, Vec::new())), why);
            (held.previewed, held.drafted) = (None, None);
        }
    }

    /// Why [`Session::keep_weld_refusal`] kept the weld `settings` on `world` refused.
    pub(crate) fn refused_weld(&self, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<String> {
        let held = self.weld_beads.lock().ok()?;
        made_for(&held.refused, settings, world).map(|_| held.refused_why.clone())
    }

    /// Bring every weld's beads up to the model as it is now (built where never built, the CLI
    /// draws none, or built again where the model changed under them), so the parts each weld's
    /// beads touch, which it ties ([`touched`]), are those of this model before a command moves
    /// or solves parts: a spot picked on its top sheet holds the sheet under it, and lets it go
    /// once an edit moved it away, the same in the app and the CLI. Beads current for this model
    /// (the view's) are taken as they are.
    pub(crate) fn tie_welds_to_model(&self) {
        if let Ok(world) = self.world_state() {
            self.with_weld_beads(world);
        }
    }

    /// Give the design the parts each weld's kept beads touch, which it ties ([`touched`]).
    fn share_touches(&self, held: &WeldBeads) {
        let touches = || held.built.iter().map(|(id, b)| (id, &b.touches)).filter(|(_, parts)| !parts.is_empty());
        // (looked at several times a frame: copied only when they changed)
        if let Ok(mut ties) = self.doc.weld_touches.lock()
            && !ties.iter().eq(touches())
        {
            *ties = touches().map(|(id, parts)| (*id, parts.clone())).collect();
        }
    }

    /// Weld `id` was placed before its beads were worked out: show `beads` until they are.
    pub(crate) fn keep_early_weld(&self, id: u64, beads: Vec<Body>) {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id) else { return };
        let name = weld.name();
        let mut beads = Ok(named(&name, &weld.settings, beads));
        if let Ok(mut held) = self.weld_beads.lock() {
            if held.standard.is_some() {
                paint(&mut beads, &weld.settings, held.standard);
            }
            held.early.insert(id);
            held.news.push(WeldNews::Placed(name.clone()));
            // (built on an empty model, with no region: stale, so the view builds it)
            let model = Arc::new(ModelState::default());
            let touches = BTreeSet::new();
            let notices = Arc::from([]);
            held.keep(
                id,
                Built {
                    model,
                    settings: weld.settings.clone(),
                    name,
                    beads,
                    notices,
                    course: None,
                    region: None,
                    failed: None,
                    seen: Vec::new(),
                    touches,
                },
            );
            held.shown = None;
        }
    }

    /// What to tell the user of welds placed before their beads were worked out, each once.
    pub fn take_weld_news(&self) -> Vec<WeldNews> {
        self.weld_beads.lock().map(|mut held| std::mem::take(&mut held.news)).unwrap_or_default()
    }

    /// The beads kept by [`Session::keep_weld_preview`], when they are the beads of `settings`
    /// on `world`, the `start` picks the preview saved (T345), for the weld to keep, and what its
    /// builder told of them.
    pub(crate) fn previewed_weld_beads(
        &self,
        settings: &WeldSettings,
        world: &Arc<ModelState>,
    ) -> Option<(Vec<Body>, Option<Vec<WeldPick>>, Arc<[WeldNotice]>)> {
        let held = self.weld_beads.lock().ok()?;
        made_for(&held.previewed, settings, world).map(|(beads, start)| (beads, start, held.previewed_notices.clone()))
    }

    /// The beads `weld.create` with `params` would place on the model as it is now (the Weld
    /// panel's preview while it is filled in), or why it would place none. No picks: no beads.
    pub fn weld_preview(&self, params: &serde_json::Value) -> Result<Vec<Body>, String> {
        match self.weld_preview_plan(params)? {
            Some((settings, world)) => build_weld_preview(&settings, &world),
            None => Ok(Vec::new()),
        }
    }

    /// The settings `weld.create` with `params` saves (sizes evaluated, checked), or why they are
    /// refused; nothing built or saved.
    pub fn weld_settings(&self, params: &serde_json::Value) -> Result<WeldSettings, String> {
        crate::cmd::weld::settings_of(self, params).map_err(|e| e.to_string())
    }

    /// What [`Session::weld_preview`] builds, read quickly: the weld's settings and the model, or
    /// None when it has no picks; why not when `params` are not a weld.
    pub fn weld_preview_plan(&self, params: &serde_json::Value) -> Result<Option<(WeldSettings, Arc<ModelState>)>, String> {
        let mut settings = self.weld_settings(params)?;
        if !crate::cmd::weld::has_place(&settings) {
            return Ok(None);
        }
        let world = self.world_state().map_err(|e| e.to_string())?;
        // the picks weld.create adds, added here as well: a preview without them was never the weld
        // Done places, which was built again on the window thread (W121)
        solidcraft_doc::weld_path::chain_edge_picks(&mut settings, &world);
        solidcraft_doc::weld_path::seam_clicks_on_sketch(&mut settings, &world);
        Ok(Some((settings, world)))
    }

    /// `world` with the beads of the shown welds added, weld blue, each named after its weld
    /// ("W1 fillet 1"). A weld that cannot be built adds nothing ([`Session::weld_problem`]).
    pub fn with_weld_beads(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        self.weld_beads_on(world, false)
    }

    /// [`Session::with_weld_beads`] for the window thread: beads that have to be built again (the
    /// model changed under them, a design with welds was opened) are built on a thread of their
    /// own, and until they are ready each weld is drawn with the beads it had.
    /// [`Session::weld_beads_building`] says when to look again. Where no thread can be started
    /// (the web build) they are built in place.
    pub fn with_weld_beads_soon(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        self.weld_beads_on(world, true)
    }

    /// Whether beads are being built off the window thread ([`Session::with_weld_beads_soon`]).
    pub fn weld_beads_building(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.building)
    }

    fn weld_beads_on(&self, world: Arc<ModelState>, soon: bool) -> Arc<ModelState> {
        if self.doc.welds.is_empty() {
            return world;
        }
        let converted = self.converted_welds();
        let Ok(mut held) = self.weld_beads.lock() else { return world };
        let held = &mut *held;
        let standard = held.standard;
        let gone = |id: &u64| converted.contains(id) || !self.doc.welds.iter().any(|w| w.id == *id);
        let gone: Vec<u64> = held.built.keys().copied().filter(gone).collect();
        for id in gone {
            if let Some(old) = held.built.remove(&id) {
                held.set_aside(id, old);
            }
        }
        // beads are current while the world they were built on is unchanged where they are (the
        // view may draw a copy of it, an opened design's picture: no reason to build them again);
        // the world, not the model, since a weld reads its parts where they are placed
        let model = world.clone();
        let mut rebuilt = false;
        let stale: Vec<Stale> = self
            .doc
            .welds
            .iter()
            // a suppressed weld is neither built nor drawn (W87), nor one that is bodies now (W78)
            .filter(|weld| !weld.suppressed && !converted.contains(&weld.id))
            .filter_map(|weld| {
                let name = weld.name();
                // only its colour or texture changed (W68): the same beads, in the new colour
                if let Some(b) = held.built.get_mut(&weld.id)
                    && b.settings != weld.settings
                    && b.name == name
                    && shape_of(&b.settings) == shape_of(&weld.settings)
                {
                    b.settings = weld.settings.clone();
                    for bead in b.beads.iter_mut().flatten() {
                        bead.body = bead.body.clone().with_color(shown_colour(&weld.settings, standard));
                    }
                    rebuilt = true;
                }
                let current = held.built.get_mut(&weld.id).filter(|b| b.settings == weld.settings && b.name == name).is_some_and(|b| {
                    if b.seen.iter().any(|w| w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &model))) {
                        return true;
                    }
                    let now = untouched(b, &model);
                    if now && !Arc::ptr_eq(&b.model, &model) {
                        // the few worlds the view draws in turn; a dropped one is let go
                        b.seen.retain(|w| w.strong_count() > 0);
                        if b.seen.len() >= SEEN_WORLDS {
                            b.seen.remove(0);
                        }
                        b.seen.push(Arc::downgrade(&model));
                    }
                    now
                });
                // undone to the weld as it was, or its parts to where they were: the beads it had
                let had = |(id, b): &(u64, Built)| *id == weld.id && b.settings == weld.settings && b.name == name && untouched(b, &model);
                if !current && let Some(k) = held.before.iter().position(had) {
                    let (id, mut old) = held.before.remove(k);
                    paint(&mut old.beads, &old.settings, standard);
                    held.early.remove(&id);
                    held.keep(id, old);
                    rebuilt = true;
                    return None;
                }
                let kept = held.built.get(&weld.id).filter(|b| b.settings == weld.settings && b.name == name);
                // a weldment moved as one carries its beads, built again only when a part changed
                if !current && let Some(carried) = kept.and_then(|b| carry(b, &model, standard)) {
                    held.built.insert(weld.id, carried);
                    rebuilt = true;
                    return None;
                }
                (!current).then(|| Stale { id: weld.id, settings: weld.settings.clone(), name })
            })
            .collect();
        // one build runs off the window thread at a time: until it is done the welds are drawn as
        // they are, and what is stale when it ends is built after it
        let waits = soon && held.building;
        if !stale.is_empty() && !waits {
            // on the design's kernel, there too
            let runs_on = &self.doc.runs_on;
            if soon && runs_on.run(|| start_building(&self.weld_beads, &world, &model, &stale)) {
                held.building = true;
            } else {
                rebuilt = true;
                let build = |weld: &Stale| build_named(&weld.settings, &world, &weld.name);
                let built = runs_on.run(|| solidcraft_kernel::map_on_threads(&stale, solidcraft_doc::weld_follow::weld_workers(), build));
                for (weld, beads) in stale.into_iter().zip(built) {
                    let beads = beads.unwrap_or_else(|| (Err("its build broke off".into()), Arc::from([])));
                    let touches = touched(&weld.settings, &model, &beads.0);
                    keep_rebuilt(held, weld, beads, touches, &model);
                }
            }
        }
        let unfolds = self.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetUnfold { .. }));
        self.share_touches(held);
        let live: Vec<u64> = self
            .doc
            .welds
            .iter()
            .filter(|weld| !weld.suppressed && !converted.contains(&weld.id))
            // (a weld on a sheet unfolded flat is hidden until it is refolded, WS1)
            .filter(|weld| !unfolds || solidcraft_doc::weld_follow::hidden_in_flat(&weld.settings, &self.doc.features, self.doc.marker).is_none())
            .map(|weld| weld.id)
            .filter(|id| {
                !held.folder_hidden && !held.hidden.contains(id) && held.built.get(id).is_some_and(|b| b.beads.as_ref().is_ok_and(|v| !v.is_empty()))
            })
            .collect();
        if live.is_empty() {
            return world;
        }
        if let Some((w, drawn, shown)) = &held.shown
            && !rebuilt
            && w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &world))
            && *drawn == live
        {
            return shown.clone();
        }
        let mut st = (*world).clone();
        for id in &live {
            if let Some(Ok(beads)) = held.built.get(id).map(|b| &b.beads) {
                // each bead carries its weld's id as its feature (no timeline feature has it): how
                // the view knows a bead, which a click and a marquee go through
                st.bodies.extend(beads.iter().cloned().map(|mut bead| {
                    bead.feature = *id;
                    bead
                }));
            }
        }
        let shown = Arc::new(st);
        held.shown = Some((Arc::downgrade(&world), live, shown.clone()));
        shown
    }

    /// The shown welds with a picked part among `moved` (bodies of `world`, the model as the view
    /// draws it), as a move of those bodies carries them (weld playground 4f). The parts left
    /// standing are the weld's other picked parts; a weld that names one part only (a spot picked
    /// on its top sheet) takes the parts its beads' box touches.
    pub fn welds_carried_by(&self, world: &ModelState, moved: &[String]) -> Vec<CarriedWeld> {
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        if held.folder_hidden {
            return Vec::new();
        }
        let is_moved = |name: &str| moved.iter().any(|m| m == name);
        let mut carried = Vec::new();
        for weld in self.doc.welds.iter().filter(|w| !held.hidden.contains(&w.id) && !w.suppressed) {
            let Some(Ok(beads)) = held.built.get(&weld.id).map(|b| &b.beads) else { continue };
            let picked: BTreeSet<&str> = weld.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
            if beads.is_empty() || !picked.iter().any(|b| is_moved(b)) {
                continue;
            }
            let mut standing: Vec<&ModelBody> = picked.iter().filter(|b| !is_moved(b)).filter_map(|b| world.body(b)).collect();
            if picked.len() == 1 {
                let mut around = Aabb3::EMPTY;
                for bb in beads.iter().map(ModelBody::mesh_bounds).filter(|bb| !bb.is_empty()) {
                    around.add(bb.min);
                    around.add(bb.max);
                }
                standing = world
                    .bodies
                    .iter()
                    .filter(|b| !is_moved(&b.name) && !apart(&b.mesh_bounds(), &around, solidcraft_doc::weld_tolerance::ACCURACY))
                    .collect();
            }
            let parts: Vec<&ModelBody> = picked.iter().filter_map(|b| world.body(b)).collect();
            let gap = gap_tolerance(&weld.settings, &parts);
            let points: Vec<Vec3> = beads.iter().flat_map(|b| b.mesh().positions.clone()).collect();
            let standing = standing
                .into_iter()
                .map(|part| {
                    let nearest = cad_geom::simplify::MeshDistance::new(&part.mesh());
                    let distance: Distance = Box::new(move |p| nearest.measure(p));
                    let rest: Vec<(Vec3, f64)> = points.iter().map(|p| (*p, distance(*p))).collect();
                    // the points on the part (within a built bead's accuracy of the closest), spread
                    // along the run: a turn opens the gap at one end
                    let closest = rest.iter().map(|t| t.1).fold(f64::INFINITY, f64::min);
                    let on: Vec<(Vec3, f64)> = rest.into_iter().filter(|t| t.1 <= closest + solidcraft_doc::weld_tolerance::ACCURACY).collect();
                    let step = on.len().div_ceil(TOES).max(1);
                    (distance, on.into_iter().step_by(step).collect())
                })
                .collect();
            carried.push(CarriedWeld { beads: beads.clone(), standing, gap });
        }
        carried
    }

    /// Why weld `id` has no beads on the model as last drawn, if it has none, or why it stands at
    /// its last numbers ([`Session::weld_not_following`]).
    pub fn weld_problem(&self, id: u64) -> Option<String> {
        let built = self.weld_beads.lock().ok()?.built.get(&id).and_then(|b| b.beads.as_ref().err().cloned());
        built.or_else(|| self.weld_not_following(id))
    }

    /// Why weld `id`, sized by expressions, cannot take its parameters' values as they are now and
    /// keeps its last numbers (#24180 W35); none for a weld that follows them.
    pub fn weld_not_following(&self, id: u64) -> Option<String> {
        self.weld_beads.lock().ok()?.not_following.get(&id).cloned()
    }

    /// Keep the welds that cannot take their parameters' values, each with why.
    pub(crate) fn keep_welds_not_following(&self, welds: BTreeMap<u64, String>) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.not_following = welds;
        }
    }

    /// The weld whose bead the view drew as body `name`.
    pub fn weld_of_body(&self, name: &str) -> Option<u64> {
        let held = self.weld_beads.lock().ok()?;
        held.built.iter().find(|(_, b)| b.beads.as_ref().is_ok_and(|v| v.iter().any(|bead| bead.name == name))).map(|(id, _)| *id)
    }

    /// The process look of each bead the view draws (W73), by its body's name, with the colour of
    /// its own its weld has; none for a weld whose texture is off or whose process has no
    /// look.
    pub fn weld_bead_looks(&self) -> std::collections::HashMap<String, (solidcraft_doc::weld_process::Look, Option<[u8; 3]>)> {
        if self.doc.welds.is_empty() {
            return Default::default();
        }
        let Ok(held) = self.weld_beads.lock() else { return Default::default() };
        let mut looks: std::collections::HashMap<_, _> = held
            .built
            .values()
            .filter_map(|b| {
                Some((solidcraft_doc::weld_process::look_of(&b.settings)?, b.settings.bead_colour.or(held.standard), b.beads.as_ref().ok()?))
            })
            .flat_map(|(look, own, beads)| beads.iter().map(move |bead| (bead.name.clone(), (look, own))))
            .collect();
        // a weld's beads converted to bodies keep its look until something changes their shape
        if !self.doc.weld_bodies.is_empty() {
            for body in &self.model.state().bodies {
                if let Some(weld) = self.weld_copied_in(&body.name)
                    && let Some(look) = solidcraft_doc::weld_process::look_of(&weld.settings)
                {
                    looks.insert(body.name.clone(), (look, weld.settings.bead_colour.or(held.standard)));
                }
            }
        }
        looks
    }

    /// The welds that are bodies of the model now (`weld.to_bodies`, #24180 W78): a feature made
    /// from them builds, and its body was not deleted since. Their own beads are not drawn.
    pub fn converted_welds(&self) -> BTreeSet<u64> {
        if self.doc.weld_bodies.is_empty() {
            return BTreeSet::new();
        }
        let built = |id: u64| self.model.result(id).filter(|r| !r.skipped && r.error.is_none());
        // read every time the view looks at the world, several times a frame: the features walked
        // once (it was once per bead, each feature's result looked up again: the window crawled
        // after a frame's welds were converted, 19 Dec). Where each feature is, and the bodies each
        // Remove that builds deletes: deleting a body adds a Remove after the one that made it.
        let mut at = std::collections::HashMap::new();
        let mut removes: Vec<(usize, &str)> = Vec::new();
        for (i, f) in self.doc.features.iter().enumerate() {
            at.insert(f.id, i);
            if let solidcraft_doc::FeatureKind::Remove { bodies, .. } = &f.kind
                && built(f.id).is_some()
            {
                removes.extend(bodies.iter().map(|b| (i, b.0.as_str())));
            }
        }
        let stands = |feature: u64| {
            let Some(made) = built(feature) else { return false };
            let from = at.get(&feature).copied().unwrap_or(usize::MAX);
            made.state.bodies.iter().any(|b| b.feature == feature && !removes.iter().any(|&(i, name)| i > from && name == b.name))
        };
        self.doc.weld_bodies.iter().filter(|b| stands(b.feature)).map(|b| b.weld).collect()
    }

    /// The weld whose bead body `name` of the model is, converted (`weld.to_bodies`), while the
    /// body is as it was made: none once a feature changed its shape.
    pub fn weld_copied_in(&self, name: &str) -> Option<&solidcraft_doc::weld::WeldRecord> {
        if self.doc.weld_bodies.is_empty() {
            return None;
        }
        let state = self.model.state();
        let body = state.body(name)?;
        let made = self.doc.weld_bodies.iter().find(|b| b.feature == body.feature)?;
        let as_made = self.model.result(made.feature)?;
        as_made
            .state
            .bodies
            .iter()
            .any(|b| b.feature == made.feature && b.body.solid_id() == body.body.solid_id())
            .then(|| self.doc.welds.iter().find(|w| w.id == made.weld))?
    }

    /// Whether weld `id` does not build now and the beads drawn for it are its last good shape
    /// (#24180 W67, Q24), drawn in the theme's error colour rather than as a built bead.
    pub fn weld_shows_last_good(&self, id: u64) -> bool {
        self.weld_beads
            .lock()
            .is_ok_and(|held| held.built.get(&id).is_some_and(|b| b.failed.is_some() && b.beads.as_ref().is_ok_and(|beads| !beads.is_empty())))
    }

    /// The beads of weld `id` as last built ([`Session::with_weld_beads`]), or why it has none.
    pub(crate) fn built_weld_beads(&self, id: u64) -> Result<Vec<ModelBody>, String> {
        let held = self.weld_beads.lock().map_err(|_| "its beads cannot be read".to_string())?;
        // the last good beads of a weld that does not build now are no bead of it (SY20, SY21)
        if let Some(why) = held.built.get(&id).and_then(|b| b.failed.as_ref()) {
            return Err(why.clone());
        }
        match held.built.get(&id).map(|b| &b.beads) {
            Some(Ok(beads)) if !beads.is_empty() => Ok(beads.clone()),
            Some(Err(why)) => Err(why.clone()),
            _ => Err("it has no bead".into()),
        }
    }

    /// The path the texture of the bead drawn as body `name` runs along, where its weld is several
    /// bodies and lengths of one run (a seam); none for any other bead.
    pub fn weld_course(&self, name: &str) -> Option<Arc<Course>> {
        // (a bead that is a body now: its weld's path on the parts as they are)
        if let Some(weld) = self.weld_copied_in(name) {
            // (converted beads are no parts a root is fused into, least of all this one's own body)
            let mut parts = (*self.world_state().ok()?).clone();
            parts.bodies.retain(|b| self.weld_copied_in(&b.name).is_none());
            return course(&weld.settings, &parts);
        }
        let held = self.weld_beads.lock().ok()?;
        held.built.values().find(|b| b.beads.as_ref().is_ok_and(|v| v.iter().any(|bead| bead.name == name)))?.course.clone()
    }

    /// The names of the beads the view draws for welds `ids` (W87: a lit weld's beads).
    pub fn weld_bead_names(&self, ids: &[u64]) -> Vec<String> {
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        ids.iter()
            .filter_map(|id| held.built.get(id))
            .filter_map(|b| b.beads.as_ref().ok())
            .flat_map(|beads| beads.iter().map(|bead| bead.name.clone()))
            .collect()
    }

    /// The colour of the beads of welds without one of their own (the app's Settings): `None` for
    /// weld blue. The beads already built are recoloured, not built again.
    pub fn set_standard_bead_colour(&self, colour: Option<[u8; 3]>) {
        let Ok(mut held) = self.weld_beads.lock() else { return };
        let held = &mut *held;
        if held.standard == colour {
            return;
        }
        held.standard = colour;
        for built in held.built.values_mut() {
            paint(&mut built.beads, &built.settings, colour);
        }
        held.shown = None;
    }

    /// Whether weld `id`'s beads are hidden (its own eye).
    pub fn weld_hidden(&self, id: u64) -> bool {
        if let Some(own) = self.copy_hidden_weld_beads() {
            return own.contains(&id);
        }
        self.weld_beads.lock().is_ok_and(|held| held.hidden.contains(&id))
    }

    /// Hide or show weld `id`'s beads.
    pub fn set_weld_hidden(&self, id: u64, hidden: bool) {
        if self.is_copy {
            let mut all = self.hidden_weld_beads();
            if hidden {
                all.insert(id);
            } else {
                all.remove(&id);
            }
            self.set_hidden_weld_beads(all);
            return;
        }
        if let Ok(mut held) = self.weld_beads.lock() {
            if hidden {
                held.hidden.insert(id);
            } else {
                held.hidden.remove(&id);
            }
        }
    }

    /// The welds whose own beads are hidden, as an undo step keeps them.
    pub fn hidden_weld_beads(&self) -> BTreeSet<u64> {
        if let Some(own) = self.copy_hidden_weld_beads() {
            return own;
        }
        self.weld_beads.lock().map(|held| held.hidden.clone()).unwrap_or_default()
    }

    /// Hide the beads of exactly the welds `hidden`: what [`Session::hidden_weld_beads`] gave.
    pub fn set_hidden_weld_beads(&self, hidden: BTreeSet<u64>) {
        if self.is_copy {
            if let Ok(mut own) = self.copy_hidden_weld_beads.lock() {
                *own = Some(hidden);
            }
            return;
        }
        if let Ok(mut held) = self.weld_beads.lock() {
            held.hidden = hidden;
        }
    }

    /// What a copy hides of its own, once it changed that; none for a session that is no copy.
    pub(crate) fn copy_hidden_weld_beads(&self) -> Option<BTreeSet<u64>> {
        if !self.is_copy {
            return None;
        }
        self.copy_hidden_weld_beads.lock().ok().and_then(|own| own.clone())
    }

    /// Whether the Welds folder's eye is closed.
    pub fn welds_folder_hidden(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.folder_hidden)
    }

    /// Hide or show every weld's beads (the Welds folder's eye).
    pub fn set_welds_folder_hidden(&self, hidden: bool) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.folder_hidden = hidden;
        }
    }
}

#[test]
fn builder_words_turn_to_the_design_unit() {
    let words = "Legs of 12.70 mm run past the edge: 2 stretches, 30.0 mm in all; 4 mm² and 5 mm/s stay";
    assert_eq!(in_unit(words, "mm", 1.0), words);
    assert_eq!(in_unit(words, "in", 25.4), "Legs of 0.500 in run past the edge: 2 stretches, 1.18 in in all; 4 mm² and 5 mm/s stay");
    assert_eq!(in_unit("size z 10 mm does not fit", "cm", 10.0), "size z 1.0 cm does not fit");
}
