//! Identification colours, independent of materials and appearances.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Document, ModelBody};

/// A uniform tint covers more specific choices without deleting them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tint {
    pub color: [u8; 3],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uniform: bool,
}

/// Which name on a feature owns the body. An older editor updates these names on rename
/// even though it cannot update the identification section.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Output {
    Body(usize),
    Kept(usize),
    Split(usize),
    Member(String),
}

type BodySlot = (u64, Output);

/// Saved choices for Component Colors. Only a modelling view reads these.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentificationColors {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bodies: BTreeMap<String, Tint>,
    /// Read once on open. The writer derives fresh slots from the current pins.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    slots: BTreeMap<String, BodySlot>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<u64, [u8; 3]>,
    /// Components whose own identification colour extends to their children, and whether
    /// it is uniform. Older component colours still apply only to directly owned bodies.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assemblies: BTreeMap<u64, bool>,
    /// The design root has no component record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<Tint>,
}

/// The identification colours someone set that show on a body. Never an automatic palette colour.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdentificationMarks {
    /// The mark of the whole body: its own, its component's or the design root's.
    pub body: Option<Tint>,
    /// Faces of the body's B-rep with a mark of their own, which goes before `body`, by index.
    pub faces: Vec<(usize, [u8; 3])>,
}

impl IdentificationMarks {
    pub fn is_empty(&self) -> bool {
        self.body.is_none() && self.faces.is_empty()
    }
}

impl IdentificationColors {
    pub fn is_empty(&self) -> bool {
        self.root.is_none() && self.bodies.is_empty() && self.features.is_empty() && self.assemblies.is_empty()
    }
}

/// Automatic colours select this palette in creation order; cycling uses the same order. It lives
/// in `solidcraft-color` so the view's other identification colours (Surface Types) share it.
pub use solidcraft_color::IDENTIFICATION_PALETTE as PALETTE;

/// Select a colour in creation order, wrapping at the end of the palette.
pub fn automatic_color(index: u64) -> [u8; 3] {
    PALETTE.get((index % PALETTE.len() as u64) as usize).copied().unwrap_or([230, 161, 92])
}

pub fn next_color(color: [u8; 3]) -> [u8; 3] {
    let index = PALETTE.iter().position(|c| *c == color).map_or(0, |i| (i + 1) % PALETTE.len());
    PALETTE.get(index).copied().unwrap_or([230, 161, 92])
}

impl Document {
    pub fn component_identification_color(&self, id: u64) -> [u8; 3] {
        self.components.iter().enumerate().find(|(_, c)| c.id == id).map_or_else(
            || automatic_color(0),
            |(position, c)| c.identification_color.unwrap_or_else(|| automatic_color(c.identification_color_index.unwrap_or(position as u64))),
        )
    }

    /// Record the owner only for coloured bodies, in one pass over the pinned names.
    pub fn write_identification_slots(&self, value: &mut serde_json::Value) -> serde_json::Result<()> {
        let colors = &self.identification.bodies;
        if colors.is_empty() {
            return Ok(());
        }
        let mut slots = BTreeMap::new();
        for f in &self.features {
            if let crate::FeatureKind::FrameMember { names, .. } = &f.kind {
                for (line, name) in names {
                    if colors.contains_key(name) {
                        slots.insert(name, (f.id, Output::Member(line.clone())));
                    }
                }
            }
            for (names, output) in
                [(&f.body_names, Output::Body as fn(usize) -> Output), (&f.kept_names, Output::Kept), (&f.split_names, Output::Split)]
            {
                for (i, name) in names.iter().enumerate() {
                    if colors.contains_key(name) {
                        slots.entry(name).or_insert_with(|| (f.id, output(i)));
                    }
                }
            }
        }
        if !slots.is_empty()
            && let Some(section) = value.get_mut("identification").and_then(serde_json::Value::as_object_mut)
        {
            section.insert("slots".into(), serde_json::to_value(slots)?);
        }
        Ok(())
    }

    /// Rebuild the map simultaneously, so renaming A to B and reusing A cannot move
    /// the mark to the wrong body. A deleted output has no successor.
    pub(crate) fn restore_identification_names(&mut self) {
        let slots = std::mem::take(&mut self.identification.slots);
        if slots.is_empty() {
            return;
        }
        let features: BTreeMap<_, _> = self.features.iter().map(|f| (f.id, f)).collect();
        let colors = std::mem::take(&mut self.identification.bodies);
        for (old, tint) in colors {
            let Some((id, output)) = slots.get(&old) else {
                self.identification.bodies.insert(old, tint);
                continue;
            };
            let Some(f) = features.get(id) else { continue };
            let name = match output {
                Output::Body(i) => f.body_names.get(*i),
                Output::Kept(i) => f.kept_names.get(*i),
                Output::Split(i) => f.split_names.get(*i),
                Output::Member(line) => match &f.kind {
                    crate::FeatureKind::FrameMember { names, .. } => names.get(line),
                    _ => None,
                },
            };
            if let Some(name) = name.filter(|n| !n.is_empty()) {
                self.identification.bodies.insert(name.clone(), tint);
            }
        }
    }

