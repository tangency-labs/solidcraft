//! Numeric controls for the declaration subset. The build reader validates the model.
//! Only AST literal spans are writable. Hand edits invalidate every old span at once.
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::SourceType;
use std::collections::BTreeSet;
use std::ops::Range;

pub struct Form {
    pub source: String,
    pub fields: Vec<Field>,
    pub plate: Option<Plate>,
}

pub struct Field {
    pub id: String,
    pub key: String,
    pub unit: String,
    pub name: String,
    pub value: f64,
    pub integer: bool,
    span: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Plate,
    Grip,
    Flange,
}

pub struct Plate {
    pub shape: Shape,
    pub tags: Vec<(String, Range<usize>)>,
    pub diameter: Option<(Range<usize>, f64)>,
}

fn plate(root: &JSXElement<'_>) -> Option<Plate> {
    let JSXElementName::Identifier(part) = &root.opening_element.name else { return None };
    if part.name != "part" {
        return None;
    }
    let mut tags = Vec::new();
    let mut commands = Vec::new();
    let mut diameter = None;
    let mut seed = None;
    let mut ids = BTreeSet::new();
    for child in &root.children {
        let tag = match child {
            JSXChild::Text(t) if t.value.trim().is_empty() => continue,
            JSXChild::ExpressionContainer(c) if matches!(c.expression, JSXExpression::EmptyExpression(_)) => continue,
            JSXChild::Element(node) => node,
            _ => return None,
        };
        let open = &tag.opening_element;
        let JSXElementName::Identifier(name) = &open.name else { return None };
        if !tag.children.is_empty() {
            return None;
        }
        let mut command = None;
        let mut id = None;
        let mut keys = BTreeSet::new();
        for a in &open.attributes {
            let JSXAttributeItem::Attribute(attr) = a else { return None };
            let JSXAttributeName::Identifier(k) = &attr.name else { return None };
            if !keys.insert(k.name.as_str()) {
                return None;
            }
            match (k.name.as_str(), &attr.value) {
                ("id", Some(JSXAttributeValue::StringLiteral(s))) => id = Some(s.value.as_str()?.to_owned()),
                ("command", Some(JSXAttributeValue::StringLiteral(s))) if matches!(name.name.as_str(), "native" | "op") => {
                    command = Some(s.value.as_str()?)
                }
                ("command", _) => return None,
                ("seed", Some(JSXAttributeValue::StringLiteral(s))) if name.name == "linearPattern" => seed = Some(s.value.as_str()?),
                ("d", Some(JSXAttributeValue::ExpressionContainer(c))) if name.name == "hole" => match c.expression.as_expression()? {
                    Expression::NumericLiteral(n) if valid(n.value, false) && n.value > 0. => {
                        diameter = Some((n.span.start as usize..n.span.end as usize, n.value))
                    }
                    Expression::Identifier(_) => (),
                    _ => return None,
                },
                ("seed" | "id" | "diameter", _) => return None,
                _ => (),
            }
        }
        let id = id?;
        if id.is_empty() || !ids.insert(id.clone()) {
            return None;
        }
        commands.push(command.unwrap_or(name.name.as_str()));
        tags.push((id, tag.span.start as usize..tag.span.end as usize));
    }
    let shape = match commands.as_slice() {
        ["box", "hole", "linearPattern"] if tags.get(1)?.0 == seed? => Shape::Plate,
        ["sketch.create", "sketch.spline.fit_point", "sketch.finish", "sketch.create", "sketch.spline.fit_point", "sketch.finish", "solid.loft"] => {
            // Each sketch is a single feature, including the curve and finish.
            tags[0].1.end = tags[2].1.end;
            tags[3].1.end = tags[5].1.end;
            tags = [0, 3, 6].into_iter().map(|i| tags[i].clone()).collect();
            Shape::Grip
        }
        ["solid.cylinder", "solid.hole", "solid.hole", "solid.pattern.circular"] => Shape::Flange,
        _ => return None,
    };
    Some(Plate { shape, tags, diameter })
}

fn object<'a>(e: &'a Expression<'a>) -> Option<Vec<(&'a str, &'a Expression<'a>)>> {
    let Expression::ObjectExpression(object) = e else { return None };
    let mut keys = BTreeSet::new();
    let mut result = Vec::new();
    for entry in &object.properties {
        let ObjectPropertyKind::ObjectProperty(prop) = entry else { return None };
        let PropertyKey::StaticIdentifier(key) = &prop.key else { return None };
        let name = key.name.as_str();
        if prop.shorthand || name == "__proto__" || !keys.insert(name) {
            return None;
        }
        result.push((name, &prop.value));
    }
    Some(result)
}

