//! STEP (ISO 10303-21) export: AP242 product structure, assemblies, names and colours.
//!
//! Each body's record is written as it is, the exact B-rep, by
//! [`topology`]: its material regions as solids, its open shells as a
//! surface model. Around it this writes one header, a representation context that states the
//! loosest body's accuracy (and one for each finer accuracy, which the bodies that have it are
//! written in), a product per part with its shape representation, named solids, surface and
//! face colours, and assemblies as
//! next-assembly-usage occurrences placed by item-defined transformations (the structure the
//! CAx-IF recommends and our reader follows), and each body's presentation layer as a
//! `PRESENTATION_LAYER_ASSIGNMENT` of its solids and surface model. Identical geometric entities (points, directions,
//! placements, curves, surfaces) are written once and referenced; ids are dense from `#1`.
//!
//! A body's physical material ([`Material`]) is written as the CAx-IF's recommended practices
//! for material identification and density give it ("material as property", their section 4):
//! a `PROPERTY_DEFINITION` named `material property` for its name, whose representation holds a
//! `DESCRIPTIVE_REPRESENTATION_ITEM` (the material's id and name), and one for its density, whose
//! representation holds a `MEASURE_REPRESENTATION_ITEM` named `density measure`, a
//! `POSITIVE_RATIO_MEASURE` in grams per cubic centimetre (a `DERIVED_UNIT` of the gram and the
//! centimetre). Both are properties of the part's `PRODUCT_DEFINITION` when every body of the
//! part that is written has the same material; otherwise each body with a material has them on a
//! `SHAPE_ASPECT` of the part's shape that its solids and surface model represent, as the
//! practice gives for a part whose solids have materials of their own. A body with no material
//! writes none of this.
//!
//! Lengths are written in the header's [`LengthUnit`], millimetres unless asked otherwise.
//!
//! A product can have curves beside its bodies, or instead of them ([`CurveSet`], a sketch's): each
//! set is a named `GEOMETRIC_CURVE_SET` in one `GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION`
//! of the product, linked to its `SHAPE_REPRESENTATION` as its solids and sheets are, so the curves
//! are placed with the product wherever an assembly uses it ([`super::curves`]). A file without
//! curves is written as it is without this.
//!
//! [`products`] writes products and assemblies, [`bodies`] the bodies of one part, and
//! [`solidcore_bodies`] solidcore bodies (`solidcore_ops::Body`) as one part, in one call.
//!
//! Origin: moved from SolidCraft's STEP export adapter (MIT OR Apache-2.0) with its history
//! (RFC 0003, 1.7).

use std::fmt::Write as _;

use solidcore_record::Vec3;
use solidcore_record::brep::Brep;
use solidcore_record::curve_set::CurveSet;
use solidcore_record::step::length_unit::LengthUnit;
use solidcore_record::step::protocol::Ap242Edition;

use super::{GeomWriter, Writer, curves, string, topology};
use crate::p21::Param;
use crate::vec::Vec3Geom as _;

/// A surface colour: sRGB as 0..1, its opacity (1 = opaque) and its name (`COLOUR_RGB`'s name,
/// empty for none).
#[derive(Clone, Debug, PartialEq)]
pub struct Colour {
    /// Red, green and blue, each from 0 to 1; anything else is refused ([`ExportError::Colour`]).
    pub rgb: [f32; 3],
    /// Opacity from 0 (invisible) to 1 (opaque); anything else is refused.
    pub opacity: f32,
    /// The colour's name (`COLOUR_RGB`'s name), empty for none.
    pub name: String,
}

/// A named body to export (coordinates in its part's frame, mm): its record, its colour if it has
/// one, and the faces with colours of their own (the record's face index and its colour).
pub struct ExportBody<'a> {
    /// The body's name: its solids' and surface model's name.
    pub name: String,
    /// The body's B-rep record, written as it is.
    pub record: &'a Brep,
    /// The colour of the whole body, if it has one.
    pub color: Option<Colour>,
    /// Faces with colours of their own: an index into the record's faces (one out of range is
    /// refused, [`ExportError::Face`]) and its colour.
    pub faces: Vec<(usize, Colour)>,
    /// The presentation layer the body is on, empty for none: bodies with the same layer name,
    /// in any product, are assigned to one `PRESENTATION_LAYER_ASSIGNMENT` named so.
    pub layer: String,
    /// The body's physical material, if the file is to state one (see the module's note).
    pub material: Option<Material>,
}

/// A physical material as a STEP file states it: its name and its density.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// The material's name, written as both the id and the name of its
    /// `DESCRIPTIVE_REPRESENTATION_ITEM`.
    pub name: String,
    /// Its density in grams per cubic centimetre: above 0 and finite, anything else is refused
    /// ([`ExportError::Material`]).
    pub density: f64,
}

/// A part or assembly: its own bodies and placed child products.
pub struct ExportProduct<'a> {
    /// `PRODUCT.id`; empty means no part number.
    pub part_number: String,
    /// `PRODUCT_DEFINITION_FORMATION.id`.
    pub revision: String,
    /// The product's name; `Part` when blank.
    pub name: String,
    /// The product's own bodies, in its frame.
    pub bodies: Vec<ExportBody<'a>>,
    /// (child product index, rigid placement in this product, column-major 4×4, occurrence name).
    pub children: Vec<(usize, [[f64; 4]; 4], String)>,
}

/// STEP text with the exact correspondence from input faces and edges to written entities.
#[derive(Clone, Debug, PartialEq)]
pub struct Exported {
    /// The complete Part 21 exchange structure.
    pub text: String,
    /// `ADVANCED_FACE` entity ids, indexed by input product, body and record face.
    /// An unreachable product has no body maps; a face used by no shell has id 0.
    pub face_ids: Vec<Vec<Vec<u64>>>,
    /// `EDGE_CURVE` entity ids, indexed as `face_ids` by product and body, then record edge.
    /// An edge used by no written face has id 0, and so has a whole sphere's seam, unless it was
    /// asked for ([`bodies_keeping_edges`]).
    pub edge_ids: Vec<Vec<Vec<u64>>>,
    /// `VERTEX_POINT` entity ids, indexed as `face_ids` by product and body, then record vertex.
    /// A vertex no written edge ends at has id 0.
    pub vertex_ids: Vec<Vec<Vec<u64>>>,
}

/// The FILE_NAME preprocessor version SolidCraft's exports write. The reader knows its own files
/// by it: a surface model of closed shells only, in such a file, is a closed surface
/// (`crate::topology`), where in another system's file it is taken as the solid it encloses.
pub const PREPROCESSOR: &str = "SolidCraft";

/// Header fields. Each is written as given; an empty field is written as an empty string.
#[derive(Clone, Debug, Default)]
pub struct Header {
    /// Part number for a single-part export; empty means unspecified.
    pub part_number: String,
    /// Revision in `PRODUCT_DEFINITION_FORMATION.id` for a single-part export; empty means unspecified.
    pub revision: String,
    /// FILE_NAME name (the file's own name).
    pub file_name: String,
    /// FILE_NAME time stamp (ISO 8601), empty when unknown.
    pub time_stamp: String,
    /// FILE_NAME author.
    pub author: String,
    /// FILE_NAME organization.
    pub organization: String,
    /// FILE_DESCRIPTION text.
    pub description: String,
    /// FILE_NAME preprocessor version: the program that wrote the file.
    pub preprocessor_version: String,
    /// FILE_NAME originating system: the system the model comes from.
    pub originating_system: String,
    /// The AP242 edition the file declares. It changes the header and the protocol's year alone:
    /// every record written here is one Edition 1 has and the later editions keep.
    pub edition: Ap242Edition,
    /// The unit the file states its lengths in. The bodies and placements given are in millimetres
    /// whatever it is; every length written is converted.
    pub length_unit: LengthUnit,
}

/// Why products could not be written.
#[derive(Clone, Debug, PartialEq)]
pub enum ExportError {
    /// No product, a root that is not one of them, or neither a body with a face nor a curve in the
    /// products the root reaches.
    Nothing,
    /// A child that is not one of the products.
    BadReference,
    /// A product that contains itself (or a tree deeper than 64).
    Recursive,
    /// A placement that is not a rotation and a translation.
    NotRigid,
    /// A body's record that does not write.
    Body {
        /// The body's name.
        name: String,
        /// Why the writer refused it.
        reason: String,
    },
    /// A set of curves with one that does not write.
    Curves {
        /// The set's name.
        name: String,
        /// Which curve, and why the writer refused it.
        reason: String,
    },
    /// A solidcore body whose record could not be made.
    Record {
        /// The body's name.
        name: String,
        /// Why its record could not be made.
        reason: String,
    },
    /// A body or face colour with a component or opacity that is not a number from 0 to 1.
    Colour {
        /// The body's name.
        name: String,
    },
    /// A body or a set of curves whose geometry holds a number that is not finite (a coordinate, a
    /// weight, a knot): STEP has no form for it.
    NotFinite {
        /// The body's or the set's name.
        name: String,
    },
    /// A body's material with a density that is not a finite number above 0.
    Material {
        /// The body's name.
        name: String,
    },
    /// A face colour for a face the body's record does not have.
    Face {
        /// The body's name.
        name: String,
        /// The face index given.
        face: usize,
        /// How many faces the record has.
        faces: usize,
    },
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nothing => f.write_str("nothing to export"),
            Self::BadReference => f.write_str("bad component reference"),
            Self::Recursive => f.write_str("the component tree is recursive"),
            Self::NotRigid => f.write_str("component placements must be rigid (rotation and translation) to export as STEP"),
            Self::Body { name, reason } | Self::Curves { name, reason } => write!(f, "STEP export of '{name}': {reason}"),
            Self::Record { name, reason } => write!(f, "STEP export of '{name}': no record: {reason}"),
            Self::Colour { name } => write!(f, "STEP export of '{name}': a colour or opacity is not a number from 0 to 1"),
            Self::NotFinite { name } => write!(f, "STEP export of '{name}': its geometry holds a number that is not finite"),
            Self::Material { name } => write!(f, "STEP export of '{name}': its material's density is not a number above 0"),
            Self::Face { name, face, faces } => write!(f, "STEP export of '{name}': face {face} has a colour, but the body has {faces} faces"),
        }
    }
}

impl std::error::Error for ExportError {}

type Result<T> = std::result::Result<T, ExportError>;

/// The least distance uncertainty written (mm).
const MIN_UNCERTAINTY: f64 = 1e-6;

fn s(text: &str) -> Param {
    Param::Str(text.to_string())
}
fn r(id: u64) -> Param {
    Param::Ref(id)
}
fn refs(ids: &[u64]) -> Param {
    Param::List(ids.iter().map(|i| r(*i)).collect())
}

/// The placement's origin, z and x axes; refused unless it is a rotation and a translation.
///
/// `m` is column-major: `m[0]`, `m[1]` and `m[2]` are the x, y and z axes and `m[3]` the
/// origin, each with its homogeneous entry last. The axes must be unit length, mutually
/// orthogonal and right-handed, and the bottom row (`m[0..3][3]`, `m[3][3]`) must be `0 0 0 1`,
/// each within 1e-6.
fn rigid_frame(m: &[[f64; 4]; 4]) -> Result<([f64; 3], [f64; 3], [f64; 3])> {
    let axis = |c: &[f64; 4]| Vec3::new(c[0], c[1], c[2]);
    let (x, y, z) = (axis(&m[0]), axis(&m[1]), axis(&m[2]));
    // Products by the kernel (`Vec3Geom`); here they are only compared with the tolerances.
    let dot = |a: Vec3, b: Vec3| a.dot(b);
    let cross = x.cross(y);
    let unit = |a: Vec3| (dot(a, a) - 1.0).abs() < 1e-6;
    let rotation =
        unit(x) && unit(y) && unit(z) && dot(x, y).abs() < 1e-6 && dot(x, z).abs() < 1e-6 && dot(y, z).abs() < 1e-6 && dot(cross, z) > 0.999_999;
    let affine = m[0][3].abs() < 1e-6 && m[1][3].abs() < 1e-6 && m[2][3].abs() < 1e-6 && (m[3][3] - 1.0).abs() < 1e-6;
    if !rotation || !affine || m.iter().flatten().any(|v| !v.is_finite()) {
        return Err(ExportError::NotRigid);
    }
    Ok(([m[3][0], m[3][1], m[3][2]], [z.x, z.y, z.z], [x.x, x.y, x.z]))
}

/// STEP text (AP242) for products with bodies and assembly placements; `root` is the top product.
///
/// # Errors
///
/// [`ExportError`]: nothing to write, a bad child reference, a recursive tree, a placement that
/// is not rigid, or a body whose record the writer refuses.
pub fn products(products: &[ExportProduct], root: usize, header: &Header) -> Result<String> {
    products_with_face_ids(products, root, header).map(|written| written.text)
}

/// [`products`] with the written entity id of every input record face and edge.
///
/// # Errors
///
/// As [`products`].
pub fn products_with_face_ids(products: &[ExportProduct], root: usize, header: &Header) -> Result<Exported> {
    products_with_face_names(products, root, header, |_, _, _| String::new())
}

/// Write AP242 products, naming each ADVANCED_FACE from its product, body and record face index.
/// An empty string leaves a face unnamed. Several faces can have the same name.
///
/// # Errors
///
/// As [`products`].
pub fn products_with_face_names(
    products: &[ExportProduct],
    root: usize,
    header: &Header,
    face_name: impl Fn(usize, usize, usize) -> String,
) -> Result<Exported> {
    products_naming(products, &[], root, header, face_name, |_, _, _| false)
}

/// [`products_with_face_ids`] with the curves of each product, `curves[i]` in the frame of
/// `products[i]`; a product past the end of `curves` has none. A product may have curves and no
/// body.
///
/// # Errors
///
/// As [`products`], and [`ExportError::Curves`] for a curve the writer refuses.
pub fn products_with_curves(products: &[ExportProduct], curves: &[Vec<CurveSet>], root: usize, header: &Header) -> Result<Exported> {
    products_naming(products, curves, root, header, |_, _, _| String::new(), |_, _, _| false)
}

