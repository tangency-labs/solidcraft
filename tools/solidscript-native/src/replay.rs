//! Lower a closed set of SolidScript operations to the same session commands as the editor.
//! Never forward an arbitrary source path, command ID, or object to the engine.
use crate::{digest, identity::Registry, snapshot, values};
use serde_json::{Value, json};
use solidcraft_doc::naming;
use solidcraft_engine::{Session, geom::PlaneGeom};
use solidcraft_kernel::SketchPlane;
use solidscript_lab::{Argument, Definition, DefinitionKind, ExprId, ExprKind, Item, Kind, SourceFile, parse_file};
use std::collections::{HashMap, HashSet};

type Result<T> = std::result::Result<T, String>;

pub(crate) struct Input<'a> {
    pub text: &'a str,
    pub file: SourceFile,
}

impl<'a> Input<'a> {
    pub fn new(text: &'a str) -> Result<Self> {
        let file = parse_file(text).map_err(|e| e.to_string())?;
        if file.dialect != solidscript_lab::Dialect::SolidScript1 {
            return Err("Partdown 3 supports source edits only. Native replay needs SolidScript 1".into());
        }
        let [part] = file.definitions.as_slice() else {
            return Err("native replay requires exactly one part".into());
        };
        if part.kind != DefinitionKind::Part || part.items.len() > 256 {
            return Err("expected one part with at most 256 statements".into());
        }
        Ok(Self { text, file })
    }

    pub fn part(&self) -> Result<&Definition> {
        self.file.definitions.first().ok_or_else(|| "missing part".into())
    }

    pub fn kind(&self, id: ExprId) -> Result<&ExprKind> {
        self.file.expressions.get(id).map(|e| &e.kind).ok_or_else(|| "missing expression".into())
    }

