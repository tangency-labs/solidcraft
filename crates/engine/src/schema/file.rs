//! Contracts and result types for the commands in `cmd/file.rs`: so far `file.export` and the
//! export command of each format (`file.export_step`, `file.export_stl`, `file.export_3mf`,
//! `file.export_obj`, `file.export_urdf`, `file.export_sdf`, `file.export_mjcf`), which take what `file.export` takes for that format,
//! without `format`, and `doc.open` and the recovery commands (`doc.recovery_list`,
//! `doc.recover`, `doc.recovery_discard`), and local import-cache maintenance.

use std::borrow::Cow;
use std::path::PathBuf;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use solidcraft_doc::point_cloud::{MAX_POINTS, UNITS};
use solidcraft_io::Format;
use solidcraft_kernel::{Ap242Edition, LengthUnit};

use super::check::whole;
use super::sketch_import::{AngleDegrees, DrawingAlign};
use super::types::{Point2, StringList, not_blank_pattern, whitespace_class};

/// How closely an exported mesh follows curved faces.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MeshQualityParam {
    /// A chord tolerance of 2e-4 of each body's size.
    Standard,
    /// 5e-5 of each body's size.
    Fine,
    /// 1e-5 of each body's size.
    Finest,
}

/// How a mesh export meshes the faces that lie on a plane (#24520).
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlatFacesParam {
    /// As every curved face: points a set side apart, shaped to a smallest angle of 25 degrees.
    Shaped,
    /// From the face's boundary alone, as few triangles as it allows: a box is 12. Curved faces
    /// are meshed as `curved_faces` says, and the mesh stays closed.
    Compact,
}

/// How a mesh export meshes the faces that do not lie on a plane (#25950).
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CurvedFacesParam {
    /// Points a set side apart, refined to the chord, then shaped to a smallest angle of 25
    /// degrees.
    Shaped,
    /// Refined to the chord and the side alone, with no shaping to an angle: within the chord
    /// asked of the surface, in far fewer triangles on a narrow or long face (a 0.75 mm sheet 900 mm long,
    /// bent 60 degrees: 934 instead of 4,714). For 3D printing, where the count matters more
    /// than the triangles' shape.
    Chord,
}

/// What each 3MF object holds.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ObjectsParam {
    /// One object per body.
    Body,
    /// One object for each placed component with two or more bodies, with those bodies as its
    /// parts, so a slicer loads them as one object with parts; other bodies stay objects of their own.
    Component,
}

/// Which program writes a STEP or IGES file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExportWriter {
    /// SolidCraft's own STEP and IGES writers (the default).
    Solidcraft,
    /// cadmpeg's, from the design written into its neutral model.
    Cadmpeg,
}

/// What an OpenUSD file is for: the defaults of what it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UsdPurpose {
    /// For another CAD program: each body's exact shape beside its mesh (the default).
    #[default]
    Interchange,
    /// For a viewer (an iPhone's AR Quick Look among them), a game engine or a store: meshes only,
    /// with the pictures shown on the model, and Y up (Z up when `physics` is written).
    Distribution,
}

/// `purpose` as `file.export` reads it: `None` when left out (interchange); refused for a format
/// other than OpenUSD, and for any other word.
pub(crate) fn usd_purpose(value: Option<&Value>, format: Format) -> Result<Option<UsdPurpose>, String> {
    let purpose = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(_) if !format.takes("purpose") => {
            return Err("`purpose` is for OpenUSD: other formats written here have one form".into());
        }
        Some(Value::String(s)) if s == "interchange" => UsdPurpose::Interchange,
        Some(Value::String(s)) if s == "distribution" => UsdPurpose::Distribution,
        Some(_) => return Err("`purpose` must be interchange or distribution".into()),
    };
    Ok(Some(purpose))
}

/// How an OpenUSD physics export writes motion links ([`ExportParams::couplings`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UsdCouplings {
    Mimic,
    Joints,
}

/// How an OpenUSD export names placements ([`ExportParams::link_names`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UsdLinkNames {
    Occurrence,
    Component,
}

/// `writer` as `file.export` reads it for `format`: `None` when left out (SolidCraft's own writer);
/// refused for a format other than STEP and IGES, and for any other word.
pub(crate) fn export_writer(value: Option<&Value>, format: Format) -> Result<Option<ExportWriter>, String> {
    let writer = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(w)) => match w.trim().to_ascii_lowercase().as_str() {
            "solidcraft" => ExportWriter::Solidcraft,
            "cadmpeg" => ExportWriter::Cadmpeg,
            _ => return Err(format!("`writer` must be solidcraft or cadmpeg, not {w}")),
        },
        Some(v) => return Err(format!("`writer` must be solidcraft or cadmpeg, not {v}")),
    };
    if !format.takes("writer") {
        return Err(format!("`writer` is for STEP and IGES only: {format:?} has one writer"));
    }
    Ok(Some(writer))
}

/// How to group the bodies of a STEP export.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StepStructureParam {
    /// Use the sole, untransformed top-level occurrence as the root, keeping its assembly tree.
    Component,
    /// One product per placed body under a single assembly.
    Products,
}

/// Export bodies as a STEP file. By default a design with components exports as an assembly, with
/// `bodies` only of the components those are in, and a design without as one product. The file is
/// STEP whatever the path's extension; `.stpx`, STEP written as XML, is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportStepParams {
    /// Per-export names by placed body and persistent face reference. Each name can appear on several faces.
    #[serde(default)]
    pub face_names: solidcraft_io::StepFaceNames,
    /// Use the names of saved face-only selections as STEP face names in a flat export: true for
    /// every saved face-only selection on the exported bodies, false for none, or a non-empty list
    /// of selection names. Default: false. A face cannot have two different names.
    #[serde(default)]
    pub named_selections: Option<NamedSelectionsParam>,
    /// The file to write. Required, but with `dry_run`, which writes none.
    #[serde(default)]
    pub path: Option<String>,
    /// True, with `pmi: true`, answers what the export would say of the PMI, what it leaves out
    /// and why, without writing a file. Default: false.
    #[serde(default)]
    pub dry_run: Option<bool>,
    /// Name every exported face that `face_names` leaves out by its persistent name, the one
    /// `model.faces` lists. Default: false.
    #[serde(default)]
    pub persistent_face_names: Option<bool>,
    /// The bodies to export, by name. Default: every body.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// True writes only the bodies the view shows, leaving hidden bodies out. Refused with a
    /// non-empty `bodies`, and when no body is visible. Default: false, every body.
    #[serde(default)]
    pub visible_only: Option<bool>,
    /// Add the design's provenance stamp to the header's FILE_DESCRIPTION, for
    /// `file.verify_export`. Default: false, the header as before.
    #[serde(default)]
    pub stamp: Option<bool>,
    /// The curves of sketches to write beside the bodies: true for every sketch the view shows, or
    /// the sketches by name or id, hidden ones too. Each sketch is one named set of curves at its
    /// place in the assembly; lines, arcs, circles, ellipses and splines are exact, and the reply's
    /// `warnings` name each curve that is not. Construction curves and points are left out. A
    /// design without bodies exports with it. Default: false, no curves.
    #[serde(default)]
    pub sketch_curves: Option<SketchCurvesParam>,
    /// Write the model annotations' datums, geometric tolerances and dimensions, and the sketch
    /// dimensions that have a tolerance or are exact, as AP242 semantic PMI on the faces and edges
    /// they control (a flat export: an assembly needs `bodies`). What can't be written yet is
    /// listed in the reply's `pmi.not_written`. Default: false, no PMI.
    #[serde(default)]
    pub pmi: Option<bool>,
    /// `products` writes each placed body as a separate product named after it under one assembly.
    /// `component` exports the only top-level occurrence as the root. It must have no rotation
    /// or translation, the design must have no root bodies, no bodies may be selected, and with
    /// `visible_only` no body may be hidden. Face names, named selections and PMI need a flat
    /// export, so omit them with either choice.
    /// `instance_suffix: false` is refused with `products`.
    #[serde(default)]
    pub structure: Option<StepStructureParam>,
    /// Keep the `:1`, `:2`, ... occurrence index suffix on exported STEP assembly occurrence names.
    /// `false` strips the trailing `:n` suffix to preserve clean base names (#31153). Default: true.
    #[serde(default)]
    pub instance_suffix: Option<bool>,
    /// The edition of AP242 the file declares, for a receiver that asks for a later one. The model
    /// and PMI records are the same in each. Default: 1.
    #[serde(default)]
    pub ap242_edition: Option<StepEditionParam>,
    /// The unit the file states its lengths in, for a receiver that asks for one. The model is the
    /// same size in each. Default: mm, whatever the design's own units.
    #[serde(default)]
    pub units: Option<StepUnitParam>,
    /// Read the final AP242 file before replacing the destination. Refuse duplicate
    /// uncertainty names within a context or an inconclusive check. Default: false.
    #[serde(default)]
    pub check_uncertainty: Option<bool>,
}

/// The length unit a STEP export is written in, by its symbol.
#[derive(Clone, Copy, Debug)]
pub struct StepUnitParam(pub LengthUnit);

impl<'de> Deserialize<'de> for StepUnitParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let unit = step_units(Some(&Value::deserialize(d)?)).map_err(refuse::<D::Error>)?;
        Ok(StepUnitParam(unit.unwrap_or_default()))
    }
}

impl JsonSchema for StepUnitParam {
    fn schema_name() -> Cow<'static, str> {
        "StepUnitParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Millimetre (the default), centimetre, metre, inch or foot",
            "type": "string",
            "enum": LengthUnit::ALL.map(LengthUnit::symbol)
        })
    }
}

/// `units` as `file.export_step` reads it: `None` when left out (the millimetre).
pub(crate) fn step_units(value: Option<&Value>) -> Result<Option<LengthUnit>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_str().and_then(LengthUnit::from_symbol) {
            Some(unit) => Ok(Some(unit)),
            None => Err(format!("`units` must be mm, cm, m, in or ft, not {v}")),
        },
    }
}

/// The sketches an exact export writes the curves of.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchCurves {
    /// Every sketch the view shows.
    Shown,
    /// These, each by name or id, shown or not.
    Named(Vec<Value>),
}

/// `sketch_curves` of `file.export` and `file.export_step`; `None` for no curves.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchCurvesParam(pub Option<SketchCurves>);

impl<'de> Deserialize<'de> for SketchCurvesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        sketch_curves(Some(&Value::deserialize(d)?), Format::STEP, None).map(SketchCurvesParam).map_err(refuse::<D::Error>)
    }
}

impl JsonSchema for SketchCurvesParam {
    fn schema_name() -> Cow<'static, str> {
        "SketchCurvesParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "True for the sketches the view shows, the name of one sketch, or a list of names and ids. In the list a number is an id; a string is an exact name, then an id.",
            "anyOf": [
                {"type": "boolean"},
                {"type": "string"},
                {"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]}, "maxItems": crate::params::MAX_STRING_LIST}
            ]
        })
    }
}

/// `sketch_curves` as the export commands read it: SolidCraft's own writers of the formats that
/// take it ([`Format::takes`]) only. `None` when it is left out, false or an empty list.
pub(crate) fn sketch_curves(value: Option<&Value>, format: Format, writer: Option<ExportWriter>) -> Result<Option<SketchCurves>, String> {
    let asked = match value {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
        Some(Value::Bool(true)) => SketchCurves::Shown,
        Some(v @ (Value::String(_) | Value::Array(_))) => {
            let p = Value::Object(Map::from_iter([("sketch_curves".to_string(), v.clone())]));
            match crate::params::name_or_id_values("file.export", &p, "sketch_curves") {
                Ok([]) => return Ok(None),
                Ok(keys) => SketchCurves::Named(keys.to_vec()),
                Err(crate::EngineError::BadParams { msg, .. }) => return Err(msg),
                Err(e) => return Err(e.to_string()),
            }
        }
        Some(_) => return Err("`sketch_curves` must be true, false or a list of sketches".into()),
    };
    if !format.takes("sketch_curves") {
        return Err("`sketch_curves` is for STEP and IGES: the other formats written here hold no curves".into());
    }
    if writer == Some(ExportWriter::Cadmpeg) {
        return Err("`sketch_curves` is for SolidCraft's own writer, not cadmpeg's".into());
    }
    Ok(Some(asked))
}

/// `sketch_curves_only` as `file.export` reads it: true leaves every body out, which takes curves
/// to write (`curves`) and no choice of bodies (`bodies_chosen`).
pub(crate) fn curves_alone(value: Option<&Value>, curves: bool, bodies_chosen: bool) -> Result<bool, String> {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) if !curves => Err("`sketch_curves_only` needs `sketch_curves`: true, or the sketches to write".into()),
        Some(Value::Bool(true)) if bodies_chosen => Err("`sketch_curves_only` writes no body: leave out `bodies` and `visible_only`".into()),
        Some(Value::Bool(true)) => Ok(true),
        Some(_) => Err("`sketch_curves_only` must be true or false".into()),
    }
}

/// `face_ids` as `file.export` reads it, for a format that takes it or not (`glb`).
pub(crate) fn face_ids(value: Option<&Value>, glb: bool) -> Result<bool, &'static str> {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) if glb => Ok(true),
        Some(Value::Bool(true)) => Err("`face_ids` is for GLB; `format: 3mf-tagged` writes the face of each triangle in a 3MF"),
        Some(_) => Err("`face_ids` must be true or false"),
    }
}

/// The AP242 edition a STEP export declares, by its number.
#[derive(Clone, Copy, Debug)]
pub struct StepEditionParam(pub Ap242Edition);

impl<'de> Deserialize<'de> for StepEditionParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let edition = step_edition(Some(&Value::deserialize(d)?)).map_err(refuse::<D::Error>)?;
        Ok(StepEditionParam(edition.unwrap_or_default()))
    }
}

impl JsonSchema for StepEditionParam {
    fn schema_name() -> Cow<'static, str> {
        "StepEditionParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "1 (ISO 10303-242:2014, the default), 2 (2020), 3 (2022) or 4 (2025)",
            "type": "integer",
            "enum": [1, 2, 3, 4]
        })
    }
}

/// `ap242_edition` as `file.export_step` reads it: `None` when left out (Edition 1).
pub(crate) fn step_edition(value: Option<&Value>) -> Result<Option<Ap242Edition>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_u64() {
            Some(1) => Ok(Some(Ap242Edition::First)),
            Some(2) => Ok(Some(Ap242Edition::Second)),
            Some(3) => Ok(Some(Ap242Edition::Third)),
            Some(4) => Ok(Some(Ap242Edition::Fourth)),
            _ => Err(format!("`ap242_edition` must be 1, 2, 3 or 4, not {v}")),
        },
    }
}

/// What `file.export_step` with `pmi: true` wrote as semantic PMI.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct PmiWritten {
    /// Datums written, each with its datum feature.
    pub datums: usize,
    /// Geometric tolerances written.
    pub tolerances: usize,
    /// Dimensions written, with their ± tolerances.
    pub dimensions: usize,
    /// Each datum, frame or dimension not written, with why, and how many notes were left out
    /// (notes are not written to STEP): one line for the notes that are part of the requirements,
    /// one for the personal ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_written: Vec<String>,
}

