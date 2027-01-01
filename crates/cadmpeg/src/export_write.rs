//! Export through cadmpeg: the model is written into cadmpeg's neutral model
//! ([`crate::export_build`], built for what each writer holds) and cadmpeg's writer for the format
//! writes the file. What the writer reports it could not carry, and what the model could not hold
//! for it, are the export's warnings; nothing is left out without one.
//!
//! - OpenUSD: the extension picks text, binary or a package ([`usd_target`]).
//! - Rhino `.3dm`: archive version 8 (Rhino 8's), cadmpeg's default. cadmpeg 0.7.1's Rhino
//!   writer writes a body's exact shape where it can (planes, cylinders and cones; not yet a
//!   sphere or a torus); any other body is written as its mesh, with a warning naming it. It writes no
//!   assemblies, no looks (one colour a body), and meshes without a name or colour, so each body
//!   is written where the design shows it, and each of those is a warning too.
//! - STEP (`staged::export_step`) and IGES, when asked for (`file.export`'s `writer: cadmpeg`;
//!   SolidCraft's own writers are the default): STEP AP242 edition 1, as SolidCraft's own writer declares, with the product
//!   structure and the looks as each face's colour (a face's own look on that face), but no solid
//!   names (a warning says so); IGES 5.3 with each body's name and colour where the design shows
//!   it, as cadmpeg's IGES writer writes no assemblies (a warning says so).
//! - FreeCAD `.FCStd`: refused. cadmpeg 0.7.0's FreeCAD writer only writes back a FreeCAD file it
//!   read (it patches the file's own `Document.xml` and makes none), so it cannot write a design.

use cad_geom::det::DetMath;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder, target::TargetRequest};
use cadmpeg_ir::document::CadIr;

#[cfg(target_arch = "wasm32")]
use crate::RHINO_IN_BROWSER;
use crate::export_build::{self, Writes};
use crate::usd_joints;
use crate::{ExchangeError, ExportModel, ExportOptions, Exported, FREECAD_REFUSED};

/// What a model is written as: [`crate::Format`]'s writable formats, and STEP, which only
/// `staged::export_step` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    FreeCad,
    Rhino,
    Usd,
    Step,
    Iges,
    /// Read only: cadmpeg has no Creo writer.
    Creo,
}

impl Target {
    pub(crate) fn of(format: crate::Format) -> Target {
        match format {
            crate::Format::FreeCad => Target::FreeCad,
            crate::Format::Rhino => Target::Rhino,
            crate::Format::Usd => Target::Usd,
            crate::Format::Iges => Target::Iges,
            crate::Format::Creo => Target::Creo,
        }
    }
}

/// The cadmpeg write target a file name asks for: `.usda` text, `.usdz` a package, and `.usdc` or
/// `.usd` binary (a `.usd` layer is binary unless it says otherwise, as OpenUSD writes it).
pub(crate) fn usd_target(file: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(file).extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
    match ext.as_str() {
        "usda" => Some("usda"),
        "usdc" | "usd" => Some("usdc"),
        "usdz" => Some("usdz"),
        _ => None,
    }
}

/// Rhino: no product records, a mesh only where the exact shape cannot be written, each mesh a
/// mesh of its own, one colour a body, and the pcurves of planar faces left to the writer,
/// which makes them from the edges and takes no other.
const RHINO: Writes = Writes {
    label: "Rhino",
    products: false,
    brep_meshes: false,
    bound_meshes: false,
    appearances: false,
    planar_pcurves: false,
    named_bodies: false,
    stated_pcurves: false,
    own_meshes: false,
    solid_names: true,
    #[cfg(not(target_arch = "wasm32"))]
    admit: Some(rhino_admits),
    #[cfg(target_arch = "wasm32")]
    admit: None,
};

/// The Rhino archive version written: Rhino 8's, cadmpeg's default.
#[cfg(not(target_arch = "wasm32"))]
const RHINO_TARGET: &str = "8";

/// Whether cadmpeg's Rhino writer writes `ir` (one body alone) whole: a write that would leave
/// some of it out (cadmpeg 0.7.0 writes what it can, and reports the rest as an error-level loss)
/// is refused, so the body is written as its mesh instead.
#[cfg(not(target_arch = "wasm32"))]
fn rhino_admits(ir: &CadIr) -> Result<(), String> {
    let whole = cadmpeg_ir::report::strictness::Strictness { floor: Some(cadmpeg_ir::report::Severity::Error), ..Default::default() };
    let input = EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(RHINO_TARGET)).with_strictness(&whole);
    cadmpeg_codec_rhino::RhinoCodec.plan(input).map(|_| ()).map_err(|e| e.to_string())
}

