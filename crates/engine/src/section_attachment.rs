//! Resolve a pick once, then follow only its exact definition and placement. No camera,
//! visibility, face index or nearest-point search participates in a rebuild.
use crate::Session;
use crate::schema::section::SectionReference;
use cad_values::Plane;
use solidcraft_doc::saved_sections::{SavedSectionPlane, SectionGeometry as Geometry, SectionSupport};
use solidcraft_doc::{Document, Mat, ModelBody, construct, expr::Kind, joints, map_plane, naming};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::SketchPlane;

fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

/// The face called `name`, when only one can be meant. A whole face that was split since has no such
/// face: any of its pieces could be. A face that was a piece already when it was picked (one step of
/// a lip, one side of a slotted top) has a name of its own, from the faces around that piece, and is
/// found by it until it is split again; pieces only a number tells apart are not.
fn named_face(names: &[String], name: &str) -> Option<usize> {
    let stem = naming::strip_piece(name);
    let piece = stem != name && name.ends_with(']');
    let same = |n: &str| {
        if piece { n.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('#')) } else { naming::strip_piece(n) == stem }
    };
    let i = unique(names.iter().enumerate().filter(|(_, n)| same(n)))?.0;
    (!name.is_empty() && names.get(i)? == name).then_some(i)
}

fn topology(body: &ModelBody, geometry: &Geometry) -> Option<Plane> {
    let axis = |(origin, dir)| Plane::from_normal(origin, construct::canonical_dir(dir));
    match geometry {
        Geometry::Face(name) | Geometry::Bore(name) => {
            let i = named_face(&naming::face_names(body), name).filter(|&i| naming::face_name_exact(body, i))?;
            if matches!(geometry, Geometry::Face(_)) {
                return body.body.face_plane(i);
            }
            let surface = solidcraft_kernel::face_surface(&body.body, i).filter(|s| !s.is_lemon());
            if let Some(line) = surface.and_then(|s| solidcraft_kernel::datum::surface_axis(s).ok()) {
                return axis(line);
            }
            // A flat face with no construction plane, as a shell, lip, rest or snap fit leaves:
            // its surface as it is now, facing out of the body.
            match body.body.sketch_plane_of_face(i) {
                SketchPlane::Flat(plane) => Some(plane),
                _ => None,
            }
        }
        Geometry::Edge(name) => {
            let names = naming::edge_names(body);
            let stem = naming::strip_edge_piece(name);
            let i = unique(names.iter().enumerate().filter(|(_, n)| naming::strip_edge_piece(n) == stem))?.0;
            if name.is_empty() || names.get(i)? != name {
                return None;
            }
            let faces = body.body.topology().edge_faces(i);
            if faces.is_empty() || faces.iter().any(|&face| !naming::face_name_exact(body, face)) {
                return None;
            }
            axis(construct::line_of_edge(body, i).ok()?)
        }
        _ => None,
    }
}

