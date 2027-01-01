//! Measuring what a design keeps ([`KeptMeasurement`]): its faces, edges and bodies are found as a
//! review markup's are ([`crate::marked`]), by the lasting name, then the point picked, with exact
//! geometry, and measured as `inspect.measure` measures them ([`crate::measure_sel`]).
//!
//! `measurement.list` measures in the model the design shows. The evaluation measures the ones
//! that are parameters (#14145) in the model just after one step of the timeline ([`gauge`]), so
//! every program that works a design out has their numbers: nothing has to be set up first.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use cad_values::Plane;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::marked::{self, Found, MAX_COORD, Marked, Words};
use crate::measure_sel::{self, Between, Item, MeasureError, OnMesh, Pick};
use crate::measured_body::Timeline;
use crate::measurements::{CUT_AREA, Gauged, KeptMeasurement, MAX_MEASUREMENTS, MeasuredCut, MeasuredItem};
use crate::saved_sections::{SectionGeometry, SectionSupport, frame_as_made};
use crate::{Document, FeatureKind, IDENTITY, Mat, ModelBody, ModelState, map_plane, mat_inverse, mat_mul};

/// How what a measurement measures is looked for, and how a reason speaks of it.
const MEASURED: Words = Words { renamed: false, on_it: "", done: "measured", gone: "no longer exists" };

/// Where a kept measurement, or one of its items, stands in the design now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Found, and measured.
    Ok,
    /// Not in the model now but still in the design.
    NotNow,
    /// Deleted or replaced: nothing makes it any more.
    Lost,
    /// It is there but could not be measured.
    Unchecked,
}

/// The model as every measurement of one call reads it.
pub struct Scene {
    /// Each body as its own component has it.
    pub own: Arc<ModelState>,
    /// Each placement of each body, where the design shows it.
    pub world: Arc<ModelState>,
    pub placed: Vec<Placed>,
    /// The placements of each body, by its own name.
    of_body: HashMap<String, Vec<usize>>,
    /// Each placement of each component: which, its path and its own coordinates to the world's.
    placements: Vec<(u64, Vec<u64>, Mat)>,
    /// What became of each body since the feature that made it.
    pub timeline: Timeline,
    /// The model after one step of the timeline, where a parameter is measured: bodies are as
    /// their components have them, and no placement of them is picked.
    step: bool,
    /// How many features of the design made it, from the first.
    features: usize,
}

/// One placement of a body.
pub struct Placed {
    /// What the body is called in the world.
    pub world: String,
    pub body: String,
    pub component: u64,
    pub path: Vec<u64>,
    /// The body's own coordinates to the world's.
    pub frame: Mat,
}

impl Scene {
    /// The model as `doc` shows it: `own` as the components have it, `world` placed.
    pub fn shown(doc: &Document, own: Arc<ModelState>, world: Arc<ModelState>, timeline: Timeline) -> Scene {
        let placed: Vec<Placed> = doc
            .body_frames_with_source(&own)
            .into_iter()
            .map(|(world, body, component, path, frame)| Placed { world, body, component, path, frame })
            .collect();
        Scene {
            of_body: by_body(&placed),
            placements: doc.placements(),
            own,
            world,
            placed,
            timeline,
            step: false,
            features: doc.marker.unwrap_or(doc.features.len()),
        }
    }

    /// The model after the last of `steps`.
    pub fn after(doc: &Document, steps: &[(u64, Arc<ModelState>)]) -> Option<Scene> {
        let (last, own) = steps.last()?;
        let own = own.clone();
        let features = doc.features.iter().position(|f| f.id == *last).map_or(doc.features.len(), |i| i + 1);
        let components = doc.model_body_components(&own);
        let placed: Vec<Placed> = own
            .bodies
            .iter()
            .zip(components)
            .map(|(b, component)| Placed {
                world: b.name.clone(),
                body: b.definition_name().to_string(),
                component,
                path: Vec::new(),
                frame: IDENTITY,
            })
            .collect();
        let timeline = Timeline::through(doc, steps.iter().map(|(id, state)| (*id, state)));
        Some(Scene { of_body: by_body(&placed), placements: Vec::new(), world: own.clone(), own, placed, timeline, step: true, features })
    }

    /// Where the placement of `component` at `path` stands: its own coordinates to the world's.
    pub fn placement_of(&self, component: u64, path: &[u64]) -> Option<&Mat> {
        self.placements.iter().find(|(c, p, _)| *c == component && p == path).map(|(.., frame)| frame)
    }

