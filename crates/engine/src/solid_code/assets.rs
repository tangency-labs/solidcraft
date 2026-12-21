//! History keeps references to imported geometry, never a second copy of its B-rep.
//! Only the caller can grant a local part file. Text in a design is never a file grant.
use crate::Session;
use crate::doc::{DesignLink, Document, Feature, FeatureKind};
use serde_json::json;
use solidcraft_io::vfs;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn asset_name(path: &str) -> Result<&str, String> {
    // A path is resolved by the document reader before it reaches us. Store just
    // the portable, explicitly bound key in code, even for a not-yet-saved file.
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !matches!(*s, "" | "." | "..") && !s.contains([':', '\0']))
        .ok_or_else(|| "A linked part needs a file name".to_owned())
}

pub(super) fn check_carriers(doc: &Document) -> Result<(), String> {
    if doc.newer_file.is_some()
        || !doc.drawings.is_empty()
        || !doc.canvases.is_empty()
        || !doc.point_clouds.is_empty()
        || !doc.binary_data().is_empty()
        || doc.linked_bodies_left_out
        || doc.features.iter().any(|f| matches!(f.kind, FeatureKind::NewerFileFeature { .. } | FeatureKind::MeshImport { .. }))
    {
        return Err("History requires a supported design with its linked bodies present and no separate drawing, mesh or media assets".into());
    }
    Ok(())
}

// The kernel may emit faces in a different order after an upgrade. Store the
// identities per body in source, installing their actual slot order only after
// checking the names of the newly evaluated part against this list.
fn ordered_names(rows: &mut [Vec<String>]) {
    for names in rows {
        names.sort_unstable();
    }
}

pub(super) fn project(doc: &Document) -> Result<Document, String> {
    check_carriers(doc)?;
    let mut view = doc.clone();
    let mut paths = BTreeMap::new();
    let imports: BTreeMap<_, _> = doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Import { .. })).map(|f| (f.id, f.component)).collect();
    for (&id, link) in &doc.links {
        let name = asset_name(&link.path)?.to_owned();
        if paths.insert(name.clone(), link.path.as_str()).is_some_and(|p| p != link.path) {
            return Err(format!("Two different linked files use the name {name}"));
        }
        if imports.get(&link.feature) != Some(&id) {
            return Err(format!("Missing import for linked component {id}"));
        }
    }
    for link in view.links.values_mut() {
        link.path = asset_name(&link.path)?.to_owned();
    }
    for f in &mut view.features {
        if let FeatureKind::Import { step, records, .. } = &mut f.kind {
            *step = "".into();
            *records = None;
            if view.links.get(&f.component).is_some_and(|link| link.feature == f.id) {
                ordered_names(&mut f.link_faces);
            }
        }
    }
    Ok(view)
}

fn validated_file(name: &str, path: &str) -> Result<Vec<u8>, String> {
    let file = Path::new(path);
    if !file.is_absolute()
        || vfs::remote(path).is_some()
        || file.file_name().and_then(|n| n.to_str()) != Some(name)
        || !file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("sc") || ext.eq_ignore_ascii_case("scprt"))
    {
        return Err(format!("Bind {name} to an absolute local design file of the same name"));
    }
    vfs::read_design_path(path, None, solidcraft_io::limits::max_design_bytes()).map_err(|e| format!("Cannot read {name}: {e}"))
}

struct Part {
    feature: Feature,
    names: Vec<String>,
    ordered: Vec<Vec<String>>,
    digest: String,
}