impl Form {
    /// Run on the source worker with a larger stack, only on open or revision changes.
    pub fn parse(source: &str) -> Option<Self> {
        super::compact_guard::check(source, None).ok()?;
        let allocator = Allocator::default();
        let result = Parser::new(&allocator, source, SourceType::tsx()).parse();
        if result.diagnostics.errors().next().is_some() || !result.program.directives.is_empty() || result.program.hashbang.is_some() {
            return None;
        }
        let mut define = None;
        let mut model = None;
        let mut schema = None;
        let mut provenance = false;
        let mut drawn = false;
        let mut linked = None;
        for statement in &result.program.body {
            match statement {
                Statement::ImportDeclaration(import)
                    if import.source.value == "solidcraft"
                        && !import.import_kind.is_type()
                        && import.with_clause.is_none()
                        && import.phase.is_none() =>
                {
                    for spec in import.specifiers.as_ref()? {
                        let ImportDeclarationSpecifier::ImportSpecifier(item) = spec else { return None };
                        let local = item.local.name.as_str();
                        if item.import_kind.is_type() || matches!(local, "params" | "sourceIds") {
                            return None;
                        }
                        match item.imported.name().as_str() {
                            "defineParams" if define.is_none() => define = Some(local),
                            "model" if model.is_none() => model = Some(local),
                            _ => return None,
                        }
                    }
                }
                Statement::ExportDeclaration(export) => {
                    let Declaration::VariableDeclaration(v) = &export.declaration else { return None };
                    let [decl] = v.declarations.as_slice() else { return None };
                    let BindingPattern::BindingIdentifier(key) = &decl.id else { return None };
                    if v.kind != VariableDeclarationKind::Const || v.declare {
                        return None;
                    }
                    match (key.name.as_str(), decl.init.as_ref()?) {
                        ("sourceIds", Expression::TSAsExpression(_)) if !provenance => provenance = true,
                        ("params", Expression::CallExpression(call)) if schema.is_none() && !call.optional => {
                            let Expression::Identifier(name) = &call.callee else { return None };
                            let [arg] = call.arguments.as_slice() else { return None };
                            if name.name.as_str() != define? {
                                return None;
                            }
                            schema = Some(object(arg.as_expression()?)?);
                        }
                        _ => return None,
                    }
                }
                Statement::ExportDefaultDeclaration(export) if !drawn => {
                    let ExportDefaultDeclarationKind::CallExpression(call) = &export.declaration else { return None };
                    let Expression::Identifier(name) = &call.callee else { return None };
                    let [Argument::Identifier(arg), Argument::ArrowFunctionExpression(draw)] = call.arguments.as_slice() else { return None };
                    let Expression::JSXElement(root) = draw.body.as_expression()?.without_parentheses() else { return None };
                    linked = plate(root);
                    if call.optional || name.name.as_str() != model? || arg.name != "params" || draw.r#async {
                        return None;
                    }
                    drawn = true;
                }
                _ => return None,
            }
        }
        let mut fields = Vec::new();
        let mut identities = BTreeSet::new();
        for (key, spec) in schema? {
            let mut id = key;
            let mut unit = "";
            let mut integer = None;
            let mut default = None;
            for (attr, value) in object(spec)? {
                match (attr, value) {
                    ("type", Expression::StringLiteral(s)) => {
                        integer = Some(match s.value.as_str()? {
                            "int" => true,
                            "number" => false,
                            _ => return None,
                        })
                    }
                    ("id", Expression::StringLiteral(s)) => id = s.value.as_str()?,
                    ("unit", Expression::StringLiteral(s)) => unit = s.value.as_str()?,
                    ("label" | "comment", Expression::StringLiteral(_)) => {}
                    ("default", Expression::NumericLiteral(n)) => default = Some(n),
                    _ => return None,
                }
            }
            let number = default?;
            let integer = integer?;
            let span = number.span.start as usize..number.span.end as usize;
            if id.trim().is_empty()
                || !identities.insert(key)
                || (id != key && !identities.insert(id))
                || !source.get(span.clone())?.parse::<f64>().is_ok_and(|n| valid(n, integer) && n == number.value)
            {
                return None;
            }
            fields.push(Field {
                id: id.to_owned(),
                key: key.to_owned(),
                unit: unit.to_owned(),
                name: format!("{key} {unit}").trim_end().to_owned(),
                value: number.value,
                integer,
                span,
            });
        }
        (drawn && model != define && (1..=8).contains(&fields.len())).then(|| Self { source: source.to_owned(), fields, plate: linked })
    }

    pub fn set(&mut self, draft: &mut String, id: &str, value: f64) -> bool {
        let Some(field) = self.fields.iter_mut().find(|f| f.id == id) else { return false };
        if *draft != self.source || !valid(value, field.integer) {
            return false;
        }
        let text = value.to_string();
        let end = field.span.end;
        let shift = text.len() as isize - field.span.len() as isize;
        draft.replace_range(field.span.clone(), &text);
        field.value = value;
        field.span.end = field.span.start + text.len();
        for later in &mut self.fields {
            if later.span.start >= end {
                later.span = later.span.start.saturating_add_signed(shift)..later.span.end.saturating_add_signed(shift);
            }
        }
        if let Some(plate) = &mut self.plate {
            for range in plate.tags.iter_mut().map(|(_, r)| r).chain(plate.diameter.iter_mut().map(|(r, _)| r)) {
                if range.start >= end {
                    *range = range.start.saturating_add_signed(shift)..range.end.saturating_add_signed(shift);
                }
            }
        }
        self.source.clone_from(draft);
        true
    }
}