/// Export bodies as an OBJ mesh file (`file.export_obj`), the colours of the bodies in a material
/// library, `.mtl`, written next to it (omitted when `solids` is `face` or `named`). The file is
/// OBJ whatever the path's extension.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportMeshParams {
    /// The file to write.
    pub path: String,
    /// The bodies to export, by name. Default: every body.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// True writes only the bodies the view shows, leaving hidden bodies out. Refused with a
    /// non-empty `bodies`, and when no body is visible. Default: false, every body.
    #[serde(default)]
    pub visible_only: Option<bool>,
    /// How closely the mesh follows curved faces. Default: standard.
    #[serde(default)]
    pub quality: Option<MeshQualityParam>,
    /// Instead of `quality`: one chord tolerance for every body, in mm, from 0.001 to 1000 (the
    /// farthest a facet may stand off a curved face; coarser gives fewer triangles). Refused with
    /// `quality`. Default: none, `quality` decides.
    #[serde(default, deserialize_with = "chord_mm")]
    #[schemars(schema_with = "chord_schema")]
    pub chord: Option<f64>,
    /// How the faces on a plane are meshed: shaped (as every curved face) or compact (from the
    /// face's boundary alone; a box is 12 triangles). Default: shaped.
    #[serde(default)]
    pub flat_faces: Option<FlatFacesParam>,
    /// How the curved faces are meshed: shaped (refined to the chord, then shaped to a smallest
    /// angle of 25 degrees) or chord (refined to the chord alone; far fewer triangles on narrow
    /// or long faces, within the chord asked). Default: shaped.
    #[serde(default)]
    pub curved_faces: Option<CurvedFacesParam>,
    /// Output coordinate length unit: `mm` (the default), `cm`, `m`, `in` or `ft`. `chord` remains in mm.
    #[serde(default)]
    pub units: Option<MeshUnitsParam>,
    /// `body` (the default unless `named_selections` or `face_names` is given) writes one object
    /// per body with its `.mtl`; `face` writes one `g <name>` group per B-rep face; `named`
    /// (inferred when `solids` is omitted and `named_selections` or `face_names` is given) merges
    /// faces sharing a name into one `g <name>` group, omitting `.mtl`.
    #[serde(default)]
    pub solids: Option<SolidsParam>,
    /// Infers `solids: "named"` when `solids` is omitted (and overrides per-face labels with
    /// `solids: "face"`): true for all saved face-only selections on the exported bodies, or an
    /// ordered list of selection names. Default: false.
    #[serde(default)]
    pub named_selections: Option<NamedSelectionsParam>,
    /// Infers `solids: "named"` when `solids` is omitted (and overrides per-face labels with
    /// `solids: "face"`): explicit per-body persistent-face-reference → group-name map.
    #[serde(default)]
    pub face_names: solidcraft_io::FaceNames,
    /// With `solids: "named"`: catch-all group name for faces not named by `named_selections` or
    /// `face_names`. Default: none (each body's unnamed faces group under that body's name).
    #[serde(default)]
    pub unnamed_solid: Option<String>,
    /// With `solids: "named"`: true refuses the export when any exported face has no assigned name.
    /// Default: false.
    #[serde(default)]
    pub require_named_faces: Option<bool>,
    /// Write exact non-seam B-rep creases (and, when grouped, boundary edges between distinct
    /// exported face groups) as Wavefront OBJ `l` line segments referencing the shared 1-based `v`
    /// vertices, so meshers such as OpenFOAM `snappyHexMesh` can use the same `.obj` file as both
    /// `triSurfaceMesh` and `featureEdgeMesh`. Default: false.
    #[serde(default)]
    pub feature_edges: Option<bool>,
    /// True refuses the export before writing if any exported body has open, non-manifold, or
    /// inverted-winding edges, and returns per-body `mesh_topology` counts. False returns
    /// `mesh_topology` without refusing. Default: omitted (no `mesh_topology` field).
    #[serde(default)]
    pub require_watertight: Option<bool>,
    /// Add the design's provenance stamp as leading `# solidcraft:<key>=<value>` comments, for
    /// `file.verify_export`. Default: false.
    #[serde(default)]
    pub stamp: Option<bool>,
}

/// Export bodies as a binary or ASCII STL file (`file.export_stl`), whatever the path's extension.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportStlParams {
    /// The file to write.
    pub path: String,
    /// The bodies to export, by name. Default: every body.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// True writes only the bodies the view shows, leaving hidden bodies out. Refused with a
    /// non-empty `bodies`, and when no body is visible. Default: false, every body.
    #[serde(default)]
    pub visible_only: Option<bool>,
    /// How closely the mesh follows curved faces. Default: standard.
    #[serde(default)]
    pub quality: Option<MeshQualityParam>,
    /// Instead of `quality`: one chord tolerance for every body, in mm, from 0.001 to 1000 (the
    /// farthest a facet may stand off a curved face; coarser gives fewer triangles). Refused with
    /// `quality`. Default: none, `quality` decides.
    #[serde(default, deserialize_with = "chord_mm")]
    #[schemars(schema_with = "chord_schema")]
    pub chord: Option<f64>,
    /// How the faces on a plane are meshed: shaped (as every curved face) or compact (from the
    /// face's boundary alone; a box is 12 triangles). Default: shaped.
    #[serde(default)]
    pub flat_faces: Option<FlatFacesParam>,
    /// How the curved faces are meshed: shaped (refined to the chord, then shaped to a smallest
    /// angle of 25 degrees) or chord (refined to the chord alone; far fewer triangles on narrow
    /// or long faces, within the chord asked). Default: shaped.
    #[serde(default)]
    pub curved_faces: Option<CurvedFacesParam>,
    /// Output coordinate length unit: `mm` (the default), `cm`, `m`, `in` or `ft`. `chord` remains in mm.
    #[serde(default)]
    pub units: Option<MeshUnitsParam>,
    /// True writes each body with a print face (`body.print_face`) laid on it, as a slicer export
    /// lays it: turned so the face points down at Z = 0, its centre of mass over the origin. Each
    /// body is laid on its own, so several land on the origin together. Default: false, every body
    /// as it lies in the design.
    #[serde(default)]
    pub lay_on_print_faces: Option<bool>,
    /// True lays the parts out beside each other in rows, 5 mm apart and each standing on Z = 0, so
    /// none lies over another: on its print face if it has one, unless `lay_on_print_faces` is
    /// false. The design itself is not changed. Default: false, every body where it lies.
    #[serde(default)]
    pub side_by_side: Option<bool>,
    /// True writes ASCII STL instead of binary. Default: false.
    #[serde(default)]
    pub ascii: Option<bool>,
    /// `body` (the default unless `named_selections` or `face_names` is given) writes one solid
    /// for the file; `face` writes one `solid <name>` block for each B-rep face; `named` (inferred
    /// when `solids` is omitted and `named_selections` or `face_names` is given) merges faces
    /// sharing a name into one `solid <name>` block (docs/formats/stl-face-solids.md). `face` and
    /// `named` need `ascii: true`.
    #[serde(default)]
    pub solids: Option<SolidsParam>,
    /// With `ascii: true` (infers `solids: "named"` when `solids` is omitted; also overrides
    /// per-face labels with `solids: "face"`): true for all saved face-only selections on the
    /// exported bodies, or an ordered list of selection names. Default: false.
    #[serde(default)]
    pub named_selections: Option<NamedSelectionsParam>,
    /// With `ascii: true` (infers `solids: "named"` when `solids` is omitted; also overrides
    /// per-face labels with `solids: "face"`): explicit per-body persistent-face-reference → group-name map.
    #[serde(default)]
    pub face_names: solidcraft_io::FaceNames,
    /// With `ascii: true` and `solids: "named"`: catch-all solid name for faces not named by
    /// `named_selections` or `face_names`. Default: none (each body's unnamed faces group under that body's name).
    #[serde(default)]
    pub unnamed_solid: Option<String>,
    /// With `ascii: true` and `solids: "named"`: true refuses the export when any exported face has no assigned name.
    /// Default: false.
    #[serde(default)]
    pub require_named_faces: Option<bool>,
    /// True refuses the export before writing if any exported body has open, non-manifold, or
    /// inverted-winding edges at the file's precision, and returns per-body `mesh_topology` counts.
    /// False returns `mesh_topology` without refusing. Default: omitted.
    #[serde(default)]
    pub require_watertight: Option<bool>,
}

/// What `solids` splits an ASCII STL or OBJ export into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SolidsParam {
    /// One solid or object per body, as always.
    Body,
    /// One named solid or group for each B-rep face (ASCII STL and OBJ).
    Face,
    /// One named solid or group per logical face group from `named_selections` / `face_names` (ASCII STL and OBJ).
    Named,
}

impl<'de> Deserialize<'de> for SolidsParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        export_solids(Some(&v), Format::OBJ).map_err(refuse::<D::Error>)?.ok_or_else(|| refuse::<D::Error>("`solids` must be body, face or named"))
    }
}

/// Length unit of a unitless mesh export (`stl`, `stla`, `obj`): `mm`, `cm`, `m`, `in` or `ft` (any case).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshUnitsParam {
    pub name: &'static str,
    pub mm_per_unit: f64,
}

fn mesh_units_pattern() -> String {
    let ws = whitespace_class();
    format!("^[{ws}]*([Mm][Mm]|[Cc][Mm]|[Mm]|[Ii][Nn]|[Ff][Tt])[{ws}]*$")
}

impl<'de> Deserialize<'de> for MeshUnitsParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        export_mesh_units(Some(&v), None).map_err(refuse::<D::Error>)?.ok_or_else(|| refuse::<D::Error>("`units` must be one of mm, cm, m, in, ft"))
    }
}

impl JsonSchema for MeshUnitsParam {
    fn schema_name() -> Cow<'static, str> {
        "MeshUnitsParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "mm (the default), cm, m, in or ft, in any case.",
            "type": "string",
            "pattern": mesh_units_pattern()
        })
    }
}

/// `units` as the mesh export commands read it: `None` when left out or null (millimetres, without
/// adding `units` to the reply); refused for self-describing formats that fix or declare their own unit.
pub(crate) fn export_mesh_units(value: Option<&Value>, format: Option<Format>) -> Result<Option<MeshUnitsParam>, String> {
    let names = || UNITS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
    let unit = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(u)) => UNITS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(u.trim()))
            .map(|(name, mm)| MeshUnitsParam { name, mm_per_unit: *mm })
            .ok_or_else(|| format!("`units` must be one of {} (not `{u}`)", names()))?,
        Some(_) => return Err(format!("`units` must be one of {}", names())),
    };
    if let Some(fmt) = format
        && !fmt.takes("units")
    {
        return Err(format!("`units` is for STL and OBJ exports: {fmt:?} declares its own units"));
    }
    Ok(Some(unit))
}

/// Saved face-only selections to export as named mesh groups: `true`/`false`, or an ordered list
/// of selection names.
#[derive(Clone, Debug, PartialEq)]
pub enum NamedSelectionsParam {
    Flag(bool),
    Names(StringList),
}

impl<'de> Deserialize<'de> for NamedSelectionsParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        export_named_selections(Some(&v), None)
            .map_err(refuse::<D::Error>)?
            .ok_or_else(|| refuse::<D::Error>("`named_selections` must be true, false or a non-empty list of selection names"))
    }
}

impl JsonSchema for NamedSelectionsParam {
    fn schema_name() -> Cow<'static, str> {
        "NamedSelectionsParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "True for every saved face-only selection on the exported bodies, false for none, or a non-empty list of selection names in group order.",
            "anyOf": [
                {"type": "boolean"},
                {"type": "array", "minItems": 1, "maxItems": crate::params::MAX_STRING_LIST, "items": {"type": "string", "minLength": 1, "pattern": not_blank_pattern()}}
            ]
        })
    }
}

/// `named_selections` as the grouped mesh exports read it.
pub(crate) fn export_named_selections(value: Option<&Value>, format: Option<Format>) -> Result<Option<NamedSelectionsParam>, String> {
    let parsed = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Bool(b)) => NamedSelectionsParam::Flag(*b),
        Some(v @ Value::Array(_)) => {
            let p = Value::Object(Map::from_iter([("named_selections".to_string(), v.clone())]));
            let list = match crate::params::string_list("file.export", &p, "named_selections") {
                Ok(list) => list,
                Err(crate::EngineError::BadParams { msg, .. }) => return Err(msg),
                Err(e) => return Err(e.to_string()),
            };
            if list.is_empty() || list.iter().any(|s| s.trim().is_empty()) {
                return Err("`named_selections` must be true, false or a non-empty list of selection names".into());
            }
            NamedSelectionsParam::Names(StringList(list))
        }
        Some(_) => return Err("`named_selections` must be true, false or a non-empty list of selection names".into()),
    };
    let active = !matches!(parsed, NamedSelectionsParam::Flag(false));
    if active
        && let Some(fmt) = format
        && !fmt.takes("named_selections")
    {
        return Err("`named_selections` is for ASCII STL (format stla, or ascii: true), OBJ and STEP exports".into());
    }
    Ok(Some(parsed))
}

/// `solids` as the mesh export commands read it.
pub(crate) fn export_solids(value: Option<&Value>, format: Format) -> Result<Option<SolidsParam>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v)) if v == "body" => Ok(Some(SolidsParam::Body)),
        Some(Value::String(v)) if v == "face" && format.takes("solids") => Ok(Some(SolidsParam::Face)),
        Some(Value::String(v)) if v == "named" && format.takes("solids") => Ok(Some(SolidsParam::Named)),
        Some(Value::String(v)) if v == "face" || v == "named" => {
            Err(format!("`solids: {v}` needs ASCII STL (format stla, or ascii: true) or OBJ: binary STL and other formats have no named solids"))
        }
        Some(v) => Err(format!("`solids` must be body, face or named, not {v}")),
    }
}

/// `face_names` as `file.export` reads it for grouped mesh formats.
pub(crate) fn export_face_names(value: Option<&Value>, format: Format) -> Result<solidcraft_io::FaceNames, String> {
    let Some(v) = value.filter(|v| !v.is_null()) else { return Ok(solidcraft_io::FaceNames::new()) };
    let map: solidcraft_io::FaceNames = serde_json::from_value(v.clone()).map_err(|e| format!("face_names: {e}"))?;
    if !map.is_empty() && !format.takes("face_names") {
        return Err("`face_names` is for ASCII STL (format stla, or ascii: true), OBJ and STEP exports".into());
    }
    Ok(map)
}

/// `unnamed_solid` as `file.export` reads it.
pub(crate) fn export_unnamed_solid(value: Option<&Value>, format: Format) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            if !s.trim().is_empty() && !format.takes("unnamed_solid") {
                return Err("`unnamed_solid` is for ASCII STL (format stla, or ascii: true) and OBJ exports".into());
            }
            Ok(Some(s.clone()))
        }
        Some(_) => Err("`unnamed_solid` must be text".into()),
    }
}

/// `require_named_faces` as `file.export` reads it.
pub(crate) fn export_require_named_faces(value: Option<&Value>, format: Format) -> Result<Option<bool>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => {
            if *b && !format.takes("require_named_faces") {
                return Err("`require_named_faces` is for ASCII STL (format stla, or ascii: true) and OBJ exports".into());
            }
            Ok(Some(*b))
        }
        Some(_) => Err("`require_named_faces` must be true or false".into()),
    }
}

/// `feature_edges` as `file.export` and `file.save_mesh` read it: Wavefront OBJ only.
pub(crate) fn export_feature_edges(value: Option<&Value>, format: Format) -> Result<Option<bool>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(false)) => Ok(Some(false)),
        Some(Value::Bool(true)) if format.takes("feature_edges") => Ok(Some(true)),
        Some(Value::Bool(true)) => Err("`feature_edges` is for OBJ exports: STL and other formats hold no line elements".into()),
        Some(_) => Err("`feature_edges` must be true or false".into()),
    }
}

/// `require_watertight` as `file.export` reads it.
pub(crate) fn export_require_watertight(value: Option<&Value>, format: Format) -> Result<Option<bool>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => {
            if !format.takes("require_watertight") {
                return Err("`require_watertight` is for STL, OBJ and 3MF exports".into());
            }
            Ok(Some(*b))
        }
        Some(_) => Err("`require_watertight` must be true or false".into()),
    }
}

