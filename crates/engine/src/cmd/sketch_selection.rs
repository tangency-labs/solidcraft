//! How sketch constraint commands take the current selection (#5501): the parameters a
//! complete, unambiguous selection of the sketch being edited gives each of them. A toolbar start
//! runs the constraint at once with them, and menus offer the constraints a selection fits from
//! the same rules ([`super::CommandSpec::for_selection`]). [`constraint_params`] reads which ids
//! were picked, in pick order; the commands' hooks also check what kind of entity each is
//! ([`kinds_fit`]: two lines for Parallel, a circle or arc for Concentric…), so a menu offers only
//! constraints that apply. The commands still validate the geometry.

use serde_json::{Value, json};

use solidcraft_doc::SolvedSketch;

use crate::Sel;
use crate::Session;
use crate::sketch::{Shape, Sketch};

/// Most entities a selection-wide constraint (Fix, Polygon, Equal) takes from the selection.
const MOST: usize = 200;

/// The parameters `command` takes from `selection` in `sketch` (the sketch being edited), or
/// `None` when the selection is not exactly what it takes. An origin axis is taken only where
/// [`params_for`] knows the sketch's plane.
pub fn constraint_params(command: &str, selection: &[Sel], sketch: Option<&Sketch>) -> Option<Value> {
    params_with_axes(command, selection, sketch, &|_| None)
}