impl Part {
    fn read(name: &str, path: &str, expected: &str) -> Result<Self, String> {
        let bytes = validated_file(name, path)?;
        let digest = format!("content-v1:{}", solidcraft_io::design_content_sha256(&bytes).map_err(|e| e.to_string())?);
        if expected != digest {
            return Err(format!("The approved file for {name} has changed"));
        }
        // Rebuild from the exact authored bytes just checked. No cache, second
        // file read, plugin importer, saved generator or implicit nested links.
        let part = solidcraft_io::read_design(&bytes).map_err(|e| e.to_string())?;
        check_carriers(&part)?;
        if !part.links.is_empty() || part.features.iter().any(|f| matches!(f.kind, FeatureKind::Import { .. })) {
            return Err(format!("{name} must be a native part without nested imports"));
        }
        let mut fresh = Session::default();
        let document = part.to_json_checked().map_err(|e| e.to_string())?;
        let args = json!({"document":document,"name":name,"structure":false});
        fresh.execute("component.insert_design", &args).map_err(|e| format!("Cannot build {name}: {e}"))?;
        let link = fresh.doc.links.values().next().ok_or("No linked component was created")?;
        let feature = fresh.doc.feature(link.feature).ok_or("The linked part produced no import")?.clone();
        let mut ordered = feature.link_faces.clone();
        ordered_names(&mut ordered);
        Ok(Self { feature, names: link.source_names.clone(), ordered, digest })
    }

    fn restore(&self, feature: &mut Feature, link: &DesignLink) -> Result<(), String> {
        if link.file_sha256.as_ref() != Some(&self.digest)
            || link.source_names != self.names
            || feature.body_names.len() != self.names.len()
            || feature.link_faces != self.ordered
        {
            return Err(format!("The source bodies or named faces for {} no longer match", link.path));
        }
        let FeatureKind::Import { file, components, body_index: None, skip, .. } = &feature.kind else {
            return Err("Expected a complete linked part".into());
        };
        let FeatureKind::Import { components: rebuilt, .. } = &self.feature.kind else {
            return Err("Expected native part geometry".into());
        };
        if file != &link.path || !skip.is_empty() || components != rebuilt {
            return Err(format!("The import tree for {} no longer matches", link.path));
        }
        feature.link_faces.clone_from(&self.feature.link_faces);
        feature.kind.clone_from(&self.feature.kind);
        Ok(())
    }
}

fn bind_existing(doc: &Document, next: &mut Document) -> Result<(), String> {
    // Never follow a path in an edited document, even if a file of that name
    // happens to exist. Native Update Links is responsible for changing assets.
    let view = project(doc)?;
    if view.links != next.links {
        return Err("Change linked parts through the native link commands".into());
    }
    let mut held: BTreeMap<_, _> = view
        .features
        .iter()
        .zip(&doc.features)
        .filter(|(_, original)| matches!(original.kind, FeatureKind::Import { .. }))
        .map(|(projected, original)| (original.id, (projected, original)))
        .collect();
    for f in &mut next.features {
        if matches!(f.kind, FeatureKind::Import { .. }) {
            let (_, old) = held
                .remove(&f.id)
                .filter(|(projected, _)| {
                    projected.kind == f.kind
                        && projected.component == f.component
                        && projected.link_faces == f.link_faces
                        && projected.body_names.len() == f.body_names.len()
                })
                .ok_or_else(|| format!("Import {} does not match its bound asset", f.id))?;
            f.kind.clone_from(&old.kind);
            f.link_faces.clone_from(&old.link_faces);
        }
    }
    if !held.is_empty() {
        return Err("Remove imported assets through native History".into());
    }
    next.links.clone_from(&doc.links);
    Ok(())
}

