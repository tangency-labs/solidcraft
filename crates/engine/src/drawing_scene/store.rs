//! The built views kept between frames, and their state: the generation and request counters, what
//! was built, settling, the preview cache and the kept sheet cache. Part of the sheet scene
//! ([`super`]), split out by job (#34584).

use super::*;

/// Numbers every scene the provider assembles, in every session, so a page never sees one number
/// for two scenes, not even across closing and opening its drawing.
pub(super) static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Numbers every view asked of [`begin`], in every session, so a result is only ever taken by the
/// cache that asked for it: not by the one a drawing gets when it is closed and opened again.
pub(super) static REQUEST: AtomicU64 = AtomicU64::new(0);

/// View `id` of `d`'s box and lines as its sheet draws them ([`built_sheet`]), centred on the view, as
/// the page last drew them while it would draw them so now ([`Cache::fresh`]), or else drawn now; and
/// the boxes of the other views on its sheet from its centre ([`neighbours`]), as the page last drew
/// them ([`last_box`]). What a dimension laid
/// out alone keeps clear of, as on its sheet ([`ViewShape`]). None when it can't be read.
pub(crate) fn view_shape_now(s: &Session, d: &Drawing, id: u64) -> Option<ShapeNow> {
    let (boundary, lines, centre_strokes) = drawn_now(s, d, id)?;
    let sheet = d.view(id)?.sheet;
    let boxes: Vec<(u64, Vec2, Option<Aabb2>)> = resolved_on(d, sheet)
        .ok()?
        .into_iter()
        .map(|(other, _, centre)| (other, centre, if other == id { boundary } else { last_box(s, d, other) }))
        .collect();
    Some(ShapeNow { boundary, lines, neighbours: neighbours(d, id, &boxes), centre_strokes })
}

/// View `id` of `d`'s box as the page last drew it, whether or not it would draw it so now: another
/// view's, for a dimension laid out alone to keep off ([`neighbours`]). Not drawn here: drawing every
/// view of a sheet for one dimension costs as much as the sheet. None when the page hasn't drawn it; the
/// sheet lays the dimension out again among the boxes it draws. On a preview's copy ([`preview_cache`]),
/// which the sheet doesn't lay out again, the box the page drew if it would draw it so now, else the view
/// drawn now: as the sheet will draw it.
pub(super) fn last_box(s: &Session, d: &Drawing, id: u64) -> Option<Aabb2> {
    let cache = &s.drawing_scenes;
    if cache.drawing == Some(d.id) {
        return cache.views.get(&id).and_then(|entry| entry.drawn.boundary);
    }
    let (_, boxes) = cache.boxes.as_ref().filter(|(drawing, _)| *drawing == d.id)?;
    boxes.get(&id).copied().or_else(|| drawn_now(s, d, id).and_then(|(boundary, ..)| boundary))
}

/// The cache for a preview's copy of `s` ([`Session::scratch_for_preview`]): the boxes of the open
/// drawing's views as its page last drew them, from its cache whether active or parked, those it would
/// draw so now. What [`last_box`] reads there.
pub(crate) fn preview_cache(s: &Session) -> Cache {
    let Some(open) = s.open_drawing else { return Cache::default() };
    let all = &s.drawing_scenes;
    let source = if all.drawing == Some(open) { Some(all) } else { all.parked.get(&open).map(Box::as_ref) };
    let state = s.pending_moves.is_empty().then(|| s.world_state().ok()).flatten();
    let boxes = match (source, s.drawing("drawing.dimension.preview"), state) {
        (Some(source), Ok(d), Some(state)) => {
            // One for every view: it works out once whether the design is in the configuration views name.
            let sessions = ViewSessions::new(s);
            let current = |id: u64, entry: &Entry| {
                let Ok(view) = d.resolve_view(id) else { return false };
                let view = DrawnView::of(s, d, view);
                !entry.retold && source.fresh(id, &state, &view) && sessions.choice(&view).is_placed()
            };
            source.views.iter().filter(|(id, entry)| current(**id, entry)).filter_map(|(id, entry)| Some((*id, entry.drawn.boundary?))).collect()
        }
        _ => BTreeMap::new(),
    };
    Cache { boxes: Some((open, boxes)), ..Cache::default() }
}