/// [`constraint_params`], where `axis_of` names the sketch's own `x` / `y` that a selected origin
/// axis stands for ([`own_axis`]).
fn params_with_axes(command: &str, selection: &[Sel], sketch: Option<&Sketch>, axis_of: &dyn Fn(&str) -> Option<&'static str>) -> Option<Value> {
    use Sel::{SketchCurve, SketchPoint};
    // Horizontal and Vertical on their own take what Horizontal/Vertical takes; the command, not
    // a `mode`, says which way.
    if matches!(command, "sketch.constraint.horizontal" | "sketch.constraint.vertical") {
        let mut params = params_with_axes("sketch.constraint.horizontal_vertical", selection, sketch, axis_of)?;
        if let Some(keys) = params.as_object_mut() {
            keys.remove("mode");
        }
        return Some(params);
    }
    let selected_ids = |curves_only: bool, minimum: usize| -> Option<Vec<&str>> {
        if !(minimum..=MOST).contains(&selection.len()) {
            return None;
        }
        let ids: Vec<&str> = selection
            .iter()
            .map(|s| match s {
                SketchCurve { id, .. } => Some(id.as_str()),
                SketchPoint { id } if !curves_only => Some(id.as_str()),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let unique: std::collections::BTreeSet<_> = ids.iter().copied().collect();
        (unique.len() == ids.len()).then_some(ids)
    };
    let rule = match (command, selection) {
        ("sketch.constraint.fix", _) => fix_preselection(selection).map(|ids| json!({"entities":ids})),
        ("sketch.constraint.polygon", _) => selected_ids(true, 3).map(|ids| json!({"lines":ids})),
        // Three or more curves: all of them equal, in pick order (#4985). Two keep the `a, b` form.
        ("sketch.constraint.equal", _) if selection.len() >= 3 => selected_ids(true, 3).map(|ids| json!({"curves":ids})),
        ("sketch.constraint.curvature", [SketchCurve { id: a, .. }, SketchCurve { id: b, .. }]) if a != b => Some(json!({"a":a,"b":b})),
        ("sketch.constraint.horizontal_vertical", [SketchCurve { id, .. }]) => Some(json!({"line":id})),
        // A fit spline selected together with one of its own tangent handle lines (#25717):
        // the spline cannot be horizontal or vertical itself, so constrain the handle line.
        ("sketch.constraint.horizontal_vertical", [SketchCurve { .. }, SketchCurve { .. }]) => {
            own_spline_handle_line(selection, sketch?).map(|id| json!({"line": id}))
        }
        // A point and a straight line (a circle's centre and a square's edge, #617): align the
        // point with the line, in the mode the line's own axis suggests.
        ("sketch.constraint.horizontal_vertical", [SketchPoint { id }, SketchCurve { id: line, .. }])
        | ("sketch.constraint.horizontal_vertical", [SketchCurve { id: line, .. }, SketchPoint { id }]) => {
            point_line_alignment(sketch?, &json!(id), line)
        }
        ("sketch.constraint.horizontal_vertical", _) => alignment_points(selection).map(|points| json!({"points": points})),
        ("sketch.constraint.coincident", [_, _]) => coincident_operands(selection),
        ("sketch.constraint.concentric", [SketchCurve { id: a, .. }, SketchPoint { id: b }] | [SketchPoint { id: a }, SketchCurve { id: b, .. }])
            if a != b =>
        {
            Some(json!({"a":a,"b":b}))
        }
        (
            "sketch.constraint.midpoint",
            [SketchPoint { id: point }, SketchCurve { id: line, .. }] | [SketchCurve { id: line, .. }, SketchPoint { id: point }],
        ) => Some(json!({"point":point,"line":line})),
        ("sketch.constraint.midpoint", [SketchCurve { id: a, .. }, SketchCurve { id: b, .. }]) if a != b => Some(json!({"a":a,"b":b})),
        ("sketch.constraint.symmetry", [a, b, c]) => {
            let picks = [a, b, c]
                .into_iter()
                .map(|entity| match entity {
                    SketchPoint { id } | SketchCurve { id, .. } => Some(json!(id)),
                    // An origin axis along the sketch's own x or y: the symmetry line (#24334).
                    Sel::Axis { name } => axis_of(name).map(|axis| json!(axis)),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            symmetry_args(&picks, sketch)
        }
        _ => None,
    };
    rule.or_else(|| curve_pair(command, selection))
}

/// The sketch points and curves Fix takes from a selection (#11663). A box drawn over a sketch
/// also takes its dimensions and constraint icons; those cannot be fixed and are passed over, so
/// the geometry boxed with them is still fixed at once. Anything else selected (a body, a
/// midpoint, a curve of another sketch) leaves the choice to the pick tool. As many entities as the command takes.
fn fix_preselection(selection: &[Sel]) -> Option<Vec<&str>> {
    use Sel::{SketchConstraint, SketchCurve, SketchPoint};
    const MAX_ENTITIES: usize = 10_000;
    let mut ids = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for s in selection {
        let id = match s {
            SketchCurve { id, sketch: None } | SketchPoint { id } => id.as_str(),
            // A curve of another sketch: its id alone would name a curve of this one (#3726).
            SketchCurve { .. } => return None,
            SketchConstraint { .. } => continue,
            _ => return None,
        };
        if seen.insert(id) {
            ids.push(id);
        }
    }
    (1..=MAX_ENTITIES).contains(&ids.len()).then_some(ids)
}

/// Curve-pair constraints take exactly two distinct curves, as `a, b` in pick order.
fn curve_pair(command: &str, selection: &[Sel]) -> Option<Value> {
    let pairs = [
        "sketch.constraint.parallel",
        "sketch.constraint.perpendicular",
        "sketch.constraint.equal",
        "sketch.constraint.tangent",
        "sketch.constraint.concentric",
        "sketch.constraint.collinear",
    ];
    if !pairs.contains(&command) {
        return None;
    }
    let [Sel::SketchCurve { id: a, .. }, Sel::SketchCurve { id: b, .. }] = selection else { return None };
    (a != b).then(|| json!({"a": a, "b": b}))
}

/// What a selected sketch entity is, for [`kinds_fit`].
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Point,
    Line,
    /// A circle or an arc.
    Round,
    /// An ellipse: Equal takes two (#24228).
    Ellipse,
    /// Any other curve (spline, conic).
    Curve,
}

fn kind(sketch: &Sketch, sel: &Sel) -> Option<Kind> {
    use crate::sketch::CurveKind;
    match sel {
        Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. } => Some(Kind::Point),
        // An origin axis is a straight line of the sketch once projected: Coincident takes it
        // with a point, and Symmetry as the symmetry line when it is the sketch's own x or y. The
        // other constraints' own rules take no axis from a selection yet.
        Sel::Axis { name } if matches!(name.as_str(), "X" | "Y" | "Z") => Some(Kind::Line),
        Sel::SketchCurve { id, .. } => Some(match sketch.curves.get(sketch.curve_index(id)?)?.kind {
            CurveKind::Line { .. } => Kind::Line,
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => Kind::Round,
            CurveKind::Ellipse { .. } => Kind::Ellipse,
            _ => Kind::Curve,
        }),
        _ => None,
    }
}

/// Whether the kinds of the selected entities suit `command`: Parallel, Perpendicular and
/// Collinear take two lines; Equal lines, circles and arcs, or ellipses; Tangent two curves that are not
/// both lines; Concentric circles or arcs (or one and a point); Curvature a pair with a free-form
/// curve; MidPoint and Polygon lines where they take curves; Coincident two points, lines or
/// round curves, or a point with any curve; Horizontal/Vertical a
/// single line. An origin axis counts as a line. Entities of no sketch never fit.
pub fn kinds_fit(command: &str, selection: &[Sel], sketch: &Sketch) -> bool {
    let Some(kinds) = selection.iter().map(|s| kind(sketch, s)).collect::<Option<Vec<Kind>>>() else { return false };
    let count = |k: Kind| kinds.iter().filter(|x| **x == k).count();
    let (n, p, l, r, e) = (kinds.len(), count(Kind::Point), count(Kind::Line), count(Kind::Round), count(Kind::Ellipse));
    // Free-form curves, the ellipses among them.
    let c = count(Kind::Curve) + e;
    match command.strip_prefix("sketch.constraint.").unwrap_or_default() {
        "parallel" | "perpendicular" | "collinear" => n == 2 && l == 2,
        "equal" => n >= 2 && (l == n || r == n || e == n),
        "tangent" => n == 2 && p == 0 && l < 2,
        "concentric" => n == 2 && (r == 2 || (r == 1 && p == 1)),
        "curvature" => n == 2 && p == 0 && c >= 1,
        "horizontal_vertical" | "horizontal" | "vertical" => n != 1 || l == 1,
        // A point with a line, or with an arc (#16860: it sits halfway along it; a circle has no ends).
        "midpoint" => {
            let arc = selection.iter().any(|s| {
                matches!(s, Sel::SketchCurve { id, .. }
                    if sketch.curve_index(id).and_then(|i| sketch.curves.get(i)).is_some_and(|c| matches!(c.kind, crate::sketch::CurveKind::Arc { .. })))
            });
            p == n || l == n - p || (n == 2 && p == 1 && r == 1 && arc)
        }
        // As the command takes them: two points, two lines, two circles or arcs, or a point with
        // any curve (a spline or ellipse too).
        "coincident" => n == 2 && (p == 2 || l == 2 || r == 2 || (p == 1 && (l == 1 || r == 1 || c == 1))),
        "polygon" => l == n,
        _ => true,
    }
}

/// [`constraint_params`] for the session's selection in the sketch being edited, when the
/// kinds of the selected entities suit the command ([`kinds_fit`]).
fn from_session(command: &str, s: &Session) -> Option<Value> {
    params_for(command, s, &s.selection)
}

/// [`from_session`] for `selection` instead of the session's: a menu passes only the sketch
/// geometry of a selection that also boxed constraint icons, so those do not hide the
/// constraints its lines and points take.
pub fn params_for(command: &str, s: &Session, selection: &[Sel]) -> Option<Value> {
    let state = s.world_state().ok()?;
    let solved = super::sketch_store::active(s).and_then(|id| state.sketch(id))?;
    let sketch = &solved.sketch;
    // A selected curve the sketch no longer has says nothing of its kind: the command names it
    // in its error, where a pick tool would start over a selection that cannot be completed.
    let stale = selection.iter().any(|sel| matches!(sel, Sel::SketchCurve { id, .. } if sketch.curve_index(id).is_none()));
    // Fix reads its own selection: a box's dimensions and constraint icons come along (#11663).
    if command != "sketch.constraint.fix" && !stale && !kinds_fit(command, selection, sketch) {
        return None;
    }
    params_with_axes(command, selection, Some(sketch), &|name| own_axis(solved, name))
}

/// `x` or `y` when origin axis `name` (`X`, `Y` or `Z`) is the sketch's own x or y axis: along it,
/// and through the sketch's origin. None for any other axis.
pub fn sketch_axis(solved: &SolvedSketch, name: &str) -> Option<&'static str> {
    let along = match name {
        "X" => 0,
        "Y" => 1,
        "Z" => 2,
        _ => return None,
    };
    let plane = &solved.plane;
    let [origin, x, y] = [plane.origin, plane.x, plane.y].map(|v| [v.x, v.y, v.z]);
    // The origin's distance from the axis, from its other two coordinates.
    let off: f64 = origin.iter().enumerate().filter(|(i, _)| *i != along).map(|(_, c)| c * c).sum();
    if off.sqrt() > 1e-6 {
        return None;
    }
    let runs_along = |dir: [f64; 3]| dir.get(along).is_some_and(|c| c.abs() > 1.0 - 1e-9);
    if runs_along(x) {
        Some("x")
    } else if runs_along(y) {
        Some("y")
    } else {
        None
    }
}

/// [`sketch_axis`], unless a curve or point of the sketch has that `x` / `y` as its id: a command
/// reads that entity then, not the axis.
pub fn own_axis(solved: &SolvedSketch, name: &str) -> Option<&'static str> {
    sketch_axis(solved, name).filter(|id| solved.sketch.curve_index(id).is_none() && solved.sketch.point_index(id).is_none())
}

