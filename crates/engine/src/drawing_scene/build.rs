//! Building a sheet's scene: each kind's drawn group (views, dimensions, notes, balloons, labels,
//! marks, tables, the title block) and their assembly in paint order. Part of the sheet scene
//! ([`super`]), split out by job (#34584).

use super::*;

/// Sheet `sheet` of `drawing`, one of `s`'s design's drawings, drawn at once: its border, then each
/// of its views by id. A view with nothing to measure, or one that can't be drawn, is left out and
/// says why; the sheet is refused only when it can't be drawn at all. This writes nothing to the
/// provider cache: [`as_shown`] records an automatic drawing's views ([`record_built`]).
pub fn build(s: &Session, drawing: &Drawing, sheet: u64) -> Result<SheetScene> {
    let mut prepared = None;
    let mut sections = SectionCaches::default();
    Ok(built_sheet(s, drawing, sheet, false, &mut prepared, &mut sections)?.scene)
}

/// [`build`]'s sheet. With `kept`, a view the provider cache holds as it draws now, from the model
/// as it is, is taken as it was last drawn instead of being drawn again: a command that reads a
/// sheet the window has drawn projects nothing (#25781). The lines are the ones drawing it again
/// would give, as a view's job draws as [`build`] does. A view whose reason was replaced since it
/// was drawn is drawn again, so the read says all that drawing it says.
pub(super) fn built_sheet(
    s: &Session,
    drawing: &Drawing,
    sheet: u64,
    kept: bool,
    lent_prepared: &mut Option<Box<PreparedBodies>>,
    lent_sections: &mut SectionCaches,
) -> Result<BuiltSheet> {
    let record = sheet_of(drawing, sheet)?;
    let on = views_on(s, drawing, sheet)?;
    // The views kept are of the design as it places its parts, with no move pending.
    let cache = Some(&s.drawing_scenes).filter(|cache| kept && s.pending_moves.is_empty() && cache.drawing == Some(drawing.id));
    let standing = cache.and_then(|_| s.world_state().ok());
    let last_drawn = |id: u64, view: &DrawnView, choice: &Choice| {
        let (cache, state) = (cache?, standing.as_ref()?);
        let entry = cache.views.get(&id).filter(|entry| !entry.retold)?;
        (choice.is_placed() && cache.fresh(id, state, view)).then(|| (entry.drawn.clone(), entry.shows.clone()))
    };
    // Where the design places its parts, as the provider draws them.
    let from_copy = !s.pending_moves.is_empty();
    let copy = from_copy.then(|| designed(s));
    let s = copy.as_ref().unwrap_or(s);
    // Worked out once for the sheet for each state of the assembly its views draw (#13048): every
    // view of that state draws from the same one, and lends the next the bodies it prepared for exact
    // lines (#13218). Each view's lines are placed as they are drawn, so at most one view's are held
    // beside the scene. For placed views, borrow and return the drawing's `PreparedBodies` so a
    // later scale or style edit reuses prepared bodies and scale-independent HLR drawings.
    let mut sessions = ViewSessions::new(s);
    let mut shown: BTreeMap<Choice, std::result::Result<ShownSet, Unmeasured>> = BTreeMap::new();
    let mut other_prepared: BTreeMap<Choice, PreparedBodies> = BTreeMap::new();
    // What each view drew its lines from, kept as it is drawn (the lines themselves aren't): the
    // state of the assembly it draws, and its bodies.
    let mut owners = Vec::new();
    let mut drawn = Vec::with_capacity(on.len());
    for (id, view, centre) in &on {
        let choice = sessions.choice(view);
        let own = shown.entry(choice.clone()).or_insert_with(|| sessions.drawing(&choice).and_then(|(from, _)| crate::drawing_view::shown(from)));
        let (lines, shows) = match last_drawn(*id, view, &choice) {
            Some(kept) => kept,
            None => {
                let overlays = match &*own {
                    Ok(set) => crate::drawing_view::overlays(&mut sessions, view, &set.of_view(view)),
                    Err(_) => Vec::new(),
                };
                // Every session is made now, so the view's and its overlays' are held together.
                let overlays = with_sessions(&sessions, overlays);
                let shows = SourceKey::of(own, overlays.iter().map(|overlay| overlay.as_ref().map(|(_, set)| set).map_err(|why| *why)));
                let lines = match sessions.made(&choice) {
                    Some(Ok((from, failing))) => {
                        #[cfg(test)]
                        built_views::count();
                        let use_placed = choice.is_placed() && !from_copy;
                        if use_placed {
                            if let Some(cut) = &view.cut {
                                let mut scratch = PreparedBodies::default();
                                if kept {
                                    let mut section = lent_sections.take(*id, cut);
                                    let drawn = draw(from, failing, own, &overlays, &mut scratch, Some(&mut section), *id, view);
                                    lent_sections.keep(*id, section);
                                    drawn
                                } else {
                                    draw(from, failing, own, &overlays, &mut scratch, None, *id, view)
                                }
                            } else {
                                let placed_prepared = lent_prepared.get_or_insert_with(Box::default);
                                draw(from, failing, own, &overlays, placed_prepared.as_mut(), None, *id, view)
                            }
                        } else {
                            draw(from, failing, own, &overlays, other_prepared.entry(choice.clone()).or_default(), None, *id, view)
                        }
                    }
                    _ => draw(s, &[], own, &[], &mut PreparedBodies::default(), None, *id, view),
                };
                (lines, shows)
            }
        };
        owners.extend(lines.owners.clone().map(|of| (*id, choice, of)));
        drawn.push((*id, *centre, lines, shows));
    }
    let lettering = Lettering::of(s, drawing);
    let (text, _) = block_text(record, &lettering, &cell_texts(s, drawing, sheet), true)?;
    let (texts, _) = sheet_texts(s, drawing, sheet, &lettering, true);
    let (labels, _) = view_labels(drawing, drawing.views.iter().map(|v| &**v).filter(|v| labels_on(drawing, v, sheet)), &lettering, true);
    let tables = sheet_tables(s, drawing, record, &lettering, true);
    let (images, logos) = (crate::drawing_pictures::groups(drawing, sheet), crate::drawing_pictures::logo_items(drawing, sheet));
    let mut assembly = assemble(
        record,
        drawing.projection,
        projection_symbol_line_group(record, drawing.line_group),
        &text,
        &images,
        &logos,
        drawn.iter().map(|(id, centre, lines, _)| (*id, *centre, lines)),
    )?;
    // After the views, as they need the views' frames: one read for the sheet's dimensions, each on
    // the session its view drew from.
    let frames: BTreeMap<u64, ViewFrame> = assembly.placed.iter().map(|(view, (frame, _))| (*view, *frame)).collect();
    let wanted = dimensions_on(drawing, on.iter().map(|(id, ..)| *id));
    let group = |view: u64| on.binary_search_by_key(&view, |(id, ..)| *id).ok().and_then(|at| on.get(at)).map(|(_, v, _)| v.line_group.value);
    let boxes: Vec<_> = drawn.iter().map(|(id, centre, lines, _)| (*id, *centre, lines.boundary)).collect();
    let near = all_neighbours(drawing, &boxes);
    // Construct centre annotations in view-local paper coordinates before dimensions, so linear
    // dimensions anchored to a hole or circle centre can start their extension lines past the end
    // of the centre mark or centreline. GD&T frames still follow dimensions (`datum_lines`).
    let mark_frames: BTreeMap<u64, (ViewFrame, Vec2)> = assembly.placed.iter().map(|(id, (frame, _))| (*id, (*frame, Vec2::ZERO))).collect();
    let centre_marks = marks::centre_groups(s, drawing, &mark_frames, shown.get(&Choice::default()));
    let mut strokes_by_view: BTreeMap<u64, Vec<(Vec2, Vec2)>> = BTreeMap::new();
    for mark in &centre_marks {
        let s = marks::centre_strokes(std::slice::from_ref(mark));
        if !s.is_empty() {
            strokes_by_view.entry(mark.view).or_default().extend(s);
        }
    }
    let shape = |view: u64| {
        let neighbours = near.get(&view).map_or(&[][..], Vec::as_slice);
        let centre_strokes = strokes_by_view.get(&view).map_or(&[][..], Vec::as_slice);
        drawn.iter().find(|(id, ..)| *id == view).map_or_else(ViewShape::default, |(_, _, lines, _)| lines.shape(neighbours, centre_strokes))
    };
    let dimensions = draw_dimensions(s, Some(&mut sessions), drawing, &wanted, |view| Some((*frames.get(&view)?, group(view)?)), shape, true);
    assembly.add_dimensions(dimensions.iter());
    let datum_lines = dimension_lines(dimensions.iter());
    // Kept for recording through a view the sheet placed only: another's were read without a frame.
    let mut read: BTreeMap<u64, (Vec<Annotation>, Vec<DrawnDimension>)> = BTreeMap::new();
    for (record, lines) in wanted.into_iter().zip(dimensions).filter(|(record, _)| frames.contains_key(&record.view())) {
        let slot = read.entry(record.view()).or_default();
        slot.0.push(record);
        slot.1.push(lines);
    }
    let mut marks = gdt::groups(s, drawing, &mark_frames, &datum_lines);
    marks.extend(centre_marks);
    for state in &assembly.states {
        if !assembly.placed.contains_key(&state.view) {
            marks.extend(marks::unframed(drawing, state.view, &state.status));
        }
    }
    marks.sort_by_key(|mark| (matches!(mark.kind, ObjectKind::CentreLine), mark.object));
    let local_marks = marks.clone();
    for mark in &mut marks {
        if let (Some(group), Some((_, centre))) = (&mark.group, assembly.placed.get(&mark.view)) {
            mark.group = Some(moved(group, *centre));
        }
    }
    assembly.add_centre_annotations(marks);
    assembly.add_labels(&labels);
    // Tables paint in their own band, under the sheet's own notes, so a note placed on one stays readable.
    let tables = assembly.add_tables(&tables);
    assembly.add_sheet_texts(&texts);
    let records = sketches_on(drawing, sheet);
    let sketched = records.iter().map(|record| (record.id, draw_sketch(s, drawing, record)));
    let fills = fills_on(drawing, sheet);
    let mut regions = BTreeMap::new();
    for record in &fills {
        regions.entry(record.sketch).or_insert_with(|| drawing.resolve_sheet_fill_regions(&s.doc, record.sketch).map_err(|e| e.to_string()));
    }
    let filled = fills.iter().map(|record| (record.id, draw_fill(drawing, record, regions.get(&record.sketch))));
    assembly.add_fills(filled);
    assembly.add_sketches(sketched, |view| view_turn(drawing, view));
    assembly.add_symbols(&symbols_on(drawing, sheet), &texts);
    let fills = std::mem::take(&mut assembly.fills);
    let sketches = std::mem::take(&mut assembly.sketches);
    let tags = std::mem::take(&mut assembly.tags);
    let annotation_failures = std::mem::take(&mut assembly.annotation_failures);
    let centres = std::mem::take(&mut assembly.centres);
    let (scene, views, objects, dimensions, notes, balloons) = assembly.finish()?;
    // Drawn at once, so nothing is as it last was.
    let out_of_date = Vec::new();
    // Each drawn view's bodies with the world state of the session it drew from: a view that draws its
    // parts apart has its copy's, as the sheet shows them.
    let state_of = |choice: &Choice| Some(shown.get(choice)?.as_ref().ok()?.state.clone());
    let owned = owners.into_iter().filter(|(id, ..)| in_scene(&views, *id)).filter_map(|(_, choice, of)| Some((state_of(&choice)?, of))).collect();
    // Only a view that drew and fit the scene is as it says: one the sheet left out is not current.
    let recorded = if from_copy {
        Vec::new()
    } else {
        let drawn_ids: BTreeSet<u64> = views.iter().filter(|view| view.status == Status::Drawn).map(|view| view.view).collect();
        let resolved: BTreeMap<u64, DrawnView> = on.iter().map(|(id, view, _)| (*id, view.clone())).collect();
        drawn
            .into_iter()
            .filter(|(id, ..)| drawn_ids.contains(id))
            .filter_map(|(id, _, lines, shows)| {
                let (records, dims) = read.remove(&id).unwrap_or_default();
                let marks = local_marks.iter().filter(|mark| mark.view == id).cloned().collect();
                Some(RecordedView { id, view: resolved.get(&id)?.clone(), drawn: lines, shows, marks, records, lines: dims })
            })
            .collect()
    };
    let scene = SheetScene {
        scene,
        views,
        objects,
        dimensions,
        notes,
        balloons,
        tables,
        tags,
        annotation_failures,
        centres,
        out_of_date,
        drawn: owned,
        sketches,
        fills,
    };
    Ok(BuiltSheet { scene, recorded })
}

/// Solve a read-only copy, then convert exact authored geometry: a sheet's sketch in physical paper
/// mm, a view's in its view's plane, with its view's line width.
pub(super) fn draw_sketch(s: &Session, drawing: &Drawing, record: &SheetSketch) -> DrawnSketch {
    let id = record.id;
    let sheet = drawing.sketch_sheet(record);
    let view = record.owner.view();
    let paper = drawing.sheets.iter().find(|on| Some(on.id) == sheet);
    let line_group = view
        .and_then(|view| drawing.resolve_view(view).ok().map(|resolved| resolved.line_group.value))
        .or_else(|| paper.and_then(|on| on.line_group))
        .unwrap_or(drawing.line_group);
    let result = drawing.solve_sheet_sketch(&s.doc, id).map_err(|e| bad(CMD, e.to_string())).and_then(|solved| {
        sketch::styled_group(&solved, LineKind::Visible.width_mm(line_group), line_group, paper.is_some_and(|on| is_iso_a_sheet(on)))
    });
    match result {
        Ok(group) => DrawnSketch { group: Some(group), status: SketchStatus::Drawn, view },
        Err(e) => DrawnSketch {
            view,
            group: None,
            status: SketchStatus::Failed(format!(
                "drawing {} sheet {} sketch {}: {}",
                ids::encode(drawing.id),
                sheet.map(ids::encode).unwrap_or_default(),
                ids::encode(id),
                reason(e)
            )),
        },
    }
}

pub(super) fn draw_fill(drawing: &Drawing, record: &SketchFill, regions: Option<&FillRegions>) -> DrawnFill {
    let result = regions
        .ok_or_else(|| "fill region result is absent".to_string())
        .and_then(|regions| regions.as_ref().map_err(Clone::clone))
        .and_then(|regions| regions.iter().find(|region| region.id == record.id).ok_or_else(|| "selected fill result is absent".to_string()))
        .and_then(|resolved| fill::paper_group(drawing, resolved).map(|group| (group, &resolved.status)).map_err(reason));
    match result {
        Ok((group, status)) => DrawnFill {
            sketch: record.sketch,
            group: Some(group),
            status: match status {
                FillRegionStatus::Current => FillStatus::Drawn,
                FillRegionStatus::LostBoundary(why) => FillStatus::LostBoundary(why.clone()),
            },
        },
        Err(why) => DrawnFill {
            sketch: record.sketch,
            group: None,
            status: FillStatus::Failed(format!(
                "drawing {} sketch {} fill {}: {why}",
                ids::encode(drawing.id),
                ids::encode(record.sketch),
                ids::encode(record.id)
            )),
        },
    }
}

