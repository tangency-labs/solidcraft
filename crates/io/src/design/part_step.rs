//! STEP and STL stock. Packaged assets remain immutable inputs.
//! Each edit becomes a separate native feature, picked on the preceding state.
mod features;
mod selectors;

use super::part_source::PartSource;
use cad_values::Vec3;
use solidcraft_doc::{BodyName, Document, Expr, FeatureKind, Model, ModelBody, Position, expr};
use solidscript_lab::{Argument, ExprId, ExprKind, Item, Kind, SourceFile};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

struct Reader<'a> {
    source: &'a str,
    file: &'a SourceFile,
    values: BTreeMap<String, expr::Value>,
}

fn named(args: &[Argument], key: &str) -> Option<ExprId> {
    args.iter().find(|arg| arg.label.as_deref() == Some(key)).map(|arg| arg.value)
}

fn required(args: &[Argument], key: &str) -> Result<ExprId> {
    named(args, key).ok_or_else(|| format!("expected {key}:"))
}

fn arguments(args: &[Argument], positional: usize, allowed: &[&str]) -> Result<()> {
    if args.iter().take_while(|arg| arg.label.is_none()).count() != positional {
        return Err(format!("expected {positional} positional arguments"));
    }
    for arg in args.iter().skip(positional) {
        let key = arg.label.as_deref().ok_or("expected a named argument")?;
        if !allowed.contains(&key) {
            return Err(format!("unsupported option {key}:"));
        }
    }
    Ok(())
}

impl<'a> Reader<'a> {
    fn new(source: &'a str, file: &'a SourceFile, doc: &Document) -> Result<Self> {
        let (values, errors) = doc.param_values();
        if let Some((name, error)) = errors.first_key_value() {
            return Err(format!("{name}: {error}"));
        }
        Ok(Self { source, file, values })
    }

