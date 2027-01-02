//! A FreeCAD design's history rebuilt as SolidCraft features: its sketches, the operations that
//! use them (Pad, Pocket, Revolution, Groove, Fillet, Chamfer) and the bodies they build. A body
//! that starts from another object's shape (a BaseFeature) starts from that shape as the file
//! stores it, an Import feature, and its later features are rebuilt on it; the object it copies
//! is left out when the file hides it.
//!
//! cadmpeg decodes the file at full depth into its neutral model (CADIR 11); this module reads
//! that model's design arenas through their serialised (wire) form, which is stable for a pinned
//! cadmpeg, and writes a small [`Document`] with one feature per FreeCAD feature, in history
//! order. A value is a literal or names a parameter, whose value is in millimetres and radians. Sketch
//! geometry is FreeCAD's stored solved geometry; a constraint is carried over only when the
//! sketch still solves to that same geometry with it.
//!
//! What cannot be rebuilt (another operation, an up-to-face extent, a sketch curve kind we do not
//! draw) is an error naming it, and every other feature type that is not rebuilt: the caller then
//! imports the file's solids as before. The caller also compares the rebuilt bodies with the
//! file's own solids ([`check_against`]).

use cad_geom::det::DetMath;
use std::collections::HashMap;

use cad_values::{Plane, Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::sketch::{ConstraintKind, CurveKind, Sketch, SolveReport};
use solidcraft_doc::{
    AxisRef, Dir, Direction, Document, Expr, Extent, ExtrudeConvention, FeatureKind, Operation, PlaneRef, Position, ProfileSel, RevolveConvention,
    SketchId,
};
use solidcraft_geom::prelude::*;

/// Features read at most (a design with more is imported as solids).
const MAX_FEATURES: usize = 2000;
/// Sketch entities and constraints read at most per sketch.
const MAX_SKETCH_ITEMS: usize = 2000;
/// Two sketch points closer than this (mm) are one point.
const SAME_POINT: f64 = 1e-7;
/// A solve may move a point this far (mm) and still keep FreeCAD's geometry.
const KEPT: f64 = 1e-6;

/// A FreeCAD design rebuilt as features.
pub struct NativeDesign {
    /// The features, in history order, in the document's root component; the bodies are named
    /// after FreeCAD's bodies.
    pub doc: Document,
    /// What came over only in part (constraints that were left out, for one).
    pub warnings: Vec<String>,
    /// The sketches (feature ids in `doc`) that FreeCAD does not show.
    pub hidden_sketches: Vec<u64>,
}

pub(super) use solidcraft_cadmpeg::DesignHistory as Arenas;

/// Where a fillet or chamfer edge is: a point on it, in model coordinates, by the pick naming it.
type EdgePoint<'a> = dyn Fn(&Value) -> Option<Vec3> + 'a;

/// A row-major 4 × 4 placement matrix.
pub(super) type Mat4 = [[f64; 4]; 4];

fn apply(m: &Mat4, p: Vec3) -> Vec3 {
    let row = |r: &[f64; 4]| r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3];
    Vec3::new(row(&m[0]), row(&m[1]), row(&m[2]))
}

fn rotate(m: &Mat4, d: Vec3) -> Vec3 {
    let row = |r: &[f64; 4]| r[0] * d.x + r[1] * d.y + r[2] * d.z;
    Vec3::new(row(&m[0]), row(&m[1]), row(&m[2]))
}

/// A row-major placement as the column-major one a design keeps.
fn column_major(m: &Mat4) -> solidcraft_doc::Mat {
    std::array::from_fn(|c| std::array::from_fn(|r| m[r][c]))
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str()
}

fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k)?.as_f64().filter(|x| x.is_finite())
}

fn vec3(v: Option<&Value>) -> Option<Vec3> {
    let v = v?;
    Some(Vec3::new(f(v, "x")?, f(v, "y")?, f(v, "z")?))
}

fn uv(v: Option<&Value>) -> Option<Vec2> {
    let v = v?;
    Some(Vec2::new(f(v, "u")?, f(v, "v")?))
}

fn mm(v: f64) -> Expr {
    Expr::from(format!("{} mm", round(v)).as_str())
}

fn deg(radians: f64) -> Expr {
    Expr::from(format!("{} deg", round(radians.to_degrees())).as_str())
}

/// `v` without the last bits of binary noise (`9.999999999999998` → `10`).
fn round(v: f64) -> f64 {
    let r = (v * 1e9).round() / 1e9;
    if r == 0.0 { 0.0 } else { r }
}

/// The FreeCAD object name in an id such as `fcstd:design:feature#Pad`.
fn short(id: &str) -> &str {
    id.rsplit_once('#').map_or(id, |(_, n)| n)
}

/// A feature's operation: its kind (`extrude`, `sketch`, ...) and its value.
fn operation(feature: &Value) -> Option<(&str, &Value)> {
    let op = feature.pointer("/definition/operation")?;
    Some((s(op, "kind")?, op.get("value").unwrap_or(&Value::Null)))
}

/// A literal boolean dimension's value.
fn flag(v: Option<&Value>) -> Option<bool> {
    let v = v?;
    (s(v, "kind") == Some("literal")).then(|| v.get("value")?.as_bool()).flatten()
}

/// A resolved direction (`{x, y, z}`) of a construction: its `resolved` value, or the member
/// `key` of it.
fn resolved_vec(c: Option<&Value>, key: Option<&str>) -> Option<Vec3> {
    let r = c?.get("resolved")?;
    vec3(match key {
        Some(k) => r.get(k),
        None => Some(r),
    })
}

/// The features a selection picks (`feature` or `feature_result` targets), in its order.
fn picked_features(selection: Option<&Value>) -> Vec<&str> {
    selection
        .and_then(|sel| sel.pointer("/picks/value"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let t = p.get("target")?;
            matches!(s(t, "kind"), Some("feature" | "feature_result")).then(|| s(t, "value")).flatten()
        })
        .collect()
}

/// What a solid operation does with its result: `new_body`, `join`, `cut` or `intersect`.
fn boolean(v: &Value) -> &str {
    match v.pointer("/output/boolean/kind").and_then(Value::as_str) {
        Some("apply") => v.pointer("/output/boolean/op/kind").and_then(Value::as_str).unwrap_or("join"),
        Some(other) => other,
        None => "join",
    }
}

/// Whether [`rebuild`] makes something of a feature whose operation is `kind`: a `stored` shape
/// only when it is `linked`, a copy of another object's shape (`extract`) only when it is a
/// body's `base`.
fn rebuilds(kind: &str, linked: bool, base: bool) -> bool {
    match kind {
        "datum" | "spreadsheet" | "sketch" | "extrude" | "revolve" | "primitive" | "fillet" | "chamfer" | "pattern" => true,
        "stored" => linked,
        "extract" => base,
        _ => false,
    }
}

/// What stops a rebuild, in history order.
enum Stop {
    /// Why a feature of a type that is rebuilt could not be made.
    Reason(String),
    /// The features (`names`) of one FreeCAD type (`tag`) and operation (`kind`) that is not
    /// rebuilt.
    Type { tag: String, kind: String, names: Vec<String> },
}

/// Everything that stops a rebuild: the first feature that could not be made, and every feature
/// type that is not rebuilt.
#[derive(Default)]
struct NotRebuilt(Vec<Stop>);

impl NotRebuilt {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Why a feature of a type that is rebuilt could not be made.
    fn reason(&mut self, why: String) {
        self.0.push(Stop::Reason(why));
    }

    /// A feature `name` of FreeCAD type `tag` and operation `kind`, which is not rebuilt.
    fn feature(&mut self, tag: &str, kind: &str, name: &str) {
        let known = self.0.iter_mut().find_map(|stop| match stop {
            Stop::Type { tag: t, kind: k, names } if t == tag && k == kind => Some(names),
            _ => None,
        });
        match known {
            Some(names) => names.push(name.to_string()),
            None => self.0.push(Stop::Type { tag: tag.to_string(), kind: kind.to_string(), names: vec![name.to_string()] }),
        }
    }

    /// One sentence for each stop: a type names its first features and counts the rest.
    fn message(&self) -> String {
        let sentences: Vec<String> = self
            .0
            .iter()
            .map(|stop| match stop {
                Stop::Reason(why) => why.clone(),
                Stop::Type { tag, kind, names } => {
                    let listed = match names.as_slice() {
                        [] => String::new(),
                        [a] => a.clone(),
                        [a, b] => format!("{a} and {b}"),
                        [a, b, c] => format!("{a}, {b} and {c}"),
                        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
                    };
                    format!("{listed}: FreeCAD {tag} ({kind}) is not rebuilt yet")
                }
            })
            .collect();
        sentences.join("; ")
    }
}

/// Whether `stored`, the shape a file stores for feature `name`, is one solid, which a body can
/// start from; else why not.
pub(super) fn one_solid(name: &str, stored: &solidcraft_kernel::ImportRecords) -> Result<(), String> {
    match stored.bodies.as_slice() {
        [] => Err(format!("{name}: its stored shape could not be read")),
        [shape] if shape.brep.is_some() && !shape.is_open() => Ok(()),
        [_] => Err(format!("{name}: a copied shape that is not a solid is not rebuilt yet")),
        more => Err(format!("{name}: a copied shape of {} bodies is not rebuilt yet", more.len())),
    }
}

