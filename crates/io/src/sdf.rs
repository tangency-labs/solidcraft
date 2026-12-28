//! A Gazebo model folder of the design (docs/sdf.md): `model.config`, `model.sdf`, a `meshes/`
//! folder with a binary STL in metres for each body and, for each decal, an OBJ quad whose texture
//! coordinates lay the image on the face, and a `textures/` folder with each decal's image. This
//! is the layout of a model in a Gazebo model path: the folder is the model, `model.config` names
//! it and its SDF file, and `model.sdf` names every other file relative to itself (or as
//! `model://<name>/<file>`).
//!
//! The model is one link in the design's frame (Z up, metres): one visual per body in the body's
//! colour, a collision per closed body, and one visual per decal whose material takes the image
//! as its albedo map, as Gazebo's PBR materials do.

use std::collections::{HashMap, HashSet};

use solidcraft_doc::{Document, IDENTITY, ModelBody, ModelState};
use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;

use crate::urdf::{
    BodyMass, CollisionGeom, DECAL_LIFT_MM, Inertial, Names, Note, RobotOptions, RobotReport, Step, UrdfJoint, UrdfOptions, attr, image_kind, num,
    token, triple, walk, xyz_rpy,
};
use crate::{IoError, MeshQuality, Result};

/// The SDFormat version written: every element used is in it, and Gazebo Fortress and later read
/// it (newer readers convert it as they load it).
pub const SDF_VERSION: &str = "1.9";

/// The model folder's subfolder for every mesh: the bodies' STLs and the decals' quads.
pub const MESHES: &str = "meshes";
/// The model folder's subfolder for every image the decals show.
pub const TEXTURES: &str = "textures";

/// `file` in the model folder's subfolder `sub`, as `model.sdf` names it and as it is written.
fn in_sub(sub: &str, file: &str) -> String {
    format!("{sub}/{file}")
}

/// A link's `<gravity>` line: none while gravity pulls on it (SDFormat's default), else one that
/// turns it off for the link.
fn gravity_text(gravity: bool) -> &'static str {
    if gravity { "" } else { "      <gravity>false</gravity>\n" }
}

/// Whether `file` is an image (a decal's PNG or JPEG), which goes in [`TEXTURES`].
fn is_image(file: &str) -> bool {
    let ext = std::path::Path::new(file).extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    matches!(ext.as_deref(), Some("png" | "jpg" | "jpeg"))
}

/// What of `file`'s bytes says what it holds: an STL's without its 80-byte header, which names
/// the part, so the same mesh of two parts compares the same; every other file's whole.
fn content<'a>(file: &str, bytes: &'a [u8]) -> &'a [u8] {
    let stl = std::path::Path::new(file).extension().is_some_and(|e| e.eq_ignore_ascii_case("stl"));
    if stl { bytes.get(80..).unwrap_or(bytes) } else { bytes }
}

/// `files` with each content once ([`content`], compared in full where the hashes agree): the
/// files kept, in order, and for each file left out the kept file it is the same as.
fn distinct_files(files: Vec<(String, Vec<u8>)>) -> (Vec<(String, Vec<u8>)>, HashMap<String, String>) {
    use std::hash::{Hash as _, Hasher as _};
    let mut kept: Vec<(String, Vec<u8>)> = Vec::new();
    let mut by_hash: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut same_as = HashMap::new();
    for (file, bytes) in files {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        is_image(&file).hash(&mut hasher);
        content(&file, &bytes).hash(&mut hasher);
        let hash = hasher.finish();
        let twin = by_hash.get(&hash).and_then(|at| {
            at.iter()
                .filter_map(|&k| kept.get(k))
                .find(|(n, b)| is_image(n) == is_image(&file) && content(n, b) == content(&file, &bytes))
                .map(|(n, _)| n.clone())
        });
        if let Some(name) = twin {
            same_as.insert(file, name);
        } else {
            by_hash.entry(hash).or_default().push(kept.len());
            kept.push((file, bytes));
        }
    }
    (kept, same_as)
}

/// A decal as a Wavefront OBJ quad in metres, Z up: its rectangle on both sides, each lifted
/// [`DECAL_LIFT_MM`] off the face (the back one wound the other way, so one side faces out
/// whichever way the face does), with texture coordinates that put the image's bottom-left corner
/// at (0, 0) and its top-right at (1, 1), as the corners are given. The image is the visual's
/// albedo map in `model.sdf`, so the quad names no material. `None` when the corners are not
/// finite or give no plane.
pub(crate) fn decal_obj(name: &str, corners: &[Vec3; 4]) -> Option<String> {
    let (normal, front, back) = solidcraft_kernel::affine::offset_quad(corners.map(|p| [p.x, p.y, p.z]), DECAL_LIFT_MM)?;
    let normal = Vec3::new(normal[0], normal[1], normal[2]);
    let mut obj = format!("# Exported by SolidCraft: decal {name}; units: m, Z up\no {name}\n");
    for [x, y, z] in front.into_iter().chain(back) {
        obj += &format!("v {}\n", triple(Vec3::new(x, y, z) * 1e-3));
    }
    obj += "vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n";
    obj += &format!("vn {}\nvn {}\n", triple(normal), triple(-normal));
    // Front counter-clockwise about the normal (bottom-left, bottom-right, top-right; bottom-left,
    // top-right, top-left); the back the same corners the other way round. OBJ counts from 1.
    obj += "f 1/1/1 2/2/1 3/3/1\nf 1/1/1 3/3/1 4/4/1\nf 5/1/2 7/3/2 6/2/2\nf 5/1/2 8/4/2 7/3/2\n";
    Some(obj)
}

/// Choices for [`sdf_model`] (`file.export` parameters).
#[derive(Clone, Debug)]
pub struct SdfOptions {
    /// The model's name, in `model.config` and `model.sdf`; also its folder's name.
    pub name: String,
    /// Gravity pulls on the links, the default; false writes `<gravity>false</gravity>` on every
    /// link, so a simulator leaves them where their joints hold them.
    pub gravity: bool,
    /// Scenery Gazebo never moves (`<static>`), the default; false gives the link the bodies'
    /// mass and inertia.
    pub is_static: bool,
    /// How `model.sdf` names the model folder's files: relative to itself, the default, or as
    /// `model://` or `file://` URIs.
    pub mesh_uris: MeshUris,
    /// The model folder's name, which a `model://` URI names.
    pub folder: String,
    pub quality: MeshQuality,
    /// The bodies to write, by name; empty: every body.
    pub bodies: Vec<String>,
    /// The design's shown decals, where the design shows them ([`sdf_model`]).
    pub decals: Vec<SdfDecal>,
    /// The same decals in their components' frames ([`sdf_robot`]): each is drawn on every link
    /// of its component.
    pub component_decals: Vec<crate::urdf::UrdfDecal>,
    /// `model.config`'s description.
    pub description: String,
    /// [`sdf_robot`] only: each closed body whose collision shape is Automatic collides as the
    /// box, cylinder or sphere that fits it best, not as its mesh (#35273).
    pub simple_collisions: bool,
}