/// STEP: the product structure, each body's exact shape (a mesh only for mesh bodies, as AP242
/// tessellated geometry), looks as styled colours, as SolidCraft's own STEP writer gives them, a face's own look on its B-rep face.
const STEP: Writes = Writes {
    label: "STEP",
    products: true,
    brep_meshes: false,
    bound_meshes: true,
    appearances: true,
    planar_pcurves: true,
    named_bodies: false,
    stated_pcurves: false,
    own_meshes: true,
    solid_names: false,
    admit: None,
};

/// The STEP schema written: AP242 edition 1, the one SolidCraft's own STEP writer declares.
const STEP_TARGET: &str = "ap242e1";

/// IGES: no product records (cadmpeg's IGES writer drops them), each body's exact shape, one
/// colour a body.
const IGES: Writes = Writes {
    label: "IGES",
    products: false,
    brep_meshes: false,
    bound_meshes: true,
    appearances: false,
    planar_pcurves: true,
    named_bodies: false,
    stated_pcurves: true,
    own_meshes: false,
    solid_names: true,
    admit: None,
};

/// The IGES version written: 5.3, as SolidCraft's own IGES writer writes.
const IGES_TARGET: &str = "5.3";

/// Losses cadmpeg reports that say nothing to the person exporting: a USD mesh's points are
/// single precision, which every USD mesh is (the exact B-rep beside it keeps double precision;
/// a mesh that is a body's only geometry is said when the rounding can matter,
/// [`mesh_only_rounds`]); a Rhino mesh's normals are single precision, as every 3DM mesh's are; and
/// STEP has no place for a pcurve's own parameter range or an edge's and a vertex's tolerance
/// (micrometres or less from SolidCraft's records), which SolidCraft's own STEP writer does not
/// write either.
const QUIET_LOSSES: [&str; 4] =
    [VERTEX_PRECISION, "rhino/mesh.normal-precision-reduced", "step/pcurve.use-native-metadata", "step/topology.metadata-not-represented"];

/// cadmpeg's USD loss for points written in single precision.
const VERTEX_PRECISION: &str = "usd/export.vertex-precision";

/// Whether a mesh of `ir` that is its body's only geometry (no body, or a body with no exact
/// regions) lies so far from the origin for its size that single precision can move its points
/// past the export's weld distance: a coordinate `x` rounds to within `|x| 2⁻²⁴` (relative, in
/// any unit), and the weld distance is the distance within which a mesh's points are one
/// (`solidcraft_geom::weld_distance`, of the mesh's diagonal).
pub(crate) fn mesh_only_rounds(ir: &CadIr) -> bool {
    ir.model.tessellations.iter().any(|t| {
        let exact = t.of.body().is_some_and(|b| ir.geometry.regions.iter().any(|r| r.body == *b));
        if exact {
            return false;
        }
        let (mut lo, mut hi, mut far) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0_f64);
        for p in t.vertices() {
            let p = p.get();
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
                far = far.max(v.abs());
            }
        }
        let size = (0..3).map(|k| (hi[k] - lo[k]).det_powi(2)).sum::<f64>().sqrt();
        size.is_finite() && far * f64::from(f32::EPSILON) * 0.5 > solidcraft_geom::weld_distance(size)
    })
}

/// What an export to `target` with `options` reads of the model ([`crate::ExportNeeds`]).
pub(crate) fn needs(target: Target, options: &ExportOptions) -> crate::ExportNeeds {
    let writes = match target {
        Target::Usd => Some(Writes::USD),
        Target::Rhino => Some(RHINO),
        Target::Step => Some(STEP),
        Target::Iges => Some(IGES),
        Target::FreeCad | Target::Creo => None,
    };
    // A mesh beside every shape, as OpenUSD writes, or only meshes: every mesh is read.
    let every = options.meshes_only || writes.is_some_and(|w| w.brep_meshes);
    crate::ExportNeeds { products: writes.is_some_and(|w| w.products), meshes: if every { crate::Meshes::Every } else { crate::Meshes::OnRequest } }
}