/// View `id` of `d`'s box, lines and centre-mark strokes as [`view_shape_now`] reads them.
pub(super) fn drawn_now(s: &Session, d: &Drawing, id: u64) -> Option<(Option<Aabb2>, Option<Arc<Group>>, Vec<(Vec2, Vec2)>)> {
    let view = DrawnView::of(s, d, d.resolve_view(id).ok()?);
    // As the sheet: the page's lines are of the design as it places its parts, with no move pending.
    if s.pending_moves.is_empty() && s.drawing_scenes.drawing == Some(d.id) {
        let cache = &s.drawing_scenes;
        let state = s.world_state().ok()?;
        let kept = cache.views.get(&id).filter(|entry| !entry.retold && cache.fresh(id, &state, &view));
        if let Some(entry) = kept.filter(|_| ViewSessions::new(s).choice(&view).is_placed()) {
            return Some((entry.drawn.boundary, entry.drawn.group.clone(), centre_strokes_for_view(s, d, id, entry)));
        }
    }
    let copy = (!s.pending_moves.is_empty()).then(|| designed(s));
    let s = copy.as_ref().unwrap_or(s);
    let mut sessions = ViewSessions::new(s);
    let choice = sessions.choice(&view);
    // With its overlays, as the sheet draws it (#13048): their reach is part of its box.
    let own = sessions.drawing(&choice).and_then(|(from, _)| crate::drawing_view::shown(from));
    let overlays = match &own {
        Ok(set) => crate::drawing_view::overlays(&mut sessions, &view, &set.of_view(&view)),
        Err(_) => Vec::new(),
    };
    let overlays = with_sessions(&sessions, overlays);
    let drawn = match sessions.made(&choice) {
        Some(Ok((from, failing))) => draw(from, failing, &own, &overlays, &mut PreparedBodies::default(), None, id, &view),
        _ => draw(s, &[], &own, &[], &mut PreparedBodies::default(), None, id, &view),
    };
    let centre_strokes = drawn.frame.map_or_else(Vec::new, |frame| {
        let frames = BTreeMap::from([(id, (frame, Vec2::ZERO))]);
        let marks = marks::centre_groups(s, d, &frames, Some(&own));
        marks::centre_strokes(&marks)
    });
    Some((drawn.boundary, drawn.group, centre_strokes))
}

impl ShapeNow {
    /// What a dimension on the view keeps clear of; nothing when there is none.
    pub(crate) fn shape(this: Option<&ShapeNow>) -> ViewShape<'_> {
        this.map_or_else(ViewShape::default, |now| ViewShape {
            boundary: now.boundary,
            lines: now.lines.as_deref(),
            neighbours: &now.neighbours,
            centre_strokes: &now.centre_strokes,
        })
    }
}

/// The last drawn boundary relative to the view centre, when available for a thumbnail.
pub fn cached_view_boundary(s: &Session, drawing: u64, view: u64) -> Option<Aabb2> {
    let cache = &s.drawing_scenes;
    if cache.drawing != Some(drawing) {
        return None;
    }
    cache.views.get(&view)?.drawn.boundary
}

/// Keeps what an automatic [`build`] drew in the cache [`standing`] reads, as [`finish_view`] keeps a
/// view a job drew: its lines, what they show, its centre annotations, and its dimensions and notes.
/// `drawing.status` stays a read: the views really were drawn from this model, and the sheet page
/// shows them later without drawing them again. A view the cache already holds as it draws now is left
/// as it is, so its pictures stay current.
pub(super) fn record_built(s: &mut Session, d: &Drawing, recorded: Vec<RecordedView>) {
    // [`standing`] compares this Arc: without one a kept entry could not be fresh.
    let Ok(state) = s.world_state() else { return };
    if recorded.is_empty() {
        return;
    }
    catch_up(s, d, recorded.iter().map(|view| view.id), &state);
    let (lettering, revision) = (Lettering::of(s, d), s.revision);
    let cache = &mut s.drawing_scenes;
    for RecordedView { id, view, drawn, shows, marks, records, lines } in recorded {
        let centre_key = ViewCentreKey::of(d, id);
        if !cache.fresh(id, &state, &view) {
            cache.serial = cache.serial.wrapping_add(1);
            let serial = cache.serial;
            let pixels = cache.views.remove(&id).map(|e| e.pixels).unwrap_or_default();
            cache.views.insert(id, Entry { state: state.clone(), shows, view, drawn, marks, centre_key, serial, pixels, retold: false });
        } else if let Some(entry) = cache.views.get_mut(&id)
            && entry.centre_key != centre_key
        {
            entry.marks = marks;
            entry.centre_key = centre_key;
        }
        let Some(view_serial) = cache.views.get(&id).map(|e| e.serial) else { continue };
        cache.serial = cache.serial.wrapping_add(1);
        cache.keep_dimensions(records, lines, &state, view_serial, &lettering, revision, d);
    }
    cache.keep_within(SHEET_KEPT_BYTES);
}