/// How `model.sdf` names the meshes and images in the model folder (`mesh_uris`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MeshUris {
    /// Relative to `model.sdf`: `meshes/part.stl`.
    #[default]
    Relative,
    /// `model://<folder>/meshes/part.stl`: Gazebo finds the model through its resource path
    /// (`GZ_SIM_RESOURCE_PATH`).
    Model,
    /// `file://` and the model folder's full path, which it holds: RViz reads these.
    File(String),
    /// Both: `model.sdf` with `model://` names, and [`FILE_URIS_SDF`] beside it with `file://`
    /// names for the model folder at the full path it holds.
    Both(String),
}

/// The second SDF file of [`MeshUris::Both`]: the same model, its files named with `file://`.
pub const FILE_URIS_SDF: &str = "model_file_uris.sdf";

/// `file://` and the full path `folder` as a URI names a file in it, ending in `/` (RFC 8089): a
/// Windows path's `\` written `/`, every byte but a letter, a digit and `-._~/:` written `%XX`, a
/// drive path (`C:/…`) after a third `/`, and a share (`//server/share/…`) naming its server.
fn file_uri_prefix(folder: &str) -> String {
    // A drive (`C:\…`) or a share (`\\server\…`) separates its folders with `\`; elsewhere `\` is a
    // character of a folder's name, written `%5C`.
    let windows = matches!(folder.as_bytes(), [b'\\', ..] | [b'A'..=b'Z' | b'a'..=b'z', b':', ..]);
    let path = if windows { folder.replace('\\', "/") } else { folder.to_string() };
    // A Windows extended-length path (`\\?\C:\…`, `\\?\UNC\server\…`) without its marker.
    let path = match (path.strip_prefix("//?/UNC/"), path.strip_prefix("//?/")) {
        (Some(share), _) => format!("//{share}"),
        (None, Some(drive)) => drive.to_string(),
        (None, None) => path,
    };
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded += &format!("%{byte:02X}");
        }
    }
    let lead = if encoded.starts_with("//") {
        "file:"
    } else if encoded.starts_with('/') {
        "file://"
    } else {
        "file:///"
    };
    let end = if encoded.ends_with('/') { "" } else { "/" };
    format!("{lead}{encoded}{end}")
}

/// `sdf` with `prefix` (written as XML text) before each file it names: the text of every
/// `<uri>` and `<albedo_map>`, which [`sdf_model`] and [`sdf_robot`] write relative to
/// `model.sdf`. Every name and description is written escaped, so neither tag appears elsewhere.
fn with_uri_prefix(sdf: &str, prefix: &str) -> String {
    let prefix = attr(prefix);
    sdf.replace("<uri>", &format!("<uri>{prefix}")).replace("<albedo_map>", &format!("<albedo_map>{prefix}"))
}

/// The SDF files of a model whose files `sdf` names relative to itself, as `options.mesh_uris`
/// names them: `model.sdf` last.
fn sdf_files(sdf: &str, options: &SdfOptions) -> Vec<(String, Vec<u8>)> {
    let model = || with_uri_prefix(sdf, &format!("model://{}/", options.folder)).into_bytes();
    let file = |folder: &str| with_uri_prefix(sdf, &file_uri_prefix(folder)).into_bytes();
    match &options.mesh_uris {
        MeshUris::Relative => vec![("model.sdf".into(), sdf.as_bytes().to_vec())],
        MeshUris::Model => vec![("model.sdf".into(), model())],
        MeshUris::File(folder) => vec![("model.sdf".into(), file(folder))],
        MeshUris::Both(folder) => vec![(FILE_URIS_SDF.into(), file(folder)), ("model.sdf".into(), model())],
    }
}

/// A decal for [`sdf_model`]: an image on a quad, where the design shows it.
#[derive(Clone, Debug)]
pub struct SdfDecal {
    pub name: String,
    /// The image's bottom-left, bottom-right, top-right and top-left corners in the design's
    /// frame (mm).
    pub corners: [Vec3; 4],
    /// The image file, PNG or JPEG, written as it is.
    pub image: Vec<u8>,
}

/// The model folder's files (path in the folder, `/` between folders, and bytes): meshes (in
/// [`MESHES`]) and images (in [`TEXTURES`]) first, then `model.config`, [`FILE_URIS_SDF`] when
/// [`MeshUris::Both`] asks for it, and `model.sdf` last.
#[derive(Clone, Debug, Default)]
pub struct SdfPackage {
    pub files: Vec<(String, Vec<u8>)>,
    /// How many bodies and decals the model draws.
    pub bodies: usize,
    pub decals: usize,
    pub warnings: Vec<String>,
    /// [`sdf_robot`] only: how many links and joints the model holds, and what became of the
    /// design's joints and linked designs.
    pub links: usize,
    pub joints: usize,
    pub report: Option<RobotReport>,
}