macro_rules! takes {
    ($($name:ident => $id:literal),* $(,)?) => {
        $(pub(super) fn $name(s: &Session) -> Option<Value> {
            from_session($id, s)
        })*
    };
}

takes! {
    coincident => "sketch.constraint.coincident",
    collinear => "sketch.constraint.collinear",
    concentric => "sketch.constraint.concentric",
    curvature => "sketch.constraint.curvature",
    equal => "sketch.constraint.equal",
    fix => "sketch.constraint.fix",
    horizontal => "sketch.constraint.horizontal",
    horizontal_vertical => "sketch.constraint.horizontal_vertical",
    midpoint => "sketch.constraint.midpoint",
    parallel => "sketch.constraint.parallel",
    perpendicular => "sketch.constraint.perpendicular",
    polygon => "sketch.constraint.polygon",
    symmetry => "sketch.constraint.symmetry",
    tangent => "sketch.constraint.tangent",
    vertical => "sketch.constraint.vertical",
}

/// When `selection` holds a fit-point spline together with one of its own tangent handle lines
/// (in either order), return the handle line's id (#25717).
fn own_spline_handle_line<'a>(selection: &'a [Sel], sketch: &Sketch) -> Option<&'a str> {
    let [Sel::SketchCurve { id: a, .. }, Sel::SketchCurve { id: b, .. }] = selection else { return None };
    if a == b {
        return None;
    }
    let is_handle_of = |line_id: &str, spline_id: &str| {
        let Some(line) = sketch.curve_index(line_id).and_then(|i| sketch.curves.get(i)) else { return false };
        let Some(spline) = sketch.curve_index(spline_id).and_then(|i| sketch.curves.get(i)) else { return false };
        matches!(line.kind, crate::sketch::CurveKind::Line { .. })
            && line.spline_handle_of.as_deref() == Some(spline_id)
            && matches!(spline.kind, crate::sketch::CurveKind::Spline { control: false, .. })
    };
    if is_handle_of(a, b) {
        Some(a.as_str())
    } else if is_handle_of(b, a) {
        Some(b.as_str())
    } else {
        None
    }
}

