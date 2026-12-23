//! Cold replay and single-body native snapshots for the SolidScript lab.
use serde_json::json;
use solidcraft_doc::{Document, FeatureKind};
use solidcraft_engine::Session;
use solidcraft_io::{read_design, write_design_container};
use solidcraft_kernel::{Checked, failing_check};

fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

struct Shape {
    name: String,
    topology: [usize; 4],
    measures: [f64; 5],
}

fn shape(s: &Session) -> Result<Shape, String> {
    if s.model.results.iter().any(|r| r.error.is_some()) || !s.doc.load_warnings.is_empty() {
        return Err("snapshot has load warnings or rebuild errors".into());
    }
    let state = s.model.state();
    let [b] = state.bodies.as_slice() else { return Err("expected exactly one body".into()) };
    if b.body.is_mesh() || !b.body.is_manifold_solid().map_err(message)? || !matches!(failing_check(&b.body), Ok(Checked::Passed)) {
        return Err("expected a valid native manifold solid".into());
    }
    let m = b.measure().map_err(message)?;
    let measures = [m.volume, m.area, m.centroid.x, m.centroid.y, m.centroid.z];
    if m.measured_by == "mesh" || !measures.iter().all(|x| x.is_finite()) || m.volume <= 0.0 || m.area <= 0.0 {
        return Err("invalid native solid measures".into());
    }
    Ok(Shape { name: b.name.clone(), topology: [m.faces, m.edges, m.vertices, m.shells], measures })
}

impl Shape {
    fn verify(&self, s: &Session) -> Result<(), String> {
        let other = shape(s)?;
        if self.name != other.name
            || self.topology != other.topology
            || self.measures.iter().zip(other.measures).any(|(a, b)| (a - b).abs() > 1e-6 * a.abs().max(1.0))
        {
            return Err("body name, topology, volume, area or centroid changed on replay".into());
        }
        Ok(())
    }
}

fn rebuild(doc: Document) -> Session {
    let mut s = Session::new(doc);
    s.refresh();
    s
}

fn replay(s: &Session) -> Result<(Vec<u8>, Session, Shape), String> {
    let before = shape(s)?;
    let bytes = write_design_container(&s.doc).map_err(message)?;
    let copy = rebuild(read_design(&bytes).map_err(message)?);
    let history =
        |s: &Session| s.doc.features.iter().map(|f| (f.id, f.name.clone(), f.suppressed, std::mem::discriminant(&f.kind))).collect::<Vec<_>>();
    if history(s) != history(&copy) {
        return Err("feature history changed on replay".into());
    }
    before.verify(&copy)?;
    Ok((bytes, copy, before))
}

pub fn encode(session: &Session) -> Result<Vec<u8>, String> {
    replay(session).map(|(bytes, _, _)| bytes)
}

// Build from a positive list of allowed fields. Never evaluate an incoming document
// to find out whether it qualifies as a standalone base.
fn clean_base(doc: &Document) -> Result<Document, String> {
    let [f] = doc.features.as_slice() else { return Err("expected one frozen feature".into()) };
    let FeatureKind::Import { step, components, skip, records: Some(records), body_index: None, .. } = &f.kind else {
        return Err("expected a native Import".into());
    };
    let [name] = f.body_names.as_slice() else { return Err("expected one named import".into()) };
    if f.suppressed
        || name.trim().is_empty()
        || !step.is_empty()
        || !skip.is_empty()
        || !components.is_empty()
        || !records.native
        || records.bodies.len() != 1
        || !records.warnings.is_empty()
        || !doc.links.is_empty()
    {
        return Err("expected one active native record without STEP fallback or links".into());
    }
    let mut base = Document::new("SolidScript Base");
    let id = base
        .add_feature(
            FeatureKind::Import {
                file: name.clone(),
                step: Default::default(),
                components: vec![],
                skip: vec![],
                records: Some(records.clone()),
                body_index: None,
            },
            Some("Frozen Base"),
        )
        .map_err(message)?;
    base.feature_mut(id).ok_or("missing base feature")?.body_names = vec![name.clone()];
    Ok(base)
}

pub fn open_base(bytes: &[u8]) -> Result<Session, String> {
    if !solidcraft_io::is_design_container(bytes) {
        return Err("expected a native .sc container".into());
    }
    let doc = read_design(bytes).map_err(message)?;
    let base = clean_base(&doc)?;
    // Compare after the same writer/reader normalizations, including format stamps.
    let canonical = read_design(&write_design_container(&base).map_err(message)?).map_err(message)?;
    if !doc.load_warnings.is_empty()
        || doc.newer_file.is_some()
        || doc.to_json_checked().map_err(message)? != canonical.to_json_checked().map_err(message)?
    {
        return Err("expected an unmodified SolidScript base without additional document state".into());
    }
    let s = rebuild(base);
    shape(&s)?;
    if s.model.results.iter().any(|r| r.warning.is_some()) {
        return Err("native base rebuilt with warnings".into());
    }
    Ok(s)
}

pub fn collapse(session: &Session) -> Result<Vec<u8>, String> {
    let (_, mut copy, before) = replay(session)?;
    if clean_base(&copy.doc).is_err() {
        let out = copy.execute("body.remove_history", &json!({"body":before.name})).map_err(message)?;
        if out["broken"] != json!([]) {
            return Err("removing history broke references".into());
        }
        before.verify(&copy)?;
    }
    let bytes = write_design_container(&clean_base(&copy.doc)?).map_err(message)?;
    before.verify(&open_base(&bytes)?)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freeze_edit_and_freeze_again() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"body_name":"Block","length":10,"width":10,"height":10})).unwrap();
        assert!(open_base(&encode(&s).unwrap()).is_err());
        let frozen = collapse(&s).unwrap();
        assert!(!matches!(s.doc.features[0].kind, FeatureKind::Import { .. }));
        let mut edit = open_base(&frozen).unwrap();
        let again = collapse(&edit).unwrap();
        assert!(open_base(&again).is_ok());
        edit.execute("solid.offset_face", &json!({"faces":[[5,5,10]],"distance":2})).unwrap();
        assert!(open_base(&encode(&edit).unwrap()).is_err());
        let after = open_base(&collapse(&edit).unwrap()).unwrap();
        assert_eq!(edit.doc.features.len(), 2);
        assert!((shape(&after).unwrap().measures[0] - 1200.0).abs() < 1e-6);
        assert!(after.doc.params.is_empty());
    }

    #[test]
    fn reject_extra_state_and_bodies() {
        let mut s = Session::default();
        let args = json!({"length":10,"width":10,"height":10,"body_name":"Block"});
        s.execute("solid.box", &args).unwrap();
        let mut doc = read_design(&collapse(&s).unwrap()).unwrap();
        doc.name = "A different design".into();
        assert!(open_base(&write_design_container(&doc).unwrap()).is_err());
        s.execute("solid.box", &json!({"length":3,"width":3,"height":3,"body_name":"Second","operation":"new"})).unwrap();
        assert!(encode(&s).is_err());
    }
}