/// The design `world` holds (bodies placed, coloured as shown) as a Gazebo model. `definitions`
/// is the state `world` was placed from: the placed bodies are weighed, not their meshes, and a
/// sheet's perforation holes are found from where its body was.
pub fn sdf_model(doc: &Document, definitions: &ModelState, world: &ModelState, options: &SdfOptions) -> Result<SdfPackage> {
    let name = options.name.trim();
    if name.is_empty() || name.len() > 255 || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')) {
        return Err(IoError::Invalid(format!("model name `{name}`: give a name with no `/`, `\\` or `:`")));
    }
    let sel: Vec<&ModelBody> = world.bodies.iter().filter(|b| options.bodies.is_empty() || options.bodies.contains(&b.name)).collect();
    if let Some(missing) = options.bodies.iter().find(|n| !world.bodies.iter().any(|b| &b.name == *n)) {
        return Err(IoError::Invalid(format!("no body `{missing}`")));
    }
    if sel.is_empty() && options.decals.is_empty() {
        return Err(IoError::Empty);
    }
    if options.simple_collisions {
        return Err(IoError::Invalid("simple collision shapes are written for a model with its kinematics: export it with them".into()));
    }
    // A model of decals alone has no bodies to mesh, which `per_placed_body` refuses as empty.
    let (meshed, mut warnings) = if sel.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        crate::per_placed_body(&sel, crate::MeshFailures::KeepSuccessfulBodies, |b, body| crate::body_mesh(b, body, options.quality.into()))?
    };
    // Each file is named relative to `model.sdf`: `sdf_files` names them as `mesh_uris` asks.
    let mut out = SdfPackage::default();
    let mut names = Names::default();
    let mut visuals = String::new();
    let mut masses: Vec<BodyMass> = Vec::new();
    for (b, mesh) in &meshed {
        let (positions, triangles, _) = crate::weld_body_mesh(&b.body, &mesh.positions, &mesh.triangles, false);
        let (stl_mesh, has_facets, stl_closed) = crate::prepare_metres_stl(&b.body, &positions, &triangles);
        let stl_bytes = crate::stl_binary(&[stl_mesh], &b.name);
        if !has_facets || crate::stl_binary_facet_count(&stl_bytes) == 0 {
            warnings.push(format!("body `{}` has nothing to draw: left out", b.name));
            continue;
        }
        let welded = Mesh { positions, triangles, ..Mesh::default() };
        let file = in_sub(MESHES, &names.file_with(&b.name, "stl"));
        out.files.push((file.clone(), stl_bytes));
        let [r, g, bl] = b.body.color().unwrap_or(crate::GLB_DEFAULT_COLOR.map(|c| f32::from(c) / 255.0));
        let opacity = b.body.paint().map(|p| p.opacity).filter(|o| o.is_finite()).map_or(1.0, |o| o.clamp(0.0, 1.0));
        let colour = format!("{} {} {} 1", num(f64::from(r)), num(f64::from(g)), num(f64::from(bl)));
        let geometry = format!("<geometry><mesh><uri>{}</uri></mesh></geometry>", attr(&file));
        let transparency =
            if opacity < 1.0 { format!("\n        <transparency>{}</transparency>", num(f64::from(1.0 - opacity))) } else { String::new() };
        visuals += &format!(
            "      <visual name=\"{}\">\n        {geometry}\n        <material>\n          <ambient>{colour}</ambient>\n          <diffuse>{colour}</diffuse>\n          <specular>0 0 0 1</specular>\n        </material>{transparency}\n      </visual>\n",
            attr(&names.take(&format!("{}_visual", b.name))),
        );
        // What it collides with is a matter of its mesh, whether or not it can be weighed.
        let collides = welded.mass_properties().is_some() && stl_closed;
        if collides {
            visuals += &format!(
                "      <collision name=\"{}\">\n        {geometry}\n      </collision>\n",
                attr(&names.take(&format!("{}_collision", b.name)))
            );
        }
        // The exact definition is weighed and moved where it is placed, as for URDF. Materials are
        // assigned to the definition, which every occurrence of its component shares.
        let (definition, at) = placed_from(definitions, b);
        if !doc.adds_mass(b.definition_name()) {
            // Left out of the mass (`body.mass`): drawn, and colliding as its mesh says.
            out.bodies += 1;
            continue;
        }
        match crate::urdf::weigh_body(definitions, definition, &at, doc.density(b.definition_name()))
            .map(|m| m.map(|m| crate::urdf::given_mass(doc, b.definition_name(), m)))
        {
            Ok(Some(mass)) => {
                masses.push(mass);
                if !collides {
                    warnings.push(format!("body `{}` has no closed STL mesh at 32-bit float precision: it is drawn, with no collision", b.name));
                }
            }
            Ok(None) => warnings.push(format!("body `{}` is not a closed solid: it is drawn, with no collision or mass", b.name)),
            Err(e) => warnings.push(format!("body `{}`: its mass could not be measured: {e}", b.name)),
        }
        out.bodies += 1;
    }
    for d in &options.decals {
        let Some(ext) = image_kind(&d.image) else {
            warnings.push(format!("decal `{}`: its image is neither PNG nor JPEG: left out", d.name));
            continue;
        };
        let mesh_file = names.file_with(&d.name, "obj");
        let stem = mesh_file.strip_suffix(".obj").unwrap_or(&mesh_file).to_string();
        let Some(obj) = decal_obj(&stem, &d.corners) else {
            warnings.push(format!("decal `{}`: its corners lie on one line or are not finite: left out", d.name));
            continue;
        };
        let image = in_sub(TEXTURES, &names.file_with(&d.name, ext));
        let mesh = in_sub(MESHES, &mesh_file);
        out.files.push((image.clone(), d.image.clone()));
        out.files.push((mesh.clone(), obj.into_bytes()));
        // The quad's own texture coordinates lay the image, which Gazebo's PBR material takes as
        // its albedo map.
        visuals += &format!(
            "      <visual name=\"{}\">\n        <geometry><mesh><uri>{}</uri></mesh></geometry>\n        <material>\n          <ambient>1 1 1 1</ambient>\n          <diffuse>1 1 1 1</diffuse>\n          <specular>0 0 0 1</specular>\n          <emissive>0 0 0 1</emissive>\n          <pbr>\n            <metal>\n              <albedo_map>{}</albedo_map>\n              <metalness>0</metalness>\n              <roughness>1</roughness>\n            </metal>\n          </pbr>\n        </material>\n        <cast_shadows>false</cast_shadows>\n      </visual>\n",
            attr(&names.take(&format!("{}_visual", d.name))),
            attr(&mesh),
            attr(&image),
        );
        out.decals += 1;
    }
    let inertial_xml = if options.is_static {
        String::new()
    } else {
        let i = solidcraft_geom::inertia::combine(&masses, &IDENTITY).unwrap_or_else(|| {
            warnings.push("no closed body gives the model a mass: it has a token mass of 1 mg".into());
            token()
        });
        let m = i.inertia;
        format!(
            "      <inertial>\n        <pose>{} 0 0 0</pose>\n        <mass>{}</mass>\n        <inertia>\n          <ixx>{}</ixx>\n          <ixy>{}</ixy>\n          <ixz>{}</ixz>\n          <iyy>{}</iyy>\n          <iyz>{}</iyz>\n          <izz>{}</izz>\n        </inertia>\n      </inertial>\n",
            triple(i.com * 1e-3),
            num(i.mass),
            num(m[0][0]),
            num(m[0][1]),
            num(m[0][2]),
            num(m[1][1]),
            num(m[1][2]),
            num(m[2][2]),
        )
    };
    let (name_xml, version) = (attr(name), SDF_VERSION);
    let config = format!(
        "<?xml version=\"1.0\"?>\n<model>\n  <name>{name_xml}</name>\n  <version>1.0</version>\n  <sdf version=\"{version}\">model.sdf</sdf>\n  <description>{}</description>\n</model>\n",
        attr(&options.description)
    );
    let gravity = gravity_text(options.gravity);
    let sdf = format!(
        "<?xml version=\"1.0\"?>\n<!-- Exported by SolidCraft; units: m, kg -->\n<sdf version=\"{version}\">\n  <model name=\"{name_xml}\">\n    <static>{}</static>\n    <link name=\"link\">\n{gravity}{inertial_xml}{visuals}    </link>\n  </model>\n</sdf>\n",
        options.is_static
    );
    out.files.push(("model.config".into(), config.into_bytes()));
    out.files.extend(sdf_files(&sdf, options));
    out.warnings = warnings;
    Ok(out)
}

