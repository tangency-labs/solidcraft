//! Values typed as definitions, `name = expression` (#4071): any value input, typed or sent as
//! a command's parameter, can name its value. Until the design stores it, such a text evaluates
//! as its expression (`expr::definition`), so a command reads and checks it like any other value;
//! [`Document::define_inline`] then makes the user parameter `name` with that expression and
//! leaves `name` where the text was.

use serde::Serialize;

use crate::expr::{self, Kind};
use crate::params::ExprRole;
use crate::walk::Walk;
use crate::{DocError, Document, FeatureKind, Result};

/// A user parameter a value typed as `name = expression` defined.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Defined {
    pub name: String,
    pub expression: String,
    pub unit: String,
}

/// How the place a definition was typed in reads a bare number, which the parameter keeps.
#[derive(Clone, Copy)]
enum Reads<'a> {
    /// A typed value of this kind: lengths in the design's units, angles in degrees.
    Typed(Kind),
    /// A model parameter's (a dimension's) own unit.
    Unit(&'a str),
    /// A primitive's placement coordinate, or a sketch pattern's length: millimetres whatever the
    /// design's units. (A pattern's spacing is in its dimension's parameter too, which is in mm.)
    Millimetres,
    /// A value of no fixed kind: the parameter takes its value's unit.
    Inferred,
}

/// A definition found: the name, its expression and its unit (`None`: its value's own).
struct Pending {
    name: String,
    expression: String,
    unit: Option<String>,
}

/// The definitions found so far: each slot's text becomes the name, the definition is kept.
struct Found {
    units: String,
    defs: Vec<Pending>,
    problem: Option<String>,
}

impl Found {
    /// If `text` is a definition, note it and leave the name in its place: `(name) / 2` for one
    /// kept halved, a diameter kept as a radius (#34233), and `(name) / (40 mm)` for a size kept as
    /// a factor, whose parameter is a length.
    fn take(&mut self, text: &mut String, reads: Reads) {
        let Some((name, rhs)) = defined(text) else { return };
        let halved = expr::halved_definition(text).is_some();
        let over = expr::sized_definition(text).map(|(_, _, over)| over);
        let reads = if over.is_some() { Reads::Typed(Kind::Length) } else { reads };
        if rhs.is_empty() {
            self.problem.get_or_insert_with(|| format!("`{name} =` needs a value after the `=`"));
            return;
        }
        let (expression, unit) = match reads {
            Reads::Typed(Kind::Length) => {
                let units = expr::length_unit_or_mm(&self.units);
                (with_unit(rhs, units), Some(units.to_string()))
            }
            Reads::Typed(kind) => (rhs.to_string(), Some(kind.default_unit().to_string())),
            Reads::Unit(u) => (rhs.to_string(), Some(u.to_string())),
            Reads::Millimetres => (rhs.to_string(), Some("mm".to_string())),
            Reads::Inferred => (rhs.to_string(), None),
        };
        let name = name.to_string();
        match self.defs.iter().find(|d| d.name == name) {
            // The same definition in two places (one typed value a command stores twice).
            Some(d) if d.expression == expression && d.unit == unit => {}
            Some(_) => {
                self.problem.get_or_insert_with(|| format!("`{name}` is defined twice with different values"));
                return;
            }
            None => self.defs.push(Pending { name: name.clone(), expression, unit }),
        }
        *text = match over {
            Some(over) => format!("({name}) / ({over} mm)"),
            None if halved => format!("({name}) / 2"),
            None => name,
        };
    }

    /// [`Found::take`] for an expression field.
    fn take_expr(&mut self, e: &mut expr::Expr, reads: Reads) {
        if defined(e.as_str()).is_none() {
            return;
        }
        let mut text = e.as_str().to_string();
        self.take(&mut text, reads);
        *e = text.into();
    }
}

/// The text of one coordinate of a sketch point.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct CoordinateText {
    sketch: u64,
    /// The point; in 3D the constraint that places it.
    owner: String,
    /// Which coordinate: one text may be old in x and typed now in y.
    axis: &'static str,
    text: String,
}

impl CoordinateText {
    fn new(sketch: u64, owner: &str, (axis, text): (&'static str, &String)) -> Self {
        CoordinateText { sketch, owner: owner.to_string(), axis, text: text.clone() }
    }
}

/// How a bare number in the formula of a point's coordinate `e` is read, so that naming it moves
/// nothing: in the design's unit beside a parameter, as the rebuild reads it (#39384), else in mm, as
/// the command does. (The command writes the unit after a coordinate that is only a number.)
fn coordinate_reads(e: &str) -> Reads<'static> {
    if expr::references(e).is_empty() { Reads::Millimetres } else { Reads::Typed(Kind::Length) }
}

/// The name and expression of the definition `text` is, also of one kept halved or as a factor.
fn defined(text: &str) -> Option<(&str, &str)> {
    expr::definition(text).or_else(|| expr::halved_definition(text)).or_else(|| expr::sized_definition(text).map(|(name, rhs, _)| (name, rhs)))
}

