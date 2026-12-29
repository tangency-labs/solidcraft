//! Topological ranges and loop selection operate on editable elements, not triangles.
use super::*;
use std::collections::{BTreeMap, VecDeque};

#[derive(Default)]
pub(super) struct State {
    pub(super) active: Option<Element>,
    anchors: [Option<Element>; 3],
    pending: Option<(Element, bool)>,
    blocked_drag: Option<Option<Element>>,
    topology: u64,
}
fn kind(element: Element) -> usize {
    match element {
        Element::Vertex(_) => 0,
        Element::Edge(_) => 1,
        Element::Face(_) | Element::Surface => 2,
    }
}
type Graph = BTreeMap<Element, BTreeSet<Element>>;
fn connect(graph: &mut Graph, a: Element, b: Element) {
    if a != b {
        graph.entry(a).or_default().insert(b);
        graph.entry(b).or_default().insert(a);
    }
}
fn edge(a: usize, b: usize) -> Element {
    Element::Edge([a.min(b), a.max(b)])
}
fn graph(faces: &[Vec<usize>], element: Element) -> Option<Graph> {
    let topology = Topology::new(faces);
    let mut out = Graph::new();
    match element {
        Element::Surface => {
            out.entry(Element::Surface).or_default();
        }
        Element::Vertex(_) => {
            for e in topology.uses.keys() {
                if let Element::Edge([a, b]) = *e {
                    connect(&mut out, Element::Vertex(a), Element::Vertex(b));
                }
            }
        }
        Element::Edge(_) => {
            for &e in topology.uses.keys() {
                out.entry(e).or_default();
            }
            for neighbors in topology.edges_at.values() {
                if neighbors.len() > 64 {
                    return None;
                }
                for (i, &a) in neighbors.iter().enumerate() {
                    for &b in neighbors.iter().skip(i + 1) {
                        connect(&mut out, a, b);
                    }
                }
            }
        }
        Element::Face(_) => {
            for (id, _) in faces.iter().enumerate().filter(|(_, f)| !f.is_empty()) {
                out.entry(Element::Face(id)).or_default();
            }
            for ids in topology.uses.values().filter(|ids| ids.len() == 2) {
                let mut ids = ids.iter();
                if let (Some(&a), Some(&b)) = (ids.next(), ids.next()) {
                    connect(&mut out, Element::Face(a), Element::Face(b));
                }
            }
        }
    }
    Some(out)
}
fn distances(graph: &Graph, start: Element) -> BTreeMap<Element, usize> {
    let mut distance = BTreeMap::new();
    if !graph.contains_key(&start) {
        return distance;
    }
    distance.insert(start, 0);
    let mut queue = VecDeque::from([start]);
    while let Some(node) = queue.pop_front() {
        let depth = distance.get(&node).copied().unwrap_or(0) + 1;
        for &next in graph.get(&node).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(entry) = distance.entry(next) {
                entry.insert(depth);
                queue.push_back(next);
            }
        }
    }
    distance
}
fn range(faces: &[Vec<usize>], first: Element, last: Element) -> Option<BTreeSet<Element>> {
    if kind(first) != kind(last) {
        return None;
    }
    let graph = graph(faces, first)?;
    let a = distances(&graph, first);
    let b = distances(&graph, last);
    let total = *a.get(&last)?;
    Some(a.into_iter().filter_map(|(node, d)| b.get(&node).is_some_and(|r| d + r == total).then_some(node)).collect())
}
/// The cage's adjacency, for loop, ring, grow, shrink and next: which faces use each edge, and
/// which edges meet at each point. Combinatorial only; no coordinates.
struct Topology<'a> {
    faces: &'a [Vec<usize>],
    uses: BTreeMap<Element, BTreeSet<usize>>,
    edges_at: BTreeMap<usize, BTreeSet<Element>>,
}
impl<'a> Topology<'a> {
    fn new(faces: &'a [Vec<usize>]) -> Self {
        let mut topology = Self { faces, uses: BTreeMap::new(), edges_at: BTreeMap::new() };
        for (id, face) in faces.iter().enumerate() {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
                let e = edge(a, b);
                topology.uses.entry(e).or_default().insert(id);
                topology.edges_at.entry(a).or_default().insert(e);
                topology.edges_at.entry(b).or_default().insert(e);
            }
        }
        topology
    }
    /// The edge that continues `e`'s loop through its point `v`: the one edge at `v` that shares
    /// no face with `e`. None at a pole, a border corner or a T.
    fn loop_step(&self, e: Element, v: usize) -> Option<Element> {
        let faces = self.uses.get(&e)?;
        let mut candidates =
            self.edges_at.get(&v)?.iter().copied().filter(|other| *other != e && self.uses.get(other).is_some_and(|f| f.is_disjoint(faces)));
        let next = candidates.next()?;
        candidates.next().is_none().then_some(next)
    }
    /// The edge across four-sided `face` from `e`; none on a face of any other size.
    fn across(&self, face: usize, e: Element) -> Option<Element> {
        let &[p0, p1, p2, p3] = self.faces.get(face)?.as_slice() else { return None };
        let opposite = [(p0, p1, p2, p3), (p1, p2, p3, p0), (p2, p3, p0, p1), (p3, p0, p1, p2)]
            .into_iter()
            .find_map(|(a, b, c, d)| (edge(a, b) == e).then(|| edge(c, d)))?;
        (opposite != e).then_some(opposite)
    }
    /// The face on the other side of `e` from `face`; none at a border or a seam of three faces.
    fn beyond(&self, e: Element, face: usize) -> Option<usize> {
        let faces = self.uses.get(&e).filter(|faces| faces.len() == 2 && faces.contains(&face))?;
        faces.iter().copied().find(|&other| other != face)
    }
    /// Neighbours of one kind: points joined by an edge, edges that meet at a point, faces that
    /// share an edge no third face uses (as Select Connected, ring and next see them).
    fn neighbours(&self, element: Element) -> BTreeSet<Element> {
        match element {
            Element::Vertex(v) => self
                .edges_at
                .get(&v)
                .into_iter()
                .flatten()
                .filter_map(|e| if let Element::Edge([a, b]) = *e { Some(Element::Vertex(if a == v { b } else { a })) } else { None })
                .collect(),
            Element::Edge(ends) => {
                ends.iter().flat_map(|p| self.edges_at.get(p).into_iter().flatten().copied()).filter(|other| *other != element).collect()
            }
            Element::Face(id) => {
                let Some(face) = self.faces.get(id) else { return BTreeSet::new() };
                let sides = face.iter().zip(face.iter().cycle().skip(1)).take(face.len()).map(|(&a, &b)| edge(a, b));
                sides.filter_map(|side| self.beyond(side, id)).map(Element::Face).collect()
            }
            Element::Surface => BTreeSet::new(),
        }
    }
}
fn edge_loop(topology: &Topology, seed: Element) -> BTreeSet<Element> {
    if !topology.uses.contains_key(&seed) {
        return BTreeSet::new();
    }
    let mut selected = BTreeSet::new();
    let mut pending = vec![seed];
    while let Some(e) = pending.pop() {
        if !selected.insert(e) {
            continue;
        }
        if let Element::Edge(vertices) = e {
            pending.extend(vertices.into_iter().filter_map(|v| topology.loop_step(e, v)));
        }
    }
    selected
}
/// The edges across each four-sided face from `seed`, both ways, up to a face of another size, a
/// border, a seam of three faces, or back at `seed`.
fn edge_ring(topology: &Topology, seed: Element) -> BTreeSet<Element> {
    let Some(start) = topology.uses.get(&seed) else { return BTreeSet::new() };
    let mut ring = BTreeSet::from([seed]);
    for &first in start {
        let (mut e, mut face) = (seed, first);
        // Every step adds an edge, so the walk ends within the cage's edge count.
        while let Some(next) = topology.across(face, e)
            && ring.insert(next)
        {
            let Some(other) = topology.beyond(next, face) else { break };
            (e, face) = (next, other);
        }
    }
    ring
}
/// Grow by one layer of neighbours of each kind ([`Topology::neighbours`]), within `selectable`.
fn grow(topology: &Topology, selected: &BTreeSet<Element>, selectable: &BTreeSet<Element>) -> BTreeSet<Element> {
    let mut out = selected.clone();
    let mut points = BTreeSet::new();
    for &element in selected {
        match element {
            Element::Vertex(_) | Element::Face(_) => out.extend(topology.neighbours(element).into_iter().filter(|n| selectable.contains(n))),
            Element::Edge(ends) => points.extend(ends),
            Element::Surface => {}
        }
    }
    // Through the touched points once each, so a star point is not walked once per edge.
    let edges = points.iter().flat_map(|p| topology.edges_at.get(p).into_iter().flatten().copied());
    out.extend(edges.filter(|n| selectable.contains(n)));
    out
}
/// Shrink by one layer: drop each selected point, edge or face that has a selectable neighbour of
/// its kind outside the selection. A neighbour nobody can select doesn't count.
fn shrink(topology: &Topology, selected: &BTreeSet<Element>, selectable: &BTreeSet<Element>) -> BTreeSet<Element> {
    let outside = |n: &Element| selectable.contains(n) && !selected.contains(n);
    // Whether a point has an unselected edge at it, once per point: the edge itself is selected,
    // so the answer is the same for every selected edge there.
    let mut open: BTreeMap<usize, bool> = BTreeMap::new();
    selected
        .iter()
        .copied()
        .filter(|&element| match element {
            Element::Vertex(_) | Element::Face(_) => !topology.neighbours(element).iter().any(outside),
            Element::Edge(ends) => {
                !ends.iter().any(|&p| *open.entry(p).or_insert_with(|| topology.edges_at.get(&p).into_iter().flatten().any(outside)))
            }
            Element::Surface => true,
        })
        .collect()
}
/// Why Select Next did nothing.
#[derive(Debug, PartialEq, Eq)]
enum NextError {
    /// The last pick doesn't have exactly one selected neighbour in a loop or ring to come from.
    Direction,
    /// The loop or ring stops here, or its next element is already selected.
    End,
}
/// The next element of the loop or ring that runs from the one selected neighbour of `last`
/// through `last`: a point loop, an edge loop or ring, or a face loop.
fn next_step(topology: &Topology, selected: &BTreeSet<Element>, last: Element) -> Result<Element, NextError> {
    // Each neighbour paired with the element on `last`'s far side, when there is one.
    let mut options: Vec<(Element, Option<Element>)> = Vec::new();
    match last {
        Element::Vertex(v) => {
            for &e in topology.edges_at.get(&v).into_iter().flatten() {
                let Element::Edge([a, b]) = e else { continue };
                let from = Element::Vertex(if a == v { b } else { a });
                let to = topology.loop_step(e, v).and_then(|next| match next {
                    Element::Edge([c, d]) => Some(Element::Vertex(if c == v { d } else { c })),
                    _ => None,
                });
                options.push((from, to));
            }
        }
        Element::Edge([a, b]) => {
            for (here, there) in [(a, b), (b, a)] {
                if let Some(from) = topology.loop_step(last, here) {
                    options.push((from, topology.loop_step(last, there)));
                }
            }
            let faces: Vec<_> = topology.uses.get(&last).into_iter().flatten().copied().collect();
            for &face in &faces {
                if let Some(from) = topology.across(face, last) {
                    let other = topology.beyond(last, face);
                    options.push((from, other.and_then(|other| topology.across(other, last))));
                }
            }
        }
        Element::Face(id) => {
            let face = topology.faces.get(id).ok_or(NextError::Direction)?;
            for (&p, &q) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
                let shared = edge(p, q);
                if let Some(from) = topology.beyond(shared, id) {
                    let far = topology.across(id, shared).and_then(|opposite| topology.beyond(opposite, id));
                    options.push((Element::Face(from), far.map(Element::Face)));
                }
            }
        }
        Element::Surface => {}
    }
    let mut coming = options.into_iter().filter(|(from, _)| selected.contains(from));
    let (Some((_, to)), None) = (coming.next(), coming.next()) else { return Err(NextError::Direction) };
    to.filter(|next| !selected.contains(next)).ok_or(NextError::End)
}
/// Replace each kind present in `selected` by the selectable elements of that kind it lacks.
fn invert(selected: &BTreeSet<Element>, selectable: &BTreeSet<Element>) -> BTreeSet<Element> {
    let kinds: BTreeSet<_> = selected.iter().map(|&e| kind(e)).collect();
    selectable.iter().copied().filter(|e| kinds.contains(&kind(*e)) && !selected.contains(e)).collect()
}
/// What a click could select in the open Form: the accepted CAD fit's own identities, or while
/// that is being fitted, the cage's points, edges and faces as Select All finds them.
fn selectable(app: &SolveApp) -> BTreeSet<Element> {
    let Some(form) = &app.session.forms_prototype else { return BTreeSet::new() };
    if let Some(allowed) = live_cad::selection_allowed(app)
        && let Some(logical) = live_cad::selection_geometry(app).and_then(|exact| exact.logical.as_ref().ok())
    {
        return allowed.iter().copied().filter(|&element| logical.admits(element)).collect();
    }
    let points = form.logical.faces.iter().flatten().copied().filter(|&id| form.selectable_control(id) && live_cad::handle_available(app, id));
    let mut out: BTreeSet<_> = points.map(Element::Vertex).collect();
    out.extend(logical_edges(&form.logical.faces));
    out.extend(form.surface.boundaries.iter().map(|(e, _)| edge(e[0], e[1])));
    if form.profile.is_some() {
        out.insert(Element::Surface);
    } else {
        out.extend(form.logical.faces.iter().enumerate().filter(|(_, f)| !f.is_empty()).map(|(id, _)| Element::Face(id)));
    }
    out
}
/// The steps of the panel's selection buttons; Loop is also an edge's double-click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Loop,
    Ring,
    Next,
    Connected,
    Grow,
    Shrink,
    Invert,
}
/// Apply one selection step. It changes only the selection, never the Form.
pub(super) fn apply(app: &mut SolveApp, step: Step) {
    let Some(form) = &app.session.forms_prototype else { return };
    let topology = Topology::new(&form.logical.faces);
    let selected = &app.forms_prototype.elements;
    let mut last = None;
    let next = match step {
        Step::Loop | Step::Ring => {
            let mut covered = BTreeSet::new();
            for &e in selected.iter().filter(|e| matches!(e, Element::Edge(_))) {
                if !covered.contains(&e) {
                    covered.extend(if step == Step::Loop { edge_loop(&topology, e) } else { edge_ring(&topology, e) });
                }
            }
            // The loop keeps its old reach; a ring adds only what a click could pick.
            let selectable = (step == Step::Ring).then(|| selectable(app));
            selected.iter().copied().chain(covered.into_iter().filter(|e| selectable.as_ref().is_none_or(|s| s.contains(e)))).collect()
        }
        Step::Connected => {
            let mut out = selected.clone();
            for category in 0..3 {
                let seeds: Vec<_> = selected.iter().copied().filter(|e| kind(*e) == category).collect();
                let Some(&first) = seeds.first() else { continue };
                let Some(graph) = graph(&form.logical.faces, first) else { continue };
                let mut covered = BTreeSet::new();
                for seed in seeds {
                    if !covered.contains(&seed) {
                        covered.extend(distances(&graph, seed).into_keys());
                    }
                }
                out.extend(covered);
            }
            out
        }
        Step::Grow => grow(&topology, selected, &selectable(app)),
        Step::Shrink => shrink(&topology, selected, &selectable(app)),
        // As Invert Selection elsewhere: nothing selected, nothing to invert.
        Step::Invert => {
            let selectable = selectable(app);
            // With no face pickable, picked faces stay and only the other kinds invert. That is a
            // profiled Form while it is fitted (the whole surface stands in for its cells) and an
            // accepted fit whose native faces map to no cage face; inverting would drop them.
            let is_face = |e: &Element| matches!(e, Element::Face(_));
            if selectable.iter().any(is_face) {
                invert(selected, &selectable)
            } else {
                let (faces, rest): (BTreeSet<_>, BTreeSet<_>) = selected.iter().copied().partition(is_face);
                faces.into_iter().chain(invert(&rest, &selectable)).collect()
            }
        }
        Step::Next => {
            let found = active(app).ok_or(NextError::Direction).and_then(|from| next_step(&topology, selected, from));
            match found.and_then(|next| if selectable(app).contains(&next) { Ok(next) } else { Err(NextError::End) }) {
                Ok(next) => {
                    last = Some(next);
                    selected.iter().copied().chain([next]).collect()
                }
                Err(error) => {
                    let message = match error {
                        NextError::Direction => tr!(app, "forms.prototype.select_next_direction"),
                        NextError::End => tr!(app, "forms.prototype.select_next_end"),
                    };
                    app.set_status(message.to_owned(), false);
                    return;
                }
            }
        }
    };
    if next != app.forms_prototype.elements {
        app.forms_prototype.elements = next;
        app.forms_prototype.pivot = None;
    }
    sync(app);
    if let Some(last) = last {
        activate(app, last);
    }
}
pub(super) fn pressed(app: &mut SolveApp, hit: Element, shift: bool) {
    if let Some(form) = &app.session.forms_prototype {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        form.logical.faces.hash(&mut hash);
        let key = hash.finish();
        if app.forms_prototype.selection.topology != key {
            app.forms_prototype.selection = State { topology: key, ..Default::default() };
        }
    }
    activate(app, hit);
    app.forms_prototype.selection.pending = Some((hit, shift));
    app.forms_prototype.selection.blocked_drag = None;
    if !shift {
        app.forms_prototype.selection.anchors[kind(hit)] = Some(hit);
    }
}
pub(super) fn activate(app: &mut SolveApp, hit: Element) {
    if app.forms_prototype.elements.contains(&hit) {
        app.forms_prototype.selection.active = Some(hit);
    }
}