/// [`products_with_face_names`], writing as an EDGE_CURVE each edge `keep_edge` picks (by product,
/// body and record edge index) because something added to the file refers to it: a whole sphere's
/// seam is otherwise left out ([`topology`]). `curves` are the products' curves, as
/// [`products_with_curves`] takes them.
fn products_naming(
    products: &[ExportProduct],
    curves: &[Vec<CurveSet>],
    root: usize,
    header: &Header,
    face_name: impl Fn(usize, usize, usize) -> String,
    keep_edge: impl Fn(usize, usize, usize) -> bool,
) -> Result<Exported> {
    if products.is_empty() || root >= products.len() {
        return Err(ExportError::Nothing);
    }
    // Products reachable from the root.
    let mut reach = vec![false; products.len()];
    let mut todo = vec![root];
    while let Some(p) = todo.pop() {
        if let Some(seen) = reach.get_mut(p)
            && !*seen
        {
            *seen = true;
            if let Some(x) = products.get(p) {
                todo.extend(x.children.iter().map(|(c, _, _)| *c));
            }
        }
    }
    let reached: Vec<(usize, &ExportProduct)> = products.iter().enumerate().filter(|(i, _)| reach.get(*i).copied().unwrap_or(false)).collect();
    // Only these are written: bodies in products the root does not reach do not count, and
    // neither do bodies with no face (they write no shape) or sets with no curve.
    let curves_of = |product: usize| curves.get(product).map(Vec::as_slice).unwrap_or_default();
    let shape = |(i, p): &(usize, &ExportProduct)| {
        p.bodies.iter().any(|b| !b.record.faces.is_empty()) || curves_of(*i).iter().any(|set| !set.curves.is_empty())
    };
    if !reached.iter().any(shape) {
        return Err(ExportError::Nothing);
    }
    for p in products {
        if p.children.iter().any(|(c, _, _)| *c >= products.len()) {
            return Err(ExportError::BadReference);
        }
    }
    if recursive(products, root) {
        return Err(ExportError::Recursive);
    }
    for b in reached.iter().flat_map(|(_, p)| &p.bodies) {
        let colours = b.color.iter().chain(b.faces.iter().map(|(_, c)| c));
        if colours.flat_map(|c| c.rgb.iter().chain(std::iter::once(&c.opacity))).any(|v| !(0.0..=1.0).contains(v)) {
            return Err(ExportError::Colour { name: b.name.clone() });
        }
        if b.record.vertices.iter().any(|v| v.point.iter().any(|x| !x.is_finite())) {
            return Err(ExportError::NotFinite { name: b.name.clone() });
        }
        if b.material.as_ref().is_some_and(|m| !(m.density.is_finite() && m.density > 0.0)) {
            return Err(ExportError::Material { name: b.name.clone() });
        }
        let faces = b.record.faces.len();
        if let Some(&(face, _)) = b.faces.iter().find(|(i, _)| *i >= faces) {
            return Err(ExportError::Face { name: b.name.clone(), face, faces });
        }
    }
    // The file's context states the loosest accuracy of the bodies ([`accuracy`]); a body whose
    // own accuracy is finer has a context of its own stating it, so a reader takes each body as
    // good as it is and not as good as the loosest body beside it.
    let uncertainty = reached.iter().flat_map(|(_, p)| &p.bodies).map(|b| accuracy(b.record)).fold(MIN_UNCERTAINTY, f64::max);

    let mut w = Writer::after(head(header));
    let app = w.add_distinct("APPLICATION_CONTEXT", &[s("managed model based 3d engineering")]);
    w.add_distinct(
        "APPLICATION_PROTOCOL_DEFINITION",
        &[s("international standard"), s("ap242_managed_model_based_3d_engineering"), Param::Int(header.edition.year()), r(app)],
    );
    let pctx = w.add_distinct("PRODUCT_CONTEXT", &[s(""), r(app), s("mechanical")]);
    let pdctx = w.add_distinct("PRODUCT_DEFINITION_CONTEXT", &[s("part definition"), r(app), s("design")]);
    let unit = header.length_unit;
    let length = length_unit(&mut w, unit);
    let rad = w.add_complex(&[
        ("NAMED_UNIT", vec![Param::Derived]),
        ("PLANE_ANGLE_UNIT", vec![]),
        ("SI_UNIT", vec![Param::Null, Param::Enum("RADIAN".into())]),
    ]);
    let sr = w.add_complex(&[
        ("NAMED_UNIT", vec![Param::Derived]),
        ("SI_UNIT", vec![Param::Null, Param::Enum("STERADIAN".into())]),
        ("SOLID_ANGLE_UNIT", vec![]),
    ]);
    let units = [length, rad, sr];
    let ctx = context(&mut w, units, uncertainty / unit.mm(), 1);
    // The contexts of bodies finer than the file's, by their accuracy's bits.
    let mut finer: Vec<(u64, u64)> = Vec::new();
    let origin =
        GeomWriter::new(&mut w).placement(&crate::geom::Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] });

    // Placements of children inside each parent, made before the parent's representation.
    let mut placements: Vec<Vec<u64>> = vec![Vec::new(); products.len()];
    for &(pi, p) in &reached {
        for (_, m, _) in &p.children {
            let (t, z, x) = rigid_frame(m)?;
            let mut g = GeomWriter::in_unit(&mut w, unit);
            let (pt, dz, dx) = (g.point(t), g.direction(z), g.direction(x));
            // Its own entity: it is an item of the parent's representation.
            let a = w.add_distinct("AXIS2_PLACEMENT_3D", &[s(""), r(pt), r(dz), r(dx)]);
            if let Some(v) = placements.get_mut(pi) {
                v.push(a);
            }
        }
    }
    let mut pd = vec![0u64; products.len()];
    let mut shape_rep = vec![0u64; products.len()];
    let mut product_ids = Vec::new();
    let mut styled = Vec::new();
    // Layers by name, in the order they are first met, with the items assigned to each.
    let mut layers: Vec<(&str, Vec<u64>)> = Vec::new();
    // The density unit, written with the first material.
    let mut density_unit: Option<u64> = None;
    let mut face_ids: Vec<Vec<Vec<u64>>> = products.iter().map(|_| Vec::new()).collect();
    let mut edge_ids: Vec<Vec<Vec<u64>>> = products.iter().map(|_| Vec::new()).collect();
    let mut vertex_ids: Vec<Vec<Vec<u64>>> = products.iter().map(|_| Vec::new()).collect();
    for &(pi, p) in &reached {
        let name = product_name(p);
        let prod = w.add_distinct("PRODUCT", &[s(&p.part_number), s(&name), s(""), refs(&[pctx])]);
        product_ids.push(prod);
        let pdf = w.add_distinct("PRODUCT_DEFINITION_FORMATION", &[s(&p.revision), s(""), r(prod)]);
        let d = w.add_distinct("PRODUCT_DEFINITION", &[s("design"), s(""), r(pdf), r(pdctx)]);
        let pds = w.add_distinct("PRODUCT_DEFINITION_SHAPE", &[s(""), s(""), r(d)]);
        // A named property distinguishes an explicit identifier such as BODY-1 from a
        // generated display name. An absent identifier stays empty in PRODUCT.id.
        if !p.part_number.is_empty() {
            let property = w.add_distinct("PROPERTY_DEFINITION", &[s("part_number"), s(""), r(d)]);
            let item = w.add_distinct("DESCRIPTIVE_REPRESENTATION_ITEM", &[s(""), s(&p.part_number)]);
            let rep = w.add_distinct("REPRESENTATION", &[s(""), refs(&[item]), r(ctx)]);
            w.add_distinct("PROPERTY_DEFINITION_REPRESENTATION", &[r(property), r(rep)]);
        }
        let mut items = vec![origin];
        items.extend(placements.get(pi).into_iter().flatten().copied());
        let srep = w.add_distinct("SHAPE_REPRESENTATION", &[s(&name), refs(&items), r(ctx)]);
        w.add_distinct("SHAPE_DEFINITION_REPRESENTATION", &[r(pds), r(srep)]);
        if let Some(slot) = pd.get_mut(pi) {
            *slot = d;
        }
        if let Some(slot) = shape_rep.get_mut(pi) {
            *slot = srep;
        }
        // The product's solids and its sheets, each in runs of bodies that come one after another
        // and share the context that states their accuracy. SolidCraft's reader meets a product's
        // linked representations last written first, and a file with one context gave it every
        // sheet, then every solid, each in body order: the runs are written in the reverse of
        // that, so it meets the bodies in the same order (a link update keeps body names by
        // position), and a file whose bodies are all as accurate is written as it was.
        let (mut solid_runs, mut sheet_runs): (Vec<(u64, Vec<u64>)>, Vec<(u64, Vec<u64>)>) = (Vec::new(), Vec::new());
        let mut product_faces = Vec::new();
        // Each written body's material, items and context, for its material property.
        let mut materials: Vec<(&ExportBody, Vec<u64>, u64)> = Vec::new();
        let mut product_edges = Vec::new();
        let mut product_vertices = Vec::new();
        for (bi, b) in p.bodies.iter().enumerate() {
            let before = w.non_finite();
            let written =
                topology::brep_with_face_names(&mut GeomWriter::in_unit(&mut w, unit), b.record, &b.name, &|fi| face_name(pi, bi, fi), &|e| {
                    keep_edge(pi, bi, e)
                })
                .map_err(|reason| ExportError::Body { name: b.name.clone(), reason })?;
            if w.non_finite() != before {
                return Err(ExportError::NotFinite { name: b.name.clone() });
            }
            let items: Vec<u64> = written.solids.iter().copied().chain(written.sheets).chain(written.closed_sheets).collect();
            if let Some(c) = &b.color {
                for item in &items {
                    styled.push(style(&mut w, *item, c));
                }
            }
            let layer = b.layer.trim();
            if !layer.is_empty() && !items.is_empty() {
                match layers.iter_mut().find(|(name, _)| *name == layer) {
                    Some((_, assigned)) => assigned.extend(&items),
                    None => layers.push((layer, items.clone())),
                }
            }
            // Faces with colours of their own.
            for (index, c) in &b.faces {
                if let Some(&face) = written.faces.get(*index).filter(|id| **id != 0) {
                    styled.push(style(&mut w, face, c));
                }
            }
            product_faces.push(written.faces);
            product_edges.push(written.edges);
            product_vertices.push(written.vertices);
            let own = accuracy(b.record);
            let body_ctx = if own < uncertainty { finer_context(&mut w, units, unit, &mut finer, own) } else { ctx };
            if !items.is_empty() {
                materials.push((b, items.clone(), body_ctx));
            }
            let surface_items: Vec<u64> = written.sheets.into_iter().chain(written.closed_sheets).collect();
            for (runs, items) in [(&mut solid_runs, written.solids), (&mut sheet_runs, surface_items)] {
                if items.is_empty() {
                    continue;
                }
                match runs.last_mut().filter(|(c, _)| *c == body_ctx) {
                    Some((_, list)) => list.extend(items),
                    None => runs.push((body_ctx, items)),
                }
            }
        }
        if let Some(slot) = face_ids.get_mut(pi) {
            *slot = product_faces;
        }
        if let Some(slot) = edge_ids.get_mut(pi) {
            *slot = product_edges;
        }
        if let Some(slot) = vertex_ids.get_mut(pi) {
            *slot = product_vertices;
        }
        let solids = solid_runs.into_iter().rev().map(|run| ("ADVANCED_BREP_SHAPE_REPRESENTATION", run));
        let sheets = sheet_runs.into_iter().rev().map(|run| ("MANIFOLD_SURFACE_SHAPE_REPRESENTATION", run));
        for (kind, (body_ctx, list)) in solids.chain(sheets) {
            let rep = w.add_distinct(kind, &[s(&name), refs(&[list, vec![origin]].concat()), r(body_ctx)]);
            w.add_distinct("SHAPE_REPRESENTATION_RELATIONSHIP", &[s(""), s(""), r(srep), r(rep)]);
        }
        // The curves are exact, so their context states the finest accuracy a file does.
        let before = w.non_finite();
        let sets = curves::curve_sets(&mut GeomWriter::in_unit(&mut w, unit), curves_of(pi), MIN_UNCERTAINTY)
            .map_err(|(name, reason)| ExportError::Curves { name, reason })?;
        if w.non_finite() != before {
            let name = curves_of(pi).first().map(|set| set.name.clone()).unwrap_or_default();
            return Err(ExportError::NotFinite { name });
        }
        if !sets.is_empty() {
            let curve_ctx = if MIN_UNCERTAINTY < uncertainty { finer_context(&mut w, units, unit, &mut finer, MIN_UNCERTAINTY) } else { ctx };
            let items = refs(&[sets, vec![origin]].concat());
            let rep = w.add_distinct("GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION", &[s(&name), items, r(curve_ctx)]);
            w.add_distinct("SHAPE_REPRESENTATION_RELATIONSHIP", &[s(""), s(""), r(srep), r(rep)]);
        }
        // The part's material when all its written bodies share one, else each body's own.
        let first = materials.first().and_then(|(b, _, _)| b.material.as_ref());
        if let Some(m) = first.filter(|m| materials.iter().all(|(b, _, _)| b.material.as_ref() == Some(*m))) {
            material_property(&mut w, &mut density_unit, d, m, ctx);
        } else {
            for (b, items, body_ctx) in &materials {
                let Some(m) = &b.material else { continue };
                let aspect = w.add_distinct("SHAPE_ASPECT", &[s(&b.name), s(""), r(pds), Param::Enum("F".into())]);
                let shape = w.add_distinct("PROPERTY_DEFINITION", &[s(""), s(""), r(aspect)]);
                let rep = w.add_distinct("SHAPE_REPRESENTATION", &[s(&b.name), refs(items), r(*body_ctx)]);
                w.add_distinct("SHAPE_DEFINITION_REPRESENTATION", &[r(shape), r(rep)]);
                material_property(&mut w, &mut density_unit, aspect, m, ctx);
            }
        }
    }
    if !product_ids.is_empty() {
        w.add_distinct("PRODUCT_RELATED_PRODUCT_CATEGORY", &[s("part"), s(""), refs(&product_ids)]);
    }
    // Assembly occurrences.
    for &(pi, p) in &reached {
        for (k, (ci, _, oname)) in p.children.iter().enumerate() {
            let (Some(&parent_pd), Some(&child_pd), Some(&parent_sr), Some(&child_sr), Some(&target)) =
                (pd.get(pi), pd.get(*ci), shape_rep.get(pi), shape_rep.get(*ci), placements.get(pi).and_then(|v| v.get(k)))
            else {
                continue;
            };
            let nm = if oname.trim().is_empty() {
                format!("{}:{}", products.get(*ci).map(product_name).unwrap_or_default(), k + 1)
            } else {
                oname.clone()
            };
            let nauo = w.add_distinct("NEXT_ASSEMBLY_USAGE_OCCURRENCE", &[s(&nm), s(&nm), s(""), r(parent_pd), r(child_pd), Param::Null]);
            let pds = w.add_distinct("PRODUCT_DEFINITION_SHAPE", &[s(""), s(""), r(nauo)]);
            let idt = w.add_distinct("ITEM_DEFINED_TRANSFORMATION", &[s(""), s(""), r(origin), r(target)]);
            let rr = w.add_complex(&[
                ("REPRESENTATION_RELATIONSHIP", vec![s(""), s(""), r(child_sr), r(parent_sr)]),
                ("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION", vec![r(idt)]),
                ("SHAPE_REPRESENTATION_RELATIONSHIP", vec![]),
            ]);
            w.add_distinct("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", &[r(rr), r(pds)]);
        }
    }
    if !styled.is_empty() {
        w.add_distinct("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION", &[s(""), refs(&styled), r(ctx)]);
    }
    for (name, assigned) in &layers {
        w.add_distinct("PRESENTATION_LAYER_ASSIGNMENT", &[s(name), s(""), refs(assigned)]);
    }

    let mut text = w.into_text();
    text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(Exported { text, face_ids, edge_ids, vertex_ids })
}

