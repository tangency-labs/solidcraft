//! Inert, byte-indexed editing for the approved two-component hinge.
//! Only explicit local box descriptors and two built-ins supply joint frames. This module never
//! reads a design, runs source, or resolves paths.
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Endpoint {
    pub occurrence: String,
    pub descriptor: Descriptor,
    pub port: String,
    pub typed: bool,
    symbol: Option<String>,
    source_alias: String,
    port_span: Range<usize>,
    value_span: Range<usize>,
    bind_at: usize,
}

#[derive(Debug)]
pub struct Index {
    pub joint: String,
    pub ends: [Endpoint; 2],
    pub angle: String,
    pub default: f64,
    angle_span: Range<usize>,
    source: String,
    names: BTreeSet<String>,
    helper: Option<String>,
    import_at: usize,
    declare_at: usize,
}

fn span(item: &impl GetSpan) -> Range<usize> {
    item.span().start as usize..item.span().end as usize
}

fn identifier(s: &str) -> bool {
    s.bytes().enumerate().all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || b == b'$' || i > 0 && b.is_ascii_digit())
        && !s.is_empty()
        && !matches!(s, "constructor" | "prototype" | "__proto__")
}

fn tag(node: &JSXElement<'_>, name: &str) -> bool {
    matches!(&node.opening_element.name,JSXElementName::Identifier(n) if n.name.as_str()==name) && node.opening_element.type_arguments.is_none()
}

type Attrs<'a> = BTreeMap<&'a str, &'a JSXAttribute<'a>>;
fn attrs<'a>(node: &'a JSXElement<'a>, allowed: &[&str]) -> Option<Attrs<'a>> {
    let mut map = BTreeMap::new();
    for item in &node.opening_element.attributes {
        let JSXAttributeItem::Attribute(a) = item else { return None };
        let JSXAttributeName::Identifier(key) = &a.name else { return None };
        let k = key.name.as_str();
        if !allowed.contains(&k) || map.insert(k, a.as_ref()).is_some() {
            return None;
        }
    }
    Some(map)
}

fn attr_id<'a>(a: &'a JSXAttribute<'a>) -> Option<&'a str> {
    let JSXAttributeValue::ExpressionContainer(v) = a.value.as_ref()? else { return None };
    let Expression::Identifier(id) = v.expression.as_expression()? else { return None };
    Some(id.name.as_str())
}

fn id(a: &Attrs<'_>) -> Option<String> {
    let JSXAttributeValue::StringLiteral(s) = a.get("id")?.value.as_ref()? else { return None };
    let name = s.value.as_str()?;
    (name.split('-').all(|piece| !piece.is_empty() && piece.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$'))
        && !matches!(name, "constructor" | "prototype" | "__proto__"))
    .then(|| name.to_owned())
}

fn declaration<'a>(v: &'a VariableDeclaration<'a>) -> Option<(&'a str, &'a CallExpression<'a>)> {
    let [d] = v.declarations.as_slice() else { return None };
    let BindingPattern::BindingIdentifier(name) = &d.id else { return None };
    let Expression::CallExpression(call) = d.init.as_ref()? else { return None };
    (v.kind == VariableDeclarationKind::Const && !v.declare && !call.optional && call.type_arguments.is_none()).then_some((name.name.as_str(), call))
}

fn callee<'a>(call: &'a CallExpression<'a>) -> Option<&'a str> {
    let Expression::Identifier(f) = &call.callee else { return None };
    Some(f.name.as_str())
}

fn single_object<'a>(obj: &'a ObjectExpression<'a>) -> Option<BTreeMap<&'a str, &'a Expression<'a>>> {
    let mut result = BTreeMap::new();
    for p in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else { return None };
        let PropertyKey::StaticIdentifier(k) = &p.key else { return None };
        if p.shorthand || result.insert(k.name.as_str(), &p.value).is_some() {
            return None;
        }
    }
    Some(result)
}

fn degree_param<'a>(call: &'a CallExpression<'a>) -> Option<(&'a str, f64, Range<usize>)> {
    let [Argument::ObjectExpression(schema)] = call.arguments.as_slice() else { return None };
    let mut schema = single_object(schema)?;
    if schema.len() != 1 {
        return None;
    }
    let (name, Expression::ObjectExpression(spec)) = schema.pop_first()? else { return None };
    let mut spec = single_object(spec)?;
    let Expression::NumericLiteral(n) = spec.remove("default")? else { return None };
    for (key, expected) in [("type", "number"), ("unit", "deg")] {
        let Expression::StringLiteral(s) = spec.remove(key)? else { return None };
        if s.value.as_str() != Some(expected) {
            return None;
        }
    }
    if !spec.is_empty() || !n.value.is_finite() {
        return None;
    }
    Some((name, n.value, span(n.as_ref())))
}