    pub fn identification_body(&self, name: &str) -> Option<Tint> {
        self.identification.bodies.get(name).copied()
    }

    pub fn identification_feature(&self, id: u64) -> Option<Tint> {
        self.identification.features.get(&id).map(|&color| Tint { color, uniform: false })
    }

    pub fn identification_component(&self, id: u64) -> Option<Tint> {
        let colors = &self.identification;
        if id == 0 {
            return colors.root;
        }
        let color = self.components.iter().find(|c| c.id == id)?.identification_color?;
        Some(Tint { color, uniform: colors.assemblies.get(&id) == Some(&true) })
    }

    /// The nearest explicit colour wins unless an ancestor requests a uniform colour.
    /// A component definition shares the choice across all its placements.
    pub fn identification_tint(&self, body: &ModelBody) -> Tint {
        self.identification_mark(body).unwrap_or_else(|| Tint { color: self.component_identification_color(body.component), uniform: false })
    }

    /// The colours someone set that show on `body`, for whatever keeps the usual finish of the
    /// rest: [`Self::identification_tint`] and [`Self::identification_faces`] without the
    /// automatic component colours.
    pub fn identification_marks(&self, body: &ModelBody) -> IdentificationMarks {
        IdentificationMarks { body: self.identification_mark(body), faces: self.identification_faces(body) }
    }

    /// [`Self::identification_tint`], or nothing where only an automatic colour is left.
    fn identification_mark(&self, body: &ModelBody) -> Option<Tint> {
        let colors = &self.identification;
        let mut tint = self.identification_body(body.definition_name());
        if colors.assemblies.is_empty() && colors.root.is_none() {
            return tint.or_else(|| {
                let own = self.components.iter().find(|c| c.id == body.component)?;
                Some(Tint { color: own.identification_color?, uniform: false })
            });
        }
        let mut id = body.component;
        // Bound the walk even for a damaged component tree.
        for _ in 0..self.components.len().min(1000) {
            if id == 0 {
                break;
            }
            let Some(component) = self.components.iter().find(|c| c.id == id) else { break };
            let scope = colors.assemblies.get(&id);
            let uniform = scope == Some(&true);
            if let Some(color) = component.identification_color
                && (uniform || (tint.is_none() && (id == body.component || scope.is_some())))
            {
                tint = Some(Tint { color, uniform });
            }
            if colors.assemblies.is_empty() {
                break;
            }
            id = component.parent;
        }
        if let Some(root) = colors.root
            && (root.uniform || tint.is_none())
        {
            return Some(root);
        }
        tint
    }

    /// Follow the exact maker of each B-rep face through trims and splits. A pattern or
    /// mirror can colour its copies explicitly, otherwise they keep their source colour.
    pub fn identification_faces(&self, body: &ModelBody) -> Vec<(usize, [u8; 3])> {
        let features = &self.identification.features;
        if features.is_empty() || body.body.is_mesh() || self.identification_tint(body).uniform {
            return Vec::new();
        }
        let names = crate::naming::names(body);
        names
            .faces
            .iter()
            .enumerate()
            .filter_map(|(index, name)| {
                if !names.verified(index) {
                    return None;
                }
                let color = |name: &str| {
                    if name.contains("@F")
                        && let Ok(parsed) = crate::persistent_name::FaceName::parse(name)
                    {
                        // Walk from the outermost copy back to its seed. A split's
                        // neighbouring faces are not part of this chain.
                        for suffix in parsed.suffixes.iter().rev() {
                            if let crate::persistent_name::Suffix::Copy { feature, .. } = suffix
                                && let Some(color) = features.get(&feature.0)
                            {
                                return Some(*color);
                            }
                        }
                    }
                    features.get(&crate::persistent_name::made_by(name)?).copied()
                };
                let tint = color(name)?;
                // A merged face may span several machining steps. Never apply one
                // step's colour across another step's unmarked or differently marked area.
                if names.info.get(index)?.aliases.iter().any(|alias| color(alias) != Some(tint)) {
                    return None;
                }
                Some((index, tint))
            })
            .collect()
    }

