//! STEP (ISO 10303-21) export of SolidCraft bodies: AP242 product structure, assemblies, names,
//! colours, layers and physical materials, written by scx's STEP writer ([`scx_step::write`]) from
//! each body, its paint and its material ([`Body::material`]).

use scx_step::write::{self as sw, Colour, ContextUncertainty, WriteError, WriteOptions};

use crate::body::{Body, colour_name};
use crate::{KernelError, Result};

/// An edition of AP242 a written file declares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ap242Edition {
    /// Edition 1: `{ 1 0 10303 442 1 1 4 }`.
    #[default]
    First,
    /// Edition 2: `{ 1 0 10303 442 3 1 4 }`.
    Second,
    /// Edition 3: `{ 1 0 10303 442 4 1 4 }`.
    Third,
    /// Edition 4: `{ 1 0 10303 442 7 1 4 }`.
    Fourth,
}

impl Ap242Edition {
    /// The edition's number, 1 to 4.
    #[must_use]
    pub fn number(self) -> u8 {
        self.scx().number()
    }

    /// scx's name for it.
    fn scx(self) -> scx_p21::protocol::Ap242Edition {
        use scx_p21::protocol::Ap242Edition as Scx;
        match self {
            Self::First => Scx::First,
            Self::Second => Scx::Second,
            Self::Third => Scx::Third,
            Self::Fourth => Scx::Fourth,
        }
    }
}

/// A named, optionally coloured body to export (coordinates in its part's frame, mm).
pub struct ExportBody<'a> {
    pub name: String,
    pub body: &'a Body,
    pub color: Option<[f32; 3]>,
}

/// A part or assembly: its own bodies and placed child products.
pub struct ExportProduct<'a> {
    /// `PRODUCT.id`, written as given; empty means no part number (decision 96).
    pub part_number: String,
    /// `PRODUCT_DEFINITION_FORMATION.id`, written as given; empty means none.
    pub revision: String,
    pub name: String,
    pub bodies: Vec<ExportBody<'a>>,
    /// (child product index, rigid placement in this product, column-major 4×4, occurrence name).
    pub children: Vec<(usize, [[f64; 4]; 4], String)>,
}

/// Header fields.
#[derive(Clone, Debug, Default)]
pub struct StepHeader {
    /// Part number for a single-part export, written as given; empty means unspecified.
    pub part_number: String,
    /// Revision for a single-part export, written as given; empty means unspecified.
    pub revision: String,
    /// FILE_NAME name (the file's own name).
    pub file_name: String,
    /// FILE_NAME time stamp (ISO 8601), empty when unknown.
    pub time_stamp: String,
    pub author: String,
    pub organization: String,
    /// FILE_DESCRIPTION text; `SolidCraft model` when empty.
    pub description: String,
    /// The AP242 edition a STEP file declares (IGES has none). The first, the default, stands for the
    /// lowest edition that holds all the file says.
    pub edition: Ap242Edition,
}

/// STEP text and the exact written identity of each input body's faces.
#[derive(Clone, Debug)]
pub struct StepExport {
    /// The complete STEP payload.
    pub text: String,
    /// `ADVANCED_FACE` ids indexed by input body, then face index.
    /// A face used by no shell has id 0.
    pub face_ids: Vec<Vec<u64>>,
}

/// One curve of a [`CurveSet`], in mm in the frame of the part it is written with.
#[derive(Clone, Debug, PartialEq)]
pub struct SetCurve {
    /// Its name in the file: its id in the sketch, so a reader can match it to the curve it was.
    pub name: String,
    /// The curve.
    pub curve: scx_curve::Curve,
    /// The part of its parameter that is drawn, from its start to its end.
    pub interval: [f64; 2],
}

/// A named set of curves an export writes beside the bodies of a part: one sketch's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveSet {
    /// The set's name in the file: the sketch's.
    pub name: String,
    /// Its curves, in the sketch's order.
    pub curves: Vec<SetCurve>,
}

/// Refuses an export that would write curves: scx's writers write bodies alone (scx PF10918), and a
/// file without the curves asked for would lack them with nothing said. Sets without a curve
/// write nothing and are no refusal.
pub(crate) fn no_curves(sets: &[CurveSet], what: &str) -> Result<()> {
    if sets.iter().all(|s| s.curves.is_empty()) {
        return Ok(());
    }
    Err(crate::scx::gaps::unported(crate::scx::gaps::Gap::Helper, format!("writing a sketch's curves to {what}")).into())
}

