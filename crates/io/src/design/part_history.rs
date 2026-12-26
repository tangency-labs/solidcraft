//! Compile named sketches, stock and machining operations into ordinary document
//! features. Fail the entire replay for an unsupported geometric statement.
mod cavity;
mod features;
mod finish;
mod flange;
mod frames;
mod paths;
mod pattern;
mod shapes;
#[cfg(all(test, feature = "solidcore"))]
mod tests;

use super::{part_model, part_source::PartSource, part_step};
use cad_geom::prelude::*;
use cad_values::{Vec2, Vec3};
pub(super) use finish::material;
use frames::Plane;
use solidcraft_doc::{Document, FeatureKind, Operation, PlaneRef, PointExpr, ProfileSel, SketchId};
use solidscript_lab::{
    Argument, DefinitionKind, Dialect, ExprId, ExprKind, Item, Kind, SourceFile, generator::Evaluator, parse_file, split_quantity,
};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;
type Frames = BTreeMap<String, Vec<([f64; 3], [f64; 3], [f64; 3])>>;

fn arg(args: &[Argument], key: &str) -> Option<ExprId> {
    args.iter().find(|a| a.label.as_deref() == Some(key)).map(|a| a.value)
}
fn need(args: &[Argument], key: &str) -> Result<ExprId> {
    arg(args, key).ok_or_else(|| format!("missing {key}:"))
}
fn validate(args: &[Argument], n: usize, allowed: &[&str]) -> Result<()> {
    if args.iter().take_while(|a| a.label.is_none()).count() != n {
        return Err(format!("expected {n} positional arguments"));
    }
    for a in args.iter().skip(n) {
        let key = a.label.as_deref().ok_or("expected named argument")?;
        if !allowed.contains(&key) {
            return Err(format!("unsupported option {key}:"));
        }
    }
    Ok(())
}
fn root(item: &Item) -> Result<ExprId> {
    item.values.first().copied().ok_or_else(|| "expected expression".into())
}
fn point(p: Vec3) -> PointExpr {
    [p.x, p.y, p.z].map(|x| format!("{x} mm").into())
}
fn vec3(v: &[f64]) -> Result<Vec3> {
    let [x, y, z] = v else { return Err("expected a 3D vector".into()) };
    Ok(Vec3::new(*x, *y, *z))
}
#[derive(Clone)]
struct Drawing {
    id: SketchId,
    profiles: ProfileSel,
    plane: Plane,
    bounds: (Vec2, Vec2),
    rectangular: bool,
    polygon: Vec<Vec2>,
}

