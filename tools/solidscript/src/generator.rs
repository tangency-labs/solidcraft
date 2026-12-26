//! Bounded point generation for source previews. Evaluation reads prior
//! declarations in lexical scope. No code, file or geometry execution.
use crate::{
    Argument, ExprId, ExprKind, Item, Kind, SourceFile, parse_file, split_quantity,
    syntax::{binder, instance, named, spelling},
};
use std::{collections::HashMap, rc::Rc};

const MAX_POINTS: usize = 4096;
const MAX_WORK: usize = 131072;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    pub index: usize,
    /// Local coordinates in millimetres before applying an override.
    pub generated: Vec<f64>,
    pub offset: Option<Vec<f64>>,
    pub position: Vec<f64>,
}

#[derive(Clone)]
enum Value {
    // Preview arithmetic tracks powers of length. Other dimensions fail closed.
    Number(f64, i8),
    Angle(f64), // radians
    List(Rc<[Value]>),
}

fn finite(x: f64) -> Result<f64> {
    x.is_finite().then_some(x).ok_or("non-finite result")
}

impl Value {
    fn number(&self) -> Result<(f64, i8)> {
        if let Self::Number(x, d) = self { Ok((*x, *d)) } else { Err("expected a number") }
    }
    fn angle(&self) -> Result<f64> {
        match self {
            Self::Angle(r) => Ok(*r),
            Self::Number(0., 0) => Ok(0.),
            _ => Err("expected an angle or zero"),
        }
    }
    fn xy(x: f64, y: f64) -> Result<Self> {
        Ok(Self::List(vec![Self::Number(finite(x)?, 1), Self::Number(finite(y)?, 1)].into()))
    }
    fn length(&self) -> Result<f64> {
        match self.number()? {
            (n, 1) => Ok(n),
            (0.0, 0) => Ok(0.0),
            _ => Err("expected length or zero"),
        }
    }
    fn integer(&self, min: usize) -> Result<usize> {
        let (x, dim) = self.number()?;
        if dim != 0 || x.fract() != 0.0 || x < min as f64 || x > MAX_POINTS as f64 {
            return Err("expected a bounded whole number");
        }
        Ok(x as usize)
    }
    fn point(&self) -> Result<Vec<f64>> {
        let Self::List(coords) = self else { return Err("expected a point") };
        if !matches!(coords.len(), 2 | 3) {
            return Err("expected two or three coordinates");
        }
        coords.iter().map(Value::length).collect()
    }
}

type Locals<'a> = [(&'a str, Value)];

pub(super) struct Evaluator<'a> {
    file: &'a SourceFile,
    source: &'a str,
    // The offset limit keeps a formula bound to its definition site even
    // if the caller has a parameter or plot index with the same spelling.
    bindings: HashMap<&'a str, Vec<(usize, ExprId)>>,
    remaining: usize,
}

fn literal(s: &str) -> Result<Value> {
    let (text, unit) = split_quantity(s).ok_or("expected a numeric literal")?;
    let n = finite(text.parse().map_err(|_| "invalid number")?)?;
    let scale = match unit {
        "" => return Ok(Value::Number(n, 0)),
        "mm" => 1.0,
        "cm" => 10.0,
        "m" => 1000.0,
        "in" | "inch" => 25.4,
        "deg" => return Ok(Value::Angle(n.to_radians())),
        "rad" => return Ok(Value::Angle(n)),
        "ft" => 304.8,
        _ => return Err("point preview supports scalars, angles and lengths"),
    };
    Ok(Value::Number(finite(n * scale)?, 1))
}

fn arithmetic(a: &Value, op: &str, b: &Value) -> Result<Value> {
    let (x, u) = a.number()?;
    let (y, v) = b.number()?;
    let (n, d) = match op {
        "+" if u == v => (x + y, u),
        "-" if u == v => (x - y, u),
        "*" => (x * y, u.checked_add(v).ok_or("dimension overflow")?),
        "/" if y == 0.0 => return Err("division by zero"),
        "/" => (x / y, u.checked_sub(v).ok_or("dimension overflow")?),
        _ => return Err("unsupported operator or incompatible units"),
    };
    Ok(Value::Number(finite(n)?, d))
}