/// Sheet `sheet` of `d`, the drawing open, as a command reads it: drawn at once ([`build`]), or for a
/// deferred drawing, what its last [`update`] allows, with what that leaves behind listed.
pub fn as_shown(s: &mut Session, d: &Drawing, sheet: u64) -> Result<SheetScene> {
    if d.updates == Updates::Automatic {
        // The cache is brought to the model as it is first, so a view that still shows the same
        // is read from it and not drawn again.
        if let (Ok(on), Ok(state)) = (views_on(s, d, sheet), s.world_state()) {
            catch_up(s, d, on.iter().map(|(id, ..)| *id), &state);
        }
        // Borrow the drawing's prepared bodies and scale-independent HLR drawings (and per-section
        // cut caches) so scale or style edits reuse them instead of re-preparing and re-projecting.
        let reuse = s.pending_moves.is_empty() && s.drawing_scenes.drawing == Some(d.id);
        let mut lent_prepared = if reuse { s.drawing_scenes.prepared.take() } else { None };
        let mut lent_sections = if reuse { std::mem::take(&mut s.drawing_scenes.section_prepared) } else { SectionCaches::default() };
        if let (Some(prepared), Ok(state)) = (lent_prepared.as_mut(), s.world_state()) {
            prepared.carry(&state);
        }
        let result = built_sheet(s, d, sheet, true, &mut lent_prepared, &mut lent_sections);
        if reuse {
            if let Some(mut prepared) = lent_prepared {
                prepared.rest();
                s.drawing_scenes.prepared = Some(prepared);
            }
            lent_sections.prune(d);
            s.drawing_scenes.section_prepared = lent_sections;
            s.drawing_scenes.keep_within(SHEET_KEPT_BYTES);
        }
        let built = result?;
        record_built(s, d, built.recorded);
        return Ok(built.scene);
    }
    extract(s, sheet)?;
    settle(s, d);
    let shown = extract(s, sheet)?;
    // A held view's dimensions, notes and balloons are out of date with it: listed after the views,
    // never read again here against its old lines. `stale_dimensions`, `stale_notes` and
    // `stale_balloons` hold those of the views up to date, each list one kind, as do the sheet's
    // `stale_sketches` and `stale_fills`.
    let of = |listed: Vec<u64>, kind: ObjectKind| listed.into_iter().map(move |id| (id, kind));
    let notes_and_balloons = of(shown.stale_notes, ObjectKind::Note).chain(of(shown.stale_balloons, ObjectKind::Balloon));
    let up_to_date = of(shown.stale_dimensions, ObjectKind::Dimension).chain(notes_and_balloons);
    let annotations = out_of_date_annotations(d, &shown.stale, up_to_date);
    let on_the_sheet = of(shown.stale_sketches, ObjectKind::Sketch).chain(of(shown.stale_fills, ObjectKind::Fill));
    let out_of_date = shown.stale.iter().map(|&view| (view, ObjectKind::View)).chain(annotations).chain(on_the_sheet).collect();
    let (scene, objects) = (Arc::unwrap_or_clone(shown.scene), shown.objects.to_vec());
    // Each view in the scene as it was last drawn, from the world state it was drawn from.
    let entries = &s.drawing_scenes.views;
    let drawn_from = |view: &ViewState| entries.get(&view.view).and_then(|entry| Some((entry.state.clone(), entry.drawn.owners.clone()?)));
    let drawn = shown.views.iter().filter(|view| view.status == Status::Drawn).filter_map(drawn_from).collect();
    let (dimensions, notes, balloons, tables) = (shown.dimensions, shown.notes, shown.balloons, shown.tables);
    Ok(SheetScene {
        scene,
        views: shown.views,
        objects,
        dimensions,
        notes,
        balloons,
        tables,
        tags: shown.tags,
        annotation_failures: shown.annotation_failures,
        centres: shown.centres,
        out_of_date,
        drawn,
        sketches: shown.sketches,
        fills: shown.fills,
    })
}

/// Draws what is waiting on the sheet last extracted, as the sheet page would: each view once, then
/// each view's dimensions once, so a script reads what the page shows.
pub(crate) fn settle(s: &mut Session, d: &Drawing) {
    for _ in 0..=d.views.len().saturating_mul(2).saturating_add(d.sketches.len()).saturating_add(d.fills.len()) {
        if !step(s) {
            break;
        }
    }
}

/// Lets the drawing open draw from the model as it is now, until that moves on: then a deferred
/// drawing holds again. [`step`] does the drawing, on whichever sheet is shown.
pub(crate) fn update(s: &mut Session) {
    s.drawing_scenes.updated = s.world_state().ok();
}

/// A number that changes each time a view of the drawing open is drawn again, or its dimensions are
/// read again: what was picked on the sheet before it changed may no longer be what it shows.
pub fn drawn_serial(s: &Session) -> u64 {
    s.drawing_scenes.serial
}

/// `d`, the drawing open, is deferred and the model has moved on from its last [`update`].
pub(crate) fn held(s: &Session, d: &Drawing) -> bool {
    s.world_state().is_ok_and(|state| s.drawing_scenes.holds(d, &state))
}

impl SectionCaches {
    pub(super) fn take(&mut self, id: u64, cut: &Cut) -> SectionPrepared {
        self.remove(id).filter(|section| section.cut == *cut).unwrap_or_else(|| SectionPrepared {
            cut: cut.clone(),
            measured: None,
            prepared: Box::default(),
            retained: (0, 0),
        })
    }