    /// Fill older records in stored order and repair stale counters without changing saved indices.
    pub(crate) fn normalise_component_color_indices(&mut self) -> crate::Result<()> {
        let mut next = self.next_component_color_index;
        for component in &self.components {
            if let Some(index) = component.identification_color_index {
                next = next.max(index.checked_add(1).ok_or_else(|| crate::DocError::Invalid("component colour sequence exhausted".into()))?);
            }
        }
        for component in &mut self.components {
            if component.identification_color_index.is_none() {
                let following = next.checked_add(1).ok_or_else(|| crate::DocError::Invalid("component colour sequence exhausted".into()))?;
                component.identification_color_index = Some(next);
                next = following;
            }
        }
        self.next_component_color_index = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_copies_inherit_the_nearest_coloured_copy_before_the_source() {
        use cad_values::Vec3;

        let mut doc = Document::default();
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap();
        let mut body = ModelBody::new("Copy".into(), solid, 3);
        // A copy of a copy, then a split. The neighbouring copy identifies the piece only.
        let mut names: Vec<_> = (0..body.body.face_count()).map(|i| format!("F6:face:{i}")).collect();
        names[0] = "F1:top@F2.1@F3.1#[F4:side@F5.1]".into();
        body.names = crate::naming::NameCell::known(names.into());
        let (source, inner, outer) = ([100, 100, 100], [200, 0, 0], [0, 0, 200]);
        doc.identification.features = BTreeMap::from([(1, source), (2, inner), (3, outer), (5, [0, 200, 0])]);
        assert_eq!(doc.identification_faces(&body), [(0, outer)]);
        doc.identification.features.remove(&3);
        assert_eq!(doc.identification_faces(&body), [(0, inner)]);
        doc.identification.features.remove(&2);
        assert_eq!(doc.identification_faces(&body), [(0, source)]);
        doc.identification.features.remove(&1);
        assert!(doc.identification_faces(&body).is_empty());
    }

    #[test]
    fn marks_are_the_colours_someone_set_and_never_the_palette() {
        use cad_values::Vec3;

        let plain = |color| Some(Tint { color, uniform: false });
        let mut doc = Document::default();
        let assembly = doc.add_component(Some("Assembly"), 0).unwrap();
        let part = doc.add_component(Some("Part"), assembly).unwrap();
        let mut body = ModelBody::new("Body".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap(), 1);
        body.component = part;
        body.names = crate::naming::NameCell::known((0..body.body.face_count()).map(|i| format!("F1:face:{i}")).collect::<Vec<_>>().into());
        let automatic = Tint { color: doc.component_identification_color(part), uniform: false };
        assert!(doc.identification_marks(&body).is_empty());
        assert_eq!(doc.identification_tint(&body), automatic);

        // A component's colour covers its own bodies only, unless it was set for an assembly.
        let (red, green, blue, grey) = ([224, 32, 64], [0, 200, 0], [0, 0, 200], [90, 90, 90]);
        let component = |doc: &mut Document, id, color| doc.components.iter_mut().find(|c| c.id == id).unwrap().identification_color = color;
        component(&mut doc, assembly, Some(green));
        assert_eq!(doc.identification_marks(&body).body, None);
        doc.identification.assemblies.insert(assembly, false);
        assert_eq!(doc.identification_marks(&body).body, plain(green));
        component(&mut doc, part, Some(blue));
        assert_eq!(doc.identification_marks(&body).body, plain(blue));
        doc.identification.bodies.insert("Body".into(), Tint { color: red, uniform: false });
        assert_eq!(doc.identification_marks(&body), IdentificationMarks { body: plain(red), faces: Vec::new() });

        // The root's comes last, and a uniform one covers all of them, the faces of a feature too.
        doc.identification.features.insert(1, grey);
        doc.identification.root = plain(grey);
        let marks = doc.identification_marks(&body);
        assert_eq!((marks.body, marks.faces.len()), (plain(red), 6));
        doc.identification.root = Some(Tint { color: grey, uniform: true });
        assert_eq!(doc.identification_marks(&body), IdentificationMarks { body: doc.identification.root, faces: Vec::new() });
        assert_eq!(doc.identification_tint(&body), doc.identification.root.unwrap());

        // Cleared one by one, nothing is left and the body has its automatic colour again.
        doc.identification = IdentificationColors { root: plain(grey), ..Default::default() };
        component(&mut doc, assembly, None);
        component(&mut doc, part, None);
        assert_eq!(doc.identification_marks(&body).body, plain(grey));
        doc.identification.root = None;
        assert!(doc.identification_marks(&body).is_empty());
        assert_eq!(doc.identification_tint(&body), automatic);
    }

    #[test]
    fn refused_component_removal_keeps_its_uniform_colour() {
        let mut doc = Document::default();
        let source = doc.add_component(Some("Source"), 0).unwrap();
        doc.components[0].identification_color = Some([70, 80, 90]);
        doc.identification.assemblies.insert(source, true);
        let sphere = crate::FeatureKind::Sphere {
            center: crate::point_expr(cad_values::Vec3::ZERO),
            radius: "5".into(),
            operation: crate::Operation::NewBody,
        };
        let ball = doc.add_feature_in(sphere, None, source).unwrap();
        doc.feature_mut(ball).unwrap().body_names = vec!["Ball".into()];
        let transfer = crate::FeatureKind::BodyTransfer { bodies: vec!["Ball".into()], from: source, to: 0, transform: crate::IDENTITY };
        let moved = doc.add_feature(transfer, None).unwrap();
        let before = doc.to_json();
        assert!(doc.remove_component_tree(source).is_err());
        assert_eq!(doc.to_json(), before);
        doc.delete_feature(moved).unwrap();
        doc.remove_component_tree(source).unwrap();
        assert!(!doc.identification.assemblies.contains_key(&source));
    }

    #[test]
    fn old_components_default_to_stable_colors_and_overrides_round_trip() {
        let mut doc = Document::default();
        let id = doc.add_component(Some("Part"), 0).unwrap();
        let automatic = doc.component_identification_color(id);
        let mut legacy: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        legacy["components"][0].as_object_mut().unwrap().remove("identification_color");
        if let Some(pending) = legacy.get_mut("format_pending").and_then(|v| v.as_array_mut()) {
            pending.retain(|name| name != "component-identification-colors");
        }
        let restored = Document::from_json(&legacy.to_string()).unwrap();
        assert_eq!(restored.component_identification_color(id), automatic);
        assert_eq!(restored.components[0].identification_color, None);
        let override_color = next_color(automatic);
        assert_ne!(override_color, automatic);
        doc.components[0].identification_color = Some(override_color);
        doc.components[0].name = "Renamed".into();
        let saved = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(saved.component_identification_color(id), override_color);
        assert_eq!(saved.components[0].identification_color, Some(override_color));
    }

    #[test]
    fn creation_order_wraps_and_survives_deletion_reordering_and_reopening() {
        let mut doc = Document::default();
        let mut ids = Vec::new();
        for index in 0..25 {
            // IDs also belong to occurrences, so their numeric values are not colour indices.
            let id = doc.add_component(None, 0).unwrap();
            assert_eq!(doc.component_identification_color(id), PALETTE[index % PALETTE.len()]);
            ids.push(id);
        }
        let retained = ids[1];
        doc.components.retain(|c| c.id != ids[0]);
        doc.occurrences.retain(|o| o.component != ids[0]);
        doc.components.reverse();
        let mut restored = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(restored.component_identification_color(retained), PALETTE[1]);
        let next = restored.add_component(None, 0).unwrap();
        assert_eq!(restored.component_identification_color(next), PALETTE[1]);
        assert_eq!(restored.next_component_color_index, 26);
    }

    #[test]
    fn legacy_order_and_overrides_are_preserved_and_stale_counters_repaired() {
        let mut doc = Document::default();
        let first = doc.add_component(None, 0).unwrap();
        let second = doc.add_component(None, first).unwrap();
        doc.components[1].identification_color = Some([1, 2, 3]);
        let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        json.as_object_mut().unwrap().remove("next_component_color_index");
        for component in json["components"].as_array_mut().unwrap() {
            component.as_object_mut().unwrap().remove("identification_color_index");
        }
        if let Some(pending) = json.get_mut("format_pending").and_then(|v| v.as_array_mut()) {
            pending.retain(|name| name != "sequential-component-colors");
        }
        let mut restored = Document::from_json(&json.to_string()).unwrap();
        assert_eq!(restored.components[0].identification_color_index, Some(0));
        assert_eq!(restored.components[1].identification_color_index, Some(1));
        assert_eq!(restored.component_identification_color(first), PALETTE[0]);
        assert_eq!(restored.component_identification_color(second), [1, 2, 3]);
        let third = restored.add_component(None, 0).unwrap();
        assert_eq!(restored.component_identification_color(third), PALETTE[2]);
        restored.next_component_color_index = 0;
        let mut repaired = Document::from_json(&restored.to_json()).unwrap();
        let fourth = repaired.add_component(None, 0).unwrap();
        assert_eq!(repaired.component_identification_color(fourth), PALETTE[3]);
        let mut hostile: serde_json::Value = serde_json::from_str(&repaired.to_json()).unwrap();
        hostile["components"][0]["identification_color_index"] = u64::MAX.into();
        assert!(Document::from_json(&hostile.to_string()).is_err());
    }

    #[test]
    fn cycling_visits_every_palette_color_and_wraps() {
        let original = automatic_color(123);
        let mut seen = std::collections::BTreeSet::new();
        let mut color = original;
        for _ in 0..PALETTE.len() {
            assert!(seen.insert(color));
            color = next_color(color);
        }
        assert_eq!(color, original);
        assert_eq!(automatic_color(0), PALETTE[0]);
        assert_eq!(automatic_color(1), PALETTE[1]);
        assert_eq!(automatic_color(24), PALETTE[0]);
    }
}