/// The design's history rebuilt as features. `file` is the name of the FreeCAD file, which the
/// Import feature of a body's base shape shows.
pub(super) fn rebuild(arenas: &Arenas, file: &str) -> Result<NativeDesign, String> {
    if arenas.features.len() > MAX_FEATURES {
        return Err(format!("{} features (at most {MAX_FEATURES} are rebuilt)", arenas.features.len()));
    }
    let mut b = Builder::new(arenas);
    // A point on a model edge a pick names, placed: by the object whose shape it is on, and that
    // object by its body. A pick states the point (its witness, in its object's frame), or the
    // edge it resolves to (on which cadmpeg's reader gives a point).
    let placed_edge = |pick: &Value| -> Option<Vec3> {
        let object = pick.pointer("/target/value/within/value").and_then(Value::as_str).map(short);
        let at = match vec3(pick.pointer("/witness/point")) {
            Some(p) => p,
            None => {
                let resolved = pick.get("resolved").and_then(Value::as_array)?;
                let [edge] = resolved.as_slice() else { return None };
                arenas.edge_points.get(s(edge, "value").filter(|_| s(edge, "kind") == Some("edge"))?).copied()?
            }
        };
        let p = object.and_then(|o| arenas.placements.get(o)).map_or(at, |m| apply(m, at));
        let body = object.and_then(|o| arenas.bodies.get(&format!("fcstd:design:feature#{o}"))).map(|(_, key)| key);
        Some(body.and_then(|k| arenas.placements.get(k)).map_or(p, |m| apply(m, p)))
    };
    // The objects PartDesign bodies start from: what each body's BaseFeature copies.
    let copied: std::collections::HashSet<&str> = arenas
        .features
        .iter()
        .filter(|feature| s(feature, "id").is_some_and(|id| arenas.bodies.contains_key(id)))
        .filter_map(|feature| operation(feature).filter(|(kind, _)| *kind == "extract"))
        .flat_map(|(_, v)| picked_features(v.get("source")))
        .collect();
    let mut stops = NotRebuilt::default();
    for feature in &arenas.features {
        let id = s(feature, "id").unwrap_or_default();
        let name = s(feature, "name").map_or_else(|| short(id).to_string(), str::to_string);
        let suppressed = flag(feature.get("suppressed")).unwrap_or(false);
        let tag = arenas.types.get(id).map_or("feature", String::as_str);
        let (kind, v) = operation(feature).ok_or_else(|| format!("{name}: no definition"))?;
        let body = arenas.bodies.get(id).map(|(name, _)| name.clone());
        b.frame = arenas.bodies.get(id).and_then(|(_, key)| arenas.placements.get(key)).copied().unwrap_or(IDENTITY);
        // A linked copy of other geometry (a binder, for sketches to refer to) makes no solid.
        let linked = kind == "stored" && v.pointer("/origin/kind").and_then(Value::as_str) == Some("linked");
        // A PartDesign body's copy of another object's shape, not turned inside out: its
        // BaseFeature.
        let base = kind == "extract" && body.is_some() && v.get("reversed").and_then(Value::as_bool) != Some(true);
        // An object a body starts from a copy of, hidden in the file (FreeCAD shows the body in
        // its place): it makes no body, as the file's solids come in without its hidden shapes.
        if body.is_none() && copied.contains(id) && arenas.stored.hidden(id) {
            b.warnings.push(format!("{name}: hidden in FreeCAD, where a body starts from a copy of it; left out"));
            continue;
        }
        if !suppressed && !rebuilds(kind, linked, base) {
            stops.feature(tag, kind, &name);
            continue;
        }
        // After the first feature that stops the rebuild, the rest are read for their types only.
        if !stops.is_empty() {
            continue;
        }
        let made = match kind {
            // Construction geometry and copies of other geometry make no solid.
            "datum" | "spreadsheet" => Ok(None),
            "stored" if linked => Ok(None),
            "sketch" => b.sketch(arenas, v.as_str().unwrap_or_default(), &name).map(Some),
            _ if suppressed => {
                b.warnings.push(format!("{name}: suppressed in FreeCAD, left out"));
                Ok(None)
            }
            "extrude" => b.extrude(v, &name, body.as_deref()).map(Some),
            "revolve" => b.revolve(v, &name, body.as_deref()).map(Some),
            "primitive" => {
                let placement = arenas.placements.get(short(id)).copied().unwrap_or(IDENTITY);
                b.primitive(v, &name, body.as_deref(), &placement).map(Some)
            }
            "fillet" | "chamfer" => b.edge_treatment(v, kind == "fillet", &name, body.as_deref(), &placed_edge).map(Some),
            "pattern" => b.pattern(v, &name, body.as_deref(), arenas.pattern_axes.get(short(id))).map(Some),
            "extract" if base => b.base(arenas, id, &name, body.as_deref(), file).map(Some),
            other => Err(format!("{name}: FreeCAD {tag} ({other}) is not rebuilt yet")),
        };
        let made = match made {
            Ok(made) => made,
            Err(why) => {
                stops.reason(why);
                continue;
            }
        };
        if let Some(fid) = made {
            b.made.insert(id.to_string(), fid);
            if arenas.hidden_sketches.contains(id) {
                b.hidden_sketches.push(fid);
            }
        }
        if let (Some(fid), true) = (made, suppressed)
            && let Some(f) = b.doc.feature_mut(fid)
        {
            f.suppressed = true;
        }
    }
    if !stops.is_empty() {
        return Err(stops.message());
    }
    if b.bodies.is_empty() {
        return Err("no solid is built by its history".into());
    }
    Ok(NativeDesign { doc: b.doc, warnings: b.warnings, hidden_sketches: b.hidden_sketches })
}

/// The design's sketches alone, for a file whose history is not rebuilt: each comes in as
/// [`rebuild`] makes it (on its placed plane, with the constraints that keep its geometry), so
/// the file's solids can come in with its sketches beside them. A sketch that cannot be made is
/// left out with a warning saying why, and one that FreeCAD does not show is named in
/// [`NativeDesign::hidden_sketches`]. An error when no sketch can be made.
pub(super) fn sketches(arenas: &Arenas) -> Result<NativeDesign, String> {
    if arenas.features.len() > MAX_FEATURES {
        return Err(format!("{} features (at most {MAX_FEATURES} are read)", arenas.features.len()));
    }
    let mut b = Builder::new(arenas);
    let mut made = 0;
    for feature in &arenas.features {
        let Some(("sketch", v)) = operation(feature) else { continue };
        let id = s(feature, "id").unwrap_or_default();
        let name = s(feature, "name").map_or_else(|| short(id).to_string(), str::to_string);
        b.frame = arenas.bodies.get(id).and_then(|(_, key)| arenas.placements.get(key)).copied().unwrap_or(IDENTITY);
        match b.sketch(arenas, v.as_str().unwrap_or_default(), &name) {
            Ok(fid) => {
                made += 1;
                if arenas.hidden_sketches.contains(id) {
                    b.hidden_sketches.push(fid);
                }
            }
            Err(e) => b.warnings.push(format!("{e}; the sketch was left out")),
        }
    }
    if made == 0 {
        return Err("no sketch could be read".into());
    }
    Ok(NativeDesign { doc: b.doc, warnings: b.warnings, hidden_sketches: b.hidden_sketches })
}

struct Builder {
    doc: Document,
    warnings: Vec<String>,
    /// Our sketch features that FreeCAD does not show.
    hidden_sketches: Vec<u64>,
    /// cadmpeg sketch id → (our sketch feature, its plane).
    sketches: HashMap<String, (u64, Plane)>,
    /// FreeCAD body name → whether a feature has made it yet.
    bodies: HashMap<String, ()>,
    /// The placement of the body the current feature is in.
    frame: Mat4,
    /// cadmpeg feature id → our feature made for it (the last, when it made several).
    made: HashMap<String, u64>,
    /// Each parameter's number (mm, radians, or a count), by parameter id.
    values: HashMap<String, f64>,
}

const IDENTITY: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// The parts of a sketch entity a constraint can name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Role {
    Start,
    End,
    Center,
    Point,
}

impl Builder {
    fn new(arenas: &Arenas) -> Builder {
        Builder {
            doc: Document::new("FreeCAD"),
            warnings: Vec::new(),
            hidden_sketches: Vec::new(),
            sketches: HashMap::new(),
            bodies: HashMap::new(),
            frame: IDENTITY,
            made: HashMap::new(),
            values: parameter_values(arenas),
        }
    }

    /// A dimension's value: a literal, or the value of the parameter it names.
    fn value(&self, v: Option<&Value>) -> Option<f64> {
        let v = v?;
        let x = match s(v, "kind")? {
            "literal" => v.get("value")?.as_f64()?,
            "parameter" => *self.values.get(s(v, "value")?)?,
            _ => return None,
        };
        x.is_finite().then_some(x)
    }

    /// A radial dimension (`radius` or `diameter`) as a radius.
    fn radius(&self, v: Option<&Value>) -> Option<f64> {
        let v = v?;
        match s(v, "kind")? {
            "radius" => self.value(v.get("value")),
            "diameter" => self.value(v.get("value")).map(|d| d / 2.0),
            _ => None,
        }
    }

    fn add(&mut self, kind: FeatureKind, name: &str) -> Result<u64, String> {
        // Two sketches (or planes) may not share a name; FreeCAD labels can repeat, so number it.
        // The copies of a file are numbered in the whole design, each in its own component.
        let free = if self.doc.name_clash_anywhere(&kind, name) {
            solidcraft_doc::copy_name(name, |n| self.doc.name_clash_anywhere(&kind, n))
        } else {
            name.to_string()
        };
        self.doc.add_feature(kind, Some(&free)).map_err(|e| format!("{name}: {e}"))
    }

    /// The operation and target of a solid feature in FreeCAD body `body`.
    fn operation(&mut self, op: &str, name: &str, body: Option<&str>) -> Result<(Operation, Vec<solidcraft_doc::BodyName>, Option<String>), String> {
        let Some(body) = body else {
            // A Part workbench solid: a body of its own.
            return match op {
                "new_body" => Ok((Operation::NewBody, Vec::new(), Some(name.to_string()))),
                _ => Err(format!("{name}: a {op} outside a body is not rebuilt yet")),
            };
        };
        if self.bodies.contains_key(body) {
            let operation = match op {
                "join" | "new_body" => Operation::Join,
                "cut" => Operation::Cut,
                "intersect" => Operation::Intersect,
                other => return Err(format!("{name}: boolean {other} is not rebuilt yet")),
            };
            Ok((operation, vec![body.into()], None))
        } else {
            match op {
                // A body's first solid feature makes the body.
                "join" | "new_body" => {
                    self.bodies.insert(body.to_string(), ());
                    Ok((Operation::NewBody, Vec::new(), Some(body.to_string())))
                }
                _ => Err(format!("{name}: a {op} with nothing to act on")),
            }
        }
    }

