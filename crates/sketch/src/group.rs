//! Sketch groups: sets of sketch curves that keep their shape relative to each other while the
//! set as a whole moves, turns and, with [`GroupScale::Free`], scales.
//!
//! A group's pose lives in the two points of its own construction line, the axis: its start is
//! the group origin O, its end X. Every member point P is held at its captured place in the
//! frame, `P = O + u·d + v·perp(d)` with `d = X − O`, and every member circle or ellipse radius
//! at its captured share of the axis length. The constraints wholly inside the group are kept
//! but not solved while it exists ([`SketchGroup::held`]).
//!
//! A group can be opened to edit its contents in place ([`Sketch::open_group`]): while it is open
//! its frame rows are left out of the solve, its held constraints drive, and everything outside
//! its curves, its axis included, is held where it is. Closing it ([`Sketch::close_group`])
//! captures the new shape into the same group, with the curves drawn while it was open as members.

use cad_geom::det::DetMath;
use cad_geom::rigid::Rigid2;
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use std::collections::{HashMap, HashSet};

use crate::link::{LinkKind, LinkSource};
use crate::model::{Constraint, ConstraintKind, CurveKind, Result, Sketch, SketchError, Vec2, in_range};

/// Whether a group keeps its size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupScale {
    /// The group keeps its size: its axis keeps the length it had when the shape was captured.
    /// A saved value this version doesn't know reads as this.
    #[default]
    Fixed,
    /// The group keeps its proportions; one length dimension sets its size.
    Free,
}

impl<'de> Deserialize<'de> for GroupScale {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Word(String),
            Other(serde::de::IgnoredAny),
        }
        Ok(match Saved::deserialize(d)? {
            Saved::Word(w) if w == "free" => GroupScale::Free,
            Saved::Word(_) | Saved::Other(_) => GroupScale::Fixed,
        })
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// A text link carried by a sketch group: its pose captured in the group's frame so the text's
/// source stays in step with where the group moves, turns and, in free scale, scales.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupText {
    /// The text link's id.
    pub link: String,
    /// The text's baseline start `at` in the group's frame, (u, v) in units of L0.
    pub at: [f64; 2],
    /// The text's angle relative to the group's axis (radians).
    pub angle: f64,
    /// The text's capital height at capture, in units of L0.
    pub height: f64,
    /// The text's letter spacing at capture, in units of L0 (when nonzero).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub letter_spacing: f64,
    /// The width of the text's box at capture, in units of L0 (when it has one).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub width: f64,
}

/// A sketch pattern carried by a sketch group: its pose- and scale-dependent parameters captured
/// in the group's frame so the pattern stays valid as the group moves, turns and, in free scale,
/// scales.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupPattern {
    /// The sketch pattern's id (`SketchPattern::id`).
    pub pattern: String,
    /// For a rectangular pattern: the effective first direction unit vector in the group's frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<Vec2>,
    /// For a rectangular pattern with a second direction: its unit vector in the group's frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir2: Option<Vec2>,
    /// For a rectangular pattern: `spacing` at capture, in units of L0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub spacing: f64,
    /// For a rectangular pattern: `spacing2` at capture, in units of L0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub spacing2: f64,
    /// For a rectangular pattern with explicit `row.offsets`: each offset at capture, in units of L0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offsets: Vec<f64>,
    /// The same for `row2.offsets`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offsets2: Vec<f64>,
    /// For a rectangular pattern with `row.extent`: the authored extent at capture (at length L0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<String>,
    /// The same for `row2.extent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent2: Option<String>,
    /// For a rectangular pattern with `row.spacing_list`: the authored spacing cycle at capture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spacing_list: Vec<String>,
    /// The same for `row2.spacing_list`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spacing_list2: Vec<String>,
}

impl GroupPattern {
    /// Captured length expressions (`extent`, `extent2`, `spacing_list`, `spacing_list2`).
    pub fn expressions(&self) -> impl Iterator<Item = &String> {
        self.extent.iter().chain(&self.extent2).chain(&self.spacing_list).chain(&self.spacing_list2)
    }

    /// [`GroupPattern::expressions`], to rewrite (for example when a parameter is renamed).
    pub fn expressions_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.extent.iter_mut().chain(&mut self.extent2).chain(&mut self.spacing_list).chain(&mut self.spacing_list2)
    }
}

/// A set of sketch curves that keeps its shape (see the module documentation).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SketchGroup {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The member curves, by id.
    pub curves: Vec<String>,
    /// The id of the group's own construction line, from the group origin along its +x.
    pub axis: String,
    #[serde(default)]
    pub scale: GroupScale,
    /// The axis length when the shape was captured (L0, mm).
    pub length: f64,
    /// Each member point: its id and its place in the group's frame, (u, v) in units of L0.
    pub points: Vec<(String, [f64; 2])>,
    /// Each member circle or ellipse: its id and its radius at capture, in units of L0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub radii: Vec<(String, f64)>,
    /// Each member text link and its pose in the group's frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<GroupText>,
    /// Each member sketch pattern and its direction/spacing in the group's frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<GroupPattern>,
    /// The constraints wholly inside the group, kept but not solved while it exists.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    /// The points that are members on their own, on none of its curves (drawn while it was
    /// open), by id; they are among [`SketchGroup::points`] too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loose: Vec<String>,
    /// Whether the constraints and dimensions it holds are drawn while it is closed; hidden by
    /// default, leaving its curves, axis and glyph.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_held: bool,
    /// Set while the group is open for editing its contents ([`Sketch::open_group`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<GroupOpen>,
}

/// What a group open for editing its contents keeps until it closes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupOpen {
    /// The constraints wholly inside the group that drove when it was opened (a free group's
    /// size): they keep driving when it closes, and every other constraint then wholly inside
    /// it is held.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub driving: Vec<String>,
    /// The curves outside the group when it was opened, its axis among them: they stay where
    /// they are while it is open, and every other curve is a member when it closes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<String>,
    /// The points that were not the group's when it was opened, by id: they stay where they are
    /// while it is open, and every other point on no curve is a member when it closes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<String>,
    /// The group's own points when it was opened, by id: a point on no curve that is neither
    /// these nor among [`GroupOpen::points`] was made while it was open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<String>,
}

impl SketchGroup {
    /// The group's name, or its id when it has none.
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }

    /// Is the group open for editing its contents?
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

/// What [`Sketch::close_group`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupClosed {
    /// The group as it was captured again; `None` when it had no curves left, and went with its
    /// axis.
    pub made: Option<GroupMade>,
    /// The curves drawn while it was open that became members.
    pub added: Vec<String>,
    /// The curves that could not be members (projected curves, offset outputs, text on a path
    /// outside the group, patterns spanning outside the group, curves of another group): they stay
    /// in the sketch, outside the group.
    pub left_out: Vec<String>,
}

/// A group's rows as the solver reads them: indices into the sketch.
pub(crate) struct FrameRows {
    pub o: usize,
    pub x: usize,
    pub scale: GroupScale,
    pub length: f64,
    pub points: Vec<(usize, [f64; 2])>,
    pub radii: Vec<(usize, f64)>,
}

/// What [`Sketch::make_group`] made.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupMade {
    pub group: String,
    pub axis: String,
    pub origin: String,
    pub held: Vec<String>,
}

/// Where a new group's origin goes.
#[derive(Clone, Copy)]
enum Anchor {
    /// The middle of its curves' bounding box.
    Middle,
    /// On this point (by index).
    Point(usize),
    /// At this sketch position.
    At(Vec2),
}

/// What releasing a group's held constraints did: the ones that hold where the geometry is now
/// drive again, the others are removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Released {
    pub restored: Vec<String>,
    pub dropped: Vec<String>,
}

/// Each group's member points and curves (indices), looked up once for many questions.
pub struct GroupMembers(Vec<(HashSet<usize>, HashSet<usize>)>);

impl GroupMembers {
    /// Is every point and curve the constraint `k` names in one group?
    pub fn hold(&self, k: &ConstraintKind) -> bool {
        let (ps, cs) = k.indices();
        !(ps.is_empty() && cs.is_empty())
            && self.0.iter().any(|(points, curves)| ps.iter().all(|p| points.contains(p)) && cs.iter().all(|c| curves.contains(c)))
    }
}

/// Most curves one group takes.
pub const MAX_GROUP_CURVES: usize = crate::CEILING_CURVES;
/// Most characters in a group's name.
pub const MAX_GROUP_NAME: usize = 200;

/// A group's name as given: trimmed, none when empty, refused when too long.
fn group_name(name: Option<String>) -> Result<Option<String>> {
    let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if name.as_ref().is_some_and(|n| n.chars().count() > MAX_GROUP_NAME || n.chars().any(char::is_control)) {
        return Err(SketchError::Invalid(format!("a group's name must be at most {MAX_GROUP_NAME} characters, without control characters")));
    }
    Ok(name)
}

impl GroupPattern {
    /// Whether this carried-pattern record has structurally valid, bounded fields (used by both
    /// `check_group` and older-build load repair so hostile payloads are never silently cleared).
    pub fn is_valid_shape(&self) -> bool {
        let bounded = |v: f64| v.is_finite() && v.abs() < crate::MAX_COORD;
        let unit = |d: Vec2| bounded(d.x) && bounded(d.y) && (d.len() - 1.0).abs() < 1e-6;
        let valid_expr = |s: &String| !s.trim().is_empty() && s.len() <= 4096;
        !self.pattern.is_empty()
            && self.pattern.len() <= 512
            && self.dir.is_none_or(unit)
            && self.dir2.is_none_or(unit)
            && bounded(self.spacing)
            && bounded(self.spacing2)
            && self.offsets.len() <= 500
            && self.offsets2.len() <= 500
            && self.offsets.first().is_none_or(|v| *v == 0.0)
            && self.offsets2.first().is_none_or(|v| *v == 0.0)
            && self.offsets.iter().all(|v| bounded(*v))
            && self.offsets2.iter().all(|v| bounded(*v))
            && self.extent.as_ref().is_none_or(valid_expr)
            && self.extent2.as_ref().is_none_or(valid_expr)
            && self.spacing_list.len() <= 500
            && self.spacing_list2.len() <= 500
            && self.spacing_list.iter().all(valid_expr)
            && self.spacing_list2.iter().all(valid_expr)
    }
}

/// The checks [`Sketch::validate_groups`] makes of one group, apart from its id.
fn check_group(b: &SketchGroup) -> Result<()> {
    if b.curves.len() > crate::CEILING_CURVES
        || b.points.len() > crate::CEILING_POINTS
        || b.radii.len() > crate::CEILING_CURVES
        || b.texts.len() > crate::CEILING_CURVES
        || b.patterns.len() > crate::CEILING_CONSTRAINTS
    {
        return Err(SketchError::TooLarge);
    }
    if b.held.len() > crate::CEILING_CONSTRAINTS {
        return Err(SketchError::TooLarge);
    }
    if b.loose.len() > crate::CEILING_POINTS
        || b.open.as_ref().is_some_and(|o| {
            o.driving.len() > crate::CEILING_CONSTRAINTS
                || o.outside.len() > crate::CEILING_CURVES
                || o.points.len() > crate::CEILING_POINTS
                || o.own.len() > crate::CEILING_POINTS
        })
    {
        return Err(SketchError::TooLarge);
    }
    if b.is_open() && !b.patterns.is_empty() {
        return Err(SketchError::Invalid(format!("open group `{}` cannot carry patterns", b.id)));
    }
    if b.name.as_ref().is_some_and(|n| n.chars().count() > MAX_GROUP_NAME) {
        return Err(SketchError::Invalid(format!("group `{}` has too long a name", b.id)));
    }
    let bounded = |v: f64| v.is_finite() && v.abs() < crate::MAX_COORD;
    check_length(&b.id, b.length)?;
    if b.points.iter().any(|(_, uv)| !uv.iter().all(|v| bounded(*v)))
        || b.radii.iter().any(|(_, k)| !bounded(*k))
        || b.texts.iter().any(|t| {
            !t.at.iter().all(|v| bounded(*v))
                || !t.angle.is_finite()
                || !(t.height.is_finite() && t.height > 0.0 && t.height < crate::MAX_COORD)
                || !bounded(t.letter_spacing)
                || !bounded(t.width)
                || t.width < 0.0
        })
        || b.patterns.iter().any(|p| !p.is_valid_shape())
    {
        return Err(SketchError::Invalid(format!("group `{}` lies too far from its axis for its size", b.id)));
    }
    Ok(())
}

/// A grouped text must also fit when its source is synchronized or edited.
fn valid_text_height(height: f64) -> bool {
    height > 1e-6 && height < 1e5
}

/// Scale a stored rectangular-pattern length expression (`row.extent` or `row.spacing_list` entry)
/// by `factor`, scaling literal lengths directly and preserving symbolic expressions.
fn scale_length_expr(expr: &str, factor: f64) -> Option<String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return None;
    }
    if (factor - 1.0).abs() <= 1e-9 {
        return Some(expr.to_string());
    }
    let mut parts = trimmed.split_whitespace();
    if let Some(first) = parts.next() {
        let rest = parts.next();
        let extra = parts.next();
        if extra.is_none()
            && let Ok(val) = first.parse::<f64>()
        {
            let unit_ok = rest.is_none_or(|u| matches!(u, "mm" | "cm" | "m" | "in" | "ft" | "um" | "µm"));
            if unit_ok {
                let raw = val * factor;
                if !(raw.is_finite() && raw.abs() <= crate::MAX_COORD) {
                    return None;
                }
                let scaled = if raw.abs() < 1e6 {
                    let r = (raw * 1e9).round() / 1e9;
                    if r == 0.0 { 0.0 } else { r }
                } else {
                    raw
                };
                return Some(match rest {
                    Some(u) => format!("{scaled} {u}"),
                    None => format!("{scaled}"),
                });
            }
        }
    }
    let wrapped = format!("({trimmed}) * {factor}");
    (wrapped.len() <= 4096).then_some(wrapped)
}

/// Group `id`'s captured axis length `l` is finite, positive and in range.
fn check_length(id: &str, l: f64) -> Result<()> {
    if l.is_finite() && l > 0.0 && l < crate::MAX_COORD { Ok(()) } else { Err(SketchError::Invalid(format!("group `{id}` has an invalid length"))) }
}

/// A tidy length near `l`: 1, 2 or 5 times a power of ten.
pub(crate) fn tidy(l: f64) -> f64 {
    let p = 10f64.det_powf(l.det_log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * p).min_by(|a, b| (a - l).abs().total_cmp(&(b - l).abs())).unwrap_or(l)
}

/// Constraint kinds that tie a group to something outside it whatever they name.
fn ties_outside(k: &ConstraintKind) -> bool {
    matches!(
        k,
        ConstraintKind::Fix { .. }
            | ConstraintKind::Pierce { .. }
            | ConstraintKind::OffsetDistance { .. }
            | ConstraintKind::PatternSpacing { .. }
            | ConstraintKind::PatternPoint { .. }
            | ConstraintKind::PatternRadius { .. }
    )
}

/// Curve `i` of `sk` as an edit can change it: the curve with its point indices taken out, and
/// the ids of its points.
fn curve_shape(sk: &Sketch, i: usize) -> Option<(crate::model::Curve, Vec<&str>)> {
    let mut c = sk.curves.get(i)?.clone();
    let ids = c.kind.point_ids().into_iter().filter_map(|p| sk.points.get(p)).map(|p| p.id.as_str()).collect();
    c.kind.map_points(&|_| 0);
    Some((c, ids))
}

/// Constraint `c` of `sk` as an edit can change it: the constraint with its indices taken out,
/// and the ids of the points and curves it names.
fn constraint_shape<'a>(sk: &'a Sketch, c: &Constraint) -> (Constraint, Vec<&'a str>, Vec<&'a str>) {
    let (ps, cs) = c.kind.indices();
    let mut c = c.clone();
    c.kind.remap(&|_| Some(0), &|_| Some(0));
    (
        c,
        ps.iter().filter_map(|p| sk.points.get(*p)).map(|p| p.id.as_str()).collect(),
        cs.iter().filter_map(|k| sk.curves.get(*k)).map(|k| k.id.as_str()).collect(),
    )
}

/// What of the sketch a group's constraints may name: its member curves, its member points (a
/// member curve's, or one that is a member on its own), and its axis line and that line's points.
struct Reach {
    curves: HashSet<usize>,
    points: HashSet<usize>,
    axis: Option<usize>,
    axis_points: Vec<usize>,
}

impl Reach {
    /// Does `k` name only what the group reaches, and at least one member?
    fn holds(&self, k: &ConstraintKind) -> bool {
        let (ps, cs) = k.indices();
        let member = ps.iter().any(|p| self.points.contains(p)) || cs.iter().any(|c| self.curves.contains(c));
        member
            && ps.iter().all(|p| self.points.contains(p) || self.axis_points.contains(p))
            && cs.iter().all(|c| self.curves.contains(c) || Some(*c) == self.axis)
    }
}

/// Whether curves can be group members, with the sketch's curves and group memberships looked up
/// once, so a group of a whole inserted drawing takes time in proportion to it.
struct MemberCheck<'a> {
    index: HashMap<&'a str, usize>,
    owner: HashMap<&'a str, &'a SketchGroup>,
    except: Option<&'a str>,
}

impl<'a> MemberCheck<'a> {
    fn new(sk: &'a Sketch, except: Option<&'a str>) -> Self {
        let mut index: HashMap<&str, usize> = HashMap::with_capacity(sk.curves.len());
        for (i, c) in sk.curves.iter().enumerate() {
            index.entry(c.id.as_str()).or_insert(i);
        }
        let mut owner: HashMap<&str, &SketchGroup> = HashMap::new();
        for b in &sk.groups {
            for c in [&b.axis].into_iter().chain(&b.curves) {
                owner.entry(c.as_str()).or_insert(b);
            }
        }
        MemberCheck { index, owner, except }
    }

    /// Curve `id` (its index) when it can be a member, or why not.
    fn member(&self, sk: &Sketch, id: &str) -> Result<usize> {
        let c = self.index.get(id).copied().ok_or_else(|| SketchError::Unknown(id.into()))?;
        if let Some(b) = self.owner.get(id).filter(|b| Some(b.id.as_str()) != self.except) {
            return Err(SketchError::Invalid(if b.axis == id {
                format!("`{id}` is the axis of group {}", b.label())
            } else {
                format!("`{id}` is already part of group {}", b.label())
            }));
        }
        if self.owner.get(id).is_some_and(|b| b.axis == id) {
            return Err(SketchError::Invalid(format!("`{id}` is the group's own axis")));
        }
        if sk.is_linked_curve(c) && !sk.is_text_curve(c) {
            return Err(SketchError::Invalid(format!("`{id}` is projected from the model: break the link before making a group of it")));
        }
        if sk.offset_distance(id).is_some() {
            return Err(SketchError::Invalid(format!("`{id}` is the output of an offset: break the offset association before making a group of it")));
        }
        Ok(c)
    }
}

impl Sketch {
    /// Is the text link `link` carried by a closed sketch group?
    pub fn is_closed_group_text_link(&self, link: &str) -> bool {
        self.groups.iter().any(|b| !b.is_open() && b.texts.iter().any(|t| t.link == link))
    }

    /// The ids of all text links carried by closed sketch groups.
    pub(crate) fn closed_group_text_links(&self) -> HashSet<&str> {
        self.groups.iter().filter(|b| !b.is_open()).flat_map(|b| b.texts.iter().map(|t| t.link.as_str())).collect()
    }

    /// Is point `pi` owned by a text link carried by a closed sketch group?
    pub fn is_closed_group_text_point(&self, pi: usize) -> bool {
        !self.groups.is_empty() && self.points.get(pi).and_then(|p| p.link.as_deref()).is_some_and(|l| self.is_closed_group_text_link(l))
    }

