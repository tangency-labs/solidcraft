//! A design written as cadmpeg's neutral model (CADIR), for the writers cadmpeg has (OpenUSD and
//! Rhino): nothing passes through STEP text on the way. What each writer can hold differs, and
//! [`Writes`] says what the model is built with for it: the product structure or the bodies where
//! the design shows them, a mesh beside each exact shape or only for mesh bodies, looks as
//! appearances or as each body's colour, and colours linear or as SolidCraft keeps them (sRGB).
//!
//! Product structure: each component is a product definition named after it, holding its bodies
//! in its own frame, and each placement of it an occurrence named after the occurrence, placed in
//! its parent's frame (millimetres). CADIR's occurrences are the placed instances, so a component
//! inside a sub-assembly placed twice has an occurrence under each; the definition is still one,
//! and a writer writes a definition placed more than once once. The design itself is the root
//! definition, placed once at the root and named after the design. With bodies chosen, or a
//! placement that is not a rigid one (a mirror, or a number that is not finite), the bodies are
//! written where the design shows them, all in that root definition.
//!
//! Each body: its exact B-rep (`write_body`, scx's body restated as CADIR, [`crate::cadir_write`]), and the
//! mesh the design is drawn with at the export's quality ([`crate::ExportBody::mesh`]) as a
//! tessellation of it, so the writer writes SolidCraft's mesh rather than meshing again. A mesh
//! body has the mesh alone, as is every body of an export asked for meshes only
//! ([`crate::ExportOptions::meshes_only`]). A B-rep CADIR cannot hold yet is written as its mesh,
//! with a warning naming the body.
//!
//! Looks: one appearance per distinct look, named after it, its colour linear (SolidCraft's are
//! sRGB, CADIR's as USD's linear) with the look's opacity as alpha, and the PBR parameters
//! (`metallic`, `roughness`, `ior`, the names `UsdPreviewSurface` gives its inputs) when the look
//! has them. A body's look is bound to the body; a face with a look of its own is bound to a
//! triangle group of the tessellation (the triangles meshed from it). It is not bound to the
//! B-rep face as well: cadmpeg 0.7.0 writes such a binding as a `GeomSubset` under the
//! `BrepArray` prim, which OpenUSD's validation refuses (no family name, and a parent that is not
//! imageable). A writer that takes no mesh beside the exact shape (STEP) has the face's look
//! bound to its B-rep face instead. A body with no look but a colour (an imported one) carries
//! that colour. A body with neither has no material, so a viewer shows it as it likes, unless the
//! export gives such bodies a colour ([`crate::ExportOptions::default_colour`]).
//!
//! What the view hides is written hidden: a placement hidden itself as a hidden occurrence, and
//! a body as a hidden body when it is hidden in every shown placement of its component. A body
//! hidden in some of those placements and shown in others is written shown, with a warning: the
//! file gives a component's body one visibility.
//!
//! Body names, for OpenUSD ([`Writes::named_bodies`]): cadmpeg 0.7.0 names the prim of a
//! component's only body after the placement when the component is placed once (the design's own
//! included), so a body named otherwise lost its name. Such a body is put in a definition of its
//! own, named after the component and placed once in the placement, with no offset and the
//! body's name: the file then holds a prim named after the placement and one named after the
//! body. A component placed more than once keeps cadmpeg's form, its only body's prim named after
//! the component: moving the body out would make each placement a component of its own when the
//! file is read back.
//!
//! Up axis: the design has Z up, and so has the stage, unless the export asks for Y up
//! ([`crate::ExportOptions::y_up`]). Then the root definition places the whole design once, under
//! its own name, a quarter turn back about X ([`Z_UP_TO_Y_UP`]), as the glTF export's root node
//! does, so no mesh, normal or placement is converted by itself.
//!
//! The design is untrusted: every placement is checked, the placements walked are capped as the
//! design's own walk caps them, and the meshes' size is capped ([`MAX_BYTES`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceId, BodyId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup};
use cadmpeg_ir::topology::{Body, BodyKind, Color};
use cadmpeg_ir::transform::Transform;
use solidcraft_doc::Mat;
use solidcraft_doc::appearance::Look;

use crate::{BodyMass, ExportBody, ExportModel, ExportOptions};

/// Largest total size of the meshes written, estimated as the text layer holds them (about 40
/// bytes a point and 30 a triangle): a model meshed far too finely is refused at the first mesh
/// that passes it, before that mesh goes into the model. Each mesh's own size is bounded by its quality's chord
/// tolerance, which is a fraction of the body's size.
pub(crate) const MAX_BYTES: usize = 1 << 30;
const BYTES_PER_POINT: usize = 40;
const BYTES_PER_TRIANGLE: usize = 30;

/// Longest name written (prims are named after them).
const MAX_NAME: usize = 128;

/// The design's axes in a Y-up stage, row by row: X stays, Y is the design's Z, and Z its -Y.
const Z_UP_TO_Y_UP: [[f64; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0]];

/// The name of the appearance a body with no look and no colour is given.
const DEFAULT_LOOK: &str = "Default";
/// Its metallic and roughness: those the GLB export gives a look without physical parameters.
const PLAIN_METALLIC: f64 = 0.0;
const PLAIN_ROUGHNESS: f64 = 0.5;

/// What the model is built with for one of cadmpeg's writers.
#[derive(Clone, Copy)]
pub(crate) struct Writes {
    /// The format's name, for warnings.
    pub label: &'static str,
    /// Components as product definitions and placements as occurrences. Without them every body
    /// is written where the design shows it, with no product records at all.
    pub products: bool,
    /// A body with an exact shape carries its mesh too (else only mesh bodies have a mesh).
    pub brep_meshes: bool,
    /// Meshes are bound to their body; else each is a mesh of its own, with no body record (and
    /// no face groups, so a face's own look is not written).
    pub bound_meshes: bool,
    /// Looks as appearances bound to bodies and faces; else each body's colour alone.
    pub appearances: bool,
    /// Pcurves on planes kept; `false` leaves them out, for a writer that makes them from the
    /// edges itself and takes no other.
    pub planar_pcurves: bool,
    /// The writer keeps the whole name of a placement but only the prim name of a body: a body
    /// whose name needs more is put in a definition of its own, so its name reaches the file.
    pub named_bodies: bool,
    /// Each pcurve states its own parameter range (its coedge's), and each use whether it is
    /// declared isoparametric (never, as that is only a hint), for a writer that must have both.
    pub stated_pcurves: bool,
    /// Pcurves only as NURBS: a line is restated as the degree-one NURBS over its use's range
    /// (exact) and any other kind left out, for a writer that takes no other.
    pub nurbs_pcurves: bool,
    /// A body with no exact shape is written as a mesh of the component that holds it, with the
    /// body's name, colour and looks: the writer takes a body's mesh only as a stand-in beside
    /// the body's exact shape, and leaves it out where there is none.
    pub own_meshes: bool,
    /// The writer names each solid after its body; else a warning says the names are not written.
    pub solid_names: bool,
    /// Whether the writer takes a body's exact shape (the body alone in a model, planned by the
    /// writer); a body it refuses is written as its mesh, with a warning naming it and why.
    pub admit: Option<fn(&CadIr) -> Result<(), String>>,
}

impl Writes {
    /// OpenUSD: the product structure, each body's exact shape and mesh, looks as materials (CADIR
    /// colours are sRGB; cadmpeg writes OpenUSD's linear values).
    pub const USD: Writes = Writes {
        label: "OpenUSD",
        products: true,
        brep_meshes: true,
        bound_meshes: true,
        appearances: true,
        planar_pcurves: true,
        named_bodies: true,
        stated_pcurves: false,
        nurbs_pcurves: false,
        own_meshes: true,
        solid_names: true,
        admit: None,
    };
}

/// A design (or the chosen bodies of it) as CADIR, with what could not be carried.
pub(crate) struct Built {
    pub ir: CadIr,
    pub warnings: Vec<String>,
}

/// The model as CADIR: all of its bodies as the design's product structure when it has one and
/// the writer holds it, else the chosen bodies where the design shows them, with what `surfaces`
/// and `decals` ask for (the model's, or none). `name` names the root when the design's own
/// name is blank. Built for the writer `writes` describes.
pub(crate) fn design_for(
    model: &ExportModel,
    options: &ExportOptions,
    surfaces: &[crate::SurfacePlan],
    decals: &[crate::DecalPlan],
    name: &str,
    writes: Writes,
) -> Result<Built, BuildError> {
    let _span = solidcraft_profile::span("cadmpeg", "export_build.design");
    let root = options.root_name.as_deref().and_then(clean).or_else(|| clean(&model.name)).or_else(|| clean(name)).unwrap_or_else(|| "Design".into());
    let mut b = Builder::new(model, options, writes);
    let structure = model.structure.as_ref();
    if structure.is_some() && !writes.products {
        b.warnings.push(format!(
            "the components and placements are not written: cadmpeg's {} writer writes no assemblies, so each body is written where the design shows it",
            writes.label
        ));
    }
    let structured = structure.filter(|_| writes.products);
    b.physics = options.physics && writes.products && model.physics.is_some();
    b.surfaces = surfaces;
    // A picture is not attached to a body, so a part of the design cannot say which pictures are
    // its own: they are written with the whole design only.
    if model.whole {
        b.decals = decals;
    } else if !decals.is_empty() {
        b.warnings.push(format!(
            "the {} pictures shown on the model are not written: they are written only with the whole design, as a picture belongs to no body",
            decals.len()
        ));
    }
    b.optics = &model.optics;
    if options.physics && !b.physics {
        b.warnings
            .push("joints and mass are written only for the whole design with its components and rigid placements: no physics is written".into());
    }
    let placed = place(&mut b, structured, &root);
    if !b.wanted.is_empty() {
        return Err(BuildError::Wanted(b.wanted));
    }
    placed.and_then(|()| b.finish()).map_err(BuildError::Message)
}

/// Why a model was not built.
#[derive(Debug)]
pub(crate) enum BuildError {
    /// Why it cannot be written.
    Message(String),
    /// Bodies whose meshes the writer asks for, by their place in the model's list.
    Wanted(Vec<usize>),
}