pub(super) fn active(app: &SolveApp) -> Option<Element> {
    app.forms_prototype.selection.active.filter(|element| app.forms_prototype.elements.contains(element))
}

pub(super) fn blocked_drag(app: &mut SolveApp, toggle: Option<Element>) {
    app.forms_prototype.selection.blocked_drag = Some(toggle);
}
pub(super) fn release_blocked_drag(app: &mut SolveApp) {
    if let Some(toggle) = app.forms_prototype.selection.blocked_drag.take() {
        released(app, toggle);
    }
}
pub(super) fn sync(app: &mut SolveApp) {
    let Some(form) = &app.session.forms_prototype else {
        app.forms_prototype.selection.active = None;
        return;
    };
    if let Some(logical) = live_cad::selection_geometry(app).and_then(|exact| exact.logical.as_ref().ok()).cloned() {
        app.forms_prototype.elements.retain(|element| logical.active.contains(element));
    } else {
        let vertices: BTreeSet<_> = form.logical.faces.iter().flatten().copied().collect();
        let mut edges: BTreeSet<_> = form.surface.boundaries.iter().map(|(e, _)| edge(e[0], e[1])).collect();
        edges.extend(logical_edges(&form.logical.faces));
        app.forms_prototype.elements.retain(|e| match e {
            Element::Surface => form.profile.is_some(),
            Element::Face(id) => form.logical.faces.get(*id).is_some_and(|f| !f.is_empty()),
            Element::Vertex(id) => vertices.contains(id),
            Element::Edge([a, b]) => edges.contains(&edge(*a, *b)),
        });
    }
    app.forms_prototype.selected = app.forms_prototype.elements.iter().flat_map(|e| e.vertices(&form.logical)).collect();
    app.forms_prototype.selection.active = active(app);
}
pub(super) fn released(app: &mut SolveApp, toggle: Option<Element>) {
    let before = app.forms_prototype.elements.clone();
    let pending = app.forms_prototype.selection.pending.take();
    let mut extended = false;
    if let Some((hit, true)) = pending {
        let anchor = app.forms_prototype.selection.anchors[kind(hit)];
        if let Some(anchor) = anchor.filter(|a| *a != hit)
            && let Some(form) = &app.session.forms_prototype
            && let Some(elements) = range(&form.logical.faces, anchor, hit)
        {
            app.forms_prototype.elements.extend(elements);
            extended = true;
        } else {
            app.forms_prototype.selection.anchors[kind(hit)] = Some(hit);
        }
    }
    if !extended && let Some(e) = toggle {
        app.forms_prototype.elements.remove(&e);
    }
    if before != app.forms_prototype.elements {
        app.forms_prototype.pivot = None;
    }
    sync(app);
    if let Some((hit, _)) = pending {
        activate(app, hit);
    }
}
pub(super) fn cancel_press(app: &mut SolveApp) {
    app.forms_prototype.selection.pending = None;
    app.forms_prototype.selection.blocked_drag = None;
}
/// How the picked points of an open Edit Face grow on the face's net.
#[derive(Clone, Copy)]
pub(super) enum NetGrowth {
    Rows,
    Columns,
    Region,
}
/// The picked points of an open Edit Face, grown on the face's net.
pub(super) fn grow_on_net(app: &mut SolveApp, growth: NetGrowth) {
    use solidcraft_engine::forms_prototype::NetLine;
    let Some(source) = app.session.forms_prototype.as_ref().and_then(|form| form.edit_face.as_ref()) else { return };
    let picked: BTreeSet<usize> = app.forms_prototype.selected.iter().copied().collect();
    let grown = match growth {
        NetGrowth::Rows => source.whole_lines(&picked, NetLine::Row),
        NetGrowth::Columns => source.whole_lines(&picked, NetLine::Column),
        NetGrowth::Region => source.region(&picked),
    };
    app.forms_prototype.elements = grown.into_iter().map(Element::Vertex).collect();
    app.forms_prototype.pivot = None;
    sync(app);
}