#[derive(Clone, Debug)]
pub struct Descriptor {
    pub name: String,
    pub corner: [f64; 3],
    pub size: [f64; 3],
    pub frames: BTreeMap<String, Frame>,
}

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub point: [f64; 3],
    pub x: [f64; 3],
    pub z: [f64; 3],
}
fn built_in(name: &str) -> Option<Descriptor> {
    let (corner, size, frames) = match name {
        "Pelvis" => ([-20., -8., 0.], [40., 16., 6.], BTreeMap::from([("leftMount".into(), [-14., 0., 6.]), ("rightMount".into(), [14., 0., 6.])])),
        "Leg" => ([-5., -37., 0.], [10., 42., 4.], BTreeMap::from([("hip".into(), [0., 0., 0.])])),
        _ => return None,
    };
    let frames = frames.into_iter().map(|(k, point)| (k, Frame { point, x: [1., 0., 0.], z: [0., 0., 1.] })).collect();
    Some(Descriptor { name: name.into(), corner, size, frames })
}

fn number(e: &Expression<'_>) -> Option<f64> {
    let n = match e {
        Expression::NumericLiteral(n) => n.value,
        Expression::UnaryExpression(u) if u.operator.as_str() == "-" => {
            let Expression::NumericLiteral(n) = &u.argument else { return None };
            -n.value
        }
        _ => return None,
    };
    (n.abs() <= 1e6).then_some(n)
}

fn vec3(e: &Expression<'_>) -> Option<[f64; 3]> {
    let Expression::ArrayExpression(a) = e else { return None };
    let [a, b, c] = a.elements.as_slice() else { return None };
    Some([number(a.as_expression()?)?, number(b.as_expression()?)?, number(c.as_expression()?)?])
}

fn literal_descriptor(call: &CallExpression<'_>) -> Option<Descriptor> {
    let [Argument::ObjectExpression(obj)] = call.arguments.as_slice() else { return None };
    let mut fields = single_object(obj)?;
    let Expression::StringLiteral(name) = fields.remove("name")? else { return None };
    let name = name.value.as_str()?.to_owned();
    let Expression::ObjectExpression(bounds) = fields.remove("box")? else { return None };
    let Expression::ObjectExpression(ports) = fields.remove("ports")? else { return None };
    if !fields.is_empty() || name.trim().is_empty() {
        return None;
    }
    let mut dims = single_object(bounds)?;
    let corner = vec3(dims.remove("corner")?)?;
    let size = [number(dims.remove("length")?)?, number(dims.remove("width")?)?, number(dims.remove("height")?)?];
    if !dims.is_empty() || size.iter().any(|&n| n <= 0.) {
        return None;
    }
    let mut frames = BTreeMap::<String, Frame>::new();
    for (key, entry) in single_object(ports)? {
        let Expression::ObjectExpression(def) = entry else { return None };
        let mut props = single_object(def)?;
        let Expression::StringLiteral(kind) = props.remove("kind")? else { return None };
        match kind.value.as_str()? {
            "face" | "body" => continue,
            "frame" => (),
            _ => return None,
        }
        let point = vec3(props.remove("point")?)?;
        let x = vec3(props.remove("x")?)?;
        let z = vec3(props.remove("z")?)?;
        let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
        if !identifier(key)
            || (dot(x, x) - 1.).abs() > 1e-9
            || (dot(z, z) - 1.).abs() > 1e-9
            || dot(x, z).abs() > 1e-9
            || !props.is_empty()
            || frames.values().any(|p| (0..3).all(|i| (p.point[i] - point[i]).abs() < 1e-6))
        {
            return None;
        }
        frames.insert(key.into(), Frame { point, x, z });
    }
    (1..=8).contains(&frames.len()).then_some(Descriptor { name, corner, size, frames })
}