impl<'a> Evaluator<'a> {
    pub(super) fn new(source: &'a str, file: &'a SourceFile) -> Self {
        Self { source, file, bindings: HashMap::new(), remaining: MAX_WORK }
    }
    pub(super) fn bind(&mut self, item: &'a Item) {
        if let Some(id) = item.values.first()
            && matches!(item.kind, Kind::Param | Kind::Let)
        {
            self.bindings.entry(&item.name).or_default().push((item.span.end, *id));
        }
    }
    /// Use the very same bounds and units for the native replay plan and point previews.
    pub(super) fn length(&mut self, id: ExprId) -> Result<f64> {
        self.eval(id, &[], 0)?.length()
    }

    pub(super) fn validate_value(&mut self, id: ExprId) -> Result<()> {
        self.eval(id, &[], 0).map(|_| ())
    }

    pub(super) fn xy_points(&mut self, id: ExprId) -> Result<Vec<[f64; 2]>> {
        let values = self.eval(id, &[], 0)?;
        let Value::List(items) = &values else { return Err("expected a point or list of points") };
        let xy = |p: &Value| p.point()?.try_into().map_err(|_| "expected a two-dimensional point");
        match items.first() {
            Some(Value::List(_)) => {
                self.spend(items.len())?;
                items.iter().map(xy).collect()
            }
            Some(_) => Ok(vec![xy(&values)?]),
            None => Err("empty point set"),
        }
    }

    fn bound(&self, name: &str, at: usize) -> Option<ExprId> {
        self.bindings.get(name)?.iter().rev().find(|(end, _)| *end <= at).map(|(_, id)| *id)
    }
    fn spend(&mut self, n: usize) -> Result<()> {
        self.remaining = self.remaining.checked_sub(n).ok_or("generator work limit exceeded")?;
        Ok(())
    }
    fn eval(&mut self, id: ExprId, env: &Locals<'a>, depth: usize) -> Result<Value> {
        if depth >= 48 {
            return Err("generator nesting exceeds 48");
        }
        self.spend(1)?;
        let source = self.source;
        let file = self.file;
        let node = file.expressions.get(id).ok_or("missing expression")?;
        let text = spelling(source, file, id);
        let next = depth + 1;
        match &node.kind {
            ExprKind::Name => {
                if let Some((_, value)) = env.iter().rev().find(|(n, _)| *n == text) {
                    return Ok(value.clone());
                }
                let value = self.bound(text, node.span.start).ok_or("expected a prior parameter or let")?;
                self.eval(value, &[], next)
            }
            ExprKind::Number => literal(text),
            ExprKind::Group(inner) => self.eval(*inner, env, next),
            ExprKind::Unary { op, operand } if matches!(op.as_str(), "+" | "-") => {
                let sign = if op == "-" { -1. } else { 1. };
                match self.eval(*operand, env, next)? {
                    Value::Number(x, d) => Ok(Value::Number(sign * x, d)),
                    Value::Angle(r) => Ok(Value::Angle(sign * r)),
                    Value::List(_) => Err("a list cannot have a sign"),
                }
            }
            ExprKind::Binary { left, op, right } => {
                let a = self.eval(*left, env, next)?;
                let b = self.eval(*right, env, next)?;
                arithmetic(&a, op, &b)
            }
            ExprKind::List(ids) => {
                if ids.len() > MAX_POINTS {
                    return Err("list exceeds 4096 elements");
                }
                let values = ids.iter().map(|v| self.eval(*v, env, next)).collect::<Result<Vec<_>>>()?;
                Ok(Value::List(values.into()))
            }
            ExprKind::Index { base, index } => {
                let Value::List(values) = self.eval(*base, env, next)? else { return Err("expected list") };
                let i = self.eval(*index, env, next)?.integer(0)?;
                values.get(i).cloned().ok_or("list index out of bounds")
            }
            ExprKind::Call { callee, args } => {
                let name = spelling(source, file, *callee);
                match name {
                    "sin" | "cos" | "tan" => {
                        let [Argument { label: None, value, .. }] = args.as_slice() else { return Err("expected one angle") };
                        let r = self.eval(*value, env, next)?.angle()?;
                        let x = match name {
                            "sin" => libm::sin(r),
                            "cos" => libm::cos(r),
                            _ => libm::tan(r),
                        };
                        Ok(Value::Number(finite(x)?, 0))
                    }
                    "grid" => self.grid(args, env, next),
                    "plot" | "row" | "linear" | "ring" => self.series(name, args, env, next),
                    "formula" => Err("expected a call of a named formula"),
                    _ => {
                        let binding = self.bound(name, node.span.start).ok_or("unsupported generator call")?;
                        let Some(ExprKind::Call { callee, args: definition }) = file.expressions.get(binding).map(|e| &e.kind) else {
                            return Err("expected a formula");
                        };
                        if spelling(source, file, *callee) != "formula" {
                            return Err("expected a named formula");
                        }
                        let (params, body) = binder("formula", definition).ok_or("invalid formula")?;
                        if params.len() != args.len() || args.iter().any(|a| a.label.is_some()) {
                            return Err("formula needs its positional inputs");
                        }
                        let mut scope = Vec::new();
                        for (p, arg) in params.iter().zip(args) {
                            scope.push((spelling(source, file, p.value), self.eval(arg.value, env, next)?));
                        }
                        self.eval(body, &scope, next)
                    }
                }
            }
            _ => Err("unsupported point expression"),
        }
    }