    pub(super) fn remove(&mut self, id: u64) -> Option<SectionPrepared> {
        let index = self.recent.iter().position(|(view, _)| *view == id)?;
        self.recent.remove(index).map(|(_, section)| section)
    }

    pub(super) fn keep(&mut self, id: u64, mut section: SectionPrepared) {
        let _ = self.remove(id);
        section.prepared.rest();
        let (bytes, lines) = section.prepared.retained_hlr();
        if bytes > PreparedBodies::KEPT_BYTES || lines > PreparedBodies::KEPT_LINES {
            return;
        }
        section.retained = (bytes, lines);
        self.recent.push_front((id, section));
        let (mut bytes, mut lines) = (0usize, 0usize);
        let count = self
            .recent
            .iter()
            .take(MAX_CACHED_SECTIONS)
            .take_while(|(_, section)| {
                let (next_bytes, next_lines) = section.retained;
                bytes = bytes.saturating_add(next_bytes);
                lines = lines.saturating_add(next_lines);
                bytes <= PreparedBodies::KEPT_BYTES && lines <= PreparedBodies::KEPT_LINES
            })
            .count();
        self.recent.truncate(count);
    }

    /// Each section's store, the one drawn longest ago first.
    pub(super) fn stores_oldest_first(&mut self) -> Vec<&mut PreparedBodies> {
        self.recent.iter_mut().rev().map(|(_, section)| &mut *section.prepared).collect()
    }

    /// Counts again what each section keeps, after the sheet let go of some of it.
    pub(super) fn recount(&mut self) {
        for (_, section) in &mut self.recent {
            section.retained = section.prepared.retained_hlr();
        }
    }

    pub(super) fn prune(&mut self, drawing: &Drawing) {
        self.recent.retain(|(id, _)| drawing.views.iter().any(|view| view.id == *id));
    }
}

impl SourceKey {
    /// None when there is nothing to show, or a body's geometry has no key: a view drawn from it
    /// always draws again.
    pub(super) fn of<'a>(
        shown: &std::result::Result<ShownSet, Unmeasured>,
        overlays: impl IntoIterator<Item = std::result::Result<&'a ShownSet, Unmeasured>>,
    ) -> Option<Arc<SourceKey>> {
        let keys = |set: &ShownSet| {
            let body = |one: &Shown| {
                let body = set.body(one)?;
                let threads = set.state.threads.iter().filter(|t| t.body == body.name).cloned().collect();
                Some((one.path.clone(), one.body.clone(), one.reference, body.geometry_key()?, threads))
            };
            set.bodies.iter().map(body).collect::<Option<Vec<_>>>()
        };
        let mut sets = vec![keys(shown.as_ref().ok()?)?];
        for overlay in overlays {
            sets.push(match overlay {
                Ok(set) => keys(set)?,
                Err(_) => Vec::new(),
            });
        }
        Some(Arc::new(SourceKey(sets)))
    }
}

impl Pixels {
    /// Drawn from what its picture would be drawn from now.
    pub(super) fn current(&self, now: &DrawnFrom) -> bool {
        self.from.same(now)
    }
}

impl DrawnFrom {
    /// For the pictures of the view `entry` draws, of bodies that look as `looks` says, at `dpi`
    /// ([`dpi_now`]).
    pub(super) fn of(entry: &Entry, looks: &Arc<Looks>, dpi: Option<f64>) -> DrawnFrom {
        DrawnFrom { serial: entry.serial, looks: looks.clone(), dpi }
    }

    pub(super) fn same(&self, other: &DrawnFrom) -> bool {
        self.serial == other.serial && Arc::ptr_eq(&self.looks, &other.looks) && self.dpi == other.dpi
    }
}

impl PartialEq for Looks {
    fn eq(&self, other: &Looks) -> bool {
        matches!((&self.0, &other.0), (Some(a), Some(b)) if a == b)
    }
}

impl Looks {
    /// `scene`'s, the bodies of world state `state` in its order.
    pub(super) fn of(state: &ModelState, scene: Option<&ProductScene>) -> Looks {
        let Some(scene) = scene.filter(|scene| scene.meshes.len() == state.bodies.len()) else { return Looks(None) };
        let look = |(body, mesh): (&solidcraft_doc::ModelBody, &solidcraft_render::ProductMesh)| {
            // Every field named, so a field the renderer gains stops the build here, to be decided: the
            // name never changes pixels, and the geometry key stands for the mesh.
            let solidcraft_render::ProductMesh { name: _, mesh: _, color, opacity, surface, transmission, faces } = mesh;
            Some((body.geometry_key()?, (*color, *opacity, *surface, *transmission, faces.clone())))
        };
        Looks(state.bodies.iter().zip(&scene.meshes).map(look).collect())
    }
}

impl Entry {
    /// Drawn from another world state than `state` that showed `now`.
    pub(super) fn shows_the_same(&self, state: &Arc<ModelState>, now: &SourceKey) -> bool {
        !Arc::ptr_eq(&self.state, state) && self.shows.as_deref() == Some(now)
    }
}