/// Export bodies as a 3MF file, whatever the path's extension.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct Export3mfParams {
    /// The file to write.
    pub path: String,
    /// The bodies to export, by name. Default: every body.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// True writes only the bodies the view shows, leaving hidden bodies out. Refused with a
    /// non-empty `bodies`, and when no body is visible. Default: false, every body.
    #[serde(default)]
    pub visible_only: Option<bool>,
    /// How closely the mesh follows curved faces. Default: standard.
    #[serde(default)]
    pub quality: Option<MeshQualityParam>,
    /// Instead of `quality`: one chord tolerance for every body, in mm, from 0.001 to 1000 (the
    /// farthest a facet may stand off a curved face; coarser gives fewer triangles). Refused with
    /// `quality`. Default: none, `quality` decides.
    #[serde(default, deserialize_with = "chord_mm")]
    #[schemars(schema_with = "chord_schema")]
    pub chord: Option<f64>,
    /// How the faces on a plane are meshed: shaped (as every curved face) or compact (from the
    /// face's boundary alone; a box is 12 triangles). Default: shaped.
    #[serde(default)]
    pub flat_faces: Option<FlatFacesParam>,
    /// How the curved faces are meshed: shaped (refined to the chord, then shaped to a smallest
    /// angle of 25 degrees) or chord (refined to the chord alone; far fewer triangles on narrow
    /// or long faces, within the chord asked). Default: shaped.
    #[serde(default)]
    pub curved_faces: Option<CurvedFacesParam>,
    /// What each object in the file holds. Default: body.
    #[serde(default)]
    pub objects: Option<ObjectsParam>,
    /// As `file.export_stl`'s: true writes each body with a print face laid on it. A body that is
    /// one of the parts of an object (`objects: component`) stays as it lies, so the object keeps
    /// its shape. Default: false.
    #[serde(default)]
    pub lay_on_print_faces: Option<bool>,
    /// As `file.export_stl`'s: true lays the parts out beside each other. An object with parts
    /// (`objects: component`) is laid out as one. Default: false.
    #[serde(default)]
    pub side_by_side: Option<bool>,
    /// True refuses the export before writing if any exported body has open, non-manifold, or
    /// inverted-winding edges, and returns per-body `mesh_topology` counts. False returns
    /// `mesh_topology` without refusing. Default: omitted.
    #[serde(default)]
    pub require_watertight: Option<bool>,
}

/// Export the whole assembly as a robot description (URDF), with an STL mesh for each link
/// written next to it (docs/urdf.md).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportUrdfParams {
    /// The `.urdf` file to write; the meshes go in its folder unless `mesh_prefix` names another.
    pub path: String,
    /// Put before each mesh file name in the URDF, such as `meshes/` or
    /// `package://robot/meshes/`; a folder in it is where the meshes are written, made if missing.
    /// Default: none.
    #[serde(default)]
    pub mesh_prefix: Option<String>,
    /// Write the meshes where `mesh_prefix` points, making its folder if missing; false keeps
    /// every mesh next to the `.urdf` whatever the prefix says. Default: false.
    #[serde(default)]
    pub place_meshes: Option<bool>,
    /// The effort limit of joints with none saved (`joint.dynamics`), a positive number. Default: 1000.
    #[serde(default)]
    pub effort: Option<f64>,
    /// The velocity limit of joints with none saved (`joint.dynamics`), a positive number. Default: 10.
    #[serde(default)]
    pub velocity: Option<f64>,
    /// Write motion links as `<mimic>`. Default: false (each joint free).
    #[serde(default)]
    pub mimic: Option<bool>,
    /// How closely the link meshes follow curved faces. Default: standard.
    #[serde(default)]
    pub quality: Option<MeshQualityParam>,
    /// Instead of `quality`: one chord tolerance for every body, in mm, from 0.001 to 1000 (the
    /// farthest a facet may stand off a curved face; coarser gives fewer triangles). Refused with
    /// `quality`. Default: none, `quality` decides.
    #[serde(default, deserialize_with = "chord_mm")]
    #[schemars(schema_with = "chord_schema")]
    pub chord: Option<f64>,
    /// Also write each picture shown on the model (Canvas or Decal) as a textured COLLADA quad
    /// and its image, in one more `<visual>` of its part's link. Default: false.
    #[serde(default)]
    pub images: Option<bool>,
    /// Read the designs linked components name and put their links, joints, motion links
    /// (`<mimic>` with `mimic`), joint dynamics and physical overrides into the robot, each element
    /// named behind its placement path (`Arm/Elbow`, written `Arm_Elbow`). False keeps every linked
    /// component one welded link, as before. A design that cannot be read, links back to one being
    /// expanded or is nested more than 8 levels deep stays welded, with its reason in `report`.
    /// Default: false.
    #[serde(default)]
    pub expand_linked: Option<bool>,
    /// The joint values the file is written at: `current` or `reference` (every joint at its zero,
    /// moved into its limits). A URDF has no starting pose (its joints are at their zero), so both
    /// give the same file; MJCF and SDF write their bodies and joints at it. Default: current.
    #[serde(default)]
    pub pose: Option<RobotPose>,
}

/// The joint values a robot file is written at (`pose`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RobotPose {
    /// The design as it is now.
    Current,
    /// Every joint at its zero, moved into its limits, motion links applied.
    Reference,
}

/// How an SDF model names its meshes and images (`mesh_uris`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeshUrisParam {
    /// Relative to `model.sdf`: `meshes/part.stl`.
    Relative,
    /// `model://<folder>/meshes/part.stl`, which Gazebo finds through its resource path.
    Model,
    /// `file://` and the model folder's full path, which RViz reads.
    File,
    /// `model.sdf` with `model://`, and `model_file_uris.sdf` beside it with `file://`.
    Both,
}

/// What a robot export (URDF, MJCF, SDF with its kinematics) did with the design's joints and
/// linked designs.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct RobotExportReport {
    /// The joints that came out of expanded linked designs (`expand_linked`).
    pub expanded: Vec<ExpandedJointReport>,
    /// The joints the file does not hold as joints, and why: one that closes a loop (MJCF holds
    /// those it can as equality constraints), a relation with no joint of its own, a suppressed
    /// one, one whose origins do not resolve.
    pub skipped: Vec<SkippedJointReport>,
    /// The components held as one welded block: a linked design that was not expanded (with the
    /// reason), and a placement fixed where it is because no joint reaches it.
    pub welded: Vec<WeldedComponentReport>,
}

/// A joint of an expanded linked design.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ExpandedJointReport {
    /// The element's name in the file.
    pub name: String,
    /// The joint's own name in its design.
    pub joint: String,
    /// The placement path of the linked design it came from, `A/B` for a design linked in `B`
    /// inside a design linked as `A`.
    pub occurrence_path: String,
    /// The joint's kind in the design: `revolute`, `slider`, `rigid`...
    pub kind: String,
}

/// A joint a robot file leaves out or holds fixed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkippedJointReport {
    /// The joint's name in its design.
    pub joint: String,
    /// The placement path of the linked design it is in; empty for the design itself.
    pub occurrence_path: String,
    pub reason: String,
}

/// A component the file holds as one welded block.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldedComponentReport {
    /// The component's name, or the link's.
    pub component: String,
    /// The placement path of the linked design it is in; empty for the design itself.
    pub occurrence_path: String,
    pub reason: String,
}

impl From<&solidcraft_io::urdf::RobotReport> for RobotExportReport {
    fn from(r: &solidcraft_io::urdf::RobotReport) -> Self {
        RobotExportReport {
            expanded: r
                .expanded
                .iter()
                .map(|j| ExpandedJointReport {
                    name: j.name.clone(),
                    joint: j.joint.clone(),
                    occurrence_path: j.occurrence_path.clone(),
                    kind: j.kind.clone(),
                })
                .collect(),
            skipped: r
                .skipped
                .iter()
                .map(|j| SkippedJointReport { joint: j.joint.clone(), occurrence_path: j.occurrence_path.clone(), reason: j.reason.clone() })
                .collect(),
            welded: r
                .welded
                .iter()
                .map(|w| WeldedComponentReport {
                    component: w.component.clone(),
                    occurrence_path: w.occurrence_path.clone(),
                    reason: w.reason.clone(),
                })
                .collect(),
        }
    }
}

/// Export the design as a Gazebo model folder (docs/sdf.md): `model.config`, `model.sdf`, a
/// `meshes/` folder with an STL mesh for each body and, for each shown decal, an OBJ quad with
/// texture coordinates, and a `textures/` folder with each decal's image, which `model.sdf` names
/// as the visual's mesh and its albedo map.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportSdfParams {
    /// The model folder to write, made if missing; a `.sdf` ending is dropped. Files of the model
    /// already in it are replaced, other files are left alone.
    pub path: String,
    /// The model's name. Default: the folder's name.
    #[serde(default)]
    pub name: Option<String>,
    /// True: scenery Gazebo never moves. False: the link has the bodies' mass and inertia.
    /// Default: true.
    #[serde(default, rename = "static")]
    pub is_static: Option<bool>,
    /// False writes `<gravity>false</gravity>` on every link, so Gazebo does not pull them down
    /// (File > Export SDF Model asks, and leaves gravity off unless told otherwise). Default: true,
    /// every link under gravity, as before.
    #[serde(default)]
    pub gravity: Option<bool>,
    /// How `model.sdf` names its meshes and images: `relative` to itself; `model`, as
    /// `model://<folder>/meshes/<file>` (or `textures/`), which Gazebo finds through its resource
    /// path; `file`, as `file://` and the model folder's full path, which RViz reads; `both`,
    /// `model.sdf` with `model://` and `model_file_uris.sdf` beside it with `file://`. Default:
    /// relative.
    #[serde(default)]
    pub mesh_uris: Option<MeshUrisParam>,
    /// Older: true is `mesh_uris: model`, false `relative`; refused when it says otherwise than a
    /// given `mesh_uris`. Default: false.
    #[serde(default)]
    pub model_uris: Option<bool>,
    /// With `kinematics`: each closed body whose collision shape is Automatic collides as the
    /// box, cylinder or sphere of least volume round it, fitted along its principal axes or its
    /// component's axes, which a simulator computes much faster than a mesh. A body given a shape
    /// keeps it. Default: false, each closed body collides as its mesh.
    #[serde(default)]
    pub simple_collisions: Option<bool>,
    /// The bodies to export, by name. Default: every body.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// How closely the meshes follow curved faces. Default: standard.
    #[serde(default)]
    pub quality: Option<MeshQualityParam>,
    /// Instead of `quality`: one chord tolerance for every body, in mm, from 0.001 to 1000 (the
    /// farthest a facet may stand off a curved face; coarser gives fewer triangles). Refused with
    /// `quality`. Default: none, `quality` decides.
    #[serde(default, deserialize_with = "chord_mm")]
    #[schemars(schema_with = "chord_schema")]
    pub chord: Option<f64>,
    /// Write every link and joint of the assembly (limits, dynamics) in `model.sdf`, instead of
    /// the one link the bodies make, as File > Export SDF Model does: a link per placement, each
    /// copy of a sub-assembly with joints of its own, one STL per component and each mesh or image
    /// written once, each decal on every link of its component. Refused with `bodies`. With it
    /// `static` defaults to false. Default: false, the one link, as before.
    #[serde(default)]
    pub kinematics: Option<bool>,
    /// Read the designs linked components name and put their links, joints, joint dynamics and
    /// physical overrides into the model (motion links are not written: SDFormat 1.9 has none).
    /// Implies `kinematics`. Default: false.
    #[serde(default)]
    pub expand_linked: Option<bool>,
    /// With `kinematics` or `expand_linked`: the joint values the links are written at, `current`
    /// or `reference` (every joint at its zero, moved into its limits). A joint's limits are
    /// written relative to that pose. Default: current.
    #[serde(default)]
    pub pose: Option<RobotPose>,
}

/// Export the whole assembly as a MuJoCo model (MJCF, docs/mjcf.md), with an STL mesh for each
/// body written next to it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExportMjcfParams {
    /// The `.xml` file to write; the meshes go in its folder.
    pub path: String,
    /// Read the designs linked components name and put their bodies, joints, equality constraints
    /// for motion links, joint dynamics and physical overrides into the model, each element named
    /// behind its placement path. False keeps every linked component one welded body, as before.
    /// Default: false.
    #[serde(default)]
    pub expand_linked: Option<bool>,
    /// The joint values the model is written at (its bodies' places and each joint's `ref`):
    /// `current`, or `reference` (every joint at its zero, moved into its limits, motion links
    /// applied). Default: current.
    #[serde(default)]
    pub pose: Option<RobotPose>,
    /// The cable routes written as spatial tendons through a site at each anchor: true for every
    /// route, or a list of route names. Default: none.
    #[serde(default)]
    #[schemars(schema_with = "tendons_schema")]
    pub tendons: Option<Value>,
}

fn tendons_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"anyOf": [
        {"type": "null"},
        {"type": "boolean"},
        {"type": "array", "minItems": 1, "items": {"type": "string", "minLength": 1, "pattern": not_blank_pattern()}}
    ]})
}