    fn grid(&mut self, args: &[Argument], env: &Locals<'a>, depth: usize) -> Result<Value> {
        if args.len() != 3 {
            return Err("expected grid(center, count, step)");
        }
        let arg = |n| named(args, n).ok_or("missing grid argument");
        let Value::List(shape) = self.eval(arg("count")?, env, depth)? else { return Err("expected grid counts") };
        let [cols, rows] = shape.as_ref() else { return Err("expected two grid counts") };
        let (cols, rows) = (cols.integer(1)?, rows.integer(1)?);
        let size = cols.checked_mul(rows).filter(|&n| n <= MAX_POINTS).ok_or("grid exceeds 4096 points")?;
        self.spend(size)?;
        let origin = self.eval(arg("center")?, env, depth)?.point()?;
        let pitch = self.eval(arg("step")?, env, depth)?.point()?;
        let ([x, y], [dx, dy]) = (origin.as_slice(), pitch.as_slice()) else { return Err("grid needs 2D center and pitch") };
        if *dx <= 0. || *dy <= 0. {
            return Err("grid steps must be positive");
        }
        let mut out = Vec::with_capacity(size);
        // Keep indexed references consistent with PartUp's column-major grid.
        for col in 0..cols {
            for row in 0..rows {
                out.push(Value::xy(x + (col as f64 - (cols - 1) as f64 / 2.) * dx, y + (row as f64 - (rows - 1) as f64 / 2.) * dy)?);
            }
        }
        Ok(Value::List(out.into()))
    }

    fn series(&mut self, name: &str, args: &[Argument], env: &Locals<'a>, depth: usize) -> Result<Value> {
        let arg = |n| named(args, n).ok_or("missing pattern argument");
        let count = self.eval(arg("count")?, env, depth)?.integer(1)?;
        self.spend(count)?;
        let mut out = Vec::with_capacity(count);
        // Both endpoints participate. A singleton takes the start.
        let t = |i: usize| i as f64 / (count - 1).max(1) as f64;
        let lerp = |a: f64, b: f64, i: usize| {
            if i == 0 {
                Ok(a)
            } else if i + 1 == count {
                Ok(b)
            } else {
                finite(a + (b - a) * t(i))
            }
        };
        match name {
            "plot" => {
                let (lo, u) = self.eval(arg("from")?, env, depth)?.number()?;
                let (hi, v) = self.eval(arg("to")?, env, depth)?.number()?;
                if u != v {
                    return Err("plot endpoints need matching dimensions");
                }
                let idx = args.first().ok_or("missing index")?.value;
                let local = spelling(self.source, self.file, idx);
                let body = arg("at")?;
                let mut scope = env.to_vec();
                for i in 0..count {
                    scope.push((local, Value::Number(lerp(lo, hi, i)?, u)));
                    out.push(self.eval(body, &scope, depth)?);
                    scope.pop();
                }
            }
            "row" if args.len() == 3 => {
                let a = self.eval(arg("from")?, env, depth)?.point()?;
                let b = self.eval(arg("to")?, env, depth)?.point()?;
                if a.len() != b.len() {
                    return Err("row endpoints need matching dimensions");
                }
                for i in 0..count {
                    let coords = a.iter().zip(&b).map(|(&x, &y)| lerp(x, y, i).map(|n| Value::Number(n, 1))).collect::<Result<Vec<_>>>()?;
                    out.push(Value::List(coords.into()));
                }
            }
            "ring" if args.iter().all(|a| matches!(a.label.as_deref(), Some("count" | "center" | "d" | "start" | "step"))) => {
                let center = self.eval(arg("center")?, env, depth)?.point()?;
                let [x, y] = center.as_slice() else { return Err("ring needs a 2D center") };
                let r = self.eval(arg("d")?, env, depth)?.length()? / 2.;
                if r <= 0. {
                    return Err("ring diameter must be positive");
                }
                let mut angle = |label, default| match named(args, label) {
                    Some(id) => self.eval(id, env, depth)?.angle(),
                    None => Ok(default),
                };
                let start = angle("start", 0.)?;
                let step = angle("step", std::f64::consts::TAU / count as f64)?;
                for i in 0..count {
                    let (sin, cos) = libm::sincos(finite(start + (i as f64) * step)?);
                    out.push(Value::xy(x + r * cos, y + r * sin)?);
                }
            }
            "linear" if args.len() == 3 => {
                let pitch = self.eval(arg("pitch")?, env, depth)?.length()?;
                if pitch <= 0.0 {
                    return Err("pitch must be positive");
                }
                let center = self.eval(arg("center")?, env, depth)?.point()?;
                let [x, y] = center.as_slice() else { return Err("linear needs a 2D center") };
                for i in 0..count {
                    let dx = (i as f64 - (count - 1) as f64 / 2.0) * pitch;
                    out.push(Value::xy(x + dx, *y)?);
                }
            }
            _ => return Err("unknown pattern arguments"),
        }
        Ok(Value::List(out.into()))
    }
}