impl Assembled {
    /// Whether it was read from sheet `sheet` of `d`, `doc`, `state` and `lettering`, all as they are.
    pub(super) fn reads(&self, sheet: u64, d: &Arc<Drawing>, doc: &Arc<Document>, state: &Arc<ModelState>, lettering: &Lettering) -> bool {
        self.sheet == sheet
            && self.lettering == *lettering
            && Arc::ptr_eq(&self.drawing, d)
            && Arc::ptr_eq(&self.doc, doc)
            && Arc::ptr_eq(&self.state, state)
    }
}

impl Cache {
    /// Lets go of what the sheet keeps until its stores together hold at most `most` bytes: each
    /// kind in turn, quickest to make again first ([`KeptKind::ALL`]), from the section drawn longest
    /// ago to the design's own store last. Optional break-edit sources go first, oldest view first;
    /// discarding them changes no drawing, and preflight can project them again when needed.
    pub(super) fn keep_within(&mut self, most: usize) {
        let mut stores: Vec<&mut PreparedBodies> = self.section_prepared.stores_oldest_first();
        if let Some(prepared) = self.prepared.as_deref_mut() {
            stores.push(prepared);
        }
        let sources = self.views.values().map(|entry| entry.drawn.break_source_bytes()).fold(0usize, usize::saturating_add);
        let held = stores.iter().flat_map(|store| KeptKind::ALL.map(|kind| store.kept_bytes(kind))).fold(sources, usize::saturating_add);
        let mut over = held.saturating_sub(most);
        if over > 0 && sources > 0 {
            let mut views: Vec<_> = self.views.values_mut().collect();
            views.sort_by_key(|entry| entry.serial);
            for entry in views {
                if over == 0 {
                    break;
                }
                over = over.saturating_sub(entry.drawn.break_source_bytes());
                entry.drawn.unbroken = None;
            }
        }
        for kind in KeptKind::ALL {
            for store in &mut stores {
                if over == 0 {
                    break;
                }
                let before = store.kept_bytes(kind);
                store.shrink(kind, before.saturating_sub(over));
                over = over.saturating_sub(before.saturating_sub(store.kept_bytes(kind)));
            }
        }
        self.section_prepared.recount();
    }

    /// Takes back what a view's job prepared when [`finish_view`] drops its lines (cancelled, or asked
    /// from what has changed since): the next view's job carries it to its own world state
    /// ([`PreparedBodies::carry`]) instead of preparing every body again. What another view put back
    /// meanwhile stays.
    pub(super) fn take_back(&mut self, view: u64, prepared: Option<Box<PreparedBodies>>, section: Option<Box<SectionPrepared>>) {
        if self.prepared.is_none() {
            self.prepared = prepared;
        }
        if let Some(section) = section
            && !self.section_prepared.recent.iter().any(|(id, _)| *id == view)
        {
            self.section_prepared.keep(view, *section);
        }
        self.keep_within(SHEET_KEPT_BYTES);
    }

    /// What [`as_shown`] reads of the drawing open, for a copy of the session that exports it
    /// ([`Session::scratch_as_shown`]): the world state its last [`update`] took, each view's and
    /// dimension's last drawing, and the serial they were numbered to, so the copy's numbers never
    /// repeat theirs. Also the lines kept for `open` when it closed, if nothing has read it since it
    /// opened again, so the copy takes them back as the session would ([`Self::take_kept`]). Not the lines
    /// kept for other drawings, the last answer or a request in flight, which only the session's own
    /// page uses; the drawing and sheet are set by the read.
    pub(crate) fn shown_copy(&self, open: Option<u64>) -> Cache {
        let source = if self.drawing == open { Some(self) } else { open.and_then(|id| self.parked.get(&id).map(Box::as_ref)) };
        let Some(source) = source else { return Cache { kept: self.kept.copy_of(open), ..Cache::default() } };
        Cache {
            views: source.views.clone(),
            dimensions: source.dimensions.clone(),
            sketches: source.sketches.clone(),
            fills: source.fills.clone(),
            updated: source.updated.clone(),
            serial: source.serial,
            kept: self.kept.copy_of(open),
            ..Cache::default()
        }
    }

    /// Drawing `drawing`'s entries kept when it closed, back as its views' and dimensions', numbered
    /// again from the cache's serial, which started over at the close. Drawn from a world state that
    /// has gone ([`Kept::closing`]), so each view is out of date until [`keep_what_shows_the_same`]
    /// finds it shows the same, and each dimension is read again once its view is up to date (its
    /// `view_serial`, from before the close, never matches its view's new one either). A held drawing
    /// draws neither, so it shows them as they were.
    pub(super) fn take_kept(&mut self, drawing: u64) {
        self.section_prepared = SectionCaches::default();
        let Kept { views, dimensions, sketches, fills } = self.kept.take(drawing);
        for (id, mut entry) in views {
            self.serial += 1;
            entry.serial = self.serial;
            self.views.insert(id, entry);
        }
        for (id, mut entry) in dimensions {
            self.serial += 1;
            entry.serial = self.serial;
            self.dimensions.insert(id, entry);
        }
        for (id, kept) in fills {
            self.serial = self.serial.wrapping_add(1);
            self.fills.insert(id, FillEntry { source: kept.source, context: kept.context, drawn: kept.drawn, serial: self.serial });
        }
        for (id, kept) in sketches {
            self.serial = self.serial.wrapping_add(1);
            let entry = SketchEntry { source: kept.source, context: kept.context, drawn: kept.drawn, serial: self.serial };
            self.sketches.insert(id, entry);
        }
    }

