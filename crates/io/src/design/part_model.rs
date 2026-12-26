//! Lower the supported Partdown plate into the same document features used by
//! native editing. Geometry is evaluated by the ordinary document evaluator.
//! The package retains the original sketch, axes and generator expressions.

use cad_values::Vec3;
use solidcraft_doc::{Dir, Document, FacePick, FeatureId, FeatureKind, HoleKind, Operation, PatternKind, PointExpr, dir_expr};
use solidscript_lab::{plan, split_quantity};

pub(super) fn document(source: &str) -> Result<Document, String> {
    let plate = plan::plate(source)?;
    if plate.params.len() > 256 {
        return Err("too many parameters for a Partdown plate".into());
    }
    let mut doc = Document::new(&plate.title);
    for (name, value) in &plate.params {
        // Native unit inference would turn a unitless count into a length.
        let (_, unit) = split_quantity(value).ok_or_else(|| format!("invalid parameter {name}"))?;
        doc.set_param(name, value, Some(unit), None).map_err(|e| format!("{name}: {e}"))?;
    }

    // Validate before duplicating a height or diameter expression across holes.
    // eval_in applies the native expression budget and unit checks.
    let (params, _) = doc.param_values();
    let length_expr = |value: &str| Document::eval_in(&params, value, solidcraft_doc::expr::Kind::Length).map_err(|e| e.to_string());
    let [length, width, height] = plate.size_expr;
    let middle = format!("({height}) / 2");
    for dim in [&length, &width, &height, &middle] {
        length_expr(dim)?;
    }
    // Partdown centers the footprint about the XY origin and extrudes from z = 0.
    // Keep the height reference in the center so a change leaves the bottom fixed.
    doc.add_feature(
        FeatureKind::Box {
            corner: ["0".into(), "0".into(), middle.into()],
            length: length.into(),
            width: width.into(),
            height: height.as_str().into(),
            operation: Operation::NewBody,
            centred: true,
            turn: None,
        },
        Some(&plate.stock),
    )
    .map_err(|e| e.to_string())?;

    // The window pins the names of created bodies on open. Give this single
    // stock body a stable pin before the first evaluation and the cold replay.
    if let Some(stock) = doc.features.first_mut() {
        stock.body_names = vec![plate.stock.clone()];
        if solidcraft_doc::is_counted_body_name(&plate.stock) {
            doc.reserved_body_names.insert(plate.stock.clone());
        }
    }

    if let Some(holes) = plate.holes {
        length_expr(&holes.diameter_expr)?;
        if let Some(grid) = holes.grid {
            // Keep the native pattern driven by its authored center, count and spacing.
            let &[x, y] = holes.centers.first().ok_or("grid has no seed")?;
            let axis = |i: usize| format!("({}) - (({}) - 1) * ({}) / 2", grid.center[i], grid.count[i], grid.step[i]);
            let at: PointExpr = [axis(0).into(), axis(1).into(), height.as_str().into()];
            length_expr(&at[0])?;
            length_expr(&at[1])?;
            let feature = drill(Vec3::new(x, y, plate.size[2]), at, &holes.diameter_expr);
            let seed = doc.add_feature(feature, Some(&format!("{}[0]", holes.name))).map_err(|e| e.to_string())?;
            doc.add_feature(rectangular(seed, grid), Some(&holes.name)).map_err(|e| e.to_string())?;
            return Ok(doc);
        }
        // A general plot has no native rectangular equivalent. Its positions
        // are materialized for this revision only, in source index order.
        for (i, [x, y]) in holes.centers.iter().copied().enumerate() {
            let at = [format!("{x} mm").into(), format!("{y} mm").into(), height.as_str().into()];
            let name = if holes.centers.len() == 1 { holes.name.clone() } else { format!("{}[{i}]", holes.name) };
            let feature = drill(Vec3::new(x, y, plate.size[2]), at, &holes.diameter_expr);
            doc.add_feature(feature, Some(&name)).map_err(|e| e.to_string())?;
        }
    }
    Ok(doc)
}

/// The initial pick of a parametrically positioned hole stays where it was
/// authored. The evaluator uses the live placement expression instead. Retain
/// that one inactive pick only if both it and the placement were left alone.
/// A changed point in a materialized plot must still fail the full comparison.
pub(super) fn same_after_edit(original: &Document, actual: &Document, rebuilt: &mut Document) -> bool {
    for ((before, now), fresh) in original.features.iter().zip(&actual.features).zip(&mut rebuilt.features) {
        if before.id == now.id
            && now.id == fresh.id
            && let FeatureKind::Hole { position: old_pick, at: Some(old_at), .. } = &before.kind
            && let FeatureKind::Hole { position: pick, at: Some(at), .. } = &now.kind
            && let FeatureKind::Hole { position: new_pick, at: Some(new_at), .. } = &mut fresh.kind
            && old_pick == pick
            && old_at == at
            && at == new_at
        {
            *new_pick = *old_pick;
        }
    }
    actual == rebuilt
}