fn generator(source: &str, file: &SourceFile, item: &Item) -> Result<ExprId> {
    match (item.kind, item.values.as_slice()) {
        (Kind::Pattern, [_, at]) => Ok(*at),
        (Kind::Pattern, [at]) if !item.children.is_empty() => Ok(*at),
        (Kind::Let, [id]) => Ok(*id),
        (Kind::Feature | Kind::Entity, [id]) => {
            let Some(ExprKind::Call { callee, args }) = file.expressions.get(*id).map(|e| &e.kind) else {
                return Err("expected a pattern or hole call");
            };
            if !matches!(spelling(source, file, *callee), "hole" | "solid.hole") {
                return Err("station edits require a hole or pattern");
            }
            named(args, "at").or_else(|| args.get(1).filter(|a| a.label.is_none()).map(|a| a.value)).ok_or("missing hole locations")
        }
        _ => Err("expected a point list, pattern or hole"),
    }
}

impl<'a> Evaluator<'a> {
    fn resolve(&mut self, item: &Item, overrides: &[(usize, ExprId)]) -> Result<Vec<Station>> {
        let root = generator(self.source, self.file, item)?;
        let Value::List(list) = self.eval(root, &[], 0)? else { return Err("expected a list of points") };
        if list.is_empty() {
            return Err("empty point set");
        }
        self.spend(list.len())?;
        let mut stations = list
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let generated = value.point()?;
                Ok(Station { index, position: generated.clone(), generated, offset: None })
            })
            .collect::<Result<Vec<_>>>()?;
        if stations.windows(2).any(|s| s[0].generated.len() != s[1].generated.len()) {
            return Err("all points must have the same dimension");
        }
        for &(index, expr) in overrides {
            let slot = stations.get_mut(index).ok_or("override lost its station. Remove or retarget the override before reducing the count")?;
            let vector = self.eval(expr, &[], 0)?.point()?;
            if vector.len() != slot.generated.len() {
                return Err("offset and point must have the same dimension");
            }
            for (coord, by) in slot.position.iter_mut().zip(&vector) {
                *coord = finite(*coord + by)?;
            }
            slot.offset = Some(vector);
        }
        Ok(stations)
    }

    fn verify_scope(&mut self, items: &'a [Item]) -> std::result::Result<(), crate::Error> {
        let mut by_owner = HashMap::new();
        for item in items {
            self.bind(item);
            if item.kind == Kind::InstanceOverride
                && let Some((name, index, offset)) = instance(self.source, self.file, item)
            {
                by_owner.entry(name).or_insert_with(Vec::new).push((index, offset));
            }
        }
        for item in items {
            if let Some(overrides) = by_owner.get(item.name.as_str()) {
                self.resolve(item, overrides).map_err(|e| crate::at(self.source, item.span.start, e))?;
            }
            if !item.children.is_empty() {
                self.verify_scope(&item.children)?;
            }
        }
        for item in items {
            if matches!(item.kind, Kind::Param | Kind::Let)
                && let Some(stack) = self.bindings.get_mut(item.name.as_str())
            {
                stack.pop();
            }
        }
        Ok(())
    }
}