// This gesture owns UI selection only. Geometry classification runs on a
// bounded native worker over Query's immutable exact/display snapshot.
const MAX_REGION_POINTS: usize = 2048;
#[cfg(test)]
const MAX_REGION_USES: usize = 262_144;
const REGION_DRAG_PIXELS: f32 = 4.0;
type RegionResult = Result<BTreeSet<Element>, String>;

#[derive(Clone, PartialEq)]
struct RegionKey {
    document: u64,
    authoring: u64,
    display: u64,
    source: (u64, u64),
    preview: bool,
    context: u64,
    context_version: u64,
    tolerance: u64,
    operation: usize,
    combination: (bool, bool),
    partition: Option<bool>,
    pick: Pick,
    lasso: bool,
    greedy: bool,
    cage: bool,
}
impl RegionKey {
    fn current(app: &SolveApp) -> Option<Self> {
        let form = app.session.forms_prototype.as_ref()?;
        Some(Self {
            document: app.session.uid,
            authoring: app.session.authoring_revision(),
            display: app.session.revision,
            source: form.source_revision(),
            preview: form.has_tool_preview(),
            context: context::key(app),
            context_version: app.forms_prototype.context.version,
            tolerance: controls::tolerance(app)?.to_bits(),
            operation: controls::operation(app),
            combination: (app.forms_prototype.show_combination, combine_preview::ready(app).is_some()),
            partition: form.profile.as_ref().map(|profile| profile.partition),
            pick: app.forms_prototype.pick,
            lasso: app.ui.lasso_select,
            greedy: app.preferences.forms_greedy_selection,
            cage: cage::on(app),
        })
    }
}
#[derive(Clone, Copy)]
enum RegionMode {
    Replace,
    Add,
    Toggle,
}
#[derive(Clone)]
pub(super) struct RegionDrag {
    start: Pos2,
    shape: crate::selection::BoxSel,
    projection: Proj,
    key: RegionKey,
    before: BTreeSet<Element>,
    mode: RegionMode,
    scripted: bool,
    clear_on_click: bool,
    moved: bool,
    exceeded: bool,
}
impl RegionDrag {
    /// Rebase a later press after an earlier queued selection click completes.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn rebase_selection(&mut self, app: &SolveApp) {
        self.before.clone_from(&app.forms_prototype.elements);
    }

    pub(super) fn extend(&mut self, pos: Pos2) {
        if !pos.is_finite() {
            return;
        }
        let pos = pos.clamp(self.projection.rect.min, self.projection.rect.max);
        self.moved |= self.start.distance_sq(pos) >= REGION_DRAG_PIXELS * REGION_DRAG_PIXELS;
        if self.key.lasso {
            if self.shape.lasso.last().is_some_and(|last| last.distance_sq(pos) < 4.0) {
                return;
            }
            if self.shape.lasso.len() >= MAX_REGION_POINTS {
                self.exceeded = true;
                return;
            }
            self.shape.extend(pos);
        } else {
            self.shape = crate::selection::BoxSel::from_drag(self.start, pos)
        }
    }
    pub(super) fn current(&self, app: &SolveApp, proj: &Proj) -> bool {
        app.preferences.forms_region_selection
            && RegionKey::current(app).as_ref() == Some(&self.key)
            && self.before == app.forms_prototype.elements
            && self.projection.cam == app.cam
            && self.projection.cam == proj.cam
            && self.projection.vp == proj.vp
            && self.projection.rect == proj.rect
            && self.projection.bounds == proj.bounds
            && app.viewport.rect == Some(proj.rect)
    }
}

#[derive(Default)]
pub(super) struct RegionJobs {
    latest: u64,
    error: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<RegionPending>,
    #[cfg(not(target_arch = "wasm32"))]
    queued: Option<RegionRequest>,
}
#[cfg(not(target_arch = "wasm32"))]
type RegionWork = Box<dyn FnOnce(Arc<std::sync::atomic::AtomicBool>) -> RegionResult + Send + 'static>;
#[cfg(not(target_arch = "wasm32"))]
struct RegionRequest {
    serial: u64,
    drag: RegionDrag,
    work: RegionWork,
}
#[cfg(not(target_arch = "wasm32"))]
struct RegionPending {
    serial: u64,
    drag: RegionDrag,
    done: std::sync::mpsc::Receiver<RegionResult>,
    stop: RegionStop,
    #[cfg(test)]
    thread: Option<std::thread::JoinHandle<()>>,
}
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct RegionStop(Arc<std::sync::atomic::AtomicBool>);
#[cfg(not(target_arch = "wasm32"))]
impl RegionStop {
    fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    fn cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}