/// A bare number in the design's length unit, as a typed length reads it.
fn with_unit(rhs: &str, units: &str) -> String {
    if units != "mm" && expr::is_bare_number(rhs) { format!("{} {units}", rhs.trim()) } else { rhs.to_string() }
}

impl Document {
    /// `name = expression` typed again exactly as an existing user parameter was defined (each
    /// of several holes made one at a time, or one command per hole, given `ScrewDepth = 5`):
    /// the same value in the same unit, or the same length in another, so it uses that parameter
    /// instead of being refused.
    fn defines_again(&self, d: &Pending) -> bool {
        self.param(&d.name).is_some_and(|p| {
            !p.model && p.expr.trim() == d.expression.trim() && d.unit.as_ref().is_none_or(|u| *u == p.unit || self.same_length(&p.expr, &p.unit, u))
        })
    }

    /// Whether `e` is the same length in a parameter of unit `a` as in one of unit `b`, whatever its
    /// parameters are: every number in it that is a length has a unit of its own (`0.25 in`; not `5`).
    fn same_length(&self, e: &str, a: &str, b: &str) -> bool {
        let length = |unit: &str| expr::unit_info(unit).is_some_and(|(kind, _)| kind == Kind::Length);
        let values = self.param_values().0;
        let look = |name: &str| values.get(name).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{name}`")));
        length(a) && length(b) && expr::length_needs_no_unit(e, &look)
    }

    /// Store every value typed as `name = expression`: the user parameter `name` with that
    /// expression (a bare number read as the value would read it, in that unit), and `name`
    /// where the text was. A name that is taken or reserved is refused (unless it is a user
    /// parameter defined exactly so, which the text then names), as is a definition where
    /// none can be made: in a parameter's own expression or a configuration cell. All or nothing:
    /// on an error the design is unchanged.
    ///
    /// `before` is the design as it was before the command. Until coordinates could define a
    /// parameter, a sketch point typed as `x = w / 2` kept that text and follows `w` by it. Such a
    /// point is left as it is: nobody asks for its `x` now, and the name can be another's.
    pub fn define_inline(&mut self, before: &Document) -> Result<Vec<Defined>> {
        let kept = before.coordinate_definitions();
        // Where a definition is refused: a parameter's expression defines nothing else (the
        // parameters command renames the parameter instead), nor does a configuration row.
        let defines = |t: &str| defined(t).map(|(n, _)| n.to_string());
        if let Some((p, other)) = self.params.iter().filter(|p| !p.model).find_map(|p| defines(&p.expr).map(|n| (p, n))) {
            return Err(DocError::Invalid(format!(
                "the expression of `{}` cannot define another parameter `{other}`: add `{other}` as a parameter of its own",
                p.name
            )));
        }
        // Only a parameter's cells are expressions (a text parameter's are texts).
        let numeric: Vec<bool> =
            self.configs.columns.iter().map(|c| matches!(c, crate::config::Column::Param(n) if self.text_param(n).is_none())).collect();
        let mut cells = self.configs.rows.iter().flat_map(|r| r.cells.iter().zip(&numeric).filter(|(_, n)| **n).map(|(c, _)| c));
        if let Some(other) = cells.find_map(|c| defines(c)) {
            return Err(DocError::Invalid(format!("a configuration cell cannot define the parameter `{other}`: add it in Parameters first")));
        }
        let mut next = self.clone();
        let mut found = Found { units: next.units.clone(), defs: Vec::new(), problem: None };
        for p in next.params.iter_mut().filter(|p| p.model) {
            let unit = p.unit.clone();
            found.take(&mut p.expr, Reads::Unit(&unit));
        }
        for f in &mut next.features {
            f.kind.walk_exprs_mut(&mut |(_, e, kind, role)| {
                let reads = if role == ExprRole::Placement && kind == Kind::Length { Reads::Millimetres } else { Reads::Typed(kind) };
                found.take_expr(e, reads);
            });
            let id = f.id;
            if let FeatureKind::Sketch { sketch, .. } = &mut f.kind {
                // For each coordinate that has a text, whether that is a definition typed now.
                let typed = |owner: &str, list: Vec<(&'static str, &String)>| -> Vec<bool> {
                    list.into_iter().map(|e| expr::definition(e.1).is_some() && !kept.contains(&CoordinateText::new(id, owner, e))).collect()
                };
                let defines =
                    |p: &solidcraft_sketch::SPoint| p.exprs.as_deref().is_some_and(|e| e.list().iter().any(|(_, e)| expr::definition(e).is_some()));
                // The points are shared between copies of the sketch until one is changed.
                let named = if sketch.points.iter().any(defines) { sketch.points.iter_mut().collect() } else { Vec::new() };
                for p in named {
                    let Some(exprs) = p.exprs.as_deref_mut() else { continue };
                    let typed = typed(&p.id, exprs.list());
                    for (e, _) in exprs.list_mut().into_iter().zip(typed).filter(|(_, typed)| *typed) {
                        let reads = coordinate_reads(e);
                        found.take(e, reads);
                    }
                }
                for c in &mut sketch.wire_constraints {
                    let solidcraft_sketch::WireConstraintKind::Fix { exprs: Some(exprs), .. } = &mut c.kind else { continue };
                    let typed = typed(&c.id, exprs.list());
                    for (e, _) in exprs.list_mut().into_iter().zip(typed).filter(|(_, typed)| *typed) {
                        let reads = coordinate_reads(e);
                        found.take(e, reads);
                    }
                }
                for p in &mut sketch.patterns {
                    if let Some(e) = p.count_expression.as_mut() {
                        found.take(e, Reads::Typed(Kind::Unitless));
                    }
                    for (key, e) in &mut p.expressions {
                        let reads = match key.as_str() {
                            "count" | "count2" => Reads::Typed(Kind::Unitless),
                            "angle" => Reads::Typed(Kind::Angle),
                            _ => Reads::Millimetres,
                        };
                        found.take(e, reads);
                    }
                    for e in p.kind.row_expressions_mut() {
                        found.take(e, Reads::Millimetres);
                    }
                }
                for e in sketch.groups.iter_mut().flat_map(|g| g.patterns.iter_mut()).flat_map(|gp| gp.expressions_mut()) {
                    found.take(e, Reads::Millimetres);
                }
                for link in &mut sketch.links {
                    if let solidcraft_sketch::LinkSource::Text { exprs, .. } = &mut link.source {
                        for e in [&mut exprs.x, &mut exprs.y, &mut exprs.height, &mut exprs.letter_spacing, &mut exprs.width].into_iter().flatten() {
                            found.take(e, Reads::Typed(Kind::Length));
                        }
                        if let Some(e) = exprs.angle.as_mut() {
                            found.take(e, Reads::Typed(Kind::Angle));
                        }
                        if let Some(e) = exprs.line_spacing.as_mut() {
                            found.take(e, Reads::Typed(Kind::Unitless));
                        }
                    }
                }
            }
        }
        for e in next.assembly.exprs_mut() {
            found.take(e, Reads::Inferred);
        }
        for r in &mut next.sheet.rules {
            let kinds = r.fields().map(|(_, _, k)| k);
            for ((_, e), k) in r.fields_mut().into_iter().zip(kinds) {
                found.take(e, Reads::Typed(k));
            }
        }
        for r in &mut next.plastic.rules {
            let kinds = r.fields().map(|(_, _, k)| k);
            for ((_, e), k) in r.fields_mut().into_iter().zip(kinds) {
                found.take(e, Reads::Typed(k));
            }
        }
        for plane in next.canvases.iter_mut().map(|c| &mut c.plane).chain(next.assembly.mirrors.iter_mut().map(|m| &mut m.plane)) {
            plane.walk_exprs_mut(&mut |(_, e, kind, _)| found.take_expr(e, Reads::Typed(kind)));
        }
        if let Some(problem) = found.problem {
            return Err(DocError::Invalid(problem));
        }
        if found.defs.is_empty() {
            return Ok(Vec::new());
        }
        for d in &found.defs {
            self.user_parameter_namespace(&d.name)?;
            if self.name_taken(&d.name) && !self.defines_again(d) {
                return Err(DocError::Invalid(format!(
                    "there is already a parameter `{}`: type `{}` to use it, or change it in Parameters",
                    d.name, d.name
                )));
            }
        }
        let mut out = Vec::with_capacity(found.defs.len());
        for d in found.defs {
            // Typed again as it was defined, the text just names the parameter already there.
            if self.defines_again(&d) {
                continue;
            }
            // A value of no fixed kind (a joint's) is evaluated without the design's units, so
            // its bare number stays a millimetre length whatever they are (#8865): `w = 5` is
            // what `5` is there.
            let unit = d.unit.unwrap_or_else(|| Self::infer_unit_in(&next.param_values().0, &d.expression, "mm"));
            next.add_user_param(&d.name, &d.expression, Some(&unit), None)
                .map_err(|e| DocError::Invalid(format!("`{} = {}`: {e}", d.name, d.expression)))?;
            let unit = next.param(&d.name).map(|p| p.unit.clone()).unwrap_or_default();
            out.push(Defined { name: d.name, expression: d.expression, unit });
        }
        *self = next;
        Ok(out)
    }

    /// The coordinates of sketch points, 2D and 3D, that hold a definition as text.
    fn coordinate_definitions(&self) -> std::collections::BTreeSet<CoordinateText> {
        let mut out = std::collections::BTreeSet::new();
        for f in &self.features {
            let FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
            for p in &sketch.points {
                out.extend(p.exprs.as_deref().map(|e| e.list()).unwrap_or_default().into_iter().map(|e| CoordinateText::new(f.id, &p.id, e)));
            }
            for c in &sketch.wire_constraints {
                if let solidcraft_sketch::WireConstraintKind::Fix { exprs: Some(exprs), .. } = &c.kind {
                    out.extend(exprs.list().into_iter().map(|e| CoordinateText::new(f.id, &c.id, e)));
                }
            }
        }
        out.retain(|c| expr::definition(&c.text).is_some());
        out
    }
}