pub(super) fn validate(source: &str, file: &SourceFile) -> std::result::Result<(), crate::Error> {
    let mut eval = Evaluator::new(source, file);
    for def in &file.definitions {
        eval.verify_scope(&def.items)?;
    }
    Ok(())
}

/// Match a declaration, never an occurrence alias. The declaration owning an
/// override sits in the same lexical block as the override itself.
pub(crate) fn find<'a>(source: &str, file: &'a SourceFile, path: &str) -> Result<(&'a Item, &'a [Item])> {
    if file.has_stubs() {
        return Err("unsupported definitions in source");
    }
    let (def, mut rest) =
        file.definitions.iter().find_map(|d| path.strip_prefix(&d.name)?.strip_prefix('.').map(|s| (d, s))).ok_or("expected Definition.binding")?;
    let mut items = def.items.as_slice();
    while let Some((parent, tail)) = rest.split_once('.') {
        let owner = items.iter().find(|i| i.name == parent && !i.children.is_empty()).ok_or("missing owner")?;
        items = &owner.children;
        rest = tail;
    }
    let item = items.iter().find(|i| !i.name.is_empty() && i.name == rest).ok_or("missing binding")?;
    generator(source, file, item)?;
    Ok((item, items))
}

/// Evaluate a single named point generator without lowering it to geometry.
/// Only dependencies of the selected item and its overrides are evaluated.
pub fn points(source: &str, path: &str) -> std::result::Result<Vec<Station>, String> {
    let file = parse_file(source).map_err(|e| e.to_string())?;
    let (item, items) = find(source, &file, path)?;
    let mut eval = Evaluator::new(source, &file);
    let mut bindings = &file.definitions.iter().find(|d| d.span.contains(&item.span.start)).ok_or("missing definition")?.items;
    loop {
        let mut next = None;
        for entry in bindings {
            eval.bind(entry);
            if entry.span.contains(&item.span.start) && entry.span != item.span {
                next = Some(&entry.children);
            }
        }
        if let Some(inner) = next {
            bindings = inner;
        } else {
            break;
        }
    }
    let offsets: Vec<_> = items
        .iter()
        .filter(|i| i.kind == Kind::InstanceOverride)
        .filter_map(|i| instance(source, &file, i))
        .filter(|(n, _, _)| *n == item.name)
        .map(|(_, i, v)| (i, v))
        .collect();
    eval.resolve(item, &offsets).map_err(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        edit::{set_literal, set_offset},
        rename::rename,
    };

    const EXAMPLE: &str = include_str!("../../../docs/solidscript/examples/stations.solid");

    #[test]
    fn pitches_move_edited_members_and_count_edits_cannot_orphan_them() {
        let before = points(EXAMPLE, "Strip.holes").unwrap();
        assert_eq!(before[3].generated, [16.0, 0.0]);
        assert_eq!(before[3].position, [18.0, 0.0]);
        let mut src = set_literal(EXAMPLE, EXAMPLE, "Strip.pitch", "25").unwrap();
        src = rename(&src, &src, "Strip.holes", "bores").unwrap();
        src = rename(&src, &src, "Strip.station", "locate").unwrap();
        assert!(src.contains("at: locate(i)"));
        assert!(src.contains("override bores[3]"));
        let after = points(&src, "Strip.bores").unwrap();
        assert_eq!(after[3].position, [27.0, 0.0]);
        assert_eq!(after[4].position, [50.0, 0.0]);
        assert!(set_literal(&src, &src, "Strip.count", "3").unwrap_err().to_string().contains("lost its station"));
        let cleared = set_offset(&src, &src, "Strip.bores[3]", None).unwrap();
        assert!(set_literal(&cleared, &cleared, "Strip.count", "3").is_ok());
    }

    #[test]
    fn local_names_shadow_only_the_body_and_renames_avoid_capture() {
        let src = "solidscript 1\npart A {
            param i = 2
            param delta = 2cm
            let locate = formula(i, is: [delta * i, 0])
            let pts = plot(i, from: i, to: 4, count: 3, at: locate(i))
            holes = hole(stock.top, at: pts, d: 2mm)
        }";
        let changed = rename(src, src, "A.i", "first").unwrap();
        assert_eq!(changed, src.replace("param i", "param first").replace("from: i", "from: first"));
        assert!(rename(src, src, "A.delta", "i").is_err());
        assert_eq!(points(&changed, "A.holes").unwrap()[1].position, [60.0, 0.0]);
        let free = src.replace("param i = 2", "param first = 2").replace("from: i", "from: first");
        assert!(rename(&free, &free, "A.delta", "i").is_err());
        let case = free.replace("formula(i, is: [delta * i, 0])", "formula(v, is: [delta * v, first * 1mm])");
        assert_eq!(points(&case, "A.holes").unwrap()[2].position, [80., 2.]);
    }

    #[test]
    fn a_plot_index_does_not_hide_the_formula_it_calls() {
        let before = "solidscript 1\npart Bar {
            let mk=formula(i, is:[i*2mm,0])
            let holes=plot(mk,from:0,to:2,count:3,at:mk(mk))
        }";
        let after = rename(before, before, "Bar.mk", "pt").unwrap();
        assert_eq!(after, before.replace("let mk=", "let pt=").replace("at:mk(mk)", "at:pt(mk)"));
        assert_eq!(points(before, "Bar.holes").unwrap(), points(&after, "Bar.holes").unwrap());
        assert_eq!(rename(&after, &after, "Bar.pt", "mk").unwrap(), before);
    }

    #[test]
    fn nested_plot_keeps_each_scope_and_honors_the_work_budget() {
        let src = "solidscript 1\npart P {
          let grid=plot(y,from:0,to:3,count:4,at:plot(x,from:0,to:2,count:3,at:[x * 1mm,y * 2mm]))
          let row2=grid[2]
        }";
        let row = points(src, "P.row2").unwrap();
        assert_eq!(row[2].position, [2., 4.]);
        let excessive = src.replace("count:4", "count:4096").replace("count:3", "count:4096");
        assert!(points(&excessive, "P.row2").unwrap_err().contains("work limit"));
        let deep = format!("solidscript 1\npart P {{let row=[[(1{}),0]]}}", "+1mm".repeat(20000));
        assert!(points(&deep, "P.row").unwrap_err().contains("nesting"));
    }

    #[test]
    fn angle_params_drive_positions_without_changing_units() {
        let src = r#"partdown 3
part "Slope" {
    param lean = 45 deg in 0..60 deg
    let rise = 12 mm * tan(lean)
    let ends = [[0,0],[12 mm,rise]]
}"#;
        assert!((points(src, "Slope.ends").unwrap()[1].position[1] - 12.).abs() < 1e-12);
        let edited = set_literal(src, src, "Slope.lean", "0").unwrap();
        assert_eq!(points(&edited, "Slope.ends").unwrap()[1].position, [12., 0.]);
        assert!(points(&src.replace("tan(lean)", "tan(2 mm)"), "Slope.ends").is_err());
    }

    #[test]
    fn grid_spacing_retains_member_order_on_both_axes() {
        let src = include_str!("../../../docs/solidscript/examples/base.part");
        for size in [36, 48, 72] {
            let proposal = set_literal(src, src, "Base plate.span", &size.to_string()).unwrap();
            let pts = points(&proposal, "Base plate.bolts").unwrap();
            let x = f64::from(size) / 2.;
            let expected = [[-x, -10.], [-x, 10.], [x, -10.], [x, 10.]];
            assert_eq!(pts.len(), expected.len());
            for (p, xy) in pts.iter().zip(expected) {
                assert_eq!(p.position, xy);
            }
        }
    }

    #[test]
    fn grid_and_ring_preview_centers_steps_and_bounds() {
        let src = r#"partdown 3
part "Cover" {
    param angle = 90 deg
    let sites = grid(center:[1mm,0], count:[3,2], step:[10mm,4mm])
    let bolts = ring(center:[1mm,0], d:2 inch, count:4, start:angle, step:-90 deg)
}"#;
        let grid = points(src, "Cover.sites").unwrap();
        assert_eq!(grid.len(), 6);
        assert_eq!(grid[0].position, [-9., -2.]);
        assert_eq!(grid[3].position, [1., 2.]);
        let ring = points(src, "Cover.bolts").unwrap();
        assert_eq!(ring.len(), 4);
        assert!((ring[0].position[0] - 1.).abs() < 1e-12);
        assert_eq!(ring[0].position[1], 25.4);
        assert_eq!(ring[1].position, [26.4, 0.]);
        let default = points(&src.replace(", start:angle, step:-90 deg", ""), "Cover.bolts").unwrap();
        assert_eq!(default[1].position, ring[0].position);
        for replacement in ["[64,65]", "[0,2]", "[2,1.2]"] {
            assert!(points(&src.replace("[3,2]", replacement), "Cover.sites").is_err());
        }
        for replacement in ["1mm", "90", "[4,5]", "0,other:0"] {
            assert!(points(&src.replace("-90 deg", replacement), "Cover.bolts").is_err());
        }
    }

    #[test]
    fn patterns_preview_inside_sketch_and_assembly() {
        let src = "solidscript 1
part Base {
    param pitch = 1in
    sketch plan on XY {
        holes = pattern circle(d:3mm) at linear(count:3, pitch:pitch, center:[0,0])
        override holes[0] {offset=[3mm,1mm]}
    }
}
assembly Drive {
    rollers = pattern Base() at row(from:[0,0,0], to:[100mm,8mm,0], count:3)
    override rollers[1] {offset=[0,0,2mm]}
}";
        assert_eq!(points(src, "Base.plan.holes").unwrap()[0].position, [-22.4, 1.]);
        assert_eq!(points(src, "Drive.rollers").unwrap()[1].position, [50., 4., 2.]);
        assert!(parse_file(&src.replace("[0,0,2mm]", "[0,2mm]")).is_err());
    }

    #[test]
    fn overrides_never_flatten_a_formula_or_discard_trivia() {
        for src in [
            "solidscript 1\npart A { h=hole(stock.top,at:[[0,0]],d:2mm) }",
            "solidscript 1\r\npart A {\r\n  h=hole(stock.top,at:[[0,0]],d:2mm) // ✨\r\n}\r\n",
        ] {
            let edited = set_offset(src, src, "A.h[0]", Some("[2mm,3mm]")).unwrap();
            let moved = set_offset(&edited, &edited, "A.h[0]", Some("[-0.5cm,2mm]")).unwrap();
            assert_eq!(points(&moved, "A.h").unwrap()[0].position, [-5., 2.]);
            assert_eq!(set_offset(&moved, &moved, "A.h[0]", None).unwrap(), src);
            assert!(set_offset(src, &moved, "A.h[0]", None).is_err());
            let computed = edited.replace("2mm, 3mm", "1mm+1mm, 3mm");
            assert!(set_offset(&computed, &computed, "A.h[0]", Some("[0,0]")).is_err());
            assert!(parse_file(&edited.replace("override h[0]", "override h[0]{offset=[0,0]};override h[0]")).is_err());
            for bad in ["[1,2]", "[1mm]", "[1mm,2mm,3mm]", "[4mm,0]; extra()", "[9e999mm,0]", "[0,0]\n}"] {
                assert!(set_offset(src, src, "A.h[0]", Some(bad)).is_err(), "{bad}");
            }
        }
    }

    #[test]
    fn refuses_unsupported_values_and_unbounded_expressions() {
        for change in ["0", "-1", "2.5", "4097", "1mm", "1/0", "1e999", "count"] {
            let bad = EXAMPLE.replace("count = 5", &format!("count = {change}"));
            assert!(parse_file(&bad).is_err(), "{change}");
        }
        for (from, to) in [
            ("formula(k,", "formula(k,k,"),
            ("station(i)", "station(i,i)"),
            ("station(i)", "station()"),
            ("pitch, 0mm", "pitch + 1, 0mm"),
            ("plot(i,", "plot(1,"),
            ("from: 0", "from: 0mm"),
            ("offset = [2mm, 0mm]", "scale = 2"),
            ("holes[3]", "holes[1+2]"),
            ("holes[3]", "missing[0]"),
            ("count: count", "other: count"),
        ] {
            assert!(parse_file(&EXAMPLE.replace(from, to)).is_err(), "{to}");
        }
    }
}
