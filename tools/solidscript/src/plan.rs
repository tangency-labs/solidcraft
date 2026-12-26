//! Project a supported Partdown 3 part into an ordered native construction plan.
//! The source retains all expressions, comments, parameter labels and ranges.
//! A host must not regenerate the source from this evaluated projection.
use crate::{
    Argument, DefinitionKind, Dialect, ExprId, ExprKind, Item, Kind, SourceFile,
    generator::Evaluator,
    parse_file, split_quantity,
    syntax::{named, spelling},
};
use std::collections::HashSet;

/// A rectangle centered on the XY origin, extruded from z=0 towards positive Z.
#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    pub title: String,
    pub sketch: String,
    pub stock: String,
    /// Name and literal as authored, including original units and spacing.
    pub params: Vec<(String, String)>,
    /// X, Y and Z dimensions in millimetres.
    pub size: [f64; 3],
    /// Native expressions for each dimension. Computed values outside the
    /// native arithmetic subset use their evaluated mm value for this revision.
    pub size_expr: [String; 3],
    pub holes: Option<Holes>,
}

/// One set of vertical through-holes in station order.
#[derive(Clone, Debug, PartialEq)]
pub struct Holes {
    pub name: String,
    pub diameter: f64,
    pub diameter_expr: String,
    pub centers: Vec<[f64; 2]>,
    /// Present when a direct grid can stay a native editable pattern.
    pub grid: Option<Grid>,
    /// Name of the optional indexed set of hole axes on the top face.
    pub frame: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub center: [String; 2],
    pub count: [String; 2],
    pub step: [String; 2],
}

struct Reader<'a> {
    text: &'a str,
    file: &'a SourceFile,
    params: HashSet<&'a str>,
    eval: Evaluator<'a>,
}

impl<'a> Reader<'a> {
    fn kind(&self, id: ExprId) -> Option<&'a ExprKind> {
        self.file.expressions.get(id).map(|node| &node.kind)
    }

    fn call(&self, item: &Item, kind: Kind, op: &str) -> Result<&'a [Argument], String> {
        if item.kind == kind
            && let [id] = item.values.as_slice()
            && let Some(ExprKind::Call { callee, args }) = self.kind(*id)
            && spelling(self.text, self.file, *callee) == op
        {
            return Ok(args);
        }
        Err(format!("expected {op}(...) at byte {}", item.span.start))
    }

    /// Only lower the shared arithmetic subset. Keep comments out of native
    /// expressions and avoid ambiguous fractional units such as 3/4 mm.
    fn shared(&self, id: ExprId, depth: usize) -> Option<String> {
        if depth >= 48 {
            return None;
        }
        let text = spelling(self.text, self.file, id);
        let child = |i| self.shared(i, depth + 1);
        match self.kind(id)? {
            ExprKind::Name if self.params.contains(text) => Some(text.to_owned()),
            ExprKind::Number => {
                let (n, unit) = split_quantity(text)?;
                if n.contains('/') {
                    return None;
                }
                Some(if unit.is_empty() { n.to_owned() } else { format!("{n} {unit}") })
            }
            ExprKind::Group(inner) => Some(format!("({})", child(*inner)?)),
            ExprKind::Unary { op, operand } if op == "-" => Some(format!("-({})", child(*operand)?)),
            ExprKind::Binary { left, op, right } if matches!(op.as_str(), "+" | "-" | "*") => {
                Some(format!("({} {op} {})", child(*left)?, child(*right)?))
            }
            _ => None,
        }
    }

    fn dimension(&mut self, id: ExprId) -> Result<(f64, String), String> {
        let mm = self.eval.length(id)?;
        if mm <= 0. {
            return Err("expected a positive length".into());
        }
        let expr = self.shared(id, 0).unwrap_or_else(|| format!("{mm} mm"));
        Ok((mm, expr))
    }

    fn top(&self, id: ExprId, owner: &str) -> bool {
        matches!(self.kind(id), Some(ExprKind::Member { base, member }) if member == "top" && spelling(self.text,self.file,*base) == owner)
    }

    fn grid(&self, id: ExprId) -> Option<Grid> {
        let ExprKind::Call { callee, args } = self.kind(id)? else { return None };
        if spelling(self.text, self.file, *callee) != "grid" {
            return None;
        }
        let pair = |name| {
            let ExprKind::List(elems) = self.kind(named(args, name)?)? else { return None };
            let [a, b] = elems.as_slice() else { return None };
            Some([self.shared(*a, 0)?, self.shared(*b, 0)?])
        };
        let mut center = pair("center")?;
        for value in &mut center {
            if let Some((_, "")) = split_quantity(value) {
                *value = "0 mm".into();
            }
        }
        Some(Grid { center, count: pair("count")?, step: pair("step")? })
    }

    fn holes(&mut self, rest: &[&Item], stock: &str, size: [f64; 3]) -> Result<Option<Holes>, String> {
        let Some((item, rest)) = rest.split_first() else { return Ok(None) };
        let args = self.call(item, Kind::Feature, "hole")?;
        if !matches!(args, [face, _, _] if face.label.is_none() && self.top(face.value,stock)) {
            return Err("expected hole(stock.top, at: points, d: diameter)".into());
        }
        let at = named(args, "at").ok_or("missing hole locations")?;
        let (diameter, diameter_expr) = self.dimension(named(args, "d").ok_or("missing hole diameter")?)?;
        let centers = self.eval.xy_points(at)?;
        if centers.len() > 128 {
            return Err("a native plate supports up to 128 holes".into());
        }
        let grid = self.grid(at);
        for (i, [x, y]) in centers.iter().copied().enumerate() {
            if 2. * x.abs() + diameter >= size[0] || 2. * y.abs() + diameter >= size[1] {
                return Err(format!("{}[{i}] reaches the plate boundary", item.name));
            }
            if centers[..i].iter().any(|[a, b]| libm::hypot(x - a, y - b) <= diameter) {
                return Err(format!("{}[{i}] touches or overlaps another hole", item.name));
            }
        }
        let frame = match rest {
            [] => None,
            [frame] => {
                let args = self.call(frame, Kind::Frame, "axis")?;
                if !matches!(args, [group,face] if group.label.is_none() && spelling(self.text,self.file,group.value)==item.name
                    && face.label.as_deref()==Some("at") && self.top(face.value,stock))
                {
                    return Err("expected axis(holes, at: stock.top)".into());
                }
                Some(frame.name.clone())
            }
            _ => return Err("unsupported statements after holes".into()),
        };
        Ok(Some(Holes { name: item.name.clone(), diameter, diameter_expr, centers, grid, frame }))
    }
}