struct Context<'a> {
    src: &'a str,
    file: &'a SourceFile,
    eval: Evaluator<'a>,
    source: &'a PartSource,
    sketches: BTreeMap<&'a str, Drawing>,
    faces: BTreeMap<String, Plane>,
    axes: BTreeMap<String, Vec<Plane>>,
    named: BTreeMap<String, Vec<Plane>>,
    stock: Option<&'a str>,
    groups: BTreeMap<String, Vec<u64>>,
}
impl<'a> Context<'a> {
    fn text(&self, id: ExprId) -> &'a str {
        self.file.expressions.get(id).and_then(|e| self.src.get(e.span.clone())).unwrap_or_default()
    }
    fn kind(&self, id: ExprId) -> Result<&'a ExprKind> {
        self.file.expressions.get(id).map(|e| &e.kind).ok_or_else(|| "unknown expression".into())
    }
    fn call(&self, id: ExprId) -> Result<(&'a str, &'a [Argument])> {
        let ExprKind::Call { callee, args } = self.kind(id)? else { return Err(format!("expected call, got {}", self.text(id))) };
        Ok((self.text(*callee), args))
    }
    fn flag(&self, args: &[Argument], key: &str) -> Result<bool> {
        match arg(args, key).map(|i| self.text(i)) {
            None | Some("false") => Ok(false),
            Some("true") => Ok(true),
            _ => Err(format!("expected boolean for {key}")),
        }
    }
    fn count(&mut self, id: ExprId) -> Result<usize> {
        let n = self.eval.scalar(id)?;
        if n.fract() != 0. || !(1.0..=1024.).contains(&n) {
            return Err("expected count between 1 and 1024".into());
        }
        Ok(n as usize)
    }
    fn import_values(&mut self, item: &Item) -> Result<()> {
        let ("part", args) = self.call(root(item)?)? else { return Err("expected part()".into()) };
        validate(args, 1, &[])?;
        let path = serde_json::from_str::<String>(self.text(args[0].value)).map_err(|e| e.to_string())?;
        let src = self.source.modules.get(&path).ok_or_else(|| format!("missing {path}"))?;
        let file = parse_file(src).map_err(|e| e.to_string())?;
        let [part] = file.definitions.as_slice() else { return Err("expected one referenced part".into()) };
        if part.kind != DefinitionKind::Part {
            return Err("expected a part link".into());
        }
        let mut env = Evaluator::new(src, &file);
        for binding in &part.items {
            env.bind(binding);
            if matches!(binding.kind, Kind::Param | Kind::Let) {
                let name = format!("{}.{}", item.name, binding.name);
                if let Err(e) = self.eval.import(&name, &mut env, root(binding)?)
                    && binding.kind == Kind::Param
                {
                    return Err(format!("{name}: {e}"));
                }
            }
        }
        Ok(())
    }
    fn draw(&mut self, doc: &mut Document, item: &'a Item) -> Result<()> {
        let mut plane = self.plane(doc, root(item)?)?;
        if let Some(&at) = item.values.get(1) {
            plane.o = plane.position(&self.eval.point(at)?)?;
        }
        let last = item.children.iter().rfind(|entry| entry.kind == Kind::Entity).ok_or("empty sketch")?;
        let shape = root(last)?;
        let (sketch, profiles) = shapes::profile(self, shape)?;
        let bounds = sketch.bounds().ok_or("empty sketch geometry")?;
        let rectangular = item.children.len() == 1 && self.call(shape).is_ok_and(|(f, a)| f == "rect" && arg(a, "turn").is_none());
        let mut polygon = Vec::new();
        if item.children.len() == 1
            && let Ok(("polygon", [points])) = self.call(shape)
        {
            polygon = self.eval.xy_points(points.value)?.into_iter().map(Vec2::from).collect();
            if polygon.len() > 1 && polygon.last() == polygon.first() {
                polygon.pop();
            }
        }
        let support = PlaneRef::Placed { origin: point(plane.o), x_dir: plane.x, y_dir: plane.y() };
        let id = doc.add_feature(FeatureKind::Sketch { plane: support, sketch }, Some(&item.name)).map_err(|e| e.to_string())?;
        self.sketches.insert(&item.name, Drawing { id: SketchId(id), profiles, plane, bounds, rectangular, polygon });
        Ok(())
    }
    fn visit(&mut self, doc: &mut Document, item: &'a Item) -> Result<()> {
        self.eval.bind(item);
        match item.kind {
            Kind::Use => self.import_values(item)?,
            Kind::Param => {
                let text = self.text(root(item)?);
                let (n, unit) = split_quantity(text).ok_or("invalid parameter")?;
                if matches!(unit, "" | "mm" | "cm" | "m" | "inch" | "deg" | "rad") && !n.contains('/') {
                    doc.set_param(&item.name, text, Some(unit), None).map_err(|e| e.to_string())?;
                }
            }
            Kind::Sketch => self.draw(doc, item)?,
            Kind::Frame => {
                let set = self.frame_set(doc, root(item)?, 0)?;
                self.named.insert(item.name.clone(), set);
            }
            Kind::Feature => {
                let start = doc.features.len();
                let (op, args) = self.call(root(item)?)?;
                let stock = self.stock;
                if op == "cut"
                    && let Some(key) = ["where", "surface", "skin", "sew"].into_iter().find(|key| arg(args, key).is_some())
                {
                    return Err(format!("unsupported native cut({key}: ...)"));
                }
                match op {
                    "import" if stock.is_none() => part_step::import_stock(doc, self.source, self.file, item)?,
                    "sculpt" | "sew" | "skin" | "fill" | "lip" => return Err(format!("unsupported native feature {op}")),
                    "cut" if arg(args, "import").is_some() => self.cavity(doc, item, args)?,
                    "thicken" => {
                        validate(args, 2, &["side"])?;
                        let direction = match arg(args, "side").map(|id| self.text(id)) {
                            None => "outside",
                            Some(side @ ("outside" | "inside" | "both")) => side,
                            _ => return Err("invalid thicken direction".into()),
                        };
                        let stock = stock.ok_or("thicken needs stock")?;
                        let faces = part_step::openings(doc, self.src, self.file, args[0].value, stock)?;
                        let thickness = features::mm(features::positive(self.eval.length(args[1].value)?)?);
                        let operation =
                            FeatureKind::Shell { faces, thickness, body: Some(stock.into()), direction: direction.into(), tangent_chain: false };
                        doc.add_feature(operation, Some(&item.name)).map_err(|e| e.to_string())?;
                        self.faces.clear();
                    }
                    "flange" => self.flange(doc, item, args)?,
                    "split" => self.trim(doc, &item.name, op, args)?,
                    "cut" if arg(args, "above").is_some() || arg(args, "below").is_some() => self.trim(doc, &item.name, op, args)?,
                    "rib" => self.rib(doc, &item.name, args)?,
                    "sweep" | "tube" => self.path(doc, &item.name, op, args)?,
                    "cut" if arg(args, "along").is_some() => self.path(doc, &item.name, op, args)?,
                    "extrude" | "cut" | "revolve" | "loft" => self.solid(doc, &item.name, op, args)?,
                    "hole" => self.hole(doc, &item.name, args)?,
                    "repeat" | "spin" | "mirror" => self.pattern(doc, &item.name, op, args)?,
                    _ => {
                        part_step::append(doc, self.src, self.file, item, stock.ok_or("operation needs stock")?)?;
                        if matches!(op, "move" | "offset" | "delete" | "draft") {
                            self.faces.clear();
                        }
                    }
                }
                if stock.is_none() {
                    let first =
                        doc.features[start..].iter_mut().find(|f| !matches!(f.kind, FeatureKind::Sketch { .. })).ok_or("missing stock feature")?;
                    if first.body_names.is_empty() {
                        first.body_names = vec![item.name.clone()];
                    }
                    if solidcraft_doc::is_counted_body_name(&item.name) {
                        doc.reserved_body_names.insert(item.name.clone());
                    }
                    self.stock = Some(&item.name);
                }
                self.groups.insert(
                    item.name.clone(),
                    doc.features[start..].iter().filter(|f| !matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| f.id).collect(),
                );
            }
            // Checks run against the final kernel state. Fabrication notes remain in source.
            Kind::Check
            | Kind::Let
            | Kind::Material
            | Kind::Mass
            | Kind::Color
            | Kind::CenterOfMass
            | Kind::Bought
            | Kind::Fabrication
            | Kind::Alternative
            | Kind::Designation
            | Kind::Datum
            | Kind::Tolerance
            | Kind::Appearance => {}
            _ => return Err(format!("unsupported statement {:?}", item.kind)),
        }
        Ok(())
    }
}