/// The file up to its first entity.
fn head(header: &Header) -> String {
    let mut text = String::new();
    text.push_str("ISO-10303-21;\nHEADER;\n");
    let _ = writeln!(text, "FILE_DESCRIPTION(({}),'2;1');", string(&header.description));
    let _ = writeln!(
        text,
        "FILE_NAME({},{},({}),({}),{},{},'');",
        string(&header.file_name),
        string(&header.time_stamp),
        string(&header.author),
        string(&header.organization),
        string(&header.preprocessor_version),
        string(&header.originating_system)
    );
    let _ = write!(text, "FILE_SCHEMA(('{}'));\nENDSEC;\nDATA;\n", header.edition.schema());
    text
}

/// How many times looser than the accuracy a body states its loosest edge or vertex may be. The
/// record check refuses an edge from 1000 times the body's tolerance (`SmBrep::Test #59`). An
/// edge of a valid body lies off its faces by up to half its tolerance, and the kernel may raise
/// it to four times that gap: 200 times the accuracy at most.
const LOOSEST_OVER_ACCURACY: f64 = 100.0;

/// The accuracy a body is written with, at least [`MIN_UNCERTAINTY`]: the largest of its record's
/// tolerance, a hundredth ([`LOOSEST_OVER_ACCURACY`]) of its loosest edge's or vertex's, and what
/// a reader needs to cover the vertices that lie off their edges' ends or their face
/// ([`crate::assembly::accuracy_for_vertices`]) and to close each spline surface and each edge
/// that nearly meets itself ([`crate::topology::accuracy_closing`],
/// [`crate::assembly::accuracy_for_closed_edges`]). Never more than its loosest tolerance.
///
/// STEP keeps no tolerance per edge, and a reader takes the one accuracy for every face of the
/// body. The loosest tolerance itself merged every detail smaller than one loose corner's gap
/// (#42543). The record's alone may be so much finer than a loose edge (#11997), or than a
/// vertex's gap (#22579), that a reader refuses the body.
fn accuracy(r: &Brep) -> f64 {
    let own = if r.tolerance.is_finite() { r.tolerance.max(MIN_UNCERTAINTY) } else { MIN_UNCERTAINTY };
    let loosest = r.edges.iter().map(|e| e.tolerance).chain(r.vertices.iter().map(|v| v.tolerance)).filter(|t| t.is_finite()).fold(own, f64::max);
    if loosest <= own {
        return own;
    }
    let covered = crate::assembly::accuracy_for_vertices(r, own.max(loosest / LOOSEST_OVER_ACCURACY)).min(loosest);
    // A face whose loop lies across the seam of a surface left open is refused and left out.
    let closed = (r.faces.iter()).fold(covered, |stated, face| {
        let written = if topology::as_form(face, r.tolerance) { face.parameters() } else { &face.surface };
        crate::topology::accuracy_closing(written, stated, loosest)
    });
    crate::assembly::accuracy_for_closed_edges(r, closed, loosest)
}

/// The length unit `unit`: an SI unit, or for the inch and the foot a unit converted from the
/// millimetre. The conversion factor is a simple instance, the form every reader takes.
fn length_unit(w: &mut Writer, unit: LengthUnit) -> u64 {
    let mut metre = |prefix: Param| {
        w.add_complex(&[("LENGTH_UNIT", vec![]), ("NAMED_UNIT", vec![Param::Derived]), ("SI_UNIT", vec![prefix, Param::Enum("METRE".into())])])
    };
    let name = match unit {
        LengthUnit::Millimetre => return metre(Param::Enum("MILLI".into())),
        LengthUnit::Centimetre => return metre(Param::Enum("CENTI".into())),
        LengthUnit::Metre => return metre(Param::Null),
        LengthUnit::Inch => "INCH",
        LengthUnit::Foot => "FOOT",
    };
    let mm = metre(Param::Enum("MILLI".into()));
    // A length: the metre's exponent is 1, those of the six other base quantities are 0.
    let exponents = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0].map(Param::Real);
    let dimensions = w.add("DIMENSIONAL_EXPONENTS", &exponents);
    let factor = w.add("LENGTH_MEASURE_WITH_UNIT", &[Param::Typed("LENGTH_MEASURE".into(), vec![Param::Real(unit.mm())]), r(mm)]);
    w.add_complex(&[("CONVERSION_BASED_UNIT", vec![s(name), r(factor)]), ("LENGTH_UNIT", vec![]), ("NAMED_UNIT", vec![r(dimensions)])])
}

/// A geometric representation context `Context #number` in the length unit, radians and steradians
/// (`units`) that states `uncertainty`, in that length unit, as its distance accuracy.
fn context(w: &mut Writer, units: [u64; 3], uncertainty: f64, number: usize) -> u64 {
    let unc = w.add_distinct(
        "UNCERTAINTY_MEASURE_WITH_UNIT",
        &[Param::Typed("LENGTH_MEASURE".into(), vec![Param::Real(uncertainty)]), r(units[0]), s("distance_accuracy_value"), s("confusion accuracy")],
    );
    w.add_complex(&[
        ("GEOMETRIC_REPRESENTATION_CONTEXT", vec![Param::Int(3)]),
        ("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", vec![refs(&[unc])]),
        ("GLOBAL_UNIT_ASSIGNED_CONTEXT", vec![refs(&units)]),
        ("REPRESENTATION_CONTEXT", vec![s(&format!("Context #{number}")), s("3D Context with UNIT and UNCERTAINTY")]),
    ])
}

/// The context, in the file's length `unit`, of what is accurate to `own` mm, finer than the file's own: the one in `finer` (by
/// the accuracy's bits), written the first time it is asked for.
fn finer_context(w: &mut Writer, units: [u64; 3], unit: LengthUnit, finer: &mut Vec<(u64, u64)>, own: f64) -> u64 {
    if let Some(&(_, c)) = finer.iter().find(|(bits, _)| *bits == own.to_bits()) {
        return c;
    }
    let c = context(w, units, own / unit.mm(), finer.len() + 2);
    finer.push((own.to_bits(), c));
    c
}

/// The material `m` as the properties of `of` (a part's `PRODUCT_DEFINITION` or a
/// `SHAPE_ASPECT`): its name and its density in grams per cubic centimetre, the unit written once
/// into `unit`. Their representations are in the context `ctx`.
fn material_property(w: &mut Writer, unit: &mut Option<u64>, of: u64, m: &Material, ctx: u64) {
    let unit = *unit.get_or_insert_with(|| {
        let gram =
            w.add_complex(&[("MASS_UNIT", vec![]), ("NAMED_UNIT", vec![Param::Derived]), ("SI_UNIT", vec![Param::Null, Param::Enum("GRAM".into())])]);
        let cm = w.add_complex(&[
            ("LENGTH_UNIT", vec![]),
            ("NAMED_UNIT", vec![Param::Derived]),
            ("SI_UNIT", vec![Param::Enum("CENTI".into()), Param::Enum("METRE".into())]),
        ]);
        let per_gram = w.add_distinct("DERIVED_UNIT_ELEMENT", &[r(gram), Param::Real(1.0)]);
        let per_cm = w.add_distinct("DERIVED_UNIT_ELEMENT", &[r(cm), Param::Real(-3.0)]);
        w.add_distinct("DERIVED_UNIT", &[refs(&[per_gram, per_cm])])
    });
    let named = w.add_distinct("PROPERTY_DEFINITION", &[s("material property"), s("material name"), r(of)]);
    let item = w.add_distinct("DESCRIPTIVE_REPRESENTATION_ITEM", &[s(&m.name), s(&m.name)]);
    let rep = w.add_distinct("REPRESENTATION", &[s("material name"), refs(&[item]), r(ctx)]);
    w.add_distinct("PROPERTY_DEFINITION_REPRESENTATION", &[r(named), r(rep)]);
    let density = w.add_distinct("PROPERTY_DEFINITION", &[s("material property"), s("density"), r(of)]);
    let measure = Param::Typed("POSITIVE_RATIO_MEASURE".into(), vec![Param::Real(m.density)]);
    let item = w.add_distinct("MEASURE_REPRESENTATION_ITEM", &[s("density measure"), measure, r(unit)]);
    let rep = w.add_distinct("REPRESENTATION", &[s("density"), refs(&[item]), r(ctx)]);
    w.add_distinct("PROPERTY_DEFINITION_REPRESENTATION", &[r(density), r(rep)]);
}

/// A product's name as written: `Part` when it is blank.
fn product_name(p: &ExportProduct) -> String {
    if p.name.trim().is_empty() { "Part".to_string() } else { p.name.clone() }
}

/// The deepest assembly written: a product tree with more levels is refused as recursive.
const MAX_LEVELS: usize = 65;

/// Whether the tree under `root` contains a product inside itself, or has more than
/// [`MAX_LEVELS`] levels. Every child must be one of the products.
///
/// A depth-first walk that colours products as it goes (unvisited, on the current path, done)
/// and keeps for each done product its height (the levels from it down, itself included). A
/// product shared by several parents is walked once; reaching it again at a level checks the
/// levels below it from its height. The recursion is at most [`MAX_LEVELS`] deep.
fn recursive(products: &[ExportProduct], root: usize) -> bool {
    walk_tree(products, root).0
}

/// [`recursive`]'s answer and how many times the walk entered a product: at most once per
/// product plus once per child reference.
fn walk_tree(products: &[ExportProduct], root: usize) -> (bool, usize) {
    #[derive(Clone, Copy)]
    enum Mark {
        New,
        OnPath,
        Done(usize),
    }
    /// The height of `p`, entered at `level` (the root at 0); `None` for a cycle or too many levels.
    fn walk(products: &[ExportProduct], marks: &mut [Mark], visits: &mut usize, p: usize, level: usize) -> Option<usize> {
        *visits += 1;
        if level >= MAX_LEVELS {
            return None;
        }
        match marks.get(p).copied()? {
            Mark::OnPath => return None,
            Mark::Done(height) => return (level + height <= MAX_LEVELS).then_some(height),
            Mark::New => {}
        }
        if let Some(m) = marks.get_mut(p) {
            *m = Mark::OnPath;
        }
        let mut below = 0;
        for (c, _, _) in products.get(p).map(|x| x.children.as_slice()).unwrap_or_default() {
            below = below.max(walk(products, marks, visits, *c, level + 1)?);
        }
        if let Some(m) = marks.get_mut(p) {
            *m = Mark::Done(below + 1);
        }
        Some(below + 1)
    }
    let mut visits = 0;
    let bad = walk(products, &mut vec![Mark::New; products.len()], &mut visits, root, 0).is_none();
    (bad, visits)
}