    fn kind(&self, id: ExprId) -> Result<&'a ExprKind> {
        self.file.expressions.get(id).map(|e| &e.kind).ok_or_else(|| "invalid expression".into())
    }

    fn text(&self, id: ExprId) -> Result<&'a str> {
        self.file.expressions.get(id).and_then(|e| self.source.get(e.span.clone())).ok_or_else(|| "invalid source range".into())
    }

    fn string(&self, id: ExprId) -> Result<String> {
        serde_json::from_str(self.text(id)?).map_err(|_| "expected a quoted name".into())
    }

    fn call(&self, item: &Item) -> Result<(&'a str, &'a [Argument])> {
        if item.kind == Kind::Feature
            && let [id] = item.values.as_slice()
            && let ExprKind::Call { callee, args } = self.kind(*id)?
        {
            return Ok((self.text(*callee)?, args));
        }
        Err(format!("expected feature at byte {}", item.span.start))
    }

    fn list(&self, id: ExprId) -> Result<&'a [ExprId]> {
        let ExprKind::List(ids) = self.kind(id)? else { return Err("expected a vector".into()) };
        Ok(ids)
    }

    fn quantity(&self, id: ExprId, unit: expr::Kind) -> Result<f64> {
        let text = self.text(id)?;
        let value = expr::eval_with(text, &|name| {
            self.values.get(name).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter {name}")))
        })
        .map_err(|e| e.to_string())?;
        if !value.v.is_finite() || (value.kind() != Some(unit) && !(unit == expr::Kind::Length && value.v == 0. && value.unitless())) {
            return Err(format!("expected {unit:?} in {text}"));
        }
        Ok(value.v)
    }

    fn length(&self, id: ExprId) -> Result<Expr> {
        self.quantity(id, expr::Kind::Length)?;
        Ok(self.text(id)?.into())
    }

    fn point(&self, id: ExprId) -> Result<Vec3> {
        let [x, y, z] = self.list(id)? else { return Err("expected a 3D point".into()) };
        let mm = |id| self.quantity(id, expr::Kind::Length);
        Ok(Vec3::new(mm(*x)?, mm(*y)?, mm(*z)?))
    }

    fn translation(&self, id: ExprId) -> Result<[Expr; 3]> {
        let [x, y, z] = self.list(id)? else { return Err("expected three translation distances".into()) };
        Ok([self.length(*x)?, self.length(*y)?, self.length(*z)?])
    }

    fn step(&self, source: &PartSource, path: &str, args: &[Argument], tool: bool) -> Result<(FeatureKind, usize)> {
        arguments(args, 1, &["solid", "named", "origin", "scale"])?;
        if !path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("step") || ext.eq_ignore_ascii_case("stp")) {
            return Err("expected a packaged STEP asset".into());
        }
        let bytes = source.assets.get(path).ok_or_else(|| format!("missing packaged STEP asset {path}"))?;
        let index = match (named(args, "solid"), named(args, "named")) {
            (Some(_), Some(_)) => return Err("choose either solid: or named:".into()),
            (Some(id), None) => Some(self.text(id)?.parse::<usize>().map_err(|_| "expected a zero-based solid index")?),
            (None, Some(id)) => {
                let name = self.string(id)?;
                let all = crate::step_import_feature(bytes, path).map_err(|e| e.to_string())?;
                let mut matches = all.import.bodies.iter().enumerate().filter(|(_, body)| body.name == name || body.path.last() == Some(&name));
                let (index, first) = matches.next().ok_or_else(|| format!("no STEP solid named {name}"))?;
                if matches.any(|(_, body)| body.source_item != first.source_item) {
                    return Err(format!("ambiguous STEP solid {name}, use solid:"));
                }
                Some(index)
            }
            (None, None) => None,
        };
        let feature = crate::step_import_feature_selection(bytes, path, crate::StepNames::Solid, crate::StepReader::SolidCraft, index)
            .map_err(|e| e.to_string())?;
        let imported = &feature.import.bodies;
        if imported.is_empty() || imported.iter().any(|b| !b.closed || b.refused.is_some()) {
            return Err("STEP import needs closed solids, select one with solid:".into());
        }
        if tool && imported.len() != 1 {
            return Err("a cutting tool needs a single solid, select one with solid: or named:".into());
        }
        Ok((feature.kind, imported.len()))
    }

    fn stl(&self, source: &PartSource, path: &str, args: &[Argument]) -> Result<(FeatureKind, usize)> {
        arguments(args, 1, &["unit", "origin", "scale"])?;
        let bytes = source.assets.get(path).ok_or_else(|| format!("missing packaged STL asset {path}"))?;
        let unit = named(args, "unit").map(|id| self.string(id)).transpose()?;
        let name = match unit.as_deref() {
            Some("inch") => "in",
            Some(name) => name,
            None => "mm",
        };
        let scale = solidcraft_doc::point_cloud::unit_scale(name).ok_or_else(|| format!("invalid STL length unit {name}"))?;
        let feature = crate::mesh_import_feature_in(bytes, path, scale).map_err(|e| e.to_string())?;
        if feature.body_names.len() != 1 {
            return Err("STL stock needs one mesh".into());
        }
        Ok((feature.kind, 1))
    }

    fn import(&self, source: &PartSource, doc: &mut Document, item: &Item, args: &[Argument], tool: bool) -> Result<()> {
        let first = args.first().ok_or("import needs a file name")?;
        let path = self.string(first.value)?;
        let mesh = path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("stl"));
        let (kind, count) = if mesh {
            if tool {
                return Err("STL cutting tools are unsupported".into());
            }
            self.stl(source, &path, args)?
        } else {
            self.step(source, &path, args, tool)?
        };
        // Imported stock stays in this part. Keeping the root component makes later
        // extrudes and holes target it under the same rules as a native pad.
        let component = 0;
        let id = doc.add_feature_in(kind, Some(&item.name), component).map_err(|e| e.to_string())?;
        let mut bodies: Vec<BodyName> = Vec::new();
        let mut names = Vec::new();
        for slot in 0..count {
            let name = if count == 1 { item.name.clone() } else { format!("{}[{slot}]", item.name) };
            if solidcraft_doc::is_counted_body_name(&name) {
                doc.reserved_body_names.insert(name.clone());
            }

            bodies.push(name.clone().into());
            names.push(name);
        }
        doc.feature_mut(id).ok_or("missing imported feature")?.body_names = names;
        if let Some(origin) = named(args, "origin") {
            let translate = self.translation(origin)?.map(|x| format!("-({})", x.as_str()).into());
            let kind = FeatureKind::Move {
                bodies: bodies.clone(),
                body_features: vec![],
                translate,
                rotate_axis: None,
                rotate_about: None,
                origin: None,
                angle: None,
                copy: false,
                carry: vec![],
                leave: vec![],
                copy_frames: vec![],
            };
            doc.add_feature_in(kind, Some(&format!("{}.origin", item.name)), component).map_err(|e| e.to_string())?;
        }
        if let Some(scale) = named(args, "scale") {
            let factor = |id| -> Result<Expr> {
                if self.quantity(id, expr::Kind::Unitless)? <= 0. {
                    return Err("import scale must be positive".into());
                }
                Ok(self.text(id)?.into())
            };
            let (factor, factors) = match self.kind(scale)? {
                ExprKind::List(_) if mesh => return Err("STL scale must be one number".into()),
                ExprKind::List(ids) => {
                    let [x, y, z] = ids.as_slice() else { return Err("expected three scale factors".into()) };
                    ("1".into(), Some([factor(*x)?, factor(*y)?, factor(*z)?]))
                }
                _ => (factor(scale)?, None),
            };
            let kind = FeatureKind::Scale {
                bodies,
                body_features: vec![],
                origin: Position(Vec3::ZERO),
                about: None,
                factor,
                factors,
                keeps_thread_records: false,
            };
            doc.add_feature_in(kind, Some(&format!("{}.scale", item.name)), component).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// Add the initial stock, keeping its source coordinates, optional
/// origin and scale in separate feature steps.
pub(super) fn import_stock(doc: &mut Document, source: &PartSource, file: &SourceFile, item: &Item) -> Result<()> {
    let reader = Reader::new(&source.root, file, doc)?;
    let ("import", args) = reader.call(item)? else { return Err("expected STEP import".into()) };
    reader.import(source, doc, item, args, false)
}

/// Add a single packaged STEP tool ahead of a boolean.
pub(super) fn import_tool(doc: &mut Document, source: &PartSource, file: &SourceFile, item: &Item, args: &[Argument]) -> Result<()> {
    Reader::new(&source.root, file, doc)?.import(source, doc, item, args, true)
}

struct Selection<'a> {
    reader: Reader<'a>,
    doc: &'a Document,
    body: &'a ModelBody,
    stock: &'a str,
}