    fn named(&mut self, id: u64, body: Option<String>) {
        if let (Some(body), Some(f)) = (body, self.doc.feature_mut(id)) {
            self.bodies.insert(body.clone(), ());
            f.body_names = vec![body];
        }
    }

    /// A body's copy of another object's shape (a PartDesign BaseFeature) as the solid the file
    /// stores for it: an Import feature that makes the body where the body and the feature put
    /// it, for the features after it to change.
    fn base(&mut self, arenas: &Arenas, id: &str, name: &str, body: Option<&str>, file: &str) -> Result<u64, String> {
        let Some(body) = body else {
            return Err(format!("{name}: a copied shape outside a body is not rebuilt yet"));
        };
        if self.bodies.contains_key(body) {
            return Err(format!("{name}: a copied shape after its body's first solid is not rebuilt yet"));
        }
        let mut records = arenas
            .stored
            .after(id)
            .ok_or_else(|| format!("{name}: the file stores no shape for it"))?
            .map_err(|why| format!("{name}: its stored shape could not be read: {why}"))?;
        one_solid(name, &records)?;
        let object = arenas.placements.get(short(id)).copied().unwrap_or(IDENTITY);
        let placed = solidcraft_doc::mat_mul(&column_major(&self.frame), &column_major(&object));
        for shape in &mut records.bodies {
            let at = shape.placement.map_or(placed, |own| solidcraft_doc::mat_mul(&placed, &own));
            shape.placement = (at != solidcraft_doc::IDENTITY).then_some(at);
            shape.hidden = false;
        }
        let bytes = solidcraft_kernel::records_digest(&records).map_err(|e| format!("{name}: {e}"))?.bytes;
        crate::design::check_step_importable_bytes(bytes).map_err(|e| format!("{name}: {e}"))?;
        let kind = FeatureKind::Import {
            file: file.to_string(),
            step: "".into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: Some(solidcraft_kernel::SharedRecords::new(records)),
            body_index: None,
        };
        let made = self.add(kind, name)?;
        self.named(made, Some(body.to_string()));
        Ok(made)
    }

    fn profile(&self, d: &Value, name: &str) -> Result<(u64, Plane), String> {
        let picks = d.pointer("/profile/picks/value").and_then(Value::as_array).ok_or_else(|| format!("{name}: no profile"))?;
        let sketch = match picks.as_slice() {
            [one] if one.pointer("/target/kind").and_then(Value::as_str) == Some("sketch") => one.pointer("/target/value").and_then(Value::as_str),
            _ => None,
        };
        let id = sketch.ok_or_else(|| format!("{name}: a profile that is not a sketch is not rebuilt yet"))?;
        self.sketches.get(id).copied().ok_or_else(|| format!("{name}: its sketch was not rebuilt"))
    }

    /// One end of a span: at the origin (`Some(0)`), at an amount from it, or through all
    /// (`None`); what else is an error naming it.
    fn limit(&self, l: Option<&Value>, name: &str, what: &str) -> Result<Option<f64>, String> {
        let l = l.ok_or_else(|| format!("{name}: no extent"))?;
        match s(l, "kind") {
            Some("at_origin") => Ok(Some(0.0)),
            Some("amount") => self.value(l.get("value")).map(Some).ok_or_else(|| format!("{name}: no {what}")),
            Some("through_all") => Ok(None),
            Some(other) => Err(format!("{name}: a {what} {} is not rebuilt yet", other.replace('_', " "))),
            None => Err(format!("{name}: no extent")),
        }
    }

    /// An extrusion (a FreeCAD Pad or Pocket): cadmpeg states the direction the material lies
    /// in (a Pocket's against its sketch normal, or the one `Reversed` turns), and the span along
    /// it from the sketch plane.
    fn extrude(&mut self, d: &Value, name: &str, body: Option<&str>) -> Result<u64, String> {
        let (sketch, plane) = self.profile(d, name)?;
        if d.pointer("/origin/kind").and_then(Value::as_str).is_some_and(|k| k != "profile_plane") {
            return Err(format!("{name}: an extrusion that starts off its sketch plane is not rebuilt yet"));
        }
        if d.pointer("/output/body/kind").and_then(Value::as_str).is_some_and(|k| k != "solid") {
            return Err(format!("{name}: a surface extrusion is not rebuilt yet"));
        }
        if d.get("draft").is_some_and(|d| !d.is_null()) {
            return Err(format!("{name}: a tapered extrusion is not rebuilt yet"));
        }
        if flag(d.get("outside")) == Some(true) {
            return Err(format!("{name}: an extrusion of the outside of its profile is not rebuilt yet"));
        }
        let along = match d.pointer("/direction/kind").and_then(Value::as_str) {
            Some("along") => {
                rotate(&self.frame, resolved_vec(d.pointer("/direction/direction"), None).ok_or_else(|| format!("{name}: no direction"))?)
            }
            _ if flag(d.pointer("/direction/reversed")) == Some(true) => -plane.normal(),
            _ => plane.normal(),
        };
        let n = plane.normal();
        let cos = along.dot(n) / along.len().max(f64::MIN_POSITIVE);
        if cos.abs() < 1.0 - 1e-9 {
            return Err(format!("{name}: an extrusion along a slanted direction is not rebuilt yet"));
        }
        let span = d.get("span").ok_or_else(|| format!("{name}: no extent"))?;
        // `first` along the direction (`None`: through all), `second` against it.
        let (cos, symmetric, first, second) = match s(span, "kind") {
            Some("between") => {
                let start = self.limit(span.get("start"), name, "extrusion")?;
                let end = self.limit(span.get("end"), name, "extrusion")?;
                match (start, end) {
                    (Some(0.0), end) => (cos, false, end, Some(0.0)),
                    // Against the direction only: the other way, one-sided.
                    (start, Some(0.0)) => (-cos, false, start, Some(0.0)),
                    (None, None) => (cos, true, None, None),
                    (Some(a), Some(b)) => (cos, false, Some(b), Some(a)),
                    _ => return Err(format!("{name}: a two-sided extrusion through all on one side only is not rebuilt yet")),
                }
            }
            Some("symmetric") => {
                let amount = self.value(span.get("amount")).ok_or_else(|| format!("{name}: no length"))?;
                // FreeCAD's mid-plane length is the total; a length each side is half of it.
                let total = if span.get("measure").and_then(Value::as_str) == Some("each") { 2.0 * amount } else { amount };
                (cos, true, Some(total), None)
            }
            _ => return Err(format!("{name}: no extent")),
        };
        let positive = if cos > 0.0 { Direction::Positive } else { Direction::Negative };
        let through = first.is_none();
        let (direction, distance, distance2, convention) = match (symmetric, second) {
            (true, _) => (Direction::Symmetric, first, None, ExtrudeConvention::TotalDistance),
            (false, Some(b)) if b != 0.0 => (positive, first, Some(b), ExtrudeConvention::LegacyPerSide),
            (false, _) => (positive, first, None, ExtrudeConvention::LegacyPerSide),
        };
        let first = distance;
        let second = distance2;
        let (operation, targets, made) = self.operation(boolean(d), name, body)?;
        let profiles = self.even_odd(sketch);
        let kind = FeatureKind::Extrude {
            sketch: SketchId(sketch),
            profiles,
            target_features: Vec::new(),
            extent: Extent {
                distance: mm(first.unwrap_or(10.0)),
                convention,
                direction,
                distance2: second.map(mm),
                start_offset: None,
                symmetric_offset: false,
                through_all: through,
                taper: None,
                taper2: None,
                to: None,
                to_offset: None,
                from: None,
                // The PR was written before these: no second side follows the first (the
                // FreeCAD two-sided extent is one side each way), no taper, no join apart.
                second_follows_first: false,
                through_all_to_corner: through,
                through_all_by_direction: false,
                corner: None,
                to_body_apart: false,
                through_all2: false,
                to2: None,
                to_offset2: None,
                from_level: false,
                pick_clamped: false,
                from_curved_level: false,
                picked_placements: Vec::new(),
                one_sided_direction: None,
                to_ref: None,
                from_ref: None,
                to2_ref: None,
                extend_to_face: false,
                to_snapped_face: false,
                to_guessed_end: false,
                to_next: false,
                profile_offset: None,
            },
            operation,
            targets,
            thin: None,
        };
        let id = self.add(kind, name)?;
        self.named(id, made);
        Ok(id)
    }