    /// Is curve `ci` owned by a text link carried by a closed sketch group?
    pub fn is_closed_group_text_curve(&self, ci: usize) -> bool {
        !self.groups.is_empty() && self.curves.get(ci).and_then(|c| c.link.as_deref()).is_some_and(|l| self.is_closed_group_text_link(l))
    }

    /// The closed sketch group carrying sketch pattern `pattern`, if any.
    pub fn group_carrying_pattern(&self, pattern: &str) -> Option<&SketchGroup> {
        self.groups.iter().find(|b| !b.is_open() && b.patterns.iter().any(|gp| gp.pattern == pattern))
    }

    /// Is sketch pattern `pattern` carried by a closed sketch group?
    pub fn is_closed_group_pattern(&self, pattern: &str) -> bool {
        !self.groups.is_empty() && self.group_carrying_pattern(pattern).is_some()
    }

    /// If `group_id` is a copy group created by a sketch pattern, return that pattern and its
    /// seed group id.
    pub fn pattern_copy_group(&self, group_id: &str) -> Option<(&crate::pattern::SketchPattern, &str)> {
        for pat in &self.patterns {
            for inst in &pat.instances {
                for (seed, copy) in &inst.groups {
                    if copy == group_id {
                        return Some((pat, seed.as_str()));
                    }
                }
            }
        }
        None
    }

    /// The sketch patterns that copy `group_id` as a seed group.
    pub fn patterns_of_seed_group(&self, group_id: &str) -> Vec<&crate::pattern::SketchPattern> {
        self.patterns
            .iter()
            .filter(|pat| pat.groups.iter().any(|g| g == group_id) || pat.instances.iter().any(|i| i.groups.iter().any(|(s, _)| s == group_id)))
            .collect()
    }

    /// The ids of all constraints held by `group`: its own `held` list plus (while closed) every
    /// relation and spacing dimension of every pattern in `group.patterns`.
    pub fn group_held_constraint_ids<'a>(&'a self, group: &'a SketchGroup) -> HashSet<&'a str> {
        let mut out: HashSet<&'a str> = group.held.iter().map(String::as_str).collect();
        if group.is_open() || group.patterns.is_empty() {
            return out;
        }
        let pats: HashSet<&str> = group.patterns.iter().map(|gp| gp.pattern.as_str()).collect();
        for pat in &self.patterns {
            if pats.contains(pat.id.as_str()) {
                for inst in &pat.instances {
                    out.extend(inst.constraints.iter().map(String::as_str));
                }
            }
        }
        for c in &self.constraints {
            if let ConstraintKind::PatternSpacing { pattern, .. } = &c.kind
                && pats.contains(pattern.as_str())
            {
                out.insert(c.id.as_str());
            }
        }
        out
    }

    /// The ids of all constraints currently held by any closed group (directly in `held` or via a
    /// carried pattern), collected once to avoid per-constraint rescanning in transforms.
    pub fn all_held_constraint_ids(&self) -> HashSet<&str> {
        let mut out: HashSet<&str> = HashSet::new();
        let mut carried_pats: HashSet<&str> = HashSet::new();
        for b in self.groups.iter().filter(|b| !b.is_open()) {
            out.extend(b.held.iter().map(String::as_str));
            carried_pats.extend(b.patterns.iter().map(|gp| gp.pattern.as_str()));
        }
        if !carried_pats.is_empty() {
            for pat in &self.patterns {
                if carried_pats.contains(pat.id.as_str()) {
                    for inst in &pat.instances {
                        out.extend(inst.constraints.iter().map(String::as_str));
                    }
                }
            }
            for c in &self.constraints {
                if let ConstraintKind::PatternSpacing { pattern, .. } = &c.kind
                    && carried_pats.contains(pattern.as_str())
                {
                    out.insert(c.id.as_str());
                }
            }
        }
        out
    }

    /// The closed group that holds constraint `id` (either directly in `held` or through a
    /// carried pattern), if any.
    pub fn holding_group(&self, id: &str) -> Option<&SketchGroup> {
        self.groups
            .iter()
            .find(|b| !b.is_open() && (b.held.iter().any(|h| h == id) || (!b.patterns.is_empty() && self.group_held_constraint_ids(b).contains(id))))
    }

    /// The rigid frame and current length of group axis `axis`.
    pub(crate) fn axis_frame(&self, axis: &str) -> Option<(Rigid2, f64)> {
        let (o, x) = self.curve_index(axis).and_then(|a| self.curves.get(a)).and_then(|c| c.kind.ends())?;
        let (o, x) = (self.point(o)?, self.point(x)?);
        let len = o.dist(x);
        if !(len.is_finite() && len > 1e-12) {
            return None;
        }
        Some((Rigid2::onto(Vec2::ZERO, Vec2::X, o, x - o)?, len))
    }

    /// The origin and angle (radians) of group axis `axis`, if it resolves to a non-degenerate
    /// line.
    pub fn group_axis_pose(&self, axis: &str) -> Option<(Vec2, f64)> {
        let (frame, _) = self.axis_frame(axis)?;
        Some((frame.point(Vec2::ZERO), frame.angle()))
    }

    /// The rigid frame of the group carrying text link `link_id`, if any. Closed-path text in a
    /// group anchors to the highest point in this frame so turning the group turns the text with
    /// it; Ungroup removes the group so the text returns to the top of the sketch.
    pub(crate) fn text_group_frame(&self, link_id: &str) -> Option<Rigid2> {
        let group = self.groups.iter().find(|b| b.texts.iter().any(|t| t.link == link_id))?;
        self.axis_frame(&group.axis).map(|(frame, _)| frame)
    }

    /// Update each closed group's member text sources from its current axis pose so `LinkSource::Text`
    /// stays in step with where the group moved, turned and, in free scale, scaled. Pose expressions
    /// (`x`, `y`, `angle`, `height`, `letter_spacing`, `width`) are cleared only when the group actually
    /// changed that value. Returns `false` (leaving text sources untouched) if any closed group's
    /// resulting text pose or size would be out of range.
    pub fn sync_group_texts(&mut self) -> bool {
        if self.groups.is_empty() || self.links.is_empty() {
            return true;
        }
        let mut updates = Vec::new();
        for b in self.groups.iter().filter(|b| !b.is_open() && !b.texts.is_empty()) {
            let Some((frame, len)) = self.axis_frame(&b.axis) else {
                return false;
            };
            let scale_len = if b.scale == GroupScale::Free { len } else { b.length };
            if !(scale_len.is_finite() && scale_len > 1e-12 && b.length.is_finite() && b.length > 1e-12) {
                return false;
            }
            let ratio = scale_len / b.length;
            if !(ratio.is_finite() && ratio > 1e-12) {
                return false;
            }
            let axis_angle = frame.angle();
            for gt in &b.texts {
                let new_at = frame.point(Vec2::new(gt.at[0], gt.at[1]) * len);
                let new_angle = axis_angle + gt.angle;
                let new_height = gt.height * scale_len;
                if !in_range(new_at) || !new_angle.is_finite() || !valid_text_height(new_height) {
                    return false;
                }
                let new_ls = if gt.letter_spacing != 0.0 {
                    let v = gt.letter_spacing * scale_len;
                    if !(v.is_finite() && v.abs() <= 1e5) {
                        return false;
                    }
                    Some(v)
                } else {
                    None
                };
                let Some(new_width) = crate::text::scaled_box_width(gt.width, scale_len) else { return false };
                let Some((index, link)) = self.links.iter().enumerate().find(|(_, link)| link.id == gt.link) else { continue };
                let LinkSource::Text { style, angle, .. } = &link.source else { continue };
                let flip = style.path.as_deref().is_some_and(|path| self.text_path_swaps_ends(path, new_angle - angle));
                updates.push((index, new_at, new_angle, new_height, new_ls, new_width, flip));
            }
        }
        for (index, new_at, new_angle, new_height, new_ls, new_width, flip) in updates {
            if let Some(LinkSource::Text { at, height, angle, style, exprs, .. }) = self.links.get_mut(index).map(|l| &mut l.source) {
                let delta = new_at - *at;
                if delta.x.abs() > 1e-9 {
                    exprs.x = None;
                }
                if delta.y.abs() > 1e-9 {
                    exprs.y = None;
                }
                if (new_angle - *angle).abs() > 1e-9 {
                    exprs.angle = None;
                }
                if (new_height - *height).abs() > 1e-9 {
                    exprs.height = None;
                }
                style.reverse ^= flip;
                *at = new_at;
                *angle = new_angle;
                *height = new_height;
                if let Some(ls) = new_ls {
                    if (ls - style.letter_spacing).abs() > 1e-9 {
                        exprs.letter_spacing = None;
                    }
                    style.letter_spacing = ls;
                }
                if new_width > 0.0 {
                    if (new_width - style.width).abs() > 1e-9 {
                        exprs.width = None;
                    }
                    style.width = new_width;
                }
            }
        }
        true
    }

    /// Update both closed-group text sources and closed-group pattern parameters atomically from
    /// each closed group's current axis pose. Returns `false` (leaving links and patterns
    /// untouched) if either would go out of range.
    pub fn sync_group_sources(&mut self) -> bool {
        let has_texts = self.groups.iter().any(|b| !b.is_open() && !b.texts.is_empty());
        let has_patterns = self.groups.iter().any(|b| !b.is_open() && !b.patterns.is_empty());
        if !has_texts && !has_patterns {
            return true;
        }
        let saved_links = (has_texts && has_patterns).then(|| self.links.clone());
        if has_texts && !self.sync_group_texts() {
            return false;
        }
        if has_patterns && !self.sync_group_patterns() {
            if let Some(links) = saved_links {
                self.links = links;
            }
            return false;
        }
        true
    }

    /// Update each closed group's carried sketch patterns from its current axis pose so
    /// rectangular directions, spacings, offsets and `PatternPoint` relations stay in step with
    /// where the group moved, turned and, in free scale, scaled. External `direction`/`direction2`
    /// line references are kept unless the group turned relative to them. Returns `false` (leaving
    /// patterns and constraints untouched) if any resulting value would be out of range.
    pub fn sync_group_patterns(&mut self) -> bool {
        if self.groups.is_empty() || self.patterns.is_empty() {
            return true;
        }
        let line_dir = |sk: &Sketch, id: &str| -> Option<Vec2> {
            let ci = sk.curve_index(id)?;
            let (a, b) = sk.curves.get(ci)?.kind.ends()?;
            cad_geom::sketch::line_direction(sk.point(a)?, sk.point(b)?)
        };
        struct PatternSync {
            index: usize,
            kind: crate::pattern::SketchPatternKind,
            scaled1: bool,
            scaled2: bool,
            new_spacing: f64,
            new_spacing2: f64,
            displacements: Vec<(Vec<String>, Vec2, [Option<(usize, Vec2)>; 2])>,
        }
        let mut updates: Vec<PatternSync> = Vec::new();
        for b in self.groups.iter().filter(|b| !b.is_open() && !b.patterns.is_empty()) {
            let Some((frame, len)) = self.axis_frame(&b.axis) else {
                return false;
            };
            let scale_len = if b.scale == GroupScale::Free { len } else { b.length };
            if !(scale_len.is_finite() && scale_len > 1e-12 && b.length.is_finite() && b.length > 1e-12) {
                return false;
            }
            let ratio = scale_len / b.length;
            if !(ratio.is_finite() && ratio > 1e-12) {
                return false;
            }
            let member_curves: HashSet<&str> = b.curves.iter().map(String::as_str).collect();
            for gp in &b.patterns {
                let Some(index) = self.patterns.iter().position(|p| p.id == gp.pattern) else { continue };
                let Some(pat) = self.patterns.get(index) else { continue };
                let mut kind = pat.kind.clone();
                let (mut scaled1, mut scaled2, mut new_sp1, mut new_sp2) = (false, false, 0.0, 0.0);
                if let crate::pattern::SketchPatternKind::Rectangular {
                    dir,
                    dir2,
                    direction,
                    direction2,
                    count,
                    spacing,
                    count2,
                    spacing2,
                    alignment,
                    alignment2,
                    row,
                    row2,
                    ..
                } = &mut kind
                {
                    if let Some(local_d1) = gp.dir {
                        let Some(want_d1) = cad_geom::sketch::line_direction(Vec2::ZERO, frame.vector(local_d1)) else { return false };
                        if let Some(lid) = direction.as_deref() {
                            if !member_curves.contains(lid) {
                                let aligned = line_dir(self, lid).is_some_and(|u| u.dist(want_d1) <= 1e-6);
                                if !aligned {
                                    *direction = None;
                                    *dir = want_d1;
                                }
                            }
                        } else {
                            *dir = want_d1;
                        }
                    }
                    if let Some(local_d2) = gp.dir2 {
                        let Some(want_d2) = cad_geom::sketch::line_direction(Vec2::ZERO, frame.vector(local_d2)) else { return false };
                        if let Some(lid) = direction2.as_deref() {
                            if !member_curves.contains(lid) {
                                let aligned = line_dir(self, lid).is_some_and(|u| u.dist(want_d2) <= 1e-6);
                                if !aligned {
                                    *direction2 = None;
                                    *dir2 = Some(want_d2);
                                }
                            }
                        } else if dir2.is_some() {
                            *dir2 = Some(want_d2);
                        }
                    }
                    let ns1 = gp.spacing * scale_len;
                    let ns2 = gp.spacing2 * scale_len;
                    if !(ns1.is_finite() && ns1.abs() <= crate::MAX_COORD && ns2.is_finite() && ns2.abs() <= crate::MAX_COORD) {
                        return false;
                    }
                    let no1: Vec<f64> = gp.offsets.iter().map(|v| v * scale_len).collect();
                    let no2: Vec<f64> = gp.offsets2.iter().map(|v| v * scale_len).collect();
                    if no1.iter().chain(&no2).any(|v| !v.is_finite() || v.abs() > crate::MAX_COORD) {
                        return false;
                    }
                    scaled1 = (ns1 - *spacing).abs() > 1e-9
                        || (no1.len() == row.offsets.len() && no1.iter().zip(&row.offsets).any(|(a, b)| (a - b).abs() > 1e-9));
                    scaled2 = (ns2 - *spacing2).abs() > 1e-9
                        || (no2.len() == row2.offsets.len() && no2.iter().zip(&row2.offsets).any(|(a, b)| (a - b).abs() > 1e-9));
                    *spacing = ns1;
                    *spacing2 = ns2;
                    new_sp1 = ns1;
                    new_sp2 = ns2;
                    if !no1.is_empty() && no1.len() == *count {
                        row.offsets = no1;
                    }
                    if !no2.is_empty() && no2.len() == *count2 {
                        row2.offsets = no2;
                    }
                    let rescale_row = |row: &mut crate::pattern::SketchPatternRow,
                                       count: usize,
                                       sp: f64,
                                       align: crate::pattern::PatternAlignment,
                                       captured_extent: Option<&str>,
                                       captured_list: &[String]|
                     -> bool {
                        match row.distance {
                            crate::pattern::PatternDistance::CountSpacing | crate::pattern::PatternDistance::CountTotal => true,
                            crate::pattern::PatternDistance::CountExtent => {
                                if let Some(orig) = captured_extent {
                                    let Some(scaled) = scale_length_expr(orig, ratio) else { return false };
                                    row.extent = Some(scaled);
                                    return true;
                                }
                                let ext = (count.saturating_sub(1) as f64) * sp.abs();
                                if !(ext.is_finite() && ext <= crate::MAX_COORD) {
                                    return false;
                                }
                                row.extent = Some(format!("{ext} mm"));
                                true
                            }
                            crate::pattern::PatternDistance::SpacingExtent => {
                                if let Some(orig) = captured_extent {
                                    let Some(scaled) = scale_length_expr(orig, ratio) else { return false };
                                    row.extent = Some(scaled);
                                    return true;
                                }
                                let span = if !row.offsets.is_empty() {
                                    let lo = row.offsets.iter().copied().fold(f64::INFINITY, f64::min);
                                    let hi = row.offsets.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                                    (hi - lo).abs()
                                } else {
                                    (count.saturating_sub(1) as f64) * sp.abs()
                                };
                                row.extent = Some(format!("{span} mm"));
                                true
                            }
                            crate::pattern::PatternDistance::CountList => {
                                if !captured_list.is_empty() {
                                    let mut scaled_list = Vec::with_capacity(captured_list.len());
                                    for item in captured_list {
                                        let Some(s) = scale_length_expr(item, ratio) else { return false };
                                        scaled_list.push(s);
                                    }
                                    row.spacing_list = scaled_list;
                                    return true;
                                }
                                let gaps: Vec<f64> = if !row.offsets.is_empty() {
                                    if align == crate::pattern::PatternAlignment::Center {
                                        let mut out = Vec::new();
                                        let mut prev = 0.0;
                                        for &off in row.offsets.iter().skip(1).step_by(2) {
                                            let g = (off.abs() - prev).abs();
                                            if g > 1e-12 {
                                                out.push(g);
                                            }
                                            prev = off.abs();
                                        }
                                        out
                                    } else {
                                        row.offsets.windows(2).map(|w| (w[1] - w[0]).abs()).filter(|g| *g > 1e-12).collect()
                                    }
                                } else if sp.abs() > 1e-12 {
                                    vec![sp.abs()]
                                } else {
                                    Vec::new()
                                };
                                if !gaps.is_empty() {
                                    row.spacing_list = gaps.into_iter().map(|g| format!("{g} mm")).collect();
                                }
                                true
                            }
                        }
                    };
                    let group_scaled = (ratio - 1.0).abs() > 1e-9;
                    if (scaled1 || group_scaled) && !rescale_row(row, *count, *spacing, *alignment, gp.extent.as_deref(), &gp.spacing_list) {
                        return false;
                    }
                    if (scaled2 || group_scaled) && !rescale_row(row2, *count2, *spacing2, *alignment2, gp.extent2.as_deref(), &gp.spacing_list2) {
                        return false;
                    }
                }
                let mut displacements = Vec::with_capacity(pat.instances.len());
                for inst in &pat.instances {
                    let (offset, directions) = crate::pattern::linear_displacement(self, &kind, inst.index, Vec2::ZERO);
                    if !offset.x.is_finite()
                        || !offset.y.is_finite()
                        || offset.x.abs() > crate::MAX_COORD
                        || offset.y.abs() > crate::MAX_COORD
                        || directions
                            .into_iter()
                            .flatten()
                            .any(|(_, d)| !d.x.is_finite() || !d.y.is_finite() || d.x.abs() > crate::MAX_COORD || d.y.abs() > crate::MAX_COORD)
                    {
                        return false;
                    }
                    displacements.push((inst.constraints.clone(), offset, directions));
                }
                updates.push(PatternSync { index, kind, scaled1, scaled2, new_spacing: new_sp1, new_spacing2: new_sp2, displacements });
            }
        }
        if updates.is_empty() {
            return true;
        }
        let c_indices: HashMap<String, usize> = self.constraints.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
        for u in updates {
            let pat_id = {
                let Some(pat) = self.patterns.get_mut(u.index) else { continue };
                pat.kind = u.kind;
                if u.scaled1 {
                    pat.expressions.remove("spacing");
                }
                if u.scaled2 {
                    pat.expressions.remove("spacing2");
                }
                pat.id.clone()
            };
            for (cids, offset, directions) in u.displacements {
                for cid in &cids {
                    if let Some(&ci) = c_indices.get(cid)
                        && let Some(c) = self.constraints.get_mut(ci)
                        && let ConstraintKind::PatternPoint { offset: o, directions: d, .. } = &mut c.kind
                    {
                        *o = offset;
                        *d = directions;
                    }
                }
            }
            for c in &mut self.constraints {
                if c.param.is_none()
                    && !c.driven
                    && let ConstraintKind::PatternSpacing { pattern, second, value } = &mut c.kind
                    && *pattern == pat_id
                {
                    if *second && u.scaled2 {
                        *value = u.new_spacing2;
                    } else if !*second && u.scaled1 {
                        *value = u.new_spacing;
                    }
                }
            }
        }
        true
    }