impl Drawn {
    /// The optional original strokes kept for another break edit: capacity times element size,
    /// as the prepared stores count their buffers. `cut_to_breaks` admits solid strokes only.
    pub(super) fn break_source_bytes(&self) -> usize {
        fn buffer<T>(items: &Vec<T>) -> usize {
            items.capacity().saturating_mul(std::mem::size_of::<T>())
        }
        self.unbroken.as_ref().map_or(0, |group| {
            group
                .items
                .iter()
                .map(|item| match item {
                    Item::Stroke { path, .. } => buffer(path),
                    _ => 0,
                })
                .fold(buffer(&group.items), usize::saturating_add)
                .saturating_add(std::mem::size_of::<Group>())
        })
    }

    /// What it draws, for its dimensions to keep clear of: its box and its lines, centred on the view,
    /// with the other views' boxes on its sheet, `neighbours` ([`neighbours`]).
    pub(super) fn shape<'a>(&'a self, neighbours: &'a [Aabb2], centre_strokes: &'a [(Vec2, Vec2)]) -> ViewShape<'a> {
        ViewShape { boundary: self.boundary, lines: self.group.as_deref(), neighbours, centre_strokes }
    }
}

/// The dimension lines of each of `drawn` that is a dimension, by its id, as laid out in its view's
/// paper millimetres: a datum feature on one puts its triangle on them ([`gdt::DimensionLines`]).
pub(super) fn dimension_lines<'a>(drawn: impl Iterator<Item = &'a DrawnDimension>) -> gdt::DimensionLines {
    use crate::drawing_dimension_paper::LineRole;
    drawn
        .filter(|one| one.kind == ObjectKind::Dimension)
        .map(|one| (one.dimension, one.layout.lines.iter().filter(|(role, _)| *role == LineRole::Dimension).map(|(_, line)| line.clone()).collect()))
        .collect()
}

impl Annotation {
    pub(super) fn id(&self) -> u64 {
        match self {
            Annotation::Dimension(record) => record.id,
            Annotation::Note(note, _) => note.id,
            Annotation::Balloon(balloon) => balloon.id,
        }
    }

    pub(super) fn view(&self) -> u64 {
        match self {
            Annotation::Dimension(record) => record.view,
            Annotation::Note(_, view) => *view,
            Annotation::Balloon(balloon) => balloon.view,
        }
    }