    /// A box, cylinder, cone, sphere or torus at its object's `placement` (in its body).
    fn primitive(&mut self, d: &Value, name: &str, body: Option<&str>, placement: &Mat4) -> Result<u64, String> {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let shape = d.get("shape").ok_or_else(|| format!("{name}: no solid"))?;
        let solid = shape.get("value").unwrap_or(&Value::Null);
        let at = apply(&self.frame, apply(placement, Vec3::ZERO));
        let x = rotate(&self.frame, rotate(placement, Vec3::X));
        let y = rotate(&self.frame, rotate(placement, Vec3::Y));
        let z = rotate(&self.frame, rotate(placement, Vec3::Z));
        let upright = near(x, Vec3::X) && near(y, Vec3::Y);
        let (op, targets, made) = self.operation(boolean(d), name, body)?;
        if !targets.is_empty() && self.bodies.len() > 1 {
            return Err(format!("{name}: a primitive combined with one of several bodies is not rebuilt yet"));
        }
        let kind = s(shape, "kind");
        let size = |i: usize| self.value(solid.get("size").and_then(|s| s.get(i))).ok_or_else(|| format!("{name}: no size"));
        let radius = |v: Option<&Value>| self.radius(v).ok_or_else(|| format!("{name}: no radius"));
        let height = || self.value(solid.get("height")).ok_or_else(|| format!("{name}: no height"));
        // An angle a primitive states, or the whole of it where it states none.
        let whole = |v: Option<&Value>, full: f64| v.is_none_or(Value::is_null) || self.value(v).is_some_and(|a| (a - full).abs() < 1e-9);
        let latitudes = |lo: f64, hi: f64| {
            let l = solid.get("latitudes");
            l.is_none_or(Value::is_null) || (whole(l.and_then(|l| l.get(0)), lo) && whole(l.and_then(|l| l.get(1)), hi))
        };
        let partial = || Err(format!("{name}: a partial or turned {} is not rebuilt yet", kind.unwrap_or("primitive")));
        let corner = solidcraft_doc::point_expr(at);
        let kind = match kind {
            Some("box") if upright => FeatureKind::Box {
                corner,
                length: mm(size(0)?),
                width: mm(size(1)?),
                height: mm(size(2)?),
                operation: op,
                // FreeCAD places a Part box by its lowest corner, as `corner` is.
                centred: false,
                turn: None,
            },
            Some("cylinder") if whole(solid.get("angle"), TAU) => FeatureKind::Cylinder {
                base: corner,
                axis: solidcraft_doc::dir_expr(z),
                radius: mm(radius(solid.get("radius"))?),
                height: mm(height()?),
                operation: op,
                references: Vec::new(),
            },
            Some("cone") if whole(solid.get("angle"), TAU) => FeatureKind::Cone {
                base: corner,
                axis: solidcraft_doc::dir_expr(z),
                radius: mm(radius(solid.get("radii").and_then(|r| r.get(0)))?),
                top_radius: mm(radius(solid.get("radii").and_then(|r| r.get(1)))?),
                height: mm(height()?),
                operation: op,
                references: Vec::new(),
            },
            Some("sphere") if latitudes(-FRAC_PI_2, FRAC_PI_2) && whole(solid.get("longitude"), TAU) => {
                FeatureKind::Sphere { center: corner, radius: mm(radius(solid.get("radius"))?), operation: op }
            }
            Some("torus") if near(z, Vec3::Z) && latitudes(-PI, PI) && whole(solid.get("longitude"), TAU) => FeatureKind::Torus {
                center: corner,
                major: mm(radius(solid.get("radii").and_then(|r| r.get(0)))?),
                minor: mm(radius(solid.get("radii").and_then(|r| r.get(1)))?),
                operation: op,
            },
            Some("box" | "cylinder" | "cone" | "sphere" | "torus") => return partial(),
            Some(other) => return Err(format!("{name}: a {other} primitive is not rebuilt yet")),
            None => return Err(format!("{name}: no solid")),
        };
        let id = self.add(kind, name)?;
        self.named(id, made);
        Ok(id)
    }

    /// The regions FreeCAD makes faces of: a loop inside another is a hole, one inside that
    /// a region again (even-odd). All the sketch's profiles when none is nested in another.
    fn even_odd(&self, sketch: u64) -> ProfileSel {
        let Ok(sk) = self.doc.sketch(sketch) else { return ProfileSel::All };
        let profiles = solidcraft_doc::sketch::find_profiles(sk);
        let outer_area = |p: &solidcraft_doc::sketch::Profile| p.region.outer.signed_area().abs();
        let keep: Vec<&solidcraft_doc::sketch::Profile> = profiles
            .iter()
            .filter(|p| {
                let Some(on) = p.region.outer.polyline(1e-3).first().copied() else { return true };
                let depth = profiles.iter().filter(|q| outer_area(q) > outer_area(p) && q.region.outer.contains(on)).count();
                depth % 2 == 0
            })
            .collect();
        if keep.len() == profiles.len() {
            return ProfileSel::All;
        }
        let whole = keep
            .iter()
            .map(|p| p.whole_curve_boundaries().map(|(outer, holes)| solidcraft_doc::WholeProfileBoundary { outer, holes }))
            .collect::<Option<Vec<_>>>();
        match whole {
            Some(profiles) if !profiles.is_empty() => ProfileSel::WholeBoundaries { profiles },
            _ => ProfileSel::All,
        }
    }

    /// A Mirrored, LinearPattern or PolarPattern of features: their copies, replayed.
    /// `axis`: the origin axis the pattern names, when it names one (see [`Arenas::pattern_axes`]).
    fn pattern(&mut self, d: &Value, name: &str, body: Option<&str>, axis: Option<&(Vec3, Vec3)>) -> Result<u64, String> {
        if body.is_none_or(|b| !self.bodies.contains_key(b)) {
            return Err(format!("{name}: a pattern outside a body is not rebuilt yet"));
        }
        if d.pointer("/seeds/kind").and_then(Value::as_str) != Some("features") {
            return Err(format!("{name}: a pattern of bodies or faces is not rebuilt yet"));
        }
        let mut features = Vec::new();
        for seed in picked_features(d.pointer("/seeds/features")) {
            let made = self.made.get(seed);
            features.push(solidcraft_doc::FeatureId(*made.ok_or_else(|| format!("{name}: it copies something that was not rebuilt"))?));
        }
        if features.is_empty() {
            return Err(format!("{name}: nothing to copy"));
        }
        let layout = d.get("layout").ok_or_else(|| format!("{name}: no pattern"))?;
        let p = layout.get("value").unwrap_or(&Value::Null);
        // A run's count and the step between its copies: FreeCAD's overall length (or angle) spans
        // its copies, the first to the last.
        let run = |run: Option<&Value>, what: &str| -> Result<(u64, f64), String> {
            let spacing = run.and_then(|r| r.get("spacing")).ok_or_else(|| format!("{name}: no {what}"))?;
            let v = spacing.get("value").unwrap_or(&Value::Null);
            let count =
                self.value(v.get("count")).filter(|n| n.fract() == 0.0 && (1.0..=10_000.0).contains(n)).ok_or_else(|| format!("{name}: no count"))?;
            let count = count as u64;
            let step = match s(spacing, "kind") {
                Some("pitch") => self.value(v.get("pitch")),
                Some("span") => self.value(v.get("span")).map(|span| if count > 1 { span / (count - 1) as f64 } else { span }),
                _ => None,
            };
            Ok((count, step.ok_or_else(|| format!("{name}: no {what}"))?))
        };
        let kind = match s(layout, "kind") {
            Some("mirror") => {
                let origin = apply(&self.frame, resolved_vec(p.get("plane"), Some("origin")).ok_or_else(|| format!("{name}: no mirror plane"))?);
                let normal = rotate(&self.frame, resolved_vec(p.get("plane"), Some("normal")).ok_or_else(|| format!("{name}: no mirror plane"))?);
                let plane = Plane::from_normal(origin, normal).ok_or_else(|| format!("{name}: a degenerate mirror plane"))?;
                FeatureKind::Mirror { features, plane: PlaneRef::Custom { plane }, bodies: Vec::new(), combine: false, placements: Vec::new() }
            }
            Some("linear") if p.get("second").is_none_or(Value::is_null) => {
                let (count, spacing) = run(p.pointer("/first/run"), "spacing")?;
                let dir = axis.map(|a| a.1).or_else(|| resolved_vec(p.pointer("/first/direction"), None));
                let dir = dir.map(|d| rotate(&self.frame, d)).and_then(Vec3::normalized).ok_or_else(|| format!("{name}: no direction"))?;
                FeatureKind::Pattern {
                    faces: Vec::new(),
                    faces_body: None,
                    body_name_template: None,
                    body_name_start: None,
                    features,
                    pattern: solidcraft_doc::PatternKind::Rectangular {
                        dir1: Dir(dir),
                        count1: Expr::from(count.to_string().as_str()),
                        spacing1: mm(spacing),
                        dir2: None,
                        count2: None,
                        spacing2: None,
                        reference1: None,
                        reference2: None,
                        skip: Vec::new(),
                        skip_members: Vec::new(),
                        alignment: Default::default(),
                        alignment2: Default::default(),
                        reversed: false,
                        reversed2: false,
                        distance1: Default::default(),
                        distance2: Default::default(),
                        extent1: None,
                        extent2: None,
                        copy_at_end1: false,
                        copy_at_end2: false,
                        spacing_list1: Vec::new(),
                        spacing_list2: Vec::new(),
                    },
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: Vec::new(),
                    occurrences: Vec::new(),
                    seeds: Vec::new(),
                    join: false,
                    // made now, so nothing saved before picks its faces: the copies' blends go together (#27889)
                    blend_copies_together: true,
                }
            }
            Some("circular") if p.get("radial").is_none_or(Value::is_null) => {
                let (at, along) = match axis {
                    Some((at, along)) => (Some(*at), Some(*along)),
                    None => (resolved_vec(p.get("axis"), Some("origin")), resolved_vec(p.get("axis"), Some("direction"))),
                };
                let spacing = p.pointer("/angular/spacing").ok_or_else(|| format!("{name}: no angle"))?;
                let sv = spacing.get("value").unwrap_or(&Value::Null);
                let count = self
                    .value(sv.get("count"))
                    .filter(|n| n.fract() == 0.0 && (1.0..=10_000.0).contains(n))
                    .ok_or_else(|| format!("{name}: no count"))?;
                // cadmpeg's span runs from the first copy to the last, as ours does for less than
                // a whole turn.
                let angle = match s(spacing, "kind") {
                    Some("span") => self.value(sv.get("span")),
                    Some("pitch") => match self.value(sv.get("pitch")) {
                        Some(step) => Some(
                            polar_angle(step, count)
                                .ok_or_else(|| format!("{name}: a polar pattern whose copies go round a whole turn or more is not rebuilt yet"))?,
                        ),
                        None => None,
                    },
                    _ => None,
                }
                .ok_or_else(|| format!("{name}: no angle"))?;
                let origin = apply(&self.frame, at.ok_or_else(|| format!("{name}: no axis"))?);
                let axis = along.map(|d| rotate(&self.frame, d)).and_then(Vec3::normalized).ok_or_else(|| format!("{name}: no axis"))?;
                FeatureKind::Pattern {
                    faces: Vec::new(),
                    faces_body: None,
                    body_name_template: None,
                    body_name_start: None,
                    features,
                    pattern: solidcraft_doc::PatternKind::Circular {
                        origin: solidcraft_doc::point_expr(origin),
                        axis: Dir(axis),
                        count: Expr::from((count as u64).to_string().as_str()),
                        angle: deg(angle),
                        alignment: Default::default(),
                        reversed: false,
                        axis_ref: None,
                        axis_feature: None,
                        skip: Vec::new(),
                        skip_members: Vec::new(),
                    },
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: Vec::new(),
                    occurrences: Vec::new(),
                    seeds: Vec::new(),
                    join: false,
                    // made now, so nothing saved before picks its faces: the copies' blends go together (#27889)
                    blend_copies_together: true,
                }
            }
            other => return Err(format!("{name}: a {} pattern is not rebuilt yet", other.unwrap_or("unknown").replace('_', " "))),
        };
        self.add(kind, name)
    }

