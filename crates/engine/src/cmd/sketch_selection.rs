//! How sketch constraint commands take the current selection (#5501): the parameters a
//! complete, unambiguous selection of the sketch being edited gives each of them. A toolbar start
//! runs the constraint at once with them, and menus offer the constraints a selection fits from
//! the same rules ([`super::CommandSpec::for_selection`]). [`constraint_params`] reads which ids
//! were picked, in pick order; the commands' hooks also check what kind of entity each is
//! ([`kinds_fit`]: two lines for Parallel, a circle or arc for Concentric…), so a menu offers only
//! constraints that apply. The commands still validate the geometry.

use std::collections::HashMap;

use serde_json::{Value, json};

use solidcraft_doc::SolvedSketch;

use crate::Sel;
use crate::Session;
use crate::sketch::{Curve, Shape, Sketch};

/// Most entities a selection-wide constraint (Fix, Polygon, Equal) takes from the selection.
const MOST: usize = 200;

/// Up to this many selected curves of the sketch are each found by a search of its curves. More
/// index its curve ids once instead (#28124): a box over a dense drawing would otherwise search
/// the whole sketch for each selected curve, several times over, for each command a menu offers.
const SEARCHED_MOST: usize = 8;

#[cfg(test)]
thread_local! {
    /// Curves visited finding selected curves by id: one per curve a search passes, one per curve
    /// an index takes in, one per indexed lookup.
    static CURVES_VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn count_visits(n: usize) {
    CURVES_VISITED.with(|c| c.set(c.get() + n));
}

#[cfg(test)]
fn curves_visited() -> usize {
    CURVES_VISITED.with(std::cell::Cell::get)
}

/// The selected curves of a sketch by id, as [`Sketch::curve_index`] finds them: the first curve
/// with that id, or none.
struct CurveIds<'a> {
    sketch: &'a Sketch,
    /// Each id's first curve, when the selection names more than [`SEARCHED_MOST`] curves.
    first: Option<HashMap<&'a str, usize>>,
}

impl<'a> CurveIds<'a> {
    fn new(sketch: &'a Sketch, selection: &[Sel], active: Option<u64>) -> Self {
        let picked = selection.iter().filter(|s| own_curve(s, active).is_some()).count();
        let first: Option<HashMap<&str, usize>> = (picked > SEARCHED_MOST).then(|| {
            #[cfg(test)]
            count_visits(sketch.curves.len());
            // Taken in from the last curve to the first, so a repeated id keeps its first curve,
            // the one `curve_index` finds.
            sketch.curves.iter().enumerate().rev().map(|(i, c)| (c.id.as_str(), i)).collect()
        });
        Self { sketch, first }
    }

    fn index(&self, id: &str) -> Option<usize> {
        let Some(first) = &self.first else {
            let found = self.sketch.curve_index(id);
            #[cfg(test)]
            count_visits(found.map_or(self.sketch.curves.len(), |i| i + 1));
            return found;
        };
        #[cfg(test)]
        count_visits(1);
        first.get(id).copied()
    }

    fn curve(&self, id: &str) -> Option<&'a Curve> {
        self.sketch.curves.get(self.index(id)?)
    }
}

/// Whether `sel` names a curve of the active sketch (`active` is `None` when callers pass no
/// session, where `sketch: None` is treated as the active sketch).
fn own_curve(sel: &Sel, active: Option<u64>) -> Option<&str> {
    match sel {
        Sel::SketchCurve { id, sketch } if sketch.is_none() || (active.is_some() && *sketch == active) => Some(id.as_str()),
        _ => None,
    }
}

/// Whether `sel` belongs to the active sketch (a point, curve or line midpoint).
fn is_own_entity(sel: &Sel, active: Option<u64>) -> bool {
    own_curve(sel, active).is_some() || matches!(sel, Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. })
}

/// An external model edge/vertex or another sketch's curve/point as the JSON reference constraint
/// commands project into the sketch first (#25898). Returns `(reference, is_curve)`.
fn external_ref(sel: &Sel, active: Option<u64>) -> Option<(Value, bool)> {
    match sel {
        Sel::Edge { body, point, .. } => Some((json!({"edge": [point.x, point.y, point.z], "body": body}), true)),
        Sel::Vertex { body, point } => Some((json!({"vertex": [point.x, point.y, point.z], "body": body}), false)),
        Sel::ExternalSketchCurve { sketch, id } => Some((json!({"sketch": sketch, "curve": id}), true)),
        Sel::SketchCurve { id, sketch: Some(sketch) } if active != Some(*sketch) => Some((json!({"sketch": sketch, "curve": id}), true)),
        Sel::ExternalSketchPoint { sketch, id } => Some((json!({"sketch": sketch, "point": id}), false)),
        _ => None,
    }
}