/// A surface colour for an item (STYLED_ITEM chain; the styles are shared), named as its look is
/// (`COLOUR_RGB`'s name, read back on import) when it has a name.
fn style(w: &mut Writer, item: u64, colour: &Colour) -> u64 {
    let Colour { rgb: c, opacity, name } = colour;
    let opacity = *opacity;
    let rgb = w.add("COLOUR_RGB", &[s(name), Param::Real(c[0] as f64), Param::Real(c[1] as f64), Param::Real(c[2] as f64)]);
    let fasc = w.add("FILL_AREA_STYLE_COLOUR", &[s(""), r(rgb)]);
    let fas = w.add("FILL_AREA_STYLE", &[s(""), refs(&[fasc])]);
    let ssfa = w.add("SURFACE_STYLE_FILL_AREA", &[r(fas)]);
    // A see-through look states its transparency (1 = invisible) as a rendering property:
    // `SURFACE_STYLE_TRANSPARENT` belongs to the rendering properties, and readers that follow
    // the schema read it from `SURFACE_STYLE_RENDERING_WITH_PROPERTIES`, not from the side
    // style directly (#33772).
    let sides = if opacity < 1.0 {
        let tr = w.add("SURFACE_STYLE_TRANSPARENT", &[Param::Real((1.0 - opacity as f64).clamp(0.0, 1.0))]);
        let rendering = w.add("SURFACE_STYLE_RENDERING_WITH_PROPERTIES", &[Param::Enum("NORMAL_SHADING".into()), r(rgb), refs(&[tr])]);
        vec![ssfa, rendering]
    } else {
        vec![ssfa]
    };
    let sss = w.add("SURFACE_SIDE_STYLE", &[s(""), refs(&sides)]);
    let ssu = w.add("SURFACE_STYLE_USAGE", &[Param::Enum("BOTH".into()), r(sss)]);
    let psa = w.add("PRESENTATION_STYLE_ASSIGNMENT", &[refs(&[ssu])]);
    w.add_distinct("STYLED_ITEM", &[s("color"), refs(&[psa]), r(item)])
}

/// STEP text for the bodies of one part, named after the file (`Part` when it has no name).
///
/// # Errors
///
/// As [`products`].
pub fn bodies(bodies: Vec<ExportBody<'_>>, header: &Header) -> Result<String> {
    bodies_with_face_ids(bodies, header).map(|written| written.text)
}

/// [`bodies`] with face and edge entity ids under its one product, in input body order.
///
/// # Errors
///
/// As [`products`].
pub fn bodies_with_face_ids(bodies: Vec<ExportBody<'_>>, header: &Header) -> Result<Exported> {
    bodies_with_face_names(bodies, header, |_, _| String::new())
}

/// Write a flat STEP product with names for the supplied record faces and return their entity IDs.
///
/// # Errors
///
/// As [`products`].
pub fn bodies_with_face_names(bodies: Vec<ExportBody<'_>>, header: &Header, face_name: impl Fn(usize, usize) -> String) -> Result<Exported> {
    bodies_keeping_edges(bodies, header, face_name, |_, _| false)
}

/// [`bodies_with_face_names`], with each edge `keep_edge` picks (by body and record edge index)
/// written as an EDGE_CURVE even where it is a whole sphere's seam, for a caller that adds
/// something to the file that refers to it (a dimension, a datum).
///
/// # Errors
///
/// As [`products`].
pub fn bodies_keeping_edges(
    bodies: Vec<ExportBody<'_>>,
    header: &Header,
    face_name: impl Fn(usize, usize) -> String,
    keep_edge: impl Fn(usize, usize) -> bool,
) -> Result<Exported> {
    bodies_with_curves(bodies, Vec::new(), header, face_name, keep_edge)
}