    pub fn spelling(&self, id: ExprId) -> Result<&'a str> {
        self.file.expressions.get(id).and_then(|e| self.text.get(e.span.clone())).ok_or_else(|| "invalid expression span".into())
    }

    pub(crate) fn operation(&self, item: &Item) -> Result<(&'a str, &[Argument])> {
        let [root] = item.values.as_slice() else { return Err("expected one operation".into()) };
        let ExprKind::Call { callee, args } = self.kind(*root)? else { return Err("expected a native feature call".into()) };
        Ok((self.spelling(*callee)?, args))
    }

    pub fn needs_base(&self) -> bool {
        self.file
            .definitions
            .first()
            .and_then(|p| p.items.first())
            .filter(|i| i.kind == Kind::Feature)
            .and_then(|i| self.operation(i).ok())
            .is_some_and(|(name, _)| name == "base")
    }

    // This native profile can prove an edge margin for exactly one row of
    // through holes in an axis-aligned box. Refuse additional operations.
    pub fn row(&self) -> Result<Option<&str>> {
        let features: Vec<_> = self.part()?.items.iter().filter(|i| i.kind == Kind::Feature).collect();
        for item in &features {
            if matches!(self.operation(item)?.0, "hole" | "solid.hole") {
                let [stock, row] = features.as_slice() else { return Err("a linear hole row requires exactly one box and one row".into()) };
                if !matches!(self.operation(stock)?.0, "box" | "solid.box") || item.name != row.name {
                    return Err("a linear hole row requires box stock first".into());
                }
                return Ok(Some(&row.name));
            }
        }
        Ok(None)
    }

    pub fn run(&self, bytes: Option<&[u8]>, ids: &mut Registry) -> Result<Session> {
        solidcraft_engine_app::install();
        let part = self.part()?;
        let row = self.row()?;
        let mut items = part.items.iter();
        let mut body = None;
        let mut session = if self.needs_base() {
            let first = items.next().ok_or("missing base")?;
            let (_, args) = self.operation(first)?;
            let [arg] = args else { return Err("base takes one quoted content digest".into()) };
            let bytes = bytes.ok_or("missing base.sc")?;
            if arg.label.is_some() || self.spelling(arg.value)? != format!("\"{}\"", digest(bytes)) {
                return Err("base.sc does not match the source digest".into());
            }
            let session = snapshot::open_base(bytes)?;
            body = Some(Stock::capture(&session, &first.name)?);
            session
        } else {
            if bytes.is_some() {
                return Err("unexpected base for procedural stock".into());
            }
            Session::default()
        };
        let mut known = HashSet::new();
        for item in items {
            let result = match item.kind {
                Kind::Param | Kind::Let => self.parameter(&mut session, &mut known, item),
                Kind::Require | Kind::Check => continue,
                Kind::Feature if row == Some(item.name.as_str()) => crate::row::build(self, &mut session, &known, item, ids),
                Kind::Feature => {
                    ids.prepare(&mut session, &item.name)?;
                    self.feature(&mut session, &known, &mut body, item)
                }
                _ => Err(format!("unsupported native statement {:?}", item.kind)),
            };
            result.map_err(|e| format!("{} at byte {}: {e}", item.name, item.span.start))?;
        }
        if body.is_none() {
            return Err("part has no stock".into());
        }
        ids.finish(&mut session)?;
        Ok(session)
    }

    fn parameter(&self, session: &mut Session, known: &mut HashSet<String>, item: &Item) -> Result<()> {
        let [id] = item.values.as_slice() else { return Err("expected parameter value".into()) };
        let text = values::formula(self.text, &self.file, *id, known)?;
        values::add_parameter(session, &item.name, &text)?;
        known.insert(item.name.clone());
        Ok(())
    }

    fn vector(&self, id: ExprId, known: &HashSet<String>) -> Result<Vec<String>> {
        let ExprKind::List(ids) = self.kind(id)? else { return Err("expected a vector".into()) };
        if ids.len() != 3 {
            return Err("expected three coordinates".into());
        }
        ids.iter().map(|v| values::formula(self.text, &self.file, *v, known)).collect()
    }

    fn feature(&self, session: &mut Session, known: &HashSet<String>, stock: &mut Option<Stock>, item: &Item) -> Result<()> {
        let (op, args) = self.operation(item)?;
        let mut args = Slots::new(
            args,
            match op {
                "box" | "solid.box" => &["length", "width", "height"],
                "solid.cylinder" => &["radius", "height", "base", "operation"],
                "solid.offset_face" => &["faces", "distance"],
                "solid.transform_face" => &["face", "translate", "angle", "axis", "origin"],
                "face.delete" => &["faces"],
                _ => return Err(format!("unsupported native operation '{op}'")),
            },
        )?;
        let value = |id| values::formula(self.text, &self.file, id, known);
        if matches!(op, "box" | "solid.box") {
            if stock.is_some() {
                return Err("only one stock body is supported".into());
            }
            let x = value(args.require("length")?)?;
            let y = value(args.require("width")?)?;
            let z = value(args.require("height")?)?;
            let corner = json!([format!("-({x})/2"), format!("-({y})/2"), 0]);
            execute(session, "solid.box", json!({"name":item.name,"body_name":item.name,"length":x,"width":y,"height":z,"corner":corner}))?;
            *stock = Some(Stock::capture(session, &item.name)?);
            return Ok(());
        }
        let body = stock.as_ref().ok_or("create stock before modifying it")?;
        let mut params = json!({"name":item.name,"body":body.name});
        match op {
            "solid.cylinder" => {
                let operation = self.spelling(args.require("operation")?)?;
                if !matches!(operation, "\"cut\"" | "\"join\"") {
                    return Err("cylinder operation must be \"cut\" or \"join\"".into());
                }
                params["operation"] = json!(operation.trim_matches('"'));
                params["radius"] = json!(value(args.require("radius")?)?);
                params["height"] = json!(value(args.require("height")?)?);
                params["base"] = json!(self.vector(args.require("base")?, known)?);
            }
            "solid.offset_face" | "face.delete" => {
                let ExprKind::List(list) = self.kind(args.require("faces")?)? else { return Err("faces must be a list".into()) };
                if list.is_empty() || list.len() > 64 {
                    return Err("expected 1 to 64 faces".into());
                }
                let mut faces = Vec::new();
                for id in list {
                    let name = body.pick(self, session, *id)?;
                    if faces.contains(&name) {
                        return Err("duplicate face".into());
                    }
                    faces.push(name);
                }
                params["faces"] = json!(faces);
                if op == "solid.offset_face" {
                    params["distance"] = json!(value(args.require("distance")?)?);
                } else {
                    params["heal"] = json!(true);
                    params["grow"] = json!(false);
                }
            }
            "solid.transform_face" => {
                params["face"] = json!(body.pick(self, session, args.require("face")?)?);
                let translation = args.take("translate");
                let angle = args.take("angle");
                if translation.is_none() && angle.is_none() {
                    return Err("expected a translation or angle".into());
                }
                if let Some(t) = translation {
                    params["translate"] = json!(self.vector(t, known)?);
                }
                if let Some(a) = angle {
                    params["angle"] = json!(value(a)?);
                    let axis = args.require("axis")?;
                    params["axis"] = match self.spelling(axis)? {
                        "X" => json!([1, 0, 0]),
                        "Y" => json!([0, 1, 0]),
                        "Z" => json!([0, 0, 1]),
                        _ => return Err("expected axis X, Y or Z".into()),
                    };
                    params["origin"] = json!(self.vector(args.require("origin")?, known)?);
                }
            }
            _ => return Err("unrecognized native operation".into()),
        }
        if !args.0.is_empty() {
            return Err("unused argument for this operation".into());
        }
        execute(session, op, params)
    }
}

