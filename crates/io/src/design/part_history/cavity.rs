//! Build the cutter as an ordinary editable import with its own placement
//! and scale operations. Combine consumes it, retaining the stock's identity.
use super::*;
use solidcraft_doc::OffsetEdges;

impl Context<'_> {
    pub(super) fn cavity(&mut self, doc: &mut Document, item: &Item, args: &[Argument]) -> Result<()> {
        let stock = self.stock.ok_or("cut requires stock")?;
        validate(args, 0, &["import", "origin", "solid", "named", "scale", "gap"])?;
        let mut import = args.iter().find(|a| a.label.as_deref() == Some("import")).ok_or("missing cavity tool")?.clone();
        import.label = None;
        import.label_span = None;
        let mut tool_args = vec![import];
        tool_args.extend(args.iter().filter(|a| !matches!(a.label.as_deref(), Some("import" | "gap"))).cloned());
        let mut tool = item.clone();
        tool.name = format!("{}.tool", item.name);
        let start = doc.features.len();
        part_step::import_tool(doc, self.source, self.file, &tool, &tool_args)?;
        let names = &doc.features.get(start).ok_or("missing cavity tool")?.body_names;
        let [body] = names.as_slice() else { return Err("expected one solid cutter".into()) };
        let offset = if let Some(id) = arg(args, "gap") {
            let gap = self.eval.length(id)?;
            if !gap.is_finite() || gap < 0. {
                return Err("gap must be a nonnegative length".into());
            }
            (gap != 0.).then(|| format!("{gap} mm").into())
        } else {
            None
        };
        let cut = FeatureKind::Combine {
            target: stock.to_owned().into(),
            tools: vec![body.clone().into()],
            tool_features: vec![],
            operation: Operation::Cut,
            keep_tools: false,
            offset,
            offset_edges: OffsetEdges::Sharp,
            offset_faces: vec![],
            offset_radius: None,
            placement: vec![],
        };
        doc.add_feature(cut, Some(&item.name)).map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;
    use solidcraft_kernel::{box_solid, measure_mass, step_export};

    fn fixture(options: &str) -> PartSource {
        let block = box_solid(Vec3::new(-5., -4., 0.), Vec3::new(5., 4., 10.)).unwrap();
        let bytes = step_export(&[&block], "Cavity tooling").unwrap().into_bytes();
        PartSource {
            root: format!(
                r#"partdown 3
part "Locator" {{
    sketch footprint on xy {{ rim = rect(50 mm, 40 mm) }}
    base = extrude(footprint, 20 mm, down: true)
    seat = cut(import: "insert.step", {options})
}}"#
            ),
            assets: BTreeMap::from([("insert.step".to_string(), bytes)]),
            ..Default::default()
        }
    }

    #[test]
    fn combine_removes_the_translated_and_scaled_import() {
        let source = fixture("origin: [0,0,4 mm], scale: 1.5");
        let doc = document(&source).unwrap();
        assert!(matches!(&doc.features.last().unwrap().kind, FeatureKind::Combine { operation: Operation::Cut, keep_tools: false, .. }));
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        assert_eq!(model.state().bodies.len(), 1);
        let m = measure_mass(&model.state().bodies[0].body).unwrap();
        assert!((m.volume - (50. * 40. * 20. - 15. * 12. * 6.)).abs() < 1e-5, "{m:?}");
    }

    #[test]
    fn clearance_is_a_sharp_native_offset_and_invalid_tools_fail() {
        let mut source = fixture("origin: [0,0,5 mm], gap: 0.2 mm");
        let doc = document(&source).unwrap();
        let FeatureKind::Combine { offset: Some(offset), offset_edges: OffsetEdges::Sharp, .. } = &doc.features.last().unwrap().kind else {
            panic!("missing offset")
        };
        assert_eq!(offset.as_str(), "0.2 mm");
        source.assets.clear();
        assert!(document(&source).is_err());
        for bad in ["origin: [0,0]", "scale: -1", "gap: -2 mm", "gap: 1 deg", "extra: true"] {
            assert!(document(&fixture(bad)).is_err(), "{bad}");
        }
    }
}