impl Index {
    pub fn parse(text: &str) -> Option<Self> {
        super::compact_guard::check(text, None).ok()?;
        let alloc = Allocator::default();
        let parsed = Parser::new(&alloc, text, SourceType::tsx()).parse();
        let p = &parsed.program;
        if parsed.diagnostics.errors().next().is_some() || !p.directives.is_empty() || p.hashbang.is_some() {
            return None;
        }
        let mut names = BTreeSet::<String>::new();
        let mut imports = BTreeMap::new();
        let mut catalog = BTreeMap::new();
        let mut helper = None;
        let mut declarations = BTreeMap::new();
        let mut import_at = None;
        let mut param = None;
        let mut model = None;
        for s in &p.body {
            if model.is_some() {
                return None;
            }
            match s {
                Statement::ImportDeclaration(d)
                    if d.source.value == "solidcraft" && !d.import_kind.is_type() && d.with_clause.is_none() && d.phase.is_none() =>
                {
                    for item in d.specifiers.as_ref()? {
                        let ImportDeclarationSpecifier::ImportSpecifier(item) = item else { return None };
                        let name = item.imported.name().as_str();
                        let local = item.local.name.as_str();
                        if item.import_kind.is_type() || !identifier(local) || !names.insert(local.into()) || imports.values().any(|v| *v == name) {
                            return None;
                        }
                        match name {
                            "model" | "defineParams" | "defineComponent" => (),
                            "Pelvis" | "Leg" => {
                                catalog.insert(local, built_in(name)?);
                            }
                            "ref" | "useRef" if helper.is_none() => helper = Some(local.to_owned()),
                            _ => return None,
                        }
                        imports.insert(local, name);
                        import_at.get_or_insert(span(item.as_ref()).start);
                    }
                }
                Statement::ExportDeclaration(d) if param.is_none() => {
                    let Declaration::VariableDeclaration(v) = &d.declaration else { return None };
                    let (key, call) = declaration(v)?;
                    if key != "params" || !names.insert(key.into()) || imports.get(callee(call)?) != Some(&"defineParams") {
                        return None;
                    }
                    let (angle, value, range) = degree_param(call)?;
                    if !identifier(angle) || !names.insert(angle.into()) {
                        return None;
                    }
                    param = Some((angle, value, range));
                }
                Statement::VariableDeclaration(v) => {
                    let (symbol, call) = declaration(v)?;
                    if imports.get(callee(call)?) == Some(&"defineComponent") {
                        if !identifier(symbol) || !names.insert(symbol.into()) {
                            return None;
                        }
                        catalog.insert(symbol, literal_descriptor(call)?);
                        continue;
                    }
                    let [Argument::Identifier(descriptor)] = call.arguments.as_slice() else { return None };
                    if helper.as_deref() != Some(callee(call)?)
                        || !catalog.contains_key(descriptor.name.as_str())
                        || !identifier(symbol)
                        || !names.insert(symbol.into())
                    {
                        return None;
                    }
                    declarations.insert(symbol, descriptor.name.as_str());
                }
                Statement::ExportDefaultDeclaration(d) => {
                    let ExportDefaultDeclarationKind::CallExpression(call) = &d.declaration else { return None };
                    if call.optional || call.type_arguments.is_some() || imports.get(callee(call)?) != Some(&"model") {
                        return None;
                    }
                    let [Argument::Identifier(a), Argument::ArrowFunctionExpression(draw)] = call.arguments.as_slice() else { return None };
                    let [arg] = draw.params.items.as_slice() else { return None };
                    let BindingPattern::ObjectPattern(obj) = &arg.pattern else { return None };
                    let [binding] = obj.properties.as_slice() else { return None };
                    let BindingPattern::BindingIdentifier(var) = &binding.value else { return None };
                    if a.name != "params"
                        || draw.r#async
                        || draw.params.rest.is_some()
                        || obj.rest.is_some()
                        || arg.initializer.is_some()
                        || !binding.shorthand
                        || var.name.as_str() != param.as_ref()?.0
                    {
                        return None;
                    }
                    let Expression::JSXElement(root) = draw.body.as_expression()?.without_parentheses() else { return None };
                    if !tag(root, "assembly") {
                        return None;
                    }
                    model = Some((root, span(d.as_ref()).start));
                }
                _ => return None,
            }
        }
        let (root, declare_at) = model?;
        let (angle, default, angle_span) = param?;
        let mut nodes = Vec::new();
        let mut identities = BTreeSet::new();
        identities.insert(id(&attrs(root, &["id"])?)?);
        for item in &root.children {
            match item {
                JSXChild::Text(s) if s.value.trim().is_empty() => (),
                JSXChild::ExpressionContainer(c) if matches!(c.expression, JSXExpression::EmptyExpression(_)) => (),
                JSXChild::Element(e) if e.children.is_empty() => nodes.push(e),
                _ => return None,
            }
        }
        let [first, second, joint] = nodes.as_slice() else { return None };
        if !tag(joint, "revolute") {
            return None;
        }
        let j = attrs(joint, &["id", "parent", "child", "angle"])?;
        let joint = id(&j)?;
        if !identities.insert(joint.clone()) || attr_id(j.get("angle")?)? != angle {
            return None;
        }
        let mut ends = Vec::new();
        for (node, grounded, side) in [(first, true, "parent"), (second, false, "child")] {
            if !tag(node, "component") {
                return None;
            }
            let a = attrs(node, &["id", "ref", "source", "grounded"])?;
            let occurrence = id(&a)?;
            let source_alias = attr_id(a.get("source")?)?;
            let descriptor = catalog.get(source_alias)?.clone();
            if !identities.insert(occurrence.clone())
                || a.contains_key("grounded") != grounded
                || a.get("grounded").is_some_and(|v| v.value.is_some())
            {
                return None;
            }
            let symbol = if let Some(binding) = a.get("ref") {
                let alias = attr_id(binding)?;
                if declarations.remove(alias)? != source_alias {
                    return None;
                }
                Some(alias.to_owned())
            } else {
                None
            };
            let (port, port_span, value_span, typed) = match j.get(side)?.value.as_ref()? {
                JSXAttributeValue::StringLiteral(s) => {
                    let raw = s.value.as_str()?;
                    let value = span(s.as_ref());
                    let (instance, port) = raw.split_once('.')?;
                    if instance != occurrence || text.get(value.start + 1..value.end - 1)? != raw {
                        return None;
                    }
                    (port, value.end - 1 - port.len()..value.end - 1, value, false)
                }
                JSXAttributeValue::ExpressionContainer(c) => {
                    let Expression::StaticMemberExpression(m) = c.expression.as_expression()? else { return None };
                    let Expression::Identifier(alias) = &m.object else { return None };
                    if m.optional || symbol.as_deref() != Some(alias.name.as_str()) {
                        return None;
                    }
                    (m.property.name.as_str(), span(&m.property), span(c.as_ref()), true)
                }
                _ => return None,
            };
            if !identifier(port) || !descriptor.frames.contains_key(port) || text.get(port_span.clone())? != port {
                return None;
            }
            ends.push(Endpoint {
                occurrence,
                descriptor,
                source_alias: source_alias.into(),
                port: port.into(),
                symbol,
                typed,
                port_span,
                value_span,
                bind_at: span(*a.get("id")?).end,
            });
        }
        if !declarations.is_empty() {
            return None;
        }
        Some(Self {
            joint,
            ends: ends.try_into().ok()?,
            source: text.into(),
            angle: angle.into(),
            default,
            angle_span,
            names,
            helper,
            import_at: import_at?,
            declare_at,
        })
    }