/// Every body of `structured` (the design's components), or of the shown list, written.
fn place(b: &mut Builder<'_>, structured: Option<&crate::Structure>, root: &str) -> Result<(), String> {
    match structured {
        Some(s) => match &s.unplaced {
            None => b.assembly(s, root),
            Some(o) => {
                b.warnings.push(format!(
                    "{o}: its placement is not a rigid one, so every body is written where the design shows it, without the components"
                ));
                b.flat(root)
            }
        },
        None => b.flat(root),
    }
}

/// A name as written: trimmed, without control characters, at most [`MAX_NAME`] characters;
/// `None` when nothing is left.
fn clean(s: &str) -> Option<String> {
    let s: String = s.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    (!s.trim().is_empty()).then(|| s.trim().to_string())
}

/// An id of this design's model: `solidcraft:design:<kind>#<key>`, the key padded so the model's
/// arenas, sorted by id, keep the order they were made in.
fn id<T: TryFrom<String>>(kind: &str, key: usize) -> Result<T, String> {
    let s = format!("solidcraft:design:{kind}#{key:09}");
    T::try_from(s.clone()).map_err(|_| format!("{s} is not a CADIR identity"))
}

/// `m` (column-major, mm) as a CADIR transform, when finite.
fn transform(m: &Mat) -> Option<Transform> {
    let row = |r: usize| [m[0][r], m[1][r], m[2][r], m[3][r]];
    Transform::affine([row(0), row(1), row(2)])
}

/// SolidCraft's sRGB colour (bytes) and an opacity as a CADIR colour, which is sRGB for every
/// format (cadmpeg's OpenUSD writer makes the file's linear values).
fn colour(rgb: [u8; 3], opacity: f64) -> Option<Color> {
    let [r, g, b] = rgb.map(|v| f64::from(v) / 255.0);
    let a = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 };
    Color::new(r, g, b, a)
}

/// What makes two looks one appearance: every value written.
type LookKey = (String, [u8; 3], u64, Option<[u64; 3]>);

fn look_key(look: &Look) -> LookKey {
    let pbr = look.pbr.map(|p| [p.metallic().to_bits(), p.roughness().to_bits(), p.dielectric_ior().to_bits()]);
    (look.name.clone(), look.color, look.opacity.to_bits(), pbr)
}

struct Builder<'a> {
    model: &'a ExportModel,
    writes: Writes,
    /// Joints, grounding and mass written ([`crate::export_physics`]).
    physics: bool,
    /// Each component's bodies' masses in its frame, when [`Self::physics`].
    masses: HashMap<u64, Vec<BodyMass>>,
    /// The image textures a render setup gives bodies ([`crate::export_textures`]).
    surfaces: &'a [crate::SurfacePlan],
    /// The pictures shown on the model, each written as a body of its own.
    decals: &'a [crate::DecalPlan],
    /// The optics a render setup gives bodies.
    optics: &'a [crate::OpticsPlan],
    /// Each body as its mesh alone ([`crate::ExportOptions::meshes_only`]).
    meshes_only: bool,
    /// How the physics is written ([`crate::ExportOptions::simulation`]).
    simulation: crate::Simulation,
    /// Each placement of a component placed once named after the component
    /// ([`crate::ExportOptions::component_names`]).
    component_names: bool,
    /// The physics material written for each design material, by the material's name.
    physics_materials: HashMap<String, cadmpeg_ir::ids::PhysicalMaterialId>,
    /// The stage has Y up ([`crate::ExportOptions::y_up`]).
    y_up: bool,
    /// The colour of a body with none ([`crate::ExportOptions::default_colour`]).
    default_colour: Option<[u8; 3]>,
    /// The appearances with optics made, by plain appearance (`None`: a body's colour) and
    /// optics.
    optical: HashMap<(Option<AppearanceId>, String), AppearanceId>,
    /// The decal bodies written so far.
    decal_count: usize,
    /// The texture images written.
    texture_assets: crate::export_textures::Assets,
    /// The textured appearances made, by plain appearance (`None`: a body's colour, which the
    /// key then holds) and projection.
    textured: HashMap<(Option<AppearanceId>, String), AppearanceId>,
    ir: CadIr,
    warnings: Vec<String>,
    looks: HashMap<LookKey, AppearanceId>,
    bodies: usize,
    bindings: usize,
    /// The loosest tolerance of the records written.
    tolerance: Option<f64>,
    /// The estimated size of the meshes so far.
    bytes: usize,
    /// The body being written, by its place in the list the model fills ([`crate::Structure::parts`]
    /// or [`crate::ExportModel::shown`]).
    index: usize,
    /// The bodies whose meshes were asked for and not given, in that order.
    wanted: Vec<usize>,
    /// Each product definition's index in the model's list, so an occurrence finds its owner
    /// without a search.
    owners: HashMap<ProductDefinitionId, usize>,
}

impl<'a> Builder<'a> {
    fn new(model: &'a ExportModel, options: &ExportOptions, writes: Writes) -> Self {
        Builder {
            model,
            writes,
            physics: false,
            masses: HashMap::new(),
            surfaces: &[],
            decals: &[],
            decal_count: 0,
            optics: &[],
            meshes_only: options.meshes_only,
            simulation: options.simulation.clone(),
            component_names: options.component_names,
            physics_materials: HashMap::new(),
            y_up: options.y_up,
            default_colour: options.default_colour,
            optical: HashMap::new(),
            texture_assets: crate::export_textures::Assets::default(),
            textured: HashMap::new(),
            ir: CadIr::empty(),
            warnings: Vec::new(),
            looks: HashMap::new(),
            bodies: 0,
            bindings: 0,
            tolerance: None,
            bytes: 0,
            index: 0,
            wanted: Vec::new(),
            owners: HashMap::new(),
        }
    }

    fn finish(mut self) -> Result<Built, String> {
        if self.ir.geometry.bodies.is_empty() && self.ir.model.tessellations.is_empty() {
            return Err("there is no geometry to write".into());
        }
        if let Some(t) = self.tolerance.and_then(PositiveLength::new) {
            self.ir.tolerances.linear = t;
        }
        // Before the bodies' names are kept: the design is then placed once, as a component is.
        if self.y_up && self.writes.products && !self.physics {
            self.stand_y_up()?;
        }
        // Then, while every body still is one: a later step can make a mesh of its component of it.
        if self.writes.named_bodies {
            self.keep_body_names()?;
        }
        if self.writes.nurbs_pcurves {
            nurbs_pcurves_only(&mut self.ir);
        }
        if self.writes.own_meshes {
            self.own_meshes()?;
        }
        if !self.writes.planar_pcurves {
            without_planar_pcurves(&mut self.ir);
        }
        if self.writes.stated_pcurves {
            with_stated_pcurves(&mut self.ir);
        }
        if !self.writes.solid_names && self.ir.geometry.bodies.iter().any(|b| b.name.is_some()) {
            self.warnings.push(format!(
                "the bodies' names are not written: cadmpeg's {} writer writes each solid without a name (the components keep theirs)",
                self.writes.label
            ));
        }
        // CADIR 11 has every body belong to a definition: without a product tree, the document's
        // root holds them (and the meshes of no body, which name it).
        if !self.ir.model.product_definitions.iter().any(ProductDefinition::is_root) {
            let mut root = ProductDefinition::root(id("product", 0)?, ExternalDocument::default());
            root.bodies = self.ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
            self.ir.model.product_definitions.push(root);
        }
        self.ir.finalize();
        Ok(Built { ir: self.ir, warnings: self.warnings })
    }

    /// The stage with Y up: what the root definition holds moves to a definition of its own, which
    /// the root places once, turned by [`Z_UP_TO_Y_UP`].
    fn stand_y_up(&mut self) -> Result<(), String> {
        let turn = Transform::affine(Z_UP_TO_Y_UP).ok_or("the turn to Y up is not a placement")?;
        let key = self.ir.model.product_definitions.len();
        let id: ProductDefinitionId = id("product", key)?;
        let Some(root) = self.ir.model.product_definitions.iter_mut().find(|d| d.is_root()) else {
            return Err("the design has no root".into());
        };
        let owner = root.id.clone();
        let name = root.source_name.clone();
        let mut design = ProductDefinition::new(id.clone(), Storage::Embedded);
        design.kind = root.kind;
        design.source_name = name.clone();
        design.bodies = std::mem::take(&mut root.bodies);
        design.occurrences = std::mem::take(&mut root.occurrences);
        self.owners.insert(id.clone(), key);
        self.ir.model.product_definitions.push(design);
        self.occurrence(self.ir.model.occurrences.len(), &id, &owner, turn, name)?;
        self.ir.up_axis = Some(cadmpeg_ir::up_axis::UpAxis::Y);
        Ok(())
    }