/// `b`'s definition body and the placement that took it to where `b` is.
fn placed_from<'a>(definitions: &'a ModelState, b: &'a ModelBody) -> (&'a ModelBody, solidcraft_doc::Mat) {
    definitions
        .body(b.definition_name())
        .and_then(|d| Some((d, solidcraft_doc::mat_mul(&b.source_transform, &solidcraft_doc::mat_inverse(&d.source_transform)?))))
        .unwrap_or((b, IDENTITY))
}

/// What an SDF model says of one joint's motion link: SDFormat 1.9 has no element for it.
const NO_MIMIC: &str = "SDFormat 1.9 has no motion link element: the followers are left free";

/// A frame as an SDF `<pose>`: `x y z roll pitch yaw`, in m and rad.
fn pose_text(m: &solidcraft_doc::Mat) -> String {
    let (xyz, rpy) = xyz_rpy(m);
    format!("{} {}", triple(xyz), triple(rpy))
}

/// What the tree walk's notes say, in an SDF model's words.
fn note_text(note: Note) -> String {
    match note {
        Note::Text(t) => t,
        Note::Loop { joint, .. } => format!("joint `{joint}` closes a loop: skipped (the model's joints are a tree)"),
        Note::Relation { joint, kind } => format!("joint `{joint}` is a {kind:?} relation, which SDF has no joint for: written fixed as it is"),
        Note::Unlimited { joint } => format!("joint `{joint}` slides without a limit: written as ±1000 m"),
        Note::JointedCopy { link } => {
            format!("`{link}` is a copy of a jointed occurrence: fixed where it is (the model moves only the first placement)")
        }
    }
}

/// Whether SDFormat keeps `name` for itself: `world` is the world frame, and a name that begins and
/// ends with `__` (`__model__`, the model's own frame) is reserved.
fn reserved_name(name: &str) -> bool {
    name == "world" || (name.len() >= 4 && name.starts_with("__") && name.ends_with("__"))
}

/// The names a model's links and joints are written under.
struct SdfNames {
    links: Vec<String>,
    joints: Vec<String>,
    /// Every name in use, links and joints together: SDFormat wants the children of a model to
    /// differ in name whatever their kind.
    taken: HashSet<String>,
    /// What was renamed, one sentence each.
    notes: Vec<String>,
}

/// The names the model's links and joints are written under, in order: each as it is, but a
/// reserved name (see [`reserved_name`]) is written `<name>_link` or `<name>_joint` without its
/// underscores, with `_` added while any link or joint has that name. The notes say what was renamed.
fn sdf_names<'a>(links: impl Iterator<Item = &'a str> + Clone, joints: impl Iterator<Item = &'a str> + Clone) -> SdfNames {
    let mut taken: HashSet<String> = links.clone().chain(joints.clone()).map(str::to_string).collect();
    let mut notes = Vec::new();
    let mut write = |kind: &str, name: &str| {
        if !reserved_name(name) {
            return name.to_string();
        }
        let mut renamed = format!("{}_{kind}", name.trim_matches('_'));
        while taken.contains(&renamed) {
            renamed.push('_');
        }
        taken.insert(renamed.clone());
        notes.push(format!("{kind} `{name}` is written as `{renamed}`: SDFormat reserves that name"));
        renamed
    };
    let links = links.map(|n| write("link", n)).collect();
    let joints = joints.map(|n| write("joint", n)).collect();
    SdfNames { links, joints, taken, notes }
}

/// The fixed joints that hold the links in `roots` (the ones no joint has as its child) to the
/// world, named `world_to_<link>` and not any of `taken`: a model that is not static would
/// otherwise leave what is grounded free to fall. They are written only when `grounded` (the
/// design grounds at least one occurrence): a design with nothing grounded, a mobile robot or a
/// drone, stays free as it was. Returns the joints' text and how many.
fn world_anchors(link_names: &[String], roots: &[usize], grounded: bool, taken: &mut HashSet<String>) -> (String, usize) {
    let mut text = String::new();
    let mut count = 0;
    if !grounded {
        return (text, count);
    }
    for name in roots.iter().filter_map(|&i| link_names.get(i)) {
        let mut joint = format!("world_to_{name}");
        while taken.contains(&joint) {
            joint.push('_');
        }
        text += &format!(
            "    <joint name=\"{}\" type=\"fixed\">\n      <parent>world</parent>\n      <child>{}</child>\n    </joint>\n",
            attr(&joint),
            attr(name)
        );
        taken.insert(joint);
        count += 1;
    }
    (text, count)
}

/// A link's `<inertial>`: its centre of mass, mass and inertia, in the link's frame.
fn inertial_text(i: &Inertial) -> String {
    let m = i.inertia;
    format!(
        "      <inertial>\n        <pose>{} 0 0 0</pose>\n        <mass>{}</mass>\n        <inertia>\n          <ixx>{}</ixx>\n          <ixy>{}</ixy>\n          <ixz>{}</ixz>\n          <iyy>{}</iyy>\n          <iyz>{}</iyz>\n          <izz>{}</izz>\n        </inertia>\n      </inertial>\n",
        triple(i.com * 1e-3),
        num(i.mass),
        num(m[0][0]),
        num(m[0][1]),
        num(m[0][2]),
        num(m[1][1]),
        num(m[1][2]),
        num(m[2][2]),
    )
}