    /// The frame of what the plane of a cut is `on`, whose component stands at `placement`. A step that
    /// turns its body, in place or into another component, turns that with it.
    pub fn followed_frame(&self, doc: &Document, on: &SectionSupport, placement: &Mat) -> Option<Mat> {
        let made = on.output.as_ref().map(|body| self.timeline.now(body, on.feature).frame);
        frame_as_made(doc, &self.own, on, made.as_ref().filter(|made| !crate::is_identity(made)), placement)
    }

    /// The placement of `body` that `item` was picked in, or where that stands now.
    fn placement(&self, doc: &Document, item: &MeasuredItem, body: &str) -> std::result::Result<&Placed, (Standing, String)> {
        let all = || self.of_body.get(body).into_iter().flatten().filter_map(|i| self.placed.get(*i));
        if self.step {
            return all().next().ok_or_else(|| (Standing::Unchecked, format!("`{}` could not be found", item.body)));
        }
        if let Some(found) = all().find(|p| p.path == item.path) {
            return Ok(found);
        }
        // The body is in another component now, or back in the one it came from (a step that moves
        // it, suppressed or not): the placement that shares most of the way from the top, when only
        // one does and the rest of the way there was the only one. A component put into another
        // one takes its measurements along when that is done (`occurrence.reparent`).
        let moved = |p: &&Placed| p.component != item.component;
        let shared = |p: &Placed| p.path.iter().zip(&item.path).take_while(|(a, b)| a == b).count();
        let most = all().filter(moved).map(shared).max();
        let mut there = all().filter(|p| moved(p) && Some(shared(p)) == most);
        if let (Some(found), None) = (there.next(), there.next())
            && item.path.get(shared(found)..).is_some_and(|rest| the_only_way(doc, rest))
        {
            return Ok(found);
        }
        // Never another placement than the one picked: that would be another number.
        let what = if item.placed.is_empty() { format!("the component with `{body}`") } else { format!("the component `{}`", item.placed) };
        if !item.path.is_empty() && marked::occurrence_name(doc, &item.path).is_none() {
            return Err((Standing::Lost, marked::component_removed(&item.placed)));
        }
        let component = item.path.last().map_or(Some(0), |id| doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.component));
        if component != Some(item.component) {
            return Err((Standing::Lost, format!("{what} was replaced by another one")));
        }
        if all().any(|p| moved(&p)) {
            return Err((
                Standing::Lost,
                format!("the body `{body}` was moved to another component, and which placement of it was measured can't be told"),
            ));
        }
        Err((Standing::NotNow, format!("{what} is not placed now: the feature that places it, or the active configuration, leaves it out")))
    }
}

/// The placements `placed` has of each body, by its own name.
fn by_body(placed: &[Placed]) -> HashMap<String, Vec<usize>> {
    let mut of_body: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, p) in placed.iter().enumerate() {
        of_body.entry(p.body.clone()).or_default().push(i);
    }
    of_body
}

/// Whether each of the occurrences `ids` is there and is the only placement of its component in
/// its parent: what was in it was in no other one.
fn the_only_way(doc: &Document, ids: &[u64]) -> bool {
    let placed: Vec<_> = if ids.is_empty() { Vec::new() } else { doc.active_occurrences().map(|o| (o.id, (o.parent, o.component))).collect() };
    ids.iter().all(|id| {
        let of = placed.iter().find(|(o, _)| o == id).map(|(_, of)| of);
        of.is_some_and(|of| placed.iter().filter(|(_, other)| other == of).count() == 1)
    })
}

/// What an item measures, found in the model as it is now.
pub struct Spot<'a> {
    /// The body in its own component, and the face or edge of it.
    pub body: &'a ModelBody,
    pub index: Option<usize>,
    /// The point picked, or the nearest one now, in the body's own coordinates.
    pub at: Option<[f64; 3]>,
    pub placed: &'a Placed,
}