    pub fn angle_edit(&self, base: &str, value: f64) -> Option<String> {
        if base != self.source || !(0.0..=360.0).contains(&value) {
            return None;
        }
        let mut text = base.to_owned();
        text.replace_range(self.angle_span.clone(), &value.to_string());
        Self::parse(&text)?;
        Some(text)
    }

    /// One port token, or an explicit promotion. Never normalize neighboring JSX.
    pub fn edit(&self, base: &str, side: usize, port: &str, promote: bool) -> Option<String> {
        if base != self.source || !identifier(port) {
            return None;
        }
        let e = self.ends.get(side)?;
        if !e.descriptor.frames.contains_key(port) {
            return None;
        }
        let mut text = base.to_owned();
        if !promote || e.typed {
            text.replace_range(e.port_span.clone(), port);
        } else {
            let mut names = self.names.clone();
            let mut fresh = |candidate: &str| {
                let mut s = candidate.to_owned();
                while !names.insert(s.clone()) {
                    s.push_str("Ref")
                }
                s
            };
            let helper = self.helper.clone().unwrap_or_else(|| fresh("ref"));
            let symbol = e.symbol.clone().unwrap_or_else(|| {
                let candidate = format!("{}Ref", e.occurrence.replace('-', "_"));
                fresh(if identifier(&candidate) { &candidate } else { "componentRef" })
            });
            text.replace_range(e.value_span.clone(), &format!("{{{symbol}.{port}}}"));
            if e.symbol.is_none() {
                text.insert_str(e.bind_at, &format!(" ref={{{symbol}}}"));
                let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
                text.insert_str(self.declare_at, &format!("const {symbol} = {helper}({});{nl}", e.source_alias));
                if self.helper.is_none() {
                    let name = if helper == "ref" { "ref, ".to_owned() } else { format!("ref as {helper}, ") };
                    text.insert_str(self.import_at, &name);
                }
            }
        }
        let parsed = Self::parse(&text)?;
        (parsed.ends[side].port == port && parsed.joint == self.joint && (!promote || parsed.ends[side].typed)).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DIRECT: &str = r#"import { defineParams as dims, model as design, Pelvis as Base, Leg } from "solidcraft";
// preserve Ω table.leftMount
export const params = dims({ tilt: { type:"number", default:30, unit:"deg" } });
export default design(params, ({tilt}) => (
 <assembly id="bench">
   <component id="table" source={Base} grounded />
   <component id="arm" source={Leg} />
   <revolute id="hinge" parent='table.leftMount' child="arm.hip" angle={tilt} />
 </assembly>
));"#;

    #[test]
    fn round_trip_preserves_every_other_byte() {
        let source = DIRECT.replace('\n', "\r\n");
        let idx = Index::parse(&source).unwrap();
        assert_eq!(idx.edit(&source, 0, "rightMount", false).unwrap(), source.replace("parent='table.leftMount'", "parent='table.rightMount'"));
        let typed = idx.edit(&source, 0, "leftMount", true).unwrap();
        assert!(typed.contains("const tableRef = ref(Base);\r\n"));
        assert!(typed.contains("parent={tableRef.leftMount}"));
        assert!(typed.contains("child=\"arm.hip\""));
        let aliased = typed
            .replace("tableRef", "stand")
            .replace("ref, ", "ref as bind, ")
            .replace("ref(Base)", "bind(Base)")
            .replace("stand.leftMount", "stand /* keep */ .leftMount");
        let idx = Index::parse(&aliased).unwrap();
        assert_eq!(idx.edit(&aliased, 0, "rightMount", false).unwrap(), aliased.replace(".leftMount}", ".rightMount}"));
        let both = idx.edit(&aliased, 1, "hip", true).unwrap();
        assert!(both.contains("const armRef = bind(Leg);"));
        assert_eq!(both.matches("ref as bind").count(), 1);
        assert!(idx.edit(&both, 0, "rightMount", false).is_none());
        assert!(idx.edit(&aliased, 0, "body", false).is_none());
    }

    #[test]
    fn long_comments_keep_both_joint_reference_styles_editable() {
        let note = "// ! < ( { = + - ? ~\r\n".repeat(2048);
        let source = format!("{note}{DIRECT}");
        let idx = Index::parse(&source).unwrap();
        assert_eq!(idx.angle_edit(&source, 45.0).unwrap(), source.replace("default:30", "default:45"));
        let promoted = idx.edit(&source, 0, "rightMount", true).unwrap();
        assert!(promoted.starts_with(&note));
        let next = Index::parse(&promoted).unwrap();
        assert_eq!(next.edit(&promoted, 0, "leftMount", false).unwrap(), promoted.replace(".rightMount}", ".leftMount}"));
    }

    #[test]
    fn ambiguous_or_effectful_sources_are_not_indexed() {
        for bad in [
            DIRECT.replace("table.leftMount", "arm.leftMount"),
            DIRECT.replace("table.leftMount", "table.top"),
            DIRECT.replace("table.leftMount", "table.body"),
            DIRECT.replace("id=\"arm\"", "id=\"table\""),
            DIRECT.replace("id=\"arm\"", "id=\"arm\" ref={missing}"),
            DIRECT.replace("parent='table.leftMount'", "parent={table[leftMount]}"),
            DIRECT.replace("parent='table.leftMount'", "parent={run()}"),
            DIRECT.replace("source={Base}", "source={Base} source={Leg}"),
            DIRECT.replace("default:30", "default:30+1"),
            DIRECT.replace("Leg }", "Leg as tilt }"),
            DIRECT.replace("export default", "doSomething(); export default"),
        ] {
            assert!(Index::parse(&bad).is_none(), "{bad}")
        }
    }
}