/// The design as a Gazebo model with its whole kinematic tree (docs/sdf.md): a link for each
/// placement with its mass and inertia, a joint for each joint value with its limits and dynamics,
/// and the designs linked components name expanded when `robot` asks for it, all in one `model.sdf`
/// with an STL for each link in [`MESHES`]. `st` holds the bodies in their components' own frames, painted, as
/// [`crate::urdf`] takes them. Every link is written at the pose `robot` names, and each joint's
/// limits are those the design gives, moved by the value the pose holds it at, as a joint's zero
/// in SDF is where the link poses put it.
///
/// Every placement of a component is a link of its own: a further placement of a sub-assembly
/// has its own copies of the joints inside it, so each copy moves on its own in the simulation.
/// The links of a component share its one STL, and a mesh or image the same as another (an STL
/// compared without its header) is written once. Each decal of [`SdfOptions::component_decals`]
/// is a visual of each link of its component: an OBJ quad in [`MESHES`] whose albedo map is its
/// image in [`TEXTURES`].
pub fn sdf_robot(doc: &Document, st: &ModelState, options: &SdfOptions, robot: &RobotOptions) -> Result<SdfPackage> {
    let name = options.name.trim();
    if name.is_empty() || name.len() > 255 || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')) {
        return Err(IoError::Invalid(format!("model name `{name}`: give a name with no `/`, `\\` or `:`")));
    }
    if !options.bodies.is_empty() {
        return Err(IoError::Invalid("a model with its kinematics holds the whole assembly: omit `bodies`".into()));
    }
    let active = doc.active_assembly();
    let doc = &*active;
    let walk_options = UrdfOptions {
        quality: options.quality,
        robot: robot.clone(),
        decals: options.component_decals.clone(),
        jointed_copies: true,
        decal_obj: true,
        simple_collisions: options.simple_collisions,
        ..UrdfOptions::default()
    };
    let walked = walk(doc, st, name, &walk_options)?;
    let mut warnings: Vec<String> = Vec::new();
    warnings.extend(walked.notes.into_iter().map(note_text));
    // Each content once: a file left out is written as the kept one with the same bytes.
    let (files, same_as) = distinct_files(walked.meshes);
    let kept = |file: &str| same_as.get(file).cloned().unwrap_or_else(|| file.to_string());
    let decal_images = walked.decal_images;
    if walked.scopes.iter().any(|s| !s.assembly.links.is_empty()) {
        warnings.push(NO_MIMIC.to_string());
    }
    let values = if robot.pose == crate::urdf::Pose::Reference { &walked.reference } else { &walked.current };
    let value = |j: &UrdfJoint| j.source.and_then(|(id, k)| values.get(&id)?.get(k).copied()).unwrap_or(0.0);
    let frames = walked.model.link_frames(value);
    // Every mesh the walk names is written in `meshes/`, every image in `textures/`, each under
    // the name of the file kept for its content, relative to `model.sdf`: `sdf_files` names them
    // as `mesh_uris` asks.
    let uri = |file: &str| {
        let file = kept(file);
        in_sub(if is_image(&file) { TEXTURES } else { MESHES }, &file)
    };
    let SdfNames { links: link_names, joints: joint_names, mut taken, notes: renamed } =
        sdf_names(walked.model.links.iter().map(|l| l.name.as_str()), walked.model.joints.iter().map(|j| j.name.as_str()));
    warnings.extend(renamed);
    let mut links = String::new();
    let (mut drawn, mut out_decals) = (0, 0);
    for ((l, frame), link_name) in walked.model.links.iter().zip(&frames).zip(&link_names) {
        links += &format!("    <link name=\"{}\">\n      <pose>{}</pose>\n", attr(link_name), pose_text(frame));
        links += gravity_text(options.gravity);
        // A moving link with no `<inertial>` weighs 1 kg in SDF: the token mass every URDF link
        // without a body has stands in, as it does there.
        if !options.is_static {
            links += &inertial_text(&l.inertial.unwrap_or_else(crate::urdf::token));
        }
        if let Some(file) = &l.visual {
            drawn += 1;
            links += &format!(
                "      <visual name=\"{}_visual\">\n        <pose>{}</pose>\n        <geometry><mesh><uri>{}</uri></mesh></geometry>\n",
                attr(link_name),
                pose_text(&l.mesh_origin),
                attr(&uri(file))
            );
            if let Some([r, g, b, a]) = l.color {
                let colour = format!("{} {} {} 1", num(f64::from(r)), num(f64::from(g)), num(f64::from(b)));
                links += &format!(
                    "        <material>\n          <ambient>{colour}</ambient>\n          <diffuse>{colour}</diffuse>\n          <specular>0 0 0 1</specular>\n        </material>\n"
                );
                if a < 1.0 {
                    links += &format!("        <transparency>{}</transparency>\n", num(f64::from(1.0 - a)));
                }
            }
            links += "      </visual>\n";
        }
        // Each decal of the link's component: its quad where the component's meshes are, its
        // image the albedo map of Gazebo's PBR material.
        for (k, file) in l.decals.iter().enumerate() {
            let Some(image) = decal_images.get(file) else { continue };
            out_decals += 1;
            links += &format!(
                "      <visual name=\"{}_decal_{}\">\n        <pose>{}</pose>\n        <geometry><mesh><uri>{}</uri></mesh></geometry>\n        <material>\n          <ambient>1 1 1 1</ambient>\n          <diffuse>1 1 1 1</diffuse>\n          <specular>0 0 0 1</specular>\n          <emissive>0 0 0 1</emissive>\n          <pbr>\n            <metal>\n              <albedo_map>{}</albedo_map>\n              <metalness>0</metalness>\n              <roughness>1</roughness>\n            </metal>\n          </pbr>\n        </material>\n        <cast_shadows>false</cast_shadows>\n      </visual>\n",
                attr(link_name),
                k + 1,
                pose_text(&l.mesh_origin),
                attr(&uri(file)),
                attr(&uri(image)),
            );
        }
        for (k, g) in l.collision.iter().enumerate() {
            let (origin, geometry) = match g {
                CollisionGeom::Mesh { file, origin } => (origin, format!("<mesh><uri>{}</uri></mesh>", attr(&uri(file)))),
                CollisionGeom::Box { origin, size } => (origin, format!("<box><size>{}</size></box>", triple(*size * 1e-3))),
                CollisionGeom::Cylinder { origin, radius, length } => {
                    (origin, format!("<cylinder><radius>{}</radius><length>{}</length></cylinder>", num(radius * 1e-3), num(length * 1e-3)))
                }
                CollisionGeom::Sphere { origin, radius } => (origin, format!("<sphere><radius>{}</radius></sphere>", num(radius * 1e-3))),
            };
            links += &format!(
                "      <collision name=\"{}_collision_{}\">\n        <pose>{}</pose>\n        <geometry>{geometry}</geometry>\n      </collision>\n",
                attr(link_name),
                k + 1,
                pose_text(origin)
            );
        }
        links += "    </link>\n";
    }
    let mut joints = String::new();
    let mut written = 0;
    // A model that moves is held to the world when the design grounds an occurrence: the root link
    // stands for the ground, and the rest hangs from it. With nothing grounded it stays free.
    if !options.is_static {
        let children: HashSet<usize> = walked.model.joints.iter().map(|j| j.child).collect();
        let roots: Vec<usize> = (0..link_names.len()).filter(|i| !children.contains(i)).collect();
        let grounded = doc.occurrences.iter().any(|o| o.grounded);
        let (anchors, count) = world_anchors(&link_names, &roots, grounded, &mut taken);
        joints += &anchors;
        written += count;
    }
    for (j, joint_name) in walked.model.joints.iter().zip(&joint_names) {
        let (Some(parent), Some(child)) = (link_names.get(j.parent), link_names.get(j.child)) else { continue };
        // A revolute without a limit is a `revolute` with no `<limit>`, which turns freely (SDFormat
        // defaults its limits to ±1e16): Gazebo Sim's DART physics has no `continuous` joint, and
        // builds one as a fixed joint.
        let kind = match j.step {
            Step::Fixed => "fixed",
            Step::Revolute => "revolute",
            Step::Prismatic => "prismatic",
        };
        written += 1;
        joints += &format!(
            "    <joint name=\"{}\" type=\"{kind}\">\n      <parent>{}</parent>\n      <child>{}</child>\n",
            attr(joint_name),
            attr(parent),
            attr(child)
        );
        if j.step != Step::Fixed {
            // The pose the links are written at is the joint's zero: its limits move with it.
            let (scale, at) = (if j.step == Step::Prismatic { 1e-3 } else { 1.0 }, value(j));
            let mut limit = String::new();
            if let Some((lo, hi)) = j.limit {
                limit += &format!("          <lower>{}</lower>\n          <upper>{}</upper>\n", num((lo - at) * scale), num((hi - at) * scale));
            }
            if let Some(effort) = j.dynamics.effort {
                limit += &format!("          <effort>{}</effort>\n", num(effort));
            }
            if let Some(velocity) = j.dynamics.velocity {
                limit += &format!("          <velocity>{}</velocity>\n", num(velocity));
            }
            joints += &format!("      <axis>\n        <xyz>{}</xyz>\n", triple(j.axis));
            if !limit.is_empty() {
                joints += &format!("        <limit>\n{limit}        </limit>\n");
            }
            if j.dynamics.damping.is_some() || j.dynamics.friction.is_some() {
                joints += "        <dynamics>\n";
                if let Some(x) = j.dynamics.damping {
                    joints += &format!("          <damping>{}</damping>\n", num(x));
                }
                if let Some(x) = j.dynamics.friction {
                    joints += &format!("          <friction>{}</friction>\n", num(x));
                }
                joints += "        </dynamics>\n";
            }
            joints += "      </axis>\n";
        }
        joints += "    </joint>\n";
    }
    let (name_xml, version) = (attr(name), SDF_VERSION);
    let config = format!(
        "<?xml version=\"1.0\"?>\n<model>\n  <name>{name_xml}</name>\n  <version>1.0</version>\n  <sdf version=\"{version}\">model.sdf</sdf>\n  <description>{}</description>\n</model>\n",
        attr(&options.description)
    );
    let sdf = format!(
        "<?xml version=\"1.0\"?>\n<!-- Exported by SolidCraft; units: m, kg, rad -->\n<sdf version=\"{version}\">\n  <model name=\"{name_xml}\">\n    <static>{}</static>\n{links}{joints}  </model>\n</sdf>\n",
        options.is_static
    );
    let files = files.into_iter().map(|(file, bytes)| (in_sub(if is_image(&file) { TEXTURES } else { MESHES }, &file), bytes)).collect();
    let mut out = SdfPackage { files, bodies: drawn, decals: out_decals, links: walked.model.links.len(), joints: written, ..SdfPackage::default() };
    out.files.push(("model.config".into(), config.into_bytes()));
    out.files.extend(sdf_files(&sdf, options));
    out.warnings = warnings;
    out.report = Some(walked.report);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quick_xml::events::Event;

    /// A PNG header (RGBA): what [`image_kind`] reads.
    fn png() -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(4u32.to_be_bytes());
        b.extend(2u32.to_be_bytes());
        b.extend([8, 6, 0, 0, 0]);
        b
    }

    /// Every element name and text of a well-formed XML document.
    fn read(xml: &str) -> (Vec<String>, Vec<String>) {
        let mut reader = quick_xml::Reader::from_str(xml);
        let (mut elements, mut texts) = (Vec::new(), Vec::new());
        loop {
            match reader.read_event() {
                Ok(Event::Start(e) | Event::Empty(e)) => elements.push(String::from_utf8_lossy(e.local_name().as_ref()).to_string()),
                Ok(Event::Text(t)) => texts.push(String::from_utf8_lossy(&t).trim().to_string()),
                Ok(Event::Eof) => break,
                Err(e) => panic!("{e}: {xml}"),
                _ => {}
            }
        }
        (elements, texts)
    }

    fn options(decals: Vec<SdfDecal>) -> SdfOptions {
        SdfOptions {
            name: "Panel".into(),
            gravity: true,
            is_static: true,
            mesh_uris: MeshUris::Relative,
            folder: "Panel".into(),
            quality: MeshQuality::Standard,
            bodies: Vec::new(),
            decals,
            component_decals: Vec::new(),
            description: "a <panel>".into(),
            simple_collisions: false,
        }
    }

    /// A decal becomes its image in `textures/` and an OBJ quad in `meshes/`, and a visual of the
    /// model's one link whose PBR material takes the image as its albedo map, both named relative
    /// to `model.sdf` (or as `model://Panel/…`); `model.config` names the model and its SDF file.
    #[test]
    fn a_decal_is_a_mesh_visual_whose_albedo_map_is_its_image() {
        let doc = Document::new("t");
        let world = ModelState::default();
        let corners = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0), Vec3::new(40.0, 20.0, 10.0), Vec3::new(0.0, 20.0, 10.0)];
        let decal = SdfDecal { name: "Aruco 13".into(), corners, image: png() };
        let pkg = sdf_model(&doc, &world, &world, &options(vec![decal.clone()])).unwrap();
        let files: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(files, ["textures/Aruco_13.png", "meshes/Aruco_13.obj", "model.config", "model.sdf"]);
        assert_eq!(pkg.files[0].1, png(), "the image is written as it is");
        assert_eq!((pkg.bodies, pkg.decals), (0, 1));

        let config = String::from_utf8(pkg.files[2].1.clone()).unwrap();
        let (elements, texts) = read(&config);
        assert_eq!(elements, ["model", "name", "version", "sdf", "description"]);
        // The reader hands an escaped character over as an event of its own, so the description
        // is checked as written.
        assert!(texts.iter().any(|t| t == "Panel") && texts.iter().any(|t| t == "model.sdf"), "{config}");
        assert!(config.contains("<description>a &lt;panel&gt;</description>"), "{config}");
        assert!(config.contains("<sdf version=\"1.9\">model.sdf</sdf>"), "{config}");

        let sdf = String::from_utf8(pkg.files[3].1.clone()).unwrap();
        let (elements, texts) = read(&sdf);
        for element in ["sdf", "model", "static", "link", "visual", "mesh", "uri", "material", "pbr", "metal", "albedo_map", "cast_shadows"] {
            assert!(elements.iter().any(|e| e == element), "no <{element}>: {sdf}");
        }
        assert!(!elements.iter().any(|e| e == "inertial" || e == "collision"), "static, and a decal has no collision: {sdf}");
        assert!(sdf.contains("<model name=\"Panel\">") && sdf.contains("<static>true</static>"), "{sdf}");
        assert!(texts.iter().any(|t| t == "meshes/Aruco_13.obj") && texts.iter().any(|t| t == "textures/Aruco_13.png"), "{sdf}");

        // The quad: the image's corners in metres, 0.2 mm off the face on each side, the image's
        // bottom-left at the first corner and its top-right at the third.
        let obj = String::from_utf8(pkg.files[1].1.clone()).unwrap();
        let rows = |tag: &str| -> Vec<Vec<f64>> {
            obj.lines().filter_map(|l| l.strip_prefix(tag)).map(|l| l.split_whitespace().filter_map(|x| x.parse().ok()).collect()).collect()
        };
        let positions = rows("v ");
        assert_eq!(rows("vt "), [vec![0.0, 0.0], vec![1.0, 0.0], vec![1.0, 1.0], vec![0.0, 1.0]], "{obj}");
        let z: Vec<f64> = positions.iter().map(|p| p[2]).collect();
        assert!(z.len() == 8 && z[..4].iter().all(|z| (z - 0.0102).abs() < 1e-12) && z[4..].iter().all(|z| (z - 0.0098).abs() < 1e-12), "{z:?}");
        assert!((positions[1][0] - 0.04).abs() < 1e-12 && positions[1][1].abs() < 1e-12, "bottom-right at (40, 0) mm");
        assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), 4, "two triangles a side: {obj}");

        // Found through a model path: every file as model://Panel/….
        let pkg = sdf_model(&doc, &world, &world, &SdfOptions { mesh_uris: MeshUris::Model, ..options(vec![decal.clone()]) }).unwrap();
        let sdf = String::from_utf8(pkg.files[3].1.clone()).unwrap();
        assert!(
            sdf.contains("<uri>model://Panel/meshes/Aruco_13.obj</uri>")
                && sdf.contains("<albedo_map>model://Panel/textures/Aruco_13.png</albedo_map>"),
            "{sdf}"
        );

        // Read by RViz: every file as file:// and the model folder's full path.
        let file = MeshUris::File("/home/me/models/Panel".into());
        let pkg = sdf_model(&doc, &world, &world, &SdfOptions { mesh_uris: file, ..options(vec![decal.clone()]) }).unwrap();
        let files: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(files, ["textures/Aruco_13.png", "meshes/Aruco_13.obj", "model.config", "model.sdf"]);
        let sdf = String::from_utf8(pkg.files[3].1.clone()).unwrap();
        assert!(
            sdf.contains("<uri>file:///home/me/models/Panel/meshes/Aruco_13.obj</uri>")
                && sdf.contains("<albedo_map>file:///home/me/models/Panel/textures/Aruco_13.png</albedo_map>"),
            "{sdf}"
        );

        // Both: model.sdf with model:// for Gazebo, model_file_uris.sdf beside it with file://
        // for RViz, and model.config naming model.sdf as before.
        let both = MeshUris::Both("/home/me/models/Panel".into());
        let pkg = sdf_model(&doc, &world, &world, &SdfOptions { mesh_uris: both, ..options(vec![decal.clone()]) }).unwrap();
        let files: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(files, ["textures/Aruco_13.png", "meshes/Aruco_13.obj", "model.config", FILE_URIS_SDF, "model.sdf"]);
        let text = |k: usize| String::from_utf8(pkg.files[k].1.clone()).unwrap();
        assert!(text(2).contains("<sdf version=\"1.9\">model.sdf</sdf>"), "{}", text(2));
        assert!(text(3).contains("<uri>file:///home/me/models/Panel/meshes/Aruco_13.obj</uri>"), "{}", text(3));
        assert!(text(4).contains("<uri>model://Panel/meshes/Aruco_13.obj</uri>"), "{}", text(4));
        assert_eq!(text(3).replace("file:///home/me/models/Panel/", ""), text(4).replace("model://Panel/", ""), "the same model");

        // Not static: a token mass, with a warning, when nothing gives it one.
        let pkg = sdf_model(&doc, &world, &world, &SdfOptions { is_static: false, ..options(vec![decal.clone()]) }).unwrap();
        let sdf = String::from_utf8(pkg.files[3].1.clone()).unwrap();
        assert!(sdf.contains("<static>false</static>") && sdf.contains("<mass>1e-6</mass>"), "{sdf}");
        assert!(pkg.warnings.iter().any(|w| w.contains("token mass")), "{:?}", pkg.warnings);
    }

    /// A bad decal is left out with a warning; nothing at all to write, a body that is not there
    /// and a name a folder can't have are refused.
    #[test]
    fn what_cannot_be_written_is_left_out_or_refused() {
        let doc = Document::new("t");
        let world = ModelState::default();
        let corners = [Vec3::ZERO, Vec3::X, Vec3::X * 2.0, Vec3::ZERO];
        let bad = vec![
            SdfDecal { name: "Gif".into(), corners: [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y], image: b"GIF89a".to_vec() },
            SdfDecal { name: "Line".into(), corners, image: png() },
        ];
        let pkg = sdf_model(&doc, &world, &world, &options(bad)).unwrap();
        let files: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(files, ["model.config", "model.sdf"]);
        assert_eq!(pkg.warnings.len(), 2, "{:?}", pkg.warnings);
        assert!(matches!(sdf_model(&doc, &world, &world, &options(Vec::new())), Err(IoError::Empty)));
        assert!(sdf_model(&doc, &world, &world, &SdfOptions { bodies: vec!["Nope".into()], ..options(Vec::new()) }).is_err());
        for name in ["", "  ", "a/b", "a\\b", "c:", "x\ny"] {
            assert!(sdf_model(&doc, &world, &world, &SdfOptions { name: name.into(), ..options(Vec::new()) }).is_err(), "{name:?}");
        }
        // Simple collision shapes are a kinematic model's: the one-link model refuses them.
        let decal = SdfDecal { name: "Tag".into(), corners: [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y], image: png() };
        assert!(sdf_model(&doc, &world, &world, &SdfOptions { simple_collisions: true, ..options(vec![decal]) }).is_err());
    }

    /// A `file://` URI names the model folder by its full path as RFC 8089 writes it: `/` between
    /// folders, a drive after a third `/`, a share naming its server, and a space or a letter
    /// outside ASCII written `%XX`.
    #[test]
    fn a_file_uri_names_the_folder_by_its_full_path() {
        assert_eq!(file_uri_prefix("/home/me/models/Panel"), "file:///home/me/models/Panel/");
        assert_eq!(file_uri_prefix("/home/me/models/Panel/"), "file:///home/me/models/Panel/");
        assert_eq!(file_uri_prefix("/home/me/my models/Grün"), "file:///home/me/my%20models/Gr%C3%BCn/");
        assert_eq!(file_uri_prefix("/a/100%#?"), "file:///a/100%25%23%3F/");
        // On Linux and macOS a `\` is part of a folder's name, not between two folders.
        assert_eq!(file_uri_prefix("/tmp/a\\b/Panel"), "file:///tmp/a%5Cb/Panel/");
        assert_eq!(file_uri_prefix("/:data/a\\b/Panel"), "file:///:data/a%5Cb/Panel/");
        assert_eq!(file_uri_prefix("C:\\Users\\me\\Panel"), "file:///C:/Users/me/Panel/");
        assert_eq!(file_uri_prefix("\\\\?\\C:\\Users\\me\\Panel"), "file:///C:/Users/me/Panel/");
        assert_eq!(file_uri_prefix("\\\\server\\share\\Panel"), "file://server/share/Panel/");
        assert_eq!(file_uri_prefix("\\\\?\\UNC\\server\\share\\Panel"), "file://server/share/Panel/");
        // An `&` in the path is XML text in model.sdf: escaped there, as every name is.
        assert_eq!(with_uri_prefix("<uri>meshes/a.stl</uri>", &file_uri_prefix("/x&y")), "<uri>file:///x%26y/meshes/a.stl</uri>");
        assert_eq!(with_uri_prefix("<uri>meshes/a.stl</uri>", "model://a&b/"), "<uri>model://a&amp;b/meshes/a.stl</uri>");
    }

    /// SDFormat reserves `world` and the `__…__` names: a link of such a name is written as the name
    /// without its underscores and `_link`, and `_` is added while another link or joint has that
    /// name. Every other name is as it was, so a joint's parent and child still find their link.
    #[test]
    fn a_link_named_for_a_reserved_word_is_written_under_another_name() {
        let names = ["world", "__model__", "arm", "world_link", "worldly"];
        let written = sdf_names(names.iter().copied(), std::iter::empty());
        // `world_link` is taken by the fourth link: `world` becomes `world_link_`. `__model__` has its
        // underscores stripped: `model_link`.
        assert_eq!(written.links, ["world_link_", "model_link", "arm", "world_link", "worldly"]);
        assert_eq!(written.notes.len(), 2, "{:?}", written.notes);
        assert!(written.notes[0].contains("`world`") && written.notes[0].contains("`world_link_`"), "{:?}", written.notes);
        let same = sdf_names(["base_link", "a__b", "__x"].iter().copied(), std::iter::empty());
        assert_eq!(same.links, ["base_link", "a__b", "__x"]);
        assert!(same.notes.is_empty());
    }

    /// Links and joints are siblings in SDFormat and may not share a name: a link `world` is not
    /// written as `world_link` when a joint is called that, a joint `world` is written `world_joint`
    /// (`__x__` is `x_joint`), and no name of either kind is another's.
    #[test]
    fn links_and_joints_are_written_under_names_that_are_all_different() {
        let written = sdf_names(["world", "arm"].iter().copied(), ["world_link", "world", "__x__", "hinge"].iter().copied());
        assert_eq!(written.links, ["world_link_", "arm"]);
        assert_eq!(written.joints, ["world_link", "world_joint", "x_joint", "hinge"]);
        assert_eq!(written.notes.len(), 3, "{:?}", written.notes);
        let all: Vec<&String> = written.links.iter().chain(&written.joints).collect();
        let unique: HashSet<&&String> = all.iter().collect();
        assert_eq!(unique.len(), all.len(), "{all:?}");
        // The anchor joint steers clear of all of them, links included.
        let mut taken = written.taken;
        taken.insert("world_to_arm".to_string());
        let (text, count) = world_anchors(&written.links, &[1], true, &mut taken);
        assert_eq!(count, 1);
        assert!(text.contains("name=\"world_to_arm_\""), "{text}");
    }

    /// A model that moves holds each root link to the world with a fixed joint named for it, the name
    /// kept clear of the model's own joints, when the design grounds something; a model with no root
    /// link has none, and nor has one with nothing grounded (it stays free, as it was).
    #[test]
    fn the_root_of_a_moving_model_is_fixed_to_the_world_when_something_is_grounded() {
        let links = ["base_link".to_string(), "arm".to_string()];
        let mut taken: HashSet<String> = ["world_to_base_link".to_string()].into();
        let (text, count) = world_anchors(&links, &[0], true, &mut taken);
        assert_eq!(count, 1);
        assert_eq!(
            text,
            "    <joint name=\"world_to_base_link_\" type=\"fixed\">\n      <parent>world</parent>\n      <child>base_link</child>\n    </joint>\n"
        );
        assert!(taken.contains("world_to_base_link_"));
        let (none, zero) = world_anchors(&links, &[], true, &mut taken);
        assert!(none.is_empty() && zero == 0);
        let (free, zero) = world_anchors(&links, &[0], false, &mut taken);
        assert!(free.is_empty() && zero == 0, "{free}");
    }

    #[test]
    fn zero_facet_f32_mesh_is_omitted_from_sdf_files_and_collision() {
        let base = Vec3::new(1e6, 1e6, 1e6);
        let tiny_pos = [base, base + Vec3::new(0.01, 0.0, 0.0), base + Vec3::new(0.0, 0.01, 0.0), base + Vec3::new(0.0, 0.0, 0.01)];
        let mut obj_tet = String::new();
        for p in tiny_pos {
            obj_tet += &format!("v {} {} {}\n", p.x, p.y, p.z);
        }
        for t in [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] {
            obj_tet += &format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1);
        }
        let imp = crate::mesh_import_feature(obj_tet.as_bytes(), "tiny.obj").unwrap();
        let mut doc = Document::new("t");
        let id = doc.add_feature(imp.kind, Some(&imp.name)).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        assert!(model.result(id).unwrap().error.is_none());
        let world = model.state();
        let pkg = sdf_model(
            &doc,
            &world,
            &world,
            &options(vec![SdfDecal {
                name: "D".into(),
                corners: [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 0.0)],
                image: png(),
            }]),
        )
        .unwrap();
        assert_eq!(pkg.bodies, 0);
        assert!(pkg.files.iter().all(|(path, _)| !path.ends_with(".stl")), "{:?}", pkg.files.iter().map(|(p, _)| p).collect::<Vec<_>>());
        assert!(pkg.warnings.iter().any(|w| w.contains("has nothing to draw")), "{:?}", pkg.warnings);
    }
}