/// Find `item` in the model as it is now, or say why it can't be.
pub fn find<'a>(doc: &Document, scene: &'a Scene, item: &MeasuredItem) -> std::result::Result<Spot<'a>, (Standing, String)> {
    let body = scene.timeline.now(&item.body, item.maker);
    let found =
        marked_as(item, &body.name, body.maker).ok_or_else(|| (Standing::Unchecked, format!("what was picked on `{}` can't be read", item.body)))?;
    if item.gone {
        return Err((Standing::Lost, format!("the body `{}` {}", item.body, MEASURED.gone)));
    }
    let has = |b: &ModelBody| match item.kind.as_str() {
        "face" => !marked::faces_named(b, &item.name).is_empty(),
        "edge" => marked::edge_face_names(b).iter().any(|n| marked::same_edge_faces(n, &item.name)),
        _ => false,
    };
    let put = |b: &ModelBody, at: Vec3| {
        let frame = if body.is(b) { body.frame } else { scene.timeline.onto(&item.body, item.maker, b, &has) };
        crate::apply_point(&frame, at)
    };
    let (found, on) = marked::stand_on(doc, &scene.own, found, &MEASURED, &put);
    let at = match found {
        Found::Hidden { why, .. } => return Err((Standing::NotNow, why)),
        Found::Gone { why, .. } => return Err((Standing::Lost, why)),
        Found::Unchecked { why } => return Err((Standing::Unchecked, why)),
        Found::Anchored { at } => at,
        Found::Moved { at, .. } => Some(at),
    };
    let (body, index) = on.ok_or_else(|| (Standing::Unchecked, format!("`{}` could not be found", item.body)))?;
    let placed = scene.placement(doc, item, body.definition_name())?;
    Ok(Spot { body, index, at, placed })
}

/// Where one item stands now.
pub struct Stand {
    /// The body as the model shows it, and the placement it is in; of an item that is not there,
    /// what it was picked on.
    pub body: String,
    pub path: Vec<u64>,
    /// The face or edge of it, and the point picked on that, where the model shows it.
    pub index: Option<usize>,
    pub at: Option<[f64; 3]>,
    /// Whether it is there to be measured, or why not.
    pub found: std::result::Result<(), (Standing, String)>,
}

/// Find `item` in `scene` ([`find`]).
pub fn stand(doc: &Document, scene: &Scene, item: &MeasuredItem) -> Stand {
    match find(doc, scene, item) {
        Err(why) => Stand { body: item.body.clone(), path: item.path.clone(), index: None, at: None, found: Err(why) },
        Ok(Spot { index, at, placed, .. }) => Stand {
            body: placed.world.clone(),
            path: placed.path.clone(),
            index,
            at: at.map(|p| marked::point(crate::apply_point(&placed.frame, Vec3::from(p)))),
            found: Ok(()),
        },
    }
}

/// `item` as a record marks it on `body`, which `maker` made: its body now, with the point where
/// that was first (`None`: a kind this version does not know, or a point it can't use).
fn marked_as<'a>(item: &'a MeasuredItem, body: &'a str, maker: u64) -> Option<Marked<'a>> {
    let at = item.at.filter(|p| p.iter().all(|c| c.is_finite() && c.abs() <= MAX_COORD));
    let config = item.config.as_deref();
    match item.kind.as_str() {
        "face" => Some(Marked::Face { body, maker, face: &item.name, at: at?, config }),
        "edge" => Some(Marked::Edge { body, maker, edge: &item.name, at: at?, config }),
        "body" => Some(Marked::Body { body, maker, at: None, config }),
        _ => None,
    }
}

/// Where what a measurement measures stands now.
pub struct Stands {
    pub items: Vec<Stand>,
    /// The plane of a cut where [`Scene::world`] has the body, or why it has none. `None`: nothing is cut,
    /// or the body is not there.
    pub cut: Option<std::result::Result<Plane, (Standing, String)>>,
}

impl Stands {
    /// Why something is missing. What is lost stays lost, so it is said before what may come back.
    pub fn missing(&self) -> Option<(Standing, String)> {
        let cut = self.cut.as_ref().and_then(|cut| cut.as_ref().err());
        let first = |state: Standing| self.items.iter().filter_map(|i| i.found.as_ref().err()).chain(cut).find(|(s, _)| *s == state);
        [Standing::Lost, Standing::NotNow, Standing::Unchecked].into_iter().find_map(first).cloned()
    }
}

/// Find what `kept` measures in `scene`.
pub fn stands(doc: &Document, scene: &Scene, kept: &KeptMeasurement) -> Stands {
    let items: Vec<Stand> = kept.items.iter().take(3).map(|item| stand(doc, scene, item)).collect();
    let on = kept.items.first().zip(items.first().filter(|stand| stand.found.is_ok()));
    let cut = kept.cut.as_ref().zip(on).map(|(cut, (item, stand))| cut_plane(doc, scene, item, stand, cut));
    Stands { items, cut }
}