#[cfg(not(target_arch = "wasm32"))]
impl Drop for RegionStop {
    fn drop(&mut self) {
        self.cancel();
    }
}
#[cfg(not(target_arch = "wasm32"))]
struct WorkerPermit {
    active: Arc<std::sync::atomic::AtomicBool>,
}
#[cfg(not(target_arch = "wasm32"))]
impl WorkerPermit {
    fn acquire(active: &Arc<std::sync::atomic::AtomicBool>) -> Option<Self> {
        use std::sync::atomic::Ordering;
        active.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Self { active: active.clone() })
    }
}
#[cfg(not(target_arch = "wasm32"))]
impl Drop for WorkerPermit {
    fn drop(&mut self) {
        self.active.store(false, std::sync::atomic::Ordering::Release)
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn worker_flag() -> Arc<std::sync::atomic::AtomicBool> {
    static ACTIVE: std::sync::OnceLock<Arc<std::sync::atomic::AtomicBool>> = std::sync::OnceLock::new();
    ACTIVE.get_or_init(|| Arc::new(std::sync::atomic::AtomicBool::new(false))).clone()
}

/// Cancellation retains the receiver to drain old work. The process-wide permit
/// is owned by the worker, so dropping an editor/document cannot bypass the cap.
pub(super) fn cancel_region_work(app: &mut SolveApp) {
    app.forms_prototype.region = None;
    let jobs = &mut app.forms_prototype.region_jobs;
    jobs.latest = jobs.latest.wrapping_add(1);
    jobs.error = None;
    #[cfg(not(target_arch = "wasm32"))]
    {
        jobs.queued = None;
        if let Some(pending) = &jobs.pending {
            pending.stop.cancel();
        }
    }
}
pub(super) fn drain_region(app: &mut SolveApp) {
    if app.session.forms_prototype.is_none() {
        cancel_region_work(app)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let jobs = &mut app.forms_prototype.region_jobs;
        if jobs.pending.as_ref().is_some_and(|pending| pending.stop.cancelled())
            && jobs.pending.as_ref().is_some_and(|pending| !matches!(pending.done.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)))
        {
            jobs.pending = None
        }
    }
}
pub(super) fn begin_region(app: &mut SolveApp, proj: &Proj, pos: Pos2, mods: egui::Modifiers) -> bool {
    let Some(drag) = region_intent(app, proj, pos, mods) else { return false };
    cancel_region_work(app);
    app.forms_prototype.region = Some(drag);
    true
}

pub(super) fn region_intent(app: &SolveApp, proj: &Proj, pos: Pos2, mods: egui::Modifiers) -> Option<RegionDrag> {
    if !app.preferences.forms_region_selection || !pos.is_finite() || !proj.rect.contains(pos) {
        return None;
    }
    let key = RegionKey::current(app)?;
    let mode = if mods.ctrl || mods.command {
        RegionMode::Toggle
    } else if mods.shift || app.preferences.forms_greedy_selection {
        RegionMode::Add
    } else {
        RegionMode::Replace
    };
    let shape = if key.lasso { crate::selection::BoxSel::lasso(&[pos]) } else { crate::selection::BoxSel::from_drag(pos, pos) };
    Some(RegionDrag {
        start: pos,
        shape,
        projection: *proj,
        key,
        before: app.forms_prototype.elements.clone(),
        mode,
        scripted: app.synthetic_primary_press,
        clear_on_click: !(mods.shift || mods.ctrl || mods.command),
        moved: false,
        exceeded: false,
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn accept_region_intent(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, drag: RegionDrag, held: bool) {
    if drag.current(app, proj) {
        if held {
            app.forms_prototype.region = Some(drag);
        } else {
            release_region(app, ctx, proj, drag);
        }
    }
}
fn merge_region(before: &BTreeSet<Element>, found: &BTreeSet<Element>, mode: RegionMode) -> BTreeSet<Element> {
    match mode {
        RegionMode::Replace => found.clone(),
        RegionMode::Add => before.union(found).copied().collect(),
        RegionMode::Toggle => before.symmetric_difference(found).copied().collect(),
    }
}
fn logical_edges(faces: &[Vec<usize>]) -> BTreeSet<Element> {
    faces.iter().flat_map(|face| face.iter().zip(face.iter().cycle().skip(1)).take(face.len()).map(|(&a, &b)| edge(a, b))).collect()
}
fn valid_region(app: &SolveApp, found: &BTreeSet<Element>) -> bool {
    live_cad::selection_geometry(app).and_then(|exact| exact.logical.as_ref().ok()).is_some_and(|logical| {
        logical.accepts(found, app.forms_prototype.pick)
            && live_cad::selection_allowed(app).is_some_and(|allowed| found.iter().all(|element| allowed.contains(element)))
    })
}
#[cfg(test)]
fn valid_region_owned(app: &SolveApp, found: &BTreeSet<Element>, owners: Option<&[live_cad::ExactFaceOwner]>) -> bool {
    let Some(form) = &app.session.forms_prototype else { return false };
    if found.len() > MAX_REGION_USES
        || form.logical.faces.len() > MAX_REGION_USES
        || form.logical.faces.iter().try_fold(0_usize, |n, face| n.checked_add(face.len())).is_none_or(|uses| uses > MAX_REGION_USES)
    {
        return false;
    }
    let vertices: BTreeSet<_> =
        form.logical.faces.iter().flatten().copied().filter(|&id| id < form.logical.points.len() && id < form.surface.vertices.len()).collect();
    let edges = logical_edges(&form.logical.faces);
    let mut owned = BTreeSet::new();
    let mapped = owners.is_some_and(|owners| {
        owners.len() <= MAX_REGION_USES
            && owners.iter().all(|owner| match owner {
                live_cad::ExactFaceOwner::Face(id) => {
                    owned.insert(Element::Face(*id));
                    form.logical.faces.get(*id).is_some_and(|face| !face.is_empty())
                }
                live_cad::ExactFaceOwner::Surface => {
                    owned.insert(Element::Surface);
                    form.profile.is_some()
                }
                live_cad::ExactFaceOwner::Unmapped => false,
            })
    });
    found.iter().all(|e| {
        let filter = match app.forms_prototype.pick {
            Pick::All => true,
            Pick::Vertex => matches!(e, Element::Vertex(_)),
            Pick::Edge => matches!(e, Element::Edge(_)),
            Pick::Face => matches!(e, Element::Face(_) | Element::Surface),
        };
        filter
            && match e {
                Element::Surface => mapped && owned.contains(e) && form.profile.is_some(),
                Element::Face(id) => mapped && owned.contains(e) && form.logical.faces.get(*id).is_some_and(|face| !face.is_empty()),
                Element::Vertex(id) => vertices.contains(id) && form.selectable_control(*id) && live_cad::handle_available(app, *id),
                Element::Edge([a, b]) => *a < *b && *b < form.logical.points.len() && *b < form.surface.vertices.len() && edges.contains(e),
            }
    })
}
fn report_region_error(app: &mut SolveApp, error: String) {
    app.forms_prototype.region_jobs.error = Some(error.clone());
    app.set_status(tr!("forms.prototype.region_failed", error = &error), true);
}
fn finish_region(app: &mut SolveApp, proj: &Proj, drag: RegionDrag, result: RegionResult) {
    if !drag.current(app, proj) {
        return;
    }
    let next = if !drag.moved {
        if !drag.clear_on_click {
            return;
        }
        BTreeSet::new()
    } else if drag.exceeded {
        let error = tr!(app, "forms.prototype.region_limit").to_owned();
        report_region_error(app, error);
        return;
    } else {
        let found = match result {
            Ok(found) => found,
            Err(error) => {
                report_region_error(app, error);
                return;
            }
        };
        // The cage is picked from the Form itself, so it needs no fitted CAD to be checked against.
        if !drag.key.cage && !valid_region(app, &found) {
            let error = tr!(app, "forms.prototype.region_invalid").to_owned();
            report_region_error(app, error);
            return;
        }
        merge_region(&drag.before, &found, drag.mode)
    };
    if next != app.forms_prototype.elements {
        let active = if matches!(drag.mode, RegionMode::Replace) { None } else { active(app).filter(|element| next.contains(element)) };
        app.forms_prototype.elements = next;
        app.forms_prototype.selection = State { active, ..Default::default() };
        app.forms_prototype.pivot = None;
        sync(app);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn enqueue_region(app: &mut SolveApp, drag: RegionDrag, work: RegionWork) {
    cancel_region_work(app);
    let jobs = &mut app.forms_prototype.region_jobs;
    jobs.queued = Some(RegionRequest { serial: jobs.latest, drag, work });
}
#[cfg(not(target_arch = "wasm32"))]
fn launch_region(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, flag: &Arc<std::sync::atomic::AtomicBool>) {
    if app.forms_prototype.region_jobs.pending.is_some() || app.forms_prototype.region_jobs.queued.is_none() {
        return;
    }
    let Some(permit) = WorkerPermit::acquire(flag) else { return };
    let Some(request) = app.forms_prototype.region_jobs.queued.take() else { return };
    let RegionRequest { serial, drag, work } = request;
    let (tx, done) = std::sync::mpsc::channel();
    let stop = RegionStop::default();
    let worker_stop = stop.0.clone();
    let wake = ctx.clone();
    match std::thread::Builder::new().name("form-region-selection".into()).spawn(move || {
        let _permit = permit;
        let result = work(worker_stop);
        let _ = tx.send(result);
        wake.request_repaint();
    }) {
        Ok(thread) => {
            #[cfg(not(test))]
            drop(thread);
            app.forms_prototype.region_jobs.pending = Some(RegionPending {
                serial,
                drag,
                done,
                stop,
                #[cfg(test)]
                thread: Some(thread),
            });
        }
        Err(error) => finish_region(app, proj, drag, Err(error.to_string())),
    }
}
#[cfg(not(target_arch = "wasm32"))]
fn poll_region_jobs(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, flag: &Arc<std::sync::atomic::AtomicBool>, allow_launch: bool) {
    let stale = app
        .forms_prototype
        .region_jobs
        .pending
        .as_ref()
        .is_some_and(|pending| pending.serial != app.forms_prototype.region_jobs.latest || !pending.drag.current(app, proj));
    if stale && let Some(pending) = &app.forms_prototype.region_jobs.pending {
        pending.stop.cancel();
    }
    let result = app.forms_prototype.region_jobs.pending.as_ref().map(|pending| pending.done.try_recv());
    let result = match result {
        Some(Ok(result)) => Some(result),
        Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => Some(Err(tr!(app, "forms.prototype.region_worker_lost").to_owned())),
        _ => None,
    };
    if let Some(result) = result
        && let Some(pending) = app.forms_prototype.region_jobs.pending.take()
        && !pending.stop.cancelled()
        && pending.serial == app.forms_prototype.region_jobs.latest
    {
        finish_region(app, proj, pending.drag, result)
    }
    if app
        .forms_prototype
        .region_jobs
        .queued
        .as_ref()
        .is_some_and(|queued| queued.serial != app.forms_prototype.region_jobs.latest || !queued.drag.current(app, proj))
    {
        app.forms_prototype.region_jobs.queued = None
    }
    if allow_launch && app.forms_prototype.region.is_none() && app.forms_prototype.drag.is_none() && app.forms_prototype.gizmo_drag.is_none() {
        launch_region(app, ctx, proj, flag)
    }
    if region_busy(app) {
        ctx.request_repaint_after(std::time::Duration::from_millis(16))
    }
}
pub(super) fn poll_region(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, blocked: bool) {
    if blocked {
        cancel_region_work(app)
    }
    #[cfg(not(target_arch = "wasm32"))]
    poll_region_jobs(app, ctx, proj, &worker_flag(), !blocked);
    #[cfg(target_arch = "wasm32")]
    let _ = (ctx, proj);
}
pub(super) fn region_can_cancel(app: &SolveApp) -> bool {
    if app.forms_prototype.region.is_some() {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let jobs = &app.forms_prototype.region_jobs;
        jobs.queued.is_some() || jobs.pending.as_ref().is_some_and(|pending| pending.serial == jobs.latest && !pending.stop.cancelled())
    }
    #[cfg(target_arch = "wasm32")]
    false
}

/// The control channel targets this window even when another app has focus.
/// Only a gesture started by that channel is allowed to settle unfocused.
pub(super) fn region_lost_focus(app: &SolveApp, focused: bool) -> bool {
    if focused {
        return false;
    }
    if let Some(drag) = &app.forms_prototype.region {
        return !drag.scripted;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let jobs = &app.forms_prototype.region_jobs;
        if let Some(queued) = &jobs.queued {
            return !queued.drag.scripted;
        }
        if let Some(pending) = &jobs.pending {
            return pending.serial == jobs.latest && !pending.stop.cancelled() && !pending.drag.scripted;
        }
    }
    false
}
fn release_region(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, mut drag: RegionDrag) {
    if !drag.current(app, proj) {
        return;
    }
    // Returning a rectangle to the press position is still a tiny click. A
    // lasso retains its complete bounds when its final point closes the loop.
    if !drag.exceeded && drag.shape.rect.width().max(drag.shape.rect.height()) < REGION_DRAG_PIXELS {
        drag.moved = false;
    }
    // Tiny clicks and overlong outlines never capture or classify geometry.
    if !drag.moved || drag.exceeded {
        finish_region(app, proj, drag, Ok(BTreeSet::new()));
        return;
    }
    if drag.key.cage {
        let found = cage::boxed(app, proj, &drag.shape);
        finish_region(app, proj, drag, Ok(found));
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    match region_geometry::Query::capture(app, proj, &drag.shape) {
        Ok(query) => {
            enqueue_region(app, drag, Box::new(move |stop| query.run_cancellable(stop)));
            ctx.request_repaint()
        }
        Err(error) => finish_region(app, proj, drag, Err(error)),
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        let error = tr!(app, "forms.prototype.region_browser_unavailable").to_owned();
        finish_region(app, proj, drag, Err(error));
    }
}
/// Own the release/cancel frame too, so it cannot become a click or deformation.
pub(super) fn region_pointer(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput, blocked: bool) -> bool {
    let Some(mut drag) = app.forms_prototype.region.take() else { return false };
    if blocked
        || input.mode.is_some()
        || (!drag.scripted && !ui.input(|i| i.focused))
        || ui.input(|i| i.key_pressed(egui::Key::Escape))
        || !drag.current(app, proj)
    {
        return true;
    }
    // A busy frame can deliver the release and subsequent pointer movement together.
    // Close the outline at the release position, including when the pointer then leaves the view.
    let release = if input.primary_down {
        None
    } else {
        ui.input(|i| {
            i.events.iter().rev().find_map(|event| match event {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(*pos),
                _ => None,
            })
        })
    };
    if let Some(pos) = release.or(input.hover) {
        drag.extend(pos)
    }
    if input.primary_down {
        app.forms_prototype.region = Some(drag)
    } else {
        release_region(app, ui.ctx(), proj, drag)
    }
    true
}
pub(super) fn region_busy(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.forms_prototype.region_jobs.pending.is_some() || app.forms_prototype.region_jobs.queued.is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}
pub(super) fn inspect_region(app: &SolveApp) -> serde_json::Value {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let jobs = &app.forms_prototype.region_jobs;
        json!({"supported":true,"dragging":app.forms_prototype.region.is_some(),"pending":jobs.pending.is_some(),"cancelled":jobs.pending.as_ref().is_some_and(|pending|pending.stop.cancelled()),"queued":jobs.queued.is_some(),"worker_active":worker_flag().load(std::sync::atomic::Ordering::Acquire),"serial":jobs.latest,"error":jobs.error})
    }
    #[cfg(target_arch = "wasm32")]
    {
        json!({"supported":false,"dragging":app.forms_prototype.region.is_some(),"error":app.forms_prototype.region_jobs.error})
    }
}
pub(super) fn show_region_status(app: &SolveApp, ui: &mut egui::Ui) {
    #[cfg(target_arch = "wasm32")]
    let _ = ui;
    if !region_busy(app) {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let jobs = &app.forms_prototype.region_jobs;
        let waiting = jobs.queued.is_some() || jobs.pending.as_ref().is_some_and(|pending| pending.stop.cancelled());
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(if waiting { tr!(app, "forms.prototype.region_waiting") } else { tr!(app, "forms.prototype.region_busy") });
        });
    }
}
pub(super) fn paint_region(app: &SolveApp, ui: &egui::Ui) {
    let Some(drag) = &app.forms_prototype.region else { return };
    if !drag.moved {
        return;
    }
    let bx = &drag.shape;
    let t = Tokens::get();
    let col = if bx.crossing { t.box_crossing } else { t.box_window };
    let painter = ui.painter();
    if bx.is_lasso() {
        painter.add(egui::Shape::closed_line(bx.lasso.clone(), Stroke::new(1.2, col)));
    } else {
        painter.rect_filled(bx.rect, 0.0, col.gamma_multiply(0.12));
        if bx.crossing {
            let c = [bx.rect.left_top(), bx.rect.right_top(), bx.rect.right_bottom(), bx.rect.left_bottom()];
            for (a, b) in c.iter().zip(c.iter().cycle().skip(1)).take(4) {
                painter.add(egui::Shape::dashed_line(&[*a, *b], Stroke::new(1.2, col), 6.0, 4.0));
            }
        } else {
            painter.rect_stroke(bx.rect, 0.0, Stroke::new(1.2, col), egui::StrokeKind::Inside);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_region_owns_escape_before_global_selection_clear() {
        let (mut app, proj, start) = region_app();
        app.home.open = false;
        let before = app.session.revision;
        let source = app.session.forms_prototype.as_ref().unwrap().inspect();
        assert!(!crate::forms_prototype::owns_key(&app, egui::Key::Escape));
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        assert!(crate::forms_prototype::owns_key(&app, egui::Key::Escape));
        assert!(!crate::forms_prototype::owns_key(&app, egui::Key::M));
        let ctx = egui::Context::default();
        let raw =
            egui::RawInput { screen_rect: Some(proj.rect), events: crate::test_support::key(egui::Key::Escape), focused: true, ..Default::default() };
        let _ = crate::test_support::frame(&ctx, raw, |ui| crate::toolbar::shortcuts(&mut app, ui.ctx()));
        assert!(app.forms_prototype.region.is_some(), "the viewport still owns cancellation");
        assert_eq!(app.session.revision, before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), source);
        cancel_region_work(&mut app);
        assert!(!crate::forms_prototype::owns_key(&app, egui::Key::Escape));
    }

    #[test]
    fn release_position_keeps_empty_click_from_turning_into_a_region() {
        let (mut app, proj, start) = region_app();
        let end = start + egui::vec2(60.0, 50.0);
        app.forms_prototype.elements.insert(Element::Face(0));
        sync(&mut app);
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(proj.rect),
            events: vec![
                egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
                egui::Event::PointerMoved(end),
            ],
            ..Default::default()
        };
        let _ = crate::test_support::frame(&ctx, raw, |ui| {
            let response = ui.interact(proj.rect, ui.scope_id().with("forms_test_view"), egui::Sense::click());
            let input = crate::navigation::handle(&mut app, ui, proj.rect, &response, crate::navigation::NavCaps::MODEL);
            assert_eq!(input.hover, Some(end));
            assert!(!input.primary_down);
            assert!(region_pointer(&mut app, ui, &proj, &input, false));
        });
        assert!(app.forms_prototype.elements.is_empty());
        assert!(app.forms_prototype.region_jobs.error.is_none());
        assert!(!region_busy(&app));
    }

    #[test]
    fn tiny_and_overflow_regions_never_capture_or_queue_geometry() {
        let (mut app, proj, start) = region_app();
        let source = app.session.forms_prototype.as_ref().unwrap().inspect();
        app.forms_prototype.elements.insert(Element::Face(0));
        sync(&mut app);
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let drag = app.forms_prototype.region.take().unwrap();
        release_region(&mut app, &egui::Context::default(), &proj, drag);
        assert!(app.forms_prototype.elements.is_empty());
        assert!(app.forms_prototype.region_jobs.error.is_none());
        assert!(!region_busy(&app));
        app.forms_prototype.elements.insert(Element::Face(0));
        sync(&mut app);
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.extend(start + egui::vec2(60.0, 50.0));
        drag.extend(start + egui::vec2(1.0, 1.0));
        release_region(&mut app, &egui::Context::default(), &proj, drag);
        assert!(app.forms_prototype.elements.is_empty());
        assert!(app.forms_prototype.region_jobs.error.is_none());
        assert!(!region_busy(&app));
        app.forms_prototype.elements.insert(Element::Face(0));
        sync(&mut app);
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.moved = true;
        drag.exceeded = true;
        release_region(&mut app, &egui::Context::default(), &proj, drag);
        assert_eq!(app.forms_prototype.elements, [Element::Face(0)].into_iter().collect());
        assert_eq!(app.forms_prototype.region_jobs.error.as_deref(), Some(tr!(app, "forms.prototype.region_limit")));
        assert!(!region_busy(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), source);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pending_region(app: &mut SolveApp, proj: &Proj, start: Pos2) -> std::sync::mpsc::Sender<RegionResult> {
        assert!(begin_region(app, proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.extend(start + egui::vec2(60.0, 50.0));
        let (tx, done) = std::sync::mpsc::channel();
        let serial = app.forms_prototype.region_jobs.latest;
        app.forms_prototype.region_jobs.pending = Some(RegionPending { serial, drag, done, stop: RegionStop::default(), thread: None });
        tx
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn queued_drag(app: &mut SolveApp, proj: &Proj, start: Pos2) -> RegionDrag {
        assert!(begin_region(app, proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.extend(start + egui::vec2(60.0, 50.0));
        drag
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_control_channel_regions_can_settle_without_window_focus() {
        for scripted in [false, true] {
            let (mut app, proj, start) = region_app();
            app.forms_prototype.pick = Pick::Vertex;
            app.forms_prototype.elements.insert(Element::Vertex(0));
            sync(&mut app);
            let press =
                egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
            let mut raw = egui::RawInput { focused: false, ..Default::default() };
            if scripted {
                app.synthetic.push(press);
            } else {
                raw.events.push(press);
            }
            app.raw_input_hook(&mut raw);
            let tx = pending_region(&mut app, &proj, start);
            app.raw_input_hook(&mut egui::RawInput::default());
            assert!(!app.synthetic_primary_press, "the input origin flag must be limited to its own frame");
            tx.send(Ok([Element::Vertex(1)].into_iter().collect())).unwrap();
            let blocked = region_lost_focus(&app, false);
            assert_eq!(blocked, !scripted);
            poll_region(&mut app, &egui::Context::default(), &proj, blocked);
            assert_eq!(app.forms_prototype.elements, [Element::Vertex(usize::from(scripted))].into_iter().collect());
            assert!(!region_busy(&app));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn asynchronous_regions_reject_stale_camera_viewport_filter_source_selection_and_options() {
        for mutation in 0..10 {
            let (mut app, proj, start) = region_app();
            app.forms_prototype.pick = Pick::Vertex;
            app.forms_prototype.elements.insert(Element::Vertex(0));
            sync(&mut app);
            let tx = pending_region(&mut app, &proj, start);
            tx.send(Ok([Element::Vertex(1)].into_iter().collect())).unwrap();
            match mutation {
                0 => app.cam.yaw += 0.1,
                1 => app.viewport.rect = Some(proj.rect.shrink(1.0)),
                2 => app.forms_prototype.pick = Pick::Edge,
                3 => {
                    app.session.execute("form.prototype.create", &json!({"primitive":"box","levels":1})).unwrap();
                }
                4 => {
                    app.forms_prototype.elements.insert(Element::Vertex(2));
                }
                5 => app.forms_prototype.controls.tolerance = "0.02 mm".into(),
                6 => app.session.uid = app.session.uid.wrapping_add(1),
                7 => app.forms_prototype.context.version = app.forms_prototype.context.version.wrapping_add(1),
                8 => app.preferences.forms_greedy_selection = !app.preferences.forms_greedy_selection,
                _ => app.ui.lasso_select = !app.ui.lasso_select,
            }
            let selection = app.forms_prototype.elements.clone();
            let source = app.session.forms_prototype.as_ref().unwrap().inspect();
            let document = app.session.doc.clone();
            // A frozen Proj passed accidentally must not conceal the real camera or rect change.
            poll_region_jobs(&mut app, &egui::Context::default(), &proj, &Arc::new(std::sync::atomic::AtomicBool::new(false)), false);
            assert_eq!(app.forms_prototype.elements, selection, "case {mutation}");
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), source);
            assert!(Arc::ptr_eq(&document, &app.session.doc));
            assert!(app.forms_prototype.region_jobs.pending.is_none());
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn asynchronous_region_errors_invalid_ids_and_cancellation_are_atomic() {
        for result in [Err("classifier refused".into()), Ok([Element::Vertex(1), Element::Vertex(usize::MAX)].into_iter().collect())] {
            let (mut app, proj, start) = region_app();
            app.forms_prototype.pick = Pick::Vertex;
            app.forms_prototype.elements.insert(Element::Vertex(0));
            sync(&mut app);
            let source = app.session.forms_prototype.as_ref().unwrap().inspect();
            let tx = pending_region(&mut app, &proj, start);
            tx.send(result).unwrap();
            poll_region_jobs(&mut app, &egui::Context::default(), &proj, &Arc::new(std::sync::atomic::AtomicBool::new(false)), false);
            assert_eq!(app.forms_prototype.elements, [Element::Vertex(0)].into_iter().collect());
            assert!(app.forms_prototype.region_jobs.error.is_some());
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), source);
        }
        let (mut app, proj, start) = region_app();
        app.forms_prototype.elements.insert(Element::Face(0));
        sync(&mut app);
        let before = app.forms_prototype.elements.clone();
        let tx = pending_region(&mut app, &proj, start);
        cancel_region_work(&mut app);
        assert!(app.forms_prototype.region_jobs.pending.as_ref().unwrap().stop.cancelled());
        tx.send(Ok([Element::Face(1)].into_iter().collect())).unwrap();
        poll_region_jobs(&mut app, &egui::Context::default(), &proj, &Arc::new(std::sync::atomic::AtomicBool::new(false)), true);
        assert_eq!(app.forms_prototype.elements, before);
        assert!(!region_busy(&app));
        assert!(app.forms_prototype.region_jobs.error.is_none());
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn one_region_worker_drains_old_work_and_runs_only_the_latest_queued_request() {
        let (mut app, proj, start) = region_app();
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.elements.insert(Element::Vertex(0));
        sync(&mut app);
        let source = app.session.forms_prototype.as_ref().unwrap().inspect();
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ctx = egui::Context::default();
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (release_tx, release) = std::sync::mpsc::channel();
        let drag = queued_drag(&mut app, &proj, start);
        enqueue_region(
            &mut app,
            drag,
            Box::new(move |stop| {
                entered_tx.send(()).map_err(|e| e.to_string())?;
                release.recv().map_err(|e| e.to_string())?;
                assert!(stop.load(std::sync::atomic::Ordering::Relaxed));
                Ok([Element::Vertex(2)].into_iter().collect())
            }),
        );
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        entered.recv().unwrap();
        let first = app.forms_prototype.region_jobs.pending.as_mut().unwrap().thread.take().unwrap();
        let (superseded_tx, superseded) = std::sync::mpsc::channel();
        let drag = queued_drag(&mut app, &proj, start);
        enqueue_region(
            &mut app,
            drag,
            Box::new(move |_| {
                superseded_tx.send(()).map_err(|e| e.to_string())?;
                Ok(BTreeSet::new())
            }),
        );
        let drag = queued_drag(&mut app, &proj, start);
        enqueue_region(&mut app, drag, Box::new(|_| Ok([Element::Vertex(1)].into_iter().collect())));
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        assert!(app.forms_prototype.region_jobs.pending.as_ref().unwrap().stop.cancelled());
        assert!(app.forms_prototype.region_jobs.queued.is_some());
        assert!(WorkerPermit::acquire(&flag).is_none());
        release_tx.send(()).unwrap();
        first.join().unwrap();
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        let latest = app.forms_prototype.region_jobs.pending.as_mut().unwrap().thread.take().unwrap();
        latest.join().unwrap();
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        assert!(superseded.try_recv().is_err());
        assert_eq!(app.forms_prototype.elements, [Element::Vertex(1)].into_iter().collect());
        assert!(!region_busy(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), source);
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cancelled_region_query_never_returns_a_partial_selection() {
        let (app, proj, _) = region_app();
        let region = crate::selection::BoxSel::from_drag(proj.rect.right_bottom(), proj.rect.left_top());
        let query = region_geometry::Query::capture(&app, &proj, &region).unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(true));
        assert_eq!(query.run_cancellable(stop).unwrap_err(), "Form selection cancelled");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn resetting_editor_state_does_not_release_a_running_region_worker_permit() {
        let (mut app, proj, start) = region_app();
        let ctx = egui::Context::default();
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (release_tx, release) = std::sync::mpsc::channel();
        let drag = queued_drag(&mut app, &proj, start);
        enqueue_region(
            &mut app,
            drag,
            Box::new(move |stop| {
                entered_tx.send(()).map_err(|e| e.to_string())?;
                release.recv().map_err(|e| e.to_string())?;
                assert!(stop.load(std::sync::atomic::Ordering::Relaxed));
                Ok(BTreeSet::new())
            }),
        );
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        entered.recv().unwrap();
        let old = app.forms_prototype.region_jobs.pending.as_mut().unwrap().thread.take().unwrap();
        *app.forms_prototype = Default::default();
        live_cad::install_for_test(&mut app);
        let drag = queued_drag(&mut app, &proj, start);
        enqueue_region(&mut app, drag, Box::new(|_| Ok([Element::Vertex(0)].into_iter().collect())));
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        assert!(app.forms_prototype.region_jobs.pending.is_none());
        assert!(app.forms_prototype.region_jobs.queued.is_some());
        assert!(WorkerPermit::acquire(&flag).is_none());
        release_tx.send(()).unwrap();
        old.join().unwrap();
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        let next = app.forms_prototype.region_jobs.pending.as_mut().unwrap().thread.take().unwrap();
        next.join().unwrap();
        poll_region_jobs(&mut app, &ctx, &proj, &flag, true);
        assert_eq!(app.forms_prototype.elements, [Element::Vertex(0)].into_iter().collect());
        assert!(!region_busy(&app));
    }
    #[test]
    fn region_face_validation_respects_partitioned_profiles_and_their_logical_edges() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().bodies[0].clone();
        let face = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|plane| plane.normal().dot(Vec3::Z) > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":face,"segments":[2,2],"partition":true})).unwrap();
        let cells = [live_cad::ExactFaceOwner::Face(0), live_cad::ExactFaceOwner::Face(1)];
        let whole = [live_cad::ExactFaceOwner::Surface];
        assert!(valid_region_owned(&app, &[Element::Face(0)].into_iter().collect(), Some(&cells)));
        assert!(!valid_region_owned(&app, &[Element::Surface].into_iter().collect(), Some(&cells)));
        // A requested partition can fall back to an unpartitioned fitted skin.
        assert!(valid_region_owned(&app, &[Element::Surface].into_iter().collect(), Some(&whole)));
        assert!(!valid_region_owned(&app, &[Element::Face(0)].into_iter().collect(), Some(&whole)));
        assert!(!valid_region_owned(&app, &[Element::Face(0)].into_iter().collect(), None));
        let points = &app.session.forms_prototype.as_ref().unwrap().logical.faces[0];
        let selected_edge = edge(points[0], points[1]);
        live_cad::install_for_test(&mut app);
        assert!(valid_region(&app, &[selected_edge].into_iter().collect()));
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0));
        let proj = crate::viewport::projection(&app, rect);
        app.viewport.rect = Some(rect);
        assert!(begin_region(&mut app, &proj, rect.left_top() + egui::vec2(1.0, 1.0), egui::Modifiers::NONE));
        let drag = app.forms_prototype.region.take().unwrap();
        let revision = app.session.forms_prototype.as_ref().unwrap().source_revision();
        app.session.forms_prototype.as_mut().unwrap().profile.as_mut().unwrap().partition = false;
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().source_revision(), revision);
        assert!(!drag.current(&app, &proj));
        assert!(valid_region_owned(&app, &[Element::Surface].into_iter().collect(), Some(&whole)));
        assert!(!valid_region_owned(&app, &[Element::Face(0)].into_iter().collect(), Some(&whole)));
    }

    fn region_app() -> (SolveApp, Proj, Pos2) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"box","levels":1})).unwrap();
        fit(&mut app);
        // Framing the camera does not prepare the accepted native source. Region
        // completion must validate even injected worker results against that source.
        let candidates = [Element::Vertex(0), Element::Vertex(1), Element::Vertex(2)].into_iter().collect();
        assert!(!valid_region(&app, &candidates));
        live_cad::install_for_test(&mut app);
        assert!(valid_region(&app, &candidates));
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0));
        let proj = crate::viewport::projection(&app, rect);
        app.viewport.rect = Some(rect);
        (app, proj, rect.left_top() + egui::vec2(5.0, 5.0))
    }
    #[test]
    fn region_modifiers_replace_add_or_toggle_logical_identities() {
        let a = [Element::Vertex(0), Element::Face(2)].into_iter().collect();
        let b = [Element::Vertex(0), edge(1, 2)].into_iter().collect();
        assert_eq!(merge_region(&a, &b, RegionMode::Replace), b);
        assert_eq!(merge_region(&a, &b, RegionMode::Add).len(), 3);
        assert_eq!(merge_region(&a, &b, RegionMode::Toggle), [Element::Face(2), edge(1, 2)].into_iter().collect());
    }
    #[test]
    fn region_changes_only_selection_and_errors_never_partially_apply() {
        let (mut app, proj, start) = region_app();
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.elements = [Element::Vertex(0)].into_iter().collect();
        sync(&mut app);
        let doc = app.session.doc.clone();
        let source = app.session.forms_prototype.as_ref().unwrap().inspect();
        for result in [
            Err("classifier unavailable".to_owned()),
            Ok([Element::Vertex(1), Element::Vertex(usize::MAX)].into_iter().collect()),
            Ok([Element::Face(0)].into_iter().collect()),
        ] {
            assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
            let mut drag = app.forms_prototype.region.take().unwrap();
            drag.extend(start + egui::vec2(60.0, 50.0));
            finish_region(&mut app, &proj, drag, result);
            assert_eq!(app.forms_prototype.elements, [Element::Vertex(0)].into_iter().collect());
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), source);
            assert!(Arc::ptr_eq(&doc, &app.session.doc));
        }
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.extend(start + egui::vec2(60.0, 50.0));
        finish_region(&mut app, &proj, drag, Ok([Element::Vertex(1)].into_iter().collect()));
        assert_eq!(app.forms_prototype.selected, [1].into_iter().collect());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), source);
        assert!(Arc::ptr_eq(&doc, &app.session.doc));
    }
    #[test]
    fn empty_click_never_deforms_and_legacy_preference_remains_reachable() {
        let (mut app, proj, start) = region_app();
        assert!(surface::nearest(&app, &proj, start).is_none());
        let before = app.session.forms_prototype.as_ref().unwrap().inspect();
        for enabled in [false, true] {
            app.preferences.forms_region_selection = enabled;
            app.forms_prototype.elements = [Element::Face(0)].into_iter().collect();
            sync(&mut app);
            begin_drag(&mut app, &proj, start, egui::Modifiers::NONE);
            assert_eq!(app.forms_prototype.region.is_some(), enabled);
            assert!(app.forms_prototype.drag.is_none());
            if let Some(drag) = app.forms_prototype.region.take() {
                finish_region(&mut app, &proj, drag, Err("must not classify a click".into()));
            }
            assert!(app.forms_prototype.elements.is_empty());
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
        }
    }
    #[test]
    fn region_tracks_window_crossing_lasso_and_bounds_hostile_outlines() {
        let (mut app, proj, start) = region_app();
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.extend(start + egui::vec2(20.0, 20.0));
        assert!(!drag.shape.crossing);
        drag.extend(start - egui::vec2(3.0, 0.0));
        assert!(drag.shape.crossing);
        assert!(!drag.current(&app, &crate::viewport::projection(&app, proj.rect.shrink(1.0))));
        app.ui.lasso_select = true;
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.extend(egui::pos2(f32::NAN, f32::INFINITY));
        assert_eq!(drag.shape.lasso.len(), 1);
        for i in 0..MAX_REGION_POINTS + 10 {
            drag.extend(start + egui::vec2(if i % 2 == 0 { 10.0 } else { 20.0 }, 20.0));
        }
        assert!(drag.exceeded);
        assert_eq!(drag.shape.lasso.len(), MAX_REGION_POINTS);
        let before = app.session.forms_prototype.as_ref().unwrap().inspect();
        finish_region(&mut app, &proj, drag, Ok([Element::Face(0)].into_iter().collect()));
        assert!(app.forms_prototype.elements.is_empty());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
    }
    #[test]
    fn source_filter_and_external_selection_changes_cancel_pending_region() {
        let (mut app, proj, start) = region_app();
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let mut drag = app.forms_prototype.region.take().unwrap();
        drag.extend(start + egui::vec2(50.0, 30.0));
        app.forms_prototype.pick = Pick::Edge;
        assert!(!drag.current(&app, &proj));
        app.forms_prototype.pick = Pick::All;
        app.forms_prototype.elements.insert(Element::Face(0));
        assert!(!drag.current(&app, &proj));
        finish_region(&mut app, &proj, drag, Ok(BTreeSet::new()));
        assert_eq!(app.forms_prototype.elements, [Element::Face(0)].into_iter().collect());
        assert!(begin_region(&mut app, &proj, start, egui::Modifiers::NONE));
        let drag = app.forms_prototype.region.take().unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"face"})).unwrap();
        assert!(!drag.current(&app, &proj));
    }
    #[test]
    fn ranges_include_every_shortest_route_and_loops_stop_at_poles() {
        let faces: Vec<_> = (0..3).flat_map(|j| (0..3).map(move |i| vec![j * 4 + i, j * 4 + i + 1, (j + 1) * 4 + i + 1, (j + 1) * 4 + i])).collect();
        let selected = range(&faces, Element::Vertex(0), Element::Vertex(15)).unwrap();
        assert_eq!(selected.len(), 16);
        let selected = range(&faces, Element::Face(0), Element::Face(8)).unwrap();
        assert_eq!(selected.len(), 9);
        assert_eq!(edge_loop(&Topology::new(&faces), edge(1, 5)).len(), 3);
        assert!(range(&faces, Element::Vertex(0), Element::Face(0)).is_none());
        let graph = graph(&faces, edge(0, 1)).unwrap();
        assert_eq!(distances(&graph, edge(0, 1)).len(), 24);
    }

    /// An n by n sheet of quads: point (i, j) is j * (n + 1) + i, face (i, j) is j * n + i.
    fn sheet(n: usize) -> Vec<Vec<usize>> {
        let p = |i: usize, j: usize| j * (n + 1) + i;
        (0..n).flat_map(|j| (0..n).map(move |i| vec![p(i, j), p(i + 1, j), p(i + 1, j + 1), p(i, j + 1)])).collect()
    }
    /// A unit box: bottom 0 1 2 3, top 4 5 6 7 above them; bottom, top, front, right, back, left.
    fn cube() -> Vec<Vec<usize>> {
        vec![vec![0, 3, 2, 1], vec![4, 5, 6, 7], vec![0, 1, 5, 4], vec![1, 2, 6, 5], vec![2, 3, 7, 6], vec![3, 0, 4, 7]]
    }
    /// Five quads round a star point 0 of valence five: spoke ends 1..=5, rim corners 6..=10.
    fn star() -> Vec<Vec<usize>> {
        (0..5).map(|k| vec![0, 1 + k, 6 + k, 1 + (k + 1) % 5]).collect()
    }
    /// Two quads stacked on the left (0 1 4 3 under 3 4 6 5) and a pentagon 1 2 7 6 4 on their
    /// right, as tall as both: point 4 is a T.
    fn t_point() -> Vec<Vec<usize>> {
        vec![vec![0, 1, 4, 3], vec![3, 4, 6, 5], vec![1, 2, 7, 6, 4]]
    }
    /// The 3 by 3 sheet with a fin face 9 on edge 1-5, which faces 0 and 1 also use.
    fn fin() -> Vec<Vec<usize>> {
        let mut faces = sheet(3);
        faces.push(vec![1, 5, 20, 21]);
        faces
    }
    fn set<const N: usize>(elements: [Element; N]) -> BTreeSet<Element> {
        elements.into_iter().collect()
    }
    fn points<const N: usize>(ids: [usize; N]) -> BTreeSet<Element> {
        ids.into_iter().map(Element::Vertex).collect()
    }
    fn every(faces: &[Vec<usize>]) -> BTreeSet<Element> {
        let mut out = logical_edges(faces);
        out.extend(faces.iter().flatten().map(|&p| Element::Vertex(p)));
        out.extend((0..faces.len()).map(Element::Face));
        out
    }

    #[test]
    fn edge_rings_cross_quads_both_ways_and_stop_at_borders_other_faces_and_their_start() {
        // 3 by 3 sheet, points 0..=15 in rows of four: the row's four upright edges, and the
        // column's four level ones.
        let faces = sheet(3);
        let topology = Topology::new(&faces);
        assert_eq!(edge_ring(&topology, edge(1, 5)), set([edge(0, 4), edge(1, 5), edge(2, 6), edge(3, 7)]));
        assert_eq!(edge_ring(&topology, edge(5, 6)), set([edge(1, 2), edge(5, 6), edge(9, 10), edge(13, 14)]));
        // A border edge runs one way only.
        assert_eq!(edge_ring(&topology, edge(0, 4)), set([edge(0, 4), edge(1, 5), edge(2, 6), edge(3, 7)]));
        // Two triangles in place of face 2 stop the ring before it.
        let mut split = sheet(3);
        split.splice(2..3, [vec![2, 3, 7], vec![2, 7, 6]]);
        assert_eq!(edge_ring(&Topology::new(&split), edge(1, 5)), set([edge(0, 4), edge(1, 5), edge(2, 6)]));
        // A third face on edge 1-5 makes it a seam the ring doesn't cross.
        assert_eq!(edge_ring(&Topology::new(&fin()), edge(0, 4)), set([edge(0, 4), edge(1, 5)]));
        // Round the box's four sides and back to the first edge.
        let faces = cube();
        assert_eq!(edge_ring(&Topology::new(&faces), edge(0, 4)), set([edge(0, 4), edge(1, 5), edge(2, 6), edge(3, 7)]));
        // Across a star point: the ring takes no notice of the valence; the loop stops there.
        let faces = star();
        let topology = Topology::new(&faces);
        assert_eq!(edge_ring(&topology, edge(0, 1)), set([edge(0, 1), edge(2, 6), edge(5, 10)]));
        assert_eq!(edge_ring(&topology, edge(1, 6)), set([edge(1, 6), edge(0, 2), edge(3, 7)]));
        assert_eq!(edge_loop(&topology, edge(0, 1)), set([edge(0, 1)]));
        assert!(edge_ring(&topology, edge(0, 99)).is_empty());
        // A pentagon beside two quads: the ring from the left border stops at the pentagon, and
        // the T where the three meet (point 4) ends both loops through it.
        let faces = t_point();
        let topology = Topology::new(&faces);
        assert_eq!(edge_ring(&topology, edge(0, 3)), set([edge(0, 3), edge(1, 4)]));
        assert_eq!(topology.loop_step(edge(3, 4), 4), None);
        assert_eq!(topology.loop_step(edge(1, 4), 4), None);
        assert_eq!(edge_loop(&topology, edge(3, 4)), set([edge(3, 4)]));
    }

    #[test]
    fn grow_adds_one_layer_of_each_kind_and_shrink_takes_it_off() {
        let faces = sheet(3);
        let topology = Topology::new(&faces);
        let all = every(&faces);
        // Points: the four joined by an edge, not the diagonals.
        let grown = grow(&topology, &points([5]), &all);
        assert_eq!(grown, points([1, 4, 5, 6, 9]));
        assert_eq!(shrink(&topology, &grown, &all), points([5]));
        // Edges: the six that meet edge 5-6 at its two ends.
        let grown = grow(&topology, &set([edge(5, 6)]), &all);
        assert_eq!(grown, set([edge(5, 6), edge(1, 5), edge(4, 5), edge(5, 9), edge(2, 6), edge(6, 7), edge(6, 10)]));
        assert_eq!(shrink(&topology, &grown, &all), set([edge(5, 6)]));
        // Faces across an edge, not at a corner: the middle face of 5 by 5 grows to a cross of five.
        let faces = sheet(5);
        let topology = Topology::new(&faces);
        let all = every(&faces);
        let cross = set([Element::Face(7), Element::Face(11), Element::Face(12), Element::Face(13), Element::Face(17)]);
        assert_eq!(grow(&topology, &set([Element::Face(12)]), &all), cross);
        assert_eq!(shrink(&topology, &cross, &all), set([Element::Face(12)]));
        let block: BTreeSet<_> = (1..4).flat_map(|j| (1..4).map(move |i| Element::Face(j * 5 + i))).collect();
        assert_eq!(shrink(&topology, &block, &all), set([Element::Face(12)]));
        // Kinds stay apart: a point and a face grow each by their own rule.
        let mixed = grow(&topology, &set([Element::Vertex(0), Element::Face(0)]), &all);
        assert_eq!(mixed, set([Element::Vertex(0), Element::Vertex(1), Element::Vertex(6), Element::Face(0), Element::Face(1), Element::Face(5)]));
        // Faces don't cross a seam of three faces, as Select connected doesn't: face 0 grows
        // only to face 3 above it, not to face 1 or the fin 9 on its seam 1-5.
        let faces = fin();
        let topology = Topology::new(&faces);
        let all = every(&faces);
        let grown = grow(&topology, &set([Element::Face(0)]), &all);
        assert_eq!(grown, set([Element::Face(0), Element::Face(3)]));
        assert_eq!(shrink(&topology, &grown, &all), set([Element::Face(0)]));
        assert_eq!(grow(&topology, &set([Element::Face(9)]), &all), set([Element::Face(9)]));
    }

    #[test]
    fn grow_and_shrink_count_only_selectable_neighbours_and_the_sheet_border_holds() {
        let faces = sheet(3);
        let topology = Topology::new(&faces);
        let middle = points([5, 6, 9, 10]);
        let all = every(&faces);
        assert!(shrink(&topology, &middle, &all).is_empty());
        // With only the middle four pickable (a fixed rim), nothing outside them counts.
        assert_eq!(shrink(&topology, &middle, &middle), middle);
        assert_eq!(grow(&topology, &points([5]), &middle), points([5, 6, 9]));
        // The whole sheet has nothing outside it: Shrink keeps it all.
        let faces_only: BTreeSet<_> = (0..9).map(Element::Face).collect();
        assert_eq!(shrink(&topology, &faces_only, &all), faces_only);
        // A whole surface has no neighbours: both steps keep it.
        let surface = set([Element::Surface]);
        assert_eq!(grow(&topology, &surface, &surface), surface);
        assert_eq!(shrink(&topology, &surface, &surface), surface);
    }

    #[test]
    fn select_next_continues_away_from_the_one_selected_neighbour() {
        let faces = sheet(3);
        let topology = Topology::new(&faces);
        // Edge loop: 4-5 then 5-6 goes on to 6-7, and stops at the border after it.
        assert_eq!(next_step(&topology, &set([edge(4, 5), edge(5, 6)]), edge(5, 6)), Ok(edge(6, 7)));
        assert_eq!(next_step(&topology, &set([edge(4, 5), edge(5, 6), edge(6, 7)]), edge(6, 7)), Err(NextError::End));
        // Edge ring: 1-2 then 5-6 goes on across face 4 to 9-10; picked the other way, to 1-2.
        assert_eq!(next_step(&topology, &set([edge(1, 2), edge(5, 6)]), edge(5, 6)), Ok(edge(9, 10)));
        assert_eq!(next_step(&topology, &set([edge(9, 10), edge(5, 6)]), edge(5, 6)), Ok(edge(1, 2)));
        // Points along the loop of their edge, faces across the quad.
        assert_eq!(next_step(&topology, &points([4, 5]), Element::Vertex(5)), Ok(Element::Vertex(6)));
        assert_eq!(next_step(&topology, &points([1, 5]), Element::Vertex(5)), Ok(Element::Vertex(9)));
        assert_eq!(next_step(&topology, &set([Element::Face(3), Element::Face(4)]), Element::Face(4)), Ok(Element::Face(5)));
        assert_eq!(next_step(&topology, &set([Element::Face(1), Element::Face(4)]), Element::Face(4)), Ok(Element::Face(7)));
        // No direction: a single pick, or a selected neighbour on both sides.
        assert_eq!(next_step(&topology, &set([edge(5, 6)]), edge(5, 6)), Err(NextError::Direction));
        assert_eq!(next_step(&topology, &set([edge(4, 5), edge(5, 6), edge(6, 7)]), edge(5, 6)), Err(NextError::Direction));
        assert_eq!(next_step(&topology, &set([Element::Surface]), Element::Surface), Err(NextError::Direction));
        // Two sides of face 4 meet at point 6 but don't follow on in a loop: 6-10's loop
        // neighbours are 2-6 and 10-14, its ring neighbours 5-9 and 7-11, so no direction.
        assert_eq!(next_step(&topology, &set([edge(5, 6), edge(6, 10)]), edge(6, 10)), Err(NextError::Direction));
        // Triangles 2 and 3 in place of the sheet's face 2 (later faces move up one): the face
        // loop steps from quad 1 onto triangle 3 and ends there.
        let mut split = sheet(3);
        split.splice(2..3, [vec![2, 3, 7], vec![2, 7, 6]]);
        let topology = Topology::new(&split);
        assert_eq!(next_step(&topology, &set([Element::Face(0), Element::Face(1)]), Element::Face(1)), Ok(Element::Face(3)));
        assert_eq!(next_step(&topology, &set([Element::Face(1), Element::Face(3)]), Element::Face(3)), Err(NextError::End));
        // Round the box's ring: three picked, the fourth is next; then it is closed.
        let faces = cube();
        let topology = Topology::new(&faces);
        assert_eq!(next_step(&topology, &set([edge(0, 4), edge(1, 5), edge(2, 6)]), edge(2, 6)), Ok(edge(3, 7)));
        // The star point is a pole: a spoke's loop has no next edge through it.
        let faces = star();
        let topology = Topology::new(&faces);
        assert_eq!(next_step(&topology, &points([1, 0]), Element::Vertex(0)), Err(NextError::End));
        assert_eq!(next_step(&topology, &set([edge(2, 6), edge(0, 1)]), edge(0, 1)), Ok(edge(5, 10)));
        // Two spokes that share no face still don't step: neither goes straight on through the
        // star point. 0-3's ring neighbours are 2-7 and 4-8, and 3 is a border point.
        assert_eq!(next_step(&topology, &set([edge(0, 1), edge(0, 3)]), edge(0, 3)), Err(NextError::Direction));
    }

    #[test]
    fn invert_swaps_each_selected_kind_and_leaves_absent_kinds_alone() {
        let faces = sheet(3);
        let all = every(&faces);
        assert_eq!(all.len(), 16 + 24 + 9);
        let inverted = invert(&set([Element::Vertex(0), edge(0, 1)]), &all);
        assert_eq!(inverted.iter().filter(|e| matches!(e, Element::Vertex(_))).count(), 15);
        assert_eq!(inverted.iter().filter(|e| matches!(e, Element::Edge(_))).count(), 23);
        assert!(!inverted.contains(&Element::Vertex(0)) && !inverted.contains(&edge(0, 1)));
        assert!(!inverted.iter().any(|e| matches!(e, Element::Face(_))));
        assert_eq!(invert(&inverted, &all), set([Element::Vertex(0), edge(0, 1)]));
        assert_eq!(invert(&set([Element::Surface]), &set([Element::Surface])), BTreeSet::new());
    }

    #[test]
    fn invert_keeps_picked_faces_of_a_profiled_form_until_its_fit_names_them() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().bodies[0].clone();
        let face = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|plane| plane.normal().dot(Vec3::Z) > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":face,"segments":[2,2],"partition":true})).unwrap();
        app.forms_prototype.pick = Pick::Face;
        // While the fit is pending, a picked cell stays selected, but a click could pick only
        // the whole surface: the cells have no pickable identities yet.
        app.forms_prototype.elements = set([Element::Face(0)]);
        sync(&mut app);
        assert_eq!(app.forms_prototype.elements, set([Element::Face(0)]));
        let pending = selectable(&app);
        assert!(pending.contains(&Element::Surface) && !pending.iter().any(|e| matches!(e, Element::Face(_))));
        // Invert leaves the picked cell alone instead of trading it for the whole surface.
        apply(&mut app, Step::Invert);
        assert_eq!(app.forms_prototype.elements, set([Element::Face(0)]));
        // Other kinds still invert meanwhile: with the cell and one of the 2 by 2's twelve edges
        // picked, the cell stays and the edge turns into the other eleven.
        let corners = &app.session.forms_prototype.as_ref().unwrap().logical.faces[0];
        let side = edge(corners[0], corners[1]);
        app.forms_prototype.elements = set([Element::Face(0), side]);
        sync(&mut app);
        apply(&mut app, Step::Invert);
        assert_eq!(app.forms_prototype.elements.len(), 12);
        assert!(app.forms_prototype.elements.contains(&Element::Face(0)));
        assert!(app.forms_prototype.elements.iter().all(|e| *e == Element::Face(0) || matches!(e, Element::Edge(_)) && *e != side));
        app.forms_prototype.elements = set([Element::Face(0)]);
        sync(&mut app);
        // Once the fit is accepted, Invert swaps the cell for the other three of the 2 by 2.
        live_cad::install_for_test(&mut app);
        sync(&mut app);
        assert_eq!(app.forms_prototype.elements, set([Element::Face(0)]));
        apply(&mut app, Step::Invert);
        assert_eq!(app.forms_prototype.elements, set([Element::Face(1), Element::Face(2), Element::Face(3)]));
    }

    #[test]
    fn panel_steps_change_only_the_selection_and_invert_follows_its_assigned_key() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let plane = json!({"primitive":"plane","dimensions":[30,30,1],"segments":[3,3,1],"levels":1});
        app.session.execute("form.prototype.create", &plane).unwrap();
        live_cad::install_for_test(&mut app);
        // Points by place, so the expectations don't lean on the cage's numbering: (i, j) is at
        // x = -15 + 10 i, y = -15 + 10 j.
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.logical.points.len(), 16);
        let p = |i: i32, j: i32| {
            let (x, y) = (f64::from(-15 + 10 * i), f64::from(-15 + 10 * j));
            form.logical.points.iter().position(|q| (q.x - x).abs() < 1e-9 && (q.y - y).abs() < 1e-9).unwrap()
        };
        let grid: Vec<Vec<usize>> = (0..4).map(|j| (0..4).map(|i| p(i, j)).collect()).collect();
        let at = |i: usize, j: usize| grid[j][i];
        let source = form.inspect();
        let doc = app.session.doc.clone();
        let undo = form.history_available();
        // Ring: the four upright edges of the bottom row.
        app.forms_prototype.pick = Pick::Edge;
        app.forms_prototype.elements = set([edge(at(1, 0), at(1, 1))]);
        sync(&mut app);
        app.forms_prototype.pivot = Some(Vec3::new(3.0, 4.0, 5.0));
        apply(&mut app, Step::Ring);
        let ring: BTreeSet<_> = (0..4).map(|i| edge(at(i, 0), at(i, 1))).collect();
        assert_eq!(app.forms_prototype.elements, ring);
        // A new selection drops the pivot set for the old one, as a click does.
        assert_eq!(app.forms_prototype.pivot, None);
        assert_eq!(panel::selection_summary(&app), "Selected: 4 edges");
        // Invert: the other 20 of the sheet's 24 edges.
        apply(&mut app, Step::Invert);
        assert_eq!(app.forms_prototype.elements.len(), 20);
        assert!(app.forms_prototype.elements.iter().all(|e| matches!(e, Element::Edge(_)) && !ring.contains(e)));
        // Points: grow by the four joined by an edge, shrink back.
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.elements = points([at(1, 1)]);
        sync(&mut app);
        apply(&mut app, Step::Grow);
        assert_eq!(app.forms_prototype.elements, points([at(1, 1), at(0, 1), at(2, 1), at(1, 0), at(1, 2)]));
        assert_eq!(app.forms_prototype.selected, [at(1, 1), at(0, 1), at(2, 1), at(1, 0), at(1, 2)].into_iter().collect());
        apply(&mut app, Step::Shrink);
        assert_eq!(app.forms_prototype.elements, points([at(1, 1)]));
        // Next: (1, 1) then (2, 1) goes on to (3, 1), which becomes the last pick; then the border.
        app.forms_prototype.elements = points([at(1, 1), at(2, 1)]);
        sync(&mut app);
        activate(&mut app, Element::Vertex(at(2, 1)));
        apply(&mut app, Step::Next);
        assert_eq!(app.forms_prototype.elements, points([at(1, 1), at(2, 1), at(3, 1)]));
        assert_eq!(active(&app), Some(Element::Vertex(at(3, 1))));
        app.status = None;
        apply(&mut app, Step::Next);
        assert_eq!(app.forms_prototype.elements, points([at(1, 1), at(2, 1), at(3, 1)]));
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some(tr!(app, "forms.prototype.select_next_end")));
        app.forms_prototype.selection.active = None;
        apply(&mut app, Step::Next);
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some(tr!(app, "forms.prototype.select_next_direction")));
        // Loop: an edge of the second row runs along the whole row.
        app.forms_prototype.pick = Pick::Edge;
        app.forms_prototype.elements = set([edge(at(1, 1), at(2, 1))]);
        sync(&mut app);
        apply(&mut app, Step::Loop);
        assert_eq!(app.forms_prototype.elements, (0..3).map(|i| edge(at(i, 1), at(i + 1, 1))).collect());
        // A key assigned to Invert Selection inverts the cage's selection; as Invert Selection
        // elsewhere, with nothing selected it has nothing to invert.
        app.forms_prototype.pick = Pick::Vertex;
        app.forms_prototype.elements = points([at(0, 0)]);
        sync(&mut app);
        let ctx = egui::Context::default();
        let (key, mods) = (egui::Key::I, egui::Modifiers::COMMAND | egui::Modifiers::ALT);
        assert!(!crate::forms_prototype::shortcut(&mut app, &ctx, key, mods));
        assert_eq!(app.forms_prototype.elements, points([at(0, 0)]));
        app.keymap.custom.insert("select.invert".into(), vec![crate::keymap::key_name(key, mods)]);
        assert!(crate::forms_prototype::shortcut(&mut app, &ctx, key, mods));
        assert_eq!(app.forms_prototype.elements.len(), 15);
        assert!(!app.forms_prototype.elements.contains(&Element::Vertex(at(0, 0))));
        app.forms_prototype.elements.clear();
        sync(&mut app);
        assert!(crate::forms_prototype::shortcut(&mut app, &ctx, key, mods));
        assert!(app.forms_prototype.elements.is_empty());
        // None of it touched the Form or the design.
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect(), source);
        assert_eq!(form.history_available(), undo);
        assert!(Arc::ptr_eq(&doc, &app.session.doc));
    }
}