/// Two distinct point intents for the alignment command, without creating sketch points.
pub fn alignment_points(selection: &[Sel]) -> Option<[Value; 2]> {
    let [a, b] = selection else { return None };
    let point = |s: &Sel| match s {
        Sel::SketchPoint { id } => Some(json!(id)),
        Sel::SketchMidpoint { id } => Some(json!({"midpoint": id})),
        // Horizontal/Vertical takes no origin axis yet: a selection with one isn't consumed.
        _ => None,
    };
    let (a, b) = (point(a)?, point(b)?);
    (a != b).then_some([a, b])
}

/// Coincident's two operands for a two-item selection: points and curves by id, a line's
/// midpoint as `{midpoint: line}`, which the command ties a point to (#10311).
pub fn coincident_operands(selection: &[Sel]) -> Option<Value> {
    let [a, b] = selection else { return None };
    let operand = |s: &Sel| match s {
        Sel::SketchPoint { id } | Sel::SketchCurve { id, .. } => Some(json!(id)),
        Sel::SketchMidpoint { id } => Some(json!({"midpoint": id})),
        // An origin axis, either operand: the command projects it into the sketch.
        Sel::Axis { name } if matches!(name.as_str(), "X" | "Y" | "Z") => Some(json!({"axis": name})),
        _ => None,
    };
    let (a, b) = (operand(a)?, operand(b)?);
    (a != b).then(|| json!({"a": a, "b": b}))
}

