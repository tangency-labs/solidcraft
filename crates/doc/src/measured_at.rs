//! Measuring what a design keeps ([`KeptMeasurement`]): its faces, edges and bodies are found as a
//! review markup's are ([`crate::marked`]), by the lasting name, then the point picked, with exact
//! geometry, and measured as `inspect.measure` measures them ([`crate::measure_sel`]).
//!
//! `measurement.list` measures in the model the design shows. The evaluation measures the ones
//! that are parameters (#14145) in the model just after one step of the timeline ([`gauge`]), so
//! every program that works a design out has their numbers: nothing has to be set up first.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use solidcraft_kernel::api::record::Vec3;

use crate::marked::{self, Found, MAX_COORD, Marked, Words};
use crate::measure_sel::{self, Between, Item, MeasureError, OnMesh, Pick};
use crate::measured_body::Timeline;
use crate::measured_mass::{self, Weighed};
use crate::measurements::{Gauged, KeptMeasurement, MAX_ITEMS, MAX_MEASUREMENTS, MeasuredItem};
use crate::{Document, FeatureKind, IDENTITY, Mat, ModelBody, ModelState, mat_inverse, mat_mul};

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
    /// What became of each body since the feature that made it.
    pub timeline: Timeline,
    /// The model after one step of the timeline, where a parameter is measured: bodies are where
    /// their components have them ([`Placed::frame`]), and no placement of them is picked.
    pub(crate) step: bool,
    /// The design as it is shown, or as it is after that step, and where its components are placed.
    design: Arc<Document>,
    places: OnceLock<Vec<(u64, Vec<u64>, Mat)>>,
    /// What the bodies of the measurements so far have of a mass, a centre and an inertia.
    pub(crate) weighed: Mutex<Vec<Weighed>>,
}

/// One placement of a body.
pub struct Placed {
    /// What the body is called in the world.
    pub world: String,
    pub body: String,
    pub component: u64,
    pub path: Vec<u64>,
    /// The body's own coordinates to the world's, or after a step to its component's.
    pub frame: Mat,
}

impl Scene {
    /// The model as `design` shows it: `own` as the components have it, `world` placed.
    pub fn shown(design: Arc<Document>, own: Arc<ModelState>, world: Arc<ModelState>, timeline: Timeline) -> Scene {
        let placed: Vec<Placed> = design
            .body_frames_with_source(&own)
            .into_iter()
            .map(|(world, body, component, path, frame)| Placed { world, body, component, path, frame })
            .collect();
        Scene { of_body: by_body(&placed), own, world, placed, timeline, step: false, design, places: OnceLock::new(), weighed: Mutex::default() }
    }