/// `e` with `unit` (`scale` mm) written after its bare lengths, so that every reader gives it the
/// same length whatever unit the design is in: `1/4` is `(1/4) * 1 in` and `p + 1/8` is
/// `p + 1/8 in`. `None` where a bare number has no place for the unit (`max(p, 1/4)`), whatever
/// the parameters are now.
fn with_unit(doc: &Document, e: &str, unit: &str, scale: f64) -> Option<String> {
    use solidcraft_doc::expr;
    let e = expr::without_formula_marker(expr::definition(e).map_or(e, |(_, rhs)| rhs)).trim();
    if expr::is_literal(e) {
        return Some(if expr::is_bare_number(e) { format!("{e} {unit}") } else { e.to_string() });
    }
    let values = doc.evaluation_values();
    let look = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{name}`")));
    let text = if expr::eval_with(e, &look).ok()?.unitless() {
        format!("({e}) * 1 {unit}")
    } else {
        expr::with_unit_on_added_numbers(e, unit, scale, &look).unwrap_or_else(|| e.to_string())
    };
    (text.len() <= 4096 && expr::length_needs_no_unit(&text, &look)).then_some(text)
}

/// The length `e` typed in this design, with the design's unit written in where that is not mm: a
/// text that is kept is read again with its bare numbers in mm. `None`: the unit can't be written
/// ([`with_unit`]).
fn kept_length(doc: &Document, e: &str) -> Option<String> {
    use solidcraft_doc::expr;
    let typed = doc.with_design_unit(e, Kind::Length);
    let unit = expr::length_unit_or_mm(&doc.units);
    let scale = expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
    if scale == 1.0 { Some(typed) } else { with_unit(doc, &typed, unit, scale) }
}

impl Session {
    /// A length kept as text, such as a followed section's offset, to be typed again: one saved without
    /// a unit is in `unit` (mm, or the unit of the parameter that holds it), which a design in
    /// another unit has to be told. Where the unit has no place in the formula, its lengths are
    /// written as numbers of that unit instead ([`solidcraft_doc::expr::in_numbers_of`]).
    pub fn kept_length_text(&self, kept: &str, unit: &str) -> String {
        use solidcraft_doc::expr;
        let unit = expr::length_unit_or_mm(unit);
        if expr::length_unit_or_mm(&self.doc.units) == unit {
            return kept.to_string();
        }
        let scale = expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
        let values = self.doc.evaluation_values();
        let look = |name: &str| values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{name}`")));
        with_unit(&self.doc, kept, unit, scale)
            .or_else(|| expr::in_numbers_of(expr::without_formula_marker(kept).trim(), unit, scale, &look))
            .unwrap_or_else(|| kept.to_string())
    }

    /// A length typed in a window for a command that reads its bare numbers in mm, with the design's
    /// unit written in: `p + 1/8` is `p + 1/8 in` in an inch design. A text that defines a parameter
    /// (`gap = 1/4`) still does. `None` where the unit has no place; a text that can't be read is
    /// left for the command to report.
    pub fn typed_length_text(&self, typed: &str) -> Option<String> {
        use solidcraft_doc::expr;
        let (name, length) = expr::definition(typed).map_or((None, typed), |(name, rhs)| (Some(name), rhs));
        if Document::eval_as_features(&self.doc.evaluation_values(), length, Kind::Length).is_err() {
            return Some(typed.to_string());
        }
        let kept = kept_length(&self.doc, length)?;
        Some(name.map_or_else(|| kept.clone(), |name| format!("{name} = {kept}")))
    }

    pub fn saved_section_plane(&self, saved: u64, plane: u64) -> Option<&SavedSectionPlane> {
        if saved == 0 {
            return None;
        }
        let section = unique(self.doc.saved_sections.iter().filter(|s| s.id == saved))?;
        unique(section.planes.iter().filter(|p| p.id == plane))
    }

    /// The same resolver serves the dialog's replacement preview and the command.
    pub fn section_support(&self, pick: &SectionReference) -> Option<(SectionSupport, Mat)> {
        let st = self.model.state();
        let support = match pick {
            SectionReference::Named(_) => return None,
            SectionReference::Saved { saved, plane } => self.saved_section_plane(*saved, *plane)?.attachment.as_ref()?.support.clone(),
            SectionReference::Construction { feature, path } => {
                let f = self.doc.feature(*feature)?;
                let geometry = match st.construct.iter().find(|c| c.feature == *feature)?.geom {
                    construct::ConstructGeom::Plane(_) => Geometry::Plane,
                    construct::ConstructGeom::Axis { .. } => Geometry::Axis,
                    _ => return None,
                };
                SectionSupport { feature: *feature, component: f.component, path: path.clone(), output: None, geometry, label: f.name.clone() }
            }
            SectionReference::Face { body, .. } | SectionReference::Edge { body, .. } => {
                let (_, own, component, path, _) =
                    unique(self.placed_document().body_frames_with_source(&st).into_iter().filter(|(world, ..)| world == body))?;
                let b = st.body(&own)?;
                let geometry = if let SectionReference::Face { face, .. } = pick {
                    let name = naming::face_names(b).get(*face)?.clone();
                    // The kind is settled by the pick and kept: a construction plane and the
                    // face's surface can have different axes, or face opposite ways.
                    if b.body.face_plane(*face).is_some() { Geometry::Face(name) } else { Geometry::Bore(name) }
                } else if let SectionReference::Edge { edge, .. } = pick {
                    Geometry::Edge(naming::edge_names(b).get(*edge)?.clone())
                } else {
                    return None;
                };
                SectionSupport { feature: b.feature, component, path, output: Some(own), geometry, label: body.clone() }
            }
        };
        let frame = self.section_support_frame(&self.placed_document(), &support)?;
        Some((support, frame))
    }

    /// The pick that gives `support` by itself, where a saved section gave it so far
    /// ([`SectionReference::Saved`]). `None` where the design has it no more, or not only once.
    pub fn section_support_pick(&self, support: &SectionSupport) -> Option<SectionReference> {
        let pick = match &support.geometry {
            Geometry::Plane | Geometry::Axis => SectionReference::Construction { feature: support.feature, path: support.path.clone() },
            Geometry::Face(name) | Geometry::Bore(name) | Geometry::Edge(name) => {
                let st = self.model.state();
                let (body, own, ..) =
                    unique(self.placed_document().body_frames_with_source(&st).into_iter().filter(|(_, own, component, path, _)| {
                        *component == support.component
                            && *path == support.path
                            && support.output.as_ref().is_none_or(|key| key == own)
                            && st.body(own).is_some_and(|b| b.feature == support.feature)
                    }))?;
                let b = st.body(&own)?;
                let at = |names: &[String]| unique(names.iter().enumerate().filter(|(_, n)| *n == name)).map(|(i, _)| i);
                if matches!(support.geometry, Geometry::Edge(_)) {
                    SectionReference::Edge { body, edge: at(&naming::edge_names(b))? }
                } else {
                    SectionReference::Face { body, face: at(&naming::face_names(b))? }
                }
            }
        };
        let (found, _) = self.section_support(&pick)?;
        (found.geometry == support.geometry).then_some(pick)
    }

    /// The support's frame with the parts placed as `doc` has them: the design itself, or the
    /// design as it is shown ([`Session::placed_document`]).
    fn section_support_frame(&self, doc: &Document, support: &SectionSupport) -> Option<Mat> {
        let placement = doc.path_transform(support.component, &support.path)?;
        let st = self.model.state();
        let base = match &support.geometry {
            Geometry::Plane | Geometry::Axis => {
                let f = doc.feature(support.feature)?;
                if f.component != support.component || f.suppressed {
                    return None;
                }
                let datum = st.construct.iter().find(|c| c.feature == support.feature)?;
                let local = match (&support.geometry, &datum.geom) {
                    (Geometry::Plane, construct::ConstructGeom::Plane(p)) => *p,
                    (Geometry::Axis, construct::ConstructGeom::Axis { origin, dir }) => Plane::from_normal(*origin, *dir)?,
                    _ => return None,
                };
                map_plane(&placement, &local)?
            }
            geometry => {
                let body = unique(st.bodies.iter().filter(|b| {
                    b.feature == support.feature
                        && doc.model_body_component(b) == support.component
                        && support.output.as_ref().is_none_or(|key| key == &b.name)
                }))?;
                map_plane(&doc.placed_body_frame(body, &placement), &topology(body, geometry)?)?
            }
        };
        joints::frame_of(base.origin, base.normal(), Some(base.x))
    }

    pub fn section_support_label(&self, support: &SectionSupport) -> String {
        let mut label = match &support.geometry {
            Geometry::Plane | Geometry::Axis => self.doc.feature(support.feature).map(|f| f.name.clone()).unwrap_or_else(|| support.label.clone()),
            Geometry::Face(name) | Geometry::Bore(name) | Geometry::Edge(name) => format!("{} · {name}", support.label),
        };
        for id in &support.path {
            label.push_str(" · ");
            if let Some(o) = self.doc.occurrences.iter().find(|o| o.id == *id) {
                label.push_str(&o.name);
            } else {
                label.push_str(&format!("#{id}"));
            }
        }
        label
    }

    fn update_section_plane(&self, doc: &Document, plane: &mut SavedSectionPlane) -> Option<()> {
        let a = plane.attachment.as_mut()?;
        a.stale = true;
        let frame = self.section_support_frame(doc, &a.support)?;
        let (base, _) = a.placed(&frame)?;
        let depth = self.doc.eval(&a.offset, Kind::Length).ok()?;
        let cut = base.offset(-depth);
        if !cut.origin.is_finite() || !cut.normal().is_finite() {
            return None;
        }
        plane.origin = cut.origin;
        plane.normal = if a.flip { -cut.normal() } else { cut.normal() };
        a.last_support = frame;
        a.stale = false;
        Some(())
    }

    /// Whether parts can be shown elsewhere than the design places them: a move not captured
    /// yet, an exploded view or a previewed motion.
    fn shows_moved_parts(&self) -> bool {
        !self.pending_moves.is_empty() || self.pending_poses.is_some()
    }

    /// Saved planes where the view shows them. The design keeps an attached plane by its own
    /// placements; the view carries it with a support shown elsewhere, whose frame is then
    /// `last_support`.
    pub fn shown_section_planes(&self, mut planes: Vec<SavedSectionPlane>) -> Vec<SavedSectionPlane> {
        if self.shows_moved_parts() && planes.iter().any(|p| p.attachment.is_some()) {
            let shown = self.placed_document();
            for p in &mut planes {
                self.update_section_plane(&shown, p);
            }
        }
        planes
    }

    /// The other way round: planes placed where the view shows them, as the design keeps them.
    pub(crate) fn kept_section_planes(&self, mut planes: Vec<SavedSectionPlane>) -> Vec<SavedSectionPlane> {
        if self.shows_moved_parts() {
            for p in &mut planes {
                self.update_section_plane(&self.doc, p);
            }
        }
        planes
    }

    /// Saved planes follow the design's own placements, never what only the view shows: showing
    /// an exploded view must not change the design. The cuts on show follow the view.
    pub(crate) fn refresh_section_attachments(&mut self) {
        let mut changes = Vec::new();
        for (i, saved) in self.doc.saved_sections.iter().enumerate() {
            for (j, p) in saved.planes.iter().enumerate().filter(|(_, p)| p.attachment.is_some()) {
                let mut next = p.clone();
                self.update_section_plane(&self.doc, &mut next);
                if next != *p {
                    changes.push((i, j, next));
                }
            }
        }
        for (i, j, next) in changes {
            if let Some(p) = self.doc_mut().saved_sections.get_mut(i).and_then(|s| s.planes.get_mut(j)) {
                *p = next;
            }
        }
        self.sync_section_sources();
    }

    /// Put the attached cuts on show where the view shows their supports.
    pub(crate) fn sync_section_sources(&mut self) {
        let (slots, planes): (Vec<u64>, Vec<SavedSectionPlane>) =
            self.section_sources.iter().filter_map(|(&slot, &(saved, plane))| Some((slot, self.saved_section_plane(saved, plane)?.clone()))).unzip();
        for (slot, p) in slots.into_iter().zip(self.shown_section_planes(planes)) {
            if let Some(c) = self.section.iter_mut().chain(&mut self.section_hidden).find(|c| c.id == slot) {
                c.origin = p.origin;
                c.normal = p.normal;
            }
        }
    }
}