fn valid(value: f64, integer: bool) -> bool {
    (0.0..=1e9).contains(&value) && (!integer || value.fract() == 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLATE: &str = r#"import { defineParams as dimensions, model as design } from "solidcraft";
// Ø pitch: { default: 24 }
export const params = dimensions({
    spacing: { id: "pitch", type: "number", default: /* keep */ 24, unit: "mm" },
    count: { type: "int", default: 24 },
});
export default design(params, ({spacing,count}) => (
    <part id="plate"><box id="base" size={[24,40,5]} />
      <hole id="seed" d={4} /><linearPattern id="grid" seed="seed" count={count} dx={spacing} step2={[0, spacing, 0]} />
    </part>
));"#;

    #[test]
    fn controls_follow_the_identity_and_only_replace_the_literal_span() {
        let mut text = PLATE.replace('\n', "\r\n");
        let original = text.clone();
        let mut form = Form::parse(&text).unwrap();
        assert!(!form.set(&mut text, "spacing", 5.0));
        assert!(form.set(&mut text, "pitch", 8.125));
        assert_eq!(text, original.replace("*/ 24", "*/ 8.125"));
        assert!(!form.set(&mut text, "count", 1.5));
        assert!(form.set(&mut text, "count", 3.0));
        assert_eq!(text, original.replace("*/ 24", "*/ 8.125").replace("\"int\", default: 24", "\"int\", default: 3"));
        text.insert_str(0, "// edited by hand\n");
        assert!(!form.set(&mut text, "pitch", 11.0));
    }

    #[test]
    fn long_comments_preserve_plate_source_and_spans() {
        let note = "! ~ ? ( [ { < = + - ".repeat(4096);
        let mut text = format!("/*{note}*/\n{PLATE}");
        let expected = text.replace("*/ 24", "*/ 37");
        let mut form = Form::parse(&text).unwrap();
        assert!(form.set(&mut text, "pitch", 37.0));
        assert_eq!(text, expected);
        let (range, _) = form.plate.unwrap().diameter.unwrap();
        assert_eq!(&text[range], "4");
    }

    #[test]
    fn spans_follow_the_seed_and_reject_ambiguous_targets() {
        let mut text = PLATE.to_owned();
        let mut form = Form::parse(&text).unwrap();
        assert!(form.set(&mut text, "pitch", 1234.25));
        let plate = form.plate.unwrap();
        let (range, _) = plate.diameter.unwrap();
        assert_eq!(&text[range], "4");
        assert_eq!(&text[plate.tags[1].1.clone()], r#"<hole id="seed" d={4} />"#);
        for source in [
            PLATE.replace(r#"seed="seed""#, r#"seed="unknown""#),
            PLATE.replace(r#"id="base""#, r#"id="seed""#),
            PLATE.replace("d={4}", "d={4+1}"),
            PLATE.replace("d={4}", "d={4} d={6}"),
        ] {
            assert!(Form::parse(&source).is_none_or(|f| f.plate.is_none()));
        }
    }

    #[test]
    fn refuse_ambiguous_or_computed_parameter_sources() {
        for bad in [
            PLATE.replace("*/ 24", "*/ 23 + 1"),
            PLATE.replace("*/ 24", "*/ 24, default: 8"),
            PLATE.replace("spacing:", "[spacing]:"),
            PLATE.replace("id: \"pitch\"", "id: \"count\""),
            PLATE.replace("dimensions({", "dimensions({ ...extra,"),
            PLATE.replace("from \"solidcraft\"", "from \"untrusted\""),
            PLATE.replace("dimensions({", "other({"),
            PLATE.replace("export const", "run(); export const"),
        ] {
            assert!(Form::parse(&bad).is_none(), "{bad}");
        }
    }
}