/// Export bodies, or the whole design, to a file. `format` names the format; without it the
/// path's extension does. STL, OBJ and 3MF take `quality` or `chord` (and 3MF `objects`); URDF takes
/// `mesh_prefix`, `effort`, `velocity`, `mimic`, `place_meshes`, `images`, `quality` and `chord` and, as MJCF does, exports the whole
/// assembly; SDF takes `name`, `static`, `gravity`, `mesh_uris`, `model_uris`, `simple_collisions`, `quality` and `chord` and writes a model folder;
/// URDF, MJCF and SDF also take `expand_linked` (the linked designs' own links and joints) and
/// `pose` (`current` or `reference`), and SDF `kinematics` (every link and joint instead of one
/// link); with any of them the reply carries `report`; design JSON the complete document.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = export_required)]
pub struct ExportParams {
    // `path` is optional in the type and required in the schema: left out, the handler refuses it
    // with its own message.
    /// The file to write. A multi-file plugin writes a zip for a .zip ending, otherwise a folder.
    #[serde(default)]
    pub path: Option<String>,
    /// The format: stl, stla, obj, osd, step, 3mf, 3mf-tagged, glb, usd, 3dm, urdf, mjcf, sdf, scad
    /// (the design's steps as OpenSCAD code, docs/openscad.md) or json, or a file name whose extension names it (a `.xml` path alone is not MJCF), or an installed
    /// exporter plugin as `plugin_id.entry` (`plugin.list`'s `exporters`). Default: from the path's
    /// extension; an extension SolidCraft does not write goes to the exporter plugin that claims it.
    #[serde(default)]
    pub format: Option<String>,
    /// An exporter plugin's options, as its slot declares them. Refused for SolidCraft's own
    /// formats. Default: the slot's defaults.
    #[serde(default)]
    pub options: Option<serde_json::Map<String, Value>>,
    /// Multi-file plugin folder output only: allow replacement of existing files (default false).
    #[serde(default)]
    pub overwrite: Option<bool>,
    /// The bodies to export, by name. Default: every body. Design JSON, URDF and MJCF export the
    /// complete design, so they refuse a list.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// True writes only the bodies the view shows, leaving hidden bodies out. When a body is
    /// hidden, STEP by SolidCraft's own writer keeps the components of the bodies shown, and the
    /// other formats write those bodies as they write a list of `bodies`. Refused with a
    /// non-empty `bodies`, when no body is visible, for an exporter plugin, and for design JSON,
    /// URDF, MJCF and SDF. Default: false, every body.
    #[serde(default)]
    pub visible_only: Option<bool>,
    /// How closely the mesh follows curved faces (STL, OBJ, 3MF, GLB, OpenUSD, Rhino, URDF and
    /// SDF). Default: standard.
    #[serde(default)]
    pub quality: Option<MeshQualityParam>,
    /// Instead of `quality`, for the same formats: one chord tolerance for every body, in mm,
    /// from 0.001 to 1000. Refused with `quality`. Default: none, `quality` decides.
    #[serde(default)]
    #[schemars(schema_with = "chord_schema")]
    pub chord: Option<f64>,
    /// What each object in a 3MF file holds. Default: body; `component` is refused for the other
    /// formats. Not read for URDF.
    #[serde(default)]
    pub objects: Option<ObjectsParam>,
    /// URDF only: put before each mesh file name, such as `package://robot/meshes/`. Default: none.
    #[serde(default)]
    pub mesh_prefix: Option<String>,
    /// URDF only: each joint's effort limit, a positive number. Default: 1000.
    #[serde(default)]
    pub effort: Option<f64>,
    /// URDF only: each joint's velocity limit, a positive number. Default: 10.
    #[serde(default)]
    pub velocity: Option<f64>,
    /// URDF and OpenUSD only: also write each picture shown on the model as a textured visual
    /// (OpenUSD: in a `.usdz` package). Default: false.
    #[serde(default)]
    pub images: Option<bool>,
    /// STL and 3MF only: true writes each body with a print face laid on it, as
    /// `file.export_stl` has it; refused for the other formats. Default: false. Not read for URDF.
    #[serde(default)]
    pub lay_on_print_faces: Option<bool>,
    /// STL and 3MF only: true lays the parts out beside each other, as `file.export_stl` and
    /// `file.export_3mf` have it; refused for the other formats. Default: false. Not read for URDF.
    #[serde(default)]
    pub side_by_side: Option<bool>,
    /// STL, 3MF and OBJ only: how the faces on a plane are meshed, shaped (as every curved
    /// face) or compact (from the face's boundary alone; a box is 12 triangles); refused for the
    /// other formats. Default: shaped.
    #[serde(default)]
    pub flat_faces: Option<FlatFacesParam>,
    /// STL, 3MF and OBJ only: how the curved faces are meshed, shaped (refined to the chord,
    /// then shaped to a smallest angle of 25 degrees) or chord (refined to the chord alone; far
    /// fewer triangles on narrow or long faces); refused for the other formats. Default: shaped.
    #[serde(default)]
    pub curved_faces: Option<CurvedFacesParam>,
    /// URDF only: write motion links as `<mimic>`. Default: false, each joint free.
    #[serde(default)]
    pub mimic: Option<bool>,
    /// URDF only: write the meshes where `mesh_prefix` points, making the folder. Default: false,
    /// next to the `.urdf` whatever the prefix says.
    #[serde(default)]
    pub place_meshes: Option<bool>,
    /// GLB only: true gives every vertex the number of the B-rep face it is on, as the vertex
    /// attribute `_FACE_ID` (0-based, in the body's own face order, as 3mf-tagged has it); refused
    /// for the other formats. Default: false.
    #[serde(default)]
    pub face_ids: Option<bool>,
    /// GLB only: true writes each component occurrence as a node named after it, holding its
    /// part's bodies in the part's frame, so a viewer can move each part on its own; false writes
    /// every body directly under the root in world coordinates, named as the model names it (as
    /// SolidCraft 0.40 did). Default: true. Not read for the other formats.
    #[serde(default)]
    pub hierarchy: Option<bool>,
    /// STEP assembly only: true, the default, keeps the `:1`, `:2`, ... occurrence index suffix on
    /// exported occurrence names; false strips the trailing `:n` suffix to preserve clean base
    /// names (#31153). Not read for the other formats.
    #[serde(default)]
    pub instance_suffix: Option<bool>,
    /// ASCII STL (`stla`) and OBJ only: `face` writes one named solid or `g` group for each B-rep
    /// face; `named` (inferred when `solids` is omitted and `named_selections` or `face_names` is
    /// given) merges faces sharing a name into one solid or `g` group (OBJ omits `.mtl` when
    /// grouped). Refused for the other formats. Default: body.
    #[serde(default)]
    pub solids: Option<SolidsParam>,
    /// STL (`stl`, `stla`) and OBJ only: output coordinate length unit, `mm` (the default), `cm`,
    /// `m`, `in` or `ft`. `chord` stays in mm. Refused for self-describing formats.
    #[serde(default)]
    pub units: Option<MeshUnitsParam>,
    /// ASCII STL (`stla`) and OBJ (infers `solids: "named"` when `solids` is omitted; also
    /// overrides per-face labels with `solids: "face"`): true for every saved face-only selection
    /// on the exported bodies, or an ordered list of selection names. Default: false.
    #[serde(default)]
    pub named_selections: Option<NamedSelectionsParam>,
    /// ASCII STL (`stla`) and OBJ (infers `solids: "named"` when `solids` is omitted; also
    /// overrides per-face labels with `solids: "face"`): explicit per-body
    /// persistent-face-reference → group-name map.
    #[serde(default)]
    pub face_names: solidcraft_io::FaceNames,
    /// ASCII STL (`stla`) and OBJ with `solids: "named"`: catch-all group name for unnamed faces.
    /// Default: none (each body's unnamed faces group under that body's name).
    #[serde(default)]
    pub unnamed_solid: Option<String>,
    /// ASCII STL (`stla`) and OBJ with `solids: "named"`: true refuses the export when any exported
    /// face lacks an assigned name. Default: false.
    #[serde(default)]
    pub require_named_faces: Option<bool>,
    /// OBJ only: write exact non-seam B-rep creases (and, when grouped, boundary edges between
    /// distinct exported face groups) as Wavefront OBJ `l` line segments referencing the shared
    /// 1-based `v` table. Refused for the other formats. Default: false.
    #[serde(default)]
    pub feature_edges: Option<bool>,
    /// STL, OBJ and 3MF only: true refuses the export before writing if any exported body has open,
    /// non-manifold, or inverted-winding edges at the file's precision, and returns per-body
    /// `mesh_topology` counts; false returns `mesh_topology` without refusing. Default: omitted.
    #[serde(default)]
    pub require_watertight: Option<bool>,
    /// OpenUSD only: also write the joints, the grounded placements and each component's mass as
    /// OpenUSD physics, for a simulator. Default: false.
    #[serde(default)]
    pub physics: Option<bool>,
    /// OpenUSD only: what the file is for. `interchange` (for another CAD program: each body's
    /// exact shape beside its mesh, Z up) or `distribution` (for a viewer, such as AR Quick Look on
    /// an iPhone, or a game engine: meshes only, with the pictures shown on the model, a grey
    /// material on each body with no colour, Y up unless `physics` is written). `exact_brep` and
    /// `images` override what it holds. Default: interchange.
    #[serde(default)]
    pub purpose: Option<UsdPurpose>,
    /// OpenUSD only: write each body's exact shape (B-rep) beside its mesh. Default: from
    /// `purpose` (true for interchange, false for distribution).
    #[serde(default)]
    pub exact_brep: Option<bool>,
    /// OpenUSD physics only: leave each grounded placement free rather than fixed to the world, so
    /// a robot floats; its articulation stays rooted there. Default: false.
    #[serde(default)]
    pub floating_base: Option<bool>,
    /// OpenUSD physics only: write a `PhysicsScene` (gravity) into the file. An asset loaded into
    /// a simulator's own scene leaves it out (false). Default: true.
    #[serde(default)]
    pub physics_scene: Option<bool>,
    /// OpenUSD physics only: how motion links are written. `joints`: PhysX gear and
    /// rack-and-pinion joints beside the articulation, which Newton does not read; `mimic`: a mimic
    /// constraint on the follower joint (`PhysxMimicJointAPI`), inside the articulation, read by
    /// Newton and PhysX (a link whose driver has no limits, or whose joints are in different
    /// articulations, stays a joint, with a warning). Default: joints.
    #[serde(default)]
    pub couplings: Option<UsdCouplings>,
    /// OpenUSD physics only: how far past its leader's range a follower without limits of its own
    /// may move (degrees for a revolute follower, mm for a slider), so that the leader's limit
    /// stops the pair first. Default: 0.
    #[serde(default)]
    pub follower_margin: Option<f64>,
    /// OpenUSD physics only: a named joint origin (`joint.origin`) on a part placed in the design
    /// itself: that part's link is written about the origin's point (an IMU's, so the base's
    /// velocity is the one it measures), its axes kept; its meshes, mass and joint frames follow,
    /// so nothing moves in the world. Default: the part's own frame.
    #[serde(default)]
    pub base_frame: Option<String>,
    /// OpenUSD physics only: whether an articulation's links collide with each other
    /// (`physxArticulation:enabledSelfCollisions`). Default: not written, the simulator decides.
    #[serde(default)]
    pub self_collision: Option<bool>,
    /// OpenUSD physics only: read the written file again and say of each joint setting in
    /// `joint_settings` whether the file holds it: the same, another number, or none. It reads the
    /// file with SolidCraft's own reader and runs no simulator. Default: false.
    #[serde(default)]
    pub read_back: Option<bool>,
    /// OpenUSD only: `occurrence` names each placement as the design does (`Arm_1`); `component`
    /// names a component placed once after the component (`Arm`). Default: occurrence.
    #[serde(default)]
    pub link_names: Option<UsdLinkNames>,
    /// OpenUSD only: the saved render setup whose image textures a `.usdz` package holds.
    /// Default: none, each body written with its look.
    #[serde(default)]
    pub render_setup: Option<String>,
    /// STEP and IGES only: which program writes the file. Default: solidcraft, SolidCraft's own
    /// writers; cadmpeg writes it from the design through cadmpeg's neutral model (STEP AP242 with
    /// the components, IGES 5.3 with each body where the design shows it), with warnings for what
    /// it leaves out. Refused for the other formats.
    #[serde(default)]
    pub writer: Option<ExportWriter>,
    /// SDF and OpenUSD only: the model's name (OpenUSD: the root prim's). Default: the folder's
    /// name (SDF); the design's name (OpenUSD).
    #[serde(default)]
    pub name: Option<String>,
    /// SDF only: true for scenery Gazebo never moves, false gives the link its mass. Default: true.
    #[serde(default, rename = "static")]
    pub is_static: Option<bool>,
    /// SDF only: false writes `<gravity>false</gravity>` on every link. Default: true.
    #[serde(default)]
    pub gravity: Option<bool>,
    /// SDF only: how `model.sdf` names its meshes and images, `relative`, `model` (`model://`),
    /// `file` (`file://` and the model folder's full path) or `both` (`model.sdf` with `model://`
    /// and `model_file_uris.sdf` with `file://`). Default: relative.
    #[serde(default)]
    pub mesh_uris: Option<MeshUrisParam>,
    /// SDF only, older: true is `mesh_uris: model`, false `relative`; refused when it says
    /// otherwise than a given `mesh_uris`. Default: false.
    #[serde(default)]
    pub model_uris: Option<bool>,
    /// SDF with `kinematics` only: each closed body whose collision shape is Automatic collides as
    /// the box, cylinder or sphere that fits it best. Default: false, as its mesh.
    #[serde(default)]
    pub simple_collisions: Option<bool>,
    /// SDF only: write every link and joint of the assembly, not the one link the bodies make.
    /// Default: false.
    #[serde(default)]
    pub kinematics: Option<bool>,
    /// URDF, MJCF and SDF only: read the designs linked components name and put their links,
    /// joints, motion links, joint dynamics and physical overrides into the robot, in place of one
    /// welded block each (SDF: implies `kinematics`). Default: false.
    #[serde(default)]
    pub expand_linked: Option<bool>,
    /// URDF, MJCF and SDF only: the joint values the file is written at, `current` or `reference`
    /// (every joint at its zero, moved into its limits). Default: current.
    #[serde(default)]
    pub pose: Option<RobotPose>,
    /// MJCF only: the cable routes written as spatial tendons through a site at each anchor: true
    /// for every route, or a list of route names. Default: none.
    #[serde(default)]
    #[schemars(schema_with = "tendons_schema")]
    pub tendons: Option<Value>,
    /// STEP (SolidCraft's own writer) and OBJ only: add the design's provenance stamp to the STEP
    /// header's FILE_DESCRIPTION or leading OBJ `# solidcraft:` comments, for `file.verify_export`.
    /// Default: false; refused for the other formats.
    #[serde(default)]
    pub stamp: Option<bool>,
    /// STEP and IGES (SolidCraft's own writers) only: the curves of sketches to write beside the
    /// bodies, as `file.export_step` has it: true for every sketch the view shows, or the sketches
    /// by name or id. In IGES each sketch is one named group, where the design shows it. Default:
    /// false, no curves; refused for the other formats.
    #[serde(default)]
    pub sketch_curves: Option<SketchCurvesParam>,
    /// With `sketch_curves`: true writes the curves alone, without a body. Refused with a non-empty
    /// `bodies` and with `visible_only`. Default: false, the bodies too.
    #[serde(default)]
    pub sketch_curves_only: Option<bool>,
    /// The cosmetic threads to write as modelled threads in the file only (#24613): `none`, `all`,
    /// or a list of thread and hole feature names. The design keeps them cosmetic; a thread that
    /// cannot be modelled stays cosmetic in the file, with a warning. Refused for design JSON,
    /// which writes the design as it is. Default: none.
    #[serde(default)]
    #[schemars(schema_with = "model_threads_schema")]
    pub model_threads: Option<ModelThreads>,
    /// With `model_threads`: how far each thread modelled in the file moves away from its material,
    /// in mm per side, 0 or more, so a printed bolt and nut fit (#4087). A taper pipe thread, a
    /// thread too shallow for it and a tapped hole are written at their own size, with a warning.
    /// Default: 0.
    #[serde(default)]
    #[schemars(schema_with = "thread_clearance_schema")]
    pub thread_clearance: Option<f64>,
}

/// Which cosmetic threads a command writes modelled in the file ([`ExportParams::model_threads`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelThreads {
    /// Every cosmetic thread and tapped hole.
    All,
    /// The thread and hole features of these names.
    Named(Vec<String>),
}

pub(crate) fn model_threads_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"anyOf": [{"type": "null"}, {"enum": ["none", "all"]}, {"type": "array", "items": {"type": "string", "minLength": 1}}]})
}

pub(crate) fn thread_clearance_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "minimum": 0})
}

/// The threads a command writes modelled in the file it makes (#24613): which ones, and the
/// clearance they get there. The one reading of `model_threads` and `thread_clearance`, for every
/// command that takes them.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadsInFile {
    pub which: ModelThreads,
    /// Millimetres per side, 0 or more.
    pub clearance: f64,
}

impl ThreadsInFile {
    /// `None` when the file takes its threads as the design has them. A clearance on its own is
    /// refused: no thread would get it.
    pub(crate) fn read(which: Option<&Value>, clearance: Option<&Value>, format: Option<Format>) -> Result<Option<Self>, String> {
        let which = model_threads(which, format)?;
        let clearance = thread_clearance(clearance)?.unwrap_or(0.0);
        match which {
            Some(which) => Ok(Some(ThreadsInFile { which, clearance })),
            None if clearance > 0.0 => {
                Err("`thread_clearance` is for the threads modelled in the file: say which in `model_threads` (all, or a list of names)".into())
            }
            None => Ok(None),
        }
    }
}

/// `thread_clearance` as the commands read it: `null` is left out.
fn thread_clearance(value: Option<&Value>) -> Result<Option<f64>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64().filter(|c| c.is_finite() && *c >= 0.0) {
            Some(clearance) => Ok(Some(clearance)),
            None => Err(format!("`thread_clearance` must be a number of millimetres, 0 or more, not {v}")),
        },
    }
}

/// `model_threads` in a contract that reads its other keys by their types.
pub(crate) fn model_threads_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ModelThreads>, D::Error> {
    model_threads(Some(&Value::deserialize(d)?), None).map_err(refuse)
}

/// `thread_clearance` in a contract that reads its other keys by their types.
pub(crate) fn thread_clearance_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    thread_clearance(Some(&Value::deserialize(d)?)).map_err(refuse)
}