pub(super) fn bind(s: &Session, next: &mut Document, assets: &BTreeMap<String, String>) -> Result<(), String> {
    check_carriers(next)?;
    let is_import = |f: &Feature| matches!(f.kind, FeatureKind::Import { .. });
    if assets.is_empty() {
        if next.links.is_empty() && s.doc.links.is_empty() && !next.features.iter().any(is_import) && !s.doc.features.iter().any(is_import) {
            return Ok(());
        }
        if s.doc.features.is_empty() && !next.links.is_empty() {
            return Err("Bind each linked part name to an approved local design using the assets parameter".into());
        }
        return bind_existing(&s.doc, next);
    }
    if !s.doc.links.is_empty() || !s.doc.features.is_empty() {
        return Err("Explicit part bindings require a fresh design".into());
    }
    let mut seen = BTreeSet::new();
    let mut parts = BTreeMap::new();
    for f in &mut next.features {
        let FeatureKind::Import { step, records, .. } = &f.kind else { continue };
        let link = next
            .links
            .get_mut(&f.component)
            .filter(|l| l.feature == f.id && seen.insert(f.component))
            .ok_or_else(|| format!("Import {} needs an explicit part link", f.id))?;
        if !step.is_empty()
            || records.is_some()
            || link.configuration.is_some()
            || link.configuration_identity.is_some()
            || !link.parameters.is_empty()
            || link.tree.is_some()
            || link.step_names.is_some()
            || link.importer.is_some()
            || link.canvases.as_ref().is_some_and(|v| !v.is_empty())
        {
            return Err(format!("Unsupported asset or link metadata at import {}", f.id));
        }
        let name = &link.path;
        let path =
            assets.get(name).filter(|_| asset_name(name).ok() == Some(name.as_str())).ok_or_else(|| format!("No approved binding for {name}"))?;
        let expected = link.file_sha256.as_deref().ok_or_else(|| format!("Missing content fingerprint for {name}"))?;
        let part = match parts.entry(name.clone()) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => e.insert(Part::read(name, path, expected)?),
        };
        part.restore(f, link)?;
        link.path.clone_from(path);
    }
    if seen.len() != next.links.len() || parts.len() != assets.len() {
        return Err("Every link needs a matching import and every approved asset must be used".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_never_uses_source_paths_as_grants() {
        for name in ["", ".", "..", "folder/", "folder\\", "a:b"] {
            assert!(asset_name(name).is_err());
        }
        for path in ["untrusted.scprt", "../untrusted.scprt", "//host/share/untrusted.scprt", "C:/part.exe"] {
            assert!(validated_file("untrusted.scprt", path).is_err());
        }
        let mut session = Session::default();
        session.doc_mut().links.insert(1, DesignLink { feature: 4, path: "untrusted.scprt".into(), ..Default::default() });
        let mut doc = session.doc.as_ref().clone();
        assert!(project(&doc).is_err());
        assert!(bind(&Session::default(), &mut doc, &BTreeMap::new()).is_err());
    }

    #[test]
    fn linked_history_rebuilds_only_the_approved_part_and_preserves_placement() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plate.sc");
        let mut part = Session::default();
        part.execute("solid.box", &json!({"length":10,"width":5,"height":2,"body_name":"Plate"})).unwrap();
        part.execute("file.save", &json!({"path":file})).unwrap();
        let mut original = Session::default();
        original.execute("component.insert_design", &json!({"path":file,"translate":[3,4,5],"structure":false})).unwrap();
        let view = project(&original.doc).unwrap();
        let source = serde_json::to_string(&view).unwrap();
        assert!(!source.contains("records_blob"));
        assert!(matches!(&view.features[0].kind, FeatureKind::Import { step, records:None,.. } if step.is_empty()));
        assert_eq!(view.links.values().next().unwrap().path, "plate.sc");

        let fresh = Session::default();
        let grants = BTreeMap::from([("plate.sc".to_string(), file.to_str().unwrap().to_string())]);
        assert!(bind(&fresh, &mut view.clone(), &BTreeMap::new()).is_err());
        let mut tampered = view.clone();
        tampered.links.values_mut().next().unwrap().file_sha256 = Some("content-v1:wrong".into());
        assert!(bind(&fresh, &mut tampered, &grants).is_err());
        let mut restored = Document::from_json(&source).unwrap();
        bind(&fresh, &mut restored, &grants).unwrap();
        assert_eq!(project(&restored).unwrap().features, view.features);
        assert_eq!(restored.occurrences, original.doc.occurrences);
        assert_eq!(restored.links, original.doc.links);

        // Native edits reuse the held payload even when the file is offline.
        drop(dir);
        let mut held = view.clone();
        bind(&original, &mut held, &BTreeMap::new()).unwrap();
        assert_eq!(held.features, original.doc.features);
        let mut swapped = view;
        swapped.links.values_mut().next().unwrap().path = "other.sc".into();
        assert!(bind(&original, &mut swapped, &BTreeMap::new()).is_err());
    }
}