/// The FILE_NAME preprocessor version of a STEP file SolidCraft writes: the reader knows our own
/// files by it.
pub(crate) const PREPROCESSOR: &str = "SolidCraft";

/// The write options of a header: SolidCraft as the program and system that wrote the file. The
/// context states the loosest accuracy of the bodies, so a reader that sews by it alone sews
/// every edge (#11997).
fn options(h: &StepHeader) -> WriteOptions {
    // An export hands on the file alone, so a record that does not write refuses it: left out by scx it would be
    // missing from the file with nothing said.
    let mut o = WriteOptions::default().stating(ContextUncertainty::Loosest).refusing_unwritable();
    o.file_name.name = h.file_name.clone();
    o.file_name.time_stamp = h.time_stamp.clone();
    o.file_name.author = vec![h.author.clone()];
    o.file_name.organization = vec![h.organization.clone()];
    o.file_name.preprocessor_version = PREPROCESSOR.into();
    o.file_name.originating_system = "SolidCraft".into();
    o.description = vec![if h.description.is_empty() { "SolidCraft model".into() } else { h.description.clone() }];
    // One asked for by name must hold everything: what it does not is refused, as above.
    if h.edition == Ap242Edition::First { o } else { o.in_edition(h.edition.scx()) }
}

/// A colour as the writer takes it; a colour's name is cleaned as an imported one is
/// ([`colour_name`]).
fn colour(rgb: [f32; 3], opacity: f32, name: Option<&str>, what: &str) -> Result<Colour> {
    Colour::new(rgb.map(f64::from), f64::from(opacity), name.and_then(colour_name).unwrap_or_default())
        .map_err(|e| KernelError::Invalid(format!("{what}: a colour that is not from 0 to 1: {e:?}")))
}

/// A body's colour and its faces' own colours, as the STEP and IGES writers take them.
pub(crate) fn export_colours(b: &ExportBody, what: &str) -> Result<(Option<Colour>, Vec<(scx_brep::FaceId, Colour)>)> {
    let paint = b.body.paint();
    let body_colour = match b.color {
        Some(c) => Some(colour(c, paint.map_or(1.0, |p| p.opacity), paint.and_then(|p| p.name.as_deref()), what)?),
        None => None,
    };
    let mut faces = Vec::new();
    for f in paint.map(|p| p.faces.as_slice()).unwrap_or_default() {
        faces.push((b.body.face_id(f.face)?, colour(f.color, f.opacity, f.name.as_deref(), what)?));
    }
    Ok((body_colour, faces))
}

/// What the writer needs of one body, owned: its scx body, colour, face colours, layer and
/// physical material.
struct Prepared<'a> {
    name: &'a str,
    brep: &'a scx_brep::Brep,
    colour: Option<Colour>,
    faces: Vec<(scx_brep::FaceId, Colour)>,
    layer: String,
    material: Option<sw::Material>,
}

fn prepare<'a>(b: &'a ExportBody<'a>) -> Result<Prepared<'a>> {
    b.body.require_brep("STEP export")?;
    let brep = b.body.scx()?;
    let (body_colour, faces) = export_colours(b, "STEP export")?;
    let paint = b.body.paint();
    let layer = paint.and_then(|p| p.layer.clone()).unwrap_or_default();
    // The body's own material, as main's writer states it (its name and density).
    let material = b.body.material().map(|m| sw::Material { name: m.name.clone(), density: m.density });
    Ok(Prepared { name: &b.name, brep, colour: body_colour, faces, layer, material })
}

fn written_body<'a>(p: &'a Prepared<'a>) -> sw::Body<'a> {
    // `new` leaves room for what a later scx adds.
    sw::Body { colour: p.colour.as_ref(), faces: &p.faces, layer: &p.layer, material: p.material.as_ref(), ..sw::Body::new(p.name, p.brep) }
}