fn compile(source: &PartSource) -> Result<(Document, Frames)> {
    let canonical = solidscript_lab::links::canonicalize_imports("document.part", &source.root)?;
    let mut prepared;
    let source = if canonical == source.root {
        source
    } else {
        prepared = source.clone();
        prepared.root = canonical;
        &prepared
    };
    let src = &source.root;
    let file = parse_file(src).map_err(|e| e.to_string())?;
    let [part] = file.definitions.as_slice() else { return Err("expected one part".into()) };
    if file.dialect != Dialect::Partdown3 || part.kind != DefinitionKind::Part {
        return Err("expected Partdown 3 part".into());
    }
    if part.items.len() > 1024 {
        return Err("too many part statements".into());
    }
    let mut ctx = Context {
        src,
        file: &file,
        source,
        eval: Evaluator::new(src, &file),
        sketches: BTreeMap::new(),
        faces: BTreeMap::new(),
        axes: BTreeMap::new(),
        named: BTreeMap::new(),
        groups: BTreeMap::new(),
        stock: None,
    };
    let mut doc = Document::new(&part.name);
    for item in &part.items {
        ctx.visit(&mut doc, item).map_err(|e| format!("{} at byte {}: {e}", item.name, item.span.start))?;
        if doc.features.len() > 2048 {
            return Err("part feature limit exceeded".into());
        }
    }
    if ctx.stock.is_none() {
        return Err("no stock feature".into());
    }
    Ok((doc, ctx.named.into_iter().map(|(name, set)| (name, set.into_iter().map(Plane::data).collect())).collect()))
}

pub(super) fn document(source: &PartSource) -> Result<Document> {
    // The primitive path keeps native parameter references and rectangular hole patterns.
    if let Ok(doc) = part_model::document(&source.root) {
        return Ok(doc);
    }
    let (mut doc, _) = compile(source)?;
    finish::apply(&mut doc, source)?;
    Ok(doc)
}

pub(super) fn frames(source: &PartSource) -> Result<Frames> {
    let file = parse_file(&source.root).map_err(|e| e.to_string())?;
    if !file.definitions.iter().flat_map(|d| &d.items).any(|item| item.kind == Kind::Frame) {
        return Ok(Frames::new());
    }
    compile(source).map(|(_, frames)| frames)
}