    /// Update the closed group carrying text `link_id` after that text's outlines were rebuilt
    /// (for example when a text parameter changed its words or a path text was relayed): the group
    /// takes the link's current curves, points and radii while keeping its frame and held constraints.
    pub fn recapture_group_text(&mut self, link_id: &str) {
        self.try_recapture_group_text(link_id);
    }

    /// Refuse an outline that cannot be captured, leaving the group and held dimensions unchanged.
    pub(crate) fn try_recapture_group_text(&mut self, link_id: &str) -> bool {
        let Some(index) = self.groups.iter().position(|b| !b.is_open() && b.texts.iter().any(|t| t.link == link_id)) else {
            return true;
        };
        let Some(b) = self.groups.get(index).cloned() else { return false };
        let mut members: Vec<usize> = b
            .curves
            .iter()
            .filter_map(|id| self.curve_index(id))
            .filter(|ci| self.curves.get(*ci).is_some_and(|c| c.link.as_deref() != Some(link_id)))
            .collect();
        for ci in self.link_curves(link_id) {
            if !members.contains(&ci) {
                members.push(ci);
            }
        }
        if members.is_empty() || members.len() > MAX_GROUP_CURVES {
            return false;
        }
        let loose = self.loose_points(&b);
        let saved_length = self.axis_length(&b).filter(|l| l.is_finite() && *l > 0.0).unwrap_or(b.length);
        let saved_held = b.held.clone();
        let old_curves = b.curves.clone();
        let group_id = b.id.clone();
        let mut next = b.clone();
        if self.capture(&mut next, &members, &loose).is_ok() {
            next.held = saved_held.into_iter().filter(|h| self.constraints.iter().any(|c| c.id == *h)).collect();
            if b.scale == GroupScale::Fixed && (next.length - saved_length).abs() <= 1e-6 * saved_length.max(1.0) {
                next.length = saved_length;
            }
            if check_group(&next).is_ok() {
                let has_copies = !self.patterns_of_seed_group(&group_id).is_empty();
                let backup = has_copies.then(|| self.clone());
                if self.group_was_rescaled(&b) {
                    self.drop_rescaled_spacings(&b.patterns);
                }
                self.rescale_held(index);
                if let Some(slot) = self.groups.get_mut(index) {
                    *slot = next;
                } else {
                    if let Some(prev) = backup {
                        *self = prev;
                    }
                    return false;
                }
                if has_copies && self.sync_patterned_group_copies(&group_id, Some(&old_curves), None).is_err() {
                    if let Some(prev) = backup {
                        *self = prev;
                    }
                    return false;
                }
                return true;
            }
        }
        false
    }

    /// The group that has curve `id` as a member, or as its axis.
    pub fn group_of(&self, id: &str) -> Option<&SketchGroup> {
        self.groups.iter().find(|b| b.axis == id || b.curves.iter().any(|c| c == id))
    }

    /// The group that has curve `id` as a member (not as its axis).
    pub fn group_with_member(&self, id: &str) -> Option<&SketchGroup> {
        self.groups.iter().find(|b| b.curves.iter().any(|c| c == id))
    }

    /// Why curve `id` cannot be changed on its own: it is a member of a group that is not open
    /// for editing its contents.
    pub fn group_refusal(&self, id: &str) -> Option<String> {
        let group = self.group_with_member(id).filter(|b| !b.is_open())?;
        Some(format!("`{id}` is part of group {}, which keeps its shape: open it with Edit Group Contents to change it", group.label()))
    }

    /// The constraints group `b` holds, or for an open group those it will hold when it closes
    /// as it is now.
    pub fn would_hold(&self, b: &SketchGroup) -> Vec<String> {
        if !b.is_open() {
            return b.held.clone();
        }
        // Closing takes in what was drawn while it was open, so ask a copy that closes it.
        let mut copy = self.clone();
        copy.close_group(&b.id).ok().and_then(|closed| closed.made).map(|made| made.held).unwrap_or_default()
    }

    /// The group open for editing its contents, if one is.
    pub fn open_group_now(&self) -> Option<&SketchGroup> {
        self.groups.iter().find(|b| b.is_open())
    }

    /// The closed group that has the curve or point `id` (a member point, or a line's
    /// `mid:` point) as a member.
    pub fn closed_group_with(&self, id: &str) -> Option<&SketchGroup> {
        if self.groups.iter().all(SketchGroup::is_open) {
            return None;
        }
        let curve = id.strip_prefix("mid:").unwrap_or(id);
        if let Some(b) = self.group_with_member(curve) {
            return (!b.is_open()).then_some(b);
        }
        let p = self.resolve_point(id)?;
        let pid = self.points.get(p)?.id.as_str();
        self.groups.iter().filter(|b| !b.is_open()).find(|b| b.points.iter().any(|(q, _)| q == pid))
    }

    /// While a group is open: per point, whether it may move (one of the group's points or a point
    /// made since it opened, that no curve outside uses), and per curve, whether it is one of the
    /// group's curves or of those drawn since it opened. `None` while no group is open.
    pub fn open_contents(&self) -> Option<(Vec<bool>, Vec<bool>)> {
        let (axis, open) = self.groups.iter().find_map(|b| b.open.as_ref().map(|o| (b.axis.as_str(), o)))?;
        let outside: HashSet<&str> = open.outside.iter().map(String::as_str).chain(std::iter::once(axis)).collect();
        let inside: Vec<bool> = self.curves.iter().map(|c| !outside.contains(c.id.as_str())).collect();
        let others: HashSet<&str> = open.points.iter().map(String::as_str).collect();
        let mut free: Vec<bool> = self.points.iter().map(|p| !others.contains(p.id.as_str())).collect();
        for (_, curve) in self.curves.iter().enumerate().filter(|(c, _)| !inside.get(*c).copied().unwrap_or(false)) {
            for p in curve.kind.point_ids() {
                if let Some(f) = free.get_mut(p) {
                    *f = false;
                }
            }
        }
        Some((free, inside))
    }

    /// Per constraint: held by a closed group (kept, not solved). `None` when no constraint is
    /// held.
    pub(crate) fn held_mask(&self) -> Option<Vec<bool>> {
        if self.groups.iter().all(|b| b.is_open() || (b.held.is_empty() && b.patterns.is_empty())) {
            return None;
        }
        let mut held: HashSet<&str> = HashSet::new();
        for b in self.groups.iter().filter(|b| !b.is_open()) {
            held.extend(self.group_held_constraint_ids(b));
        }
        if held.is_empty() {
            return None;
        }
        Some(self.constraints.iter().map(|c| held.contains(c.id.as_str())).collect())
    }

    /// Is the constraint with this id held by a closed group?
    pub fn is_held(&self, id: &str) -> bool {
        self.holding_group(id).is_some()
    }