/// `model_threads` as the commands read it: `null` and `none` are left out.
pub(crate) fn model_threads(value: Option<&Value>, format: Option<Format>) -> Result<Option<ModelThreads>, String> {
    let which = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(v)) if v == "none" => return Ok(None),
        Some(Value::String(v)) if v == "all" => ModelThreads::All,
        Some(Value::Array(items)) => {
            let mut names = Vec::new();
            for item in items {
                match item.as_str().map(str::trim) {
                    Some(n) if !n.is_empty() => names.push(n.to_string()),
                    _ => return Err("`model_threads` lists thread or hole feature names, each a non-empty string".into()),
                }
            }
            ModelThreads::Named(names)
        }
        Some(v) => return Err(format!("`model_threads` must be none, all or a list of thread feature names, not {v}")),
    };
    if format == Some(Format::DESIGN) {
        return Err(
            "`model_threads` writes threads into a mesh or shape file; design JSON (and a copy of the design file) keeps the design as it is".into(),
        );
    }
    Ok(Some(which))
}

/// `expand_linked` and `pose` as the handler reads them, for the formats that take them: `null` is
/// left out.
fn robot_keys<E: serde::de::Error>(m: &Map<String, Value>) -> Result<(Option<bool>, Option<RobotPose>), E> {
    let pose = match m.get("pose") {
        None | Some(Value::Null) => None,
        Some(Value::String(v)) if v == "current" => Some(RobotPose::Current),
        Some(Value::String(v)) if v == "reference" => Some(RobotPose::Reference),
        Some(v) => return Err(refuse(format!("`pose` must be current or reference, not {v}"))),
    };
    let expand = match m.get("expand_linked") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(refuse("`expand_linked` must be true or false")),
    };
    Ok((expand, pose))
}

/// The refusal of `visible_only` with a list of `bodies` (#26619).
pub(crate) const VISIBLE_ONLY_WITH_BODIES: &str = "`visible_only` and `bodies` both choose the bodies; give one of them";

/// The refusal of `visible_only` for a format that does not take it.
pub(crate) const VISIBLE_ONLY_NOT_AVAILABLE: &str = "`visible_only` is not available for design JSON, URDF, MJCF and SDF: leave it out";

/// The formats `file.export` refuses `visible_only` for: design JSON, URDF and MJCF write the
/// complete design, and SDF its own model folder.
pub(crate) fn refuses_visible_only(format: Format) -> bool {
    !format.takes("visible_only")
}

fn export_required(schema: &mut Schema) {
    super::motion::require(schema, "path");
}

/// `stamp` as `file.export` reads it: STEP (with SolidCraft's own writer) and OBJ only.
pub(crate) fn step_stamp(value: Option<&Value>, format: Format, writer: Option<ExportWriter>) -> Result<Option<bool>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(false)) => Ok(Some(false)),
        Some(Value::Bool(true)) if format.takes("stamp") && writer != Some(ExportWriter::Cadmpeg) => Ok(Some(true)),
        Some(Value::Bool(true)) if format.takes("stamp") => Err("`stamp` is for SolidCraft's own STEP writer, not cadmpeg's".into()),
        Some(Value::Bool(true)) => Err("`stamp` is for STEP and OBJ exports here; a drawing's PDF, SVG and PNG take it in drawing.export".into()),
        Some(_) => Err("`stamp` must be true or false".into()),
    }
}

/// The handler's own message for a key, whole.
fn refuse<E: serde::de::Error>(message: impl std::fmt::Display) -> E {
    E::custom(whole(message))
}

/// A key the handler reads as text (`str_`): any other value but `null` is refused, where the
/// handler would read it as left out.
fn text<E: serde::de::Error>(m: &Map<String, Value>, key: &str) -> Result<Option<String>, E> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(E::custom(format!("`{key}` must be text"))),
    }
}

/// A key the handler reads as true or false: `null` is left out, anything else refused.
fn flag<E: serde::de::Error>(m: &Map<String, Value>, key: &str) -> Result<Option<bool>, E> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(E::custom(format!("`{key}` must be true or false"))),
    }
}

/// `quality` as the handler reads it (`MeshQuality::from_name`): `null` is left out.
fn quality<E: serde::de::Error>(m: &Map<String, Value>) -> Result<Option<MeshQualityParam>, E> {
    Ok(match m.get("quality") {
        None | Some(Value::Null) => None,
        Some(v) => Some(match v.as_str().and_then(solidcraft_io::MeshQuality::from_name) {
            Some(solidcraft_io::MeshQuality::Standard) => MeshQualityParam::Standard,
            Some(solidcraft_io::MeshQuality::Fine) => MeshQualityParam::Fine,
            Some(solidcraft_io::MeshQuality::Finest) => MeshQualityParam::Finest,
            // `from_name` gives no chord: that is `chord`'s.
            Some(solidcraft_io::MeshQuality::Chord(_)) | None => {
                return Err(refuse(format!("`quality` must be standard, fine or finest, not {v}")));
            }
        }),
    })
}

/// `chord` as the handler reads it (`MeshQuality::from_chord`), with its message.
fn chord_value<E: serde::de::Error>(v: &Value) -> Result<Option<f64>, E> {
    match v {
        Value::Null => Ok(None),
        _ => match v.as_f64().and_then(solidcraft_io::MeshQuality::from_chord) {
            Some(_) => Ok(v.as_f64()),
            None => Err(refuse(format!("`chord` must be a number of mm from {} to {}, not {v}", solidcraft_io::MIN_CHORD, solidcraft_io::MAX_CHORD))),
        },
    }
}

/// `chord` of a command whose contract derives its reading: `null` is left out.
pub(super) fn chord_mm<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    chord_value(&Value::deserialize(d)?)
}

pub(super) fn chord_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "minimum": solidcraft_io::MIN_CHORD, "maximum": solidcraft_io::MAX_CHORD})
}

/// `quality` and `chord` as the handler reads them (`mesh_quality`): one of them at most.
fn quality_or_chord<E: serde::de::Error>(m: &Map<String, Value>) -> Result<(Option<MeshQualityParam>, Option<f64>), E> {
    let chord = match m.get("chord") {
        None => None,
        Some(v) => chord_value::<E>(v)?,
    };
    if chord.is_some() && !matches!(m.get("quality"), None | Some(Value::Null)) {
        return Err(refuse("give `quality` or `chord`, not both: `chord` sets the tolerance `quality` would"));
    }
    Ok((if chord.is_some() { None } else { quality::<E>(m)? }, chord))
}

/// `bodies` as the handler reads it (`params::string_list`), with its messages: `null` is left out.
fn names<E: serde::de::Error>(m: &Map<String, Value>) -> Result<Option<StringList>, E> {
    match m.get("bodies") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let p = Value::Object(Map::from_iter([("bodies".to_string(), v.clone())]));
            match crate::params::string_list("file.export", &p, "bodies") {
                Ok(list) => Ok(Some(StringList(list))),
                Err(crate::EngineError::BadParams { msg, .. }) => Err(refuse(msg)),
                Err(e) => Err(refuse(e)),
            }
        }
    }
}

impl<'de> Deserialize<'de> for ExportParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = Map::<String, Value>::deserialize(d)?;
        let mut out = ExportParams {
            path: None,
            format: None,
            options: None,
            overwrite: None,
            bodies: None,
            visible_only: None,
            quality: None,
            chord: None,
            objects: None,
            mesh_prefix: None,
            effort: None,
            velocity: None,
            images: None,
            lay_on_print_faces: None,
            side_by_side: None,
            flat_faces: None,
            curved_faces: None,
            face_ids: None,
            hierarchy: None,
            instance_suffix: None,
            solids: None,
            units: None,
            named_selections: None,
            face_names: solidcraft_io::FaceNames::new(),
            unnamed_solid: None,
            require_named_faces: None,
            feature_edges: None,
            require_watertight: None,
            physics: None,
            render_setup: None,
            purpose: None,
            exact_brep: None,
            floating_base: None,
            physics_scene: None,
            couplings: None,
            follower_margin: None,
            link_names: None,
            self_collision: None,
            read_back: None,
            base_frame: None,
            writer: None,
            name: None,
            is_static: None,
            gravity: None,
            mesh_uris: None,
            model_uris: None,
            simple_collisions: None,
            mimic: None,
            place_meshes: None,
            kinematics: None,
            expand_linked: None,
            pose: None,
            tendons: None,
            stamp: None,
            sketch_curves: None,
            sketch_curves_only: None,
            model_threads: None,
            thread_clearance: None,
        };
        // The handler reads `path` first and refuses anything but a name it can write to; the
        // other keys are read only once it has one, and the format is known.
        out.path = match m.get("path") {
            None => return Ok(out),
            Some(Value::String(s)) if !s.trim().is_empty() && s.len() < 4096 => Some(s.clone()),
            Some(_) => return Err(refuse::<D::Error>("`path` is required")),
        };
        out.format = text::<D::Error>(&m, "format")?;
        out.overwrite = flag::<D::Error>(&m, "overwrite")?;
        out.options = match m.get("options") {
            None | Some(Value::Null) => None,
            Some(Value::Object(options)) => Some(options.clone()),
            Some(_) => return Err(refuse("`options` must be an object")),
        };
        let Some(format) = out.format.as_deref().or(out.path.as_deref()).and_then(|n| Format::from_name(n).ok()) else {
            // The handler refuses a format it does not know before it reads anything else.
            return Ok(out);
        };
        out.bodies = names::<D::Error>(&m)?;
        out.visible_only = flag::<D::Error>(&m, "visible_only")?;
        if out.visible_only == Some(true) {
            if out.bodies.as_ref().is_some_and(|b| !b.0.is_empty()) {
                return Err(refuse(VISIBLE_ONLY_WITH_BODIES));
            }
            if refuses_visible_only(format) {
                return Err(refuse(VISIBLE_ONLY_NOT_AVAILABLE));
            }
        }
        // a dotted `format` may name an installed exporter (`smp.json`), which the handler resolves
        // first; only it can tell that from a design JSON, so the restriction is left to it
        let dotted = out.format.as_deref().is_some_and(|f| f.contains('.'));
        if let Some(threads) =
            ThreadsInFile::read(m.get("model_threads"), m.get("thread_clearance"), (!dotted).then_some(format)).map_err(refuse::<D::Error>)?
        {
            (out.model_threads, out.thread_clearance) = (Some(threads.which), Some(threads.clearance));
        }
        // `solids`, `units` and face-grouping options are checked for every format, so URDF, SDF
        // and binary STL refuse unsupported options rather than dropping them.
        out.solids = export_solids(m.get("solids"), format).map_err(refuse::<D::Error>)?;
        out.units = export_mesh_units(m.get("units"), Some(format)).map_err(refuse::<D::Error>)?;
        out.named_selections = export_named_selections(m.get("named_selections"), Some(format)).map_err(refuse::<D::Error>)?;
        out.face_names = export_face_names(m.get("face_names"), format).map_err(refuse::<D::Error>)?;
        out.unnamed_solid = export_unnamed_solid(m.get("unnamed_solid"), format).map_err(refuse::<D::Error>)?;
        out.require_named_faces = export_require_named_faces(m.get("require_named_faces"), format).map_err(refuse::<D::Error>)?;
        out.feature_edges = export_feature_edges(m.get("feature_edges"), format).map_err(refuse::<D::Error>)?;
        out.require_watertight = export_require_watertight(m.get("require_watertight"), format).map_err(refuse::<D::Error>)?;
        // Read before URDF and SDF read their own keys, as the handler reads it.
        out.physics = match m.get("physics") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(false)) => Some(false),
            Some(Value::Bool(true)) if format.takes("physics") => Some(true),
            Some(Value::Bool(true)) => {
                return Err(refuse("`physics` is for OpenUSD: URDF and SDF always write their joints and masses, and the other formats hold none"));
            }
            Some(_) => return Err(refuse("`physics` must be true or false")),
        };
        out.render_setup = match m.get("render_setup") {
            None | Some(Value::Null) => None,
            Some(Value::String(n)) if format.takes("render_setup") && !n.trim().is_empty() => Some(n.clone()),
            Some(Value::String(_)) if format.takes("render_setup") => return Err(refuse("`render_setup` must name a render setup")),
            Some(Value::String(_)) => return Err(refuse("`render_setup` is for OpenUSD: other formats written here hold no image textures")),
            Some(_) => return Err(refuse("`render_setup` must be the name of a render setup")),
        };
        // Read before URDF and SDF return, so neither takes an OpenUSD option silently.
        out.purpose = usd_purpose(m.get("purpose"), format).map_err(refuse::<D::Error>)?;
        out.exact_brep = match m.get("exact_brep") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) if format.takes("exact_brep") => Some(*b),
            Some(Value::Bool(_)) => return Err(refuse("`exact_brep` is for OpenUSD: other formats written here choose their own")),
            Some(_) => return Err(refuse("`exact_brep` must be true or false")),
        };
        // OpenUSD's simulation keys, which the handler checks against `physics` and the format.
        let usd_key = |key: &str| {
            m.get(key)
                .filter(|v| !v.is_null())
                .map(|v| format.takes(key).then_some(v).ok_or_else(|| refuse::<D::Error>(format!("`{key}` is for OpenUSD"))))
                .transpose()
        };
        let usd_flag = |key: &str| -> Result<Option<bool>, D::Error> {
            usd_key(key)?.map(|v| v.as_bool().ok_or_else(|| refuse(format!("`{key}` must be true or false")))).transpose()
        };
        out.floating_base = usd_flag("floating_base")?;
        out.physics_scene = usd_flag("physics_scene")?;
        out.self_collision = usd_flag("self_collision")?;
        out.read_back = usd_flag("read_back")?;
        out.base_frame = usd_key("base_frame")?
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| refuse("`base_frame` must name a joint origin")))
            .transpose()?;
        out.couplings =
            usd_key("couplings")?.map(|v| UsdCouplings::deserialize(v).map_err(|_| refuse("`couplings` must be mimic or joints"))).transpose()?;
        out.follower_margin = usd_key("follower_margin")?
            .map(|v| {
                v.as_f64()
                    .filter(|m| m.is_finite() && (0.0..=360.0).contains(m))
                    .ok_or_else(|| refuse("`follower_margin` must be a number from 0 to 360"))
            })
            .transpose()?;
        out.link_names = usd_key("link_names")?
            .map(|v| UsdLinkNames::deserialize(v).map_err(|_| refuse("`link_names` must be occurrence or component")))
            .transpose()?;
        out.writer = export_writer(m.get("writer"), format).map_err(refuse::<D::Error>)?;
        out.stamp = step_stamp(m.get("stamp"), format, out.writer).map_err(refuse::<D::Error>)?;
        let curves = sketch_curves(m.get("sketch_curves"), format, out.writer).map_err(refuse::<D::Error>)?;
        let bodies_chosen = out.visible_only == Some(true) || out.bodies.as_ref().is_some_and(|b| !b.0.is_empty());
        let alone = curves_alone(m.get("sketch_curves_only"), curves.is_some(), bodies_chosen).map_err(refuse::<D::Error>)?;
        out.sketch_curves_only = alone.then_some(true);
        out.sketch_curves = curves.map(|asked| SketchCurvesParam(Some(asked)));
        // Read before MJCF, URDF and SDF return, so none of them takes `chord` silently, as the
        // handler refuses it for them.
        out.curved_faces = match m.get("curved_faces") {
            None | Some(Value::Null) => None,
            Some(Value::String(v)) if v == "shaped" => Some(CurvedFacesParam::Shaped),
            Some(Value::String(v)) if v == "chord" && format.takes("flat_faces") => Some(CurvedFacesParam::Chord),
            Some(Value::String(v)) if v == "chord" => {
                return Err(refuse("`curved_faces: chord` is for STL, 3MF and OBJ: the other formats do not write this mesh"));
            }
            Some(v) => return Err(refuse(format!("`curved_faces` must be shaped or chord, not {v}"))),
        };
        if format == Format::MJCF {
            // MJCF reads the robot keys and `tendons` alone; `quality` and `objects` are not read.
            (out.expand_linked, out.pose) = robot_keys::<D::Error>(&m)?;
            out.tendons = m.get("tendons").filter(|v| !v.is_null()).cloned();
            return Ok(out);
        }
        if format == Format::URDF {
            // URDF reads its own keys and `quality` or `chord`; `objects` is not read.
            (out.quality, out.chord) = quality_or_chord::<D::Error>(&m)?;
            out.mesh_prefix = text::<D::Error>(&m, "mesh_prefix")?;
            let positive = |key: &str| -> Result<Option<f64>, D::Error> {
                match m.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => v
                        .as_f64()
                        .filter(|x| x.is_finite() && x.abs() < 1e9 && *x > 0.0)
                        .map(Some)
                        .ok_or_else(|| refuse(format!("`{key}` must be a positive number"))),
                }
            };
            out.effort = positive("effort")?;
            out.velocity = positive("velocity")?;
            out.images = match m.get("images") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_bool().ok_or_else(|| refuse::<D::Error>("`images` must be true or false"))?),
            };
            out.mimic = match m.get("mimic") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(b)) => Some(*b),
                Some(_) => return Err(refuse::<D::Error>("`mimic` must be true or false")),
            };
            out.place_meshes = match m.get("place_meshes") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(b)) => Some(*b),
                Some(_) => return Err(refuse::<D::Error>("`place_meshes` must be true or false")),
            };
            (out.expand_linked, out.pose) = robot_keys::<D::Error>(&m)?;
            return Ok(out);
        }
        (out.quality, out.chord) = quality_or_chord::<D::Error>(&m)?;
        if format == Format::SDF {
            // SDF reads its own keys and `quality`; `objects`, `lay_on_print_faces` and
            // `side_by_side` are not read.
            out.name = text::<D::Error>(&m, "name")?;
            out.is_static = flag::<D::Error>(&m, "static")?;
            out.gravity = flag::<D::Error>(&m, "gravity")?;
            out.mesh_uris = match m.get("mesh_uris") {
                None | Some(Value::Null) => None,
                Some(Value::String(v)) if v == "relative" => Some(MeshUrisParam::Relative),
                Some(Value::String(v)) if v == "model" => Some(MeshUrisParam::Model),
                Some(Value::String(v)) if v == "file" => Some(MeshUrisParam::File),
                Some(Value::String(v)) if v == "both" => Some(MeshUrisParam::Both),
                Some(v) => return Err(refuse::<D::Error>(format!("`mesh_uris` must be relative, model, file or both, not {v}"))),
            };
            out.model_uris = flag::<D::Error>(&m, "model_uris")?;
            out.simple_collisions = flag::<D::Error>(&m, "simple_collisions")?;
            out.kinematics = flag::<D::Error>(&m, "kinematics")?;
            (out.expand_linked, out.pose) = robot_keys::<D::Error>(&m)?;
            return Ok(out);
        }
        // `mesh_prefix`, `effort`, `velocity` and SDF's keys are not read for the other formats.
        out.objects = match m.get("objects") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_str() {
                Some("body") => Some(ObjectsParam::Body),
                Some("component") if format.takes("objects") => Some(ObjectsParam::Component),
                Some("component") => return Err(refuse("`objects: component` is for 3MF: other formats have no parts")),
                _ => return Err(refuse(format!("`objects` must be body or component, not {v}"))),
            },
        };
        if format.takes("name") {
            // The root prim's name.
            out.name = text::<D::Error>(&m, "name")?;
        }
        if format.takes("images") {
            out.images = match m.get("images") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_bool().ok_or_else(|| refuse::<D::Error>("`images` must be true or false"))?),
            };
        }
        out.lay_on_print_faces = for_print_flag(m.get("lay_on_print_faces"), "lay_on_print_faces", format).map_err(refuse::<D::Error>)?;
        out.side_by_side = for_print_flag(m.get("side_by_side"), "side_by_side", format).map_err(refuse::<D::Error>)?;
        out.flat_faces = match m.get("flat_faces") {
            None | Some(Value::Null) => None,
            Some(Value::String(v)) if v == "shaped" => Some(FlatFacesParam::Shaped),
            Some(Value::String(v)) if v == "compact" && format.takes("flat_faces") => Some(FlatFacesParam::Compact),
            Some(Value::String(v)) if v == "compact" => {
                return Err(refuse("`flat_faces: compact` is for STL, 3MF and OBJ: the other formats do not write this mesh"));
            }
            Some(v) => return Err(refuse(format!("`flat_faces` must be shaped or compact, not {v}"))),
        };
        let asked = face_ids(m.get("face_ids"), format.takes("face_ids")).map_err(refuse::<D::Error>)?;
        out.face_ids = m.get("face_ids").filter(|v| !v.is_null()).map(|_| asked);
        out.hierarchy = match m.get("hierarchy") {
            _ if !format.takes("hierarchy") => None,
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(refuse("`hierarchy` must be true or false")),
        };
        out.instance_suffix = match m.get("instance_suffix") {
            _ if !format.takes("instance_suffix") => None,
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(refuse("`instance_suffix` must be true or false")),
        };
        Ok(out)
    }
}