    /// `d` is deferred, and `state` isn't the one its last [`update`] took.
    pub(super) fn holds(&self, d: &Drawing, state: &Arc<ModelState>) -> bool {
        d.updates == Updates::Deferred && !self.updated.as_ref().is_some_and(|updated| Arc::ptr_eq(updated, state))
    }

    /// Hands view `id` back to its job: it keeps its lines, drawn from a world state that has gone (as
    /// [`Self::take_kept`]'s are), so it is out of date until its job draws it and its records again.
    /// A change to the cache, so [`extract`] doesn't give its last answer again.
    pub(super) fn redraw(&mut self, id: u64) {
        if let Some(entry) = self.views.get_mut(&id) {
            entry.state = Arc::default();
            self.serial += 1;
        }
    }

    /// Each view of `on` with its centre and its box from there as the cache last drew it, or none: what
    /// [`neighbours`] reads.
    pub(super) fn boxes(&self, on: &[(u64, DrawnView, Vec2)]) -> Vec<(u64, Vec2, Option<Aabb2>)> {
        on.iter().map(|(id, _, centre)| (*id, *centre, self.views.get(id).and_then(|e| e.drawn.boundary))).collect()
    }

    /// Whether view `id`, drawing as `view` now, was last drawn so, from `state`.
    pub(super) fn fresh(&self, id: u64, state: &Arc<ModelState>, view: &DrawnView) -> bool {
        self.views.get(&id).is_some_and(|e| Arc::ptr_eq(&e.state, state) && e.view == *view)
    }

    /// What sheet `record` of `d`, holding the views `on` ([`views_on`]), is assembled from now.
    pub(super) fn inputs(&self, d: &Drawing, record: &Sheet, on: &[(u64, DrawnView, Vec2)]) -> Inputs {
        let serial = |id: &u64| self.views.get(id).map_or(0, |e| e.serial);
        let ids: BTreeSet<_> = on.iter().map(|(id, _, _)| *id).collect();
        let marks = d.centre_marks.iter().filter(|mark| ids.contains(&mark.view)).cloned().collect();
        let lines = d.centre_lines.iter().filter(|line| ids.contains(&line.view)).cloned().collect();
        let circles = d.centre_circles.iter().filter(|circle| ids.contains(&circle.view)).cloned().collect();
        let frames = d.feature_frames.iter().filter(|f| ids.contains(&f.view)).cloned().collect();
        let datums = d.datum_features.iter().filter(|x| ids.contains(&x.view)).cloned().collect();
        let automatic =
            d.views.iter().filter(|view| ids.contains(&view.id)).filter_map(|view| view.centre_marks.clone().map(|rule| (view.id, rule))).collect();
        let images = crate::drawing_pictures::groups(d, record.id);
        let logos = crate::drawing_pictures::logo_items(d, record.id);
        let views = on.iter().map(|(id, _, centre)| (*id, serial(id), *centre)).collect();
        let centre_foreign_views = on.iter().filter_map(|(id, _, _)| crate::drawing_view::centre_on_another_design(d, *id).then_some(*id)).collect();
        let centre_flat_views = on.iter().filter_map(|(id, _, _)| d.view(*id).and_then(crate::drawing_view::no_model_edges).map(|_| *id)).collect();
        let read = dimensions_on(d, on.iter().map(|(id, ..)| *id));
        let dimensions = read.iter().filter_map(|record| self.dimensions.get(&record.id()).map(|e| (record.id(), e.serial))).collect();
        let sketches = sketches_on(d, record.id).iter().map(|record| (record.id, self.sketches.get(&record.id).map_or(0, |e| e.serial))).collect();
        let fills = fills_on(d, record.id).iter().map(|record| (record.id, self.fills.get(&record.id).map_or(0, |e| e.serial))).collect();
        Inputs {
            sheet: record.clone(),
            projection: d.projection,
            symbol_line_group: projection_symbol_line_group(record, d.line_group),
            images,
            logos,
            views,
            dimensions,
            sketches,
            fills,
            symbols: symbols_on(d, record.id),
            marks,
            lines,
            circles,
            frames,
            datums,
            gdt_standard: d.gdt_standard_in_use(),
            centre_foreign_views,
            centre_flat_views,
            automatic,
        }
    }

