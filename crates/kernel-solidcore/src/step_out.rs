//! STEP (ISO 10303-21) export of SolidCraft bodies: AP242 product structure, assemblies, names,
//! colours, layers, physical materials and the curves of sketches, written by solidcore-step
//! ([`solidcore_step::write::product`]) from each body's record, paint and material.

use solidcore_step::write::product::{self, Colour, ExportError, Material};

use solidcore_record::brep::Brep;

use crate::body::{Body, colour_name};
use crate::{KernelError, Result};

mod pmi;
pub use pmi::{
    PmiDatum, PmiDatumRef, PmiDimension, PmiEdge, PmiFace, PmiFit, PmiItem, PmiMaterial, PmiMeasured, PmiQualifier, PmiSize, PmiTolerance,
    PmiToleranceKind, PmiVertex, PmiZone, StepPmi,
};

/// A named, optionally coloured body to export (coordinates in its part's frame, mm).
pub type ExportBody<'a> = solidcraft_kernel_api::step_export::ExportBody<'a, Body>;
/// A part or assembly: its own bodies and placed child products.
pub type ExportProduct<'a> = solidcraft_kernel_api::step_export::ExportProduct<'a, Body>;
pub use solidcraft_kernel_api::step_export::{Ap242Edition, CurveSet, LengthUnit, SetCurve, StepExport, StepHeader, StepProductExport};

/// The header solidcore-step writes: SolidCraft as the program and system that wrote the file.
fn product_header(h: &StepHeader) -> product::Header {
    product::Header {
        part_number: h.part_number.clone(),
        revision: h.revision.clone(),
        file_name: h.file_name.clone(),
        time_stamp: h.time_stamp.clone(),
        author: h.author.clone(),
        organization: h.organization.clone(),
        description: if h.description.is_empty() { "SolidCraft model".into() } else { h.description.clone() },
        preprocessor_version: product::PREPROCESSOR.into(),
        originating_system: "SolidCraft".into(),
        edition: h.edition,
        length_unit: h.length_unit,
    }
}

/// The body as solidcore-step writes it: its record, its colour with the paint's opacity and
/// name, its faces' own colours, and its material ([`Body::material`]). A colour's name is
/// cleaned as an imported one is ([`colour_name`]).
fn export_body<'a>(b: &ExportBody<'a>) -> product::ExportBody<'a> {
    let paint = b.body.paint();
    let colour = |rgb: [f32; 3], opacity: f32, name: Option<&str>| Colour { rgb, opacity, name: name.and_then(colour_name).unwrap_or_default() };
    product::ExportBody {
        name: b.name.clone(),
        record: b.body.record(),
        color: b.color.map(|c| colour(c, paint.map_or(1.0, |p| p.opacity), paint.and_then(|p| p.name.as_deref()))),
        faces: paint.map(|p| p.faces.iter().map(|f| (f.face, colour(f.color, f.opacity, f.name.as_deref()))).collect()).unwrap_or_default(),
        layer: paint.and_then(|p| p.layer.clone()).unwrap_or_default(),
        material: b.body.material().map(|m| Material { name: m.name.clone(), density: m.density }),
    }
}

fn kernel_error(e: ExportError) -> KernelError {
    match e {
        ExportError::Body { .. } | ExportError::Curves { .. } | ExportError::Record { .. } => KernelError::Failed(e.to_string()),
        ExportError::Nothing
        | ExportError::BadReference
        | ExportError::Recursive
        | ExportError::NotRigid
        | ExportError::Colour { .. }
        | ExportError::Face { .. }
        | ExportError::Material { .. }
        | ExportError::NotFinite { .. } => KernelError::Invalid(e.to_string()),
    }
}

/// STEP text (AP242) for products with bodies and assembly placements; `root` is the top product.
/// A mesh body is refused before anything is written.
pub fn step_export_products(products: &[ExportProduct], root: usize, header: &StepHeader) -> Result<String> {
    step_export_products_with_curves(products, &[], root, header)
}

/// [`step_export_products`] with curves: `curves` holds each product's sets, in the product's
/// coordinates and in the order of `products` (a product past its end has none), so that a set is
/// at each place its product is. A product may have curves and no body.
pub fn step_export_products_with_curves(products: &[ExportProduct], curves: &[Vec<CurveSet>], root: usize, header: &StepHeader) -> Result<String> {
    let _span = solidcraft_profile::span("kernel", "step_export_products");
    let list = export_products(products)?;
    product::products_with_curves(&list, curves, root, &product_header(header)).map(|written| written.text).map_err(kernel_error)
}

/// Structured STEP export with face labels and the written face ids, indexed by product, body
/// and record face.
pub fn step_export_products_with_curves_and_face_names(
    products: &[ExportProduct],
    curves: &[Vec<CurveSet>],
    root: usize,
    header: &StepHeader,
    face_name: impl Fn(usize, usize, usize) -> String,
) -> Result<StepProductExport> {
    let _span = solidcraft_profile::span("kernel", "step_export_products");
    let list = export_products(products)?;
    product::products_with_curves_and_face_names(&list, curves, root, &product_header(header), face_name)
        .map(|written| StepProductExport { text: written.text, face_ids: written.face_ids })
        .map_err(kernel_error)
}

fn export_products<'a>(products: &[ExportProduct<'a>]) -> Result<Vec<product::ExportProduct<'a>>> {
    for b in products.iter().flat_map(|p| &p.bodies) {
        b.body.require_brep("STEP export")?;
    }
    Ok(products
        .iter()
        .map(|p| product::ExportProduct {
            part_number: p.part_number.clone(),
            revision: p.revision.clone(),
            name: p.name.clone(),
            bodies: p.bodies.iter().map(export_body).collect(),
            children: p.children.clone(),
        })
        .collect())
}

/// STEP text for bodies of one part, named after the file.
pub fn step_export_bodies(bodies: &[ExportBody], header: &StepHeader) -> Result<String> {
    step_export_bodies_with_face_ids(bodies, header).map(|written| written.text)
}

/// [`step_export_bodies`] with each source record face's written STEP entity id.
pub fn step_export_bodies_with_face_ids(bodies: &[ExportBody], header: &StepHeader) -> Result<StepExport> {
    step_export_bodies_with_face_names(bodies, header, |_, _| String::new())
}

/// Flat STEP export with names on individual faces, addressed by body and source record index.
pub fn step_export_bodies_with_face_names(
    bodies: &[ExportBody],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
) -> Result<StepExport> {
    export_bodies_keeping(bodies, header, face_name, |_, _| false)
}

/// [`step_export_bodies_with_face_names`], each edge `keep_edge` picks (by body and record edge
/// index) written even where it is a whole sphere's seam ([`product::bodies_with_curves`]).
fn export_bodies_keeping(
    bodies: &[ExportBody],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    keep_edge: impl Fn(usize, usize) -> bool,
) -> Result<StepExport> {
    export_part(bodies, &[], header, face_name, keep_edge)
}

/// [`export_bodies_keeping`] with `curves` beside the bodies.
fn export_part(
    bodies: &[ExportBody],
    curves: &[CurveSet],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    keep_edge: impl Fn(usize, usize) -> bool,
) -> Result<StepExport> {
    let _span = solidcraft_profile::span("kernel", "step_export_bodies");
    for b in bodies {
        b.body.require_brep("STEP export")?;
    }
    let list = bodies.iter().map(export_body).collect();
    let written = product::bodies_with_curves(list, curves.to_vec(), &product_header(header), face_name, keep_edge).map_err(kernel_error)?;
    let face_ids = written.face_ids.into_iter().next().ok_or_else(|| KernelError::Failed("STEP export omitted its product face map".into()))?;
    let edge_ids = written.edge_ids.into_iter().next().ok_or_else(|| KernelError::Failed("STEP export omitted its product edge map".into()))?;
    let vertex_ids = written.vertex_ids.into_iter().next().ok_or_else(|| KernelError::Failed("STEP export omitted its product vertex map".into()))?;
    Ok(StepExport { text: written.text, face_ids, edge_ids, vertex_ids })
}

/// [`step_export_bodies_with_face_names`] with AP242 semantic PMI (datums, geometric tolerances
/// and dimensions) on the faces and edges written, addressed by body and source record index, and
/// the export's `EDGE_CURVE` and `VERTEX_POINT` ids. Refused, with nothing written, when a PMI record cannot be
/// written as given ([`pmi::write_pmi`]).
pub fn step_export_bodies_with_pmi(
    bodies: &[ExportBody],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    pmi: &StepPmi,
) -> Result<StepExport> {
    step_export_bodies_with_curves(bodies, &[], header, face_name, pmi)
}

