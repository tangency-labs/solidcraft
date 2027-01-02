use super::*;
use cad_geom::det::DetMath;

const BOARD: &str = r#"(kicad_pcb
  (version 20250101)
  (general (thickness 1.6))
  (gr_line (start 0 0) (end 20 0) (layer "Edge.Cuts"))
  (gr_line (start 20 10) (end 0 10) (layer "Edge.Cuts"))
  (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts"))
  (gr_line (start 0 10) (end 0 0) (layer "Edge.Cuts"))
  (footprint "Device:R_0603" (layer "F.Cu") (at 10.25 20.5 90)
    (property "Reference" "R7")
    (property "Value" "10k")
    (model "${KICAD9_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603.step"
      (offset (xyz 0 0 0.1))
      (scale (xyz 1 1 1))
      (rotate (xyz 0 0 90))
    )
  )
)"#;

#[test]
fn reads_the_board_thickness_without_building_the_board() {
    assert_eq!(kicad_board_thickness(BOARD.as_bytes()), Some(1.6));
    assert_eq!(kicad_board_thickness(b"(kicad_pcb (version 20240108))"), None);
    assert_eq!(kicad_board_thickness(b"not a board"), None);
}

/// A pad the import draws as a plain rectangle of its size (a skewed trapezoid, a custom pad, a
/// shape it does not know) is counted in one warning per kind; exact shapes say nothing.
#[test]
fn pads_drawn_as_plain_rectangles_are_counted_in_the_warnings() {
    let pad = |shape: &str, extra: &str| format!(r#"(pad "1" smd {shape} (at 0 0) (size 1 1) {extra} (layers "F.Cu"))"#);
    let source = format!(
        r#"(kicad_pcb (general (thickness 1.6))
      (footprint "test:pads" (layer "F.Cu") (at 5 5)
        {} {} {} {} {} {} {}))"#,
        pad("trapezoid", "(rect_delta 0 0.2)"),
        pad("trapezoid", "(rect_delta 0.1 0)"),
        pad("trapezoid", "(rect_delta 0 0)"),
        pad("custom", ""),
        pad("rect", ""),
        pad("roundrect", "(roundrect_rratio 0.25)"),
        pad("hexagon", ""),
    );
    let board = parse_kicad_board(source.as_bytes(), "pads.kicad_pcb").unwrap();
    assert_eq!(
        board.warnings,
        [
            "2 trapezoid pads are drawn as a plain rectangle of their size",
            "1 custom pad is drawn as a plain rectangle of its size",
            "1 other-shaped pad is drawn as a plain rectangle of its size",
        ]
    );
}

/// A board thickness outside what the import believes is replaced by 1.6 mm, and the warning
/// names the value and the replacement; a thickness in range, or none, says nothing.
#[test]
fn a_board_thickness_that_is_replaced_is_named_in_the_warnings() {
    // A caller who gives a thickness replaces the board's anyway: no word about 1.6 mm.
    for source in ["(kicad_pcb (general (thickness 5000)))", "(kicad_pcb (general (thickness 0.001)))", "(kicad_pcb (general (thickness thick)))"] {
        let options = KicadOptions { thickness: Some(0.8), ..KicadOptions::default() };
        let board = parse_kicad_board_with(source.as_bytes(), "given.kicad_pcb", options).unwrap();
        assert!(board.warnings.is_empty(), "{source}: {:?}", board.warnings);
    }
    let thin = parse_kicad_board(b"(kicad_pcb (general (thickness 0.001)))", "thin.kicad_pcb").unwrap();
    assert_eq!(thin.thickness, 1.6);
    assert_eq!(thin.warnings, ["the board's thickness 0.001 mm is outside 0.01 to 1000 mm, so 1.6 mm is used"]);
    let thick = parse_kicad_board(b"(kicad_pcb (general (thickness 5000)))", "thick.kicad_pcb").unwrap();
    assert_eq!(thick.warnings, ["the board's thickness 5000 mm is outside 0.01 to 1000 mm, so 1.6 mm is used"]);
    let text = parse_kicad_board(b"(kicad_pcb (general (thickness thick)))", "text.kicad_pcb").unwrap();
    assert_eq!(text.warnings, ["the board's thickness could not be read, so 1.6 mm is used"]);
    for source in ["(kicad_pcb (general (thickness 0.8)))", "(kicad_pcb (general))", "(kicad_pcb)"] {
        let board = parse_kicad_board(source.as_bytes(), "ok.kicad_pcb").unwrap();
        assert!(board.warnings.is_empty(), "{source}: {:?}", board.warnings);
    }
}

#[test]
fn parses_thickness_footprint_properties_and_model_transform() {
    let board = parse_kicad_board(BOARD.as_bytes(), "test.kicad_pcb").unwrap();
    assert_eq!(board.name, "test");
    assert_eq!(board.thickness, 1.6);
    let [footprint] = board.footprints.as_slice() else { panic!("expected one footprint") };
    assert_eq!(footprint.reference, "R7");
    assert_eq!(footprint.value, "10k");
    assert_eq!(footprint.layer, "F.Cu");
    assert_eq!(footprint.at, [10.25, 20.5, 90.0]);
    let [model] = footprint.models.as_slice() else { panic!("expected one model") };
    assert_eq!(model.path, "${KICAD9_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603.step");
    assert_eq!(model.at, [0.0, 0.0, 0.1]);
    assert_eq!(model.scale, [1.0; 3]);
    assert_eq!(model.rotate, [0.0, 0.0, 90.0]);
    assert_eq!(board.outlines.len(), 1);
    assert_eq!(board.outlines[0].len(), 4);
}

#[test]
fn footprint_rotation_maps_from_kicads_y_down_frame() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "test:rotated" (layer "F.Cu") (at 10 20 90)))"#;
    let board = parse_kicad_board(source.as_bytes(), "rotation.kicad_pcb").unwrap();
    let footprint = board.footprints.first().expect("footprint");
    let point = solidcraft_doc::apply_point(&footprint_place(footprint, false, 1.6), Vec3::new(1.0, 0.0, 0.0));
    // KiCad turns a footprint at +90 a quarter turn counterclockwise, so its own +X points up
    // the board: board Y 20 goes to 19, which is world Y -19 once KiCad's Y down is flipped.
    assert!((point.x - 10.0).abs() < 1e-9, "{point:?}");
    assert!((point.y + 19.0).abs() < 1e-9, "{point:?}");
}

#[test]
fn models_stand_on_the_board_face_they_are_on() {
    let footprint = |layer: &str| KicadFootprint {
        reference: String::new(),
        value: String::new(),
        name: String::new(),
        fields: Vec::new(),
        uuid: String::new(),
        layer: layer.into(),
        at: [10.0, 20.0, 90.0],
        models: Vec::new(),
        pads: Vec::new(),
        graphics: Vec::new(),
        texts: Vec::new(),
    };
    let front = solidcraft_doc::apply_point(&footprint_place(&footprint("F.Cu"), false, 1.6), Vec3::ZERO);
    let back = solidcraft_doc::apply_point(&footprint_place(&footprint("B.Cu"), true, 1.6), Vec3::ZERO);
    assert!((front.z - 1.6).abs() < 1e-9, "a front model stands on the top face: {front:?}");
    assert!(back.z.abs() < 1e-9, "a back model starts at the bottom face: {back:?}");
}

#[test]
fn model_offset_accepts_kicads_legacy_inches_token() {
    let source = r#"(kicad_pcb (footprint "part" (at 0 0)
      (model "part.step" (at (xyz 1 0 0)))
      (model "part2.step" (offset (xyz 1 0 0)))))"#;
    let board = parse_kicad_board(source.as_bytes(), "inches.kicad_pcb").unwrap();
    let models = &board.footprints[0].models;
    // KiCad's `at` token still carries the legacy inch offset; `offset` is millimetres.
    assert!((models[0].at[0] - 25.4).abs() < 1e-9, "{:?}", models[0].at);
    assert!((models[1].at[0] - 1.0).abs() < 1e-9, "{:?}", models[1].at);
}

#[test]
fn model_rotation_is_applied_in_its_local_frame() {
    let model = KicadModel { path: String::new(), at: [0.0; 3], scale: [1.0; 3], rotate: [0.0, 0.0, 90.0] };
    // KiCad's +90 turns the model the other way in its Y-up world, so its own +X points to -Y.
    let point = solidcraft_doc::apply_point(&model_local_matrix(&model, false), Vec3::X);
    assert!(point.x.abs() < 1e-9, "{point:?}");
    assert!((point.y + 1.0).abs() < 1e-9, "{point:?}");
}

#[test]
fn model_rotation_order_is_x_then_y_then_z() {
    let model = KicadModel { path: String::new(), at: [0.0; 3], scale: [1.0; 3], rotate: [90.0, 0.0, 90.0] };
    let m = model_local_matrix(&model, false);
    let x = solidcraft_doc::apply_vector(&m, Vec3::X);
    let z = solidcraft_doc::apply_vector(&m, Vec3::Z);
    // KiCad 10.0.1 puts this model's +X at world -Y and its +Z at world +X.
    assert!(x.x.abs() < 1e-9 && (x.y + 1.0).abs() < 1e-9 && x.z.abs() < 1e-9, "{x:?}");
    assert!((z.x - 1.0).abs() < 1e-9 && z.y.abs() < 1e-9 && z.z.abs() < 1e-9, "{z:?}");
}

#[test]
fn a_back_side_model_is_turned_over_under_the_board() {
    let model = KicadModel { path: String::new(), at: [0.0; 3], scale: [1.0; 3], rotate: [0.0; 3] };
    let m = model_local_matrix(&model, true);
    let x = solidcraft_doc::apply_vector(&m, Vec3::X);
    let z = solidcraft_doc::apply_vector(&m, Vec3::Z);
    // A half turn about X keeps +X and takes +Z down, as KiCad does for the back.
    assert!((x.x - 1.0).abs() < 1e-9 && x.y.abs() < 1e-9 && x.z.abs() < 1e-9, "{x:?}");
    assert!(z.x.abs() < 1e-9 && z.y.abs() < 1e-9 && (z.z + 1.0).abs() < 1e-9, "{z:?}");
}

#[test]
fn a_back_side_model_offset_is_turned_over_with_the_model() {
    let model = KicadModel { path: String::new(), at: [-24.6, -12.8, 0.5], scale: [1.0; 3], rotate: [0.0; 3] };
    let origin = solidcraft_doc::apply_point(&model_local_matrix(&model, true), Vec3::ZERO);
    // KiCad 10.0.1 turns a back-side footprint's model over together with its offset: X stays,
    // Y is reversed, and a positive Z offset moves the model away from the board, which is down.
    assert!((origin.x + 24.6).abs() < 1e-9 && (origin.y - 12.8).abs() < 1e-9 && (origin.z + 0.5).abs() < 1e-9, "{origin:?}");
    let front = solidcraft_doc::apply_point(&model_local_matrix(&model, false), Vec3::ZERO);
    assert!((front.x + 24.6).abs() < 1e-9 && (front.y + 12.8).abs() < 1e-9 && (front.z - 0.5).abs() < 1e-9, "{front:?}");
}

#[test]
fn builds_a_closed_mesh_from_a_concave_outline() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_line (start 0 0) (end 20 0) (layer "Edge.Cuts"))
      (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 20 10) (end 10 10) (layer "Edge.Cuts"))
      (gr_line (start 10 10) (end 10 20) (layer "Edge.Cuts"))
      (gr_line (start 10 20) (end 0 20) (layer "Edge.Cuts"))
      (gr_line (start 0 20) (end 0 0) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "board.kicad_pcb").unwrap();
    let mesh = kicad_board_mesh(&board, board.thickness).unwrap();
    assert!(!mesh.positions.is_empty());
    assert!(mesh.triangles.iter().flatten().all(|index| (*index as usize) < mesh.positions.len()));
    let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
    let measure = solidcraft_kernel::measure(&body).unwrap();
    assert!((measure.volume - 300.0 * 1.6).abs() < 1.0, "{measure:?}");
    assert!((measure.bbox.min.y + 20.0).abs() < 1e-9, "KiCad's Y is mapped to -Y: {measure:?}");
}

#[test]
fn an_outline_whose_lines_miss_each_other_by_nanometres_is_closed() {
    // A 20 x 10 board as KiCad can save it: every corner has a gap of 1 to 6 nm between the end of
    // one line and the start of the next. KiCad reads this outline as closed.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_line (start 0 0) (end 20 0) (layer "Edge.Cuts"))
      (gr_line (start 20.000006 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 20 10.000001) (end 0.000002 10) (layer "Edge.Cuts"))
      (gr_line (start 0 10) (end 0 0.000004) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "gaps.kicad_pcb").unwrap();
    assert!(board.warnings.is_empty(), "{:?}", board.warnings);
    let [outline] = board.outlines.as_slice() else { panic!("expected one outline: {:?}", board.outlines) };
    assert_eq!(outline.len(), 4, "one point per corner: {outline:?}");
    let mesh = kicad_board_mesh(&board, board.thickness).unwrap();
    let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
    let measure = solidcraft_kernel::measure(&body).unwrap();
    assert!((measure.volume - 200.0 * 1.6).abs() < 1e-3, "{measure:?}");
}

#[test]
fn an_outline_piece_shorter_than_the_joining_distance_is_kept() {
    // The outline's last piece is 0.005 mm long, so the corner before it is already within the
    // joining distance of the start. The piece still belongs to the outline: five corners, and
    // nothing left over.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_line (start 0 0) (end 20 0) (layer "Edge.Cuts"))
      (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 20 10) (end 0 10) (layer "Edge.Cuts"))
      (gr_line (start 0 10) (end 0 0.005) (layer "Edge.Cuts"))
      (gr_line (start 0 0.005) (end 0 0) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "short.kicad_pcb").unwrap();
    assert!(board.warnings.is_empty(), "{:?}", board.warnings);
    let [outline] = board.outlines.as_slice() else { panic!("expected one outline: {:?}", board.outlines) };
    assert_eq!(outline.len(), 5, "{outline:?}");
    // Short pieces right after the start do not close on themselves either.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_line (start 0 0) (end 0.003 0) (layer "Edge.Cuts"))
      (gr_line (start 0.003 0) (end 0.006 0) (layer "Edge.Cuts"))
      (gr_line (start 0.006 0) (end 0.009 0) (layer "Edge.Cuts"))
      (gr_line (start 0.009 0) (end 20 0) (layer "Edge.Cuts"))
      (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 20 10) (end 0 10) (layer "Edge.Cuts"))
      (gr_line (start 0 10) (end 0 0) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "short-start.kicad_pcb").unwrap();
    assert!(board.warnings.is_empty(), "{:?}", board.warnings);
    let [outline] = board.outlines.as_slice() else { panic!("expected one outline: {:?}", board.outlines) };
    assert_eq!(outline.len(), 7, "{outline:?}");
}

#[test]
fn an_outline_with_its_ends_piled_in_one_place_is_given_up_not_searched_forever() {
    // 12,000 short pieces zigzag inside one 0.01 mm square, so every step of the join would look at
    // every end left: about 144 million looks. The join stops at its limit and says so. A closed
    // square drawn before the pile is not kept either: the board gets no outline, not part of one.
    let given_up = "the Edge.Cuts outline has too many ends in one place to join";
    let mut source = String::from("(kicad_pcb (general (thickness 1.6))\n(gr_rect (start 10 10) (end 20 20) (layer \"Edge.Cuts\"))\n");
    let point = |i: usize| (0.002 + 0.002 * (i % 2) as f64, 0.0005 + 5e-7 * i as f64);
    for i in 0..12_000 {
        let ((x0, y0), (x1, y1)) = (point(i), point(i + 1));
        source.push_str(&format!("(gr_line (start {x0:.7} {y0:.7}) (end {x1:.7} {y1:.7}) (layer \"Edge.Cuts\"))\n"));
    }
    source.push(')');
    let board = parse_kicad_board(source.as_bytes(), "pile.kicad_pcb").unwrap();
    assert!(board.outlines.is_empty(), "{} outlines", board.outlines.len());
    assert!(board.warnings.iter().any(|w| w == given_up), "{:?}", board.warnings);

    // Pieces of no length skip the search for a next piece, but taking each one out of the grid
    // still looks through every end in its cell: 100,000 of them in one spot is 2 × 10¹⁰ looks
    // unless that counts toward the limit too.
    let mut source = String::from("(kicad_pcb (general (thickness 1.6))\n");
    for _ in 0..100_000 {
        source.push_str("(gr_line (start 0.005 0.005) (end 0.005 0.005) (layer \"Edge.Cuts\"))\n");
    }
    source.push(')');
    let started = std::time::Instant::now();
    let board = parse_kicad_board(source.as_bytes(), "points.kicad_pcb").unwrap();
    assert!(board.outlines.is_empty(), "{} outlines", board.outlines.len());
    assert!(board.warnings.iter().any(|w| w == given_up), "{:?}", board.warnings.iter().take(3).collect::<Vec<_>>());
    assert!(started.elapsed() < std::time::Duration::from_secs(30), "{:?}", started.elapsed());
}

#[test]
fn an_outline_with_a_real_gap_stays_open() {
    // The last line stops 0.02 mm short of the first corner: more than the 0.01 mm KiCad joins.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_line (start 0 0) (end 20 0) (layer "Edge.Cuts"))
      (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 20 10) (end 0 10) (layer "Edge.Cuts"))
      (gr_line (start 0 10) (end 0 0.02) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "open.kicad_pcb").unwrap();
    assert!(board.outlines.is_empty(), "{:?}", board.outlines);
    assert_eq!(board.warnings, ["skipped an open Edge.Cuts contour"]);
}

#[test]
fn an_exact_continuation_is_joined_before_one_across_a_gap() {
    // Two squares whose corners are 5 nm apart: each closes on its own lines, not on the other's.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_line (start 0 0) (end 10 0) (layer "Edge.Cuts"))
      (gr_line (start 10.000005 0) (end 20 0) (layer "Edge.Cuts"))
      (gr_line (start 10 0) (end 10 10) (layer "Edge.Cuts"))
      (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 10 10) (end 0 10) (layer "Edge.Cuts"))
      (gr_line (start 20 10) (end 10.000005 10) (layer "Edge.Cuts"))
      (gr_line (start 0 10) (end 0 0) (layer "Edge.Cuts"))
      (gr_line (start 10.000005 10) (end 10.000005 0) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "pair.kicad_pcb").unwrap();
    assert!(board.warnings.is_empty(), "{:?}", board.warnings);
    assert_eq!(board.outlines.len(), 2, "{:?}", board.outlines);
    assert!(board.outlines.iter().all(|outline| outline.len() == 4), "{:?}", board.outlines);
}

#[test]
fn the_import_reports_the_outlines_lower_left_corner() {
    // A board drawn away from KiCad's origin: world X 30..90, and KiCad's Y 40..70 becomes
    // world Y -70..-40, so the lower-left corner is (30, -70).
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 30 40) (end 90 70) (layer "Edge.Cuts")))"#;
    let mut load = |_: &str| Err("no models".to_string());
    let imported = read_kicad(source.as_bytes(), "corner.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    assert_eq!(imported.corner, Some([30.0, -70.0]), "the corner the caller shifts the board by");
}

#[test]
fn a_model_that_stays_out_says_why_in_a_few_words() {
    // The kernel's own words, with its layers of context and the resolved path taken off.
    assert_eq!(short_reason("kernel internal error: STEP body preparation: This wire is not simple."), "this wire is not simple");
    assert_eq!(
        short_reason(r"C:\models\part.step: The system cannot find the file specified. (os error 2)"),
        "the system cannot find the file specified"
    );
    assert_eq!(short_reason("   "), "unsupported");
    assert!(short_reason(&"a very long reason ".repeat(20)).chars().count() <= 61);
    // A model that only partly came in says how much, and why; one that gave nothing says why.
    assert_eq!(
        model_loss_warning("DIN41612_C_2x16.step", 1, 33, "this wire is not simple"),
        "DIN41612_C_2x16.step: 1 of 33 solids not imported (this wire is not simple)"
    );
    assert_eq!(
        model_loss_warning("DIN41612_C_2x16.step", 33, 33, "this wire is not simple"),
        "DIN41612_C_2x16.step: not imported (this wire is not simple)"
    );
}

#[test]
fn curved_outlines_and_circular_cutouts_make_an_annular_board() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_circle (center 0 0) (end 10 0) (layer "Edge.Cuts"))
      (gr_circle (center 0 0) (end 3 0) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "ring.kicad_pcb").unwrap();
    assert_eq!(board.outlines.len(), 2);
    let mesh = kicad_board_mesh(&board, 1.6).unwrap();
    let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
    let measure = solidcraft_kernel::measure(&body).unwrap();
    let expected = std::f64::consts::PI * (100.0 - 9.0) * 1.6;
    assert!((measure.volume - expected).abs() < expected * 0.01, "{measure:?}");
}

/// KiCad 5 wrote an arc as `(start centre) (end first-point) (angle degrees)`, positive clockwise
/// on the board as drawn. A 20 by 10 board with 2 mm round corners, drawn that way, is one closed
/// outline of the area the corners leave: 200 less four corners of 2 * 2 * (1 - pi / 4).
#[test]
fn a_kicad_5_boards_rounded_corners_are_arcs_of_its_outline() {
    let source = r#"(kicad_pcb (version 20171130) (general (thickness 1.6))
      (gr_line (start 2 0) (end 18 0) (layer Edge.Cuts) (width 0.1))
      (gr_arc (start 18 2) (end 18 0) (angle 90) (layer Edge.Cuts) (width 0.1))
      (gr_line (start 20 2) (end 20 8) (layer Edge.Cuts) (width 0.1))
      (gr_arc (start 18 8) (end 20 8) (angle 90) (layer Edge.Cuts) (width 0.1))
      (gr_line (start 18 10) (end 2 10) (layer Edge.Cuts) (width 0.1))
      (gr_arc (start 2 8) (end 2 10) (angle 90) (layer Edge.Cuts) (width 0.1))
      (gr_line (start 0 8) (end 0 2) (layer Edge.Cuts) (width 0.1))
      (gr_arc (start 2 2) (end 0 2) (angle 90) (layer Edge.Cuts) (width 0.1)))"#;
    let board = parse_kicad_board(source.as_bytes(), "rounded.kicad_pcb").unwrap();
    assert_eq!(board.warnings, Vec::<String>::new());
    let [outline] = board.outlines.as_slice() else { panic!("expected one closed outline, got {}", board.outlines.len()) };
    let twice_area: f64 = outline.iter().zip(outline.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
    let expected = 200.0 - 4.0 * 4.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    // The outline is a polygon whose chords stay within CURVE_TOLERANCE of the arcs.
    assert!((twice_area.abs() / 2.0 - expected).abs() < 0.2, "area {} not {expected}", twice_area.abs() / 2.0);
    // A footprint's own arcs are written the same way, in its own frame.
    let footprint = r#"(kicad_pcb (general (thickness 1.6))
      (module "m" (layer F.Cu) (at 10 10 90)
        (fp_arc (start 0 0) (end 2 0) (angle -90) (layer Edge.Cuts) (width 0.1))))"#;
    let board = parse_kicad_board(footprint.as_bytes(), "arc.kicad_pcb").unwrap();
    let [arc] = board.footprints[0].graphics.as_slice() else { panic!("expected the footprint's arc") };
    // From (2, 0) a quarter turn anticlockwise on the board (negative angle), about (0, 0).
    let [a, m, b] = arc.circular.clone().unwrap().try_into().unwrap();
    let close = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9;
    let half = std::f64::consts::FRAC_1_SQRT_2 * 2.0;
    assert!(close(a, [2.0, 0.0]) && close(m, [half, -half]) && close(b, [0.0, -2.0]), "{:?}", arc.circular);
    // An angle that is no turn at all is skipped with a word, not drawn as a point.
    let flat = r#"(kicad_pcb (general (thickness 1.6))
      (gr_arc (start 2 2) (end 0 2) (angle 0) (layer Edge.Cuts)))"#;
    let board = parse_kicad_board(flat.as_bytes(), "flat.kicad_pcb").unwrap();
    assert!(board.warnings.iter().any(|w| w.contains("angle")), "{:?}", board.warnings);
}

/// KiCad 10 gives a rectangle round corners with `(radius r)` and writes an arc in a polygon's
/// outline among its points, without its ends as points. Both are exact arcs of the board's outline,
/// in a footprint too. The areas are worked out by hand, and KiCad 10.0.8's own board statistics
/// agree for these boards (1478.5, 1306.8, 706.8, 353.4, 192.3 and 198.1 mm2): a round corner of
/// radius r takes (1 - pi / 4) r^2 off a square one.
#[test]
fn round_corners_of_rectangles_and_arcs_of_polygons_are_arcs_of_the_outline() {
    let corner = |r: f64| (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let disc = |r: f64| std::f64::consts::PI * r * r;
    let fp = |at: &str, layer: &str, item: &str| format!(r#"(footprint "t:t" (layer "{layer}") (at {at}) ({item} (layer "Edge.Cuts")))"#);
    let gr = |item: &str| format!(r#"({item} (layer "Edge.Cuts"))"#);
    let quarter = "(arc (start 140 80) (mid 147.071068 82.928932) (end 150 90))";
    let in_footprint = "fp_poly (pts (xy -10 -5) (arc (start 7 -5) (mid 9.12132 -4.12132) (end 10 -2)) (xy 10 5) (xy -10 5))";
    for (name, item, area, arcs) in [
        ("rectangle", gr("gr_rect (start 100 80) (end 150 110) (radius 5)"), 1500.0 - 4.0 * corner(5.0), 4),
        ("rectangle drawn backwards", gr("gr_rect (start 150 110) (end 100 80) (radius 5)"), 1500.0 - 4.0 * corner(5.0), 4),
        // KiCad takes at most half the shorter side, and no negative radius.
        ("radius too large", gr("gr_rect (start 100 80) (end 150 110) (radius 20)"), 1500.0 - 4.0 * corner(15.0), 4),
        ("radius below zero", gr("gr_rect (start 100 80) (end 150 110) (radius -5)"), 1500.0, 0),
        // Its height comes out as 2.8000000000000114, a hair over twice the radius.
        ("slot", gr("gr_rect (start 242.1 193.5) (end 261.2 196.3) (radius 1.4)"), 19.1 * 2.8 - 4.0 * corner(1.4), 4),
        ("square as a circle", gr("gr_rect (start 100 80) (end 130 110) (radius 15)"), disc(15.0), 1),
        ("polygon", gr(&format!("gr_poly (pts (xy 100 80) {quarter} (xy 150 110) (xy 100 110))")), 1500.0 - corner(10.0), 1),
        (
            "ends given again",
            gr(&format!("gr_poly (pts (xy 100 80) (xy 140 80) {quarter} (xy 150 90) (xy 150 110) (xy 100 110))")),
            1500.0 - corner(10.0),
            1,
        ),
        ("one arc", gr("gr_poly (pts (xy 100 80) (arc (start 100 110) (mid 115 95) (end 100 80)))"), disc(15.0) / 2.0, 1),
        (
            "arcs only",
            gr("gr_poly (pts (arc (start 100 80) (mid 115 95) (end 100 110)) (arc (start 100 110) (mid 85 95) (end 100 80)))"),
            disc(15.0),
            1,
        ),
        ("turned footprint", fp("100 100 30", "F.Cu", "fp_rect (start -10 -5) (end 10 5) (radius 3)"), 200.0 - 4.0 * corner(3.0), 4),
        ("footprint on the back", fp("100 100 30", "B.Cu", "fp_rect (start -10 -5) (end 10 5) (radius 3)"), 200.0 - 4.0 * corner(3.0), 4),
        ("polygon in a turned footprint", fp("100 100 30", "F.Cu", in_footprint), 200.0 - corner(3.0), 1),
    ] {
        let source = format!("(kicad_pcb (general (thickness 1.6)) {item})");
        let board = parse_kicad_board(source.as_bytes(), "round.kicad_pcb").unwrap();
        assert_eq!(board.warnings, Vec::<String>::new(), "{name}");
        let [outline] = board.outline_profiles.as_slice() else { panic!("{name}: {} outlines", board.outline_profiles.len()) };
        let found = outline.signed_area().abs();
        // The file's own six decimals for an arc's middle move the area by less than this.
        assert!((found - area).abs() < 1e-3, "{name}: area {found}, not {area}");
        assert_eq!(outline.segs.iter().filter(|s| matches!(s, Seg2::Arc { .. })).count(), arcs, "{name}: {outline:?}");
    }
    // The round corner is the one KiCad shows: in the footprint its centre is (7, -2), Y down, which
    // a turn of 30 degrees about (100, 100) takes to this place, Y up.
    let source = format!("(kicad_pcb (general (thickness 1.6)) {})", fp("100 100 30", "F.Cu", in_footprint));
    let board = parse_kicad_board(source.as_bytes(), "round.kicad_pcb").unwrap();
    let centre = board.outline_profiles[0].segs.iter().find_map(|s| if let Seg2::Arc { center, .. } = s { Some(*center) } else { None }).unwrap();
    let (s, c) = (0.5, 3.0_f64.sqrt() / 2.0);
    let expected = Vec2::new(100.0 + 7.0 * c - 2.0 * s, -100.0 + 7.0 * s + 2.0 * c);
    assert!(centre.dist(expected) < 1e-4, "{centre:?}, not {expected:?}");
}

/// The arcs of a board's polygons share one limit on the points they are drawn with. Past it an arc is
/// drawn through its three points, and its exact outline stays whole.
#[test]
fn polygon_arcs_past_the_boards_limit_are_drawn_through_three_points() {
    let source = "(gr_poly (pts (xy 0 0) (arc (start 8 0) (mid 9.414214 0.585786) (end 10 2)) (xy 10 5)))";
    let expr = Parser { tokens: tokenize(source).unwrap(), next: 0, nodes: 0 }.expression(0).unwrap();
    let mut left = 1;
    let (fine, _) = poly_outline(&expr, &mut left).unwrap();
    assert_eq!(left, 0);
    assert!(fine.len() > 8, "{fine:?}");
    let (coarse, outline) = poly_outline(&expr, &mut left).unwrap();
    assert_eq!(coarse, [[0.0, 0.0], [8.0, 0.0], [9.414214, 0.585786], [10.0, 2.0], [10.0, 5.0]]);
    assert!(outline.unwrap().segs.iter().any(|s| matches!(s, Seg2::Arc { .. })));
}

/// A 50 x 30 board with round corners of 5 and a 10 x 10 cut-out with round corners of 2 is one
/// exact solid: 1500 - 100 mm2 less the corners of the first and with those of the second.
#[test]
fn a_board_with_round_corners_and_a_round_cornered_cutout_is_one_exact_solid() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 100 80) (end 150 110) (radius 5) (layer "Edge.Cuts"))
      (gr_rect (start 110 90) (end 120 100) (radius 2) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "rounded.kicad_pcb").unwrap();
    let (bodies, _, notes) = board_bodies(&board, 1.6, false).unwrap();
    assert_eq!(notes, Vec::<String>::new());
    let [body] = bodies.as_slice() else { panic!("{} bodies", bodies.len()) };
    let volume = solidcraft_kernel::measure(body).unwrap().volume;
    let expected = 1.6 * (1400.0 - (4.0 - std::f64::consts::PI) * (25.0 - 4.0));
    assert!((volume - expected).abs() < 1e-6, "{volume}, not {expected}");
}

/// Silkscreen, copper, a zone's fill and a solder mask opening keep round corners and arcs too.
#[test]
fn round_corners_and_polygon_arcs_are_drawn_on_every_layer() {
    let pi = std::f64::consts::PI;
    let rounded = 50.0 - (4.0 - pi) * 4.0;
    let polygon = 50.0 - (1.0 - pi / 4.0) * 4.0;
    let pts = "(pts (xy 5 5) (arc (start 13 5) (mid 14.414214 5.585786) (end 15 7)) (xy 15 10) (xy 5 10))";
    for layer in ["F.SilkS", "F.Cu"] {
        let filled = drawing_area(layer, "gr_rect (start 5 5) (end 15 10) (radius 2) (stroke (width 0) (type solid)) (fill yes)");
        assert!((filled - rounded).abs() < 0.02, "{layer}: {filled}, not {rounded}");
        // A line along a smooth outline covers its length times its width.
        let drawn = drawing_area(layer, "gr_rect (start 5 5) (end 15 10) (radius 2) (stroke (width 0.2) (type solid)) (fill no)");
        let expected = (30.0 - 16.0 + 4.0 * pi) * 0.2;
        assert!((drawn - expected).abs() < 0.01, "{layer}: {drawn}, not {expected}");
        let found = drawing_area(layer, &format!("gr_poly {pts} (stroke (width 0) (type solid)) (fill yes)"));
        assert!((found - polygon).abs() < 0.02, "{layer}: {found}, not {polygon}");
    }
    let zone = drawing_area("F.Cu", &format!(r#"zone (net 1) (filled_polygon (layer "F.Cu") {pts})"#));
    assert!((zone - polygon).abs() < 0.02, "zone: {zone}, not {polygon}");
    for (item, expected) in [("gr_rect (start 5 5) (end 15 10) (radius 2)".to_string(), rounded), (format!("gr_poly {pts}"), polygon)] {
        let item = format!(r#"({item} (stroke (width 0)) (fill yes) (layer "F.Mask"))"#);
        let opening = solder_mask_analytic_opening(&item, KicadHoles::None, "F.Mask", &solder_mask_import(&item, KicadHoles::None));
        assert!((opening - expected).abs() < 1e-3, "mask: {opening}, not {expected}");
    }
}

#[test]
fn drilled_pads_cut_holes_in_the_substrate() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "hole" (at 10 5) (layer "F.Cu")
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))))"#;
    let board = parse_kicad_board(source.as_bytes(), "holes.kicad_pcb").unwrap();
    assert_eq!(board.drills.len(), 1);
    assert_eq!(board.drills[0].center, [10.0, -5.0]);
    let mesh = kicad_board_mesh(&board, 1.6).unwrap();
    let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
    let measure = solidcraft_kernel::measure(&body).unwrap();
    let expected = (200.0 - std::f64::consts::PI * 0.25) * 1.6;
    assert!((measure.volume - expected).abs() < expected * 0.01, "{measure:?}");
}

/// A castellated hole (a drill centred on the board's edge) is cut as a half-hole in the edge, and
/// the board's other drills are kept: one drill reaching the outline used to drop every drill.
#[test]
fn a_castellated_hole_is_a_notch_and_keeps_the_other_drills() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "castle" (at 0 5) (layer "F.Cu")
        (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask")))
      (footprint "inner" (at 10 5) (layer "F.Cu")
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))))"#;
    let board = parse_kicad_board(source.as_bytes(), "castle.kicad_pcb").unwrap();
    assert_eq!(board.drills.len(), 2);
    let mesh = kicad_board_mesh(&board, 1.6).unwrap();
    let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
    let measure = solidcraft_kernel::measure(&body).unwrap();
    let disc = std::f64::consts::PI * 0.25;
    let expected = (200.0 - disc - disc / 2.0) * 1.6;
    // Tighter than the missing half-hole (0.63 mm3), loose enough for the polygon approximation.
    assert!((measure.volume - expected).abs() < 0.25, "{measure:?} against {expected}");
    let mut load = |_: &str| Err("none".to_string());
    let options = KicadOptions { representation: KicadRepresentation::Brep, ..KicadOptions::default() };
    let imported = read_kicad(source.as_bytes(), "castle.kicad_pcb", &options, &mut load).unwrap();
    assert!(imported.board_step.is_some(), "the board is a solid");
    assert!(!imported.feature.warnings.iter().any(|w| w.contains("drilled holes")), "{:?}", imported.feature.warnings);
}

/// A castellated hole is cut on every edge of the board, whichever of the outline's edges the drill
/// is centred on: a drill centred exactly on the outline (the right and bottom edges) was not found on the board and was
/// dropped with nothing said.
#[test]
fn a_castellated_hole_is_cut_on_every_edge() {
    let disc = std::f64::consts::PI;
    let expected = (200.0 - disc / 2.0) * 1.6;
    for (edge, at) in [("left", "0 5"), ("right", "20 5"), ("top", "10 0"), ("bottom", "10 10")] {
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
              (footprint "castle" (at {at}) (layer "F.Cu")
                (pad "1" thru_hole circle (at 0 0) (size 3 3) (drill 2) (layers "*.Cu" "*.Mask"))))"#
        );
        let board = parse_kicad_board(source.as_bytes(), "edge.kicad_pcb").unwrap();
        let mesh = kicad_board_mesh(&board, 1.6).unwrap();
        let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
        let volume = solidcraft_kernel::measure(&body).unwrap().volume;
        assert!((volume - expected).abs() < expected * 0.002, "{edge} edge: {volume} against {expected}");
        let mut load = |_: &str| Err("none".to_string());
        let options = KicadOptions { representation: KicadRepresentation::Brep, ..KicadOptions::default() };
        let imported = read_kicad(source.as_bytes(), "edge.kicad_pcb", &options, &mut load).unwrap();
        assert!(imported.board_step.is_some(), "{edge} edge: the board is a solid");
        assert!(imported.feature.warnings.is_empty(), "{edge} edge: {:?}", imported.feature.warnings);
    }
}

/// A drill across a cutout's edge opens into the cutout, wherever its centre is, and the board's
/// other drills are kept. As a solid such a board used to lose every drill, and a drill centred on
/// the edge or in the cutout was not cut, with nothing said.
#[test]
fn a_hole_across_a_cutouts_edge_opens_into_it() {
    let pi = std::f64::consts::PI;
    // A 0.5 mm radius disc cut 0.2 past its centre keeps r²(π − acos(0.2/r)) + 0.2·√(r² − 0.2²).
    let most = 0.25 * (pi - 0.4_f64.det_acos()) + 0.2 * 0.21_f64.sqrt();
    let half = pi * 0.125;
    let round = "circle (at 0 0) (size 1.6 1.6) (drill 1)";
    // The slot runs 1 mm past the cutout on both sides: twice a 0.5 × 1 mm piece and a half disc.
    let slot = "oval (at 0 0) (size 9 2) (drill oval 8 1)";
    for (what, at, pad, taken) in [
        ("centred on the board", "11.8 5", round, most),
        ("centred on the left edge", "12 5", round, half),
        ("centred on the right edge", "18 5", round, half),
        ("centred on the top edge", "15 3", round, half),
        ("centred in the cutout", "12.2 5", round, pi * 0.25 - most),
        ("on a corner", "12 3", round, pi * 0.1875),
        ("a slot across the cutout", "15 5", slot, 1.0 + pi * 0.25),
        ("in the cutout", "15 5", round, 0.0),
    ] {
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
              (gr_rect (start 12 3) (end 18 7) (layer "Edge.Cuts"))
              (footprint "Connector:Pin" (layer "F.Cu") (at 5 5)
                (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask")))
              (footprint "Connector:Cutout" (layer "F.Cu") (at {at})
                (pad "1" thru_hole {pad} (layers "*.Cu" "*.Mask"))))"#
        );
        let expected = (300.0 - 24.0 - pi * 0.25 - taken) * 1.6;
        let board = parse_kicad_board(source.as_bytes(), "cutout.kicad_pcb").unwrap();
        let mesh = kicad_board_mesh(&board, 1.6).unwrap();
        let meshed = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
        let (bodies, lost, notes) = board_bodies(&board, 1.6, true).unwrap();
        assert!(!lost && notes.is_empty(), "{what}: {notes:?}");
        let [solid] = bodies.as_slice() else { panic!("{what}: one board body") };
        for (kind, body) in [("mesh", &meshed), ("solid", solid)] {
            let volume = solidcraft_kernel::measure(body).unwrap().volume;
            // Far tighter than the least a missing cut would leave (0.35 mm³).
            assert!((volume - expected).abs() < 0.03, "{what}, {kind}: {volume} against {expected}");
        }
    }
}

/// A drill over the gap between a board and an island in its cutout cuts both, whichever of them
/// (or neither) its centre is on; a second drill at the same place changes nothing.
#[test]
fn a_hole_over_a_gap_cuts_both_sides() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let loops = vec![rect(0.0, 0.0, 30.0, 10.0), rect(12.0, 1.0, 18.0, 9.0), rect(13.0, 2.0, 17.0, 8.0)];
    let area = |region: &Region2| region.outer.signed_area().abs() - region.holes.iter().map(|hole| hole.signed_area().abs()).sum::<f64>();
    // The part of a disc of radius r beyond a line d from its centre.
    let beyond = |r: f64, d: f64| r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    let disc = std::f64::consts::PI * 2.25;
    // The least a missing cut would leave is 0.26 mm². A notch in an outline is drawn with chords.
    let near = |a: f64, b: f64| (a - b).abs() < 0.1;
    for (what, x, d, from_board, from_island) in [
        ("in the gap", 12.5, 1.6, beyond(0.8, 0.5), beyond(0.8, 0.5)),
        ("on the island", 13.2, 3.0, beyond(1.5, 1.2), disc - beyond(1.5, 0.2)),
        ("on the board", 11.8, 3.0, disc - beyond(1.5, 0.2), beyond(1.5, 1.2)),
    ] {
        let drill = KicadDrill { center: [x, 5.0], size: [d, d], angle: 0.0, plated: true };
        for drills in [vec![drill.clone()], vec![drill.clone(), drill.clone()]] {
            let mut notes = Vec::new();
            let regions = regions_from_loops_noted(loops.clone(), Some(&drills), &mut notes);
            assert!(notes.is_empty(), "{what}: {notes:?}");
            let [board, island] = regions.as_slice() else { panic!("{what}: a board and an island: {regions:?}") };
            assert!(near(area(board), 300.0 - 48.0 - from_board), "{what}, board: {}", area(board));
            assert!(near(area(island), 24.0 - from_island), "{what}, island: {}", area(island));
        }
    }
}

/// In the gap round an island, a drill that reaches the island alone cuts it, and one that covers
/// the whole island takes it away, wherever its centre is.
#[test]
fn a_hole_in_a_cutout_cuts_or_removes_an_island() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let cut = |island: Loop2, x: f64| {
        let drill = KicadDrill { center: [x, 5.0], size: [1.0, 1.0], angle: 0.0, plated: true };
        let mut notes = Vec::new();
        let loops = vec![rect(0.0, 0.0, 30.0, 10.0), rect(12.0, 1.0, 18.0, 9.0), island];
        let regions = regions_from_loops_noted(loops.clone(), Some(std::slice::from_ref(&drill)), &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
        let barrel = BoardCutter::from_regions(regions_from_loops(loops, None), std::slice::from_ref(&drill)).barrel(&drill, true).unwrap();
        (regions, barrel)
    };
    let (regions, barrel) = cut(rect(14.0, 2.0, 16.0, 8.0), 13.7);
    let [board, island] = regions.as_slice() else { panic!("a board and an island: {regions:?}") };
    assert_eq!(board.holes.len(), 1);
    // The part of a disc of radius 0.5 beyond a line 0.3 from its centre.
    let taken = 0.25 * 0.6_f64.det_acos() - 0.3 * 0.4;
    assert!((island.outer.signed_area().abs() - (12.0 - taken)).abs() < 1e-3, "{}", island.outer.signed_area());
    assert!(!barrel.is_empty(), "its barrel lines the notch");
    for x in [14.2, 14.4, 14.45] {
        let (regions, _) = cut(rect(14.0, 4.8, 14.4, 5.2), x);
        assert_eq!(regions.len(), 1, "x {x}: only the board is left");
        assert_eq!(regions[0].holes.len(), 1, "x {x}: with its cutout");
    }
}

/// Two drills that overlap, one of them across a cutout's edge, both open into the cutout in
/// either order.
#[test]
fn overlapping_holes_at_a_cutout_open_into_it_in_any_order() {
    let points = |points: &[[f64; 2]]| Loop2::polygon(&points.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>());
    let loops = vec![points(&[[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [0.0, 10.0]]), points(&[[12.0, 3.0], [18.0, 3.0], [18.0, 7.0], [12.0, 7.0]])];
    let drill = |x: f64| KicadDrill { center: [x, 5.0], size: [1.0, 1.0], angle: 0.0, plated: false };
    for drills in [[drill(11.4), drill(12.2)], [drill(12.2), drill(11.4)]] {
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(loops.clone(), Some(&drills), &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
        let [board] = regions.as_slice() else { panic!("one board: {regions:?}") };
        assert_eq!(board.holes.len(), 1, "one opening");
        assert!(board.holes[0].contains(Vec2::new(11.0, 5.0)));
    }
}

/// The area two discs, of radii `a` and `b` with centres `d` apart, cover together.
fn two_discs(a: f64, b: f64, d: f64) -> f64 {
    let pi = std::f64::consts::PI;
    if d <= (a - b).abs() {
        return pi * a.max(b) * a.max(b);
    }
    // The part of a disc of radius r beyond a line h from its centre.
    let beyond = |r: f64, h: f64| r * r * (h / r).det_acos() - h * (r * r - h * h).sqrt();
    let from_a = (d * d + a * a - b * b) / (2.0 * d);
    pi * (a * a + b * b) - beyond(a, from_a) - beyond(b, d - from_a)
}

/// Drills that run into each other away from any edge are one hole in every order, also when the
/// one that joins two of them comes last; a drill apart from them stays a hole of its own.
#[test]
fn overlapping_holes_are_one_hole_in_any_order() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |x: f64| KicadDrill { center: [x, 5.0], size: [1.0, 1.0], angle: 0.0, plated: false };
    let drills = [drill(10.0), drill(10.8), drill(11.6), drill(20.0)];
    let disc = std::f64::consts::PI * 0.25;
    let row = 2.0 * two_discs(0.5, 0.5, 0.8) - disc;
    for order in [[0, 1, 2, 3], [0, 2, 1, 3], [2, 0, 3, 1], [3, 1, 0, 2], [1, 2, 3, 0]] {
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(vec![board.clone()], Some(&order.map(|i| drills[i].clone())), &mut notes);
        assert!(notes.is_empty(), "{order:?}: {notes:?}");
        let [region] = regions.as_slice() else { panic!("{order:?}: one board: {regions:?}") };
        let mut areas: Vec<f64> = region.holes.iter().map(|hole| hole.signed_area().abs()).collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2, "{order:?}: the row and the drill apart: {areas:?}");
        assert!((areas[0] - disc).abs() < 1e-6 && (areas[1] - row).abs() < 1e-6, "{order:?}: {areas:?} against {disc} and {row}");
    }
}

/// A drill centred in a hole cut before it still cuts what it reaches beyond that hole, and one
/// that lies wholly in it changes nothing, whichever comes first.
#[test]
fn a_hole_centred_in_another_is_cut() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |x: f64, d: f64| KicadDrill { center: [x, 5.0], size: [d, d], angle: 0.0, plated: false };
    for (what, d, offset) in [
        ("two alike", 2.0, 0.6),
        ("a small one reaching out of a big one", 1.0, 0.8),
        ("a small one wholly in a big one", 1.0, 0.3),
        ("one round the other", 1.0, 0.0),
    ] {
        let (first, second) = (drill(10.0, 2.0), drill(10.0 + offset, d));
        let expected = two_discs(1.0, d * 0.5, offset);
        for drills in [[first.clone(), second.clone()], [second.clone(), first.clone()]] {
            let mut notes = Vec::new();
            let regions = regions_from_loops_noted(vec![board.clone()], Some(&drills), &mut notes);
            assert!(notes.is_empty(), "{what}: {notes:?}");
            let [region] = regions.as_slice() else { panic!("{what}: one board: {regions:?}") };
            let [hole] = region.holes.as_slice() else { panic!("{what}, {} first: one hole: {:?}", drills[0].center[0], region.holes) };
            let area = hole.signed_area().abs();
            assert!((area - expected).abs() < 1e-6, "{what}, {} first: {area} against {expected}", drills[0].center[0]);
        }
    }
}

/// A board with two holes that run into each other keeps all its holes, as a mesh and as a solid.
/// The solid used to be built without any of them.
#[test]
fn a_board_with_overlapping_holes_keeps_every_hole() {
    let pi = std::f64::consts::PI;
    for (what, offset) in [("overlapping", 0.6), ("centred in the other", 0.3)] {
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
              (footprint "Connector:Pin" (layer "F.Cu") (at 5 5)
                (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask")))
              (footprint "Connector:Overlap" (layer "F.Cu") (at 15 5)
                (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask"))
                (pad "2" thru_hole circle (at {offset} 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask"))))"#
        );
        let expected = (300.0 - pi * 0.25 - two_discs(0.5, 0.5, offset)) * 1.6;
        let board = parse_kicad_board(source.as_bytes(), "overlap.kicad_pcb").unwrap();
        let (bodies, lost, notes) = board_bodies(&board, 1.6, true).unwrap();
        assert!(!lost && notes.is_empty(), "{what}: lost {lost}, {notes:?}");
        let [solid] = bodies.as_slice() else { panic!("{what}: one board body") };
        let mesh = kicad_board_mesh(&board, 1.6).unwrap();
        let meshed = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
        for (kind, body) in [("solid", solid), ("mesh", &meshed)] {
            let volume = solidcraft_kernel::measure(body).unwrap().volume;
            // The second hole alone takes at least 0.47 mm³.
            assert!((volume - expected).abs() < 0.03, "{what}, {kind}: {volume} against {expected}");
        }
    }
}

/// Holes that run into each other in a ring cut the board inside it off as a piece of its own,
/// with the hole that is in it.
#[test]
fn a_ring_of_holes_leaves_the_piece_inside_it() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |x: f64, y: f64, d: f64| KicadDrill { center: [x, y], size: [d, d], angle: 0.0, plated: false };
    let mut drills = vec![drill(15.0, 5.0, 0.4)];
    let s = 2.0_f64.sqrt();
    drills.extend([[2.0, 0.0], [s, s], [0.0, 2.0], [-s, s], [-2.0, 0.0], [-s, -s], [0.0, -2.0], [s, -s]].map(|[x, y]| drill(15.0 + x, 5.0 + y, 2.0)));
    let regions = regions_from_loops(vec![board], Some(&drills));
    let [board, piece] = regions.as_slice() else { panic!("the board and a piece: {regions:?}") };
    assert_eq!((board.holes.len(), piece.holes.len()), (1, 1));
    // Each disc overlaps the next only.
    let pi = std::f64::consts::PI;
    let ring = 8.0 * (two_discs(1.0, 1.0, (8.0 - 4.0 * s).sqrt()) - pi);
    let left: f64 = regions.iter().map(|region| region.area()).sum();
    assert!((left - (300.0 - ring - pi * 0.04)).abs() < 1e-6, "{left}");
}

/// A hole the kernel cannot join to the one it runs into stays as it was, or is left out when it is
/// centred in it; the rest are joined all the same.
#[test]
fn a_hole_that_cannot_be_joined_is_kept_or_left_out() {
    let hole = |x: f64| Loop2::circle_from(Vec2::new(x, 5.0), 0.5, 0.0).reversed();
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let ring = || overlong_ring(Vec2::new(10.0, 5.0), 0.5).reversed();
    let pair = two_discs(0.5, 0.5, 0.6);
    let disc = std::f64::consts::PI * 0.25;
    for (holes, kept, ending) in [
        (vec![hole(10.6), ring(), hole(20.0)], vec![disc, disc, disc], "kept as a hole of its own"),
        (vec![hole(10.3), ring(), hole(20.0)], vec![disc, disc], "left out"),
        // The two that can be joined are.
        (vec![ring(), hole(10.6), hole(11.2), hole(20.0)], vec![pair, disc, disc], "kept as a hole of its own"),
    ] {
        let mut region = Region2 { outer: outer.clone(), holes };
        let mut notes = Vec::new();
        assert!(join_drills(&mut region, 0, &mut notes).is_empty());
        assert!(!notes.is_empty() && notes.iter().all(|note| note.ends_with(ending)), "{notes:?}");
        let mut areas: Vec<f64> = region.holes.iter().map(|hole| hole.signed_area().abs()).collect();
        areas.sort_by(|a, b| b.total_cmp(a));
        assert_eq!(areas.len(), kept.len(), "{areas:?}");
        assert!(areas.iter().zip(&kept).all(|(area, kept)| (area - kept).abs() < 1e-4), "{areas:?} against {kept:?}");
    }
}

/// Where two plated holes run into each other, or one is centred in the other, neither barrel
/// stands in the hole they make, whether they are pads' or vias', and no copper lies across it.
#[test]
fn barrels_of_overlapping_holes_line_the_hole_they_make() {
    // At 0.9 the second hole is centred outside the first one's copper.
    for offset in [0.6, 0.3, 0.9] {
        let pads = format!(
            r#"(footprint "Connector:Overlap" (layer "F.Cu") (at 15 5)
                (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask"))
                (pad "2" thru_hole circle (at {offset} 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask")))"#
        );
        let vias = format!(
            r#"(via (at 15 5) (size 1.6) (drill 1) (layers "F.Cu" "B.Cu"))
              (via (at {} 5) (size 1.6) (drill 1) (layers "F.Cu" "B.Cu"))"#,
            15.0 + offset
        );
        for (name, holes) in [("Copper pad barrels", pads), ("Copper vias", vias)] {
            let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts")) {holes})"#);
            let imported = import_copper(&source, KicadHoles::All, KicadCopper::Mesh);
            let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
            let points: Vec<[f64; 3]> =
                meshes.iter().filter(|mesh| mesh.name.starts_with(name)).flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter().copied()).collect();
            assert!(!points.is_empty(), "{holes}");
            let away = |x: f64| points.iter().map(|p| (p[0] - x).det_hypot(p[1] + 5.0)).fold(f64::MAX, f64::min);
            // The opening's radius is 0.475; a barrel is drawn with chords.
            assert!(away(15.0) > 0.47 && away(15.0 + offset) > 0.47, "{holes}: {} and {}", away(15.0), away(15.0 + offset));
            // In the first one's ring, over the second one's hole.
            let over = Vec2::new(15.65, -5.0);
            for mesh in meshes {
                let corner = |i: u32| mesh.positions.get(i as usize * 3..i as usize * 3 + 2).map(|p| Vec2::new(p[0], p[1]));
                for triangle in mesh.triangles.as_chunks::<3>().0 {
                    let corners: Vec<Vec2> = triangle.iter().filter_map(|i| corner(*i)).collect();
                    let flat = Loop2::polygon(&corners);
                    assert!(flat.signed_area().abs() < 1e-9 || !flat.contains(over), "{holes}: {} lies over the hole", mesh.name);
                }
            }
        }
    }
}

/// A half-hole in the board's edge and a hole that runs into it are one notch, whichever is first.
#[test]
fn a_hole_that_runs_into_a_half_hole_opens_into_it() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |y: f64| KicadDrill { center: [15.0, y], size: [2.0, 2.0], angle: 0.0, plated: false };
    // The second one ends 0.4 inside the edge; what one at 0.8 has past the edge lies in the first.
    let expected = 300.0 - (two_discs(1.0, 1.0, 1.4) - std::f64::consts::PI * 0.5);
    let centred = 300.0 - (two_discs(1.0, 1.0, 0.8) - std::f64::consts::PI * 0.5);
    for (drills, expected) in [
        ([drill(0.0), drill(1.4)], expected),
        ([drill(1.4), drill(0.0)], expected),
        // Centred in the half-hole.
        ([drill(0.0), drill(0.8)], centred),
        ([drill(0.8), drill(0.0)], centred),
    ] {
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(vec![board.clone()], Some(&drills), &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
        let [region] = regions.as_slice() else { panic!("one board: {regions:?}") };
        assert!(region.holes.is_empty(), "{} first: no hole crosses the notch: {:?}", drills[0].center[1], region.holes);
        let area = region.outer.signed_area().abs();
        // A notch in the outline is drawn with chords. The second hole alone takes 2.5 mm².
        assert!((area - expected).abs() < 0.1, "{} first: {area} against {expected}", drills[0].center[1]);
    }
}

/// Two half-holes centred on the board's edge that overlap are both cut, whichever edge it is.
#[test]
fn overlapping_half_holes_are_both_cut_on_every_edge() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |[x, y]: [f64; 2]| KicadDrill { center: [x, y], size: [2.0, 2.0], angle: 0.0, plated: false };
    let expected = 300.0 - two_discs(1.0, 1.0, 0.5) * 0.5;
    for pair in [[[15.0, 0.0], [15.5, 0.0]], [[15.0, 10.0], [15.5, 10.0]], [[0.0, 5.0], [0.0, 5.5]], [[30.0, 5.0], [30.0, 5.5]]] {
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(vec![board.clone()], Some(&pair.map(drill)), &mut notes);
        assert!(notes.is_empty(), "{pair:?}: {notes:?}");
        let [region] = regions.as_slice() else { panic!("{pair:?}: one board: {regions:?}") };
        let area = region.area();
        // The second alone takes 0.5 mm²; a notch is drawn with chords.
        assert!((area - expected).abs() < 0.1, "{pair:?}: {area} against {expected}");
    }
}

/// Do the regions build as solids the kernel's own check takes, as the import has it check them?
fn builds_solid(regions: &[Region2]) -> bool {
    solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || extrude_regions_bodies(regions, 0.0, 1.6)).0.is_ok()
}

/// Drills at the board's edge that cut it into pieces leave every piece, in any order.
#[test]
fn half_holes_that_cut_the_board_into_pieces_keep_them_all() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |x: f64, y: f64, d: f64| KicadDrill { center: [x, y], size: [d, d], angle: 0.0, plated: false };
    let slot = KicadDrill { center: [10.0, 5.0], size: [1.0, 12.0], angle: 0.0, plated: false };
    let half = std::f64::consts::PI * 0.5;
    // Across the corner: past each edge of it by 0.2, and 0.4142 short of the corner itself.
    let (r, d) = (1.0_f64, 0.8_f64);
    let cap = r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    for (drills, pieces, left) in [
        (vec![drill(0.8, 0.8, 2.0)], 2, 300.0 - (std::f64::consts::PI - 2.0 * cap)),
        // A slot right across the board, and one half-hole on each side of it.
        (vec![slot, drill(5.0, 0.0, 2.0), drill(20.0, 0.0, 2.0)], 2, 290.0 - 2.0 * half),
    ] {
        for reversed in [false, true] {
            let mut order = drills.clone();
            if reversed {
                order.reverse();
            }
            let mut notes = Vec::new();
            let regions = regions_from_loops_noted(vec![board.clone()], Some(&order), &mut notes);
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(regions.len(), pieces, "{regions:?}");
            let area: f64 = regions.iter().map(|region| region.area()).sum();
            // A notch in the outline is drawn with chords.
            assert!((area - left).abs() < 0.1, "{area} against {left}");
            assert!(builds_solid(&regions));
        }
    }
}

/// A slot whose ends lie in two half-holes cuts the wall between them, and what it cuts off stays.
#[test]
fn a_slot_from_one_half_hole_to_another_cuts_the_wall_between() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |center: [f64; 2], size: [f64; 2]| KicadDrill { center, size, angle: 0.0, plated: false };
    let drills = [drill([10.0, 0.0], [6.0, 6.0]), drill([15.0, 0.0], [3.0, 3.0]), drill([11.5, 0.5], [5.0, 0.4])];
    let mut notes = Vec::new();
    let regions = regions_from_loops_noted(vec![board], Some(&drills), &mut notes);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(regions.len(), 2, "the board and the foot of the wall");
    assert!(!regions.iter().any(|region| region.outer.contains(Vec2::new(13.3, 0.5))), "the slot cuts the wall");
    assert!(builds_solid(&regions));
}

/// A board of a panel that a slot cuts in two still keeps to its own drills: one at its edge leaves
/// the next board alone, and one centred off it is not cut, wherever the slot is in the file.
#[test]
fn a_board_cut_in_two_keeps_to_its_own_drills() {
    let rect = |x0: f64, x1: f64| Loop2::polygon(&[Vec2::new(x0, 0.0), Vec2::new(x1, 0.0), Vec2::new(x1, 10.0), Vec2::new(x0, 10.0)]);
    let drill = |x: f64, y: f64, size: [f64; 2]| KicadDrill { center: [x, y], size, angle: 0.0, plated: false };
    let slot = drill(20.0, 5.0, [1.0, 12.0]);
    // On the first board's edge, 0.5 from the second; off both; in the slot, reaching both sides.
    let others = [drill(30.0, 5.0, [2.0, 2.0]), drill(25.0, -0.5, [2.0, 2.0]), drill(20.0, 3.0, [3.0, 3.0])];
    let pi = std::f64::consts::PI;
    // The slot takes a strip 1 wide out of the disc round (20, 3).
    let strip = 2.0 * (0.5 * (1.5_f64 * 1.5 - 0.25).sqrt() + 2.25 * (0.5_f64 / 1.5).det_asin());
    let left = 200.0 + 290.0 - pi * 0.5 - (pi * 2.25 - strip);
    for first in [true, false] {
        let mut drills = others.to_vec();
        drills.insert(if first { 0 } else { 3 }, slot.clone());
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(vec![rect(0.0, 30.0), rect(30.5, 50.5)], Some(&drills), &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(regions.len(), 3, "slot first: {first}");
        let next = regions.iter().filter(|region| region.outer.centroid().x > 30.5).map(|region| region.area()).sum::<f64>();
        assert!((next - 200.0).abs() < 1e-9, "slot first: {first}: the next board has lost {}", 200.0 - next);
        let area: f64 = regions.iter().map(|region| region.area()).sum();
        assert!((area - left).abs() < 0.15, "slot first: {first}: {area} against {left}");
    }
}

/// A via on a plated pad's hole of its own size, in a turned footprint, is that hole: no other runs
/// into it.
#[test]
fn a_via_on_a_turned_pads_hole_is_the_same_hole() {
    let drill = |x: f64, angle: f64| KicadDrill { center: [x, 5.0], size: [1.0, 1.0], angle, plated: true };
    let (via, pad) = (drill(10.0, 0.0), drill(10.0 + 1e-12, std::f64::consts::FRAC_PI_2));
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let cutter = BoardCutter::from_regions(regions_from_loops(vec![board], None), &[via.clone(), pad]);
    assert!(!cutter.has_neighbour(&via));
    let tube: f64 = cutter.barrel(&via, false).expect("a whole barrel").iter().map(|piece| piece.area()).sum();
    assert!((tube - std::f64::consts::PI * (0.25 - 0.475 * 0.475)).abs() < 1e-9, "{tube}");
}

/// A drill that passes the board's edge by a few micrometres, between two corners of the chords it
/// is drawn with, opens the edge.
#[test]
fn a_drill_barely_past_the_edge_opens_it() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(12.0, 0.0), Vec2::new(12.0, 8.0), Vec2::new(0.0, 8.0)]);
    for past in [0.007, 0.001] {
        let drill = KicadDrill { center: [3.86, 0.738 - past], size: [1.476, 1.476], angle: 0.0, plated: false };
        let regions = regions_from_loops(vec![board.clone()], Some(&[drill]));
        let [region] = regions.as_slice() else { panic!("one board: {regions:?}") };
        assert!(region.holes.is_empty(), "{past}: the drill is open to the edge");
        assert!((region.area() - (96.0 - std::f64::consts::PI * 0.738 * 0.738)).abs() < 1e-2, "{past}: {}", region.area());
        assert!(builds_solid(&regions), "{past}");
    }
}

/// The board, in the file's own frame, with these drills and the walls they break.
fn board_with_drills(source: &str, drills: Vec<KicadDrill>) -> KicadBoard {
    let mut board = parse_kicad_board(source.as_bytes(), "drills.kicad_pcb").unwrap();
    let broken = broken_walls(&regions_from_loops(outline_loops(&board).unwrap(), None), &drills);
    board.drills = drills.into_iter().chain(broken).collect();
    board
}

/// A wall of board thinner than 0.01 mm, between two holes that touch or nearly do or between one
/// and the board's edge or a cutout, breaks out: the two are one opening. A thicker one stands.
#[test]
fn a_wall_too_thin_to_stand_breaks_out() {
    let source = r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 -10) (end 30 0) (layer "Edge.Cuts"))
      (gr_rect (start 24 -7) (end 28 -3) (layer "Edge.Cuts")) (gr_circle (center 20 -5) (end 21 -5) (layer "Edge.Cuts")))"#;
    let drill = |x: f64, y: f64, w: f64| KicadDrill { center: [x, y], size: [w, 1.0], angle: 0.0, plated: true };
    let bare = 300.0 - 16.0 - std::f64::consts::PI;
    for gap in [-1e-3, -1e-5, -1e-7, 0.0, 1e-7, 1e-5, 1e-3, 8e-3, 1.2e-2] {
        // The drills, how many holes the board has once they are cut, and how many when a wall stands.
        for (what, drills, open, apart) in [
            ("round", vec![drill(10.0, 5.0, 1.0), drill(11.0 + gap, 5.0, 1.0)], 3, 4),
            ("the ends of slots", vec![drill(10.0, 5.0, 2.0), drill(12.0 + gap, 5.0, 2.0)], 3, 4),
            ("the sides of slots", vec![drill(10.0, 5.0, 2.0), drill(10.3, 6.0 + gap, 2.0)], 3, 4),
            ("a round one and a slot", vec![drill(10.0, 5.0, 2.0), drill(10.3, 6.0 + gap, 1.0)], 3, 4),
            ("the edge", vec![drill(0.5 + gap, 5.0, 1.0)], 2, 3),
            ("a cutout", vec![drill(23.5 - gap, 5.0, 1.0)], 2, 3),
            ("a round cutout", vec![drill(18.5 - gap, 5.0, 1.0)], 2, 3),
        ] {
            let area: f64 = drills.iter().map(|d| drill_region(d, 0.0).unwrap().area()).sum();
            let board = board_with_drills(source, drills);
            let mut notes = Vec::new();
            let regions = regions_from_loops_noted(outline_loops(&board).unwrap(), Some(&board.drills), &mut notes);
            let [region] = regions.as_slice() else { panic!("{what}, {gap}: one board: {regions:?}") };
            assert_eq!(region.holes.len(), if gap > THIN_WALL { apart } else { open }, "{what}, {gap}");
            let (bodies, lost, _) = board_bodies(&board, 1.6, false).unwrap();
            assert!(!lost && notes.is_empty(), "{what}, {gap}: {notes:?}");
            // The wall that breaks is less than 0.02 mm² of board; a half-hole is drawn with chords.
            let volume: f64 = bodies.iter().map(|body| solidcraft_kernel::measure(body).unwrap().volume).sum();
            assert!((volume - (bare - area) * 1.6).abs() < 0.1, "{what}, {gap}: {volume}");
        }
    }
}

/// What stands beside a broken wall is no thinner than 0.01 mm, and the wall's plating goes with it.
#[test]
fn a_broken_wall_is_open_just_as_far_as_it_is_thin() {
    let hole = |x: f64| KicadDrill { center: [x, 5.0], size: [1.0, 1.0], angle: 0.0, plated: true };
    let source = r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 -10) (end 30 0) (layer "Edge.Cuts")))"#;
    let board = board_with_drills(source, vec![hole(10.0), hole(11.0)]);
    let [_, _, slot] = board.drills.as_slice() else { panic!("two drills and a slot: {:?}", board.drills) };
    // The wall is 0.01 mm thick, square to the first hole, where that hole grown by 0.01 mm crosses
    // the second: at x = (1 + 0.51² − 0.5²)/2 from its centre.
    let x: f64 = (1.0 + 0.51 * 0.51 - 0.25) * 0.5;
    let half = (0.51 * 0.51 - x * x).sqrt();
    assert!((slot.size[0] - 2.0 * half).abs() < 1e-3, "{:?} against {}", slot.size, 2.0 * half);
    let cutter = BoardCutter::new(&board);
    for drill in &board.drills[..2] {
        let tube = cutter.barrel_at(drill, &board.outlines).expect("a barrel");
        assert!(!tube.iter().any(|piece| piece.contains(Vec2::new(10.49, 5.0)) || piece.contains(Vec2::new(10.51, 5.0))), "the way is open");
    }
}

/// A thin wall breaks out wherever it is: beside a place where the drill is well past the edge, all
/// along the inside of a round edge, behind a cutout, and at a cutout's sharp corner.
#[test]
fn a_thin_wall_breaks_out_wherever_it_is() {
    let outline = |points: &[[f64; 2]]| Loop2::polygon(&points.iter().map(|[x, y]| Vec2::new(*x, *y)).collect::<Vec<_>>());
    let board = || outline(&[[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [0.0, 10.0]]);
    let drill = |x: f64, y: f64, size: [f64; 2]| KicadDrill { center: [x, y], size, angle: 0.0, plated: false };
    // A corner of a cutout, `half` degrees to each side, whose point is `away` from (10.5, 5).
    let corner = |half: f64, away: f64| {
        let (sin, cos) = half.to_radians().det_sin_cos();
        outline(&[[10.5 + away, 5.0], [10.5 + away + 2.0 * cos, 5.0 - 2.0 * sin], [10.5 + away + 2.0 * cos, 5.0 + 2.0 * sin]])
    };
    // The outlines, the drill, and a place on the wall that must be open.
    for (what, loops, drill, open) in [
        ("past one edge and touching another", vec![board()], drill(0.5, 0.3, [1.0, 1.0]), [0.0005, 0.3]),
        ("a wide hole in a round board", vec![Loop2::circle(Vec2::new(5.0, 5.0), 5.0)], drill(6.0, 5.0, [8.0, 8.0]), [9.9999, 5.05]),
        (
            "from a cutout to the edge",
            vec![board(), outline(&[[10.0, 3.0], [20.0, 3.0], [20.0, 7.0], [10.0, 7.0]])],
            drill(15.0, 3.1, [1.0, 6.2]),
            [15.0, 0.0005],
        ),
        ("a sharp corner", vec![board(), corner(15.0, 0.0)], drill(10.0, 5.0, [1.0, 1.0]), [10.5005, 5.0]),
        ("a square corner", vec![board(), corner(45.0, 0.007)], drill(10.0, 5.0, [1.0, 1.0]), [10.503, 5.0]),
        (
            "a corner that leans over the drill",
            vec![outline(&[[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [0.0, 20.0]]), outline(&[[12.0, 6.0], [16.0, 6.0], [16.0, 10.0]])],
            drill(12.0, 4.5, [3.0, 3.0]),
            [12.001, 5.99999995],
        ),
    ] {
        let broken = broken_walls(&regions_from_loops(loops.clone(), None), std::slice::from_ref(&drill));
        assert_eq!(broken.len(), 1, "{what}: {broken:?}");
        let drills: Vec<KicadDrill> = std::iter::once(drill).chain(broken).collect();
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(loops, Some(&drills), &mut notes);
        assert!(notes.is_empty(), "{what}: {notes:?}");
        assert!(!regions.iter().any(|region| region.contains(Vec2::new(open[0], open[1]))), "{what}: the wall is open");
        assert!(builds_solid(&regions), "{what}");
    }
}

/// A drill in a cutout, near its edge, has no wall to break, and neither have two boards' drills.
#[test]
fn only_a_wall_of_board_breaks() {
    let rect = |x0: f64, x1: f64| Loop2::polygon(&[Vec2::new(x0, 0.0), Vec2::new(x1, 0.0), Vec2::new(x1, 10.0), Vec2::new(x0, 10.0)]);
    let cutout = Loop2::polygon(&[Vec2::new(12.0, 3.0), Vec2::new(18.0, 3.0), Vec2::new(18.0, 7.0), Vec2::new(12.0, 7.0)]);
    let regions = regions_from_loops(vec![rect(0.0, 30.0), cutout, rect(30.005, 60.0)], None);
    let drill = |x: f64| KicadDrill { center: [x, 5.0], size: [1.0, 1.0], angle: 0.0, plated: false };
    assert!(broken_walls(&regions, &[drill(12.505), drill(13.51)]).is_empty(), "in the cutout");
    assert!(broken_walls(&regions, &[drill(5.0), drill(5.0), drill(5.1)]).is_empty(), "one in the other");
    assert_eq!(broken_walls(&regions, &[drill(29.495)]).len(), 1, "the first board's own edge");
    assert!(broken_walls(&regions, &[drill(-0.4), drill(0.605)]).is_empty(), "beside a drill centred off the board, which is not cut");
}

/// A slot whose two ends lie in a half-hole and in a drill it runs into still cuts what is between.
#[test]
fn a_slot_between_a_half_hole_and_a_drill_is_cut() {
    let board = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let drill = |center: [f64; 2], size: [f64; 2]| KicadDrill { center, size, angle: 0.0, plated: false };
    let drills = [drill([3.0, 1.7], [3.0, 3.0]), drill([1.55, 1.35], [1.9, 0.6]), drill([0.0, 0.0], [4.0, 4.0])];
    let regions = regions_from_loops(vec![board], Some(&drills));
    let [region] = regions.as_slice() else { panic!("one board: {regions:?}") };
    assert!(region.holes.is_empty(), "{:?}", region.holes);
    assert!(!region.outer.contains(Vec2::new(1.45, 1.6)), "the slot is cut between the two");
}

/// Two overlapping drills on a piece that a chain of drills cuts off at a cutout are one hole too.
#[test]
fn overlapping_holes_on_a_piece_cut_off_at_a_cutout_are_one_hole() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let drill = |x: f64, y: f64, d: f64| KicadDrill { center: [x, y], size: [d, d], angle: 0.0, plated: false };
    let mut drills = vec![drill(10.9, 5.0, 0.3), drill(11.0, 5.0, 0.3)];
    drills.extend((0..9).map(|i| {
        let (sin, cos) = (90.0 + 22.5 * f64::from(i)).to_radians().det_sin_cos();
        drill(12.0 + 2.0 * cos, 5.0 + 2.0 * sin, 1.0)
    }));
    let regions = regions_from_loops(vec![rect(0.0, 0.0, 30.0, 10.0), rect(12.0, 2.0, 18.0, 8.0)], Some(&drills));
    let [_, piece] = regions.as_slice() else { panic!("the board and a piece: {regions:?}") };
    let [hole] = piece.holes.as_slice() else { panic!("one hole: {:?}", piece.holes) };
    let expected = two_discs(0.15, 0.15, 0.1);
    assert!((hole.signed_area().abs() - expected).abs() < 1e-6);
    assert!(builds_solid(&regions));
}

/// A chain of drills from a cutout's edge is one opening in every order, also when the drill that
/// joins two of them comes last; a drill apart from them stays a hole of its own.
#[test]
fn a_chain_of_holes_at_a_cutout_is_one_opening_in_any_order() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let drill = |x: f64, size: [f64; 2]| KicadDrill { center: [x, 5.0], size, angle: 0.0, plated: false };
    let round = [1.0, 1.0];
    // Across the cutout's edge at x = 12, the next one, the one after it, a tall slot across that
    // one's far side (neither has a corner in the other), and one apart.
    let chain = [drill(12.2, round), drill(11.4, round), drill(10.6, round), drill(10.0, [0.4, 3.0]), drill(5.0, round)];
    let mut areas = Vec::new();
    for order in [[0, 1, 2, 3, 4], [0, 2, 1, 3, 4], [4, 3, 2, 1, 0], [3, 2, 4, 0, 1], [2, 0, 3, 1, 4], [4, 2, 3, 0, 1]] {
        let drills = order.map(|i| chain[i].clone());
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(vec![rect(0.0, 0.0, 30.0, 10.0), rect(12.0, 3.0, 18.0, 7.0)], Some(&drills), &mut notes);
        assert!(notes.is_empty(), "{order:?}: {notes:?}");
        let [board] = regions.as_slice() else { panic!("{order:?}: one board: {regions:?}") };
        assert_eq!(board.holes.len(), 2, "{order:?}: the opening and the drill apart");
        areas.push(board.holes.iter().map(|hole| hole.signed_area().abs()).sum::<f64>());
    }
    assert!(areas.iter().all(|area| (area - areas[0]).abs() < 1e-6), "{areas:?}");
}

/// A via or a pad whose drill overlaps a round cutout by 5 µm, less than the chords its edge is
/// measured with stand off its arc, keeps its barrel out of the cutout.
#[test]
fn a_barrel_that_just_overlaps_a_round_cutout_stays_out_of_it() {
    for step in 0..12 {
        let angle = 0.02 + f64::from(step) * 0.02;
        let (x, y) = (15.0 + 3.495 * angle.det_cos(), 5.0 + 3.495 * angle.det_sin());
        let source = r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
              (gr_circle (center 15 5) (end 18 5) (layer "Edge.Cuts"))
              {})"#;
        let via = format!(r#"(via (at {x} {y}) (size 1.6) (drill 1) (layers "F.Cu" "B.Cu"))"#);
        let pad = format!(
            r#"(footprint "Connector:Pin" (layer "F.Cu") (at {x} {y})
                (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask")))"#
        );
        for (name, item) in [("Copper vias", via), ("Copper pad barrels", pad)] {
            let imported = import_copper(&source.replace("{}", &item), KicadHoles::All, KicadCopper::Mesh);
            let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
            let nearest = meshes
                .iter()
                .filter(|mesh| mesh.name.starts_with(name))
                .flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter())
                .map(|p| (p[0] - 15.0).det_hypot(p[1] + 5.0))
                .fold(f64::MAX, f64::min);
            // A whole tube reaches in to 2.995; the cut one ends on the arc, drawn with chords.
            assert!(nearest < 4.0 && nearest > 2.998, "{name} at {angle}: {nearest}");
        }
    }
}

/// An island its drills took away whole has no barrel standing where it was, whether one drill
/// took it or two did together; the barrel on the board's side of the gap is kept.
#[test]
fn no_barrel_stands_where_an_island_was_removed() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let drill = |x: f64, d: f64| KicadDrill { center: [x, 5.0], size: [d, d], angle: 0.0, plated: true };
    let barrels = |island: &Loop2, drills: &[KicadDrill]| -> Vec<Region2> {
        let loops = vec![rect(0.0, 0.0, 30.0, 10.0), rect(12.0, 1.0, 18.0, 9.0), island.clone()];
        let cutter = BoardCutter::from_regions(regions_from_loops(loops, None), drills);
        drills.iter().flat_map(|drill| cutter.barrel(drill, true).unwrap()).collect()
    };
    let small = rect(14.0, 4.8, 14.4, 5.2);
    for x in [14.2, 14.4, 14.45] {
        assert!(barrels(&small, &[drill(x, 1.0)]).is_empty(), "one drill at {x}");
    }
    let wide = rect(14.0, 4.8, 15.2, 5.2);
    assert!(barrels(&wide, &[drill(14.2, 1.0), drill(15.0, 1.0)]).is_empty(), "two drills");
    // Half of it is left: that drill's barrel lines the notch.
    assert!(!barrels(&wide, &[drill(14.2, 1.0)]).is_empty());
    // Over the gap onto the board, 2.4 mm away, only the board's part is left.
    let reaching = barrels(&small, &[drill(14.2, 5.0)]);
    assert!(!reaching.is_empty() && reaching.iter().all(|piece| piece.outer.polyline(1e-3).iter().all(|p| p.x < 12.0 + 1e-6)), "{reaching:?}");
}

/// A barrel centred in a cutout that cannot be cut to the board is reported, not dropped in
/// silence as one that reaches no board is.
#[test]
fn a_refused_barrel_in_a_cutout_is_not_an_empty_one() {
    let square = |a: f64| Loop2::polygon(&[Vec2::new(-a, -a), Vec2::new(a, -a), Vec2::new(a, a), Vec2::new(-a, a)]);
    let drill = |x: f64| KicadDrill { center: [x, 0.0], size: [1.0, 1.0], angle: 0.0, plated: true };
    let regions = regions_from_loops(vec![square(15.0), square(12.0), overlong_ring(Vec2::new(0.0, 0.0), 8.0)], None);
    let cutter = BoardCutter::from_regions(regions, &[drill(8.2), drill(10.0)]);
    assert!(cutter.barrel(&drill(8.2), true).is_none(), "refused");
    assert!(cutter.barrel(&drill(10.0), true).is_some_and(|pieces| pieces.is_empty()), "in the air");
}

/// A ring of more segments than the kernel's boolean takes.
fn overlong_ring(center: Vec2, radius: f64) -> Loop2 {
    let n = 9000;
    let points: Vec<Vec2> = (0..n)
        .map(|i| {
            let angle = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            Vec2::new(center.x + radius * angle.det_cos(), center.y + radius * angle.det_sin())
        })
        .collect();
    Loop2::polygon(&points)
}

/// An earlier hole the kernel cannot join to the opening does not keep a drill from being cut.
#[test]
fn a_drill_opens_into_a_cutout_beside_a_hole_that_cannot_be_joined() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let cutout = rect(12.0, 3.0, 18.0, 7.0).reversed();
    let earlier = overlong_ring(Vec2::new(11.2, 5.0), 0.5).reversed();
    let region = Region2 { outer: rect(0.0, 0.0, 30.0, 10.0), holes: vec![cutout.clone(), earlier] };
    let center = Vec2::new(12.0, 5.0);
    let cut = cut_at_cutouts(&region, &[loop_frame(&cutout)], &Loop2::circle_from(center, 0.5, 0.0), center, 0.52, false);
    let CutoutCut::Cut { board, cutouts, pieces } = cut else { panic!("the drill's own cut stands") };
    assert_eq!((board.holes.len(), cutouts, pieces.len()), (2, 1, 0));
    // The cutout and the half of the drill beside it.
    let opening = 24.0 + std::f64::consts::PI * 0.125;
    assert!((board.holes[0].signed_area().abs() - opening).abs() < 1e-6, "{}", board.holes[0].signed_area());
}

/// A barrel 10 µm clear of an edge the kernel cannot cut at is whole, not left out.
#[test]
fn a_barrel_only_near_an_edge_that_cannot_be_cut_stays_whole() {
    let edge = overlong_ring(Vec2::new(0.0, 0.0), 8.0);
    let outlines = vec![edge.polyline(CURVE_TOLERANCE).iter().map(|p| [p.x, p.y]).collect::<Vec<_>>()];
    let drill = |x: f64| KicadDrill { center: [x, 0.0], size: [1.0, 1.0], angle: 0.0, plated: true };
    let cutter = BoardCutter::from_regions(regions_from_loops(vec![edge], None), &[drill(7.49)]);
    assert!(cutter.barrel(&drill(7.49), true).is_none(), "the kernel refuses this edge");
    let whole = cutter.barrel_at(&drill(7.49), &outlines).expect("a whole barrel");
    assert_eq!(whole.len(), 1);
    assert_eq!(whole[0].holes.len(), 1, "a tube");
    // Across the edge it is still reported.
    assert!(cutter.barrel_at(&drill(7.8), &outlines).is_none());
}

/// A drill that overlaps a round cutout by 5 µm, less than the chords its edge is measured with
/// stand off its arc, still opens into it.
#[test]
fn a_hole_that_just_overlaps_a_round_cutout_opens_into_it() {
    let outline = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let cutout = Loop2::circle(Vec2::new(15.0, 5.0), 3.0);
    for step in 0..12 {
        let angle = 0.02 + f64::from(step) * 0.02;
        let center = [15.0 + 3.495 * angle.det_cos(), 5.0 + 3.495 * angle.det_sin()];
        let drill = KicadDrill { center, size: [1.0, 1.0], angle: 0.0, plated: false };
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(vec![outline.clone(), cutout.clone()], Some(&[drill]), &mut notes);
        assert!(notes.is_empty(), "{angle}: {notes:?}");
        assert!(regions.len() == 1 && regions[0].holes.len() == 1, "{angle}: {} holes", regions[0].holes.len());
    }
}

/// A mounting hole drawn both as a cutout and as a drill just like it is one hole, with no warning.
#[test]
fn a_drill_just_like_its_cutout_changes_nothing() {
    let outline = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 10.0), Vec2::new(0.0, 10.0)]);
    let cutout = Loop2::circle(Vec2::new(15.0, 5.0), 1.6);
    for (x, d) in [(15.0, 3.2), (15.0, 3.19), (15.1, 3.0)] {
        let drill = KicadDrill { center: [x, 5.0], size: [d, d], angle: 0.0, plated: false };
        let mut notes = Vec::new();
        let regions = regions_from_loops_noted(vec![outline.clone(), cutout.clone()], Some(&[drill]), &mut notes);
        assert!(notes.is_empty(), "{x}, {d}: {notes:?}");
        assert!(regions.len() == 1 && regions[0].holes.len() == 1, "{x}, {d}: {regions:?}");
        let area = regions[0].holes[0].signed_area().abs();
        assert!((area - std::f64::consts::PI * 2.56).abs() < 1e-6, "{x}, {d}: {area}");
    }
}

/// One drill that opens two nested C-shaped cutouts leaves the board, the middle and, between the
/// cutouts, a strip the drill cut open: a hole in the middle stays with it.
#[test]
fn a_hole_stays_with_the_piece_it_is_in() {
    let points = |points: &[[f64; 2]]| Loop2::polygon(&points.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>());
    // A square C, `a` to `a + 1` from the middle (20, 20), with a gap 1 mm wide on the right.
    let slot = |a: f64| {
        let (near, far) = (a, a + 1.0);
        let shape = [
            [near, 0.5],
            [near, near],
            [-near, near],
            [-near, -near],
            [near, -near],
            [near, -0.5],
            [far, -0.5],
            [far, -far],
            [-far, -far],
            [-far, far],
            [far, far],
            [far, 0.5],
        ];
        points(&shape.map(|[x, y]| [20.0 + x, 20.0 + y]))
    };
    let drill = |x: f64, d: f64| KicadDrill { center: [x, 20.0], size: [d, d], angle: 0.0, plated: false };
    let loops = vec![points(&[[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]]), slot(5.0), slot(7.0)];
    let mut notes = Vec::new();
    let mut regions = regions_from_loops_noted(loops, Some(&[drill(20.0, 2.0), drill(26.5, 3.4)]), &mut notes);
    assert!(notes.is_empty(), "{notes:?}");
    regions.sort_by(|a, b| b.outer.signed_area().abs().total_cmp(&a.outer.signed_area().abs()));
    let [board, middle, strip] = regions.as_slice() else { panic!("three pieces: {regions:?}") };
    assert_eq!([board.holes.len(), middle.holes.len(), strip.holes.len()], [1, 1, 0]);
}

/// A board in a frame's cutout whose outline has more segments than the kernel's boolean takes
/// still has its half-holes.
#[test]
fn a_very_detailed_island_keeps_its_half_holes() {
    let square = |a: f64| Loop2::polygon(&[Vec2::new(-a, -a), Vec2::new(a, -a), Vec2::new(a, a), Vec2::new(-a, a)]);
    let n = 9000;
    let island: Vec<Vec2> = (0..n)
        .map(|i| {
            let angle = std::f64::consts::TAU * f64::from(i) / f64::from(n);
            Vec2::new(8.0 * angle.det_cos(), 8.0 * angle.det_sin())
        })
        .collect();
    let drill = KicadDrill { center: [8.0, 0.0], size: [1.0, 1.0], angle: 0.0, plated: true };
    let mut notes = Vec::new();
    let regions = regions_from_loops_noted(vec![square(15.0), square(12.0), Loop2::polygon(&island)], Some(&[drill]), &mut notes);
    assert!(notes.is_empty(), "{notes:?}");
    let [_, board] = regions.as_slice() else { panic!("a frame and a board") };
    assert!(board.holes.is_empty() && !board.outer.contains(Vec2::new(7.7, 0.0)), "the half-hole is a notch");
}

/// A plated slot that fits in a cutout has no barrel, though half its length is more than the way
/// to the cutout's nearest edge.
#[test]
fn a_slot_inside_a_cutout_has_no_barrel() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 30) (layer "Edge.Cuts"))
      (gr_rect (start 10 5) (end 14 25) (layer "Edge.Cuts"))
      (footprint "Connector:Slot" (layer "F.Cu") (at 12 15)
        (pad "1" thru_hole oval (at 0 0) (size 2 7) (drill oval 1 6) (layers "*.Cu" "*.Mask"))))"#;
    let imported = import_copper(source, KicadHoles::All, KicadCopper::Mesh);
    assert!(pad_barrel_points(&imported).is_empty());
}

/// The barrel of a via across a cutout's edge lines the notch: none of it stands in the cutout.
#[test]
fn a_vias_barrel_stops_at_a_cutouts_edge() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (gr_rect (start 12 3) (end 18 7) (layer "Edge.Cuts"))
      (via (at 12 5) (size 1) (drill 0.5) (layers "F.Cu" "B.Cu")))"#;
    let imported = import_copper(source, KicadHoles::All, KicadCopper::Mesh);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    let points: Vec<[f64; 3]> = meshes
        .iter()
        .filter(|mesh| mesh.name.starts_with("Copper vias"))
        .flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter().copied())
        .collect();
    assert!(!points.is_empty(), "the via has a barrel");
    let (x0, x1) = span(&points, 0);
    assert!((x0 - 11.75).abs() < 5e-3 && (x1 - 12.0).abs() < 1e-5, "X {x0} to {x1}");
}

/// A drill that cuts a tongue of the board off across a cutout leaves two boards, each with its own
/// drills.
#[test]
fn a_hole_that_cuts_a_tongue_off_leaves_two_boards() {
    let points = |points: &[[f64; 2]]| Loop2::polygon(&points.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>());
    let board = points(&[[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [0.0, 20.0]]);
    // A U around a tongue 4 mm wide, from (13, 14) down to (17, 6).
    let cutout = points(&[[10.0, 3.0], [20.0, 3.0], [20.0, 14.0], [17.0, 14.0], [17.0, 6.0], [13.0, 6.0], [13.0, 14.0], [10.0, 14.0]]);
    let drill = |x: f64, y: f64, d: f64| KicadDrill { center: [x, y], size: [d, d], angle: 0.0, plated: false };
    let drills = [drill(15.0, 7.5, 1.0), drill(5.0, 5.0, 1.0), drill(15.0, 13.0, 5.0), drill(25.0, 5.0, 1.0)];
    let mut notes = Vec::new();
    let regions = regions_from_loops_noted(vec![board, cutout], Some(&drills), &mut notes);
    assert!(notes.is_empty(), "{notes:?}");
    let [main, tongue] = regions.as_slice() else { panic!("two boards: {regions:?}") };
    assert_eq!(main.holes.len(), 3, "the cutout and two drills");
    assert_eq!(tongue.holes.len(), 1, "the drill on the tongue");
    assert!(tongue.outer.contains(Vec2::new(14.0, 7.0)) && !tongue.outer.contains(Vec2::new(15.0, 13.0)));
}

/// A slot that lies wholly inside the outline, 0.1 mm from the edge, is a hole; one that reaches
/// past the edge is a half-hole.
#[test]
fn a_slot_near_the_edge_is_a_notch_only_when_it_crosses_it() {
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0), Vec2::new(0.0, 10.0)]).ccw();
    let inside = slot_loop(Vec2::new(0.2, 5.0), 0.2, 4.0, 0.0);
    assert!(!drill_crosses(&outer, &inside), "0.1 mm from the edge is not a notch");
    let across = slot_loop(Vec2::new(0.05, 5.0), 0.2, 4.0, 0.0);
    assert!(drill_crosses(&outer, &across), "a slot over the edge is a notch");
}

/// A missing model names the folder that was searched, and the same warning from many footprints
/// is said once with a count.
#[test]
fn missing_model_warnings_name_the_folder_and_repeats_are_counted() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "a" (at 5 5) (layer "F.Cu") (model "/libs/jst/JST_SH.step"))
      (footprint "b" (at 10 5) (layer "F.Cu") (model "/libs/jst/JST_SH.step"))
      (footprint "c" (at 15 5) (layer "F.Cu") (model "/libs/jst/JST_SH.step")))"#;
    let mut load = |model: &str| Err(format!("{model}: No such file or directory (os error 2)"));
    let imported = read_kicad(source.as_bytes(), "t.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let lines: Vec<&String> = imported.feature.warnings.iter().filter(|w| w.contains("JST_SH")).collect();
    assert_eq!(lines.len(), 1, "{:?}", imported.feature.warnings);
    assert_eq!(lines[0].as_str(), "JST_SH.step: not found in /libs/jst (x3)");
    // A model beside the board is named from the board, not by the folder's full path.
    let beside = r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "a" (at 5 5) (layer "F.Cu") (model "/work/board/models/X.step")))"#;
    let imported = read_kicad(beside.as_bytes(), "/work/board/t.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    assert!(imported.feature.warnings.iter().any(|w| w == "X.step: not found in the board's folder, models"), "{:?}", imported.feature.warnings);
    // Windows and the browser word a missing file differently; the folder is named all the same.
    for words in ["The system cannot find the file specified. (os error 2)", "no such file in this browser"] {
        let mut other = |path: &str| Err(format!("{path}: {words}"));
        let imported = read_kicad(source.as_bytes(), "t.kicad_pcb", &KicadOptions::default(), &mut other).unwrap();
        assert!(
            imported.feature.warnings.iter().any(|w| w == "JST_SH.step: not found in /libs/jst (x3)"),
            "{words}: {:?}",
            imported.feature.warnings
        );
    }
    // A folder's name is told as far as a reader needs it, with its end, which tells folders apart.
    let mut long = |_: &str| Err(format!("/{}/jst/JST_SH.step: No such file or directory (os error 2)", "é".repeat(4000)));
    let imported = read_kicad(source.as_bytes(), "t.kicad_pcb", &KicadOptions::default(), &mut long).unwrap();
    let line = imported.feature.warnings.iter().find(|w| w.contains("JST_SH")).unwrap();
    assert!(line.starts_with("JST_SH.step: not found in …é") && line.ends_with("é/jst (x3)") && line.len() < 1000, "{line}");
    let mut unset = |_: &str| Err("unresolved environment variable `EASYEDA2KICAD`".to_string());
    let imported = read_kicad(source.as_bytes(), "t.kicad_pcb", &KicadOptions::default(), &mut unset).unwrap();
    let lines: Vec<&String> = imported.feature.warnings.iter().filter(|w| w.contains("EASYEDA2KICAD")).collect();
    assert_eq!(lines.len(), 1, "{:?}", imported.feature.warnings);
    assert!(lines[0].ends_with("(x3)"), "{lines:?}");
}

#[test]
fn missing_model_is_warned_and_the_board_is_kept() {
    let mut load = |_: &str| Err("model file was not found".to_string());
    let imported = read_kicad(BOARD.as_bytes(), "test.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert!(meshes.is_empty(), "only the solid board should remain");
    assert!(imported.board_step.is_some(), "the board is not a solid");
    assert!(imported.plan.places.is_empty());
    assert!(imported.feature.warnings.iter().any(|warning| warning.contains("model file was not found")));
}

#[test]
fn skips_footprints_with_invalid_models_and_keeps_other_parts() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (footprint "bad" (at 1 2)
        (model "bad.step" (scale (xyz 0 1 1)))
        (model "good.step"))
      (footprint "good" (at 3 4 0) (property "Reference" "U1")))"#;
    let board = parse_kicad_board(source.as_bytes(), "board.kicad_pcb").unwrap();
    assert_eq!(board.footprints.len(), 2);
    assert_eq!(board.footprints[0].models.len(), 1);
    assert_eq!(board.footprints[0].models[0].path, "good.step");
    assert_eq!(board.footprints[1].reference, "U1");
    assert_eq!(board.warnings.len(), 1);
}

#[test]
fn rejects_malformed_and_wrong_root_documents() {
    assert!(parse_kicad_board(b"(kicad_pcb (general", "bad.kicad_pcb").is_err());
    assert!(parse_kicad_board(b"(kicad_pro)", "bad.kicad_pcb").is_err());
}

#[test]
fn a_board_over_the_old_token_cap_but_under_the_size_cap_is_read() {
    // 4 tokens per indented `(zz 1)` line, as KiCad writes them: just over 2 000 000 tokens in
    // about 4.5 MB, far below the size cap.
    let mut board = String::from("(kicad_pcb (general (thickness 1.6))\n");
    for _ in 0..500_100 {
        board.push_str("\t\t(zz 1)\n");
    }
    board.push(')');
    assert!(board.len() < MAX_KICAD_BYTES);
    assert!(tokenize(&board).map(|t| t.len() > MIN_TOKEN_CAP).unwrap_or(false));
    assert!(parse_kicad_board(board.as_bytes(), "big.kicad_pcb").is_ok());
}

#[test]
fn the_token_cap_follows_the_size_and_still_refuses_dense_junk() {
    assert_eq!(token_cap(0), MIN_TOKEN_CAP);
    assert_eq!(token_cap(MAX_KICAD_BYTES), MAX_KICAD_BYTES / 2);
    // One token per byte is denser than any board: refused by count, quickly.
    let junk = format!("(kicad_pcb {})", "()".repeat(MIN_TOKEN_CAP));
    assert!(parse_kicad_board(junk.as_bytes(), "junk.kicad_pcb").is_err());
}

#[test]
fn handles_escaped_model_paths_and_kicad_extensions_case_insensitively() {
    let source = r#"(kicad_pcb
      (footprint "part" (at 0 0)
        (model "${KIPRJMOD}/models/a\\b\"c.step")))"#;
    let board = parse_kicad_board(source.as_bytes(), "board.kicad_pcb").unwrap();
    assert_eq!(board.footprints[0].models[0].path, "${KIPRJMOD}/models/a\\b\"c.step");
    assert!(is_kicad_path("demo.KICAD_PRO"));
    assert!(is_kicad_path("demo.KICAD_PCB"));
    assert!(!is_kicad_path("demo.step"));
}

#[test]
fn resolves_project_to_same_stem_board_and_keeps_direct_board() {
    assert_eq!(kicad_board_path(Path::new("folder/demo.kicad_pro")).unwrap(), Path::new("folder/demo.kicad_pcb"));
    assert_eq!(kicad_board_path(Path::new("folder/demo.kicad_pcb")).unwrap(), Path::new("folder/demo.kicad_pcb"));
    // An uppercase project stands for an uppercase board, as a case-sensitive filesystem has it.
    assert_eq!(kicad_board_path(Path::new("folder/DEMO.KICAD_PRO")).unwrap(), Path::new("folder/DEMO.KICAD_PCB"));
    assert!(kicad_board_path(Path::new("folder/demo.step")).is_err());
    // Beside real files, the board next to the project wins, in whichever case it is written.
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-project-case-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pairs = [("DEMO.KICAD_PCB", "DEMO.KICAD_PRO"), ("MIXED.kicad_pcb", "MIXED.KICAD_PRO"), ("UPPER.KICAD_PCB", "UPPER.kicad_pro")];
    for (board, project) in pairs {
        std::fs::write(dir.join(board), "(kicad_pcb)").unwrap();
        std::fs::write(dir.join(project), "{}").unwrap();
        assert_eq!(kicad_board_path(&dir.join(project)).unwrap(), dir.join(board), "{project} stands for {board}");
    }
    assert_eq!(kicad_board_path(&dir.join("gone.kicad_pro")).unwrap(), dir.join("gone.kicad_pcb"), "neither there: the board it is expected to have");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rejects_non_finite_footprint_placement() {
    let source = b"(kicad_pcb (footprint \"bad\" (at NaN 1)))";
    let board = parse_kicad_board(source, "board.kicad_pcb").unwrap();
    assert!(board.footprints.is_empty());
    assert_eq!(board.warnings.len(), 1);
}

#[test]
fn import_options_build_copper_silk_and_a_colour_and_keep_the_plan_flat() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 1 1) (end 10 1) (layer "F.SilkS") (width 0.2))
      (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1))
      (footprint "part" (at 5 5) (layer "F.Cu")
        (pad "1" smd rect (at 0 0) (size 1 2) (layers "F.Cu" "F.Paste"))))"#;
    let options =
        KicadOptions { copper: KicadCopper::Mesh, silkscreen: true, components: false, color: Some([0x11, 0x22, 0x33]), ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let names: Vec<&str> = meshes.iter().map(|m| m.name.as_str()).collect();
    assert!(!names.contains(&"board"), "the board is a solid, not a mesh: {names:?}");
    assert!(imported.board_step.is_some(), "the board is not a solid");
    assert!(names.contains(&"Copper F.Cu"), "{names:?}");
    assert!(names.contains(&"Silkscreen F.SilkS"), "{names:?}");
    assert!(imported.plan.places.is_empty());
    assert!(imported.plan.slots.is_empty());
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
}

#[test]
fn a_filled_zone_adds_copper_next_to_tracks() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start -30 -20) (end 30 20) (layer "Edge.Cuts"))
      (segment (start -20 -12) (end 0 -12) (width 1.2) (layer "B.Cu") (net 1))
      (zone (net 1) (net_name "GND") (layer "B.Cu")
        (filled_polygon (layer "B.Cu") (pts (xy -24 16) (xy -14 16) (xy -14 18) (xy -24 18)))))"#;
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let copper = meshes.iter().find(|mesh| mesh.name == "Copper B.Cu").expect("the back copper");
    // The track is at world y = +12; the zone is at world y = -18..-16.
    let ys: Vec<f64> = copper.positions.as_chunks::<3>().0.iter().map(|p| p[1]).collect();
    assert!(ys.iter().any(|y| *y < -15.0), "the zone is missing: {ys:?}");
    let vertices = copper.positions.len() / 3;
    assert!(copper.triangles.iter().all(|index| (*index as usize) < vertices), "the zone's triangles point at the wrong vertices");
}

#[test]
fn copper_defaults_to_an_overlay_and_silkscreen_to_on() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_line (start 1 1) (end 10 1) (layer "F.SilkS") (width 0.2))
      (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1)))"#;
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let names: Vec<&str> = meshes.iter().map(|mesh| mesh.name.as_str()).collect();
    assert!(names.contains(&"Copper F.Cu"), "the default copper overlay is missing: {names:?}");
    assert!(names.iter().any(|name| name.contains("Silk")), "the default silkscreen is missing: {names:?}");
    assert!(imported.board_step.is_some(), "the board is not a solid");
}

#[test]
fn the_board_comes_in_as_a_solid_with_its_thickness() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts")))"#;
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "solid.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let step = imported.board_step.expect("the board is a solid");
    let imp = solidcraft_kernel::step_import_shared(&step).expect("the board is a STEP file");
    assert_eq!(imp.bodies.len(), 1, "one board, one solid");
    let volume = solidcraft_kernel::measure(&imp.bodies[0].body).expect("bounds").volume;
    // 20 × 10 mm, 1.6 mm thick: a body whose faces can be picked.
    assert!((volume - 20.0 * 10.0 * 1.6).abs() < 1e-6, "{volume}");
    // The mesh representation is still there for scripts that ask for it.
    let options = KicadOptions { representation: KicadRepresentation::Mesh, ..Default::default() };
    let imported = read_kicad(source.as_bytes(), "solid.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.len(), 1, "the mesh board");
    assert!(imported.board_step.is_none());
}

#[test]
fn vrml_models_are_read_and_placed() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "part.wrl" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))))"#;
    let mut load = |path: &str| {
        Ok(KicadModelFile {
            path: path.to_string(),
            bytes: br#"#VRML V2.0 utf8
      Shape { geometry Box { size 2 2 2 } }"#
                .to_vec(),
        })
    };
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.len(), 1, "the VRML model");
    assert!(imported.board_step.is_some(), "the board is a solid");
    assert_eq!(imported.plan.slots, vec!["part".to_string()]);
    assert_eq!(imported.plan.places.len(), 1);
    assert_eq!(imported.plan.places[0].name.as_deref(), Some("U1"));
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
}

/// KiCad's VRML unit is 0.1 inch (2.54 mm): a 10 x 10 x 5 mm box written in that unit imports at
/// 10 x 10 x 5 mm, before the footprint's own scale and offset are applied.
#[test]
fn vrml_models_are_in_kicad_units_of_a_tenth_of_an_inch() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "box.wrl" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))))"#;
    let mut load = |path: &str| {
        Ok(KicadModelFile { path: path.to_string(), bytes: b"#VRML V2.0 utf8\nShape { geometry Box { size 3.937008 3.937008 1.968504 } }".to_vec() })
    };
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.len(), 1, "the VRML model");
    let mut low = [f64::MAX; 3];
    let mut high = [f64::MIN; 3];
    for point in meshes[0].positions.as_chunks::<3>().0 {
        for axis in 0..3 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    // The file states each size to six decimals: half a unit in the last place, times 2.54 mm.
    let tolerance = 0.5e-6 * 2.54 + 1e-9;
    for (axis, want) in [10.0, 10.0, 5.0].into_iter().enumerate() {
        let size = high[axis] - low[axis];
        assert!((size - want).abs() <= tolerance, "axis {axis}: {size} mm, want {want} mm");
    }
}

/// A footprint can name several models (a body and, say, a pin-1 marker). One of them missing
/// costs that model alone: the others still come in.
#[test]
fn a_missing_model_keeps_the_other_models_of_its_footprint() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "gone.step")
        (model "body.wrl" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))))"#;
    let mut load = |path: &str| {
        if path.contains("gone") {
            return Err("model file was not found".to_string());
        }
        Ok(KicadModelFile {
            path: path.to_string(),
            bytes: br#"#VRML V2.0 utf8
      Shape { geometry Box { size 2 2 2 } }"#
                .to_vec(),
        })
    };
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.len(), 1, "the model that is here still comes in: {meshes:?}");
    assert_eq!(imported.plan.slots, vec!["body".to_string()], "the model that is here is placed");
    assert_eq!(imported.plan.places.len(), 1);
    assert!(
        imported.feature.warnings.iter().any(|warning| warning.contains("gone.step") && warning.contains("was not found")),
        "the missing model is reported: {:?}",
        imported.feature.warnings
    );
}

/// A footprint that names both formats of one model (`….wrl` and `….step`) has one model: the
/// missing `….wrl` is answered by the `….step` beside it, and that file is placed once.
#[test]
fn one_model_named_in_both_formats_is_placed_once() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "part.wrl")
        (model "part.step")))"#;
    // Only `part.wrl` is installed: a request for either name is answered by it.
    let mut load = |_: &str| {
        Ok(KicadModelFile {
            path: "part.wrl".to_string(),
            bytes: br#"#VRML V2.0 utf8
      Shape { geometry Box { size 2 2 2 } }"#
                .to_vec(),
        })
    };
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.len(), 1, "one file, one model: {meshes:?}");
    assert_eq!(imported.plan.slots, vec!["part".to_string()]);
    assert_eq!(imported.plan.places.len(), 1, "placed once, not once per reference");
}

/// Two resistors share one model: it is one component, named after the model, placed twice, and
/// each placement carries its own footprint's reference (not both the first one's).
#[test]
fn footprints_sharing_a_model_are_placed_under_their_own_references() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "R_0603" (at 5 5) (layer "F.Cu") (property "Reference" "R1")
        (model "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl"))
      (footprint "R_0603" (at 12 5) (layer "F.Cu") (property "Reference" "R33")
        (model "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl")))"#;
    let mut load = |path: &str| {
        Ok(KicadModelFile {
            path: path.to_string(),
            bytes: br#"#VRML V2.0 utf8
      Shape { geometry Box { size 2 2 2 } }"#
                .to_vec(),
        })
    };
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    assert_eq!(imported.plan.slots, vec!["R_0603_1608Metric".to_string()], "one model, one component");
    let places: Vec<(usize, Option<&str>)> = imported.plan.places.iter().map(|p| (p.slot, p.name.as_deref())).collect();
    assert_eq!(places, vec![(0, Some("R1")), (0, Some("R33"))]);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), vec!["R_0603_1608Metric"], "the shared body is not named after R1");
}

/// KiCad 10's 3D library ships `….stpZ`: a zip archive holding one STEP file.
fn stpz(step: &str) -> Vec<u8> {
    use std::io::Write;
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    zip.start_file("part.step", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
    zip.write_all(step.as_bytes()).unwrap();
    zip.finish().unwrap();
    out.into_inner()
}

#[test]
fn a_zipped_stpz_model_is_read_as_step() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "${KICAD10_3DMODEL_DIR}/Package.3dshapes/part.stpZ")))"#;
    let bytes = stpz(include_str!("../../../tests/step-conformance/cylinder.step"));
    let mut load = |path: &str| Ok(KicadModelFile { path: path.to_string(), bytes: bytes.clone() });
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.len(), 1, "the zipped STEP comes in: {meshes:?} {:?}", imported.feature.warnings);
    assert_eq!(imported.plan.slots, vec!["part".to_string()]);
    // The model is placed for U1, and its mesh goes into the model's component, not the board's.
    assert_eq!(imported.plan.places.len(), 1, "{:?}", imported.plan.places);
    assert_eq!(imported.plan.places[0].slot, 0);
    assert_eq!(imported.plan.bodies, vec![Some(0)], "{:?}", imported.plan.bodies);
    assert!(imported.feature.warnings.iter().all(|w| !w.contains("part.stpZ")), "{:?}", imported.feature.warnings);
}

/// A `….wrl` reference that the installed library only has as `….stpZ` (KiCad 10) is answered
/// by the zipped STEP: the format follows the file that was read.
#[test]
fn a_wrl_reference_answered_by_an_stpz_file_is_read_as_step() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "part.wrl")))"#;
    let bytes = stpz(include_str!("../../../tests/step-conformance/cylinder.step"));
    let mut load = |_: &str| Ok(KicadModelFile { path: "part.stpZ".to_string(), bytes: bytes.clone() });
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert_eq!(meshes.len(), 1, "{:?}", imported.feature.warnings);
    // The model is placed for U1, and its mesh goes into the model's component, not the board's.
    assert_eq!(imported.plan.slots, vec!["part".to_string()]);
    assert_eq!(imported.plan.places.len(), 1, "{:?}", imported.plan.places);
    assert_eq!(imported.plan.places[0].slot, 0);
    assert_eq!(imported.plan.bodies, vec![Some(0)], "{:?}", imported.plan.bodies);
}

/// A model packed with GZip is read as File > Open reads it. An archive Open refuses (two STEP
/// files, or a name that leaves its folder) or does not see (other bytes come first) still gives
/// the board its first file, as it always has.
#[test]
fn a_packed_model_is_read_however_it_is_packed() {
    use std::io::Write;
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "part.stpZ")))"#;
    let step = include_str!("../../../tests/step-conformance/cylinder.step").as_bytes();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(step).unwrap();
    let zip = |files: &[(&str, &[u8])]| crate::safe_zip::write(files).unwrap();
    for (what, bytes) in [
        ("GZip", gzip.finish().unwrap()),
        ("a note before the STEP file", zip(&[("readme.txt", b"about the part"), ("part.step", step)])),
        ("two STEP files", zip(&[("part.step", step), ("other.step", b"not read")])),
        ("a name that leaves its folder", zip(&[("../part.step", step)])),
        ("a first file with another ending", zip(&[("part.txt", step)])),
        ("other bytes before the archive", [b"made by a packing program\n".to_vec(), zip(&[("part.step", step)])].concat()),
        ("plain text", step.to_vec()),
    ] {
        let mut load = |path: &str| Ok(KicadModelFile { path: path.to_string(), bytes: bytes.clone() });
        let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
        assert_eq!(imported.plan.slots, vec!["part".to_string()], "{what}: {:?}", imported.feature.warnings);
    }
    // An archive with nothing to fall back on says why in a few whole words.
    for (reason, bytes) in [
        ("the archive is empty", zip(&[])),
        ("the archive is encrypted", crate::safe_zip::tests::marked_encrypted(zip(&[("part.step", step)]))),
        ("the archive has an entry with an unsafe path or type", zip(&[("readme.txt", b""), ("../part.step", step)])),
    ] {
        let mut load = |path: &str| Ok(KicadModelFile { path: path.to_string(), bytes: bytes.clone() });
        let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
        let expected = format!("part.stpZ: not imported ({reason})");
        assert!(imported.feature.warnings.contains(&expected), "{expected}: {:?}", imported.feature.warnings);
    }
}

#[test]
fn a_corrupt_stpz_is_warned_and_the_board_is_kept() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (model "part.stpZ")))"#;
    let mut load = |path: &str| Ok(KicadModelFile { path: path.to_string(), bytes: b"not a zip".to_vec() });
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    assert!(imported.plan.slots.is_empty());
    assert!(imported.feature.warnings.iter().any(|w| w.starts_with("part.stpZ: not imported")), "{:?}", imported.feature.warnings);
}

#[test]
fn text_on_silk_and_copper_is_built_and_mirrored_text_flips() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start -10 -10) (end 10 10) (layer "Edge.Cuts"))
      (footprint "text" (layer "F.Cu") (at 0 0)
        (fp_text reference "AB" (at 0 0) (layer "F.SilkS")
          (effects (font (size 2 2) (thickness 0.2)))))
      (gr_text "AB" (at 0 0) (layer "B.SilkS")
        (effects (font (size 2 2) (thickness 0.2)) (justify mirror)))
      (gr_text "CU" (at 0 4) (layer "F.Cu")
        (effects (font (size 2 2) (thickness 0.2)))))"#;
    let options = KicadOptions { copper: KicadCopper::Mesh, silkscreen: true, components: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "text.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let find = |name: &str| meshes.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name} is missing"));
    let front = bounds(find("Silkscreen F.SilkS"));
    let back = bounds(find("Silkscreen B.SilkS"));
    let copper = bounds(find("Copper F.Cu"));
    assert!(front[2] > front[0] && front[3] > front[1], "{front:?}");
    assert!(copper[2] > copper[0] && copper[3] > copper[1], "{copper:?}");
    assert!((back[0] + front[2]).abs() < 1e-6 && (back[2] + front[0]).abs() < 1e-6, "mirrored: {front:?} {back:?}");
}

fn bounds(mesh: &solidcraft_doc::MeshData) -> [f64; 4] {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for point in mesh.positions.as_chunks::<3>().0 {
        min_x = min_x.min(point[0]);
        min_y = min_y.min(point[1]);
        max_x = max_x.max(point[0]);
        max_y = max_y.max(point[1]);
    }
    [min_x, min_y, max_x, max_y]
}

/// The area of the copper mesh called `name` (its volume over its thickness).
fn copper_area(imported: &KicadImport, name: &str, thickness: f64) -> f64 {
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    let mesh = meshes.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name} is missing"));
    let positions: Vec<Vec3> = mesh.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let triangles: Vec<[u32; 3]> = mesh.triangles.as_chunks::<3>().0.to_vec();
    let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
    solidcraft_kernel::measure(&body).unwrap().volume / thickness
}

#[test]
fn hidden_text_is_skipped_and_drawn_annotations_are_not_warned_about() {
    let hidden = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_text "AB" (at 10 5) (layer "F.SilkS") hide
        (effects (font (size 2 2) (thickness 0.2)))))"#;
    let mut load = |_: &str| Err("not used".to_string());
    let options = KicadOptions { silkscreen: true, components: false, ..Default::default() };
    let imported = read_kicad(hidden.as_bytes(), "hidden.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert!(meshes.is_empty(), "hidden text builds nothing");
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);

    let boxes = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_text_box "AB" (start 2 2) (end 10 5) (layer "F.SilkS")
        (effects (font (size 1 1) (thickness 0.15)))))"#;
    let imported = read_kicad(boxes.as_bytes(), "boxes.kicad_pcb", &options, &mut load).unwrap();
    assert!(imported.feature.warnings.is_empty(), "a text box's text is drawn: {:?}", imported.feature.warnings);

    // Text boxes, the board's and a footprint's, are drawn and not in a warning. These dimensions
    // have no points, so the import says it cannot lay out their lines.
    let many = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_text_box "AB" (start 2 2) (end 10 5) (layer "F.SilkS"))
      (footprint "Lib:Part" (layer "F.Cu") (at 5 5)
        (fp_text_box "CD" (start 0 0) (end 2 1) (layer "F.SilkS")))
      (dimension (type aligned) (layer "F.SilkS"))
      (dimension (type aligned) (layer "F.SilkS"))
      (dimension (type leader) (layer "F.SilkS")))"#;
    let board = parse_kicad_board(many.as_bytes(), "many.kicad_pcb").unwrap();
    assert_eq!(board.warnings, ["3 dimensions are in a form the import cannot lay out, so only their text is drawn"]);
    let table = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (table (column_count 2) (layer "F.SilkS")))"#;
    let board = parse_kicad_board(table.as_bytes(), "table.kicad_pcb").unwrap();
    assert!(board.warnings.is_empty(), "a table is drawn, even one without cells: {:?}", board.warnings);
}

#[test]
fn modern_property_fields_on_a_text_layer_are_text() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start -10 -10) (end 10 10) (layer "Edge.Cuts"))
      (footprint "field" (layer "F.Cu") (at 0 0)
        (property "Reference" "R1" (at 0 -3) (layer "F.SilkS")
          (effects (font (size 1 1) (thickness 0.15))))
        (property "Value" "10k" (at 0 3) (layer "F.Fab")
          (effects (font (size 1 1) (thickness 0.15))))
        (property "Footprint" "R_0603")))"#;
    let board = parse_kicad_board(source.as_bytes(), "fields.kicad_pcb").unwrap();
    let [footprint] = board.footprints.as_slice() else { panic!("expected one footprint") };
    assert_eq!(footprint.texts.len(), 1, "{:?}", footprint.texts);
    assert_eq!(footprint.texts[0].text, "R1");
    assert_eq!(footprint.texts[0].layer, "F.SilkS");
    assert_eq!(footprint.texts[0].at, [0.0, -3.0, 0.0]);
}

/// The bounds of the front pads' copper when `footprint` is the only copper on a 40 mm board.
fn front_pad_bounds(footprint: &str) -> [f64; 4] {
    let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts")) {footprint})"#);
    let options = KicadOptions { copper: KicadCopper::Mesh, silkscreen: false, components: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "pads.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    // Plated pads have a body of their own; others are in the layer's copper.
    let pads = meshes.iter().find(|m| m.name == "Copper F.Cu pads").or_else(|| meshes.iter().find(|m| m.name == "Copper F.Cu"));
    bounds(pads.unwrap_or_else(|| panic!("no front copper: {:?}", meshes.iter().map(|m| &m.name).collect::<Vec<_>>())))
}

/// KiCad stores a pad's rotation on the board (the footprint's rotation already added), as KiCad
/// 10 draws it: on a footprint turned a quarter turn, a 2 × 0.5 mm pad written at 90° stands up and
/// one written at 0° lies flat. Its position still turns with the footprint: (3, 0) in a
/// footprint turned 90° is 3 mm up the board.
#[test]
fn pads_on_a_turned_footprint_keep_their_own_rotation() {
    let pad = |at: &str| {
        front_pad_bounds(&format!(r#"(footprint "P" (layer "F.Cu") (at 0 0 90) (pad "1" smd rect (at {at}) (size 2 0.5) (layers "F.Cu")))"#))
    };
    let close = |a: [f64; 4], b: [f64; 4]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6);
    let upright = pad("0 0 90");
    assert!(close(upright, [-0.25, -1.0, 0.25, 1.0]), "{upright:?}");
    let flat = pad("0 0 0");
    assert!(close(flat, [-1.0, -0.25, 1.0, 0.25]), "{flat:?}");
    let moved = pad("3 0 90");
    assert!(close(moved, [-0.25, 2.0, 0.25, 4.0]), "{moved:?}");
}

/// A slotted hole lies along its pad: on a footprint turned a quarter turn, an oval pad and its
/// 2 × 0.8 mm slot written at 90° stand up. The drill's angle, the outline traces stop at, the hole
/// cut through the board, the hole opened in the pad's copper and the pad itself are all checked.
#[test]
fn a_slot_on_a_turned_footprint_lies_along_its_pad() {
    let source = r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts"))
      (footprint "S" (layer "F.Cu") (at 0 0 90)
        (pad "1" thru_hole oval (at 0 0 90) (size 3 1.5) (drill oval 2 0.8) (layers "*.Cu" "*.Mask"))))"#;
    let board = parse_kicad_board(source.as_bytes(), "slot.kicad_pcb").unwrap();
    let [drill] = board.drills.as_slice() else { panic!("one drill: {:?}", board.drills) };
    assert!((drill.angle.det_sin().abs() - 1.0).abs() < 1e-9, "the slot stands up the board: {drill:?}");
    let [outline] = drill_outlines(&board).try_into().unwrap_or_else(|o: Vec<_>| panic!("one outline: {}", o.len()));
    let (xs, ys): (Vec<f64>, Vec<f64>) = outline.iter().map(|p| (p[0], p[1])).unzip();
    let width = xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
    let height = ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min);
    assert!((width - 0.8).abs() < 1e-3 && (height - 2.0).abs() < 1e-3, "{width} × {height}");
    // The hole cut through the board and the hole opened in the pad's copper stand up too: both read
    // the drill's angle, and a hole that ignored it would be 2 mm wide and 0.8 mm tall.
    let corners = [[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]];
    let square = Loop2::polygon(&corners.map(|[x, y]| Vec2::new(x, y)));
    let extent = |hole: &Loop2| {
        let (xs, ys): (Vec<f64>, Vec<f64>) = hole.polyline(1e-3).to_vec().into_iter().map(|p| (p.x, p.y)).unzip();
        let span = |v: &[f64]| v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min);
        (span(&xs), span(&ys))
    };
    let regions = regions_from_loops(vec![square.clone()], Some(&board.drills));
    let [region] = regions.as_slice() else { panic!("one region: {}", regions.len()) };
    let [board_hole] = region.holes.as_slice() else { panic!("one hole in the board: {}", region.holes.len()) };
    let (w, h) = extent(board_hole);
    assert!((w - 0.8).abs() < 1e-3 && (h - 2.0).abs() < 1e-3, "the hole through the board: {w} × {h}");
    let pad_hole = pad_holes(&square, &corners, &board.drills);
    let [pad_hole] = pad_hole.as_slice() else { panic!("one hole in the pad: {}", pad_hole.len()) };
    let (w, h) = extent(pad_hole);
    assert!((w - 0.8).abs() < 1e-3 && (h - 2.0).abs() < 1e-3, "the hole in the pad's copper: {w} × {h}");
    let pads = front_pad_bounds(
        r#"(footprint "S" (layer "F.Cu") (at 0 0 90) (pad "1" thru_hole oval (at 0 0 90) (size 3 1.5) (drill oval 2 0.8) (layers "*.Cu" "*.Mask")))"#,
    );
    assert!((pads[2] - pads[0] - 1.5).abs() < 1e-6 && (pads[3] - pads[1] - 3.0).abs() < 1e-6, "{pads:?}");
}

/// The front silkscreen's bounds when `items` (footprints, board text) are drawn on a 40 mm board.
fn front_silk_bounds(items: &str) -> [f64; 4] {
    let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts")) {items})"#);
    let options = KicadOptions { copper: KicadCopper::None, silkscreen: true, components: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "text.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    bounds(meshes.iter().find(|m| m.name == "Silkscreen F.SilkS").unwrap_or_else(|| panic!("no front silk: {meshes:?}")))
}

fn same_bounds(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6)
}

const FONT: &str = "(effects (font (size 1 1) (thickness 0.15)))";
const FONT_LEFT: &str = "(effects (font (size 1 1) (thickness 0.15)) (justify left))";

/// KiCad stores a footprint text's rotation on the board: on a footprint turned a quarter turn, a
/// reference at 0° reads level, as board text at 0° does. Its position still turns with the
/// footprint: (3, 0) in a footprint turned 90° is (0, -3) on the board.
#[test]
fn footprint_text_keeps_its_own_angle_on_a_turned_footprint() {
    let turned = front_silk_bounds(&format!(
        r#"(footprint "R" (layer "F.Cu") (at 0 0 90) (property "Reference" "ABCDEFGH" (at 3 0 0) (layer "F.SilkS") {FONT}))"#
    ));
    let level = front_silk_bounds(&format!(r#"(gr_text "ABCDEFGH" (at 0 -3 0) (layer "F.SilkS") {FONT})"#));
    assert!(same_bounds(turned, level), "{turned:?} {level:?}");
    assert!(turned[2] - turned[0] > turned[3] - turned[1], "reads level, not up the board: {turned:?}");
}

/// A text box's text sits inside its box where its justification says: in the middle when it
/// says nothing, as any KiCad text, or at the corner it names, inside its margins (left, top,
/// right, bottom). Without margins (before KiCad 8) it has KiCad's default, three quarters of the
/// text height and half the stroke width, which KiCad 10 writes when it saves such a box (0.85
/// for 1 mm text and a 0.2 mm stroke). Board Y runs down, world Y up.
#[test]
fn text_box_text_sits_in_its_box_by_its_justification() {
    let middle = front_silk_bounds(&format!(r#"(gr_text_box "AB" (start -10 -2) (end 10 2) (layer "F.SilkS") {FONT})"#));
    assert!(((middle[0] + middle[2]) * 0.5).abs() < 1e-6 && ((middle[1] + middle[3]) * 0.5).abs() < 1e-6, "{middle:?}");
    let corner = front_silk_bounds(
        r#"(gr_text_box "AB" (start -10 -2) (end 10 2) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15)) (justify left top)))"#,
    );
    assert!((corner[0] + 9.25).abs() < 1e-6 && (corner[3] - 1.25).abs() < 1e-6, "top left, the default margin: {corner:?}");
    let stroked = front_silk_bounds(
        r#"(gr_text_box "AB" (start -10 -2) (end 10 2) (layer "F.SilkS") (border no) (stroke (width 0.2) (type solid)) (effects (font (size 1 1) (thickness 0.15)) (justify left top)))"#,
    );
    assert!((stroked[0] + 9.15).abs() < 1e-6 && (stroked[3] - 1.15).abs() < 1e-6, "the default margin with a stroke: {stroked:?}");
    let margins = front_silk_bounds(
        r#"(gr_text_box "AB" (start -10 -2) (end 10 2) (margins 4 1 2 3) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15)) (justify left top)))"#,
    );
    assert!((margins[0] + 6.0).abs() < 1e-6 && (margins[3] - 1.0).abs() < 1e-6, "inside its margins: {margins:?}");
    // The same box written as four corners in either order is the same box.
    let pts = front_silk_bounds(&format!(r#"(gr_text_box "AB" (pts (xy 10 2) (xy 10 -2) (xy -10 -2) (xy -10 2)) (layer "F.SilkS") {FONT})"#));
    assert!(same_bounds(pts, middle), "{pts:?} {middle:?}");
}

/// Mirrored text (on the back) still sits inside its box: left-justified, it starts at the box's
/// right edge, since it reads from the other side of the board. The margins stay on the box's
/// sides, so the right margin keeps it from that edge, as KiCad 10 draws it.
#[test]
fn mirrored_text_box_text_stays_in_its_box() {
    let source = r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts"))
      (gr_text_box "AB" (start -10 -2) (end 10 2) (margins 3 1 0.5 1) (layer "B.SilkS")
        (effects (font (size 1 1) (thickness 0.15)) (justify left top mirror))))"#;
    let options = KicadOptions { copper: KicadCopper::None, silkscreen: true, components: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "mirror.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let back = bounds(meshes.iter().find(|m| m.name == "Silkscreen B.SilkS").unwrap_or_else(|| panic!("no back silk: {meshes:?}")));
    assert!(back[0] >= -10.0 - 1e-6 && back[2] <= 10.0 + 1e-6, "inside the box: {back:?}");
    assert!((back[2] - 9.5).abs() < 1e-6 && (back[3] - 1.0).abs() < 1e-6, "at its top right, inside the right margin: {back:?}");
}

/// A text box's text is wrapped between words to fit the box's width; a line break in the text
/// still starts a new line, and a word wider than the box keeps a line of its own.
#[test]
fn text_box_text_wraps_between_words_to_its_width() {
    let text = "ABCD ABCD ABCD ABCD";
    let wide = front_silk_bounds(&format!(r#"(gr_text_box "{text}" (start -15 -5) (end 15 5) (layer "F.SilkS") {FONT})"#));
    let narrow = front_silk_bounds(&format!(r#"(gr_text_box "{text}" (start -3 -5) (end 3 5) (layer "F.SilkS") {FONT})"#));
    assert!(wide[3] - wide[1] < 1.5, "one line in a wide box: {wide:?}");
    assert!(narrow[2] - narrow[0] <= 6.0 + 1e-6, "fits the box: {narrow:?}");
    assert!(narrow[3] - narrow[1] > 3.0, "several lines: {narrow:?}");
    let long = front_silk_bounds(&format!(r#"(gr_text_box "ABCDEFGHIJKL" (start -1 -5) (end 1 5) (layer "F.SilkS") {FONT})"#));
    assert!(long[2] - long[0] > 2.0 && long[3] - long[1] < 1.5, "one word is not broken: {long:?}");
    let broken = front_silk_bounds(&format!(r#"(gr_text_box "AB\nAB" (start -15 -5) (end 15 5) (layer "F.SilkS") {FONT})"#));
    assert!(broken[3] - broken[1] > 1.5, "{broken:?}");
}

/// A footprint's text box is in the footprint's frame and, unlike a footprint text's, its angle
/// is too, as KiCad 10 draws it: in a footprint turned a quarter turn, a box round (3, 0) at 90°
/// is drawn as board text at (0, -3) and 180°. A footprint's table is the same.
#[test]
fn footprint_text_box_and_table_turn_with_their_footprint() {
    let boxed = front_silk_bounds(&format!(
        r#"(footprint "R" (layer "F.Cu") (at 0 0 90) (fp_text_box "AB" (start 2 -1) (end 4 1) (angle 90) (layer "F.SilkS") {FONT}))"#
    ));
    let text = front_silk_bounds(&format!(r#"(gr_text "AB" (at 0 -3 180) (layer "F.SilkS") {FONT})"#));
    assert!(same_bounds(boxed, text), "{boxed:?} {text:?}");
    let cell = |border: &str| {
        format!(
            r#"(footprint "R" (layer "F.Cu") (at 0 0 90) (table (column_count 1) (layer "F.SilkS") {border} (separators (rows no) (cols no))
              (cells (table_cell "AB" (start 2 -1) (end 4 1) (margins 0 0 0 0) (span 1 1) (angle 90) (layer "F.SilkS") {FONT}))))"#
        )
    };
    assert!(same_bounds(front_silk_bounds(&cell("(border (external no) (header no))")), text), "the cell's text");
    let outline = front_silk_bounds(&cell("(border (external yes) (header no) (stroke (width 0.2) (type solid)))"));
    assert!(same_bounds(outline, [-1.1, 1.9, 1.1, 4.1]), "the outline turned with the footprint: {outline:?}");
}

/// A text box with a stroke of some width has a border, unless it says `(border no)`; with none,
/// only its text is drawn.
#[test]
fn text_box_border_is_drawn_from_its_stroke() {
    let bordered = front_silk_bounds(r#"(gr_text_box "" (start -10 -2) (end 10 2) (layer "F.SilkS") (stroke (width 0.2) (type solid)))"#);
    assert!(same_bounds(bordered, [-10.1, -2.1, 10.1, 2.1]), "{bordered:?}");
    let plain = front_silk_bounds(&format!(r#"(gr_text_box "AB" (start -10 -2) (end 10 2) (layer "F.SilkS") {FONT})"#));
    assert!(plain[2] - plain[0] < 5.0, "only the text: {plain:?}");
    let unbordered = front_silk_bounds(&format!(
        r#"(gr_text_box "AB" (start -10 -2) (end 10 2) (border no) (layer "F.SilkS") (stroke (width 0.2) (type solid)) {FONT})"#
    ));
    assert!(unbordered[2] - unbordered[0] < 5.0, "only the text: {unbordered:?}");
}

/// A table's lines as the import draws them: each line's points to the micrometre, whether it is
/// closed, and its width.
fn table_lines(table: &str) -> Vec<(Vec<[i64; 2]>, bool, f64)> {
    let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -50 -50) (end 150 150) (layer "Edge.Cuts")) {table})"#);
    let board = parse_kicad_board(source.as_bytes(), "table.kicad_pcb").unwrap();
    assert!(board.warnings.is_empty(), "{:?}", board.warnings);
    let um = |p: &[f64; 2]| p.map(|v| (v * 1000.0).round() as i64);
    board.graphics.iter().filter(|g| g.layer == "F.SilkS").map(|g| (g.points.iter().map(um).collect(), g.closed, g.width)).collect()
}

/// A two-by-two table whose first row is one cell merged across both columns (the cell it covers
/// is `(span 0 0)`), with the given `border` and `separators`.
fn merged_table(border: &str, separators: &str) -> String {
    let cell = |text: &str, start: &str, end: &str, span: &str| {
        format!(r#"(table_cell "{text}" (start {start}) (end {end}) (margins 1 1 1 1) (span {span}) (layer "F.SilkS") {FONT})"#)
    };
    format!(
        r#"(table (column_count 2) (layer "F.SilkS") {border} {separators} (column_widths 10 10) (row_heights 5 5) (cells {} {} {} {}))"#,
        cell("A", "0 0", "20 5", "2 1"),
        cell("", "10 0", "20 5", "0 0"),
        cell("B", "0 5", "10 10", "1 1"),
        cell("C", "10 5", "20 10", "1 1"),
    )
}

/// A table draws its outline as wide as its border's stroke and the lines between its cells as
/// wide as its separators', and no line crosses a merged cell. Each cell's text is drawn.
#[test]
fn table_draws_its_outline_and_the_lines_between_its_cells() {
    let table = merged_table(
        "(border (external yes) (header no) (stroke (width 0.2) (type solid)))",
        "(separators (rows yes) (cols yes) (stroke (width 0.1) (type solid)))",
    );
    let lines = table_lines(&table);
    assert_eq!(
        lines,
        [
            (vec![[0, 0], [20000, 0], [20000, 10000], [0, 10000]], true, 0.2),
            (vec![[0, 5000], [20000, 5000]], false, 0.1),
            (vec![[10000, 5000], [10000, 10000]], false, 0.1),
        ]
    );
    let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -50 -50) (end 150 150) (layer "Edge.Cuts")) {table})"#);
    let board = parse_kicad_board(source.as_bytes(), "table.kicad_pcb").unwrap();
    let texts: Vec<(&str, [f64; 3])> = board.texts.iter().map(|t| (t.text.as_str(), t.at)).collect();
    assert_eq!(texts, [("A", [10.0, 2.5, 0.0]), ("B", [5.0, 7.5, 0.0]), ("C", [15.0, 7.5, 0.0])], "each cell's text in its middle");

    // A first cell the import cannot read is skipped, and the rest of the table still draws: the
    // second row's outline and the line between its cells.
    let damaged = table.replacen("(start 0 0)", "(start nan 0)", 1);
    assert_eq!(
        table_lines(&damaged),
        [(vec![[0, 5000], [20000, 5000], [20000, 10000], [0, 10000]], true, 0.2), (vec![[10000, 5000], [10000, 10000]], false, 0.1)]
    );
}

/// `(header yes)` draws the line under the first row as wide as the border, even without lines
/// between the rows; without `external` there is no outline; and a stroke KiCad leaves unset
/// (`-0.000001`) draws nothing, as KiCad shows it.
#[test]
fn table_header_line_and_unset_strokes() {
    let header = merged_table("(border (external no) (header yes) (stroke (width 0.2) (type solid)))", "(separators (rows no) (cols no))");
    assert_eq!(table_lines(&header), [(vec![[0, 5000], [20000, 5000]], false, 0.2)]);
    let unset = merged_table("(border (external yes) (header yes) (stroke (width -0.000001) (type solid)))", "(separators (rows no) (cols no))");
    assert_eq!(table_lines(&unset), []);
    let none = merged_table("(border (external no) (header no))", "(separators (rows no) (cols no))");
    assert_eq!(table_lines(&none), []);
}

/// A cell's text sits inside its margins, written left, top, right, bottom, and wraps to the width
/// between them. In a table KiCad turned to 270°, every cell has that angle and its turned corners,
/// and the margins and the lines follow the table's own axes: this is KiCad's own file for a
/// one-column table whose second row is merged with its third.
#[test]
fn table_cell_margins_and_a_turned_table() {
    let cell = |start: &str, end: &str, margins: &str, angle: &str| {
        format!(r#"(table_cell "AB" (start {start}) (end {end}) (margins {margins}) (span 1 1) {angle} (layer "F.SilkS") {FONT_LEFT})"#)
    };
    let source = |cells: &str| {
        format!(
            r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -50 -50) (end 150 150) (layer "Edge.Cuts"))
              (table (column_count 1) (layer "F.SilkS") (border (external yes) (header yes) (stroke (width 0.2) (type solid)))
                (separators (rows yes) (cols yes) (stroke (width 0.2) (type solid))) (cells {cells})))"#
        )
    };
    let level = parse_kicad_board(source(&cell("92 88.5", "106.5 94", "4 1 2 3", "")).as_bytes(), "level.kicad_pcb").unwrap();
    let [text] = level.texts.as_slice() else { panic!("one text: {:?}", level.texts) };
    assert!(same_bounds([text.at[0], text.at[1], text.at[2], text.wrap.unwrap_or(0.0)], [96.0, 90.25, 0.0, 8.5]), "{text:?}");

    let turned = format!(
        "{}{}{}",
        cell("107.5 89.5", "102 104", "4 1 2 3", "(angle 270)"),
        cell("102 89.5", "91 104", "1 1 1 1", "(angle 270)").replace("(span 1 1)", "(span 1 2)"),
        cell("96.5 89.5", "91 104", "1 1 1 1", "(angle 270)").replace("(span 1 1)", "(span 0 0)"),
    );
    let board = parse_kicad_board(source(&turned).as_bytes(), "turned.kicad_pcb").unwrap();
    let [first, _] = board.texts.as_slice() else { panic!("two texts: {:?}", board.texts) };
    // Along the text is down the board, so the left margin is above the text and the top one right of it.
    assert!(same_bounds([first.at[0], first.at[1], first.at[2], first.wrap.unwrap_or(0.0)], [105.75, 93.5, 270.0, 8.5]), "{first:?}");
    let um = |p: &[f64; 2]| p.map(|v| (v * 1000.0).round() as i64);
    let lines: Vec<(Vec<[i64; 2]>, bool)> = board.graphics.iter().map(|g| (g.points.iter().map(um).collect(), g.closed)).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    let mut outline = lines[0].0.clone();
    outline.sort_unstable();
    assert_eq!(outline, [[91000, 89500], [91000, 104000], [107500, 89500], [107500, 104000]], "the outline: {lines:?}");
    assert!(lines[0].1);
    let mut header = lines[1].0.clone();
    header.sort_unstable();
    assert_eq!(header, [[102000, 89500], [102000, 104000]], "the line under the first row: {lines:?}");
}

const DIMENSION_STYLE: &str = "(style (thickness 0.2) (arrow_length 1) (text_position_mode 0) (extension_height 0.5) (extension_offset 0.5))";

/// A dimension draws the text the file keeps in it, where the file places it, and its lines: an
/// aligned dimension between (-10, 0) and (10, 0), 5 away on the side of its text, with extension
/// lines from 0.5 off each point to 0.5 past the dimension line, all 0.2 wide.
#[test]
fn aligned_dimension_draws_its_text_and_its_lines_on_the_side_of_its_text() {
    let dimension = |text_y: i32, height: i32| {
        front_silk_bounds(&format!(
            r#"(dimension (type aligned) (layer "F.SilkS") (pts (xy -10 0) (xy 10 0)) (height {height})
              (gr_text "20 mm" (at 0 {text_y}) (layer "F.SilkS") {FONT})
              (format (units 2) (units_format 1) (precision 2)) {DIMENSION_STYLE})"#
        ))
    };
    let text = front_silk_bounds(&format!(r#"(gr_text "20 mm" (at 0 -6) (layer "F.SilkS") {FONT})"#));
    let above = dimension(-6, -5);
    // Board Y runs down: the text at y = -6 is above the points in the world.
    assert!((above[0] + 10.1).abs() < 0.02 && (above[2] - 10.1).abs() < 0.02, "{above:?}");
    // Silk lines end square at their points, so the extension lines start at 0.5.
    assert!((above[1] - 0.5).abs() < 1e-6, "extension lines start 0.5 off the points: {above:?}");
    assert!((above[3] - text[3]).abs() < 1e-6, "the text tops it, where the file put it: {above:?} {text:?}");
    // The sign of `height` does not say which side: the text does.
    assert!(same_bounds(dimension(-6, 5), above), "{:?} {above:?}", dimension(-6, 5));
    let below = dimension(6, -5);
    assert!((below[3] + 0.5).abs() < 1e-6, "below the points: {below:?}");
}

/// A center mark is a cross on its first point with arms as long as its second point is far; it
/// has no text. A radial dimension's line runs out from the circle by its leader length, with an
/// arrow on the circle.
#[test]
fn center_and_radial_dimensions_draw_their_lines() {
    let center = front_silk_bounds(r#"(dimension (type center) (layer "F.SilkS") (pts (xy 0 0) (xy 2 0)) (style (thickness 0.2)))"#);
    assert!(same_bounds(center, [-2.0, -2.0, 2.0, 2.0]), "{center:?}");
    let radial =
        front_silk_bounds(&format!(r#"(dimension (type radial) (layer "F.SilkS") (pts (xy 0 0) (xy 3 0)) (leader_length 2) {DIMENSION_STYLE})"#));
    // The line runs from the circle (x = 3) to the knee (x = 5), square-ended. A barb 1 long at 30°
    // reaches sin 30° = 0.5 across, plus its half width (0.1) turned by 30°: 0.1 × cos 30°. At the
    // tip its square end reaches back 0.1 × sin 30° = 0.05 inside the circle.
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    assert!(same_bounds(radial, [3.0 - 0.1 * sin, -(sin + 0.1 * cos), 5.0, sin + 0.1 * cos]), "{radial:?}");
}

/// An orthogonal dimension at orientation 0 measures across: its line is level, 5 from its first
/// point on its text's side, and each extension line runs upright from its own point to 0.5 past it.
/// A leader is a line from its first point, which its arrow marks, to its second.
#[test]
fn orthogonal_and_leader_dimensions_draw_their_lines() {
    let orthogonal = front_silk_bounds(&format!(
        r#"(dimension (type orthogonal) (layer "F.SilkS") (pts (xy -10 0) (xy 10 3)) (height -5) (orientation 0)
          (gr_text "20 mm" (at 0 -6) (layer "F.SilkS") {FONT}) {DIMENSION_STYLE})"#
    ));
    // World Y is the board's negated: the second point's extension line starts at 3 - 0.5 = 2.5 down.
    assert!((orthogonal[1] + 2.5).abs() < 1e-6 && (orthogonal[0] + 10.1).abs() < 1e-6 && (orthogonal[2] - 10.1).abs() < 1e-6, "{orthogonal:?}");
    let leader = front_silk_bounds(&format!(r#"(dimension (type leader) (layer "F.SilkS") (pts (xy 0 0) (xy 6 0)) {DIMENSION_STYLE})"#));
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    assert!(same_bounds(leader, [-0.1 * sin, -(sin + 0.1 * cos), 6.0, sin + 0.1 * cos]), "{leader:?}");
}

/// Arrows facing `inward` sit outside the dimension line, their barbs pointing away from it: a
/// barb 1 long at 30° reaches cos 30° past the line's end, plus its square end's 0.1 × sin 30°.
#[test]
fn inward_arrows_sit_outside_the_dimension_line() {
    let style = "(style (thickness 0.2) (arrow_length 1) (text_position_mode 0) (arrow_direction inward))";
    let inward = front_silk_bounds(&format!(r#"(dimension (type aligned) (layer "F.SilkS") (pts (xy -10 0) (xy 10 0)) {style})"#));
    let reach = 10.0 + 3f64.sqrt() / 2.0 + 0.1 * 0.5;
    assert!((inward[0] + reach).abs() < 1e-6 && (inward[2] - reach).abs() < 1e-6, "{inward:?}");
}

/// With no text to go by, aligned and orthogonal dimensions put a positive height on the same side
/// of the way from their first point to their second: here, points running down the board, the
/// line lies at x = -5 for both.
#[test]
fn without_text_aligned_and_orthogonal_dimensions_agree_on_their_side() {
    let dimension = |kind: &str| {
        front_silk_bounds(&format!(
            r#"(dimension (type {kind}) (layer "F.SilkS") (pts (xy 0 0) (xy 0 10)) (height 5) (orientation 1) (style (thickness 0.2)))"#
        ))
    };
    let (aligned, orthogonal) = (dimension("aligned"), dimension("orthogonal"));
    assert!(same_bounds(aligned, orthogonal), "{aligned:?} {orthogonal:?}");
    assert!((aligned[0] + 5.1).abs() < 1e-6, "{aligned:?}");
}

/// A footprint's dimension is in board coordinates, as KiCad writes it: neither moved nor turned
/// with its footprint. One in KiCad 5's form (no `type`) brings its text, and the import says its
/// lines are not drawn.
#[test]
fn footprint_dimensions_and_older_dimensions() {
    let placed = front_silk_bounds(
        r#"(footprint "R" (layer "F.Cu") (at 10 5 90) (dimension (type center) (layer "F.SilkS") (pts (xy 0 0) (xy 2 0)) (style (thickness 0.2))))"#,
    );
    assert!(same_bounds(placed, [-2.0, -2.0, 2.0, 2.0]), "{placed:?}");
    // Its text is kept with the board's text but still reads its footprint's variables.
    let (board, _) = texts_of(
        r#"(footprint "Lib:Part" (layer "F.Cu") (at 10 5 90)
          (property "Reference" "R7" (at 0 -3) (layer "F.Fab") (hide yes) (effects (font (size 1 1))))
          (property "Value" "10k" (at 0 3) (layer "F.Fab") (hide yes) (effects (font (size 1 1))))
          (dimension (type aligned) (layer "F.SilkS") (pts (xy 0 0) (xy 2 0)) (height 1) (style (thickness 0.2))
            (gr_text "${REFERENCE} ${VALUE}" (at 1 -2) (layer "F.SilkS") (effects (font (size 1 1))))))"#,
    );
    assert_eq!(board, vec!["R7 10k"]);
    let source = format!(
        r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts"))
          (dimension 20 (width 0.15) (layer "F.SilkS") (gr_text "20 mm" (at 0 -6) (layer "F.SilkS") {FONT})
            (feature1 (pts (xy 10 0) (xy 10 -5))) (crossbar (pts (xy 10 -5) (xy -10 -5)))))"#
    );
    let board = parse_kicad_board(source.as_bytes(), "old.kicad_pcb").unwrap();
    assert_eq!(board.texts.len(), 1);
    assert_eq!(board.warnings, ["1 dimension is in a form the import cannot lay out, so only its text is drawn"]);
    // A size given but unreadable is not taken as 0: the dimension brings its text only.
    let source = format!(
        r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts"))
          (dimension (type aligned) (layer "F.SilkS") (pts (xy 0 0) (xy 2 0)) (height nan) (style (thickness 0.2))
            (gr_text "2 mm" (at 1 -2) (layer "F.SilkS") {FONT})))"#
    );
    let board = parse_kicad_board(source.as_bytes(), "nan.kicad_pcb").unwrap();
    assert!(board.graphics.iter().all(|g| g.layer == "Edge.Cuts"), "{:?}", board.graphics);
    assert_eq!(board.texts.len(), 1);
    assert_eq!(board.warnings, ["1 dimension is in a form the import cannot lay out, so only its text is drawn"]);
}

/// A dimension on a layer the import does not draw brings nothing, and no warning.
#[test]
fn dimension_on_a_drawing_layer_is_not_drawn() {
    let source = r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts"))
      (dimension (type aligned) (layer "Dwgs.User") (pts (xy 0 0) (xy 2 0)) (height 1) (style (thickness 0.2))
        (gr_text "2 mm" (at 1 -2) (layer "Dwgs.User") (effects (font (size 1 1))))))"#;
    let board = parse_kicad_board(source.as_bytes(), "drawing.kicad_pcb").unwrap();
    assert!(board.graphics.is_empty() && board.texts.is_empty() && board.warnings.is_empty(), "{board:?}");
}

/// A footprint text turned past a quarter turn is drawn half a turn round so that it reads
/// upright (KiCad's rule for text that is not unlocked), keeping its anchor and justification:
/// 180° is drawn as 0°, 270° as 90°. Board text keeps its rotation.
#[test]
fn locked_footprint_text_past_a_quarter_turn_reads_upright() {
    let footprint = |angle: u32, font: &str| {
        front_silk_bounds(&format!(
            r#"(footprint "R" (layer "F.Cu") (at 0 0) (property "Reference" "ABCDEFGH" (at 0 0 {angle}) (layer "F.SilkS") {font}))"#
        ))
    };
    let board = |angle: u32, font: &str| front_silk_bounds(&format!(r#"(gr_text "ABCDEFGH" (at 0 0 {angle}) (layer "F.SilkS") {font})"#));
    assert!(same_bounds(footprint(180, FONT_LEFT), board(0, FONT_LEFT)), "{:?} {:?}", footprint(180, FONT_LEFT), board(0, FONT_LEFT));
    assert!(same_bounds(footprint(270, FONT), board(90, FONT)), "{:?} {:?}", footprint(270, FONT), board(90, FONT));
    assert!(same_bounds(footprint(90, FONT), board(90, FONT)), "a quarter turn is already upright");
    // Board text at 180° is drawn upside down: left-justified, it runs to the left of its anchor.
    let upside_down = board(180, FONT_LEFT);
    assert!(upside_down[2] < 0.5 && upside_down[0] < -5.0, "{upside_down:?}");
}

/// Bold and italic text, as KiCad 6 writes them (`bold`, `italic`) and as KiCad 7 and later do (`(bold yes)`,
/// `(italic yes)`): bold text is drawn (the built-in font has no bold face, so in its regular one), and italic text
/// leans, so its top reaches further right than upright text's.
#[test]
fn bold_and_italic_text_is_drawn_in_both_ways_kicad_writes_them() {
    let text = |flags: &str| {
        front_silk_bounds(&format!(r#"(gr_text "ABCDEFGH" (at 0 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15) {flags})))"#))
    };
    let upright = text("");
    for bold in ["bold", "(bold yes)"] {
        assert!(same_bounds(text(bold), upright), "{bold}: {:?} {upright:?}", text(bold));
    }
    for italic in ["italic", "(italic yes)", "bold italic", "(bold yes) (italic yes)"] {
        let leaning = text(italic);
        assert!(leaning[2] - leaning[0] > upright[2] - upright[0] + 0.1, "{italic}: {leaning:?} {upright:?}");
    }
    // `no` is not set.
    assert!(same_bounds(text("(italic no)"), upright));
}

/// An unlocked footprint text is drawn at its own rotation, upside down if that is what it says.
#[test]
fn unlocked_footprint_text_keeps_its_upside_down_angle() {
    let unlocked = front_silk_bounds(&format!(
        r#"(footprint "R" (layer "F.Cu") (at 0 0) (property "Reference" "ABCDEFGH" (at 0 0 180) (unlocked yes) (layer "F.SilkS") {FONT_LEFT}))"#
    ));
    let board = front_silk_bounds(&format!(r#"(gr_text "ABCDEFGH" (at 0 0 180) (layer "F.SilkS") {FONT_LEFT})"#));
    assert!(same_bounds(unlocked, board), "{unlocked:?} {board:?}");
}

/// Older files write `unlocked` inside the text's `at`: the position and rotation are still read.
#[test]
fn unlocked_written_in_the_position_keeps_the_position() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start -10 -10) (end 10 10) (layer "Edge.Cuts"))
      (footprint "R" (layer "F.Cu") (at 0 0)
        (fp_text reference "R1" (at 3 1 180 unlocked) (layer "F.SilkS")
          (effects (font (size 1 1) (thickness 0.15))))))"#;
    let board = parse_kicad_board(source.as_bytes(), "legacy.kicad_pcb").unwrap();
    let [footprint] = board.footprints.as_slice() else { panic!("expected one footprint") };
    assert_eq!(footprint.texts.len(), 1, "{:?}", footprint.texts);
    assert_eq!(footprint.texts[0].at, [3.0, 1.0, 180.0]);
    assert!(footprint.texts[0].unlocked);
}

/// The board text and each footprint's text, after the variables are put in.
fn texts_of(items: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts")) {items})"#);
    let board = parse_kicad_board(source.as_bytes(), "vars.kicad_pcb").unwrap();
    let texts = |list: &[KicadText]| list.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
    (texts(&board.texts), board.footprints.iter().map(|f| texts(&f.texts)).collect())
}

const VAR_FONT: &str = "(effects (font (size 1 1) (thickness 0.15)))";

const TITLE_BLOCK: &str = r#"(title_block (title "Probe board") (date "2026-01-02") (rev "B2") (company "Acme") (comment 1 "first"))"#;

/// A footprint R7 (value 10k, a hidden MPN field) from library `Lib`, with one silk text `text`.
fn footprint_with_text(text: &str) -> String {
    format!(
        r#"(footprint "Lib:Part" (layer "F.Cu") (at 0 0)
          (property "Reference" "R7" (at 0 -3) (layer "F.Fab") (hide yes) {VAR_FONT})
          (property "Value" "10k" (at 0 3) (layer "F.Fab") (hide yes) {VAR_FONT})
          (property "MPN" "XQ-12" (at 0 0) (layer "F.Fab") (hide yes) {VAR_FONT})
          (fp_text user "{text}" (at 0 0) (layer "F.SilkS") {VAR_FONT}))"#
    )
}

/// Each name and its value, as KiCad 10 draws them (checked against kicad-cli renders): the title
/// block anywhere, and in a footprint's text its reference, value, any field by name (hidden ones
/// too), its library and name, and the text's layer by the name KiCad shows.
#[test]
fn reference_and_title_block_variables_are_expanded() {
    let board_text = |text: &str| format!(r#"(gr_text "{text}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#);
    let (board, _) = texts_of(&format!("{TITLE_BLOCK} {}", board_text("${TITLE} rev ${REVISION}, ${ISSUE_DATE}, ${COMPANY}, ${COMMENT1}, ${LAYER}")));
    assert_eq!(board, vec!["Probe board rev B2, 2026-01-02, Acme, first, F.Silkscreen"]);
    let (_, footprints) = texts_of(&format!(
        "{TITLE_BLOCK} {}",
        footprint_with_text("${REFERENCE}=${VALUE} ${MPN} ${FOOTPRINT_LIBRARY}/${FOOTPRINT_NAME} ${LAYER} ${REVISION}")
    ));
    assert_eq!(footprints, vec![vec!["R7=10k XQ-12 Lib/Part F.Silkscreen B2"]]);
}

/// `${R7:VALUE}` reads another footprint's field, from board text or another footprint's; a
/// reference no footprint has reads as KiCad shows it.
#[test]
fn a_text_variable_can_read_another_footprints_field() {
    let (board, _) = texts_of(&format!(
        r#"{TITLE_BLOCK} {} (gr_text "${{R7:VALUE}} ${{R7:REVISION}} ${{R9:VALUE}}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#,
        footprint_with_text("x")
    ));
    assert_eq!(board, vec!["10k B2 <Unknown reference: R9>"]);
}

/// KiCad's text dialog saves `${R7:VALUE}` with the footprint's id in place of its reference
/// (`(uuid …)` since KiCad 8, `(tstamp …)` before), and reads either form back.
#[test]
fn a_saved_cross_reference_names_the_footprint_by_its_id() {
    for id in ["uuid", "tstamp"] {
        let footprint =
            footprint_with_text("x").replacen(r#"(layer "F.Cu")"#, &format!(r#"(layer "F.Cu") ({id} "0e467c16-584b-4a66-9b99-5dd5e1ebf143")"#), 1);
        let (board, _) =
            texts_of(&format!(r#"{footprint} (gr_text "${{0e467c16-584b-4a66-9b99-5dd5e1ebf143:VALUE}}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#));
        assert_eq!(board, vec!["10k"], "{id}");
    }
}

/// A field's own variables are put in where the field is read, in its footprint (KiCad reads a
/// field by its shown text): from the footprint's text, through a cross reference, and through a
/// chain of them.
#[test]
fn a_field_holding_variables_is_expanded_where_it_is_read() {
    let footprint = footprint_with_text("${Label}").replacen(
        r#"(property "MPN""#,
        &format!(r#"(property "Label" "${{REFERENCE}}=${{VALUE}}" (at 0 0) (layer "F.Fab") (hide yes) {VAR_FONT}) (property "MPN""#),
        1,
    );
    let (board, footprints) = texts_of(&format!(r#"{footprint} (gr_text "${{R7:Label}} ${{R7:R7:VALUE}}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#));
    assert_eq!(footprints, vec![vec!["R7=10k"]]);
    assert_eq!(board, vec!["R7=10k 10k"]);
}

/// A field that names itself, and a cross reference repeated a hundred thousand times, end at the
/// depth limit and stay as written instead of running the stack out.
#[test]
fn variables_that_never_end_stay_as_written() {
    let footprint = footprint_with_text("${Loop}").replacen(
        r#"(property "MPN""#,
        &format!(r#"(property "Loop" "${{Loop}}" (at 0 0) (layer "F.Fab") (hide yes) {VAR_FONT}) (property "MPN""#),
        1,
    );
    let chain = format!("${{{}VALUE}}", "R7:".repeat(100_000));
    let (board, footprints) = texts_of(&format!(r#"{footprint} (gr_text "{chain}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#));
    assert_eq!(board, vec![chain]);
    assert_eq!(footprints, vec![vec!["${Loop}"]]);
}

/// Fields that each read the next a hundred times, eight deep, would take about 100^8 lookups to
/// put in. One work budget for the whole text stops it: the import finishes at once, the text
/// stays within the length limit, and the board says which text was left partly as written.
#[test]
fn deeply_nested_fields_stop_at_the_work_budget() {
    let names = ["A", "B", "C", "D", "E", "F", "G", "H"];
    let mut fields = String::new();
    for (i, name) in names.iter().enumerate() {
        let value = match names.get(i + 1) {
            Some(next) => format!("${{{next}}}").repeat(100),
            None => "x".to_string(),
        };
        fields.push_str(&format!(r#"(property "{name}" "{value}" (at 0 0) (layer "F.Fab") (hide yes) {VAR_FONT}) "#));
    }
    let footprint = footprint_with_text("${A}").replacen(r#"(property "MPN""#, &format!(r#"{fields}(property "MPN""#), 1);
    let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts")) {footprint})"#);
    let board = parse_kicad_board(source.as_bytes(), "vars.kicad_pcb").unwrap();
    let text = &board.footprints[0].texts[0].text;
    assert!(text.len() <= 4096 + 8, "{} characters", text.len());
    assert!(board.warnings.iter().any(|w| w.contains("text variables") && w.contains("R7")), "{:?}", board.warnings);
}

/// A value that would take a text past the length limit is not put in: the name stays as written,
/// so a long title read by many texts cannot make each of them long.
#[test]
fn a_value_past_the_length_limit_leaves_its_name() {
    let title = "T".repeat(5000);
    let (board, _) = texts_of(&format!(r#"(title_block (title "{title}")) (gr_text "Board ${{TITLE}}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#));
    assert_eq!(board, vec!["Board ${TITLE}"]);
}

/// A layer the board's layer table names is shown by that name.
#[test]
fn the_layer_variable_reads_the_boards_own_layer_name() {
    let (board, _) = texts_of(&format!(r#"(layers (5 "F.SilkS" user "Top silk")) (gr_text "${{LAYER}}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#));
    assert_eq!(board, vec!["Top silk"]);
}

/// A title-block name the board never set is empty, so a text made only of it draws nothing; a
/// text with other characters keeps them.
#[test]
fn empty_text_variables_draw_nothing() {
    let (board, _) = texts_of(&format!(
        r#"(gr_text "${{REVISION}}" (at 0 0) (layer "F.SilkS") {VAR_FONT}) (gr_text "${{ISSUE_DATE}} " (at 0 5) (layer "F.SilkS") {VAR_FONT}) (gr_text "Rev ${{REVISION}}" (at 0 9) (layer "F.SilkS") {VAR_FONT})"#
    ));
    assert_eq!(board, vec!["Rev "]);
}

/// Unknown names, names in the wrong case, a footprint's names in board text and a cross
/// reference to a field the footprint lacks stay as written; a `${` never closed runs to the end
/// of the text, and a name is expanded first, as KiCad reads them.
#[test]
fn unknown_text_variables_stay_literal() {
    let (board, footprints) = texts_of(&format!(
        r#"{TITLE_BLOCK} {} (gr_text "${{NOSUCH}} ${{revision}} ${{REFERENCE}} ${{R7:NOSUCH}}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#,
        footprint_with_text("${mpn} ${${REFERENCE}} x${REFERENCE")
    ));
    assert_eq!(board, vec!["${NOSUCH} ${revision} ${REFERENCE} ${R7:NOSUCH}"]);
    assert_eq!(footprints, vec![vec!["${mpn} ${R7} xR7"]]);
}

/// A text that names a long title many times grows only so far.
#[test]
fn expanded_text_has_a_length_limit() {
    let title = "T".repeat(1000);
    let text = "${TITLE}".repeat(1000);
    let (board, _) = texts_of(&format!(r#"(title_block (title "{title}")) (gr_text "{text}" (at 0 0) (layer "F.SilkS") {VAR_FONT})"#));
    let [expanded] = board.as_slice() else { panic!("one text: {board:?}") };
    // It stops past 4096 characters; the names after that stay as written.
    assert!(expanded.len() > 4096 && expanded.len() < 4096 + 1000 + 8000, "{}", expanded.len());
    assert!(expanded.starts_with(&title), "the first names are expanded");
    assert!(expanded.ends_with("${TITLE}"), "the rest stays as written");
}

#[test]
fn copper_overlay_is_a_flat_face_on_the_board() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1))
      (zone (net 1) (net_name "VCC") (layer "B.Cu") (filled_polygon
        (layer "B.Cu") (pts (xy 1 5) (xy 5 5) (xy 5 8) (xy 1 8)))))"#;
    let options = KicadOptions { copper: KicadCopper::Overlay, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "overlay.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let find = |name: &str| meshes.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name} is missing"));
    let front = find("Copper F.Cu");
    let back = find("Copper B.Cu");
    let zs: Vec<f64> = front.positions.as_chunks::<3>().0.iter().map(|p| p[2]).collect();
    assert!(zs.iter().all(|z| (z - 1.601).abs() < 1e-9), "{zs:?}");
    let zs: Vec<f64> = back.positions.as_chunks::<3>().0.iter().map(|p| p[2]).collect();
    assert!(zs.iter().all(|z| (z + 0.001).abs() < 1e-9), "{zs:?}");
    for (mesh, sign) in [(front, 1.0), (back, -1.0)] {
        let positions = mesh.positions.as_chunks::<3>().0;
        for triangle in mesh.triangles.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|index| positions[index as usize]);
            let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            assert!(cross * sign > 0.0, "{} has an inward face", mesh.name);
        }
    }
    let positions: Vec<Vec3> = front.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let triangles: Vec<[u32; 3]> = front.triangles.as_chunks::<3>().0.to_vec();
    let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
    assert!(!body.is_closed_mesh());
}

#[test]
fn copper_overlay_clips_a_drill_crossing_a_zone_boundary() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts"))
      (via (at 2.1 10) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (zone (net 1) (net_name "GND") (layer "F.Cu")
        (filled_polygon (layer "F.Cu") (pts (xy 2 2) (xy 18 2) (xy 18 18) (xy 2 18)))))"#;
    // The via is drilled: by default only mounting holes are.
    let options = KicadOptions { copper: KicadCopper::Overlay, components: false, silkscreen: false, holes: KicadHoles::All, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "crossing.kicad_pcb", &options, &mut load).unwrap();
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let mesh = meshes.iter().find(|mesh| mesh.name == "Copper F.Cu").unwrap();
    let positions = mesh.positions.as_chunks::<3>().0;
    let area: f64 = mesh
        .triangles
        .as_chunks::<3>()
        .0
        .iter()
        .map(|triangle| {
            let [a, b, c] = triangle.map(|index| positions[index as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() * 0.5
        })
        .sum();
    assert!(area > 255.0 && area < 258.0, "{area}");
}

#[test]
fn modelled_copper_is_a_closed_prism() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1))
      (via (at 14 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1)))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "prism.kicad_pcb", &options, &mut load).unwrap();
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    let mesh = meshes.iter().find(|mesh| mesh.name == "Copper F.Cu").unwrap();
    let positions: Vec<Vec3> = mesh.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let triangles: Vec<[u32; 3]> = mesh.triangles.as_chunks::<3>().0.to_vec();
    let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
    // The caps and the walls meet, so the copper is a solid of the copper's real thickness, not a
    // skin: its volume is the profile's area times the foil.
    assert!(body.is_closed_mesh());
    let expected = (9.0 * 0.3 + std::f64::consts::PI * (0.6 * 0.6 - 0.3 * 0.3)) * 0.035;
    let got = solidcraft_kernel::measure(&body).unwrap().volume;
    assert!((got - expected).abs() < 0.005, "{got} vs {expected}");
}

#[test]
fn a_prism_stays_one_surface_where_its_hole_crosses_the_outline() {
    // A fill whose drill crosses its outline is where a profile carries coincident points and a
    // boundary the triangulation has to split: either could leave a surface with an edge of its
    // own, so the extruded prism is checked as a closed mesh, not by its volume.
    let square = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
    for (what, center) in [
        ("a hole inside", Vec2::new(5.0, 5.0)),
        ("a hole crossing the outline", Vec2::new(0.5, 5.0)),
        ("a hole reaching past it", Vec2::new(-1.0, 5.0)),
    ] {
        let region = Region2 { outer: Loop2::polygon(&square), holes: vec![Loop2::circle_from(center, 1.0, 0.0).reversed()] };
        let meshes = extrude_regions(&[region], 0.0, 0.035).unwrap();
        assert_eq!(meshes.len(), 1, "{what} came apart into {} pieces", meshes.len());
        let mesh = meshes.into_iter().next().expect("one prism");
        let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
        assert!(body.is_closed_mesh(), "{what} left a surface that is not one skin");
    }
}

/// #40714: a pour's triangles are sorted into pieces in steps in line with their number. The joins
/// come in a hash map's order; with paths never shortened a pour this size took hundreds of steps
/// for each triangle, and more the larger it was.
#[test]
fn a_pour_with_many_clearances_is_sorted_into_pieces_in_few_steps() {
    const SIDE: usize = 60;
    let square = |x: f64, y: f64, size: f64| [Vec2::new(x, y), Vec2::new(x + size, y), Vec2::new(x + size, y + size), Vec2::new(x, y + size)];
    let holes = (0..SIDE * SIDE).map(|i| Loop2::polygon(&square(1.0 + 2.5 * (i % SIDE) as f64, 1.0 + 2.5 * (i / SIDE) as f64, 1.0)).reversed());
    let pour = Region2 { outer: Loop2::polygon(&square(0.0, 0.0, 2.5 * SIDE as f64 + 1.0)), holes: holes.collect() };
    let apart = Region2 { outer: Loop2::polygon(&square(-20.0, 0.0, 10.0)), holes: Vec::new() };
    ROOT_STEPS.with(|steps| steps.set(0));
    let meshes = extrude_regions(&[pour, apart], 0.0, 0.035).unwrap();
    let steps = ROOT_STEPS.with(std::cell::Cell::get);
    // Each hole's edges and the outlines' have a wall of two triangles; the rest are the two caps.
    assert_eq!(meshes.len(), 1, "pieces that share no point are one body");
    let caps = meshes[0].triangles.len() - 2 * 4 * (SIDE * SIDE + 2);
    let faces = caps / 2;
    assert!(faces > 5 * SIDE * SIDE, "{faces} triangles");
    assert!(steps < 30 * faces, "{steps} steps for {faces} triangles");
}

#[test]
fn a_fill_outline_that_touches_itself_keeps_its_area() {
    // A pour's outline runs up a clearance gap and back down it, so it passes the same place twice.
    // Both visits are part of the shape: dropping one cuts a piece out of the fill. Two squares
    // meeting at a corner, as one loop, is the same thing in miniature.
    let square = |x: f64, y: f64| [Vec2::new(x, y), Vec2::new(x + 10.0, y), Vec2::new(x + 10.0, y + 10.0), Vec2::new(x, y + 10.0)];
    let (a, b) = (square(0.0, 0.0), square(10.0, 10.0));
    let points = [a[0], a[1], a[2], b[1], b[2], b[3], b[0], a[3]];
    let region = Region2 { outer: Loop2::polygon(&points), holes: Vec::new() };
    let loops = region_loops(&region).unwrap();
    let (points, triangles) = solidcraft_kernel::tessellate::triangulate_planar(&loops).unwrap();
    let area: f64 = triangles
        .iter()
        .map(|[a, b, c]| {
            let (a, b, c) = (points[*a as usize], points[*b as usize], points[*c as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() * 0.5
        })
        .sum();
    assert!((area - 200.0).abs() < 1e-6, "the fill lost area: {area}");
}

#[test]
fn a_wide_trace_reaches_the_copper_it_ends_on() {
    // Half of a 1 mm trace is 0.5 mm: clearing the 0.6 mm drill of a via by that much would end the
    // trace 0.2 mm short of the 1.2 mm ring, and a 1.2 mm drill in a 2 mm pad would leave it 0.1 mm
    // short of the pad. The trace has to reach the copper, not the hole's clearance.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 40 10) (layer "Edge.Cuts"))
      (via (at 10 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (segment (start 10 5) (end 18 5) (width 1.0) (layer "F.Cu") (net 1))
      (segment (start 20 5) (end 30 5) (width 1.0) (layer "F.Cu") (net 1))
      (footprint "test:TH" (layer "F.Cu") (at 30 5)
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1.2) (layers "F.Cu" "B.Cu"))))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "wide.kicad_pcb", &options, &mut load).unwrap();
    let area = layer_area(&imported, "Copper F.Cu", 0.035);
    // The via's ring, the strip from the ring's edge (a hair inside it) to 18, the pad's ring and
    // the strip from 20 to the pad's edge at 29. The trace's free ends at 18 and 20 are round, half
    // a 1 mm circle each (#26652); where the via and the pad cut it, it stops square.
    let ring = std::f64::consts::PI * (0.6 * 0.6 - 0.3 * 0.3);
    let strip = (18.0 - 10.6) * 1.0;
    let pad = std::f64::consts::PI * (1.0 - 0.6 * 0.6);
    let to_pad = (29.0 - 20.0) * 1.0;
    let ends = std::f64::consts::PI * 0.5 * 0.5;
    let want = ring + strip + pad + to_pad + ends;
    assert!(area > want - 0.02 && area < want + 0.02, "{area} vs {want}");
}

#[test]
fn a_trace_ending_on_a_pad_edge_ends_square_clear_of_its_drill() {
    // The trace stops exactly on the edge of a 2 mm pad, so nothing cuts it there. A round end of
    // half its 1 mm width would reach x = 9.5, into the 1.2 mm drill that starts at x = 9.4.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 5 5) (end 9 5) (width 1.0) (layer "F.Cu") (net 1))
      (footprint "test:TH" (layer "F.Cu") (at 10 5)
        (pad "1" thru_hole rect (at 0 0) (size 2 2) (drill 1.2) (layers "F.Cu" "B.Cu"))))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "edge.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    for mesh in meshes.iter().filter(|mesh| mesh.name.starts_with("Copper F.Cu")) {
        for p in mesh.positions.as_chunks::<3>().0 {
            let off = (p[0] - 10.0).det_hypot(p[1] + 5.0);
            assert!(off > 0.6 - 1e-3, "{}: copper at {p:?}, {off} mm from the drill's centre", mesh.name);
        }
    }
    // The pad less its drill, the 4 mm strip up to the pad's edge, and the round half circle at
    // the trace's free end at x = 5.
    let pad = 4.0 - std::f64::consts::PI * 0.6 * 0.6;
    let want = pad + 4.0 + std::f64::consts::PI * 0.5 * 0.5 / 2.0;
    let area = layer_area(&imported, "Copper F.Cu", 0.035);
    assert!((area - want).abs() < 0.005, "{area} vs {want}");
}

#[test]
fn via_regions_keep_analytic_circles() {
    let region = via_region([10.0, -5.0], 0.6, 0.3).unwrap();
    assert_eq!(region.outer.segs.len(), 1);
    assert_eq!(region.holes.len(), 1);
    assert_eq!(region.holes[0].segs.len(), 1);
    assert!(matches!(region.outer.segs[0], cad_values::Seg2::Arc { .. }));
    assert!(matches!(region.holes[0].segs[0], cad_values::Seg2::Arc { .. }));
}

#[test]
fn trace_into_a_via_stops_at_its_drill() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (via (at 10 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (segment (start 10 5) (end 16 5) (width 0.4) (layer "F.Cu") (net 1)))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "via.kicad_pcb", &options, &mut load).unwrap();
    let area = copper_area(&imported, "Copper F.Cu", 0.035);
    // The via's ring plus the trace from 10.5 (its 0.3 drill plus half the 0.4 stroke) to 16, with
    // nothing over the hole, not even the stroke's corner. They are one copper surface, so the
    // piece of the strip that lies inside the ring's annulus counts once. Its free end at 16 is
    // round, half a 0.4 mm circle (#26652).
    let ring = std::f64::consts::PI * (0.6 * 0.6 - 0.3 * 0.3);
    let strip = 5.5 * 0.4 + std::f64::consts::PI * 0.2 * 0.2 / 2.0;
    assert!(area > ring + strip - 0.05 && area < ring + strip + 1e-6, "{area} vs {}", ring + strip);
}

#[test]
fn a_trace_crossing_a_hole_is_cut_at_the_hole() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (via (at 10 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (segment (start 6 5) (end 14 5) (width 0.4) (layer "F.Cu") (net 1)))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "via.kicad_pcb", &options, &mut load).unwrap();
    let area = copper_area(&imported, "Copper F.Cu", 0.035);
    // The ring plus the trace on either side of the hole (6 → 9.5 and 10.5 → 14), each end of the
    // strip lying inside the ring's annulus counted once because it is one copper surface. The free
    // ends at 6 and 14 are round, half a 0.4 mm circle each (#26652).
    let ring = std::f64::consts::PI * (0.6 * 0.6 - 0.3 * 0.3);
    let strip = 2.0 * 3.5 * 0.4 + std::f64::consts::PI * 0.2 * 0.2;
    assert!(area > ring + strip - 0.1 && area < ring + strip + 1e-6, "{area} vs {}", ring + strip);
}

#[test]
fn a_through_via_has_its_plated_barrel() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (via (at 5 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (via (at 15 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (via (at 25 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1)))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "vias.kicad_pcb", &options, &mut load).unwrap();
    // Each via: a barrel of radius 0.3 outside and 0.3 − 0.025 = 0.275 inside, 1.6 high,
    // π(0.3² − 0.275²)·1.6 = 0.023π mm³, and a ring on each face, π(0.6² − 0.3²)·0.035 =
    // 0.00945π mm³. Three vias: 3·(0.023π + 2·0.00945π) = 0.1257π mm³.
    let barrels = 3.0 * std::f64::consts::PI * (0.3 * 0.3 - 0.275 * 0.275) * 1.6;
    let rings = 3.0 * 2.0 * std::f64::consts::PI * (0.6 * 0.6 - 0.3 * 0.3) * 0.035;
    // Each copper body's volume: its area over a thickness of 1.
    let volume: f64 = ["Copper vias", "Copper F.Cu", "Copper B.Cu"].iter().map(|name| layer_area(&imported, name, 1.0)).sum();
    let want = barrels + rings;
    assert!((volume - want).abs() < want * 0.01, "{volume} vs {want}");
}

/// Every point of the pad barrels' body (all its pieces), empty when there is none.
fn pad_barrel_points(imported: &KicadImport) -> Vec<[f64; 3]> {
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    meshes
        .iter()
        .filter(|mesh| mesh.name == "Copper pad barrels" || mesh.name.starts_with("Copper pad barrels ("))
        .flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter().copied())
        .collect()
}

/// The least and greatest of one coordinate of `points`.
fn span(points: &[[f64; 3]], axis: usize) -> (f64, f64) {
    points.iter().fold((f64::MAX, f64::MIN), |(low, high), point| (low.min(point[axis]), high.max(point[axis])))
}

fn import_copper(source: &str, holes: KicadHoles, copper: KicadCopper) -> KicadImport {
    let options = KicadOptions { holes, copper, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    read_kicad(source.as_bytes(), "barrels.kicad_pcb", &options, &mut load).unwrap()
}

#[test]
fn a_plated_pad_hole_has_its_barrel() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "Connector:Pin" (layer "F.Cu") (at 10 5)
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))))"#;
    let imported = import_copper(source, KicadHoles::Pads, KicadCopper::Mesh);
    let points = pad_barrel_points(&imported);
    assert!(!points.is_empty(), "the pad's hole has a barrel");
    // From the back face of the substrate to the front one.
    let (z0, z1) = span(&points, 2);
    assert!(z0.abs() < 1e-9 && (z1 - 1.6).abs() < 1e-9, "Z {z0} to {z1}");
    // A tube about the hole's centre (KiCad's Y is down): outside the 1 mm drill's radius, 0.5,
    // inside one 0.025 mm wall less, 0.475.
    let (near, far) = points.iter().fold((f64::MAX, f64::MIN), |(near, far), p| {
        let d = (p[0] - 10.0).det_hypot(p[1] + 5.0);
        (near.min(d), far.max(d))
    });
    assert!((far - 0.5).abs() < 1e-6 && (near - 0.475).abs() < 1e-6, "radii {near} to {far}");
    // π(0.5² − 0.475²)·1.6 = 0.039π mm³.
    let volume = layer_area(&imported, "Copper pad barrels", 1.0);
    let want = std::f64::consts::PI * (0.5 * 0.5 - 0.475 * 0.475) * 1.6;
    assert!((volume - want).abs() < want * 0.01, "{volume} vs {want}");
    // The via barrels' body is the vias' own: a board with no via has none.
    assert!(layer_area(&imported, "Copper vias", 1.0) == 0.0);
}

/// A slot's barrel is a stadium tube. The pad of `a_slot_on_a_turned_footprint_lies_along_its_pad`:
/// its 2 × 0.8 mm slot stands up the board.
#[test]
fn a_plated_slot_has_a_stadium_barrel() {
    let source = r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -20 -20) (end 20 20) (layer "Edge.Cuts"))
      (footprint "S" (layer "F.Cu") (at 0 0 90)
        (pad "1" thru_hole oval (at 0 0 90) (size 3 1.5) (drill oval 2 0.8) (layers "*.Cu" "*.Mask"))))"#;
    let imported = import_copper(source, KicadHoles::Pads, KicadCopper::Mesh);
    let points = pad_barrel_points(&imported);
    assert!(!points.is_empty(), "the slot has a barrel");
    let ((x0, x1), (y0, y1), (z0, z1)) = (span(&points, 0), span(&points, 1), span(&points, 2));
    // The barrel's outside is the slot itself, 0.8 wide and 2 tall about the origin.
    assert!((x0 + 0.4).abs() < 1e-3 && (x1 - 0.4).abs() < 1e-3 && (y0 + 1.0).abs() < 1e-3 && (y1 - 1.0).abs() < 1e-3, "{x0}..{x1} × {y0}..{y1}");
    assert!(z0.abs() < 1e-9 && (z1 - 1.6).abs() < 1e-9, "Z {z0} to {z1}");
    // Its opening is the slot one wall in: no copper nearer the slot's axis (x = 0, between the
    // end centres at y = ±0.6) than 0.4 − 0.025 = 0.375. The round ends are drawn as chords, whose
    // corners are on the arc.
    let near = points.iter().map(|p| p[0].det_hypot((p[1].abs() - 0.6).max(0.0))).fold(f64::MAX, f64::min);
    assert!((near - 0.375).abs() < 1e-6, "the opening's half width: {near}");
    // The stadium ring's area: the two round ends make one ring, π(0.4² − 0.375²), and the two
    // straight walls are 1.2 long and 0.025 thick. Over the board's 1.6 mm.
    let want = (std::f64::consts::PI * (0.4 * 0.4 - 0.375 * 0.375) + 2.0 * 1.2 * 0.025) * 1.6;
    let volume = layer_area(&imported, "Copper pad barrels", 1.0);
    assert!((volume - want).abs() < want * 0.01, "{volume} vs {want}");
}

/// Of `HOLES`, only the pin and the mounting hole's pad have a barrel: the via's is the vias' own
/// body, the peg's hole is unplated, and the castellated pin's is open at the board's edge.
#[test]
fn only_drilled_plated_pad_holes_have_a_barrel() {
    let all = import_copper(HOLES, KicadHoles::All, KicadCopper::Mesh);
    let points = pad_barrel_points(&all);
    // The pin at x = 10 (drill 1) and the mounting hole at x = 22 (drill 3.2), both on y = −5,
    // and the board's half of the castellated pin's at x = 27 on the edge.
    let ((x0, x1), (y0, y1)) = (span(&points, 0), span(&points, 1));
    assert!((x0 - 9.5).abs() < 5e-3 && (x1 - 27.5).abs() < 1e-6, "X {x0} to {x1}");
    // A circle is drawn as chords from its point on +X, so its other sides may fall just short.
    assert!((y0 + 10.0).abs() < 1e-6 && (y1 + 3.4).abs() < 5e-3, "Y {y0} to {y1}");
    // Nothing about the unplated peg at x = 15, drill 1.5.
    assert!(!points.iter().any(|p| (p[0] - 15.0).abs() < 1.0), "the unplated hole has no barrel");
    let ring = |r: f64| std::f64::consts::PI * (r * r - (r - 0.025) * (r - 0.025)) * 1.6;
    let (volume, want) = (layer_area(&all, "Copper pad barrels", 1.0), ring(0.5) + ring(1.6) + ring(0.5) / 2.0);
    assert!((volume - want).abs() < want * 0.01, "{volume} vs {want}");
    // Only the holes that are drilled: with the mounting holes alone the pin is whole copper, and
    // with no holes only the castellated half-hole, always cut since it shapes the board, is lined.
    let mounting = import_copper(HOLES, KicadHoles::Mounting, KicadCopper::Mesh);
    let (x0, x1) = span(&pad_barrel_points(&mounting), 0);
    assert!((x0 - 20.4).abs() < 5e-3 && (x1 - 27.5).abs() < 1e-6, "X {x0} to {x1}");
    let none = pad_barrel_points(&import_copper(HOLES, KicadHoles::None, KicadCopper::Mesh));
    let (x0, x1) = span(&none, 0);
    assert!((x0 - 26.5).abs() < 5e-3 && (x1 - 27.5).abs() < 1e-6, "X {x0} to {x1}");
}

/// A castellated pad's copper stops at the board's edge, as the router that cuts the half-hole
/// cuts it, on both faces and with modelled copper or the overlay; a pad inside the board keeps
/// all of its copper.
#[test]
fn a_castellated_pads_copper_stops_at_the_boards_edge() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (footprint "Connector:Castellated" (layer "F.Cu") (at 5 10)
        (pad "1" thru_hole oval (at 0 0) (size 2 3) (drill 1.2) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Pin" (layer "F.Cu") (at 20 5)
        (pad "1" thru_hole oval (at 0 0) (size 2 3) (drill 1.2) (layers "*.Cu" "*.Mask"))))"#;
    for copper in [KicadCopper::Mesh, KicadCopper::Overlay] {
        let imported = import_copper(source, KicadHoles::All, copper);
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
        for name in ["Copper F.Cu pads", "Copper B.Cu pads"] {
            let points: Vec<[f64; 3]> = meshes
                .iter()
                .filter(|mesh| mesh.name == name || mesh.name.starts_with(&format!("{name} (")))
                .flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter().copied())
                .collect();
            // The edge pad at (5, 10): the board is SolidCraft's y > −10, and its copper reaches
            // from the edge up to the pad's end at y = −8.5, around the half-hole.
            let edge: Vec<[f64; 3]> = points.iter().copied().filter(|p| (p[0] - 5.0).abs() < 2.0).collect();
            let (y0, y1) = span(&edge, 1);
            assert!((y0 + 10.0).abs() < 1e-6 && (y1 + 8.5).abs() < 1e-3, "{copper:?} {name}: Y {y0} to {y1}");
            let (x0, x1) = span(&edge, 0);
            assert!((x0 - 4.0).abs() < 1e-3 && (x1 - 6.0).abs() < 1e-3, "{copper:?} {name}: X {x0} to {x1}");
            // The pin inside the board keeps its whole pad, 3 mm tall.
            let (y0, y1) = span(&points.iter().copied().filter(|p| (p[0] - 20.0).abs() < 2.0).collect::<Vec<_>>(), 1);
            assert!((y1 - y0 - 3.0).abs() < 1e-3, "{copper:?} {name}: pin Y {y0} to {y1}");
        }
    }
}

/// A castellated pad's hole, cut in half by the board's edge, has the half of its barrel on the
/// board: the tube lining the notch, from the front face to the back one, and nothing past the
/// edge.
#[test]
fn a_castellated_hole_has_the_boards_half_of_its_barrel() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (footprint "Connector:Castellated" (layer "F.Cu") (at 5 10)
        (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Slot" (layer "F.Cu") (at 25 0)
        (pad "1" thru_hole oval (at 0 0) (size 1.6 3) (drill oval 1 2.4) (layers "*.Cu" "*.Mask"))))"#;
    let imported = import_copper(source, KicadHoles::All, KicadCopper::Mesh);
    let points = pad_barrel_points(&imported);
    let near = |x: f64, y: f64| -> Vec<[f64; 3]> { points.iter().copied().filter(|p| (p[0] - x).abs() < 1.5 && (p[1] - y).abs() < 1.5).collect() };
    // The edge pin at (5, 10): the board is KiCad's y < 10, SolidCraft's y > −10.
    let edge = near(5.0, -10.0);
    assert!(!edge.is_empty(), "the castellated hole has a barrel");
    let ((y0, y1), (z0, z1)) = (span(&edge, 1), span(&edge, 2));
    assert!((y0 + 10.0).abs() < 1e-6 && (y1 + 9.5).abs() < 5e-3, "Y {y0} to {y1}");
    assert!(z0.abs() < 1e-9 && (z1 - 1.6).abs() < 1e-9, "Z {z0} to {z1}");
    // The slot at (25, 0), its long side across the top edge: the board's half, down to y = −1.2.
    let slot = near(25.0, 0.0);
    let (y0, y1) = span(&slot, 1);
    assert!((y0 + 1.2).abs() < 5e-3 && y1.abs() < 1e-6, "slot Y {y0} to {y1}");
    // Half a ring each, 1.6 mm tall.
    let ring = |r: f64| std::f64::consts::PI * (r * r - (r - 0.025) * (r - 0.025)) * 1.6;
    let slot_ring = |w: f64, h: f64| {
        let t = 0.025;
        let stadium = |w: f64, h: f64| std::f64::consts::PI * w * w / 4.0 + w * (h - w);
        (stadium(w, h) - stadium(w - 2.0 * t, h - 2.0 * t)) * 1.6
    };
    let (volume, want) = (layer_area(&imported, "Copper pad barrels", 1.0), ring(0.5) / 2.0 + slot_ring(1.0, 2.4) / 2.0);
    assert!((volume - want).abs() < want * 0.01, "{volume} vs {want}");
    assert!(!imported.feature.warnings.iter().any(|w| w.contains("barrel")), "{:?}", imported.feature.warnings);
}

/// A hole across the edge of a cutout keeps the part of its barrel outside the cutout.
#[test]
fn a_barrel_across_a_cutouts_edge_keeps_the_boards_side() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
    let board = regions_from_loops(vec![rect(0.0, -10.0, 30.0, 0.0), rect(12.0, -7.0, 18.0, -3.0)], None);
    let drill = KicadDrill { center: [11.8, -5.0], size: [1.0, 1.0], angle: 0.0, plated: true };
    let regions = BoardCutter::from_regions(board, std::slice::from_ref(&drill)).barrel(&drill, true).unwrap();
    let xs: Vec<f64> = regions.iter().flat_map(|region| region.outer.polyline(1e-3).iter().map(|p| p.x).collect::<Vec<_>>()).collect();
    let (x0, x1) = xs.iter().fold((f64::MAX, f64::MIN), |(low, high), x| (low.min(*x), high.max(*x)));
    assert!((x0 - 11.3).abs() < 5e-3 && (x1 - 12.0).abs() < 1e-6, "X {x0} to {x1}");
    // A disc of radius r cut 0.2 past its centre keeps r²(π − acos(0.2/r)) + 0.2·√(r² − 0.2²).
    let area: f64 = regions.iter().map(|region| region.outer.signed_area().abs()).sum();
    let kept = |r: f64| r * r * (std::f64::consts::PI - (0.2 / r).det_acos()) + 0.2 * (r * r - 0.04).sqrt();
    let want = kept(0.5) - kept(0.475);
    assert!((area - want).abs() < want * 0.01, "{area} vs {want}");
}

/// The board leaves a drill centred off it, or in a cutout, uncut: a barrel there would stand in the
/// solid board, or in the air.
#[test]
fn a_hole_the_board_does_not_cut_has_no_barrel() {
    for (what, x, y) in [("just past the edge", 5.0, 10.1), ("off the board", 5.0, 14.0), ("inside the cutout", 15.0, 5.0)] {
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
              (gr_rect (start 12 3) (end 18 7) (layer "Edge.Cuts"))
              (footprint "Connector:Pin" (layer "F.Cu") (at {x} {y})
                (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask"))))"#
        );
        let imported = import_copper(&source, KicadHoles::All, KicadCopper::Mesh);
        assert!(pad_barrel_points(&imported).is_empty(), "{what}");
    }
}

/// Holes that run into each other are one opening: no barrel crosses it. A narrow drill inside a
/// wider one has none, and two overlapping drills keep only the walls of the hole they make.
#[test]
fn no_barrel_stands_in_another_hole() {
    let board = |x: f64, drill: f64| {
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
              (footprint "Connector:Pin" (layer "F.Cu") (at 10 5)
                (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))
                (pad "2" thru_hole circle (at {x} 0) (size 2 2) (drill {drill}) (layers "*.Cu" "*.Mask"))))"#
        );
        let options = KicadOptions {
            holes: KicadHoles::All,
            copper: KicadCopper::Mesh,
            components: false,
            silkscreen: false,
            representation: KicadRepresentation::Mesh,
            ..Default::default()
        };
        read_kicad(source.as_bytes(), "holes.kicad_pcb", &options, &mut |_: &str| Err("not used".to_string())).unwrap()
    };
    let ring = std::f64::consts::PI * (0.5 * 0.5 - 0.475 * 0.475) * 1.6;
    let stacked = layer_area(&board(0.0, 0.6), "Copper pad barrels", 1.0);
    assert!((stacked - ring).abs() < ring * 0.01, "{stacked} vs {ring}");
    // Two 1 mm drills 0.6 mm apart: nothing nearer either centre than the plating's opening.
    let points = pad_barrel_points(&board(0.6, 1.0));
    assert!(!points.is_empty());
    for x in [10.0, 10.6] {
        let near = points.iter().map(|p| (p[0] - x).det_hypot(p[1] + 5.0)).fold(f64::MAX, f64::min);
        assert!(near > 0.475 - 1e-3, "{near} from the drill at {x}");
    }
}

/// A round pad centred on the board's edge has corners of its outline exactly on that edge, and a
/// large one may cover drills that overlap: its copper is there, cut to the board, all the same.
#[test]
fn a_round_pad_on_the_edge_keeps_its_half() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (footprint "Connector:Castellated" (layer "F.Cu") (at 5 10)
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Castellated" (layer "F.Cu") (at 20 10)
        (pad "1" thru_hole circle (at 0 0) (size 8 8) (drill 1) (layers "*.Cu" "*.Mask"))
        (pad "2" np_thru_hole circle (at 0 -2) (size 1 1) (drill 1))
        (pad "3" np_thru_hole circle (at 0.5 -2) (size 1 1) (drill 1))))"#;
    // Half of π(1² − 0.5²), and half of π(4² − 0.5²) less two 0.5 mm radius discs 0.5 mm apart,
    // whose overlap is 2r²·acos(d/2r) − d/2·√(4r² − d²).
    let overlap = 0.5 * 0.5_f64.det_acos() - 0.25 * 0.75_f64.sqrt();
    let pi = std::f64::consts::PI;
    let want = pi * 0.75 / 2.0 + pi * (16.0 - 0.25) / 2.0 - (2.0 * pi * 0.25 - overlap);
    let flat = |mesh: &solidcraft_doc::MeshData| -> f64 {
        let points = mesh.positions.as_chunks::<3>().0;
        mesh.triangles
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| points[i as usize]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0
            })
            .sum()
    };
    let overlay = import_copper(source, KicadHoles::All, KicadCopper::Overlay);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &overlay.feature.kind else { panic!("expected a mesh import") };
    for name in ["Copper F.Cu pads", "Copper B.Cu pads"] {
        let area: f64 = meshes.iter().filter(|mesh| mesh.name.starts_with(name)).map(flat).sum();
        assert!((area - want).abs() < want * 0.01, "{name}: {area} vs {want}");
    }
}

/// The pads' barrels are built after all the other copper, so a board that reaches the limit on
/// copper items loses barrels, with the warning, and none of the copper on its layers.
#[test]
fn pad_barrels_never_take_the_place_of_layer_copper() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (footprint "Connector:Pins" (layer "F.Cu") (at 5 5)
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))
        (pad "2" thru_hole circle (at 10 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))))"#;
    let board = parse_kicad_board_with(source.as_bytes(), "limit.kicad_pcb", KicadOptions { holes: KicadHoles::All, ..Default::default() }).unwrap();
    let build = |limit: usize| {
        let mut warnings = Vec::new();
        let plates = copper_meshes(&board, 1.6, KicadCopper::Mesh, true, limit, &mut warnings);
        let points = |name: &str| -> usize {
            plates.iter().filter(|(_, n, _)| n == name).flat_map(|(plate, _, _)| &plate.pieces).map(|piece| piece.regions.len()).sum()
        };
        let skipped = warnings.iter().any(|w| w == "additional copper items were skipped");
        ([points("Copper F.Cu pads"), points("Copper B.Cu pads"), points("Copper pad barrels")], skipped)
    };
    // Two pads on two faces are four items; their two barrels are the last two.
    assert_eq!(build(6), ([2, 2, 2], false));
    assert_eq!(build(5), ([2, 2, 1], true));
    assert_eq!(build(4), ([2, 2, 0], true));
}

/// A hole just inside the tip of a wedge crosses both of its edges between the corners of a coarse
/// drawing of it, all of which are on the board: its barrel is cut along the edges all the same.
#[test]
fn a_barrel_stays_on_the_board_where_only_its_arc_crosses_the_edge() {
    let wedge = [Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, -20.0), Vec2::new(20.0, 20.0)])];
    // The edges are y = ±x: 0.7/√2 = 0.495 from the centre, inside the drill's radius of 0.5.
    let drill = KicadDrill { center: [0.7, 0.0], size: [1.0, 1.0], angle: 0.0, plated: true };
    let regions = BoardCutter::from_regions(regions_from_loops(wedge.to_vec(), None), std::slice::from_ref(&drill)).barrel(&drill, true).unwrap();
    let points: Vec<Vec2> = regions.iter().flat_map(|region| region.outer.polyline(1e-3).iter().copied().collect::<Vec<_>>()).collect();
    assert!(!points.is_empty(), "the hole has a barrel");
    for p in &points {
        assert!(p.y.abs() <= p.x + 1e-6, "({}, {}) is off the board", p.x, p.y);
    }
    // It is still the tube round the opening, which the edges do not reach.
    assert!(matches!(regions.as_slice(), [region] if region.holes.len() == 1), "{} regions", regions.len());
}

/// A board that had to be built without its drilled holes is solid where they were: no barrel,
/// a pad's or a via's, stands in it. Where the holes were cut the barrels line them.
#[test]
fn a_board_that_lost_its_holes_has_no_barrels() {
    for (representation, wide) in
        [(KicadRepresentation::Brep, true), (KicadRepresentation::Brep, false), (KicadRepresentation::Mesh, true), (KicadRepresentation::Mesh, false)]
    {
        // A hole wider than the board leaves nothing of it.
        let wide_hole = if wide { r#"(pad "" np_thru_hole circle (at 10 0) (size 40 40) (drill 40) (layers "*.Mask"))"# } else { "" };
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
              (via (at 25 5) (size 1) (drill 0.5) (layers "F.Cu" "B.Cu"))
              (footprint "Connector:Pin" (layer "F.Cu") (at 5 5)
                (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask")) {wide_hole}))"#
        );
        let options = KicadOptions {
            holes: KicadHoles::All,
            copper: KicadCopper::Mesh,
            components: false,
            silkscreen: false,
            representation,
            ..Default::default()
        };
        let imported = read_kicad(source.as_bytes(), "lost.kicad_pcb", &options, &mut |_: &str| Err("not used".to_string())).unwrap();
        let lost = imported.feature.warnings.iter().any(|w| w.contains("drilled holes could not be cut"));
        assert_eq!(lost, wide, "{representation:?}: {:?}", imported.feature.warnings);
        assert_eq!(pad_barrel_points(&imported).is_empty(), lost, "{representation:?} pads: {:?}", imported.feature.warnings);
        assert_eq!(layer_area(&imported, "Copper vias", 1.0) == 0.0, lost, "{representation:?} vias");
    }
}

#[test]
fn overlay_copper_has_no_pad_barrels() {
    assert!(!pad_barrel_points(&import_copper(HOLES, KicadHoles::All, KicadCopper::Mesh)).is_empty(), "modelled copper has them");
    let overlay = import_copper(HOLES, KicadHoles::All, KicadCopper::Overlay);
    assert!(pad_barrel_points(&overlay).is_empty(), "an overlay has no barrel");
}

/// A drill no wider than two walls (0.05 mm) would be solid copper: it has no barrel, and neither
/// has one whose numbers cannot be read. Nothing panics.
#[test]
fn a_drill_too_small_for_its_plating_has_no_barrel() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (footprint "Connector:Pin" (layer "F.Cu") (at 5 5)
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Hair" (layer "F.Cu") (at 15 5)
        (pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.05) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Sliver" (layer "F.Cu") (at 25 5)
        (pad "1" thru_hole oval (at 0 0) (size 3 1) (drill oval 2 0.04) (layers "*.Cu" "*.Mask"))))"#;
    let imported = import_copper(source, KicadHoles::All, KicadCopper::Mesh);
    // Only the 1 mm pin at x = 5.
    let (x0, x1) = span(&pad_barrel_points(&imported), 0);
    assert!((x0 - 4.5).abs() < 5e-3 && (x1 - 5.5).abs() < 1e-6, "X {x0} to {x1}");
    let drill = |size: [f64; 2]| KicadDrill { center: [0.0, 0.0], size, angle: 0.0, plated: true };
    let square = Loop2::polygon(&[Vec2::new(-9.0, -9.0), Vec2::new(9.0, -9.0), Vec2::new(9.0, 9.0), Vec2::new(-9.0, 9.0)]);
    let barrel = |drill: &KicadDrill| {
        BoardCutter::from_regions(vec![Region2 { outer: square.clone(), holes: Vec::new() }], std::slice::from_ref(drill))
            .barrel(drill, false)
            .unwrap()
    };
    let is_tube = |drill: &KicadDrill| matches!(barrel(drill).as_slice(), [region] if region.holes.len() == 1);
    assert!(is_tube(&drill([1.0, 1.0])) && is_tube(&drill([2.0, 0.8])));
    for size in [[0.05, 0.05], [0.04, 2.0], [2.0, 0.05], [0.0, 0.0], [0.0, 1.0], [f64::NAN, 1.0], [1.0, f64::INFINITY], [1e300, 1e300]] {
        assert!(barrel(&drill(size)).is_empty(), "{size:?}");
    }
    // Negative sizes read as their magnitude, as the hole cut through the board does.
    assert!(is_tube(&drill([-1.0, -1.0])));
    assert!(barrel(&KicadDrill { center: [f64::NAN, 0.0], ..drill([1.0, 1.0]) }).is_empty());
    assert!(barrel(&KicadDrill { angle: f64::NAN, ..drill([2.0, 0.8]) }).is_empty());
}

/// The copper of one layer as area, over every piece of it: copper that touches itself at a single
/// point has to be more than one body to stay manifold.
fn layer_area(imported: &KicadImport, layer: &str, thickness: f64) -> f64 {
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    let piece = format!("{layer} (");
    meshes
        .iter()
        .filter(|mesh| mesh.name == layer || mesh.name.starts_with(&piece))
        .map(|mesh| {
            let positions: Vec<Vec3> = mesh.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
            let triangles: Vec<[u32; 3]> = mesh.triangles.as_chunks::<3>().0.to_vec();
            let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
            solidcraft_kernel::measure(&body).unwrap().volume / thickness
        })
        .sum()
}

/// A closed line so wide that it covers what it goes round is filled, not lost and not left with a
/// hole. One that only covers its small sides keeps its opening. Corners are mitered.
#[test]
fn a_closed_line_wider_than_its_inside_is_filled() {
    let polygon = |points: &[(f64, f64)], width: f64| {
        let list: String = points.iter().map(|(x, y)| format!("(xy {} {})", x + 10.0, y + 10.0)).collect();
        format!("gr_poly (pts {list}) (stroke (width {width}) (type solid)) (fill none)")
    };
    let ell = [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0)];
    let mut turned = ell;
    turned.reverse();
    let chamfered = [(0.2, 0.0), (9.8, 0.0), (10.0, 0.2), (10.0, 9.8), (9.8, 10.0), (0.2, 10.0), (0.0, 9.8), (0.0, 0.2)];
    // The outer edge is 12 square less its four corners, and the opening 8 square.
    let corner = 2.2 - 2f64.sqrt();
    for layer in ["F.SilkS", "F.Cu"] {
        for (item, expected, within) in [
            ("gr_rect (start 5 5) (end 6 6) (stroke (width 1) (type solid)) (fill none)".to_string(), 4.0, 1e-6),
            ("gr_rect (start 5 5) (end 6 6) (stroke (width 2) (type solid)) (fill none)".to_string(), 9.0, 1e-6),
            ("gr_rect (start 5 5) (end 9 6) (stroke (width 1.5) (type solid)) (fill none)".to_string(), 5.5 * 2.5, 1e-6),
            ("gr_circle (center 5 5) (end 5.1 5) (stroke (width 0.3) (type solid)) (fill none)".to_string(), 0.0625 * std::f64::consts::PI, 0.01),
            // An L 1 wide: a square 3.2 wide without the 1 square its notch leaves.
            (polygon(&ell, 1.2), 3.2 * 3.2 - 1.0, 1e-6),
            (polygon(&turned, 1.2), 3.2 * 3.2 - 1.0, 1e-6),
            (polygon(&chamfered, 2.0), 144.0 - 2.0 * corner * corner - 64.0, 1e-6),
        ] {
            let found = drawing_area(layer, &item);
            assert!((found - expected).abs() < within, "{layer} {item}: {found}, not {expected}");
        }
    }
}

/// A line wider than the bends of the curvy shape it goes round comes in whole, and leaves the rest
/// of its layer whole: two tracks that touch are still one piece.
#[test]
fn a_wide_line_round_a_curvy_shape_leaves_its_layer_in_one_piece() {
    let curve: Vec<[f64; 2]> = (0..2000)
        .map(|i| {
            let t = std::f64::consts::TAU * f64::from(i) / 2000.0;
            let r = 8.0 + 3.0 * (5.0 * t).det_cos();
            [20.0 + r * t.det_cos(), 20.0 + r * t.det_sin()]
        })
        .collect();
    let list: String = curve.iter().map(|[x, y]| format!("(xy {x:.5} {y:.5})")).collect();
    let line = format!("gr_poly (pts {list}) (stroke (width 4) (type solid)) (fill none)");
    // Its area, counted in 0.1 mm squares: those with their middle within 2 mm of the curve (every
    // tenth of its points is within 0.01 mm of it).
    let middle = |i: i32| 5.05 + 0.1 * f64::from(i);
    let near = |x: f64, y: f64| {
        let sides = curve.iter().step_by(10).zip(curve.iter().step_by(10).cycle().skip(1));
        sides.into_iter().any(|(a, b)| {
            let (dx, dy, px, py) = (b[0] - a[0], b[1] - a[1], x - a[0], y - a[1]);
            let t = ((px * dx + py * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (px - t * dx).det_hypot(py - t * dy) < 2.0
        })
    };
    let squares = (0..300).flat_map(|i| (0..300).map(move |j| (i, j))).filter(|&(i, j)| near(middle(i), middle(j))).count();
    let counted = squares as f64 * 0.01;
    for (layer, tracks) in [
        ("F.Cu", ["segment (start 2 2) (end 10 2) (width 1)", "segment (start 10 2) (end 10 4) (width 0.5)"]),
        ("F.SilkS", ["gr_line (start 2 2) (end 10 2) (width 1)", "gr_line (start 10 2) (end 10 4) (width 0.5)"]),
    ] {
        let (bodies, alone) = drawing_bodies(layer, &tracks);
        assert_eq!(bodies, 1, "{layer}");
        let (bodies, area) = drawing_bodies(layer, &[tracks[0], &line, tracks[1]]);
        assert_eq!(bodies, 1, "{layer}");
        assert!((area - alone - counted).abs() < 0.005 * counted, "{layer}: {area}, not {alone} and {counted}");
    }
}

#[test]
fn traces_stop_at_drilled_holes() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 2 5) (end 18 5) (width 0.4) (layer "F.Cu") (net 1))
      (footprint "test:TH" (layer "F.Cu") (at 10 5)
        (pad "1" thru_hole circle (at 0 0) (size 3 3) (drill 1.2) (layers "F.Cu" "B.Cu"))))"#;
    // Only the trace's copper: the pad's own ring is not built.
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "trace.kicad_pcb", &options, &mut load).unwrap();
    let area = layer_area(&imported, "Copper F.Cu", 0.035);
    // The trace stops at the pad, and the two touch only where the cut meets the pad's round edge,
    // so they are separate surfaces; together they are the trace on either side of it plus the pad.
    assert!(area > 10.5 && area < 11.5, "trace and pad copper area: {area}");
}

#[test]
fn closed_silk_shapes_are_drawn_all_the_way_round() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (gr_rect (start 5 5) (end 15 10) (layer "F.SilkS") (width 0.2) (fill none)))"#;
    let options = KicadOptions { copper: KicadCopper::None, components: false, silkscreen: true, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "silk.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let silk = meshes.iter().find(|m| m.name == "Silkscreen F.SilkS").expect("front silk");
    let positions: Vec<Vec3> = silk.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let triangles: Vec<[u32; 3]> = silk.triangles.as_chunks::<3>().0.to_vec();
    let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
    let volume = solidcraft_kernel::measure(&body).unwrap().volume;
    // A 10 × 5 mm rectangle: perimeter 30 mm × 0.2 mm wide × 0.01 mm thick, every side drawn.
    assert!((volume - 0.06).abs() < 1e-6, "{volume}");
}

/// The area one drawing on a layer comes in with.
fn drawing_area(layer: &str, item: &str) -> f64 {
    drawing_bodies(layer, &[item]).1
}

/// How many bodies some drawings on a layer come in as, and their area.
fn drawing_bodies(layer: &str, items: &[&str]) -> (usize, f64) {
    let items: String = items.iter().map(|item| format!(r#"({item} (layer "{layer}"))"#)).collect();
    let source = format!(r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end 40 40) (layer "Edge.Cuts")) {items})"#);
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: true, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "drawing.kicad_pcb", &options, &mut load).unwrap();
    let (mesh, thickness) = if layer == "F.Cu" { ("Copper F.Cu", 0.035) } else { ("Silkscreen F.SilkS", 0.01) };
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    (meshes.iter().filter(|body| body.name.starts_with(mesh)).count(), layer_area(&imported, mesh, thickness))
}

/// KiCad 7 and later write a drawing's width inside `stroke`, and before KiCad 9 a filled shape is
/// `(fill solid)`: silkscreen and copper take both, as they take the older and newer forms.
#[test]
fn silk_and_copper_drawings_keep_the_width_and_fill_every_kicad_version_writes() {
    for layer in ["F.SilkS", "F.Cu"] {
        // A 10 x 5 rectangle's outline: its sides are 30 long, round or square at the corners.
        for (stroke, width) in [("(stroke (width 0.5) (type solid)) (fill none)", 0.5), ("(width 0.5) (fill none)", 0.5), ("(fill none)", 0.15)] {
            let found = drawing_area(layer, &format!("gr_rect (start 5 5) (end 15 10) {stroke}"));
            assert!((found - 30.0 * width).abs() < 0.5 * width * width, "{layer} {stroke}: {found}");
        }
        for fill in ["solid", "yes"] {
            let found =
                drawing_area(layer, &format!("gr_poly (pts (xy 5 5) (xy 15 5) (xy 15 10) (xy 5 10)) (stroke (width 0) (type solid)) (fill {fill})"));
            assert!((found - 50.0).abs() < 1e-3, "{layer} {fill}: {found}");
        }
    }
}

#[test]
fn via_copper_is_a_ring_around_its_drill() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (via (at 10 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1)))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "via.kicad_pcb", &options, &mut load).unwrap();
    let expected = std::f64::consts::PI * (0.6 * 0.6 - 0.3 * 0.3);
    for layer in ["Copper F.Cu", "Copper B.Cu"] {
        // Copper where the copper is: a 1.2 mm ring around a 0.6 mm drill.
        let area = copper_area(&imported, layer, 0.035);
        assert!((area - expected).abs() < 0.01, "{layer}: {area} vs {expected}");
    }
}

#[test]
fn through_hole_pad_copper_has_the_drill_through_it() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "test:TH" (layer "F.Cu") (at 10 5)
        (property "Reference" "J1")
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "F.Cu" "B.Cu"))))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "pad.kicad_pcb", &options, &mut load).unwrap();
    let expected = std::f64::consts::PI * (1.0 - 0.25);
    for layer in ["Copper F.Cu", "Copper B.Cu"] {
        // A 2 mm pad with its 1 mm drill open.
        let area = copper_area(&imported, layer, 0.035);
        assert!((area - expected).abs() < 0.05, "{layer}: {area} vs {expected}");
    }
}

/// `(drill … (offset dx dy))` moves a pad's copper off its hole, in the pad's own frame: the hole
/// stays at the pad's position (checked with kicad-cli 10: its drill file and copper plot). Library
/// footprints use it for hand-soldering pads and module castellations (Adafruit Feather, Raspberry
/// Pi Pico, TO-92 HandSolder); an SMD pad writes it without a drill size.
#[test]
fn a_pad_offset_moves_the_copper_off_its_hole() {
    let front_copper = |at: &str, pad: &str| {
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
              (gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts"))
              (footprint "test:Offset" (layer "F.Cu") (at {at})
                (property "Reference" "J1")
                {pad}))"#
        );
        // The pad holes come in: by default only mounting holes are drilled.
        let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, holes: KicadHoles::Pads, ..Default::default() };
        let mut load = |_: &str| Err("not used".to_string());
        let imported = read_kicad(source.as_bytes(), "offset.kicad_pcb", &options, &mut load).unwrap();
        let board = parse_kicad_board(source.as_bytes(), "offset.kicad_pcb").unwrap();
        let drills: Vec<[f64; 2]> = board.drills.iter().map(|d| d.center).collect();
        let area = copper_area(&imported, "Copper F.Cu", 0.035);
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
        let mesh = meshes.iter().find(|m| m.name == "Copper F.Cu").expect("front copper");
        let points = mesh.positions.as_chunks::<3>().0;
        let low = |i: usize| points.iter().map(|p| p[i]).fold(f64::MAX, f64::min);
        let high = |i: usize| points.iter().map(|p| p[i]).fold(f64::MIN, f64::max);
        ([low(0), high(0), low(1), high(1)], area, drills)
    };
    let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);

    // A 3 × 2 pad drilled 1 mm, its copper 0.5 mm to the right of the hole: copper from X 9 to 12
    // (KiCad's Y 9 to 11, -11 to -9 here), the hole still at the footprint's origin and inside it.
    let (extent, area, drills) = front_copper("10 10", r#"(pad "1" thru_hole rect (at 0 0) (size 3 2) (drill 1 (offset 0.5 0)) (layers "*.Cu"))"#);
    assert!(near(extent, [9.0, 12.0, -11.0, -9.0]), "{extent:?}");
    assert_eq!(drills, [[10.0, -10.0]], "the hole stays at the pad's position");
    let expected = 6.0 - std::f64::consts::PI * 0.25;
    assert!((area - expected).abs() < 0.05, "the hole opens the shifted copper: {area} vs {expected}");

    // A pad turned a quarter turn turns its offset too: (3, 0) puts the copper 3 mm up the board
    // (KiCad's Y 6 to 8 for a pad at Y 10).
    let (extent, _, drills) = front_copper("10 10", r#"(pad "1" thru_hole rect (at 10 0 90) (size 2 2) (drill 1 (offset 3 0)) (layers "*.Cu"))"#);
    assert!(near(extent, [19.0, 21.0, -8.0, -6.0]), "{extent:?}");
    assert_eq!(drills, [[20.0, -10.0]]);

    // An SMD pad has an offset and no drill: the copper moves and no hole comes in.
    let (extent, _, drills) = front_copper("10 10", r#"(pad "1" smd rect (at 0 5) (size 1 1) (drill (offset 3 0)) (layers "F.Cu"))"#);
    assert!(near(extent, [12.5, 13.5, -15.5, -14.5]), "{extent:?}");
    assert!(drills.is_empty(), "{drills:?}");

    // On a turned footprint the file writes the pad's angle on the board (90° here), and the offset
    // turns with the pad: KiCad draws this copper from X 19 to 21 and Y 6 to 8, hole at (20, 10).
    let (extent, _, drills) = front_copper("20 10 90", r#"(pad "1" thru_hole rect (at 0 0 90) (size 2 2) (drill 1 (offset 3 0)) (layers "*.Cu"))"#);
    assert!(near(extent, [19.0, 21.0, -8.0, -6.0]), "{extent:?}");
    assert_eq!(drills, [[20.0, -10.0]]);
}

#[test]
fn a_stroke_is_one_outline_with_mitered_corners() {
    let region = stroke_region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], 2.0, false, None).expect("a stroke outline");
    assert!(region.holes.is_empty());
    let outline: Vec<[f64; 2]> = region.outer.polyline(1e-3).to_vec().into_iter().map(|p| [p.x, p.y]).collect();
    let has = |x: f64, y: f64| outline.iter().any(|p| (p[0] - x).abs() < 1e-9 && (p[1] - y).abs() < 1e-9);
    // The corner reaches its full width on both sides: no notch between the two legs.
    assert!(has(11.0, -1.0), "{outline:?}");
    assert!(has(9.0, 1.0), "{outline:?}");
    assert!(has(0.0, 1.0) && has(0.0, -1.0), "{outline:?}");
    // One closed contour, not two rectangles.
    assert_eq!(outline.len(), 6, "{outline:?}");

    // A trace that comes back to its start is a ring, mitred at the seam as well.
    let ring = stroke_region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], 2.0, true, None).expect("a ring outline");
    assert_eq!(ring.holes.len(), 1, "the inside of the ring is a hole");
    let outer: Vec<[f64; 2]> = ring.outer.polyline(1e-3).to_vec().into_iter().map(|p| [p.x, p.y]).collect();
    let inner: Vec<[f64; 2]> = ring.holes[0].polyline(1e-3).to_vec().into_iter().map(|p| [p.x, p.y]).collect();
    let has = |pts: &[[f64; 2]], x: f64, y: f64| pts.iter().any(|p| (p[0] - x).abs() < 1e-9 && (p[1] - y).abs() < 1e-9);
    assert!(has(&outer, 11.0, 11.0) && has(&outer, -1.0, -1.0), "{outer:?}");
    assert!(has(&inner, 9.0, 9.0) && has(&inner, 1.0, 1.0), "{inner:?}");
    assert_eq!((outer.len(), inner.len()), (4, 4), "{outer:?} {inner:?}");
}

/// A track has round ends and round outside corners, as KiCad draws it: every point within half its
/// width of its centre line, and no further (#26652).
#[test]
fn a_track_is_round_at_its_ends_and_corners() {
    let path = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
    let region = stroke_region(&path, 2.0, false, Some([true, true])).expect("a track outline");
    assert!(region.holes.is_empty());
    let outline: Vec<[f64; 2]> = region.outer.polyline(1e-3).to_vec().into_iter().map(|p| [p.x, p.y]).collect();
    let has = |x: f64, y: f64| outline.iter().any(|p| (p[0] - x).abs() < 1e-9 && (p[1] - y).abs() < 1e-9);
    // Half a circle beyond each end, and the inside of the corner where the legs' edges cross.
    assert!(has(-1.0, 0.0) && has(10.0, 11.0), "{outline:?}");
    assert!(has(9.0, 1.0), "{outline:?}");
    // No point is further than half the width from the centre line: the outside corner is round,
    // not a miter's point at (11, -1).
    let off = |p: [f64; 2]| {
        let along = |a: [f64; 2], b: [f64; 2]| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (p[0] - a[0] - t * dx).det_hypot(p[1] - a[1] - t * dy)
        };
        along(path[0], path[1]).min(along(path[1], path[2]))
    };
    assert!(outline.iter().all(|&p| (off(p) - 1.0).abs() < 1e-9), "{outline:?}");
    // Two 2 x 10 stadiums meeting at a right angle: 2 (20 + pi) less their overlap 1 + 3 pi / 4.
    let area = region.outer.signed_area().abs();
    let expected = 39.0 + 1.25 * std::f64::consts::PI;
    assert!((area - expected).abs() < 1e-3, "{area} against {expected}");
    // Turning the other way, and a single leg: the same round ends.
    let left = stroke_region(&[[0.0, 0.0], [10.0, 0.0], [10.0, -10.0]], 2.0, false, Some([true, true])).expect("a track outline");
    assert!((left.outer.signed_area().abs() - expected).abs() < 1e-3);
    let leg = stroke_region(&[[0.0, 0.0], [30.0, 0.0]], 1.0, false, Some([true, true])).expect("a track outline");
    let area = leg.outer.signed_area().abs();
    assert!((area - (30.0 + 0.25 * std::f64::consts::PI)).abs() < 1e-3, "{area}");
}

#[test]
fn track_legs_that_continue_each_other_are_one_trace() {
    let track = |a: [f64; 2], b: [f64; 2], width: f64, layer: &str| KicadStroke {
        circular: None,
        outline: None,
        layer: layer.to_string(),
        points: vec![a, b],
        closed: false,
        filled: true,
        width,
    };
    let traces = track_polylines(&[
        track([0.0, 0.0], [10.0, 0.0], 0.25, "F.Cu"),
        track([10.0, 0.0], [10.0, 10.0], 0.25, "F.Cu"),
        track([10.0, 10.0], [20.0, 10.0], 0.25, "F.Cu"),
    ]);
    assert_eq!(traces.len(), 1, "{traces:?}");
    let (layer, width, points) = &traces[0];
    assert_eq!(*layer, CopperLayer::Front);
    assert!((*width - 0.25).abs() < 1e-12);
    // Board frame: KiCad's Y is negated, and the legs are one 4-point polyline.
    assert_eq!(points, &[[0.0, 0.0], [10.0, 0.0], [10.0, -10.0], [20.0, -10.0]]);

    // A leg of another width is a trace of its own; the two same-width legs through the junction
    // still continue each other (they are one net), so there are two traces, not three.
    let separate = track_polylines(&[
        track([0.0, 0.0], [10.0, 0.0], 0.25, "F.Cu"),
        track([10.0, 0.0], [20.0, 0.0], 0.5, "F.Cu"),
        track([10.0, 0.0], [10.0, 10.0], 0.25, "F.Cu"),
    ]);
    assert_eq!(separate.len(), 2, "{separate:?}");
    assert!(separate.iter().any(|(_, width, points)| (*width - 0.5).abs() < 1e-12 && points.len() == 2), "{separate:?}");
    assert!(separate.iter().any(|(_, width, points)| (*width - 0.25).abs() < 1e-12 && points.len() == 3), "{separate:?}");
}

/// KiCad 9 writes a zone spanning both sides as `(layers "F.Cu" "B.Cu")`, one fill per layer:
/// both fills must come in, not be dropped for having no single `(layer …)`.
#[test]
fn a_zone_spanning_both_sides_brings_both_fills() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (zone (net "GND") (layers "F.Cu" "B.Cu") (fill yes)
        (polygon (pts (xy 1 1) (xy 19 1) (xy 19 9) (xy 1 9)))
        (filled_polygon (layer "F.Cu") (pts (xy 1 2) (xy 9 2) (xy 9 8) (xy 1 8)))
        (filled_polygon (layer "B.Cu") (pts (xy 11 2) (xy 19 2) (xy 19 8) (xy 11 8)))))"#;
    let board = parse_kicad_board(source.as_bytes(), "zones.kicad_pcb").unwrap();
    let layers: Vec<&str> = board.zones.iter().map(|z| z.layer.as_str()).collect();
    assert_eq!(layers, ["F.Cu", "B.Cu"], "{layers:?}");
    assert_eq!(board.zones.iter().map(|z| z.contours.len()).sum::<usize>(), 2);

    // Both fills reach the model, as copper on their own side.
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "zones.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    for name in ["Copper F.Cu", "Copper B.Cu"] {
        let copper = meshes.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name} is missing"));
        let positions: Vec<Vec3> = copper.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        let triangles: Vec<[u32; 3]> = copper.triangles.as_chunks::<3>().0.to_vec();
        let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
        let area = solidcraft_kernel::measure(&body).unwrap().volume / 0.035;
        assert!((area - 8.0 * 6.0).abs() < 1e-6, "{name}: {area}");
    }
}

/// KiCad's fills leave repeated points, needle tips and straight-run points: extruded as they are
/// they make slivers standing out of the copper, so a contour loses them first.
#[test]
fn a_fill_contour_loses_its_degenerate_details() {
    let points = [[0.0, 0.0], [10.0, 0.0], [10.0, 0.0], [10.0, 5.0], [10.001, 5.0], [10.0, 5.0], [10.0, 10.0], [5.0, 10.0], [0.0, 10.0], [0.0, 5.0]];
    let cleaned = clean_contour(&points).expect("a polygon");
    // The repeated points, the needle at (10.001, 5) and the middles of the straight sides go.
    assert_eq!(cleaned, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], "{cleaned:?}");
    assert!(clean_contour(&[[0.0, 0.0], [1.0, 0.0]]).is_none(), "two points are no polygon");
}

/// The solder mask is not modelled, but its look is: copper under the mask takes the board's
/// colour (warmed by the copper's), and a pad whose mask is open comes in as gold plating.
#[test]
fn copper_under_the_mask_takes_the_board_colour_and_pads_are_gold() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 2 5) (end 12 5) (width 0.4) (layer "F.Cu") (net 1))
      (footprint "test:SMD" (layer "F.Cu") (at 15 5)
        (property "Reference" "R1")
        (pad "1" smd rect (at 0 0) (size 2 1) (layers "F.Cu" "F.Paste" "F.Mask"))))"#;
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "mask.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let find = |name: &str| meshes.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name} is missing"));
    let masked = masked_copper_color(DEFAULT_BOARD_COLOR);
    assert_eq!(find("Copper F.Cu").color, Some(masked), "the trace is under the mask");
    assert_eq!(find("Copper F.Cu pads").color, Some(PAD_COLOR), "the pad's mask is open, and a bare pad is gold");
}

/// A trace that runs into a pad stops at its edge: the pad's own copper (bare metal) carries on,
/// so the masked trace and the open pad never share a face in different colours.
#[test]
fn a_trace_stops_where_a_pads_copper_begins() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 2 5) (end 12 5) (width 0.4) (layer "F.Cu") (net 1))
      (footprint "test:SMD" (layer "F.Cu") (at 12 5)
        (property "Reference" "R1")
        (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask"))))"#;
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "joint.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let extent = |name: &str| {
        let mesh = meshes.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name} is missing"));
        let xs: Vec<f64> = mesh.positions.as_chunks::<3>().0.iter().map(|p| p[0]).collect();
        (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max))
    };
    let (_, trace_max) = extent("Copper F.Cu");
    assert!((trace_max - 11.0).abs() < 1e-6, "the trace ends at the pad's edge: {trace_max}");
    let (pad_min, pad_max) = extent("Copper F.Cu pads");
    assert!((pad_min - 11.0).abs() < 1e-6 && (pad_max - 13.0).abs() < 1e-6, "{pad_min}..{pad_max}");
}

/// The bare pad and the masked trace are the same foil, but two coplanar faces in different
/// colours fight for the pixel: the pad stands `PAD_PROUD` above the masked copper.
#[test]
fn a_bare_pad_stands_above_the_masked_copper() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 2 5) (end 12 5) (width 0.4) (layer "F.Cu") (net 1))
      (footprint "test:SMD" (layer "F.Cu") (at 12 5)
        (property "Reference" "R1")
        (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask"))))"#;
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "proud.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let top = |name: &str| {
        let mesh = meshes.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name} is missing"));
        mesh.positions.as_chunks::<3>().0.iter().map(|p| p[2]).fold(f64::MIN, f64::max)
    };
    let (trace, pad) = (top("Copper F.Cu"), top("Copper F.Cu pads"));
    assert!((trace - 1.635).abs() < 1e-9, "the masked trace is a foil thick: {trace}");
    assert!((pad - (1.635 + PAD_PROUD)).abs() < 1e-9, "the bare pad stands proud: {pad}");
}

#[test]
fn model_face_colours_become_one_mesh_each() {
    // A box body with a per-face style, as a KiCad package's STEP model has: its bottom face is
    // blue, every other face takes the body colour.
    let square = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 2.0), Vec2::new(0.0, 2.0)];
    let region = Region2 { outer: Loop2::polygon(&square), holes: Vec::new() };
    let body = solidcraft_kernel::extrude(&Plane::XY, &[region], 0.0, 1.0).expect("box").into_iter().next().expect("one body");
    let painted = body.with_paint(Some(solidcraft_kernel::Paint {
        opacity: 1.0,
        faces: vec![solidcraft_kernel::FacePaint { face: 0, color: [0.0, 0.0, 1.0], opacity: 1.0, name: None }],
        name: None,
        layer: None,
    }));
    let meshes = model_body_meshes("part", &painted, Some([1.0, 0.0, 0.0])).expect("model meshes");
    assert_eq!(meshes.len(), 2, "{:?}", meshes.iter().map(|m| m.color).collect::<Vec<_>>());
    let blue = meshes.iter().find(|m| m.color == Some([0.0, 0.0, 1.0])).expect("the styled face");
    let red = meshes.iter().find(|m| m.color == Some([1.0, 0.0, 0.0])).expect("the body colour");
    assert!(!blue.triangles.is_empty() && !red.triangles.is_empty());
    let total: usize = meshes.iter().map(|m| m.triangles.len() / 3).sum();
    assert_eq!(total, painted.mesh(&solidcraft_kernel::MeshTolerance::chord(0.1)).expect("tessellation").triangles.len());
    for mesh in &meshes {
        assert!(mesh.triangles.iter().all(|i| (*i as usize) < mesh.positions.len() / 3), "{} indexes its own vertices", mesh.name);
    }
}

#[test]
fn a_zone_opens_up_for_a_mounting_holes_drill() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts"))
      (footprint "MountingHole" (layer "F.Cu") (at 10 10)
        (pad "1" thru_hole circle (at 0 0) (size 6.4 6.4) (drill 3.2) (layers "*.Cu" "*.Mask")))
      (zone (net 1) (net_name "GND") (layer "F.Cu")
        (filled_polygon (layer "F.Cu") (pts (xy 2 2) (xy 18 2) (xy 18 18) (xy 2 18)))))"#;
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "mounting.kicad_pcb", &options, &mut load).unwrap();
    let area = copper_area(&imported, "Copper F.Cu", 0.035);
    // The pour with the mounting hole's drill open through it, though the zone fill covers it.
    let expected = 16.0 * 16.0 - std::f64::consts::PI * 1.6 * 1.6;
    assert!((area - expected).abs() < 0.5, "{area} vs {expected}");
}

#[test]
fn a_pad_opens_up_for_any_hole_it_covers() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts"))
      (via (at 5 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (footprint "part" (layer "F.Cu") (at 0 0)
        (pad "1" smd rect (at 5 5) (size 3 3) (layers "F.Cu" "F.Mask"))))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "unplated.kicad_pcb", &options, &mut load).unwrap();
    // A bare pad stands above the masked copper, so it is PAD_PROUD thicker.
    let area = copper_area(&imported, "Copper F.Cu pads", 0.035 + 0.005);
    // The pad with the via's drill open through it: the pad data names no drill of its own.
    let expected = 9.0 - std::f64::consts::PI * 0.3 * 0.3;
    assert!((area - expected).abs() < 0.05, "{area} vs {expected}");
}

/// Base64 text of `bytes`, wrapped over lines the way a board file stores an embedded file.
fn base64_wrapped(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            text.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
        text.extend(std::iter::repeat_n('=', 3 - chunk.len()));
    }
    let lines: Vec<&str> = text.as_bytes().chunks(76).map(|c| std::str::from_utf8(c).unwrap()).collect();
    lines.join("\n\t\t\t")
}

/// A 10 x 20 x 30 mm box as a STEP file, packed the way KiCad embeds it (one zstd frame).
fn packed_box_step() -> Vec<u8> {
    let block = solidcraft_kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let text = solidcraft_kernel::step_export(&[&block], "").unwrap();
    ruzstd::encoding::compress_to_vec(text.as_bytes(), ruzstd::encoding::CompressionLevel::Fastest)
}

/// A synthetic board with one footprint whose model is `kicad-embed://box.step`, the file stored
/// in the board's own `embedded_files` block with `data` (base64 text) and `checksum`; the
/// footprint lists it with `footprint_checksum`.
fn embedded_board(data: &str, checksum: &str, footprint_checksum: &str) -> String {
    format!(
        r#"(kicad_pcb (version 20240108) (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (embedded_files (file (name "box.step") (type model) (checksum "{footprint_checksum}")))
        (model "kicad-embed://box.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))
      (embedded_files
        (file
          (name "box.step")
          (type model)
          (data |{data}|)
          (checksum "{checksum}"))))"#
    )
}

fn embedded_import(source: &str) -> KicadImport {
    let mut load = |path: &str| Err(format!("{path}: an embedded model is not looked up on disk"));
    read_kicad(source.as_bytes(), "board.kicad_pcb", &KicadOptions::default(), &mut load).unwrap()
}

/// KiCad 8 and later store a model inside the board and name it `kicad-embed://<name>`: the
/// footprint's model is that file, not one found on disk.
#[test]
fn a_model_embedded_in_the_board_comes_in_on_its_footprint() {
    let source = embedded_board(&base64_wrapped(&packed_box_step()), "0123456789ABCDEF0123456789ABCDEF", "0123456789abcdef0123456789abcdef");
    let board = parse_kicad_board(source.as_bytes(), "board.kicad_pcb").unwrap();
    assert_eq!(board.embedded_files.len(), 2, "the footprint's entry and the board's own: {:?}", board.embedded_files);
    let imported = embedded_import(&source);
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
    assert_eq!(imported.plan.slots, vec!["box".to_string()]);
    assert_eq!(imported.plan.places.len(), 1);
    assert_eq!(imported.plan.places[0].name.as_deref(), Some("U1"));
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    // The model itself: a 10 x 20 x 30 mm box, in the component's own frame.
    assert!(!meshes.is_empty(), "the embedded model's body");
    let mut low = [f64::MAX; 3];
    let mut high = [f64::MIN; 3];
    for point in meshes.iter().flat_map(|m| m.positions.as_chunks::<3>().0.iter()) {
        for axis in 0..3 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let mut size: Vec<f64> = (0..3).map(|axis| high[axis] - low[axis]).collect();
    size.sort_by(f64::total_cmp);
    for (got, want) in size.iter().zip([10.0, 20.0, 30.0]) {
        assert!((got - want).abs() < 1e-3, "size {size:?}");
    }
}

/// A damaged embedded file is one warning that names it; the board and its other parts still
/// come in, and nothing panics.
#[test]
fn a_corrupt_embedded_model_is_a_warning_naming_the_file() {
    let packed = packed_box_step();
    let mut truncated = packed.clone();
    truncated.truncate(packed.len() / 2);
    let cases = [
        ("not base64", "!!!! this is not base64 !!!!".to_string(), "not base64"),
        ("not compressed", base64_wrapped(b"ISO-10303-21; plain text, not a zstd frame"), "not compressed"),
        ("truncated", base64_wrapped(&truncated), ""),
        ("empty", String::new(), "corrupt"),
    ];
    for (what, data, want) in cases {
        let source = embedded_board(&data, "0123456789ABCDEF0123456789ABCDEF", "0123456789ABCDEF0123456789ABCDEF");
        let imported = embedded_import(&source);
        let warnings = &imported.feature.warnings;
        assert!(warnings.iter().any(|w| w.starts_with("box.step: ") && w.contains(want)), "{what}: {warnings:?}");
        assert!(imported.plan.places.is_empty(), "{what}: no model, no placement");
        assert!(imported.board_step.is_some(), "{what}: the board still comes in");
    }
}

/// The checksums the board records for one file must agree; a file whose data is missing, or
/// whose name no entry has, is a warning too.
#[test]
fn an_embedded_model_that_changed_or_is_missing_is_reported() {
    let data = base64_wrapped(&packed_box_step());
    let imported = embedded_import(&embedded_board(&data, "0123456789ABCDEF0123456789ABCDEF", "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"));
    assert!(
        imported.feature.warnings.iter().any(|w| w.starts_with("box.step: ") && w.contains("checksums disagree")),
        "{:?}",
        imported.feature.warnings
    );
    assert!(imported.plan.places.is_empty());

    let no_data = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (property "Reference" "U1")
        (embedded_files (file (name "box.step") (type model) (checksum "AB")))
        (model "kicad-embed://box.step")
        (model "kicad-embed://gone.step")))"#;
    let imported = embedded_import(no_data);
    let warnings = &imported.feature.warnings;
    assert!(warnings.iter().any(|w| w.starts_with("box.step: ") && w.contains("holds no data")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.starts_with("gone.step: ") && w.contains("not in the board file")), "{warnings:?}");
}

/// A small compressed file must not grow into memory: a frame that unpacks past the limit is
/// refused, and so is text that is not base64.
#[test]
fn embedded_data_is_bounded_and_decoded_strictly() {
    let big = vec![0u8; MAX_EMBEDDED_FILE_BYTES + 1];
    let packed = ruzstd::encoding::compress_to_vec(&big[..], ruzstd::encoding::CompressionLevel::Fastest);
    assert!(unpack_zstd(&packed, MAX_EMBEDDED_FILE_BYTES).unwrap_err().contains("too large"));
    assert_eq!(decode_base64("TWFu"), Some(b"Man".to_vec()));
    assert_eq!(decode_base64("TWE="), Some(b"Ma".to_vec()));
    assert_eq!(decode_base64("TQ"), Some(b"M".to_vec()));
    assert_eq!(decode_base64("T"), None);
    assert_eq!(decode_base64("TW-u"), None);
    assert_eq!(decode_base64("TQ==="), None);
    // An unterminated `|…|` text is an error, not a hang or a panic.
    assert!(parse_kicad_board(b"(kicad_pcb (embedded_files (file (data |abc", "x.kicad_pcb").is_err());
}

/// A pour with a square hole, as KiCad saves a fill: one outline that runs in to the hole along a
/// zero-width bridge, round the hole and back out along the same line.
const BRIDGED_FILL: &str = r#"(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts"))
  (zone (net 1) (net_name "GND") (layer "F.Cu")
    (filled_polygon (layer "F.Cu") (pts (xy 2 2) (xy 18 2) (xy 18 18) (xy 2 18) (xy 2 10)
      (xy 8 10) (xy 8 12) (xy 12 12) (xy 12 8) (xy 8 8) (xy 8 10) (xy 2 10)))))"#;

#[test]
fn a_fill_s_bridges_to_its_holes_are_taken_out() {
    let board = parse_kicad_board(BRIDGED_FILL.as_bytes(), "bridged.kicad_pcb").unwrap();
    let [zone] = board.zones.as_slice() else { panic!("one zone") };
    // The outline and the hole, each a loop of its own, and no edge run both ways.
    let mut sizes: Vec<usize> = zone.contours.iter().map(Vec::len).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, vec![4, 4], "{:?}", zone.contours);
    // Drawn, the pour's open edges are the outline and the hole's, not the bridge as well.
    let options = KicadOptions { copper: KicadCopper::Overlay, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(BRIDGED_FILL.as_bytes(), "bridged.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    let mesh = meshes.iter().find(|m| m.name == "Copper F.Cu").expect("the pour");
    let points = mesh.positions.as_chunks::<3>().0;
    let mut uses: HashMap<(u32, u32), i32> = HashMap::new();
    for [a, b, c] in mesh.triangles.as_chunks::<3>().0.iter().copied() {
        for (p, q) in [(a, b), (b, c), (c, a)] {
            *uses.entry((p.min(q), p.max(q))).or_default() += 1;
        }
    }
    let open: f64 = uses
        .iter()
        .filter(|(_, n)| **n == 1)
        .map(|((p, q), _)| {
            let (p, q) = (points[*p as usize], points[*q as usize]);
            ((p[0] - q[0]).det_powi(2) + (p[1] - q[1]).det_powi(2)).sqrt()
        })
        .sum();
    assert!((open - (64.0 + 16.0)).abs() < 1e-6, "open edges {open} mm: the bridge is drawn");
}

/// Two holes, the second bridged on from the first, as KiCad's fill joins neighbouring holes.
const CHAINED_FILL: &str = r#"(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts"))
  (zone (net 1) (net_name "GND") (layer "F.Cu")
    (filled_polygon (layer "F.Cu") (pts (xy 2 2) (xy 18 2) (xy 18 18) (xy 2 18) (xy 2 6) (xy 4 6) (xy 4 8) (xy 8 8)
      (xy 8 6) (xy 12 6) (xy 12 8) (xy 16 8) (xy 16 4) (xy 12 4) (xy 12 6) (xy 8 6) (xy 8 4) (xy 4 4) (xy 4 6) (xy 2 6)))))"#;

#[test]
fn a_fill_s_holes_bridged_one_to_the_next_are_each_a_loop() {
    let board = parse_kicad_board(CHAINED_FILL.as_bytes(), "chained.kicad_pcb").unwrap();
    let [zone] = board.zones.as_slice() else { panic!("one zone") };
    let mut sizes: Vec<usize> = zone.contours.iter().map(Vec::len).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, vec![4, 4, 4], "the outline and two holes: {:?}", zone.contours);
}

#[test]
fn a_hatched_fill_s_thousands_of_holes_are_taken_apart_in_one_pass() {
    // One pour, 2500 holes each bridged from its bottom edge: 17,500 points in one polygon.
    const HOLES: usize = 2500;
    let width = 2.0 * HOLES as f64 + 1.0;
    let mut pts = String::from("(xy 0 0)");
    for i in 0..HOLES {
        let (x0, x1) = (2.0 * i as f64 + 0.5, 2.0 * i as f64 + 1.5);
        pts += &format!(" (xy {x0} 0) (xy {x0} 1) (xy {x0} 2) (xy {x1} 2) (xy {x1} 1) (xy {x0} 1) (xy {x0} 0)");
    }
    pts += &format!(" (xy {width} 0) (xy {width} 3) (xy 0 3)");
    let text = format!(
        r#"(kicad_pcb (general (thickness 1.6)) (gr_rect (start -1 -1) (end {} 4) (layer "Edge.Cuts"))
  (zone (net 1) (net_name "GND") (layer "F.Cu") (filled_polygon (layer "F.Cu") (pts {pts}))))"#,
        width + 1.0
    );
    let board = parse_kicad_board(text.as_bytes(), "hatched.kicad_pcb").unwrap();
    let [zone] = board.zones.as_slice() else { panic!("one zone") };
    assert_eq!(zone.contours.len(), HOLES + 1, "the outline and every hole");
    assert!(zone.contours.iter().all(|c| c.len() == 4), "each a plain rectangle");
    let options = KicadOptions { copper: KicadCopper::Overlay, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(text.as_bytes(), "hatched.kicad_pcb", &options, &mut load).unwrap();
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
}

/// A 4-layer board with a track on each copper layer and a pour on In2.
const FOUR_LAYERS: &str = r#"(kicad_pcb (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (segment (start 1 2) (end 10 2) (width 0.3) (layer "F.Cu") (net 1))
  (segment (start 1 3) (end 10 3) (width 0.3) (layer "In1.Cu") (net 2))
  (segment (start 1 4) (end 10 4) (width 0.3) (layer "In2.Cu") (net 3))
  (segment (start 1 5) (end 10 5) (width 0.3) (layer "B.Cu") (net 4))
  (zone (net 3) (net_name "GND") (layer "In2.Cu")
    (filled_polygon (layer "In2.Cu") (pts (xy 12 1) (xy 19 1) (xy 19 9) (xy 12 9)))))"#;

/// The lowest and highest Z of a body's mesh.
fn z_range(mesh: &solidcraft_doc::MeshData) -> (f64, f64) {
    let zs: Vec<f64> = mesh.positions.as_chunks::<3>().0.iter().map(|p| p[2]).collect();
    (zs.iter().copied().fold(f64::INFINITY, f64::min), zs.iter().copied().fold(f64::NEG_INFINITY, f64::max))
}

fn modelled_copper(source: &str) -> (Vec<solidcraft_doc::MeshData>, Vec<String>) {
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    (meshes, imported.feature.warnings)
}

#[test]
fn inner_copper_sits_inside_the_board_at_its_own_depth() {
    let (meshes, warnings) = modelled_copper(FOUR_LAYERS);
    assert!(warnings.is_empty(), "{warnings:?}");
    let body = |name: &str| {
        meshes.iter().find(|mesh| mesh.name == name).unwrap_or_else(|| panic!("no {name}: {:?}", meshes.iter().map(|m| &m.name).collect::<Vec<_>>()))
    };
    let (front, in1, in2, back) =
        (z_range(body("Copper F.Cu")), z_range(body("Copper In1.Cu")), z_range(body("Copper In2.Cu")), z_range(body("Copper B.Cu")));
    // The faces: the back copper is below Z = 0, the front copper above Z = 1.6.
    assert!(back.1 <= 1e-6 && front.0 >= 1.6 - 1e-6, "{back:?} {front:?}");
    // Evenly spaced through the board, In1 nearest the front: 1.6 * 2/3 and 1.6 * 1/3.
    for (range, centre) in [(in1, 1.6 * 2.0 / 3.0), (in2, 1.6 / 3.0)] {
        assert!(range.0 > 0.0 && range.1 < 1.6, "inside the board: {range:?}");
        assert!(((range.0 + range.1) / 2.0 - centre).abs() < 1e-4, "{range:?} should be centred at {centre}");
        assert!((range.1 - range.0 - COPPER_THICKNESS).abs() < 1e-4, "the foil keeps its thickness: {range:?}");
    }
    assert!(in1.0 > in2.1, "In1 is above In2: {in1:?} {in2:?}");
    // Each layer holds only its own copper: the In2 body has the track and the pour, B.Cu has one track.
    let ys = |mesh: &solidcraft_doc::MeshData| -> Vec<f64> { mesh.positions.as_chunks::<3>().0.iter().map(|p| p[1]).collect() };
    assert!(ys(body("Copper B.Cu")).iter().all(|y| (*y + 5.0).abs() < 0.2), "B.Cu holds only its own track");
    assert!(ys(body("Copper In2.Cu")).iter().any(|y| *y < -8.0), "the In2 pour is on In2");
}

/// Each copper layer is as thick as the board's stackup says (KiCad 10's demo boards have 18 µm
/// outer and 15.2 µm inner foils); a layer the stackup gives no usable thickness keeps 35 µm.
#[test]
fn modelled_copper_takes_each_layers_thickness_from_the_stackup() {
    let stackup = r#"(setup (stackup
      (layer "F.Cu" (type "copper") (thickness 0.018))
      (layer "dielectric 1" (type "prepreg") (thickness 0.1))
      (layer "In1.Cu" (type "copper") (thickness 0.0152))
      (layer "dielectric 2" (type "core") (thickness 0.78))
      (layer "In2.Cu" (type "copper") (thickness 0.0152))
      (layer "dielectric 3" (type "prepreg") (thickness 0.1))
      (layer "B.Cu" (type "copper") (thickness 0.07))))"#;
    let source = FOUR_LAYERS.replacen("(gr_rect", &format!("{stackup}\n  (gr_rect"), 1);
    let (meshes, warnings) = modelled_copper(&source);
    assert!(warnings.is_empty(), "{warnings:?}");
    let range = |name: &str| z_range(meshes.iter().find(|mesh| mesh.name == name).unwrap_or_else(|| panic!("no {name}")));
    let near = |a: f64, b: f64| (a - b).abs() < 1e-4;
    let front = range("Copper F.Cu");
    assert!(near(front.0, 1.6) && near(front.1, 1.618), "{front:?}");
    let back = range("Copper B.Cu");
    assert!(near(back.0, -0.07) && near(back.1, 0.0), "{back:?}");
    for name in ["Copper In1.Cu", "Copper In2.Cu"] {
        let inner = range(name);
        assert!(near(inner.1 - inner.0, 0.0152), "{name}: {inner:?}");
    }

    // A thickness that is missing, unreadable or past any real foil is not read.
    let odd =
        stackup.replace("(thickness 0.018)", "(thickness 5)").replace("(thickness 0.07)", "").replacen("(thickness 0.0152)", "(thickness nan)", 1);
    let board = parse_kicad_board(FOUR_LAYERS.replacen("(gr_rect", &format!("{odd}\n  (gr_rect"), 1).as_bytes(), "b.kicad_pcb").unwrap();
    assert_eq!(board.copper_thicknesses, [("In2.Cu".to_string(), 0.0152)]);
    // The layers whose thickness is given but cannot be used are named in a warning; B.Cu, which
    // gives none, is not.
    assert_eq!(board.unread_copper_thicknesses, ["F.Cu", "In1.Cu"]);
    let (meshes, warnings) = modelled_copper(&FOUR_LAYERS.replacen("(gr_rect", &format!("{odd}\n  (gr_rect"), 1));
    let front = z_range(meshes.iter().find(|mesh| mesh.name == "Copper F.Cu").unwrap());
    assert!(near(front.1 - front.0, COPPER_THICKNESS), "{front:?}");
    assert!(
        warnings.contains(&"the stackup gives F.Cu, In1.Cu a copper thickness that cannot be used, so it is 0.035 mm".to_string()),
        "{warnings:?}"
    );
    // Two 15.2 µm inner foils do not fit in a 0.02 mm board: they are left out, as on a board
    // thinner than one foil, rather than drawn inside each other.
    let options = KicadOptions { copper: KicadCopper::Mesh, components: false, silkscreen: false, thickness: Some(0.02), ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "thin.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert!(!meshes.iter().any(|mesh| mesh.name.contains("In1") || mesh.name.contains("In2")));
    assert!(imported.feature.warnings.iter().any(|w| w.contains("do not fit")), "{:?}", imported.feature.warnings);

    // Foils that fit together but would sit in each other where they are placed are left out too:
    // with no dielectric thicknesses the layers are spaced evenly, and in a 0.12 mm board a 0.09 mm
    // In1 reaches down into a 0.01 mm In2.
    let uneven = r#"(setup (stackup
      (layer "In1.Cu" (type "copper") (thickness 0.09))
      (layer "dielectric 1" (type "core"))
      (layer "In2.Cu" (type "copper") (thickness 0.01))))"#;
    let source = FOUR_LAYERS.replacen("(gr_rect", &format!("{uneven}\n  (gr_rect"), 1);
    let options = KicadOptions { thickness: Some(0.12), ..options };
    let imported = read_kicad(source.as_bytes(), "uneven.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert!(!meshes.iter().any(|mesh| mesh.name.contains("In1") || mesh.name.contains("In2")));

    // One layer written two ways (`In01.Cu`, `In1.Cu`) is one layer: its first usable row counts.
    let twice = stackup.replacen(
        r#"(layer "In1.Cu" (type "copper") (thickness 0.0152))"#,
        r#"(layer "In01.Cu" (type "copper") (thickness 0.02)) (layer "In1.Cu" (type "copper") (thickness 0.0152))"#,
        1,
    );
    let board = parse_kicad_board(FOUR_LAYERS.replacen("(gr_rect", &format!("{twice}\n  (gr_rect"), 1).as_bytes(), "b.kicad_pcb").unwrap();
    assert_eq!(
        board.copper_thicknesses.iter().filter(|(name, _)| name.contains("In0") || name == "In1.Cu").count(),
        1,
        "{:?}",
        board.copper_thicknesses
    );
    assert!(board.copper_thicknesses.contains(&("In01.Cu".to_string(), 0.02)), "{:?}", board.copper_thicknesses);
}

/// A pad in a mask opening shows the board's surface finish (`copper_finish`): gold for the gold
/// finishes, a silver grey for solder levelling, tin, silver and nickel, bare copper under OSP.
/// KiCad's default `None`, no finish at all and a finish it does not know keep gold.
#[test]
fn bare_pads_take_the_colour_of_the_board_finish() {
    let pads = |finish: &str| {
        let source = format!(
            r#"(kicad_pcb (general (thickness 1.6))
      (setup (stackup (layer "F.Cu" (type "copper") (thickness 0.035)) {finish}))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "test:SMD" (layer "F.Cu") (at 15 5)
        (property "Reference" "R1")
        (pad "1" smd rect (at 0 0) (size 2 1) (layers "F.Cu" "F.Paste" "F.Mask"))))"#
        );
        let (meshes, _) = modelled_copper(&source);
        meshes.iter().find(|m| m.name == "Copper F.Cu pads").and_then(|m| m.color)
    };
    for finish in ["ENIG", "ENEPIG", "Hard gold", "Immersion gold", "None", "Some new finish"] {
        assert_eq!(pads(&format!(r#"(copper_finish "{finish}")"#)), Some(PAD_COLOR), "{finish}");
    }
    assert_eq!(pads(""), Some(PAD_COLOR), "no finish");
    for finish in ["HAL SnPb", "HAL lead-free", "Immersion tin", "Immersion silver", "Immersion nickel"] {
        assert_eq!(pads(&format!(r#"(copper_finish "{finish}")"#)), Some(TIN_COLOR), "{finish}");
    }
    for finish in ["OSP", "HT_OSP"] {
        assert_eq!(pads(&format!(r#"(copper_finish "{finish}")"#)), Some(COPPER_COLOR), "{finish}");
    }
}

#[test]
fn an_overlay_leaves_the_inner_copper_out_and_says_so() {
    let mut load = |_: &str| Err("not used".to_string());
    let options = KicadOptions { components: false, silkscreen: false, ..Default::default() };
    let imported = read_kicad(FOUR_LAYERS.as_bytes(), "board.kicad_pcb", &options, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    let names: Vec<&str> = meshes.iter().map(|m| m.name.as_str()).collect();
    assert!(names.contains(&"Copper F.Cu") && names.contains(&"Copper B.Cu"), "{names:?}");
    assert!(!names.iter().any(|name| name.contains("In1") || name.contains("In2")), "{names:?}");
    assert_eq!(imported.feature.warnings.len(), 1, "{:?}", imported.feature.warnings);
}

#[test]
fn a_stackup_places_the_inner_layers_and_even_spacing_is_the_fallback() {
    let source = |stackup: &str| {
        format!(
            r#"(kicad_pcb (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
  (setup {stackup})
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts")))"#
        )
    };
    let depths = |text: String| parse_kicad_board(text.as_bytes(), "b.kicad_pcb").unwrap().inner_layers;
    let even = depths(source(""));
    assert_eq!(even.len(), 2);
    assert!((even[0].1 - 1.0 / 3.0).abs() < 1e-9 && (even[1].1 - 2.0 / 3.0).abs() < 1e-9, "{even:?}");
    // In1 is a tenth of the way down, In2 nine tenths: 0.1 prepreg, 0.8 core, 0.1 prepreg.
    let stackup = r#"(stackup
      (layer "F.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 1" (type "prepreg") (thickness 0.1))
      (layer "In1.Cu" (type "copper") (thickness 0.01))
      (layer "dielectric 2" (type "core") (thickness 0.78))
      (layer "In2.Cu" (type "copper") (thickness 0.01))
      (layer "dielectric 3" (type "prepreg") (thickness 0.1))
      (layer "B.Cu" (type "copper") (thickness 0.035)))"#;
    let placed = depths(source(stackup));
    assert!((placed[0].1 - 0.105 / 1.0).abs() < 1e-9 && (placed[1].1 - 0.895).abs() < 1e-9, "{placed:?}");
    // A stackup with sublayers is not simple: the even spacing stands.
    let complex = stackup.replace("(thickness 0.78)", "(thickness 0.78) addsublayer (thickness 0.1)");
    assert_eq!(depths(source(&complex)), even);
}

#[test]
fn inner_pads_cut_inner_traces_and_a_through_pad_has_copper_on_every_layer() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (2 "B.Cu" signal))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (segment (start 1 5) (end 19 5) (width 0.3) (layer "In1.Cu") (net 1))
      (footprint "part" (at 10 5) (layer "F.Cu")
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask"))))"#;
    let (meshes, warnings) = modelled_copper(source);
    assert!(warnings.is_empty(), "{warnings:?}");
    // The pad's copper and the trace either side of it touch only at the pad's edge, so In1 comes
    // back as several bodies, all named after the layer.
    let inner: Vec<&solidcraft_doc::MeshData> = meshes.iter().filter(|mesh| mesh.name.starts_with("Copper In1.Cu")).collect();
    assert!(inner.len() >= 2, "the trace stops at the pad: {:?}", meshes.iter().map(|m| &m.name).collect::<Vec<_>>());
    for mesh in &inner {
        let (low, high) = z_range(mesh);
        assert!(low > 0.0 && high < 1.6, "{low} {high}");
    }
    let xs: Vec<f64> = inner.iter().flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter().map(|p| p[0])).collect();
    assert!(xs.iter().any(|x| (*x - 10.0).abs() < 0.6), "the pad's ring is on In1");
}

#[test]
fn only_real_inner_layer_names_count_as_copper() {
    assert_eq!(copper_layer("In1.Cu"), Some(CopperLayer::Inner(1)));
    assert_eq!(copper_layer("In30.Cu"), Some(CopperLayer::Inner(30)));
    for name in ["In0.Cu", "In31.Cu", "In.Cu", "Inx.Cu", "In1.Cu ", "In+1.Cu", "F.SilkS", "In99999999999999999999.Cu"] {
        assert_eq!(copper_layer(name), None, "{name}");
    }
}

#[test]
fn footprint_copper_graphics_and_wildcard_pads_reach_the_inner_layers_or_are_reported() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (2 "B.Cu" signal))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 10 5) (layer "F.Cu")
        (fp_rect (start -2 -1) (end 2 1) (layer "In1.Cu") (width 0.2) (fill solid))
        (pad "1" thru_hole circle (at 5 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask"))))"#;
    let (meshes, warnings) = modelled_copper(source);
    assert!(warnings.is_empty(), "{warnings:?}");
    let xs: Vec<f64> = meshes
        .iter()
        .filter(|mesh| mesh.name.starts_with("Copper In1.Cu"))
        .flat_map(|mesh| mesh.positions.as_chunks::<3>().0.iter().map(|p| p[0]))
        .collect();
    // The rectangle spans X = 8 to 12 (its stroke reaches 0.1 mm past that); the pad's ring spans 14.2 to 15.8.
    assert!(
        xs.iter().any(|x| (*x - 8.0).abs() < 0.15),
        "the footprint's rectangle is on In1: {:?}",
        xs.iter().map(|x| (x * 10.0).round() / 10.0).collect::<Vec<_>>()
    );
    // A board with only wildcard pads on its inner layers still says the overlay leaves them out,
    // and a board thinner than the foil says it has no room.
    let mut load = |_: &str| Err("not used".to_string());
    let overlay = KicadOptions { components: false, silkscreen: false, ..Default::default() };
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &overlay, &mut load).unwrap();
    assert!(imported.feature.warnings.iter().any(|w| w.contains("inner copper")), "{:?}", imported.feature.warnings);
    let thin = source.replace("(thickness 1.6)", "(thickness 0.02)");
    let modelled = KicadOptions { copper: KicadCopper::Mesh, ..overlay };
    let imported = read_kicad(thin.as_bytes(), "board.kicad_pcb", &modelled, &mut load).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("expected a mesh import") };
    assert!(!meshes.iter().any(|mesh| mesh.name.contains("In1")), "no inner copper in a board thinner than the foil");
    assert!(imported.feature.warnings.iter().any(|w| w.contains("do not fit")), "{:?}", imported.feature.warnings);
}

/// One hole of each kind: a via, a plated pin, a peg's unplated hole, a mounting hole's plated
/// pad, and a pin cut in half by the board's edge (a castellated hole).
const HOLES: &str = r#"(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
  (via (at 5 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
  (footprint "Connector:Pin" (layer "F.Cu") (at 10 5)
    (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask")))
  (footprint "Connector:Peg" (layer "F.Cu") (at 15 5)
    (pad "" np_thru_hole circle (at 0 0) (size 1.5 1.5) (drill 1.5) (layers "*.Cu" "*.Mask")))
  (footprint "MountingHole:MountingHole_3.2mm_M3_Pad" (layer "F.Cu") (at 22 5)
    (pad "1" thru_hole circle (at 0 0) (size 6 6) (drill 3.2) (layers "*.Cu" "*.Mask")))
  (footprint "Connector:Castellated" (layer "F.Cu") (at 27 10)
    (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask"))))"#;

#[test]
fn each_holes_choice_keeps_its_own_holes() {
    let (via, pin, peg, mounting, edge) = ([5.0, -5.0], [10.0, -5.0], [15.0, -5.0], [22.0, -5.0], [27.0, -10.0]);
    for (holes, expected) in [
        (KicadHoles::None, vec![edge]),
        (KicadHoles::Mounting, vec![peg, mounting, edge]),
        (KicadHoles::Pads, vec![pin, peg, mounting, edge]),
        (KicadHoles::All, vec![via, pin, peg, mounting, edge]),
    ] {
        let mut board = parse_kicad_board(HOLES.as_bytes(), "holes.kicad_pcb").unwrap();
        keep_holes(&mut board, holes);
        let mut centres: Vec<[f64; 2]> = board.drills.iter().map(|d| d.center).collect();
        centres.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(centres, expected, "{holes:?}");
    }
}

/// A 4 × 0.5 slot 1 mm from the board's edge: lying along the edge it keeps 0.75 mm clear and is
/// left out with the other holes; standing across the edge it cuts the board and stays.
#[test]
fn a_slot_is_kept_for_the_edge_only_when_its_own_shape_reaches_it() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 10) (layer "Edge.Cuts"))
      (footprint "Connector:Along" (layer "F.Cu") (at 10 9)
        (pad "1" thru_hole oval (at 0 0) (size 4.5 1) (drill oval 4 0.5) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Across" (layer "F.Cu") (at 20 9)
        (pad "1" thru_hole oval (at 0 0) (size 1 4.5) (drill oval 0.5 4) (layers "*.Cu" "*.Mask"))))"#;
    let mut board = parse_kicad_board(source.as_bytes(), "slots.kicad_pcb").unwrap();
    keep_holes(&mut board, KicadHoles::None);
    let centres: Vec<[f64; 2]> = board.drills.iter().map(|d| d.center).collect();
    assert_eq!(centres, vec![[20.0, -9.0]]);
}

#[test]
fn holes_default_to_mounting_holes_only() {
    assert_eq!(KicadOptions::default().holes, KicadHoles::Mounting);
    for holes in [KicadHoles::None, KicadHoles::Mounting, KicadHoles::Pads, KicadHoles::All] {
        assert_eq!(KicadHoles::parse(holes.as_str()), Some(holes));
    }
    assert_eq!(KicadHoles::parse(" Vias "), None);
}

#[test]
fn a_hole_left_out_is_left_out_of_every_layer() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (via (at 5 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (footprint "Connector:Pin" (layer "F.Cu") (at 10 5)
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Peg" (layer "F.Cu") (at 15 5)
        (pad "" np_thru_hole circle (at 0 0) (size 1.5 1.5) (drill 1.5) (layers "*.Cu" "*.Mask"))))"#;
    // The substrate is whole.
    let mut board = parse_kicad_board(source.as_bytes(), "closed.kicad_pcb").unwrap();
    keep_holes(&mut board, KicadHoles::None);
    let mesh = kicad_board_mesh(&board, 1.6).unwrap();
    let body = solidcraft_kernel::mesh_body(&mesh.positions, &mesh.triangles).unwrap();
    let volume = solidcraft_kernel::measure(&body).unwrap().volume;
    assert!((volume - 200.0 * 1.6).abs() < 1e-6, "{volume}");
    // The copper closes over the holes: the via is a disc, the pin's pad is whole, and the peg,
    // which is only a hole, leaves nothing.
    let options = KicadOptions { holes: KicadHoles::None, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "closed.kicad_pcb", &options, &mut load).unwrap();
    let via = copper_area(&imported, "Copper F.Cu", 0.035);
    assert!((via - std::f64::consts::PI * 0.36).abs() < 0.01, "via: {via}");
    let pads = copper_area(&imported, "Copper F.Cu pads", 0.035 + 0.005);
    assert!((pads - std::f64::consts::PI).abs() < 0.02, "pads: {pads}");
}

#[test]
fn plated_hole_walls_take_the_pads_colour() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "Connector:Pin" (layer "F.Cu") (at 5 5)
        (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Slot" (layer "F.Cu") (at 10 5)
        (pad "1" thru_hole oval (at 0 0 90) (size 3 1.5) (drill oval 2 0.8) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Peg" (layer "F.Cu") (at 15 5)
        (pad "" np_thru_hole circle (at 0 0) (size 1.5 1.5) (drill 1.5) (layers "*.Cu" "*.Mask"))))"#;
    let board = parse_kicad_board(source.as_bytes(), "plated.kicad_pcb").unwrap();
    assert!(board_bodies(&board, 1.6, false).unwrap().0.iter().all(|body| body.paint().is_none()), "no copper, no plating");
    let bodies = board_bodies(&board, 1.6, true).unwrap().0;
    let [body] = bodies.as_slice() else { panic!("one board body") };
    let paint = body.paint().expect("the plated walls are painted");
    let painted: HashSet<usize> = paint.faces.iter().map(|f| f.face).collect();
    assert!(paint.faces.iter().all(|f| f.color == PAD_COLOR), "{paint:?}");
    // Each side face by the profile segment it was extruded from: the outline, the pin's wall, the
    // slot's wall or the peg's.
    let mut walls = [0usize; 3];
    for (face, source) in body.face_sources().expect("an extrusion knows its faces").iter().enumerate() {
        let wall = match source {
            Some(solidcraft_kernel::FaceSource::ExtrudeSide { segment, .. }) => {
                let m = segment.mid();
                ((m.y + 5.0).abs() < 1.6 && m.x > 1.0 && m.x < 19.0).then_some(if m.x < 7.5 {
                    0
                } else if m.x < 12.5 {
                    1
                } else {
                    2
                })
            }
            _ => None,
        };
        let plated = matches!(wall, Some(0 | 1));
        assert_eq!(painted.contains(&face), plated, "face {face} ({wall:?}) {source:?}");
        if let Some(wall) = wall {
            walls[wall] += 1;
        }
    }
    assert!(walls.iter().all(|n| *n > 0), "every hole has a wall: {walls:?}");
    // The colours go into the board's STEP file, which is how the design gets them.
    let options = KicadOptions { holes: KicadHoles::All, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let step = read_kicad(source.as_bytes(), "plated.kicad_pcb", &options, &mut load).unwrap().board_step.expect("a solid board");
    let imported = solidcraft_kernel::step_import_shared(&step).unwrap();
    let faces: usize = imported.bodies.iter().filter_map(|b| b.body.paint()).map(|p| p.faces.len()).sum();
    assert_eq!(faces, painted.len());
}

/// A plated half-hole on the board's edge paints its wall, though the edge cuts it as chords whose
/// middles fall inside it; a plated hole 0.001 mm clear of the edge paints its own wall and not the
/// board's side, whose middle passes that close to it.
#[test]
fn a_plated_half_hole_paints_its_wall_and_a_hole_near_the_edge_only_its_own() {
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "Module:Castellated" (layer "F.Cu") (at 5 0)
        (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 1) (layers "*.Cu" "*.Mask")))
      (footprint "Connector:Pin" (layer "F.Cu") (at 10 8.999)
        (pad "1" thru_hole circle (at 0 0) (size 2.4 2.4) (drill 2) (layers "*.Cu" "*.Mask"))))"#;
    let board = parse_kicad_board(source.as_bytes(), "edge.kicad_pcb").unwrap();
    let bodies = board_bodies(&board, 1.6, true).unwrap().0;
    let [body] = bodies.as_slice() else { panic!("one board body") };
    let painted: HashSet<usize> = body.paint().map(|p| p.faces.iter().map(|f| f.face).collect()).unwrap_or_default();
    // In the board's frame Y is KiCad's turned over: the half-hole is about (5, 0), the near hole
    // about (10, -8.999), and the board's side the near hole almost touches is y = -10.
    let (half, near) = (Vec2::new(5.0, 0.0), Vec2::new(10.0, -8.999));
    let dist = |p: Vec2, q: Vec2| (p.x - q.x).det_hypot(p.y - q.y);
    let (mut half_walls, mut near_walls) = (0, 0);
    for (face, source) in body.face_sources().expect("an extrusion knows its faces").iter().enumerate() {
        let Some(solidcraft_kernel::FaceSource::ExtrudeSide { segment, .. }) = source else { continue };
        let (a, m, b) = (segment.start(), segment.mid(), segment.end());
        let side = matches!(segment, Seg2::Line { .. }) && dist(a, b) > 2.0;
        let on_half = !side && [a, m, b].iter().all(|p| (dist(*p, half) - 0.5).abs() < 0.03);
        let on_near = !side && [a, m, b].iter().all(|p| (dist(*p, near) - 1.0).abs() < 0.03);
        half_walls += usize::from(on_half);
        near_walls += usize::from(on_near);
        assert_eq!(painted.contains(&face), on_half || on_near, "face {face} {segment:?}");
    }
    assert!(half_walls > 0 && near_walls > 0, "both holes have walls: {half_walls} {near_walls}");
}

/// Four 1.2 mm vias with 0.6 mm drills: one through the board, a microvia from the front to the
/// first inner layer, a blind via from there to the back and a buried one between inner layers.
const VIA_SPANS: &str = r#"(kicad_pcb (general (thickness 1.6))
  (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
  (via (at 4 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
  (via micro (at 8 5) (size 1.2) (drill 0.6) (layers "F.Cu" "In1.Cu") (net 1))
  (via blind (at 12 5) (size 1.2) (drill 0.6) (layers "In1.Cu" "B.Cu") (net 1))
  (via blind (at 16 5) (size 1.2) (drill 0.6) (layers "In1.Cu" "In2.Cu") (net 1)))"#;

#[test]
fn a_via_shows_only_on_the_faces_its_layers_reach() {
    // Only the through via is a hole in the board.
    let board = parse_kicad_board(VIA_SPANS.as_bytes(), "spans.kicad_pcb").unwrap();
    let centres: Vec<[f64; 2]> = board.drills.iter().map(|d| d.center).collect();
    assert_eq!(centres, vec![[4.0, -5.0]]);
    // Each face has the vias that reach it: the through via a ring round its drill, one that stops
    // inside the board a disc, as its drill does not come through. The buried via shows nowhere.
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(VIA_SPANS.as_bytes(), "spans.kicad_pcb", &options, &mut load).unwrap();
    let (ring, disc) = (std::f64::consts::PI * (0.36 - 0.09), std::f64::consts::PI * 0.36);
    for layer in ["Copper F.Cu", "Copper B.Cu"] {
        let area = layer_area(&imported, layer, 0.035);
        assert!((area - (ring + disc)).abs() < 0.02, "{layer}: {area} vs {}", ring + disc);
    }
}

#[test]
fn an_untented_via_is_bare_metal_on_that_side() {
    // The board tents its vias on the back only; the second via overrides that, tented in front
    // (`yes`) and bare behind (`no`), and the third follows the board (`none`).
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (setup (tenting (front no) (back yes)))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (via (at 4 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (net 1))
      (via (at 10 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (tenting (front yes) (back no)) (net 1))
      (via (at 16 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (tenting (front none) (back none)) (net 1)))"#;
    let options = KicadOptions { holes: KicadHoles::All, copper: KicadCopper::Mesh, components: false, silkscreen: false, ..Default::default() };
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "tenting.kicad_pcb", &options, &mut load).unwrap();
    let ring = std::f64::consts::PI * (0.36 - 0.09);
    // Bare copper is the pads' plating and stands proud of the masked copper, as a pad does.
    let bare = 0.035 + 0.005;
    for (layer, thickness, rings) in
        [("Copper F.Cu pads", bare, 2.0), ("Copper F.Cu", 0.035, 1.0), ("Copper B.Cu pads", bare, 1.0), ("Copper B.Cu", 0.035, 2.0)]
    {
        let area = layer_area(&imported, layer, thickness);
        assert!((area - rings * ring).abs() < 0.02, "{layer}: {area} vs {} rings", rings);
    }
}

#[test]
fn degenerate_edge_cuts_are_warned_and_do_not_become_holes() {
    for debris in [
        r#"(gr_line (start 5 5) (end 5 5) (layer "Edge.Cuts"))"#,
        r#"(gr_rect (start 5 5) (end 5 5) (layer "Edge.Cuts"))"#,
        r#"(gr_arc (start 5 5) (mid 5.000001 5.000001) (end 5.000002 5) (layer "Edge.Cuts"))"#,
    ] {
        let source = format!(r#"(kicad_pcb (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts")) {debris})"#);
        let board = parse_kicad_board(source.as_bytes(), "debris.kicad_pcb").unwrap();
        assert_eq!(board.outline_profiles.len(), 1);
        assert!(board.warnings.iter().any(|w| w.contains("contour")));
        let (bodies, holes_lost, _) = board_bodies(&board, 1.6, false).unwrap();
        assert!(!bodies.is_empty() && !holes_lost);
    }
}

#[test]
fn three_arc_outline_bridges_every_small_gap() {
    // Three 120-degree arcs on radius 10, each translated 0.005 mm
    // from its predecessor. The final gap is also 0.005 mm.
    let mut curves = Vec::new();
    for (i, offset) in [Vec2::ZERO, Vec2::new(0.005, 0.0), Vec2::new(0.0025, 0.004330127018922)].into_iter().enumerate() {
        curves.push(Seg2::Arc { center: offset, radius: 10.0, start: i as f64 * std::f64::consts::TAU / 3.0, sweep: std::f64::consts::TAU / 3.0 });
    }
    let mut warnings = Vec::new();
    let profiles = join_outline_segments(curves, &mut warnings);
    assert_eq!(profiles.len(), 1, "{warnings:?}");
    assert!(profiles[0].joints().all(|(a, b)| a.end() == b.start()));
    let mut board = parse_kicad_board(b"(kicad_pcb)", "gaps.kicad_pcb").unwrap();
    board.outline_profiles = profiles;
    let (bodies, holes_lost, _) = board_bodies(&board, 1.6, false).unwrap();
    assert!(!bodies.is_empty() && !holes_lost);
}

#[test]
fn an_outline_sliver_shorter_than_the_kernel_extrudes_is_welded_shut() {
    // A tab of two tangent arcs (radii 1 and 3, touching at the origin) with a sliver line a
    // nanometre long between them, as KiCad's drawing tools leave in a real board. The kernel
    // refuses a profile with an edge that short ("SMLib extrude: SMLib's result is not a closed
    // solid"), so the sliver is welded away and the arcs meet where their circles touch.
    let curves = vec![
        Seg2::Arc { center: Vec2::new(-10.0, 0.0), radius: 10.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::FRAC_PI_2 },
        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, -0.000009) },
        Seg2::Arc { center: Vec2::new(30.0, 0.0), radius: 30.0, start: std::f64::consts::PI + 3.0e-7, sweep: -std::f64::consts::FRAC_PI_2 - 3.0e-7 },
        Seg2::Line { a: Vec2::new(30.0, 30.0), b: Vec2::new(-10.0, -10.0) },
    ];
    let mut warnings = Vec::new();
    let profiles = join_outline_segments(curves, &mut warnings);
    assert_eq!(profiles.len(), 1, "{warnings:?}");
    assert!(warnings.is_empty(), "{warnings:?}");
    let [arc, other, line] = profiles[0].segs.as_slice() else { panic!("the sliver is gone: {:?}", profiles[0].segs) };
    assert!(matches!((arc, other, line), (Seg2::Arc { .. }, Seg2::Arc { .. }, Seg2::Line { .. })), "{profiles:?}");
    // The arcs meet exactly where their circles touch: neither keeps an end a nanometre out.
    assert!(arc.end().dist(Vec2::ZERO) < 1e-9 && other.start().dist(Vec2::ZERO) < 1e-9, "{profiles:?}");
    assert!(profiles[0].segs.iter().all(|s| s.length() > OUTLINE_MIN_EDGE), "{profiles:?}");
    let mut board = parse_kicad_board(b"(kicad_pcb)", "sliver.kicad_pcb").unwrap();
    board.outline_profiles = profiles;
    let (bodies, holes_lost, _) = board_bodies(&board, 1.6, false).unwrap();
    assert!(!bodies.is_empty() && !holes_lost);
}

#[test]
fn a_nanometre_gap_between_arcs_is_welded_where_their_circles_meet() {
    // The same tab without the sliver: the two arcs end a nanometre apart, a gap the joining
    // walks over and the bridge closes with a line as short as the gap — too short for the
    // kernel. The weld takes the bridge out and the arcs meet at the circles' touch point.
    let curves = vec![
        Seg2::Arc { center: Vec2::new(-10.0, 0.0), radius: 10.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::FRAC_PI_2 },
        Seg2::Arc { center: Vec2::new(30.0, 0.0), radius: 30.0, start: std::f64::consts::PI + 3.0e-7, sweep: -std::f64::consts::FRAC_PI_2 - 3.0e-7 },
        Seg2::Line { a: Vec2::new(30.0, 30.0), b: Vec2::new(-10.0, -10.0) },
    ];
    let mut warnings = Vec::new();
    let profiles = join_outline_segments(curves, &mut warnings);
    assert_eq!(profiles.len(), 1, "{warnings:?}");
    assert!(profiles[0].segs.len() == 3, "the bridge is gone: {:?}", profiles[0].segs);
    assert!(profiles[0].segs.iter().all(|s| s.length() > OUTLINE_MIN_EDGE), "{profiles:?}");
    let mut board = parse_kicad_board(b"(kicad_pcb)", "gap.kicad_pcb").unwrap();
    board.outline_profiles = profiles;
    let (bodies, holes_lost, _) = board_bodies(&board, 1.6, false).unwrap();
    assert!(!bodies.is_empty() && !holes_lost);
}

#[test]
fn arcs_whose_circles_cross_only_far_away_keep_their_short_piece() {
    // Two arcs on nearly the same circle (centres a nanometre* apart) end a millionth of a
    // millimetre apart at x = 10, but their circles cross only near (0, ±10): no meeting point
    // is local to the gap, so the short bridge stays, the kernel refuses the profile, and the
    // board arrives as the mesh it used to.
    let curves = vec![
        Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::FRAC_PI_2 },
        Seg2::Arc { center: Vec2::new(0.000001, 0.0), radius: 10.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 },
        Seg2::Line { a: Vec2::new(0.000001, 10.0), b: Vec2::new(0.0, -10.0) },
    ];
    let mut warnings = Vec::new();
    let profiles = join_outline_segments(curves, &mut warnings);
    assert_eq!(profiles.len(), 1, "{warnings:?}");
    // The bridge over the gap is still there, and nothing was welded to a far crossing.
    assert!(profiles[0].segs.iter().any(|s| s.length() <= OUTLINE_MIN_EDGE), "{profiles:?}");
    let mut board = parse_kicad_board(b"(kicad_pcb)", "remote.kicad_pcb").unwrap();
    board.outline_profiles = profiles;
    assert!(board_bodies(&board, 1.6, false).is_err(), "the kernel refuses the profile, as before");
}

#[test]
fn a_board_file_with_a_nanometre_sliver_in_its_outline_opens_as_a_solid() {
    // The same tab as KiCad writes it. The board's substrate is one solid, not the mesh the
    // kernel's refusal used to leave.
    let source = r#"(kicad_pcb (general (thickness 1.6))
      (gr_arc (start -10 10) (mid -2.928932 7.071068) (end 0 0) (layer "Edge.Cuts"))
      (gr_line (start 0 0) (end 0 0.000009) (layer "Edge.Cuts"))
      (gr_arc (start 0 0.000009) (mid 8.786797 -21.213203) (end 30 -30) (layer "Edge.Cuts"))
      (gr_line (start 30 -30) (end -10 10) (layer "Edge.Cuts")))"#;
    let board = parse_kicad_board(source.as_bytes(), "tab.kicad_pcb").unwrap();
    assert!(board.warnings.is_empty(), "{:?}", board.warnings);
    assert_eq!(board.outline_profiles.len(), 1);
    let (bodies, holes_lost, _) = board_bodies(&board, board.thickness, false).unwrap();
    assert!(!bodies.is_empty() && !holes_lost);
    let measured = bodies.iter().map(|b| solidcraft_kernel::measure(b).unwrap().volume).sum::<f64>();
    // The tab's area is 228.318530 mm² (two tangent-arc flanks and a closing line), so 1.6 mm thick.
    assert!((measured - 365.309648).abs() < 1e-2, "{measured}");
}

#[test]
fn many_edge_circles_exceed_the_polyline_budget() {
    let mut source = String::from("(kicad_pcb");
    // A radius-100 circle needs over 700 chords at 0.001 mm tolerance:
    // 1,000 circles exceed the 500,000 point budget with a small input.
    for i in 0..1000 {
        source.push_str(&format!(r#"(gr_circle (center {} 0) (end {} 0) (layer "Edge.Cuts"))"#, i * 300, i * 300 + 100));
    }
    source.push(')');
    let error = parse_kicad_board(source.as_bytes(), "many.kicad_pcb").unwrap_err();
    assert!(error.to_string().contains("Edge.Cuts polyline points"), "{error}");
}

#[test]
fn outline_strokes_charge_the_segment_limit_before_appending() {
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(1.0, 0.0) };
    let mut out = vec![line; MAX_OUTLINE_SEGMENTS - 2];
    let stroke = KicadStroke {
        circular: None,
        outline: None,
        layer: "Edge.Cuts".into(),
        points: vec![[0.0, 0.0], [2.0, 1.0], [3.0, 4.0]],
        closed: true,
        filled: false,
        width: 0.1,
    };
    let m = board_to_world();
    let error = push_stroke_segments(&stroke, &m, &mut out).unwrap_err();
    assert!(error.to_string().contains("Edge.Cuts segments"));
    assert_eq!(out.len(), MAX_OUTLINE_SEGMENTS - 2);
    let open = KicadStroke { closed: false, ..stroke };
    push_stroke_segments(&open, &m, &mut out).unwrap();
    assert_eq!(out.len(), MAX_OUTLINE_SEGMENTS);
    assert_eq!(
        &out[MAX_OUTLINE_SEGMENTS - 2..],
        &[Seg2::Line { a: Vec2::ZERO, b: Vec2::new(2.0, -1.0) }, Seg2::Line { a: Vec2::new(2.0, -1.0), b: Vec2::new(3.0, -4.0) },]
    );
    assert!(push_stroke_segments(&open, &m, &mut out).is_err());
    assert_eq!(out.len(), MAX_OUTLINE_SEGMENTS);
    for circular in [vec![[0.0, 0.0], [1.0, 0.0]], vec![[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]]] {
        let curved = KicadStroke { circular: Some(circular), ..open.clone() };
        let mut expected = Vec::new();
        push_stroke_segments(&curved, &m, &mut expected).unwrap();
        assert!(!expected.is_empty());
        let mut limited = vec![line; MAX_OUTLINE_SEGMENTS - expected.len() + 1];
        let before = limited.len();
        assert!(push_stroke_segments(&curved, &m, &mut limited).is_err());
        assert_eq!(limited.len(), before);
        limited.pop();
        push_stroke_segments(&curved, &m, &mut limited).unwrap();
        assert_eq!(limited.len(), MAX_OUTLINE_SEGMENTS);
        assert_eq!(&limited[MAX_OUTLINE_SEGMENTS - expected.len()..], expected.as_slice());
    }
    let exact = Loop2::polygon(&[Vec2::ZERO, Vec2::new(2.0, 1.0), Vec2::new(3.0, 4.0)]);
    let rounded = KicadStroke { outline: Some(exact), ..open };
    let mut limited = vec![line; MAX_OUTLINE_SEGMENTS - 2];
    assert!(push_stroke_segments(&rounded, &m, &mut limited).is_err());
    assert_eq!(limited.len(), MAX_OUTLINE_SEGMENTS - 2);
}

/// A board that is a link beside its project, in the other case: the folder's listing holds
/// regular files only, so the board is found by opening each name, as before the listing.
#[cfg(unix)]
#[test]
fn a_project_finds_its_board_through_a_link() {
    let dir = std::env::temp_dir().join(format!("solidcraft-kicad-project-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("real.kicad_pcb"), "(kicad_pcb)").unwrap();
    std::fs::write(dir.join("demo.kicad_pro"), "{}").unwrap();
    std::os::unix::fs::symlink(dir.join("real.kicad_pcb"), dir.join("demo.KICAD_PCB")).unwrap();
    let found = kicad_board_path(&dir.join("demo.kicad_pro")).unwrap();
    if dir.join("DEMO.KICAD_PRO").exists() {
        // A disk that ignores case (macOS) opens the link under either name, so the name in the
        // project's own case, tried first, finds it: the same board.
        assert_eq!(found, dir.join("demo.kicad_pcb"));
        assert_eq!(std::fs::read_to_string(&found).unwrap(), "(kicad_pcb)");
    } else {
        assert_eq!(found, dir.join("demo.KICAD_PCB"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// Inline stackups reproduce the CC0 export measurements, in mm, without board files.
fn exact_stack_board(rows: &[(&str, f64)], general: f64) -> String {
    let layers = rows.iter().map(|(name, t)| format!("(layer \"{name}\" (thickness {t}))")).collect::<String>();
    let tracks = rows
        .iter()
        .filter(|(name, _)| name.ends_with(".Cu"))
        .map(|(name, _)| format!("(segment (start 2 2) (end 8 2) (width 0.3) (layer \"{name}\"))"))
        .collect::<String>();
    format!(
        "(kicad_pcb (version 20240108) (general (thickness {general})) (setup (stackup {layers}))
        (gr_rect (start 0 0) (end 10 10) (layer \"Edge.Cuts\") (width 0.05)) {tracks})"
    )
}

fn exact_stack_meshes(source: &str, exact: bool, thickness: Option<f64>) -> (Vec<solidcraft_doc::MeshData>, Vec<String>) {
    let options = KicadOptions {
        stackup_exact: exact,
        thickness,
        copper: KicadCopper::Mesh,
        representation: KicadRepresentation::Mesh,
        components: false,
        silkscreen: false,
        ..Default::default()
    };
    let imported = read_kicad(source.as_bytes(), "stack.kicad_pcb", &options, &mut |_| Err("unused".into())).unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = imported.feature.kind else { panic!("mesh import") };
    (meshes, imported.feature.warnings)
}

fn assert_stack_band(meshes: &[solidcraft_doc::MeshData], name: &str, expected: (f64, f64)) {
    let got = z_range(meshes.iter().find(|m| m.name == name).unwrap());
    assert!((got.0 - expected.0).abs() <= 0.001 && (got.1 - expected.1).abs() <= 0.001, "{name}: {got:?}, expected {expected:?}");
}

const EXACT_FOUR: &[(&str, f64)] =
    &[("F.Cu", 0.035), ("dielectric 1", 0.15), ("In1.Cu", 0.035), ("dielectric 2", 1.0), ("In2.Cu", 0.0175), ("dielectric 3", 0.25), ("B.Cu", 0.035)];

#[test]
fn exact_stackup_substrate_and_outer_foil_follow_measured_dimensions() {
    // D excludes outer foils and masks; a general 1.6 with a total 1.2 gives D=1.11.
    for (rows, general, d, front) in [
        (EXACT_FOUR, 1.5425, 1.4525, 0.035),
        (&[("F.Cu", 0.07), ("dielectric 1", 1.5), ("B.Cu", 0.035)][..], 1.625, 1.5, 0.07),
        (&[("F.Cu", 0.035), ("dielectric 1", 1.11), ("B.Cu", 0.035)][..], 1.6, 1.11, 0.035),
    ] {
        let (meshes, warnings) = exact_stack_meshes(&exact_stack_board(rows, general), true, None);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_stack_band(&meshes, "Copper F.Cu", (d, d + front));
        assert_stack_band(&meshes, "Copper B.Cu", (-0.035, 0.0));
        assert!((z_range(&meshes[0]).1 - d).abs() < 0.001);
    }
    let (meshes, _) = exact_stack_meshes(&exact_stack_board(EXACT_FOUR, 1.5425), true, Some(2.0));
    assert!((z_range(&meshes[0]).1 - 2.0).abs() < 0.001);
    assert_stack_band(&meshes, "Copper In2.Cu", (0.25, 0.2675));
}

#[test]
fn exact_stackup_inner_bottoms_are_absolute_measured_bands() {
    let six = &[
        ("F.Cu", 0.035),
        ("dielectric 1", 0.1),
        ("In1.Cu", 0.0175),
        ("dielectric 2", 0.3),
        ("In2.Cu", 0.035),
        ("dielectric 3", 0.15),
        ("In3.Cu", 0.035),
        ("dielectric 4", 0.5),
        ("In4.Cu", 0.0175),
        ("dielectric 5", 0.12),
        ("B.Cu", 0.035),
    ];
    for (rows, general, d, bands) in [
        (EXACT_FOUR, 1.5425, 1.4525, vec![(1, 1.2675, 1.3025), (2, 0.25, 0.2675)]),
        (&six[..], 1.365, 1.275, vec![(1, 1.1575, 1.175), (2, 0.8225, 0.8575), (3, 0.6375, 0.6725), (4, 0.12, 0.1375)]),
    ] {
        // Sum bottom-up: each dielectric plus each inner foil below the chosen foil.
        let (meshes, warnings) = exact_stack_meshes(&exact_stack_board(rows, general), true, None);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!((z_range(&meshes[0]).1 - d).abs() < 0.001);
        assert_stack_band(&meshes, "Copper F.Cu", (d, d + 0.035));
        assert_stack_band(&meshes, "Copper B.Cu", (-0.035, 0.0));
        for (n, lo, hi) in bands {
            assert_stack_band(&meshes, &format!("Copper In{n}.Cu"), (lo, hi));
        }
    }
}

#[test]
fn exact_stackup_keeps_inner_foils_inside_a_thinner_typed_board() {
    // In1 lies at 1.2675 to 1.3025 in the 1.4525 stackup; In2 has room in all but the last.
    for (typed, in1) in [(1.3, (1.265, 1.3)), (1.0, (0.965, 1.0))] {
        let (meshes, warnings) = exact_stack_meshes(&exact_stack_board(EXACT_FOUR, 1.5425), true, Some(typed));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!((z_range(&meshes[0]).1 - typed).abs() < 0.001);
        assert_stack_band(&meshes, "Copper In1.Cu", in1);
        assert_stack_band(&meshes, "Copper In2.Cu", (0.25, 0.2675));
    }
    // With no room for both foils, one beside the other, they are left out with a warning.
    let (meshes, warnings) = exact_stack_meshes(&exact_stack_board(EXACT_FOUR, 1.5425), true, Some(0.05));
    assert!(!meshes.iter().any(|m| m.name.starts_with("Copper In")));
    assert!(warnings.iter().any(|w| w.contains("do not fit")), "{warnings:?}");
}

#[test]
fn exact_stackup_says_nothing_of_a_fallback_thickness_it_does_not_use() {
    let source = exact_stack_board(EXACT_FOUR, 5000.0);
    let (meshes, warnings) = exact_stack_meshes(&source, true, None);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!((z_range(&meshes[0]).1 - 1.4525).abs() < 0.001);
    let (meshes, warnings) = exact_stack_meshes(&source, false, None);
    assert!(warnings.iter().any(|w| w.contains("so 1.6 mm is used")), "{warnings:?}");
    assert!((z_range(&meshes[0]).1 - 1.6).abs() < 0.001);
}

#[test]
fn exact_stackup_invalid_input_falls_back_once_with_a_reason() {
    for (stack, reason) in [
        ("", "no setup stackup"),
        ("(setup (stackup (layer F.Cu) (layer dielectric) (layer B.Cu)))", "missing thickness"),
        ("(setup (stackup (layer F.Cu) (layer dielectric (thickness 1) addsublayer) (layer B.Cu)))", "sublayers"),
        ("(setup (stackup (layer F.Cu) (layer dielectric (thickness bad)) (layer B.Cu)))", "unreadable"),
        ("(setup (stackup (layer F.Cu) (layer dielectric (thickness -1)) (layer B.Cu)))", "out of range"),
        ("(setup (stackup (layer F.Cu) (layer dielectric (thickness 0)) (layer B.Cu)))", "zero"),
    ] {
        let source = format!("(kicad_pcb (general (thickness 1.6)) {stack})");
        let off = parse_kicad_board(source.as_bytes(), "b.kicad_pcb").unwrap();
        let on = parse_kicad_board_with(source.as_bytes(), "b.kicad_pcb", KicadOptions { stackup_exact: true, ..Default::default() }).unwrap();
        assert_eq!(on.thickness, off.thickness);
        assert_eq!(on.inner_layers, off.inner_layers);
        assert_eq!(on.warnings.len(), off.warnings.len() + 1);
        assert!(on.warnings.last().unwrap().contains(reason), "{:?}", on.warnings);
    }
}

#[test]
fn exact_stackup_caps_individual_values_and_the_total() {
    for rows in [
        vec![("F.Cu", 0.035), ("dielectric 1", 2000.0), ("B.Cu", 0.035)],
        vec![("F.Cu", 0.035), ("dielectric 1", 600.0), ("dielectric 2", 600.0), ("B.Cu", 0.035)],
        vec![("F.Cu", 0.035), ("dielectric 1", f64::INFINITY), ("B.Cu", 0.035)],
    ] {
        let source = exact_stack_board(&rows, 1.6);
        let board = parse_kicad_board_with(source.as_bytes(), "b.kicad_pcb", KicadOptions { stackup_exact: true, ..Default::default() }).unwrap();
        assert_eq!(board.thickness, 1.6);
        assert!(board.warnings.iter().any(|w| w.contains("exact stackup ignored")));
    }
}

#[test]
fn exact_stackup_off_preserves_general_thickness_and_scaled_centres() {
    let (meshes, warnings) = exact_stack_meshes(&exact_stack_board(EXACT_FOUR, 1.5425), false, None);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!((z_range(&meshes[0]).1 - 1.5425).abs() < 0.001);
    assert_stack_band(&meshes, "Copper F.Cu", (1.5425, 1.5775));
    assert_stack_band(&meshes, "Copper B.Cu", (-0.035, 0.0));
    // Legacy centres use distance from the front divided by D, scaled by general T.
    let centre = 1.5425 * (1.0 - (0.15 + 0.035 / 2.0) / 1.4525);
    assert_stack_band(&meshes, "Copper In1.Cu", (centre - 0.0175, centre + 0.0175));
}

fn solder_mask_source(items: &str) -> String {
    format!(
        r#"(kicad_pcb (general (thickness 1.6))
        (gr_rect (start 0 0) (end 50 30) (layer "Edge.Cuts")) {items})"#
    )
}

fn solder_mask_import(items: &str, holes: KicadHoles) -> KicadImport {
    let source = solder_mask_source(items);
    let options = KicadOptions {
        solder_mask: KicadSolderMask::Mesh,
        copper: KicadCopper::None,
        components: false,
        silkscreen: false,
        holes,
        ..Default::default()
    };
    let mut load = |_: &str| Err("not used".to_string());
    read_kicad(source.as_bytes(), "mask.kicad_pcb", &options, &mut load).unwrap()
}

// Preserve the strict geometric checks on analytic regions. Verify the displayed mesh
// separately: each circular chord's lost area is bounded by arc length * chord tolerance.
fn solder_mask_analytic_opening(items: &str, holes: KicadHoles, layer: &str, imported: &KicadImport) -> f64 {
    let options = KicadOptions { solder_mask: KicadSolderMask::Mesh, holes, ..Default::default() };
    let mut board = parse_kicad_board_with(solder_mask_source(items).as_bytes(), "mask.kicad_pcb", options).unwrap();
    keep_holes(&mut board, holes);
    let base = regions_from_loops_noted(outline_loops(&board).unwrap(), Some(&board.drills), &mut Vec::new());
    let side = usize::from(layer == "B.Mask");
    let (regions, skipped) = solder_mask_regions(&board, &base, side, layer).unwrap();
    assert_eq!(skipped, 0);
    let analytic = 1500.0 - regions.iter().map(|r| r.area()).sum::<f64>();
    let sampling_bound: f64 = regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(r.holes.iter()))
        .flat_map(|l| &l.segs)
        .map(|segment| match segment {
            Seg2::Arc { radius, sweep, .. } => radius.abs() * sweep.abs() * CURVE_TOLERANCE,
            _ => 0.0,
        })
        .sum();
    let mesh = 1500.0 - layer_area(imported, &format!("Solder mask {layer}"), 0.01);
    assert!((mesh - analytic).abs() <= sampling_bound + 1e-6, "{layer}: mesh {mesh}, analytic {analytic}, sampling bound {sampling_bound}");
    println!("{layer}: analytic opening {analytic:.12} mm², mesh {mesh:.12} mm², sampling bound {sampling_bound:.12} mm²");
    analytic
}

#[test]
fn solder_mask_shapes_match_the_cc0_k10_opening_measurements() {
    // Our CC0 k10-mask-shapes README records KiCad 10.0.8 polygon areas in mm².
    // Curves are faceted inside their analytic boundary. Straight fills also have exact
    // hand-derived areas: L = 10*3 + 3*4 = 42; triangle = 5*6/2 = 15; rectangle = 4*3 = 12.
    let cases = [
        (
            "L",
            r#"(gr_poly (pts (xy 5 5) (xy 15 5) (xy 15 8) (xy 8 8) (xy 8 12) (xy 5 12)) (stroke (width 0)) (fill yes) (layer "F.Mask"))"#,
            "F.Mask",
            42.0,
            Some(42.0),
        ),
        (
            "rectangle",
            r#"(gr_rect (start 20 5) (end 28 12) (stroke (width 0.2)) (fill yes) (layer "F.Mask"))"#,
            "F.Mask",
            59.0312,
            Some(56.0 + 30.0 * 0.1 + std::f64::consts::PI * 0.01),
        ),
        ("disc", r#"(gr_circle (center 36 8.5) (end 39 8.5) (stroke (width 0.2)) (fill yes) (layer "F.Mask"))"#, "F.Mask", 30.1843, None),
        (
            "triangle",
            r#"(gr_poly (pts (xy 42 4) (xy 47 4) (xy 44.5 10)) (stroke (width 0)) (fill yes) (layer "B.Mask"))"#,
            "B.Mask",
            15.0,
            Some(15.0),
        ),
        ("line", r#"(gr_line (start 5 16) (end 15 16) (stroke (width 0.5)) (layer "F.Mask"))"#, "F.Mask", 5.1959, None),
        ("arc", r#"(gr_arc (start 20 20) (mid 22 18) (end 24 20) (stroke (width 0.4)) (layer "F.Mask"))"#, "F.Mask", 2.6354, None),
        ("ring", r#"(gr_circle (center 30 20) (end 32 20) (stroke (width 0.3)) (fill no) (layer "F.Mask"))"#, "F.Mask", 3.7639, None),
        (
            "flipped footprint",
            r#"(footprint "test:Shapes" (layer "B.Cu") (at 40 22 150)
          (fp_poly (pts (xy -2 1.5) (xy 2 1.5) (xy 2 -1.5) (xy -2 -1.5)) (stroke (width 0)) (fill yes) (layer "B.Mask")))"#,
            "B.Mask",
            12.0,
            Some(12.0),
        ),
    ];
    for (name, items, side, measured, exact) in cases {
        let imported = solder_mask_import(items, KicadHoles::None);
        let opening = solder_mask_analytic_opening(items, KicadHoles::None, side, &imported);
        assert!((opening - measured).abs() <= measured * 0.001, "{name}: opening {opening}, measured {measured}");
        if let Some(exact) = exact {
            assert!((opening - exact).abs() < 0.001, "{name}: opening {opening}, exact {exact}");
        }
    }
}

#[test]
fn solder_mask_pad_margin_has_round_corners_and_preserves_precedence() {
    // Expansion of a 1×2 rectangle by r: A = 2 + perimeter*r + pi*r².
    // Erosion by 0.1 leaves a 0.8×1.8 rectangle. Explicit zero overrides inheritance.
    for (footprint, pad, margin) in [
        ("", "", 0.3),
        ("(solder_mask_margin 0.2)", "", 0.2),
        ("(solder_mask_margin 0.2)", "(solder_mask_margin 0.1)", 0.1),
        ("(solder_mask_margin 0.2)", "(solder_mask_margin 0)", 0.0),
        ("(solder_mask_margin 0.2)", "(solder_mask_margin -0.1)", -0.1),
    ] {
        let items = format!(
            r#"(setup (pad_to_mask_clearance 0.3))
          (footprint "test:Pad" (layer "F.Cu") (at 10 10) {footprint}
            (pad "1" smd rect (at 0 0) (size 1 2) (layers "F.Cu" "*.Mask") {pad}))"#
        );
        let imported = solder_mask_import(&items, KicadHoles::None);
        let exact = if margin < 0.0 { 0.8 * 1.8 } else { 2.0 + 6.0 * margin + std::f64::consts::PI * margin * margin };
        for side in ["F.Mask", "B.Mask"] {
            let opening = solder_mask_analytic_opening(&items, KicadHoles::None, side, &imported);
            assert!((opening - exact).abs() < 0.001, "{side}, margin {margin}: {opening} vs {exact}");
        }
    }
}

#[test]
fn solder_mask_vias_use_the_setup_and_each_sides_override() {
    // With holes off, front opens two discs and back one, all radius 0.6 mm.
    // With holes on, tented vias additionally lose only their radius 0.3 mm drill.
    let items = r#"(setup (tenting (front no) (back yes)))
      (via (at 4 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu"))
      (via (at 10 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu") (tenting (front yes) (back no)))
      (via (at 16 5) (size 1.2) (drill 0.6) (layers "F.Cu" "B.Cu"))"#;
    for holes in [KicadHoles::None, KicadHoles::All] {
        let imported = solder_mask_import(items, holes);
        for (side, open, tented) in [("F.Mask", 2.0, 1.0), ("B.Mask", 1.0, 2.0)] {
            let exact = std::f64::consts::PI * (open * 0.36 + if holes == KicadHoles::All { tented * 0.09 } else { 0.0 });
            let opening = solder_mask_analytic_opening(items, holes, side, &imported);
            assert!((opening - exact).abs() < 0.005, "{holes:?} {side}: {opening} vs {exact}");
        }
    }
}

#[test]
fn solder_mask_is_closed_on_both_sides_and_uses_the_board_colour() {
    let imported = solder_mask_import(r#"(gr_rect (start 20 10) (end 25 15) (layer "Edge.Cuts"))"#, KicadHoles::None);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
    for side in ["F.Mask", "B.Mask"] {
        let mesh = meshes.iter().find(|mesh| mesh.name == format!("Solder mask {side}")).unwrap();
        let positions: Vec<Vec3> = mesh.positions.as_chunks::<3>().0.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        let triangles = mesh.triangles.as_chunks::<3>().0.to_vec();
        let body = solidcraft_kernel::mesh_body(&positions, &triangles).unwrap();
        assert_eq!(mesh.color, Some(DEFAULT_BOARD_COLOR));
        assert!(body.is_closed_mesh(), "{side}");
        // Both coats lose the 5×5 mm board cutout and are 0.01 mm thick.
        assert!((solidcraft_kernel::measure(&body).unwrap().volume - 14.75).abs() < 1e-6);
    }
}

#[test]
fn solder_mask_default_is_identical_to_explicit_none() {
    assert_eq!(KicadOptions::default().solder_mask, KicadSolderMask::None);
    let source = BOARD.replace(
        "(general (thickness 1.6))",
        r#"(general (thickness 1.6))
      (gr_rect (start 2 2) (end 4 4) (layer "F.Mask") (fill yes) (stroke (width 0)))"#,
    );
    let mut load = |_: &str| Err("not used".to_string());
    let default = read_kicad(source.as_bytes(), "default.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    let none = KicadOptions { solder_mask: KicadSolderMask::None, ..Default::default() };
    let explicit = read_kicad(source.as_bytes(), "default.kicad_pcb", &none, &mut load).unwrap();
    let baseline = read_kicad(BOARD.as_bytes(), "default.kicad_pcb", &KicadOptions::default(), &mut load).unwrap();
    assert_eq!(default.feature.kind, baseline.feature.kind, "ignored mask graphics leave all existing bodies unchanged");
    assert_eq!(default.feature.kind, explicit.feature.kind);
    assert_eq!(default.feature.body_names, explicit.feature.body_names);
    assert_eq!(default.feature.warnings, explicit.feature.warnings);
    assert_eq!(default.board_step, explicit.board_step);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &default.feature.kind else { panic!("expected a mesh import") };
    assert!(meshes.iter().all(|mesh| !mesh.name.starts_with("Solder mask")));
}

#[test]
fn solder_mask_minimum_web_width_is_reported_once_without_changing_openings() {
    // The two 1×2 mm openings stay separate. The setup's minimum web rule is unmeasured,
    // so it must not fill their 0.1 mm gap or change their combined 4 mm² area.
    let items = r#"(setup (solder_mask_min_width 0.5))
      (footprint "test:Pads" (layer "F.Cu") (at 10 10)
        (pad "1" smd rect (at 0 0) (size 1 2) (layers "F.Cu" "F.Mask"))
        (pad "2" smd rect (at 1.1 0) (size 1 2) (layers "F.Cu" "F.Mask")))"#;
    let imported = solder_mask_import(items, KicadHoles::None);
    assert_eq!(imported.feature.warnings.iter().filter(|warning| warning.contains("solder_mask_min_width")).count(), 1);
    assert!((solder_mask_analytic_opening(items, KicadHoles::None, "F.Mask", &imported) - 4.0).abs() < 0.001);
}

#[test]
fn solder_mask_stackup_depth_and_measured_outer_faces_do_not_share_copper_planes() {
    for depth in [0.01, 0.015, 0.02] {
        let items = format!(
            r#"(setup (stackup
          (layer "F.Mask" (type "Top Solder Mask") (thickness {depth}))
          (layer "B.Mask" (type "Bottom Solder Mask") (thickness {depth}))))"#
        );
        let imported = solder_mask_import(&items, KicadHoles::None);
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &imported.feature.kind else { panic!("expected a mesh import") };
        for side in ["F.Mask", "B.Mask"] {
            let mesh = meshes.iter().find(|mesh| mesh.name == format!("Solder mask {side}")).unwrap();
            let (low, high) = z_range(mesh);
            assert!((high - low - depth).abs() < 1e-12, "{side}: {low}..{high}, thickness {depth}");
            // Our measured STEP face is 0.015 mm beyond the 0.035 mm foil.
            // The importer keeps its existing 1.6 mm substrate; a one-nanometre separation avoids
            // coplanar faces when the inward coat face reaches foil or proud pad height.
            let outer = if side == "F.Mask" { high } else { low };
            let measured = if side == "F.Mask" { 1.6 + 0.035 + 0.015 } else { -0.035 - 0.015 };
            assert!((outer - measured).abs() < 2e-6, "{side}: outer {outer} vs measured {measured}");
            for copper in if side == "F.Mask" { [1.6 + 0.035, 1.6 + 0.04] } else { [-0.035, -0.04] } {
                assert!((low - copper).abs() > 1e-9 && (high - copper).abs() > 1e-9, "{side}: {low}..{high} shares copper plane {copper}");
            }
        }
    }
}

#[test]
fn solder_mask_keeps_three_thousand_round_pad_openings_on_both_faces() {
    let mut source = String::from(
        r#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 61 51) (layer "Edge.Cuts"))
      (footprint "test:Grid" (layer "F.Cu") (at 0 0)"#,
    );
    for row in 0..50 {
        for column in 0..60 {
            source.push_str(&format!(
                r#"(pad "{}" smd circle (at {} {}) (size 0.5 0.5) (layers "F.Cu" "*.Mask"))"#,
                row * 60 + column,
                column + 1,
                row + 1
            ));
        }
    }
    source.push_str("))");
    let options = KicadOptions {
        solder_mask: KicadSolderMask::Mesh,
        copper: KicadCopper::None,
        components: false,
        silkscreen: false,
        holes: KicadHoles::None,
        ..Default::default()
    };
    // Check the analytic arrangement too: every isolated pad remains a distinct hole.
    let board = parse_kicad_board_with(source.as_bytes(), "grid.kicad_pcb", options.clone()).unwrap();
    let base = regions_from_loops_noted(outline_loops(&board).unwrap(), None, &mut Vec::new());
    for (side, layer) in ["F.Mask", "B.Mask"].into_iter().enumerate() {
        let (regions, skipped) = solder_mask_regions(&board, &base, side, layer).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(regions.iter().map(|r| r.holes.len()).sum::<usize>(), 3000);
        let opening = 61.0 * 51.0 - regions.iter().map(|r| r.area()).sum::<f64>();
        assert!((opening - 3000.0 * std::f64::consts::PI / 16.0).abs() < 1e-7, "{layer}: {opening}");
        println!("3000 pads {layer}: analytic opening {opening:.12} mm², expected {:.12} mm², holes 3000", 3000.0 * std::f64::consts::PI / 16.0);
    }
    let mut load = |_: &str| Err("not used".to_string());
    let imported = read_kicad(source.as_bytes(), "grid.kicad_pcb", &options, &mut load).unwrap();
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
    // 60*50 disjoint discs, radius 0.25: exact opening = 3000*pi/16 mm².
    // Inscribed chords within tolerance t can lose at most the radial band's area:
    // 3000*pi*(r²-(r-t)²). This bound comes from geometry, not the measured mesh.
    let exact = 3000.0 * std::f64::consts::PI * 0.25_f64.det_powi(2);
    let sampling_bound = 3000.0 * std::f64::consts::PI * (0.25_f64.det_powi(2) - (0.25 - CURVE_TOLERANCE).det_powi(2));
    for side in ["F.Mask", "B.Mask"] {
        let opening = 61.0 * 51.0 - layer_area(&imported, &format!("Solder mask {side}"), 0.01);
        assert!(opening <= exact + 1e-6 && exact - opening <= sampling_bound, "{side}: opening {opening}, exact {exact}, bound {sampling_bound}");
        println!("3000 pads {side}: mesh opening {opening:.12} mm², exact {exact:.12} mm², sampling bound {sampling_bound:.12} mm²");
    }
}

#[test]
fn solder_mask_unions_a_row_of_touching_openings_and_clips_an_edge_opening() {
    // Three 2*2 squares at x=10,11,12 unite to a 4*2 rectangle (8 mm²).
    // The 2*2 square centred on x=0 loses its outside half, opening another 2 mm².
    let items = r#"(footprint "test:Row" (layer "F.Cu") (at 0 10)
      (pad "1" smd rect (at 10 0) (size 2 2) (layers "F.Cu" "*.Mask"))
      (pad "2" smd rect (at 11 0) (size 2 2) (layers "F.Cu" "*.Mask"))
      (pad "3" smd rect (at 12 0) (size 2 2) (layers "F.Cu" "*.Mask"))
      (pad "4" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "*.Mask")))"#;
    let imported = solder_mask_import(items, KicadHoles::None);
    assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
    for side in ["F.Mask", "B.Mask"] {
        let opening = 1500.0 - layer_area(&imported, &format!("Solder mask {side}"), 0.01);
        assert!((opening - 10.0).abs() < 1e-6, "{side}: {opening}");
        println!("overlap row and edge {side}: opening {opening:.12} mm², expected 10 mm²");
    }
}

#[test]
fn solder_mask_accepts_solid_and_yes_fills_on_board_and_footprint_graphics() {
    // Every filled 2*3 rectangle opens exactly 6 mm²; zero stroke contributes no area.
    for fill in ["solid", "yes"] {
        for footprint in [false, true] {
            let shape = if footprint { "fp_rect" } else { "gr_rect" };
            let graphic = format!(r#"({shape} (start 5 5) (end 7 8) (stroke (width 0)) (fill {fill}) (layer "F.Mask"))"#);
            let items = if footprint { format!(r#"(footprint "test:Fill" (layer "F.Cu") (at 0 0) {graphic})"#) } else { graphic };
            let imported = solder_mask_import(&items, KicadHoles::None);
            assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
            let opening = 1500.0 - layer_area(&imported, "Solder mask F.Mask", 0.01);
            assert!((opening - 6.0).abs() < 1e-6, "{fill}, footprint {footprint}: {opening}");
            println!("fill {fill}, footprint {footprint}: opening {opening:.12} mm², expected 6 mm²");
        }
    }
}

#[test]
fn solder_mask_omits_disabled_drills_but_keeps_their_pad_openings() {
    // A tented plated pad has no mask opening unless its drill is kept.
    // An explicitly open 2*2 pad opens 4 mm² even when its 1 mm drill is omitted.
    for open in [false, true] {
        let layers = if open { r#""*.Cu" "*.Mask""# } else { r#""*.Cu""# };
        let items = format!(
            r#"(footprint "test:Plated" (layer "F.Cu") (at 10 10)
          (pad "1" thru_hole rect (at 0 0) (size 2 2) (drill 1) (layers {layers})))"#
        );
        for holes in [KicadHoles::None, KicadHoles::Mounting, KicadHoles::Pads, KicadHoles::All] {
            let imported = solder_mask_import(&items, holes);
            assert!(imported.feature.warnings.is_empty(), "{:?}", imported.feature.warnings);
            let expected = if open {
                4.0
            } else if matches!(holes, KicadHoles::Pads | KicadHoles::All) {
                std::f64::consts::PI * 0.25
            } else {
                0.0
            };
            for side in ["F.Mask", "B.Mask"] {
                let opening = 1500.0 - layer_area(&imported, &format!("Solder mask {side}"), 0.01);
                // The circular drill's chords stay within CURVE_TOLERANCE of radius 0.5.
                let tolerance = if expected > 0.0 && !open { std::f64::consts::PI * (0.25 - (0.5 - CURVE_TOLERANCE).det_powi(2)) } else { 1e-6 };
                assert!((opening - expected).abs() <= tolerance, "{side}, {holes:?}, open {open}: {opening} vs {expected}");
            }
        }
    }
}

#[test]
fn solder_mask_kernel_offset_and_path_buffer_preserve_analytic_areas() {
    let region =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 2.0), Vec2::new(0.0, 2.0)]), holes: Vec::new() };
    let grown = solidcraft_kernel::offset_planar_regions(std::slice::from_ref(&region), 0.1).unwrap();
    // Steiner's formula: area + perimeter*r + pi*r² = 2 + 0.6 + pi*0.01.
    let area: f64 = grown.iter().map(|r| r.area()).sum();
    let exact = 2.6 + std::f64::consts::PI * 0.01;
    assert!((area - exact).abs() < 1e-8, "offset: {area} vs {exact}");
    let shrunk = solidcraft_kernel::offset_planar_regions(&[region], -0.1).unwrap();
    assert!((shrunk.iter().map(|r| r.area()).sum::<f64>() - 0.8 * 1.8).abs() < 1e-8);
    let line = [Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(2.0, 0.0) }];
    let buffered = solidcraft_kernel::buffer_planar_path(&line, 0.1).unwrap();
    // A 2*0.2 strip and two half-discs of radius 0.1.
    let area: f64 = buffered.iter().map(|r| r.area()).sum();
    let exact = 0.4 + std::f64::consts::PI * 0.01;
    assert!((area - exact).abs() < 1e-8, "buffer: {area} vs {exact}");
    assert!(solidcraft_kernel::buffer_planar_path(&line, f64::NAN).is_err());
}

#[test]
fn exact_component_models_share_whole_coloured_bodies_and_mesh_placement() {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 2.0, 1.0)).unwrap().with_paint(Some(solidcraft_kernel::Paint {
        opacity: 1.0,
        faces: vec![solidcraft_kernel::FacePaint { face: 0, color: [0.0, 0.0, 1.0], opacity: 1.0, name: None }],
        name: None,
        layer: None,
    }));
    let step = solidcraft_kernel::step_export_bodies(
        &[solidcraft_kernel::ExportBody { name: "box".into(), body: &body, color: Some([1.0, 0.0, 0.0]) }],
        &Default::default(),
    )
    .unwrap();
    let source = br#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts"))
      (footprint "part" (layer "F.Cu") (at 5 5 90) (property "Reference" "U1")
        (model "part.step" (offset (xyz 1 2 3)) (rotate (xyz 0 0 90))))
      (footprint "part" (layer "B.Cu") (at 15 10 90) (property "Reference" "U2")
        (model "part.step" (offset (xyz 1 2 3)) (rotate (xyz 0 0 90)))))"#;
    let read = |mode| {
        let options = KicadOptions { component_bodies: mode, copper: KicadCopper::None, silkscreen: false, ..Default::default() };
        read_kicad(source, "board.kicad_pcb", &options, &mut |path| Ok(KicadModelFile { path: path.into(), bytes: step.as_bytes().to_vec() }))
            .unwrap()
    };
    let exact = read(KicadComponentBodies::Solid);
    let mesh = read(KicadOptions::default().component_bodies);
    assert!(mesh.component_steps.is_empty(), "the default still builds meshes");
    assert_eq!(exact.component_steps.len(), 1);
    assert_eq!(exact.plan.slots.len(), 1);
    assert_eq!(exact.plan.places.len(), 2);
    let imp = solidcraft_kernel::step_import_shared(exact.component_steps.values().next().unwrap()).unwrap();
    assert_eq!(imp.bodies.len(), 1, "face colours do not split the solid");
    assert!(imp.bodies[0].closed && !imp.bodies[0].body.is_mesh());
    assert!(imp.bodies[0].body.paint().unwrap().faces.iter().any(|f| f.color == [0.0, 0.0, 1.0]));
    // A 4 × 2 × 1 box has volume 8 mm³; a uniform factor 2 gives 64 mm³.
    assert!((solidcraft_kernel::measure(&imp.bodies[0].body).unwrap().volume - 8.0).abs() < 1e-6);
    let scaled = component_solid_step(&step, [2.0; 3]).unwrap();
    let scaled = solidcraft_kernel::step_import_shared(&scaled).unwrap();
    assert!((solidcraft_kernel::measure(&scaled.bodies[0].body).unwrap().volume - 64.0).abs() < 1e-6);
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &mesh.feature.kind else { panic!("mesh path") };
    for place in &exact.plan.places {
        let moved = solidcraft_kernel::transform_matrix(&imp.bodies[0].body, place.transform).unwrap();
        let bbox = solidcraft_kernel::measure(&moved).unwrap().bbox;
        let mesh_place = mesh.plan.places.iter().find(|p| p.name == place.name).unwrap();
        let points: Vec<_> = meshes
            .iter()
            .zip(&mesh.plan.bodies)
            .filter(|(_, slot)| **slot == Some(mesh_place.slot))
            .flat_map(|(m, _)| m.positions.as_chunks::<3>().0)
            .map(|p| solidcraft_doc::apply_point(&mesh_place.transform, Vec3::new(p[0], p[1], p[2])))
            .collect();
        for axis in 0..3 {
            let coord = |p: Vec3| [p.x, p.y, p.z][axis];
            let low = points.iter().copied().map(coord).fold(f64::INFINITY, f64::min);
            let high = points.iter().copied().map(coord).fold(f64::NEG_INFINITY, f64::max);
            assert!((coord(bbox.min) - low).abs() < 1e-6 && (coord(bbox.max) - high).abs() < 1e-6, "{bbox:?}, {low}..{high}");
        }
    }
}

#[test]
fn solid_component_option_keeps_vrml_and_nonuniform_step_as_meshes() {
    let source = br#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (layer "F.Cu") (at 5 5)
        (model "part.wrl") (model "part.step" (scale (xyz 1 2 3)))))"#;
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 2.0, 1.0)).unwrap();
    let step = solidcraft_kernel::step_export(&[&body], "").unwrap();
    let options = KicadOptions { component_bodies: KicadComponentBodies::Solid, copper: KicadCopper::None, silkscreen: false, ..Default::default() };
    let imported = read_kicad(source, "board.kicad_pcb", &options, &mut |path| {
        Ok(KicadModelFile {
            path: path.into(),
            bytes: if path.ends_with("wrl") { b"#VRML V2.0 utf8\nShape { geometry Box { size 2 2 2 } }".to_vec() } else { step.as_bytes().to_vec() },
        })
    })
    .unwrap();
    assert!(imported.component_steps.is_empty());
    assert_eq!(imported.plan.slots.len(), 2);
    assert_eq!(imported.feature.warnings.len(), 1, "{:?}", imported.feature.warnings);
    assert!(imported.feature.warnings[0].contains("non-uniform scale"));
}

#[test]
fn zipped_step_components_keep_their_exact_body() {
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 2.0, 1.0)).unwrap();
    let step = solidcraft_kernel::step_export(&[&body], "").unwrap();
    let source = br#"(kicad_pcb (general (thickness 1.6))
      (gr_rect (start 0 0) (end 20 10) (layer "Edge.Cuts"))
      (footprint "part" (at 5 5) (layer "F.Cu") (model "part.stpZ")))"#;
    let options = KicadOptions { component_bodies: KicadComponentBodies::Solid, copper: KicadCopper::None, silkscreen: false, ..Default::default() };
    let imported = read_kicad(source, "board.kicad_pcb", &options, &mut |path| Ok(KicadModelFile { path: path.into(), bytes: stpz(&step) })).unwrap();
    assert_eq!(imported.component_steps.len(), 1);
    let imp = solidcraft_kernel::step_import_shared(imported.component_steps.values().next().unwrap()).unwrap();
    // 4 × 2 × 1 mm, independent of the zip wrapper.
    assert!(imp.bodies[0].closed);
    assert!((solidcraft_kernel::measure(&imp.bodies[0].body).unwrap().volume - 8.0).abs() < 1e-6);
}

#[test]
fn embedded_step_components_keep_their_exact_body() {
    let source = embedded_board(&base64_wrapped(&packed_box_step()), "0123456789ABCDEF0123456789ABCDEF", "0123456789abcdef0123456789abcdef");
    let options = KicadOptions { component_bodies: KicadComponentBodies::Solid, copper: KicadCopper::None, silkscreen: false, ..Default::default() };
    let imported = read_kicad(source.as_bytes(), "board.kicad_pcb", &options, &mut |_| Err("embedded models need no disk lookup".into())).unwrap();
    assert_eq!(imported.component_steps.len(), 1);
    let imp = solidcraft_kernel::step_import_shared(imported.component_steps.values().next().unwrap()).unwrap();
    // The generated embedded box measures 10 × 20 × 30 mm: 6000 mm³.
    assert!(imp.bodies[0].closed && !imp.bodies[0].body.is_mesh());
    assert!((solidcraft_kernel::measure(&imp.bodies[0].body).unwrap().volume - 6000.0).abs() < 1e-6);
}