    /// The views of the last scene assembled, while it is still its sheet's scene: the sheet as `d`
    /// has it, holding the same views, none drawn again since. So a view in it is on that sheet.
    pub(super) fn assembled(&self, d: &Drawing) -> Option<&[ViewState]> {
        let last = self.last.as_ref()?;
        // Only the views' ids and centres are read, so each is taken with its own choices alone.
        let on: Vec<(u64, DrawnView, Vec2)> =
            resolved_on(d, last.sheet).ok()?.into_iter().map(|(id, view, centre)| (id, DrawnView::own(view), centre)).collect();
        (self.inputs(d, sheet_of(d, last.sheet).ok()?, &on) == last.inputs).then_some(last.answer.views.as_slice())
    }

    pub(super) fn fresh_sketch(&self, id: u64, source: &Arc<SourceInputs>, context: &Arc<SketchContext>) -> bool {
        self.sketches.get(&id).is_some_and(|e| Arc::ptr_eq(&e.source, source) && Arc::ptr_eq(&e.context, context))
    }

    pub(super) fn fresh_fill(&self, id: u64, source: &Arc<SourceInputs>, context: &Arc<SketchContext>) -> bool {
        self.fills.get(&id).is_some_and(|entry| Arc::ptr_eq(&entry.source, source) && Arc::ptr_eq(&entry.context, context))
    }

    pub(super) fn sketch_inputs(&mut self, doc: &Arc<Document>, drawing: &Arc<Drawing>) -> (Arc<SourceInputs>, Arc<SketchContext>) {
        let source = match &self.source {
            Some((was, source)) if Arc::ptr_eq(was, doc) => source.clone(),
            _ => {
                let next = SourceInputs { units: doc.units.clone(), defs: doc.param_defs() };
                match &self.source {
                    Some((_, source)) if **source == next => source.clone(),
                    _ => Arc::new(next),
                }
            }
        };
        self.source = Some((doc.clone(), source.clone()));
        let context = match &self.context {
            Some((was, context)) if Arc::ptr_eq(was, drawing) || same_sketch_context(&context.drawing, drawing) => context.clone(),
            _ => Arc::new(SketchContext { drawing: drawing.clone() }),
        };
        self.context = Some((drawing.clone(), context.clone()));
        (source, context)
    }

    /// Keeps `records` as `lines` drew them, at the document's `revision`, numbered with the cache's
    /// serial.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep_dimensions(
        &mut self,
        records: Vec<Annotation>,
        lines: Vec<DrawnDimension>,
        state: &Arc<ModelState>,
        view_serial: u64,
        lettering: &Lettering,
        revision: u64,
        d: &Drawing,
    ) {
        let serial = self.serial;
        let mut keys: BTreeMap<u64, ViewCentreKey> = BTreeMap::new();
        for (record, drawn) in records.into_iter().zip(lines) {
            let centre = if uses_centre_strokes(&record) {
                keys.entry(record.view()).or_insert_with(|| ViewCentreKey::of(d, record.view())).clone()
            } else {
                ViewCentreKey::default()
            };
            let entry = DimensionEntry { state: state.clone(), record, view_serial, lettering: lettering.clone(), centre, revision, drawn, serial };
            self.dimensions.insert(entry.record.id(), entry);
        }
    }

    /// The dimensions and notes of the views `on`, by view and id, to read again: each whose view is
    /// up to date, last drawn from another record, model, drawing of its view, or lettering, or a note
    /// read at another `revision`.
    pub(super) fn stale_dimensions(
        &self,
        d: &Drawing,
        on: &[(u64, DrawnView, Vec2)],
        state: &Arc<ModelState>,
        lettering: &Lettering,
        revision: u64,
    ) -> Vec<Annotation> {
        self.dimensions_where(d, on, state, lettering, revision, |current| current.is_none())
    }

    /// The dimensions of the views `on`, by view and id, read as they are now but with text that
    /// waits for its font: [`extract`] sets it, as it has no lines to draw again.
    pub(super) fn waiting_dimensions(
        &self,
        d: &Drawing,
        on: &[(u64, DrawnView, Vec2)],
        state: &Arc<ModelState>,
        lettering: &Lettering,
        revision: u64,
    ) -> Vec<Annotation> {
        self.dimensions_where(d, on, state, lettering, revision, |current| current.is_some_and(|e| e.drawn.pending))
    }

    /// The dimensions and notes of the up-to-date views `on` that `keep` takes, given each one's entry
    /// when it was read from this record, model, drawing of its view and lettering, and a note's at this
    /// `revision`.
    pub(super) fn dimensions_where(
        &self,
        d: &Drawing,
        on: &[(u64, DrawnView, Vec2)],
        state: &Arc<ModelState>,
        lettering: &Lettering,
        revision: u64,
        keep: impl Fn(Option<&DimensionEntry>) -> bool,
    ) -> Vec<Annotation> {
        let fresh = on.iter().filter(|(id, view, _)| self.fresh(*id, state, view));
        let serials: BTreeMap<u64, u64> = fresh.filter_map(|(id, ..)| self.views.get(id).map(|e| (*id, e.serial))).collect();
        // An ordinate set laid out to keep off other views that have moved or changed since, or among a
        // paper of another size, is read again: its own sheet's (`on` may hold several sheets').
        let near = all_neighbours(d, &self.boxes(on));
        let centre_keys: BTreeMap<u64, ViewCentreKey> = serials.keys().map(|&id| (id, ViewCentreKey::of(d, id))).collect();
        let current = |record: &Annotation, serial: u64| {
            let kept_off = match record {
                Annotation::Dimension(r) if keeps_off_views(r) => near.get(&r.view).map_or(&[][..], Vec::as_slice),
                _ => &[][..],
            };
            let read_now = |e: &&DimensionEntry| {
                e.record.is(record)
                    && Arc::ptr_eq(&e.state, state)
                    && e.view_serial == serial
                    && e.lettering == *lettering
                    && e.drawn.neighbours == kept_off
                    && (!uses_centre_strokes(record) || centre_keys.get(&record.view()).is_some_and(|k| e.centre == *k))
            };
            self.dimensions.get(&record.id()).filter(read_now).filter(|e| !record.reads_document() || e.revision == revision)
        };
        let mut found = dimensions_on(d, serials.keys().copied());
        found.retain(|record| serials.get(&record.view()).is_some_and(|serial| keep(current(record, *serial))));
        found
    }
}