fn kernel_error(e: WriteError) -> KernelError {
    match e {
        WriteError::Nothing => KernelError::Invalid(e.one_line().to_string()),
        WriteError::Pmi { .. } => KernelError::Invalid(format!("STEP PMI: {}", e.one_line())),
        _ => KernelError::Failed(format!("STEP export: {}", e.one_line())),
    }
}

/// A rigid column-major placement as the frame the writer places a child by.
fn frame_of(m: &[[f64; 4]; 4]) -> Result<scx_num::frame::Frame> {
    let not_rigid = || KernelError::Invalid("STEP export: a placement that is not a rigid motion".into());
    crate::placement::Rigid::of_matrix(m).ok_or_else(not_rigid)?;
    let v = |c: usize| scx_num::vector3d::Vec3::new(m[c][0], m[c][1], m[c][2]);
    scx_num::frame::Frame::new(scx_num::vector3d::Point3::new(m[3][0], m[3][1], m[3][2]), v(2), v(0)).ok_or_else(not_rigid)
}

/// STEP text (AP242) for products with bodies and assembly placements; `root` is the top product.
/// A mesh body is refused before anything is written.
pub fn step_export_products(products: &[ExportProduct], root: usize, header: &StepHeader) -> Result<String> {
    let _span = solidcraft_profile::span("kernel", "step_export_products");
    let prepared: Vec<Vec<Prepared>> = products.iter().map(|p| p.bodies.iter().map(prepare).collect::<Result<Vec<_>>>()).collect::<Result<_>>()?;
    let mut parts = Vec::with_capacity(products.len());
    for (p, bodies) in products.iter().zip(&prepared) {
        let mut children = Vec::with_capacity(p.children.len());
        for (part, m, name) in &p.children {
            if *part >= products.len() {
                return Err(KernelError::Invalid("STEP export: a child that is not a product".into()));
            }
            children.push(sw::Child { name, ..sw::Child::new(*part, frame_of(m)?) });
        }
        // PMI is written on a flat export only ([`step_export_bodies_with_pmi`]).
        parts.push(sw::Part {
            name: &p.name,
            part_number: &p.part_number,
            revision: &p.revision,
            bodies: bodies.iter().map(written_body).collect(),
            children,
            ..Default::default()
        });
    }
    let opts = options(header);
    crate::scx::with_cx(|cx| sw::write(&parts, root, &opts, cx)).map(written_text).map_err(kernel_error)
}

/// [`step_export_products`] with curves: `curves` holds each product's sets, in the product's
/// coordinates and in the order of `products`.
///
/// # Errors
/// As [`step_export_products`]; the unported refusal for any curve ([`no_curves`]).
pub fn step_export_products_with_curves(products: &[ExportProduct], curves: &[Vec<CurveSet>], root: usize, header: &StepHeader) -> Result<String> {
    for sets in curves {
        no_curves(sets, "a STEP file")?;
    }
    step_export_products(products, root, header)
}

/// STEP text for bodies of one part, named after the file.
pub fn step_export_bodies(bodies: &[ExportBody], header: &StepHeader) -> Result<String> {
    step_export_bodies_with_face_ids(bodies, header).map(|written| written.text)
}

/// [`step_export_bodies`] with each face's written STEP entity id.
pub fn step_export_bodies_with_face_ids(bodies: &[ExportBody], header: &StepHeader) -> Result<StepExport> {
    step_export_bodies_with_face_names(bodies, header, |_, _| String::new())
}

/// Flat STEP export with names on individual faces, addressed by body and face index.
pub fn step_export_bodies_with_face_names(
    bodies: &[ExportBody],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
) -> Result<StepExport> {
    step_export_bodies_with_pmi(bodies, header, face_name, &crate::step_pmi::StepPmi::default())
}