fn rectangular(seed: u64, grid: plan::Grid) -> FeatureKind {
    let [nx, ny] = grid.count;
    let [dx, dy] = grid.step;
    FeatureKind::Pattern {
        body_name_template: None,
        body_name_start: None,
        features: vec![FeatureId(seed)],
        pattern: PatternKind::Rectangular {
            // The second axis varies fastest in both native and Partdown order.
            dir1: Dir(Vec3::X),
            count1: nx.into(),
            spacing1: dx.into(),
            dir2: Some(Dir(Vec3::Y)),
            count2: Some(ny.into()),
            spacing2: Some(dy.into()),
            reference1: None,
            reference2: None,
            skip: Vec::new(),
            skip_members: Vec::new(),
            alignment: Default::default(),
            alignment2: Default::default(),
            reversed: false,
            reversed2: false,
            distance1: Default::default(),
            distance2: Default::default(),
            extent1: None,
            extent2: None,
            copy_at_end1: false,
            copy_at_end2: false,
            spacing_list1: Vec::new(),
            spacing_list2: Vec::new(),
        },
        faces: Vec::new(),
        faces_body: None,
        bodies: Vec::new(),
        placements: Vec::new(),
        components: Vec::new(),
        occurrences: Vec::new(),
        seeds: Vec::new(),
        join: false,
        blend_copies_together: false,
    }
}

pub(super) fn drill(position: Vec3, at: PointExpr, diameter: &str) -> FeatureKind {
    FeatureKind::Hole {
        position: FacePick(position),
        at: Some(at),
        direction: dir_expr(-Vec3::Z),
        diameter: diameter.into(),
        depth: None,
        hole: HoleKind::default(),
        points: None,
        auto_thread_diameter: false,
        saved_drill_for: None,
        clearance: None,
        thread: None,
        thread_depth: None,
        hand: Default::default(),
        thread_class: None,
        modeled: false,
        ease_out: None,
        face_as_drawn: false,
        half_turn_flanks: false,
        drilled_then_sized: false,
        to: None,
        to_ref: None,
        references: Vec::new(),
        old_surface_start: false,
        mirror_outward: false,
        measure_from: Default::default(),
        hardware: None,
        from_position: false,
        position_in_component: false,
        far: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = include_str!("../../tests/partdown/base.part");
    const STRIP: &str = include_str!("../../tests/partdown/strip.part");

    #[test]
    fn dimensions_remain_native_expressions() {
        let src = r#"partdown 3
part "Plate" {
    param deep = 6 mm in 2..10 mm
    sketch plan on xy { outline = rect(30 mm, 20 mm) }
    stock = extrude(plan, deep)
}"#;
        let mut doc = document(src).unwrap();
        assert_eq!(doc.features.len(), 1);
        doc.set_param("deep", "8 mm", None, None).unwrap();
        let FeatureKind::Box { height, corner, centred, .. } = &doc.features[0].kind else { panic!("expected a box") };
        assert!(*centred);
        assert_eq!(height.as_str(), "deep");
        let (values, errors) = doc.param_values();
        assert!(errors.is_empty());
        assert_eq!(Document::eval_in(&values, &corner[2], solidcraft_doc::expr::Kind::Length).unwrap(), 4.0);
    }

    #[test]
    fn diameter_and_count_have_distinct_units() {
        let doc = document(BASE).unwrap();
        assert!(doc.params.iter().any(|p| p.name == "bore" && p.unit == "mm"));
        assert!(doc.features.iter().any(|f| matches!(&f.kind, FeatureKind::Hole { diameter, .. } if diameter.as_str() == "bore")));
        let doc = document(STRIP).unwrap();
        assert!(doc.params.iter().any(|p| p.name == "count" && p.unit.is_empty()));
    }

    #[test]
    fn native_grid_keeps_its_center_when_spacing_changes() {
        let mut doc = document(BASE).unwrap();
        doc.set_param("span", "60 mm", None, None).unwrap();
        let FeatureKind::Hole { at: Some(at), .. } = &doc.features[1].kind else { panic!("expected a seed") };
        let FeatureKind::Pattern { pattern: PatternKind::Rectangular { spacing1, .. }, .. } = &doc.features[2].kind else {
            panic!("expected a grid")
        };
        let (values, errors) = doc.param_values();
        assert!(errors.is_empty());
        let eval = |s: &str| Document::eval_in(&values, s, solidcraft_doc::expr::Kind::Length).unwrap();
        assert_eq!(eval(&at[0]), -30.);
        assert_eq!(eval(&at[1]), -10.);
        assert_eq!(eval(spacing1), 60.);
    }

    #[test]
    fn writeback_ignores_only_an_unchanged_inactive_pick() {
        let source = document(BASE).unwrap();
        let mut live = source.clone();
        live.set_param("span", "60 mm", None, None).unwrap();
        let fresh = document(&BASE.replace("48 mm", "60 mm")).unwrap();
        assert!(same_after_edit(&source, &live, &mut fresh.clone()));
        let FeatureKind::Hole { position, .. } = &mut live.features[1].kind else { panic!("expected a seed") };
        position.0 = Vec3::ZERO;
        assert!(!same_after_edit(&source, &live, &mut fresh.clone()));

        let original = document(STRIP).unwrap();
        let mut live = original.clone();
        live.set_param("pitch", "18 mm", None, None).unwrap();
        let mut fresh = document(&STRIP.replace("16 mm", "18 mm")).unwrap();
        assert!(!same_after_edit(&original, &live, &mut fresh));
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn both_packaged_examples_replay_through_the_document_evaluator() {
        for src in [BASE, STRIP] {
            let doc = document(src).unwrap();
            let mut model = solidcraft_doc::Model::new();
            model.evaluate(&doc);
            assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
            assert_eq!(model.state().bodies.len(), 1);
        }
    }
}