/// The curves Equal takes from `selection`, leaving out constraints and the points of the selected
/// curves, which a box selection takes along with them.
fn equal_operands(selection: &[Sel], sketch: Option<&Sketch>, active: Option<u64>) -> Option<Vec<Value>> {
    let mut own_points = std::collections::BTreeSet::new();
    if let Some(sk) = sketch {
        let ids = CurveIds::new(sk, selection, active);
        let curves = selection.iter().filter_map(|s| own_curve(s, active)).filter_map(|id| ids.curve(id));
        own_points.extend(curves.flat_map(|c| c.kind.point_ids()).filter_map(|i| sk.points.get(i)).map(|p| p.id.as_str()));
    }
    let mut operands = Vec::new();
    for s in selection {
        match s {
            Sel::SketchConstraint { .. } => {}
            Sel::SketchPoint { id } if own_points.contains(id.as_str()) => {}
            _ => {
                let op = curve_operand(s, active)?;
                // Past the limit nothing more is read: the duplicate scan grows with the list.
                if operands.len() >= MOST || operands.contains(&op) {
                    return None;
                }
                operands.push(op);
            }
        }
    }
    (2..=MOST).contains(&operands.len()).then_some(operands)
}

fn curve_operand(sel: &Sel, active: Option<u64>) -> Option<Value> {
    if let Some(id) = own_curve(sel, active) {
        return Some(json!(id));
    }
    external_ref(sel, active).and_then(|(v, is_curve)| is_curve.then_some(v))
}

fn point_operand(sel: &Sel, active: Option<u64>) -> Option<Value> {
    match sel {
        Sel::SketchPoint { id } => Some(json!(id)),
        _ => external_ref(sel, active).and_then(|(v, is_curve)| (!is_curve).then_some(v)),
    }
}

/// The parameters `command` takes from `selection` in `sketch` (the sketch being edited), or
/// `None` when the selection is not exactly what it takes. An origin axis is always given as its
/// reference, `{axis}`: only [`params_for`] knows the sketch's plane, to name its own `x` / `y`.
pub fn constraint_params(command: &str, selection: &[Sel], sketch: Option<&Sketch>) -> Option<Value> {
    params_with_axes(command, selection, sketch, None, &|_| None)
}

