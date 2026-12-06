//! IFC data of a design: what an IFC file says about a building beyond its shape.
//!
//! A design opened from an IFC file keeps the file's building model: the project, site,
//! buildings and storeys, and every element with its class, GlobalId, material, layers, property
//! sets and quantities ([`solidcraft_ifc::IfcModel`]). An element knows the bodies that show it by
//! their names, so the model follows a body through a rename ([`IfcData::rename_body`], which
//! [`crate::Document::rename_body_keys`] calls). An element whose bodies are gone stays, without
//! a shape: an IFC export writes it so, with everything else it has.
//!
//! The model is shared between the copies of a design (an undo step is a copy), and copied only
//! when one of them changes it.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use solidcraft_ifc::{Element, IfcModel};

/// The building model a design keeps, if it has one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IfcData(Option<Arc<IfcModel>>);

impl PartialEq for IfcData {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            // Copies of a design share the model: most comparisons end here.
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

impl IfcData {
    /// The data of a design that holds `model`.
    pub fn new(model: IfcModel) -> Self {
        IfcData(Some(Arc::new(model)))
    }

    /// The design has no building model.
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub fn model(&self) -> Option<&IfcModel> {
        self.0.as_deref()
    }

    /// The model, to change. A design that shares it with a copy gets its own first.
    pub fn model_mut(&mut self) -> Option<&mut IfcModel> {
        self.0.as_mut().map(Arc::make_mut)
    }

    /// The element `body` shows.
    pub fn element_of_body(&self, body: &str) -> Option<&Element> {
        self.model()?.elements.iter().find(|e| shows(e, body))
    }

    /// The element `body` shows, to change.
    pub fn element_of_body_mut(&mut self, body: &str) -> Option<&mut Element> {
        self.element_of_body(body)?;
        self.model_mut()?.elements.iter_mut().find(|e| shows(e, body))
    }

    /// The element with the GlobalId `id`.
    pub fn element(&self, id: &str) -> Option<&Element> {
        self.model()?.elements.iter().find(|e| e.global_id.as_str() == id)
    }

    /// The element with the GlobalId `id`, to change.
    pub fn element_mut(&mut self, id: &str) -> Option<&mut Element> {
        self.element(id)?;
        self.model_mut()?.elements.iter_mut().find(|e| e.global_id.as_str() == id)
    }