/// One solid (`solid <name>`) or OBJ group (`g <name>`) written by a face-grouped mesh export.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct SolidGroupReport {
    /// Sanitized token written in `g <name>` (OBJ) or `solid <name>` (ASCII STL).
    pub name: String,
    /// Original logical label before token sanitization.
    pub label: String,
    /// True when this group holds faces left unnamed by `named_selections` and `face_names`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unnamed: bool,
    /// Count of B-rep faces (or mesh-body face slots) assigned to this group.
    pub faces: usize,
    /// Count of welded triangles written in this group.
    pub triangles: usize,
    /// Sum of exported facet areas in squared output length units (`units²`, e.g. `m²` when `units: "m"`).
    pub mesh_area: f64,
    /// Exact integrated B-rep surface area in squared output length units (`None` if any body is a mesh body).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_area: Option<f64>,
}

/// `lay_on_print_faces` or `side_by_side` (`key`) as a call gave it: only the formats that are printed,
/// STL and 3MF, take true.
pub(crate) fn for_print_flag(given: Option<&Value>, key: &str, format: Format) -> Result<Option<bool>, String> {
    match given {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(true)) if !format.takes(key) => Err(format!("`{key}` is for STL and 3MF: other formats are not printed")),
        Some(Value::Bool(given)) => Ok(Some(*given)),
        Some(_) => Err(format!("`{key}` must be true or false")),
    }
}

/// Per-body mesh closure counts at an export format's coordinate precision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MeshTopologyReport {
    /// Name of the exported body.
    pub body: String,
    /// True when the welded mesh has at least one surviving triangle and zero open, non-manifold,
    /// or inverted-winding edges.
    pub watertight: bool,
    /// Edges used by a single triangle (holes or unsealed sheet boundaries).
    pub open_edges: usize,
    /// Edges shared by more than two triangles (non-manifold).
    pub non_manifold_edges: usize,
    /// Edges shared by two triangles facing opposite ways (inverted winding).
    pub inverted_edges: usize,
}

/// What `file.export_step`, `file.export_stl`, `file.export_3mf` and `file.export_obj` return.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct ExportResult {
    /// The file written.
    pub path: String,
    /// Its size in bytes.
    pub bytes: usize,
    /// The format written: Step, StlBinary, ThreeMf or Obj (and for `file.export` and
    /// `file.save_mesh` also StlAscii or ThreeMfTagged, and for `file.export` also Design, Glb, Usd
    /// and Rhino).
    pub format: String,
    /// OBJ only: every file written, the material library first and the mesh file last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// STEP, STL and OBJ with `units`: the length unit the file is written in (`mm`, `cm`, `m`, `in` or `ft`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    /// ASCII STL and OBJ with `solids: "face"` or `solids: "named"`: each solid or group written, with its facet count and area.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub solid_groups: Vec<SolidGroupReport>,
    /// OBJ with `feature_edges: true`: count of Wavefront OBJ `l` feature-edge segments written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_edges: Option<usize>,
    /// STL, OBJ and 3MF when `require_watertight` is given: per-body watertightness and edge-defect counts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mesh_topology: Vec<MeshTopologyReport>,
    /// With `lay_on_print_faces` or `side_by_side` only: the bodies that were written laid on their
    /// print face.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub print_faces: Vec<String>,
    /// With `side_by_side` only: how the parts were laid out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_by_side: Option<Box<super::print_face::SideBySide>>,
    /// Bodies that could not be meshed and were skipped in the export (#18780).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// STL, OBJ and 3MF: a warning for each face the mesh path left short of its smallest angle
    /// or chord tolerance (and each edge whose sampling stopped off it), led by its body's name.
    /// With `lay_on_print_faces` or `side_by_side`, also one for each body that has a print face but
    /// was written as it lies, and for each part that was not laid out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// STEP or OBJ with `stamp: true`: the provenance stamp the file carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<super::export_stamp::StampReport>,
    /// STEP with `ap242_edition`: the edition the file declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<StepEditionParam>")]
    pub ap242_edition: Option<u8>,
    /// STEP with `pmi: true`: the semantic PMI written and what was not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmi: Option<PmiWritten>,
    /// `file.export` with `model_threads`: how many thread features were modelled in the copy the
    /// file is written from, those on bodies `bodies` leaves out included (a thread does not always
    /// record its body).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelled_threads: Option<usize>,
    /// `file.export` of OpenUSD with `physics: true`, when it writes the physics: the saved settings
    /// of the joints and where the file holds each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint_settings: Option<Box<super::joint_settings::JointSettingsReport>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `file.export_step` returns.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum StepExportResult {
    // Boxed: the reply for a file is far larger than a dry run's (clippy::large_enum_variant).
    /// The file written.
    Written(Box<ExportResult>),
    /// With `dry_run`: what the file would hold.
    DryRun(StepDryRun),
}

/// What `file.export_step` with `dry_run: true` returns: the export's reply without a file.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StepDryRun {
    /// Always true: no file was written.
    pub dry_run: bool,
    /// Always Step.
    pub format: String,
    /// The semantic PMI the file would hold and what it would leave out, as the export's reply says it.
    pub pmi: PmiWritten,
    /// Bodies the file would leave out: mesh bodies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// A line for each body left out, with why. What the export finds while it writes is not here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// With `ap242_edition`: the edition the file would declare.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ap242_edition: Option<u8>,
    /// With `units`: the unit the file would state its lengths in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `file.export_urdf` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UrdfExportResult {
    /// The `.urdf` file written.
    pub path: String,
    /// Always Urdf.
    pub format: String,
    /// Every file written, the meshes first and the `.urdf` last.
    pub files: Vec<String>,
    /// How many links the robot has.
    pub links: usize,
    /// How many joints the robot has.
    pub joints: usize,
    /// What the export could not carry over as it is in the design.
    pub warnings: Vec<String>,
    /// The joints that came out of expanded linked designs, the joints left out with their
    /// reasons, and the components held as one welded block. Only when the call gave
    /// `expand_linked` or `pose`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<RobotExportReport>,
    /// `file.export` with `model_threads`: how many thread features were modelled in the copy the
    /// files are written from (the same count as the other formats' replies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelled_threads: Option<usize>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `file.export_mjcf` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MjcfExportResult {
    /// The `.xml` file written.
    pub path: String,
    /// Always Mjcf.
    pub format: String,
    /// Every file written, the meshes first and the `.xml` last.
    pub files: Vec<String>,
    /// How many bodies (not counting the world), joints and equality constraints the model has.
    pub bodies: usize,
    pub joints: usize,
    pub equalities: usize,
    /// What the export could not carry over as it is in the design.
    pub warnings: Vec<String>,
    /// The joints that came out of expanded linked designs, the joints left out with their
    /// reasons (a loop MJCF holds as a constraint is not one), and the components held as one
    /// welded block. Only when the call gave `expand_linked` or `pose`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<RobotExportReport>,
    /// `file.export` with `model_threads`: how many thread features were modelled in the copy the
    /// files are written from (the same count as the other formats' replies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelled_threads: Option<usize>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `file.export_sdf` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SdfExportResult {
    /// The model folder written.
    pub path: String,
    /// Always Sdf.
    pub format: String,
    /// The model's name.
    pub name: String,
    /// Every file written, the meshes and images first, `model.config` and `model.sdf` last.
    pub files: Vec<String>,
    /// How many bodies and decals the model draws.
    pub bodies: usize,
    pub decals: usize,
    /// What the export could not carry over as it is in the design.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// With `kinematics` or `expand_linked`: how many links the model has (`bodies` counts those
    /// with a mesh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<usize>,
    /// With `kinematics` or `expand_linked`: how many joints the model has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joints: Option<usize>,
    /// `file.export` with `model_threads`: how many thread features were modelled in the copy the
    /// files are written from (the same count as the other formats' replies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelled_threads: Option<usize>,
    /// With `kinematics` or `expand_linked`: the joints that came out of expanded linked designs,
    /// the joints left out with their reasons, and the components held as one welded block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<RobotExportReport>,
}

/// A file path as the open command reads it: text that is not blank and shorter than 4096 bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenPath(pub String);

impl<'de> Deserialize<'de> for OpenPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if crate::cmd::usable_path(&s) => Ok(OpenPath(s)),
            _ => Err(D::Error::custom(whole("`path` is required"))),
        }
    }
}

impl JsonSchema for OpenPath {
    fn schema_name() -> Cow<'static, str> {
        "OpenPath".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A file path: text with a character that is not white space, under 4096 bytes long (the schema's maxLength counts characters).",
            "type": "string",
            "minLength": 1,
            "maxLength": 4095,
            "pattern": not_blank_pattern()
        })
    }
}

/// Which way is up in a STEP, IGES, FreeCAD, Rhino or glTF file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpParam(pub bool);

impl<'de> Deserialize<'de> for UpParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::up_form(&Value::deserialize(d)?).map(UpParam).ok_or_else(|| D::Error::custom(whole(crate::cmd::UP_MESSAGE)))
    }
}

impl JsonSchema for UpParam {
    fn schema_name() -> Cow<'static, str> {
        "UpParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "z keeps the file's axes (the default); y says the file has Y up, so what it brings is turned a quarter turn about X, its Y becoming Z. Matching ignores case and surrounding spaces.",
            "type": "string",
            "enum": ["z", "y"]
        })
    }
}

/// What the bodies of a STEP, IGES, FreeCAD or Rhino file are named after.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NamesParam(pub solidcraft_io::StepNames);

impl<'de> Deserialize<'de> for NamesParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::names_form(&Value::deserialize(d)?).map(NamesParam).ok_or_else(|| D::Error::custom(whole(crate::cmd::NAMES_MESSAGE)))
    }
}

impl JsonSchema for NamesParam {
    fn schema_name() -> Cow<'static, str> {
        "NamesParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "auto (the default) keeps meaningful solid names and replaces placeholders with the nearest named product, else the instance's; solid is the solid's own name; product the part's name; instance the occurrence's name, else the product's. Matching ignores case and surrounding spaces.",
            "type": "string",
            "enum": ["auto", "solid", "product", "instance"]
        })
    }
}

/// The length unit of a point cloud file.
#[derive(Clone, Debug, PartialEq)]
pub struct CloudUnits(pub String);

impl<'de> Deserialize<'de> for CloudUnits {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let words = UNITS.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
        match Value::deserialize(d)? {
            Value::String(u) if UNITS.iter().any(|(name, _)| name.eq_ignore_ascii_case(&u)) => Ok(CloudUnits(u)),
            Value::String(u) => Err(D::Error::custom(format!("must be one of {words} (not `{u}`)"))),
            _ => Err(D::Error::custom(format!("must be one of {words}"))),
        }
    }
}

impl JsonSchema for CloudUnits {
    fn schema_name() -> Cow<'static, str> {
        "CloudUnits".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let words: Vec<&str> = UNITS.iter().map(|(name, _)| *name).collect();
        json_schema!({
            "description": "The file's length unit. Matching ignores case.",
            "type": "string",
            "enum": words
        })
    }
}

/// The most points of a point cloud file kept: a whole number from 1 to the limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaxPoints(pub u64);