    /// The model after the last of `steps`.
    pub fn after(doc: &Document, steps: &[(u64, Arc<ModelState>)]) -> Option<Scene> {
        let (last, own) = steps.last()?;
        let own = own.clone();
        // Placements a later step makes are not there yet.
        let mut design = doc.clone();
        design.marker = doc.features.iter().position(|f| f.id == *last).map(|i| i + 1);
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
                frame: doc.model_body_offset(b).copied().unwrap_or(IDENTITY),
            })
            .collect();
        let timeline = Timeline::through(doc, steps.iter().map(|(id, state)| (*id, state)));
        Some(Scene {
            of_body: by_body(&placed),
            world: own.clone(),
            own,
            placed,
            timeline,
            step: true,
            design: Arc::new(design),
            places: OnceLock::new(),
            weighed: Mutex::default(),
        })
    }

    /// The design whose placements stand here.
    pub fn design(&self) -> &Document {
        &self.design
    }

    /// The coordinates of `component` at the placement `path` to the ones measured in: the design's,
    /// or after a step the component's own.
    pub fn place(&self, component: u64, path: &[u64]) -> std::result::Result<Mat, String> {
        if self.step || path.is_empty() {
            return Ok(IDENTITY);
        }
        let found = self.places().iter().find(|(c, p, _)| *c == component && p == path).map(|(.., m)| *m);
        found.ok_or_else(|| "the component it measures is not placed now".into())
    }

    /// The body `stand` is on: its name in its own component, that component and the placement.
    pub fn stands_on(&self, stand: &Stand) -> Option<(&str, u64, &[u64])> {
        let placed = self.placed.iter().find(|p| p.world == stand.body)?;
        Some((&placed.body, placed.component, &placed.path))
    }

    /// The axis of the straight edge or the round face `item`, in the coordinates measured in.
    pub fn axis_of(&self, doc: &Document, item: &MeasuredItem) -> std::result::Result<(Vec3, Vec3), String> {
        self.axis_on(&find(doc, self, item).map_err(|(_, why)| why)?, item)
    }

    /// [`Self::axis_of`] what was found at `spot`.
    pub(crate) fn axis_on(&self, spot: &Spot<'_>, item: &MeasuredItem) -> std::result::Result<(Vec3, Vec3), String> {
        let index = spot.index.ok_or("a body has no axis")?;
        let line =
            if item.kind == "edge" { crate::construct::line_of_edge(spot.body, index) } else { crate::construct::line_of_face(spot.body, index) };
        let (origin, along) = line.map_err(|e| e.to_string())?;
        let frame = &spot.placed.frame;
        Ok((crate::apply_point(frame, origin), crate::apply_vector(frame, along)))
    }

    /// The coordinates of the component of the feature `feature` to the ones measured in, for what
    /// is measured in `component` at the placement `path`. Or why they can't be told.
    pub(crate) fn place_of_feature(&self, doc: &Document, feature: u64, (component, path): (u64, &[u64])) -> std::result::Result<Mat, String> {
        let own = doc.feature(feature).map_or(component, |f| f.component);
        if own == component {
            return self.place(component, path);
        }
        if self.step {
            return Err(in_another_component(&doc.feature_label(feature)));
        }
        // The placement of its component that shares most of the way from the top, when only one does.
        let shared = |p: &[u64]| p.iter().zip(path).take_while(|(a, b)| a == b).count();
        let all = || self.places().iter().filter(|(c, ..)| *c == own);
        let most = all().map(|(_, p, _)| shared(p)).max();
        let mut there = all().filter(|(_, p, _)| Some(shared(p)) == most);
        match (there.next(), there.next()) {
            (Some((.., place)), None) => Ok(*place),
            (None, _) => Err(format!("the component of {}, which it is about, is not placed now", doc.feature_label(feature))),
            _ => {
                Err(format!("the component of {}, which it is about, is placed more than once: which one can't be told", doc.feature_label(feature)))
            }
        }
    }

    /// Each placement in the design as it is shown.
    fn places(&self) -> &[(u64, Vec<u64>, Mat)] {
        self.places.get_or_init(|| self.design.placements())
    }

    /// The model measured in, with the bodies of `items` where their component has them. After a
    /// step they are as they were made, and one can have been moved in its component since (an
    /// import, [`Document::body_offsets`]).
    fn model_for(&self, items: &[Stand]) -> std::result::Result<Arc<ModelState>, MeasureError> {
        if !self.step || self.design.occurrences.is_empty() {
            return Ok(self.world.clone());
        }
        let picked = |p: &&Placed| !crate::is_identity(&p.frame) && items.iter().any(|i| i.body == p.world);
        let mut model = self.world.clone();
        for moved in self.placed.iter().filter(picked) {
            if let Some(body) = Arc::make_mut(&mut model).bodies.iter_mut().find(|b| b.name == moved.world) {
                *body = crate::eval::placed_body(body, &moved.frame).map_err(|e| MeasureError::Failed(e.to_string()))?;
            }
        }
        Ok(model)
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
            && !self.timeline.transferred_from(doc, item.component, &item.body, item.maker)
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

/// Why what a moment is about, called `what`, can't be used after a step of the timeline.
pub(crate) fn in_another_component(what: &str) -> String {
    format!("it is about {what}, which is in another component, and components are placed after every step of the timeline")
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
    if item.deferred.is_some() {
        return Err(if doc.links.get(&item.component).is_some_and(|link| link.feature == item.maker) {
            (Standing::NotNow, format!("the body `{}` is not available in the linked design now", item.body))
        } else {
            (Standing::Lost, format!("the link that supplied `{}` no longer exists", item.body))
        });
    }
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
    /// The body as the model shows it (of a component: what that is called), and the placement it is
    /// in; of an item that is not there, what it was picked on.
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
    if item.kind == "component" {
        return match component_now(doc, scene, item) {
            Ok(body) => Stand { body, path: if scene.step { Vec::new() } else { item.path.clone() }, index: None, at: None, found: Ok(()) },
            Err(why) => Stand { body: item.placed.clone(), path: item.path.clone(), index: None, at: None, found: Err(why) },
        };
    }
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

/// What the placed component `item` is called now, or why it is not there.
fn component_now(doc: &Document, scene: &Scene, item: &MeasuredItem) -> std::result::Result<String, (Standing, String)> {
    let Some(placement) = item.path.last() else { return Ok(doc.name.clone()) };
    let what = format!("the component `{}`", item.placed);
    if marked::occurrence_name(doc, &item.path).is_none() {
        return Err((Standing::Lost, marked::component_removed(&item.placed)));
    }
    let Some(placed) = doc.occurrences.iter().find(|o| o.id == *placement && o.component == item.component) else {
        return Err((Standing::Lost, format!("{what} was replaced by another one")));
    };
    // (after a step it is measured in its own coordinates, wherever it is placed later)
    if !scene.step && scene.place(item.component, &item.path).is_err() {
        return Err((Standing::NotNow, format!("{what} is not placed now: the feature that places it, or the active configuration, leaves it out")));
    }
    Ok(placed.name.clone())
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

/// Why one of `items` was not found. What is lost stays lost, so it is said before what may come
/// back.
pub fn missing(items: &[Stand]) -> Option<(Standing, String)> {
    let first = |state: Standing| items.iter().filter_map(|i| i.found.as_ref().err()).find(|(s, _)| *s == state);
    [Standing::Lost, Standing::NotNow, Standing::Unchecked].into_iter().find_map(first).cloned()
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
    items: Vec<MeasuredPick>,
}

#[derive(PartialEq, Eq, Hash)]
struct MeasuredPick {
    // One thing picked twice is measured as one. Two placements can have the same geometry at the
    // same place and still be two different picks.
    body: String,
    kind: String,
    at: Option<[u64; 3]>,
    index: Option<usize>,
    geometry: u64,
    /// Where its component has the body, when that is no part of the geometry ([`Scene::model_for`]).
    frame: Option<[[u64; 4]; 4]>,
}

/// What `kept` found at `items` is remembered by (`None`: it is measured each time). A volume is,
/// since a sheet's perforations are taken off it and are no part of its body. What bodies weigh is no
/// part of their geometry either, so nothing that depends on it is remembered here.
fn measured_key(scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> Option<MeasuredKey> {
    let perforated = || scene.own.surface_sheets.iter().any(|sheet| !sheet.perforations.is_empty());
    if kept.value == "volume" && (!scene.step || perforated()) {
        return None;
    }
    let of = |(item, found): (&MeasuredItem, &Stand)| {
        let geometry = scene.world.body(&found.body)?.geometry_key()?;
        let at = item.at.map(|p| p.map(f64::to_bits));
        let placed = scene.of_body.get(&found.body).into_iter().flatten().find_map(|i| scene.placed.get(*i));
        let moved = placed.filter(|p| scene.step && !crate::is_identity(&p.frame));
        let frame = moved.map(|p| p.frame.map(|column| column.map(f64::to_bits)));
        Some(MeasuredPick { body: found.body.clone(), kind: item.kind.clone(), at, index: found.index, geometry, frame })
    };
    Some(MeasuredKey { value: kept.value.clone(), items: kept.items.iter().zip(items).map(of).collect::<Option<_>>()? })
}

/// Measure `kept`, all of whose `items` were found, unless nothing it measures has changed or
/// moved since it was measured last. A number read off the display mesh is never remembered: the
/// mesh is not the body's geometry.
pub fn measure_changed(
    cache: &Mutex<MeasuredCache>,
    scene: &Scene,
    kept: &KeptMeasurement,
    items: &[Stand],
) -> std::result::Result<Number, MeasureError> {
    if measured_mass::is_physical(&kept.value, &kept.items) {
        return Ok(Number { values: measured_mass::measure(scene, kept, items)?, exact: true, ends: None });
    }
    let key = measured_key(scene, kept, items);
    if let Some(key) = &key
        && let Ok(cache) = cache.lock()
        && let Some(number) = cache.0.get(key)
    {
        return Ok(number.clone());
    }
    let number = measure(scene, kept, items)?;
    if let Some(key) = key.filter(|_| number.exact)
        && let Ok(mut cache) = cache.lock()
    {
        if cache.0.len() >= MAX_CACHED {
            cache.0.clear();
        }
        cache.0.insert(key, number.clone());
    }
    Ok(number)
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    pub(crate) static TIMES_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many numbers this thread measured since the last call: those the cache gave are not among
/// them.
#[cfg(any(test, feature = "test-support"))]
pub fn take_times_measured() -> usize {
    TIMES_MEASURED.with(std::cell::Cell::take)
}

/// What a measurement measured, whether it was read off the exact shape, and for a distance its two
/// ends.
#[derive(Clone)]
pub struct Number {
    /// In the order of [`KeptMeasurement::parts`]: mm, degrees, mm², mm³, g, g·mm² or mm⁴.
    pub values: Vec<f64>,
    pub exact: bool,
    pub ends: Option<([f64; 3], [f64; 3])>,
}

/// Measure `kept` of `items`, all of which were found.
fn measure(scene: &Scene, kept: &KeptMeasurement, items: &[Stand]) -> std::result::Result<Number, MeasureError> {
    let failed = |why: String| MeasureError::Failed(why);
    let value = kept.value.as_str();
    let of = match value {
        "distance" | "max_distance" => "two different items",
        "center_distance" => "two items, one of them round",
        "angle" => "two flat faces or straight edges, or one arc",
        "diameter" | "radius" => "one round face, circle or arc",
        "length" => "one edge",
        "area" => "one face",
        "volume" => "closed bodies or one component",
        "second_moments_of_area" => "one flat face, and with a straight edge along it the X axis",
        _ => return Err(failed(format!("this version can't measure `{value}`: update SolidCraft"))),
    };
    #[cfg(any(test, feature = "test-support"))]
    TIMES_MEASURED.with(|c| c.set(c.get() + 1));
    let st = &*scene.model_for(items)?;
    let mut picks: Vec<Pick<'_>> = Vec::new();
    for (item, stand) in kept.items.iter().zip(items) {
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
        items if value == "second_moments_of_area" => {
            let found = measure_sel::area_moments(st, items);
            found.map(|m| Number { values: vec![m.ixx, m.iyy, m.ixy], exact: true, ends: None })
        }
        [one] => figure(value, one),
        [a, b] => measure_sel::measure_items(st, a, b).map(|(out, on_mesh)| between(value, out, on_mesh))?,
        _ => None,
    };
    found.filter(|n| n.values.iter().all(|v| v.is_finite())).ok_or_else(|| failed(format!("`{value}` is measured of {of}")))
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
    Some(Number { values: vec![item.json.get(key)?.as_f64()?], exact: !drawn, ends: None })
}

/// The number `value` names between two items.
fn between(value: &str, out: Between, on_mesh: OnMesh) -> Option<Number> {
    let (found, drawn) = match value {
        "distance" => (out.closest, on_mesh.distance),
        "center_distance" => (out.centres, on_mesh.center_distance),
        "max_distance" => (out.farthest, on_mesh.max),
        "angle" => return Some(Number { values: vec![out.angle_deg?], exact: !on_mesh.angle, ends: None }),
        _ => return None,
    };
    let (value, from, to) = found?;
    Some(Number { values: vec![value], exact: !drawn, ends: (from.is_finite() && to.is_finite()).then(|| (from.into(), to.into())) })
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

/// `kept` measured in `scene` as a parameter: its numbers (radians for an angle), or why there are
/// none.
pub fn gauge_one(doc: &Document, cache: &Mutex<MeasuredCache>, scene: &Scene, kept: &KeptMeasurement) -> Gauged {
    if let Some(why) = no_parameter(kept) {
        return Err(why.into());
    }
    let mut components = Vec::new();
    let items: Vec<Stand> = kept
        .items
        .iter()
        .take(MAX_ITEMS)
        .map(|item| {
            let stand = stand(doc, scene, item);
            components.extend(scene.stands_on(&stand).filter(|_| stand.found.is_ok()).map(|(_, component, _)| component));
            stand
        })
        .collect();
    if let Some((_, why)) = missing(&items) {
        return Err(why);
    }
    if components.windows(2).any(|w| w.first() != w.last()) {
        return Err("its bodies are in different components there, and components are placed after every step".into());
    }
    let number = measure_changed(cache, scene, kept, &items).map_err(|e| e.to_string())?;
    if !number.exact {
        return Err(NOT_EXACT.into());
    }
    Ok(if kept.value == "angle" { number.values.iter().map(|v| v.to_radians()).collect() } else { number.values })
}

/// Why a number read off the display mesh is no parameter.
pub const NOT_EXACT: &str = "it can only be read off the display mesh, which is about right but not exact";

/// Why `kept` can never be a parameter, whatever the model (`None`: it can).
pub fn no_parameter(kept: &KeptMeasurement) -> Option<&'static str> {
    if kept.parts().is_empty() || kept.items.len() > MAX_ITEMS {
        return Some("this version can't measure it: update SolidCraft");
    }
    let between = kept.items.windows(2).any(|w| w.first().map(|i| &i.path) != w.last().map(|i| &i.path));
    if !between {
        return None;
    }
    Some(if measured_mass::is_physical(&kept.value, &kept.items) {
        "its bodies are in several placed components, and components are placed after every step of the timeline"
    } else {
        "it is between two placed components, and components are placed after every step of the timeline"
    })
}
