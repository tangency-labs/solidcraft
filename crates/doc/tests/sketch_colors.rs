//! Regression tests for `Document::differs_only_in_sketch_colors`.

use cad_values::Vec2;
use solidcraft_doc::{Document, FeatureKind, PlaneRef};
use solidcraft_sketch::Sketch;

fn doc_with_sketch(name: &str) -> Result<Document, Box<dyn std::error::Error>> {
    let mut doc = Document::new(name);
    let mut sketch = Sketch::new();
    sketch.add_circle(Vec2::new(0.0, 0.0), 5.0, None, None)?;
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None)?;
    Ok(doc)
}

#[test]
fn color_only_sketch_change_returns_true() -> Result<(), Box<dyn std::error::Error>> {
    let base = doc_with_sketch("part")?;
    let mut changed = base.clone();
    if let Some(FeatureKind::Sketch { sketch, .. }) = changed.features.first_mut().map(|f| &mut f.kind) {
        sketch.view.color = Some([12, 34, 56]);
    }
    assert!(changed.differs_only_in_sketch_colors(&base));
    Ok(())
}

#[test]
fn non_color_sketch_field_change_returns_false() -> Result<(), Box<dyn std::error::Error>> {
    let base = doc_with_sketch("part")?;

    let mut hide_grid_only = base.clone();
    if let Some(FeatureKind::Sketch { sketch, .. }) = hide_grid_only.features.first_mut().map(|f| &mut f.kind) {
        sketch.view.hide_grid = true;
    }
    assert!(!hide_grid_only.differs_only_in_sketch_colors(&base));

    let mut color_and_hide_grid = base.clone();
    if let Some(FeatureKind::Sketch { sketch, .. }) = color_and_hide_grid.features.first_mut().map(|f| &mut f.kind) {
        sketch.view.color = Some([200, 100, 50]);
        sketch.view.hide_grid = true;
    }
    assert!(!color_and_hide_grid.differs_only_in_sketch_colors(&base));

    let mut color_and_curve = base.clone();
    if let Some(FeatureKind::Sketch { sketch, .. }) = color_and_curve.features.first_mut().map(|f| &mut f.kind) {
        sketch.view.color = Some([200, 100, 50]);
        sketch.add_circle(Vec2::new(10.0, 0.0), 2.0, None, None)?;
    }
    assert!(!color_and_curve.differs_only_in_sketch_colors(&base));
    Ok(())
}

#[test]
fn non_feature_document_change_returns_false() -> Result<(), Box<dyn std::error::Error>> {
    let base = doc_with_sketch("part")?;

    let mut name_only = base.clone();
    name_only.name = "renamed".into();
    assert!(!name_only.differs_only_in_sketch_colors(&base));

    let mut color_and_name = base.clone();
    color_and_name.name = "renamed".into();
    if let Some(FeatureKind::Sketch { sketch, .. }) = color_and_name.features.first_mut().map(|f| &mut f.kind) {
        sketch.view.color = Some([10, 20, 30]);
    }
    assert!(!color_and_name.differs_only_in_sketch_colors(&base));
    Ok(())
}

#[test]
fn feature_count_mismatch_returns_false() -> Result<(), Box<dyn std::error::Error>> {
    let base = doc_with_sketch("part")?;
    let mut more = base.clone();
    let mut extra = Sketch::new();
    extra.view.color = Some([1, 2, 3]);
    more.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: extra }, None)?;
    assert!(!more.differs_only_in_sketch_colors(&base));
    assert!(!base.differs_only_in_sketch_colors(&more));
    Ok(())
}

#[test]
fn identical_documents_return_false() -> Result<(), Box<dyn std::error::Error>> {
    let base = doc_with_sketch("part")?;
    let same = base.clone();
    assert!(!base.differs_only_in_sketch_colors(&base));
    assert!(!same.differs_only_in_sketch_colors(&base));
    Ok(())
}