/// [`step_export_bodies_with_face_names`] with AP242 semantic PMI on the faces, edges and vertices
/// written. Refused, with nothing written, when scx's writer refuses a record of it: a file never
/// carries half an annotation.
pub fn step_export_bodies_with_pmi(
    bodies: &[ExportBody],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    pmi: &crate::step_pmi::StepPmi,
) -> Result<StepExport> {
    let _span = solidcraft_profile::span("kernel", "step_export_bodies");
    let prepared: Vec<Prepared> = bodies.iter().map(prepare).collect::<Result<_>>()?;
    let mut names = Vec::new();
    for (bi, b) in bodies.iter().enumerate() {
        for (fi, &face) in b.body.scx_held()?.ids().faces.iter().enumerate() {
            let name = face_name(bi, fi);
            if !name.is_empty() {
                names.push(sw::FaceName { part: 0, body: bi, face, name });
            }
        }
    }
    let pmi = crate::step_pmi::written(pmi, &bodies.iter().map(|b| b.body).collect::<Vec<_>>())?;
    let opts = options(header).naming_faces(names);
    let list: Vec<sw::Body> = prepared.iter().map(written_body).collect();
    // The part is named after the file without its .step/.stp ending, as before the port.
    let name = if header.file_name.is_empty() { "Part" } else { strip_suffix(strip_suffix(&header.file_name, ".step"), ".stp") };
    // One part with the header's part number and revision (`write_bodies` writes neither).
    let part = sw::Part { name, part_number: &header.part_number, revision: &header.revision, bodies: list, pmi, ..Default::default() };
    let written = crate::scx::with_cx(|cx| sw::write(std::slice::from_ref(&part), 0, &opts, cx)).map_err(kernel_error)?;
    let by_body = written.faces.first().cloned().ok_or_else(|| KernelError::Failed("STEP export omitted its product face map".into()))?;
    let text = written_text(written);
    let mut face_ids = Vec::with_capacity(bodies.len());
    for (bi, b) in bodies.iter().enumerate() {
        let ids = b.body.scx_held()?.ids();
        let mut out = vec![0u64; ids.faces.len()];
        for &(face, entity) in by_body.get(bi).map(Vec::as_slice).unwrap_or_default() {
            if let Some(slot) = ids.face_index(face).and_then(|i| out.get_mut(i)) {
                *slot = entity;
            }
        }
        face_ids.push(out);
    }
    Ok(StepExport { text, face_ids })
}

/// [`step_export_bodies_with_pmi`] with the sets `curves` beside the bodies, in the coordinates of
/// the bodies.
///
/// # Errors
/// As [`step_export_bodies_with_pmi`]; the unported refusal for any curve ([`no_curves`]).
pub fn step_export_bodies_with_curves(
    bodies: &[ExportBody],
    curves: &[CurveSet],
    header: &StepHeader,
    face_name: impl Fn(usize, usize) -> String,
    pmi: &crate::step_pmi::StepPmi,
) -> Result<StepExport> {
    no_curves(curves, "a STEP file")?;
    step_export_bodies_with_pmi(bodies, header, face_name, pmi)
}

/// The file's text, its `not certified` lines kept for the export to report
/// ([`crate::take_export_provenance`]): a sampled or deferred body is written as built and says
/// so in the file (scx's `Provenance`).
fn written_text(written: sw::Written) -> String {
    for (part, omitted) in &written.omitted {
        log::debug!("STEP export: not in the file, of part {part}: {omitted:?}");
    }
    let (file, provenance) = written.into_parts();
    crate::validation::note_export_provenance(provenance.lines());
    file.text
}