impl<'de> Deserialize<'de> for MaxPoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)?.as_u64() {
            Some(n) if (1..=MAX_POINTS as u64).contains(&n) => Ok(MaxPoints(n)),
            _ => Err(D::Error::custom(format!("must be a whole number from 1 to {MAX_POINTS}"))),
        }
    }
}

impl JsonSchema for MaxPoints {
    fn schema_name() -> Cow<'static, str> {
        "MaxPoints".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Most points kept; a larger file is thinned evenly.",
            "type": "integer",
            "minimum": 1,
            "maximum": MAX_POINTS
        })
    }
}

/// `history` of `doc.open`: rebuild a FreeCAD file's sketches and features, or bring in only
/// its solids.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HistoryParam {
    /// The file's sketches and features, when every one rebuilds and they build what the file
    /// holds; otherwise the solids come in with a warning.
    Features,
    /// Only the file's solids, as one Import feature.
    Solids,
}

/// `reader` of `doc.open` and `file.insert_step`: which reader reads a STEP, IGES, FreeCAD or
/// Rhino file, `solidcraft` (SolidCraft's own STEP or IGES reader, which keeps the STEP text; a
/// FreeCAD or Rhino file restated as STEP by cadmpeg's writer first) or `cadmpeg` (cadmpeg's
/// model read straight into B-rep records: a STEP or IGES file decoded by cadmpeg's STEP or IGES
/// decoder), read as the handler reads it.
#[derive(Clone, Copy, Debug)]
pub struct ReaderParam(pub solidcraft_io::StepReader);

impl<'de> Deserialize<'de> for ReaderParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_str()
            .and_then(solidcraft_io::StepReader::parse)
            .map(ReaderParam)
            .ok_or_else(|| D::Error::custom(whole(crate::cmd::READER_MESSAGE)))
    }
}

impl JsonSchema for ReaderParam {
    fn schema_name() -> Cow<'static, str> {
        "ReaderParam".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "solidcraft (the default) is SolidCraft's own STEP or IGES reader, which keeps the STEP text (an IGES file is restated as STEP; a FreeCAD or Rhino file is restated as STEP by cadmpeg's STEP writer first); cadmpeg reads cadmpeg's model straight into B-rep records, with no STEP text in between (a STEP or IGES file decoded by cadmpeg's STEP or IGES decoder), to compare the two. A Creo file is always read by cadmpeg straight into B-rep records. Matching ignores case and surrounding spaces.",
            "type": "string",
            "enum": ["solidcraft", "cadmpeg"]
        })
    }
}

fn linked_bodies_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": ["all", "folder"]})
}

/// The names of the KiCad board options `doc.open` takes (for a `.kicad_pcb` or `.kicad_pro`
/// file), in the order [`kicad_open_properties`] lists them.
pub const KICAD_OPEN_OPTIONS: &[&str] =
    &["thickness", "components", "copper", "silkscreen", "stackup", "holes", "color", "representation", "component_bodies", "solder_mask"];

/// The KiCad board options of `doc.open` as JSON Schema properties. `OpenParams` publishes these
/// and the MCP `open` tool lists the same ones, so the two cannot name or describe them apart.
pub fn kicad_open_properties() -> Map<String, Value> {
    let Value::Object(properties) = serde_json::json!({
        "thickness": {"type": "number", "exclusiveMinimum": 0, "maximum": 1000, "description": "KiCad board only: the board's thickness in mm, instead of the one the board states"},
        "components": {"type": "boolean", "description": "KiCad board only: bring in the components' 3D models (default true). A model is read from the board's folder or from KiCad's own 3D model library (KICAD<n>_3DMODEL_DIR); the warnings name each model that could not be read and why"},
        "copper": {
            "anyOf": [{"type": "string", "enum": ["none", "overlay", "mesh"]}, {"type": "boolean"}],
            "description": "KiCad board only: overlay (default: flat copper just above the board), none (leave the traces out) or mesh (modelled with thickness; true also means mesh, false none). Pads are included whenever copper is enabled",
        },
        "solder_mask": {
            "type": "string",
            "enum": ["none", "mesh"],
            "description": "KiCad board only: none (default) or mesh (front and back solder mask with pad, via and graphic openings)",
        },
        "silkscreen": {"type": "boolean", "description": "KiCad board only: the silkscreen shapes and text (default true)"},
        "stackup": {"type": "string", "enum": ["off", "exact"], "description": "KiCad board only: exact uses complete setup stackup dimensions; off preserves general thickness (default). Invalid stackups warn and fall back. Explicit thickness overrides the body span."},
        "component_bodies": {"type": "string", "enum": ["mesh", "solid"], "description": "KiCad STEP component models: mesh (default) or exact solid bodies; VRML stays mesh"},
        "holes": {
            "type": "string",
            "enum": ["none", "mounting", "pads", "all"],
            "description": "KiCad board only: which drilled holes come in: mounting (default: unplated holes and MountingHole footprints), pads (adds through-hole pads), all (adds vias) or none. A hole that reaches the board's edge or a cutout is always kept",
        },
        "color": {
            "anyOf": [
                {"type": "string", "description": "#rrggbb"},
                {"type": "array", "items": {"type": "integer", "minimum": 0, "maximum": 255}, "minItems": 3, "maxItems": 3},
            ],
            "description": "KiCad board only: the board substrate's colour, \"#rrggbb\" or [r, g, b] with values 0-255",
        },
        "representation": {"type": "string", "description": "KiCad board only: brep (the default: the board as a solid whose faces and edges can be picked) or mesh (the board as a mesh body)"},
    }) else {
        return Map::new();
    };
    properties
}

/// One KiCad board option's schema, for the field of `OpenParams` that carries it.
fn kicad_option_schema(name: &str) -> Schema {
    kicad_open_properties().remove(name).and_then(|v| Schema::try_from(v).ok()).unwrap_or_else(|| Schema::from(true))
}
fn kicad_thickness_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("thickness")
}
fn kicad_components_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("components")
}
fn kicad_copper_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("copper")
}
fn kicad_solder_mask_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("solder_mask")
}
fn kicad_silkscreen_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("silkscreen")
}
fn kicad_stackup_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("stackup")
}
fn kicad_component_bodies_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("component_bodies")
}
fn kicad_holes_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("holes")
}
fn kicad_color_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("color")
}
fn kicad_representation_schema(_: &mut SchemaGenerator) -> Schema {
    kicad_option_schema("representation")
}

/// Open a file as the design: a SolidCraft design (`.sc`, or a `.solidcraft` design from an
/// earlier release), a `.dxf` or `.svg` drawing (a new, unsaved design with an XY sketch, with
/// the units and defaults of `sketch.insert_dxf` and `sketch.insert_svg`), a STEP, IGES,
/// FreeCAD, Rhino, 3MF, STL, OBJ, SprutCAM OSD or glTF file (a new design holding the file as a component
/// named after it, as `file.insert_step` and `file.insert_mesh` make), or a `.ply`, `.pcd`,
/// `.e57`, `.xyz`, `.pts` or `.asc` point cloud (a new design holding it, as `pointcloud.insert`
/// makes). The open design is replaced, unless it is not empty: the window opens the file in a
/// tab of its own then, and `new_tab` requests one even for an empty design. When the
/// window reuses an existing tab the reply says `already_open: true`, `reloaded: false`,
/// and whether the tab has unsaved changes (`dirty`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OpenParams {
    /// The file to open; the kind of file is read from its extension.
    pub path: OpenPath,
    /// For an SVG opened with SolidCraft's reader: placement in the new XY sketch.
    #[serde(default)]
    pub svg_placement: Option<SvgPlacement>,
    /// true opens the file in a tab of its own, after the active one, and shows it, even when the
    /// active design is empty: the design that was open stays open, as it was. A design that is
    /// already open in a tab is shown instead, as the same file opened twice is. A person at the
    /// window who is in the middle of something (a dialog, a tool) gets the tab behind the active
    /// one: `document.list` says which design is active. Only a window with design tabs has them:
    /// the command line and headless servers refuse it. Default: false.
    #[serde(default)]
    pub new_tab: Option<bool>,
    /// For a STEP, IGES, FreeCAD, Rhino or glTF file only (refused for any other): which way is up
    /// in the file. Default: z for STEP, IGES, FreeCAD and Rhino, y for glTF.
    #[serde(default)]
    pub up: Option<UpParam>,
    /// For a STEP, IGES, FreeCAD or Rhino file only (refused for any other): what the bodies are
    /// named after. Default: auto.
    #[serde(default)]
    pub names: Option<NamesParam>,
    /// For a STEP, IGES, FreeCAD or Rhino file (ignored for other files): true puts an import that
    /// brings more than one item into the history (its Import feature and the rigid joints holding
    /// its parts) into a new history folder named `Group #N`. Default: false.
    #[serde(default)]
    pub folder: Option<bool>,
    /// For a FreeCAD file only (ignored for other files): its sketches and features rebuilt as
    /// SolidCraft features, or only its solids as one Import feature. Default: features.
    #[serde(default)]
    pub history: Option<HistoryParam>,
    /// For a STEP (`.step`, `.stp`), IGES (`.igs`, `.iges`), FreeCAD or Rhino file (ignored for
    /// other files): which reader reads it.
    /// Default: solidcraft.
    #[serde(default)]
    pub reader: Option<ReaderParam>,
    /// For a STEP file (`.step`, `.stp`) read by SolidCraft's own reader: import only the body
    /// occurrence with this zero-based index, in the reader's order. A body that cannot be read
    /// keeps its index, and each placement of a repeated part has an index of its own. An index
    /// past the last, or a file or reader that cannot select, is refused. Default: every body.
    #[serde(default)]
    pub body_index: Option<usize>,
    /// For a STEP file (`.step`, `.stp`) read by SolidCraft's own reader (ignored for other files):
    /// true brings in its semantic PMI, datums and geometric tolerances, as model annotations on a
    /// new annotation plane, as `file.insert_step` does. Default: false.
    #[serde(default)]
    pub pmi: Option<bool>,
    /// For an OpenUSD file only (refused for any other): what it brings in, `meshes` (its meshes
    /// as mesh bodies) or `exact` (its exact B-rep where it has one as B-rep bodies of an Import
    /// feature, its other meshes as mesh bodies). Default: meshes.
    #[serde(default)]
    pub geometry: Option<super::insert_mesh::GeometryParam>,
    /// For a 3MF, STL, OBJ or glTF file only (refused for any other): true moves the mesh so its
    /// box is centred on X and Y with its base on Z = 0. Default: false.
    #[serde(default)]
    pub origin: Option<bool>,
    /// For a file of another kind that SolidCraft reads itself: the units the new design it opens as
    /// shows lengths in and reads a bare number in; the bodies keep their size. Refused for a
    /// design, its backup or a drawing, which keep their own, for a file an importer plugin opens,
    /// and with `split_to_files`. Default: mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design_units: Option<super::browser::DesignUnits>,
    /// For a design: saving to its own file is refused (`file.save_as` keeps the changes
    /// elsewhere); `read_only: true` sets a clean already-open tab read-only when reused, or opens
    /// a separate tab if it has unsaved edits. Default: false.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// For a design saved without the bodies of its linked designs (`file.save`'s
    /// `linked_bodies: false`): which linked design files are read for those bodies as it opens.
    /// all (the default): every one the caller may read. folder: only those in the design's own
    /// folder or below it; the other links have no bodies until `component.update_links` reads
    /// them. The reply's warnings name each link that was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "linked_bodies_schema")]
    pub linked_bodies: Option<String>,
    /// For a STEP file (`.step` / `.stp`): write each leaf product and assembly node as its
    /// own `.sc` under `split_folder`, then open the top assembly. Default: false.
    #[serde(default)]
    pub split_to_files: Option<bool>,
    /// With `split_to_files`: folder for the written `.sc` files. Default: the STEP file's directory.
    #[serde(default)]
    pub split_folder: Option<String>,
    /// With `split_to_files`: replace an existing `.sc` at the same path. Default: false.
    #[serde(default)]
    pub overwrite: Option<bool>,
    /// With `split_to_files`: keep each linked assembly's components (`structure: true`, the
    /// default when splitting). False: each linked assembly is one component holding all its
    /// bodies. Refused without `split_to_files`.
    #[serde(default)]
    pub structure: Option<bool>,
    /// For an imported assembly (a STEP, IGES, glTF file and the like): true leaves its parts free,
    /// as `component.unlock` does, so each can be moved at once. Ignored for other files and with
    /// `split_to_files`. Default: false: a rigid group holds them where the file has them.
    #[serde(default)]
    pub unlocked: Option<bool>,
    /// For a STEP or IGES file: false recomputes the import without reading or writing the local
    /// saved-model cache. For a design whose file keeps no model this build takes: false rebuilds
    /// it without reading or writing the model this build kept for it. Default: true.
    #[serde(default)]
    pub reuse_import: Option<bool>,
    /// For a design: verify its signature (if it has one) and report it. Default: false: the
    /// design opens without spending the time a full verification takes.
    #[serde(default)]
    pub verify: Option<bool>,
    /// An installed importer plugin to open the file with, as `plugin_id.entry` (see `plugin.list`'s
    /// `importers`). Default: SolidCraft's own reader when it reads the file, else the installed
    /// importer that claims its extension.
    #[serde(default)]
    pub format: Option<String>,
    /// For a file an importer plugin opens: its declared options. Default: its defaults.
    #[serde(default)]
    pub options: Option<Value>,
    /// For a point cloud, STL, OBJ or PLY file: the unit its coordinates are in, scaled to
    /// millimetres as it is read (refused for a 3MF or glTF file, which states its own; ignored
    /// for other files). Default: mm.
    #[serde(default)]
    pub units: Option<CloudUnits>,
    /// For a point cloud file only (ignored for other files): the most points kept. Default:
    /// 5000000.
    #[serde(default)]
    pub max_points: Option<MaxPoints>,
    /// For a KiCad board only (ignored for other files): its thickness in mm. Default: the board's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_thickness_schema")]
    pub thickness: Option<f64>,
    /// For a KiCad board only (ignored for other files): the components' 3D models. Default: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_components_schema")]
    pub components: Option<bool>,
    /// For a KiCad board only (ignored for other files): the copper, `overlay`, `none` or `mesh`.
    /// Default: overlay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_copper_schema")]
    pub copper: Option<Value>,
    /// For a KiCad board only: `none` (default) or `mesh`, front and back solder mask with openings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_solder_mask_schema")]
    pub solder_mask: Option<String>,
    /// For a KiCad board only (ignored for other files): the silkscreen. Default: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_silkscreen_schema")]
    pub silkscreen: Option<bool>,
    /// For a KiCad board only (ignored for other files): which drilled holes come in. Default:
    /// mounting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_holes_schema")]
    pub holes: Option<String>,
    /// For a KiCad board: off (default) or exact stackup dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_stackup_schema")]
    pub stackup: Option<String>,
    /// For a KiCad board only: mesh (default) or solid STEP component models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_component_bodies_schema")]
    pub component_bodies: Option<String>,
    /// For a KiCad board only (ignored for other files): the substrate colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_color_schema")]
    pub color: Option<Value>,
    /// For a KiCad board only (ignored for other files): `mesh`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "kicad_representation_schema")]
    pub representation: Option<String>,
    /// The desktop app only (ignored elsewhere): open the file as a design in a new tab at this
    /// place among the tabs (0 the first, past the last at the end), never in place of the design
    /// shown; a design already open shows its tab instead. Given with `new_tab`, the place wins.
    #[serde(default)]
    pub tab: Option<u64>,
}

/// The placement and reading options shared with `sketch.insert_svg`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SvgPlacement {
    /// Where the anchor goes, in millimetres. Default: [0, 0].
    pub at: Option<Point2>,
    /// Size factor. Default: 1.
    pub scale: Option<f64>,
    /// Counter-clockwise rotation about the anchor, in degrees. Default: 0.
    pub angle: Option<AngleDegrees>,
    /// The anchor: the file's origin or the drawing's middle. Default: origin.
    pub align: Option<DrawingAlign>,
    /// The resolution used to interpret SVG pixels. Default: 96 dpi.
    pub dpi: Option<f64>,
    /// How far in millimetres simplification may deviate from the outline. Default: 0.
    pub simplify: Option<f64>,
    /// Mirror left to right about the anchor before turning. Default: false.
    pub flip_x: Option<bool>,
    /// Mirror top to bottom about the anchor before turning. Default: false.
    pub flip_y: Option<bool>,
}