    fn revolve(&mut self, d: &Value, name: &str, body: Option<&str>) -> Result<u64, String> {
        let (sketch, plane) = self.profile(d, name)?;
        let axis = d.get("axis");
        let origin = apply(&self.frame, resolved_vec(axis, Some("origin")).ok_or_else(|| format!("{name}: its axis could not be read"))?);
        let dir = resolved_vec(axis, Some("direction"))
            .map(|d| rotate(&self.frame, d))
            .and_then(Vec3::normalized)
            .ok_or_else(|| format!("{name}: its axis could not be read"))?;
        // An angle from the profile, or a whole turn through all.
        let angle = |l: Option<&Value>| -> Result<f64, String> { Ok(self.limit(l, name, "revolution")?.unwrap_or(std::f64::consts::TAU)) };
        let span = d.get("span").ok_or_else(|| format!("{name}: no extent"))?;
        let (first, second, symmetric) = match s(span, "kind") {
            Some("between") => match (angle(span.get("start"))?, angle(span.get("end"))?) {
                (0.0, b) => (b, None, false),
                (a, 0.0) => (-a, None, false),
                (a, b) => (b, Some(a), false),
            },
            Some("symmetric") => {
                let amount = self.value(span.get("amount")).ok_or_else(|| format!("{name}: no angle"))?;
                let total = if span.get("measure").and_then(Value::as_str) == Some("each") { 2.0 * amount } else { amount };
                (total, None, true)
            }
            _ => return Err(format!("{name}: no extent")),
        };
        // FreeCAD turns the profile right-handed about the axis; ours turns it along the sketch
        // normal for a positive angle, so the angles change sign when the two disagree.
        let centre = self.doc.sketch(sketch).map(|sk| plane.to_world(drawn_centre(sk))).map_err(|e| format!("{name}: {e}"))?;
        let radial = centre - origin - dir * (centre - origin).dot(dir);
        let sign = if dir.cross(radial).dot(plane.normal()) < 0.0 { -1.0 } else { 1.0 };
        let (first, second) = (first * sign, second.map(|a| a * sign));
        let (operation, targets, made) = self.operation(boolean(d), name, body)?;
        let profiles = self.even_odd(sketch);
        let kind = FeatureKind::Revolve {
            sketch: SketchId(sketch),
            profiles,
            axis: AxisRef::Line { origin: solidcraft_doc::point_expr(origin), dir: Dir(dir) },
            angle: deg(first),
            operation,
            targets,
            target_features: Vec::new(),
            angle2: second.map(deg),
            symmetric,
            convention: RevolveConvention::SketchNormal,
            join_profile_arcs: false,
            join_profile_curves: false,
            to: None,
            to_ref: None,
        };
        let id = self.add(kind, name)?;
        self.named(id, made);
        Ok(id)
    }

    /// A fillet or chamfer: one feature per set of edges. An edge is placed by the point its pick
    /// states, or the edge it resolves to (of the model, or of the stored shape it rounds); a pick
    /// that states neither refuses the rebuild.
    fn edge_treatment(&mut self, d: &Value, fillet: bool, name: &str, body: Option<&str>, edge_point: &EdgePoint<'_>) -> Result<u64, String> {
        let body = body.filter(|b| self.bodies.contains_key(*b)).ok_or_else(|| format!("{name}: no body to act on"))?;
        let groups = d.get("sets").and_then(Value::as_array).filter(|g| !g.is_empty()).ok_or_else(|| format!("{name}: no edges"))?;
        let mut last = None;
        for (i, g) in groups.iter().enumerate() {
            if fillet && s(g, "kind").is_some_and(|k| k != "edges") {
                return Err(format!("{name}: a fillet of faces is not rebuilt yet"));
            }
            let picks = g.pointer("/edges/picks/value").and_then(Value::as_array).ok_or_else(|| format!("{name}: no edges"))?;
            let mut edges = Vec::new();
            for pick in picks {
                let at = edge_point(pick).ok_or_else(|| format!("{name}: its edges could not be found in the shape it rounds"))?;
                edges.push(Position(at));
            }
            if edges.is_empty() {
                return Err(format!("{name}: no edges"));
            }
            let kind = if fillet {
                let r = g.pointer("/section/size").ok_or_else(|| format!("{name}: no radius"))?;
                if s(r, "kind") != Some("radius") {
                    return Err(format!("{name}: a variable radius fillet is not rebuilt yet"));
                }
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edge_radii: Vec::new(),
                    edges,
                    radius: mm(self.value(r.get("value")).ok_or_else(|| format!("{name}: no radius"))?),
                    body: Some(body.into()),
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    // As the commands pick an edge: round its whole tangent chain.
                    tangent_chain: true,
                    // As a new fillet: keep the edges past a face the round is bigger than.
                    overflow: solidcraft_doc::FilletOverflow::NEW,
                    saved_radii: Vec::new(),
                }
            } else {
                let spec = g.get("size").ok_or_else(|| format!("{name}: no size"))?;
                let sv = spec.get("value");
                let size = |v: Option<&Value>| self.value(v).map(mm).ok_or_else(|| format!("{name}: no size"));
                let (distance, distance2, angle) = match s(spec, "kind") {
                    Some("distance") => (size(sv)?, None, None),
                    Some("distances") => (size(sv.and_then(|v| v.get("first")))?, Some(size(sv.and_then(|v| v.get("second")))?), None),
                    Some("distance_angle") => (
                        size(sv.and_then(|v| v.get("distance")))?,
                        None,
                        Some(deg(self.value(sv.and_then(|v| v.get("angle"))).ok_or_else(|| format!("{name}: no angle"))?)),
                    ),
                    _ => return Err(format!("{name}: this chamfer is not rebuilt yet")),
                };
                FeatureKind::Chamfer {
                    edges,
                    distance,
                    distance2,
                    angle,
                    flip: flag(g.get("flip")).unwrap_or(false),
                    body: Some(body.into()),
                    tangent_chain: true,
                    measure: solidcraft_doc::ChamferMeasure::NEW,
                    corner: solidcraft_doc::ChamferCorner::Mitre,
                    // Cut past a face it is bigger than, as imported chamfers have been so far.
                    overflow: solidcraft_doc::FilletOverflow::RollPast,
                }
            };
            let label = if groups.len() > 1 { format!("{name} {}", i + 1) } else { name.to_string() };
            last = Some(self.add(kind, &label)?);
        }
        last.ok_or_else(|| format!("{name}: no edges"))
    }

    fn sketch(&mut self, arenas: &Arenas, sid: &str, name: &str) -> Result<u64, String> {
        let rec = arenas.sketches.get(sid).ok_or_else(|| format!("{name}: not a planar sketch"))?;
        let frame = rec.pointer("/plane/resolved").ok_or_else(|| format!("{name}: its placement could not be read"))?;
        let origin = apply(&self.frame, vec3(frame.get("origin")).ok_or_else(|| format!("{name}: no placement"))?);
        let normal = rotate(&self.frame, vec3(frame.get("z_axis")).ok_or_else(|| format!("{name}: no placement"))?);
        let u = rotate(&self.frame, vec3(frame.get("x_axis")).ok_or_else(|| format!("{name}: no placement"))?);
        let plane = Plane::new(origin, u, normal.cross(u)).ok_or_else(|| format!("{name}: a degenerate placement"))?;
        let plane_ref = if near_plane(&plane, &Plane::XY) { PlaneRef::Origin { name: "XY".into() } } else { PlaneRef::Custom { plane } };

        let (sketch, kept, total) = build_sketch(arenas, &self.values, sid, &mut self.doc).map_err(|e| format!("{name}: {e}"))?;
        if kept < total {
            self.warnings.push(format!("{name}: {kept} of its {total} constraints came over"));
        }
        let id = self.add(FeatureKind::Sketch { plane: plane_ref, sketch }, name)?;
        self.sketches.insert(sid.to_string(), (id, plane));
        Ok(id)
    }
}

/// The middle of a sketch's drawn (not construction) curves' points.
fn drawn_centre(sk: &Sketch) -> Vec2 {
    let mut sum = Vec2::new(0.0, 0.0);
    let mut n = 0.0;
    for c in sk.curves.iter().filter(|c| !c.construction) {
        for p in c.kind.point_ids() {
            if let Some(p) = sk.points.get(p) {
                sum += p.pos;
                n += 1.0;
            }
        }
    }
    if n > 0.0 { sum * (1.0 / n) } else { sum }
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < 1e-9
}

fn near_plane(a: &Plane, b: &Plane) -> bool {
    near(a.origin, b.origin) && near(a.x, b.x) && near(a.y, b.y)
}