/// `name` without every trailing `suffix`, compared without regard to ASCII case.
fn strip_suffix<'a>(mut name: &'a str, suffix: &str) -> &'a str {
    while let Some(cut) = name.len().checked_sub(suffix.len())
        && let (Some(head), Some(tail)) = (name.get(..cut), name.get(cut..))
        && tail.eq_ignore_ascii_case(suffix)
    {
        name = head;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::prelude::*;
    use solidcraft_math::det::DetMath as _;
    use solidcraft_values::Vec3;

    /// A file declares the AP242 edition asked for, the first unless one is (#38947).
    #[test]
    fn a_file_declares_the_edition_asked_for() {
        let b = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
        for (edition, number, arc) in [(Ap242Edition::default(), 1, 1), (Ap242Edition::Third, 3, 4), (Ap242Edition::Fourth, 4, 7)] {
            assert_eq!(edition.number(), number);
            let header = StepHeader { edition, ..Default::default() };
            let text = step_export_bodies(&[ExportBody { name: "Box".into(), body: &b, color: None }], &header).unwrap();
            assert!(text.contains(&format!("{{ 1 0 10303 442 {arc} 1 4 }}")), "edition {number}");
        }
    }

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
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};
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

    #[test]
    fn assembly_names_colours_round_trip() {
        use crate::{box_solid, cylinder, measure, step_import, step_validate};
        let bx = box_solid(solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::new(10.0, 20.0, 5.0)).unwrap();
        let pin = cylinder(solidcraft_values::Vec3::ZERO, solidcraft_values::Vec3::Z, 2.0, 8.0).unwrap();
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
        assert_eq!(text.matches("DIRECTION('',(0.,0.,1.))").count(), 1);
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
        assert!(m[2].centroid.dist(solidcraft_values::Vec3::new(50.0, 0.0, 4.0)) < 1e-3, "{:?}", m[2].centroid);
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
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};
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
            let ex = scx_p21::parse(&text).unwrap().exchange;

            // Every ELLIPSE entity must have semi_axis_1 >= semi_axis_2 > 0 (OpenCascade requirement).
            let mut ellipse_count = 0usize;
            for ent in ex.instances().map(|(_, e)| e).filter(|e| e.name() == "ELLIPSE") {
                let a = ent.params()[2].as_f64().unwrap();
                let b = ent.params()[3].as_f64().unwrap();
                assert!(a >= b && b > 0.0, "{label}: ELLIPSE has semi_axis_1 ({a}) < semi_axis_2 ({b})");
                ellipse_count += 1;
            }
            assert!(ellipse_count >= 4, "{label}: expected at least 4 ELLIPSE entities, found {ellipse_count}");

            // Every ADVANCED_FACE must have closed EDGE_LOOPs and a FACE_OUTER_BOUND.
            for face in ex.instances().map(|(_, e)| e).filter(|e| e.name() == "ADVANCED_FACE") {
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
        let t = back.body.topology();
        assert!((0..t.edge_count()).all(|e| t.edge_uses(e).is_some_and(|uses| uses.count() == 2)), "re-imported closed surface must remain closed");
        let area = crate::measure(&back.body).unwrap().area;
        assert!((area - 3800.0).abs() < 1e-6, "area {area} vs 3800.0");

        let iges =
            crate::iges_out::iges_export_bodies(&[ExportBody { name: "Hull".into(), body: &surface, color: None }], &StepHeader::default()).unwrap();
        assert!(!iges.contains("186,"), "closed surface must not write IGES 186 solid:\n{iges}");
        assert!(iges.contains("514,"), "closed surface must write IGES 514 shell:\n{iges}");
        assert!(iges.lines().any(|l| l.len() >= 73 && &l[72..73] == "D" && l.starts_with("     514")), "missing 514 directory entry");
    }

    /// A closed surface (a full turn of a profile from the axis back to the axis, as a surface:
    /// a can's side and both lids with nothing inside) is written as a surface, a
    /// SHELL_BASED_SURFACE_MODEL of its CLOSED_SHELL, and read back as a surface of the same area,
    /// not as a solid of the volume it encloses (#35269): the reader knows the file is ours by
    /// its FILE_NAME preprocessor version.
    #[test]
    fn a_closed_surface_is_written_and_read_back_as_a_surface() {
        use solidcraft_values::{Plane, Seg2, Vec2};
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
}

/// Main's #30509 tests: a part number and revision written by the export and read back (decision
/// 96; scx-step writes them since PF6089).
#[cfg(test)]
mod part_number_tests {
    use super::*;
    use solidcraft_values::Vec3;

    #[test]
    fn step_single_part_metadata_roundtrip() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 5.0)).unwrap();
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

    #[test]
    fn step_metadata_identifiers_survive_generated_names_and_whitespace() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 5.0)).unwrap();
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

    #[test]
    fn step_metadata_generated_filename_is_not_a_part_number() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 5.0)).unwrap();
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

    /// #36258: whole spheres are written with a pole for their boundary instead of the seam run
    /// out and back, wherever they are: a ball, a hollow ball and a ball void in a box. Each reads
    /// back with its faces, volume and area, closed. A sphere face with a hole clear of the seam
    /// keeps its edges.
    /// Test change (scx PF9170, gate 1274): a ball whose hole cuts the seam kept the seam's pieces. scx
    /// now bounds it by its two rims and one pole on the sphere's axis, so the file has one
    /// `VERTEX_LOOP`; the body read back is held to the same faces, volume and area as before.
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
}