fn selected_body(doc: &Document) -> Result<ModelBody> {
    if doc.features.len() >= 256 {
        return Err("too many features for direct editing".into());
    }
    let mut model = Model::new();
    model.evaluate(doc);
    if let Some(error) = model.results.iter().find_map(|r| r.error.as_deref()) {
        return Err(format!("cannot resolve picks after a failed feature: {error}"));
    }
    let state = model.state();
    let [body] = state.bodies.as_slice() else { return Err("direct edits need one solid, select STEP stock with solid: or named:".into()) };
    if body.body.is_mesh() || body.body.is_surface() {
        return Err("direct edits require a solid".into());
    }
    Ok(body.clone())
}

/// Shell consumes the openings. Partdown thicken specifies the retained skin.
pub(super) fn openings(doc: &Document, source: &str, file: &SourceFile, id: ExprId, stock: &str) -> Result<Vec<solidcraft_doc::FacePick>> {
    let body = selected_body(doc)?;
    let reader = Reader::new(source, file, doc)?;
    let keep = Selection { reader, doc, body: &body, stock }.faces(id)?;
    if keep.is_empty() {
        return Err("empty skin selection".into());
    }
    (0..body.body.face_count())
        .filter(|index| !keep.contains(index))
        .map(|index| body.body.point_inside_face(index).map(solidcraft_doc::FacePick).map_err(|e| e.to_string()))
        .collect()
}

/// Store the persistent name from the same body and face as the pick. A point
/// on its own cannot identify the support when the emboss is replayed.
pub(super) fn wrap_face(doc: &Document, source: &str, file: &SourceFile, id: ExprId, stock: &str) -> Result<(solidcraft_doc::EmbossFace, String)> {
    let body = selected_body(doc)?;
    let reader = Reader::new(source, file, doc)?;
    let indices = Selection { reader, doc, body: &body, stock }.faces(id)?;
    let mut indices = indices.into_iter();
    let (Some(i), None) = (indices.next(), indices.next()) else { return Err("wrap needs one wall".into()) };
    let name = solidcraft_doc::naming::face_names(&body).get(i).filter(|s| !s.is_empty()).cloned().ok_or("wrap needs a named wall")?;
    let at = solidcraft_doc::FacePick(body.body.point_inside_face(i).map_err(|e| e.to_string())?);
    Ok((solidcraft_doc::EmbossFace { body: body.name.into(), at, path: vec![], author_path: vec![] }, name))
}

/// A dynamic support plane uses the exact face after preceding operations.
pub(super) fn plane(doc: &Document, source: &str, file: &SourceFile, id: ExprId, stock: &str) -> Result<(Vec3, Vec3)> {
    let body = selected_body(doc)?;
    let reader = Reader::new(source, file, doc)?;
    let selection = Selection { reader, doc, body: &body, stock };
    let (plane, normal) = selection.flat(id)?;
    Ok((plane.origin, normal))
}

/// Resolve picks on the model immediately before the new native feature.
/// This works for a previously lowered extrude as well as an imported solid.
pub(super) fn append(doc: &mut Document, source: &str, file: &SourceFile, item: &Item, stock: &str) -> Result<()> {
    let body = selected_body(doc)?;
    let reader = Reader::new(source, file, doc)?;
    let (op, args) = reader.call(item)?;
    let selection = Selection { reader, doc, body: &body, stock };
    let kind = selection.feature(op, args)?;
    doc.add_feature_in(kind, Some(&item.name), body.component).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(all(test, feature = "solidcore"))]
mod tests;