/// [`step_export_bodies_with_pmi`] with the sets `curves` beside the bodies, in the coordinates of
/// the bodies. There may be curves and no body; with neither the export is refused.
pub fn step_export_bodies_with_curves(
    bodies: &[ExportBody],
    curves: &[CurveSet],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    pmi: &StepPmi,
) -> Result<StepExport> {
    let records: Vec<&Brep> = bodies.iter().map(|b| b.body.record()).collect();
    let kept = pmi::edges_named(&records, pmi);
    let written = export_part(bodies, curves, header, face_name, |body, edge| kept.contains(&(body, edge)))?;
    let _span = solidcraft_profile::span("kernel", "step_export_pmi");
    let text = pmi::write_pmi(&written.text, &records, &written.face_ids, &written.edge_ids, &written.vertex_ids, pmi)?;
    Ok(StepExport { text, ..written })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcore_record::Vec3;
    use solidcore_step::p21;
    use solidcraft_geom::prelude::*;

    #[test]
    fn exported_face_ids_find_the_same_faces_after_import() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let written = crate::step_export_with_face_ids(&[&body], "face correspondence").unwrap();
        assert_eq!(written.text, crate::step_export(&[&body], "face correspondence").unwrap());
        let imported = crate::step_import(&written.text).unwrap();
        assert_eq!(imported.bodies.len(), 1);
        let read = &imported.bodies[0];
        let ids = &written.face_ids[0];
        assert_eq!(ids.len(), 6);
        for (index, source) in body.face_sources().unwrap().iter().enumerate() {
            let crate::FaceSource::Box { axis, high, .. } = source.as_ref().unwrap() else { panic!("box face") };
            let mut center = [5.0, 10.0, 15.0];
            center[usize::from(*axis)] = if *high { [10.0, 20.0, 30.0][usize::from(*axis)] } else { 0.0 };
            let center = Vec3::new(center[0], center[1], center[2]);
            let matches: Vec<_> = read.face_origin.iter().enumerate().filter(|(_, id)| **id == ids[index]).collect();
            assert_eq!(matches.len(), 1, "one imported face for each box face");
            assert!(read.body.point_lies_on_face(matches[0].0, center, 1e-8).unwrap().is_some(), "{source:?} at {center:?}");
        }
    }

    /// #34015: a file in any unit reads back as the same body. The block is the issue's: 60 × 40 × 25
    /// less a hole of radius 5 through it, 60000 − 625π mm³. The others have every kind of face
    /// written: a ball, a cone, a ring, a slanted cut (an ellipse) and a hole across a cylinder (a
    /// spline edge), with volumes by hand where there is a formula.
    #[test]
    fn every_length_unit_reads_back_as_the_same_body() {
        use std::f64::consts::PI;
        let cut = |a: &Body, b: &Body| crate::boolean(a, b, crate::BoolOp::Cut).unwrap().unwrap();
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
        let block = cut(&block, &crate::cylinder(Vec3::new(30.0, 20.0, -5.0), Vec3::Z, 5.0, 35.0).unwrap());
        let rod = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 40.0).unwrap();
        let drilled = cut(&rod, &crate::cylinder(Vec3::new(-20.0, 0.0, 20.0), Vec3::X, 4.0, 40.0).unwrap());
        // Radius 10 at the foot and 4 at the top, 15 up.
        let cone = crate::build::revolve_about_axis(Vec3::ZERO, -Vec3::Z, &[[0.0, 0.0], [10.0, 0.0], [4.0, 15.0], [0.0, 15.0]]).remove(0);
        // Cut through the axis at 20, so what one side is short of the other has over.
        let slant = solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, 20.0), x: *Vec3::new(1.0, 0.0, 0.5).unit().unwrap(), y: Vec3::Y };
        let slanted = crate::half_space_part(&rod, &slant, false).unwrap().unwrap();
        let bodies = [
            ("block", block, Some(60_000.0 - 625.0 * PI)),
            ("ball", crate::sphere(Vec3::new(3.0, 4.0, 5.0), 12.5).unwrap(), Some(4.0 / 3.0 * PI * 12.5_f64.det_powi(3))),
            ("cone", cone, Some(PI * 15.0 / 3.0 * (100.0 + 40.0 + 16.0))),
            ("slanted rod", slanted, Some(2000.0 * PI)),
            ("ring", crate::torus(Vec3::ZERO, 20.0, 5.0).unwrap(), Some(2.0 * PI * PI * 20.0 * 25.0)),
            ("drilled rod", drilled, None),
        ];
        for (name, body, volume) in &bodies {
            let was = crate::measure(body).unwrap();
            for unit in LengthUnit::ALL {
                let header = StepHeader { length_unit: unit, ..Default::default() };
                let text = step_export_bodies(&[ExportBody { name: "Part".into(), body, color: None }], &header).unwrap();
                let read = crate::step_import(&text).unwrap();
                assert!(read.warnings.is_empty(), "{name} {unit:?}: {:?}", read.warnings);
                assert_eq!(read.bodies.len(), 1, "{name} {unit:?}");
                assert!(read.bodies[0].closed && read.bodies[0].refused.is_none(), "{name} {unit:?}");
                let m = crate::measure(&read.bodies[0].body).unwrap();
                let want = volume.unwrap_or(was.volume);
                assert!((m.volume - want).abs() < 1e-7 * want, "{name} {unit:?}: volume {} for {want}", m.volume);
                assert!((m.area - was.area).abs() < 1e-7 * was.area, "{name} {unit:?}: area {} for {}", m.area, was.area);
                assert_eq!(m.faces, was.faces, "{name} {unit:?}");
            }
        }
    }

    /// #34015: where a part is placed is a length too. A cube 100 mm along x and turned a quarter
    /// turn about z, written in feet, is read where it was.
    #[test]
    fn a_placement_is_written_in_the_files_unit() {
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let turned = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 5.0, -7.0, 1.0]];
        let part =
            |name: &str, bodies, children| ExportProduct { part_number: String::new(), revision: String::new(), name: name.into(), bodies, children };
        let products = [
            part("Root", vec![], vec![(1, turned, "Cube:1".into())]),
            part("Cube", vec![ExportBody { name: "Cube".into(), body: &cube, color: None }], vec![]),
        ];
        let placed = |unit| {
            let text = step_export_products(&products, 0, &StepHeader { length_unit: unit, ..Default::default() }).unwrap();
            let read = crate::step_import(&text).unwrap();
            assert_eq!((read.bodies.len(), read.warnings.len()), (1, 0), "{unit:?}: {:?}", read.warnings);
            let b = read.bodies[0].body.exact_bounds().unwrap();
            [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
        };
        for unit in LengthUnit::ALL {
            let got = placed(unit);
            let want = [80.0, 5.0, -7.0, 100.0, 15.0, 23.0];
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{unit:?}: {got:?}");
        }
    }

    /// A body's paint layer is written as the layer it is assigned to, and read back as it.
    #[test]
    fn a_paint_layer_is_written_and_read_back() {
        let paint = crate::Paint { opacity: 1.0, faces: Vec::new(), name: None, layer: Some("Frame/Rails".into()) };
        let on = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap().with_paint(Some(paint));
        let off = crate::box_solid(Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 1.0, 1.0)).unwrap();
        let bodies = [ExportBody { name: "On".into(), body: &on, color: None }, ExportBody { name: "Off".into(), body: &off, color: None }];
        let text = step_export_bodies(&bodies, &StepHeader::default()).unwrap();
        assert_eq!(text.matches("PRESENTATION_LAYER_ASSIGNMENT('Frame/Rails','',(").count(), 1, "{text}");
        let read = crate::step_import(&text).unwrap();
        let layers: Vec<(&str, Option<&str>)> = read.bodies.iter().map(|b| (b.name.as_str(), b.layer.as_deref())).collect();
        assert_eq!(layers, [("On", Some("Frame/Rails")), ("Off", None)], "{text}");
    }

    #[test]
    fn islands_are_solids_of_their_own_not_voids() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let square = |a: f64, b: f64| Loop2::polygon(&[Vec2::new(a, a), Vec2::new(b, a), Vec2::new(b, b), Vec2::new(a, b)]);
        // A plate with a square hole, and an island inside the hole (a letter's counter).
        let plate = Region2 { outer: square(0.0, 30.0), holes: vec![square(10.0, 20.0).reversed()] };
        let island = Region2 { outer: square(12.0, 18.0), holes: vec![] };
        let body = crate::extrude_planar_regions(&Plane::XY, &[plate, island], 0.0, 2.0).unwrap();
        assert_eq!(body.shell_count(), 2);
        let text = crate::step_export(&[&body], "test").unwrap();
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 2, "{text}");
        assert_eq!(text.matches("BREP_WITH_VOIDS").count(), 0);
        let imp = crate::step_import(&text).unwrap();
        let v: f64 = imp.bodies.iter().map(|b| crate::measure(&b.body).unwrap().volume).sum();
        assert!((v - (800.0 + 36.0) * 2.0).abs() < 1e-6, "{v}");
        // A real void stays a void.
        let hollow = crate::boolean(
            &crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap(),
            &crate::box_solid(Vec3::new(3.0, 3.0, 3.0), Vec3::new(7.0, 7.0, 7.0)).unwrap(),
            crate::BoolOp::Cut,
        )
        .unwrap()
        .unwrap();
        assert_eq!(hollow.shell_count(), 2);
        let text = crate::step_export(&[&hollow], "test").unwrap();
        assert_eq!(text.matches("BREP_WITH_VOIDS").count(), 1, "{text}");
    }

    /// #36258: whole spheres are written with a pole for their boundary instead of the seam run
    /// out and back, wherever they are: a ball, a hollow ball and a ball void in a box. Each reads
    /// back with its faces, volume and area, closed. A sphere face with a hole in it is bounded by
    /// edges, whether the hole misses the seam (its rim is a loop of its own) or cuts it.
    #[test]
    fn whole_spheres_are_written_bounded_by_a_pole_and_read_back() {
        use std::f64::consts::PI;
        let ball = |r: f64| crate::sphere(Vec3::ZERO, r).unwrap();
        let cut = |a: &Body, b: &Body| crate::boolean(a, b, crate::BoolOp::Cut).unwrap().unwrap();
        let (volume, area) = (|r: f64| 4.0 / 3.0 * PI * r * r * r, |r: f64| 4.0 * PI * r * r);
        let cube = crate::box_solid(Vec3::new(-20.0, -20.0, -20.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        // A hole of radius 3 through the centre of a ball of radius 10.5 leaves a ring h high
        // each way: 4/3 π h³, its sphere 4πRh and its wall 4πrh.
        let (radius, r) = (10.5_f64, 3.0_f64);
        let h = (radius * radius - r * r).sqrt();
        let ring = (volume(h), 4.0 * PI * h * (radius + r));
        let drill = |along: Vec3| crate::cylinder(along * -20.0, along, r, 40.0).unwrap();
        // Each body, its volume and area, its faces and how many of them have a pole for a bound.
        let cases = [
            ("ball", ball(12.5), (volume(12.5), area(12.5)), 1, 1),
            ("hollow ball", cut(&ball(12.5), &ball(10.0)), (volume(12.5) - volume(10.0), area(12.5) + area(10.0)), 2, 2),
            ("void in a box", cut(&cube, &ball(10.0)), (64_000.0 - volume(10.0), 9600.0 + area(10.0)), 7, 1),
            ("hole clear of the seam", cut(&ball(radius), &drill(Vec3::Y)), ring, 2, 0),
            ("hole across the seam", cut(&ball(radius), &drill(Vec3::X)), ring, 2, 1),
        ];
        for (case, body, (volume, area), faces, poles) in cases {
            let text = crate::step_export(&[&body], "test").unwrap();
            assert_eq!(text.matches("VERTEX_LOOP(").count(), poles, "{case}: {text}");
            let read = crate::step_import(&text).unwrap();
            assert_eq!(read.bodies.len(), 1, "{case}");
            assert!(read.bodies[0].closed && read.bodies[0].refused.is_none(), "{case}: {:?}", read.warnings);
            let m = crate::measure(&read.bodies[0].body).unwrap();
            assert_eq!(m.faces, faces, "{case}");
            assert!((m.volume - volume).abs() < 1e-6 * volume, "{case}: volume {} for {volume}", m.volume);
            assert!((m.area - area).abs() < 1e-6 * area, "{case}: area {} for {area}", m.area);
        }
    }

    /// #36258: a sphere face whose seam is a boundary of its own beside others, or a dome's, is
    /// written to the byte as it was before whole spheres got a pole for theirs, which is how every
    /// edge is written when it is asked for: a ball drilled clear of its seam, one whose hole's rim
    /// runs through a pole or so close by it that a reader can miss it going round (18 of 900 such
    /// balls came back open), and a ball on the end of a rod, its rim beside the seam. What does
    /// change shows the comparison can tell: a whole ball, and a ball drilled across its seam. The
    /// seam runs from the poles to one rim there, and Open CASCADE can lose its way on it (#38628):
    /// the pole and each rim are its boundaries now, and the seam's edges are gone.
    #[test]
    fn spheres_with_a_hole_are_written_as_they_were() {
        let ball = crate::sphere(Vec3::ZERO, 10.5).unwrap();
        let rod = |at: Vec3, along: Vec3, from: f64| crate::cylinder(at + along * from, along, 3.0, 40.0).unwrap();
        let with = |tool: &Body, op: crate::BoolOp| crate::boolean(&ball, tool, op).unwrap().unwrap();
        // Its axis 0.03 mm less than its radius from the pole, at a slant so it misses the other.
        let tilted = Vec3::new(0.5, 0.0, 1.0).normalized().unwrap();
        let past = Vec3::Z * 10.5 + tilted.cross(Vec3::Y) * -2.97;
        let cases = [
            ("hole clear of the seam", with(&rod(Vec3::ZERO, Vec3::Y, -20.0), crate::BoolOp::Cut), true),
            ("hole through the poles", with(&rod(Vec3::Y * 3.0, Vec3::Z, -20.0), crate::BoolOp::Cut), true),
            ("hole just past a pole", with(&rod(past, tilted, -30.0), crate::BoolOp::Cut), true),
            ("hole across the seam", with(&rod(Vec3::ZERO, Vec3::X, -20.0), crate::BoolOp::Cut), false),
            ("ball on a rod", with(&rod(Vec3::ZERO, Vec3::Y, 0.0), crate::BoolOp::Union), true),
            ("whole ball", ball.clone(), false),
        ];
        for (case, body, same) in cases {
            let bodies = [ExportBody { name: "Ball".into(), body: &body, color: None }];
            let written = |keep: bool| export_bodies_keeping(&bodies, &StepHeader::default(), |_, _| String::new(), |_, _| keep).unwrap().text;
            let (now, before) = (written(false), written(true));
            assert_eq!(now == before, same, "{case}: {now}");
            assert_eq!(before.matches("VERTEX_LOOP(").count(), 0, "{case}");
            if case == "hole across the seam" {
                let count = |text: &str, name: &str| text.matches(name).count();
                // One boundary more, the pole; the seam's two pieces, run twice each, are gone.
                assert_eq!(count(&now, "VERTEX_LOOP("), 1, "{case}");
                assert_eq!(count(&now, "BOUND("), count(&before, "BOUND(") + 1, "{case}");
                assert_eq!(count(&now, "EDGE_CURVE(") + 2, count(&before, "EDGE_CURVE("), "{case}");
                assert_eq!(count(&now, "=ORIENTED_EDGE(") + 4, count(&before, "=ORIENTED_EDGE("), "{case}");
            }
        }
    }

    /// A ball face's name and colour are the face's, written on it whatever bounds it. PMI on the
    /// seam or on one of its ends has that edge or vertex to refer to: the seam is written then.
    #[test]
    fn a_whole_spheres_name_colour_and_seam_pmi_are_kept() {
        let red = crate::FacePaint { face: 0, color: [1.0, 0.0, 0.0], opacity: 1.0, name: None };
        let paint = crate::Paint { opacity: 1.0, faces: vec![red], name: None, layer: None };
        let ball = crate::sphere(Vec3::ZERO, 5.0).unwrap().with_paint(Some(paint));
        let bodies = [ExportBody { name: "Ball".into(), body: &ball, color: None }];
        let export = |items: Vec<PmiItem>| {
            let pmi = StepPmi { datums: if items.is_empty() { vec![] } else { vec![PmiDatum { label: "A".into(), items }] }, ..StepPmi::default() };
            step_export_bodies_with_pmi(&bodies, &StepHeader::default(), |_, _| "bearing".into(), &pmi).unwrap()
        };
        let counts = |text: &str| ["VERTEX_LOOP(", "EDGE_CURVE("].map(|n| text.matches(n).count());
        let edge = PmiItem::Edge(PmiEdge { body: 0, edge: 0 });
        let vertex = PmiItem::Vertex(PmiVertex { body: 0, vertex: 1 });
        let face = PmiItem::Face(PmiFace { body: 0, face: 0 });
        for (items, want) in [(vec![], [1, 0]), (vec![face], [1, 0]), (vec![edge], [0, 1]), (vec![vertex], [0, 1])] {
            let written = export(items.clone());
            assert_eq!(counts(&written.text), want, "{items:?}: {}", written.text);
            assert!(written.text.contains("ADVANCED_FACE('bearing',"), "{items:?}");
            let read = crate::step_import(&written.text).unwrap();
            let paint = read.bodies[0].body.paint().unwrap();
            assert_eq!(paint.faces.iter().map(|f| (f.face, f.color)).collect::<Vec<_>>(), [(0, [1.0, 0.0, 0.0])], "{items:?}");
        }
    }

    /// #42895: the writer emits a box in each edition. Add an angle to its
    /// distance context, then change just the angle's name. Reading the solid
    /// still succeeds, but both directions must report the same WR1 failure.
    #[test]
    fn uncertainty_names_are_checked_on_the_emitted_and_imported_exchange() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let bodies = [ExportBody { name: "Block".into(), body: &body, color: None }];
        for edition in [Ap242Edition::First, Ap242Edition::Second, Ap242Edition::Third, Ap242Edition::Fourth] {
            let text = step_export_bodies(&bodies, &StepHeader { edition, ..Default::default() }).unwrap();
            crate::step_check_uncertainty(&text, edition).unwrap();
            let other = if edition == Ap242Edition::First { Ap242Edition::Second } else { Ap242Edition::First };
            assert!(crate::step_check_uncertainty(&text, other).unwrap_err().to_string().contains("expected AP242 edition"));
            let ex = p21::parse(&text).unwrap();
            let (&context, entity) = ex.entities.iter().find(|(_, e)| e.has("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT")).unwrap();
            let first = entity.record("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT").unwrap()[0].as_list().unwrap()[0].as_ref_id().unwrap();
            let rad = ex.entities.iter().find(|(_, e)| e.has("PLANE_ANGLE_UNIT")).unwrap().0;
            let next = ex.entities.keys().next_back().unwrap() + 1;
            let distinct = text
                .replace(
                    &format!("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{first}))"),
                    &format!("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{first},#{next}))"),
                )
                .replace("DATA;", &format!("DATA;\n#{next}=UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.1),#{rad},'angle_accuracy','');"));
            crate::step_check_uncertainty(&distinct, edition).unwrap();
            let clean = crate::step_import(&distinct).unwrap();
            assert!(clean.warnings.is_empty(), "{:?}", clean.warnings);

            let conflict = distinct.replace("'angle_accuracy'", "'distance_accuracy_value'");
            let refused = crate::step_check_uncertainty(&conflict, edition).unwrap_err().to_string();
            let read = crate::step_import(&conflict).unwrap();
            assert_eq!(read.bodies.len(), 1);
            let expected = format!(
                "AP242 edition {} consistent_uncertainty WR1 failed: context #{context} gives measures #{first} and #{next}",
                edition.number()
            );
            assert!(refused.contains(&expected), "{refused}");
            assert!(
                read.report
                    .issues
                    .iter()
                    .any(|i| i.kind == crate::IssueKind::File && i.item == Some(read.bodies[0].source_item) && i.detail.contains(&expected)),
                "{:?}",
                read.warnings
            );
        }
    }

    /// The uncertainty a file states covers every edge and vertex of its bodies (#11997): STEP
    /// keeps no tolerance per edge, so the context's is the only place an edge's deviation goes.
    /// A body whose edge may lie 3e-3 mm off its faces (its tolerance) was written with its
    /// record's tolerance, 2e-5, so a reader takes its geometry as good to 2e-5.
    #[test]
    fn uncertainty_covers_the_edge_and_vertex_tolerances() {
        let bx = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 5.0)).unwrap();
        let mut record = bx.record().clone();
        let own = record.tolerance;
        assert!(own < 1e-4, "{own}");
        let edge = record.edges.first_mut().unwrap();
        edge.tolerance = 3e-3;
        let ends = edge.vertices;
        for v in ends {
            record.vertices.get_mut(v as usize).unwrap().tolerance = 4e-3;
        }
        let tolerant = crate::Body::from_record(record).unwrap();
        let text = crate::step_export(&[&tolerant], "test").unwrap();
        let stated = |text: &str| -> Vec<f64> {
            let ex = p21::parse(text).unwrap();
            ex.entities
                .values()
                .filter(|e| e.name() == "UNCERTAINTY_MEASURE_WITH_UNIT")
                .filter_map(|e| e.params().first().and_then(p21::Param::as_f64))
                .collect()
        };
        assert_eq!(stated(&text), vec![4e-3], "the vertex tolerance");
        // A body without tolerant edges states its own tolerance, as before.
        let text = crate::step_export(&[&bx], "test").unwrap();
        assert_eq!(stated(&text), vec![own]);
    }

    /// Each body comes back as accurate as it was written, whatever is beside it: a box written
    /// beside a box whose edge may lie 0.3 mm off its faces was read back at 0.3 mm (the file
    /// stated one uncertainty, the loosest), and so was every body of an Insert Design beside
    /// one loose body. The bodies come back in the order they were written, with their names.
    #[test]
    fn each_body_reads_back_at_its_own_tolerance_in_order() {
        let bx = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 5.0)).unwrap();
        let own = bx.tolerance();
        let mut record = crate::box_solid(Vec3::new(30.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 5.0)).unwrap().record().clone();
        record.edges.first_mut().unwrap().tolerance = 0.3;
        let loose = crate::Body::from_record(record).unwrap();
        let far = crate::box_solid(Vec3::new(60.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 5.0)).unwrap();
        let named = |name: &str, body| ExportBody { name: name.into(), body, color: None };
        let text = step_export_bodies(&[named("First", &bx), named("Loose", &loose), named("Last", &far)], &StepHeader::default()).unwrap();
        let read = crate::step_import(&text).unwrap();
        let names: Vec<&str> = read.bodies.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["First", "Loose", "Last"], "{:?}", read.warnings);
        for b in &read.bodies {
            let r = b.body.record();
            let most = r.edges.iter().map(|e| e.tolerance).chain([r.tolerance]).fold(0.0, f64::max);
            if b.name == "Loose" {
                assert!(most >= 0.3, "{}: {most}", b.name);
            } else {
                assert!(most <= own, "{} read at {most}, written at {own}", b.name);
            }
        }
    }

    #[test]
    fn assembly_names_colours_round_trip() {
        use crate::{box_solid, cylinder, measure, step_import, step_validate};
        let bx = box_solid(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::new(10.0, 20.0, 5.0)).unwrap();
        let pin = cylinder(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::Z, 2.0, 8.0).unwrap();
        let rot90 = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [50.0, 0.0, 0.0, 1.0]];
        let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 5.0, 1.0]];
        let products = vec![
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Root Ä".into(),
                bodies: vec![ExportBody { name: "Base".into(), body: &bx, color: Some([1.0, 0.0, 0.0]) }],
                children: vec![(1, shift, "Pin:1".into()), (1, rot90, "Pin:2".into())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Pin".into(),
                bodies: vec![ExportBody { name: "Shaft".into(), body: &pin, color: None }],
                children: vec![],
            },
        ];
        let text = step_export_products(&products, 0, &StepHeader { file_name: "a.step".into(), ..Default::default() }).unwrap();
        step_validate(&text).unwrap();
        assert!(text.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF"));
        assert_eq!(text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE").count(), 2);
        // Shared geometry: the unit Z direction is written once.
        assert_eq!(text.matches("DIRECTION('',(0.0,0.0,1.0))").count(), 1);
        let imp = step_import(&text).unwrap();
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 3);
        let names: Vec<&str> = imp.bodies.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Base", "Shaft", "Shaft"]);
        assert_eq!(imp.bodies[0].color, Some([1.0, 0.0, 0.0]));
        assert_eq!(imp.tree[0].name, "Root Ä");
        assert_eq!(imp.tree[0].children.len(), 2);
        let m: Vec<_> = imp.bodies.iter().map(|b| measure(&b.body).unwrap()).collect();
        assert!((m[1].bbox.min.z - 5.0).abs() < 1e-6 && (m[1].bbox.max.z - 13.0).abs() < 1e-6);
        // Rotated 90° about Z and moved 50 along X: centre at (50, 0).
        assert!(m[2].centroid.dist(solidcore_record::Vec3::new(50.0, 0.0, 4.0)) < 1e-3, "{:?}", m[2].centroid);
        // Recursion and bad placements are errors.
        let cyc = vec![ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "A".into(),
            bodies: vec![ExportBody { name: "B".into(), body: &bx, color: None }],
            children: vec![(0, shift, String::new())],
        }];
        assert!(step_export_products(&cyc, 0, &StepHeader::default()).is_err());
        let scaled = [[2.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0; 4]];
        let bad = vec![
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "A".into(),
                bodies: vec![],
                children: vec![(1, scaled, String::new())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "B".into(),
                bodies: vec![ExportBody { name: "B".into(), body: &bx, color: None }],
                children: vec![],
            },
        ];
        assert!(step_export_products(&bad, 0, &StepHeader::default()).is_err());
    }

    /// Two equal-diameter perpendicular holes with intersecting axes (#22220): the intersection
    /// curves are analytic ellipses whose minor axis equals the hole radius, so exported `ELLIPSE`
    /// entities must satisfy `semi_axis_1 >= semi_axis_2`, keep vertices on-curve and loops
    /// closed, validate, and round-trip cleanly.
    #[test]
    fn equal_diameter_perpendicular_intersecting_holes_step_export() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        use std::f64::consts::PI;

        let r = 5.0_f64;
        let side = 40.0_f64;
        let expected = side.det_powi(3) - 2.0 * PI * r * r * side + 16.0 * r.det_powi(3) / 3.0;

        // Case 1: primitive cylinders along Z and X through the block centre.
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(side, side, side)).unwrap();
        let hole_z = crate::cylinder(Vec3::new(20.0, 20.0, -5.0), Vec3::Z, r, 50.0).unwrap();
        let hole_x = crate::cylinder(Vec3::new(-5.0, 20.0, 20.0), Vec3::X, r, 50.0).unwrap();
        let one = crate::boolean(&block, &hole_z, crate::BoolOp::Cut).unwrap().unwrap();
        let prim_body = crate::boolean(&one, &hole_x, crate::BoolOp::Cut).unwrap().unwrap();

        // Case 2: extruded circular sketches on XY and XZ through the centred block.
        let centered = crate::box_solid(Vec3::new(-20.0, -20.0, -20.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let circle = || Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![] };
        let sk_z = crate::extrude_planar_regions(&Plane::XY, &[circle()], -25.0, 25.0).unwrap();
        let sk_y = crate::extrude_planar_regions(&Plane::XZ, &[circle()], -25.0, 25.0).unwrap();
        let one = crate::boolean(&centered, &sk_z, crate::BoolOp::Cut).unwrap().unwrap();
        let sketch_body = crate::boolean(&one, &sk_y, crate::BoolOp::Cut).unwrap().unwrap();

        for (label, body) in [("primitives", prim_body), ("sketched", sketch_body)] {
            let text = crate::step_export(&[&body], label).unwrap();
            crate::step_validate(&text).unwrap();
            let ex = p21::parse(&text).unwrap();

            // Every ELLIPSE entity must have semi_axis_1 >= semi_axis_2 > 0 (OpenCascade requirement).
            let mut ellipse_count = 0usize;
            for ent in ex.entities.values().filter(|e| e.name() == "ELLIPSE") {
                let a = ent.params()[2].as_f64().unwrap();
                let b = ent.params()[3].as_f64().unwrap();
                assert!(a >= b && b > 0.0, "{label}: ELLIPSE has semi_axis_1 ({a}) < semi_axis_2 ({b})");
                ellipse_count += 1;
            }
            assert!(ellipse_count >= 4, "{label}: expected at least 4 ELLIPSE entities, found {ellipse_count}");

            // Every ADVANCED_FACE must have closed EDGE_LOOPs and a FACE_OUTER_BOUND.
            for face in ex.entities.values().filter(|e| e.name() == "ADVANCED_FACE") {
                let bounds = face.params()[1].as_list().unwrap();
                let outer_count = bounds.iter().filter(|b| ex.get(b.as_ref_id().unwrap()).unwrap().name() == "FACE_OUTER_BOUND").count();
                assert_eq!(outer_count, 1, "{label}: face without single FACE_OUTER_BOUND");
                for b in bounds {
                    let bound = ex.get(b.as_ref_id().unwrap()).unwrap();
                    let lp = ex.get(bound.params()[1].as_ref_id().unwrap()).unwrap();
                    if lp.name() != "EDGE_LOOP" {
                        continue;
                    }
                    let oes = lp.params()[1].as_list().unwrap();
                    assert!(!oes.is_empty(), "{label}: empty EDGE_LOOP");
                    let ends: Vec<(u64, u64)> = oes
                        .iter()
                        .map(|oe| {
                            let oe = ex.get(oe.as_ref_id().unwrap()).unwrap();
                            let ec = ex.get(oe.params()[3].as_ref_id().unwrap()).unwrap();
                            let (s, e) = (ec.params()[1].as_ref_id().unwrap(), ec.params()[2].as_ref_id().unwrap());
                            if oe.params()[4].as_bool().unwrap() { (s, e) } else { (e, s) }
                        })
                        .collect();
                    for i in 0..ends.len() {
                        let next = (i + 1) % ends.len();
                        assert_eq!(ends[i].1, ends[next].0, "{label}: EDGE_LOOP not closed at edge {i}");
                    }
                }
            }

            // Round-trip import: no warnings, valid body, matching face count and Steinmetz volume.
            let imp = crate::step_import(&text).unwrap();
            assert!(imp.warnings.is_empty(), "{label}: {:?}", imp.warnings);
            assert_eq!(imp.bodies.len(), 1, "{label}");
            assert_eq!(imp.bodies[0].body.face_count(), body.face_count(), "{label}");
            let vol = crate::measure(&imp.bodies[0].body).unwrap().volume;
            assert!((vol - expected).abs() < 1e-3, "{label}: got volume {vol}, expected {expected}");
        }
    }

    /// The box's record face on `axis` at its low or high end.
    fn box_face(body: &Body, axis: u8, high: bool) -> usize {
        let sources = body.face_sources().unwrap();
        sources.iter().position(|s| matches!(s.as_ref(), Some(crate::FaceSource::Box { axis: a, high: h, .. }) if *a == axis && *h == high)).unwrap()
    }

    /// The PMI the round-trip test and the sample file write on a 40 × 30 × 10 block: datum A on
    /// the bottom, datum B on the left end; flatness on A, perpendicularity of the right end to A,
    /// Ø position Ⓜ of the top to A and B Ⓜ, and circular runout of the front to A.
    fn sample_pmi(body: &Body) -> StepPmi {
        let face = |axis, high| PmiItem::Face(PmiFace { body: 0, face: box_face(body, axis, high) });
        let to = |label: &str, material| PmiDatumRef { label: label.into(), material };
        let tolerance = |kind, name: &str, value_mm, zone, material, datums, faces| PmiTolerance {
            kind,
            name: name.into(),
            value_mm,
            zone,
            material,
            datums,
            items: faces,
        };
        StepPmi {
            datums: vec![PmiDatum { label: "A".into(), items: vec![face(2, false)] }, PmiDatum { label: "B".into(), items: vec![face(0, false)] }],
            tolerances: vec![
                tolerance(PmiToleranceKind::Flatness, "F1", 0.05, PmiZone::Width, None, vec![], vec![face(2, false)]),
                tolerance(PmiToleranceKind::Perpendicularity, "F2", 0.1, PmiZone::Width, None, vec![to("A", None)], vec![face(0, true)]),
                tolerance(
                    PmiToleranceKind::Position,
                    "F3",
                    0.2,
                    PmiZone::Diameter,
                    Some(PmiMaterial::Maximum),
                    vec![to("A", None), to("B", Some(PmiMaterial::Maximum))],
                    vec![face(2, true)],
                ),
                tolerance(PmiToleranceKind::CircularRunout, "F4", 0.02, PmiZone::Width, None, vec![to("A", None)], vec![face(1, false)]),
            ],
            dimensions: vec![],
        }
    }

    fn sample_export() -> (Body, StepExport) {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let header = StepHeader { file_name: "pmi-block.step".into(), ..Default::default() };
        let pmi = sample_pmi(&body);
        let written =
            step_export_bodies_with_pmi(&[ExportBody { name: "Block".into(), body: &body, color: None }], &header, |_, _| String::new(), &pmi)
                .unwrap();
        (body, written)
    }

    /// Semantic PMI round trip (RFC 0025 S3): every record the PMI adds reads back from the file,
    /// points at the very ADVANCED_FACE the export wrote for its face, and names only entities the
    /// file has; the geometry still imports as it did.
    #[test]
    fn semantic_pmi_is_written_on_the_exported_faces_and_reads_back() {
        let (body, written) = sample_export();
        let plain = step_export_bodies(
            &[ExportBody { name: "Block".into(), body: &body, color: None }],
            &StepHeader { file_name: "pmi-block.step".into(), ..Default::default() },
        )
        .unwrap();
        let text = &written.text;
        // The geometry part of the file is the plain export's, unchanged.
        let data_end = plain.rfind("ENDSEC;").unwrap();
        assert_eq!(&text[..data_end], &plain[..data_end]);
        let ex = p21::parse(text).unwrap();
        // Every reference in the file resolves.
        fn refs(p: &[p21::Param], out: &mut Vec<u64>) {
            for x in p {
                match x {
                    p21::Param::Ref(id) => out.push(*id),
                    p21::Param::List(v) | p21::Param::Typed(_, v) => refs(v, out),
                    _ => {}
                }
            }
        }
        for (id, e) in &ex.entities {
            let mut out = Vec::new();
            for rec in &e.records {
                refs(&rec.params, &mut out);
            }
            assert!(out.iter().all(|r| ex.get(*r).is_some()), "#{id} names a missing entity");
        }
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        // Datums: each datum feature's usage identifies the face's own ADVANCED_FACE.
        let datums: Vec<_> = named("DATUM");
        assert_eq!(datums.iter().map(|(_, e)| e.params()[4].as_str().unwrap()).collect::<Vec<_>>(), ["A", "B"]);
        let usage_face = |aspect: u64| -> Vec<u64> {
            named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
                .iter()
                .filter(|(_, e)| e.params()[2].as_ref_id() == Some(aspect))
                .map(|(_, e)| e.params()[4].as_ref_id().unwrap())
                .collect()
        };
        let ids = &written.face_ids[0];
        let features = named("DATUM_FEATURE");
        assert_eq!(features.iter().map(|(_, e)| e.params()[0].as_str().unwrap()).collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!(usage_face(features[0].0), [ids[box_face(&body, 2, false)]]);
        assert_eq!(usage_face(features[1].0), [ids[box_face(&body, 0, false)]]);
        // Each usage names the B-rep representation that holds its face.
        for (_, u) in named("GEOMETRIC_ITEM_SPECIFIC_USAGE") {
            let rep = ex.get(u.params()[3].as_ref_id().unwrap()).unwrap();
            assert_eq!(rep.name(), "ADVANCED_BREP_SHAPE_REPRESENTATION");
            assert_eq!(ex.get(u.params()[4].as_ref_id().unwrap()).unwrap().name(), "ADVANCED_FACE");
        }
        // Tolerances: kind, value, controlled face, datum system in precedence order, modifiers.
        // A tolerance is a simple instance when its records are one supertype chain, else complex.
        let leaf = |e: &p21::Entity| e.records.iter().map(|r| r.name.clone()).find(|n| n.ends_with("_TOLERANCE") && n != "GEOMETRIC_TOLERANCE");
        let tolerances: Vec<&p21::Entity> = ex.entities.values().filter(|e| leaf(e).is_some()).collect();
        let kinds: Vec<String> = tolerances.iter().map(|e| leaf(e).unwrap()).collect();
        assert_eq!(kinds, ["FLATNESS_TOLERANCE", "PERPENDICULARITY_TOLERANCE", "POSITION_TOLERANCE", "CIRCULAR_RUNOUT_TOLERANCE"]);
        assert_eq!(
            tolerances.iter().map(|e| e.is_complex()).collect::<Vec<_>>(),
            [false, false, true, false],
            "only the Ⓜ position needs a complex instance"
        );
        for e in &tolerances {
            let names: Vec<&str> = e.records.iter().map(|r| r.name.as_str()).collect();
            let mut sorted = names.clone();
            sorted.sort_unstable();
            assert_eq!(names, sorted, "a complex instance lists its records in alphabetical order");
        }
        // The geometric tolerance's own attributes: name, description, magnitude, toleranced aspect.
        let gt = |e: &p21::Entity| e.record("GEOMETRIC_TOLERANCE").unwrap_or(e.params()).to_vec();
        assert_eq!(tolerances[1].params().len(), 5, "perpendicularity carries its datum system");
        assert_eq!(tolerances[3].params().len(), 5, "circular runout carries its datum system and no attribute of its own");
        let value = |e: &p21::Entity| {
            let m = ex.get(gt(e)[2].as_ref_id().unwrap()).unwrap();
            assert_eq!(m.name(), "LENGTH_MEASURE_WITH_UNIT");
            let p21::Param::Typed(kind, v) = &m.params()[0] else { panic!("a typed length measure") };
            assert_eq!(kind, "LENGTH_MEASURE");
            v[0].as_f64().unwrap()
        };
        assert_eq!(tolerances.iter().map(|e| value(e)).collect::<Vec<_>>(), [0.05, 0.1, 0.2, 0.02]);
        let toleranced = |e: &p21::Entity| usage_face(gt(e)[3].as_ref_id().unwrap());
        assert_eq!(toleranced(tolerances[2]), [ids[box_face(&body, 2, true)]]);
        let position = tolerances[2];
        assert_eq!(
            position.record("GEOMETRIC_TOLERANCE_WITH_MODIFIERS").unwrap()[0].as_list().unwrap()[0].as_enum(),
            Some("MAXIMUM_MATERIAL_REQUIREMENT")
        );
        let system =
            ex.get(position.record("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE").unwrap()[0].as_list().unwrap()[0].as_ref_id().unwrap()).unwrap();
        assert_eq!(system.name(), "DATUM_SYSTEM");
        let compartments: Vec<&p21::Entity> = system.params()[4].as_list().unwrap().iter().map(|c| ex.get(c.as_ref_id().unwrap()).unwrap()).collect();
        let letters: Vec<&str> =
            compartments.iter().map(|c| ex.get(c.params()[4].as_ref_id().unwrap()).unwrap().params()[4].as_str().unwrap()).collect();
        assert_eq!(letters, ["A", "B"]);
        assert_eq!(compartments[0].params()[5], p21::Param::Null);
        assert_eq!(
            compartments[1].params()[5],
            p21::Param::List(vec![p21::Param::Typed(
                "SIMPLE_DATUM_REFERENCE_MODIFIER".into(),
                vec![p21::Param::Enum("MAXIMUM_MATERIAL_REQUIREMENT".into())]
            )])
        );
        assert_eq!(tolerances[0].params().len(), 4, "flatness has no datum system");
        assert_eq!(toleranced(tolerances[0]), [ids[box_face(&body, 2, false)]]);
        // Only the Ø position has a zone form.
        let zones = named("TOLERANCE_ZONE");
        assert_eq!(zones.len(), 1);
        assert_eq!(ex.get(zones[0].1.params()[5].as_ref_id().unwrap()).unwrap().params()[0].as_str(), Some("cylindrical or circular"));
        // The geometry reads back as before.
        let read = crate::step_import(text).unwrap();
        assert_eq!(read.bodies.len(), 1);
        assert!((crate::measure(&read.bodies[0].body).unwrap().volume - 12_000.0).abs() < 1e-6);
    }

    /// A 40 × 30 × 10 block and a Ø10 × 10 pin beside it, and the dimensions the dimension tests
    /// write on them: the pin's Ø10 +0.1/-0.05 on its cylinder face, 40 ±0.2 between the block's
    /// two bottom edges along y, and 30 between its front and back faces.
    fn dimension_export(edit: impl Fn(&mut StepPmi)) -> (Body, Body, Result<StepExport>) {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let pin = crate::cylinder(Vec3::new(60.0, 15.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap();
        let side = (0..pin.face_count()).find(|f| matches!(crate::face_surface(&pin, *f), Some(crate::FaceSurface::Cylinder { .. }))).unwrap();
        let (left, right) = (bottom_edge_along_y(&block, 0.0), bottom_edge_along_y(&block, 40.0));
        let mut pmi = StepPmi {
            dimensions: vec![
                PmiDimension {
                    measured: PmiMeasured::Size { size: PmiSize::Diameter, items: vec![PmiItem::Face(PmiFace { body: 1, face: side })] },
                    value: 10.0,
                    deviations: Some([0.1, -0.05]),
                    qualifier: None,
                    fit: None,
                    datum: None,
                },
                PmiDimension {
                    measured: PmiMeasured::Distance {
                        from: vec![PmiItem::Edge(PmiEdge { body: 0, edge: left })],
                        to: vec![PmiItem::Edge(PmiEdge { body: 0, edge: right })],
                    },
                    value: 40.0,
                    deviations: Some([0.2, -0.2]),
                    qualifier: None,
                    fit: None,
                    datum: None,
                },
                PmiDimension {
                    measured: PmiMeasured::Distance {
                        from: vec![PmiItem::Face(PmiFace { body: 0, face: box_face(&block, 1, false) })],
                        to: vec![PmiItem::Face(PmiFace { body: 0, face: box_face(&block, 1, true) })],
                    },
                    value: 30.0,
                    deviations: None,
                    qualifier: None,
                    fit: None,
                    datum: None,
                },
            ],
            ..StepPmi::default()
        };
        edit(&mut pmi);
        let bodies = [ExportBody { name: "Block".into(), body: &block, color: None }, ExportBody { name: "Pin".into(), body: &pin, color: None }];
        let written = step_export_bodies_with_pmi(&bodies, &StepHeader::default(), |_, _| String::new(), &pmi);
        (block, pin, written)
    }

    /// The block's record edge on its bottom (z = 0) along y at `x`.
    fn bottom_edge_along_y(body: &Body, x: f64) -> usize {
        let r = body.record();
        let at = |v: u32| r.vertices[v as usize].point;
        r.edges
            .iter()
            .position(|e| {
                e.vertices.iter().all(|v| (at(*v)[0] - x).abs() < 1e-9 && at(*v)[2].abs() < 1e-9) && at(e.vertices[0])[1] != at(e.vertices[1])[1]
            })
            .unwrap()
    }

    /// Dimension round trip (RFC 0025 S3): each record edge has the writer's `EDGE_CURVE` id; a
    /// size and two distances read back on those very
    /// faces and edges, with their nominal values and limits; every reference resolves and the
    /// geometry still imports.
    #[test]
    fn dimensions_are_written_on_the_exported_faces_and_edges_and_read_back() {
        let (block, pin, written) = dimension_export(|_| {});
        let written = written.unwrap();
        let ex = p21::parse(&written.text).unwrap();
        // Edge ids: the writer's EDGE_CURVE of each record edge (solidcore-step tests that each
        // runs between its record vertices).
        for (body, ids) in [&block, &pin].into_iter().zip(&written.edge_ids) {
            assert_eq!(ids.len(), body.record().edges.len());
            assert!(ids.iter().all(|id| ex.get(*id).map(|x| x.name()) == Some("EDGE_CURVE")));
        }
        for (id, e) in &ex.entities {
            let mut out = Vec::new();
            for rec in &e.records {
                collect_refs(&rec.params, &mut out);
            }
            assert!(out.iter().all(|r| ex.get(*r).is_some()), "#{id} names a missing entity");
        }
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        // The items each shape aspect's usages identify, each through the representation holding it.
        let items = |aspect: u64| -> Vec<u64> {
            named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
                .iter()
                .filter(|(_, u)| u.params()[2].as_ref_id() == Some(aspect))
                .map(|(_, u)| {
                    assert_eq!(ex.get(u.params()[3].as_ref_id().unwrap()).unwrap().name(), "ADVANCED_BREP_SHAPE_REPRESENTATION");
                    u.params()[4].as_ref_id().unwrap()
                })
                .collect()
        };
        let sizes = named("DIMENSIONAL_SIZE");
        assert_eq!(sizes.len(), 1);
        assert_eq!(sizes[0].1.params()[1].as_str(), Some("diameter"));
        let side = (0..pin.face_count()).find(|f| matches!(crate::face_surface(&pin, *f), Some(crate::FaceSurface::Cylinder { .. }))).unwrap();
        assert_eq!(items(sizes[0].1.params()[0].as_ref_id().unwrap()), [written.face_ids[1][side]]);
        let locations = named("DIMENSIONAL_LOCATION");
        assert_eq!(locations.len(), 2);
        let ends = |e: &p21::Entity| [items(e.params()[2].as_ref_id().unwrap()), items(e.params()[3].as_ref_id().unwrap())];
        assert_eq!(locations[0].1.params()[0].as_str(), Some("linear distance"));
        let edges = &written.edge_ids[0];
        assert_eq!(ends(locations[0].1), [vec![edges[bottom_edge_along_y(&block, 0.0)]], vec![edges[bottom_edge_along_y(&block, 40.0)]]]);
        assert_eq!(
            ends(locations[1].1),
            [vec![written.face_ids[0][box_face(&block, 1, false)]], vec![written.face_ids[0][box_face(&block, 1, true)]]]
        );
        assert!(ends(locations[0].1).iter().flatten().all(|id| ex.get(*id).unwrap().name() == "EDGE_CURVE"));
        // A length item's value and name.
        let length = |id: u64| -> (f64, String) {
            let e = ex.get(id).unwrap();
            let p21::Param::Typed(kind, v) = &e.record("MEASURE_WITH_UNIT").unwrap()[0] else { panic!("a typed length measure") };
            assert_eq!(kind, "LENGTH_MEASURE");
            assert!(e.has("LENGTH_MEASURE_WITH_UNIT") && e.has("MEASURE_REPRESENTATION_ITEM"));
            (v[0].as_f64().unwrap(), e.record("REPRESENTATION_ITEM").unwrap()[0].as_str().unwrap().to_owned())
        };
        // Nominal values, in the context of the representation the dimensioned items are in.
        let nominal = |dimension: u64| -> f64 {
            let (_, dcr) =
                named("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION").into_iter().find(|(_, d)| d.params()[0].as_ref_id() == Some(dimension)).unwrap();
            let shape = ex.get(dcr.params()[1].as_ref_id().unwrap()).unwrap();
            assert_eq!(shape.name(), "SHAPE_DIMENSION_REPRESENTATION");
            let context = ex.get(shape.params()[2].as_ref_id().unwrap()).unwrap();
            assert!(context.has("GEOMETRIC_REPRESENTATION_CONTEXT"));
            let (value, name) = length(shape.params()[1].as_list().unwrap()[0].as_ref_id().unwrap());
            assert_eq!(name, "nominal value");
            value
        };
        assert_eq!([nominal(sizes[0].0), nominal(locations[0].0), nominal(locations[1].0)], [10.0, 40.0, 30.0]);
        // Limits: lower then upper, on the dimensions that have them.
        let limits = |dimension: u64| -> Option<[(f64, String); 2]> {
            let (_, t) = named("PLUS_MINUS_TOLERANCE").into_iter().find(|(_, t)| t.params()[1].as_ref_id() == Some(dimension))?;
            let range = ex.get(t.params()[0].as_ref_id().unwrap()).unwrap();
            assert_eq!(range.name(), "TOLERANCE_VALUE");
            Some([length(range.params()[0].as_ref_id().unwrap()), length(range.params()[1].as_ref_id().unwrap())])
        };
        assert_eq!(limits(sizes[0].0), Some([(-0.05, String::from("lower limit")), (0.1, String::from("upper limit"))]));
        assert_eq!(limits(locations[0].0), Some([(-0.2, String::from("lower limit")), (0.2, String::from("upper limit"))]));
        assert_eq!(limits(locations[1].0), None);
        // The geometry reads back as before.
        let read = crate::step_import(&written.text).unwrap();
        assert_eq!(read.bodies.len(), 2);
    }

    /// Datums and tolerances on edges (RFC 0025 S3): a datum feature and a straightness tolerance
    /// each name the very `EDGE_CURVE` the export wrote for their record edge, in the B-rep
    /// representation that holds the edge's faces; an edge the export did not write refuses it.
    #[test]
    fn datums_and_tolerances_on_edges_name_the_exported_edge_curves() {
        let on_edges = |p: &mut StepPmi| {
            let block = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
            let (left, right) = (bottom_edge_along_y(&block, 0.0), bottom_edge_along_y(&block, 40.0));
            p.datums.push(PmiDatum { label: "A".into(), items: vec![PmiItem::Edge(PmiEdge { body: 0, edge: left })] });
            p.tolerances.push(PmiTolerance {
                kind: PmiToleranceKind::Straightness,
                name: "F1".into(),
                value_mm: 0.02,
                zone: PmiZone::Width,
                material: None,
                datums: vec![],
                items: vec![PmiItem::Edge(PmiEdge { body: 0, edge: right })],
            });
        };
        let (block, _, written) = dimension_export(on_edges);
        let written = written.unwrap();
        let ex = p21::parse(&written.text).unwrap();
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        let usages = |aspect: u64| -> Vec<(u64, u64)> {
            named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
                .iter()
                .filter(|(_, e)| e.params()[2].as_ref_id() == Some(aspect))
                .map(|(_, e)| (e.params()[3].as_ref_id().unwrap(), e.params()[4].as_ref_id().unwrap()))
                .collect()
        };
        let ids = &written.edge_ids[0];
        let feature = named("DATUM_FEATURE");
        let [(feature, _)] = feature.as_slice() else { panic!("one datum feature") };
        let datum_uses = usages(*feature);
        assert_eq!(datum_uses.iter().map(|u| u.1).collect::<Vec<_>>(), [ids[bottom_edge_along_y(&block, 0.0)]]);
        let tolerance = named("STRAIGHTNESS_TOLERANCE");
        let [(_, tolerance)] = tolerance.as_slice() else { panic!("one straightness tolerance") };
        let tolerance_uses = usages(tolerance.params()[3].as_ref_id().unwrap());
        assert_eq!(tolerance_uses.iter().map(|u| u.1).collect::<Vec<_>>(), [ids[bottom_edge_along_y(&block, 40.0)]]);
        for (rep, item) in datum_uses.iter().chain(&tolerance_uses) {
            assert_eq!(ex.get(*item).unwrap().name(), "EDGE_CURVE");
            assert_eq!(ex.get(*rep).unwrap().name(), "ADVANCED_BREP_SHAPE_REPRESENTATION");
        }
        assert_eq!(crate::step_import(&written.text).unwrap().bodies.len(), 2);
        let refused = dimension_export(|p| {
            on_edges(p);
            p.tolerances[0].items[0] = PmiItem::Edge(PmiEdge { body: 0, edge: 99 });
        });
        assert!(matches!(refused.2, Err(KernelError::Invalid(_))));
    }

    /// Basic and reference dimensions and ISO 286 classes (RFC 0025 S3): the pin's Ø10 as H7
    /// reads back as a `PLUS_MINUS_TOLERANCE` of `LIMITS_AND_FITS('H','hole','7','')`, the 40 as a
    /// basic dimension and the 30 as a reference one each carry their `dimensional note` in their
    /// value's representation, with no tolerance; a basic dimension with a tolerance, a fit with
    /// deviations, or a class that isn't one refuses the export.
    #[test]
    fn basic_and_reference_dimensions_and_fits_are_written_as_the_recommended_practice_says() {
        let qualified = |p: &mut StepPmi| {
            p.dimensions[0].deviations = None;
            p.dimensions[0].fit = Some(PmiFit { deviation: "H".into(), grade: "7".into() });
            p.dimensions[1].deviations = None;
            p.dimensions[1].qualifier = Some(PmiQualifier::Theoretical);
            p.dimensions[2].qualifier = Some(PmiQualifier::Auxiliary);
        };
        let (_, _, written) = dimension_export(qualified);
        let text = written.unwrap().text;
        let ex = p21::parse(&text).unwrap();
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        let fits = named("LIMITS_AND_FITS");
        let [(fit, class)] = fits.as_slice() else { panic!("one class\n{text}") };
        assert_eq!(class.params().iter().map(|p| p.as_str().unwrap()).collect::<Vec<_>>(), ["H", "hole", "7", ""]);
        let tolerances = named("PLUS_MINUS_TOLERANCE");
        let [(_, tolerance)] = tolerances.as_slice() else { panic!("only the class is a tolerance\n{text}") };
        assert_eq!(tolerance.params()[0].as_ref_id(), Some(*fit));
        assert_eq!(ex.get(tolerance.params()[1].as_ref_id().unwrap()).unwrap().name(), "DIMENSIONAL_SIZE");
        // Each dimension's note, read through its characteristic representation.
        let note = |kind: &str| -> Vec<String> {
            let (dimension, _) = named(kind).into_iter().next().unwrap();
            named("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION")
                .iter()
                .filter(|(_, c)| c.params()[0].as_ref_id() == Some(dimension))
                .flat_map(|(_, c)| ex.get(c.params()[1].as_ref_id().unwrap()).unwrap().params()[1].as_list().unwrap().to_vec())
                .filter_map(|item| {
                    let item = ex.get(item.as_ref_id().unwrap()).unwrap();
                    (item.name() == "DESCRIPTIVE_REPRESENTATION_ITEM").then(|| {
                        assert_eq!(item.params()[0].as_str(), Some("dimensional note"));
                        item.params()[1].as_str().unwrap().to_owned()
                    })
                })
                .collect()
        };
        assert_eq!(note("DIMENSIONAL_SIZE"), Vec::<String>::new());
        let locations: Vec<Vec<String>> = named("DIMENSIONAL_LOCATION")
            .iter()
            .map(|(id, _)| {
                named("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION")
                    .iter()
                    .filter(|(_, c)| c.params()[0].as_ref_id() == Some(*id))
                    .flat_map(|(_, c)| ex.get(c.params()[1].as_ref_id().unwrap()).unwrap().params()[1].as_list().unwrap().to_vec())
                    .filter_map(|item| ex.get(item.as_ref_id().unwrap()).unwrap().params().get(1).and_then(|p| p.as_str()).map(str::to_owned))
                    .collect()
            })
            .collect();
        assert_eq!(locations, [vec!["theoretical".to_owned()], vec!["auxiliary".to_owned()]]);
        assert_eq!(crate::step_import(&text).unwrap().bodies.len(), 2);
        let refused: [(&str, &dyn Fn(&mut StepPmi)); 6] = [
            ("basic with a tolerance", &|p| p.dimensions[1].deviations = Some([0.1, -0.1])),
            ("fit and deviations", &|p| p.dimensions[0].deviations = Some([0.1, -0.1])),
            ("not a class", &|p| p.dimensions[0].fit = Some(PmiFit { deviation: "H".into(), grade: "x".into() })),
            ("mixed case", &|p| p.dimensions[0].fit = Some(PmiFit { deviation: "Js".into(), grade: "6".into() })),
            ("grade past 18", &|p| p.dimensions[0].fit = Some(PmiFit { deviation: "H".into(), grade: "19".into() })),
            ("grade with a leading zero", &|p| p.dimensions[0].fit = Some(PmiFit { deviation: "H".into(), grade: "07".into() })),
        ];
        for (what, edit) in refused {
            let result = dimension_export(|p| {
                qualified(p);
                edit(p);
            });
            assert!(matches!(result.2, Err(KernelError::Invalid(_))), "{what}");
        }
    }

    /// Angles (RFC 0025 S3): an angle between two faces reads back as an `ANGULAR_LOCATION`
    /// between their shape aspects, its nominal value and limits as plane angle items in the
    /// export's radian unit, and its angle selection `.SMALL.` under 180°, `.EQUAL.` at 180° and
    /// `.LARGE.` above; an angle out of (0, 360°) or with an ISO 286 class refuses the export.
    #[test]
    fn angles_are_written_as_angular_locations_in_the_exports_angle_unit() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let with_angle = |value: f64| {
            move |p: &mut StepPmi| {
                let block = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
                let face = |axis, high| vec![PmiItem::Face(PmiFace { body: 0, face: box_face(&block, axis, high) })];
                p.dimensions = vec![PmiDimension {
                    measured: PmiMeasured::Angle { from: face(2, false), to: face(0, false) },
                    value,
                    deviations: Some([0.5f64.to_radians(), -0.25f64.to_radians()]),
                    qualifier: None,
                    fit: None,
                    datum: None,
                }];
            }
        };
        let (block, _, written) = dimension_export(with_angle(FRAC_PI_2));
        let written = written.unwrap();
        let ex = p21::parse(&written.text).unwrap();
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        let angles = named("ANGULAR_LOCATION");
        let [(angle, location)] = angles.as_slice() else { panic!("one angle\n{}", written.text) };
        assert_eq!(location.params()[0].as_str(), Some("angular location"));
        assert_eq!(location.params()[4], p21::Param::Enum("SMALL".into()));
        let items = |aspect: u64| -> Vec<u64> {
            named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
                .iter()
                .filter(|(_, u)| u.params()[2].as_ref_id() == Some(aspect))
                .map(|(_, u)| u.params()[4].as_ref_id().unwrap())
                .collect()
        };
        let ends = [items(location.params()[2].as_ref_id().unwrap()), items(location.params()[3].as_ref_id().unwrap())];
        assert_eq!(ends, [vec![written.face_ids[0][box_face(&block, 2, false)]], vec![written.face_ids[0][box_face(&block, 0, false)]]]);
        // Each plane angle item: its value, its unit (the export's radian) and its name.
        let unit = ex.entities.iter().find(|(_, e)| e.has("PLANE_ANGLE_UNIT")).map(|(id, _)| *id).unwrap();
        assert!(ex.get(unit).unwrap().record("SI_UNIT").is_some_and(|p| p[1] == p21::Param::Enum("RADIAN".into())));
        let angle_item = |id: u64| -> (f64, String) {
            let e = ex.get(id).unwrap();
            assert!(e.has("PLANE_ANGLE_MEASURE_WITH_UNIT") && e.has("MEASURE_REPRESENTATION_ITEM"));
            let m = e.record("MEASURE_WITH_UNIT").unwrap();
            let p21::Param::Typed(kind, v) = &m[0] else { panic!("a typed angle measure") };
            assert_eq!((kind.as_str(), m[1].as_ref_id()), ("PLANE_ANGLE_MEASURE", Some(unit)));
            (v[0].as_f64().unwrap(), e.record("REPRESENTATION_ITEM").unwrap()[0].as_str().unwrap().to_owned())
        };
        let (_, dcr) =
            named("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION").into_iter().find(|(_, d)| d.params()[0].as_ref_id() == Some(*angle)).unwrap();
        let shape = ex.get(dcr.params()[1].as_ref_id().unwrap()).unwrap();
        assert_eq!(angle_item(shape.params()[1].as_list().unwrap()[0].as_ref_id().unwrap()), (FRAC_PI_2, "nominal value".to_owned()));
        let tolerances = named("PLUS_MINUS_TOLERANCE");
        let [(_, tolerance)] = tolerances.as_slice() else { panic!("one tolerance") };
        assert_eq!(tolerance.params()[1].as_ref_id(), Some(*angle));
        let range = ex.get(tolerance.params()[0].as_ref_id().unwrap()).unwrap();
        assert_eq!(angle_item(range.params()[0].as_ref_id().unwrap()), (-0.25f64.to_radians(), "lower limit".to_owned()));
        assert_eq!(angle_item(range.params()[1].as_ref_id().unwrap()), (0.5f64.to_radians(), "upper limit".to_owned()));
        assert_eq!(crate::step_import(&written.text).unwrap().bodies.len(), 2);
        // The angle selection follows the value: straight and reflex angles.
        for (value, selection) in [(PI, "EQUAL"), (1.5 * PI, "LARGE")] {
            let text = dimension_export(with_angle(value)).2.unwrap().text;
            let ex = p21::parse(&text).unwrap();
            let (_, location) = ex.entities.iter().find(|(_, e)| e.name() == "ANGULAR_LOCATION").unwrap();
            assert_eq!(location.params()[4], p21::Param::Enum(selection.into()), "{value}");
        }
        for value in [0.0, -FRAC_PI_2, 2.0 * PI, f64::NAN] {
            assert!(matches!(dimension_export(with_angle(value)).2, Err(KernelError::Invalid(_))), "{value}");
        }
        let fitted = dimension_export(|p| {
            with_angle(FRAC_PI_2)(p);
            p.dimensions[0].deviations = None;
            p.dimensions[0].fit = Some(PmiFit { deviation: "H".into(), grade: "7".into() });
        });
        assert!(matches!(fitted.2, Err(KernelError::Invalid(_))), "a class on an angle");
    }

    /// A size whose feature is a datum (RFC 0025 S3): the pin's Ø10 with datum A is one
    /// `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` naming the pin's cylinder face, related to datum A,
    /// with its own value; a frame may name A. It applies to itself, as WR1 of the entity in the
    /// AP242 schema asks from edition 2 on. A datum on a distance, or a letter used twice, refuses
    /// the export.
    #[test]
    fn a_size_on_a_datum_feature_is_one_dimensional_size_with_datum_feature() {
        let with_datum = |p: &mut StepPmi| {
            p.dimensions[0].datum = Some("A".into());
            let pin = crate::cylinder(Vec3::new(60.0, 15.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap();
            let side = (0..pin.face_count()).find(|f| matches!(crate::face_surface(&pin, *f), Some(crate::FaceSurface::Cylinder { .. }))).unwrap();
            p.tolerances.push(PmiTolerance {
                kind: PmiToleranceKind::Coaxiality,
                name: "F1".into(),
                value_mm: 0.05,
                zone: PmiZone::Diameter,
                material: None,
                datums: vec![PmiDatumRef { label: "A".into(), material: None }],
                items: vec![PmiItem::Face(PmiFace { body: 1, face: side })],
            });
        };
        let (_, pin, written) = dimension_export(with_datum);
        let written = written.unwrap();
        let ex = p21::parse(&written.text).unwrap();
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        assert!(named("DIMENSIONAL_SIZE").is_empty() && named("DATUM_FEATURE").is_empty(), "{}", written.text);
        let sized = named("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE");
        let [(feature, entity)] = sized.as_slice() else { panic!("one size with datum feature\n{}", written.text) };
        let p = entity.params();
        assert_eq!((p[0].as_str(), p[3].as_enum(), p[4].as_ref_id(), p[5].as_str()), (Some("A"), Some("T"), Some(*feature), Some("diameter")));
        let side = (0..pin.face_count()).find(|f| matches!(crate::face_surface(&pin, *f), Some(crate::FaceSurface::Cylinder { .. }))).unwrap();
        let faces: Vec<u64> = named("GEOMETRIC_ITEM_SPECIFIC_USAGE")
            .iter()
            .filter(|(_, u)| u.params()[2].as_ref_id() == Some(*feature))
            .map(|(_, u)| u.params()[4].as_ref_id().unwrap())
            .collect();
        assert_eq!(faces, [written.face_ids[1][side]]);
        let datums = named("DATUM");
        let [(datum, _)] = datums.as_slice() else { panic!("one datum") };
        assert!(
            named("SHAPE_ASPECT_RELATIONSHIP")
                .iter()
                .any(|(_, r)| r.params()[2].as_ref_id() == Some(*feature) && r.params()[3].as_ref_id() == Some(*datum))
        );
        assert!(named("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION").iter().any(|(_, d)| d.params()[0].as_ref_id() == Some(*feature)));
        assert!(named("PLUS_MINUS_TOLERANCE").iter().any(|(_, t)| t.params()[1].as_ref_id() == Some(*feature)));
        let compartments = named("DATUM_REFERENCE_COMPARTMENT");
        assert_eq!(compartments.iter().map(|(_, c)| c.params()[4].as_ref_id()).collect::<Vec<_>>(), [Some(*datum)]);
        assert_eq!(crate::step_import(&written.text).unwrap().bodies.len(), 2);
        let refused: [(&str, &dyn Fn(&mut StepPmi)); 2] = [
            ("datum on a distance", &|p| p.dimensions[1].datum = Some("B".into())),
            ("letter used twice", &|p| p.datums.push(PmiDatum { label: "A".into(), items: vec![PmiItem::Face(PmiFace { body: 1, face: 0 })] })),
        ];
        for (what, edit) in refused {
            let result = dimension_export(|p| {
                with_datum(p);
                edit(p);
            });
            assert!(matches!(result.2, Err(KernelError::Invalid(_))), "{what}");
        }
    }

    /// Vertex ends (RFC 0025 S3): a distance from the block's corner at the origin to its right
    /// bottom edge names the very `VERTEX_POINT` the export wrote for that record vertex, in the
    /// representation holding its faces; a vertex the export did not write refuses it.
    #[test]
    fn a_distance_from_a_vertex_names_the_exported_vertex_point() {
        let corner = |block: &Body| block.record().vertices.iter().position(|v| (0..3).all(|i| v.point[i].abs() < 1e-9)).unwrap();
        let from_corner = |vertex: Option<usize>| {
            move |p: &mut StepPmi| {
                let block = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
                let vertex = vertex.unwrap_or_else(|| corner(&block));
                if let PmiMeasured::Distance { from, .. } = &mut p.dimensions[1].measured {
                    from[0] = PmiItem::Vertex(PmiVertex { body: 0, vertex });
                }
            }
        };
        let (block, _, written) = dimension_export(from_corner(None));
        let written = written.unwrap();
        assert_eq!(written.vertex_ids[0].len(), block.record().vertices.len());
        let ex = p21::parse(&written.text).unwrap();
        let (_, location) = ex.entities.iter().find(|(_, e)| e.name() == "DIMENSIONAL_LOCATION").unwrap();
        let aspect = location.params()[2].as_ref_id().unwrap();
        let usages: Vec<_> = ex
            .entities
            .values()
            .filter(|e| e.name() == "GEOMETRIC_ITEM_SPECIFIC_USAGE" && e.params()[2].as_ref_id() == Some(aspect))
            .map(|u| (u.params()[3].as_ref_id().unwrap(), u.params()[4].as_ref_id().unwrap()))
            .collect();
        let [(rep, item)] = usages.as_slice() else { panic!("one usage") };
        assert_eq!(*item, written.vertex_ids[0][corner(&block)]);
        assert_eq!(ex.get(*item).unwrap().name(), "VERTEX_POINT");
        assert_eq!(ex.get(*rep).unwrap().name(), "ADVANCED_BREP_SHAPE_REPRESENTATION");
        assert_eq!(crate::step_import(&written.text).unwrap().bodies.len(), 2);
        assert!(matches!(dimension_export(from_corner(Some(99))).2, Err(KernelError::Invalid(_))));
    }

    /// A dimension the writer cannot write as given refuses the whole export.
    #[test]
    fn dimensions_that_cannot_be_written_refuse_the_export() {
        assert!(dimension_export(|_| {}).2.is_ok());
        let refused: [(&str, &dyn Fn(&mut StepPmi)); 5] = [
            ("edge not written", &|p| {
                if let PmiMeasured::Distance { from, .. } = &mut p.dimensions[1].measured {
                    from[0] = PmiItem::Edge(PmiEdge { body: 0, edge: 99 });
                }
            }),
            ("no feature at one end", &|p| {
                if let PmiMeasured::Distance { to, .. } = &mut p.dimensions[1].measured {
                    to.clear();
                }
            }),
            ("zero value", &|p| p.dimensions[0].value = 0.0),
            ("upper below lower", &|p| p.dimensions[0].deviations = Some([-0.1, 0.1])),
            ("not a number", &|p| p.dimensions[2].deviations = Some([f64::NAN, 0.0])),
        ];
        for (what, edit) in refused {
            assert!(matches!(dimension_export(edit).2, Err(KernelError::Invalid(_))), "{what}");
        }
    }

    /// One size of like features is a `DIMENSIONAL_SIZE` on a `COMPOSITE_GROUP_SHAPE_ASPECT`
    /// described as `pattern of features`, related to one shape aspect per feature, each with its
    /// face's usage (CAx-IF PMI recommended practice 4.1, §6.4 and §6.4.1).
    #[test]
    fn a_size_of_like_features_is_written_on_a_pattern_of_features() {
        let side = |p: &StepPmi| match &p.dimensions[0].measured {
            PmiMeasured::Size { items, .. } => items.clone(),
            _ => panic!("the first dimension is a size"),
        };
        let pattern = move |p: &mut StepPmi| {
            let pin = side(p);
            let face = vec![PmiItem::Face(PmiFace { body: 0, face: 0 })];
            p.dimensions[0].measured = PmiMeasured::PatternSize { size: PmiSize::Diameter, features: vec![pin, face] };
        };
        let text = dimension_export(pattern).2.unwrap().text;
        let ex = p21::parse(&text).unwrap();
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        let groups = named("COMPOSITE_GROUP_SHAPE_ASPECT");
        let [(group, g)] = groups.as_slice() else { panic!("one pattern\n{text}") };
        assert_eq!(g.params()[1].as_str(), Some("pattern of features"));
        let members: Vec<u64> = named("SHAPE_ASPECT_RELATIONSHIP")
            .iter()
            .filter(|(_, r)| r.params()[2].as_ref_id() == Some(*group))
            .map(|(_, r)| r.params()[3].as_ref_id().unwrap())
            .collect();
        assert_eq!(members.len(), 2, "{text}");
        for m in &members {
            assert_eq!(ex.get(*m).unwrap().name(), "SHAPE_ASPECT");
            let usages = named("GEOMETRIC_ITEM_SPECIFIC_USAGE").into_iter().filter(|(_, u)| u.params()[2].as_ref_id() == Some(*m)).count();
            assert_eq!(usages, 1, "{text}");
        }
        let sizes: Vec<_> = named("DIMENSIONAL_SIZE").into_iter().map(|(_, d)| d.params()[0].as_ref_id()).collect();
        assert!(sizes.contains(&Some(*group)), "{text}");
        // One feature is no pattern, and a pattern does not establish a datum here.
        let one = move |p: &mut StepPmi| {
            let pin = side(p);
            p.dimensions[0].measured = PmiMeasured::PatternSize { size: PmiSize::Diameter, features: vec![pin] };
        };
        assert!(matches!(dimension_export(one).2, Err(KernelError::Invalid(_))));
        let datum = move |p: &mut StepPmi| {
            pattern(p);
            p.dimensions[0].datum = Some("A".into());
        };
        assert!(matches!(dimension_export(datum).2, Err(KernelError::Invalid(_))));
    }

    /// A distance from a hole's or boss's centre ends on a `CENTRE_OF_SYMMETRY` derived from a shape
    /// aspect of its cylinder face and identified with the cylinder's axis as supplemental
    /// geometry (CAx-IF PMI recommended practice 4.1, §5.1.4).
    #[test]
    fn a_distance_from_a_centre_ends_on_the_axis_derived_from_its_cylinder() {
        let from_centre = |p: &mut StepPmi| {
            let pin = match &p.dimensions[0].measured {
                PmiMeasured::Size { items, .. } => items[0],
                _ => panic!("the first dimension is a size"),
            };
            let PmiItem::Face(pin) = pin else { panic!("the pin's face") };
            if let PmiMeasured::Distance { from, .. } = &mut p.dimensions[1].measured {
                *from = vec![PmiItem::Centre(pin)];
            }
        };
        let text = dimension_export(from_centre).2.unwrap().text;
        let ex = p21::parse(&text).unwrap();
        let named = |kind: &str| ex.entities.iter().filter(move |(_, e)| e.name() == kind).map(|(id, e)| (*id, e)).collect::<Vec<_>>();
        let centres = named("CENTRE_OF_SYMMETRY");
        let [(centre, _)] = centres.as_slice() else { panic!("one centre\n{text}") };
        let locations = named("DIMENSIONAL_LOCATION");
        assert_eq!(locations[0].1.params()[2].as_ref_id(), Some(*centre), "{text}");
        // Derived from a shape aspect of the pin's cylinder face.
        let deriving = named("SHAPE_ASPECT_DERIVING_RELATIONSHIP");
        let [(_, d)] = deriving.as_slice() else { panic!("one derivation\n{text}") };
        assert_eq!(d.params()[2].as_ref_id(), Some(*centre));
        let source = d.params()[3].as_ref_id().unwrap();
        let usage =
            |aspect: u64| named("GEOMETRIC_ITEM_SPECIFIC_USAGE").into_iter().find(|(_, u)| u.params()[2].as_ref_id() == Some(aspect)).unwrap().1;
        let face = ex.get(usage(source).params()[4].as_ref_id().unwrap()).unwrap();
        assert_eq!(ex.get(face.params()[2].as_ref_id().unwrap()).unwrap().name(), "CYLINDRICAL_SURFACE");
        // Identified with the pin's axis, x 60 y 15 along z, in supplemental geometry.
        let centre_usage = usage(*centre);
        assert_eq!(ex.get(centre_usage.params()[3].as_ref_id().unwrap()).unwrap().name(), "CONSTRUCTIVE_GEOMETRY_REPRESENTATION");
        let axis = ex.get(centre_usage.params()[4].as_ref_id().unwrap()).unwrap();
        assert_eq!(axis.name(), "AXIS1_PLACEMENT");
        let numbers = |id: u64| -> Vec<f64> { ex.get(id).unwrap().params()[1].as_list().unwrap().iter().map(|x| x.as_f64().unwrap()).collect() };
        let point = numbers(axis.params()[1].as_ref_id().unwrap());
        let direction = numbers(axis.params()[2].as_ref_id().unwrap());
        assert!((point[0] - 60.0).abs() < 1e-9 && (point[1] - 15.0).abs() < 1e-9, "{point:?}");
        assert!(direction[0].abs() < 1e-12 && direction[1].abs() < 1e-12 && (direction[2].abs() - 1.0).abs() < 1e-12, "{direction:?}");
        assert_eq!(named("CONSTRUCTIVE_GEOMETRY_REPRESENTATION_RELATIONSHIP").len(), 1, "{text}");
        // A plane has no axis, and a centre is an end on its own.
        let on_plane = |p: &mut StepPmi| {
            if let PmiMeasured::Distance { from, .. } = &mut p.dimensions[1].measured {
                *from = vec![PmiItem::Centre(PmiFace { body: 0, face: 0 })];
            }
        };
        assert!(matches!(dimension_export(on_plane).2, Err(KernelError::Invalid(_))));
        let with_more = move |p: &mut StepPmi| {
            from_centre(p);
            if let PmiMeasured::Distance { from, to } = &mut p.dimensions[1].measured {
                from.push(to[0]);
            }
        };
        assert!(matches!(dimension_export(with_more).2, Err(KernelError::Invalid(_))));
    }

    fn collect_refs(p: &[p21::Param], out: &mut Vec<u64>) {
        for x in p {
            match x {
                p21::Param::Ref(id) => out.push(*id),
                p21::Param::List(v) | p21::Param::Typed(_, v) => collect_refs(v, out),
                _ => {}
            }
        }
    }

    /// The checked-in sample (docs/formats/samples/pmi-block.step) is what the writer writes today.
    #[test]
    fn the_semantic_pmi_sample_file_is_current() {
        let (_, written) = sample_export();
        let sample = include_str!("../../../docs/formats/samples/pmi-block.step");
        assert!(written.text == sample, "the sample is out of date; it is now:\n{}", written.text);
    }

    /// A record the writer cannot write as given refuses the whole export.
    #[test]
    fn pmi_that_cannot_be_written_refuses_the_export() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let bodies = [ExportBody { name: "Block".into(), body: &body, color: None }];
        let try_with = |edit: &dyn Fn(&mut StepPmi)| {
            let mut pmi = sample_pmi(&body);
            edit(&mut pmi);
            step_export_bodies_with_pmi(&bodies, &StepHeader::default(), |_, _| String::new(), &pmi).map(|_| ())
        };
        assert!(try_with(&|_| {}).is_ok());
        let refused: [(&str, &dyn Fn(&mut StepPmi)); 6] = [
            ("unknown datum", &|p| p.tolerances[1].datums[0].label = "C".into()),
            ("face not written", &|p| p.datums[0].items[0] = PmiItem::Face(PmiFace { body: 0, face: 99 })),
            ("body not written", &|p| p.tolerances[0].items[0] = PmiItem::Face(PmiFace { body: 1, face: 0 })),
            ("datum on a form tolerance", &|p| p.tolerances[0].datums.push(PmiDatumRef { label: "A".into(), material: None })),
            ("no datum where one is needed", &|p| p.tolerances[1].datums.clear()),
            ("zero zone", &|p| p.tolerances[0].value_mm = 0.0),
        ];
        for (what, edit) in refused {
            assert!(matches!(try_with(edit), Err(KernelError::Invalid(_))), "{what}");
        }
    }

    /// A closed surface (a full turn of a profile from the axis back to the axis, as a surface:
    /// a can's side and both lids with nothing inside) is written as a surface, a
    /// SHELL_BASED_SURFACE_MODEL of its CLOSED_SHELL, and read back as a surface of the same area,
    /// not as a solid of the volume it encloses (#35269): the reader knows the file is ours by
    /// its FILE_NAME preprocessor version.
    #[test]
    fn a_closed_surface_is_written_and_read_back_as_a_surface() {
        use solidcore_record::{Plane, Seg2, Vec2};
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let profile = vec![
            Seg2::Line { a: p(0.0, 0.0), b: p(5.0, 0.0) },
            Seg2::Line { a: p(5.0, 0.0), b: p(5.0, 10.0) },
            Seg2::Line { a: p(5.0, 10.0), b: p(0.0, 10.0) },
        ];
        let can = crate::revolve_sheet(&Plane::XZ, &[profile], Vec2::ZERO, Vec2::Y, 0.0, std::f64::consts::TAU).unwrap();
        let skin = crate::as_surface(&can).unwrap();
        assert!(skin.is_surface());
        let text = crate::step_export(&[&skin], "test").unwrap();
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 0, "{text}");
        assert_eq!(text.matches("SHELL_BASED_SURFACE_MODEL(").count(), 1, "{text}");
        assert_eq!(text.matches("CLOSED_SHELL(").count(), 1, "{text}");
        let read = crate::step_import(&text).unwrap();
        assert_eq!(read.bodies.len(), 1, "{:?}", read.warnings);
        assert!(read.bodies[0].body.is_surface(), "read back as a solid: {:?}", read.warnings);
        // pi r^2 for each lid and 2 pi r h for the side
        let want = std::f64::consts::PI * (2.0 * 25.0 + 2.0 * 5.0 * 10.0);
        let area = crate::measure(&read.bodies[0].body).unwrap().area;
        assert!((area - want).abs() < 1e-6 * want, "{area} vs {want}");
        // The same surface model in another system's file is the solid it encloses, as other
        // systems read a closed shell: pi r^2 h.
        assert_eq!(text.matches("'SolidCraft','SolidCraft'").count(), 1, "{text}");
        let foreign = text.replacen("'SolidCraft','SolidCraft'", "'Other','Other'", 1);
        let read = crate::step_import(&foreign).unwrap();
        assert_eq!(read.bodies.len(), 1, "{:?}", read.warnings);
        assert!(!read.bodies[0].body.is_surface(), "another system's closed shell is a solid");
        let volume = crate::measure(&read.bodies[0].body).unwrap().volume;
        let want = std::f64::consts::PI * 25.0 * 10.0;
        assert!((volume - want).abs() < 1e-6 * want, "{volume} vs {want}");
        // The solid it was made from is still written as a solid.
        let text = crate::step_export(&[&can], "test").unwrap();
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 1, "{text}");
    }

    /// #35269: a closed all-void surface body exports to STEP as a `SHELL_BASED_SURFACE_MODEL`
    /// over a `CLOSED_SHELL` (never `MANIFOLD_SOLID_BREP`), reads back as a closed surface body
    /// with zero warnings (no false `OpenBody` defect), and exports to IGES as a top-level
    /// closed shell (Type 514 Form 1) without Type 186.
    #[test]
    fn a_closed_surface_body_round_trips_through_step_and_writes_iges_closed_shell() {
        let solid = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
        let surface = solid.as_closed_surface().unwrap();
        assert!(surface.is_surface(), "all-void closed shell must be a surface");

        let step = step_export_bodies(&[ExportBody { name: "Hull".into(), body: &surface, color: None }], &StepHeader::default()).unwrap();
        assert!(!step.contains("MANIFOLD_SOLID_BREP("), "closed surface must not write MANIFOLD_SOLID_BREP:\n{step}");
        assert!(step.contains("SHELL_BASED_SURFACE_MODEL('Hull',"), "missing SHELL_BASED_SURFACE_MODEL:\n{step}");
        assert!(step.contains("CLOSED_SHELL("), "missing CLOSED_SHELL:\n{step}");
        assert!(step.contains("MANIFOLD_SURFACE_SHAPE_REPRESENTATION("), "missing MANIFOLD_SURFACE_SHAPE_REPRESENTATION:\n{step}");
        assert!(!step.contains("OPEN_SHELL("), "closed surface must not write OPEN_SHELL:\n{step}");

        let imp = crate::step_in::step_import(&step).unwrap();
        assert!(imp.warnings.is_empty(), "closed surface round-trip must emit no OpenBody warning: {:?}", imp.warnings);
        assert_eq!(imp.bodies.len(), 1);
        let back = &imp.bodies[0];
        assert!(!back.closed && back.body.is_surface(), "re-imported closed surface became a solid");
        assert!(back.body.topology().open_face_shells().is_empty(), "re-imported closed surface must remain closed");
        let area = crate::measure(&back.body).unwrap().area;
        assert!((area - 3800.0).abs() < 1e-6, "area {area} vs 3800.0");

        let iges =
            crate::iges_out::iges_export_bodies(&[ExportBody { name: "Hull".into(), body: &surface, color: None }], &StepHeader::default()).unwrap();
        assert!(!iges.contains("186,"), "closed surface must not write IGES 186 solid:\n{iges}");
        assert!(iges.contains("514,"), "closed surface must write IGES 514 shell:\n{iges}");
        assert!(iges.lines().any(|l| l.len() >= 73 && &l[72..73] == "D" && l.starts_with("     514")), "missing 514 directory entry");
    }
}