/// `model` as a file of `target` called `options.name`, written by cadmpeg, with what the file
/// could not carry: the design's components and placements when the whole design is chosen and the
/// format holds them ([`export_build::design_for`] says how).
pub(crate) fn write(model: &ExportModel, target_format: Target, options: &ExportOptions) -> Result<Exported, ExchangeError> {
    let unwritable = ExchangeError::Unwritable;
    let file = options.name.as_str();
    let name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let (target, writes) = match target_format {
        Target::Usd => {
            let target = usd_target(&name).ok_or_else(|| unwritable(format!("{name}: not an OpenUSD file name (.usda, .usdc, .usd or .usdz)")))?;
            (target, Writes::USD)
        }
        // cadmpeg's Rhino writer stages the objects in a temporary file, and the browser has no
        // file system: asking it for one there would end the page, so it is refused first.
        #[cfg(target_arch = "wasm32")]
        Target::Rhino => return Err(unwritable(format!("{name}: {RHINO_IN_BROWSER}"))),
        #[cfg(not(target_arch = "wasm32"))]
        Target::Rhino => (RHINO_TARGET, RHINO),
        Target::FreeCad => return Err(unwritable(format!("{name}: {FREECAD_REFUSED}"))),
        Target::Creo => return Err(unwritable(format!("{name}: Creo files cannot be exported: cadmpeg reads them and writes none"))),
        Target::Step => (STEP_TARGET, STEP),
        Target::Iges => (IGES_TARGET, IGES),
    };
    let stem = std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    // Images go inside a package; a layer alone would name files the export does not write.
    let mut early = Vec::new();
    let packaged = target == "usdz";
    let (surfaces, decals): (&[crate::SurfacePlan], &[crate::DecalPlan]) = if (!model.surfaces.is_empty() || !model.decals.is_empty()) && !packaged {
        if let Some(plan) = model.surfaces.first() {
            early.push(format!(
                "the images of render setup `{}` are written only in a .usdz package: the bodies are written with their looks",
                plan.setup
            ));
        }
        if !model.decals.is_empty() {
            early.push("the pictures shown on the model are written only in a .usdz package: they are left out".into());
        }
        (&[], &[])
    } else {
        (&model.surfaces, &model.decals)
    };
    let built = export_build::design_for(model, options, surfaces, decals, &stem, writes).map_err(|e| match e {
        export_build::BuildError::Message(e) => unwritable(format!("{name}: {e}")),
        export_build::BuildError::Wanted(bodies) => ExchangeError::MeshesWanted(bodies),
    })?;
    let label = writes.label;
    let input = EncodeInput::new(&built.ir, None).with_target(TargetRequest::Explicit(target));
    let plan = match target_format {
        Target::Usd => cadmpeg_codec_usd::UsdCodec.plan(input),
        #[cfg(not(target_arch = "wasm32"))]
        Target::Rhino => cadmpeg_codec_rhino::RhinoCodec.plan(input),
        Target::Step => cadmpeg_codec_step::StepCodec::default().plan(input),
        Target::Iges => cadmpeg_codec_iges::IgesCodec.plan(input),
        #[cfg(target_arch = "wasm32")]
        Target::Rhino => return Err(unwritable(format!("{name}: {RHINO_IN_BROWSER}"))),
        Target::FreeCad => return Err(unwritable(format!("{name}: {FREECAD_REFUSED}"))),
        Target::Creo => return Err(unwritable(format!("{name}: Creo files cannot be exported: cadmpeg reads them and writes none"))),
    }
    .map_err(|e| unwritable(format!("{name}: could not write {label}: {e}")))?;
    let mut warnings = early;
    warnings.extend(built.warnings);
    let rounds = mesh_only_rounds(&built.ir);
    for l in &plan.report().losses {
        let code = l.code.to_string();
        if !QUIET_LOSSES.contains(&code.as_str()) || (code == VERTEX_PRECISION && rounds) {
            warnings.push(format!("{code}: {}", l.message));
        }
    }
    let mut out = Vec::new();
    plan.write_to(&mut out).map_err(|e| unwritable(format!("{name}: could not write {label}: {e}")))?;
    let mut in_file: std::collections::HashMap<_, _> =
        if built.joints.is_empty() { Default::default() } else { usd_joints::joints_of(&built.ir).into_iter().collect() };
    let joints = built
        .joints
        .into_iter()
        .filter_map(|w| {
            let file = in_file.remove(&w.feature)?;
            Some(crate::WrittenJoint { joint: w.joint, limits_from: w.limits_from, linked: w.linked, file })
        })
        .collect();
    Ok(Exported { bytes: out, warnings, joints })
}