/// The plane of `cut` where `scene` has the body of `item`, which stands at `stand`.
fn cut_plane(doc: &Document, scene: &Scene, item: &MeasuredItem, stand: &Stand, cut: &MeasuredCut) -> std::result::Result<Plane, (Standing, String)> {
    let unclear = || (Standing::Unchecked, format!("the plane that cuts `{}` can't be found", item.body));
    let distance = doc.cut_distance(cut).map_err(|why| (Standing::Unchecked, why))?;
    let there = scene.placed.iter().find(|p| p.world == stand.body).ok_or_else(unclear)?;
    // (after a step components have no places)
    let place = |component: u64, path: &[u64]| {
        let placed = if scene.step { Some(IDENTITY) } else { scene.placement_of(component, path).copied() };
        placed.ok_or_else(|| (Standing::NotNow, "the component its plane is in is not placed now".to_string()))
    };
    let apart = || (Standing::Unchecked, format!("`{}` and the plane that cuts it are in different components there", item.body));
    let frame = match &cut.support {
        Some(on) => {
            let on = support_now(doc, scene, there, cut, on);
            if scene.step && there.component != on.component {
                return Err(apart());
            }
            scene.followed_frame(doc, &on, &place(on.component, &on.path)?).ok_or_else(|| no_support(doc, scene, &on))?
        }
        // It is where it was beside the body, which a step can have taken to another component.
        None => match scene.own.body(&there.body).and_then(|body| taken_along(doc, scene.features, body, item.component, there.component)) {
            Some(along) => mat_mul(&place(there.component, &there.path)?, &along),
            None if scene.step => return Err(apart()),
            None => place(item.component, &item.path)?,
        },
    };
    let mut plane = map_plane(&frame, &cut.plane).ok_or_else(unclear)?.offset(-distance);
    // As its component has it, a body can be in coordinates of its own.
    if let Some(offset) = scene.own.body(&stand.body).filter(|_| scene.step).and_then(|body| doc.model_body_offset(body)) {
        plane = mat_inverse(offset).and_then(|back| map_plane(&back, &plane)).ok_or_else(unclear)?;
    }
    if plane.origin.is_finite() && plane.x.is_finite() && plane.y.is_finite() { Ok(plane) } else { Err(unclear()) }
}

/// What the plane of `cut` is `on` where it is now: a step that takes the body of a face or an edge
/// to another component takes that along, whether it is the body cut, which is `there`, or another.
fn support_now(doc: &Document, scene: &Scene, there: &Placed, cut: &MeasuredCut, on: &SectionSupport) -> SectionSupport {
    let mut now = on.clone();
    let Some(of) = cut.support_body() else { return now };
    let found = Some(there).filter(|p| p.body == of.body).or_else(|| scene.placement(doc, &of, &of.body).ok());
    if let Some(found) = found.filter(|p| p.component != on.component) {
        (now.component, now.path) = (found.component, found.path.clone());
    }
    now
}

/// How the steps that move a body to another component take what stands beside it along: the
/// coordinates of `from` to those of `there`, where `body` is after the first `steps` features of
/// `doc`. By the later ones and the suppressed ones, which it has yet to go through; else by those
/// it went through. `None`: no such steps lead there.
pub(crate) fn taken_along(doc: &Document, steps: usize, body: &ModelBody, from: u64, there: u64) -> Option<Mat> {
    let moves = |done: bool| {
        doc.features.iter().enumerate().filter_map(move |(i, f)| match &f.kind {
            FeatureKind::BodyTransfer { bodies, from, to, transform } if (i < steps && !f.suppressed) == done => {
                bodies.iter().any(|b| b.as_ref() as &str == body.name).then_some((*from, *to, *transform))
            }
            _ => None,
        })
    };
    // A step moves the body as it was made: where its component had it is no part of `transform`.
    let from_there = |transform: &Mat, offset: Option<&Mat>| offset.map_or(Some(*transform), |o| Some(mat_mul(transform, &mat_inverse(o)?)));
    let (mut at, mut way, mut offset) = (there, IDENTITY, doc.model_body_offset(body));
    let mut found = (there == from).then_some(IDENTITY);
    for (before, to, transform) in moves(false) {
        if before != at {
            continue;
        }
        way = mat_mul(&from_there(&transform, offset.take())?, &way);
        at = to;
        if at == from {
            found = Some(way);
        }
    }
    if let Some(way) = found {
        return mat_inverse(&way);
    }
    let done: Vec<_> = moves(true).collect();
    let (mut at, mut way) = (there, IDENTITY);
    for (n, (before, to, transform)) in done.iter().enumerate().rev() {
        if *to != at {
            continue;
        }
        let offset = doc.body_offsets.get(&body.name).filter(|_| n == 0);
        way = mat_mul(&way, &from_there(transform, offset)?);
        at = *before;
        if at == from {
            return Some(way);
        }
    }
    None
}

