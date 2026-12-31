//! A fit point spline drawn in a 3D sketch saves its tangent handles once it is given them: the
//! ends of the handles on the spline (`handles`), and on each handle's drawn line which spline and
//! fit point it belongs to (`handle_of`) (#29544). An older design opens unchanged, its splines
//! running through their fit points alone. The last release warns about the newer format number,
//! draws the spline through its fit points and shows the handles as ordinary 3D lines.

#[cfg(test)]
mod tests {
    use cad_values::Vec3;
    use serde_json::{Value, json};
    use solidcraft_sketch::{Sketch, WireSpace};

    #[test]
    fn older_3d_splines_open_without_handles_and_new_ones_keep_theirs() {
        let mut sketch = Sketch::new();
        sketch.view.three_d = true;
        let fit = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(12.0, 5.0, 8.0), Vec3::new(24.0, 1.0, 15.0)];
        let spline = sketch.add_drawn_wire_in(&fit, WireSpace::Component).unwrap();
        let design = |sketch: &Sketch| {
            let mut doc = crate::Document::new("3D spline handles");
            doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sketch.clone() }, None)
                .unwrap();
            doc.to_json()
        };
        let open = |text: &str| match &crate::format::read(text).unwrap().features[0].kind {
            crate::FeatureKind::Sketch { sketch, .. } => sketch.wires.clone(),
            _ => panic!("expected sketch feature"),
        };
        let mut old: Value = serde_json::from_str(&design(&sketch)).unwrap();
        old["format"] = json!(crate::format::format_string(crate::format::FORMAT - 1));
        old.as_object_mut().unwrap().remove("format_pending");
        assert_eq!(open(&old.to_string()), sketch.wires, "the spline opens as it was saved");

        let lines = sketch.add_wire_handles(&spline).unwrap();
        sketch.move_drawn_point(&lines[0], 1, Vec3::new(0.0, 0.0, 6.0)).unwrap();
        assert_eq!(open(&design(&sketch)), sketch.wires);
    }
}