/// [`bodies_keeping_edges`] with `curves` beside the bodies in the one part, or instead of them.
///
/// # Errors
///
/// As [`products_with_curves`].
pub fn bodies_with_curves(
    bodies: Vec<ExportBody<'_>>,
    curves: Vec<CurveSet>,
    header: &Header,
    face_name: impl Fn(usize, usize) -> String,
    keep_edge: impl Fn(usize, usize) -> bool,
) -> Result<Exported> {
    let name =
        if header.file_name.is_empty() { "Part".to_string() } else { strip_suffix(strip_suffix(&header.file_name, ".step"), ".stp").to_string() };
    let p = ExportProduct { part_number: header.part_number.clone(), revision: header.revision.clone(), name, bodies, children: Vec::new() };
    products_naming(&[p], &[curves], 0, header, |_, body, face| face_name(body, face), |_, body, edge| keep_edge(body, edge))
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

/// STEP text for solidcore bodies as one part, each named: their records
/// ([`solidcore_ops::Body::to_record`]) written by [`bodies`], with no colours.
///
/// # Errors
///
/// [`ExportError::Record`] where a body's record cannot be made; otherwise as [`products`].
pub fn solidcore_bodies(named: &[(&str, &solidcore_ops::Body)], header: &Header) -> Result<String> {
    let mut records = Vec::new();
    for (name, body) in named {
        let (record, _) = body.to_record().map_err(|e| ExportError::Record { name: (*name).to_string(), reason: e.to_string() })?;
        records.push(record);
    }
    let list = named
        .iter()
        .zip(&records)
        .map(|((name, _), record)| ExportBody {
            name: (*name).to_string(),
            record,
            color: None,
            faces: Vec::new(),
            layer: String::new(),
            material: None,
        })
        .collect();
    bodies(list, header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::p21;
    use crate::write::real;

    #[test]
    fn numbers_and_strings() {
        assert_eq!(real(1.0), "1.0");
        assert_eq!(real(1e-6), "1.E-6");
        assert_eq!(real(-2.5e20), "-2.5E20");
        assert_eq!(real(3.0e100), "3.E100");
        assert_eq!(string("it's"), "'it''s'");
        assert_eq!(string("é"), "'\\X2\\00E9\\X0\\'");
        let ex = p21::parse(&format!("ISO-10303-21;DATA;#1=A({},{});ENDSEC;END-ISO-10303-21;", string("a'b\\é"), real(1e-6))).unwrap();
        let p = ex.get(1).unwrap().params();
        assert_eq!(p[0].as_str(), Some("a'b\\é"));
        assert_eq!(p[1].as_f64(), Some(1e-6));
        // Names of several non-ASCII characters in a row read back whole (#2344).
        for name in ["圆角", "凸台-拉伸7", "ネジ穴", "Gehäuse 😀"] {
            let ex = p21::parse(&format!("ISO-10303-21;DATA;#1=A({});ENDSEC;END-ISO-10303-21;", string(name))).unwrap();
            assert_eq!(ex.get(1).unwrap().params()[0].as_str(), Some(name));
        }
    }

    /// A solidcore box and a cut cylinder written in one call: one part with two named solids,
    /// AP242, and the errors for nothing to write.
    #[test]
    fn solidcore_bodies_write_as_one_part() {
        let bx = solidcore_ops::make_box([0.0; 3], [10.0, 20.0, 5.0]).unwrap();
        let cyl = solidcore_ops::make_cylinder([30.0, 0.0, 0.0], 2.0, 8.0).unwrap();
        let text = solidcore_bodies(&[("Block", &bx), ("Pin", &cyl)], &Header { file_name: "parts.step".into(), ..Default::default() }).unwrap();
        assert!(text.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF"));
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 2, "{text}");
        assert!(text.contains("MANIFOLD_SOLID_BREP('Block'") && text.contains("MANIFOLD_SOLID_BREP('Pin'"));
        assert!(text.contains("PRODUCT('','parts'"));
        assert_eq!(solidcore_bodies(&[], &Header::default()), Err(ExportError::Nothing));
    }

    /// The edition is what the file says of itself, its schema identifier and the protocol's year:
    /// every other line is the Edition 1 file's, which is what is written unless asked otherwise.
    #[test]
    fn a_later_edition_changes_only_what_the_file_declares() {
        let bx = solidcore_ops::make_box([0.0; 3], [10.0, 20.0, 5.0]).unwrap();
        let write = |edition| solidcore_bodies(&[("Block", &bx)], &Header { file_name: "block.step".into(), edition, ..Default::default() }).unwrap();
        let first = write(Ap242Edition::First);
        assert_eq!(solidcore_bodies(&[("Block", &bx)], &Header { file_name: "block.step".into(), ..Default::default() }).unwrap(), first);
        for (edition, version, year) in [(Ap242Edition::Second, 3, 2020), (Ap242Edition::Third, 4, 2022), (Ap242Edition::Fourth, 7, 2025)] {
            let later = write(edition);
            assert_eq!(first.lines().count(), later.lines().count());
            let changed: Vec<_> = first.lines().zip(later.lines()).filter(|(a, b)| a != b).map(|(_, b)| b).collect();
            let [schema, protocol] = changed[..] else { panic!("{edition:?}: {changed:?}") };
            assert_eq!(schema, format!("FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 {version} 1 4 }}'));"));
            assert!(protocol.contains("APPLICATION_PROTOCOL_DEFINITION(") && protocol.contains(&format!(",{year},")), "{protocol}");
        }
    }

    /// A file in inches says so, and its numbers are inches: the points, radii and accuracy, and the
    /// lengths among the parameters of its surfaces. A box of 1 × 2 × 3 inches and a cylinder of
    /// radius 1 inch and height 2 inches hold no other lengths. The default stays millimetres.
    #[test]
    fn every_length_is_written_in_the_unit_the_file_states() {
        let bx = solidcore_ops::make_box([0.0; 3], [25.4, 50.8, 76.2]).unwrap();
        let cyl = solidcore_ops::make_cylinder([0.0; 3], 25.4, 50.8).unwrap();
        let write = |body, length_unit| solidcore_bodies(&[("Part", body)], &Header { length_unit, ..Default::default() }).unwrap();
        // The coordinates of the 3D points and of the 2D ones, which are surface parameters.
        let points = |text: &str| {
            let ex = p21::parse(text).unwrap();
            let all = ex.entities.values().filter(|e| e.name() == "CARTESIAN_POINT");
            let all: Vec<Vec<f64>> = all.map(|e| e.params()[1].as_list().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()).collect();
            all.into_iter().partition::<Vec<_>, _>(|p| p.len() == 3)
        };
        let near = |x: f64, whole: &[f64]| whole.iter().any(|w| (x.abs() - w).abs() < 1e-12);
        let text = write(&bx, LengthUnit::Inch);
        let (space, uv) = points(&text);
        assert!(space.iter().chain(&uv).flatten().all(|x| near(*x, &[0.0, 1.0, 2.0, 3.0])), "{text}");
        assert_eq!((space.len(), uv.is_empty()), (8, false), "the corners, one of them the origin");
        assert!(text.contains("CONVERSION_BASED_UNIT('INCH',"), "{text}");
        let text = write(&cyl, LengthUnit::Inch);
        assert!(text.contains("CYLINDRICAL_SURFACE('',#") && text.contains(",1.0);"), "{text}");
        // The caps' curves start from a corner of their planes, so each point is held against those in
        // millimetres, an inch being 25.4 of them. The writer shares equal points, and rounding
        // decides which are equal, so the two files need not hold the same number.
        let (inches, millimetres) = (points(&text), points(&write(&cyl, LengthUnit::Millimetre)));
        assert!(!inches.1.is_empty(), "{text}");
        for (inch, mm) in [(&inches.0, &millimetres.0), (&inches.1, &millimetres.1)] {
            let same = |i: &Vec<f64>, m: &Vec<f64>| i.iter().zip(m).all(|(i, m)| (i * 25.4 - m).abs() < 1e-10);
            assert!(inch.iter().all(|i| mm.iter().any(|m| same(i, m))), "{text}");
            assert!(mm.iter().all(|m| inch.iter().any(|i| same(i, m))), "{text}");
        }
        // On a cylinder's wall u is an angle, the same in every unit, and only v a length.
        let position = crate::geom::Placement { origin: [0.0; 3], axis: [0.0, 0.0, 1.0], ref_direction: [1.0, 0.0, 0.0] };
        assert_eq!(crate::write::uv_lengths(&crate::geom::Surface::Cylinder { position, radius: 25.4 }), [false, true]);

        assert_eq!(write(&bx, LengthUnit::Millimetre), solidcore_bodies(&[("Part", &bx)], &Header::default()).unwrap());
        for unit in LengthUnit::ALL {
            let text = write(&bx, unit);
            let ex = p21::parse(&text).unwrap();
            let context = *ex.entities.iter().find(|(_, e)| e.has("GLOBAL_UNIT_ASSIGNED_CONTEXT")).unwrap().0;
            let read = crate::units::context(&ex, context);
            assert_eq!(read.units.len, unit.mm(), "{unit:?}");
            let (record, _) = bx.to_record().unwrap();
            let uncertainty = read.uncertainty.unwrap();
            assert!((uncertainty - accuracy(&record)).abs() < 1e-12 * uncertainty, "{unit:?}: {uncertainty}");
            assert_eq!(LengthUnit::from_symbol(unit.symbol()), Some(unit));
        }
        assert_eq!(LengthUnit::from_symbol("yd"), None);
    }

    /// A face's surface is written once, for the face and for the curves of all its edges: a
    /// box's six planes, not again for each of the 24 uses of its edges.
    #[test]
    fn a_faces_surface_is_written_once() {
        let bx = solidcore_ops::make_box([0.0; 3], [10.0, 20.0, 5.0]).unwrap();
        let (record, _) = bx.to_record().unwrap();
        let mut w = Writer::default();
        let mut g = GeomWriter::new(&mut w);
        topology::brep(&mut g, &record, "Block").unwrap();
        assert_eq!(g.surfaces_written, 6);
        let text = solidcore_bodies(&[("Block", &bx)], &Header::default()).unwrap();
        assert_eq!(text.matches("=PCURVE(").count(), 24, "{text}");
    }

    /// An assembly placing a part (a box) once by `m` in an empty root.
    fn placed(m: [[f64; 4]; 4]) -> Result<String> {
        let bx = solidcore_ops::make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap();
        let (record, _) = bx.to_record().unwrap();
        let part = ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Part".into(),
            bodies: vec![ExportBody { name: "B".into(), record: &record, color: None, faces: Vec::new(), layer: String::new(), material: None }],
            children: vec![],
        };
        let root = ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Root".into(),
            bodies: vec![],
            children: vec![(1, m, String::new())],
        };
        products(&[root, part], 0, &Header::default())
    }

    const IDENTITY: [[f64; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

    /// A rotation about z by a quarter turn and a translation is rigid and writes.
    #[test]
    fn a_rotation_and_translation_writes() {
        let m = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [50.0, -3.0, 7.0, 1.0]];
        let text = placed(m).unwrap();
        assert!(text.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE("), "{text}");
        assert!(placed(IDENTITY).is_ok());
    }

    /// A z axis that is not the unit x × y is refused, though x and y are a rotation's and z lies
    /// along x × y enough for `(x × y)·z` to pass: `[100, 0, 1]` and `[0, 0, 2]` were written as
    /// placement axes.
    #[test]
    fn a_z_axis_that_is_not_x_cross_y_is_not_rigid() {
        for z in [[100.0, 0.0, 1.0], [0.0, 0.0, 2.0], [0.0, 1e-3, 1.0]] {
            let mut m = IDENTITY;
            m[2] = [z[0], z[1], z[2], 0.0];
            assert_eq!(placed(m), Err(ExportError::NotRigid), "{z:?}");
        }
    }

    /// A homogeneous bottom row other than `0 0 0 1` (column-major: `m[0..3][3]` and `m[3][3]`) is
    /// refused: it was dropped, and the part written at an identity placement.
    #[test]
    fn a_non_affine_matrix_is_not_rigid() {
        for (col, v) in [(3, 2.0), (3, 0.0), (0, 0.5), (1, -1e-3), (2, 1.0)] {
            let mut m = IDENTITY;
            if let Some(slot) = m.get_mut(col).and_then(|c| c.get_mut(3)) {
                *slot = v;
            }
            assert_eq!(placed(m), Err(ExportError::NotRigid), "m[{col}][3] = {v}");
        }
    }

    /// A body only in a product the root does not reach is not written, so there is nothing to
    /// export: it wrote a file with no body.
    #[test]
    fn a_body_the_root_does_not_reach_is_nothing_to_export() {
        let bx = solidcore_ops::make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap();
        let (record, _) = bx.to_record().unwrap();
        let root = ExportProduct { part_number: String::new(), revision: String::new(), name: "Root".into(), bodies: vec![], children: vec![] };
        let stray = ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Stray".into(),
            bodies: vec![ExportBody { name: "B".into(), record: &record, color: None, faces: Vec::new(), layer: String::new(), material: None }],
            children: vec![],
        };
        let list = [root, stray];
        let err = products(&list, 0, &Header::default()).unwrap_err();
        assert_eq!(err, ExportError::Nothing);
        assert_eq!(err.to_string(), "nothing to export");
        // From the product that holds it, it writes.
        assert!(products(&list, 1, &Header::default()).is_ok());
    }

    /// The header names no application: a default header writes empty fields, and every field is
    /// written as the caller gives it.
    #[test]
    fn the_header_is_the_callers() {
        let bx = solidcore_ops::make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap();
        let text = solidcore_bodies(&[("Block", &bx)], &Header::default()).unwrap();
        assert!(text.contains("FILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\n"), "{text}");
        assert!(!text.contains("SolidCraft"), "{text}");
        let header = Header {
            part_number: String::new(),
            revision: String::new(),
            file_name: "f.step".into(),
            time_stamp: "2026-11-12T00:00:00".into(),
            author: "a".into(),
            organization: "o".into(),
            description: "d".into(),
            preprocessor_version: "p".into(),
            originating_system: "s".into(),
            edition: Ap242Edition::First,
            length_unit: LengthUnit::Millimetre,
        };
        let text = solidcore_bodies(&[("Block", &bx)], &header).unwrap();
        assert!(text.contains("FILE_DESCRIPTION(('d'),'2;1');\nFILE_NAME('f.step','2026-11-12T00:00:00',('a'),('o'),'p','s','');\n"), "{text}");
    }

    /// A box's record, and a body of it named `name`.
    fn box_record() -> Brep {
        solidcore_ops::make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap().to_record().unwrap().0
    }
    fn body<'a>(name: &str, record: &'a Brep) -> ExportBody<'a> {
        ExportBody { name: name.into(), record, color: None, faces: Vec::new(), layer: String::new(), material: None }
    }

    /// Each layer is one `PRESENTATION_LAYER_ASSIGNMENT` naming the solids of every body on it, in
    /// any product; a body with no layer is on none, and a blank name is no layer.
    #[test]
    fn bodies_on_a_layer_are_assigned_to_it() {
        let record = box_record();
        let on = |name: &str, layer: &str| ExportBody { layer: layer.into(), ..body(name, &record) };
        let list = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Root".into(),
                bodies: vec![on("A", "Panels"), on("B", "Frame/Rails"), on("C", ""), on("D", "  ")],
                children: vec![(1, IDENTITY, String::new())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Child".into(),
                bodies: vec![on("E", "Panels")],
                children: vec![],
            },
        ];
        let text = products(&list, 0, &Header::default()).unwrap();
        let ex = p21::parse(&text).unwrap();
        let solid = |name: &str| {
            ex.entities
                .iter()
                .find(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP" && e.params().first().and_then(p21::Param::as_str) == Some(name))
                .map(|(id, _)| *id)
                .unwrap()
        };
        let mut layers: Vec<(String, Vec<u64>)> = ex
            .entities
            .values()
            .filter(|e| e.name() == "PRESENTATION_LAYER_ASSIGNMENT")
            .map(|e| {
                let name = e.params().first().and_then(p21::Param::as_str).unwrap().to_string();
                let items = e.params().get(2).and_then(p21::Param::as_list).unwrap().iter().filter_map(p21::Param::as_ref_id).collect();
                (name, items)
            })
            .collect();
        layers.sort();
        assert_eq!(layers, vec![("Frame/Rails".to_string(), vec![solid("B")]), ("Panels".to_string(), vec![solid("A"), solid("E")])]);
    }

    #[test]
    fn exported_face_names_follow_record_faces_and_keep_body_names() {
        let mut record = box_record();
        let solidcore_record::brep::Shell::Faces { faces, .. } = &mut record.shells[0] else { panic!("box shell") };
        faces.reverse();
        let list = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Root".into(),
                bodies: vec![body("Air", &record), body("Steel", &record)],
                children: vec![(1, IDENTITY, String::new())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Insert".into(),
                bodies: vec![body("Magnet", &record)],
                children: vec![],
            },
        ];
        let header = Header::default();
        let original = products_with_face_ids(&list, 0, &header).unwrap();
        let written = products_with_face_names(&list, 0, &header, |product, body, face| match (product, body, face) {
            (0, 0, 2 | 4) => "outer".into(),
            (1, 0, 1) => "probe's face".into(),
            _ => String::new(),
        })
        .unwrap();
        let ids = &original.face_ids;
        let mut expected = original.text;
        for (id, encoded) in [(ids[0][0][2], "outer"), (ids[0][0][4], "outer"), (ids[1][0][1], "probe''s face")] {
            let prefix = format!("#{id}=ADVANCED_FACE(''");
            assert!(expected.contains(&prefix));
            expected = expected.replace(&prefix, &format!("#{id}=ADVANCED_FACE('{encoded}'"));
        }
        assert_eq!(written.face_ids, *ids);
        assert_eq!(written.text, expected);
    }

    #[test]
    fn face_ids_keep_product_body_and_record_order() {
        let mut record = box_record();
        let solidcore_record::brep::Shell::Faces { faces, .. } = &mut record.shells[0] else { panic!("box shell") };
        faces.reverse();
        let order: Vec<_> = faces.iter().map(|face| face.face as usize).collect();
        let list = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Unused".into(),
                bodies: vec![body("Unused", &record)],
                children: vec![],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Root".into(),
                bodies: vec![body("First", &record), body("Second", &record)],
                children: vec![(2, IDENTITY, String::new())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Child".into(),
                bodies: vec![body("Third", &record)],
                children: vec![],
            },
        ];
        let written = products_with_face_ids(&list, 1, &Header::default()).unwrap();
        assert_eq!(written.text, products(&list, 1, &Header::default()).unwrap());
        assert_eq!(written.face_ids.iter().map(Vec::len).collect::<Vec<_>>(), vec![0, 2, 1]);
        let ex = p21::parse(&written.text).unwrap();
        let mut unique = std::collections::BTreeSet::new();
        for ids in written.face_ids.iter().flatten() {
            assert_eq!(ids.len(), 6);
            for &id in ids {
                assert!(unique.insert(id), "each body owns its written face");
                assert_eq!(ex.get(id).unwrap().name(), "ADVANCED_FACE");
            }
            // Faces are written in shell traversal order, not record order.
            let traversal: Vec<_> = order.iter().map(|&index| ids[index]).collect();
            assert!(traversal.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }

    #[test]
    fn edge_ids_name_the_edge_curve_of_each_record_edge() {
        let record = box_record();
        let list = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Unused".into(),
                bodies: vec![body("Unused", &record)],
                children: vec![],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Root".into(),
                bodies: vec![body("First", &record), body("Second", &record)],
                children: vec![],
            },
        ];
        let written = products_with_face_ids(&list, 1, &Header::default()).unwrap();
        assert_eq!(written.edge_ids.iter().map(Vec::len).collect::<Vec<_>>(), vec![0, 2]);
        let ex = p21::parse(&written.text).unwrap();
        let param = |id: u64, at: usize| ex.get(id).and_then(|e| e.params().get(at));
        let point = |vertex: u64| -> [f64; 3] {
            let xyz = param(param(vertex, 1).unwrap().as_ref_id().unwrap(), 1).unwrap().as_list().unwrap();
            [0, 1, 2].map(|i| xyz[i].as_f64().unwrap())
        };
        let mut unique = std::collections::BTreeSet::new();
        for ids in written.edge_ids.iter().flatten() {
            assert_eq!(ids.len(), record.edges.len());
            for (edge, &id) in record.edges.iter().zip(ids) {
                assert!(unique.insert(id), "each body owns its written edge");
                assert_eq!(ex.get(id).unwrap().name(), "EDGE_CURVE");
                // The EDGE_CURVE runs from the record edge's start vertex to its end vertex.
                for (at, v) in [(1, edge.vertices[0]), (2, edge.vertices[1])] {
                    let written = point(param(id, at).unwrap().as_ref_id().unwrap());
                    let own = record.vertices[v as usize].point;
                    assert!((0..3).all(|i| (written[i] - own[i]).abs() < 1e-12), "edge end {written:?} is the record's {own:?}");
                }
            }
        }
    }

    #[test]
    fn vertex_ids_name_the_vertex_point_of_each_record_vertex() {
        let record = box_record();
        let list = [ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Root".into(),
            bodies: vec![body("First", &record), body("Second", &record)],
            children: vec![],
        }];
        let written = products_with_face_ids(&list, 0, &Header::default()).unwrap();
        assert_eq!(written.vertex_ids.iter().map(Vec::len).collect::<Vec<_>>(), vec![2]);
        let ex = p21::parse(&written.text).unwrap();
        let param = |id: u64, at: usize| ex.get(id).and_then(|e| e.params().get(at));
        let mut unique = std::collections::BTreeSet::new();
        for (ids, edges) in written.vertex_ids.iter().flatten().zip(written.edge_ids.iter().flatten()) {
            assert_eq!(ids.len(), record.vertices.len());
            for (vertex, &id) in record.vertices.iter().zip(ids) {
                assert!(unique.insert(id), "each body owns its written vertex");
                assert_eq!(ex.get(id).unwrap().name(), "VERTEX_POINT");
                let xyz = param(param(id, 1).unwrap().as_ref_id().unwrap(), 1).unwrap().as_list().unwrap();
                assert!((0..3).all(|i| (xyz[i].as_f64().unwrap() - vertex.point[i]).abs() < 1e-12));
            }
            // The same VERTEX_POINTs the body's EDGE_CURVEs end at.
            for (edge, &curve) in record.edges.iter().zip(edges) {
                for (at, v) in [(1, edge.vertices[0]), (2, edge.vertices[1])] {
                    assert_eq!(param(curve, at).unwrap().as_ref_id(), Some(ids[v as usize]));
                }
            }
        }
    }

    /// Each solid representation's context and the names of the solids it lists, in file order.
    fn solids_by_context(text: &str) -> Vec<(Option<f64>, Vec<String>)> {
        let ex = p21::parse(text).unwrap();
        let mut reps: Vec<_> = ex.entities.iter().filter(|(_, e)| e.name() == "ADVANCED_BREP_SHAPE_REPRESENTATION").collect();
        reps.sort_by_key(|(id, _)| **id);
        reps.into_iter()
            .map(|(_, e)| {
                let p = e.params();
                let names = p[1]
                    .as_list()
                    .unwrap()
                    .iter()
                    .filter_map(|i| ex.get(i.as_ref_id()?))
                    .filter(|s| s.name() == "MANIFOLD_SOLID_BREP")
                    .map(|s| s.params()[0].as_str().unwrap().to_string())
                    .collect();
                (crate::units::context(&ex, p[2].as_ref_id().unwrap()).uncertainty, names)
            })
            .collect()
    }

    /// Each body is written in a context that states its own accuracy, not the loosest of the
    /// bodies beside it: a box beside a box with an edge 0.3 mm off its faces was written as good
    /// to 0.3 mm, and a reader took both as only that good (an Insert Design of the two read the
    /// first back at 0.3 mm). The loose box is good to a hundredth of its loose edge's tolerance
    /// (#42543). The file's context still states the loosest, runs of bodies as
    /// accurate share a context, and a file whose bodies are all as accurate has the one context
    /// it had.
    #[test]
    fn each_body_is_written_in_a_context_of_its_own_accuracy() {
        let tight = box_record();
        let own = accuracy(&tight);
        let mut loose = box_record();
        loose.edges[0].tolerance = 0.3;
        let text =
            bodies(vec![body("Tight", &tight), body("Loose", &loose), body("Twin", &tight), body("Third", &tight)], &Header::default()).unwrap();
        // Runs of bodies, each in the context of its accuracy, written last run first (the order
        // SolidCraft's reader meets them in is the reverse); the two tight runs share a context.
        let strings = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(
            solids_by_context(&text),
            vec![(Some(own), strings(&["Twin", "Third"])), (Some(0.3 / 100.0), strings(&["Loose"])), (Some(own), strings(&["Tight"]))],
            "{text}"
        );
        assert_eq!(text.matches("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(").count(), 2, "{text}");
        let ex = p21::parse(&text).unwrap();
        let shape = ex.entities.values().find(|e| e.name() == "SHAPE_REPRESENTATION").unwrap();
        assert_eq!(crate::units::context(&ex, shape.params()[2].as_ref_id().unwrap()).uncertainty, Some(0.3 / 100.0));
        // All as accurate: one context, as before.
        let text = bodies(vec![body("Tight", &tight), body("Twin", &tight)], &Header::default()).unwrap();
        assert_eq!(solids_by_context(&text), vec![(Some(own), strings(&["Tight", "Twin"]))]);
        assert_eq!(text.matches("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(").count(), 1, "{text}");
    }

    /// A vertex off its edges' ends is covered on reading only up to the stated accuracy, and the
    /// check takes a gap of up to a quarter of the vertex's tolerance (#22579): a corner 0.01 mm
    /// off its edges states a little over 0.04 mm, not a hundredth of its tolerance, and never
    /// more than that tolerance.
    #[test]
    fn a_vertex_off_its_edges_ends_states_four_times_its_gap() {
        let mut record = box_record();
        record.vertices[0].point[2] -= 0.01;
        record.vertices[0].tolerance = 0.5;
        let stated = accuracy(&record);
        assert!((0.04..0.042).contains(&stated), "{stated}");
        record.vertices[0].tolerance = 0.0401;
        assert_eq!(accuracy(&record), 0.0401);
    }

    /// A square ring round Z, `open` short of closing; its section a square of half diagonal
    /// `half`, `slit` short of closing; weighted where `weight` is not 1 all over.
    fn nearly_closed_ring(open: f64, slit: f64, half: f64, rational: bool) -> solidcore_record::brep::Surface {
        use solidcore_record::brep::Surface;
        let round = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]];
        let point = |i: usize, k: usize| {
            let ([x, y], [out, up]) = (round[i], round[k]);
            let r = 10.0 + half * out;
            [r * x, r * y + if i == 4 { open } else { 0.0 }, half * up + if k == 4 { slit } else { 0.0 }]
        };
        let knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0];
        let (u_knots, v_knots) = (knots.clone(), knots);
        if rational {
            let homogeneous = (0..5)
                .map(|i| {
                    (0..5)
                        .map(|k| {
                            let [x, y, z] = point(i, k);
                            [2.0 * x, 2.0 * y, 2.0 * z, 2.0]
                        })
                        .collect()
                })
                .collect();
            Surface::RationalSpline { u_knots, v_knots, homogeneous }
        } else {
            Surface::Spline { u_knots, v_knots, points: (0..5).map(|i| (0..5).map(|k| point(i, k)).collect()).collect() }
        }
    }

    /// A spline surface that nearly meets itself is closed on reading only within the stated
    /// accuracy: a body that is loose enough states that gap and a little over it, along either
    /// parameter and along both. One whose ends lie farther apart than the body is loose is left
    /// open, as before. A narrow one, which a coarse accuracy leaves open, does not coarsen it.
    #[test]
    fn a_nearly_closed_surface_states_its_gap() {
        let cases = [
            // The ends along u and v apart, half the section, the loosest edge, what is stated.
            (2e-3, 5.0, 2.0, 0.03, 2.02e-3),
            (5.0, 2e-3, 2.0, 0.03, 2.02e-3),
            (2e-3, 1e-3, 2.0, 0.03, 2.02e-3),
            (2e-3, 2e-3, 2.0, 0.03, 2.02e-3),
            (2e-3, 0.0, 2.0, 0.03, 2.02e-3),
            (0.0, 0.0, 2.0, 0.03, 3e-4),
            (0.2, 5.0, 2.0, 0.03, 3e-4),
            (3e-3, 5e-4, 0.5, 0.25, 3.03e-3),
            // A band too narrow to close along v, whose ends there lie farther apart.
            (2e-3, 0.02, 0.05, 0.03, 2.02e-3),
            // One that closes along v only at a finer number than it takes along u.
            (0.02, 1e-3, 0.075, 0.03, 0.0202),
            // The gap and its margin just past the loosest edge.
            (0.0299, 5.0, 2.0, 0.03, 0.03),
        ];
        for ((open, slit, half, loosest, want), rational) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
            let what = format!("{open} {slit} {half}, rational {rational}");
            let mut record = box_record();
            record.edges[0].tolerance = loosest;
            assert!((accuracy(&record) - loosest / 100.0).abs() < 1e-12, "{what}");
            let surface = nearly_closed_ring(open, slit, half, rational);
            // Without loops, so that no vertex lies off it.
            let mut face = record.faces[0].clone();
            (face.surface, face.loops) = (surface.clone(), Vec::new());
            record.faces.push(face);
            let stated = accuracy(&record);
            assert!((stated - want).abs() < 1e-9, "{what}: {stated}");
            assert_eq!(crate::topology::closed_within(&surface, stated).is_some(), want > loosest / 100.0, "{what}");
        }
    }

    /// A face kept as a spline under another definition is written as that spline, so its gap
    /// counts (#42543).
    #[test]
    fn a_nearly_closed_form_of_a_face_states_its_gap() {
        use solidcore_record::brep::{Frame, Surface};
        let mut record = box_record();
        record.edges[0].tolerance = 0.03;
        let mut face = record.faces[0].clone();
        face.loops = Vec::new();
        face.surface = Surface::Torus {
            frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] },
            major_radius: 5.0,
            minor_radius: 5.0,
            tube_start: 0.0,
        };
        face.nurbs = Some(nearly_closed_ring(2e-3, 5.0, 2.0, false).into());
        assert!(topology::as_form(&face, record.tolerance));
        record.faces.push(face);
        let stated = accuracy(&record);
        assert!((stated - 2.02e-3).abs() < 1e-9, "{stated}");
    }

    /// An edge with one vertex is read as closed only where its curve's ends meet within the stated
    /// accuracy.
    #[test]
    fn a_closed_edge_states_the_gap_between_its_ends() {
        use solidcore_record::brep::Curve;
        for (gap, want) in [(2e-3, 2.04e-3), (0.0299, 0.03), (0.2, 3e-4)] {
            let mut record = box_record();
            record.edges[0].tolerance = 0.03;
            let mut edge = record.edges[0].clone();
            edge.vertices = [0, 0];
            edge.curve = Curve::Polyline { points: vec![[0.0; 3], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0], [gap, 0.0, 0.0]] };
            edge.interval = [0.0, 3.0];
            edge.nurbs = None;
            record.edges.push(edge);
            let stated = accuracy(&record);
            assert!((stated - want).abs() < 1e-9, "{gap}: {stated}");
        }
    }

    /// A lone vertex loop's vertex off its face asks for four times its gap too.
    #[test]
    fn a_vertex_loop_off_its_face_states_four_times_its_gap() {
        use solidcore_record::brep::{Loop, Surface};
        let mut record = box_record();
        let at = record.vertices.len() as u32;
        let mut lone = record.vertices[0].clone();
        lone.point = [0.5, 1.0, -0.001];
        lone.tolerance = 0.1;
        record.vertices.push(lone);
        let bottom = record
            .faces
            .iter_mut()
            .find(|f| matches!(&f.surface, Surface::Plane { origin, u_axis, v_axis } if origin[2] == 0.0 && u_axis[2] == 0.0 && v_axis[2] == 0.0))
            .unwrap();
        bottom.loops.push(Loop::Vertex { vertex: at });
        let stated = accuracy(&record);
        assert!((0.004..0.0042).contains(&stated), "{stated}");
    }

    /// The seam of a ball with a hole across it is left out of the file, so its vertex at the pole and
    /// that on the hole's rim ask for four times their own gaps, whatever the seam's gap would cover.
    #[test]
    fn a_drilled_balls_seam_states_four_times_the_gaps_at_its_ends() {
        use solidcore_record::brep::{Curve, Curve2, Edge, Face, Frame, Loop, OrientedEdge, Surface};
        let off = 3e-4;
        let mut record = box_record();
        record.tolerance = 1e-3;
        // The seam in the plane y = 0, from the pole to a rim at x = 8, z = 6, off the sphere.
        let pole = record.vertices.len() as u32;
        for point in [[0.0, 0.0, 10.0 + off], [8.0, 0.0, 6.0]] {
            let mut vertex = record.vertices[0].clone();
            (vertex.point, vertex.tolerance) = (point, 0.01);
            record.vertices.push(vertex);
        }
        let seam = record.edges.len() as u32;
        // atan(8 / 6)
        let angle = 0.927_295_218_001_612_2;
        let meridian = Frame { origin: [0.0; 3], x_axis: [0.0, 0.0, 1.0], y_axis: [1.0, 0.0, 0.0] };
        record.edges.push(Edge {
            curve: Curve::Circle { frame: meridian, radius: 10.0 + off },
            nurbs: None,
            interval: [0.0, angle],
            vertices: [pole, pole + 1],
            tolerance: 2e-3,
            uses: Vec::new(),
        });
        // The rim, a circle about x from there and back.
        let about = Frame { origin: [8.0, 0.0, 0.0], x_axis: [0.0, 0.0, 1.0], y_axis: [0.0, 1.0, 0.0] };
        record.edges.push(Edge {
            curve: Curve::Circle { frame: about, radius: 6.0 },
            nurbs: None,
            interval: [0.0, std::f64::consts::TAU],
            vertices: [pole + 1, pole + 1],
            tolerance: 1e-3,
            uses: Vec::new(),
        });
        let north = std::f64::consts::FRAC_PI_2;
        // Only its ends count here.
        let at_rim = vec![[0.0, north - angle]; 2];
        let rim = OrientedEdge {
            edge: seam + 1,
            forward: true,
            pcurve: Curve2::Spline { knots: vec![0.0, 0.0, std::f64::consts::TAU, std::f64::consts::TAU], points: at_rim }.into(),
        };
        let used = |forward| OrientedEdge {
            edge: seam,
            forward,
            pcurve: Curve2::Spline { knots: vec![0.0, 0.0, angle, angle], points: vec![[0.0, north], [0.0, north - angle]] }.into(),
        };
        record.faces.push(Face {
            surface: Surface::Sphere { frame: Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 10.0 },
            nurbs: None,
            domain: [[0.0, std::f64::consts::TAU], [-north, north]],
            loops: vec![Loop::Edges { edges: vec![used(true), rim, used(false)] }],
        });
        let stated = accuracy(&record);
        assert!((4.0 * off..4.2 * off).contains(&stated), "{stated}");
        // On the pole and on the sphere they ask for nothing.
        record.vertices[pole as usize].point[2] = 10.0;
        assert_eq!(accuracy(&record), 1e-3);
        let out = 1.0 + off / 10.0;
        record.vertices[pole as usize + 1].point = [8.0 * out, 0.0, 6.0 * out];
        let stated = accuracy(&record);
        assert!((4.0 * off..4.2 * off).contains(&stated), "the rim's vertex: {stated}");
    }

    /// `levels` products in a chain, each placing the next twice (a shared child), the last
    /// holding a box.
    fn shared_chain(record: &Brep, levels: usize) -> Vec<ExportProduct<'_>> {
        (0..levels)
            .map(|i| {
                let last = i + 1 == levels;
                ExportProduct {
                    part_number: String::new(),
                    revision: String::new(),
                    name: format!("P{i}"),
                    bodies: if last { vec![body("B", record)] } else { vec![] },
                    children: if last { vec![] } else { vec![(i + 1, IDENTITY, String::new()), (i + 1, IDENTITY, String::new())] },
                }
            })
            .collect()
    }

    /// A tree that shares its children is checked once per product: the walk enters a product at
    /// most once per product and child reference, not once per path. 20 levels, each placing the
    /// next twice, have 2^19 paths (the old walk entered 2^20 - 1 times, and took hours from 40
    /// levels); 65 levels (2^64 paths) are allowed and 66 refused as too deep, as before.
    #[test]
    fn a_shared_tree_is_checked_in_linear_time() {
        let record = box_record();
        for levels in [20, 65, 66] {
            let tree = shared_chain(&record, levels);
            let references: usize = tree.iter().map(|p| p.children.len()).sum();
            let (bad, visits) = walk_tree(&tree, 0);
            assert_eq!(bad, levels > 65, "{levels}");
            assert!(visits <= tree.len() + references, "{levels} levels: {visits} visits");
        }
        // The writer itself: 65 products, 128 occurrences.
        let text = products(&shared_chain(&record, 65), 0, &Header::default()).unwrap();
        assert_eq!(text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 128);
        assert_eq!(products(&shared_chain(&record, 66), 0, &Header::default()), Err(ExportError::Recursive));
    }

    /// A product reached first near the root and again deeper counts its levels from the deeper
    /// place: a 30-level chain under the root, reached again through 34 more levels, makes 65
    /// levels (allowed); through 35, 66 (refused). A cycle is refused.
    #[test]
    fn a_shared_product_counts_its_levels_where_it_is_deepest() {
        let record = box_record();
        let tree = |m: usize| -> Vec<ExportProduct<'_>> {
            let mut list = vec![ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Root".into(),
                bodies: vec![],
                children: vec![(1, IDENTITY, String::new()), (31, IDENTITY, String::new())],
            }];
            for i in 1..=30 {
                let children = if i == 30 { vec![] } else { vec![(i + 1, IDENTITY, String::new())] };
                list.push(ExportProduct {
                    part_number: String::new(),
                    revision: String::new(),
                    name: format!("X{i}"),
                    bodies: if i == 30 { vec![body("B", &record)] } else { vec![] },
                    children,
                });
            }
            for j in 0..m {
                let next = if j + 1 == m { 1 } else { 32 + j };
                list.push(ExportProduct {
                    part_number: String::new(),
                    revision: String::new(),
                    name: format!("Y{j}"),
                    bodies: vec![],
                    children: vec![(next, IDENTITY, String::new())],
                });
            }
            list
        };
        assert!(!recursive(&tree(34), 0));
        assert!(recursive(&tree(35), 0));
        let mut cycle = tree(3);
        if let Some(last) = cycle.get_mut(30) {
            last.children.push((31, IDENTITY, String::new()));
        }
        assert!(recursive(&cycle, 0));
    }

    /// A body whose record has no face writes no shape, so it is nothing to export.
    #[test]
    fn a_body_with_no_face_is_nothing_to_export() {
        let full = box_record();
        let empty = Brep { regions: vec![], shells: vec![], faces: vec![], edges: vec![], vertices: vec![], ..full.clone() };
        let header = Header::default();
        let err = bodies(vec![body("Empty", &empty)], &header).unwrap_err();
        assert_eq!(err, ExportError::Nothing);
        assert_eq!(err.to_string(), "nothing to export");
        assert!(bodies(vec![body("Empty", &empty), body("Box", &full)], &header).is_ok());
    }

    /// One curve of each kind a sketch has, off the main planes: a 30 mm line, a quarter circle of
    /// radius 10, a whole circle and a whole ellipse, a quarter of an ellipse, a spline of five
    /// control points and a weighted arc.
    fn sketch_curves(name: &str) -> CurveSet {
        use solidcore_record::brep::{Curve, Frame};
        use solidcore_record::curve_set::SetCurve;
        let frame = Frame { origin: [5.0, 6.0, 7.0], x_axis: [0.6, 0.0, 0.8], y_axis: [0.0, 1.0, 0.0] };
        let quarter = [0.0, std::f64::consts::FRAC_PI_2];
        let turn = [0.0, std::f64::consts::TAU];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let points = vec![[0.0, 0.0, 0.0], [10.0, 5.0, 2.0], [20.0, -5.0, 4.0], [30.0, 5.0, 6.0], [40.0, 0.0, 8.0]];
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let homogeneous = vec![[4.0, 0.0, 1.0, 1.0], [4.0 * half, 4.0 * half, half, half], [0.0, 4.0, 1.0, 1.0]];
        let curves = [
            (Curve::Line { start: [1.0, 2.0, 3.0], end: [11.0, 22.0, 23.0] }, [0.0, 1.0]),
            (Curve::Circle { frame: frame.clone(), radius: 10.0 }, quarter),
            (Curve::Circle { frame: frame.clone(), radius: 4.0 }, turn),
            (Curve::Ellipse { frame: frame.clone(), radii: [6.0, 3.0] }, turn),
            (Curve::Ellipse { frame, radii: [6.0, 3.0] }, quarter),
            (Curve::Spline { knots, points }, [0.0, 1.0]),
            (Curve::RationalSpline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], homogeneous }, [0.0, 1.0]),
        ];
        let named = curves.into_iter().enumerate().map(|(i, (curve, interval))| SetCurve { name: format!("c{i}"), curve, interval });
        CurveSet { name: name.into(), curves: named.collect() }
    }

    /// #40200: a sketch's curves without a body are one named set of named curves, each the entity
    /// it is, whose ends and control points read back as they were given; the set is in a
    /// representation linked to the part's own. A set without curves is nothing to export.
    #[test]
    fn curves_without_a_body_are_a_named_curve_set() {
        use crate::geom::{Curve, Trim};
        let set = sketch_curves("Rim line");
        let header = Header { file_name: "rim.step".into(), ..Default::default() };
        let written = |sets: Vec<CurveSet>| bodies_with_curves(Vec::new(), sets, &header, |_, _| String::new(), |_, _| false);
        let text = written(vec![set.clone()]).unwrap().text;
        let ex = p21::parse(&text).unwrap();
        let named = |name: &str| ex.entities.iter().filter(|(_, e)| e.name() == name).map(|(id, _)| *id).collect::<Vec<u64>>();
        let sets = named("GEOMETRIC_CURVE_SET");
        let [id] = sets[..] else { panic!("{text}") };
        let params = ex.get(id).unwrap().params();
        assert_eq!(params[0].as_str(), Some("Rim line"));
        let members: Vec<u64> = params[1].as_list().unwrap().iter().map(|p| p.as_ref_id().unwrap()).collect();
        assert_eq!(members.len(), set.curves.len());
        let [rep] = named("GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION")[..] else { panic!("{text}") };
        assert!(ex.get(rep).unwrap().params()[1].as_list().unwrap().iter().any(|p| p.as_ref_id() == Some(id)));
        let [own] = named("SHAPE_REPRESENTATION")[..] else { panic!("{text}") };
        let linked = |e: &p21::Entity| e.params().get(2..4).is_some_and(|r| r[0].as_ref_id() == Some(own) && r[1].as_ref_id() == Some(rep));
        assert!(named("SHAPE_REPRESENTATION_RELATIONSHIP").iter().any(|id| linked(ex.get(*id).unwrap())));

        let mut reader = crate::read::Reader::new(&ex, crate::read::Units::default());
        let read: Vec<_> = members.iter().map(|id| reader.curve(*id).unwrap()).collect();
        for (i, (id, curve)) in members.iter().zip(&set.curves).enumerate() {
            // The weighted arc is a complex entity, with its name in a part of its own.
            let name = format!("c{i}");
            let named = match ex.get(*id).unwrap().params() {
                [first, ..] => first.as_str() == Some(&name),
                [] => text.contains(&format!("REPRESENTATION_ITEM('{name}')")),
            };
            assert!(named, "{name}: {text}");
            let bounded = curves::bounded(&curve.curve, curve.interval, MIN_UNCERTAINTY).unwrap();
            assert_eq!(*read[i], bounded.step(), "c{i}");
        }
        // The line runs its 30 mm from end to end, and the arc a quarter turn on its circle.
        let ends = |c: &Curve| match c {
            Curve::Trimmed { trim_1, trim_2, .. } => match (&trim_1[..], &trim_2[..]) {
                ([Trim::Point(a), Trim::Parameter(s)], [Trim::Point(b), Trim::Parameter(t)]) => (*a, *b, t - s),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        let (a, b, length) = ends(&read[0]);
        assert_eq!((a, b), ([1.0, 2.0, 3.0], [11.0, 22.0, 23.0]));
        assert!((length - 30.0).abs() < 1e-12);
        let (_, _, sweep) = ends(&read[1]);
        assert!((sweep * 10.0 - 15.707_963_267_948_966).abs() < 1e-12);
        assert!(matches!(&*read[2], Curve::Circle { .. }) && matches!(&*read[3], Curve::Ellipse { .. }));
        assert!(matches!(&*read[5], Curve::BSpline(s) if s.points.len() == 5) && matches!(&*read[6], Curve::BSpline(s) if s.weights.is_some()));

        let empty = CurveSet { name: "Points only".into(), curves: Vec::new() };
        assert_eq!(written(vec![empty]).unwrap_err(), ExportError::Nothing);
        let mut broken = set;
        broken.curves[0].interval = [0.0, 0.0];
        let refused = written(vec![broken]).unwrap_err().to_string();
        assert!(refused.contains("Rim line") && refused.contains("c0"), "{refused}");
    }

    /// A spline over an interval that leaves out a span of 1e-13 at one end is without that span's
    /// 10 mm, and one that misses an end by rounding is the whole spline.
    #[test]
    fn a_spline_ends_at_its_interval_beside_a_narrow_span() {
        use solidcore_record::brep::Curve;
        let points = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]];
        let corner = |t: f64| Curve::Spline { knots: vec![0.0, 0.0, t, 1.0, 1.0], points: points.clone() };
        let ends = |curve: &Curve, interval: [f64; 2]| {
            let b = curves::bounded(curve, interval, MIN_UNCERTAINTY).unwrap();
            (b.start, b.end)
        };
        let near_end = 1.0 - 1e-13;
        assert_eq!(ends(&corner(1e-13), [1e-13, 1.0]), (points[1], points[2]));
        assert_eq!(ends(&corner(near_end), [0.0, near_end]), (points[0], points[1]));
        let whole = curves::bounded(&corner(0.5), [0.0, 1.0], MIN_UNCERTAINTY).unwrap();
        for interval in [[1e-14, 1.0], [0.0, 1.0 - 1e-14], [-1e-14, 1.0 + 1e-14]] {
            assert_eq!(curves::bounded(&corner(0.5), interval, MIN_UNCERTAINTY).unwrap(), whole, "{interval:?}");
        }
    }

    /// Curves beside a body leave the body's entities as they are, and no curves leave the file as
    /// it is without them.
    #[test]
    fn curves_beside_a_body_change_none_of_its_entities() {
        let record = box_record();
        let header = Header::default();
        let write = |sets: Vec<CurveSet>| bodies_with_curves(vec![body("Box", &record)], sets, &header, |_, _| String::new(), |_, _| false).unwrap();
        let plain = bodies(vec![body("Box", &record)], &header).unwrap();
        assert_eq!(write(Vec::new()).text, plain);
        let with = write(vec![sketch_curves("Rim line"), sketch_curves("Second")]).text;
        for kind in ["MANIFOLD_SOLID_BREP(", "ADVANCED_FACE(", "EDGE_CURVE(", "ADVANCED_BREP_SHAPE_REPRESENTATION("] {
            assert_eq!(with.matches(kind).count(), plain.matches(kind).count(), "{kind}");
        }
        assert_eq!(with.matches("=GEOMETRIC_CURVE_SET(").count(), 2);
        assert_eq!(with.matches("=GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION(").count(), 1);
    }

    /// An unnamed occurrence of a blank-named product is named after the product as written,
    /// `Part:1`, not `:1`.
    #[test]
    fn an_unnamed_occurrence_of_a_blank_product_is_named_part() {
        let record = box_record();
        let list = [
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Root".into(),
                bodies: vec![],
                children: vec![(1, IDENTITY, String::new())],
            },
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: " ".into(),
                bodies: vec![body("B", &record)],
                children: vec![],
            },
        ];
        let text = products(&list, 0, &Header::default()).unwrap();
        assert!(text.contains("PRODUCT('','Part'"), "{text}");
        assert!(text.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Part:1','Part:1'"), "{text}");
    }

    /// A colour component or opacity that is not a number from 0 to 1 is refused (it was written
    /// as `0.` or out of range), and so is a face colour for a face the record does not have (it
    /// was dropped).
    #[test]
    fn bad_colours_and_faces_are_refused() {
        let record = box_record();
        let faces = record.faces.len();
        let ok = Colour { rgb: [0.0, 0.5, 1.0], opacity: 0.25, name: String::new() };
        let with = |color: Option<Colour>, face: Vec<(usize, Colour)>| {
            bodies(
                vec![ExportBody { name: "B".into(), record: &record, color, faces: face, layer: String::new(), material: None }],
                &Header::default(),
            )
        };
        assert!(with(Some(ok.clone()), vec![(faces - 1, ok.clone())]).is_ok());
        for bad in [[f32::NAN, 0.0, 0.0], [1.5, 0.0, 0.0], [0.0, -0.1, 0.0], [0.0, 0.0, f32::INFINITY]] {
            let c = Colour { rgb: bad, ..ok.clone() };
            assert_eq!(with(Some(c.clone()), vec![]), Err(ExportError::Colour { name: "B".into() }), "{bad:?}");
            assert_eq!(with(None, vec![(0, c)]), Err(ExportError::Colour { name: "B".into() }), "face {bad:?}");
        }
        for opacity in [f32::NAN, 2.0, -1.0] {
            assert_eq!(with(Some(Colour { opacity, ..ok.clone() }), vec![]), Err(ExportError::Colour { name: "B".into() }), "{opacity}");
        }
        assert_eq!(with(None, vec![(faces, ok.clone())]), Err(ExportError::Face { name: "B".into(), face: faces, faces }));
    }

    /// A see-through look states its transparency inside a rendering style, as the CAx-IF
    /// recommended practice for colours has it (#33772): `SURFACE_STYLE_TRANSPARENT` is a
    /// rendering-properties member, and a side style that lists it directly is dropped by readers
    /// that follow the schema. The record reader reads transparency only under a rendering style,
    /// so reading it back proves where the writer put it.
    #[test]
    fn see_through_transparency_is_written_inside_a_rendering_style() {
        let record = box_record();
        let glass = Colour { rgb: [0.1, 0.2, 0.6], opacity: 0.5, name: String::new() };
        let with_colour = |colour: Colour| {
            bodies(
                vec![ExportBody { name: "B".into(), record: &record, color: Some(colour), faces: Vec::new(), layer: String::new(), material: None }],
                &Header::default(),
            )
            .unwrap()
        };
        let text = with_colour(glass.clone());
        assert_eq!(text.matches("SURFACE_STYLE_TRANSPARENT(").count(), 1, "{text}");
        assert!(text.contains("SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING.,"), "{text}");
        let ex = solidcore_record::step::p21::parse(&text).unwrap();
        let structure = solidcore_record::step::product::read(&ex).unwrap();
        let transparencies: Vec<f64> = structure.styles.iter().flat_map(|item| item.surface.iter()).filter_map(|style| style.transparency).collect();
        assert_eq!(transparencies, [0.5], "{:?}", structure.styles);
        // An opaque body writes neither a transparency nor a rendering style.
        let opaque = with_colour(Colour { opacity: 1.0, ..glass });
        assert!(!opaque.contains("SURFACE_STYLE_TRANSPARENT"), "{opaque}");
        assert!(!opaque.contains("SURFACE_STYLE_RENDERING_WITH_PROPERTIES"), "{opaque}");
    }

    /// The part is named after the file without its `.step` or `.stp`, in any case.
    #[test]
    fn the_part_name_drops_the_extension_in_any_case() {
        let record = box_record();
        for (file, part) in [
            ("a.step", "a"),
            ("PARTS.STEP", "PARTS"),
            ("b.Stp", "b"),
            ("c.step.STEP", "c"),
            ("d.step.stp", "d.step"),
            ("é.STP", "é"),
            ("step", "step"),
        ] {
            let text = bodies(vec![body("B", &record)], &Header { file_name: file.into(), ..Default::default() }).unwrap();
            assert!(text.contains(&format!("PRODUCT('',{}", string(part))), "{file}: {text}");
        }
    }

    /// Geometry with a number that is not finite is refused, not written as `0.`: a vertex
    /// (checked before anything is written) and a plane's origin (counted by the writer).
    #[test]
    fn geometry_that_is_not_finite_is_refused() {
        let good = box_record();
        let mut vertex = good.clone();
        if let Some(v) = vertex.vertices.first_mut() {
            v.point[1] = f64::NAN;
        }
        assert_eq!(bodies(vec![body("V", &vertex)], &Header::default()), Err(ExportError::NotFinite { name: "V".into() }));
        let mut plane = good.clone();
        let face = plane.faces.iter_mut().find(|f| matches!(f.surface, solidcore_record::brep::Surface::Plane { .. })).unwrap();
        if let solidcore_record::brep::Surface::Plane { origin, .. } = &mut face.surface {
            origin[2] = f64::INFINITY;
        }
        assert_eq!(bodies(vec![body("P", &plane)], &Header::default()), Err(ExportError::NotFinite { name: "P".into() }));
        assert!(bodies(vec![body("B", &good)], &Header::default()).is_ok());
        // The writer counts every one, in lists and typed values too.
        let mut w = Writer::new();
        w.add("A", &[Param::Real(1.0), Param::Real(f64::NAN), Param::List(vec![Param::Real(f64::NEG_INFINITY)])]);
        w.add_complex(&[("B", vec![Param::Typed("T".into(), vec![Param::Real(f64::INFINITY)])])]);
        assert_eq!(w.non_finite(), 3);
    }

    /// The round of a cylinder's rim (R 10, round 2.5), as the application's kernel builds it, is
    /// a round of an exact class (a revolution, a torus in all but its label) in the record, whose net a reader measures a little
    /// off (volume, bounding box). STEP gets the torus (major radius 7.5, minor 2.5) the net
    /// proves as, and the record is unchanged.
    #[test]
    fn a_cylinder_rims_round_is_written_as_its_torus() {
        use solidcore_ops::blend::{Blend, Corners, blend};
        use solidcore_record::brep::Surface;
        use solidcore_record::brep::blend::{BlendDefinition, ExactNetKindRecord};
        solidcore_ops::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
        let mut found = None;
        for edge in 0..3 {
            let puck = solidcore_ops::make_cylinder([0.0; 3], 10.0, 8.0).unwrap();
            if blend(&puck, Blend::Round, &[edge], &[2.5], &[], Corners::Filled).is_ok() {
                found = Some(puck);
                break;
            }
        }
        let puck = found.unwrap();
        let (record, _) = puck.to_record().unwrap();
        let exact_torus = |f: &solidcore_record::brep::Face| match &f.surface {
            Surface::Blend { definition } => {
                matches!(&**definition, BlendDefinition::ExactRound(e) if e.radius == 2.5 && matches!(e.net_kind, ExactNetKindRecord::Torus | ExactNetKindRecord::Revolution))
            }
            _ => false,
        };
        let shown = || record.faces.iter().map(|f| format!("{:.80?}", f.surface)).collect::<Vec<_>>();
        assert_eq!(record.faces.iter().filter(|f| exact_torus(f)).count(), 1, "{:?}", shown());
        let text = solidcore_bodies(&[("Puck", &puck)], &Header::default()).unwrap();
        assert_eq!(text.matches("TOROIDAL_SURFACE(").count(), 1, "{text}");
        assert_eq!(text.matches("B_SPLINE_SURFACE").count(), 0, "{text}");
        let torus = text.split("TOROIDAL_SURFACE(").nth(1).and_then(|t| t.split(");").next()).unwrap_or_default();
        let radii: Vec<f64> = torus.split(',').skip(2).filter_map(|v| v.trim().parse().ok()).collect();
        assert!(matches!(radii.as_slice(), [major, minor] if (major - 7.5).abs() < 1e-9 && (minor - 2.5).abs() < 1e-9), "{torus}");
        assert_eq!(text.matches("CYLINDRICAL_SURFACE(").count(), 1, "{text}");
    }

    /// A circle touching its revolution axis makes a horn torus: its NURBS must keep its pole,
    /// even when the kernel proves the torus support. Only ring tori are promoted on export.
    #[test]
    fn a_horn_torus_keeps_its_spline_face() {
        use solidcore_ops::sweep::{Curve, revolve};
        use std::f64::consts::{FRAC_PI_2, TAU};

        solidcore_ops::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
        let profile = [Curve::Arc { center: [5.0, 0.0, 0.0], axis: [0.0, -1.0, 0.0], reference: [1.0, 0.0, 0.0], radius: 5.0, start: 0.0, end: TAU }];
        let horn = revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], FRAC_PI_2, true).unwrap();
        let text = solidcore_bodies(&[("Horn", &horn)], &Header::default()).unwrap();
        assert!(!text.contains("TOROIDAL_SURFACE") && !text.contains("SURFACE_OF_REVOLUTION"), "{text}");
        assert_eq!(text.matches("(BOUNDED_SURFACE()B_SPLINE_SURFACE(").count(), 1, "{text}");
        assert_eq!(text.matches("ADVANCED_FACE(").count(), 3, "{text}");
    }

    /// A rounded rim whose round is bent off its torus by one control point is no quadric: its
    /// form proves as no kind, and the face stays the B-spline surface it is.
    #[test]
    fn a_free_form_round_stays_a_b_spline_surface() {
        use solidcore_ops::blend::{Blend, Corners, blend};
        use solidcore_record::brep::Surface;
        solidcore_ops::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
        let mut found = None;
        for edge in 0..3 {
            let puck = solidcore_ops::make_cylinder([0.0; 3], 10.0, 8.0).unwrap();
            if blend(&puck, Blend::Round, &[edge], &[2.5], &[], Corners::Filled).is_ok() {
                found = Some(puck);
                break;
            }
        }
        let (mut record, _) = found.unwrap().to_record().unwrap();
        let mut bent = 0;
        for face in &mut record.faces {
            if !matches!(face.surface, Surface::Blend { .. }) {
                continue;
            }
            let Some(Surface::RationalSpline { u_knots, v_knots, mut homogeneous }) = face.nurbs.take().map(|n| n.into_inner()) else { continue };
            if let Some(p) = homogeneous.get_mut(2).and_then(|row| row.get_mut(1)) {
                p[0] += 0.3;
            }
            face.surface = Surface::RationalSpline { u_knots, v_knots, homogeneous };
            bent += 1;
        }
        let shown = record.faces.iter().map(|f| format!("{:.50?} nurbs {}", f.surface, f.nurbs.is_some())).collect::<Vec<_>>();
        assert_eq!(bent, 1, "{shown:?}");
        let text = bodies(vec![body("Bent", &record)], &Header::default()).unwrap();
        // one rational B-spline surface (a complex entity naming its several parts), no torus
        assert_eq!(text.matches("(BOUNDED_SURFACE()B_SPLINE_SURFACE(").count(), 1, "{text}");
        assert_eq!(text.matches("TOROIDAL_SURFACE(").count(), 0, "{text}");
    }

    /// A part whose bodies share a material states it on its product definition, and one whose
    /// bodies differ states each on a shape aspect of that body's solid; both read back as written
    /// ([`crate::material::read`]). A body with no material writes no material property, and a
    /// density that is not above 0 is refused.
    #[test]
    fn materials_are_written_as_the_parts_or_each_bodys() {
        use crate::material::{Stated, Target, read};
        let record = box_record();
        let steel = Material { name: "Steel".into(), density: 7.85 };
        let made = |name: &str, m: Option<&Material>| ExportBody { material: m.cloned(), ..body(name, &record) };
        let solid = |ex: &p21::Exchange, name: &str| {
            ex.entities
                .iter()
                .find(|(_, e)| e.name() == "MANIFOLD_SOLID_BREP" && e.params().first().and_then(p21::Param::as_str) == Some(name))
                .map(|(id, _)| *id)
                .unwrap()
        };

        let text = bodies(vec![made("A", Some(&steel)), made("B", Some(&steel))], &Header::default()).unwrap();
        let ex = p21::parse(&text).unwrap();
        let definition = ex.entities.iter().find(|(_, e)| e.name() == "PRODUCT_DEFINITION").map(|(id, _)| *id).unwrap();
        assert_eq!(read(&ex), vec![Stated { target: Target::Definition(definition), name: Some("Steel".into()), density: Some(7.85) }]);
        assert!(text.contains("POSITIVE_RATIO_MEASURE(7.85)"), "{text}");
        assert!(!text.contains("SHAPE_ASPECT"), "{text}");

        let brass = Material { name: "Brass".into(), density: 8.5 };
        let text = bodies(vec![made("A", Some(&steel)), made("B", Some(&brass)), made("C", None)], &Header::default()).unwrap();
        let ex = p21::parse(&text).unwrap();
        let definition = ex.entities.iter().find(|(_, e)| e.name() == "PRODUCT_DEFINITION").map(|(id, _)| *id).unwrap();
        let stated = read(&ex);
        assert_eq!(
            stated,
            vec![
                Stated {
                    target: Target::Items { definition: Some(definition), items: vec![solid(&ex, "A")] },
                    name: Some("Steel".into()),
                    density: Some(7.85)
                },
                Stated {
                    target: Target::Items { definition: Some(definition), items: vec![solid(&ex, "B")] },
                    name: Some("Brass".into()),
                    density: Some(8.5)
                },
            ]
        );
        // One unit for both densities.
        assert_eq!(text.matches("DERIVED_UNIT(").count(), 1, "{text}");

        let plain = bodies(vec![body("A", &record)], &Header::default()).unwrap();
        assert!(!plain.contains("PROPERTY_DEFINITION") && !plain.contains("MASS_UNIT"), "{plain}");

        for density in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let bad = Material { name: "Bad".into(), density };
            assert_eq!(bodies(vec![made("A", Some(&bad))], &Header::default()), Err(ExportError::Material { name: "A".into() }), "{density}");
        }
    }

    /// #35269: a closed surface body (a closed shell whose enclosed region is marked void rather
    /// than solid) writes a `SHELL_BASED_SURFACE_MODEL` over a `CLOSED_SHELL` in a
    /// `MANIFOLD_SURFACE_SHAPE_REPRESENTATION` (never a `MANIFOLD_SOLID_BREP`), and reading that
    /// STEP text back gives a closed surface body (`sheet == true`, no material region).
    #[test]
    fn a_closed_surface_body_writes_a_closed_shell_surface_model_and_reads_back_as_a_surface() {
        let mut record = box_record();
        for region in record.regions.iter_mut().skip(1) {
            region.void = true;
        }
        assert!(record.material_regions().is_empty());

        let own_header = Header { preprocessor_version: PREPROCESSOR.into(), ..Default::default() };
        let text = bodies(vec![body("ShellBox", &record)], &own_header).unwrap();
        assert!(!text.contains("MANIFOLD_SOLID_BREP("), "closed surface must not write MANIFOLD_SOLID_BREP:\n{text}");
        assert!(text.contains("SHELL_BASED_SURFACE_MODEL('ShellBox',"), "missing SHELL_BASED_SURFACE_MODEL:\n{text}");
        assert!(text.contains("CLOSED_SHELL("), "closed surface must keep its CLOSED_SHELL:\n{text}");
        assert!(text.contains("MANIFOLD_SURFACE_SHAPE_REPRESENTATION("), "missing MANIFOLD_SURFACE_SHAPE_REPRESENTATION:\n{text}");
        assert!(!text.contains("OPEN_SHELL("), "closed surface must not downgrade to OPEN_SHELL:\n{text}");

        let ex = p21::parse(&text).unwrap();
        let model = ex.entities.iter().find(|(_, e)| e.name() == "SHELL_BASED_SURFACE_MODEL").map(|(id, _)| *id).expect("SHELL_BASED_SURFACE_MODEL");
        let context = crate::units::Context::default();
        let read = crate::topology::read_solid(&ex, model, context).unwrap();
        assert!(read.sheet, "reading a SHELL_BASED_SURFACE_MODEL over a CLOSED_SHELL must produce a sheet");
        assert!(
            read.brep.material_regions().is_empty(),
            "reading a closed-shell surface model must leave no material region: {:?}",
            read.brep.regions
        );
        assert_eq!(read.brep.faces.len(), record.faces.len());

        // A body containing both a closed void shell and an open shell emits two separate
        // SHELL_BASED_SURFACE_MODEL items (never mixing CLOSED_SHELL and OPEN_SHELL in one),
        // so both read back as surfaces rather than splitting the closed shell into a solid.
        let mut mixed = record.clone();
        let open_face = match &mixed.shells[0] {
            solidcore_record::brep::Shell::Faces { faces, .. } => faces[0],
            _ => panic!("expected face shell"),
        };
        let open_shell_idx = mixed.shells.len() as u32;
        mixed.shells.push(solidcore_record::brep::Shell::Faces { faces: vec![open_face], wires: Vec::new() });
        mixed.regions[0].shells.push(open_shell_idx);
        let mixed_text = bodies(vec![body("MixedSurface", &mixed)], &own_header).unwrap();
        assert!(!mixed_text.contains("MANIFOLD_SOLID_BREP("), "{mixed_text}");
        let mixed_ex = p21::parse(&mixed_text).unwrap();
        let models: Vec<u64> = mixed_ex.entities.iter().filter(|(_, e)| e.name() == "SHELL_BASED_SURFACE_MODEL").map(|(id, _)| *id).collect();
        assert_eq!(models.len(), 2, "open and closed shells must be separate surface models:\n{mixed_text}");
        for m in models {
            for item in crate::topology::items(&mixed_ex, m) {
                let s = crate::topology::read_solid(&mixed_ex, item, context).unwrap();
                assert!(s.sheet, "item #{item} of mixed surface model must remain a sheet");
                assert!(s.brep.material_regions().is_empty(), "item #{item} must have no material region");
            }
        }
    }
}