/// Drawings with real, still-open Sheet tiles retain their live scenes and request tokens.
/// Legacy inline drawing sessions retain only their current cache, as before.
pub(super) fn live_scene_drawings(s: &Session) -> BTreeSet<u64> {
    s.view_context
        .descriptors()
        .iter()
        .take(solidcraft_views::MAX_VIEWS)
        .filter_map(|view| {
            if view.kind != solidcraft_views::ViewKind::Sheet {
                return None;
            }
            let subject = view.subject.as_deref()?;
            if let Some((drawing, sheet)) = subject.split_once('/') {
                let (drawing, sheet) = (ids::decode(drawing)?, ids::decode(sheet)?);
                return s.doc.drawing(drawing)?.sheets.iter().any(|record| record.id == sheet).then_some(drawing);
            }
            let sheet = ids::decode(subject)?;
            let mut owners = s.doc.drawings.iter().filter(|drawing| drawing.sheets.iter().any(|record| record.id == sheet));
            let drawing = owners.next()?;
            owners.next().is_none().then_some(drawing.id)
        })
        .collect()
}

/// Release a closed tile's world states and in-flight work, keeping the existing bounded
/// last-line/picture fallback used when a drawing is reopened.
pub(super) fn keep_closed_cache(kept: &mut KeptLines, drawing: u64, cache: Cache) {
    let Cache { views, dimensions, sketches, fills, .. } = cache;
    let sketches = sketches.into_iter().map(|(id, entry)| (id, KeptSketch { source: entry.source, context: entry.context, drawn: entry.drawn }));
    let fills = fills.into_iter().map(|(id, entry)| (id, KeptFill { source: entry.source, context: entry.context, drawn: entry.drawn }));
    kept.keep(drawing, Kept { sketches: sketches.collect(), fills: fills.collect(), ..Kept::closing(views, dimensions) });
}

/// authored data and the focused command receiver are untouched.
pub(crate) fn forget_closed(s: &mut Session) {
    let live = live_scene_drawings(s);
    let mut current = std::mem::take(&mut s.drawing_scenes);
    let mut parked = std::mem::take(&mut current.parked);
    let mut kept = std::mem::take(&mut current.kept);
    let retired: Vec<_> = parked.keys().copied().filter(|id| !live.contains(id) || s.doc.drawing(*id).is_none()).collect();
    for drawing in retired {
        if let Some(cache) = parked.remove(&drawing)
            && s.doc.drawing(drawing).is_some()
        {
            keep_closed_cache(&mut kept, drawing, *cache);
        }
    }
    let switches = current.drawing.is_some_and(|drawing| s.open_drawing != Some(drawing) || s.doc.drawing(drawing).is_none())
        || (current.drawing.is_none() && s.open_drawing.is_some_and(|drawing| parked.contains_key(&drawing)));
    if switches {
        if let Some(drawing) = current.drawing
            && s.doc.drawing(drawing).is_some()
        {
            if live.contains(&drawing) {
                parked.insert(drawing, Box::new(current));
            } else {
                keep_closed_cache(&mut kept, drawing, current);
            }
        }
        current = s.open_drawing.and_then(|drawing| parked.remove(&drawing)).map(|cache| *cache).unwrap_or_default();
    }
    kept.retain(|drawing| s.doc.drawings.iter().any(|record| record.id == drawing));
    current.parked = parked;
    current.kept = kept;
    s.drawing_scenes = current;
}