/// [`constraint_params`], where `axis_of` names the sketch's own `x` / `y` that a selected origin
/// axis stands for ([`own_axis`]).
fn params_with_axes(
    command: &str,
    selection: &[Sel],
    sketch: Option<&Sketch>,
    active: Option<u64>,
    axis_of: &dyn Fn(&str) -> Option<&'static str>,
) -> Option<Value> {
    use Sel::SketchPoint;
    // Horizontal and Vertical on their own take what Horizontal/Vertical takes; the command, not
    // a `mode`, says which way.
    if matches!(command, "sketch.constraint.horizontal" | "sketch.constraint.vertical") {
        let mut params = params_with_axes("sketch.constraint.horizontal_vertical", selection, sketch, active, axis_of)?;
        if let Some(keys) = params.as_object_mut() {
            keys.remove("mode");
        }
        return Some(params);
    }
    if command == "sketch.constraint.fix" {
        return fix_preselection(selection, active).map(|ids| json!({"entities":ids}));
    }
    // External references alone are fixed by their sources and cannot be constrained to each other
    // (#25898); at least one operand must belong to the active sketch.
    if !selection.iter().any(|s| is_own_entity(s, active)) {
        return None;
    }
    let selected_ids = |curves_only: bool, minimum: usize| -> Option<Vec<&str>> {
        if !(minimum..=MOST).contains(&selection.len()) {
            return None;
        }
        let ids: Vec<&str> = selection
            .iter()
            .map(|s| {
                if let Some(id) = own_curve(s, active) {
                    Some(id)
                } else if !curves_only && let SketchPoint { id } = s {
                    Some(id.as_str())
                } else {
                    None
                }
            })
            .collect::<Option<_>>()?;
        let unique: std::collections::BTreeSet<_> = ids.iter().copied().collect();
        (unique.len() == ids.len()).then_some(ids)
    };
    let rule = match (command, selection) {
        ("sketch.constraint.polygon", _) => selected_ids(true, 3).map(|ids| json!({"lines":ids})),
        // Three or more curves: all of them equal, in pick order (#4985). Two keep the `a, b` form.
        // A box selection also takes the curves' own points and constraints (#42387).
        ("sketch.constraint.equal", _) if selection.len() >= 3 => equal_operands(selection, sketch, active).map(|curves| json!({"curves":curves})),
        ("sketch.constraint.curvature", [a, b]) => {
            let (a, b) = (curve_operand(a, active)?, curve_operand(b, active)?);
            (a != b).then(|| json!({"a": a, "b": b}))
        }
        ("sketch.constraint.horizontal_vertical", _) if selection.len() >= 3 => {
            alignment_points_in(selection, active).map(|points| json!({"points": points}))
        }
        ("sketch.constraint.horizontal_vertical", [a]) => own_curve(a, active).map(|id| json!({"line": id})),
        // A point and a straight line (a circle's centre and a square's edge, #617): align the
        // point with the line, in the mode the line's own axis suggests. When the line is external,
        // align with its projected midpoint (Horizontal/Vertical picks the nearer axis after
        // projection).
        ("sketch.constraint.horizontal_vertical", [a, b]) => {
            // A fit spline selected together with one of its own tangent handle lines (#25717):
            // the spline cannot be horizontal or vertical itself, so constrain the handle line.
            if let Some(id) = sketch.and_then(|sketch| own_spline_handle_line(selection, sketch, active)) {
                Some(json!({"line": id}))
            } else if let Some((pt, line)) =
                point_operand(a, active).zip(own_curve(b, active)).or_else(|| point_operand(b, active).zip(own_curve(a, active)))
            {
                point_line_alignment(sketch?, &pt, line)
            } else if let Some((pt, ext_line)) = point_operand(a, active)
                .zip(external_ref(b, active).and_then(|(v, is_curve)| is_curve.then_some(v)))
                .or_else(|| point_operand(b, active).zip(external_ref(a, active).and_then(|(v, is_curve)| is_curve.then_some(v))))
            {
                Some(json!({"points": [pt, {"midpoint": ext_line}]}))
            } else {
                alignment_points_in(selection, active).map(|points| json!({"points": points}))
            }
        }
        ("sketch.constraint.coincident", [_, _]) => coincident_operands_in(selection, active),
        ("sketch.constraint.tangent", [Sel::SketchPoint { .. }, Sel::SketchCurve { .. }] | [Sel::SketchCurve { .. }, Sel::SketchPoint { .. }]) => {
            biarc_tangent_operands(sketch?, selection, active)
        }
        ("sketch.constraint.concentric", [a, b]) => curve_operand(a, active)
            .zip(point_operand(b, active))
            .or_else(|| point_operand(a, active).zip(curve_operand(b, active)))
            .and_then(|(a, b)| (a != b).then(|| json!({"a": a, "b": b}))),
        ("sketch.constraint.midpoint", [a, b]) => {
            if let Some((point, line)) =
                point_operand(a, active).zip(curve_operand(b, active)).or_else(|| point_operand(b, active).zip(curve_operand(a, active)))
            {
                Some(json!({"point": point, "line": line}))
            } else {
                let (a, b) = (curve_operand(a, active)?, curve_operand(b, active)?);
                (a != b).then(|| json!({"a": a, "b": b}))
            }
        }
        ("sketch.constraint.symmetry", [a, b, c]) => {
            let picks = [a, b, c]
                .into_iter()
                .map(|entity| match entity {
                    SketchPoint { id } => Some(json!(id)),
                    // An origin axis: the sketch's own x or y (#24334), else its reference, which
                    // the command projects into the sketch (#24314). A construction axis is not one,
                    // though its feature may be called `X`.
                    Sel::Axis { name, feature: None } => {
                        axis_of(name).map(|axis| json!(axis)).or_else(|| matches!(name.as_str(), "X" | "Y" | "Z").then(|| json!({"axis": name})))
                    }
                    s => own_curve(s, active).map(|id| json!(id)).or_else(|| external_ref(s, active).map(|(v, _)| v)),
                })
                .collect::<Option<Vec<_>>>()?;
            symmetry_args(&picks, sketch)
        }
        _ => None,
    };
    rule.or_else(|| curve_pair(command, selection, active))
}