/// Why what a cut's plane is `on` is not there.
fn no_support(doc: &Document, scene: &Scene, on: &SectionSupport) -> (Standing, String) {
    let Some(feature) = doc.feature(on.feature) else {
        return (Standing::Lost, format!("`{}`, which its plane is on, was deleted", on.label));
    };
    let datum = matches!(on.geometry, SectionGeometry::Plane | SectionGeometry::Axis);
    if datum && feature.component != on.component {
        return (Standing::Lost, format!("`{}`, which its plane is on, is in another component now", feature.name));
    }
    if !datum && scene.own.bodies.iter().any(|b| b.feature == on.feature) {
        return (Standing::Lost, format!("the face or edge of `{}` its plane is on can no longer be found", on.label));
    }
    (Standing::NotNow, format!("`{}`, which its plane is on, is not in the model there: suppressed, failed or a later step", feature.name))
}

/// Most numbers a [`MeasuredCache`] holds; it starts over when full.
const MAX_CACHED: usize = 4 * MAX_MEASUREMENTS;

/// Exact numbers measured before, by what was measured and its bodies' geometry where they stood
/// ([`ModelBody::geometry_key`]): the same body at the same place gives the same number.
#[derive(Default)]
pub struct MeasuredCache(HashMap<MeasuredKey, Number>);

impl MeasuredCache {
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(PartialEq, Eq, Hash)]
struct MeasuredKey {
    value: String,
    /// Each item's kind, point picked (its bits), the index of the face or edge that is now, and its
    /// body's geometry key.
    items: Vec<(String, Option<[u64; 3]>, Option<usize>, u64)>,
    /// The plane of a cut (the bits of its origin and axes).
    cut: Option<[[u64; 3]; 3]>,
}

/// What `kept` found at `items` is remembered by (`None`: it is measured each time). A volume is,
/// since a sheet's perforations are taken off it and are no part of its body. So is a cut, which a
/// perforated sheet has none of.
fn measured_key(scene: &Scene, kept: &KeptMeasurement, stands: &Stands) -> Option<MeasuredKey> {
    let perforated = || scene.own.surface_sheets.iter().any(|sheet| !sheet.perforations.is_empty());
    if (kept.value == "volume" && !scene.step) || (matches!(kept.value.as_str(), "volume" | CUT_AREA) && perforated()) {
        return None;
    }
    let of = |(item, found): (&MeasuredItem, &Stand)| {
        let geometry = scene.world.body(&found.body)?.geometry_key()?;
        Some((item.kind.clone(), item.at.map(|p| p.map(f64::to_bits)), found.index, geometry))
    };
    let bits = |v: Vec3| [v.x, v.y, v.z].map(f64::to_bits);
    let cut = stands.cut.as_ref().and_then(|cut| cut.as_ref().ok()).map(|p| [p.origin, p.x, p.y].map(bits));
    Some(MeasuredKey { value: kept.value.clone(), items: kept.items.iter().zip(&stands.items).map(of).collect::<Option<_>>()?, cut })
}