/// The alignment of `point` with the midpoint of `line`, in the mode the line's axis suggests.
pub fn point_line_alignment(sk: &Sketch, point: &Value, line: &str) -> Option<Value> {
    let points = point_line_points(sk, point, line)?;
    let mode = line_axis_mode(sk, line)?;
    Some(json!({"points": points, "mode": mode}))
}

/// The `points` pair aligning `point` with the midpoint of `line`; None when `line` is not a line.
pub fn point_line_points(sk: &Sketch, point: &Value, line: &str) -> Option<[Value; 2]> {
    let l = sk.curve_index(line)?;
    matches!(sk.shape(l)?, Shape::Line { .. }).then(|| [point.clone(), json!({"midpoint": line})])
}

/// The axis a straight line is closest to: the alignment mode when a point is aligned with it (#617).
fn line_axis_mode(sk: &Sketch, line: &str) -> Option<&'static str> {
    let Shape::Line { a, b } = sk.shape(sk.curve_index(line)?)? else { return None };
    let d = b - a;
    Some(if d.x.abs() >= d.y.abs() { "horizontal" } else { "vertical" })
}

/// What one Symmetry pick can be, which decides the roles it can take (#24226).
#[derive(Clone, Copy, PartialEq)]
enum SymmetryPick {
    /// Mirrored, or the centre.
    Point,
    /// Mirrored, or the symmetry line.
    Line,
    /// A circle or an arc: mirrored only.
    Round,
    /// The sketch's own `x` / `y` axis: the symmetry line only.
    Axis,
    /// A curve Symmetry doesn't mirror (a spline, an ellipse, a conic): no role.
    Other,
    /// Not known here (a model edge or vertex the command projects first, an id that names both a
    /// point and a curve, no sketch): any role.
    Unknown,
}

fn symmetry_pick(pick: &Value, sketch: Option<&Sketch>) -> SymmetryPick {
    use crate::sketch::CurveKind;
    let (Some(id), Some(sk)) = (pick.as_str(), sketch) else { return SymmetryPick::Unknown };
    let curve = sk.curve_index(id).and_then(|i| sk.curves.get(i));
    match (curve, sk.resolve_point(id)) {
        (Some(curve), None) => match curve.kind {
            CurveKind::Line { .. } => SymmetryPick::Line,
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => SymmetryPick::Round,
            _ => SymmetryPick::Other,
        },
        (None, Some(_)) => SymmetryPick::Point,
        // The command reads `x` / `y` as the sketch's own axes only when nothing has that id.
        (None, None) if matches!(id, "x" | "y") => SymmetryPick::Axis,
        _ => SymmetryPick::Unknown,
    }
}