/// Validate the entire document before returning a plate plan. No partial
/// results are returned for unrecognized operations, checks or annotations.
pub fn plate(source: &str) -> Result<Plate, String> {
    let file = parse_file(source).map_err(|e| e.to_string())?;
    let [part] = file.definitions.as_slice() else { return Err("expected a single Partdown part".into()) };
    if file.dialect != Dialect::Partdown3 || part.kind != DefinitionKind::Part {
        return Err("expected a Partdown 3 part".into());
    }
    let mut r = Reader { text: source, file: &file, params: HashSet::new(), eval: Evaluator::new(source, &file) };
    let mut params = Vec::new();
    let mut operations = Vec::new();
    for item in &part.items {
        match item.kind {
            Kind::Param | Kind::Let => {
                let id = *item.values.first().ok_or("missing binding value")?;
                if matches!(r.kind(id),Some(ExprKind::Call {callee,..}) if spelling(source,&file,*callee)=="formula") {
                    if matches!(item.name.as_str(), "rect" | "extrude" | "hole" | "axis") {
                        return Err("formula shadows a modeling operation".into());
                    }
                } else {
                    r.eval.validate_value(id)?;
                }
                if item.kind == Kind::Param {
                    r.params.insert(&item.name);
                    params.push((item.name.clone(), source.get(item.rhs.clone()).ok_or("invalid parameter span")?.to_owned()));
                }
                r.eval.bind(item);
            }
            Kind::Sketch | Kind::Feature | Kind::Frame => operations.push(item),
            _ => return Err(format!("unsupported {:?} at byte {}", item.kind, item.span.start)),
        }
    }
    let [sketch, stock, rest @ ..] = operations.as_slice() else { return Err("expected a sketch and extrusion".into()) };
    if sketch.kind != Kind::Sketch || !matches!(sketch.values.as_slice(), [plane] if spelling(source,&file,*plane)=="xy") {
        return Err("expected a sketch on xy".into());
    }
    let [outline] = sketch.children.as_slice() else { return Err("expected a single rectangle".into()) };
    let [x, y] = r.call(outline, Kind::Entity, "rect")? else { return Err("expected rect(width, height)".into()) };
    let [profile, z] = r.call(stock, Kind::Feature, "extrude")? else { return Err("expected extrude(sketch, depth)".into()) };
    if [x, y, profile, z].iter().any(|arg| arg.label.is_some()) || spelling(source, &file, profile.value) != sketch.name {
        return Err("expected positional rectangle dimensions and extrusion of the named sketch".into());
    }
    let (width, w) = r.dimension(x.value)?;
    let (height, h) = r.dimension(y.value)?;
    let (thickness, t) = r.dimension(z.value)?;
    let size = [width, height, thickness];
    let holes = r.holes(rest, &stock.name, size)?;
    Ok(Plate { title: part.name.clone(), sketch: sketch.name.clone(), stock: stock.name.clone(), params, size, size_expr: [w, h, t], holes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::set_literal;

    const BASE: &str = include_str!("../../../docs/solidscript/examples/base.part");
    const STRIP: &str = include_str!("../../../docs/solidscript/examples/strip.part");

    #[test]
    fn grid_retains_drivers_and_axis_order() {
        let model = plate(BASE).unwrap();
        assert_eq!(model.title, "Base plate");
        assert_eq!(model.size, [90., 40., 6.]);
        assert_eq!(model.params, [("span".into(), "48 mm".into()), ("bore".into(), "5 mm".into())]);
        let holes = model.holes.unwrap();
        assert_eq!(holes.frame.as_deref(), Some("mount"));
        assert_eq!(holes.centers, [[-24., -10.], [-24., 10.], [24., -10.], [24., 10.]]);
        assert_eq!(holes.diameter_expr, "bore");
        let grid = holes.grid.unwrap();
        assert_eq!(grid.center, ["0 mm", "0 mm"]);
        assert_eq!(grid.step, ["span", "20 mm"]);
        assert_eq!(grid.count, ["2", "2"]);
        let edited = set_literal(BASE, BASE, "span", "56").unwrap();
        assert_eq!(plate(&edited).unwrap().holes.unwrap().centers[0], [-28., -10.]);
    }

    #[test]
    fn plotted_formula_is_evaluated_in_its_original_scope() {
        let holes = plate(STRIP).unwrap().holes.unwrap();
        assert!(holes.grid.is_none());
        assert_eq!(holes.centers, [[-32., 0.], [-16., 0.], [0., 0.], [16., 0.], [32., 0.]]);
        let edited = set_literal(STRIP, STRIP, "count", "4").unwrap();
        let edited = set_literal(&edited, &edited, "pitch", "20").unwrap();
        assert_eq!(plate(&edited).unwrap().holes.unwrap().centers, [[-30., 0.], [-10., 0.], [10., 0.], [30., 0.]]);
    }

    #[test]
    fn dimensions_are_positive_lengths_and_keep_native_arithmetic() {
        let text = r#"partdown 3
part "Simple" {
    param width = 2cm
    let half = width / 2
    sketch section on xy { face = rect(width + 5mm, half) }
    block = extrude(section, 1 inch)
}"#;
        let plan = plate(text).unwrap();
        assert!(plan.holes.is_none());
        assert_eq!(plan.size, [25., 10., 25.4]);
        assert_eq!(plan.size_expr, ["(width + 5 mm)", "10 mm", "1 inch"]);
        assert_eq!(plate(&text.replace("1 inch", "3/4 mm")).unwrap().size_expr[2], "0.75 mm");
        for bad in ["0", "7", "-2 mm", "1/0", "1 deg", "unknown"] {
            assert!(plate(&text.replace("1 inch", bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn reject_extra_effects_and_invalid_holes() {
        for (old, new) in [
            ("on xy", "on yz"),
            ("on xy", "on xy at [1 mm, 0, 0]"),
            ("rect(90 mm, 40 mm)", "rect(90 mm, 40 mm, corner: 1 mm)"),
            ("extrude(plan", "extrude(other"),
            ("stock.top", "stock.bottom"),
            ("d: bore", "d: bore, depth: 2 mm"),
            ("axis(bolts", "axis(unknown"),
            ("[2, 2]", "[3, 2]"),
            ("[2, 2]", "[13, 10]"),
            ("[span, 20 mm]", "[span, 5 mm]"),
            ("frame mount", "check min_wall >= 4 mm\n frame mount"),
            ("frame mount", "material \"Steel\"\n frame mount"),
            ("frame mount", "let mystery = unsupported()\n frame mount"),
            ("frame mount", "chamfered = chamfer(stock,1 mm)\n frame mount"),
        ] {
            assert!(plate(&BASE.replace(old, new)).is_err(), "{new}");
        }
    }

    #[test]
    fn hole_accepts_single_point_row_and_ring() {
        let grid = "grid(center: [0, 0], count: [2, 2], step: [span, 20 mm])";
        for (locations, n) in [("[0, 0]", 1), ("row(from:[0,0],to:[12 mm,0],count:3)", 3), ("ring(center:[0,0],d:20 mm,count:4)", 4)] {
            let holes = plate(&BASE.replace(grid, locations)).unwrap().holes.unwrap();
            assert_eq!(holes.centers.len(), n);
            assert!(holes.grid.is_none());
        }
    }
}