    /// Each body with no exact shape becomes the mesh of the definition that holds it, which
    /// takes the body's name, colour, visibility and look ([`Writes::own_meshes`]). A look bound
    /// to the mesh itself (a render setup's textures) stays before the body's. A mesh with a
    /// collider is placed on its own, so its collider has something to stand on.
    fn own_meshes(&mut self) -> Result<(), String> {
        let exact: HashSet<&BodyId> = self.ir.geometry.regions.iter().map(|r| &r.body).collect();
        let shapeless: HashMap<BodyId, Body> =
            self.ir.geometry.bodies.iter().filter(|b| !exact.contains(&b.id)).map(|b| (b.id.clone(), b.clone())).collect();
        let owners: HashMap<BodyId, ProductDefinitionId> =
            self.ir.model.product_definitions.iter().flat_map(|d| d.bodies.iter().map(|b| (b.clone(), d.id.clone()))).collect();
        let mut meshes: HashMap<BodyId, TessellationId> = HashMap::new();
        for t in &mut self.ir.model.tessellations {
            let Some((body, definition)) = t.of.body().and_then(|b| Some((shapeless.get(b)?, owners.get(b)?))) else { continue };
            meshes.insert(body.id.clone(), t.id.clone());
            t.of = Meshed::Definition {
                definition: definition.clone(),
                name: body.name.as_deref().and_then(NonBlankString::new),
                color: body.color,
                visible: body.visible,
            };
        }
        let model = &mut self.ir.model;
        let own: HashSet<TessellationId> = model
            .appearance_bindings
            .iter()
            .filter_map(|b| match &b.target.entity {
                AppearanceTarget::Tessellation(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        model.appearance_bindings.retain_mut(|b| {
            let AppearanceTarget::Body(body) = &b.target.entity else { return true };
            let Some(mesh) = meshes.get(body) else { return true };
            if own.contains(mesh) {
                return false;
            }
            b.target.entity = AppearanceTarget::Tessellation(mesh.clone());
            true
        });
        for d in &mut model.product_definitions {
            d.bodies.retain(|b| !meshes.contains_key(b));
        }
        for s in &mut self.ir.design.scopes {
            s.unproduced.retain(|b| !meshes.contains_key(b));
        }
        self.ir.geometry.bodies.retain(|b| !meshes.contains_key(&b.id));
        self.place_colliding_meshes(&meshes, &owners, &shapeless)?;
        // The writer writes a placement of one mesh alone, both of one name, as that mesh, hidden
        // where the placement is: a hidden mesh that is all its definition holds hides the
        // definition's placements too.
        let model = &mut self.ir.model;
        let mut held: HashMap<&ProductDefinitionId, (usize, bool)> = HashMap::new();
        for t in &model.tessellations {
            if let Meshed::Definition { definition, visible, .. } = &t.of {
                let (count, hidden) = held.entry(definition).or_insert((0, true));
                *count += 1;
                *hidden &= *visible == Some(false);
            }
        }
        let hidden: HashSet<&ProductDefinitionId> = model
            .product_definitions
            .iter()
            .filter(|d| d.bodies.is_empty() && d.occurrences.is_empty() && held.get(&d.id) == Some(&(1, true)))
            .map(|d| &d.id)
            .collect();
        for o in model.occurrences.iter_mut().filter(|o| hidden.contains(&o.prototype)) {
            o.visible = Some(false);
        }
        Ok(())
    }

    /// Each collider of a body in `meshes` (the mesh the body became) goes on a placement of that
    /// mesh alone: a collider stands on a body or a placement, and the writer writes a placement
    /// of one mesh of its name as that mesh, collider and all. The mesh moves into a definition
    /// of its own, placed with no offset in the one that held it (`owners`), named as its body
    /// (`bodies`).
    fn place_colliding_meshes(
        &mut self,
        meshes: &HashMap<BodyId, TessellationId>,
        owners: &HashMap<BodyId, ProductDefinitionId>,
        bodies: &HashMap<BodyId, Body>,
    ) -> Result<(), String> {
        use cadmpeg_ir::physics::PhysicsTarget;
        let mut placed: HashMap<TessellationId, ProductDefinitionId> = HashMap::new();
        for i in 0..self.ir.model.colliders.len() {
            let Some(PhysicsTarget::Body { body }) = self.ir.model.colliders.get(i).map(|c| c.target.entity.clone()) else { continue };
            let (Some(mesh), Some(owner)) = (meshes.get(&body), owners.get(&body)) else { continue };
            let name = bodies.get(&body).and_then(|b| b.name.clone());
            let key = self.ir.model.product_definitions.len();
            let definition: ProductDefinitionId = id("product", key)?;
            let mut own = ProductDefinition::new(definition.clone(), Storage::Embedded);
            own.kind = Some(ProductDefinitionKind::Object);
            own.source_name = name.clone();
            self.owners.insert(definition.clone(), key);
            self.ir.model.product_definitions.push(own);
            let occurrence = self.occurrence(self.ir.model.occurrences.len(), &definition, owner, Transform::identity(), name)?;
            placed.insert(mesh.clone(), definition);
            if let Some(c) = self.ir.model.colliders.get_mut(i) {
                c.target.entity = PhysicsTarget::Occurrence { occurrence };
            }
        }
        for t in &mut self.ir.model.tessellations {
            if let Some(own) = placed.get(&t.id)
                && let Meshed::Definition { definition, .. } = &mut t.of
            {
                *definition = own.clone();
            }
        }
        Ok(())
    }

    /// Each definition placed once, holding one body and placing nothing, whose body is named
    /// other than the placement: the body moves to a definition of its own named as this one,
    /// placed in that placement with no offset and named after the body.
    /// The bodies whose names would not reach the file each get a definition of their own, placed
    /// where they are and named after the body: the writer keeps the whole name of a placement
    /// (`My Part` as the display name of the prim `My_Part`), of a body only its prim's. Such a
    /// placement of one body is written as that body's prim, so the file has the same prims.
    ///
    /// That is every body of a definition that holds one whose name is no prim name, or that two of
    /// them share as one (all of them, so they keep their order), and the only body of a definition
    /// placed once and placing nothing, when it is named other than the placement.
    fn keep_body_names(&mut self) -> Result<(), String> {
        let model = &self.ir.model;
        // Indexed once, so the pass stays linear in the definitions and placements.
        let names: HashMap<&BodyId, &str> = self.ir.geometry.bodies.iter().filter_map(|b| b.name.as_deref().map(|n| (&b.id, n))).collect();
        let mut placing: HashMap<&ProductDefinitionId, Vec<Option<&str>>> = HashMap::new();
        for o in &model.occurrences {
            placing.entry(&o.prototype).or_default().push(o.name.as_deref());
        }
        let mut moves: Vec<(usize, Vec<String>)> = Vec::new();
        for (index, d) in model.product_definitions.iter().enumerate() {
            let held: Vec<&str> = d.bodies.iter().map(|b| names.get(b).copied().unwrap_or("Body")).collect();
            // The one placement of a definition of one body is written as the body's prim.
            let lost = match (d.bodies.as_slice(), placing.get(&d.id).map(Vec::as_slice)) {
                ([body], Some([placed_as])) if d.occurrences.is_empty() => names.get(body).is_some_and(|name| *placed_as != Some(*name)),
                _ => {
                    let mut prims = HashSet::new();
                    held.iter().any(|name| crate::usd_names::prim_name(name) != *name || !prims.insert(*name))
                }
            };
            if lost {
                moves.push((index, held.into_iter().map(str::to_string).collect()));
            }
        }
        for (index, names) in moves {
            let Some(outer) = self.ir.model.product_definitions.get_mut(index) else { continue };
            let bodies = std::mem::take(&mut outer.bodies);
            let placed = std::mem::take(&mut outer.occurrences);
            let (owner, source_name) = (outer.id.clone(), outer.source_name.clone());
            for (body, name) in bodies.into_iter().zip(names) {
                let key = self.ir.model.product_definitions.len();
                let id: ProductDefinitionId = id("product", key)?;
                let mut inner = ProductDefinition::new(id.clone(), Storage::Embedded);
                inner.kind = Some(ProductDefinitionKind::Object);
                inner.source_name = source_name.clone();
                inner.bodies = vec![body];
                self.owners.insert(id.clone(), key);
                self.ir.model.product_definitions.push(inner);
                let key = self.ir.model.occurrences.len();
                self.occurrence(key, &id, &owner, Transform::identity(), Some(name))?;
            }
            // The bodies stay before what the definition places.
            if let Some(outer) = self.ir.model.product_definitions.get_mut(index) {
                outer.occurrences.extend(placed);
            }
        }
        Ok(())
    }

    /// The collider of body `body` (`b` in the design), as its collision shape asks: its mesh's
    /// convex hull (`auto` and `mesh`: a moving body collides convex), its bounding box or sphere,
    /// or none. A cylinder is written as the hull, with a warning.
    fn add_collider(
        &mut self,
        b: &ExportBody,
        body: &BodyId,
        shape: solidcraft_doc::CollisionShape,
        contact: Option<&(String, solidcraft_doc::ContactProperties)>,
    ) -> Result<(), String> {
        use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicsTarget};
        use solidcraft_doc::CollisionShape as Shape;
        let shape = match shape {
            Shape::None => return Ok(()),
            Shape::Auto | Shape::Mesh => ColliderShape::ConvexHull,
            Shape::Box => ColliderShape::BoundingBox,
            Shape::Sphere => ColliderShape::BoundingSphere,
            Shape::Cylinder => {
                self.warnings.push(format!(
                    "{}: OpenUSD has no cylinder fitted to a mesh: it collides as its convex hull",
                    clean(&b.name).unwrap_or_else(|| "a body".into())
                ));
                ColliderShape::ConvexHull
            }
        };
        let collider = Collider {
            id: id::<cadmpeg_ir::ids::ColliderId>("collider", self.ir.model.colliders.len())?,
            target: cadmpeg_ir::references::InstanceTarget::new(PhysicsTarget::Body { body: body.clone() }),
            shape,
            enabled: true,
            material: contact.map(|(name, c)| self.physics_material(name, c)).transpose()?,
        };
        self.ir.model.colliders.push(collider);
        Ok(())
    }

    /// The physics material of material `name` with contact properties `c`, made the first time.
    fn physics_material(&mut self, name: &str, c: &solidcraft_doc::ContactProperties) -> Result<cadmpeg_ir::ids::PhysicalMaterialId, String> {
        use cadmpeg_ir::scalar::NonNegativeReal;
        // By the design's own name: two names that clean to the same text are two materials.
        if let Some(id) = self.physics_materials.get(name) {
            return Ok(id.clone());
        }
        let id: cadmpeg_ir::ids::PhysicalMaterialId = id("physics-material", self.ir.model.physical_materials.len())?;
        self.physics_materials.insert(name.to_string(), id.clone());
        self.ir.model.physical_materials.push(cadmpeg_ir::physics::PhysicalMaterial {
            id: id.clone(),
            name: clean(name),
            density: None,
            static_friction: NonNegativeReal::new(c.static_friction),
            dynamic_friction: NonNegativeReal::new(c.dynamic_friction),
            restitution: NonNegativeReal::new(c.restitution),
        });
        Ok(id)
    }

    /// The mass of a body in its component's frame, independent of export mesh quality.
    fn add_mass(&mut self, b: &ExportBody, mass: &Option<Result<Option<BodyMass>, String>>, component: u64) {
        match mass {
            Some(Ok(Some(mp))) => self.masses.entry(component).or_default().push(*mp),
            Some(Ok(None)) => {
                self.warnings.push(format!("{}: not a closed solid: it adds no mass", clean(&b.name).unwrap_or_else(|| "a body".into())))
            }
            Some(Err(e)) => self.warnings.push(format!("{}: its mass could not be measured: {e}", clean(&b.name).unwrap_or_else(|| "a body".into()))),
            None => {}
        }
    }

    /// The render setup's textures of model body `b` of component `component`, with the matrix
    /// from its definition frame to its mesh's, when every shown placement (`shown`) has them
    /// alike; else none, with a warning when some placement has them. `glass` leaves the metallic
    /// map out of the comparison, as it is left out of the file.
    fn surface(&mut self, b: &ExportBody, component: u64, shown: &[Vec<u64>], glass: bool) -> Option<(&'a crate::SurfacePlan, Mat)> {
        let surfaces = self.surfaces;
        let bound: Vec<&crate::SurfacePlan> = surfaces.iter().filter(|p| p.definition == b.definition && p.component == component).collect();
        // The reference is a shown placement's: a hidden one's images do not count.
        let first = *bound.iter().find(|p| shown.contains(&p.path)).or(bound.first())?;
        let covered =
            !shown.is_empty() && shown.iter().all(|path| bound.iter().any(|p| &p.path == path && crate::export_textures::same(p, first, glass)));
        if !covered {
            self.warnings.push(format!(
                "{}: render setup `{}` gives its placements different images (or some none): written with its look, as the file gives a component's body one mesh",
                clean(&b.name).unwrap_or_else(|| "a body".into()),
                first.setup
            ));
            return None;
        }
        let to_mesh = match &b.offset {
            Some(offset) => solidcraft_doc::mat_mul(offset, &b.source_transform),
            None => b.source_transform,
        };
        Some((first, to_mesh))
    }

    /// Decal `d` with its corners at `corners` (in the frame of the definition that holds it): a
    /// body of its own named after it, its two-sided quad as its mesh and its image as its look.
    /// `None`, with a warning, when it cannot be written.
    fn decal(&mut self, d: &crate::DecalPlan, corners: [[f64; 3]; 4]) -> Result<Option<BodyId>, String> {
        let shown = clean(&d.name).unwrap_or_else(|| "a decal".into());
        let Some((points, normals, triangles, coordinates)) = crate::export_textures::decal_quad(corners) else {
            self.warnings.push(format!("decal `{shown}`: its corners give no plane: left out"));
            return Ok(None);
        };
        let Some(textures) = crate::export_textures::decal_references(&d.image, &mut self.texture_assets, &mut self.ir.model.assets) else {
            self.warnings.push(format!("decal `{shown}`: its image is neither PNG nor JPEG: left out"));
            return Ok(None);
        };
        // Its quad counts towards the file's size, as a body's mesh does.
        if self.charge(points.len(), triangles.len()).is_none() {
            return Err(format!(
                "decal `{shown}`: the meshes are too large for the file (at most {} MiB); export fewer bodies or pictures, or use standard quality",
                MAX_BYTES >> 20
            ));
        }
        let n = self.decal_count;
        self.decal_count += 1;
        let prefix = format!("solidcraft:decal-{n:09}");
        let body: BodyId = BodyId::try_from(format!("{prefix}:body#0")).map_err(|_| format!("{prefix}: not a CADIR identity"))?;
        let tessellation = cadmpeg_ir::tessellation::TessellationId::try_from(format!("{prefix}:tessellation#0"))
            .map_err(|_| format!("{prefix}: not a CADIR identity"))?;
        let positions = points.iter().map(|p| Point3::new(p[0], p[1], p[2])).collect();
        let normals = normals.iter().map(|v| Vector3::new(v[0], v[1], v[2])).collect();
        let lanes = TessellationMesh::from_list_lanes(positions, triangles, Some(normals)).map_err(|e| e.to_string())?;
        let mesh = Tessellation::new(tessellation.clone(), lanes, Vec::new())
            .map_err(|e| e.to_string())?
            .with_of(Meshed::Body { body: body.clone(), faces: Vec::new() })
            .with_texture_coordinates(vec![coordinates])
            .map_err(|e| e.to_string())?;
        self.ir.geometry.bodies.push(Body {
            id: body.clone(),
            kind: BodyKind::General,
            transform: None,
            name: Some(shown.clone()),
            color: None,
            visible: None,
            unstated: None,
        });
        self.ir.model.tessellations.push(mesh);
        let appearance: AppearanceId = id("decal-appearance", n)?;
        self.ir.model.appearances.push(Appearance {
            id: appearance.clone(),
            name: Some(shown),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Color::new(1.0, 1.0, 1.0, 1.0),
            properties: BTreeMap::new(),
            textures,
        });
        self.bind(AppearanceTarget::Tessellation(tessellation), appearance)?;
        Ok(Some(body))
    }

    /// The render setup's optics of model body `b` of component `component`, when every shown
    /// placement (`shown`) has them alike; else none, with a warning when some placement has them.
    fn optics_of(&mut self, b: &ExportBody, component: u64, shown: &[Vec<u64>]) -> Option<&'a crate::OpticsPlan> {
        let all = self.optics;
        let bound: Vec<&crate::OpticsPlan> = all.iter().filter(|p| p.definition == b.definition && p.component == component).collect();
        // The reference is a shown placement's: a hidden one's optics do not count.
        let first = *bound.iter().find(|p| shown.contains(&p.path)).or(bound.first())?;
        let alike = |p: &crate::OpticsPlan| (p.ior, p.absorption_per_mm, p.thin_sheet) == (first.ior, first.absorption_per_mm, first.thin_sheet);
        let covered = !shown.is_empty() && shown.iter().all(|path| bound.iter().any(|p| &p.path == path && alike(p)));
        if !covered {
            self.warnings.push(format!(
                "{}: render setup `{}` gives its placements different optics (or some none): written without them, as the file gives a component's body one look",
                clean(&b.name).unwrap_or_else(|| "a body".into()),
                first.setup
            ));
            return None;
        }
        Some(first)
    }

    /// The appearance `plain` (else one of colour `colour`) with `optics`' properties, made once.
    fn with_optics(&mut self, plain: Option<AppearanceId>, colour: Option<Color>, optics: &crate::OpticsPlan) -> Result<AppearanceId, String> {
        let properties = crate::export_textures::optics_properties(optics);
        // With no appearance of its own, the colour it falls back to tells two apart too.
        let fallback = if plain.is_none() { colour.map(|c| [c.r(), c.g(), c.b(), c.a()].map(f64::to_bits)) } else { None };
        let key = (plain.clone(), format!("{:?}", (properties.as_slice(), fallback)));
        if let Some(id) = self.optical.get(&key) {
            return Ok(id.clone());
        }
        let id: AppearanceId = id("optics-appearance", self.optical.len())?;
        let base = plain.as_ref().and_then(|p| self.ir.model.appearances.iter().find(|a| a.id == *p)).cloned();
        let mut appearance = base.unwrap_or_else(|| Appearance {
            id: id.clone(),
            name: None,
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: colour,
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        appearance.id = id.clone();
        appearance.name = Some(match &appearance.name {
            Some(n) => format!("{n} {}", optics.setup),
            None => optics.setup.clone(),
        });
        for (name, value) in properties {
            if let (Some(name), Some(value)) = (NonBlankString::new(name), FiniteReal::new(value)) {
                appearance.properties.insert(name, value);
            }
        }
        self.ir.model.appearances.push(appearance);
        self.optical.insert(key, id.clone());
        Ok(id)
    }

    /// The appearance `plain` (else one of colour `colour`) with `plan`'s images, made once.
    fn textured(
        &mut self,
        plain: Option<AppearanceId>,
        colour: Option<Color>,
        plan: &crate::SurfacePlan,
        refs: &[cadmpeg_ir::appearance::TextureRef],
    ) -> Result<AppearanceId, String> {
        // With no appearance of its own, the colour it falls back to tells two apart too.
        let fallback = if plain.is_none() { colour.map(|c| [c.r(), c.g(), c.b(), c.a()].map(f64::to_bits)) } else { None };
        let projection =
            format!("{:?}", (plan.origin, plan.u, plan.v, plan.flip_v, fallback, refs.iter().map(|r| (&r.slot, &r.asset_guid)).collect::<Vec<_>>()));
        let key = (plain.clone(), projection);
        if let Some(id) = self.textured.get(&key) {
            return Ok(id.clone());
        }
        let id: AppearanceId = id("textured-appearance", self.textured.len())?;
        let base = plain.as_ref().and_then(|p| self.ir.model.appearances.iter().find(|a| a.id == *p)).cloned();
        let mut appearance = base.unwrap_or_else(|| Appearance {
            id: id.clone(),
            name: None,
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: colour,
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        appearance.id = id.clone();
        appearance.name = Some(match &appearance.name {
            Some(n) => format!("{n} {}", plan.setup),
            None => plan.setup.clone(),
        });
        appearance.textures = refs.to_vec();
        self.ir.model.appearances.push(appearance);
        self.textured.insert(key, id.clone());
        Ok(id)
    }

    /// Body `id` written hidden.
    fn hide(&mut self, id: &BodyId) {
        if let Some(body) = self.ir.geometry.bodies.iter_mut().find(|x| x.id == *id) {
            body.visible = Some(false);
        }
    }

    /// A product definition named `name` holding `bodies`, with its id: the document's root (the
    /// file itself, written as its root prim where it has one) when `root`, else a component
    /// stored in the file that places it.
    fn definition(&mut self, key: usize, name: &str, bodies: Vec<BodyId>, root: bool) -> Result<ProductDefinitionId, String> {
        let id: ProductDefinitionId = id("product", key)?;
        let mut d = if root {
            ProductDefinition::root(id.clone(), ExternalDocument::default())
        } else {
            ProductDefinition::new(id.clone(), Storage::Embedded)
        };
        d.kind = Some(ProductDefinitionKind::Part);
        d.source_name = Some(name.to_string());
        d.bodies = bodies;
        self.owners.insert(id.clone(), self.ir.model.product_definitions.len());
        self.ir.model.product_definitions.push(d);
        Ok(id)
    }

    /// Occurrence number `key` of `definition` in definition `owner` (last among those it places),
    /// placed there by `placement`.
    fn occurrence(
        &mut self,
        key: usize,
        definition: &ProductDefinitionId,
        owner: &ProductDefinitionId,
        placement: Transform,
        name: Option<String>,
    ) -> Result<cadmpeg_ir::ids::OccurrenceId, String> {
        let id: cadmpeg_ir::ids::OccurrenceId = id("occurrence", key)?;
        let Some(owning) = self.owners.get(owner).and_then(|&i| self.ir.model.product_definitions.get_mut(i)) else {
            return Err(format!("{owner}: no such definition"));
        };
        owning.occurrences.push(id.clone());
        let mut occurrence = Occurrence::new(id.clone(), definition.clone(), Some(placement));
        occurrence.name = name;
        self.ir.model.occurrences.push(occurrence);
        Ok(id)
    }

    /// The chosen bodies, where the design shows them, in one root definition named `root`.
    fn flat(&mut self, root: &str) -> Result<(), String> {
        let model = self.model;
        let sel = model.shown.as_ref().map_err(Clone::clone)?;
        let mut ids = Vec::with_capacity(sel.len());
        for (k, shown) in sel.iter().enumerate() {
            self.index = k;
            let b = &shown.body;
            let meshes = self.ir.model.tessellations.len();
            let surface = self.surfaces.iter().find(|p| p.world == b.name).map(|p| (p, b.source_transform));
            let optics = self.optics.iter().find(|p| p.world == b.name);
            match self.body(b, &b.name, surface, optics)? {
                Some(id) => {
                    if shown.hidden {
                        self.hide(&id);
                    }
                    ids.push(id);
                }
                // Written as a mesh of its own, which the writer gives no visibility.
                None if shown.hidden && self.ir.model.tessellations.len() > meshes => {
                    self.warnings.push(format!(
                        "{}: hidden, but written shown: cadmpeg's {} writer gives a mesh no visibility",
                        clean(&b.name).unwrap_or_else(|| "a body".into()),
                        self.writes.label
                    ));
                }
                None => {}
            }
        }
        for d in self.decals {
            if let Some(id) = self.decal(d, d.world)? {
                ids.push(id);
            }
        }
        if self.writes.products {
            // The root definition, named: written as the file's root prim.
            self.definition(0, root, ids, true)?;
        }
        Ok(())
    }

    /// The design's components as definitions and its placements as occurrences, the design
    /// itself the root definition named `root`. `model` is the model before placing: each body
    /// in its component's frame (taken there by its offset, as the world placement takes it).
    fn assembly(&mut self, structure: &crate::Structure, root: &str) -> Result<(), String> {
        // Definition keys: 0 the design, then each component in order.
        let mut keys: HashMap<u64, usize> = HashMap::new();
        keys.insert(0, 0);
        let mut names = vec![root.to_string()];
        for c in &structure.components {
            if keys.contains_key(&c.id) {
                continue;
            }
            keys.insert(c.id, names.len());
            names.push(clean(&c.name).unwrap_or_else(|| format!("Component {}", c.id)));
        }
        let mut owned: Vec<Vec<BodyId>> = vec![Vec::new(); names.len()];
        // The paths of each component's shown placements: a hidden placement hides what it
        // places, so a body's own state counts in the others only.
        let shown = &structure.shown;
        for (k, part) in structure.parts.iter().enumerate() {
            self.index = k;
            let (b, owner) = (&part.body, part.component);
            let Some(&key) = keys.get(&owner) else { continue };
            if let Some(e) = &part.frame_error {
                self.warnings.push(format!("{}: not written: it could not be taken into its component's frame: {e}", b.name));
                continue;
            }
            let placements = shown.get(&owner).map(Vec::as_slice).unwrap_or_default();
            let optics = self.optics_of(b, owner, placements);
            let surface = self.surface(b, owner, placements, optics.is_some());
            if let Some(id) = self.body(b, &b.definition, surface, optics)?
                && let Some(list) = owned.get_mut(key)
            {
                let paths = shown.get(&owner).map(Vec::as_slice).unwrap_or_default();
                let hidden_in = part.hidden_in;
                if hidden_in > 0 && hidden_in == paths.len() {
                    self.hide(&id);
                } else if hidden_in > 0 {
                    self.warnings.push(format!(
                        "{}: hidden in {hidden_in} of the {} shown placements of its component: written shown, as the file gives a component's body one visibility",
                        clean(&b.name).unwrap_or_else(|| "a body".into()),
                        paths.len()
                    ));
                }
                if self.physics {
                    self.add_mass(b, &part.mass, owner);
                    if part.closed || !hull_of_mesh(part.collision) {
                        self.add_collider(b, &id, part.collision, part.contact.as_ref())?;
                    } else {
                        self.warnings.push(format!(
                            "{}: not a closed solid: it has no collision (a box, sphere or cylinder can be chosen with body.collision)",
                            clean(&b.name).unwrap_or_else(|| "a body".into())
                        ));
                    }
                }
                list.push(id);
            }
        }
        for d in self.decals {
            let Some(&key) = keys.get(&d.component) else { continue };
            if let Some(id) = self.decal(d, d.local)?
                && let Some(list) = owned.get_mut(key)
            {
                list.push(id);
            }
        }
        let mut definitions = Vec::with_capacity(names.len());
        for (key, (name, bodies)) in names.iter().zip(owned).enumerate() {
            definitions.push(self.definition(key, name, bodies, key == 0)?);
        }
        let Some(design) = definitions.first().cloned() else { return Err("the design has no root".into()) };
        // The placed instances, walked from the root, as the design's own walk caps them. Each
        // parent's children keep their order among all its children; one whose component has
        // no definition is left out here, once, not on every instance of its parent.
        let mut children: HashMap<u64, Vec<(&crate::ExportPlacement, ProductDefinitionId)>> = HashMap::new();
        for o in &structure.placements {
            if let Some(definition) = keys.get(&o.component).and_then(|k| definitions.get(*k)) {
                children.entry(o.parent).or_default().push((o, definition.clone()));
            }
        }
        // The placements written are exactly those the design's own walk reaches
        // (`Document::placements`, which the display and the world model take), capped where it
        // caps them: a placement the design shows is written, and none it leaves out.
        let walked = &structure.walked;
        let mut cut = !structure.complete;
        // CADIR 11 places a component's children in its definition. A component with children
        // placed on more than one path would share them between its placements, so the cutoff,
        // a placement hidden on one path only, and a joint's or grounding's end could not tell
        // them apart: each such placement gets a definition of its own (named as the component),
        // which places the component's bodies (its shared definition, at no offset) and its own
        // children. A part placed on many paths, or a subassembly placed once, is shared as it is.
        // Every occurrence is then one placement path, its world placement composed along it.
        let mut paths: HashMap<u64, usize> = HashMap::new();
        let component_of: HashMap<u64, u64> = structure.placements.iter().map(|o| (o.id, o.component)).collect();
        for path in walked {
            if let Some(c) = path.last().and_then(|o| component_of.get(o)) {
                *paths.entry(*c).or_default() += 1;
            }
        }
        let has_bodies = |b: &Self, d: &ProductDefinitionId| {
            b.owners.get(d).and_then(|&i| b.ir.model.product_definitions.get(i)).is_some_and(|d| !d.bodies.is_empty())
        };
        let mut stack = vec![(0u64, Vec::new(), design.clone(), solidcraft_doc::IDENTITY)];
        let mut placed_ids: HashMap<Vec<u64>, (Vec<cadmpeg_ir::ids::OccurrenceId>, Mat)> = HashMap::new();
        let mut made = 0usize;
        let mut wrappers = 0usize;
        while let Some((component, path, owner, world)) = stack.pop() {
            for (o, definition) in children.get(&component).into_iter().flatten() {
                let mut placed: Vec<u64> = path.clone();
                placed.push(o.id);
                if !walked.contains(&placed) {
                    cut = true;
                    continue;
                }
                let Some(placement) = transform(&o.transform) else {
                    return Err(format!("{}: its placement is not a finite number", o.name));
                };
                let nested = children.get(&o.component).is_some_and(|c| !c.is_empty());
                let target = if nested && paths.get(&o.component).copied().unwrap_or(0) > 1 {
                    let name = keys.get(&o.component).and_then(|k| names.get(*k)).cloned().unwrap_or_default();
                    let wrapper = self.definition(names.len() + wrappers, &name, Vec::new(), false)?;
                    wrappers += 1;
                    if has_bodies(self, definition) {
                        self.occurrence(made, definition, &wrapper, Transform::identity(), None)?;
                        made += 1;
                    }
                    wrapper
                } else {
                    definition.clone()
                };
                // A component placed once may give its placement its own name.
                let name = match keys.get(&o.component).and_then(|k| names.get(*k)) {
                    Some(component) if self.component_names && paths.get(&o.component).copied().unwrap_or(0) == 1 => Some(component.clone()),
                    _ => clean(&o.name),
                };
                let id = self.occurrence(made, &target, &owner, placement, name)?;
                made += 1;
                if structure.hidden_placements.contains(&placed)
                    && let Some(occurrence) = self.ir.model.occurrences.last_mut()
                {
                    occurrence.visible = Some(false);
                }
                // The occurrences along the path, outermost first, and where the path puts its part.
                let mut ids = placed_ids.get(&path).map(|(ids, _)| ids.clone()).unwrap_or_default();
                ids.push(id);
                let at = solidcraft_doc::mat_mul(&world, &o.transform);
                placed_ids.insert(placed.clone(), (ids, at));
                stack.push((o.component, placed, target, at));
            }
        }

        if cut {
            self.warnings.push(format!(
                "the assembly is too large or too deep: placements past {} levels or {} in all were left out",
                solidcraft_doc::MAX_PLACEMENT_DEPTH,
                solidcraft_doc::MAX_PLACEMENTS
            ));
        }
        if self.physics
            && let Some(design_physics) = &self.model.physics
        {
            let physics = crate::export_physics::build(design_physics, &structure.placements, &placed_ids, &design, &self.masses, &self.simulation)?;
            self.warnings.extend(physics.warnings);
            self.joints(&design, physics.joints)?;
            self.ir.model.mass_properties.extend(physics.masses);
            self.ir.model.rigid_bodies.extend(physics.rigid_bodies);
            self.ir.model.articulations.extend(physics.articulations);
            self.ir.model.physics_scenes.extend(physics.scenes);
            self.ir.model.solver_settings.extend(physics.settings);
        }
        Ok(())
    }

    /// The joint features `joints` of the root definition `root`, in its design: an unordered
    /// group, the root container of the root's design scope, as cadmpeg's OpenUSD reader states
    /// the joints it reads.
    fn joints(&mut self, root: &ProductDefinitionId, joints: Vec<cadmpeg_ir::design::feature::Feature>) -> Result<(), String> {
        use cadmpeg_ir::design::container::{Container, UnorderedKind};
        use cadmpeg_ir::design::refs::Member;
        use cadmpeg_ir::design::scope::DesignScope;
        if joints.is_empty() {
            return Ok(());
        }
        let group = cadmpeg_ir::ids::Identity::try_from("solidcraft:design:container#joints".to_string())
            .map(cadmpeg_ir::design::ids::ContainerId::from)
            .map_err(|_| "solidcraft:design:container#joints is not a CADIR identity".to_string())?;
        self.ir.design.containers.push(Container::Unordered {
            id: group.clone(),
            name: None,
            kind: UnorderedKind::Group,
            members: joints.iter().map(|j| Member::Feature(j.id.clone())).collect(),
        });
        // No feature produces the bodies: every body of the design's definitions is as it is.
        let unproduced = self.ir.model.product_definitions.iter().flat_map(|d| d.bodies.iter().cloned()).collect();
        self.ir.design.scopes.push(DesignScope {
            definition: root.clone(),
            roots: vec![group],
            active_configuration: None,
            active_arrangements: Default::default(),
            occurrences: Default::default(),
            current: Vec::new(),
            unproduced,
            unstated: None,
        });
        self.ir.design.features.extend(joints);
        Ok(())
    }

    /// The appearance of `look`, made the first time it is asked for.
    fn appearance(&mut self, look: &Look) -> Result<AppearanceId, String> {
        let pbr = look.pbr.map(|p| [("metallic", p.metallic()), ("roughness", p.roughness()), ("ior", p.dielectric_ior())]);
        self.appearance_with(look_key(look), pbr.as_ref().map_or(&[], |p| p.as_slice()))
    }

    /// The appearance of a body with no look and no colour: `rgb`, not a metal and half rough, as
    /// the GLB export writes such a body.
    fn default_appearance(&mut self, rgb: [u8; 3], opacity: f64) -> Result<AppearanceId, String> {
        // No index of refraction is written; a look's is never 0, so its key is never this one.
        let key = (DEFAULT_LOOK.to_string(), rgb, opacity.to_bits(), Some([PLAIN_METALLIC, PLAIN_ROUGHNESS, 0.0].map(f64::to_bits)));
        self.appearance_with(key, &[("metallic", PLAIN_METALLIC), ("roughness", PLAIN_ROUGHNESS)])
    }

    /// The appearance `key` tells apart, with the PBR parameters `pbr`, made the first time it is
    /// asked for.
    fn appearance_with(&mut self, key: LookKey, pbr: &[(&str, f64)]) -> Result<AppearanceId, String> {
        if let Some(id) = self.looks.get(&key) {
            return Ok(id.clone());
        }
        let id: AppearanceId = id("appearance", self.looks.len())?;
        let mut properties = BTreeMap::new();
        for (k, v) in pbr {
            if let (Some(k), Some(v)) = (NonBlankString::new(*k), FiniteReal::new(*v)) {
                properties.insert(k, v);
            }
        }
        let (name, rgb, opacity, _) = &key;
        self.ir.model.appearances.push(Appearance {
            id: id.clone(),
            name: clean(name),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: colour(*rgb, f64::from_bits(*opacity)),
            properties,
            textures: Vec::new(),
        });
        self.looks.insert(key, id.clone());
        Ok(id)
    }

    fn bind(&mut self, target: AppearanceTarget, appearance: AppearanceId) -> Result<(), String> {
        let id = id("binding", self.bindings)?;
        self.bindings += 1;
        // Bound in the definition that holds the entity: in every placement of it.
        self.ir.model.appearance_bindings.push(AppearanceBinding {
            id,
            target: InstanceTarget::new(target),
            appearance,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        });
        Ok(())
    }

    /// Body `b` (its looks), its geometry `geometry` (the body itself, or taken into its
    /// component's frame), named `name`: its B-rep and, where the writer takes one, its mesh.
    /// `None` when nothing of it could be written, with a warning naming it, or when it is
    /// written as a mesh of its own, with no body record ([`Writes::bound_meshes`]).
    fn body(
        &mut self,
        b: &ExportBody,
        name: &str,
        surface: Option<(&'a crate::SurfacePlan, Mat)>,
        optics: Option<&'a crate::OpticsPlan>,
    ) -> Result<Option<BodyId>, String> {
        let shown = clean(&b.name).unwrap_or_else(|| "a body".into());
        let n = self.bodies;
        self.bodies += 1;
        let prefix = format!("solidcraft:body-{n:09}");
        let name = clean(name).unwrap_or_else(|| shown.clone());
        let label = self.writes.label;
        // Each record face's CADIR face, when the exact shape is written.
        let mut brep_faces = Vec::new();
        let mut brep = if b.is_mesh || self.meshes_only {
            None
        } else {
            match self.brep(b, &prefix, &name) {
                Ok(written) => {
                    brep_faces = written.faces;
                    Some(written.body)
                }
                Err(e) => {
                    self.warnings.push(format!("{shown}: written as its mesh only: its exact shape could not be: {e}"));
                    None
                }
            }
        };
        let mesh = if brep.is_some() && !self.writes.brep_meshes {
            None
        } else {
            let made = self.mesh(b, &shown);
            if matches!(made, Err(Unmeshed::Wanted)) {
                return Ok(None);
            }
            // Asked for meshes only, but the mesh cannot be made: the exact shape is what is left.
            let instead = shape_instead(&made, self.meshes_only, b.is_mesh).then(|| self.brep(b, &prefix, &name).ok()).flatten();
            match (instead, made) {
                (Some(written), Err(Unmeshed::Failed(e))) => {
                    self.warnings
                        .push(format!("{shown}: its mesh could not be made ({e}): written as its exact shape, although the file is meshes only"));
                    brep_faces = written.faces;
                    brep = Some(written.body);
                    None
                }
                (_, made) => kept_without_mesh(made, brep.is_some(), &shown, &mut self.warnings)?,
            }
        };
        let has_brep = brep.is_some();
        // The body record just appended, so a look does not scan the list for its id.
        let (id, pushed) = match brep {
            Some(id) => (Some(id), None),
            None if self.writes.bound_meshes => {
                let id: BodyId = BodyId::try_from(format!("{prefix}:body#0")).map_err(|_| format!("{prefix}: not a CADIR identity"))?;
                let index = self.ir.geometry.bodies.len();
                self.ir.geometry.bodies.push(Body {
                    id: id.clone(),
                    kind: BodyKind::General,
                    transform: None,
                    name: Some(name.clone()),
                    color: None,
                    visible: None,
                    unstated: None,
                });
                (Some(id), Some(index))
            }
            None => (None, None),
        };
        // Looks: the body's, else its colour; and each face's own.
        let look = b.look.clone();
        let mut face_looks: BTreeMap<u32, AppearanceId> = BTreeMap::new();
        let faces = &b.face_looks;
        // The body's own appearance, for its textured variant.
        let mut own: Option<AppearanceId> = None;
        match &id {
            Some(id) if self.writes.appearances => {
                match &look {
                    Some(look) => {
                        let mut a = self.appearance(look)?;
                        if let Some(o) = optics {
                            a = self.with_optics(Some(a), None, o)?;
                        }
                        own = Some(a.clone());
                        self.bind(AppearanceTarget::Body(id.clone()), a)?;
                    }
                    None => {
                        self.set_colour(id, b, pushed);
                        if let Some(o) = optics {
                            let colour = pushed
                                .and_then(|i| self.ir.geometry.bodies.get(i))
                                .filter(|x| x.id == *id)
                                .or_else(|| self.ir.geometry.bodies.iter().find(|x| x.id == *id))
                                .and_then(|x| x.color);
                            let a = self.with_optics(None, colour, o)?;
                            own = Some(a.clone());
                            self.bind(AppearanceTarget::Body(id.clone()), a)?;
                        } else if let (Some(rgb), None) = (self.default_colour, b.colour) {
                            let a = self.default_appearance(rgb, b.opacity)?;
                            own = Some(a.clone());
                            self.bind(AppearanceTarget::Body(id.clone()), a)?;
                        }
                    }
                }
                if let Some(o) = optics {
                    self.warnings.push(format!(
                        "{shown}: the optics of render setup `{}` are written as the MaterialX shader's transmission: a reader of the preview surface alone shows it opaque",
                        o.setup
                    ));
                }
                if self.writes.bound_meshes {
                    for (face, look) in faces {
                        let mut a = self.appearance(look)?;
                        if let Some(o) = optics {
                            a = self.with_optics(Some(a), None, o)?;
                        }
                        if let Ok(face) = u32::try_from(*face) {
                            face_looks.insert(face, a);
                        }
                    }
                }
            }
            Some(id) => {
                match &look {
                    Some(look) => {
                        let color = colour(look.color, look.opacity);
                        match pushed.and_then(|i| self.ir.geometry.bodies.get_mut(i)) {
                            Some(body) => body.color = color,
                            None => {
                                if let Some(body) = self.ir.geometry.bodies.iter_mut().find(|x| x.id == *id) {
                                    body.color = color;
                                }
                            }
                        }
                    }
                    None => self.set_colour(id, b, pushed),
                }
                if !faces.is_empty() {
                    self.warnings
                        .push(format!("{shown}: the colours of its own faces are not written: cadmpeg's {label} writer writes one colour a body"));
                }
            }
            None => {
                if look.is_some() || b.colour.is_some() || !faces.is_empty() {
                    self.warnings
                        .push(format!("{shown}: written as a mesh without its name or colour: cadmpeg's {label} writer writes a mesh without them"));
                } else {
                    self.warnings.push(format!("{shown}: written as a mesh without its name: cadmpeg's {label} writer writes a mesh without one"));
                }
            }
        }
        let Some(mesh) = mesh else {
            // No mesh beside the exact shape (STEP): each face's own look is bound to its B-rep
            // face, as there are no triangles to bind it to.
            for (face, a) in face_looks {
                match brep_faces.get(face as usize).cloned().flatten() {
                    Some(f) => self.bind(AppearanceTarget::Face(f), a)?,
                    None => self.warnings.push(format!("{shown}: the colour of its face {face} is not written: the face is not in its exact shape")),
                }
            }
            return Ok(id);
        };
        // A render setup's textures: the mesh's coordinates in its images, and the body's and its
        // faces' appearances with the images, bound to the mesh (the exact shape keeps the plain
        // look).
        let mut textures = None;
        if let (Some((plan, to_mesh)), Some(id), true) = (surface, &id, self.writes.appearances) {
            match crate::export_textures::coordinates(&mesh.positions, plan, &to_mesh) {
                Some(coordinates) => {
                    let mut refs =
                        crate::export_textures::references(plan, &mut self.texture_assets, &mut self.ir.model.assets, &shown, &mut self.warnings);
                    // Glass transmits: a metallic map would drive OpenPBR's metalness, which takes
                    // the transmission away, so a body given optics is written without it.
                    if let Some(o) = optics
                        && refs.iter().any(|r| r.slot.starts_with("metallic"))
                    {
                        refs.retain(|r| !r.slot.starts_with("metallic"));
                        self.warnings.push(format!(
                            "{shown}: the metallic image of render setup `{}` is not written, as its optics make it glass, which a metal does not transmit",
                            o.setup
                        ));
                    }
                    if !refs.is_empty() {
                        let colour = self.ir.geometry.bodies.iter().find(|x| x.id == *id).and_then(|x| x.color);
                        let body_look = self.textured(own.clone(), colour, plan, &refs)?;
                        for a in face_looks.values_mut() {
                            *a = self.textured(Some(a.clone()), None, plan, &refs)?;
                        }
                        textures = Some((coordinates, body_look));
                    }
                }
                None => {
                    self.warnings.push(format!("{shown}: the projection of render setup `{}` is not finite: written without its images", plan.setup))
                }
            }
        }
        let (coordinates, textured_look) = textures.unzip();
        let written = self.tessellation(&prefix, id.as_ref(), &mesh, &face_looks, coordinates);
        if written.is_err() {
            // Not written, so its size is not the file's.
            let solidcraft_geom::Mesh { triangles, .. } = mesh;
            self.refund(mesh.positions.len(), triangles.len());
        }
        match written {
            Ok(()) => {
                if let Some(a) = textured_look {
                    let t = cadmpeg_ir::tessellation::TessellationId::try_from(format!("{prefix}:tessellation#0"))
                        .map_err(|_| format!("{prefix}: not a CADIR identity"))?;
                    self.bind(AppearanceTarget::Tessellation(t), a)?;
                }
            }
            Err(e) if has_brep => self.warnings.push(format!("{shown}: its mesh was not written ({e}), so the file's writer meshes it")),
            Err(e) => {
                self.warnings.push(format!("{shown}: not written: {e}"));
                if let Some(id) = &id {
                    self.ir.geometry.bodies.retain(|x| x.id != *id);
                    self.ir.model.appearance_bindings.retain(|x| x.target.entity != AppearanceTarget::Body(id.clone()));
                }
                return Ok(None);
            }
        }
        Ok(id)
    }

    /// A body with no look but a colour (an imported one) carries that colour. `pushed` is its
    /// record's index when this call appended it.
    fn set_colour(&mut self, id: &BodyId, b: &ExportBody, pushed: Option<usize>) {
        if let Some(c) = b.colour {
            let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let color = colour(c.map(to8), b.opacity);
            let body = match pushed {
                Some(i) => self.ir.geometry.bodies.get_mut(i).filter(|x| x.id == *id),
                None => self.ir.geometry.bodies.iter_mut().find(|x| x.id == *id),
            };
            if let Some(body) = body {
                body.color = color;
            }
        }
    }

    /// `b`'s exact shape written as body `name` under `prefix`, once the writer takes it
    /// ([`Writes::admit`]).
    fn brep(&mut self, b: &ExportBody, prefix: &str, name: &str) -> Result<Written, String> {
        let record = b.record.as_ref().map_err(Clone::clone)?;
        if let Some(admit) = self.writes.admit {
            let mut alone = CadIr::empty();
            let tolerance = write_body(&mut alone.geometry, record, prefix, Some(name))?.tolerance;
            if let Some(t) = PositiveLength::new(tolerance) {
                alone.tolerances.linear = t;
            }
            if !self.writes.planar_pcurves {
                without_planar_pcurves(&mut alone);
            }
            if self.writes.nurbs_pcurves {
                nurbs_pcurves_only(&mut alone);
            }
            alone.finalize();
            admit(&alone).map_err(|e| format!("cadmpeg's {} writer cannot write it yet ({e})", self.writes.label))?;
        }
        let w = write_body(&mut self.ir.geometry, record, prefix, Some(name))?;
        let tolerance = w.tolerance;
        if tolerance.is_finite() && tolerance > 0.0 {
            self.tolerance = Some(self.tolerance.map_or(tolerance, |t| t.max(tolerance)));
        }
        Ok(w)
    }

    /// `b`'s mesh at the export's quality, within the file's size cap.
    fn mesh(&mut self, b: &ExportBody, shown: &str) -> Result<solidcraft_geom::Mesh, Unmeshed> {
        let Some(given) = b.mesh.as_ref() else {
            if !self.wanted.contains(&self.index) {
                self.wanted.push(self.index);
            }
            return Err(Unmeshed::Wanted);
        };
        let mesh = given.clone().map_err(|e| Unmeshed::Failed(format!("could not be meshed: {e}")))?;
        let solidcraft_geom::Mesh { triangles, .. } = &mesh;
        if triangles.is_empty() {
            return Err(Unmeshed::Failed("could not be meshed: no face gave triangles".into()));
        }
        self.charge(mesh.positions.len(), triangles.len()).ok_or_else(|| {
            Unmeshed::TooLarge(format!(
                "{shown}: the meshes are too large for the file (at most {} MiB); export fewer bodies or use standard quality",
                MAX_BYTES >> 20
            ))
        })?;
        Ok(mesh)
    }

    /// `points` points and `triangles` triangles added to the meshes written; `None`, adding
    /// nothing, when they would take the meshes past [`MAX_BYTES`].
    fn charge(&mut self, points: usize, triangles: usize) -> Option<()> {
        let size = points
            .checked_mul(BYTES_PER_POINT)
            .zip(triangles.checked_mul(BYTES_PER_TRIANGLE))
            .and_then(|(p, t)| p.checked_add(t))
            .and_then(|n| n.checked_add(self.bytes))
            .filter(|n| *n <= MAX_BYTES)?;
        self.bytes = size;
        Some(())
    }

    /// Take back what [`Self::charge`] added for `points` points and `triangles` triangles, for
    /// a mesh it charged that is not written after all.
    fn refund(&mut self, points: usize, triangles: usize) {
        let size = points.saturating_mul(BYTES_PER_POINT).saturating_add(triangles.saturating_mul(BYTES_PER_TRIANGLE));
        self.bytes = self.bytes.saturating_sub(size);
    }

    /// `mesh` as the tessellation of body `body` (a mesh of its own when `None`), the triangles of
    /// each face in `face_looks` a triangle group bound to that face's appearance.
    fn tessellation(
        &mut self,
        prefix: &str,
        body: Option<&BodyId>,
        mesh: &solidcraft_geom::Mesh,
        face_looks: &BTreeMap<u32, AppearanceId>,
        coordinates: Option<cadmpeg_ir::tessellation::TextureCoordinates>,
    ) -> Result<(), String> {
        let solidcraft_geom::Mesh { triangles, tri_face, .. } = mesh;
        if triangles.is_empty() {
            return Err("its mesh has no triangles".into());
        }
        let root: ProductDefinitionId = id("product", 0)?;
        let id = cadmpeg_ir::tessellation::TessellationId::try_from(format!("{prefix}:tessellation#0"))
            .map_err(|_| format!("{prefix}: not a CADIR identity"))?;
        let positions: Vec<Point3> = mesh.positions.iter().map(|p| Point3::new(p.x, p.y, p.z)).collect();
        let normals: Option<Vec<Vector3>> = (mesh.normals.len() == mesh.positions.len()
            && mesh.normals.iter().all(|n| n.x.is_finite() && n.y.is_finite() && n.z.is_finite()))
        .then(|| mesh.normals.iter().map(|n| Vector3::new(n.x, n.y, n.z)).collect());
        let lanes = TessellationMesh::from_list_lanes(positions, triangles.clone(), normals).map_err(|e| e.to_string())?;
        // A mesh of no body is the document root's own mesh body (as cadmpeg's Rhino reader states
        // a mesh object).
        let of = match body {
            Some(body) => Meshed::Body { body: body.clone(), faces: Vec::new() },
            None => Meshed::definition(root),
        };
        let mut t = Tessellation::new(id.clone(), lanes, Vec::new()).map_err(|e| e.to_string())?.with_of(of);
        if let Some(coordinates) = coordinates {
            t = t.with_texture_coordinates(vec![coordinates]).map_err(|e| e.to_string())?;
        }
        if !face_looks.is_empty() && tri_face.len() == triangles.len() {
            let mut groups: BTreeMap<Option<u32>, Vec<u32>> = BTreeMap::new();
            for (i, f) in tri_face.iter().enumerate() {
                let Ok(i) = u32::try_from(i) else { return Err("its mesh has too many triangles".into()) };
                let group = face_looks.contains_key(f).then_some(*f);
                groups.entry(group).or_default().push(i);
            }
            let partition: Vec<TessellationTriangleGroup> =
                groups.iter().map(|(f, triangles)| TessellationTriangleGroup::new(f.map(|f| format!("face{f}")), triangles.clone())).collect();
            t = t.with_triangle_groups(partition).map_err(|e| e.to_string())?;
            for f in groups.keys().flatten() {
                if let Some(a) = face_looks.get(f).cloned() {
                    self.bind(AppearanceTarget::TriangleGroup { tessellation: id.clone(), group: format!("face{f}") }, a)?;
                }
            }
        }
        self.ir.model.tessellations.push(t);
        Ok(())
    }
}

/// A body written into CADIR ([`crate::cadir_write`]): its body, each of its faces' CADIR face
/// by the body's face index, and its tolerance.
pub(crate) use crate::cadir_write::{Written, write_body};

/// Whether a body of collision shape `shape` collides as its mesh's hull because no shape was
/// chosen for it: an open surface would fill the space it stands around, so it has none.
fn hull_of_mesh(shape: solidcraft_doc::CollisionShape) -> bool {
    matches!(shape, solidcraft_doc::CollisionShape::Auto | solidcraft_doc::CollisionShape::Mesh)
}

/// `ir` without the pcurves of faces on planes: a writer that makes them from the edges takes no
/// other ([`Writes::planar_pcurves`]).
fn without_planar_pcurves(ir: &mut CadIr) {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use std::collections::HashSet;
    let planes: HashSet<&str> = ir
        .geometry
        .surfaces
        .iter()
        .filter(|s| matches!(s.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))))
        .map(|s| s.id.as_str())
        .collect();
    let planar_faces: HashSet<&str> = ir.geometry.faces.iter().filter(|f| planes.contains(f.surface.as_str())).map(|f| f.id.as_str()).collect();
    let planar_loops: HashSet<String> =
        ir.geometry.loops.iter().filter(|l| planar_faces.contains(l.face.as_str())).map(|l| l.id.as_str().to_string()).collect();
    let mut dropped: HashSet<String> = HashSet::new();
    for c in ir.geometry.coedges.iter_mut().filter(|c| planar_loops.contains(c.owner_loop.as_str())) {
        dropped.extend(c.pcurves.drain(..).map(|u| u.pcurve.as_str().to_string()));
    }
    ir.geometry.pcurves.retain(|p| !dropped.contains(p.id.as_str()));
}

/// Why a body's mesh was not made ([`Builder::mesh`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Unmeshed {
    /// Its display mesh could not be made, with why.
    Failed(String),
    /// The export's meshes would pass the file's size cap ([`MAX_BYTES`]), said in full.
    TooLarge(String),
    /// The model gave no mesh for it: asked for in [`BuildError::Wanted`].
    Wanted,
}

/// Whether a body of a meshes-only export (`meshes_only`) whose mesh failed (`made`) is written
/// as its exact shape: only when it has one (it is not a mesh body, `is_mesh`), and only when the
/// mesh failed, not when it passed the size cap.
pub(crate) fn shape_instead(made: &Result<solidcraft_geom::Mesh, Unmeshed>, meshes_only: bool, is_mesh: bool) -> bool {
    meshes_only && !is_mesh && matches!(made, Err(Unmeshed::Failed(_)))
}

/// The mesh `made` for body `shown`, or none: a body with an exact B-rep whose display mesh could
/// not be made is written as its B-rep alone, with a warning, as one whose mesh the file cannot
/// take is (the file's writer meshes it). The size cap stays fatal, and so does a failed mesh of a
/// body with no exact shape, which has nothing else to be written as.
pub(crate) fn kept_without_mesh(
    made: Result<solidcraft_geom::Mesh, Unmeshed>,
    has_brep: bool,
    shown: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<solidcraft_geom::Mesh>, String> {
    match made {
        Ok(mesh) => Ok(Some(mesh)),
        Err(Unmeshed::Failed(e)) if has_brep => {
            warnings.push(format!("{shown}: its mesh was not written ({e}), so the file's writer meshes it"));
            Ok(None)
        }
        Err(Unmeshed::Failed(e)) => Err(format!("{shown}: {e}")),
        Err(Unmeshed::TooLarge(e)) => Err(e),
        Err(Unmeshed::Wanted) => Ok(None),
    }
}

/// `ir`'s pcurves as NURBS alone ([`Writes::nurbs_pcurves`]): a line used once over a range is
/// the degree-one NURBS through its points at the range's ends, the same curve on the same
/// parameter; every other pcurve that is not a NURBS one is left out with its uses.
fn nurbs_pcurves_only(ir: &mut CadIr) {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::math::Point2;
    use std::collections::HashSet;
    let mut ranges: HashMap<String, Option<[f64; 2]>> = HashMap::new();
    for u in ir.geometry.coedges.iter().flat_map(|c| c.pcurves.iter()) {
        let range = u.parameter_range.map(|r| {
            let [a, b] = r.endpoints();
            [a.min(b), a.max(b)]
        });
        ranges.entry(u.pcurve.as_str().to_string()).and_modify(|r| *r = None).or_insert(range);
    }
    let mut dropped: HashSet<String> = HashSet::new();
    for p in &mut ir.geometry.pcurves {
        let nurbs = match &p.geometry {
            PcurveGeometry::Nurbs { .. } => continue,
            PcurveGeometry::Line(line) => ranges.get(p.id.as_str()).copied().flatten().filter(|[a, b]| a < b).and_then(|[a, b]| {
                let (o, d) = (line.origin().as_raw(), line.direction().as_raw());
                let at = |t: f64| Point2::new(o.u + t * d.u, o.v + t * d.v);
                let poles = PcurveNurbsPoles::Polynomial { points: vec![at(a), at(b)] };
                PcurveNurbs::new(1, vec![a, a, b, b], poles, false).ok()
            }),
            _ => None,
        };
        match nurbs {
            Some(nurbs) => p.geometry = PcurveGeometry::Nurbs { nurbs },
            None => {
                dropped.insert(p.id.as_str().to_string());
            }
        }
    }
    if dropped.is_empty() {
        return;
    }
    ir.geometry.pcurves.retain(|p| !dropped.contains(p.id.as_str()));
    for c in &mut ir.geometry.coedges {
        c.pcurves.retain(|u| !dropped.contains(u.pcurve.as_str()));
    }
}

/// Each pcurve of `ir` states the parameter range its one use runs over, and each use that says
/// nothing states it is not declared isoparametric (the flag is only a hint to a reader)
/// ([`Writes::stated_pcurves`]). A pcurve used by more than one coedge, or with no range on its
/// use, is left as it is.
fn with_stated_pcurves(ir: &mut CadIr) {
    use cadmpeg_ir::geometry::pcurve::PcurveMetadata;
    use cadmpeg_ir::units::FiniteVector;
    let mut ranges: HashMap<String, Option<[f64; 2]>> = HashMap::new();
    for u in ir.geometry.coedges.iter_mut().flat_map(|c| c.pcurves.iter_mut()) {
        if u.isoparametric.is_none() {
            u.isoparametric = Some(false);
        }
        let range = u.parameter_range.map(|r| {
            let [a, b] = r.endpoints();
            [a.min(b), a.max(b)]
        });
        // A second use makes the pcurve's own range ambiguous.
        ranges.entry(u.pcurve.as_str().to_string()).and_modify(|r| *r = None).or_insert(range);
    }
    for p in &mut ir.geometry.pcurves {
        if p.metadata != PcurveMetadata::default() {
            continue;
        }
        if let Some(range) = ranges.get(p.id.as_str()).copied().flatten().and_then(FiniteVector::new) {
            p.metadata = PcurveMetadata::general(None, Some(range), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_tests::flat;

    /// A decal's quad (eight points, four triangles) counts towards the file's size: near the cap
    /// it is refused, adding nothing; with room it is written and charged.
    #[test]
    fn a_decal_is_charged_to_the_size_cap() {
        let model = flat("Decal", Vec::new());
        let corners = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 5.0, 0.0], [0.0, 5.0, 0.0]];
        let image = crate::SurfaceMap { sha256: "f00d".into(), bytes: std::sync::Arc::from(&b"\x89PNG\r\n\x1a\n"[..]) };
        let plan = crate::DecalPlan { name: "Logo".into(), component: 0, local: corners, world: corners, image };
        let quad = 8 * BYTES_PER_POINT + 4 * BYTES_PER_TRIANGLE;
        let mut b = Builder::new(&model, &ExportOptions::default(), Writes::USD);
        b.bytes = MAX_BYTES - quad + 1;
        assert!(b.decal(&plan, corners).is_err());
        assert_eq!(b.bytes, MAX_BYTES - quad + 1);
        assert!(b.ir.model.tessellations.is_empty());
        b.bytes = MAX_BYTES - quad;
        assert!(b.decal(&plan, corners).unwrap().is_some());
        assert_eq!(b.bytes, MAX_BYTES);
    }

    /// A body whose mesh is charged but not written (its mesh has no triangles, which its
    /// tessellation refuses) takes its charge back: the cap counts only the meshes written.
    #[test]
    fn a_mesh_not_written_is_not_charged() {
        let model = flat("Unwritten", Vec::new());
        let mut b = Builder::new(&model, &ExportOptions::default(), Writes::USD);
        let mesh = solidcraft_geom::Mesh { positions: vec![solidcraft_values::Vec3::new(0.0, 0.0, 0.0); 3], ..Default::default() };
        assert!(b.charge(mesh.positions.len(), mesh.triangles.len()).is_some());
        assert_eq!(b.bytes, 3 * BYTES_PER_POINT);
        assert!(b.tessellation("solidcraft:body-000000000", None, &mesh, &BTreeMap::new(), None).is_err());
        b.refund(mesh.positions.len(), mesh.triangles.len());
        assert_eq!(b.bytes, 0);
    }
}