/// Another SolidCraft that has the design open, from its lock file.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenElsewhere {
    /// The computer's name.
    pub host: String,
    /// The user's name.
    pub user: String,
    /// The SolidCraft version that holds the lock.
    pub app: String,
    /// When it opened the design (Unix seconds).
    pub opened: u64,
}

/// The desktop window reused an open tab. The counts describe the design in memory.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReusedDesign {
    /// The file the tab has open.
    pub path: String,
    /// How many features the tab holds, including unsaved edits.
    pub features: usize,
    /// How many of them failed to evaluate.
    pub errors: usize,
    /// The design's name in the tab.
    pub name: String,
    /// True when the window found the design in an existing tab.
    pub already_open: bool,
    /// False when the window kept the tab's design without loading the file again.
    pub reloaded: bool,
    /// Whether this tab has unsaved changes. A clean tab can still differ from a file changed on disk.
    pub dirty: bool,
    /// True when the tab is read-only. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// True when the tab is read-only because its file is read-only on disk, not because the open
    /// asked for it. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only_on_disk: bool,
}

/// What `doc.open` returns when it loads a design from its file.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenedDesign {
    /// The file opened.
    pub path: String,
    /// How many features the design has.
    pub features: usize,
    /// How many of them failed to evaluate.
    pub errors: usize,
    /// The design's name.
    pub name: String,
    /// Only with `read_only`, or when the file is read-only on disk: true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
    /// Only when the design opened read-only because its file is read-only on disk (a file a PDM
    /// checked in, mode 444, or the read-only attribute on Windows): true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_on_disk: Option<bool>,
    /// Only when another SolidCraft has the design open (its lock file is fresh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_elsewhere: Option<OpenElsewhere>,
    /// Only when a newer SolidCraft saved the design: it opened all the same, and what this
    /// version can't read is named here and kept by saving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer_file: Option<NewerFileReport>,
    /// Notices about component link cycles, then with `newer_file` its notice and a line for each
    /// part this version didn't read. Also what reading a linked design said, and, when a lock
    /// file left by an app that is gone (its process ended, its process id now belongs to another
    /// program, or it was not refreshed for three minutes) stood beside the design, a line saying
    /// so and whether it was removed (it is left in place when the design opens read-only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
    /// The component dependency check's warning, also included in `warnings`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_warning: Option<String>,
    /// The bodies the opened design shows, by their shown names (each placement of a component
    /// by its own), whose print faces (`body.print_face`) the file held and the design opened
    /// without, because print faces are not kept (#11512). Empty when there were none or they
    /// are kept.
    pub print_faces_left_out: Vec<String>,
    /// With `verify: true`, when the file carries a signature: what verification found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignatureReport>,
    /// Only when a drawing file (`.scdwg`) was opened: the drawing, now open on the design it draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_file: Option<crate::schema::drawing_file::OpenFileResult>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What a signature check found: the reply of `file.verify`, and part of `doc.open`'s when it
/// verified the design.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SignatureReport {
    /// `unsigned`, `valid`, `not_covered`, `invalid` or `unsupported`.
    pub status: String,
    /// Why the signature is invalid or unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Older records were dropped: the history is incomplete but the newest record names this
    /// file's first record.
    pub truncated: bool,
    /// The records, oldest first; the last is the newest save.
    pub records: Vec<SignatureRecord>,
}

/// One signed save, as a signature check reports it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SignatureRecord {
    /// `ed25519` for a COSE record, `openpgp` for a GnuPG one.
    pub method: String,
    /// The OpenPGP signing key's fingerprint, or the COSE key's SHA-256, in hex.
    pub key_id: String,
    /// The OpenPGP key's primary user id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// The name the signer wrote, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The signer's clock, in Unix seconds, if it wrote one; not authenticated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<u64>,
    /// The design format that save wrote.
    pub format: String,
    /// This record covers the file's current content.
    pub covered: bool,
}

/// `file.verify`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct VerifyParams {
    /// The design file to verify. Default: the design's current file.
    #[serde(default)]
    pub path: Option<String>,
}

/// `file.verify`'s reply: the path checked and what verification found.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerifyResult {
    pub path: String,
    #[serde(flatten)]
    pub signature: SignatureReport,
}

/// `file.gpg_keys` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GpgKeysParams {}

/// `file.gpg_keys`'s reply: the GnuPG keys a save can sign with.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GpgKeysResult {
    /// Whether GnuPG was found on this computer.
    pub available: bool,
    pub keys: Vec<GpgKeyInfo>,
}

/// One GnuPG secret key, as `file.gpg_keys` lists it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GpgKeyInfo {
    /// The primary key's fingerprint, uppercase hex.
    pub fingerprint: String,
    /// The primary key's long key id.
    pub key_id: String,
    /// The primary user id.
    pub user_id: String,
    /// The secret key lives on an OpenPGP smartcard.
    pub on_card: bool,
}

/// What `doc.open` says about a design a newer SolidCraft saved.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NewerFileReport {
    /// The design file format it was saved in.
    pub format: u32,
    /// The newest format this version reads.
    pub reads_up_to: u32,
    /// The format changes it names that this version doesn't know.
    pub unknown_changes: Vec<String>,
    /// What this version couldn't read, by name; saving keeps it.
    pub not_understood: Vec<String>,
    /// What to tell the user.
    pub notice: String,
}

/// What `doc.open` returns for a `.dxf` or `.svg` drawing: what `sketch.insert_dxf` or
/// `sketch.insert_svg` returned for it, and the new design's.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenedDrawing {
    /// The sketch that holds the drawing.
    pub sketch: u64,
    /// The sketch made for it; null when one was already being edited.
    pub created_sketch: Option<u64>,
    /// How many curves were added.
    pub curves: usize,
    /// How many texts were added.
    pub texts: usize,
    /// The sketch's solve report, `{solved, dof}`, or null when it has none.
    pub info: Value,
    /// The file opened.
    pub path: String,
    /// The design's name.
    pub name: String,
    /// How many features the design has.
    pub features: usize,
    /// How many of them failed to evaluate.
    pub errors: usize,
    /// Warnings from the drawing importer (for example, unmirrored text letters on a single flip).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `doc.open` returns for a point cloud file.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenedPointCloud {
    /// The file opened.
    pub path: String,
    /// Always 0: a point cloud is not a feature.
    pub features: usize,
    /// Always 0.
    pub errors: usize,
    /// The cloud's id.
    #[schemars(with = "u64")]
    pub cloud: solidcraft_doc::ids::ObjectId,
    /// How many points were kept.
    pub points: usize,
    /// How many points the file has.
    pub source_points: u64,
    /// The box round the cloud in the design, `[[x, y, z], [x, y, z]]` in mm; null for no points.
    pub bounds: Option<[[f64; 3]; 2]>,
    /// What the reading could not carry over.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `doc.open` returns for a STEP, IGES, FreeCAD, Rhino, 3MF, STL, OBJ or glTF file.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenedFile {
    /// The file opened.
    pub path: String,
    /// How many features the design has.
    pub features: usize,
    /// How many of them failed to evaluate.
    pub errors: usize,
    /// The bodies the file made, by name.
    pub bodies: Vec<String>,
    /// What the reading could not carry over, then each part SMLib's check of the parts finds
    /// needs repair (when the session waits for that check).
    pub warnings: Vec<String>,
    /// The component made for the file (its id); it is the one being worked in.
    pub component: u64,
    /// The component's name.
    pub component_name: String,
    /// The component's occurrence in the design; null when it has none.
    pub occurrence: Option<u64>,
    /// How many components below it an assembly's parts and sub-assemblies made; only when there
    /// are some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subcomponents: Option<usize>,
    /// How many occurrences the import's rigid group holds together; only when there are subcomponents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rigid_members: Option<usize>,
    /// Only when `up` turned the file Y up to Z up: the occurrence that was turned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stand_up: Option<u64>,
    /// STEP and IGES only: the system that wrote the file, as its header says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// STEP and IGES only, when the program that wrote the file is known to have a fixed up
    /// direction: its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exporter: Option<String>,
    /// With `exporter`: the direction that program's files have up, `z` or `y`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exporter_up: Option<String>,
    /// A mesh file opened with `origin`: the shift [x, y, z] that moved it to the origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to_origin: Option<Vec<f64>>,
    /// STEP and IGES only: the SHA-256 of the file's exact bytes, as lower-case hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    /// STEP and IGES only: true when an unchanged earlier import was reused from the local
    /// saved-model cache, false when the file was imported afresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_reused: Option<bool>,
    /// A STEP file that gives several shapes of a part, naming all but one as alternatives: every
    /// shape of each such part, and which one its bodies come from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub representations: Vec<super::insert_step::StepRepresentation>,
    /// Source work instructions from an AP242 Edition 4 text file. See `file.insert_step`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_tasks: Vec<super::insert_step::StepTask>,
    /// A STEP file opened with `pmi: true`: what of its semantic PMI came in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmi: Option<super::insert_step::PmiRead>,
    /// A FreeCAD file only: `"features"` when its sketches and features were rebuilt;
    /// `"sketches"` when its sketches came in beside its solids, or alone when it has none;
    /// absent when its solids came in alone as one Import feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<String>,
    /// A FreeCAD file only, with `history`: the ids of the features the rebuild added (with
    /// `sketches`, the sketches).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features_added: Option<Vec<u64>>,
    /// A KiCad PCB opened from a project file: the board file that was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_path: Option<String>,
    /// A KiCad PCB whose substrate came in as a solid rather than a mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_solid: Option<bool>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `doc.open` returns: the shape depends on the kind of file opened.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum OpenResult {
    /// A SolidCraft design.
    Design(OpenedDesign),
    /// The desktop window reused the design already open in a tab.
    Reused(ReusedDesign),
    /// A `.dxf` or `.svg` drawing.
    Drawing(OpenedDrawing),
    /// A point cloud.
    PointCloud(OpenedPointCloud),
    /// A STEP, IGES, FreeCAD, Rhino or mesh file.
    File(OpenedFile),
    /// A file an importer plugin made into a new, unsaved design, with its loss report.
    Imported(crate::schema::plugin::ImportedDesign),
}

/// What `doc.open` replies: what it opened and, in the desktop window, whether the design opened
/// behind the one shown. The engine never adds `background` or `note`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenReply {
    #[serde(flatten)]
    pub opened: OpenResult,
    /// True when the window opened the design behind the one shown: the in-app Assistant, with
    /// Follow tabs opened by the Assistant off, goes on with it in its background tab, where
    /// commands that need the design on screen are refused. Left out when the design is shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// With `background`: why the design is not shown and what that means for the next commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// List the designs that apps which crashed, or closed with unsaved changes, autosaved. Nothing is
/// changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RecoveryListParams {
    /// The recovery folder. Default: the app's own; a blank value, or one of 4096 bytes or more, counts as no value.
    #[serde(default)]
    pub dir: Option<String>,
}

/// One autosaved design that can be recovered.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RecoveredDesign {
    /// The entry's id, for `doc.recover` and `doc.recovery_discard`.
    pub id: String,
    /// The design's file, or null when it never had one.
    pub path: Option<String>,
    /// The design's name.
    pub name: String,
    /// When it was autosaved (Unix seconds).
    pub saved_at: u64,
    /// How many features the design had.
    pub features: usize,
}

impl From<crate::recovery::Entry> for RecoveredDesign {
    fn from(e: crate::recovery::Entry) -> Self {
        RecoveredDesign { id: e.id, path: e.path, name: e.name, saved_at: e.saved_at, features: e.features }
    }
}

/// What `doc.recovery_list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RecoveryListResult {
    /// The recovery folder that was read.
    #[schemars(with = "String")]
    pub dir: PathBuf,
    /// The designs, the newest first (at most 1000).
    pub designs: Vec<RecoveredDesign>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Open an autosaved design, replacing the open design, with its file path and as unsaved.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RecoverParams {
    /// The entry to open: an `id` from `doc.recovery_list`.
    #[serde(deserialize_with = "recovery_id")]
    pub id: String,
    /// The recovery folder. Default: the app's own; a blank value, or one of 4096 bytes or more, counts as no value.
    #[serde(default)]
    pub dir: Option<String>,
    /// Delete the entry once the design is open. Default: false.
    #[serde(default)]
    pub discard: Option<bool>,
    /// For a design saved without the bodies of its linked designs, whose copy lacks the bodies
    /// of a link: which linked design files are read for them, as `doc.open`'s `linked_bodies`.
    /// `all` (the default): every link's file the caller may read. `folder`: only files in the
    /// design's own folder or below it; the other links have no bodies until
    /// `component.update_links` reads them. The reply's warnings name each link that was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "linked_bodies_schema")]
    pub linked_bodies: Option<String>,
}

/// `id` of `doc.recover`: text, which the handler gives its own message for when it is not.
fn recovery_id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom(whole("`id` is required (see doc.recovery_list)"))),
    }
}

/// What `doc.recover` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RecoverResult {
    /// The entry opened.
    pub id: String,
    /// The id the design has from now on: the recovered design took the place of the active one, or
    /// got a tab of its own (`kept_open`).
    pub document_id: String,
    /// The design left open in its own tab because it has unsaved changes, where the recovered one
    /// would have replaced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_open: Option<crate::schema::new_design::KeptOpen>,
    /// The design's file, or null when it never had one.
    pub path: Option<String>,
    /// The name the entry was saved under.
    pub name: String,
    /// How many features the design has.
    pub features: usize,
    /// How many of them failed to evaluate.
    pub errors: usize,
    /// The links of a design saved without linked bodies that were not read, or whose file
    /// changed, each with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Where there are no tabs: that the design replaced had unsaved changes, which are gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Delete one autosaved design, or all of them.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RecoveryDiscardParams {
    /// The entry to delete: an `id` from `doc.recovery_list`. Needed unless `all` is true, and
    /// ignored then.
    #[serde(default)]
    pub id: Option<String>,
    /// Delete every entry left by an app that is no longer running. Default: false.
    #[serde(default)]
    pub all: Option<bool>,
    /// The recovery folder. Default: the app's own; a blank value, or one of 4096 bytes or more, counts as no value.
    #[serde(default)]
    pub dir: Option<String>,
}

/// What `doc.recovery_discard` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RecoveryDiscardResult {
    /// The ids deleted.
    pub discarded: Vec<String>,
    /// The ids that are deleted once the batch this is a step of stands. One taken back keeps them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after_batch: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `file.export` returns: what the export command of the format returns.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum FileExportResult {
    // Boxed: it is far larger than the others (clippy::large_enum_variant).
    /// STL, OBJ, STEP, 3MF, GLB or design JSON.
    File(Box<ExportResult>),
    /// URDF.
    Urdf(UrdfExportResult),
    /// A format an exporter plugin writes.
    Plugin(crate::schema::plugin::ExportedFile),
    /// MJCF.
    Mjcf(MjcfExportResult),
    /// A Gazebo model folder (SDF).
    Sdf(SdfExportResult),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportCacheClearParams {}

/// Read the active design again from the file it was opened or saved as, as File > Revert to
/// Saved does. It takes nothing and never asks: unsaved changes are lost.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RevertSavedParams {}

/// What `file.revert_saved` replies: what `doc.open` says of the file, and the design's new id.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RevertedDesign {
    #[serde(flatten)]
    pub opened: OpenResult,
    /// The id the design has from now on. The one it had before the revert names no open design.
    pub document_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ImportCacheClearResult {
    /// Number of cached imports removed. Open designs and stand-up answers are retained.
    pub removed: usize,
}