    /// The same record as `other`, not only an equal one.
    pub(super) fn is(&self, other: &Annotation) -> bool {
        match (self, other) {
            (Annotation::Dimension(a), Annotation::Dimension(b)) => Arc::ptr_eq(a, b),
            (Annotation::Note(a, _), Annotation::Note(b, _)) => Arc::ptr_eq(a, b),
            (Annotation::Balloon(a), Annotation::Balloon(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub(super) fn kind(&self) -> ObjectKind {
        match self {
            Annotation::Dimension(_) => ObjectKind::Dimension,
            Annotation::Note(..) => ObjectKind::Note,
            Annotation::Balloon(_) => ObjectKind::Balloon,
        }
    }

    /// Whether what it shows reads the document as well as the model, so it is read again after any
    /// change to it: a note's text with a field reads the drawing's and the design's fields, a hardware callout's its
    /// drawing's unit and language, and a
    /// balloon's number its parts list and the design's parts.
    pub(super) fn reads_document(&self) -> bool {
        match self {
            Annotation::Dimension(_) => false,
            Annotation::Note(note, _) => note.hardware.is_some() || note.content.0.iter().any(|part| matches!(part, Part::Field { .. })),
            Annotation::Balloon(_) => true,
        }
    }
}

impl Lettering {
    pub(super) fn of(s: &Session, d: &Drawing) -> Lettering {
        let units = s.doc.drawing_units(d);
        Lettering {
            units: units.to_string(),
            length_format: d.length_format,
            number: d.dimension_number_format(units),
            language: d.language.clone(),
            font: d.font.clone(),
            text_direction: crate::drawing_dimension_paper::TextDirection::of(d),
            text_height: d.text_height,
            ends: d.sheets.iter().map(|sheet| sheet.terminator).collect(),
        }
    }
}

/// What the sheet says beside view `view` drawn from `s` ([`ViewState::why`]): its state
/// ([`crate::drawing_view::state_reason`], with its row's `failing` features), what a section draws
/// `uncut`, and each overlay it leaves out, with why: `left_out` holds each overlay's, in order, or
/// none for one it draws. A drawn view and a kept one ([`keep_what_shows_the_same`]) say it alike.
pub(super) fn view_reason(
    s: &Session,
    view: &ResolvedView,
    failing: &[String],
    uncut: Option<String>,
    left_out: impl IntoIterator<Item = Option<Unmeasured>>,
) -> Option<String> {
    let left_out = left_out.into_iter().enumerate().filter_map(|(at, why)| why.map(|why| format!("its overlay {}: {why}", at + 1)));
    let said: Vec<String> = crate::drawing_view::state_reason(s, view, failing).into_iter().chain(uncut).chain(left_out).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// `overlays` with the session each draws from, from `sessions`, which made them.
pub(super) fn with_sessions<'a>(sessions: &'a ViewSessions, overlays: Vec<(Choice, std::result::Result<ShownSet, Unmeasured>)>) -> Vec<Overlay<'a>> {
    let one = |(choice, set): (Choice, std::result::Result<ShownSet, Unmeasured>)| {
        let (from, _) = sessions.made(&choice).ok_or(Unmeasured::NotPosed)??;
        Ok((from, set?))
    };
    overlays.into_iter().map(one).collect()
}

/// View `id`, drawing as `view` does, of the bodies `shown` holds, from `s`, where its configuration
/// row fails to build `failing` features the design builds: its lines, the hidden ones too
/// when its style draws them, sampled at
/// [`CHORD_MM`] on paper, or coarser past 100:1, where that would ask the mesh for chords finer than
/// [`MIN_MODEL_CHORD_MM`]; centred on the view ([`assemble`] moves them to its centre). Then each of
/// its `overlays`' visible lines through the same frame, as phantom lines over its own
/// ([`crate::drawing_view::phantom_items`]); its boundary holds them. Lines past
/// the paper scene's [`MAX_RECORDS`] are refused here, so no view holds more than a scene takes.
/// The bodies its exact lines need come from `prepared`, as the sheet's other views left them.
pub(super) fn draw(
    s: &Session,
    failing: &[String],
    shown: &std::result::Result<ShownSet, Unmeasured>,
    overlays: &[Overlay],
    prepared: &mut PreparedBodies,
    section_prepared: Option<&mut SectionPrepared>,
    id: u64,
    view: &DrawnView,
) -> Drawn {
    if let Some(of) = &view.flat {
        return draw_flat(s, id, view, of);
    }
    // What the view chooses to show ([`crate::drawing_view::measured`]), and its reference parts' reach.
    let drawn_overlays = || overlays.iter().filter_map(|overlay| overlay.as_ref().ok());
    let (section_hlr, section_measured) = match section_prepared {
        Some(section) => (Some(section.prepared.as_mut()), Some(&mut section.measured)),
        None => (None, None),
    };
    let measured = crate::drawing_view::measured_with_section(shown, view, section_measured).map(|(set, extents)| {
        let turned = view.drawn();
        let around = crate::drawing_view::shows(&set, &turned, &extents, view.reference_shown_percent);
        let around = crate::drawing_view::reach(around, drawn_overlays().map(|(_, set)| set), &turned);
        (set, extents, around)
    });
    let placing = measured.as_ref().map(|(_, extents, around)| (*extents, *around)).map_err(|why| *why);
    // Keep the original bounds for picking if a saved break no longer fits the rebuilt model.
    // A successful cut replaces this boundary with the shortened one below.
    let placement = crate::drawing_view::unbroken_placement(view, placing, Vec2::ZERO, CMD);
    let boundary = placement.as_ref().ok().map(|(placed, _)| placed.boundary);
    // A section view also says which of its parts it draws uncut, and a view which overlays it leaves out.
    let uncut = measured.as_ref().ok().and_then(|(set, ..)| set.uncut.clone());
    // An offset section also says when it closed a step of its line.
    let uncut = match (measured.as_ref().ok().and_then(|(set, ..)| set.closed.clone()), uncut) {
        (Some(closed), Some(uncut)) => Some(format!("{closed}; {uncut}")),
        (closed, uncut) => closed.or(uncut),
    };
    let why = view_reason(s, view, failing, uncut, overlays.iter().map(|overlay| overlay.as_ref().err().copied()));
    let none = |status| Drawn {
        group: None,
        status,
        stats: None,
        boundary,
        plane_box: None,
        unbroken: None,
        frame: None,
        owners: None,
        why: why.clone(),
        hatches: Vec::new(),
        chord_mm: None,
        fonts: Vec::new(),
    };
    let styles = Styles::from(&view.view);
    let lines_only = |style: VisualStyle| matches!(style, VisualStyle::Visible | VisualStyle::VisibleHidden);
    if view.breaks.is_some() && !(lines_only(styles.display) && lines_only(styles.reference)) {
        return none(Status::Failed("not supported yet: broken views draw lines only, not shading".into()));
    }
    if let Some(why) = crate::drawing_view::not_cut_yet(view).or_else(|| crate::drawing_view::not_drawable_apart(view)) {
        return none(Status::Failed(why.into()));
    }
    // Its reference parts draw too, around what the extents measure.
    let (set, _, around) = match measured {
        Ok(measured) => measured,
        Err(why) => return none(Status::Placeholder(why)),
    };
    // A section's cut bodies are its own: the sheet's other views keep sharing theirs. When a
    // per-view section cache is lent, carry it onto this cut state so unchanged cut bodies keep
    // their prepared HLR definitions and scale-independent projections across scale/style edits.
    let mut own = PreparedBodies::default();
    let prepared = if view.cut.is_some() {
        let target = section_hlr.unwrap_or(&mut own);
        target.carry(&set.state);
        target
    } else {
        prepared
    };
    let tangent_edges = view.tangent_edges.value == TangentEdges::Show;
    // The margin keeps the mesh's chord at or above its floor once divided back by the factor.
    let chord_mm = CHORD_MM.max(MIN_MODEL_CHORD_MM * view.scale.value.factor() * (1.0 + 1e-9));
    let reference_hides_model = view.reference_hides_model.value;
    let (hidden, reference_hidden) = (view.visual_style.value.draws_hidden(), view.reference_style.value.draws_hidden());
    let request = LineRequest { shows: around, hidden, reference_hidden, reference_hides_model, tangent_edges, chord_mm };
    let frame = match placement {
        Ok((_, frame)) => frame,
        Err(e) => return none(Status::Failed(reason(e))),
    };
    // An overlay's lines are its visible ones, each from the session its position draws from.
    let phantom = LineRequest { hidden: false, reference_hidden: false, ..request };
    let overlaid = |(from, set): &(&Session, ShownSet)| -> Result<Vec<Item>> {
        let lines = crate::drawing_view::lines(from, set, &frame, &phantom, &mut PreparedBodies::default(), CMD)?;
        Ok(crate::drawing_view::phantom_items(&lines, view.line_group.value))
    };
    // A detail view shows only its region: its boundary is the region's.
    let around = view.detail.map_or(around, |region| region.shape().bounds());
    let lines = frame.boundary(&around).map_err(|e| bad(CMD, e.to_string())).and_then(|rect| {
        let mut lines = crate::drawing_view::lines(s, &set, &frame, &request, prepared, CMD)?;
        styles.leave_shaded_to_pictures(&mut lines);
        let phantom = drawn_overlays().filter(|(_, set)| !set.bodies.is_empty()).map(overlaid).collect::<Result<Vec<_>>>()?;
        let hatched = match &view.cut {
            Some(cut) => crate::drawing_view::hatches(&set, cut, &frame, view.line_group.value),
            None => crate::drawing_view::Hatching::default(),
        };
        let outlines = if styles.display == VisualStyle::Shaded {
            Vec::new()
        } else {
            wall_outlines(s, &set, &frame, &request, &hatched.wall_edges, view.line_group.value)?
        };
        Ok((lines, rect, hatched, phantom, outlines))
    });
    match lines {
        Ok((lines, rect, hatched, phantom, outlines)) => {
            let (mut group, mut drew) = paper_lines(&lines, id, view.line_group.value);
            // These edges bound the hatched material but have no surviving model edge to pick.
            drew.extend(std::iter::repeat_n(None, outlines.len()));
            group.items.extend(outlines);
            // The overlays' strokes go over the view's own, and name no body to pick.
            for item in phantom.into_iter().flatten() {
                group.items.push(item);
                drew.push(None);
            }
            // A detail view's lines are cut to its window, each line on its own, so each part keeps
            // the line's owner. Its pictures carry the window, and each writer cuts their pixels.
            let window = view.detail.map(|region| crate::drawing_view::detail_window(&region, &frame));
            let (mut group, mut drew) = match &window {
                Some(window) => match cut_to_window(&group, &drew, window) {
                    Ok(cut) => cut,
                    Err(e) => return none(Status::Failed(e)),
                },
                None => (group, drew),
            };
            // With its border, it draws its window's outline round itself, thin, as its parent draws it.
            if let Some(window) = window.filter(|_| view.border) {
                let width_mm = LineKind::Thin.width_mm(view.line_group.value);
                group.items.push(Item::Stroke { path: window.path(), closed: true, width_mm, pattern: None });
                drew.push(None);
            }
            let mut unbroken = None;
            let (mut group, drew, boundary) = if let Some(definition) = &view.breaks {
                let map = match definition.map(view.scale.value) {
                    Ok(map) => map,
                    Err(e) => return none(Status::Failed(e.to_string())),
                };
                let (shortened, drew) = match cut_to_breaks(&group, &drew, &frame, &map, view.line_group.value, request.chord_mm) {
                    Ok(cut) => cut,
                    Err(why) => return none(Status::Failed(why)),
                };
                let boundary = match solidcraft_feature_drawing::view_break::boundary(&frame, &map, rect) {
                    Ok(boundary) => Some(boundary),
                    Err(e) => return none(Status::Failed(e.to_string())),
                };
                unbroken = Some(Arc::new(group));
                (shortened, drew, boundary)
            } else {
                (group, drew, boundary)
            };
            // The pictures, then the hatching, go under the strokes, so the owners start with one empty
            // entry for each.
            let mut under = picture_items(id, &view_parts(&set, styles), rect, window.map(detail_window::to_clip));
            let drawn_hatch = match hatch_items(&hatched.bodies, view.line_group.value, window.as_ref()) {
                Ok((items, counts)) => {
                    under.extend(items);
                    counts
                }
                Err(why) => return none(Status::Failed(why)),
            };
            let owner = |at: usize| lines.lines.get(at).map(|line| (line.shown, line.source));
            let items = std::iter::repeat_n(None, under.len()).chain(drew.into_iter().map(|at| at.and_then(owner))).collect();
            group.items.splice(0..0, under);
            // A body the hatcher refused is drawn unhatched, and the view says so.
            let refused = hatched.refused.iter().map(|(at, why)| {
                let name = set.bodies.get(*at).map_or("a body", |b| b.body.as_str());
                format!("{name} isn't hatched: {why}")
            });
            // A body hatched in doubt, too.
            let doubted = hatched.doubted.iter().map(|(at, why)| {
                let name = set.bodies.get(*at).map_or("a body", |b| b.body.as_str());
                format!("{name}: {why}")
            });
            let says = why.clone().into_iter().chain(refused).chain(doubted).reduce(|a, b| format!("{a}; {b}"));
            let hatches = hatched
                .bodies
                .iter()
                .zip(drawn_hatch)
                .map(|(h, strokes)| HatchState {
                    body: set.bodies.get(h.shown).map(|b| b.body.clone()).unwrap_or_default(),
                    angle: h.angle,
                    spacing_mm: h.spacing_mm,
                    filled: h.filled,
                    strokes,
                })
                .collect();
            if group.records() > MAX_RECORDS {
                group = simplify_view_group(&group, request.chord_mm);
            }
            if group.records() > MAX_RECORDS {
                return none(Status::Failed(format!("its lines are more than a paper scene's {MAX_RECORDS} records: choose a smaller scale")));
            }
            let owners = Some(Arc::new(Owners { bodies: set.into_owned().bodies, items }));
            Drawn {
                group: Some(Arc::new(group)),
                status: Status::Drawn,
                stats: Some(lines.stats),
                boundary,
                plane_box: Some(around),
                unbroken,
                frame: Some(frame),
                owners,
                why: says,
                hatches,
                chord_mm: Some(request.chord_mm),
                fonts: Vec::new(),
            }
        }
        Err(e) => none(Status::Failed(reason(e))),
    }
}

/// Simplifies contiguous `Seg2::Line` runs inside a view group's strokes to within `chord_mm`
/// on paper using iterative Ramer-Douglas-Peucker, preserving exact endpoints, non-line segments,
/// closed loops, and item indices (so `Owners` stays aligned).
pub(super) fn simplify_view_group(group: &Group, chord_mm: f64) -> Group {
    if !(chord_mm.is_finite() && chord_mm > 0.0) {
        return group.clone();
    }
    let items = group
        .items
        .iter()
        .map(|item| match item {
            Item::Stroke { path, closed, width_mm, pattern } => {
                Item::Stroke { path: simplify_stroke_path(path, chord_mm), closed: *closed, width_mm: *width_mm, pattern: pattern.clone() }
            }
            other => other.clone(),
        })
        .collect();
    Group { object: group.object, kind: group.kind, items }
}

/// Simplifies each maximal contiguous run of connected `Seg2::Line` segments in `path` within
/// `tol` mm, leaving all other segment kinds untouched.
pub(super) fn simplify_stroke_path(path: &[Seg2], tol: f64) -> Vec<Seg2> {
    if path.len() < 2 {
        return path.to_vec();
    }
    let mut out = Vec::with_capacity(path.len());
    let mut run: Vec<Vec2> = Vec::new();
    let flush = |run: &mut Vec<Vec2>, out: &mut Vec<Seg2>| {
        if run.len() >= 2 {
            let kept = simplify_line_run(run, tol);
            for w in kept.windows(2) {
                if let [a, b] = *w {
                    out.push(Seg2::Line { a, b });
                }
            }
        }
        run.clear();
    };
    for &seg in path {
        if let Seg2::Line { a, b } = seg {
            if let Some(&last) = run.last() {
                if last.dist(a) <= solidcraft_geom::EPS {
                    run.push(b);
                } else {
                    flush(&mut run, &mut out);
                    run.push(a);
                    run.push(b);
                }
            } else {
                run.push(a);
                run.push(b);
            }
        } else {
            flush(&mut run, &mut out);
            out.push(seg);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Iterative Ramer-Douglas-Peucker simplification of a polyline `pts` within `tol` mm
/// ([`polyline_thin::kept`]): keeps the exact first and last points, and a closed loop never
/// collapses to a single point.
pub(super) fn simplify_line_run(pts: &[Vec2], tol: f64) -> Vec<Vec2> {
    let flat: Vec<[f64; 2]> = pts.iter().map(|p| [p.x, p.y]).collect();
    polyline_thin::kept(&flat, tol, solidcraft_geom::EPS).into_iter().filter_map(|i| pts.get(i).copied()).collect()
}

/// A wall on the cutting plane can merge with the surrounding cut face. Draw its lost
/// outline on the face. A body shown uncut can still stand in front of that face.
pub(super) fn wall_outlines(
    s: &Session,
    set: &ShownSet,
    frame: &ViewFrame,
    request: &LineRequest,
    edges: &[(Plane, Seg2)],
    group: LineGroup,
) -> Result<Vec<Item>> {
    use crate::mesh_lines::{self, Ask, Part, View};

    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let occluders: BTreeSet<_> = set
        .bodies
        .iter()
        .filter(|b| if b.reference { request.reference_hides_model } else { !set.cut.contains_key(&b.index) && set.uncut.is_some() })
        .filter_map(|b| set.body(b))
        .map(|b| b.name.as_str())
        .collect();
    let visible_width = LineKind::Visible.width_mm(group);
    if occluders.is_empty() {
        return Ok(edges
            .iter()
            .map(|(plane, edge)| {
                let project = |p| frame.basis().to_local(plane.to_world(p));
                let seg = frame.seg_to_paper(&edge.mapped(project, ArcMap::rigid(project)));
                let path = if crate::drawing_view::paper_arc_fits(&seg) {
                    vec![seg]
                } else {
                    let mut chords = Vec::new();
                    crate::drawing_view::flatten_paper_arc(seg, request.chord_mm, &mut chords);
                    chords
                };
                Item::Stroke { path, closed: false, width_mm: visible_width, pattern: None }
            })
            .collect());
    }

    // The cut material itself ends at each leg. Bodies shown whole can
    // obscure these edges. Clip their display curves as the view clips sketch curves.
    let chord = request.chord_mm / frame.scale().factor();
    let placed = mesh_lines::placed(s, &set.state, |b| occluders.contains(b.name.as_str()), CMD)?;
    let scene =
        mesh_lines::prepare_placed(&placed, CMD, chord, Ask { tangent_edges: false, sources: false, tangent_joins: false }, |e| e.to_string())?;
    let mut parts = Vec::with_capacity(edges.len());
    let mut points_left = MAX_RECORDS;
    for (plane, edge) in edges {
        let points = edge.polyline(chord);
        points_left = points_left.checked_sub(points.len()).ok_or_else(|| bad(CMD, "the wall outlines exceed the drawing record limit"))?;
        parts.push(Part { points: points.into_iter().map(|p| plane.to_world(p)).collect(), closed: false, on_top: false });
    }
    let projection = mesh_lines::drawing(&scene, &parts, &View::orthographic(&frame.basis())).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(projection
        .sketch
        .into_iter()
        .filter(|run| !run.hidden || request.hidden)
        .map(|run| {
            let kind = if run.hidden { LineKind::Hidden } else { LineKind::Visible };
            let path = run
                .points
                .windows(2)
                .filter_map(|pair| {
                    let &[a, b] = pair else { return None };
                    Some(frame.seg_to_paper(&Seg2::Line { a, b }))
                })
                .collect();
            let pattern = kind.dashes_mm(group).map(|d| Dashes { lengths_mm: d.to_vec(), phase_mm: 0.0 });
            Item::Stroke { path, closed: false, width_mm: kind.width_mm(group), pattern }
        })
        .collect())
}

/// `group`'s items cut to `window`, one at a time ([`solidcraft_geom::paper::clip::clipped`]), and
/// for each part the line of `drew` its item drew.
pub(super) fn cut_to_window(group: &Group, drew: &[Option<usize>], window: &Shape) -> std::result::Result<(Group, Vec<Option<usize>>), String> {
    let clip = detail_window::to_clip(*window);
    let mut items = Vec::with_capacity(group.items.len());
    let mut owners = Vec::with_capacity(drew.len());
    for (at, item) in group.items.iter().enumerate() {
        let one = Group { object: group.object, kind: group.kind, items: vec![item.clone()] };
        let cut = solidcraft_geom::paper::clip::clipped(&one, &clip).map_err(|e| format!("its region can't be cut: {e}"))?;
        owners.extend(std::iter::repeat_n(drew.get(at).copied().flatten(), cut.items.len()));
        items.extend(cut.items);
    }
    Ok((Group { items, ..group.clone() }, owners))
}

/// Cut every stroke, solid or dashed, at the break lines and move each retained run with its side
/// of the breaks, preserving source indices: straight lines and circular arcs exactly, other curves
/// as chords within `chord_mm` on paper ([`solidcraft_feature_drawing::view_break::stroke`]). Each
/// retained run stays one stroke, so a dashed line keeps its dashes. The break marks span the solid
/// outline only.
pub(super) fn cut_to_breaks(
    group: &Group,
    drew: &[Option<usize>],
    frame: &ViewFrame,
    map: &solidcraft_geom::drawing_break::BreakMap,
    line_group: LineGroup,
    chord_mm: f64,
) -> std::result::Result<(Group, Vec<Option<usize>>), String> {
    use solidcraft_feature_drawing::view_break;
    let mut items = Vec::new();
    let mut owners = Vec::new();
    let (mut retained, mut cut_points) = (Vec::new(), Vec::new());
    // Bounds the work, and what is kept to a paper scene's records, so the simplification after
    // the cut never starts on more than a view can hold.
    let mut left = view_break::MAX_CUT_WORK;
    let mut kept_segments = 0usize;
    for (at, item) in group.items.iter().enumerate() {
        let Item::Stroke { path, closed, width_mm, pattern } = item else {
            return Err("not supported yet: a broken view must contain only strokes".into());
        };
        let cut = view_break::stroke(frame, map, path, chord_mm, &mut left).map_err(|e| e.to_string())?;
        // A hidden (dashed) line is cut like any other, but only the outline's solid strokes say
        // where the break lines cross it.
        if pattern.is_none() {
            retained.extend(cut.outline);
            cut_points.extend(cut.cut_points);
        }
        let closed = *closed && cut.ends_at_start;
        for run in cut.runs {
            kept_segments = kept_segments.saturating_add(run.len());
            if kept_segments > MAX_RECORDS {
                return Err(format!("a broken view has more than {MAX_RECORDS} retained segments"));
            }
            items.push(Item::Stroke { path: run, closed, width_mm: *width_mm, pattern: pattern.clone() });
            owners.push(drew.get(at).copied().flatten());
        }
    }
    if retained.is_empty() {
        return Err("the breaks remove the whole view".into());
    }
    for marker in view_break::cut_end_markers(frame, map, &retained, &cut_points).map_err(|e| e.to_string())? {
        items.push(Item::Stroke { path: view_break::zigzag(marker), closed: false, width_mm: LineKind::Visible.width_mm(line_group), pattern: None });
        owners.push(None);
    }
    Ok((Group { object: group.object, kind: group.kind, items }, owners))
}

/// Validate the actual candidate projection before saving a view's break.
/// Source updates are checked again by the normal scene renderer.
pub fn validate_broken_view(s: &Session, candidate: &Drawing, id: u64) -> Result<()> {
    const COMMAND: &str = "drawing.view.break";
    let view = drawn_view(s, candidate, id).map_err(|e| bad(COMMAND, e.to_string()))?;
    let Some(definition) = &view.breaks else { return Ok(()) };
    if !view.overlays.value.is_empty() {
        return Err(bad(COMMAND, "not supported yet: overlays on a broken view"));
    }
    let map = definition.map(view.scale.value).map_err(|e| bad(COMMAND, e.to_string()))?;
    let mut sessions = ViewSessions::new(s);
    let choice = sessions.choice(&view);
    // Normal interactive clicks reuse the provider's source projection. Comparing the complete
    // original choices and world-state pointer prevents a stale model or visibility edit reusing it.
    if choice.is_placed()
        && s.pending_moves.is_empty()
        && s.drawing_scenes.drawing == Some(candidate.id)
        && let Some(entry) = s.drawing_scenes.views.get(&id)
    {
        let mut source = view.clone();
        source.view.breaks = entry.view.breaks.clone();
        let current = s.cached_world_state().is_some_and(|state| s.drawing_scenes.fresh(id, &state, &source));
        let original = if entry.view.breaks.is_some() { entry.drawn.unbroken.as_ref() } else { entry.drawn.group.as_ref() };
        if current
            && entry.drawn.status == Status::Drawn
            && let (Some(original), Some(frame)) = (original, entry.drawn.frame.as_ref())
        {
            let chord_mm = entry.drawn.chord_mm.unwrap_or(CHORD_MM);
            let (cut, _) = cut_to_breaks(original, &[], frame, &map, view.line_group.value, chord_mm).map_err(|why| bad(COMMAND, why))?;
            // What `draw` refuses after the cut is refused here too, so a saved break never draws as failed.
            let cut = if cut.records() > MAX_RECORDS { simplify_view_group(&cut, chord_mm) } else { cut };
            if cut.records() > MAX_RECORDS {
                return Err(bad(COMMAND, format!("its lines are more than a paper scene's {MAX_RECORDS} records: choose a smaller scale")));
            }
            return Ok(());
        }
    }
    // Programmatic calls need no open sheet. With no current provider entry, project once; the
    // normal renderer repeats these checks after every later source edit.
    let (from, failing) = sessions.drawing(&choice).map_err(|why| bad(COMMAND, why.to_string()))?;
    let shown = crate::drawing_view::shown(from);
    let drawn = draw(from, failing, &shown, &[], &mut PreparedBodies::default(), None, id, &view);
    match drawn.status {
        Status::Drawn => Ok(()),
        status => Err(bad(COMMAND, status.reason().unwrap_or_else(|| "the broken view has no drawable source".into()))),
    }
}

/// A section view's hatching as paper items: each filled body's cut faces painted solid, then each
/// other body's hatch lines, thin, each its own stroke; with how many hatch lines each body of
/// `hatched` drew, in its order. A detail of a section view (#30348) keeps only what lies in its
/// `window`: each hatch line cut to it, and each filled cut face to its part inside, by the
/// kernel's region boolean, since a fill can't be clipped where it crosses the window's edge.
pub(super) fn hatch_items(
    hatched: &[crate::drawing_view::BodyHatch],
    group: LineGroup,
    window: Option<&Shape>,
) -> std::result::Result<(Vec<Item>, Vec<usize>), String> {
    let width_mm = LineKind::Thin.width_mm(group);
    let regions: Vec<Region2> = hatched.iter().filter(|h| h.filled).flat_map(|h| h.regions.iter().cloned()).collect();
    let strokes = |h: &crate::drawing_view::BodyHatch| -> Vec<Item> {
        h.strokes.iter().map(|seg| Item::Stroke { path: vec![*seg], closed: false, width_mm, pattern: None }).collect()
    };
    let Some(window) = window else {
        let counts = hatched.iter().map(|h| h.strokes.len()).collect();
        let items = regions.into_iter().map(|region| Item::Fill { region }).chain(hatched.iter().flat_map(strokes)).collect();
        return Ok((items, counts));
    };
    let fills = if regions.is_empty() {
        Vec::new()
    } else {
        // The window's path runs anticlockwise, as an outer loop does.
        let inside = Region2 { outer: Loop2 { segs: window.path() }, holes: Vec::new() };
        solidcraft_kernel::planar_regions_boolean(&regions, &[inside], solidcraft_kernel::BoolOp::Intersect, HATCH_CUT_TOLERANCE_MM)
            .map_err(|e| format!("its hatching can't be cut to its region: {e}"))?
    };
    let clip = detail_window::to_clip(*window);
    let mut items: Vec<Item> = fills.into_iter().map(|region| Item::Fill { region }).collect();
    let mut counts = Vec::with_capacity(hatched.len());
    // Each body's lines are cut on their own, so its count is what the region kept of it.
    for h in hatched {
        let lines = Group { object: 0, kind: ObjectKind::View, items: strokes(h) };
        let kept = solidcraft_geom::paper::clip::clipped(&lines, &clip).map_err(|e| format!("its region can't be cut: {e}"))?.items;
        counts.push(kept.len());
        items.extend(kept);
    }
    Ok((items, counts))
}

/// How near, in paper millimetres, a filled cut face's edge and a detail window's edge count as one
/// where the face is cut to the window.
pub(super) const HATCH_CUT_TOLERANCE_MM: f64 = 1e-6;

/// Flat pattern view `id`, drawing as `view` does, of its body's flat `of` ([`crate::drawing_view::flat`]):
/// centred on the view as [`draw`]'s lines are. Its lines name no body, so nothing is picked on them.
pub(super) fn draw_flat(s: &Session, id: u64, view: &DrawnView, of: &FlatOf) -> Drawn {
    let flat = crate::drawing_view::flat(s, of, view.rotation, CMD);
    let placing = crate::drawing_view::flat_measured(&flat);
    let boundary = crate::drawing_view::placed(view, placing, Vec2::ZERO, CMD).ok().map(|placed| placed.boundary);
    let none = |status| Drawn {
        group: None,
        status,
        stats: None,
        boundary,
        plane_box: None,
        unbroken: None,
        frame: None,
        owners: None,
        why: None,
        hatches: Vec::new(),
        chord_mm: None,
        fonts: Vec::new(),
    };
    if let Some(why) = crate::drawing_view::not_drawable_flat(view) {
        return none(Status::Failed(why.into()));
    }
    let flat = match flat {
        Ok(flat) => flat,
        Err(e) => return none(Status::Failed(reason(e))),
    };
    let frame = match crate::drawing_view::frame(view.drawn(), view.scale.value, &flat.model, Vec2::ZERO, CMD) {
        Ok(frame) => frame,
        Err(e) => return none(Status::Failed(reason(e))),
    };
    let mut group = crate::drawing_view::flat_group(&flat, &frame, id, view.line_group.value);
    // Its bend notes, written along their bend lines as the flat DXF writes them.
    let mut fonts = Vec::new();
    if let Some(noted) = &view.bend_notes {
        let lettering = PaperFonts::new(&noted.font, &noted.language, true);
        let (items, used) = crate::drawing_view::bend_note_items(&flat, &frame, &noted.notes, &lettering);
        group.items.extend(items);
        fonts = used;
    }
    if group.records() > MAX_RECORDS {
        return none(Status::Failed(format!("its lines are more than a paper scene's {MAX_RECORDS} records: choose a smaller scale")));
    }
    Drawn {
        group: Some(Arc::new(group)),
        status: Status::Drawn,
        stats: None,
        boundary,
        plane_box: None,
        unbroken: None,
        frame: Some(frame),
        owners: None,
        why: None,
        hatches: Vec::new(),
        chord_mm: Some(CHORD_MM),
        fonts,
    }
}

/// Why a sheet leaves out a dimension or a note whose view it doesn't draw.
pub(crate) const NOT_DRAWN: &str = "its view isn't drawn";

/// Why a sheet leaves out a dimension that measures something its view has no place to draw.
pub(crate) const NO_PLACE: &str = "what it measures has no place to draw on its view";

/// `records` (each its id and its view's) of `d` as `read` gives them: each on the session its view
/// draws from in `sessions` ([`ViewSessions::read_on`]), or with none, all on `s`, which is then the
/// one view's own session (a job's copy).
pub(super) fn read_with<T>(
    s: &Session,
    sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    records: &[(u64, u64)],
    read: impl Fn(&solidcraft_doc::Document, &solidcraft_doc::Model, &Drawing, &[u64]) -> solidcraft_doc::Result<Vec<T>>,
) -> solidcraft_doc::Result<Vec<T>> {
    match sessions {
        Some(sessions) => sessions.read_on(d, records, read),
        None => read(&s.doc, &s.model, d, &records.iter().map(|(id, _)| *id).collect::<Vec<_>>()),
    }
}

/// How far view `view` of `d` is turned on its sheet, in degrees anticlockwise (#13044): what is
/// placed on it, its dimensions and its sketches, turns with it. A turn is the view's own, never its
/// parent's; a view not in `d` has none.
pub(super) fn view_turn(d: &Drawing, view: u64) -> f64 {
    d.view(view).map_or(0.0, |view| view.rotation)
}

/// The records of `wanted` read once, each by its kind on the session its view draws from
/// ([`read_with`]), each drawn through its view's frame (`None`: its view isn't drawn), in its line
/// group, clear of what its view draws (`shape`, as an ordinate set keeps), in `wanted`'s order. A
/// record that can't be read says so instead.
pub(super) fn draw_dimensions<'a>(
    s: &Session,
    mut sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    wanted: &[Annotation],
    frame: impl Fn(u64) -> Option<(ViewFrame, LineGroup)>,
    shape: impl Fn(u64) -> ViewShape<'a>,
    wait: bool,
) -> Vec<DrawnDimension> {
    let records: Vec<&Arc<Dimension>> = wanted.iter().filter_map(|a| if let Annotation::Dimension(r) = a { Some(r) } else { None }).collect();
    let notes: Vec<&Arc<Note>> = wanted.iter().filter_map(|a| if let Annotation::Note(n, _) = a { Some(n) } else { None }).collect();
    let balloons: Vec<&Arc<Balloon>> = wanted.iter().filter_map(|a| if let Annotation::Balloon(b) = a { Some(b) } else { None }).collect();
    let on: Vec<(u64, u64)> = records.iter().map(|record| (record.id, record.view)).collect();
    let read = read_with(s, sessions.as_deref_mut(), d, &on, solidcraft_doc::Document::resolve_dimensions);
    let lettering = PaperFonts::new(&d.font, &d.language, wait);
    let text_direction = crate::drawing_dimension_paper::TextDirection::of(d);
    let mut noted = drawn_notes(s, sessions.as_deref_mut(), d, &notes, &frame, &lettering).into_iter();
    let mut ballooned = drawn_balloons(s, sessions, d, &balloons, &frame, &lettering).into_iter();
    let one = |at: usize, record: &Arc<Dimension>| match read.as_ref().map(|all| all.get(at)) {
        Ok(Some(resolved)) => {
            // On a view that draws none of the model's edges, only one that measures its flat has a place to draw.
            let flat = record.kind.flat_body().is_some();
            let placed = flat || !d.view(record.view).is_some_and(|view| crate::drawing_view::no_model_edges(view).is_some());
            let rotation = view_turn(d, record.view);
            let paper = frame(record.view).filter(|_| placed).and_then(|(frame, lines)| {
                let breaks = d.view(record.view)?.break_map(frame.scale()).ok()?;
                crate::drawing_dimension_paper::paper_group(
                    record,
                    resolved,
                    &frame,
                    rotation,
                    breaks.as_ref(),
                    lines,
                    d.dimension_ends(record),
                    text_direction,
                    &lettering,
                    shape(record.view),
                    crate::drawing_dimension_paper::text_height_mm(d, record),
                )
            });
            let neighbours = if keeps_off_views(record) { shape(record.view).neighbours.to_vec() } else { Vec::new() };
            let drawn = |group, fonts, why, pending, layout| DrawnDimension {
                dimension: record.id,
                view: record.view,
                kind: ObjectKind::Dimension,
                row: None,
                status: resolved.status.clone(),
                group,
                fonts,
                why,
                pending,
                tip_mm: None,
                layout,
                neighbours: neighbours.clone(),
            };
            match paper {
                Some(paper) => drawn(Some(Arc::new(paper.group)), paper.fonts, paper.why, paper.pending, paper.layout),
                None => {
                    let nothing = !placed || (!resolved.points.is_empty() && frame(record.view).is_some());
                    drawn(None, Vec::new(), nothing.then(|| NO_PLACE.to_string()), false, Default::default())
                }
            }
        }
        Ok(None) | Err(_) => {
            let status = dimension::Status::Unmeasurable(format!("dimension {} can't be read", ids::encode(record.id)));
            let kind = ObjectKind::Dimension;
            DrawnDimension {
                dimension: record.id,
                view: record.view,
                kind,
                row: None,
                status,
                group: None,
                fonts: Vec::new(),
                why: None,
                pending: false,
                tip_mm: None,
                layout: Default::default(),
                neighbours: Vec::new(),
            }
        }
    };
    // Each dimension by its place among the dimensions read, each note and balloon in turn.
    let (mut lines, mut at) = (Vec::with_capacity(wanted.len()), 0);
    for record in wanted {
        match record {
            Annotation::Dimension(record) => {
                lines.push(one(at, record));
                at += 1;
            }
            Annotation::Note(..) => lines.extend(noted.next()),
            Annotation::Balloon(_) => lines.extend(ballooned.next()),
        }
    }
    lines
}

/// Whether `record` is laid out to keep off the other views on its sheet: an ordinate set.
pub(super) fn keeps_off_views(record: &Dimension) -> bool {
    matches!(record.kind, DimensionKind::Ordinate { .. })
}

/// The dimensions, notes and balloons of `d` a sheet shows as they last were, by id with their kind:
/// those of each view out of date (`stale_views`), as their view is, then `up_to_date`, those of the
/// views up to date that were read from another record, model, drawing of their view, lettering or
/// revision ([`Cache::stale_dimensions`]).
pub(super) fn out_of_date_annotations(
    d: &Drawing,
    stale_views: &[u64],
    up_to_date: impl IntoIterator<Item = (u64, ObjectKind)>,
) -> Vec<(u64, ObjectKind)> {
    let held = dimensions_on(d, stale_views.iter().copied()).into_iter().map(|record| (record.id(), record.kind()));
    held.chain(up_to_date).collect()
}

/// `notes`, each on its view (`frame`, as [`draw_dimensions`] gives it), read once, as dimensions are
/// ([`read_with`]): its text with its fields read for its view's sheet, and its leader to where it
/// points now, through the view's frame. A note whose view isn't drawn has no lines; one that can't
/// be read says so.
pub(super) fn drawn_notes(
    s: &Session,
    sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    notes: &[&Arc<Note>],
    frame: &impl Fn(u64) -> Option<(ViewFrame, LineGroup)>,
    lettering: &PaperFonts,
) -> Vec<DrawnDimension> {
    if notes.is_empty() {
        return Vec::new();
    }
    let on: Vec<(u64, u64)> = notes.iter().map(|note| (note.id, note.anchor.view().unwrap_or_default())).collect();
    let read = read_with(s, sessions, d, &on, solidcraft_doc::Document::resolve_notes);
    let state = s.model.state();
    let mut tree = Tree::new(&s.doc, &state);
    let one = |at: usize, note: &Arc<Note>, tree: &mut Tree<'_>| {
        let view = note.anchor.view().unwrap_or_default();
        let unread = || dimension::Status::Unmeasurable(format!("note {} can't be read", ids::encode(note.id)));
        let resolved = read.as_ref().ok().and_then(|all| all.get(at));
        let status = resolved.map_or_else(unread, |r| r.anchor.status.clone());
        let base = DrawnDimension {
            dimension: note.id,
            view,
            kind: ObjectKind::Note,
            row: None,
            status,
            group: None,
            fonts: Vec::new(),
            why: None,
            pending: false,
            tip_mm: None,
            layout: Default::default(),
            neighbours: Vec::new(),
        };
        // A leader on a view that draws none of the model's edges has no place to end.
        if note.paths().next().is_some() && d.view(view).and_then(crate::drawing_view::no_model_edges).is_some() {
            return DrawnDimension { why: Some(NO_PLACE.to_string()), ..base };
        }
        let (Some(resolved), Some((frame, group))) = (resolved, frame(view)) else { return base };
        let text = note_text(s, d, note, tree);
        let tips = crate::drawing_note_paper::note_tips(s, d, note, resolved, &frame, "drawing.scene");
        // Centred on the view, as its frame is: the scene moves it to the view's centre.
        let end = d.sheet_of(&note.anchor).map(|at| d.sheet_terminator(at)).unwrap_or_default();
        let paper = crate::drawing_note_paper::note_group(note, &text, &tips, LineKind::Thin.width_mm(group), end, lettering);
        DrawnDimension { group: Some(Arc::new(paper.group)), fonts: paper.fonts, why: paper.why, pending: paper.pending, ..base }
    };
    notes.iter().enumerate().map(|(at, note)| one(at, note, &mut tree)).collect()
}

/// What `note` of `d` says on its sheet now, as the sheet sets it: a hardware callout what its hole's
/// record says now (lost, the text it had); any other note its content, its fields read for its sheet.
pub(super) fn note_text(s: &Session, d: &Drawing, note: &Note, tree: &mut Tree<'_>) -> String {
    crate::drawing_hardware_callout::text(s, d, note).unwrap_or_else(|| {
        d.sheet_of(&note.anchor).and_then(|at| title_block_text::read(s, tree, d, at, std::iter::once(&note.content)).pop()).unwrap_or_default()
    })
}

/// one that can't be read says so.
pub(super) fn drawn_balloons(
    s: &Session,
    sessions: Option<&mut ViewSessions>,
    d: &Drawing,
    balloons: &[&Arc<Balloon>],
    frame: &impl Fn(u64) -> Option<(ViewFrame, LineGroup)>,
    lettering: &PaperFonts,
) -> Vec<DrawnDimension> {
    if balloons.is_empty() {
        return Vec::new();
    }
    let on: Vec<(u64, u64)> = balloons.iter().map(|balloon| (balloon.id, balloon.view)).collect();
    let read = read_with(s, sessions, d, &on, solidcraft_doc::Document::resolve_balloons);
    let records: Vec<&Balloon> = balloons.iter().map(|balloon| balloon.as_ref()).collect();
    let rows = balloon_rows(d, &records, |source| s.source_design(d, source));
    let one = |(at, (balloon, row)): (usize, (&Balloon, RowRead))| {
        let unread = || dimension::Status::Unmeasurable(format!("balloon {} can't be read", ids::encode(balloon.id)));
        let resolved = read.as_ref().ok().and_then(|all| all.get(at));
        let status = resolved.map_or_else(unread, |r| r.status.clone());
        let (view, why) = (balloon.view, row_why(&row));
        let kind = ObjectKind::Balloon;
        let base = DrawnDimension {
            dimension: balloon.id,
            view,
            kind,
            row: None,
            status,
            group: None,
            fonts: Vec::new(),
            why,
            pending: false,
            tip_mm: None,
            layout: Default::default(),
            neighbours: Vec::new(),
        };
        // Its leader ends on the model, which a view that draws none of its edges has no place for.
        if d.view(view).and_then(crate::drawing_view::no_model_edges).is_some() {
            return DrawnDimension { row: Some(row), why: Some(NO_PLACE.to_string()), ..base };
        }
        let (Some(resolved), Some((frame, group))) = (resolved, frame(view)) else { return DrawnDimension { row: Some(row), ..base } };
        let tip = balloon.tip.map(Vec2::from).or_else(|| resolved.point.map(|p| frame.to_paper(p)));
        // Centred on the view, as its frame is: the scene moves it to the view's centre.
        let paper =
            crate::drawing_balloon_paper::balloon_group(balloon, row.item(), tip, LineKind::Thin.width_mm(group), d.view_terminator(view), lettering);
        let why = base.why.clone().or(paper.why);
        DrawnDimension {
            row: Some(row),
            group: Some(Arc::new(paper.group)),
            fonts: paper.fonts,
            why,
            pending: paper.pending,
            tip_mm: tip,
            layout: paper.layout,
            ..base
        }
    };
    records.into_iter().zip(rows).enumerate().map(one).collect()
}

/// Why a balloon shows no number, in a sentence: none when it has one.
pub(crate) fn row_why(row: &RowRead) -> Option<String> {
    let why = match row {
        RowRead::Item { .. } => return None,
        RowRead::NoList(choices) if choices.is_empty() => "it has no parts list to read",
        RowRead::NoList(_) => "it names no parts list, and its sheet and drawing have more than one",
        RowRead::Unlisted { why: Unlisted::NotFound, .. } => "its parts list can't be read for its part",
        RowRead::Unlisted { why: Unlisted::Reference, .. } => "it points at a reference, which no parts list counts",
        RowRead::Unlisted { why: Unlisted::NoRow, .. } => "its parts list has no row for its part",
        RowRead::Unread { why, .. } => return Some(format!("its parts list can't be read: {why}")),
    };
    Some(why.to_string())
}

/// The note `params` (as `drawing.note.add` takes them, on a sheet, a view, an edge or a corner)
/// would add, alone on its sheet and drawn exactly as the sheet will draw it once placed: the same
/// group, in the drawing's lettering, at its paper size. A note on a sheet is set as the sheet sets
/// its text ([`sheet_texts`]). One on a view is read as the sheet reads it and laid out by the one
/// function `drawing.note.inspect` lays it out by ([`crate::cmd::note_alone_on_view`]): through its
/// view's frame, its leaders ending where they point now, moved to the view's centre. Refused as the
/// add refuses it, or in the sheet's words when its view isn't drawn or its text waits for a font.
/// Added on a copy of the session, so nothing is added and no undo step made. What the Note tool
/// previews while the note follows the pointer.
pub fn note_preview_scene(s: &Session, params: &serde_json::Value) -> Result<Scene> {
    const ADD: &str = "drawing.note.add";
    let mut copy = s.scratch();
    let reply = copy.execute(ADD, params)?;
    let id = reply["note"].as_str().and_then(ids::decode).ok_or_else(|| bad(ADD, "the note wasn't added"))?;
    let d = copy.drawing(ADD)?.clone();
    let note = d.notes.by_id(id).ok_or_else(|| bad(ADD, "the note wasn't added"))?;
    if let Anchor::Sheet(sheet) = note.anchor {
        return sheet_text_scene(&copy, &d, ADD, sheet, id).map(|(scene, _)| scene);
    }
    let view = note.anchor.view().ok_or_else(|| bad(ADD, "the note is on no sheet and no view"))?;
    // Read as the sheet reads a note on a view ([`drawn_notes`]), on the copy it was added to.
    let read = ViewSessions::new(&copy).read_on(&d, &[(id, view)], Document::resolve_notes).map_err(|e| bad(ADD, e.to_string()))?;
    let resolved = read.into_iter().next().ok_or_else(|| bad(ADD, "the note wasn't read"))?;
    let state = copy.model.state();
    let text = note_text(&copy, &d, note, &mut Tree::new(&copy.doc, &state));
    crate::cmd::note_alone_on_view(&copy, &d, note, &resolved, &text, view).map(|(.., scene)| scene).map_err(|why| bad(ADD, why))
}

/// The revision tag `params` (as `drawing.revision.tag.add` takes them) would add, alone on its
/// sheet and drawn exactly as the sheet will draw it once placed, as [`note_preview_scene`] draws a
/// note. What the Revision Tag tool previews under the pointer; and whether its text still waits for
/// a font to fall back to, so the preview is not yet the tag as it will be drawn.
pub fn revision_tag_preview_scene(s: &Session, params: &serde_json::Value) -> Result<(Scene, bool)> {
    const ADD: &str = "drawing.revision.tag.add";
    let mut copy = s.scratch();
    let reply = copy.execute(ADD, params)?;
    let id = reply["tag"].as_str().and_then(ids::decode).ok_or_else(|| bad(ADD, "the tag wasn't added"))?;
    let d = copy.drawing(ADD)?.clone();
    let sheet = d.revision_tag(id).map(|tag| tag.sheet).ok_or_else(|| bad(ADD, "the tag wasn't added"))?;
    sheet_text_scene(&copy, &d, ADD, sheet, id)
}

/// Text `object` of sheet `sheet` (a note or a revision tag just added to `s`'s copy for `cmd`),
/// alone on a scene of its sheet's size, as [`sheet_texts`] sets it; and whether a text waits for
/// a font.
pub(super) fn sheet_text_scene(s: &Session, d: &Drawing, cmd: &str, sheet: u64, object: u64) -> Result<(Scene, bool)> {
    let size = sheet_of(d, sheet)?.sheet.size_mm().map_err(|e| bad(cmd, e.to_string()))?;
    let lettering = Lettering::of(s, d);
    let (texts, waiting) = sheet_texts(s, d, sheet, &lettering, false);
    let text = texts.into_iter().find(|text| text.object == object).ok_or_else(|| bad(cmd, "what was added wasn't drawn"))?;
    let mut scene = Scene::new(size, vec![text.group]);
    scene.add_fonts(text.fonts);
    Ok((scene, waiting))
}

/// The notes on sheet `sheet` of `d`, by id, each with its fields read for that sheet, then its
/// revision tags, in the drawing's order, all set in `lettering` in its line group's thin lines; and
/// whether a text waits for a font to fall back to, which only the window's sheet leaves to the
/// search's thread (`wait` false).
pub(super) fn sheet_texts(s: &Session, d: &Drawing, sheet: u64, lettering: &Lettering, wait: bool) -> (Vec<SheetText>, bool) {
    let on: Vec<&Arc<Note>> = d.notes.iter().filter(|note| note.anchor == Anchor::Sheet(sheet)).collect();
    let tags: Vec<_> = d.revisions.tags().iter().filter(|tag| tag.sheet == sheet).collect();
    // The placed symbols with a text, each with what its texts say there.
    let lettered: Vec<SymbolMark> = symbols_on(d, sheet).into_iter().filter(|mark| mark.symbol.texts().next().is_some()).collect();
    let Some(at) = d.sheets.iter().position(|one| one.id == sheet).filter(|_| !on.is_empty() || !tags.is_empty() || !lettered.is_empty()) else {
        return (Vec::new(), false);
    };
    let line_mm = sheet_note_line_mm(d, at);
    let fonts = PaperFonts::new(&lettering.font, &lettering.language, wait);
    let mut pending = false;
    let mut set = |object: u64, paper: crate::drawing_dimension_paper::OnPaper| {
        pending |= paper.pending;
        SheetText { object, group: paper.group, fonts: paper.fonts, why: paper.why }
    };
    let mut texts = Vec::with_capacity(on.len() + tags.len() + lettered.len());
    if !on.is_empty() {
        let state = s.model.state();
        let read = title_block_text::read(s, &mut Tree::new(&s.doc, &state), d, at, on.iter().map(|note| &note.content));
        texts.extend(
            on.iter()
                .zip(read)
                .map(|(note, text)| set(note.id, crate::drawing_note_paper::note_group(note, &text, &[], line_mm, d.sheet_terminator(at), &fonts))),
        );
    }
    // Each placement's texts read the sheet's fields as a note's do and its prompts from its own answers.
    for mark in &lettered {
        let state = s.model.state();
        let read = title_block_text::with_values(s, &mut Tree::new(&s.doc, &state), d, at, mark.symbol.texts(), |values| {
            let values = solidcraft_doc::drawing::fields::Values { answers: Some(&mark.placed.answers), ..*values };
            mark.symbol.texts().map(|content| values.text(content)).collect::<Vec<String>>()
        });
        texts.push(set(mark.placed.id, symbol::text_group(&mark.placed, &mark.symbol, &read, &fonts)));
    }
    for tag in tags {
        let shows = crate::drawing_revision_paper::shows(&d.revisions, tag);
        texts.push(set(tag.id, crate::drawing_revision_paper::tag_group(tag, &shows, line_mm, &fonts)));
    }
    (texts, pending)
}

/// How far a view's label sits above its view's boundary, on paper.
pub(super) const LABEL_GAP_MM: f64 = 2.0;

/// Where a detail's letter sits, from its outline's centre: up and to the right, as a reader looks
/// for it.
pub(super) const MARK_DIRECTION: f64 = std::f64::consts::FRAC_PI_4;

/// The gap between a detail's outline and its letter, in paper millimetres.
pub(super) const MARK_GAP_MM: f64 = 2.0;

/// The gap between a section's cutting line's arrows and their letters, past the arrows' tips, in
/// paper millimetres.
pub(super) const CUT_GAP_MM: f64 = 2.0;

/// Whether `view` contributes to sheet `sheet`'s labels: it stands on the sheet, or it is a detail
/// or a section whose mark or cutting line draws on its parent there. A child moved to a sheet of
/// its own keeps its label text there, but ISO 128 puts its mark and cut on the parent wherever
/// that stands (#26730).
pub(super) fn labels_on(d: &Drawing, view: &View, sheet: u64) -> bool {
    view.sheet == sheet
        || match &view.kind {
            ViewKind::Detail { parent, .. } | ViewKind::Section { parent, .. } => d.view(*parent).is_some_and(|p| p.sheet == sheet),
            _ => false,
        }
}

/// A cutting line through `points` on paper in line `group`, as ISO 128 draws a cutting plane
/// (#26788): a narrow long-dash dotted line (type 04) along the whole path, and on top of it a wide
/// piece, as wide as a visible edge, at each end and at each turn. An end's piece runs one long dash
/// of the chain along the line; a turn's piece runs half a long dash along each of its two segments.
/// No piece runs past the middle of its segment, so the pieces of a short segment never overlap.
pub(super) fn cutting_line_strokes(points: &[Vec2], group: LineGroup) -> Vec<Item> {
    let segs: Vec<Seg2> = points.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
    let length: f64 = segs.iter().map(Seg2::length).sum();
    let thin = LineKind::Thin.width_mm(group);
    let pattern = Some(crate::drawing_view::chain_line(1, group, length));
    let mut items = vec![Item::Stroke { path: segs.clone(), closed: false, width_mm: thin, pattern }];
    // The long dash of the chain above: 24 widths of the narrow line.
    let long = 24.0 * thin;
    let wide = LineKind::Visible.width_mm(group);
    // The point `along` mm from `from` towards `to`, never past the segment's middle.
    let toward = |from: Vec2, to: Vec2, along: f64| {
        let d = to - from;
        let size = (d.x * d.x + d.y * d.y).sqrt();
        let t = if size > 0.0 { (along / size).min(0.5) } else { 0.0 };
        from + d * t
    };
    let piece = |path: Vec<Seg2>| Item::Stroke { path, closed: false, width_mm: wide, pattern: None };
    let n = points.len();
    if n < 2 {
        return items;
    }
    items.push(piece(vec![Seg2::Line { a: points[0], b: toward(points[0], points[1], long) }]));
    for i in 1..n - 1 {
        let (before, at, after) = (points[i - 1], points[i], points[i + 1]);
        let a = toward(at, before, long / 2.0);
        let b = toward(at, after, long / 2.0);
        items.push(piece(vec![Seg2::Line { a, b: at }, Seg2::Line { a: at, b }]));
    }
    items.push(piece(vec![Seg2::Line { a: toward(points[n - 1], points[n - 2], long), b: points[n - 1] }]));
    items
}

/// The labels `views` of `d` draw, in their order ([`Drawing::label_text`]), set in `lettering`; and
/// whether a text waits for a font to fall back to, which only the window's sheet leaves to the
/// search's thread (`wait` false).
pub(super) fn view_labels<'a>(d: &Drawing, views: impl Iterator<Item = &'a View>, lettering: &Lettering, wait: bool) -> (Vec<SetLabel>, bool) {
    let read = |view: &View| Some((view.id, d.label_text(view.id)?, view.label.as_ref()?.offset.map(Vec2::from)));
    let texts: Vec<(u64, String, Option<Vec2>)> = views.filter_map(read).collect();
    if texts.is_empty() {
        return (Vec::new(), false);
    }
    let fonts = PaperFonts::new(&lettering.font, &lettering.language, wait);
    let cap_mm = crate::drawing_note_paper::label_cap_mm(d.gdt_standard_in_use());
    let mut pending = false;
    let mut set = |(view, text, offset): (u64, String, Option<Vec2>)| {
        let (paper, half) = crate::drawing_note_paper::label_group(view, &text, cap_mm, &fonts);
        pending |= paper.pending;
        let mark = detail_mark(d, view, cap_mm, &fonts);
        pending |= mark.as_ref().is_some_and(|(_, waits)| *waits);
        let cut = section_cut(d, view, cap_mm, &fonts);
        pending |= cut.as_ref().is_some_and(|(_, waits)| *waits);
        SetLabel {
            view,
            group: paper.group,
            fonts: paper.fonts,
            half,
            offset,
            why: paper.why,
            mark: mark.map(|(mark, _)| mark),
            cut: cut.map(|(cut, _)| cut),
        }
    };
    let labels = texts.into_iter().map(&mut set).collect();
    (labels, pending)
}

/// Detail view `view`'s mark on its parent, its letter set in `fonts` at `cap_mm`, and whether
/// that text waits for a font: none for any other view, or one whose letter isn't shown.
pub(super) fn detail_mark(d: &Drawing, view: u64, cap_mm: f64, fonts: &PaperFonts) -> Option<(DetailMark, bool)> {
    let record = d.view(view)?;
    let ViewKind::Detail { parent, boundary, .. } = &record.kind else { return None };
    let label = record.label.as_ref().filter(|label| label.shown && label.show_letter)?;
    let resolved = d.resolve_view(view).ok()?;
    let (paper, half) = crate::drawing_note_paper::label_group(view, &label.letter, cap_mm, fonts);
    let mark = DetailMark {
        parent: *parent,
        boundary: boundary.geometry().ok()?,
        scale: resolved.scale.value,
        line_group: resolved.line_group.value,
        letter: paper.group,
        fonts: paper.fonts,
        half,
    };
    Some((mark, paper.pending))
}

/// Section view `view`'s cutting line on its parent, its letter set in `fonts` at `cap_mm`, and
/// whether that text waits for a font: none for any other view, or one whose letter isn't shown.
pub(super) fn section_cut(d: &Drawing, view: u64, cap_mm: f64, fonts: &PaperFonts) -> Option<(SectionCut, bool)> {
    let record = d.view(view)?;
    let ViewKind::Section { parent, line } = &record.kind else { return None };
    let label = record.label.as_ref().filter(|label| label.shown && label.show_letter)?;
    let resolved = d.resolve_view(view).ok()?;
    let (paper, half) = crate::drawing_note_paper::label_group(view, &label.letter, cap_mm, fonts);
    let cut =
        SectionCut { parent: *parent, line: line.clone(), line_group: resolved.line_group.value, letter: paper.group, fonts: paper.fonts, half };
    Some((cut, paper.pending))
}

/// Where a label `half` in size sits from its view's centre: at its `offset`, else centred over the
/// view's `boundary` and [`LABEL_GAP_MM`] above it, as ISO 128-30 puts a view's letter, and above
/// whatever of `beside` (the boxes of what is drawn for the view) it would otherwise cross (#17853).
/// Both are centred on the view, as its lines are. Lowest first, it steps over each box it would
/// cross, so it takes the lowest free place: one label rising on one line needs no search wider.
pub(super) fn label_place(offset: Option<Vec2>, half: Vec2, boundary: Option<Aabb2>, beside: &[Aabb2]) -> Vec2 {
    offset.unwrap_or_else(|| {
        let boundary = boundary.unwrap_or(Aabb2 { min: Vec2::ZERO, max: Vec2::ZERO });
        let x = boundary.center().x;
        let mut under: Vec<&Aabb2> = beside.iter().filter(|b| b.min.x < x + half.x && b.max.x > x - half.x).collect();
        under.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        let mut bottom = boundary.max.y + LABEL_GAP_MM;
        for b in under {
            if b.min.y < bottom + 2.0 * half.y && b.max.y > bottom {
                bottom = b.max.y + LABEL_GAP_MM;
            }
        }
        Vec2::new(x, bottom + half.y)
    })
}

/// The box round view `id`'s label on its sheet, for the view `placed` on it, as the sheet places
/// it ([`Assembly::add_labels`]): none when it draws no label, or while its text waits for a font to
/// fall back to (the window's fonts, which never wait). A label placed by its view keeps clear of the
/// view's own annotations, drawn here through the view's frame, each on its session in `sessions`, as
/// the sheet draws them.
pub(crate) fn label_box(s: &Session, sessions: &mut ViewSessions, d: &Drawing, id: u64, placed: &crate::drawing_view::OnSheet) -> Option<Aabb2> {
    let lettering = Lettering::of(s, d);
    let (labels, _) = view_labels(d, d.view(id).into_iter(), &lettering, false);
    let label = labels.into_iter().find(|label| !label.group.items.is_empty())?;
    let centre = d.view_centre(id).ok()?;
    let wanted = if label.offset.is_none() { dimensions_on(d, std::iter::once(id)) } else { Vec::new() };
    let beside = match d.resolve_view(id) {
        Ok(view) if !wanted.is_empty() => {
            let frame = crate::drawing_view::view_frame(&view, &placed.extents.model, Vec2::ZERO, CMD).ok();
            // An ordinate set keeps clear of the view's lines, as on the sheet: read only for one.
            let ordinate = |a: &Annotation| matches!(a, Annotation::Dimension(r) if matches!(r.kind, DimensionKind::Ordinate { .. }));
            let lines = if wanted.iter().any(ordinate) { view_shape_now(s, d, id) } else { None };
            let shape = |_| ShapeNow::shape(lines.as_ref());
            let drawn = draw_dimensions(s, Some(sessions), d, &wanted, |_| Some((frame?, view.line_group.value)), shape, false);
            drawn.iter().filter_map(|one| Some(group_bounds(one.group.as_deref()?, &one.fonts))).collect()
        }
        _ => Vec::new(),
    };
    let boundary = Aabb2 { min: placed.boundary.min - centre, max: placed.boundary.max - centre };
    let at = centre + label_place(label.offset, label.half, Some(boundary), &beside);
    Some(group_bounds(&moved(&label.group, at), &label.fonts))
}

/// How wide a note or a revision tag on sheet `at` of `d` draws its lines: its sheet's line group's
/// thin lines, or the drawing's.
pub(crate) fn sheet_note_line_mm(d: &Drawing, at: usize) -> f64 {
    LineKind::Thin.width_mm(d.sheets.get(at).and_then(|one| one.line_group).unwrap_or(d.line_group))
}

/// The dimensions, the notes and the balloons of `views` of `d`, by view and id.
pub(super) fn dimensions_on(d: &Drawing, views: impl Iterator<Item = u64>) -> Vec<Annotation> {
    let views: BTreeSet<u64> = views.collect();
    let dimensions = d.dimensions.iter().filter(|record| views.contains(&record.view)).map(|record| Annotation::Dimension(record.clone()));
    let notes = d.notes.iter().filter_map(|note| Some(Annotation::Note(note.clone(), note.anchor.view().filter(|view| views.contains(view))?)));
    let balloons = d.balloons.iter().filter(|balloon| views.contains(&balloon.view)).map(|balloon| Annotation::Balloon(balloon.clone()));
    let mut on: Vec<Annotation> = dimensions.chain(notes).chain(balloons).collect();
    on.sort_by_key(|record| (record.view(), record.id()));
    on
}

impl Assembly {
    pub(super) fn add(&mut self, group: &Group, fonts: &[Font], centre: Vec2, of: DrawnFor) -> std::result::Result<Aabb2, LeftOut> {
        self.admit(group, fonts, of, || moved(group, centre))
    }

    // Sheet sketches are already in paper coordinates: preserve signed zeroes by cloning.
    pub(super) fn admit(
        &mut self,
        source: &Group,
        fonts: &[Font],
        of: DrawnFor,
        group: impl FnOnce() -> Group,
    ) -> std::result::Result<Aabb2, LeftOut> {
        self.alone.add_fonts(fonts.iter().cloned());
        let more = source.records().saturating_add(self.scene.font_records_beyond(&self.alone.fonts));
        if self.records.saturating_add(more) > MAX_RECORDS {
            self.alone.fonts.clear();
            return Err(LeftOut::TooManyRecords);
        }
        self.alone.groups.push(group());
        if let Err(e) = self.alone.validate() {
            self.alone.groups.clear();
            self.alone.fonts.clear();
            return Err(LeftOut::Invalid(e.to_string()));
        }
        self.records += more;
        let bounds = self.alone.groups.first().map_or(Aabb2::EMPTY, |one| group_bounds(one, &self.alone.fonts));
        let band = source.kind.band(of);
        self.groups.extend(self.alone.groups.drain(..).map(|joined| (band, joined)));
        self.scene.add_fonts(std::mem::take(&mut self.alone.fonts));
        Ok(bounds)
    }

    /// Adds `dimensions` (and the notes and balloons of views) after the views, each moved to its view's centre.
    /// One whose view isn't in the scene or that would take it past a paper scene's limits is left out
    /// and says why.
    pub(super) fn add_dimensions<'a>(&mut self, dimensions: impl Iterator<Item = &'a DrawnDimension>) {
        for one in dimensions {
            let mut why = one.why.clone();
            let mut drawn = false;
            let placed_centre = self.placed.get(&one.view).map(|(_, centre)| *centre);
            match (placed_centre, &one.group) {
                (None, _) => why = Some(NOT_DRAWN.into()),
                // Nothing of it can be drawn, and it says why: it isn't in the scene.
                (Some(_), Some(group)) if left_blank(group, why.as_deref()) => {}
                (Some(centre), Some(group)) => match self.add(group, &one.fonts, centre, DrawnFor::View) {
                    Ok(bounds_mm) => {
                        drawn = true;
                        self.beside.entry(one.view).or_default().push(Aabb2 { min: bounds_mm.min - centre, max: bounds_mm.max - centre });
                        if one.kind == ObjectKind::Dimension {
                            for points in &one.layout.painted_dimension_lines {
                                self.gap_obstacles.lines.extend(points.windows(2).filter_map(|p| {
                                    let (a, b) = (*p.first()?, *p.get(1)?);
                                    (a != b).then_some((a + centre, b + centre))
                                }));
                            }
                            self.gap_obstacles.boxes.extend(one.layout.text_boxes.iter().map(|corners| corners.map(|p| p + centre)));
                        }
                        self.objects.extend(SheetObject::on_paper(one.dimension, one.kind, bounds_mm, None).map(banded(DrawnFor::View)));
                    }
                    Err(LeftOut::TooManyRecords) => {
                        why = Some(format!("with its lines the sheet is more than a paper scene's {MAX_RECORDS} records"))
                    }
                    Err(LeftOut::Invalid(e)) => why = Some(e),
                },
                (Some(_), None) => {}
            }
            let status = one.status.clone();
            match one.kind {
                ObjectKind::Note => self.notes.push(NoteState { note: one.dimension, view: Some(one.view), status, drawn, why }),
                ObjectKind::Balloon => {
                    let row = one.row.clone().unwrap_or(RowRead::NoList(Vec::new()));
                    let tip_mm = placed_centre.zip(one.tip_mm).map(|(centre, tip)| centre + tip);
                    self.balloons.push(BalloonState { balloon: one.dimension, view: one.view, status, row, drawn, tip_mm, why })
                }
                _ => self.dimensions.push(DimensionState { dimension: one.dimension, view: one.view, status, drawn, why }),
            }
        }
    }

    /// Adds `texts`, the sheet's own notes and revision tags, after the views' dimensions and notes.
    /// One that would take the scene past a paper scene's limits is left out and says why.
    pub(super) fn add_sheet_texts(&mut self, texts: &[SheetText]) {
        // A placed symbol's text is drawn with the symbol ([`Assembly::add_symbols`]).
        for one in texts.iter().filter(|one| one.group.kind != ObjectKind::PlacedSymbol) {
            let mut why = one.why.clone();
            let kind = one.group.kind;
            let drawn = !left_blank(&one.group, why.as_deref())
                && match self.add(&one.group, &one.fonts, Vec2::ZERO, DrawnFor::Sheet) {
                    Ok(bounds_mm) => {
                        self.objects.extend(SheetObject::on_paper(one.object, kind, bounds_mm, None).map(banded(DrawnFor::Sheet)));
                        true
                    }
                    Err(LeftOut::TooManyRecords) => {
                        why = Some(format!("with its text the sheet is more than a paper scene's {MAX_RECORDS} records"));
                        false
                    }
                    Err(LeftOut::Invalid(e)) => {
                        why = Some(e);
                        false
                    }
                };
            match kind {
                ObjectKind::RevisionTag => self.tags.push(TagState { tag: one.object, drawn, why }),
                _ => self.notes.push(NoteState { note: one.object, view: None, status: dimension::Status::Ok, drawn, why }),
            }
        }
    }

    /// Add the sheet's centre annotations after the dimensions have supplied their obstacles.
    pub(super) fn add_centre_annotations(&mut self, marks: impl IntoIterator<Item = Mark>) {
        let mut marks = marks.into_iter().peekable();
        if marks.peek().is_none() {
            return;
        }
        let obstacles = std::mem::take(&mut self.gap_obstacles);
        let mut gaps = solidcraft_feature_drawing::drawing_centre_mark::GapCutter::new(&obstacles, 1.0);
        for mark in marks {
            self.add_centre_annotation(mark, &mut gaps);
        }
    }

    /// Adds an annotation independently, retaining its failure without rejecting other content.
    pub(super) fn add_centre_annotation(&mut self, mark: Mark, gaps: &mut solidcraft_feature_drawing::drawing_centre_mark::GapCutter<'_>) {
        let ends = marks::ends(&mark);
        let mut why = mark.why;
        if let Some(group) = mark.group {
            // A frame or a datum box is never cut: its lines cross nothing it must clear.
            let gdt = matches!(mark.kind, ObjectKind::FeatureFrame | ObjectKind::DatumFeature);
            let group = match if gdt { Ok(group) } else { marks::cut_gaps(group, gaps) } {
                Ok(group) => group,
                Err(reason) => {
                    self.annotation_failures.push(AnnotationFailure { object: mark.object, view: mark.view, kind: mark.kind, reason });
                    return;
                }
            };
            match self.add(&group, &[], Vec2::ZERO, DrawnFor::View) {
                Ok(bounds_mm) => {
                    if mark.object != mark.view {
                        self.objects.extend(SheetObject::on_paper(mark.object, mark.kind, bounds_mm, None).map(banded(DrawnFor::View)));
                    }
                    self.centres.extend(ends);
                }
                Err(LeftOut::TooManyRecords) => why = Some(format!("with its lines the sheet exceeds the {MAX_RECORDS} record budget")),
                Err(LeftOut::Invalid(reason)) => why = Some(reason),
            }
        }
        if let Some(reason) = why {
            self.annotation_failures.push(AnnotationFailure { object: mark.object, view: mark.view, kind: mark.kind, reason });
        }
    }

    /// Adds `labels`, each by its view, after the views' annotations, so each keeps clear of its own
    /// view's ([`label_place`]), and gives each view its label's state.
    pub(super) fn add_labels(&mut self, labels: &[SetLabel]) {
        for (at, (centre, boundary)) in std::mem::take(&mut self.around).into_iter().enumerate() {
            let Some(view) = self.states.get(at).map(|state| state.view) else { continue };
            let Some(label) = labels.iter().find(|label| label.view == view) else { continue };
            let beside = self.beside.remove(&view).unwrap_or_default();
            let drawn = self.add_label(label, centre, boundary, &beside);
            if let Some(state) = self.states.get_mut(at) {
                state.label = Some(drawn);
            }
        }
        // Every view is placed by now: each detail's mark and each section's cutting line on its parent.
        for label in labels {
            if let Some(mark) = &label.mark {
                self.add_mark(label.view, mark);
            }
            if let Some(cut) = &label.cut {
                self.add_cut_mark(label.view, cut);
            }
        }
    }

    /// Adds `label`, its view's, for the view centred at `centre` with `boundary` round it and `beside`
    /// drawn for it (both centred on the view), and says whether it was drawn. One with no text set
    /// isn't; one that would take the scene past a paper scene's limits is left out and says why.
    pub(super) fn add_label(&mut self, label: &SetLabel, centre: Vec2, boundary: Option<Aabb2>, beside: &[Aabb2]) -> LabelState {
        if label.group.items.is_empty() {
            return LabelState { drawn: false, why: label.why.clone() };
        }
        let at = centre + label_place(label.offset, label.half, boundary, beside);
        match self.add(&label.group, &label.fonts, at, DrawnFor::View) {
            Ok(bounds_mm) => {
                self.objects.extend(SheetObject::on_paper(label.view, ObjectKind::ViewLabel, bounds_mm, None).map(banded(DrawnFor::View)));
                LabelState { drawn: true, why: label.why.clone() }
            }
            Err(LeftOut::TooManyRecords) => {
                LabelState { drawn: false, why: Some(format!("with its text the sheet is more than a paper scene's {MAX_RECORDS} records")) }
            }
            Err(LeftOut::Invalid(e)) => LabelState { drawn: false, why: Some(e) },
        }
    }

    /// Adds detail view `view`'s `mark` on its parent, where the parent is drawn: its outline and its
    /// letter. Nothing is drawn while the parent isn't on the sheet, or the region doesn't fit it.
    pub(super) fn add_mark(&mut self, view: u64, mark: &DetailMark) {
        let Some((frame, centre)) = self.placed.get(&mark.parent).copied() else { return };
        let Ok(detail) = solidcraft_geom::drawing_detail::Detail::new(&frame, mark.boundary, mark.scale, Vec2::ZERO) else { return };
        let Ok(anchor) = detail.label_anchor(MARK_DIRECTION, MARK_GAP_MM) else { return };
        let width_mm = LineKind::Thin.width_mm(mark.line_group);
        let mut items = vec![Item::Stroke { path: detail.outline(), closed: true, width_mm, pattern: None }];
        // The letter's middle a half its size further out, so its nearest corner meets the gap.
        let out = Vec2::from_angle(MARK_DIRECTION);
        items.extend(moved(&mark.letter, anchor + Vec2::new(out.x * mark.half.x, out.y * mark.half.y)).items);
        let group = Group { object: view, kind: ObjectKind::ViewLabel, items };
        if self.add(&group, &mark.fonts, centre, DrawnFor::View).is_ok() {
            // The outline is the detail's object too, its box its boundary: a click on it picks the
            // detail, and the handles that reshape the region sit on it.
            let b = detail.outline_shape().bounds();
            let outline = Aabb2 { min: b.min + centre, max: b.max + centre };
            self.objects.extend(SheetObject::on_paper(view, ObjectKind::ViewLabel, outline, Some(outline)).map(banded(DrawnFor::View)));
        }
    }

    /// Adds section view `view`'s `cut` on its parent, where the parent is drawn: the cutting line
    /// through its points ([`cutting_line_strokes`]), an arrow at each end that crosses the arrows' way
    /// ([`CuttingLine::last_end_arrowed`]), pointing that way (the side the section keeps and sees),
    /// and its letter past each arrow. Nothing is drawn while
    /// the parent isn't on the sheet.
    pub(super) fn add_cut_mark(&mut self, view: u64, cut: &SectionCut) {
        let Some((frame, centre)) = self.placed.get(&cut.parent).copied() else { return };
        let map = frame.paper_map();
        let points: Vec<Vec2> = cut.line.points().iter().map(|p| map.apply(*p)).collect();
        let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
        let width_mm = LineKind::Thin.width_mm(cut.line_group);
        let mut items = cutting_line_strokes(&points, cut.line_group);
        // The arrows' way on paper: the line's own arrows' way, carried through the parent's map,
        // a unit vector by hand (the paper's own arithmetic, no kernel geometry). Nothing to point
        // when the map folds the way onto a point.
        let (_, arrows) = cut.line.first_way();
        let Some(first_model) = cut.line.points().first() else { return };
        let delta = map.apply(*first_model + arrows) - *first;
        let size = (delta.x * delta.x + delta.y * delta.y).sqrt();
        if !(size > 0.0) {
            return;
        }
        let way = Vec2::new(delta.x / size, delta.y / size);
        // An arrow at each end that crosses the arrows' way (a half line's last end runs along it),
        // its base on the line's end and its tip the arrows' way: all point the same way, to the side
        // the section keeps and sees.
        let ends: &[Vec2] = if cut.line.last_end_arrowed() { &[*first, *last] } else { &[*first] };
        let gap = crate::drawing_dimension_paper::ARROW_LEN_MM + CUT_GAP_MM;
        for end in ends {
            items.extend(
                crate::drawing_dimension_paper::ARROW
                    .place(*end + way * crate::drawing_dimension_paper::ARROW_LEN_MM, *end, width_mm)
                    .map(|(items, _)| items)
                    .unwrap_or_default(),
            );
            // The letter past the arrow's tip, its middle a half its size further on, so its nearest
            // corner meets the gap, as the section's own label reads the letter about a dash.
            let anchor = *end + way * gap;
            items.extend(moved(&cut.letter, anchor + Vec2::new(way.x * cut.half.x, way.y * cut.half.y)).items);
        }
        let group = Group { object: view, kind: ObjectKind::ViewLabel, items };
        let _ = self.add(&group, &cut.fonts, centre, DrawnFor::View);
    }

    /// Adds the sheet's `tables`, each already where it stands on the sheet, in their own paint band
    /// ([`ObjectKind::band`]), and gives each one's state. One that can't be read, or that would take
    /// the scene past a paper scene's limits, is left out and says why; the rest still draw.
    pub(super) fn add_tables(&mut self, tables: &SheetTables) -> Vec<TableState> {
        let mut states = Vec::with_capacity(tables.tables.len());
        for (table, read) in &tables.tables {
            let state = |drawn, failed, why| TableState { table: *table, drawn, failed, why };
            states.push(match read {
                Err(why) => state(false, true, Some(why.clone())),
                Ok(on_paper) => match self.add(&on_paper.group, &on_paper.fonts, Vec2::ZERO, DrawnFor::Sheet) {
                    Ok(bounds_mm) => {
                        self.objects.extend(SheetObject::on_paper(*table, on_paper.group.kind, bounds_mm, None).map(banded(DrawnFor::Sheet)));
                        state(true, false, on_paper.why.clone())
                    }
                    Err(LeftOut::TooManyRecords) => {
                        state(false, false, Some(format!("with its lines the sheet is more than a paper scene's {MAX_RECORDS} records")))
                    }
                    Err(LeftOut::Invalid(e)) => state(false, false, Some(e)),
                },
            });
        }
        states
    }

    /// Adds physical fill paint before sketch strokes, through the same whole-sheet admission.
    pub(super) fn add_fills<F: Borrow<DrawnFill>>(&mut self, fills: impl Iterator<Item = (u64, F)>) {
        for (fill, drawn) in fills {
            let drawn = drawn.borrow();
            let mut status = drawn.status.clone();
            if let Some(group) = &drawn.group {
                match self.admit(group, &[], DrawnFor::Sheet, || group.clone()) {
                    Ok(_) => {}
                    Err(LeftOut::TooManyRecords) => {
                        status =
                            FillStatus::Failed(format!("fill {}: with its paint the sheet exceeds {MAX_RECORDS} paper records", ids::encode(fill)));
                    }
                    Err(LeftOut::Invalid(error)) => status = FillStatus::Failed(format!("fill {}: {error}", ids::encode(fill))),
                }
            }
            self.fills.push(FillState { fill, sketch: drawn.sketch, status });
        }
    }

    /// Adds the sketches after dimensions/fills, using the same whole-sheet admission: a sheet's as
    /// they are, a view's through its view's frame and to its centre, as the view's dimensions go.
    /// A view's sketch whose view isn't in the scene is left out and says so. A view's sketch turns with
    /// its view, by `turn` of the view's id in degrees ([sketch::through]).
    pub(super) fn add_sketches<K: Borrow<DrawnSketch>>(&mut self, sketches: impl Iterator<Item = (u64, K)>, turn: impl Fn(u64) -> f64) {
        for (sketch, drawn) in sketches {
            let drawn = drawn.borrow();
            let mut status = drawn.status.clone();
            if let Some(group) = &drawn.group {
                let admitted = match drawn.view {
                    None => self.admit(group, &[], DrawnFor::Sheet, || group.clone()),
                    Some(view) => match self.placed.get(&view).copied() {
                        Some((frame, centre)) => match sketch::through(group, &frame, turn(view)) {
                            Ok(placed) => self.admit(group, &[], DrawnFor::View, || moved(&placed, centre)),
                            Err(why) => Err(LeftOut::Invalid(why)),
                        },
                        None => Err(LeftOut::Invalid(NOT_DRAWN.into())),
                    },
                };
                match admitted {
                    Ok(_) => {}
                    Err(LeftOut::TooManyRecords) => {
                        status = SketchStatus::Failed(format!(
                            "sketch {}: with its strokes the sheet exceeds a paper scene's {MAX_RECORDS} records",
                            ids::encode(sketch)
                        ));
                    }
                    Err(LeftOut::Invalid(e)) => status = SketchStatus::Failed(format!("sketch {}: {e}", ids::encode(sketch))),
                }
            }
            self.sketches.push(SketchState { sketch, status });
        }
    }

    /// Adds the placed `symbols` after the sketches: a sheet's as they are, a view's moved to its
    /// view's centre, as its dimensions are. One whose view isn't in the scene, or that would take
    /// the scene past a paper scene's limits, is left out and says why.
    pub(super) fn add_symbols(&mut self, symbols: &[SymbolMark], texts: &[SheetText]) {
        for mark in symbols {
            let (object, view) = (mark.placed.id, mark.placed.anchor.view());
            let failure = |reason: String| AnnotationFailure { object, view: view.unwrap_or_default(), kind: ObjectKind::PlacedSymbol, reason };
            let origin = match view {
                None => Vec2::ZERO,
                Some(view) => match self.placed.get(&view) {
                    Some((_, centre)) => *centre,
                    None => {
                        self.annotation_failures.push(failure(NOT_DRAWN.into()));
                        continue;
                    }
                },
            };
            let group = match symbol::paper_group(&mark.placed, &mark.symbol, mark.line_group, origin) {
                Ok(group) => group,
                Err(reason) => {
                    self.annotation_failures.push(failure(reason));
                    continue;
                }
            };
            let mut group = group;
            let mut fonts = Vec::new();
            if let Some(text) = texts.iter().find(|text| text.object == object && text.group.kind == ObjectKind::PlacedSymbol) {
                group.items.extend(moved(&text.group, origin).items);
                fonts.extend(text.fonts.iter().cloned());
                if let Some(why) = &text.why {
                    self.annotation_failures.push(failure(why.clone()));
                }
            }
            if group.items.is_empty() {
                continue;
            }
            let of = if view.is_some() { DrawnFor::View } else { DrawnFor::Sheet };
            match self.admit(&group, &fonts, of, || group.clone()) {
                Ok(_) => {}
                Err(LeftOut::TooManyRecords) => {
                    self.annotation_failures.push(failure(format!("with its lines the sheet exceeds the {MAX_RECORDS} record budget")));
                }
                Err(LeftOut::Invalid(reason)) => self.annotation_failures.push(failure(reason)),
            }
        }
    }

    /// The scene with its groups in paint order, checked whole, and its objects in the same order.
    #[allow(clippy::type_complexity)]
    pub(super) fn finish(self) -> Result<(Scene, Vec<ViewState>, Vec<SheetObject>, Vec<DimensionState>, Vec<NoteState>, Vec<BalloonState>)> {
        let mut scene = self.scene;
        scene.groups = in_paint_order(self.groups);
        scene.validate().map_err(|e| bad(CMD, e.to_string()))?;
        Ok((scene, self.states, in_paint_order(self.objects), self.dimensions, self.notes, self.balloons))
    }
}

/// `joined` without its bands, band by band. The sort is stable, so what shares a band keeps the
/// order it joined in.
pub(super) fn in_paint_order<T>(mut joined: Vec<(u8, T)>) -> Vec<T> {
    joined.sort_by_key(|(band, _)| *band);
    joined.into_iter().map(|(_, one)| one).collect()
}

/// An object on the sheet with the paint band of its group, drawn `of` a view or the sheet.
pub(super) fn banded(of: DrawnFor) -> impl Fn(SheetObject) -> (u8, SheetObject) {
    move |object| (object.kind.band(of), object)
}

pub(super) fn is_iso_a_sheet(record: &Sheet) -> bool {
    matches!(record.sheet.size, SheetSize::Standard(PaperSize::A0 | PaperSize::A1 | PaperSize::A2 | PaperSize::A3 | PaperSize::A4 | PaperSize::A5))
}

/// On ISO A-size sheets, the projection symbol's centre lines use the sheet's line group, falling
/// back to the drawing's group.
pub(super) fn projection_symbol_line_group(record: &Sheet, drawing_group: LineGroup) -> Option<LineGroup> {
    is_iso_a_sheet(record).then_some(record.line_group.unwrap_or(drawing_group))
}

/// The scene of sheet `record`: its border, then `images`, then each of `views` (its id, centre and
/// lines, in id order) moved to its centre, with its title block (`logos` under its lines), its symbol
/// in `projection` and its cells' text as [`block_text`] set it, which its band puts on top
/// ([`Assembly::finish`]). A view that would take the scene past a paper scene's limits is left out
/// and says why, and the views after it are still drawn when they fit. The views' labels join after
/// their annotations ([`Assembly::add_labels`]), so each keeps clear of them.
pub(super) fn assemble<D: Borrow<Drawn>>(
    record: &Sheet,
    projection: Projection,
    symbol_line_group: Option<LineGroup>,
    text: &Set,
    images: &[Group],
    logos: &[Item],
    views: impl Iterator<Item = (u64, Vec2, D)>,
) -> Result<Assembly> {
    let size_mm = record.sheet.size_mm().map_err(|e| bad(CMD, e.to_string()))?;
    let layout = record.border.as_ref().map(|border| border.layout(&record.sheet)).transpose().map_err(|e| bad(CMD, e.to_string()))?;
    let mut border = layout.as_ref().map_or_else(Vec::new, |layout| layout.paper(record.id));
    // The block sits on the border. It joins with the border (its text's fonts too), so no view takes
    // its records, and its band paints it over the views.
    let block = match (&record.title_block, &layout) {
        (Some(block), Some(layout)) => {
            let placed = block.layout(layout).map_err(|e| bad(CMD, e.to_string()))?;
            let mut group =
                solidcraft_doc::drawing::projection_symbol::title_block_paper_in_line_group(&placed, record.id, projection, symbol_line_group);
            group.items.splice(0..0, logos.iter().cloned());
            group.items.extend(text.runs.iter().cloned().map(Item::Text));
            Some(group)
        }
        _ => None,
    };
    // The frame's labels are the border's: its text follows the lines of the drawing border's own group,
    // which a sheet with a border always has.
    if let Some(first) = border.first_mut() {
        first.items.extend(text.frame.iter().cloned().map(Item::Text));
    }
    let fonts = text.fonts.clone();
    // Keep the border's bounds separate from each image's placed rectangle.
    let bounds_mm = border.iter().map(|group| group_bounds(group, &[])).fold(Aabb2::EMPTY, |all, one| all.union(&one));
    let border_object = SheetObject::on_paper(record.id, ObjectKind::DrawingBorder, bounds_mm, None);
    let image_objects = images.iter().filter_map(|group| SheetObject::on_paper(group.object, group.kind, group_bounds(group, &[]), None));
    let objects = border_object.into_iter().chain(image_objects).map(banded(DrawnFor::Sheet)).collect();
    border.extend_from_slice(images);
    border.extend(block);
    let records = border.iter().map(Group::records).fold(0usize, usize::saturating_add);
    let groups = border.into_iter().map(|group| (group.kind.band(DrawnFor::Sheet), group)).collect();
    let mut scene = Scene::new(size_mm, Vec::new());
    let alone = Scene::new(size_mm, Vec::with_capacity(1));
    // The block's fonts, each once: all they hold counts, as the table held none before.
    scene.add_fonts(fonts);
    let records = records.saturating_add(alone.font_records_beyond(&scene.fonts));
    let (states, around, beside, placed) = (Vec::new(), Vec::new(), BTreeMap::new(), BTreeMap::new());
    let (dimensions, notes, balloons) = (Vec::new(), Vec::new(), Vec::new());
    let (tags, sketches, fills) = (Vec::new(), Vec::new(), Vec::new());
    let mut assembly = Assembly {
        scene,
        groups,
        records,
        alone,
        states,
        around,
        beside,
        objects,
        placed,
        dimensions,
        notes,
        balloons,
        tags,
        sketches,
        fills,
        annotation_failures: Vec::new(),
        centres: Vec::new(),
        gap_obstacles: Default::default(),
    };
    let views: Vec<(u64, Vec2, D)> = views.collect();
    // Only when the sheet's views would exceed `MAX_RECORDS` do we decimate over-sampled polyline
    // runs (such as 720-segment torus silhouettes or collinear spline chords) to each view's paper
    // chord tolerance. Sheets that already fit within `MAX_RECORDS` stay byte-for-byte identical.
    let total_records =
        views.iter().filter_map(|(_, _, d)| d.borrow().group.as_ref().map(|g| g.records())).fold(assembly.records, usize::saturating_add);
    let compact_sheet = total_records > MAX_RECORDS;
    let (first_group, first_object) = (assembly.groups.len(), assembly.objects.len());
    let mut joined: Vec<ViewRun> = Vec::with_capacity(views.len());
    for (view, centre, drawn) in views {
        let (groups_before, objects_before) = (assembly.groups.len(), assembly.objects.len());
        let drawn: &Drawn = drawn.borrow();
        let mut status = drawn.status.clone();
        let (mut lines, mut records) = (None, None);
        if let Some(group) = &drawn.group {
            let compacted;
            let group = match drawn.chord_mm.filter(|_| compact_sheet) {
                Some(chord_mm) => {
                    compacted = simplify_view_group(group, chord_mm);
                    &compacted
                }
                None => group.as_ref(),
            };
            records = Some(group.records());
            match assembly.add(group, &drawn.fonts, centre, DrawnFor::View) {
                Ok(bounds) => {
                    lines = Some(bounds);
                    if let Some(frame) = drawn.frame {
                        assembly.placed.insert(view, (frame, centre));
                    }
                }
                Err(LeftOut::TooManyRecords) => {
                    // The counts show that the sheet is full, not that this view alone is too big.
                    status = Status::Failed(format!(
                        "its lines need {} records and the sheet already holds {} of a paper scene's {MAX_RECORDS}: put it on another sheet, or choose a smaller scale",
                        group.records(),
                        assembly.records
                    ));
                }
                // Named by the line it refuses, rather than a guess that another scale mends it.
                Err(LeftOut::Invalid(e)) => status = Status::Failed(refused_line(drawn, centre).unwrap_or(e)),
            }
        }
        let boundary_mm = drawn.boundary.map(|b| Aabb2 { min: b.min + centre, max: b.max + centre });
        assembly
            .objects
            .extend(SheetObject::on_paper(view, ObjectKind::View, lines.unwrap_or(Aabb2::EMPTY), boundary_mm).map(banded(DrawnFor::View)));
        assembly.around.push((centre, drawn.boundary));
        assembly.states.push(ViewState {
            view,
            status,
            stats: drawn.stats,
            why: drawn.why.clone(),
            label: None,
            hatches: drawn.hatches.clone(),
            records,
        });
        // What tells two views at one centre apart without their ids: what they drew.
        let bounds = lines.map_or([0.0; 4], |b| [b.min.y, b.min.x, b.max.y, b.max.x]);
        let key = [centre.y, centre.x, bounds[0], bounds[1], bounds[2], bounds[3], records.map_or(0.0, |n| n as f64)];
        joined.push(ViewRun { key, groups: assembly.groups.len() - groups_before, objects: assembly.objects.len() - objects_before });
    }
    paint_by_position(&mut assembly.groups, &mut assembly.objects, (first_group, first_object), &joined);
    Ok(assembly)
}

/// Reorders the views' groups and objects, which start at `first` in the runs `joined` gives, to
/// paint from the top of the sheet down, then left to right, and by what they drew where two share
/// a centre. The views arrive in id order, and ids are random: the same drawing made twice would
/// otherwise export two different files (#30857). Objects follow the groups, as a pick takes the
/// last of equal ones, which is the one painted last.
pub(super) fn paint_by_position(groups: &mut Vec<(u8, Group)>, objects: &mut Vec<(u8, SheetObject)>, first: (usize, usize), joined: &[ViewRun]) {
    let mut order: Vec<usize> = (0..joined.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&joined[a].key, &joined[b].key);
        // Top of the sheet first: the larger y.
        b[0].total_cmp(&a[0])
            .then_with(|| a[1..].iter().zip(&b[1..]).map(|(x, y)| x.total_cmp(y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal))
    });
    fn reorder<T>(items: &mut Vec<T>, first: usize, counts: impl Iterator<Item = usize>, order: &[usize]) {
        let mut own = items.split_off(first).into_iter();
        let mut runs: Vec<Option<Vec<T>>> = counts.map(|count| Some(own.by_ref().take(count).collect())).collect();
        items.extend(order.iter().flat_map(|&at| runs[at].take().unwrap_or_default()));
    }
    reorder(groups, first.0, joined.iter().map(|run| run.groups), &order);
    reorder(objects, first.1, joined.iter().map(|run| run.objects), &order);
}

// Existing private sketch admission cases use this adapter over the canonical Assembly.
#[cfg(test)]
pub(super) fn assemble_with_sketches<D: Borrow<Drawn>, K: Borrow<DrawnSketch>>(
    record: &Sheet,
    projection: Projection,
    images: &[Group],
    views: impl Iterator<Item = (u64, Vec2, D)>,
    sketches: impl Iterator<Item = (u64, K)>,
) -> Result<(Scene, Vec<ViewState>, Vec<SheetObject>, Vec<SketchState>)> {
    let mut assembly = assemble(record, projection, projection_symbol_line_group(record, LineGroup::DEFAULT), &Set::default(), images, &[], views)?;
    assembly.add_sketches(sketches, |_| 0.0);
    let sketches = std::mem::take(&mut assembly.sketches);
    let (scene, views, objects, _, _, _) = assembly.finish()?;
    Ok((scene, views, objects, sketches))
}

/// The box round what `group` draws: along its lines' paths and its text's outlines, in `fonts`,
/// and round its pictures.
pub(crate) fn group_bounds(group: &Group, fonts: &[Font]) -> Aabb2 {
    group.items.iter().fold(Aabb2::EMPTY, |bounds, item| bounds.union(&item_bounds(item, fonts)))
}

/// The box round what one item of a group paints, as [`group_bounds`] counts it: a text by its glyphs'
/// outlines in `fonts`, empty when its font isn't among them.
pub(crate) fn item_bounds(item: &Item, fonts: &[Font]) -> Aabb2 {
    let mut bounds = Aabb2::EMPTY;
    let mut add = |path: &[Seg2]| path.iter().for_each(|seg| bounds = bounds.union(&seg.bounds()));
    match item {
        Item::Stroke { path, .. } => add(path),
        Item::Fill { region } => region.loops().for_each(|ring| add(&ring.segs)),
        Item::Text(run) => {
            if let Some(font) = font_in(fonts, &run.font) {
                run.outlines(font).for_each(|ring| add(&ring.segs));
            }
        }
        Item::Picture(picture) => bounds = bounds.union(&picture.rect),
    }
    bounds
}

/// `group` moved `by` on paper: each point plus `by`, exactly, so the same lines moved to the same
/// centre are the same bytes however they got there. A piece far shorter than the paper can show
/// can have its ends rounded to one point by the shift: it is left out ([`shifted`]).
pub(crate) fn moved(group: &Group, by: Vec2) -> Group {
    let ring = |l: &Loop2| Loop2 { segs: shifted(&l.segs, by) };
    let items = group.items.iter().filter_map(|item| {
        Some(match item {
            Item::Stroke { path, closed, width_mm, pattern } => {
                let (path, closed) = moved_path(path, *closed, by)?;
                Item::Stroke { path, closed, width_mm: *width_mm, pattern: pattern.clone() }
            }
            Item::Fill { region } => Item::Fill { region: Region2 { outer: ring(&region.outer), holes: region.holes.iter().map(ring).collect() } },
            Item::Text(run) => Item::Text(TextRun { origin: run.origin + by, ..run.clone() }),
            Item::Picture(picture) => Item::Picture(Picture {
                rect: Aabb2 { min: picture.rect.min + by, max: picture.rect.max + by },
                clip: picture.clip.map(|clip| detail_window::moved(clip, by)),
                ..*picture
            }),
        })
    });
    Group { object: group.object, kind: group.kind, items: items.collect() }
}

/// The pieces of `path` moved `by`. A shift changes no radius, sweep, weight or degree, so a piece the
/// paper scene takes ([`Seg2Geom::check`]) but refuses once moved, however large the limit, had its
/// points rounded to one point: it is left out. Any other piece is kept for the scene to judge.
pub(super) fn shifted(path: &[Seg2], by: Vec2) -> Vec<Seg2> {
    // A shift keeps an arc's radius and angles: no turn, no mirror.
    let moved = |seg: &Seg2| seg.mapped(|p| p + by, ArcMap::turn(0.0, false));
    // The moved piece first: a good piece passes it, so one check is all it costs.
    let collapsed = |was: &Seg2, now: &Seg2| now.check(f64::MAX).is_err() && was.check(MAX_COORDINATE_MM).is_ok();
    path.iter().map(|was| (was, moved(was))).filter(|(was, now)| !collapsed(was, now)).map(|(_, now)| now).collect()
}

/// A stroke's `path` moved `by` ([`shifted`]) and whether it closes: nothing when the shift left out
/// all its pieces, and open when it left a closed path one straight line, which never closes on itself.
pub(super) fn moved_path(path: &[Seg2], closed: bool, by: Vec2) -> Option<(Vec<Seg2>, bool)> {
    let kept = shifted(path, by);
    if kept.is_empty() && !path.is_empty() {
        return None;
    }
    let closed = closed && (kept.len() == path.len() || !matches!(kept.as_slice(), [Seg2::Line { .. }]));
    Some((kept, closed))
}

/// The first line of view `drawn` the sheet can't take once moved to `centre`, named by what drew it,
/// and why ([`check_path`]); none when the sheet takes every stroke or nothing owns the one refused.
pub(super) fn refused_line(drawn: &Drawn, centre: Vec2) -> Option<String> {
    let (group, owners) = (drawn.group.as_deref()?, drawn.owners.as_deref()?);
    let (at, why) = group.items.iter().enumerate().find_map(|(at, item)| {
        let Item::Stroke { path, closed, .. } = item else { return None };
        let (path, closed) = moved_path(path, *closed, centre)?;
        check_path(&path, closed).err().map(|why| (at, why))
    })?;
    let (shown, source) = owners.items.get(at).copied().flatten()?;
    let body = owners.bodies.get(shown).map_or("a body", |b| b.body.as_str());
    let line = match source {
        Source::Edge { edge, .. } => format!("{body}'s edge {edge}"),
        Source::Silhouette { face } => format!("the silhouette of {body}'s face {face}"),
    };
    Some(format!("{line} can't be drawn on the sheet: {why}"))
}

/// The text cells of sheet `sheet` of `d` as `s`'s design shows them ([`title_block_text::shown`]).
pub(super) fn cell_texts(s: &Session, d: &Drawing, sheet: u64) -> Vec<CellText> {
    let Some(at) = d.sheets.iter().position(|x| x.id == sheet && x.title_block.is_some()) else { return Vec::new() };
    let state = s.model.state();
    title_block_text::shown(s, &mut Tree::new(&s.doc, &state), d, at)
}

/// Sheet `record`'s title block text, its cells as `cells` gives them, set on paper in `lettering`'s
/// font and language: nothing without a block. Also whether a text waits for a font to fall back
/// to, which only the window's sheet leaves to the search's thread (`wait` false).
pub(super) fn block_text(record: &Sheet, lettering: &Lettering, cells: &[CellText], wait: bool) -> Result<(Set, bool)> {
    let fonts = PaperFonts::new(&lettering.font, &lettering.language, wait);
    let (mut set, mut pending) = match (&record.title_block, record.title_block_layout().map_err(|e| bad(CMD, e.to_string()))?) {
        (Some(block), Some(placed)) => {
            let laid = title_block_text::lay(block, &placed, &fonts, cells);
            (laid.set(), laid.pending)
        }
        _ => (Set::default(), false),
    };
    // The frame's labels go with the border, which a sheet has with no title block.
    if let Some(border) = &record.border {
        let layout = border.layout(&record.sheet).map_err(|e| bad(CMD, e.to_string()))?;
        let laid = title_block_text::lay_frame(&layout, &fonts);
        let frame = laid.set();
        (set.frame, pending) = (frame.runs, pending || laid.pending);
        set.fonts.extend(frame.fonts);
    }
    Ok((set, pending))
}

/// The tables of sheet `record` of `d`, read from `s`'s design and measured in `lettering`'s font
/// and language, as [`block_text`] sets the block's text; `wait` as there.
pub(super) fn sheet_tables(s: &Session, d: &Drawing, record: &Sheet, lettering: &Lettering, wait: bool) -> SheetTables {
    crate::drawing_table_paper::sheet_tables(s, d, record, &PaperFonts::new(&lettering.font, &lettering.language, wait))
}

/// Sheet `sheet` of `d`.
pub(super) fn sheet_of(d: &Drawing, sheet: u64) -> Result<&Sheet> {
    d.sheets.iter().map(|s| &**s).find(|s| s.id == sheet).ok_or_else(|| bad(CMD, format!("the drawing has no sheet {}", ids::encode(sheet))))
}

/// The views on sheet `sheet` of `d`, one of `s`'s design's drawings, in id order, each as it draws
/// ([`DrawnView`]: with what `s`'s design hides, for a view that shows only what the design shows)
/// and with its centre.
pub(crate) fn views_on(s: &Session, d: &Drawing, sheet: u64) -> Result<Vec<(u64, DrawnView, Vec2)>> {
    Ok(resolved_on(d, sheet)?.into_iter().map(|(id, view, centre)| (id, DrawnView::of(s, d, view), centre)).collect())
}

/// The views on sheet `sheet` of `d`, in id order, each with its settings resolved and its centre.
pub(super) fn resolved_on(d: &Drawing, sheet: u64) -> Result<Vec<(u64, ResolvedView, Vec2)>> {
    let fail = |e: DocError| bad(CMD, e.to_string());
    let mut on: Vec<u64> = d.views.iter().filter(|v| v.sheet == sheet).map(|v| v.id).collect();
    on.sort_unstable();
    on.into_iter()
        .map(|id| -> Result<(u64, ResolvedView, Vec2)> { Ok((id, d.resolve_view(id).map_err(fail)?, d.view_centre(id).map_err(fail)?)) })
        .collect()
}

/// The symbols placed on sheet `sheet` of `d` and on its views, in id order. A placement whose
/// definition is missing is left out: the drawing's rules name it.
pub(super) fn symbols_on(d: &Drawing, sheet: u64) -> Vec<SymbolMark> {
    let mut on: Vec<SymbolMark> = d
        .placed_symbols
        .iter()
        .filter(|placed| d.sheet_of(&placed.anchor).and_then(|at| d.sheets.get(at)).is_some_and(|one| one.id == sheet))
        .filter_map(|placed| {
            let symbol = d.symbols.iter().find(|symbol| symbol.id == placed.symbol)?;
            let line_group = match placed.anchor.view() {
                Some(view) => d.resolve_view(view).ok()?.line_group.value,
                None => d.sheets.iter().find(|one| one.id == sheet)?.line_group.unwrap_or(d.line_group),
            };
            Some(SymbolMark { placed: placed.clone(), symbol: symbol.clone(), line_group })
        })
        .collect();
    on.sort_unstable_by_key(|mark| mark.placed.id);
    on
}

/// The sketches on sheet `sheet`: its own, and its views' (drawn through their view).
pub(super) fn sketches_on(d: &Drawing, sheet: u64) -> Vec<&Arc<SheetSketch>> {
    let mut on: Vec<_> = d.sketches.iter().filter(|record| d.sketch_sheet(record) == Some(sheet)).collect();
    on.sort_unstable_by_key(|record| record.id);
    on
}

pub(super) fn fills_on(d: &Drawing, sheet: u64) -> Vec<&Arc<SketchFill>> {
    let on: BTreeSet<_> = sketches_on(d, sheet).into_iter().map(|sketch| sketch.id).collect();
    let mut fills: Vec<_> = d.fills.iter().filter(|fill| on.contains(&fill.sketch)).collect();
    fills.sort_unstable_by_key(|fill| fill.id);
    fills
}

/// `e`'s message without the command's name: a view's reason in a sheet scene.
pub(super) fn reason(e: EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    }
}