/// Our polar pattern's angle for `count` copies a `pitch` apart (radians): our angle short of a
/// whole turn runs from the first copy to the last, and a whole turn (to within 1e-9 rad, as the
/// evaluator takes it) spreads the copies evenly round it. So a pitch spreading the copies evenly
/// round a whole turn is a whole turn, one whose copies stay clearly short of a turn is its first
/// to last angle, and one whose first to last angle reaches a turn, or comes within the margin of
/// one that the written angle's rounding and the evaluator's test could cross, has no angle of
/// ours (`None`).
pub(super) fn polar_angle(pitch: f64, count: f64) -> Option<f64> {
    let turn = std::f64::consts::TAU;
    // Wider than the evaluator's 1e-9 rad and the written angle's 1e-9° rounding together.
    const MARGIN: f64 = 1e-6;
    if (pitch.abs() * count - turn).abs() < 1e-9 {
        return Some(turn.copysign(pitch));
    }
    (pitch.abs() * (count - 1.0) < turn - MARGIN).then_some(pitch * (count - 1.0))
}

/// One locus key: an entity and the part of it.
type Locus = (String, Role);

/// The key of the sketch's origin, which constraints name as its frame's origin.
const ORIGIN: &str = "#origin";

/// Union-find over locus keys.
struct Merge {
    parent: Vec<usize>,
}

impl Merge {
    fn find(&mut self, mut i: usize) -> usize {
        while let Some(&p) = self.parent.get(i) {
            if p == i {
                break;
            }
            let gp = self.parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.parent.get_mut(i) {
                *slot = gp;
            }
            i = p;
        }
        i
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b
            && let Some(slot) = self.parent.get_mut(a.max(b))
        {
            *slot = a.min(b);
        }
    }
}

/// Each parameter's number (a quantity's or an integer's), by parameter id.
fn parameter_values(arenas: &Arenas) -> HashMap<String, f64> {
    arenas
        .parameters
        .iter()
        .filter_map(|(id, p)| {
            let v = p.get("value")?;
            let x = match s(v, "kind")? {
                "number" | "integer" => v.get("value")?.as_f64()?,
                _ => return None,
            };
            x.is_finite().then(|| (id.clone(), x))
        })
        .collect()
}

/// A sketch entity's own geometry: its kind (`line`, `arc`, ...) and its members; `None` for
/// geometry projected from outside the sketch or derived from other entities.
fn geometry(e: &Value) -> Option<(&str, Value)> {
    let d = e.get("definition")?;
    if s(d, "kind") != Some("free") {
        return None;
    }
    let g = d.get("value")?;
    Some((s(g, "kind")?, g.get("value").cloned().unwrap_or(Value::Null)))
}

/// A sketch constraint's relation: its kind and its members.
fn relation(c: &Value) -> (Option<&str>, &Value) {
    static NULL: Value = Value::Null;
    let r = c.get("relation").unwrap_or(&NULL);
    (s(r, "kind"), r.get("value").unwrap_or(&NULL))
}

/// A position `{u, v}` in a sketch.
fn uv_of(v: Option<&Value>) -> Option<Vec2> {
    uv(v)
}