/// The sketch points and curves Fix takes from a selection (#11663). A box drawn over a sketch
/// also takes its dimensions and constraint icons; those cannot be fixed and are passed over, so
/// the geometry boxed with them is still fixed at once. Anything else selected (a body, a
/// midpoint, a curve of another sketch) leaves the choice to the pick tool. As many entities as the command takes.
fn fix_preselection(selection: &[Sel], active: Option<u64>) -> Option<Vec<&str>> {
    use Sel::{SketchConstraint, SketchCurve, SketchPoint};
    const MAX_ENTITIES: usize = 10_000;
    let mut ids = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for s in selection {
        let id = match s {
            SketchCurve { id, .. } if own_curve(s, active).is_some() => id.as_str(),
            SketchPoint { id } => id.as_str(),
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
fn curve_pair(command: &str, selection: &[Sel], active: Option<u64>) -> Option<Value> {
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
    let [a, b] = selection else { return None };
    let (a, b) = (curve_operand(a, active)?, curve_operand(b, active)?);
    (a != b).then(|| json!({"a": a, "b": b}))
}

/// A Biarc fit point can meet a circle or arc outside its spline tangentially.
fn biarc_tangent_operands(sketch: &Sketch, selection: &[Sel], active: Option<u64>) -> Option<Value> {
    use crate::sketch::CurveKind;
    let (point, target) = match selection {
        [Sel::SketchPoint { id }, target @ Sel::SketchCurve { .. }] | [target @ Sel::SketchCurve { .. }, Sel::SketchPoint { id }] => {
            (id, own_curve(target, active)?)
        }
        _ => return None,
    };
    let point = &sketch.points.get(sketch.resolve_point(point)?)?.id;
    if !sketch.biarc_splines.iter().any(|spline| spline.nodes.iter().any(|node| &node.point == point)) || sketch.biarc_spline(target).is_some() {
        return None;
    }
    let curve = sketch.curves.get(sketch.curve_index(target)?)?;
    if !matches!(curve.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. }) {
        return None;
    }
    coincident_operands_in(selection, active)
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
    /// An external edge or curve of another sketch: its projected curve kind is known only after
    /// projection, so the command validates it (#25898).
    ExternalCurve,
}

fn kind(curves: &CurveIds<'_>, sel: &Sel, active: Option<u64>) -> Option<Kind> {
    use crate::sketch::CurveKind;
    if let Some(id) = own_curve(sel, active) {
        return Some(match curves.curve(id)?.kind {
            CurveKind::Line { .. } => Kind::Line,
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => Kind::Round,
            CurveKind::Ellipse { .. } => Kind::Ellipse,
            _ => Kind::Curve,
        });
    }
    match sel {
        Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. } => Some(Kind::Point),
        // An origin axis is a straight line of the sketch once projected: Coincident takes it
        // with a point, and Symmetry as what the other two mirror about. The other constraints'
        // own rules take no axis from a selection yet.
        Sel::Axis { name, .. } if matches!(name.as_str(), "X" | "Y" | "Z") => Some(Kind::Line),
        s => external_ref(s, active).map(|(_, is_curve)| if is_curve { Kind::ExternalCurve } else { Kind::Point }),
    }
}

/// Whether the kinds of the selected entities suit `command`: Parallel, Perpendicular and
/// Collinear take two lines; Equal lines, circles and arcs, or ellipses; Tangent two curves that are not
/// both lines; Concentric circles or arcs (or one and a point); Curvature a pair with a free-form
/// curve; MidPoint and Polygon lines where they take curves; Coincident two points, lines or
/// round curves, or a point with any curve; Horizontal/Vertical a
/// single line. An origin axis counts as a line. Entities of no sketch never fit.
pub fn kinds_fit(command: &str, selection: &[Sel], sketch: &Sketch) -> bool {
    kinds_fit_in(command, selection, &CurveIds::new(sketch, selection, None), None)
}

fn kinds_fit_in(command: &str, selection: &[Sel], curves: &CurveIds<'_>, active: Option<u64>) -> bool {
    let Some(kinds) = selection.iter().map(|s| kind(curves, s, active)).collect::<Option<Vec<Kind>>>() else { return false };
    let count = |k: Kind| kinds.iter().filter(|x| **x == k).count();
    let (n, p, l, r, e, ec) =
        (kinds.len(), count(Kind::Point), count(Kind::Line), count(Kind::Round), count(Kind::Ellipse), count(Kind::ExternalCurve));
    // Free-form curves, the ellipses among them.
    let c = count(Kind::Curve) + e;
    match command.strip_prefix("sketch.constraint.").unwrap_or_default() {
        "parallel" | "perpendicular" | "collinear" => n == 2 && l + ec == 2,
        "equal" => n >= 2 && (l + ec == n || r + ec == n || e + ec == n),
        "tangent" => (n == 2 && p == 0 && l < 2) || biarc_tangent_operands(curves.sketch, selection, active).is_some(),
        "concentric" => n == 2 && (r + ec == 2 || (r + ec == 1 && p == 1)),
        "curvature" => n == 2 && p == 0 && c + ec >= 1,
        "horizontal_vertical" | "horizontal" | "vertical" => n != 1 || l == 1,
        // A point with a line, or with an arc (#16860: it sits halfway along it; a circle has no ends).
        "midpoint" => {
            let arc = selection.iter().any(|s| {
                own_curve(s, active).and_then(|id| curves.curve(id)).is_some_and(|c| matches!(c.kind, crate::sketch::CurveKind::Arc { .. }))
            });
            p == n || l + ec == n - p || (n == 2 && p == 1 && r == 1 && arc)
        }
        // As the command takes them: two points, two lines, two circles or arcs, or a point with
        // any curve (a spline or ellipse too).
        "coincident" => n == 2 && (p == 2 || l + ec == 2 || r + ec == 2 || (p == 1 && (l + r + c + ec == 1))),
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
    let active = super::sketch_store::active(s)?;
    let solved = state.sketch(active)?;
    let sketch = &solved.sketch;
    // A box's points and constraints don't suit Equal, which leaves them out (#42387).
    let boxed_equal =
        command == "sketch.constraint.equal" && selection.len() >= 3 && equal_operands(selection, Some(sketch), Some(active)).is_some() && {
            let curves: Vec<Sel> = selection.iter().filter(|s| curve_operand(s, Some(active)).is_some()).cloned().collect();
            kinds_allow(command, &curves, sketch, active)
        };
    if !boxed_equal && !kinds_allow(command, selection, sketch, active) {
        return None;
    }
    params_with_axes(command, selection, Some(sketch), Some(active), &|name| own_axis(solved, name))
}

/// Whether [`params_for`] goes on to read `selection` of the `active` sketch for `command`: the
/// selected kinds suit it ([`kinds_fit`]), or it is Fix, or a selected curve is gone.
fn kinds_allow(command: &str, selection: &[Sel], sketch: &Sketch, active: u64) -> bool {
    let curves = CurveIds::new(sketch, selection, Some(active));
    // A selected curve the sketch no longer has says nothing of its kind: the command names it
    // in its error, where a pick tool would start over a selection that cannot be completed.
    let stale = selection.iter().any(|sel| own_curve(sel, Some(active)).is_some_and(|id| curves.index(id).is_none()));
    // Fix reads its own selection: a box's dimensions and constraint icons come along (#11663).
    command == "sketch.constraint.fix" || stale || kinds_fit_in(command, selection, &curves, Some(active))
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
fn own_spline_handle_line<'a>(selection: &'a [Sel], sketch: &Sketch, active: Option<u64>) -> Option<&'a str> {
    let [a, b] = selection else { return None };
    let (a, b) = (own_curve(a, active)?, own_curve(b, active)?);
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
        Some(a)
    } else if is_handle_of(b, a) {
        Some(b)
    } else {
        None
    }
}