/// Measure `kept`, all of which was found, unless nothing it measures has changed or
/// moved since it was measured last. A number read off the display mesh is never remembered: the
/// mesh is not the body's geometry.
pub fn measure_changed(
    cache: &Mutex<MeasuredCache>,
    scene: &Scene,
    kept: &KeptMeasurement,
    stands: &Stands,
) -> std::result::Result<Number, MeasureError> {
    let key = measured_key(scene, kept, stands);
    if let Some(key) = &key
        && let Ok(cache) = cache.lock()
        && let Some(number) = cache.0.get(key)
    {
        return Ok(*number);
    }
    let number = measure(scene, kept, stands)?;
    if let Some(key) = key.filter(|_| number.exact)
        && let Ok(mut cache) = cache.lock()
    {
        if cache.0.len() >= MAX_CACHED {
            cache.0.clear();
        }
        cache.0.insert(key, number);
    }
    Ok(number)
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TIMES_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many numbers this thread measured since the last call: those the cache gave are not among
/// them.
#[cfg(any(test, feature = "test-support"))]
pub fn take_times_measured() -> usize {
    TIMES_MEASURED.with(std::cell::Cell::take)
}

/// A number measured (mm, degrees, mm² or mm³), whether it was read off the exact shape, and for a distance its two ends.
#[derive(Clone, Copy)]
pub struct Number {
    pub value: f64,
    pub exact: bool,
    pub ends: Option<([f64; 3], [f64; 3])>,
}

/// The area where `plane` cuts the body at `stand`.
fn measure_cut(scene: &Scene, stand: &Stand, plane: &Plane) -> std::result::Result<Number, String> {
    let body = scene.world.body(&stand.body).ok_or_else(|| format!("no body `{}`", stand.body))?;
    let inexact = |why: &str| format!("the cut of `{}` can't be measured exactly: {why}", stand.body);
    let own = body.definition_name();
    if scene.own.surface_sheets.iter().any(|sheet| sheet.body == own && !sheet.perforations.is_empty()) {
        return Err(inexact("the holes of its perforation are not in the body"));
    }
    let regions = measure_sel::cut_regions(body, plane).map_err(|why| inexact(&why))?;
    if regions.is_empty() {
        return Err(format!("the plane doesn't cut `{}`", stand.body));
    }
    Ok(Number { value: regions.iter().map(|r| r.area).sum(), exact: true, ends: None })
}

/// Measure `kept`, all of which was found.
fn measure(scene: &Scene, kept: &KeptMeasurement, stands: &Stands) -> std::result::Result<Number, MeasureError> {
    let failed = |why: String| MeasureError::Failed(why);
    let value = kept.value.as_str();
    let of = match value {
        "distance" | "max_distance" => "two different items",
        "center_distance" => "two items, one of them round",
        "angle" => "two flat faces or straight edges, or one arc",
        "diameter" | "radius" => "one round face, circle or arc",
        "length" => "one edge",
        "area" => "one face",
        "volume" => "one closed body",
        CUT_AREA => "one closed body and a plane that cuts it",
        _ => return Err(failed(format!("this version can't measure `{value}`: update SolidCraft"))),
    };
    #[cfg(any(test, feature = "test-support"))]
    TIMES_MEASURED.with(|c| c.set(c.get() + 1));
    if value == CUT_AREA {
        let ([stand], Some(Ok(plane))) = (stands.items.as_slice(), &stands.cut) else {
            return Err(failed(format!("`{value}` is measured of {of}")));
        };
        return measure_cut(scene, stand, plane)
            .map_err(|why| if solidcraft_kernel::watch::cancelled() { MeasureError::Cancelled } else { failed(why) });
    }
    let st = &scene.world;
    let mut picks: Vec<Pick<'_>> = Vec::new();
    for (item, stand) in kept.items.iter().zip(&stands.items) {
        let body = stand.body.as_str();
        let pick = match stand.index {
            None => Pick::Body { name: body },
            Some(index) => {
                let face = item.kind == "face";
                let (index, point) = measure_sel::resolve_pick(st, face, body, None, Some(index)).map_err(failed)?;
                if face { Pick::Face { body, index } } else { Pick::Edge { body, index, point: Some(point) } }
            }
        };
        // One thing picked twice is one thing.
        let same = |other: &Pick<'_>| match (other, &pick) {
            (Pick::Face { body: a, index: i }, Pick::Face { body: b, index: j }) => a == b && i == j,
            (Pick::Edge { body: a, index: i, .. }, Pick::Edge { body: b, index: j, .. }) => a == b && i == j,
            _ => false,
        };
        if !picks.iter().any(same) {
            picks.push(pick);
        }
    }
    let described = picks.iter().map(|pick| measure_sel::describe_as(st, &scene.own, *pick, true)).collect::<Option<Vec<Item>>>();
    let mut described = described.ok_or_else(|| failed("it could not be measured".into()))?;
    let found = match described.as_mut_slice() {
        [one] => figure(value, one),
        [a, b] => measure_sel::measure_items(st, a, b).map(|(out, on_mesh)| between(value, out, on_mesh))?,
        _ => None,
    };
    found.filter(|n| n.value.is_finite()).ok_or_else(|| failed(format!("`{value}` is measured of {of}")))
}