/// Joins the curve ends closer than [`SAME_POINT`]. A grid of twice that cell size only picks the
/// pairs to test (`dist` decides); a non-finite or huge coordinate tests every pair. A component's
/// root is its lowest key whatever the order of the unions, so the pairs may come in any order.
fn merge_ends(keys: &[(Locus, Vec2)], merge: &mut Merge) {
    let ends: Vec<(usize, Vec2)> =
        keys.iter().enumerate().filter(|(_, ((_, r), _))| matches!(r, Role::Start | Role::End)).map(|(i, (_, p))| (i, *p)).collect();
    let gridded = ends.iter().all(|(_, p)| p.x.abs() < 1e9 && p.y.abs() < 1e9);
    let cell = |p: Vec2| ((p.x / (2.0 * SAME_POINT)).floor() as i64, (p.y / (2.0 * SAME_POINT)).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut near: Vec<usize> = Vec::new();
    for (n, &(j, b)) in ends.iter().enumerate() {
        near.clear();
        if gridded {
            let (cx, cy) = cell(b);
            for c in (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))) {
                near.extend(grid.get(&c).into_iter().flatten());
            }
            grid.entry((cx, cy)).or_default().push(n);
        } else {
            near.extend(0..n);
        }
        for &m in &near {
            #[cfg(test)]
            PAIRS_TESTED.with(|c| c.set(c.get() + 1));
            if let Some(&(i, a)) = ends.get(m)
                && a.dist(b) < SAME_POINT
            {
                merge.union(i, j);
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Pairs of curve ends tested by [`merge_ends`] on this thread.
    static PAIRS_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "design_merge_ends_tests.rs"]
mod merge_ends_tests;

/// A FreeCAD sketch as ours: its geometry, with the constraints that keep it. Returns the sketch
/// and how many of its constraints were kept out of how many.
fn build_sketch(arenas: &Arenas, values: &HashMap<String, f64>, sid: &str, doc: &mut Document) -> Result<(Sketch, usize, usize), String> {
    let entities: Vec<&Value> = arenas.entities.iter().filter(|e| s(e, "sketch") == Some(sid)).collect();
    let constraints: Vec<&Value> =
        arenas.constraints.iter().filter(|c| s(c, "sketch") == Some(sid) && flag(c.get("active")) != Some(false)).collect();
    if entities.len() > MAX_SKETCH_ITEMS || constraints.len() > MAX_SKETCH_ITEMS {
        return Err("a sketch too large to rebuild".into());
    }

    // Every locus with its position; the sketch's origin first. A curve's ends and centre are
    // its own loci; a point entity that is one of them (its role) is that locus.
    let mut keys: Vec<(Locus, Vec2)> = vec![((ORIGIN.to_string(), Role::Point), Vec2::new(0.0, 0.0))];
    let mut curves: Vec<(&str, &Value, bool)> = Vec::new();
    let mut owned: Vec<(&Value, Value)> = Vec::new();
    for e in &entities {
        let id = s(e, "id").unwrap_or_default();
        let construction = e.get("construction").and_then(Value::as_bool).unwrap_or(false);
        // Geometry projected from outside the sketch, or derived from other entities: kept out
        // of the profile here.
        let Some((kind, g)) = geometry(e) else { continue };
        match kind {
            "point" => owned.push((e, g)),
            "line" => {
                keys.push(((id.to_string(), Role::Start), uv_of(g.get("start")).ok_or("a line without ends")?));
                keys.push(((id.to_string(), Role::End), uv_of(g.get("end")).ok_or("a line without ends")?));
                curves.push((id, e, construction));
            }
            "circle" => {
                keys.push(((id.to_string(), Role::Center), uv_of(g.get("center")).ok_or("a circle without a centre")?));
                curves.push((id, e, construction));
            }
            "arc" => {
                let c = uv_of(g.get("center")).ok_or("an arc without a centre")?;
                let r = f(&g, "radius").ok_or("an arc without a radius")?;
                let (a0, a1) = (f(&g, "start").ok_or("an arc without angles")?, f(&g, "end").ok_or("an arc without angles")?);
                keys.push(((id.to_string(), Role::Center), c));
                keys.push(((id.to_string(), Role::Start), c + Vec2::new(a0.det_cos(), a0.det_sin()) * r));
                keys.push(((id.to_string(), Role::End), c + Vec2::new(a1.det_cos(), a1.det_sin()) * r));
                curves.push((id, e, construction));
            }
            other => return Err(format!("a sketch {} is not rebuilt yet", other.replace('_', " "))),
        }
    }
    // Point entities: one that is a curve's end or centre is that locus; any other a point.
    let mut alias: HashMap<String, Locus> = HashMap::new();
    for (e, g) in owned {
        let id = s(e, "id").unwrap_or_default().to_string();
        let role = e.get("roles").and_then(Value::as_array).and_then(|r| r.first());
        let of = role.and_then(|r| s(r, "of"));
        let kind = role.and_then(|r| r.pointer("/role/kind")).and_then(Value::as_str);
        let locus = match (of, kind) {
            (Some(of), Some("start")) => (of.to_string(), Role::Start),
            (Some(of), Some("end")) => (of.to_string(), Role::End),
            (Some(of), Some("center")) => (of.to_string(), Role::Center),
            // A helper of another role (a spline's pole, an ellipse's focus): no locus of ours.
            (Some(_), _) => continue,
            (None, _) => (id.clone(), Role::Point),
        };
        if !keys.iter().any(|(k, _)| *k == locus) {
            keys.push((locus.clone(), uv(Some(&g)).ok_or("a point without a position")?));
        }
        alias.insert(id, locus);
    }
    let index: HashMap<Locus, usize> = keys.iter().enumerate().map(|(i, (k, _))| (k.clone(), i)).collect();
    // The locus an operand names: a point entity, or the sketch's origin.
    let locus_of = |op: Option<&Value>| -> Option<Locus> {
        let op = op?;
        match s(op, "kind")? {
            "entity" => {
                let id = s(op, "value")?;
                Some(alias.get(id).cloned().unwrap_or_else(|| (id.to_string(), Role::Point)))
            }
            "frame" if s(op, "value") == Some("origin") => Some((ORIGIN.to_string(), Role::Point)),
            _ => None,
        }
    };
    let mut merge = Merge { parent: (0..keys.len()).collect() };
    // Curve ends at one place are one point (FreeCAD joins tangent ends without a coincidence).
    merge_ends(&keys, &mut merge);
    // Coincidences FreeCAD states: two points, or two curves' ends a tangency joins.
    let point_pair = |v: &Value| -> Option<(usize, usize)> { Some((*index.get(&locus_of(v.get("a"))?)?, *index.get(&locus_of(v.get("b"))?)?)) };
    for c in &constraints {
        let (kind, v) = relation(c);
        let pairs: Vec<(usize, usize)> = match kind {
            Some("coincident") => point_pair(v).into_iter().collect(),
            Some("tangent") if v.pointer("/contact/kind").and_then(Value::as_str) == Some("ends") => {
                let ends = v.pointer("/contact/value").and_then(Value::as_array);
                let at = |k: usize| -> Option<usize> {
                    let id = ends?.get(k)?.as_str()?;
                    index.get(&alias.get(id).cloned().unwrap_or_else(|| (id.to_string(), Role::Point))).copied()
                };
                at(0).zip(at(1)).into_iter().collect()
            }
            _ => continue,
        };
        for (a, b) in pairs {
            if let (Some((_, pa)), Some((_, pb))) = (keys.get(a), keys.get(b))
                && pa.dist(*pb) < KEPT
            {
                merge.union(a, b);
            }
        }
    }

    // Points: one per merged group; the group holding the origin is the sketch origin.
    let mut sk = Sketch::new();
    let mut point_of: HashMap<usize, usize> = HashMap::new();
    point_of.insert(merge.find(0), 0);
    let mut point = |i: usize, sk: &mut Sketch| -> Result<usize, String> {
        let root = merge.find(i);
        if let Some(p) = point_of.get(&root) {
            return Ok(*p);
        }
        let at = keys.get(root).map(|(_, p)| *p).ok_or("a point out of range")?;
        let p = sk.add_point(at, None).map_err(|e| e.to_string())?;
        point_of.insert(root, p);
        Ok(p)
    };
    let mut pt: HashMap<Locus, usize> = HashMap::new();
    for (i, (k, _)) in keys.iter().enumerate() {
        pt.insert(k.clone(), point(i, &mut sk)?);
    }
    let get = |k: &Locus| pt.get(k).copied().ok_or("a point out of range");
    let mut curve_of: HashMap<String, usize> = HashMap::new();
    for (id, e, construction) in curves {
        let key = |r: Role| (id.to_string(), r);
        let g = geometry(e).map(|(_, g)| g).unwrap_or(Value::Null);
        let kind = match geometry(e).map(|(k, _)| k) {
            Some("line") => CurveKind::Line { a: get(&key(Role::Start))?, b: get(&key(Role::End))? },
            Some("circle") => CurveKind::Circle { c: get(&key(Role::Center))?, r: f(&g, "radius").ok_or("a circle without a radius")? },
            _ => CurveKind::Arc { c: get(&key(Role::Center))?, a: get(&key(Role::Start))?, b: get(&key(Role::End))? },
        };
        let c = sk.add_curve(kind, None).map_err(|e| e.to_string())?;
        if let Some(curve) = sk.curves.get_mut(c) {
            curve.construction = construction;
        }
        curve_of.insert(id.to_string(), c);
    }

    // Constraints, each kept only when the sketch still solves to FreeCAD's geometry with it.
    // Two points made one are kept already; an equality of several members is one constraint a
    // pair.
    let solved = sk.clone();
    let mut held = solidcraft_doc::sketch::solve(&mut sk.clone());
    let ctx = Ctx { pt: &pt, alias: &alias, curve_of: &curve_of, sk: &solved };
    let mut relations: Vec<(&str, Value)> = Vec::new();
    for c in &constraints {
        let (Some(kind), v) = relation(c) else { continue };
        if kind == "coincident" && ctx.point(v.get("a")).is_some() && ctx.point(v.get("b")).is_some() {
            continue;
        }
        // A reference (driven) dimension says nothing the sketch must keep.
        let driven = v
            .pointer("/value/value")
            .and_then(Value::as_str)
            .filter(|_| v.pointer("/value/kind").and_then(Value::as_str) == Some("parameter"))
            .and_then(|p| arenas.parameters.get(p))
            .is_some_and(|p| p.pointer("/definition/kind").and_then(Value::as_str) == Some("driven"));
        if driven {
            continue;
        }
        match (kind, v.get("members").and_then(Value::as_array).and_then(|m| m.split_first())) {
            ("equal", Some((head, rest))) => {
                for m in rest {
                    relations.push(("equal", serde_json::json!({ "a": head, "b": m })));
                }
            }
            _ => relations.push((kind, v.clone())),
        }
    }
    let total = relations.len();
    let mut kept = 0;
    for (kind, v) in &relations {
        let value = |k: &str| -> Option<f64> {
            let d = v.get(k)?;
            match s(d, "kind")? {
                "literal" => d.get("value")?.as_f64(),
                "parameter" => values.get(s(d, "value")?).copied(),
                _ => None,
            }
        };
        for candidate in ctx.candidates(kind, v, value("value")) {
            if let Some(rep) = try_add(&mut sk, doc, candidate, &held, &solved)? {
                held = rep;
                kept += 1;
                break;
            }
        }
    }
    Ok((sk, kept, total))
}

/// Add `k` when the sketch still solves, loses a degree of freedom (or gets one held firmly that
/// `held`, the solve before, holds only by a touch), and keeps every point where FreeCAD put it.
pub(super) fn try_add(
    sk: &mut Sketch,
    doc: &mut Document,
    k: ConstraintKind,
    held: &SolveReport,
    geometry: &Sketch,
) -> Result<Option<SolveReport>, String> {
    let param = match k.value() {
        Some(v) => {
            let (e, unit) = if k.is_angle() { (format!("{} deg", round(v.to_degrees())), "deg") } else { (format!("{} mm", round(v)), "mm") };
            Some(doc.new_model_param(&e, unit).map_err(|e| e.to_string())?)
        }
        None => None,
    };
    let undo = |doc: &mut Document, param: &Option<String>| {
        if let Some(p) = param {
            let _ = doc.remove_param(p);
        }
    };
    let mut trial = sk.clone();
    if trial.add_constraint(k, param.clone()).is_err() {
        undo(doc, &param);
        return Ok(None);
    }
    let rep = solidcraft_doc::sketch::solve(&mut trial);
    let moved = trial.points.iter().zip(&geometry.points).any(|(a, b)| a.pos.dist(b.pos) > KEPT);
    if rep.ok() && (rep.dof < held.dof || rep.unheld() < held.unheld()) && !moved {
        *sk = trial;
        return Ok(Some(rep));
    }
    undo(doc, &param);
    Ok(None)
}

struct Ctx<'a> {
    pt: &'a HashMap<Locus, usize>,
    alias: &'a HashMap<String, Locus>,
    curve_of: &'a HashMap<String, usize>,
    sk: &'a Sketch,
}

impl Ctx<'_> {
    /// The point an operand names: a point entity (a curve's end or centre, or a point of its
    /// own), or the sketch's origin.
    fn point(&self, op: Option<&Value>) -> Option<usize> {
        let op = op?;
        match s(op, "kind")? {
            "entity" => {
                let id = s(op, "value")?;
                let l = self.alias.get(id).cloned().unwrap_or_else(|| (id.to_string(), Role::Point));
                self.pt.get(&l).copied()
            }
            "frame" if s(op, "value") == Some("origin") => Some(0),
            _ => None,
        }
    }
    /// The point a point entity's id names.
    fn point_id(&self, id: Option<&Value>) -> Option<usize> {
        let id = id?.as_str()?;
        let l = self.alias.get(id).cloned().unwrap_or_else(|| (id.to_string(), Role::Point));
        self.pt.get(&l).copied()
    }
    /// The curve an operand names.
    fn curve(&self, op: Option<&Value>) -> Option<usize> {
        let op = op?;
        (s(op, "kind")? == "entity").then(|| self.curve_of.get(s(op, "value")?).copied()).flatten()
    }
    /// The curve an entity id names.
    fn curve_id(&self, id: Option<&Value>) -> Option<usize> {
        self.curve_of.get(id?.as_str()?).copied()
    }
    /// The sketch axis an operand names: `h` for its x axis, `v` for its y axis.
    fn axis(op: Option<&Value>) -> Option<&'static str> {
        let op = op?;
        match (s(op, "kind")?, s(op, "value")?) {
            ("frame", "x_axis") => Some("h"),
            ("frame", "y_axis") => Some("v"),
            _ => None,
        }
    }
    fn is_line(&self, c: usize) -> bool {
        self.sk.curves.get(c).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. }))
    }
    fn line_points(&self, c: usize) -> Option<(usize, usize)> {
        match self.sk.curves.get(c)?.kind {
            CurveKind::Line { a, b } => Some((a, b)),
            _ => None,
        }
    }

    /// Our constraints that may say what relation `kind` (its members `v`, its value `value`)
    /// says, most likely first.
    fn candidates(&self, kind: &str, v: &Value, value: Option<f64>) -> Vec<ConstraintKind> {
        use ConstraintKind::*;
        let first = |k: &str| v.get(k);
        let two = |a: Option<usize>, b: Option<usize>| a.zip(b);
        let mut out = Vec::new();
        match kind {
            "horizontal" | "vertical" => {
                let horizontal = kind == "horizontal";
                match first("b").filter(|b| !b.is_null()) {
                    Some(b) => {
                        if let Some((p, q)) = two(self.point(first("a")), self.point(Some(b))) {
                            out.push(if horizontal { HorizontalPoints { p, q } } else { VerticalPoints { p, q } });
                        }
                    }
                    None => out.extend(self.curve(first("a")).map(|l| if horizontal { Horizontal { l } } else { Vertical { l } })),
                }
            }
            "parallel" => out.extend(two(self.curve(first("a")), self.curve(first("b"))).map(|(a, b)| Parallel { a, b })),
            "perpendicular" => out.extend(two(self.curve(first("a")), self.curve(first("b"))).map(|(a, b)| Perpendicular { a, b })),
            "tangent" => out.extend(two(self.curve(first("a")), self.curve(first("b"))).map(|(a, b)| Tangent { a, b })),
            "equal" => out.extend(two(self.curve(first("a")), self.curve(first("b"))).map(|(a, b)| Equal { a, b })),
            "collinear" => out.extend(two(self.curve(first("a")), self.curve(first("b"))).map(|(a, b)| Collinear { a, b })),
            "concentric" => out.extend(two(self.curve(first("a")), self.curve(first("b"))).map(|(a, b)| Concentric { a, b })),
            "midpoint" => out.extend(two(self.point_id(first("point")), self.curve(first("of"))).map(|(p, l)| Midpoint { p, l })),
            "symmetric" => {
                if let (Some(p), Some(q)) = (self.point(first("a")), self.point(first("b"))) {
                    match (self.curve(first("about")), Self::axis(first("about"))) {
                        (Some(l), _) if self.is_line(l) => out.push(Symmetric { p, q, l }),
                        (_, Some("h")) => out.push(VerticalPoints { p, q }),
                        (_, Some("v")) => out.push(HorizontalPoints { p, q }),
                        _ => {}
                    }
                }
            }
            // A point put on a curve, or on one of the sketch's axes (level with its origin).
            "coincident" => {
                let (a, b) = (first("a"), first("b"));
                let (p, other) = if self.point(a).is_some() { (self.point(a), b) } else { (self.point(b), a) };
                if let Some(p) = p {
                    match (Self::axis(other), self.curve(other)) {
                        (Some("h"), _) => out.push(HorizontalPoints { p, q: 0 }),
                        (Some("v"), _) => out.push(VerticalPoints { p, q: 0 }),
                        (_, Some(c)) => out.push(PointOnCurve { p, c }),
                        _ => {}
                    }
                }
            }
            "fixed" => {
                if let Some(l) = self.curve(first("of")) {
                    if let Some((a, b)) = self.line_points(l) {
                        out.push(Fix { p: a });
                        out.push(Fix { p: b });
                    }
                } else if let Some(p) = self.point(first("of")) {
                    out.push(Fix { p });
                }
            }
            "radial" => {
                let c = self.curve_id(first("of"));
                match first("measure").and_then(Value::as_str) {
                    Some("radius") => out.extend(c.zip(value).map(|(c, value)| Radius { c, value: value.abs() })),
                    Some("diameter") => out.extend(c.zip(value).map(|(c, value)| Diameter { c, value: value.abs() })),
                    _ => {}
                }
            }
            "distance" => {
                if first("doubled").and_then(Value::as_bool) == Some(true) {
                    return out;
                }
                let v = value.map(f64::abs);
                let (a, b) = (first("a"), first("b"));
                match first("along").and_then(|a| s(a, "kind")) {
                    Some("horizontal") => out.extend(two(self.point(a), self.point(b)).zip(v).map(|((p, q), value)| DistanceX { p, q, value })),
                    Some("vertical") => out.extend(two(self.point(a), self.point(b)).zip(v).map(|((p, q), value)| DistanceY { p, q, value })),
                    None | Some("aligned") => match (self.curve(a), self.curve(b)) {
                        (Some(l), None) if self.is_line(l) => out.extend(self.point(b).zip(v).map(|(p, value)| PointLineDistance { p, l, value })),
                        (None, Some(l)) if self.is_line(l) => out.extend(self.point(a).zip(v).map(|(p, value)| PointLineDistance { p, l, value })),
                        _ => out.extend(two(self.point(a), self.point(b)).zip(v).map(|((p, q), value)| Distance { p, q, value })),
                    },
                    _ => {}
                }
            }
            "length" => {
                if let (Some([l]), Some(value)) = (first("of").and_then(Value::as_array).map(Vec::as_slice), value)
                    && let Some(l) = self.curve_id(Some(l))
                    && self.is_line(l)
                {
                    out.push(Length { l, value: value.abs() });
                }
            }
            "angle" => {
                let between = first("between");
                let pair = between.filter(|b| s(b, "kind") == Some("between")).and_then(|b| b.get("value")).and_then(Value::as_array);
                let (Some([a, b]), Some(v)) = (pair.map(Vec::as_slice), value) else { return out };
                match (Self::axis(Some(a)), Self::axis(Some(b)), self.curve(Some(a)), self.curve(Some(b))) {
                    // To one of the sketch's axes: the line's own angle.
                    (Some(axis), None, None, Some(l)) | (None, Some(axis), Some(l), None) if self.is_line(l) => {
                        let base = if axis == "v" { v + std::f64::consts::FRAC_PI_2 } else { v };
                        for a in [base, -base, std::f64::consts::PI - base, base - std::f64::consts::PI] {
                            out.push(LineAngle { l, value: a });
                        }
                    }
                    (None, None, Some(a), Some(b)) if self.is_line(a) && self.is_line(b) => {
                        for (value, flip) in [(v, false), (v, true), (-v, false), (-v, true)] {
                            out.push(Angle { a, b, value: value.abs(), flip });
                            if value < 0.0 {
                                out.push(Angle { a: b, b: a, value: value.abs(), flip });
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        out
    }
}

/// Points inside a solid's faces it is compared at, about; at least one a face.
const COMPARED_POINTS: usize = 1000;
/// Points along its edges it is compared at besides, at most: a plate with hundreds of holes has
/// a hundred thousand.
const COMPARED_EDGE_POINTS: usize = 250;
/// How much more than the least a measured distance may be (mm).
const DISTANCE_SLACK: f64 = 1e-6;

/// Bodies match when each rebuilt body has the volume, extent and centroid of one of the file's
/// solids and its faces lie where that solid's do ([`farthest_apart`]).
/// Returns what could not be compared, or why they do not match.
pub(super) fn check_against(rebuilt: &[solidcraft_doc::kernel::Body], file: &[solidcraft_doc::kernel::Body]) -> Result<Vec<String>, String> {
    if rebuilt.len() != file.len() {
        return Err(format!("it rebuilds {} solids where the file has {}", rebuilt.len(), file.len()));
    }
    let key = |b: &solidcraft_doc::kernel::Body| -> Result<(f64, Vec3, Vec3, Vec3), String> {
        let m = solidcraft_doc::kernel::measure(b).map_err(|e| e.to_string())?;
        Ok((m.volume, m.bbox.min, m.bbox.max, m.centroid))
    };
    let mut theirs: Vec<_> = file.iter().map(|b| key(b).ok().map(|k| (k, b))).collect();
    let mut warnings = Vec::new();
    for b in rebuilt {
        let (v, lo, hi, c) = key(b)?;
        let near = 1e-4 * (hi - lo).len().max(1.0);
        let close = |a: Vec3, b: Vec3| (a - b).len() < near;
        let mut elsewhere = None;
        let mut found = None;
        for (i, t) in theirs.iter().enumerate() {
            let Some(((tv, tlo, thi, tc), their)) = t else { continue };
            if !((v - tv).abs() <= 1e-4 * tv.abs().max(1.0) && close(lo, *tlo) && close(hi, *thi) && close(c, *tc)) {
                continue;
            }
            let apart = farthest_apart(b, their, (hi - lo).len())?;
            match apart.farthest {
                Some((d, at)) if d > near => elsewhere = elsewhere.or(Some((d, at))),
                _ => {
                    found = Some((i, apart.unmeasured));
                    break;
                }
            }
        }
        match (found, elsewhere) {
            (Some((i, unmeasured)), _) => {
                if let Some(slot) = theirs.get_mut(i) {
                    *slot = None;
                }
                if unmeasured > 0 {
                    warnings.push(format!("the place of {unmeasured} faces of the rebuilt solids could not be compared with the file's"));
                }
            }
            (None, Some((d, at))) => {
                return Err(format!(
                    "a rebuilt solid has the volume of the file's (volume {v:.3} mm³), but its faces lie elsewhere: up to {d:.3} mm apart, at ({:.3}, {:.3}, {:.3})",
                    at.x, at.y, at.z
                ));
            }
            (None, None) => return Err(format!("a rebuilt solid (volume {v:.3} mm³) matches none of the file's")),
        }
    }
    Ok(warnings)
}

/// How far two solids' faces lie apart ([`farthest_apart`]).
struct Apart {
    /// The largest distance found (mm), and the point it is at.
    farthest: Option<(f64, Vec3)>,
    /// Faces with no point that could be measured.
    unmeasured: usize,
}

/// The largest distance from a point of one solid's faces to the other's faces, both ways, so
/// that a face only one of them has counts whichever it is. The points are the faces' own, on
/// their surfaces inside their trims and along their edges, at least one a face; the distances
/// are to the trimmed faces. So neither how the faces are numbered or split nor where a
/// cylinder's seam lies matters.
fn farthest_apart(a: &solidcraft_doc::kernel::Body, b: &solidcraft_doc::kernel::Body, size: f64) -> Result<Apart, String> {
    use solidcraft_doc::kernel::KernelError;
    let mut apart = Apart { farthest: None, unmeasured: 0 };
    for (from, to) in [(a, b), (b, a)] {
        let faces = from.face_count();
        let mut measured = vec![false; faces];
        let read = from.area_samples(size.max(1.0) / 50.0, COMPARED_POINTS, solidcraft_kernel::api::AreaPart::ALL).and_then(|made| {
            // (a point along an edge stands for no area)
            let (inside, edges): (Vec<_>, Vec<_>) = made.points.into_iter().partition(|p| p.area > 0.0);
            let every = edges.len().div_ceil(COMPARED_EDGE_POINTS).max(1);
            let (faces, points): (Vec<usize>, Vec<Vec3>) =
                inside.iter().chain(edges.iter().step_by(every)).map(|p| (p.face, Vec3::new(p.point[0], p.point[1], p.point[2]))).unzip();
            let distances = to.surface_distances(&points, DISTANCE_SLACK)?;
            for ((p, face), d) in points.iter().zip(faces).zip(distances) {
                let Some((d, _)) = d else { continue };
                if let Some(m) = measured.get_mut(face) {
                    *m = true;
                }
                if apart.farthest.is_none_or(|(most, _)| d > most) {
                    apart.farthest = Some((d, *p));
                }
            }
            Ok(())
        });
        match read {
            Err(e @ KernelError::Stopped(_)) => return Err(e.to_string()),
            Err(e) => log::warn!("the place of a rebuilt solid's faces: {e}"),
            Ok(()) => {}
        }
        apart.unmeasured += measured.iter().filter(|m| !**m).count();
    }
    Ok(apart)
}

/// Bodies the document builds, by name, in its order.
pub(super) fn evaluate(doc: &Document) -> Result<Vec<solidcraft_doc::kernel::Body>, String> {
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(doc);
    if let Some(r) = model.results.iter().find(|r| r.error.is_some()) {
        return Err(format!("{}: {}", r.name, r.error.clone().unwrap_or_default()));
    }
    Ok(model.state().bodies.iter().map(|b| b.body.clone()).collect())
}