/// Distinct point intents for alignment, without creating sketch points.
pub fn alignment_points(selection: &[Sel]) -> Option<Vec<Value>> {
    alignment_points_in(selection, None)
}

fn alignment_points_in(selection: &[Sel], active: Option<u64>) -> Option<Vec<Value>> {
    if !(2..=MOST).contains(&selection.len()) || !selection.iter().any(|s| is_own_entity(s, active)) {
        return None;
    }
    let mut points = Vec::with_capacity(selection.len());
    for s in selection {
        let point = match s {
            Sel::SketchPoint { id } => json!(id),
            Sel::SketchMidpoint { id } => json!({"midpoint": id}),
            // Horizontal/Vertical takes no origin axis yet.
            s => point_operand(s, active)?,
        };
        if points.contains(&point) {
            return None;
        }
        points.push(point);
    }
    Some(points)
}

/// Coincident's two operands for a two-item selection: points and curves by id, a line's
/// midpoint as `{midpoint: line}`, which the command ties a point to (#10311), or an external
/// edge, vertex or other sketch's geometry, which the command projects into the sketch (#25898).
pub fn coincident_operands(selection: &[Sel]) -> Option<Value> {
    coincident_operands_in(selection, None)
}

fn coincident_operands_in(selection: &[Sel], active: Option<u64>) -> Option<Value> {
    let [a, b] = selection else { return None };
    if !selection.iter().any(|s| is_own_entity(s, active)) {
        return None;
    }
    let operand = |s: &Sel| match s {
        Sel::SketchPoint { id } => Some(json!(id)),
        Sel::SketchMidpoint { id } => Some(json!({"midpoint": id})),
        // An origin axis, either operand: the command projects it into the sketch.
        Sel::Axis { name, .. } if matches!(name.as_str(), "X" | "Y" | "Z") => Some(json!({"axis": name})),
        s => own_curve(s, active).map(|id| json!(id)).or_else(|| external_ref(s, active).map(|(v, _)| v)),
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
    /// The sketch's own `x` / `y` axis, or an origin axis `{axis}`: what the others mirror about only.
    Axis,
    /// A curve Symmetry doesn't mirror (a spline, an ellipse, a conic): no role.
    Other,
    /// Not known here (a model edge or vertex the command projects first, an id that names both a
    /// point and a curve, no sketch): any role.
    Unknown,
}

fn symmetry_pick<'a>(pick: &Value, sketch: Option<&Sketch>, other: &dyn Fn(u64) -> Option<&'a Sketch>) -> SymmetryPick {
    use crate::sketch::CurveKind;
    if pick.get("vertex").is_some() || (pick.get("sketch").is_some() && pick.get("point").is_some()) {
        return SymmetryPick::Point;
    }
    // An origin axis the command projects first (#24314).
    if pick.get("axis").is_some() {
        return SymmetryPick::Axis;
    }
    let of_curve = |curve: &crate::sketch::Curve| match curve.kind {
        CurveKind::Line { .. } => SymmetryPick::Line,
        CurveKind::Circle { .. } | CurveKind::Arc { .. } => SymmetryPick::Round,
        _ => SymmetryPick::Other,
    };
    // Another sketch's curve, which the command projects first: its projection is a curve of the
    // same kind, so the kind is known when the caller can look the sketch up (#28355).
    if let (Some(from), Some(id)) = (pick.get("sketch").and_then(Value::as_u64), pick.get("curve").and_then(Value::as_str)) {
        let curve = other(from).and_then(|sk| sk.curve_index(id).and_then(|i| sk.curves.get(i)));
        return curve.map_or(SymmetryPick::Unknown, of_curve);
    }
    let (Some(id), Some(sk)) = (pick.as_str(), sketch) else { return SymmetryPick::Unknown };
    let curve = sk.curve_index(id).and_then(|i| sk.curves.get(i));
    match (curve, sk.resolve_point(id)) {
        (Some(curve), None) => of_curve(curve),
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
    symmetry_args_with(picks, sketch, &|_| None)
}

/// [`symmetry_args`] when a pick may be another sketch's curve `{sketch, curve}`: `other` gives
/// that sketch, so the curve's kind takes part in choosing the roles as a curve of this sketch
/// does. Without it such a pick fits any role.
pub fn symmetry_args_with<'a>(picks: &[Value], sketch: Option<&Sketch>, other: &dyn Fn(u64) -> Option<&'a Sketch>) -> Option<Value> {
    let [p0, p1, p2] = picks else { return None };
    let picks = [p0, p1, p2];
    let kinds = picks.map(|pick| symmetry_pick(pick, sketch, other));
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
    let is_line = |v: &Value| {
        matches!(v.as_str(), Some("x" | "y"))
            || curve(v).is_some()
            || v.get("edge").is_some()
            || (v.get("sketch").is_some() && v.get("curve").is_some())
    };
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

#[cfg(test)]
#[path = "sketch_selection_lookup_tests.rs"]
mod lookup_tests;