#[cfg(test)]
#[test]
fn step_single_part_metadata_roundtrip() {
    let body = crate::box_solid(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::new(20.0, 10.0, 5.0)).unwrap();
    let text = step_export_bodies(
        &[ExportBody { name: "P".into(), body: &body, color: None }],
        &StepHeader { file_name: "P.step".into(), part_number: "PN-P-001".into(), revision: "B".into(), ..Default::default() },
    )
    .unwrap();
    assert!(text.contains("PRODUCT('PN-P-001','P'"));
    let imported = crate::step_import(&text).unwrap();
    assert_eq!(imported.tree[0].metadata.part_number, "PN-P-001");
    assert_eq!(imported.tree[0].metadata.revision, "B");
}

#[cfg(test)]
#[test]
fn step_metadata_identifiers_survive_generated_names_and_whitespace() {
    let body = crate::box_solid(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::new(20.0, 10.0, 5.0)).unwrap();
    // Metadata is text: the expected values are the supplied identifiers, character for character.
    for (part_number, revision, expected) in
        [("BODY-1", "B", "BODY-1"), ("Solid-42", "2", "Solid-42"), ("AB\t12", "B\n2\r3", "AB\t12"), ("", "", ""), ("UNKNOWN", "ANY", "")]
    {
        let header = StepHeader { part_number: part_number.into(), revision: revision.into(), ..Default::default() };
        let text = step_export_bodies(&[ExportBody { name: "Body 1".into(), body: &body, color: None }], &header).unwrap();
        let imported = crate::step_import(&text).unwrap();
        assert_eq!(imported.tree[0].metadata.part_number, expected);
        assert_eq!(imported.tree[0].metadata.revision, if revision == "ANY" { "" } else { revision });

        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let products = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Body 1".into(),
                bodies: vec![],
                children: vec![(1, identity, "child".into())],
            },
            ExportProduct {
                part_number: part_number.into(),
                revision: revision.into(),
                name: "Body 1".into(),
                bodies: vec![ExportBody { name: "Body 1".into(), body: &body, color: None }],
                children: vec![],
            },
        ];
        let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
        let imported = crate::step_import(&text).unwrap();
        assert_eq!(imported.tree[0].metadata.part_number, "");
        let child = &imported.tree[0].children[0];
        assert_eq!(child.metadata.part_number, expected);
        assert_eq!(child.metadata.revision, if revision == "ANY" { "" } else { revision });
    }
}

#[cfg(test)]
#[test]
fn step_metadata_generated_filename_is_not_a_part_number() {
    let body = crate::box_solid(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::new(20.0, 10.0, 5.0)).unwrap();
    for file_name in ["", "Body-1.step", "Bracket.step"] {
        for part_number in ["", "Part", "Bracket", "Body-1"] {
            let header = StepHeader { file_name: file_name.into(), part_number: part_number.into(), ..Default::default() };
            let text = step_export_bodies(&[ExportBody { name: "Body-1".into(), body: &body, color: None }], &header).unwrap();
            let imported = crate::step_import(&text).unwrap();
            assert_eq!(imported.tree[0].metadata.part_number, part_number, "{file_name:?}");
        }
    }
    // Older exports used a generated filename as both PRODUCT.id and PRODUCT.name.
    let text = step_export_bodies(
        &[ExportBody { name: "Body-1".into(), body: &body, color: None }],
        &StepHeader { file_name: "Body-1.step".into(), ..Default::default() },
    )
    .unwrap();
    let text = text.replace("PRODUCT('','Body-1'", "PRODUCT('Body-1','Body-1'");
    assert_eq!(crate::step_import(&text).unwrap().tree[0].metadata.part_number, "");
}