/// The number `value` names of one item.
fn figure(value: &str, item: &Item) -> Option<Number> {
    let (key, drawn) = match value {
        "angle" => ("angle_deg", item.on_mesh.angle),
        "diameter" => ("diameter", item.on_mesh.round),
        "radius" => ("radius", item.on_mesh.round),
        "length" => ("length_mm", item.on_mesh.length),
        "area" => ("area_mm2", item.on_mesh.area),
        "volume" => ("volume_mm3", item.on_mesh.volume),
        _ => return None,
    };
    Some(Number { value: item.json.get(key)?.as_f64()?, exact: !drawn, ends: None })
}

/// The number `value` names between two items.
fn between(value: &str, out: Between, on_mesh: OnMesh) -> Option<Number> {
    let (found, drawn) = match value {
        "distance" => (out.closest, on_mesh.distance),
        "center_distance" => (out.centres, on_mesh.center_distance),
        "max_distance" => (out.farthest, on_mesh.max),
        "angle" => return Some(Number { value: out.angle_deg?, exact: !on_mesh.angle, ends: None }),
        _ => return None,
    };
    let (value, from, to) = found?;
    Some(Number { value, exact: !drawn, ends: (from.is_finite() && to.is_finite()).then(|| (from.into(), to.into())) })
}

/// The numbers parameters were measured at, of every design: evaluating has no session to keep them.
static AT_STEPS: LazyLock<Mutex<MeasuredCache>> = LazyLock::new(Default::default);

/// Each of `kept` measured in the model after the last of `steps`: its parameter's value.
pub(crate) fn gauge(doc: &Document, kept: &[&KeptMeasurement], steps: &[(u64, Arc<ModelState>)]) -> Vec<Gauged> {
    let Some(scene) = Scene::after(doc, steps) else {
        return kept.iter().map(|_| Err("there is no body at the step it is measured after".into())).collect();
    };
    kept.iter().map(|m| gauge_one(doc, &AT_STEPS, &scene, m)).collect()
}

/// `kept` measured in `scene` as a parameter: the number (radians for an angle), or why there is
/// none.
pub fn gauge_one(doc: &Document, cache: &Mutex<MeasuredCache>, scene: &Scene, kept: &KeptMeasurement) -> Gauged {
    if let Some(why) = no_parameter(kept) {
        return Err(why.into());
    }
    let stands = stands(doc, scene, kept);
    let component = |stand: &Stand| scene.placed.iter().find(|p| stand.found.is_ok() && p.world == stand.body).map(|p| p.component);
    let components: Vec<u64> = stands.items.iter().filter_map(component).collect();
    if let Some((_, why)) = stands.missing() {
        return Err(why);
    }
    if components.windows(2).any(|w| w.first() != w.last()) {
        return Err("its two bodies are in different components there, and components are placed after every step".into());
    }
    let number = measure_changed(cache, scene, kept, &stands).map_err(|e| e.to_string())?;
    if !number.exact {
        return Err(NOT_EXACT.into());
    }
    Ok(if kept.value == "angle" { number.value.to_radians() } else { number.value })
}

/// Why a number read off the display mesh is no parameter.
pub const NOT_EXACT: &str = "it can only be read off the display mesh, which is about right but not exact";

/// Why `kept` can never be a parameter, whatever the model (`None`: it can).
pub fn no_parameter(kept: &KeptMeasurement) -> Option<&'static str> {
    if kept.kind().is_none() {
        return Some("this version can't measure it: update SolidCraft");
    }
    let between = kept.items.windows(2).any(|w| w.first().map(|i| &i.path) != w.last().map(|i| &i.path));
    let on = kept.cut.as_ref().and_then(|cut| cut.support.as_ref());
    let apart = on.zip(kept.items.first()).is_some_and(|(on, item)| (on.component, &on.path) != (item.component, &item.path));
    between
        .then_some("it is between two placed components, and components are placed after every step of the timeline")
        .or(apart.then_some("its plane is in another placed component than the body, and components are placed after every step of the timeline"))
}