    /// Body `old` is now called `new`: the element it shows knows it by the new name.
    pub fn rename_body(&mut self, old: &str, new: &str) {
        let Some(element) = self.element_of_body_mut(old) else { return };
        if element.source == old {
            element.source = new.to_string();
        }
        for body in element.bodies.iter_mut().chain(&mut element.cavity_bodies).filter(|body| *body == old) {
            *body = new.to_string();
        }
    }
}

fn shows(element: &Element, body: &str) -> bool {
    if element.bodies.is_empty() { element.source == body } else { element.bodies.iter().any(|b| b == body) }
}

/// The key under which [`crate::Document::ifc_proxy_ids`] keeps the project GlobalId of a design
/// that has no building model of its own. A proxy's key always holds a `:`.
pub const PROJECT_KEY: &str = "project";

/// `step`, another state of the design `now` is, with the proxy identities `now` has for objects
/// `step` has too. They name bodies in files already written, so going back or forward keeps
/// them: a body an unrelated undo leaves alone, or one undone and redone, exports with its
/// GlobalId. Undo rolls the design's id counter back, so an id a step lacks can name another
/// object later: an identity goes only where its feature and every occurrence on its path are.
/// `along_history` says `step` is on the same line of history as `now` (undo and redo), where
/// an id both have names the same object. Otherwise (a checkpoint, which may lie on a line
/// undone since) the feature must be unchanged and each occurrence have the same component and
/// parent. A frame line belongs to a sketch, so its identity always asks for an unchanged
/// feature. The project's identity names the design and is always kept.
pub fn keep_proxy_ids(step: &mut Arc<crate::Document>, now: &crate::Document, along_history: bool) {
    let same_occurrence = |id: u64| {
        let placed = |doc: &crate::Document| doc.occurrences.iter().find(|o| o.id == id).map(|o| (o.component, o.parent));
        placed(step).is_some_and(|there| along_history || placed(now) == Some(there))
    };
    let kept = |key: &str| {
        if key == PROJECT_KEY {
            return true;
        }
        let (Some((feature, role)), Some((_, path))) = (key.split_once(':'), key.rsplit_once(":occ:")) else { return false };
        let Some(feature) = crate::ids::decode(feature) else { return false };
        let Some(there) = step.feature(feature) else { return false };
        let unchanged = now.feature(feature) == Some(there);
        let path = if path.is_empty() { Some(Vec::new()) } else { path.split(':').map(crate::ids::decode).collect::<Option<Vec<_>>>() };
        (unchanged || (along_history && !role.starts_with("line:"))) && path.is_some_and(|path| path.into_iter().all(same_occurrence))
    };
    let missing: Vec<_> = now
        .ifc_proxy_ids
        .iter()
        .filter(|(key, id)| step.ifc_proxy_ids.get(*key) != Some(*id) && kept(key))
        .map(|(k, id)| (k.clone(), id.clone()))
        .collect();
    if !missing.is_empty() {
        Arc::make_mut(step).ifc_proxy_ids.extend(missing);
    }
}

/// A proxy's saved key: its producing feature, body slot (or frame sketch line), and full
/// occurrence path. Labels locate the stored slot but are never part of its identity.
pub fn proxy_key(doc: &crate::Document, body: &crate::ModelBody, path: &[u64]) -> crate::Result<String> {
    let feature = doc.feature(body.feature).ok_or_else(|| crate::DocError::Invalid(format!("body {} has no producing feature", body.name)))?;
    let role = match &body.frame_member_line {
        Some(line) => format!("line:{line}"),
        None => {
            let slot = feature
                .body_names
                .iter()
                .position(|name| name == body.definition_name())
                .ok_or_else(|| crate::DocError::Invalid(format!("body {} has no saved body slot", body.name)))?;
            format!("slot:{slot}")
        }
    };
    let path = path.iter().map(|id| crate::ids::encode(*id)).collect::<Vec<_>>().join(":");
    Ok(format!("{}:{role}:occ:{path}", crate::ids::encode(feature.id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ifc::{ElementClass, GlobalId, PValue};
    use solidcraft_kernel::api::Vec3;

    fn data() -> IfcData {
        let mut model = IfcModel::default();
        let mut wall = Element::new(GlobalId::from_u128(1), "Wall", ElementClass::Wall);
        wall.cavity_bodies.push("Wall".into());
        wall.pset_mut("Pset_WallCommon").set("IsExternal", PValue::Bool(true));
        let mut window = Element::new(GlobalId::from_u128(2), "Window", ElementClass::Window);
        window.bodies = vec!["Window".into(), "Window (Glass)".into()];
        model.elements = vec![wall, window];
        IfcData::new(model)
    }

    #[test]
    fn an_element_is_found_by_any_of_its_bodies_and_follows_a_rename() {
        let mut ifc = data();
        assert_eq!(ifc.element_of_body("Wall").map(|e| e.class), Some(ElementClass::Wall));
        assert_eq!(ifc.element_of_body("Window (Glass)").map(|e| e.class), Some(ElementClass::Window));
        assert!(ifc.element_of_body("Roof").is_none());

        ifc.rename_body("Wall", "North wall");
        ifc.rename_body("Window (Glass)", "Pane");
        assert!(ifc.element_of_body("Wall").is_none());
        assert_eq!(ifc.element_of_body("North wall").map(|e| e.name.as_str()), Some("Wall"));
        assert_eq!(ifc.element_of_body("North wall").unwrap().cavity_bodies, ["North wall"]);
        assert_eq!(ifc.element_of_body("Pane").map(|e| e.geometry_refs()), Some(vec!["Window", "Pane"]));
    }

    #[test]
    fn copies_share_the_model_until_one_changes_it() {
        let ifc = data();
        let mut copy = ifc.clone();
        assert_eq!(ifc, copy);
        // A rename of a body no element shows copies nothing.
        copy.rename_body("Roof", "Lid");
        assert!(Arc::ptr_eq(ifc.0.as_ref().unwrap(), copy.0.as_ref().unwrap()));

        copy.element_of_body_mut("Wall").unwrap().pset_mut("Pset_WallCommon").set("IsExternal", PValue::Bool(false));
        assert_ne!(ifc, copy);
        assert_eq!(ifc.element_of_body("Wall").unwrap().psets[0].get("IsExternal"), Some(&PValue::Bool(true)));
    }

    #[test]
    fn a_design_saves_its_model_and_one_without_saves_nothing() {
        let mut doc = crate::Document::new("House");
        assert!(!doc.to_json().contains("\"ifc\""));
        assert!(!doc.to_json().contains("\"ifc_proxy_ids\""));
        doc.ifc = data();
        doc.ifc_proxy_ids.insert("0000000000001:slot:0:occ:".into(), GlobalId::from_u128(17));
        // A wall's volume in mm³ is past the bound a design's coordinates are held to.
        let volume = 4000.0 * 300.0 * 3000.0;
        doc.ifc.element_of_body_mut("Wall").unwrap().quantities =
            Some(solidcraft_ifc::ElementQuantities { volume_mm3: Some(volume), ..Default::default() });
        let current = doc.to_json_checked().unwrap();
        doc.format = format!("solidcraft/{}", crate::format::FORMAT - 1);
        doc.format_pending.clear();
        for text in [current, doc.to_json_checked().unwrap()] {
            let back = crate::Document::from_json(&text).unwrap();
            assert_eq!(back.ifc, doc.ifc);
            assert_eq!(back.ifc_proxy_ids, doc.ifc_proxy_ids);
            let wall = back.ifc.element_of_body("Wall").unwrap();
            assert_eq!((wall.psets[0].name.as_str(), wall.quantities.and_then(|q| q.volume_mm3)), ("Pset_WallCommon", Some(volume)));
        }
    }

    #[test]
    fn a_body_named_ifc_still_has_bounded_coordinates() {
        let mut doc = crate::Document::new("House");
        doc.ifc = data();
        let mut offset = crate::IDENTITY;
        offset[3][0] = 2.0 * crate::format::MAX_REAL;
        doc.body_offsets.insert("ifc".into(), offset);
        let text = doc.to_json_checked().unwrap();
        for result in [crate::Document::from_json(&text).map(|_| ()), crate::json_budget::check_typed_design_numbers(&doc)] {
            let why = result.unwrap_err().to_string();
            assert!(why.starts_with("damaged design: the number ") && why.ends_with(" is out of range"), "{why}");
        }
    }

    #[test]
    fn proxy_keys_use_saved_body_slots_and_complete_occurrence_paths_not_labels() {
        let mut doc = crate::Document::new("Before");
        let feature = doc.add_feature(crate::FeatureKind::MeshImport { file: String::new(), meshes: vec![] }, None).unwrap();
        doc.feature_mut(feature).unwrap().body_names = vec!["First".into(), "Second".into()];
        let shape = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let mut first = crate::ModelBody::new("First".into(), shape.clone(), feature);
        let second = crate::ModelBody::new("Second".into(), shape, feature);
        let key = proxy_key(&doc, &first, &[4, 5]).unwrap();
        assert_ne!(key, proxy_key(&doc, &second, &[4, 5]).unwrap());
        assert_ne!(key, proxy_key(&doc, &first, &[6, 5]).unwrap());
        doc.name = "After".into();
        doc.feature_mut(feature).unwrap().body_names[0] = "Renamed".into();
        first.name = "Renamed".into();
        assert_eq!(key, proxy_key(&doc, &first, &[4, 5]).unwrap());
        first.source_name = Some("Renamed".into());
        first.name = "Renamed (a placement label)".into();
        assert_eq!(key, proxy_key(&doc, &first, &[4, 5]).unwrap());
    }
}