/// Whether the command can mirror `a` and `b` about `about`: two points, two lines or two
/// circles/arcs, about a line, a sketch axis or a point. An unknown pick fits any role, so this
/// never rules out a call the command takes.
fn symmetry_roles_fit(about: SymmetryPick, a: SymmetryPick, b: SymmetryPick) -> bool {
    use SymmetryPick::{Axis, Line, Other, Point, Round, Unknown};
    let mirrored = |k: SymmetryPick| matches!(k, Point | Line | Round | Unknown);
    let pair = match (a, b) {
        (Unknown, k) | (k, Unknown) => mirrored(k) || k == Other,
        (a, b) => a == b && mirrored(a),
    };
    pair && matches!(about, Line | Axis | Point | Unknown)
}

/// Symmetry's arguments from three picks in any order: which pick the other two mirror about
/// (#1796, #24226). Each pick's kind decides when only one way of giving the roles suits the
/// command: two points and a line take the line; two lines and a point, or two circles and a
/// point, take the point as the centre; two circles and a line take the line. Otherwise (three
/// lines, three points), as before: the only construction line, centerline or sketch axis among
/// them (the line drawn between the two it mirrors), else the last pick. The two mirrored picks
/// keep their order, because the command keeps the first in place and moves the second.
pub fn symmetry_args(picks: &[Value], sketch: Option<&Sketch>) -> Option<Value> {
    let [p0, p1, p2] = picks else { return None };
    let picks = [p0, p1, p2];
    let kinds = picks.map(|pick| symmetry_pick(pick, sketch));
    let others = |about: usize| {
        let mut rest = (0..3).filter(move |i| *i != about);
        (rest.next().unwrap_or(0), rest.next().unwrap_or(0))
    };
    let fits = |about: usize| {
        let (a, b) = others(about);
        match (kinds.get(about), kinds.get(a), kinds.get(b)) {
            (Some(about), Some(a), Some(b)) => symmetry_roles_fit(*about, *a, *b),
            _ => false,
        }
    };
    let fitting: Vec<usize> = (0..3).filter(|i| fits(*i)).collect();
    let curve = |v: &Value| v.as_str().and_then(|id| sketch.and_then(|sk| sk.curve_index(id).and_then(|i| sk.curves.get(i))));
    let is_line = |v: &Value| matches!(v.as_str(), Some("x" | "y")) || curve(v).is_some();
    let is_axis = |v: &Value| matches!(v.as_str(), Some("x" | "y")) || curve(v).is_some_and(|c| c.construction || c.centerline);
    // The one pick among `among` that `f` holds for.
    let only = |among: &[usize], f: &dyn Fn(&Value) -> bool| {
        let hits: Vec<usize> = among.iter().copied().filter(|i| picks.get(*i).is_some_and(|v| f(v))).collect();
        hits.first().copied().filter(|_| hits.len() == 1)
    };
    // The rule before kinds decided: what a call that works today keeps.
    let all = [0, 1, 2];
    let before = only(&all, &is_line).or_else(|| only(&all, &is_axis)).unwrap_or(2);
    let about = match fitting.as_slice() {
        [one] => *one,
        [] => before,
        _ if fitting.contains(&before) => before,
        _ => only(&fitting, &is_axis).or_else(|| fitting.last().copied()).unwrap_or(before),
    };
    let (a, b) = others(about);
    let (a, b, line) = (picks.get(a)?, picks.get(b)?, picks.get(about)?);
    (a != b).then(|| json!({"a": a, "b": b, "line": line}))
}