pub(crate) fn execute(session: &mut Session, command: &str, params: Value) -> Result<()> {
    let count = session.doc.features.len();
    session.execute(command, &params).map_err(|e| e.to_string())?;
    if let Some(reason) = session.model.results.iter().find_map(|r| r.error.as_ref().or(r.warning.as_ref())) {
        return Err(format!("native rebuild: {reason}"));
    }
    if session.doc.features.len() != count + 1 || session.model.state().bodies.len() != 1 {
        return Err("expected one new feature on one live body".into());
    }
    Ok(())
}

// Resolve positional and named arguments exactly once, even for a mixed call.
pub(crate) struct Slots<'a>(HashMap<&'a str, ExprId>);
impl<'a> Slots<'a> {
    pub(crate) fn new(args: &[Argument], fields: &'a [&'a str]) -> Result<Self> {
        let mut slots = HashMap::new();
        for (i, arg) in args.iter().enumerate() {
            let field = if let Some(label) = &arg.label {
                fields.iter().find(|f| **f == label).ok_or_else(|| format!("unknown argument '{label}'"))?
            } else {
                fields.get(i).ok_or("too many arguments")?
            };
            if slots.insert(*field, arg.value).is_some() {
                return Err(format!("duplicate argument '{field}'"));
            }
        }
        Ok(Self(slots))
    }
    fn take(&mut self, field: &str) -> Option<ExprId> {
        self.0.remove(field)
    }
    pub(crate) fn require(&mut self, field: &str) -> Result<ExprId> {
        self.take(field).ok_or_else(|| format!("missing argument '{field}'"))
    }
}

/// Capture roles once. After a cut or tilt, use the native history name of
/// the original face. Never retarget to a different face with a similar normal.
struct Stock {
    binding: String,
    name: String,
    sides: HashMap<&'static str, Option<String>>,
}

impl Stock {
    fn capture(session: &Session, binding: &str) -> Result<Self> {
        let state = session.model.state();
        let [body] = state.bodies.as_slice() else { return Err("expected one native solid".into()) };
        let mut sides = HashMap::new();
        let names = naming::face_names(body);
        for (i, name) in names.iter().enumerate() {
            let SketchPlane::Flat(plane) = body.body.sketch_plane_of_face(i) else { continue };
            let n = plane.normal();
            let side = match [n.x, n.y, n.z] {
                [0.0, 0.0, 1.0] => "top",
                [0.0, 0.0, -1.0] => "bottom",
                [1.0, 0.0, 0.0] => "right",
                [-1.0, 0.0, 0.0] => "left",
                [0.0, -1.0, 0.0] => "front",
                [0.0, 1.0, 0.0] => "back",
                _ => continue,
            };
            sides.entry(side).and_modify(|e| *e = None).or_insert_with(|| Some(name.clone()));
        }
        Ok(Self { binding: binding.into(), name: body.name.clone(), sides })
    }

    fn pick(&self, input: &Input<'_>, session: &Session, id: ExprId) -> Result<String> {
        let name = match input.kind(id)? {
            ExprKind::Member { base, member } if input.spelling(*base)? == self.binding => self
                .sides
                .get(member.as_str())
                .and_then(Option::as_deref)
                .ok_or_else(|| format!("missing or ambiguous role '{}.{member}'", self.binding))?,
            ExprKind::String => input.spelling(id)?.trim_matches('"'),
            _ => return Err("expected a stock face role or a quoted native face name".into()),
        };
        let state = session.model.state();
        let body = state.body(&self.name).ok_or("stock no longer exists")?;
        let names = naming::face_names(body);
        if names.iter().filter(|n| n.as_str() == name).count() != 1 {
            return Err(format!("face '{name}' no longer resolves uniquely"));
        }
        Ok(name.into())
    }
}
