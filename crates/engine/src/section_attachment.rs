//! Resolve a pick once, then follow only its exact definition and placement. No camera,
//! visibility, face index or nearest-point search participates in a rebuild.
use crate::Session;
use crate::schema::section::SectionReference;
use cad_values::Plane;
use solidcraft_doc::saved_sections::{SavedSectionPlane, SectionGeometry as Geometry, SectionSupport};
use solidcraft_doc::{Mat, ModelBody, construct, expr::Kind, joints, map_plane, naming};
use solidcraft_geom::prelude::*;

fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

fn topology(body: &ModelBody, geometry: &Geometry) -> Option<Plane> {
    let axis = |(origin, dir)| Plane::from_normal(origin, construct::canonical_dir(dir));
    match geometry {
        Geometry::Face(name) | Geometry::Bore(name) => {
            let names = naming::face_names(body);
            let i = unique(names.iter().enumerate().filter(|(_, n)| naming::strip_piece(n) == naming::strip_piece(name)))?.0;
            if name.is_empty() || names.get(i)? != name || !naming::face_name_exact(body, i) {
                return None;
            }
            if matches!(geometry, Geometry::Face(_)) {
                return body.body.face_plane(i);
            }
            let surface = solidcraft_kernel::face_surface(&body.body, i).filter(|s| !s.is_lemon())?;
            axis(solidcraft_kernel::datum::surface_axis(surface).ok()?)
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

impl Session {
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
                    if b.body.face_plane(*face).is_some() { Geometry::Face(name) } else { Geometry::Bore(name) }
                } else if let SectionReference::Edge { edge, .. } = pick {
                    Geometry::Edge(naming::edge_names(b).get(*edge)?.clone())
                } else {
                    return None;
                };
                SectionSupport { feature: b.feature, component, path, output: Some(own), geometry, label: body.clone() }
            }
        };
        let frame = self.section_support_frame(&support)?;
        Some((support, frame))
    }

    fn section_support_frame(&self, support: &SectionSupport) -> Option<Mat> {
        let doc = self.placed_document();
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

    fn update_section_plane(&self, plane: &mut SavedSectionPlane) -> Option<()> {
        let a = plane.attachment.as_mut()?;
        a.stale = true;
        let frame = self.section_support_frame(&a.support)?;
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

    pub(crate) fn refresh_section_attachments(&mut self) {
        let mut changes = Vec::new();
        for (i, saved) in self.doc.saved_sections.iter().enumerate() {
            for (j, p) in saved.planes.iter().enumerate().filter(|(_, p)| p.attachment.is_some()) {
                let mut next = p.clone();
                self.update_section_plane(&mut next);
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

    pub(crate) fn sync_section_sources(&mut self) {
        for (&slot, &(saved, plane)) in &self.section_sources {
            let Some((origin, normal)) = self.saved_section_plane(saved, plane).map(|p| (p.origin, p.normal)) else { continue };
            if let Some(c) = self.section.iter_mut().chain(&mut self.section_hidden).find(|c| c.id == slot) {
                c.origin = origin;
                c.normal = normal;
            }
        }
    }
}