    /// Every group's rows, by index, leaving out what no longer resolves.
    pub(crate) fn frame_rows(&self) -> Vec<FrameRows> {
        if self.groups.is_empty() {
            return Vec::new();
        }
        let points: HashMap<&str, usize> = self.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
        let curves: HashMap<&str, usize> = self.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        // A copy group of an active pattern gets its axis length directly from its seed group's
        // axis through its two `PatternPoint` constraints, so emitting `FrameLength` on the copy
        // would add a redundant row and prevent Free-scale propagation.
        let copy_groups: HashSet<&str> = self
            .patterns
            .iter()
            .filter(|p| !self.is_closed_group_pattern(&p.id))
            .flat_map(|p| p.instances.iter().flat_map(|i| i.groups.iter().map(|(_, copy)| copy.as_str())))
            .collect();
        let mut out = Vec::with_capacity(self.groups.len());
        for b in self.groups.iter().filter(|b| !b.is_open()) {
            let Some(CurveKind::Line { a, b: x }) = curves.get(b.axis.as_str()).and_then(|i| self.curves.get(*i)).map(|c| &c.kind) else {
                continue;
            };
            if !(b.length.is_finite() && b.length > 0.0) || a == x {
                continue;
            }
            let finite = |v: &[f64]| v.iter().all(|x| x.is_finite());
            let scale = if copy_groups.contains(b.id.as_str()) { GroupScale::Free } else { b.scale };
            out.push(FrameRows {
                o: *a,
                x: *x,
                scale,
                length: b.length,
                points: b
                    .points
                    .iter()
                    .filter(|(_, uv)| finite(uv))
                    .filter_map(|(id, uv)| points.get(id.as_str()).map(|i| (*i, *uv)))
                    .filter(|(i, _)| i != a && i != x)
                    .collect(),
                radii: b
                    .radii
                    .iter()
                    .filter(|(_, k)| k.is_finite())
                    .filter_map(|(id, k)| curves.get(id.as_str()).map(|i| (*i, *k)))
                    .filter(|(i, _)| {
                        self.curves
                            .get(*i)
                            .is_some_and(|c| matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. } | CurveKind::EllipticalArc { .. }))
                    })
                    .collect(),
            });
        }
        out
    }

    /// Make a group of the curves `ids` where they are now (nothing moves): a new construction
    /// line, the axis, starts at `origin` (a point index; default the centre of the curves'
    /// bounding box) and runs along sketch +X for half the box diagonal, rounded to a tidy length.
    /// The constraints wholly inside the curves are held. Naming any curve of a text or sketch
    /// pattern includes the whole text or pattern. Refuses an empty or degenerate set, an unknown
    /// curve, a text on a path without its path, and curves that cannot be members: in another
    /// group, projected and offset outputs.
    pub fn make_group(&mut self, ids: &[String], scale: GroupScale, origin: Option<usize>, name: Option<String>) -> Result<GroupMade> {
        self.make_posed_group(ids, scale, origin.map_or(Anchor::Middle, Anchor::Point), 0.0, name)
    }

    /// [`Sketch::make_group`] with the group origin at the sketch position `at` and its axis
    /// turned `angle` (radians, counter-clockwise) from sketch +X, as Insert as group places a
    /// drawing's group: at the drawing's placement anchor, along its insert angle. The axis is
    /// half the curves' bounding-box diagonal long (rounded to a tidy length), however far `at`
    /// lies from them.
    pub fn make_group_at(&mut self, ids: &[String], scale: GroupScale, at: Vec2, angle: f64, name: Option<String>) -> Result<GroupMade> {
        if !(angle.is_finite() && in_range(at)) {
            return Err(SketchError::Invalid("the group's axis would lie out of range".into()));
        }
        self.make_posed_group(ids, scale, Anchor::At(at), angle, name)
    }

    /// [`Sketch::make_group`] with its origin at `anchor` and its axis `angle` radians from +X.
    fn make_posed_group(&mut self, ids: &[String], scale: GroupScale, anchor: Anchor, angle: f64, name: Option<String>) -> Result<GroupMade> {
        self.all_or_nothing(|sk| sk.make_posed_group_now(ids, scale, anchor, angle, name))
    }

    /// Run `f`, leaving the sketch as it was when `f` fails part way.
    fn all_or_nothing<T>(&mut self, f: impl FnOnce(&mut Sketch) -> Result<T>) -> Result<T> {
        let before = self.clone();
        let out = f(self);
        if out.is_err() {
            *self = before;
        }
        out
    }

    fn make_posed_group_now(&mut self, ids: &[String], scale: GroupScale, anchor: Anchor, angle: f64, name: Option<String>) -> Result<GroupMade> {
        let members = self.group_members(ids, None)?;
        let pattern_loose = self.pattern_loose_points(None, &members, None);
        let mut points = self.member_points(&members);
        for &p in &pattern_loose {
            if !points.contains(&p) {
                points.push(p);
            }
        }
        let (lo, hi) = self.members_box(&members).ok_or_else(|| SketchError::Invalid("the curves have no size to make a group of".into()))?;
        let diagonal = lo.dist(hi);
        if !(diagonal.is_finite() && diagonal > 1e-6) {
            return Err(SketchError::Invalid("the curves have no size to make a group of".into()));
        }
        let name = group_name(name)?;
        let (origin, at) = match anchor {
            Anchor::Point(p) => (Some(p), self.point(p).ok_or_else(|| SketchError::Unknown(format!("point {p}")))?),
            Anchor::Middle => (None, lo.lerp(hi, 0.5)),
            Anchor::At(at) => (None, at),
        };
        // A position away from the curves (a file origin far from its drawing) keeps the axis
        // the curves' own size; a point or the middle reaches to the farthest member.
        let length = match anchor {
            Anchor::At(_) => tidy(diagonal / 2.0),
            Anchor::Point(_) | Anchor::Middle => {
                let reach = points.iter().filter_map(|p| self.point(*p)).map(|p| p.dist(at)).fold(0.0_f64, f64::max);
                tidy(reach.max(diagonal / 2.0))
            }
        };
        let end = at + Vec2::from_angle(angle) * length;
        if !(length.is_finite() && length > 0.0) || !in_range(at) || !in_range(end) {
            return Err(SketchError::Invalid("the group's axis would lie out of range".into()));
        }
        let o = self.add_point(at, None)?;
        let x = self.add_point(end, None)?;
        let axis_index = self.add_curve(CurveKind::Line { a: o, b: x }, None)?;
        if let Some(axis) = self.curves.get_mut(axis_index) {
            axis.construction = true;
        }
        let axis = self.curves.get(axis_index).map(|c| c.id.clone()).unwrap_or_default();
        let origin_id = self.points.get(o).map(|p| p.id.clone()).unwrap_or_default();
        if let Some(p) = origin.filter(|p| !points.contains(p)) {
            self.add_constraint(ConstraintKind::Coincident { p: o, q: p }, None)?;
        }
        let id = self.fresh("grp")?;
        let mut group = SketchGroup {
            id: id.clone(),
            name,
            curves: Vec::new(),
            axis: axis.clone(),
            scale,
            length,
            points: Vec::new(),
            radii: Vec::new(),
            texts: Vec::new(),
            patterns: Vec::new(),
            held: Vec::new(),
            loose: Vec::new(),
            show_held: false,
            open: None,
        };
        self.capture(&mut group, &members, &pattern_loose)?;
        check_group(&group)?;
        let held = group.held.clone();
        self.groups.push(group);
        Ok(GroupMade { group: id, axis, origin: origin_id, held })
    }

    /// [`Sketch::make_group`] on an existing line as the axis (its start the group origin), as
    /// a paste of a whole group with its axis does.
    pub fn make_group_on(&mut self, ids: &[String], axis: &str, scale: GroupScale, name: Option<String>) -> Result<GroupMade> {
        self.all_or_nothing(|sk| sk.make_group_on_now(ids, axis, scale, name))
    }

    fn make_group_on_now(&mut self, ids: &[String], axis: &str, scale: GroupScale, name: Option<String>) -> Result<GroupMade> {
        let members = self.group_members(ids, None)?;
        let pattern_loose = self.pattern_loose_points(None, &members, None);
        let a = self.curve_index(axis).ok_or_else(|| SketchError::Unknown(axis.into()))?;
        if members.contains(&a) || self.group_of(axis).is_some() {
            return Err(SketchError::Invalid(format!("`{axis}` cannot be a group's axis and a member")));
        }
        let Some((o, _)) = self.curves.get(a).filter(|c| matches!(c.kind, CurveKind::Line { .. })).and_then(|c| c.kind.ends()) else {
            return Err(SketchError::WrongKind(axis.into(), "a group's axis must be a line".into()));
        };
        let origin = self.points.get(o).map(|p| p.id.clone()).unwrap_or_default();
        let name = group_name(name)?;
        let id = self.fresh("grp")?;
        let mut group = SketchGroup {
            id: id.clone(),
            name,
            curves: Vec::new(),
            axis: axis.into(),
            scale,
            length: 0.0,
            points: Vec::new(),
            radii: Vec::new(),
            texts: Vec::new(),
            patterns: Vec::new(),
            held: Vec::new(),
            loose: Vec::new(),
            show_held: false,
            open: None,
        };
        self.capture(&mut group, &members, &pattern_loose)?;
        check_group(&group)?;
        let held = group.held.clone();
        self.groups.push(group);
        Ok(GroupMade { group: id, axis: axis.into(), origin, held })
    }

    /// Is every point and curve the constraint `k` names a member of one closed group?
    pub fn inside_a_group(&self, k: &ConstraintKind) -> bool {
        !self.groups.is_empty() && self.group_members_now(false).hold(k)
    }

    /// Among the constraints `among`, the first that lies wholly inside a closed group (its
    /// members, and its axis with at least one member) that does not hold it, with the group's
    /// label: what would lock or fight the group's shape. A driven
    /// dimension, a constraint that ties the group to something outside (Fix) and a free
    /// group's length dimension (it sets the group's size) are passed over.
    pub fn loose_inside_closed<'a>(&self, among: impl IntoIterator<Item = &'a Constraint>) -> Option<(String, String)> {
        let among: Vec<&Constraint> = among.into_iter().filter(|c| !c.driven && !ties_outside(&c.kind)).collect();
        if among.is_empty() {
            return None;
        }
        let closed: Vec<(&SketchGroup, Reach)> = self.groups.iter().filter(|b| !b.is_open()).map(|b| (b, self.group_reach(b))).collect();
        for c in among {
            for (b, reach) in &closed {
                let sizes = b.scale == GroupScale::Free && c.kind.is_dimension() && !c.kind.is_angle();
                if reach.holds(&c.kind) && !sizes && !b.held.contains(&c.id) {
                    return Some((c.id.clone(), b.label().to_string()));
                }
            }
        }
        None
    }

    /// Would a new driving constraint `k` lie wholly inside a closed group that does not hold it?
    pub fn locks_a_closed_group(&self, k: &ConstraintKind) -> bool {
        let c = Constraint {
            id: String::new(),
            kind: k.clone(),
            param: None,
            driven: false,
            driven_param: None,
            text: None,
            tolerance: None,
            role: Default::default(),
            count: None,
        };
        self.loose_inside_closed([&c]).is_some()
    }

    /// Each closed group's member points and curves; with `axes`, its axis line and points too.
    pub fn group_members_now(&self, axes: bool) -> GroupMembers {
        let curves: HashMap<&str, usize> = self.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        GroupMembers(
            self.groups
                .iter()
                .filter(|b| !b.is_open())
                .map(|b| {
                    let mut members: Vec<usize> = b.curves.iter().filter_map(|c| curves.get(c.as_str()).copied()).collect();
                    if axes {
                        members.extend(curves.get(b.axis.as_str()));
                    }
                    let mut points: HashSet<usize> = self.member_points(&members).into_iter().collect();
                    points.extend(b.loose.iter().filter_map(|p| self.point_index(p)));
                    (points, members.into_iter().collect())
                })
                .collect(),
        )
    }

    /// The groups with a member among the curves `curves` or the points `points`, or whose axis
    /// is among them (ids).
    pub fn groups_touching(&self, curves: &[usize], points: &[usize]) -> Vec<String> {
        let curve_ids: HashSet<&str> = curves.iter().filter_map(|c| self.curves.get(*c)).map(|c| c.id.as_str()).collect();
        let point_ids: HashSet<&str> = points.iter().filter_map(|p| self.points.get(*p)).map(|p| p.id.as_str()).collect();
        let axis_points = |b: &SketchGroup| {
            self.curve_index(&b.axis).and_then(|a| self.curves.get(a)).and_then(|c| c.kind.ends()).map(|(o, x)| [o, x]).unwrap_or_default()
        };
        self.groups
            .iter()
            .filter(|b| {
                curve_ids.contains(b.axis.as_str())
                    || b.curves.iter().any(|c| curve_ids.contains(c.as_str()))
                    || b.points.iter().any(|(p, _)| point_ids.contains(p.as_str()))
                    || axis_points(b).iter().any(|p| points.contains(p))
            })
            .map(|b| b.id.clone())
            .collect()
    }

    /// The curves of the groups `ids` (indices): their members, and their axes with `axes`.
    pub fn group_curves(&self, ids: &[String], axes: bool) -> Vec<usize> {
        self.groups
            .iter()
            .filter(|b| ids.contains(&b.id))
            .flat_map(|b| b.curves.iter().chain(axes.then_some(&b.axis)))
            .filter_map(|c| self.curve_index(c))
            .collect()
    }

    /// Hold, in each of the groups `ids`, the constraints wholly inside it whose ids are not
    /// among `before`: the relations a turn of the whole group puts in place of held ones.
    pub fn hold_added(&mut self, ids: &[String], before: &[String]) {
        let before: HashSet<&str> = before.iter().map(String::as_str).collect();
        for i in 0..self.groups.len() {
            let Some(b) = self.groups.get(i).filter(|b| ids.contains(&b.id)) else { continue };
            let added: Vec<String> = self.inside(&self.group_reach(b)).into_iter().filter(|c| !before.contains(c.as_str())).collect();
            if let Some(b) = self.groups.get_mut(i) {
                b.held.extend(added);
            }
        }
    }

    /// Scale the length of each of the groups `ids` by `factor`: after a scale of a whole group
    /// that scaled the dimensions inside it too. Copy groups of patterns follow their seed group
    /// transitively (and are not scaled on their own when their seed stayed unscaled).
    pub fn scale_group_lengths(&mut self, ids: &[String], factor: f64) -> Result<()> {
        if factor == 1.0 {
            return Ok(());
        }
        let mut effective: Vec<String> = ids.iter().filter(|id| self.pattern_copy_group(id).is_none()).cloned().collect();
        let mut head = 0;
        while head < effective.len() {
            let cur = effective[head].clone();
            head += 1;
            for pat in &self.patterns {
                for inst in &pat.instances {
                    for (seed, copy) in &inst.groups {
                        if *seed == cur && !effective.contains(copy) {
                            effective.push(copy.clone());
                        }
                    }
                }
            }
        }
        // Every new length, carried text size and carried pattern expression is checked before
        // any group changes.
        let mut scaled_patterns: HashMap<String, Vec<(Option<String>, Option<String>, Vec<String>, Vec<String>)>> = HashMap::new();
        for b in self.groups.iter().filter(|b| effective.contains(&b.id)) {
            let new_len = b.length * factor;
            check_length(&b.id, new_len)?;
            if !b.patterns.is_empty() {
                let mut entries = Vec::with_capacity(b.patterns.len());
                for gp in &b.patterns {
                    let e1 = match gp.extent.as_deref() {
                        Some(s) => Some(
                            scale_length_expr(s, factor)
                                .ok_or_else(|| SketchError::Invalid(format!("group `{}` pattern extent would be out of range", b.id)))?,
                        ),
                        None => None,
                    };
                    let e2 = match gp.extent2.as_deref() {
                        Some(s) => Some(
                            scale_length_expr(s, factor)
                                .ok_or_else(|| SketchError::Invalid(format!("group `{}` pattern extent would be out of range", b.id)))?,
                        ),
                        None => None,
                    };
                    let mut sl1 = Vec::with_capacity(gp.spacing_list.len());
                    for s in &gp.spacing_list {
                        sl1.push(
                            scale_length_expr(s, factor)
                                .ok_or_else(|| SketchError::Invalid(format!("group `{}` pattern spacing list would be out of range", b.id)))?,
                        );
                    }
                    let mut sl2 = Vec::with_capacity(gp.spacing_list2.len());
                    for s in &gp.spacing_list2 {
                        sl2.push(
                            scale_length_expr(s, factor)
                                .ok_or_else(|| SketchError::Invalid(format!("group `{}` pattern spacing list would be out of range", b.id)))?,
                        );
                    }
                    entries.push((e1, e2, sl1, sl2));
                }
                scaled_patterns.insert(b.id.clone(), entries);
            }
            if b.texts.is_empty() {
                continue;
            }
            let text_len = if b.scale == GroupScale::Free {
                self.axis_frame(&b.axis).map(|(_, len)| len).ok_or_else(|| SketchError::Invalid(format!("group `{}` has an invalid axis", b.id)))?
            } else {
                new_len
            };
            for gt in &b.texts {
                let new_height = gt.height * text_len;
                let new_ls = gt.letter_spacing * text_len;
                if !(valid_text_height(new_height)
                    && new_ls.is_finite()
                    && new_ls.abs() <= 1e5
                    && crate::text::scaled_box_width(gt.width, text_len).is_some())
                {
                    return Err(SketchError::Invalid(format!("group `{}` text size would be out of range", b.id)));
                }
            }
        }
        for b in self.groups.iter_mut().filter(|b| effective.contains(&b.id)) {
            b.length *= factor;
            if let Some(entries) = scaled_patterns.remove(&b.id) {
                for (gp, (e1, e2, sl1, sl2)) in b.patterns.iter_mut().zip(entries) {
                    gp.extent = e1;
                    gp.extent2 = e2;
                    gp.spacing_list = sl1;
                    gp.spacing_list2 = sl2;
                }
            }
        }
        Ok(())
    }

    /// The length of group `b`'s axis now.
    fn axis_length(&self, b: &SketchGroup) -> Option<f64> {
        let (o, x) = self.curve_index(&b.axis).and_then(|a| self.curves.get(a)).and_then(|c| c.kind.ends())?;
        Some(self.point(o)?.dist(self.point(x)?))
    }

    /// How much a free group has grown since its shape was captured (1 for a fixed one).
    fn growth(&self, b: &SketchGroup) -> f64 {
        match (b.scale, self.axis_length(b)) {
            (GroupScale::Free, Some(l)) if l.is_finite() && l > 0.0 && b.length > 0.0 => l / b.length,
            _ => 1.0,
        }
    }

    /// The held constraint `id` as it would drive once released: a free group's dimensions that
    /// are plain numbers (no parameter) scaled by how much the group has grown. `None` when no
    /// group holds it.
    pub fn held_kind_now(&self, id: &str) -> Option<ConstraintKind> {
        let b = self.groups.iter().find(|b| b.held.iter().any(|h| h == id))?;
        let c = self.constraints.iter().find(|c| c.id == id)?;
        let mut kind = c.kind.clone();
        let s = self.growth(b);
        if c.param.is_none()
            && (s - 1.0).abs() > 1e-12
            && kind.is_dimension()
            && !kind.is_angle()
            && let Some(v) = kind.value()
        {
            kind.set_value(v * s);
        }
        Some(kind)
    }

    /// Scale group `index`'s held plain dimensions to its size now (see [`Sketch::held_kind_now`])
    /// and make that size its own.
    fn rescale_held(&mut self, index: usize) {
        let Some(b) = self.groups.get(index) else { return };
        let kinds: Vec<(String, ConstraintKind)> = b.held.iter().filter_map(|h| Some((h.clone(), self.held_kind_now(h)?))).collect();
        let length = self.axis_length(b);
        for (id, kind) in kinds {
            if let Some(c) = self.constraints.iter_mut().find(|c| c.id == id) {
                c.kind = kind;
            }
        }
        if let (Some(l), Some(b)) = (length.filter(|l| l.is_finite() && *l > 0.0), self.groups.get_mut(index)) {
            b.length = l;
        }
    }

    /// Let the constraints `ids` drive again where they hold at the geometry's place now, and
    /// remove the others (a turned group's horizontals, a resized group's dimensions driven by
    /// parameters).
    fn release(&mut self, ids: &[String]) -> Released {
        let mut out = Released::default();
        for id in ids {
            let Some(ci) = self.constraints.iter().position(|c| c.id == *id) else { continue };
            if crate::solver::constraint_residual(self, ci).is_some_and(|r| r <= crate::solver::CONSISTENT) {
                out.restored.push(id.clone());
            } else {
                self.constraints.remove(ci);
                out.dropped.push(id.clone());
            }
        }
        out
    }

    /// Hold exactly the constraints `held` of group `id` that are wholly inside it, as a pasted
    /// copy of a whole group held them.
    pub fn set_group_held(&mut self, id: &str, held: &[String]) {
        let Some(i) = self.groups.iter().position(|b| b.id == id) else { return };
        let inside: HashSet<String> = self.groups.get(i).map(|b| self.inside(&self.group_reach(b)).into_iter().collect()).unwrap_or_default();
        if let Some(b) = self.groups.get_mut(i) {
            b.held = held.iter().filter(|h| inside.contains(*h)).cloned().collect();
        }
    }

    /// Capture `members` and the points `loose` (members on their own) into `group` from where
    /// they and the group's axis are now: each point's place in the frame, each radius's share of
    /// the axis length, and the constraints held.
    fn capture(&self, group: &mut SketchGroup, members: &[usize], loose: &[usize]) -> Result<()> {
        let axis = self.curve_index(&group.axis).ok_or_else(|| SketchError::Unknown(group.axis.clone()))?;
        let Some(CurveKind::Line { a, b }) = self.curves.get(axis).map(|c| &c.kind) else {
            return Err(SketchError::WrongKind(group.axis.clone(), "a group's axis must be a line".into()));
        };
        let (o, x) = (self.point(*a).unwrap_or_default(), self.point(*b).unwrap_or_default());
        let d = x - o;
        let l2 = d.len2();
        if !(l2.is_finite() && l2 > 1e-18) {
            return Err(SketchError::Invalid("the group's axis has no length".into()));
        }
        group.length = l2.sqrt();
        let mut points = self.member_points(members);
        let on_members: HashSet<usize> = points.iter().copied().collect();
        let loose: Vec<usize> = loose.iter().copied().filter(|p| !on_members.contains(p) && *p != *a && *p != *b).collect();
        points.extend(&loose);
        group.loose = loose.iter().filter_map(|p| self.points.get(*p)).map(|p| p.id.clone()).collect();
        group.curves = members.iter().filter_map(|c| self.curves.get(*c).map(|c| c.id.clone())).collect();
        group.points = points
            .iter()
            .filter(|p| **p != *a && **p != *b)
            .filter_map(|p| {
                let q = self.points.get(*p)?;
                let r = q.pos - o;
                Some((q.id.clone(), [r.dot(d) / l2, r.dot(d.perp()) / l2]))
            })
            .collect();
        let l = l2.sqrt();
        group.radii = members
            .iter()
            .filter_map(|c| {
                let curve = self.curves.get(*c)?;
                match curve.kind {
                    CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } | CurveKind::EllipticalArc { r, .. } => {
                        Some((curve.id.clone(), r / l))
                    }
                    _ => None,
                }
            })
            .collect();
        group.texts = self.capture_group_texts(members, o, d, l);
        if group.texts.iter().any(|t| !valid_text_height(t.height * l)) {
            return Err(SketchError::Invalid(format!("group `{}` text size would be out of range", group.id)));
        }
        group.patterns = self.capture_group_patterns(&group.id, members, o, d, l);
        let inside = self.inside(&self.reach(members, &loose, Some(axis)));
        // A constraint that was inside the group and drove while it existed keeps driving.
        let driving: HashSet<&str> = match self.groups.iter().find(|b| b.id == group.id) {
            Some(SketchGroup { open: Some(open), .. }) => open.driving.iter().map(String::as_str).collect(),
            Some(old) => self
                .inside(&self.group_reach(old))
                .into_iter()
                .filter(|c| !old.held.contains(c))
                .filter_map(|c| self.constraints.iter().find(|k| k.id == c))
                .map(|c| c.id.as_str())
                .collect(),
            None => HashSet::new(),
        };
        group.held = inside.into_iter().filter(|c| !driving.contains(c.as_str())).collect();
        Ok(())
    }

    /// Capture each member text link's pose in the group's frame `(o, d)` of length `l`.
    fn capture_group_texts(&self, members: &[usize], o: Vec2, d: Vec2, l: f64) -> Vec<GroupText> {
        let Some(frame) = Rigid2::onto(Vec2::ZERO, Vec2::X, o, d) else {
            return Vec::new();
        };
        let inv = frame.inverse();
        let axis_angle = frame.angle();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut out = Vec::new();
        for &ci in members {
            let Some(link_id) = self.curves.get(ci).and_then(|c| c.link.as_deref()) else { continue };
            if !seen.insert(link_id) {
                continue;
            }
            let Some(LinkSource::Text { at, height, angle, style, .. }) = self.link(link_id).filter(|l| l.kind == LinkKind::Text).map(|l| &l.source)
            else {
                continue;
            };
            let local = inv.point(*at) / l;
            out.push(GroupText {
                link: link_id.to_string(),
                at: [local.x, local.y],
                angle: *angle - axis_angle,
                height: *height / l,
                letter_spacing: style.letter_spacing / l,
                width: style.width / l,
            });
        }
        out
    }

    /// Capture each sketch pattern wholly owned by `members` into `group`'s frame `(o, d)` of
    /// length `l`. Outer patterns that copy `group_id` (or any group) are never captured.
    fn capture_group_patterns(&self, group_id: &str, members: &[usize], o: Vec2, d: Vec2, l: f64) -> Vec<GroupPattern> {
        let Some(frame) = Rigid2::onto(Vec2::ZERO, Vec2::X, o, d) else {
            return Vec::new();
        };
        let inv = frame.inverse();
        let to_local = |v: Vec2| cad_geom::sketch::line_direction(Vec2::ZERO, inv.vector(v));
        let line_dir = |id: &str| -> Option<Vec2> {
            let ci = self.curve_index(id)?;
            let (a, b) = self.curves.get(ci)?.kind.ends()?;
            cad_geom::sketch::line_direction(self.point(a)?, self.point(b)?)
        };
        let member_ids: HashSet<&str> = members.iter().filter_map(|ci| self.curves.get(*ci).map(|c| c.id.as_str())).collect();
        let mut out = Vec::new();
        for pat in &self.patterns {
            if pat.patterns_groups() || pat.groups.iter().any(|g| g == group_id) {
                continue;
            }
            let pat_curves: Vec<&str> = pat
                .entities
                .iter()
                .filter(|id| self.curve_index(id).is_some())
                .chain(pat.instances.iter().flat_map(|i| &i.curves))
                .map(String::as_str)
                .collect();
            if pat_curves.is_empty() || !pat_curves.iter().all(|id| member_ids.contains(id)) {
                continue;
            }
            match &pat.kind {
                crate::pattern::SketchPatternKind::Circular { .. } => {
                    out.push(GroupPattern {
                        pattern: pat.id.clone(),
                        dir: None,
                        dir2: None,
                        spacing: 0.0,
                        spacing2: 0.0,
                        offsets: Vec::new(),
                        offsets2: Vec::new(),
                        extent: None,
                        extent2: None,
                        spacing_list: Vec::new(),
                        spacing_list2: Vec::new(),
                    });
                }
                crate::pattern::SketchPatternKind::Rectangular { dir, dir2, direction, direction2, spacing, spacing2, row, row2, .. } => {
                    let eff_d1 = direction.as_deref().and_then(line_dir).unwrap_or(*dir);
                    let eff_d2 = direction2.as_deref().and_then(line_dir).or(*dir2);
                    out.push(GroupPattern {
                        pattern: pat.id.clone(),
                        dir: to_local(eff_d1),
                        dir2: eff_d2.and_then(to_local),
                        spacing: *spacing / l,
                        spacing2: *spacing2 / l,
                        offsets: row.offsets.iter().map(|v| *v / l).collect(),
                        offsets2: row2.offsets.iter().map(|v| *v / l).collect(),
                        extent: row.extent.clone(),
                        extent2: row2.extent.clone(),
                        spacing_list: row.spacing_list.clone(),
                        spacing_list2: row2.spacing_list.clone(),
                    });
                }
            }
        }
        out
    }

    /// Whether a closed Free group's axis length changed since its last capture (so a
    /// parameterized `PatternSpacing` mismatch on release came from free scaling rather than a
    /// deferred parameter update). Fixed groups never rescale.
    fn group_was_rescaled(&self, b: &SketchGroup) -> bool {
        b.scale == GroupScale::Free && self.axis_length(b).is_none_or(|l| (l - b.length).abs() > 1e-6 * b.length.max(1.0))
    }

    /// Recapturing a resized group resets its reference length. Discard incompatible
    /// spacing bindings now so a later release cannot mistake them for deferred edits.
    fn drop_rescaled_spacings(&mut self, carried: &[GroupPattern]) -> Vec<String> {
        if carried.is_empty() {
            return Vec::new();
        }
        let ids: HashSet<_> = carried.iter().map(|p| p.pattern.as_str()).collect();
        let spacings: HashMap<_, _> = self
            .patterns
            .iter()
            .filter_map(|p| {
                let crate::pattern::SketchPatternKind::Rectangular { spacing, spacing2, .. } = p.kind else { return None };
                ids.contains(p.id.as_str()).then_some((p.id.as_str(), [spacing, spacing2]))
            })
            .collect();
        let mut dropped = Vec::new();
        self.constraints.retain(|c| {
            if !c.driven
                && c.param.is_some()
                && let ConstraintKind::PatternSpacing { pattern, second, value } = &c.kind
                && let Some(rows) = spacings.get(pattern.as_str())
                && (value - rows[usize::from(*second)]).abs() > crate::solver::CONSISTENT
            {
                dropped.push(c.id.clone());
                return false;
            }
            true
        });
        dropped
    }

    /// Release carried sketch patterns `patterns` when a group ungroups, opens, or removes them:
    /// a pattern whose relations no longer hold where the geometry sits now (for example a
    /// circular pattern whose outside centre stayed behind) is retired cleanly with its relations
    /// dropped. A parameter-driven `PatternSpacing` that no longer matches a resized free group's
    /// spacing is dropped while the pattern survives at its new spacing; on an unscaled group a
    /// parameterized mismatch reflects a deferred parameter edit, so the binding is kept and
    /// applied to the pattern immediately.
    fn release_patterns(&mut self, patterns: &[GroupPattern], rescaled: bool) -> Released {
        let mut out = Released::default();
        if patterns.is_empty() {
            return out;
        }
        for gp in patterns {
            let Some(pat) = self.patterns.iter().find(|p| p.id == gp.pattern).cloned() else { continue };
            let rels: Vec<String> = pat.instances.iter().flat_map(|i| i.constraints.iter().cloned()).collect();
            let broken = rels.iter().any(|cid| {
                self.constraints
                    .iter()
                    .position(|c| c.id == *cid)
                    .is_some_and(|ci| !crate::solver::constraint_residual(self, ci).is_some_and(|r| r <= crate::solver::CONSISTENT))
            });
            if broken {
                let rel_set: HashSet<&str> = rels.iter().map(String::as_str).collect();
                self.constraints.retain(|c| !rel_set.contains(c.id.as_str()));
                out.dropped.extend(rels);
            } else {
                out.restored.extend(rels);
            }
            let spacings: Vec<(String, bool, f64, bool, bool)> = self
                .constraints
                .iter()
                .filter_map(|c| match &c.kind {
                    ConstraintKind::PatternSpacing { pattern, second, value } if *pattern == pat.id => {
                        Some((c.id.clone(), *second, *value, c.driven, c.param.is_some()))
                    }
                    _ => None,
                })
                .collect();
            for (cid, second, value, driven, has_param) in spacings {
                if broken {
                    self.constraints.retain(|c| c.id != cid);
                    out.dropped.push(cid);
                    continue;
                }
                if driven {
                    out.restored.push(cid);
                    continue;
                }
                let Some(pat_index) = self.patterns.iter().position(|p| p.id == pat.id) else {
                    self.constraints.retain(|c| c.id != cid);
                    out.dropped.push(cid);
                    continue;
                };
                let expected = match &self.patterns[pat_index].kind {
                    crate::pattern::SketchPatternKind::Rectangular { spacing, spacing2, .. } => Some(if second { *spacing2 } else { *spacing }),
                    crate::pattern::SketchPatternKind::Circular { .. } => None,
                };
                if expected.is_some_and(|s| (value - s).abs() <= crate::solver::CONSISTENT) {
                    out.restored.push(cid);
                } else if !rescaled && has_param && value.is_finite() && value.abs() <= crate::MAX_COORD {
                    let mut next_kind = self.patterns[pat_index].kind.clone();
                    if let crate::pattern::SketchPatternKind::Rectangular { spacing, spacing2, .. } = &mut next_kind {
                        *if second { spacing2 } else { spacing } = value;
                    }
                    let mut candidate = self.clone();
                    if candidate.update_pattern(pat_index, next_kind).is_ok() {
                        *self = candidate;
                        out.restored.push(cid);
                    } else {
                        self.constraints.retain(|c| c.id != cid);
                        out.dropped.push(cid);
                    }
                } else {
                    self.constraints.retain(|c| c.id != cid);
                    out.dropped.push(cid);
                }
            }
        }
        self.prune_patterns();
        out
    }

    /// The ids of the driving constraints wholly inside `reach`: every point and curve they name
    /// is a member, a member's point or the axis, and one of them a member.
    fn inside(&self, reach: &Reach) -> Vec<String> {
        self.constraints.iter().filter(|c| !c.driven && !ties_outside(&c.kind) && reach.holds(&c.kind)).map(|c| c.id.clone()).collect()
    }

    /// What constraints of the curves `members`, the points `loose` and the axis line `axis` reach.
    fn reach(&self, members: &[usize], loose: &[usize], axis: Option<usize>) -> Reach {
        let mut points: HashSet<usize> = self.member_points(members).into_iter().collect();
        points.extend(loose);
        let axis_points = axis.and_then(|a| self.curves.get(a)).and_then(|c| c.kind.ends()).map(|(o, x)| vec![o, x]).unwrap_or_default();
        Reach { curves: members.iter().copied().collect(), points, axis, axis_points }
    }

    /// What group `b`'s constraints reach as the sketch is now.
    fn group_reach(&self, b: &SketchGroup) -> Reach {
        let ids: HashSet<&str> = b.curves.iter().map(String::as_str).collect();
        let members: Vec<usize> = self.curves.iter().enumerate().filter(|(_, c)| ids.contains(c.id.as_str())).map(|(i, _)| i).collect();
        let axis = self.curves.iter().position(|c| c.id == b.axis);
        self.reach(&members, &self.loose_points(b), axis)
    }

    /// Group `b`'s points that are members on their own (indices).
    fn loose_points(&self, b: &SketchGroup) -> Vec<usize> {
        if b.loose.is_empty() {
            return Vec::new();
        }
        let ids: HashSet<&str> = b.loose.iter().map(String::as_str).collect();
        self.points.iter().enumerate().filter(|(_, p)| ids.contains(p.id.as_str())).map(|(i, _)| i).collect()
    }

    /// Change a group: its scale, its name, and its members (`add`, `remove` by curve id), and
    /// capture its shape again from where its curves are now. Returns what [`Sketch::make_group`]
    /// returns, and what became of the held constraints no longer inside it (as
    /// [`Sketch::ungroup`] releases them).
    pub fn edit_group(
        &mut self,
        id: &str,
        scale: Option<GroupScale>,
        name: Option<Option<String>>,
        add: &[String],
        remove: &[String],
    ) -> Result<(GroupMade, Released)> {
        let index = self.groups.iter().position(|b| b.id == id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        let group = self.groups.get(index).cloned().ok_or_else(|| SketchError::Unknown(id.into()))?;
        if group.is_open() {
            return Err(SketchError::Invalid(format!("group {} is open for editing its contents: close it first", group.label())));
        }
        if let Some((pat, seed)) = self.pattern_copy_group(id)
            && (scale.is_some_and(|s| s != group.scale) || !add.is_empty() || !remove.is_empty())
        {
            let seed_label = self.groups.iter().find(|b| b.id == seed).map(SketchGroup::label).unwrap_or(seed);
            return Err(SketchError::Invalid(format!("group {} is a copy in pattern {}: edit group {} instead", group.label(), pat.id, seed_label)));
        }
        for r in remove {
            if !group.curves.contains(r) {
                return Err(SketchError::Invalid(format!("`{r}` is not a member of group {}", group.label())));
            }
        }
        // Refuse adding a plain sibling curve already owned by an outer pattern of this seed group.
        let outer_pats: Vec<String> = self.patterns_of_seed_group(id).into_iter().map(|p| p.id.clone()).collect();
        if !outer_pats.is_empty() {
            for a in add {
                if !group.curves.contains(a)
                    && let Some(pat) = self.patterns.iter().find(|p| outer_pats.contains(&p.id) && p.owns_curve(a))
                {
                    return Err(SketchError::Invalid(format!("`{a}` is already part of pattern {} which copies group {}", pat.id, group.label())));
                }
            }
        }
        // Removing any curve of a text or carried pattern removes the whole text or pattern from
        // the group (to a fixpoint in case text and patterns overlap).
        let mut remove_set: HashSet<String> = remove.iter().cloned().collect();
        let carried_pats: HashSet<&str> = group.patterns.iter().map(|gp| gp.pattern.as_str()).collect();
        loop {
            let before = remove_set.len();
            let snapshot: Vec<String> = remove_set.iter().cloned().collect();
            for r in &snapshot {
                if let Some(ci) = self.curve_index(r)
                    && self.is_text_curve(ci)
                    && let Some(link) = self.curves.get(ci).and_then(|c| c.link.as_deref())
                {
                    for sib in self.link_curves(link) {
                        if let Some(c) = self.curves.get(sib) {
                            remove_set.insert(c.id.clone());
                        }
                    }
                }
                for pat in self.patterns.iter().filter(|p| carried_pats.contains(p.id.as_str())) {
                    if pat.owns_curve(r) {
                        for eid in pat.entities.iter().filter(|e| self.curve_index(e).is_some()) {
                            remove_set.insert(eid.clone());
                        }
                        for inst in &pat.instances {
                            for cid in &inst.curves {
                                remove_set.insert(cid.clone());
                            }
                        }
                    }
                }
            }
            if remove_set.len() == before {
                break;
            }
        }
        let mut ids: Vec<String> = group.curves.iter().filter(|c| !remove_set.contains(c.as_str())).cloned().collect();
        ids.extend(add.iter().cloned());
        // The held constraints count again while the members are worked out: they were held
        // only because the group existed.
        let members = self.group_members(&ids, Some(id))?;
        let name = name.map(group_name).transpose()?;
        if !self.sync_group_sources() {
            return Err(SketchError::Invalid("group pose or size would be out of range".into()));
        }
        let has_copies = !self.patterns_of_seed_group(id).is_empty();
        let backup = has_copies.then(|| self.clone());
        let was_rescaled = self.groups.get(index).is_some_and(|b| self.group_was_rescaled(b));
        self.rescale_held(index);
        let mut group = self.groups.get(index).cloned().ok_or_else(|| SketchError::Unknown(id.into()))?;
        let old_curves = group.curves.clone();
        let old_held = group.held.clone();
        let old_patterns = group.patterns.clone();
        if let Some(s) = scale {
            group.scale = s;
        }
        if let Some(n) = name {
            group.name = n;
        }
        // Keep surviving loose points, dropping loose points exclusively owned by removed patterns
        // and adding loose points for any newly added patterns.
        let mut loose = self.loose_points(&group);
        let kept_pat_loose = self.pattern_loose_points(Some(id), &members, None);
        let removed_pat_loose: HashSet<usize> = {
            let member_ids: HashSet<&str> = members.iter().filter_map(|ci| self.curves.get(*ci).map(|c| c.id.as_str())).collect();
            let mut drop_pts = HashSet::new();
            for gp in &old_patterns {
                if let Some(pat) = self.patterns.iter().find(|p| p.id == gp.pattern) {
                    let still_in = pat.entities.iter().filter(|e| self.curve_index(e).is_some()).all(|e| member_ids.contains(e.as_str()));
                    if !still_in {
                        for eid in &pat.entities {
                            if self.curve_index(eid).is_none()
                                && let Some(pi) = self.point_index(eid)
                            {
                                drop_pts.insert(pi);
                            }
                        }
                        for inst in &pat.instances {
                            for (_, q) in &inst.points {
                                if let Some(pi) = self.point_index(q) {
                                    drop_pts.insert(pi);
                                }
                            }
                        }
                        if let crate::pattern::SketchPatternKind::Circular { center, .. } = &pat.kind
                            && let Some(cp) = self.resolve_point(center)
                        {
                            drop_pts.insert(cp);
                        }
                    }
                }
            }
            drop_pts
        };
        loose.retain(|p| !removed_pat_loose.contains(p) || kept_pat_loose.contains(p));
        for p in kept_pat_loose {
            if !loose.contains(&p) {
                loose.push(p);
            }
        }
        self.capture(&mut group, &members, &loose)?;
        check_group(&group)?;
        let gone: Vec<String> = old_held.into_iter().filter(|h| !group.held.contains(h)).collect();
        let dropped = if was_rescaled { self.drop_rescaled_spacings(&old_patterns) } else { Vec::new() };
        let gone_patterns: Vec<GroupPattern> =
            old_patterns.into_iter().filter(|gp| !group.patterns.iter().any(|now| now.pattern == gp.pattern)).collect();
        if let Some(slot) = self.groups.get_mut(index) {
            *slot = group.clone();
        }
        let mut released = self.release(&gone);
        released.dropped.extend(dropped);
        let pat_released = self.release_patterns(&gone_patterns, was_rescaled);
        released.restored.extend(pat_released.restored);
        released.dropped.extend(pat_released.dropped);
        if has_copies && let Err(err) = self.sync_patterned_group_copies(id, Some(&old_curves), None) {
            if let Some(prev) = backup {
                *self = prev;
            }
            return Err(err);
        }
        let origin = self.group_origin(&group);
        Ok((GroupMade { group: group.id, axis: group.axis, origin, held: group.held }, released))
    }

    /// Show or hide, while group `id` is closed, the constraints and dimensions it holds. Nothing
    /// else changes, and an open group takes it too.
    pub fn set_group_show_held(&mut self, id: &str, show: bool) -> Result<GroupMade> {
        let b = self.groups.iter_mut().find(|b| b.id == id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        b.show_held = show;
        let b = b.clone();
        Ok(GroupMade { origin: self.group_origin(&b), group: b.id, axis: b.axis, held: b.held })
    }

    /// Turn a group back into plain geometry, its axis staying as a plain construction line. Its
    /// held constraints that hold where the geometry is now drive again (a free group's plain
    /// dimensions first scaled to its size now); the others are removed. Returns the former
    /// members and what became of the held constraints.
    pub fn ungroup(&mut self, id: &str) -> Result<(Vec<String>, Released)> {
        let index = self.groups.iter().position(|b| b.id == id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        if !self.sync_group_sources() {
            return Err(SketchError::Invalid("group pose or size would be out of range".into()));
        }
        let was_rescaled = self.groups.get(index).is_some_and(|b| self.group_was_rescaled(b));
        self.rescale_held(index);
        let group = self.groups.remove(index);
        let mut released = self.release(&group.held);
        let pat_released = self.release_patterns(&group.patterns, was_rescaled);
        released.restored.extend(pat_released.restored);
        released.dropped.extend(pat_released.dropped);
        self.prune_patterns();
        Ok((group.curves, released))
    }

    /// Open group `id` for editing its contents in place: its frame rows leave the solve, its
    /// held constraints drive again where they hold where the geometry is now (a free group's
    /// plain dimensions first scaled to its size now), and everything outside its curves, its
    /// axis included, is held where it is until it closes. A held constraint that sets a member
    /// line's direction in the sketch (Horizontal, Vertical, a line angle with a plain value) and
    /// no longer holds because the group turned becomes the same direction relative to the
    /// group's axis: Parallel or Perpendicular to it, or an angle to it, as the line lies now.
    /// The other held constraints that no longer hold are removed, as Ungroup removes them.
    /// Another open group is closed first (its id is returned). Opening the open group again
    /// changes nothing.
    pub fn open_group(&mut self, id: &str) -> Result<(Released, Option<String>)> {
        let b = self.groups.iter().find(|b| b.id == id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        if b.is_open() {
            return Ok((Released::default(), None));
        }
        if let Some((pat, seed)) = self.pattern_copy_group(id) {
            let seed_label = self.groups.iter().find(|g| g.id == seed).map(SketchGroup::label).unwrap_or(seed);
            return Err(SketchError::Invalid(format!("group {} is a copy in pattern {}: edit group {} instead", b.label(), pat.id, seed_label)));
        }
        let other = self.open_group_now().map(|b| b.id.clone());
        if let Some(other) = &other {
            self.close_group(other)?;
        }
        let index = self.groups.iter().position(|b| b.id == id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        if !self.sync_group_sources() {
            return Err(SketchError::Invalid("group pose or size would be out of range".into()));
        }
        let was_rescaled = self.groups.get(index).is_some_and(|b| self.group_was_rescaled(b));
        self.rescale_held(index);
        let b = self.groups.get(index).cloned().ok_or_else(|| SketchError::Unknown(id.into()))?;
        let held: HashSet<&str> = b.held.iter().map(String::as_str).collect();
        let driving: Vec<String> = self.inside(&self.group_reach(&b)).into_iter().filter(|c| !held.contains(c.as_str())).collect();
        let member_ids: HashSet<&str> = b.curves.iter().map(String::as_str).collect();
        let outside: Vec<String> = self.curves.iter().filter(|c| !member_ids.contains(c.id.as_str())).map(|c| c.id.clone()).collect();
        let own: HashSet<&str> = b.points.iter().map(|(p, _)| p.as_str()).collect();
        let points: Vec<String> = self.points.iter().filter(|p| !own.contains(p.id.as_str())).map(|p| p.id.clone()).collect();
        let own: Vec<String> = b.points.iter().map(|(p, _)| p.clone()).collect();
        let axis = self.curve_index(&b.axis);
        let mut released = self.release_onto(&b.held, axis);
        let pat_released = self.release_patterns(&b.patterns, was_rescaled);
        released.restored.extend(pat_released.restored);
        released.dropped.extend(pat_released.dropped);
        if let Some(slot) = self.groups.get_mut(index) {
            slot.held.clear();
            slot.patterns.clear();
            slot.open = Some(GroupOpen { driving, outside, points, own });
            check_group(slot)?;
        }
        Ok((released, other))
    }

    /// [`Sketch::release`], putting a direction in the sketch that no longer holds onto the axis
    /// line `axis` (see [`Sketch::open_group`]).
    fn release_onto(&mut self, ids: &[String], axis: Option<usize>) -> Released {
        let mut out = Released::default();
        for id in ids {
            let Some(ci) = self.constraints.iter().position(|c| c.id == *id) else { continue };
            if crate::solver::constraint_residual(self, ci).is_some_and(|r| r <= crate::solver::CONSISTENT) {
                out.restored.push(id.clone());
            } else if let Some(kind) = axis.and_then(|a| self.direction_on_axis(ci, a)) {
                if let Some(c) = self.constraints.get_mut(ci) {
                    c.kind = kind;
                }
                out.restored.push(id.clone());
            } else {
                self.constraints.remove(ci);
                out.dropped.push(id.clone());
            }
        }
        out
    }

    /// Constraint `ci`, a direction of a line in the sketch (Horizontal, Vertical, a line angle
    /// with a plain value), as the same line's direction relative to the line `axis` where both
    /// lie now: Parallel, Perpendicular or an angle, whichever holds there.
    fn direction_on_axis(&self, ci: usize, axis: usize) -> Option<ConstraintKind> {
        let c = self.constraints.get(ci)?;
        let l = match c.kind {
            ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } => l,
            ConstraintKind::LineAngle { l, .. } if c.param.is_none() => l,
            _ => return None,
        };
        let ends = |line: usize| match self.curves.get(line).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => Some(self.point(*b)? - self.point(*a)?),
            _ => None,
        };
        let (u, w) = (ends(l)?, ends(axis)?);
        if l == axis || u.len2() <= 1e-24 || w.len2() <= 1e-24 {
            return None;
        }
        let theta = (u.x * w.y - u.y * w.x).abs().det_atan2(u.dot(w));
        let mut candidates = vec![ConstraintKind::Parallel { a: l, b: axis }, ConstraintKind::Perpendicular { a: l, b: axis }];
        for value in [theta, std::f64::consts::PI - theta] {
            for flip in [false, true] {
                candidates.push(ConstraintKind::Angle { a: l, b: axis, value, flip });
            }
        }
        candidates.into_iter().find(|k| crate::kind_residual(self, k) <= crate::solver::CONSISTENT)
    }

    /// Close the open group `id`: capture its shape again into the same group from where its
    /// curves are now, relative to its axis, which did not move. The curves and the points on no
    /// curve made while it was open join it (curves that cannot be members are left out, see
    /// [`GroupClosed::left_out`]); the constraints wholly inside it are held again, except those
    /// that drove when it was opened. A group left with no curve goes with its axis.
    pub fn close_group(&mut self, id: &str) -> Result<GroupClosed> {
        self.close_group_taking(id, true)
    }

    /// [`Sketch::close_group`]; without `adopt`, with its members as they are listed, taking
    /// nothing made while it was open.
    fn close_group_taking(&mut self, id: &str, adopt: bool) -> Result<GroupClosed> {
        let index = self.groups.iter().position(|b| b.id == id).ok_or_else(|| SketchError::Unknown(id.into()))?;
        let b = self.groups.get(index).cloned().ok_or_else(|| SketchError::Unknown(id.into()))?;
        let Some(open) = &b.open else {
            return Err(SketchError::Invalid(format!("group {} is not open", b.label())));
        };
        let outside: HashSet<&str> = open.outside.iter().map(String::as_str).chain(std::iter::once(b.axis.as_str())).collect();
        let was: HashSet<&str> = b.curves.iter().map(String::as_str).collect();
        let check = MemberCheck::new(self, Some(id));
        let (mut kept, mut added, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
        // The members still there, then the curves drawn since it opened (their splines bring
        // their guide lines), in sketch order; another group's curves stay that group's.
        let drawn = self
            .curves
            .iter()
            .filter(|c| adopt && !outside.contains(c.id.as_str()) && !was.contains(c.id.as_str()) && c.spline_guide_owner().is_none())
            .map(|c| c.id.as_str())
            .filter(|c| check.owner.get(c).is_none_or(|o| o.id == id));
        for c in b.curves.iter().map(String::as_str).filter(|c| check.index.contains_key(c)).chain(drawn) {
            match check.member(self, c) {
                Ok(i) => {
                    kept.push(i);
                    if !was.contains(c) {
                        added.push(c.to_string());
                    }
                }
                Err(_) => left_out.push(c.to_string()),
            }
        }
        let others: HashSet<String> = check.owner.iter().filter(|(_, o)| o.id != id).map(|(c, _)| c.to_string()).collect();
        if kept.is_empty() {
            self.groups.remove(index);
            self.remove_group_axes(vec![b.axis.clone()]);
            self.prune_patterns();
            return Ok(GroupClosed { made: None, added, left_out });
        }
        let mut members = self.expand_group_members(kept, Some(id));
        // Another group's guide line, text, or pattern stays that group's.
        members.retain(|c| self.curves.get(*c).is_some_and(|c| !others.contains(c.id.as_str())));
        // A pattern that spans outside the open group (or includes projected/offset/other-group
        // curves), or a path-bound text whose path is outside, cannot be split: iterate to a
        // fixpoint so dropping one cannot leave an overlapping pattern or text partially inside.
        let outside_owned: HashSet<String> = outside.iter().map(|s| (*s).to_string()).collect();
        loop {
            let before = members.len();
            let member_set: HashSet<usize> = members.iter().copied().collect();
            let bad_patterns: HashSet<String> = self
                .patterns
                .iter()
                .filter(|p| !p.patterns_groups() && !p.groups.iter().any(|g| g == id))
                .filter(|p| {
                    let pat_curves: Vec<usize> = p
                        .entities
                        .iter()
                        .filter_map(|eid| self.curve_index(eid))
                        .chain(p.instances.iter().flat_map(|i| i.curves.iter().filter_map(|cid| self.curve_index(cid))))
                        .collect();
                    let touches = pat_curves.iter().any(|ci| member_set.contains(ci));
                    touches
                        && pat_curves.iter().any(|ci| {
                            !member_set.contains(ci)
                                || self.curves.get(*ci).is_none_or(|c| {
                                    (!adopt && !was.contains(c.id.as_str()))
                                        || outside_owned.contains(&c.id)
                                        || others.contains(&c.id)
                                        || check.member(self, &c.id).is_err()
                                })
                        })
                })
                .map(|p| p.id.clone())
                .collect();
            if !bad_patterns.is_empty() {
                let mut dropped_ids: HashSet<String> = HashSet::new();
                members.retain(|ci| {
                    let drop =
                        self.curves.get(*ci).is_some_and(|c| self.patterns.iter().any(|p| bad_patterns.contains(&p.id) && p.owns_curve(&c.id)));
                    if drop && let Some(c) = self.curves.get(*ci) {
                        dropped_ids.insert(c.id.clone());
                        if !outside_owned.contains(&c.id) && !left_out.contains(&c.id) {
                            left_out.push(c.id.clone());
                        }
                    }
                    !drop
                });
                added.retain(|cid| !dropped_ids.contains(cid));
            }
            let member_set: HashSet<usize> = members.iter().copied().collect();
            let bad_text_links: HashSet<String> = members
                .iter()
                .filter_map(|ci| self.curves.get(*ci).and_then(|c| c.link.as_deref()))
                .filter(|lid| {
                    self.link(lid)
                        .filter(|l| l.kind == LinkKind::Text)
                        .and_then(|l| match &l.source {
                            LinkSource::Text { style, .. } => style.path.as_deref(),
                            _ => None,
                        })
                        .is_some_and(|path_id| self.curve_index(path_id).is_none_or(|pi| !member_set.contains(&pi)))
                })
                .map(str::to_string)
                .collect();
            if !bad_text_links.is_empty() {
                let mut dropped_ids: HashSet<String> = HashSet::new();
                members.retain(|ci| {
                    let drop = self.curves.get(*ci).and_then(|c| c.link.as_deref()).is_some_and(|lid| bad_text_links.contains(lid));
                    if drop && let Some(c) = self.curves.get(*ci) {
                        dropped_ids.insert(c.id.clone());
                        if !left_out.contains(&c.id) {
                            left_out.push(c.id.clone());
                        }
                    }
                    !drop
                });
                added.retain(|id| !dropped_ids.contains(id));
            }
            if members.len() == before {
                break;
            }
        }
        if members.is_empty() {
            self.groups.remove(index);
            self.remove_group_axes(vec![b.axis.clone()]);
            self.prune_patterns();
            return Ok(GroupClosed { made: None, added, left_out });
        }
        if members.len() > MAX_GROUP_CURVES {
            return Err(SketchError::TooLarge);
        }
        // The points on no curve: those that were members on their own, those made since, and
        // standalone points/centres of patterns carried by the group.
        let mut loose = self.loose_points(&b);
        let open_pts: HashSet<&str> = open.points.iter().map(String::as_str).collect();
        if adopt {
            let theirs: HashSet<&str> = open.points.iter().chain(&open.own).map(String::as_str).collect();
            let mut on_curve = vec![false; self.points.len()];
            for p in self.curves.iter().flat_map(|c| c.kind.point_ids()) {
                if let Some(o) = on_curve.get_mut(p) {
                    *o = true;
                }
            }
            loose.extend(
                self.points
                    .iter()
                    .enumerate()
                    .filter(|(i, p)| !on_curve.get(*i).copied().unwrap_or(true) && !theirs.contains(p.id.as_str()))
                    .map(|(i, _)| i),
            );
            for p in self.pattern_loose_points(Some(id), &members, Some(&open_pts)) {
                if !loose.contains(&p) {
                    loose.push(p);
                }
            }
        }
        let outside_curves: Option<HashSet<String>> = b.open.as_ref().map(|o| o.outside.iter().cloned().collect());
        let mut group = b.clone();
        self.capture(&mut group, &members, &loose)?;
        group.open = None;
        check_group(&group)?;
        let made = GroupMade { group: group.id.clone(), axis: group.axis.clone(), origin: self.group_origin(&group), held: group.held.clone() };
        let has_copies = !self.patterns_of_seed_group(id).is_empty();
        let backup = has_copies.then(|| self.clone());
        if let Some(slot) = self.groups.get_mut(index) {
            *slot = group;
        }
        if has_copies && let Err(err) = self.sync_patterned_group_copies(id, None, outside_curves.as_ref()) {
            if let Some(prev) = backup {
                *self = prev;
            }
            return Err(err);
        }
        Ok(GroupClosed { made: Some(made), added, left_out })
    }

    /// Propagate edits of closed seed group `seed_id` (changed shape, added/removed curves,
    /// rebuilt text outlines, scale or name) to every copy group created by patterns of `seed_id`,
    /// preserving surviving copy curve and point ids and walking chained group patterns via BFS.
    pub(crate) fn sync_patterned_group_copies(
        &mut self,
        seed_id: &str,
        old_seed_curves_hint: Option<&[String]>,
        outside_curves_hint: Option<&HashSet<String>>,
    ) -> Result<()> {
        let mut queue: std::collections::VecDeque<String> = std::collections::VecDeque::from([seed_id.to_string()]);
        let mut visited: HashSet<String> = HashSet::from([seed_id.to_string()]);
        let mut old_curves_by_group: HashMap<String, Vec<String>> = HashMap::new();
        let mut deferred_drop_curves: Vec<String> = Vec::new();
        let mut deferred_drop_pts: Vec<String> = Vec::new();
        if let Some(old) = old_seed_curves_hint {
            old_curves_by_group.insert(seed_id.to_string(), old.to_vec());
        }
        while let Some(cur_seed) = queue.pop_front() {
            let Some(seed_group) = self.groups.iter().find(|b| b.id == cur_seed && !b.is_open()).cloned() else {
                continue;
            };
            let pat_ids: Vec<String> = self
                .patterns
                .iter()
                .filter(|p| p.groups.iter().any(|g| g == &cur_seed) || p.instances.iter().any(|i| i.groups.iter().any(|(s, _)| s == &cur_seed)))
                .map(|p| p.id.clone())
                .collect();
            for pat_id in pat_ids {
                let Some(mut pat) = self.patterns.iter().find(|p| p.id == pat_id).cloned() else { continue };
                // Reconstruct the old seed curve ids for `cur_seed` from `pat.entities` by
                // excluding curves owned by other seed groups and plain entities outside `cur_seed`.
                let other_seed_curves: HashSet<String> = pat
                    .groups
                    .iter()
                    .filter(|g| *g != &cur_seed)
                    .filter_map(|g| self.groups.iter().find(|b| b.id == *g))
                    .flat_map(|b| b.curves.iter().cloned())
                    .collect();
                let first_copy_of_cur = pat.instances.first().and_then(|i| i.groups.iter().find(|(s, _)| s == &cur_seed).map(|(_, c)| c.clone()));
                // The first instance pairs `pat.entities` curves 1-to-1 with `instance.curves`,
                // so any curve of `pat.entities` whose paired copy curve sits in `first_copy_of_cur`
                // belonged to `cur_seed`. When `count == 1` (`instances` empty), use the caller's
                // exact prior curves or outside-group set so plain sibling entities are preserved.
                let old_seed_curves: Vec<String> = if let (Some(inst0), Some(copy0_id)) = (pat.instances.first(), &first_copy_of_cur)
                    && let Some(copy0) = self.groups.iter().find(|b| b.id == *copy0_id)
                {
                    let copy0_set: HashSet<&str> = copy0.curves.iter().map(String::as_str).collect();
                    let ent_curves: Vec<&String> =
                        pat.entities.iter().filter(|e| self.curve_index(e).is_some() || !self.points.iter().any(|p| p.id == **e)).collect();
                    let mut paired: Vec<String> = ent_curves
                        .iter()
                        .zip(&inst0.curves)
                        .filter(|(_, copy_cid)| copy0_set.contains(copy_cid.as_str()))
                        .map(|(seed_cid, _)| (*seed_cid).clone())
                        .collect();
                    if paired.len() != copy0.curves.len() {
                        paired = ent_curves
                            .iter()
                            .filter(|e| {
                                !other_seed_curves.contains(e.as_str())
                                    && (cur_seed != seed_id || outside_curves_hint.is_none_or(|out| !out.contains(e.as_str())))
                            })
                            .map(|e| (*e).clone())
                            .collect();
                    }
                    paired
                } else if let Some(old) = old_curves_by_group.get(&cur_seed) {
                    old.clone()
                } else if cur_seed == seed_id
                    && let Some(outside) = outside_curves_hint
                {
                    pat.entities
                        .iter()
                        .filter(|e| !other_seed_curves.contains(e.as_str()) && !outside.contains(e.as_str()) && self.point_index(e).is_none())
                        .cloned()
                        .collect()
                } else {
                    pat.entities.iter().filter(|e| !other_seed_curves.contains(e.as_str()) && self.point_index(e).is_none()).cloned().collect()
                };
                let old_ent_curves: Vec<String> =
                    pat.entities.iter().filter(|e| self.curve_index(e).is_some() || !self.points.iter().any(|p| p.id == **e)).cloned().collect();
                let old_seed_set: HashSet<&str> = old_seed_curves.iter().map(String::as_str).collect();
                // Keep `pat.entities` in canonical sketch order (curves by index, then points by
                // index) so mixed group + plain patterns match `sketch.pattern.*` and never
                // trigger spurious full rebuilds on later count-only edits.
                let mut new_curve_entities: Vec<String> = Vec::with_capacity(pat.entities.len() + seed_group.curves.len());
                let mut new_point_entities: Vec<String> = Vec::new();
                for e in &pat.entities {
                    if old_seed_set.contains(e.as_str()) {
                        continue;
                    }
                    if self.curve_index(e).is_some() {
                        if !new_curve_entities.contains(e) {
                            new_curve_entities.push(e.clone());
                        }
                    } else if self.point_index(e).is_some() && !new_point_entities.contains(e) {
                        new_point_entities.push(e.clone());
                    }
                }
                for cid in &seed_group.curves {
                    if self.curve_index(cid).is_some() && !new_curve_entities.contains(cid) {
                        new_curve_entities.push(cid.clone());
                    }
                }
                new_curve_entities.sort_by_key(|cid| self.curve_index(cid).unwrap_or(usize::MAX));
                new_point_entities.sort_by_key(|pid| self.point_index(pid).unwrap_or(usize::MAX));
                let mut new_entities = new_curve_entities;
                new_entities.extend(new_point_entities);
                pat.entities = new_entities;

                let (seed_frame, seed_l) = self
                    .axis_frame(&seed_group.axis)
                    .ok_or_else(|| SketchError::Invalid(format!("group {} has no valid axis", seed_group.label())))?;
                let seed_inv = seed_frame.inverse();
                let (seed_o_id, seed_x_id) = self
                    .curve_index(&seed_group.axis)
                    .and_then(|a| self.curves.get(a))
                    .and_then(|c| c.kind.ends())
                    .and_then(|(o, x)| Some((self.points.get(o)?.id.clone(), self.points.get(x)?.id.clone())))
                    .ok_or_else(|| SketchError::Invalid(format!("group {} has no valid axis", seed_group.label())))?;

                // Collect stable string ids (not `usize` indices, which compact as each copy drops
                // deleted curves/points).
                let mut seed_curve_ids: Vec<String> = seed_group.curves.iter().filter(|id| self.curve_index(id).is_some()).cloned().collect();
                let spline_ids: std::collections::BTreeSet<String> = seed_curve_ids
                    .iter()
                    .filter_map(|id| self.curve_index(id).and_then(|ci| self.curves.get(ci)))
                    .filter(|c| matches!(c.kind, CurveKind::Spline { .. }))
                    .map(|c| c.id.clone())
                    .collect();
                let mut seen_cids: HashSet<String> = seed_curve_ids.iter().cloned().collect();
                let seed_guide_ids: Vec<String> = self
                    .curves
                    .iter()
                    .filter(|c| c.spline_guide_owner().is_some_and(|p| spline_ids.contains(p)))
                    .map(|c| c.id.clone())
                    .filter(|id| seen_cids.insert(id.clone()))
                    .collect();
                seed_curve_ids.extend(seed_guide_ids);

                let mut seed_pt_ids: Vec<String> = Vec::new();
                let mut seen_pids: HashSet<String> = HashSet::new();
                for cid in &seed_curve_ids {
                    if let Some(ci) = self.curve_index(cid)
                        && let Some(c) = self.curves.get(ci)
                    {
                        for p in c.kind.point_ids() {
                            if let Some(pid) = self.points.get(p).map(|pt| pt.id.clone())
                                && seen_pids.insert(pid.clone())
                            {
                                seed_pt_ids.push(pid);
                            }
                        }
                    }
                }
                for pid in &seed_group.loose {
                    if self.point_index(pid).is_some() && seen_pids.insert(pid.clone()) {
                        seed_pt_ids.push(pid.clone());
                    }
                }

                // Update every instance cleanly, resolving fresh indices from stable ids on each
                // pass, and defer all removals until the entire BFS propagation finishes so
                // downstream chained patterns (`A -> B -> C`) are never pruned before their turn.
                for inst_idx in 0..pat.instances.len() {
                    let Some(copy_id) =
                        pat.instances.get(inst_idx).and_then(|inst| inst.groups.iter().find(|(s, _)| s == &cur_seed)).map(|(_, c)| c.clone())
                    else {
                        continue;
                    };
                    let Some(copy_group) = self.groups.iter().find(|b| b.id == copy_id).cloned() else {
                        continue;
                    };
                    old_curves_by_group.insert(copy_id.clone(), copy_group.curves.clone());
                    let (copy_frame, copy_l) = self
                        .axis_frame(&copy_group.axis)
                        .ok_or_else(|| SketchError::Invalid(format!("group {} has no valid axis", copy_group.label())))?;
                    let (copy_o_id, copy_x_id) = self
                        .curve_index(&copy_group.axis)
                        .and_then(|a| self.curves.get(a))
                        .and_then(|c| c.kind.ends())
                        .and_then(|(o, x)| Some((self.points.get(o)?.id.clone(), self.points.get(x)?.id.clone())))
                        .ok_or_else(|| SketchError::Invalid(format!("group {} has no valid axis", copy_group.label())))?;
                    let radius_scale = copy_l / seed_l;
                    let map_pos = |pos: Vec2| -> Vec2 { copy_frame.point(seed_inv.point(pos) * radius_scale) };

                    let old_copy_curves_set: HashSet<String> = copy_group.curves.iter().cloned().collect();
                    let old_copy_pts_set: HashSet<String> = copy_group.points.iter().map(|(id, _)| id.clone()).collect();
                    let existing_pt_by_seed: HashMap<String, String> = pat
                        .instances
                        .get(inst_idx)
                        .into_iter()
                        .flat_map(|inst| inst.points.iter())
                        .filter(|(_, q)| self.point_index(q).is_some())
                        .cloned()
                        .collect();
                    let old_seed_to_copy_curve: HashMap<String, String> = pat
                        .instances
                        .get(inst_idx)
                        .map(|inst| old_ent_curves.iter().cloned().zip(inst.curves.iter().cloned()).collect())
                        .unwrap_or_default();
                    let existing_curve_by_seed: HashMap<String, String> = old_seed_to_copy_curve
                        .iter()
                        .filter(|(_, copy_cid)| old_copy_curves_set.contains(copy_cid.as_str()))
                        .map(|(seed_cid, copy_cid)| (seed_cid.clone(), copy_cid.clone()))
                        .collect();

                    // Map every seed point: reuse copied axis endpoints for members sharing an
                    // axis endpoint (`make_group_on`), and reuse surviving copy member point ids.
                    let mut pt_id_map: HashMap<String, String> = HashMap::new();
                    let mut reused_pts: HashSet<String> = HashSet::new();
                    pt_id_map.insert(seed_o_id.clone(), copy_o_id.clone());
                    pt_id_map.insert(seed_x_id.clone(), copy_x_id.clone());
                    reused_pts.insert(copy_o_id.clone());
                    reused_pts.insert(copy_x_id.clone());
                    for seed_pid in &seed_pt_ids {
                        if pt_id_map.contains_key(seed_pid) {
                            continue;
                        }
                        let Some(seed_pos) = self.point_index(seed_pid).and_then(|pi| self.point(pi)) else { continue };
                        let target = map_pos(seed_pos);
                        if !in_range(target) {
                            return Err(SketchError::Invalid("pattern point is out of range".into()));
                        }
                        if let Some(copy_pid) = existing_pt_by_seed.get(seed_pid)
                            && let Some(qi) = self.point_index(copy_pid)
                            && let Some(slot) = self.points.get_mut(qi)
                        {
                            slot.pos = target;
                            pt_id_map.insert(seed_pid.clone(), copy_pid.clone());
                            reused_pts.insert(copy_pid.clone());
                        } else {
                            let qi = self.add_point(target, None)?;
                            let copy_pid = self.points.get(qi).map(|p| p.id.clone()).unwrap_or_default();
                            pt_id_map.insert(seed_pid.clone(), copy_pid);
                        }
                    }

                    // Resolve current point index map: seed point index -> copy point index.
                    let pt_index_by_id: HashMap<&str, usize> = self.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
                    let seed_to_copy_pi: HashMap<usize, usize> = pt_id_map
                        .iter()
                        .filter_map(|(sid, cid)| Some((*pt_index_by_id.get(sid.as_str())?, *pt_index_by_id.get(cid.as_str())?)))
                        .collect();

                    // Map every seed curve (reusing surviving copy curve ids in place).
                    let mut curve_id_map: HashMap<String, String> = HashMap::new();
                    let mut reused_curves: HashSet<String> = HashSet::new();
                    let mut new_curves_to_push: Vec<crate::model::Curve> = Vec::new();
                    let mut updates_in_place: Vec<(String, crate::model::Curve)> = Vec::new();
                    for seed_cid in &seed_curve_ids {
                        let Some(sc) = self.curve_index(seed_cid).and_then(|ci| self.curves.get(ci)).cloned() else { continue };
                        let mut kind = sc.kind.clone();
                        kind.map_points(&|p| seed_to_copy_pi.get(&p).copied().unwrap_or(p));
                        match &mut kind {
                            CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } | CurveKind::EllipticalArc { r, .. } => {
                                *r = (*r * radius_scale).abs().max(1e-9);
                            }
                            _ => {}
                        }
                        let infinite = sc.infinite && matches!(kind, CurveKind::Line { .. });
                        if let Some(copy_cid) = existing_curve_by_seed.get(&sc.id)
                            && self.curve_index(copy_cid).is_some()
                        {
                            curve_id_map.insert(sc.id.clone(), copy_cid.clone());
                            reused_curves.insert(copy_cid.clone());
                            updates_in_place.push((
                                copy_cid.clone(),
                                crate::model::Curve {
                                    id: copy_cid.clone(),
                                    kind,
                                    construction: sc.construction,
                                    reversed: sc.reversed,
                                    link: None,
                                    centerline: false,
                                    fixed: false,
                                    infinite,
                                    spline_handle_of: sc.spline_handle_of,
                                    spline_control_polygon_of: sc.spline_control_polygon_of,
                                    cut_from: None,
                                },
                            ));
                        } else {
                            let prefix = if sc.spline_guide_owner().is_some() {
                                "h"
                            } else {
                                match &kind {
                                    CurveKind::Ellipse { .. } | CurveKind::EllipticalArc { .. } => "e",
                                    CurveKind::Spline { .. } => "s",
                                    CurveKind::Conic { .. } => "n",
                                    CurveKind::Line { .. } => "l",
                                    CurveKind::Circle { .. } => "c",
                                    CurveKind::Arc { .. } => "a",
                                }
                            };
                            let copy_cid = self.fresh(prefix)?;
                            curve_id_map.insert(sc.id.clone(), copy_cid.clone());
                            new_curves_to_push.push(crate::model::Curve {
                                id: copy_cid,
                                kind,
                                construction: sc.construction,
                                reversed: sc.reversed,
                                link: None,
                                centerline: false,
                                fixed: false,
                                infinite,
                                spline_handle_of: sc.spline_handle_of,
                                spline_control_polygon_of: sc.spline_control_polygon_of,
                                cut_from: None,
                            });
                        }
                    }
                    if self.curves.len().saturating_add(new_curves_to_push.len()) > crate::limits::max_curves() {
                        return Err(SketchError::TooLarge);
                    }
                    for (copy_cid, mut updated) in updates_in_place {
                        for parent in [&mut updated.spline_handle_of, &mut updated.spline_control_polygon_of].into_iter().flatten() {
                            if let Some(mapped) = curve_id_map.get(parent) {
                                *parent = mapped.clone();
                            }
                        }
                        if let Some(ci) = self.curve_index(&copy_cid)
                            && let Some(slot) = self.curves.get_mut(ci)
                        {
                            *slot = updated;
                        }
                    }
                    for mut fresh_curve in new_curves_to_push {
                        for parent in [&mut fresh_curve.spline_handle_of, &mut fresh_curve.spline_control_polygon_of].into_iter().flatten() {
                            if let Some(mapped) = curve_id_map.get(parent) {
                                *parent = mapped.clone();
                            }
                        }
                        self.curves.push(fresh_curve);
                    }

                    // Update `copy_group` BEFORE removing dropped curves so `prune_groups` doesn't
                    // mistake temporary drops for deleting `copy_group`.
                    let new_copy_curves: Vec<String> = seed_group.curves.iter().filter_map(|id| curve_id_map.get(id).cloned()).collect();
                    let new_copy_points: Vec<(String, [f64; 2])> =
                        seed_group.points.iter().filter_map(|(pid, uv)| Some((pt_id_map.get(pid)?.clone(), *uv))).collect();
                    let new_copy_radii: Vec<(String, f64)> =
                        seed_group.radii.iter().filter_map(|(cid, k)| Some((curve_id_map.get(cid)?.clone(), *k))).collect();
                    let new_copy_loose: Vec<String> = seed_group.loose.iter().filter_map(|pid| pt_id_map.get(pid).cloned()).collect();
                    if let Some(slot) = self.groups.iter_mut().find(|b| b.id == copy_id) {
                        slot.name.clone_from(&seed_group.name);
                        slot.curves = new_copy_curves.clone();
                        slot.scale = seed_group.scale;
                        slot.length = seed_group.length;
                        slot.points = new_copy_points;
                        slot.radii = new_copy_radii;
                        slot.loose = new_copy_loose;
                        slot.texts.clear();
                        slot.patterns.clear();
                    }

                    // Update `inst.curves` in strict 1-to-1 order matching canonical `pat.entities`
                    // (followed by spline guide curves) and reconcile `inst.points` / `PatternPoint`
                    // constraints when shared endpoints move between group and plain-sibling ownership.
                    let inst_index = pat.instances.get(inst_idx).map(|i| i.index).unwrap_or([0, 0]);
                    let inst_other_groups: Vec<String> = pat
                        .instances
                        .get(inst_idx)
                        .map(|i| i.groups.iter().filter(|(_, c)| *c != copy_id).map(|(_, c)| c.clone()).collect())
                        .unwrap_or_default();
                    let mut newly_owned_non_axis_pts: HashSet<String> = HashSet::new();
                    for seed_pid in &seed_pt_ids {
                        if let Some(cid) = pt_id_map.get(seed_pid)
                            && *cid != copy_o_id
                            && *cid != copy_x_id
                            && !old_copy_pts_set.contains(cid)
                        {
                            newly_owned_non_axis_pts.insert(cid.clone());
                        }
                    }
                    let mut retained_plain_pts: HashSet<String> = HashSet::new();
                    let mut need_pattern_points: Vec<(String, String)> = Vec::new();
                    if let Some(inst) = pat.instances.get_mut(inst_idx) {
                        let mut next_inst_curves: Vec<String> = Vec::with_capacity(inst.curves.len() + new_copy_curves.len());
                        let mut emitted_curves: HashSet<String> = HashSet::new();
                        for eid in &pat.entities {
                            if self.curve_index(eid).is_none() {
                                continue;
                            }
                            if let Some(copy_cid) = curve_id_map.get(eid) {
                                if emitted_curves.insert(copy_cid.clone()) {
                                    next_inst_curves.push(copy_cid.clone());
                                }
                            } else if let Some(old_copy) = old_seed_to_copy_curve.get(eid)
                                && !old_copy_curves_set.contains(old_copy)
                                && emitted_curves.insert(old_copy.clone())
                            {
                                next_inst_curves.push(old_copy.clone());
                            }
                        }
                        // Keep surviving non-group spline guides and newly added guides of `copy_group`.
                        for cid in &inst.curves {
                            if !old_copy_curves_set.contains(cid) && emitted_curves.insert(cid.clone()) {
                                next_inst_curves.push(cid.clone());
                            }
                        }
                        for cid in curve_id_map.values() {
                            if emitted_curves.insert(cid.clone()) {
                                next_inst_curves.push(cid.clone());
                            }
                        }
                        inst.curves = next_inst_curves;

                        // Points still referenced by surviving curves of this instance outside `copy_group`.
                        let copy_curve_set: HashSet<&str> = curve_id_map.values().map(String::as_str).collect();
                        let other_inst_pts: HashSet<String> = inst
                            .curves
                            .iter()
                            .filter(|cid| !copy_curve_set.contains(cid.as_str()))
                            .filter_map(|cid| self.curve_index(cid).and_then(|ci| self.curves.get(ci)))
                            .flat_map(|c| c.kind.point_ids())
                            .filter_map(|pi| self.points.get(pi).map(|p| p.id.clone()))
                            .collect();
                        let mut positioned_by_other_group: HashSet<String> = HashSet::from([copy_o_id.clone(), copy_x_id.clone()]);
                        for og in &inst_other_groups {
                            if let Some(b) = self.groups.iter().find(|g| g.id == *og) {
                                positioned_by_other_group.extend(b.points.iter().map(|(pid, _)| pid.clone()));
                                if let Some((ao, ax)) = self.curve_index(&b.axis).and_then(|a| self.curves.get(a)).and_then(|c| c.kind.ends()) {
                                    if let Some(p) = self.points.get(ao) {
                                        positioned_by_other_group.insert(p.id.clone());
                                    }
                                    if let Some(p) = self.points.get(ax) {
                                        positioned_by_other_group.insert(p.id.clone());
                                    }
                                }
                            }
                        }

                        let explicit_plain_pts: HashSet<&str> =
                            pat.entities.iter().filter(|e| self.point_index(e).is_some()).map(String::as_str).collect();
                        let mut next_inst_points: Vec<(String, String)> = Vec::with_capacity(inst.points.len() + seed_pt_ids.len());
                        for (s, q) in &inst.points {
                            if !old_copy_pts_set.contains(q) {
                                next_inst_points.push((s.clone(), q.clone()));
                            } else if !reused_pts.contains(q)
                                && (other_inst_pts.contains(q) || explicit_plain_pts.contains(s.as_str()))
                                && self.point_index(s).is_some()
                                && self.point_index(q).is_some()
                            {
                                retained_plain_pts.insert(q.clone());
                                next_inst_points.push((s.clone(), q.clone()));
                                if !positioned_by_other_group.contains(q) {
                                    need_pattern_points.push((s.clone(), q.clone()));
                                }
                            }
                        }
                        for seed_pid in &seed_pt_ids {
                            if let Some(cid) = pt_id_map.get(seed_pid)
                                && !next_inst_points.iter().any(|(_, q)| q == cid)
                            {
                                next_inst_points.push((seed_pid.clone(), cid.clone()));
                            }
                        }
                        inst.points = next_inst_points;

                        // Drop any now-redundant `PatternPoint` for shared points newly absorbed
                        // into `copy_group` (they are now positioned by the group itself).
                        if !newly_owned_non_axis_pts.is_empty() {
                            let drop_cids: HashSet<String> = inst
                                .constraints
                                .iter()
                                .filter(|cid| {
                                    self.constraints.iter().any(|c| {
                                        c.id == **cid
                                            && matches!(c.kind, ConstraintKind::PatternPoint { q, .. } if self.points.get(q).is_some_and(|p| newly_owned_non_axis_pts.contains(&p.id)))
                                    })
                                })
                                .cloned()
                                .collect();
                            if !drop_cids.is_empty() {
                                self.constraints.retain(|c| !drop_cids.contains(&c.id));
                                inst.constraints.retain(|cid| !drop_cids.contains(cid));
                            }
                        }
                    }

                    // Add `PatternPoint` relations for shared endpoints that left `copy_group` but
                    // remain used by plain sibling curves in this instance.
                    if !need_pattern_points.is_empty() {
                        let (pat_center, pat_angle) = match &pat.kind {
                            crate::pattern::SketchPatternKind::Circular { center, count, angle, alignment, reversed } => {
                                let c_idx = self.resolve_point(center);
                                let full = (angle.abs() - 360.0).abs() < 1e-9;
                                let step = angle / if full { *count as f64 } else { (count.max(&2) - 1) as f64 };
                                (c_idx, (step * alignment.multiplier(inst_index[0], *reversed)).to_radians())
                            }
                            crate::pattern::SketchPatternKind::Rectangular { .. } => (None, 0.0),
                        };
                        let (pat_offset, pat_directions) = crate::pattern::linear_displacement(self, &pat.kind, inst_index, Vec2::ZERO);
                        for (s, q) in need_pattern_points {
                            if let (Some(sp), Some(qp)) = (self.point_index(&s), self.point_index(&q)) {
                                let already = pat.instances.get(inst_idx).is_some_and(|inst| {
                                    inst.constraints.iter().any(|cid| {
                                        self.constraints.iter().any(|c| {
                                            c.id == *cid && matches!(c.kind, ConstraintKind::PatternPoint { p, q: cq, .. } if p == sp && cq == qp)
                                        })
                                    })
                                });
                                if !already {
                                    let cid = self.add_constraint(
                                        ConstraintKind::PatternPoint {
                                            p: sp,
                                            q: qp,
                                            center: pat_center,
                                            angle: pat_angle,
                                            offset: pat_offset,
                                            directions: pat_directions,
                                        },
                                        None,
                                    )?;
                                    if let Some(inst) = pat.instances.get_mut(inst_idx) {
                                        inst.constraints.push(cid);
                                    }
                                }
                            }
                        }
                    }

                    // Defer dropping removed copy curves/points until every instance of `pat`
                    // has been updated and written back.
                    for cid in &old_copy_curves_set {
                        if !reused_curves.contains(cid.as_str()) {
                            deferred_drop_curves.push(cid.clone());
                        }
                    }
                    for pid in &old_copy_pts_set {
                        if !reused_pts.contains(pid.as_str()) && !retained_plain_pts.contains(pid.as_str()) {
                            deferred_drop_pts.push(pid.clone());
                        }
                    }
                    if visited.insert(copy_id.clone()) {
                        queue.push_back(copy_id);
                    }
                }
                if let Some(slot) = self.patterns.iter_mut().find(|p| p.id == pat_id) {
                    *slot = pat;
                }
            }
        }
        let drop_curves: Vec<usize> = deferred_drop_curves.iter().filter_map(|cid| self.curve_index(cid)).collect();
        if !drop_curves.is_empty() {
            self.remove_curves(&drop_curves);
        }
        let used: HashSet<usize> = self.curves.iter().flat_map(|c| c.kind.point_ids()).collect();
        let orphan_pts: Vec<usize> =
            deferred_drop_pts.iter().filter_map(|pid| self.point_index(pid)).filter(|pi| *pi != 0 && !used.contains(pi)).collect();
        if !orphan_pts.is_empty() {
            self.remove_points(&orphan_pts);
        }
        Ok(())
    }

    /// Close every open group, taking what was made while it was open (a sketch left). A group
    /// that cannot be captured again is ungrouped: its curves stay, with every constraint driving.
    pub fn close_open_groups(&mut self) {
        self.close_every_open(true);
    }

    /// Close every open group with its members as they are listed, taking nothing else in (a
    /// design opened: what its file says was drawn while it was open is not trusted).
    pub fn close_open_groups_as_saved(&mut self) {
        self.close_every_open(false);
    }

    fn close_every_open(&mut self, adopt: bool) {
        let open: Vec<String> = self.groups.iter().filter(|b| b.is_open()).map(|b| b.id.clone()).collect();
        let mut dropped = false;
        for id in open {
            if self.close_group_taking(&id, adopt).is_err() {
                // For a patterned seed group whose new edits cannot propagate, fall back to
                // closing its pre-open members before ungrouping so its pattern copies survive.
                if adopt && !self.patterns_of_seed_group(&id).is_empty() && self.close_group_taking(&id, false).is_ok() {
                    continue;
                }
                self.groups.retain(|b| b.id != id);
                dropped = true;
            }
        }
        if dropped {
            self.prune_patterns();
        }
    }

    /// What an edit changed outside the group open in `before` that is still open here: the id
    /// of the first curve, point or constraint outside its contents the edit changed, moved,
    /// removed or put in a group, or of a constraint it added that names nothing inside the
    /// group or names its axis. `None` when no group was open, or the edit closed it.
    pub fn outside_change(&self, before: &Sketch) -> Option<String> {
        let open = before.open_group_now()?;
        if !self.open_group_now().is_some_and(|b| b.id == open.id) {
            return None;
        }
        let (free, inside) = before.open_contents()?;
        let (free_now, inside_now) = self.open_contents()?;
        let curves_now: HashMap<&str, usize> = self.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
        let points_now: HashMap<&str, usize> = self.points.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
        let owners = |sk: &'_ Sketch| -> HashMap<String, String> {
            sk.groups.iter().flat_map(|b| b.curves.iter().chain(std::iter::once(&b.axis)).map(|c| (c.clone(), b.id.clone()))).collect()
        };
        let (owned, owned_now) = (owners(before), owners(self));
        for (i, c) in before.curves.iter().enumerate().filter(|(i, _)| !inside.get(*i).copied().unwrap_or(false)) {
            let Some(&j) = curves_now.get(c.id.as_str()) else { return Some(c.id.clone()) };
            if curve_shape(before, i) != curve_shape(self, j) || owned.get(&c.id) != owned_now.get(&c.id) {
                return Some(c.id.clone());
            }
        }
        for (_, p) in before.points.iter().enumerate().filter(|(i, _)| !free.get(*i).copied().unwrap_or(false)) {
            if points_now.get(p.id.as_str()).and_then(|j| self.points.get(*j)) != Some(p) {
                return Some(p.id.clone());
            }
        }
        let fixed = |sk: &Sketch, c: &Constraint, free: &[bool], inside: &[bool]| {
            // A PatternSpacing dimension names no indices directly; it belongs inside the open
            // group iff its pattern's owned entities are all inside the open group.
            if let ConstraintKind::PatternSpacing { pattern, .. } = &c.kind {
                return !sk.patterns.iter().find(|p| p.id == *pattern).is_some_and(|pat| {
                    !pat.patterns_groups()
                        && pat.entities.iter().all(|id| {
                            sk.curve_index(id).is_some_and(|ci| inside.get(ci).copied().unwrap_or(false))
                                || sk.point_index(id).is_some_and(|pi| free.get(pi).copied().unwrap_or(false))
                        })
                        && pat
                            .instances
                            .iter()
                            .all(|inst| inst.curves.iter().all(|id| sk.curve_index(id).is_some_and(|ci| inside.get(ci).copied().unwrap_or(false))))
                });
            }
            // A PatternPoint inside an open group may read the group's axis as a direction line or
            // its origin as a circular centre without moving the axis itself.
            if let ConstraintKind::PatternPoint { p, q, .. } = &c.kind
                && free.get(*p).copied().unwrap_or(false)
                && free.get(*q).copied().unwrap_or(false)
            {
                return false;
            }
            let axis = sk.curve_index(&open.axis);
            let axis_points = axis.and_then(|a| sk.curves.get(a)).and_then(|c| c.kind.ends()).map(|(o, x)| [o, x]);
            let (ps, cs) = c.kind.indices();
            let on_axis = cs.iter().any(|k| Some(*k) == axis) || ps.iter().any(|p| axis_points.is_some_and(|e| e.contains(p)));
            let names_inside =
                ps.iter().any(|p| free.get(*p).copied().unwrap_or(false)) || cs.iter().any(|k| inside.get(*k).copied().unwrap_or(false));
            on_axis || !names_inside
        };
        let constraints_now: HashMap<&str, &Constraint> = self.constraints.iter().map(|c| (c.id.as_str(), c)).collect();
        for c in before.constraints.iter().filter(|c| fixed(before, c, &free, &inside)) {
            if constraints_now.get(c.id.as_str()).is_none_or(|now| constraint_shape(before, c) != constraint_shape(self, now)) {
                return Some(c.id.clone());
            }
        }
        let had: HashSet<&str> = before.constraints.iter().map(|c| c.id.as_str()).collect();
        self.constraints.iter().find(|c| !had.contains(c.id.as_str()) && fixed(self, c, &free_now, &inside_now)).map(|c| c.id.clone())
    }

    /// The id of group `b`'s origin, the start of its axis.
    fn group_origin(&self, b: &SketchGroup) -> String {
        self.curve_index(&b.axis)
            .and_then(|c| self.curves.get(c))
            .and_then(|c| c.kind.ends())
            .and_then(|(o, _)| self.points.get(o))
            .map(|p| p.id.clone())
            .unwrap_or_default()
    }

    /// The curves `ids` as members of one group: each known, once, and able to be a member (see
    /// [`Sketch::make_group`]); with the guide lines of member splines. `except`: the group
    /// being edited, whose own members and axis may be named.
    fn group_members(&self, ids: &[String], except: Option<&str>) -> Result<Vec<usize>> {
        if ids.is_empty() {
            return Err(SketchError::Invalid("name the curves to make a group of".into()));
        }
        if ids.len() > MAX_GROUP_CURVES {
            return Err(SketchError::TooLarge);
        }
        let check = MemberCheck::new(self, except);
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        for id in ids {
            if seen.insert(id.as_str()) {
                members.push(check.member(self, id)?);
            }
        }
        let members = self.expand_group_members(members, except);
        if members.len() > MAX_GROUP_CURVES {
            return Err(SketchError::TooLarge);
        }
        // A guide line comes with its spline, and a text's outlines or a pattern's curves come
        // together, only when no other group has them.
        for c in members.iter().filter_map(|c| self.curves.get(*c)).filter(|c| !seen.contains(c.id.as_str())) {
            check.member(self, &c.id)?;
        }
        self.check_text_paths(&members)?;
        Ok(members)
    }

    /// Expand `members` to a fixpoint of text links, sketch patterns, and spline guides.
    fn expand_group_members(&self, mut members: Vec<usize>, except: Option<&str>) -> Vec<usize> {
        loop {
            let before = members.len();
            members = self.with_text_curves(members);
            members = self.with_pattern_curves(members, except);
            members = self.with_guides(members);
            if members.len() == before {
                return members;
            }
        }
    }

    /// `members` with every curve owned by any sketch pattern that any curve in `members` belongs
    /// to. When editing/closing group `except`, outer patterns that copy `except` as a seed or
    /// copy group are skipped so editing a patterned group never pulls in its sibling copies.
    fn with_pattern_curves(&self, mut members: Vec<usize>, except: Option<&str>) -> Vec<usize> {
        if self.patterns.is_empty() {
            return members;
        }
        let mut named: HashSet<usize> = members.iter().copied().collect();
        let member_ids: Vec<String> = members.iter().filter_map(|ci| self.curves.get(*ci).map(|c| c.id.clone())).collect();
        for pat in &self.patterns {
            if let Some(gid) = except
                && (pat.groups.iter().any(|g| g == gid) || pat.instances.iter().any(|i| i.groups.iter().any(|(s, c)| s == gid || c == gid)))
            {
                continue;
            }
            if !member_ids.iter().any(|id| pat.owns_curve(id)) {
                continue;
            }
            for eid in &pat.entities {
                if let Some(ci) = self.curve_index(eid)
                    && named.insert(ci)
                {
                    members.push(ci);
                }
            }
            for inst in &pat.instances {
                for cid in &inst.curves {
                    if let Some(ci) = self.curve_index(cid)
                        && named.insert(ci)
                    {
                        members.push(ci);
                    }
                }
            }
        }
        members
    }

    /// Standalone points owned by sketch patterns carried inside `members`: loose seed/copy
    /// points, plus a standalone unpinned `Circular::center` not shared with any curve, other
    /// group, or outside pattern.
    fn pattern_loose_points(&self, except: Option<&str>, members: &[usize], open_points: Option<&HashSet<&str>>) -> Vec<usize> {
        if self.patterns.is_empty() {
            return Vec::new();
        }
        let member_ids: HashSet<&str> = members.iter().filter_map(|ci| self.curves.get(*ci).map(|c| c.id.as_str())).collect();
        let carried: HashSet<&str> = self
            .patterns
            .iter()
            .filter(|p| !p.patterns_groups() && except.is_none_or(|gid| !p.groups.iter().any(|g| g == gid)))
            .filter(|p| {
                let mut any = false;
                let all_in =
                    p.entities.iter().filter(|e| self.curve_index(e).is_some()).chain(p.instances.iter().flat_map(|i| &i.curves)).all(|id| {
                        any = true;
                        member_ids.contains(id.as_str())
                    });
                any && all_in
            })
            .map(|p| p.id.as_str())
            .collect();
        if carried.is_empty() {
            return Vec::new();
        }
        let mut on_curve: HashSet<usize> = HashSet::new();
        for c in &self.curves {
            on_curve.extend(c.kind.point_ids());
        }
        let mut pinned_pts: HashSet<usize> = HashSet::new();
        for c in &self.constraints {
            if !c.driven {
                match c.kind {
                    ConstraintKind::Fix { p } | ConstraintKind::Pierce { p, .. } => {
                        pinned_pts.insert(p);
                    }
                    _ => {}
                }
            }
        }
        let other_group_pts: HashSet<&str> = self
            .groups
            .iter()
            .filter(|b| Some(b.id.as_str()) != except)
            .flat_map(|b| b.points.iter().map(|(p, _)| p.as_str()).chain(b.loose.iter().map(String::as_str)))
            .collect();
        let adoptable = |pi: usize| -> bool {
            if pi == 0 || on_curve.contains(&pi) || pinned_pts.contains(&pi) {
                return false;
            }
            let Some(p) = self.points.get(pi) else { return false };
            if p.fixed || p.link.is_some() || p.exprs.is_some() || other_group_pts.contains(p.id.as_str()) {
                return false;
            }
            if open_points.is_some_and(|op| op.contains(p.id.as_str())) {
                return false;
            }
            true
        };
        let mut out: Vec<usize> = Vec::new();
        for pat in self.patterns.iter().filter(|p| carried.contains(p.id.as_str())) {
            for eid in &pat.entities {
                if self.curve_index(eid).is_none()
                    && let Some(pi) = self.point_index(eid)
                    && adoptable(pi)
                    && !out.contains(&pi)
                {
                    out.push(pi);
                }
            }
            for inst in &pat.instances {
                for (_, q) in &inst.points {
                    if let Some(pi) = self.point_index(q)
                        && adoptable(pi)
                        && !out.contains(&pi)
                    {
                        out.push(pi);
                    }
                }
            }
            if let crate::pattern::SketchPatternKind::Circular { center, .. } = &pat.kind
                && let Some(cp) = self.resolve_point(center)
                && adoptable(cp)
                && let Some(cid) = self.points.get(cp).map(|p| p.id.as_str())
                && !self.patterns.iter().any(|other| !carried.contains(other.id.as_str()) && other.contains(cid))
                && !out.contains(&cp)
            {
                out.push(cp);
            }
        }
        out
    }

    /// `members` with every curve of every text link that any curve in `members` belongs to.
    fn with_text_curves(&self, mut members: Vec<usize>) -> Vec<usize> {
        let mut text_links: Vec<&str> = Vec::new();
        for &ci in &members {
            if self.is_text_curve(ci)
                && let Some(link) = self.curves.get(ci).and_then(|c| c.link.as_deref())
                && !text_links.contains(&link)
            {
                text_links.push(link);
            }
        }
        if text_links.is_empty() {
            return members;
        }
        let mut named: HashSet<usize> = members.iter().copied().collect();
        for link in text_links {
            for ci in self.link_curves(link) {
                if named.insert(ci) {
                    members.push(ci);
                }
            }
        }
        members
    }

    /// Refuse a text on a path whose path curve is not among `members`.
    fn check_text_paths(&self, members: &[usize]) -> Result<()> {
        let set: HashSet<usize> = members.iter().copied().collect();
        let mut checked: HashSet<&str> = HashSet::new();
        for &ci in members {
            let Some(link_id) = self.curves.get(ci).and_then(|c| c.link.as_deref()) else { continue };
            if !checked.insert(link_id) {
                continue;
            }
            let Some(LinkSource::Text { style, .. }) = self.link(link_id).filter(|l| l.kind == LinkKind::Text).map(|l| &l.source) else {
                continue;
            };
            if let Some(path_id) = style.path.as_deref()
                && self.curve_index(path_id).is_none_or(|pi| !set.contains(&pi))
            {
                let curve_id = self.curves.get(ci).map(|c| c.id.as_str()).unwrap_or(link_id);
                return Err(SketchError::Invalid(format!(
                    "`{curve_id}` is text on path `{path_id}`: include `{path_id}` in the group, or take the text off it"
                )));
            }
        }
        Ok(())
    }

    /// `members` with the guide lines of the splines among them.
    fn with_guides(&self, mut members: Vec<usize>) -> Vec<usize> {
        let splines: HashSet<&str> = members.iter().filter_map(|c| self.curves.get(*c)).map(|c| c.id.as_str()).collect();
        let named: HashSet<usize> = members.iter().copied().collect();
        let guides: Vec<usize> = self
            .curves
            .iter()
            .enumerate()
            .filter(|(i, c)| c.spline_guide_owner().is_some_and(|o| splines.contains(o)) && !named.contains(i))
            .map(|(i, _)| i)
            .collect();
        members.extend(guides);
        members
    }

    /// The points of the curves `members`, each once, in order.
    fn member_points(&self, members: &[usize]) -> Vec<usize> {
        let mut seen = HashSet::new();
        members.iter().filter_map(|c| self.curves.get(*c)).flat_map(|c| c.kind.point_ids()).filter(|p| seen.insert(*p)).collect()
    }

    /// The box around the curves `members`: their points, and the extents of circles and ellipses.
    fn members_box(&self, members: &[usize]) -> Option<(Vec2, Vec2)> {
        let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
        let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut grow = |p: Vec2, r: f64| {
            lo = Vec2::new(lo.x.min(p.x - r), lo.y.min(p.y - r));
            hi = Vec2::new(hi.x.max(p.x + r), hi.y.max(p.y + r));
        };
        for c in members.iter().filter_map(|c| self.curves.get(*c)) {
            for p in c.kind.point_ids() {
                grow(self.point(p)?, 0.0);
            }
            match c.kind {
                CurveKind::Circle { c, r } => grow(self.point(c)?, r.abs()),
                CurveKind::Ellipse { c, m, r } | CurveKind::EllipticalArc { c, m, r, .. } => {
                    let (c, m) = (self.point(c)?, self.point(m)?);
                    grow(c, c.dist(m).max(r.abs()));
                }
                _ => {}
            }
        }
        (lo.x.is_finite() && hi.x.is_finite() && lo.y.is_finite() && hi.y.is_finite()).then_some((lo, hi))
    }

    /// Drop from groups what the sketch no longer has: members, points, radii and held
    /// constraints. A group whose axis is gone is ungrouped. Returns the axes of the groups that
    /// lost every member, which are dropped too; the caller removes those lines.
    pub fn prune_groups(&mut self) -> Vec<String> {
        if self.groups.is_empty() {
            return Vec::new();
        }
        let curves: HashMap<&str, &crate::model::Curve> = self.curves.iter().map(|c| (c.id.as_str(), c)).collect();
        let constraints: HashSet<&str> = self.constraints.iter().map(|c| c.id.as_str()).collect();
        let existing: HashSet<&str> = self.points.iter().map(|p| p.id.as_str()).collect();
        let axis_ok = |axis: &str| curves.get(axis).is_some_and(|c| matches!(c.kind, CurveKind::Line { a, b } if a != b));
        let mut empty = Vec::new();
        let mut kept = Vec::with_capacity(self.groups.len());
        let mut shrunk = Vec::with_capacity(self.groups.len());
        let mut loose = Vec::new();
        let mut loose_patterns: Vec<(GroupPattern, bool)> = Vec::new();
        for mut b in std::mem::take(&mut self.groups) {
            if !axis_ok(&b.axis) {
                let rescaled = b.scale == GroupScale::Free;
                loose.extend(b.held);
                loose_patterns.extend(b.patterns.into_iter().map(|gp| (gp, rescaled)));
                continue;
            }
            let before = (b.curves.len(), b.points.len());
            b.curves.retain(|c| curves.contains_key(c.as_str()));
            // The points the members that are left still use.
            let used: HashSet<&str> = b
                .curves
                .iter()
                .filter_map(|c| curves.get(c.as_str()))
                .flat_map(|c| c.kind.point_ids())
                .filter_map(|p| self.points.get(p))
                .map(|p| p.id.as_str())
                .collect();
            b.loose.retain(|p| existing.contains(p.as_str()));
            let loose_now: HashSet<&str> = b.loose.iter().map(String::as_str).collect();
            b.points.retain(|(p, _)| used.contains(p.as_str()) || loose_now.contains(p.as_str()));
            let members: HashSet<&str> = b.curves.iter().map(String::as_str).collect();
            b.radii.retain(|(c, _)| members.contains(c.as_str()));
            let open_group = b.is_open();
            b.texts.retain(|t| {
                self.link(&t.link).is_some_and(|l| l.kind == LinkKind::Text)
                    && (open_group || b.curves.iter().any(|cid| curves.get(cid.as_str()).and_then(|c| c.link.as_deref()) == Some(t.link.as_str())))
            });
            b.patterns.retain(|gp| {
                self.patterns.iter().find(|p| p.id == gp.pattern).is_some_and(|p| {
                    open_group
                        || p.entities
                            .iter()
                            .filter(|e| curves.contains_key(e.as_str()))
                            .chain(p.instances.iter().flat_map(|i| &i.curves))
                            .all(|cid| members.contains(cid.as_str()))
                })
            });
            b.held.retain(|h| constraints.contains(h.as_str()));
            if let Some(open) = &mut b.open {
                open.driving.retain(|h| constraints.contains(h.as_str()));
                open.outside.retain(|c| curves.contains_key(c.as_str()));
                open.points.retain(|p| existing.contains(p.as_str()));
                open.own.retain(|p| existing.contains(p.as_str()));
            }
            let shrank = (b.curves.len(), b.points.len()) != before;
            // An open group stays while its contents are edited, even with no member left.
            if b.curves.is_empty() && !b.is_open() {
                empty.push(b.axis);
            } else {
                kept.push(b);
                shrunk.push(shrank);
            }
        }
        self.groups = kept;
        // A closed group that lost members holds only what is still wholly inside it.
        let kinds: HashMap<&str, &ConstraintKind> = self.constraints.iter().map(|c| (c.id.as_str(), &c.kind)).collect();
        let mut leaving: Vec<(usize, Vec<String>)> = Vec::new();
        for (i, b) in self.groups.iter().enumerate() {
            if !shrunk.get(i).copied().unwrap_or(false) || b.is_open() || b.held.is_empty() {
                continue;
            }
            let reach = self.group_reach(b);
            let out: Vec<String> = b.held.iter().filter(|h| kinds.get(h.as_str()).is_some_and(|k| !reach.holds(k))).cloned().collect();
            if !out.is_empty() {
                leaving.push((i, out));
            }
        }
        for (i, out) in leaving {
            if let Some(b) = self.groups.get_mut(i) {
                b.held.retain(|h| !out.contains(h));
            }
            loose.extend(out);
        }
        // A group whose axis went is ungrouped: what it held drives again where it holds.
        self.release(&loose);
        for (gp, rescaled) in loose_patterns {
            self.release_patterns(std::slice::from_ref(&gp), rescaled);
        }
        empty
    }

    /// [`Sketch::prune_groups`], removing the axes of the groups it dropped for having no member.
    pub fn prune_groups_and_axes(&mut self) {
        let before = self.groups.len();
        let axes = self.prune_groups();
        self.remove_group_axes(axes);
        if self.groups.len() != before {
            self.prune_patterns();
        }
    }

    /// Remove the axis lines `axes` that [`Sketch::prune_groups`] left without a group.
    pub(crate) fn remove_group_axes(&mut self, axes: Vec<String>) {
        let which: Vec<usize> = axes.iter().filter_map(|a| self.curve_index(a)).collect();
        if !which.is_empty() {
            self.remove_curves(&which);
        }
    }

    /// A design's groups check out: within the size limits, unique ids, positive finite lengths
    /// and finite places.
    pub fn validate_groups(&self) -> Result<()> {
        if self.groups.len() > crate::CEILING_CURVES {
            return Err(SketchError::TooLarge);
        }
        let mut ids = HashSet::new();
        let mut claimed_texts = HashSet::new();
        let mut claimed_patterns = HashSet::new();
        for b in &self.groups {
            if !ids.insert(b.id.as_str()) {
                return Err(SketchError::Duplicate(b.id.clone()));
            }
            check_group(b)?;
            for gt in &b.texts {
                if !claimed_texts.insert(gt.link.as_str()) {
                    return Err(SketchError::Invalid(format!("text link `{}` is claimed by more than one group entry (`{}`)", gt.link, b.id)));
                }
                if !self.link(&gt.link).is_some_and(|l| l.kind == LinkKind::Text) {
                    return Err(SketchError::Invalid(format!("group `{}` names unknown text link `{}`", b.id, gt.link)));
                }
            }
            for gp in &b.patterns {
                if !claimed_patterns.insert(gp.pattern.as_str()) {
                    return Err(SketchError::Invalid(format!("pattern `{}` is claimed by more than one group entry (`{}`)", gp.pattern, b.id)));
                }
                let Some(pat) = self.patterns.iter().find(|p| p.id == gp.pattern) else {
                    return Err(SketchError::Invalid(format!("group `{}` names unknown sketch pattern `{}`", b.id, gp.pattern)));
                };
                if pat.patterns_groups() {
                    return Err(SketchError::Invalid(format!("group `{}` cannot carry group pattern `{}`", b.id, gp.pattern)));
                }
            }
        }
        // Only a complete set of member curves can grant a closed group control of a sketch
        // pattern. Outer patterns that copy a group are excluded from this check.
        if !self.groups.is_empty() && !self.patterns.is_empty() {
            let curve_ids: HashSet<&str> = self.curves.iter().map(|c| c.id.as_str()).collect();
            let mut pat_curves_by_id: HashMap<&str, Vec<&str>> = HashMap::new();
            let mut curve_to_pats: HashMap<&str, Vec<&str>> = HashMap::new();
            for pat in self.patterns.iter().filter(|p| !p.patterns_groups()) {
                let pat_curves: Vec<&str> = pat
                    .entities
                    .iter()
                    .filter(|e| curve_ids.contains(e.as_str()))
                    .chain(pat.instances.iter().flat_map(|i| &i.curves))
                    .map(String::as_str)
                    .collect();
                for &cid in &pat_curves {
                    curve_to_pats.entry(cid).or_default().push(pat.id.as_str());
                }
                pat_curves_by_id.insert(pat.id.as_str(), pat_curves);
            }
            for b in self.groups.iter().filter(|b| !b.is_open()) {
                let member_curves: HashSet<&str> = b.curves.iter().map(String::as_str).collect();
                let owned_pats: HashSet<&str> = b.patterns.iter().map(|gp| gp.pattern.as_str()).collect();
                for cid in &b.curves {
                    if let Some(pids) = curve_to_pats.get(cid.as_str()) {
                        for &pid in pids {
                            if !owned_pats.contains(pid) {
                                return Err(SketchError::Invalid(format!("group `{}` has a curve of pattern `{}` without carrying it", b.id, pid)));
                            }
                        }
                    }
                }
                for gp in &b.patterns {
                    let Some(pat_curves) = pat_curves_by_id.get(gp.pattern.as_str()) else {
                        return Err(SketchError::Invalid(format!("group `{}` does not contain all curves of pattern `{}`", b.id, gp.pattern)));
                    };
                    if pat_curves.is_empty() || !pat_curves.iter().all(|c| member_curves.contains(c)) {
                        return Err(SketchError::Invalid(format!("group `{}` does not contain all curves of pattern `{}`", b.id, gp.pattern)));
                    }
                }
            }
        }
        // Only a complete set of member outlines can grant a closed group control of a
        // text source and unlock its linked points. Open groups are recaptured on close.
        if !self.groups.is_empty() {
            let texts: HashSet<&str> = self.links.iter().filter(|l| l.kind == LinkKind::Text).map(|l| l.id.as_str()).collect();
            let mut outlines: HashMap<&str, Vec<&str>> = HashMap::new();
            let mut sources = HashMap::new();
            for curve in &self.curves {
                if let Some(link) = curve.link.as_deref().filter(|id| texts.contains(id)) {
                    outlines.entry(link).or_default().push(&curve.id);
                    sources.insert(curve.id.as_str(), link);
                }
            }
            let mut linked_points: HashMap<&str, Vec<&str>> = HashMap::new();
            for p in &self.points {
                if let Some(link) = p.link.as_deref().filter(|id| texts.contains(id)) {
                    linked_points.entry(link).or_default().push(&p.id);
                }
            }
            for b in self.groups.iter().filter(|b| !b.is_open()) {
                let links: HashSet<&str> = b.texts.iter().map(|t| t.link.as_str()).collect();
                if b.curves.iter().filter_map(|id| sources.get(id.as_str())).any(|id| !links.contains(id)) {
                    return Err(SketchError::Invalid(format!("group `{}` has an outline without its text", b.id)));
                }
                if links.is_empty() {
                    continue;
                }
                let curves: HashSet<&str> = b.curves.iter().map(String::as_str).collect();
                let points: HashSet<&str> = b.points.iter().map(|(id, _)| id.as_str()).collect();
                for link in links {
                    if let Some(LinkSource::Text { style, .. }) = self.link(link).map(|l| &l.source)
                        && let Some(path) = style.path.as_deref()
                        && (!curves.contains(path) || self.curve_index(path).is_none())
                    {
                        return Err(SketchError::Invalid(format!("group `{}` does not contain path `{path}` of text `{link}`", b.id)));
                    }
                    if !outlines.get(link).is_some_and(|ids| ids.iter().all(|id| curves.contains(id)))
                        || !linked_points.get(link).is_some_and(|ids| ids.iter().all(|id| points.contains(id)))
                    {
                        return Err(SketchError::Invalid(format!("group `{}` does not contain all outlines of text `{link}`", b.id)));
                    }
                }
            }
        }
        // A closed group holds only constraints wholly inside it.
        let kinds: HashMap<&str, &ConstraintKind> = self.constraints.iter().map(|c| (c.id.as_str(), &c.kind)).collect();
        for b in self.groups.iter().filter(|b| !b.is_open() && !b.held.is_empty()) {
            let reach = self.group_reach(b);
            if let Some(h) = b.held.iter().find(|h| kinds.get(h.as_str()).is_some_and(|k| !reach.holds(k))) {
                return Err(SketchError::Invalid(format!("group {} holds `{h}`, which is not wholly inside it", b.label())));
            }
        }
        Ok(())
    }
}
