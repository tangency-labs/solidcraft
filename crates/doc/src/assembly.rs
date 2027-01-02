//! Components and occurrences: the design as a tree.
//!
//! The root component (id 0) is the design. Every other component lives in a parent component
//! through one or more occurrences, each with a rigid transform (instances share the component's
//! contents; a "Paste New" copy is a separate component). A component's sketches, construction
//! geometry and features are authored in its own frame (its origin); the model is evaluated in
//! those frames and placed in the world through the occurrence transforms when bodies are
//! gathered for display, measuring and export (`world_bodies`). Commands take world coordinates
//! and the engine maps a new feature's geometry into the active component's frame.

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use crate::expr::without_formula_marker;
use crate::{DocError, Document, FeatureKind, PlaneRef, Result};

/// Column-major 4×4 affine transform (`m[col][row]`).
pub type Mat = [[f64; 4]; 4];

pub const IDENTITY: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A [`Mat`] kept behind one shared pointer, the exact identity behind none: what a model body
/// keeps of its frame (#27041). Every step of a timeline keeps its own copy of every body, so a
/// 128-byte matrix inline in each was copied into every body of every step, and most bodies are
/// in their definition's frame. It reads as the matrix it holds (`*m`, `&m` as `&Mat`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SharedMat(Option<std::sync::Arc<Mat>>);

impl SharedMat {
    /// The identity, which holds no matrix.
    pub const IDENTITY: Self = Self(None);

    /// `m`, holding nothing when it is exactly the identity.
    #[must_use]
    pub fn new(m: Mat) -> Self {
        if m == IDENTITY { Self(None) } else { Self(Some(std::sync::Arc::new(m))) }
    }
}

impl From<Mat> for SharedMat {
    fn from(m: Mat) -> Self {
        Self::new(m)
    }
}

impl std::ops::Deref for SharedMat {
    type Target = Mat;
    fn deref(&self) -> &Mat {
        self.0.as_deref().unwrap_or(&IDENTITY)
    }
}

pub fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    let mut r = [[0.0; 4]; 4];
    for (c, col) in r.iter_mut().enumerate() {
        for (row, cell) in col.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][row] * b[c][k]).sum();
        }
    }
    r
}

/// How much `m` scales a volume: the size of the determinant of its linear part (1 for a rigid
/// placement).
pub fn mat_volume_scale(m: &Mat) -> f64 {
    let c = |i: usize| m.get(i).map_or(Vec3::ZERO, |col| Vec3::new(col[0], col[1], col[2]));
    c(0).dot(c(1).cross(c(2))).abs()
}

/// Why an assembly too large to walk whole is refused.
pub(crate) fn too_many_placements() -> crate::DocError {
    crate::DocError::Invalid(format!("the assembly is deeper than {MAX_PLACEMENT_DEPTH} levels or has more than {MAX_PLACEMENTS} placements"))
}

pub fn apply_point(m: &Mat, p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
        m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
        m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
    )
}

pub fn apply_vector(m: &Mat, v: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z,
        m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z,
        m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z,
    )
}

/// `p` carried by `m`: `None` when `m` flattens it.
pub fn map_plane(m: &Mat, p: &Plane) -> Option<Plane> {
    Plane::new(apply_point(m, p.origin), apply_vector(m, p.x), apply_vector(m, p.y))
}

pub fn is_identity(m: &Mat) -> bool {
    m.iter().flatten().zip(IDENTITY.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-12)
}

pub(crate) use solidcraft_kernel::affine::linear_determinant;

/// Inverse of an affine transform.
pub fn mat_inverse(m: &Mat) -> Option<Mat> {
    let a = |r: usize, c: usize| m[c][r];
    let det = linear_determinant(m);
    if det.abs() < 1e-14 || !det.is_finite() {
        return None;
    }
    let inv = |r: usize, c: usize| -> f64 {
        // Cofactor of (c, r) / det.
        let (r0, r1) = match c {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let (c0, c1) = match r {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let minor = a(r0, c0) * a(r1, c1) - a(r0, c1) * a(r1, c0);
        let sign = if (r + c).is_multiple_of(2) { 1.0 } else { -1.0 };
        sign * minor / det
    };
    let mut out = IDENTITY;
    for (c, col) in out.iter_mut().enumerate().take(3) {
        for (r, cell) in col.iter_mut().enumerate().take(3) {
            *cell = inv(r, c);
        }
    }
    let t = Vec3::new(m[3][0], m[3][1], m[3][2]);
    let it = apply_vector(&out, t);
    out[3] = [-it.x, -it.y, -it.z, 1.0];
    Some(out)
}

/// How far the three axes of `m` are from orthonormal: the largest of each axis length's distance
/// from 1 and each pair's cosine. Infinite when anything is not finite or an axis has no length.
/// The one measure behind [`is_placement`] and [`is_turn`].
pub fn rotation_deviation(m: &Mat) -> f64 {
    // The rows' first three entries are the axes; plain sums over the entries, checking numbers.
    let times = |i: usize, j: usize| m[i][0] * m[j][0] + m[i][1] * m[j][1] + m[i][2] * m[j][2];
    if !m.iter().flatten().all(|v| v.is_finite()) {
        return f64::INFINITY;
    }
    let lengths = [times(0, 0).sqrt(), times(1, 1).sqrt(), times(2, 2).sqrt()];
    if lengths.iter().any(|l| !l.is_finite() || *l <= 0.0) {
        return f64::INFINITY;
    }
    let mut worst = lengths.iter().map(|l| (l - 1.0).abs()).fold(0.0, f64::max);
    for (i, j) in [(0, 1), (0, 2), (1, 2)] {
        worst = worst.max((times(i, j) / (lengths[i] * lengths[j])).abs());
    }
    worst
}

/// The most [`rotation_deviation`] a rotation may have and still be taken: float noise a saved
/// design or a composed frame carries. Placements and box turns share it.
pub const ROTATION_TOLERANCE: f64 = 1e-5;

/// Below this deviation a rotation is exact for every purpose and is left as it is.
const ROTATION_EXACT: f64 = 1e-13;

/// Whether `m` is a placement an occurrence may have: finite, a rotation (orthonormal axes within
/// [`ROTATION_TOLERANCE`], not mirrored) and a translation within 1e9 mm, its last column
/// `0, 0, 0, 1`. Every placement is checked against this where it enters the document (a design
/// file, a command, an import).
pub fn is_placement(m: &Mat) -> bool {
    let axis = |i: usize| Vec3::new(m[i][0], m[i][1], m[i][2]);
    m.iter().flatten().all(|v| v.is_finite())
        && m[3][..3].iter().all(|v| v.abs() <= 1e9)
        && rotation_deviation(m) < ROTATION_TOLERANCE
        && axis(0).cross(axis(1)).dot(axis(2)) > 0.0
        && [m[0][3], m[1][3], m[2][3]].iter().all(|v| v.abs() < 1e-9)
        && (m[3][3] - 1.0).abs() < 1e-9
}

/// Whether `m`, a product of at most `placements` placements that each passed [`is_placement`]
/// (a world placement down a design's nesting, say), is one: as [`is_placement`], with the
/// rotation's deviation allowed to reach `placements` times [`ROTATION_TOLERANCE`], what that
/// many rotations rounded within the tolerance carry together (and a hundredth more for the
/// products of their errors). Store such a product only as [`exact_placement`] gives it.
pub fn is_composed_placement(m: &Mat, placements: usize) -> bool {
    rotation_deviation(m) < ROTATION_TOLERANCE * placements.max(1) as f64 * 1.01 && exact_placement(m).is_some()
}

/// `m` with its rotation replaced by the nearest exact one (the rest kept), when that is a
/// placement ([`is_placement`]); `None` when `m` is singular, mirrored or out of range.
pub fn exact_placement(m: &Mat) -> Option<Mat> {
    let rotation = nearest_rotation(m)?;
    let mut out = *m;
    for (row, exact) in out.iter_mut().zip(rotation).take(3) {
        row[..3].copy_from_slice(&exact[..3]);
    }
    is_placement(&out).then_some(out)
}

/// Whether `m` can be a box's `turn`: a placement with no translation, so a proper rotation
/// (orthonormal axes, determinant +1, finite) within [`ROTATION_TOLERANCE`].
pub fn is_turn(m: &Mat) -> bool {
    is_placement(m) && m[3][..3].iter().all(|v| v.abs() < 1e-9)
}

/// The rotation nearest to the linear part of `m` (its polar factor, by the Newton iteration
/// `R <- (R + R^-T) / 2`), with no translation. A matrix within [`ROTATION_EXACT`] of one is
/// returned as it is. `None` when `m` is singular or not finite. The result is orthogonal; its
/// determinant has `m`'s sign, so a mirror stays one.
pub fn nearest_rotation(m: &Mat) -> Option<Mat> {
    if rotation_deviation(m) < ROTATION_EXACT && m[3][..3].iter().all(|v| v.abs() < 1e-9) {
        let mut out = *m;
        out[3] = [0.0, 0.0, 0.0, 1.0];
        return Some(out);
    }
    let mut r = [[0.0; 3]; 3];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = m[i][j];
        }
    }
    for _ in 0..100 {
        let inverse = inverse3(&r)?;
        let mut change = 0.0_f64;
        let mut next = r;
        for (i, row) in next.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                // Element (i, j) of the inverse transpose is `inverse[j][i]`.
                *v = 0.5 * (r[i][j] + inverse[j][i]);
                change = change.max((*v - r[i][j]).abs());
            }
        }
        r = next;
        if !r.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        if change < 1e-15 {
            break;
        }
    }
    let mut out = IDENTITY;
    for (i, row) in r.iter().enumerate() {
        out[i] = [row[0], row[1], row[2], 0.0];
    }
    Some(out)
}

/// The inverse of a 3 x 3 matrix; `None` when it is singular or not finite.
fn inverse3(a: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let cofactor = |r: usize, c: usize| {
        let (r0, r1) = ((r + 1) % 3, (r + 2) % 3);
        let (c0, c1) = ((c + 1) % 3, (c + 2) % 3);
        a[r0][c0] * a[r1][c1] - a[r0][c1] * a[r1][c0]
    };
    let det = a[0][0] * cofactor(0, 0) + a[0][1] * cofactor(0, 1) + a[0][2] * cofactor(0, 2);
    if !det.is_finite() || det == 0.0 {
        return None;
    }
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = cofactor(j, i) / det;
        }
    }
    Some(out)
}

const TURN_MESSAGE: &str =
    "a feature's `turn` must be a rotation: a 4 x 4 matrix of numbers with orthonormal axes, determinant +1, no scale, mirror, shear or translation";

/// Takes the `turn` of a box, a wedge or a scale where a feature enters the document: a rotation
/// within the tolerance is replaced by the nearest exact one; anything else (a scale, a mirror, a
/// shear, NaN, a translation) is refused in words that name `turn`.
pub fn normalise_box_turn(kind: &mut FeatureKind) -> Result<()> {
    // A uniform scale has no directions to keep.
    if let FeatureKind::Scale { factors: None, turn, .. } = kind {
        *turn = None;
    }
    let (FeatureKind::Box { turn: Some(t), .. } | FeatureKind::Wedge { turn: Some(t), .. } | FeatureKind::Scale { turn: Some(t), .. }) = kind else {
        return Ok(());
    };
    if !is_turn(t) {
        return Err(DocError::Invalid(TURN_MESSAGE.into()));
    }
    *t = nearest_rotation(t).filter(is_turn).ok_or_else(|| DocError::Invalid(TURN_MESSAGE.into()))?;
    Ok(())
}

/// Refuses a box whose `turn` is not a rotation, without changing it (see [`normalise_box_turn`]).
pub fn check_box_turn(kind: &FeatureKind) -> Result<()> {
    normalise_box_turn(&mut kind.clone())
}

/// The `turn` of a scale by `factors`, turned by `turn`, after its bodies move by `m`: its three
/// directions turned with them. Unchanged when the bodies don't turn. Otherwise `None` when they
/// are the component's own axes, and for the same factor on every axis, which has no directions.
/// A direction scales the same both ways along it, so a half turn about an axis needs no `turn`,
/// and a reflection is stored as the rotation with one direction reversed.
fn moved_scale_turn(factors: Option<&[crate::Expr; 3]>, turn: Option<Mat>, m: &Mat) -> Option<Mat> {
    let [x, y, z] = factors?;
    // Nothing turns, so what is saved stays.
    if m[..3] == IDENTITY[..3] {
        return turn;
    }
    if x.trim() == y.trim() && y.trim() == z.trim() {
        return None;
    }
    let mut rotation = *m;
    rotation[3] = IDENTITY[3];
    let product = mat_mul(&rotation, &turn.unwrap_or(IDENTITY));
    let mut turned = nearest_rotation(&product).unwrap_or(product);
    if linear_determinant(&turned) < 0.0 {
        for v in turned[0].iter_mut() {
            *v = -*v;
        }
    }
    let along_the_axes = turned.iter().enumerate().take(3).all(|(i, row)| row.iter().enumerate().all(|(j, v)| i == j || v.abs() < 1e-12));
    (!along_the_axes).then_some(turned)
}

/// Capture a sketch's foreign construction plane in its author's frame. A new choice replaces
/// any previous capture; root sketches and references inside their own component stay live.
pub fn capture_sketch_plane_placement(doc: &Document, plane: &mut PlaneRef, author: u64, frame: &Mat) -> Result<()> {
    let mut current = plane;
    for _ in 0..=64 {
        match current {
            PlaneRef::Construction { feature, placement } => {
                let source = doc.feature(feature.0).ok_or_else(|| DocError::Unknown(format!("construction plane {feature}")))?;
                if !matches!(source.kind, FeatureKind::ConstructionPlane { .. }) {
                    return Err(DocError::Invalid(format!("feature {feature} is not a construction plane")));
                }
                if author == 0 || source.component == author {
                    *placement = None;
                    return Ok(());
                }
                let source_frame = doc.component_transform(source.component);
                // Each frame is the product of the placements down to its component, and carries
                // their rounding; the captured placement is stored exact.
                let placements = |component: u64| doc.component_ancestors(component).len().saturating_sub(1);
                let (by_author, by_source) = (placements(author), placements(source.component));
                if !is_composed_placement(frame, by_author) || !is_composed_placement(&source_frame, by_source) {
                    return Err(DocError::Invalid("invalid construction plane capture frame".into()));
                }
                let inverse = mat_inverse(frame).ok_or_else(|| DocError::Invalid("sketch author placement cannot be inverted".into()))?;
                let captured = mat_mul(&inverse, &source_frame);
                let captured = exact_placement(&captured)
                    .filter(|_| is_composed_placement(&captured, by_author + by_source))
                    .ok_or_else(|| DocError::Invalid("invalid captured construction plane placement".into()))?;
                *placement = Some(captured);
                return Ok(());
            }
            PlaneRef::Offset { base, .. }
            | PlaneRef::Flipped { base, .. }
            | PlaneRef::AtAngle { base, .. }
            | PlaneRef::Attached { base, .. }
            | PlaneRef::ThroughPoint { base, .. } => current = base,
            _ => return Ok(()),
        }
    }
    Err(DocError::Invalid("construction plane nesting exceeds 64".into()))
}

/// Re-express a captured construction plane when its author or source definition changes
/// coordinate frames. Occurrence motion leaves the captured relationship alone.
pub fn reframe_plane_placements(plane: &mut PlaneRef, author: &Mat, source: impl Fn(u64) -> Mat) -> Result<()> {
    let mut current = plane;
    for _ in 0..=64 {
        match current {
            PlaneRef::Construction { feature, placement } => {
                if let Some(saved) = placement {
                    let from = source(feature.0);
                    if !is_placement(author) || !is_placement(&from) || !is_placement(saved) {
                        return Err(DocError::Invalid("invalid construction plane frame change".into()));
                    }
                    let inverse = mat_inverse(&from).ok_or_else(|| DocError::Invalid("construction plane source frame cannot be inverted".into()))?;
                    let next = mat_mul(&mat_mul(author, saved), &inverse);
                    if !is_placement(&next) {
                        return Err(DocError::Invalid("invalid reframed construction plane placement".into()));
                    }
                    *saved = next;
                }
                return Ok(());
            }
            PlaneRef::Offset { base, .. }
            | PlaneRef::Flipped { base, .. }
            | PlaneRef::AtAngle { base, .. }
            | PlaneRef::Attached { base, .. }
            | PlaneRef::ThroughPoint { base, .. } => current = base,
            _ => return Ok(()),
        }
    }
    Err(DocError::Invalid("construction plane nesting exceeds 64".into()))
}

/// A rigid transform: rotation by `angle` about `axis` through `origin`, then a translation.
pub fn rigid(translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Mat {
    let k = axis.normalized().unwrap_or(Vec3::Z);
    let (s, c) = angle.det_sin_cos();
    let t = 1.0 - c;
    let r = [
        [t * k.x * k.x + c, t * k.x * k.y + s * k.z, t * k.x * k.z - s * k.y],
        [t * k.x * k.y - s * k.z, t * k.y * k.y + c, t * k.y * k.z + s * k.x],
        [t * k.x * k.z + s * k.y, t * k.y * k.z - s * k.x, t * k.z * k.z + c],
    ];
    let mut m = IDENTITY;
    for (mc, rc) in m.iter_mut().zip(r) {
        mc[..3].copy_from_slice(&rc);
    }
    let ro = apply_vector(&m, origin);
    let tr = origin - ro + translate;
    m[3] = [tr.x, tr.y, tr.z, 1.0];
    m
}

/// Which coordinate frame an occurrence move reads its translation and rotation in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveSpace {
    #[default]
    Local,
    World,
}

impl MoveSpace {
    pub fn is_local(&self) -> bool {
        *self == MoveSpace::Local
    }
}

/// A placement of a component inside a parent component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Occurrence {
    pub id: u64,
    pub component: u64,
    /// The component it sits in (0 = the root).
    #[serde(default)]
    pub parent: u64,
    pub name: String,
    #[serde(default = "identity")]
    pub transform: Mat,
    /// Baseline transform before timeline `CapturePosition` features are applied.
    /// `None` in legacy designs and before any `CapturePosition` applies to this occurrence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_transform: Option<Mat>,
    /// Grounded occurrences don't move.
    #[serde(default)]
    pub grounded: bool,
    /// How this occurrence counts in the bill of materials, in place of its component's type
    /// (`None`: as its component).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom_type: Option<BomType>,
    /// Moves whose translation was typed as expressions over the design's parameters, which the
    /// occurrence follows when they change (oldest first; none in older designs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expressed_moves: Vec<ExpressedMove>,
}

impl Occurrence {
    /// Keep `base_transform` consistent when a direct `capture: true` command or joint solve
    /// moves this occurrence from `old_resolved` to `new_resolved`.
    pub fn adjust_base_for_direct_move(&mut self, old_resolved: &Mat, new_resolved: &Mat) {
        if let Some(base) = self.base_transform {
            self.base_transform =
                mat_inverse(old_resolved).map(|inv| mat_mul(&base, &mat_mul(&inv, new_resolved))).filter(is_placement).or(Some(*new_resolved));
        }
    }
}

fn identity() -> Mat {
    IDENTITY
}

/// How a component counts in the bill of materials of an assembly it is placed in. It is a part
/// property (the `bom_type` key of the component's [`Metadata`](crate::Metadata)); a component
/// without one is [`BomType::Normal`]. One occurrence can count as another type
/// ([`Occurrence::bom_type`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BomType {
    /// A row of its own; every occurrence adds to its quantity.
    #[default]
    Normal,
    /// No row of its own: what it holds counts as if placed directly in its parent.
    Phantom,
    /// Shown, but counted nowhere, and nothing inside it is counted either.
    Reference,
    /// Bought: one row, with nothing inside it counted or listed.
    Purchased,
    /// Made as one item that doesn't come apart (a welded frame): one row in the assembly it is
    /// placed in. What it holds is listed in its own bill of materials, and its purchased parts
    /// also in the parts-only list of the assembly it is placed in.
    Inseparable,
}

impl BomType {
    /// Every type, in the order commands and documentation list them.
    pub const ALL: [BomType; 5] = [BomType::Normal, BomType::Phantom, BomType::Reference, BomType::Purchased, BomType::Inseparable];

    /// The word the design file and commands use.
    pub fn as_str(self) -> &'static str {
        match self {
            BomType::Normal => "normal",
            BomType::Phantom => "phantom",
            BomType::Reference => "reference",
            BomType::Purchased => "purchased",
            BomType::Inseparable => "inseparable",
        }
    }

    /// The type a word names, if it names one.
    pub fn parse(word: &str) -> Option<BomType> {
        BomType::ALL.into_iter().find(|t| t.as_str() == word)
    }
}

/// How far an occurrence's expressed moves take it after a parameter change
/// ([`Document::expressed_move_shifts`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ExpressedShift {
    pub occurrence: u64,
    /// In the occurrence's parent frame (mm).
    pub shift: Vec3,
    /// What each of its expressed moves works out to now, in order.
    pub at: Vec<ExpressedAt>,
}

/// What an [`ExpressedMove`]'s expressions work out to: the translation and the turn's origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExpressedAt {
    pub translate: [f64; 3],
    pub origin: [f64; 3],
}

/// How many expressed moves one occurrence keeps.
pub const MAX_EXPRESSED_MOVES: usize = 64;

/// A move of an occurrence whose translation was typed as expressions (`occurrence.move` with
/// `translate: ["0 mm", "dy", 0]`, #8192). The occurrence keeps it and, whenever the design
/// changes, moves on by the difference between what the expressions work out to now and what they
/// worked out to when last applied: a parameter change moves it as the move would have, and
/// every other move of it (a drag, another move) stays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExpressedMove {
    /// Per axis, the length expression typed (`None` for a number, which never changes).
    pub translate: [Option<String>; 3],
    /// What the translation worked out to when it was last applied (mm, along `frame`'s axes).
    pub at: [f64; 3],
    /// Takes the translation into the occurrence's parent frame: the identity when it was typed
    /// in that frame (`space: local`), the parent's world rotation undone when it was typed in
    /// world axes (`space: world`).
    #[serde(default = "identity", skip_serializing_if = "is_identity")]
    pub frame: Mat,
    /// Typed in world axes (`space: world`): `frame` is worked out again when the occurrence
    /// moves to another parent. Older designs read as local.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub world: bool,
    /// Per axis, the expression typed for the point the move turns about (`origin`), `None` for a
    /// number. A move without a turn has no use for it and keeps none.
    #[serde(default, skip_serializing_if = "origin_is_numbers")]
    pub origin: [Option<String>; 3],
    /// What `origin` worked out to when it was last applied (mm, along `frame`'s axes).
    #[serde(default, skip_serializing_if = "is_zero3")]
    pub origin_at: [f64; 3],
    /// The move's turn (a rotation matrix, along the axes it was typed in), which makes the point
    /// it turns about move the occurrence by the part of it the turn leaves behind.
    #[serde(default = "identity", skip_serializing_if = "is_identity")]
    pub rotation: Mat,
    /// Made with `move_grounded`: it moves the occurrence on a parameter change even while the
    /// occurrence is grounded. Without it a grounded occurrence stays put.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grounded_ok: bool,
}

fn origin_is_numbers(o: &[Option<String>; 3]) -> bool {
    o.iter().all(Option::is_none)
}

fn is_zero3(v: &[f64; 3]) -> bool {
    *v == [0.0; 3]
}

impl ExpressedMove {
    /// What the expressions give now, or why they can't: an unknown name, a wrong unit, or a
    /// length too large.
    pub fn eval(&self, params: &crate::joints::Params) -> Result<ExpressedAt> {
        let one = |what: &str, exprs: &[Option<String>; 3], from: [f64; 3]| -> Result<[f64; 3]> {
            let mut out = from;
            for (slot, e) in out.iter_mut().zip(exprs) {
                let Some(e) = e else { continue };
                let v = params.eval(e, crate::expr::Kind::Length).map_err(|err| DocError::Invalid(format!("{what} `{e}`: {err}")))?;
                if !v.is_finite() || v.abs() > 1e9 {
                    return Err(DocError::Invalid(format!("{what} `{e}` gives {v}")));
                }
                *slot = v;
            }
            Ok(out)
        };
        Ok(ExpressedAt { translate: one("translate", &self.translate, self.at)?, origin: one("origin", &self.origin, self.origin_at)? })
    }

    /// What the move was last applied with.
    pub fn applied(&self) -> ExpressedAt {
        ExpressedAt { translate: self.at, origin: self.origin_at }
    }

    /// How far the move takes the occurrence in its parent's frame when its expressions work out
    /// to `now` instead of what they did: the translation's change, plus the change of the point
    /// the turn is about taken round (`origin - R origin`).
    pub fn shift(&self, now: &ExpressedAt) -> Vec3 {
        let d = |a: [f64; 3], b: [f64; 3]| Vec3::new(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
        let o = d(now.origin, self.origin_at);
        // The primitive refuses only a number that is not finite: `now.origin` is bounded by `eval`
        // and `rotation` is a rigid matrix the commands checked, so for a stored move it does not
        // fail. Were it to, no extra move (the turn's own part is gone) is the safe reading.
        let kept = solidcraft_kernel::affine::pivot_displacement(&self.rotation, [o.x, o.y, o.z]).map_or(Vec3::ZERO, |k| Vec3::new(k[0], k[1], k[2]));
        apply_vector(&self.frame, d(now.translate, self.at) + kept)
    }

    /// The expressions it keeps, with what each is for (`translate y`, `origin x`).
    pub fn exprs(&self) -> Vec<(String, &str)> {
        let mut out = Vec::new();
        for (what, list) in [("translate", &self.translate), ("origin", &self.origin)] {
            for (axis, e) in ["x", "y", "z"].into_iter().zip(list) {
                if let Some(e) = e.as_deref() {
                    out.push((format!("{what} {axis}"), e));
                }
            }
        }
        out
    }

    /// Every expression it keeps, to change.
    pub fn exprs_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.translate.iter_mut().chain(self.origin.iter_mut()).flatten()
    }
}

/// How deep and how many placements [`Document::placements`] walks.
pub const MAX_PLACEMENT_DEPTH: usize = 64;
pub const MAX_PLACEMENTS: usize = 100_000;

impl PlaneRef {
    /// Keep an origin plane's current geometry explicitly, so a frame change can map it.
    pub fn make_origin_explicit(&mut self) {
        let mut base = self;
        while let PlaneRef::Offset { base: inner, .. }
        | PlaneRef::Attached { base: inner, .. }
        | PlaneRef::ThroughPoint { base: inner, .. }
        | PlaneRef::AtAngle { base: inner, .. }
        | PlaneRef::Flipped { base: inner, .. } = base
        {
            base = inner;
        }
        if let PlaneRef::Origin { name } = base
            && let Some(plane) = Plane::named(name)
        {
            *base = PlaneRef::Custom { plane };
        }
    }

    /// Whether the plane is found again each time in its feature's component (#32918): a plane
    /// the design names (an origin plane, a construction plane, a datum), one found on model
    /// geometry, or one offset, turned about a fixed axis or flipped from such a plane. A plane
    /// given by its place (explicit, with its origin's expressions, or a face's plane kept as it
    /// was picked) is not: it stays where it was given ([`map_plane_ref`] moves it with a frame,
    /// and leaves the names to their component).
    pub fn found_in_component(&self) -> bool {
        match self {
            PlaneRef::Custom { .. } | PlaneRef::Placed { .. } | PlaneRef::Face { .. } => false,
            PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } | PlaneRef::AtAngle { base, line: None, pivot: None, .. } => {
                base.found_in_component()
            }
            _ => true,
        }
    }
}

/// `p` moved by `m` (as [`FeatureKind::transform_geometry`] moves a feature's planes).
pub fn map_plane_ref(m: &Mat, p: &mut PlaneRef) {
    match p {
        PlaneRef::Custom { plane } => *plane = map_plane(m, plane).unwrap_or(*plane),
        PlaneRef::Placed { origin, x_dir, y_dir } => {
            map_point_expr(m, origin);
            *x_dir = apply_vector(m, *x_dir);
            *y_dir = apply_vector(m, *y_dir);
        }
        PlaneRef::Face { plane, at, .. } => {
            *plane = map_plane(m, plane).unwrap_or(*plane);
            *at = apply_point(m, *at);
        }
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => map_plane_ref(m, base),
        PlaneRef::Attached { base, attachment } => {
            map_plane_ref(m, base);
            attachment.transform_geometry(m);
        }
        PlaneRef::ThroughPoint { base, point } => {
            map_plane_ref(m, base);
            map_geo_ref(m, point);
        }
        PlaneRef::AtAngle { base, axis_origin, axis_dir, line, pivot, .. } => {
            map_plane_ref(m, base);
            map_point_expr(m, axis_origin);
            *axis_dir = apply_vector(m, *axis_dir);
            if let Some(g) = line {
                map_geo_ref(m, g);
            }
            if let Some(g) = pivot {
                map_geo_ref(m, g);
            }
        }
        // Named origin planes, construction planes and placement datums are the component's own.
        // A sketch's plane is found where the sketch is.
        PlaneRef::Origin { .. } | PlaneRef::Datum { .. } | PlaneRef::Construction { .. } | PlaneRef::Sketch { .. } => {}
        PlaneRef::Tangent { face, at, reference, point, .. } => {
            *at = apply_point(m, *at);
            map_geo_ref(m, face);
            for r in [reference, point].into_iter().flatten() {
                map_geo_ref(m, r);
            }
        }
        PlaneRef::Midplane { .. }
        | PlaneRef::TwoEdges { .. }
        | PlaneRef::AxisPoint { .. }
        | PlaneRef::ThreePoints { .. }
        | PlaneRef::BestFit { .. }
        | PlaneRef::AlongPath { .. }
        | PlaneRef::Perpendicular { .. }
        | PlaneRef::SquareToLine { .. } => {
            for r in p.refs_mut() {
                map_geo_ref(m, r);
            }
        }
    }
}

impl crate::construct::PlaneAttachment {
    /// Reframe the picks independently of a support already expressed in the author's component.
    pub fn transform_geometry(&mut self, m: &Mat) {
        for g in self.refs_mut() {
            map_geo_ref(m, g);
        }
    }
}

fn map_geo_ref(m: &Mat, g: &mut crate::construct::GeoRef) {
    g.map_points(&mut |p: &mut Vec3| *p = apply_point(m, *p), &mut |pl: &mut PlaneRef| map_plane_ref(m, pl));
}

/// Map a point given as expressions by `m`: numbers stay numbers; a coordinate that is an
/// expression stays one (`m · (x, y, z) + t`, written out), so it still follows its parameters.
pub fn map_point_expr(m: &Mat, p: &mut crate::PointExpr) {
    map_exprs(m, p, " mm");
}

/// [`map_point_expr`] for coordinates read with `unit` after a bare number (" mm" for lengths, ""
/// for the unitless components of a direction).
///
/// A length's constant under 1e-12 mm is rounding left by the matrix and is dropped. A
/// direction has no scale of its own (it is normalized when evaluated), so its constant is
/// dropped only when it is that small next to the numbers it came from: an axis whose only
/// number is 1e-20 keeps it (#18822).
fn map_exprs(m: &Mat, p: &mut crate::PointExpr, unit: &str) {
    // A stored coordinate that is one number (`4`, `=4`, `2,5`, `2 1/2`) is millimetres however
    // it is written. Left inside a larger expression it would take the design's unit.
    let num = |e: &crate::Expr| {
        let written = || {
            let none = |n: &str| Err(crate::DocError::Expr(format!("unknown parameter `{n}`")));
            crate::expr::is_bare_number(e).then(|| crate::expr::eval_with(e, &none).ok()).flatten().map(|v| v.v)
        };
        e.trim().parse::<f64>().ok().or_else(written).filter(|v| v.is_finite())
    };
    if let [Some(x), Some(y), Some(z)] = [num(&p[0]), num(&p[1]), num(&p[2])] {
        *p = crate::point_expr(apply_point(m, Vec3::new(x, y, z)));
        return;
    }
    let direction = unit.is_empty();
    // Each coordinate a number, or the terms and the constant it is a sum of (`s + 10 mm`), read
    // as this writes them: carried back, a point collects the same terms again and comes back as
    // it was. Wrapping each expression again instead, every Edit Feature of a feature in a turned
    // component nested it one level deeper (#46714).
    enum Coordinate {
        Number(f64),
        Sum(crate::expr::Terms),
    }
    let read = p.clone().map(|e| match num(&e) {
        Some(v) => Coordinate::Number(v),
        None => Coordinate::Sum(crate::expr::terms(without_formula_marker(&e), !direction)),
    });
    let constant_of = |c: &Coordinate| match c {
        Coordinate::Number(v) => *v,
        Coordinate::Sum(sum) => sum.constant,
    };
    let scale = if direction { read.iter().map(constant_of).fold(0.0_f64, |a, v| a.max(v.abs())) } else { 1.0 };
    for (row, out) in p.iter_mut().enumerate() {
        let mut constant = m[3][row];
        // Each term's text, its factor, the sizes of the products summed into the factor, and
        // whether more than one coordinate gave it.
        let mut terms: Vec<(&str, f64, f64, bool)> = Vec::new();
        for (col, coordinate) in read.iter().enumerate() {
            let c = m[col][row];
            match coordinate {
                // A direction's numbers count at any size; a length's below the cutoff are noise.
                Coordinate::Number(v) if direction || c.abs() >= 1e-12 => constant += c * v,
                Coordinate::Number(_) => {}
                Coordinate::Sum(_) if c.abs() < 1e-12 => {}
                Coordinate::Sum(sum) => {
                    let c = if (c.abs() - 1.0).abs() < 1e-12 { c.signum() } else { c };
                    if sum.constant != 0.0 {
                        constant += c * sum.constant;
                    }
                    for (k, e) in &sum.terms {
                        let part = c * k;
                        match terms.iter_mut().find(|t| t.0 == e.as_str()) {
                            Some(t) => *t = (t.0, t.1 + part, t.2 + part.abs(), true),
                            None => terms.push((e.as_str(), part, part.abs(), false)),
                        }
                    }
                }
            }
        }
        // A term that more than one coordinate gave is what a turn and its inverse leave of it:
        // cos² + sin² of it, or the cos sin - sin cos of another coordinate's. Its factor is a sum
        // of products of the placement's entries and the factors written. The entries of a turn and
        // of its inverse are rounded, and so are each product and the sum, each by a few times
        // 2^-53 (1.1e-16) of its size: the factor is off from 1, -1 or 0 by about that much of
        // `size`, the sum of the products' sizes. This takes it to be so within 1e-12 of `size`,
        // thousands of times that, as it takes a direction's constant within 1e-12 of the numbers
        // it came from to be 0. A factor written small (`1e-20 * sin(t)`) is as large as its
        // products, and stays.
        let terms: Vec<(&str, f64)> = terms
            .into_iter()
            .filter_map(|(e, k, size, collected)| {
                if collected && k.abs() < 1e-12 * size {
                    None
                } else if collected && (k.abs() - 1.0).abs() < 1e-12 * size {
                    Some((e, k.signum()))
                } else {
                    Some((e, k))
                }
            })
            .collect();
        let kept = constant != 0.0 && constant.abs() >= 1e-12 * scale;
        // Rounding noise is 0 whether or not an expression is left beside it: written out, the
        // next carry back added more. A direction's number is written short (`1e-20`, not 20 zeros).
        let text = |v: f64| {
            let v = if kept { v } else { 0.0 };
            if direction { short_number(v) } else { format!("{v}") }
        };
        let mut e = written_sum(&terms, !kept);
        if terms.is_empty() {
            e = format!("{}{unit}", text(constant));
        } else if kept {
            e = format!("{e} {} {}{unit}", if constant < 0.0 { '-' } else { '+' }, text(constant.abs()));
        }
        // A length that is one bare number is in millimetres; in a sum it was in the design's unit.
        if !direction && !terms.is_empty() && crate::expr::is_bare_number(&e) {
            e = format!("({e})");
        }
        *out = e.into();
    }
}

/// `terms` (texts and their factors) written as a sum that [`crate::expr::terms`] reads back as
/// the same terms: `s`, `-s`, `2 * s`, `x - w / 2`, `0.5 * (a + b)`. `alone`: nothing is added after
/// them, so one term with the factor 1 is written as it is.
fn written_sum(terms: &[(&str, f64)], alone: bool) -> String {
    let signed = |e: &str| if crate::expr::takes_a_sign(e) { e.to_string() } else { format!("({e})") };
    let mut out = String::new();
    for (i, (e, k)) in terms.iter().enumerate() {
        let size = k.abs();
        let term = if size == 1.0 {
            if alone && terms.len() == 1 && *k == 1.0 { e.to_string() } else { signed(e) }
        } else {
            let operand = if crate::expr::is_operand(e) { e.to_string() } else { format!("({e})") };
            format!("{} * {operand}", short_number(size))
        };
        let minus = k.is_sign_negative();
        out = match (i, minus) {
            (0, false) => term,
            (0, true) => format!("-{term}"),
            (_, false) => format!("{out} + {term}"),
            (_, true) => format!("{out} - {term}"),
        };
    }
    out
}

/// `v` as an expression reads it back exactly: plainly when that is short, else with an
/// exponent (`1e-300`).
fn short_number(v: f64) -> String {
    let plain = format!("{v}");
    if plain.len() <= 24 { plain } else { format!("{v:e}") }
}

/// Map a displacement given as length expressions, retaining its parameter dependencies.
/// Unlike a point, a displacement is unaffected by the frame's translation.
pub fn map_vector_expr(m: &Mat, v: &mut crate::PointExpr) {
    let mut rotation = *m;
    rotation[3] = [0.0, 0.0, 0.0, 1.0];
    map_point_expr(&rotation, v);
}

/// Map a direction given as unitless expressions (a primitive's axis) by `m`'s rotation, keeping
/// its parameter dependencies; the frame's translation doesn't move it.
pub fn map_dir_expr(m: &Mat, d: &mut crate::DirExpr) {
    let mut rotation = *m;
    rotation[3] = [0.0, 0.0, 0.0, 1.0];
    map_exprs(&rotation, d, "");
}

/// The "up" of a Surface Chamfer (`None`: +Z) turned by `m`, as it is saved: `None` where none was
/// and it comes out as +Z to rounding, so a part that is only moved or turned about Z saves nothing.
/// One that was saved stays, also as +Z: only along a saved one are faces that lean alike but for
/// rounding taken as alike, so without it rounding would choose the chamfer's sides again.
pub(crate) fn turned_up(up: Option<[f64; 3]>, m: &Mat) -> Option<[f64; 3]> {
    let [x, y, z] = up.unwrap_or([0.0, 0.0, 1.0]);
    let v = apply_vector(m, Vec3::new(x, y, z));
    let level = v.x.abs().max(v.y.abs()) < 1e-9 && v.z > 0.0;
    (up.is_some() || !level).then_some([v.x, v.y, v.z])
}

/// Whether `v`, read from a design, is a direction: finite, with a length.
pub fn is_direction(v: [f64; 3]) -> bool {
    v.iter().all(|x| x.is_finite()) && v.iter().any(|x| *x != 0.0)
}

/// One piece of a feature's world geometry moved by `m`.
fn map_geometry(m: &Mat, g: crate::walk::GeoItemMut<'_>) {
    use crate::feature_geometry::Geo;
    match g {
        Geo::Pick(p) | Geo::Pos(p) => *p = apply_point(m, *p),
        Geo::Dir(v) => *v = apply_vector(m, *v),
        Geo::Plane(p) => map_plane_ref(m, p),
        Geo::Construct(r) => map_geo_ref(m, r),
        Geo::Placement(e) => map_point_expr(m, e),
        Geo::DirExpr(d) => map_dir_expr(m, d),
        // An Emboss cylinder is picked in its component's frame (`EmbossFace`).
        Geo::Pinned(_) | Geo::Profiles(..) => {}
    }
}

impl crate::AxisRef {
    /// Map the axis's world geometry by `m`, as [`FeatureKind::transform_geometry`] maps that of
    /// a Revolve which has it: the pick of an edge or face, the origin and direction of a stated
    /// line. A sketch's line or axis, a construction axis and X, Y or Z are the component's own.
    pub fn transform_geometry(&mut self, m: &Mat) {
        use crate::walk::Walk;
        self.walk_geometry_mut(&mut |g| map_geometry(m, g));
    }
}

impl crate::forms::Pipe {
    /// Map the record's world geometry by `m`, as [`FeatureKind::transform_geometry`] maps that
    /// of the Form which has it: the picks of its source's edges and its revolve axis's
    /// geometry.
    pub fn transform_geometry(&mut self, m: &Mat) {
        use crate::walk::Walk;
        self.walk_geometry_mut(&mut |g| map_geometry(m, g));
    }
}

impl FeatureKind {
    /// Whether this is a Surface Chamfer by two sizes that chooses their surfaces by its "up".
    pub fn chamfers_by_up(&self) -> bool {
        matches!(self, FeatureKind::SurfaceChamfer { distance2, angle, reference: crate::ChamferReference::Upward, .. }
            if distance2.is_some() || angle.is_some())
    }

    /// Turns the "up" of a Surface Chamfer that chooses by it ([`Self::chamfers_by_up`]), +Z where
    /// none is saved, by `m`, as the surface whose frame it is in
    /// ([`crate::ModelState::seam_frame_body`]) goes into another: its distances stay on their
    /// surfaces. Any other feature is left as it is.
    pub fn turn_chamfer_up(&mut self, m: &Mat) {
        if self.chamfers_by_up()
            && let FeatureKind::SurfaceChamfer { up, .. } = self
        {
            *up = turned_up(*up, m);
        }
    }

    /// Whether any of its points are kept in the frame of the body they lie on, not in the frame of
    /// the feature's component ([`Self::transform_geometry_with_bodies`]).
    pub fn keeps_picks_on_bodies(&self) -> bool {
        matches!(
            self,
            FeatureKind::SurfaceExtend { picks_on_bodies: true, .. }
                | FeatureKind::SurfaceFillet { picks_on_bodies: true, .. }
                | FeatureKind::SurfaceChamfer { picks_on_bodies: true, .. }
                | FeatureKind::SurfaceOffset { picks_on_bodies: true, .. }
                | FeatureKind::SurfaceRuled { picks_on_bodies: true, .. }
                | FeatureKind::SurfaceUntrim { picks_on_bodies: true, .. }
                | FeatureKind::Thicken { varying: Some(_), .. }
                | FeatureKind::SurfaceMatch { .. }
        ) || matches!(self, FeatureKind::SurfaceUntrim { additional_faces, .. } if additional_faces.iter().any(|f| f.picks_on_bodies))
            || self.edits_in_body_frame()
    }

    /// Whether the feature changes one body by numbers in that body's frame, not in the frame of the
    /// feature's own component (#42539).
    pub fn edits_in_body_frame(&self) -> bool {
        matches!(
            self,
            FeatureKind::EditFace { .. }
                | FeatureKind::TransformFace { .. }
                | FeatureKind::Draft { .. }
                | FeatureKind::OffsetFace { .. }
                | FeatureKind::Split { .. }
        )
    }

    /// The bodies a feature that [keeps picks on bodies](Self::keeps_picks_on_bodies) keeps them on;
    /// none for any other.
    pub fn bodies_picked_on(&self) -> Vec<&str> {
        if !self.keeps_picks_on_bodies() {
            return Vec::new();
        }
        match self {
            FeatureKind::SurfaceExtend { body, up_to: Some(crate::ExtendTo::Face(face)), .. } => vec![body.as_ref(), face.body.as_ref()],
            FeatureKind::SurfaceExtend { body, .. }
            | FeatureKind::SurfaceOffset { body: Some(body), .. }
            | FeatureKind::SurfaceRuled { body, .. }
            | FeatureKind::EditFace { body, .. }
            | FeatureKind::TransformFace { body, .. }
            | FeatureKind::Draft { body: Some(body), .. }
            | FeatureKind::OffsetFace { body: Some(body), .. } => {
                vec![body.as_ref()]
            }
            FeatureKind::Split { body, tool, .. } => std::iter::once(body.as_ref()).chain(tool.iter().map(|t| t.body.as_ref())).collect(),
            FeatureKind::SurfaceFillet { a, b, .. } | FeatureKind::SurfaceChamfer { a, b, .. } => vec![a.body.as_ref(), b.body.as_ref()],
            // Each face says for itself whether it is kept on its body (#34052).
            FeatureKind::SurfaceUntrim { face, additional_faces, picks_on_bodies, .. } => {
                let first = picks_on_bodies.then_some(&*face.body);
                first.into_iter().chain(additional_faces.iter().filter(|f| f.picks_on_bodies).map(|f| &*f.body)).collect()
            }
            FeatureKind::SurfaceMatch { body, target, .. } => vec![body.as_ref(), target.as_ref()],
            kind => crate::sheet_of_places(kind).into_iter().map(|sheet| &**sheet).collect(),
        }
    }

    /// How an Offset Surface, Ruled or Untrim keeps its picks, in the order of
    /// [`Self::source_picks_mut`]: how many go together, and the body whose frame they are kept in
    /// (`None`: the frame of the feature's component). Each face of an Untrim goes on its own, the
    /// first with its holes. Empty where none is kept on a body.
    fn picks_on_sources(&self) -> Vec<(usize, Option<crate::BodyName>)> {
        match self {
            FeatureKind::SurfaceOffset { body: Some(body), picks_on_bodies: true, .. }
            | FeatureKind::SurfaceRuled { body, picks_on_bodies: true, .. } => vec![(usize::MAX, Some(body.clone()))],
            FeatureKind::SurfaceUntrim { face, holes, additional_faces, picks_on_bodies, .. } if self.keeps_picks_on_bodies() => {
                let first = (1 + holes.as_ref().map_or(0, Vec::len), picks_on_bodies.then(|| face.body.clone()));
                std::iter::once(first).chain(additional_faces.iter().map(|f| (1, f.picks_on_bodies.then(|| f.body.clone())))).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Every point an Offset Surface, Ruled or Untrim picks on its source body (for an Untrim, its
    /// face, that one's holes, then its further faces, each on its own body); none for another kind.
    pub fn source_picks_mut(&mut self) -> Vec<&mut Vec3> {
        match self {
            FeatureKind::SurfaceOffset { faces, .. } => faces.iter_mut().map(|p| &mut p.0).collect(),
            FeatureKind::SurfaceRuled { edges, face, far, chain_side, .. } => {
                let handles = far.iter_mut().flatten().flatten();
                edges
                    .iter_mut()
                    .chain(handles)
                    .map(|p| &mut p.0)
                    .chain(face.iter_mut().map(|p| &mut p.0))
                    .chain(chain_side.iter_mut().map(|s| &mut s.point.0))
                    .collect()
            }
            FeatureKind::SurfaceUntrim { face, holes, additional_faces, .. } => {
                let further = additional_faces.iter_mut().map(|f| &mut f.point);
                std::iter::once(&mut face.point).chain(holes.iter_mut().flatten()).chain(further).map(|p| &mut p.0).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The feature moved into another component by `m`, as [`Self::transform_geometry`] moves it,
    /// except where its points are kept on the bodies they lie on (a Surface Extend saved since
    /// #32918, or a Surface Match since #36313): each of those moves only with its body, by
    /// `moved(body)` for a body that moves to the new component (re-expressed there), and stays as
    /// it is kept for one that does not.
    /// A plane given by its place is kept in the sheet's frame, so it moves with the sheet; one
    /// found in the feature's component ([`PlaneRef::found_in_component`]) moves by `m`. The two
    /// points of a Surface Fillet or Chamfer saved since #37978 are kept so too, and the picks of an
    /// Offset Surface, Ruled or Untrim since #41126 (a Ruled's direction moves by `m`, and so does a
    /// face of an Untrim that is not kept on its body). So are the places of a Thicken's varying thickness (#34045), all on one sheet; a Thicken has no other
    /// point.
    /// Edit Face and Transform Face keep all their geometry in their body's frame. Draft's
    /// pull and literal neutral plane, and Split's literal plane, are in the target body's frame;
    /// Split's tool picks are on the tool, while its trim planes remain in the feature's frame.
    pub fn transform_geometry_with_bodies(&mut self, m: &Mat, moved: &dyn Fn(&str) -> Option<Mat>) {
        if crate::pick_distances::move_places(self, moved) {
            return;
        }
        if let FeatureKind::EditFace { body, .. } | FeatureKind::TransformFace { body, .. } = self {
            if let Some(delta) = moved(body) {
                self.transform_geometry(&delta);
            }
            return;
        }
        if let FeatureKind::Draft { body: Some(body), faces, pull, neutral, .. } = self {
            let delta = moved(body);
            if delta.as_ref().is_some_and(|d| !is_identity(d)) {
                neutral.make_origin_explicit();
            }
            if let Some(d) = delta {
                for face in faces {
                    face.0 = apply_point(&d, face.0);
                }
                pull.0 = apply_vector(&d, pull.0);
            }
            if neutral.found_in_component() {
                map_plane_ref(m, neutral);
            } else if let Some(d) = delta {
                map_plane_ref(&d, neutral);
            }
            return;
        }
        if let FeatureKind::OffsetFace { body: Some(body), faces, .. } = self {
            if let Some(d) = moved(body) {
                for face in faces {
                    face.0 = apply_point(&d, face.0);
                }
            }
            return;
        }
        if let FeatureKind::Split { body, plane, tool, tool_faces, .. } = self {
            // Keep only the body-relative geometry here; generic mapping below still carries
            // the feature-relative trim planes. The command handles its name-preserving points.
            let delta = moved(body);
            if delta.as_ref().is_some_and(|d| !is_identity(d)) {
                plane.make_origin_explicit();
            }
            let plane = (!plane.found_in_component()).then(|| (plane.clone(), delta));
            let tool = tool.as_ref().map(|t| (t.point, tool_faces.clone(), moved(&t.body)));
            self.transform_geometry(m);
            if let FeatureKind::Split { plane: slot, tool: target, tool_faces, .. } = self {
                if let Some((mut saved, delta)) = plane {
                    if let Some(d) = delta {
                        map_plane_ref(&d, &mut saved);
                    }
                    *slot = saved;
                }
                if let Some((point, faces, delta)) = tool {
                    if let Some(target) = target {
                        target.point.0 = delta.as_ref().map_or(point.0, |d| apply_point(d, point.0));
                    }
                    *tool_faces = faces;
                    if let Some(d) = delta {
                        for face in tool_faces {
                            face.0 = apply_point(&d, face.0);
                        }
                    }
                }
            }
            return;
        }
        let on_sources = self.picks_on_sources();
        if !on_sources.is_empty() {
            let kept: Vec<Vec3> = self.source_picks_mut().into_iter().map(|p| *p).collect();
            let kept_tangent = match &*self {
                FeatureKind::SurfaceRuled { body, chain_side: Some(s), picks_on_bodies: true, .. } => Some((body.clone(), s.tangent.0)),
                _ => None,
            };
            self.transform_geometry(m);
            let mut picks = self.source_picks_mut().into_iter().zip(kept);
            for (count, body) in on_sources {
                let delta = body.as_ref().and_then(|body| moved(body));
                for (slot, p) in picks.by_ref().take(count) {
                    // One kept in the component's frame has moved by `m`.
                    if body.is_some() {
                        *slot = delta.as_ref().map_or(p, |d| apply_point(d, p));
                    }
                }
            }
            if let (Some((body, tan)), FeatureKind::SurfaceRuled { chain_side: Some(s), picks_on_bodies: true, .. }) = (kept_tangent, self) {
                s.tangent.0 = moved(&body).map_or(tan, |d| apply_vector(&d, tan));
            }
            return;
        }
        match self {
            FeatureKind::SurfaceFillet { a, b, picks_on_bodies: true, .. } | FeatureKind::SurfaceChamfer { a, b, picks_on_bodies: true, .. } => {
                for face in [a, b] {
                    if let Some(d) = moved(&face.body) {
                        face.point.0 = apply_point(&d, face.point.0);
                    }
                }
            }
            FeatureKind::SurfaceExtend { body, edges, face, up_to, picks_on_bodies: true, .. } => {
                let sheet = moved(body);
                if let Some(d) = sheet {
                    for e in edges.iter_mut() {
                        e.0 = apply_point(&d, e.0);
                    }
                    // A law strip's reference face is kept with its edges (#35407).
                    if let Some(p) = face {
                        p.0 = apply_point(&d, p.0);
                    }
                }
                match up_to {
                    Some(crate::ExtendTo::Face(t)) => {
                        if let Some(d) = moved(&t.body) {
                            t.point.0 = apply_point(&d, t.point.0);
                        }
                    }
                    Some(crate::ExtendTo::Plane(p)) if p.found_in_component() => map_plane_ref(m, p),
                    Some(crate::ExtendTo::Plane(p)) => {
                        if let Some(d) = sheet {
                            map_plane_ref(&d, p);
                        }
                    }
                    Some(crate::ExtendTo::Body(_) | crate::ExtendTo::Bounds | crate::ExtendTo::EachOther) | None => {}
                }
            }
            FeatureKind::SurfaceMatch { body, faces, target, edges, mirror, .. } => {
                let sheet = moved(body);
                if let Some(d) = &sheet {
                    for p in faces.iter_mut() {
                        p.0 = apply_point(d, p.0);
                    }
                }
                match mirror.as_mut().and_then(|side| side.plane.as_mut()) {
                    // A mirror plane given by its place lies on the sheet with the faces.
                    Some(p @ (PlaneRef::Custom { .. } | PlaneRef::Placed { .. })) => {
                        if let Some(d) = &sheet {
                            map_plane_ref(d, p);
                        }
                    }
                    Some(p) => map_plane_ref(m, p),
                    None => {}
                }
                if let Some(d) = moved(target) {
                    for e in edges.iter_mut() {
                        e.0 = apply_point(&d, e.0);
                    }
                }
            }
            _ => self.transform_geometry(m),
        }
    }

    /// As [`Self::transform_geometry`], for a feature that moves by `m` while the bodies it works
    /// on move by `bodies`. A Scale's saved point and its directions are in its bodies' frame,
    /// whichever component the Scale itself is in, so they go where the bodies go.
    pub fn transform_geometry_on_bodies(&mut self, m: &Mat, bodies: &Mat) {
        let kept = match self {
            FeatureKind::Scale { origin, turn, .. } => Some((origin.0, *turn)),
            _ => None,
        };
        if !is_identity(m) {
            self.transform_geometry(m);
        }
        if let (Some((point, saved)), FeatureKind::Scale { origin, factors, turn, .. }) = (kept, self) {
            origin.0 = apply_point(bodies, point);
            *turn = moved_scale_turn(factors.as_ref(), saved, bodies);
        }
    }

    /// Map the feature's world geometry (points, directions, explicit planes) by `m`.
    pub fn transform_geometry(&mut self, m: &Mat) {
        if matches!(self, FeatureKind::CapturePosition { .. }) {
            return;
        }
        use crate::walk::Walk;
        self.walk_geometry_mut(&mut |g| map_geometry(m, g));
        // A given net's control points move with the frame, its weights stay: a B-spline surface
        // is invariant under an affine map of its points, so the face is the net's surface moved.
        if let FeatureKind::SurfaceFromNet { net } = self
            && !is_identity(m)
        {
            let data = std::sync::Arc::make_mut(net);
            for p in data.control_points.iter_mut().flatten() {
                *p = apply_point(m, *p);
            }
        }
        // An Edit Face's displacements are vectors in its body's frame: they turn with the
        // frame, as its face pick moves with it, and never shift.
        if let FeatureKind::EditFace { field, driven, .. } = self {
            // Not rewritten by a frame that only shifts: the expressions stay as they were typed.
            if m[..3] != IDENTITY[..3] {
                for d in driven {
                    map_vector_expr(m, &mut d.by);
                }
            }
            for v in &mut field.vectors {
                let turned = apply_vector(m, Vec3::new(v[0], v[1], v[2]));
                *v = [turned.x, turned.y, turned.z];
            }
        }
        // A box has no axis to turn: its own rotation carries the turn of the frame it moves
        // to, about its moved corner.
        if let FeatureKind::Box { corner, length, centred, turn, .. } = self
            && m[..3] != IDENTITY[..3]
        {
            let mut rotation = *m;
            rotation[3] = [0.0, 0.0, 0.0, 1.0];
            // The product is stored as the nearest exact rotation (or reflection), so noise in
            // the frames a box is moved by never builds up in its turn.
            let product = mat_mul(&rotation, &turn.unwrap_or(IDENTITY));
            let turned = nearest_rotation(&product).unwrap_or(product);
            if linear_determinant(m) > 0.0 {
                *turn = if is_identity(&turned) { None } else { Some(turned) };
            } else {
                // A reflection maps the box (its corner `P`, edges `R·u` for `u` in `[0, s]`) to the
                // set `M(P) + A·R·u`. `A·R` has determinant -1, which a turn cannot store. Flip the
                // box's own x axis: `R' = A·R·diag(-1, 1, 1)` is a proper rotation, and the same
                // set is `Q + R'·u'` for `u'` in `[0, s]` with `Q = M(P) + s_x·(A·R)·e_x`.
                // A centred box is symmetric about its centre `M(P)`, so `Q = M(P)`.
                if !*centred {
                    let along = turned[0];
                    for (axis, e) in corner.iter_mut().enumerate() {
                        let c = along[axis];
                        if c.abs() < 1e-12 {
                            continue;
                        }
                        let num = |e: &crate::Expr| e.trim().trim_end_matches("mm").trim().parse::<f64>().ok().filter(|v| v.is_finite());
                        *e = match (num(e), num(length)) {
                            (Some(a), Some(l)) => crate::Expr::new(format!("{}", a + c * l)),
                            _ => crate::Expr::new(format!("({}) + {c} * ({})", without_formula_marker(e), without_formula_marker(length))),
                        };
                    }
                }
                let mut flipped = turned;
                flipped[0] = [-turned[0][0], -turned[0][1], -turned[0][2], 0.0];
                *turn = if is_identity(&flipped) { None } else { Some(flipped) };
            }
        }
        // A wedge turns as a box does, about its corner. A reflection flips its own x axis: the
        // corner moves to the far end of x and the x span of its narrowed face is measured back
        // from there, `[length - max, length - min]`.
        if let FeatureKind::Wedge { corner, length, top_x_min, top_x_max, turn, .. } = self
            && m[..3] != IDENTITY[..3]
        {
            let mut rotation = *m;
            rotation[3] = [0.0, 0.0, 0.0, 1.0];
            let product = mat_mul(&rotation, &turn.unwrap_or(IDENTITY));
            let turned = nearest_rotation(&product).unwrap_or(product);
            if linear_determinant(m) > 0.0 {
                *turn = if is_identity(&turned) { None } else { Some(turned) };
            } else {
                let num = |e: &crate::Expr| e.trim().trim_end_matches("mm").trim().parse::<f64>().ok().filter(|v| v.is_finite());
                let along = turned[0];
                for (axis, e) in corner.iter_mut().enumerate() {
                    let c = along[axis];
                    if c.abs() < 1e-12 {
                        continue;
                    }
                    *e = match (num(e), num(length)) {
                        (Some(a), Some(l)) => crate::Expr::new(format!("{}", a + c * l)),
                        _ => crate::Expr::new(format!("({}) + {c} * ({})", without_formula_marker(e), without_formula_marker(length))),
                    };
                }
                let back = |e: &crate::Expr| match (num(length), num(e)) {
                    (Some(l), Some(v)) => crate::Expr::new(format!("{}", l - v)),
                    _ => crate::Expr::new(format!("({}) - ({})", without_formula_marker(length), without_formula_marker(e))),
                };
                let (lo, hi) = (back(top_x_max), back(top_x_min));
                *top_x_min = lo;
                *top_x_max = hi;
                let mut flipped = turned;
                flipped[0] = [-turned[0][0], -turned[0][1], -turned[0][2], 0.0];
                *turn = if is_identity(&flipped) { None } else { Some(flipped) };
            }
        }
        // A scale by different factors turns its three directions with the frame.
        if let FeatureKind::Scale { factors, turn, .. } = self {
            *turn = moved_scale_turn(factors.as_ref(), *turn, m);
        }
        // A transform copied or transferred with its body carries its displacement as a
        // vector, not a position. Reflecting its rotation reverses the sense of its axis.
        if let FeatureKind::TransformFace { translate, rotate_axis, .. } = self
            && m[..3] != IDENTITY[..3]
        {
            map_vector_expr(m, translate);
            if linear_determinant(m) < 0.0 {
                rotate_axis.0 = -rotate_axis.0;
            }
        }
        // So does a Move of bodies: its `translate` is how far the bodies go, in the frame it is
        // in, not a point.
        if let FeatureKind::Move { translate, rotate_axis, follows_bodies, .. } = self
            && m[..3] != IDENTITY[..3]
        {
            map_vector_expr(m, translate);
            if let Some(off) = follows_bodies {
                *off = apply_vector(m, Vec3::from(*off)).into();
            }
            if linear_determinant(m) < 0.0
                && let Some(axis) = rotate_axis
            {
                axis.0 = -axis.0;
            }
        }
    }
}

/// [`Document::component_transform`] with each component's first occurrence found by `first`
/// (an index, where many transforms are wanted at once).
pub(crate) fn transform_through<'a>(component: u64, first: impl Fn(u64) -> Option<&'a Occurrence>) -> Mat {
    let mut m = IDENTITY;
    let mut c = component;
    for _ in 0..1000 {
        if c == 0 {
            break;
        }
        let Some(o) = first(c) else { break };
        m = mat_mul(&o.transform, &m);
        c = o.parent;
    }
    m
}

const MAX_COMPONENT_PATTERN_DEPTH: usize = 16;

impl Document {
    /// Classify whether `features` (on a `FeatureKind::Pattern` with empty `bodies` and
    /// `components`) forms a chained component pattern.
    ///
    /// Returns `Ok(true)` when every referenced feature is an earlier component pattern (direct or
    /// chained), `Ok(false)` when none is, and `Err(DocError::Invalid)` if component patterns are
    /// mixed with solid/body features, reference themselves in a cycle, exceed the nesting bound,
    /// or appear at/after `before_index`.
    pub fn classify_pattern_features(&self, features: &[crate::FeatureId], before_index: Option<usize>) -> crate::Result<bool> {
        let mut visiting = Vec::new();
        self.classify_pattern_features_inner(features, before_index, &mut visiting, 0)
    }

    fn classify_pattern_features_inner(
        &self,
        features: &[crate::FeatureId],
        before_index: Option<usize>,
        visiting: &mut Vec<u64>,
        depth: usize,
    ) -> crate::Result<bool> {
        if features.is_empty() {
            return Ok(false);
        }
        if depth >= MAX_COMPONENT_PATTERN_DEPTH {
            return Err(crate::DocError::Invalid(format!("component patterns nest at most {MAX_COMPONENT_PATTERN_DEPTH} deep")));
        }
        let mut any_comp = false;
        let mut any_non_comp = false;
        for id in features {
            if visiting.contains(&id.0) {
                return Err(crate::DocError::Invalid("component patterns cannot reference themselves in a cycle".into()));
            }
            let Some(idx) = self.features.iter().position(|f| f.id == id.0) else {
                any_non_comp = true;
                continue;
            };
            let is_comp = match &self.features[idx].kind {
                crate::FeatureKind::Pattern { components, .. } if !components.is_empty() => true,
                crate::FeatureKind::Pattern { features: inner, bodies, .. } if bodies.is_empty() && !inner.is_empty() => {
                    visiting.push(id.0);
                    let res = self.classify_pattern_features_inner(inner, Some(idx), visiting, depth + 1);
                    visiting.pop();
                    res?
                }
                _ => false,
            };
            if is_comp {
                if before_index.is_some_and(|limit| idx >= limit) {
                    return Err(crate::DocError::Invalid("component pattern must reference earlier pattern features in the timeline".into()));
                }
                any_comp = true;
            } else {
                any_non_comp = true;
            }
        }
        if any_comp && any_non_comp {
            return Err(crate::DocError::Invalid("component pattern features cannot be mixed with solid or body features in `features`".into()));
        }
        Ok(any_comp)
    }

    /// Validate whether `feature_id` is a component pattern (direct or chained).
    pub fn validate_component_pattern(&self, feature_id: u64) -> crate::Result<bool> {
        let Some(idx) = self.features.iter().position(|f| f.id == feature_id) else {
            return Ok(false);
        };
        match &self.features[idx].kind {
            crate::FeatureKind::Pattern { components, .. } if !components.is_empty() => Ok(true),
            crate::FeatureKind::Pattern { features, bodies, .. } if bodies.is_empty() && !features.is_empty() => {
                let mut visiting = vec![feature_id];
                self.classify_pattern_features_inner(features, Some(idx), &mut visiting, 0)
            }
            _ => Ok(false),
        }
    }

    /// Whether `feature_id` is a component pattern (direct or chained).
    pub fn is_component_pattern(&self, feature_id: u64) -> bool {
        self.validate_component_pattern(feature_id).unwrap_or(false)
    }

    /// The occurrences that place nothing now: the copies of inactive component patterns, the
    /// placements the active configuration suppresses ([`crate::config::Column::SuppressOccurrence`]),
    /// and what only those placements reach. They remain in the design so their identity and
    /// assembly references survive suppression and history rollback.
    pub fn inactive_pattern_occurrences(&self) -> std::collections::BTreeSet<u64> {
        if self.occurrences.is_empty() {
            return std::collections::BTreeSet::new();
        }
        let marker = self.marker.unwrap_or(self.features.len());
        let mut inactive: std::collections::BTreeSet<_> = self
            .features
            .iter()
            .enumerate()
            .filter(|(index, feature)| *index >= marker || feature.suppressed)
            .filter_map(|(_, feature)| match &feature.kind {
                crate::FeatureKind::Pattern { occurrences, .. } => Some(occurrences),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        if self.configs.suppressed_occurrences.is_empty() {
            return inactive;
        }
        // Only a placement the table still has a column for: a value left in a saved table
        // without its column must not hide a placement that nothing could bring back.
        for column in &self.configs.columns {
            if let crate::config::Column::SuppressOccurrence(id) = column
                && self.configs.suppressed_occurrences.contains(id)
            {
                inactive.insert(*id);
            }
        }
        self.with_unreached(inactive)
    }

    /// [`Self::inactive_pattern_occurrences`] with what only those placements hold, also while no
    /// configuration suppresses one. The two differ only once the placement a pattern copies is
    /// deleted: the parts inside are then placed by its copies alone, and by nothing while the
    /// pattern is suppressed or rolled back, or once it is deleted too (#38976).
    pub fn unplaced_occurrences(&self) -> std::collections::BTreeSet<u64> {
        self.with_unreached(self.inactive_pattern_occurrences())
    }

    /// `inactive` and the occurrences that no other placement reaches from the design.
    fn with_unreached(&self, mut inactive: std::collections::BTreeSet<u64>) -> std::collections::BTreeSet<u64> {
        // What a suppressed placement holds is placed only if another placement still reaches
        // it. Each component is walked once, however often it is placed.
        if self.occurrences.iter().any(|o| o.parent != 0) {
            let mut children = std::collections::HashMap::<u64, Vec<u64>>::new();
            for o in &self.occurrences {
                if !inactive.contains(&o.id) {
                    children.entry(o.parent).or_default().push(o.component);
                }
            }
            let mut reached = std::collections::HashSet::new();
            let mut pending = vec![0];
            while let Some(parent) = pending.pop() {
                if reached.insert(parent)
                    && let Some(members) = children.remove(&parent)
                {
                    pending.extend(members);
                }
            }
            inactive.extend(self.occurrences.iter().filter(|o| !reached.contains(&o.parent)).map(|o| o.id));
        }
        inactive
    }

    /// The placement a pattern of components copies `component` from: the one of its `seeds`
    /// that places it, else the component's first placement.
    pub fn pattern_seed(&self, component: u64, seeds: &[u64]) -> Option<&Occurrence> {
        let named = |o: &&Occurrence| o.component == component && seeds.contains(&o.id);
        let seeded = if seeds.is_empty() { None } else { self.occurrences.iter().find(named) };
        seeded.or_else(|| self.occurrence_of(component))
    }

    /// The placement a pattern of `components` copies its `index`th listed component from. A
    /// component listed once is copied from [`Document::pattern_seed`]'s. One listed more than once
    /// (two placements of it picked for one pattern, #34451) has every picked placement in `seeds`,
    /// in the order it is listed: its `k`th listing copies the `k`th of those still placed, the
    /// first listing its first placement when none is. A pattern with no `seeds` (a component named
    /// twice by a script, as releases before #34451 kept it) copies every listing from the
    /// component's first placement, as those releases did.
    pub fn pattern_seed_at(&self, components: &[u64], seeds: &[u64], index: usize) -> Option<&Occurrence> {
        let component = *components.get(index)?;
        let before = components.iter().take(index).filter(|c| **c == component).count();
        let after = components.iter().skip(index.saturating_add(1)).any(|c| *c == component);
        if seeds.is_empty() || (before == 0 && !after) {
            return self.pattern_seed(component, seeds);
        }
        let mut picked = seeds.iter().filter_map(|id| self.occurrences.iter().find(|o| o.id == *id && o.component == component));
        picked.nth(before).or_else(|| if before == 0 { self.occurrence_of(component) } else { None })
    }

    /// The pattern of components that placed each copy, by the copy's id.
    pub(crate) fn pattern_copy_owners(&self) -> std::collections::HashMap<u64, u64> {
        self.features
            .iter()
            .filter_map(|f| match &f.kind {
                crate::FeatureKind::Pattern { occurrences, .. } => Some(occurrences.iter().map(move |copy| (*copy, f.id))),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// For each component the pattern `feature` lists, whether the placement it copied it from is gone
    /// (#41887). [`Document::pattern_seed_at`] then gives a copy: the component's first placement is
    /// one a pattern made, or the pattern's `seeds` name one of its own copies or a copy made from
    /// those. Copying that would move the copies on at every rebuild. A copy another pattern made can
    /// be named, as by an edit of `seeds`. `owners`: [`Document::pattern_copy_owners`]. Empty for a
    /// pattern that lists no component.
    pub(crate) fn pattern_seeds_lost(&self, feature: &crate::Feature, owners: &std::collections::HashMap<u64, u64>) -> Vec<bool> {
        let crate::FeatureKind::Pattern { components, seeds, .. } = &feature.kind else { return Vec::new() };
        (0..components.len())
            .map(|listing| {
                let Some(seed) = self.pattern_seed_at(components, seeds, listing) else { return false };
                let Some(maker) = owners.get(&seed.id) else { return false };
                !seeds.contains(&seed.id) || self.pattern_copies_from(*maker, feature.id, owners)
            })
            .collect()
    }

    /// Whether the pattern `id` is `from` or copies, directly or through other patterns, what it placed.
    fn pattern_copies_from(&self, id: u64, from: u64, owners: &std::collections::HashMap<u64, u64>) -> bool {
        let mut stack = vec![id];
        let mut visited = std::collections::HashSet::new();
        while let Some(id) = stack.pop() {
            if id == from {
                return true;
            }
            if visited.insert(id)
                && let Some(crate::FeatureKind::Pattern { features, seeds, .. }) = self.feature(id).map(|f| &f.kind)
            {
                stack.extend(features.iter().map(|f| f.0));
                stack.extend(seeds.iter().filter_map(|seed| owners.get(seed)));
            }
        }
        false
    }

    /// Whether a pattern of `components` lists one of them more than once (#34451): its copies are
    /// then told apart by their block, not by their component.
    pub fn lists_a_component_twice(components: &[u64]) -> bool {
        components.iter().enumerate().any(|(i, c)| components.iter().skip(i.saturating_add(1)).any(|d| d == c))
    }

    /// The placement a chained pattern (a pattern of the component patterns `features`) copies
    /// `component` from, when the first of those patterns that places it names one in its
    /// `seeds`: the lineage its copies' origin is read through. `None` when that pattern copies
    /// the component from its first placement, or none places it.
    fn chained_pattern_seed(&self, features: &[crate::FeatureId], component: u64, by_id: &std::collections::HashMap<u64, u64>) -> Option<u64> {
        let mut stack: Vec<crate::FeatureId> = features.iter().rev().copied().collect();
        let mut visited = std::collections::HashSet::new();
        while let Some(id) = stack.pop() {
            if !visited.insert(id.0) {
                continue;
            }
            let Some(f) = self.feature(id.0) else { continue };
            match &f.kind {
                crate::FeatureKind::Pattern { components, seeds, .. } if !components.is_empty() => {
                    if components.contains(&component) {
                        return seeds.iter().copied().find(|seed| by_id.get(seed) == Some(&component));
                    }
                }
                crate::FeatureKind::Pattern { features: inner, bodies, .. } if bodies.is_empty() && !inner.is_empty() => {
                    stack.extend(inner.iter().rev().copied());
                }
                _ => {}
            }
        }
        None
    }

    /// Active component-pattern copies mapped to their seed occurrence id.
    /// Each copy's placement is owned by its active `FeatureKind::Pattern` feature relative to
    /// its seed (`reconcile_component_patterns`): the placement its `seeds` name for its
    /// component; for a chained pattern (no `components`, so no `seeds`), the one the placement it
    /// copies follows (else the one the component pattern it copies names); else the first
    /// placement of its component. Copies whose seed is gone, and those a chained pattern
    /// made of them, follow nothing and are left out.
    pub fn pattern_occurrence_seeds(&self) -> std::collections::BTreeMap<u64, u64> {
        if self.occurrences.is_empty() {
            return std::collections::BTreeMap::new();
        }
        // Asked first: every solve comes here, and most designs have no such copy.
        let owners = self.pattern_copy_owners();
        if owners.is_empty() {
            return std::collections::BTreeMap::new();
        }
        let marker = self.marker.unwrap_or(self.features.len());
        let mut by_id = std::collections::HashMap::with_capacity(self.occurrences.len());
        let mut first_of = std::collections::HashMap::new();
        for o in &self.occurrences {
            #[cfg(test)]
            VISITED.with(|v| v.set(v.get() + 1));
            by_id.insert(o.id, o.component);
            first_of.entry(o.component).or_insert(o.id);
        }
        // The patterns that lost a seed, and the ones that copy them.
        let mut stopped = std::collections::HashSet::new();
        let mut out = std::collections::BTreeMap::new();
        // Each component pattern's placements, its seeds and its copies, in the order
        // `reconcile_component_patterns` gathers them: a chained pattern copies them in this order.
        let mut placed_by: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
        for (index, feature) in self.features.iter().enumerate() {
            let crate::FeatureKind::Pattern { occurrences, seeds, components, features, .. } = &feature.kind else {
                continue;
            };
            let lost = self.pattern_seeds_lost(feature, &owners);
            if lost.contains(&true) || features.iter().any(|f| stopped.contains(&f.0)) {
                stopped.insert(feature.id);
            }
            if index >= marker || feature.suppressed || (components.is_empty() && stopped.contains(&feature.id)) {
                continue;
            }
            if !self.is_component_pattern(feature.id) {
                continue;
            }
            let per = occurrences.len().checked_div(components.len()).unwrap_or(0);
            let mut placed = Vec::new();
            let mut seen = std::collections::HashSet::new();
            if components.is_empty() {
                // A chained pattern copies each of its sources' placements in turn, as many times
                // each: every copy follows the placement its source follows (#34451: a source
                // pattern that copies two placements of one component has copies of each).
                let mut sources = Vec::new();
                for f in features {
                    for &id in placed_by.get(&f.0).map(Vec::as_slice).unwrap_or(&[]) {
                        if by_id.contains_key(&id) && seen.insert(id) {
                            sources.push(id);
                        }
                    }
                }
                let each = occurrences.len().checked_div(sources.len()).unwrap_or(0);
                let lines_up = each > 0
                    && each.saturating_mul(sources.len()) == occurrences.len()
                    && occurrences.iter().enumerate().all(|(i, copy)| {
                        i.checked_div(each)
                            .and_then(|s| sources.get(s))
                            .is_some_and(|src| by_id.contains_key(src) && by_id.get(src) == by_id.get(copy))
                    });
                if lines_up {
                    let mut seen = std::collections::HashSet::new();
                    for (i, &copy_id) in occurrences.iter().enumerate() {
                        let Some(&src) = i.checked_div(each).and_then(|s| sources.get(s)) else { continue };
                        if seen.insert(src) {
                            placed.push(src);
                        }
                        let seed_id = out.get(&src).copied().unwrap_or(src);
                        if seed_id != copy_id {
                            out.entry(copy_id).or_insert(seed_id);
                        }
                        if seen.insert(copy_id) {
                            placed.push(copy_id);
                        }
                    }
                    placed_by.insert(feature.id, placed);
                    continue;
                }
                // Copies that do not line up with their sources (a design changed since it was
                // last placed) follow their component's seed, as below.
                placed.extend(sources);
                placed.extend(occurrences.iter().copied().filter(|id| seen.insert(*id)));
                placed_by.insert(feature.id, placed);
            } else {
                for listing in 0..components.len() {
                    let Some(seed) = self.pattern_seed_at(components, seeds, listing) else { continue };
                    let start = listing.saturating_mul(per);
                    let block = occurrences.get(start..start.saturating_add(per)).unwrap_or(&[]);
                    for &id in std::iter::once(&seed.id).chain(block) {
                        if seen.insert(id) {
                            placed.push(id);
                        }
                    }
                }
                placed_by.insert(feature.id, placed);
            }
            // One that lists a component twice copies each listing from its own placement: its
            // copies are a block per listing, in the order of `components` (as reconcile stores them).
            if Self::lists_a_component_twice(components) {
                let listed: Vec<Option<(u64, u64)>> =
                    (0..components.len()).map(|l| self.pattern_seed_at(components, seeds, l).map(|o| (o.id, o.component))).collect();
                for (i, &copy_id) in occurrences.iter().enumerate() {
                    let Some(&Some((seed_id, component))) = i.checked_div(per).and_then(|listing| listed.get(listing)) else { continue };
                    if i.checked_div(per).and_then(|listing| lost.get(listing)) == Some(&true) {
                        continue;
                    }
                    if seed_id != copy_id && by_id.get(&copy_id) == Some(&component) {
                        out.entry(copy_id).or_insert(seed_id);
                    }
                }
                continue;
            }
            // A chained pattern's lineage is walked once per component, not once per copy.
            let mut chained = std::collections::HashMap::new();
            for (i, &copy_id) in occurrences.iter().enumerate() {
                if i.checked_div(per).and_then(|listing| lost.get(listing)) == Some(&true) {
                    continue;
                }
                let Some(&comp) = by_id.get(&copy_id) else { continue };
                let named = seeds.iter().copied().find(|seed| by_id.get(seed) == Some(&comp));
                // A chained pattern's copies follow the placement its source pattern copies.
                let named = named.or_else(|| {
                    if components.is_empty() {
                        *chained.entry(comp).or_insert_with(|| self.chained_pattern_seed(features, comp, &by_id))
                    } else {
                        None
                    }
                });
                let Some(seed_id) = named.or_else(|| first_of.get(&comp).copied()) else { continue };
                if seed_id != copy_id {
                    out.entry(copy_id).or_insert(seed_id);
                }
            }
        }
        out
    }

    /// Active associative mirror images mapped to their source occurrence id.
    /// Each image is kept at the mirror placement of its source (`assembly.mirrors`) when both
    /// occurrences are active at the current history position.
    pub fn mirror_occurrence_sources(&self) -> std::collections::BTreeMap<u64, u64> {
        if self.assembly.mirrors.is_empty() || self.occurrences.is_empty() {
            return std::collections::BTreeMap::new();
        }
        let present: std::collections::HashSet<u64> = self.active_occurrences().map(|o| o.id).collect();
        let mut out = std::collections::BTreeMap::new();
        for m in self.assembly.mirrors.iter().take(crate::occurrence_mirror::MAX_MIRRORS) {
            if m.occurrence != m.source && present.contains(&m.occurrence) && present.contains(&m.source) {
                out.entry(m.occurrence).or_insert(m.source);
            }
        }
        out
    }

    /// Occurrences available at the current history position, in document order.
    pub fn active_occurrences(&self) -> impl Iterator<Item = &Occurrence> {
        let inactive = self.inactive_pattern_occurrences();
        self.occurrences.iter().filter(move |o| !inactive.contains(&o.id))
    }

    /// The active occurrences another one places, each with the one it follows and how: a mirror
    /// image kept following its source (`component.mirror`), and a component-pattern copy, placed
    /// from its seed. Neither moves on its own, whatever its own joints leave it.
    pub fn followed_occurrences(&self) -> std::collections::HashMap<u64, (u64, &'static str)> {
        let mut follows = std::collections::HashMap::new();
        for (image, source) in self.mirror_occurrence_sources() {
            follows.entry(image).or_insert((source, "mirror"));
        }
        for (copy, seed) in self.pattern_occurrence_seeds() {
            follows.entry(copy).or_insert((seed, "pattern"));
        }
        follows
    }

    /// The active top-level occurrences that are not grounded and that the joints leave free, in
    /// document order, with how many degrees of freedom `dof` (a joint solve's) gives each. One
    /// no joint reaches is missing from `dof` and has all 6. Mirror images and pattern copies are
    /// in it too: [`Self::followed_occurrences`] tells them apart.
    pub fn loose_occurrences(&self, dof: &std::collections::BTreeMap<u64, usize>) -> Vec<(u64, usize)> {
        self.active_occurrences()
            .filter(|o| o.parent == 0 && !o.grounded)
            .map(|o| (o.id, dof.get(&o.id).copied().unwrap_or(6)))
            .filter(|(_, left)| *left > 0)
            .collect()
    }

    /// The first occurrence of a component (its placement for authoring).
    pub fn occurrence_of(&self, component: u64) -> Option<&crate::Occurrence> {
        self.occurrences.iter().find(|o| o.component == component)
    }

    /// The bill of materials type each occurrence counts as, in the order of `occurrences`: its
    /// own ([`Occurrence::bom_type`]), else its component's. Components are looked up once.
    pub fn occurrence_bom_types(&self) -> Vec<BomType> {
        let types: std::collections::HashMap<u64, BomType> =
            self.components.iter().map(|c| (c.id, c.metadata.bom_type())).filter(|(_, t)| *t != BomType::Normal).collect();
        self.occurrences.iter().map(|o| o.bom_type.or_else(|| types.get(&o.component).copied()).unwrap_or_default()).collect()
    }

    /// The occurrences that count as reference ([`Document::occurrence_bom_types`]). A body placed
    /// through any of them is a reference part: the bill of materials counts nothing inside a
    /// reference, and a drawing draws all of it as reference.
    pub fn reference_occurrences(&self) -> std::collections::HashSet<u64> {
        let types = self.occurrences.iter().zip(self.occurrence_bom_types());
        types.filter(|(_, bom_type)| *bom_type == BomType::Reference).map(|(o, _)| o.id).collect()
    }

    /// World transform of a component's frame (through its first occurrence and its parents').
    pub fn component_transform(&self, component: u64) -> Mat {
        transform_through(component, |c| self.occurrence_of(c))
    }

    /// Ancestor chain of `component` from itself up to root (bounded by [`MAX_PLACEMENT_DEPTH`]).
    fn component_ancestors(&self, mut component: u64) -> Vec<u64> {
        let mut chain = vec![component];
        for _ in 0..MAX_PLACEMENT_DEPTH {
            let Some(occ) = self.occurrence_of(component) else { break };
            if chain.contains(&occ.parent) {
                break;
            }
            component = occ.parent;
            chain.push(component);
        }
        chain
    }

    /// Lowest common ancestor of two components (`0` / root when they share no closer ancestor).
    pub fn common_ancestor(&self, a: u64, b: u64) -> u64 {
        if a == 0 || b == 0 {
            return 0;
        }
        if a == b {
            return a;
        }
        let ancestors_a = self.component_ancestors(a);
        for c in self.component_ancestors(b) {
            if ancestors_a.contains(&c) {
                return c;
            }
        }
        0
    }

    /// Rigid transform of `component` relative to `ancestor` (`IDENTITY` when `component == ancestor`
    /// or `ancestor` is not above `component`).
    pub fn component_transform_in(&self, mut component: u64, ancestor: u64) -> Mat {
        let mut m = IDENTITY;
        for _ in 0..MAX_PLACEMENT_DEPTH {
            if component == ancestor {
                break;
            }
            let Some(occ) = self.occurrence_of(component) else { break };
            m = mat_mul(&occ.transform, &m);
            component = occ.parent;
        }
        m
    }

    /// One placement: the component the occurrence `path` from the root leads to (the root for
    /// an empty path) and its world transform, as the world shows it ([`Self::placements`]).
    /// `None` when the path does not currently place it.
    pub fn path_placement(&self, path: &[u64]) -> Option<(u64, Mat)> {
        if !path.is_empty() {
            let inactive = self.inactive_pattern_occurrences();
            if path.iter().any(|id| inactive.contains(id)) {
                return None;
            }
        }
        self.stored_path_placement(path)
    }

    /// A stored placement, including a temporarily inactive pattern copy, for references
    /// that should survive history rollback.
    pub fn stored_path_placement(&self, path: &[u64]) -> Option<(u64, Mat)> {
        if path.len() > MAX_PLACEMENT_DEPTH + 1 {
            return None;
        }
        let poses = crate::joints::placed::Poses::of(self);
        let (mut m, mut c) = (IDENTITY, 0);
        for (i, id) in path.iter().enumerate() {
            let o = self.occurrences.iter().find(|o| o.id == *id && o.parent == c)?;
            m = mat_mul(&m, &poses.as_ref().map_or(o.transform, |p| p.local(path.get(..=i).unwrap_or_default(), o)));
            c = o.component;
        }
        Some((c, m))
    }

    /// World transform of one placement of `component`: the occurrence `path` from the root
    /// (empty for the root itself). `None` when the path no longer leads to that component.
    pub fn path_transform(&self, component: u64, path: &[u64]) -> Option<Mat> {
        self.path_placement(path).and_then(|(c, m)| (c == component).then_some(m))
    }

    /// Every placement of each component: (component, occurrence path ids, world transform),
    /// as the world shows it. An occurrence inside a flexible occurrence of a linked subassembly
    /// is where that occurrence has its own copy of it (`Assembly::poses`), which can differ
    /// from one such occurrence to the next. Evaluation does not follow those poses: a feature
    /// that reads another component reads it where its design has it.
    /// A branch stops past [`MAX_PLACEMENT_DEPTH`] levels, the walk past [`MAX_PLACEMENTS`] placements.
    pub fn placements(&self) -> Vec<(u64, Vec<u64>, Mat)> {
        let poses = crate::joints::placed::Poses::of(self);
        crate::occurrence_tree::OccurrenceTree::new(self).placements_with(|path, o| poses.as_ref().map_or(o.transform, |p| p.local(path, o)))
    }

    /// The paths that place `component`, by walking up through its parents. The paths alone
    /// suffice for naming a body's copies. An incomplete traversal leaves naming to the full
    /// placement walk.
    pub fn component_placement_paths(&self, component: u64) -> Option<Vec<Vec<u64>>> {
        let mut parents: std::collections::HashMap<u64, Vec<_>> = std::collections::HashMap::new();
        for occurrence in self.active_occurrences() {
            parents.entry(occurrence.component).or_default().push(occurrence);
        }
        let mut paths = Vec::new();
        let mut pending = vec![(component, Vec::new())];
        let mut visited = 0;
        while let Some((owner, mut path)) = pending.pop() {
            if owner == 0 {
                path.reverse();
                paths.push(path);
                continue;
            }
            if path.len() > MAX_PLACEMENT_DEPTH {
                return None;
            }
            for occurrence in parents.get(&owner).into_iter().flatten() {
                visited += 1;
                if visited > MAX_PLACEMENTS || path.contains(&occurrence.id) {
                    return None;
                }
                let mut next = path.clone();
                next.push(occurrence.id);
                pending.push((occurrence.parent, next));
            }
        }
        Some(paths)
    }

    /// [`Self::placements`] with every occurrence where the design has it: without the poses
    /// flexible occurrences of linked subassemblies have. What evaluation places bodies by, so
    /// that what a feature builds does not depend on where a joint stands.
    pub fn placements_as_designed(&self) -> Vec<(u64, Vec<u64>, Mat)> {
        crate::occurrence_tree::OccurrenceTree::new(self).placements_with(|_, o| o.transform)
    }

    /// [`Document::placements`] with some occurrences' transforms (in their parents) replaced:
    /// moves not captured yet, or a joint drag's frame, drawn without copying the design.
    pub fn placements_moved(&self, moves: &std::collections::BTreeMap<u64, Mat>) -> Vec<(u64, Vec<u64>, Mat)> {
        let poses = crate::joints::placed::Poses::of(self);
        crate::occurrence_tree::OccurrenceTree::new(self)
            .placements_with(|path, o| moves.get(&o.id).copied().unwrap_or_else(|| poses.as_ref().map_or(o.transform, |p| p.local(path, o))))
    }

    /// Every placement inside `component`, `component` itself first: (component, occurrence
    /// path ids from `component`, transform into `component`'s frame). Limited as
    /// [`Document::placements`] is.
    pub fn placements_within(&self, component: u64) -> Vec<(u64, Vec<u64>, Mat)> {
        crate::occurrence_tree::OccurrenceTree::new(self).placements_from(component, |_, o| o.transform)
    }

    /// [`Document::placements_within`], or `None` when the walk stopped at a limit before it
    /// reached every placement.
    pub fn all_placements_within(&self, component: u64) -> Option<Vec<(u64, Vec<u64>, Mat)>> {
        let (placements, complete) = crate::occurrence_tree::OccurrenceTree::new(self).walk_from(component, |_, o| o.transform);
        complete.then_some(placements)
    }

    /// Whether [`Document::placements`] reaches every placement. Its walk stops at
    /// [`MAX_PLACEMENTS`], and a branch past [`MAX_PLACEMENT_DEPTH`] levels, so a placement it
    /// holds may have occurrences it never walked; the walk is whole when none does.
    pub fn placements_complete(&self) -> bool {
        crate::occurrence_tree::OccurrenceTree::new(self).placements_complete()
    }

    /// The placement `path` of `component` at `world`, and every placement below it: (component,
    /// occurrence path ids, world transform), the start first. Unlike [`Self::placements`], which
    /// stops a branch where the display does, a larger assembly is refused, never walked in part:
    /// for totals that must cover all of it (physical properties).
    pub fn placements_below(&self, component: u64, path: &[u64], world: Mat) -> crate::Result<Vec<(u64, Vec<u64>, Mat)>> {
        let mut children: std::collections::HashMap<u64, Vec<&Occurrence>> = std::collections::HashMap::new();
        for o in self.active_occurrences() {
            children.entry(o.parent).or_default().push(o);
        }
        let mut out = vec![(component, path.to_vec(), world)];
        let mut stack = vec![(component, path.to_vec(), world)];
        while let Some((parent, path, world)) = stack.pop() {
            for o in children.get(&parent).into_iter().flatten() {
                if path.len() >= MAX_PLACEMENT_DEPTH || out.len() > MAX_PLACEMENTS {
                    return Err(too_many_placements());
                }
                let mut child = path.clone();
                child.push(o.id);
                // As the world shows it: a flexible occurrence of a linked subassembly has its own
                // copy of where the occurrences inside it are.
                let w = mat_mul(&world, &self.posed_local(&child, o));
                out.push((o.component, child.clone(), w));
                stack.push((o.component, child, w));
            }
        }
        Ok(out)
    }

    /// Every body as the world shows it: its world name ("Body1", or "Body1 (Occ:2)" for a
    /// further instance), its component, the occurrence path, and the transform from the frame
    /// its geometry is in to the world.
    pub fn body_frames(&self, st: &crate::ModelState) -> Vec<(String, u64, Vec<u64>, Mat)> {
        self.body_frames_with_source(st).into_iter().map(|(world, _, component, path, matrix)| (world, component, path, matrix)).collect()
    }

    /// World frame of `body` when its owning component is placed at `placement`.
    pub fn placed_body_frame(&self, body: &crate::ModelBody, placement: &Mat) -> Mat {
        match self.model_body_offset(body) {
            Some(o) => mat_mul(placement, o),
            None => *placement,
        }
    }

    /// Body frames with explicit definition names; callers must not infer them from labels.
    pub fn body_frames_with_source(&self, st: &crate::ModelState) -> Vec<(String, String, u64, Vec<u64>, Mat)> {
        let mut out = Vec::new();
        let owners = self.model_body_components(st);
        let names = WorldNames::new(self, st);
        let mut by_component: std::collections::HashMap<u64, Vec<_>> = std::collections::HashMap::new();
        for (b, owner) in st.bodies.iter().zip(&owners) {
            by_component.entry(*owner).or_default().push(b);
        }
        for (comp, path, m) in self.placements() {
            for b in by_component.get(&comp).into_iter().flatten().copied() {
                let name = names.name(&b.name, comp, &path);
                let w = self.placed_body_frame(b, &m);
                out.push((name, b.definition_name().to_string(), comp, path.clone(), w));
            }
        }
        out
    }

    /// Computed placement name. Source names retain priority; ambiguous labels use full IDs.
    /// Resolves label ambiguity with bounded dynamic counts instead of expanding all placements.
    /// To name many placed bodies, make one [`WorldNames`] and ask it for each.
    pub fn world_body_name(&self, st: &crate::ModelState, source: &str, component: u64, path: &[u64]) -> String {
        // One name: scanning the design once is cheaper than indexing it first.
        placed_name(&Scan { doc: self, st }, source, component, path)
    }

    /// The occurrence path of a component's first placement.
    pub fn first_path(&self, component: u64) -> Vec<u64> {
        let mut path = Vec::new();
        let mut c = component;
        for _ in 0..1000 {
            if c == 0 {
                break;
            }
            let Some(o) = self.occurrence_of(c) else { break };
            path.insert(0, o.id);
            c = o.parent;
        }
        path
    }

    /// Whether the world's name `name` for the body `source` of `component` ([`Self::world_body_name`]) can
    /// have meant another placement before. A placement that is deleted passes its name on: the next one gets
    /// the part's own names (`Pin`) from the first, and the next one made can get its number (`Pin (Part:2)`).
    ///
    /// Ids are given in order and none twice, so the deleted placement's id was between its component's and
    /// that of the placement with the name now. While the design has an item for every id between, on each
    /// level of the path, none was deleted. For an id that is missing there it doesn't keep what the item was,
    /// so that can have been a placement.
    pub(crate) fn world_name_may_have_passed(&self, name: &str, source: &str, component: u64) -> bool {
        let by_id: std::collections::HashMap<u64, &Occurrence> = self.occurrences.iter().map(|o| (o.id, o)).collect();
        let path = if name == source {
            Some(self.first_path(component))
        } else {
            self.placements().into_iter().filter(|(c, ..)| *c == component).map(|(_, path, _)| path).find(|path| {
                let names: Vec<&str> = path.iter().filter_map(|id| by_id.get(id)).map(|o| o.name.as_str()).collect();
                labelled_name(source, &names) == name
            })
        };
        // Any other name has the ids of its placement in it, so it is never another's.
        let Some(path) = path else { return false };
        let kept: std::collections::HashSet<u64> = self.item_ids().collect();
        !path.iter().all(|id| by_id.get(id).is_some_and(|o| o.component < o.id && (o.component..o.id).all(|id| kept.contains(&id))))
    }

    /// The occurrence path of the first placement of a component that is placed now: the one
    /// the world shows its sketches and construction geometry at ([`crate::world_state`]). The
    /// active configuration can suppress a component's first placement and leave a later one
    /// ([`Self::inactive_pattern_occurrences`]); that one then stands for the component.
    /// [`Self::first_path`] while every placement is placed, and when none is.
    pub fn first_placed_path(&self, component: u64) -> Vec<u64> {
        let inactive = self.inactive_pattern_occurrences();
        if inactive.is_empty() {
            return self.first_path(component);
        }
        let mut path = Vec::new();
        let mut c = component;
        for _ in 0..1000 {
            if c == 0 {
                path.reverse();
                return path;
            }
            let Some(o) = self.occurrences.iter().find(|o| o.component == c && !inactive.contains(&o.id)) else { break };
            path.push(o.id);
            c = o.parent;
        }
        self.first_path(component)
    }

    /// Is `a` inside `b` (or `b` itself)?
    pub fn component_within(&self, a: u64, b: u64) -> bool {
        created_within(a, b, |c| self.components.iter().find(|x| x.id == c).map(|x| x.parent))
    }

    /// The virtual components that hold something, by id: a feature (a sketch, a body's, a moved
    /// body's) or a placed component. A virtual component holds nothing ([`crate::metadata::VIRTUAL`]):
    /// the engine refuses any change that puts something in one.
    pub fn virtual_holding(&self) -> Vec<u64> {
        let virtuals: std::collections::HashSet<u64> = self.components.iter().filter(|c| c.metadata.is_virtual()).map(|c| c.id).collect();
        if virtuals.is_empty() {
            return Vec::new();
        }
        let mut held: Vec<u64> =
            self.features.iter().map(|f| f.component).chain(self.occurrences.iter().map(|o| o.parent)).filter(|id| virtuals.contains(id)).collect();
        held.sort_unstable();
        held.dedup();
        held
    }

    /// Is `c` (or one of its ancestors) marked out of the History bar (#10393)? The root (0)
    /// never is: its own features always show.
    pub fn component_history_hidden(&self, mut c: u64) -> bool {
        for _ in 0..1000 {
            match self.components.iter().find(|x| x.id == c) {
                Some(x) if x.history_hidden => return true,
                Some(x) if x.parent != 0 => c = x.parent,
                _ => return false,
            }
        }
        false
    }

    /// Would putting a placement of `component` into `parent` put it inside itself: is `parent`
    /// the component, or inside it, created in it or placed in it at any depth? Placements can sit
    /// apart from where their component was created ([`Self::component_within`] follows only
    /// that), so both are followed.
    pub fn inside_component(&self, parent: u64, component: u64) -> bool {
        if self.component_within(parent, component) {
            return true;
        }
        // Only a component that has an occurrence can be placed in another (the root has none in
        // a sound design).
        if self.occurrences.iter().all(|o| o.component != parent) {
            return false;
        }
        let tree = crate::occurrence_tree::OccurrenceTree::new(self);
        let tree = &tree;
        placed_within(parent, component, move |c| tree.children(c).iter().map(|o| o.component))
    }

    /// The occurrences whose expressed moves ([`ExpressedMove`]) work out to something else than
    /// when they were last applied (a parameter changed), with how far each moves in its parent's
    /// frame. A move whose expressions don't work out (a parameter turned into an angle) leaves the
    /// occurrence where it is until they do again; so does one that would take it out of range.
    pub fn expressed_move_shifts(&self) -> Vec<ExpressedShift> {
        if self.occurrences.iter().all(|o| o.expressed_moves.is_empty()) {
            return Vec::new();
        }
        let params = crate::joints::Params::new(self);
        let mut out = Vec::new();
        for o in self.occurrences.iter().filter(|o| !o.expressed_moves.is_empty()) {
            let mut shift = Vec3::ZERO;
            let mut at = Vec::with_capacity(o.expressed_moves.len());
            for m in &o.expressed_moves {
                let now = m.eval(&params).unwrap_or_else(|_| m.applied());
                // A grounded occurrence stays put, except for the moves made with `move_grounded`.
                // The others keep up with the parameters all the same, so that ungrounding it
                // later doesn't jump by everything that changed meanwhile.
                if !o.grounded || m.grounded_ok {
                    shift += m.shift(&now);
                }
                at.push(now);
            }
            if shift == Vec3::ZERO {
                if o.expressed_moves.iter().zip(&at).any(|(m, now)| m.applied() != *now) {
                    out.push(ExpressedShift { occurrence: o.id, shift: Vec3::ZERO, at });
                }
                continue;
            }
            let moved = Vec3::new(o.transform[3][0], o.transform[3][1], o.transform[3][2]) + shift;
            if shift == Vec3::ZERO || !moved.is_finite() || [moved.x, moved.y, moved.z].iter().any(|x| x.abs() > 1e9) {
                continue;
            }
            out.push(ExpressedShift { occurrence: o.id, shift, at });
        }
        out
    }

    /// Move the occurrences as [`Document::expressed_move_shifts`] worked out.
    /// Each occurrence is found by its id from one look through the design (the first with the
    /// id, as a search finds it): a parameter can move every placement.
    pub fn apply_expressed_shifts(&mut self, shifts: &[ExpressedShift]) {
        let mut at: std::collections::HashMap<u64, usize> = std::collections::HashMap::with_capacity(self.occurrences.len());
        for (i, o) in self.occurrences.iter().enumerate() {
            at.entry(o.id).or_insert(i);
        }
        for s in shifts {
            let Some(o) = at.get(&s.occurrence).and_then(|&i| self.occurrences.get_mut(i)) else { continue };
            for (i, v) in [s.shift.x, s.shift.y, s.shift.z].into_iter().enumerate() {
                if let Some(t) = o.transform[3].get_mut(i) {
                    *t += v;
                }
            }
            for (m, at) in o.expressed_moves.iter_mut().zip(&s.at) {
                (m.at, m.origin_at) = (at.translate, at.origin);
            }
        }
    }

    /// Add an occurrence of an existing component into `parent`, placed by `transform` (which
    /// must pass [`is_placement`]).
    pub fn add_occurrence(&mut self, component: u64, parent: u64, transform: Mat) -> Result<u64> {
        if component == 0 || !self.components.iter().any(|c| c.id == component) {
            return Err(DocError::Unknown(format!("component {component}")));
        }
        if self.inside_component(parent, component) {
            return Err(DocError::Invalid("a component can't contain itself".into()));
        }
        if self.occurrences.len() >= MAX_OCCURRENCES {
            return Err(DocError::Invalid("too many occurrences".into()));
        }
        if !is_placement(&transform) {
            return Err(DocError::Invalid("an occurrence's placement must be a rigid motion (no scaling or mirroring) within 1e9 mm".into()));
        }
        let id = self.allocate_model_id()?;
        #[cfg(test)]
        VISITED.with(|v| v.set(v.get() + self.occurrences.len()));
        let cname = self.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default();
        let next = self.occurrences.iter().filter(|o| o.component == component).count() + 1;
        // The numbers the names `{cname}:{k}` take, from one look through the names. No number
        // asked is more than one past the count of occurrences, as there are no more names.
        let mut taken = vec![false; self.occurrences.len() + 2];
        for o in &self.occurrences {
            let k = o.name.strip_prefix(cname.as_str()).and_then(|rest| rest.strip_prefix(':')).and_then(decimal);
            if let Some(slot) = k.and_then(|k| taken.get_mut(k)) {
                *slot = true;
            }
        }
        let k = occurrence_number(next, 1, |k| taken.get(k).is_some_and(|t| *t));
        self.occurrences.push(crate::Occurrence {
            id,
            component,
            parent,
            name: format!("{cname}:{k}"),
            transform,
            base_transform: None,
            grounded: false,
            expressed_moves: Vec::new(),
            bom_type: None,
        });
        Ok(id)
    }

    /// Give each component that has no occurrence one, in the component it was created in, at
    /// the identity. Older designs may lack them. This is what calling [`Self::add_occurrence`]
    /// for each in turn does, with the same names, ids and errors, but what each call would look
    /// for in the whole design (the component, what is placed in each component, the names taken
    /// and how many occurrences the component has) is gathered once and kept up to date. Looking
    /// through the whole design for each component, and through the names for each number
    /// tried until it met that name, took hours on a design of 10 000 components and 90 000 occurrences.
    pub(crate) fn place_unplaced_components(&mut self) -> Result<()> {
        use std::collections::{HashMap, HashSet};
        let mut counts: HashMap<u64, usize> = HashMap::new();
        for o in &self.occurrences {
            *counts.entry(o.component).or_default() += 1;
        }
        let unplaced: Vec<(u64, u64)> = self.components.iter().filter(|c| !counts.contains_key(&c.id)).map(|c| (c.id, c.parent)).collect();
        if unplaced.is_empty() {
            return Ok(());
        }
        let (components, occurrences, next_id) = (&self.components, &mut self.occurrences, &mut self.next_id);
        // The first component with each id, which a search of them finds.
        let mut by_id: HashMap<u64, &crate::Component> = HashMap::new();
        for c in components {
            by_id.entry(c.id).or_insert(c);
        }
        let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut names: HashSet<String> = HashSet::new();
        for o in occurrences.iter() {
            children.entry(o.parent).or_default().push(o.component);
            names.insert(o.name.clone());
        }
        // Per component name, a number below which every `{name}:{k}` is taken. Names are only
        // added here, so it only grows, and each search for a free number starts there.
        let mut free_from: HashMap<String, usize> = HashMap::new();
        for (component, parent) in unplaced {
            let Some(c) = by_id.get(&component).filter(|_| component != 0) else {
                return Err(DocError::Unknown(format!("component {component}")));
            };
            // As in `inside_component`, only a component that has an occurrence can be placed in
            // another.
            let placed = &children;
            if created_within(parent, component, |x| by_id.get(&x).map(|x| x.parent))
                || (counts.contains_key(&parent) && placed_within(parent, component, move |x| placed.get(&x).into_iter().flatten().copied()))
            {
                return Err(DocError::Invalid("a component can't contain itself".into()));
            }
            if occurrences.len() >= MAX_OCCURRENCES {
                return Err(DocError::Invalid("too many occurrences".into()));
            }
            // The identity is a rigid motion, so the placement needs no check.
            // [`Document::allocate_model_id`], on the counter borrowed apart from the occurrences.
            let id = Document::take_id(next_id, 1)?;
            let count = counts.entry(component).or_default();
            let next = *count + 1;
            *count = next;
            let from = free_from.get(c.name.as_str()).copied().unwrap_or(1);
            let k = occurrence_number(next, from, |k| names.contains(&format!("{}:{k}", c.name)));
            if k != next {
                free_from.insert(c.name.clone(), k + 1);
            }
            let name = format!("{}:{k}", c.name);
            names.insert(name.clone());
            children.entry(parent).or_default().push(component);
            occurrences.push(crate::Occurrence {
                id,
                component,
                parent,
                name,
                transform: IDENTITY,
                base_transform: None,
                grounded: false,
                expressed_moves: Vec::new(),
                bom_type: None,
            });
        }
        Ok(())
    }
}

/// [`Document::add_occurrence`] for many in a row, with the same ids, names and errors. What each
/// call looks for in the whole design (the components, what is placed in each, the names taken,
/// how many occurrences a component has) is gathered once and kept up to date: [`Self::sync`]
/// takes in what was pushed to the design meanwhile, [`Self::rename`] a name changed. Meanwhile
/// components and occurrences are only pushed, names change only through [`Self::rename`], and the
/// features stay as they are (they tell which occurrences are inactive).
pub struct OccurrenceBatch {
    /// How many occurrences and components were taken in.
    seen_occurrences: usize,
    seen_components: usize,
    /// The occurrences of inactive component patterns, which place nothing.
    inactive: std::collections::BTreeSet<u64>,
    /// How many occurrences each component has, inactive ones included.
    counts: std::collections::HashMap<u64, usize>,
    /// The components the active occurrences place in each component, in document order.
    children: std::collections::HashMap<u64, Vec<u64>>,
    /// The name and parent of the first component with each id.
    comps: std::collections::HashMap<u64, (String, u64)>,
    /// How many occurrences have each name.
    names: std::collections::HashMap<String, usize>,
    /// Per component name, a number below which every `{name}:{k}` is taken.
    free_from: std::collections::HashMap<String, usize>,
}

impl OccurrenceBatch {
    pub fn new(doc: &Document) -> Self {
        let mut batch = Self {
            seen_occurrences: 0,
            seen_components: 0,
            inactive: doc.inactive_pattern_occurrences(),
            counts: Default::default(),
            children: Default::default(),
            comps: Default::default(),
            names: Default::default(),
            free_from: Default::default(),
        };
        batch.sync(doc);
        batch
    }

    /// Take in the components and occurrences pushed to `doc` since the last call.
    pub fn sync(&mut self, doc: &Document) {
        for c in doc.components.get(self.seen_components..).unwrap_or_default() {
            self.comps.entry(c.id).or_insert_with(|| (c.name.clone(), c.parent));
        }
        for o in doc.occurrences.get(self.seen_occurrences..).unwrap_or_default() {
            #[cfg(test)]
            VISITED.with(|v| v.set(v.get() + 1));
            *self.counts.entry(o.component).or_default() += 1;
            if !self.inactive.contains(&o.id) {
                self.children.entry(o.parent).or_default().push(o.component);
            }
            *self.names.entry(o.name.clone()).or_default() += 1;
        }
        (self.seen_occurrences, self.seen_components) = (doc.occurrences.len(), doc.components.len());
    }

    /// An occurrence taken in (see [`Self::sync`]) was renamed from `from` to `to`.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(n) = self.names.get_mut(from) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.names.remove(from);
                // A number freed below where the search for a free one starts brings it back there.
                let freed = from.rsplit_once(':').and_then(|(name, k)| decimal(k).map(|k| (name, k)));
                if let Some((name, k)) = freed
                    && let Some(f) = self.free_from.get_mut(name)
                    && (1..*f).contains(&k)
                {
                    *f = k;
                }
            }
        }
        *self.names.entry(to.to_string()).or_default() += 1;
    }

    /// [`Document::add_occurrence`].
    pub fn add(&mut self, doc: &mut Document, component: u64, parent: u64, transform: Mat) -> Result<u64> {
        self.sync(doc);
        let Some((cname, _)) = self.comps.get(&component).filter(|_| component != 0) else {
            return Err(DocError::Unknown(format!("component {component}")));
        };
        let placed = &self.children;
        if created_within(parent, component, |x| self.comps.get(&x).map(|c| c.1))
            || (self.counts.contains_key(&parent) && placed_within(parent, component, move |x| placed.get(&x).into_iter().flatten().copied()))
        {
            return Err(DocError::Invalid("a component can't contain itself".into()));
        }
        if doc.occurrences.len() >= MAX_OCCURRENCES {
            return Err(DocError::Invalid("too many occurrences".into()));
        }
        if !is_placement(&transform) {
            return Err(DocError::Invalid("an occurrence's placement must be a rigid motion (no scaling or mirroring) within 1e9 mm".into()));
        }
        let id = doc.allocate_model_id()?;
        let next = self.counts.get(&component).copied().unwrap_or(0) + 1;
        let from = self.free_from.get(cname).copied().unwrap_or(1);
        let k = occurrence_number(next, from, |k| self.names.contains_key(&format!("{cname}:{k}")));
        if k != next {
            self.free_from.insert(cname.clone(), k + 1);
        }
        let name = format!("{cname}:{k}");
        doc.occurrences.push(crate::Occurrence {
            id,
            component,
            parent,
            name,
            transform,
            base_transform: None,
            grounded: false,
            expressed_moves: Vec::new(),
            bom_type: None,
        });
        self.sync(doc);
        Ok(id)
    }
}

#[cfg(test)]
thread_local!(pub(crate) static VISITED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

#[cfg(test)]
#[path = "occurrence_batch_tests.rs"]
mod occurrence_batch_tests;

/// The most occurrences a design holds.
pub const MAX_OCCURRENCES: usize = 100_000;

/// Is `a` inside `b` (or `b` itself), following each component up to the one it was created in?
/// `parent_of` gives that parent, `None` for an unknown component. The walk stops after 1000
/// steps.
pub fn created_within(a: u64, b: u64, parent_of: impl Fn(u64) -> Option<u64>) -> bool {
    let mut c = a;
    for _ in 0..1000 {
        if c == b {
            return true;
        }
        if c == 0 {
            return false;
        }
        match parent_of(c) {
            Some(parent) => c = parent,
            None => return false,
        }
    }
    false
}

/// Is `parent` placed in `component` at any depth? `children` gives the components of the
/// occurrences placed in a component, in document order. The walk looks inside at most
/// [`MAX_PLACEMENTS`] components.
fn placed_within<I: IntoIterator<Item = u64>>(parent: u64, component: u64, children: impl Fn(u64) -> I) -> bool {
    let mut stack = vec![component];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(c) = stack.pop() {
        if !seen.insert(c) || seen.len() > MAX_PLACEMENTS {
            continue;
        }
        for child in children(c) {
            if child == parent {
                return true;
            }
            stack.push(child);
        }
    }
    false
}

/// The number `k` in the name `{component name}:{k}` of a new occurrence of a component that has
/// `next - 1` occurrences. It is `next`, or, when an occurrence already has that name (one before
/// it was deleted, or of another component of that name), the first number none has (#9738).
/// `taken` tells whether an occurrence has the name with a number, and every number below `from`
/// must be taken.
fn occurrence_number(next: usize, from: usize, taken: impl Fn(usize) -> bool) -> usize {
    std::iter::once(next).chain(from..).find(|&k| !taken(k)).unwrap_or(next)
}

/// The number `s` spells as `format!` writes one (digits without a leading zero), if it does.
fn decimal(s: &str) -> Option<usize> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) || (s.len() > 1 && s.starts_with('0')) {
        return None;
    }
    s.parse().ok()
}

/// What [`Document::captured_move_frame`] gives handles that edit one move of a captured step.
pub struct CapturedMoveFrame {
    /// A world motion `w` of the placed occurrence is the same as `frame⁻¹ · w · frame` on top of
    /// the move's own delta, whatever the other moves of the step do after it.
    pub frame: Mat,
    /// Each occurrence's index in `before` and `after`, its local transforms around the step.
    by_id: std::collections::HashMap<u64, usize>,
    before: Vec<Mat>,
    after: Vec<Mat>,
    /// The local transforms right after the move and after the step's later moves, less those that go
    /// along with the occurrence. `None` when no later world move inside it replays on top of it.
    inside: Option<(Vec<Mat>, Vec<Mat>)>,
    /// [`Self::frame`] as it is right after the move.
    own_frame: Mat,
}

impl CapturedMoveFrame {
    /// Takes a world point of the placement at `path` from before the whole step to after it.
    /// `None` when the path names an occurrence that is gone or its placement is singular.
    pub fn carried(&self, path: &[u64]) -> Option<Mat> {
        self.motion(path, &self.before, &self.after)
    }

    /// [`Self::frame`] for a world motion of the placement at `path`, in the moved occurrence. It
    /// differs where a later world move of a part inside is replayed on top of this move.
    pub fn frame_at(&self, path: &[u64]) -> Option<Mat> {
        match &self.inside {
            Some((from, to)) => Some(mat_mul(&self.motion(path, from, to)?, &self.own_frame)),
            None => Some(self.frame),
        }
    }

    fn motion(&self, path: &[u64], from: &[Mat], to: &[Mat]) -> Option<Mat> {
        let world = |transforms: &[Mat]| {
            path.iter().try_fold(IDENTITY, |m, id| self.by_id.get(id).and_then(|&idx| transforms.get(idx)).map(|t| mat_mul(&m, t)))
        };
        Some(mat_mul(&world(to)?, &mat_inverse(&world(from)?)?))
    }
}

impl Document {
    /// Whether this document uses timeline `CapturePosition` features, occurrence `base_transform`s,
    /// or joint `base_values`.
    pub fn has_capture_position_timeline(&self) -> bool {
        self.occurrences.iter().any(|o| o.base_transform.is_some())
            || self.assembly.joints.iter().any(|j| j.base_values.is_some())
            || self.features.iter().any(|f| matches!(f.kind, FeatureKind::CapturePosition { .. }))
    }

    /// Compute the new local transforms for every occurrence moved by one `CapturePosition` step
    /// without mutating `self` (atomic: if any move fails, nothing changes).
    pub fn compute_capture_position_step(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        moves: &[crate::CapturedOccurrenceMove],
    ) -> Result<Vec<(usize, Mat)>> {
        if moves.len() > MAX_PLACEMENTS {
            return Err(DocError::Invalid("too many captured occurrence moves".into()));
        }
        let mut transforms: Vec<Mat> = self.occurrences.iter().map(|o| o.transform).collect();
        let mut by_id = std::collections::HashMap::with_capacity(self.occurrences.len());
        let mut first_of = std::collections::HashMap::with_capacity(self.occurrences.len());
        for (idx, occ) in self.occurrences.iter().enumerate() {
            by_id.entry(occ.id).or_insert(idx);
            first_of.entry(occ.component).or_insert(idx);
        }
        let mut changed: std::collections::BTreeMap<usize, Mat> = std::collections::BTreeMap::new();
        for m in moves {
            if let Some((idx, next)) = self.apply_captured_move(vals, m, &mut transforms, &by_id, &first_of)? {
                changed.insert(idx, next);
            }
        }
        Ok(changed.into_iter().collect())
    }

    /// Replay one captured move on `transforms` (one per occurrence, in document order): the
    /// occurrence moved and its new local transform, or `None` when the occurrence is gone.
    fn apply_captured_move(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        m: &crate::CapturedOccurrenceMove,
        transforms: &mut [Mat],
        by_id: &std::collections::HashMap<u64, usize>,
        first_of: &std::collections::HashMap<u64, usize>,
    ) -> Result<Option<(usize, Mat)>> {
        let delta = m.eval_delta(vals)?;
        let Some(&idx) = by_id.get(&m.occurrence) else { return Ok(None) };
        let Some(occ) = self.occurrences.get(idx) else { return Ok(None) };
        let cur = transforms.get(idx).copied().unwrap_or(IDENTITY);
        let local_delta = if m.space == MoveSpace::Local || occ.parent == 0 {
            delta
        } else {
            let parent_world = self.captured_parent_world(m, occ, transforms, first_of);
            let inv = mat_inverse(&parent_world).ok_or_else(|| DocError::Invalid("parent placement is singular".into()))?;
            mat_mul(&mat_mul(&inv, &delta), &parent_world)
        };
        let next = mat_mul(&local_delta, &cur);
        if !is_placement(&next) {
            return Err(DocError::Invalid("captured move placement is out of range".into()));
        }
        if let Some(slot) = transforms.get_mut(idx) {
            *slot = next;
        }
        Ok(Some((idx, next)))
    }

    /// Where the parent of a captured move's occurrence is placed, along the move's own path.
    fn captured_parent_world(
        &self,
        m: &crate::CapturedOccurrenceMove,
        occ: &Occurrence,
        transforms: &[Mat],
        first_of: &std::collections::HashMap<u64, usize>,
    ) -> Mat {
        m.path
            .as_deref()
            .and_then(|path| path_parent_world(&self.occurrences, transforms, path, occ.id, occ.parent))
            .unwrap_or_else(|| transform_through_slice(occ.parent, &self.occurrences, transforms, first_of))
    }

    /// The frame `moves[index]` acts in and where the whole step takes the design's placements, for
    /// handles that edit that move. `None` when there is no such move or occurrence.
    pub fn captured_move_frame(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        moves: &[crate::CapturedOccurrenceMove],
        index: usize,
    ) -> Result<Option<CapturedMoveFrame>> {
        if moves.len() > MAX_PLACEMENTS {
            return Err(DocError::Invalid("too many captured occurrence moves".into()));
        }
        let mut by_id = std::collections::HashMap::with_capacity(self.occurrences.len());
        let mut first_of = std::collections::HashMap::with_capacity(self.occurrences.len());
        for (idx, occ) in self.occurrences.iter().enumerate() {
            by_id.entry(occ.id).or_insert(idx);
            first_of.entry(occ.component).or_insert(idx);
        }
        let Some(target) = moves.get(index) else { return Ok(None) };
        let Some(occ_index) = by_id.get(&target.occurrence).copied() else { return Ok(None) };
        let Some(occ) = self.occurrences.get(occ_index) else { return Ok(None) };
        let singular = || DocError::Invalid("captured move placement is singular".into());
        let before: Vec<Mat> = self.occurrences.iter().map(|o| o.transform).collect();
        let mut transforms = before.clone();
        let parent = |transforms: &[Mat]| self.captured_parent_world(target, occ, transforms, &first_of);
        let local = |transforms: &[Mat]| transforms.get(occ_index).copied().unwrap_or(IDENTITY);
        // The world delta's own frame (none for a local one) and the placement right after it.
        let mut own = IDENTITY;
        let mut after_own = IDENTITY;
        let mut own_frame = IDENTITY;
        let mut at_own = Vec::new();
        for (i, m) in moves.iter().enumerate() {
            self.apply_captured_move(vals, m, &mut transforms, &by_id, &first_of)?;
            if i == index {
                if m.space == MoveSpace::World && occ.parent != 0 {
                    own = mat_inverse(&parent(&transforms)).ok_or_else(singular)?;
                }
                after_own = local(&transforms);
                own_frame = mat_mul(&parent(&transforms), &own);
                at_own = transforms.clone();
            }
        }
        // The components the occurrence is in: a later move of one takes everything inside along.
        let mut around = Vec::new();
        let mut c = occ.parent;
        while c != 0 && around.len() < MAX_PLACEMENT_DEPTH {
            around.push(c);
            c = first_of.get(&c).and_then(|&idx| self.occurrences.get(idx)).map_or(0, |o| o.parent);
        }
        let outside = |m: &crate::CapturedOccurrenceMove| {
            m.occurrence == target.occurrence
                || by_id.get(&m.occurrence).and_then(|&idx| self.occurrences.get(idx)).is_some_and(|o| around.contains(&o.component))
        };
        // A world move inside, placed through this occurrence, stays put in the world when it turns.
        let on_top =
            |m: &crate::CapturedOccurrenceMove| m.space == MoveSpace::World && m.path.as_ref().is_none_or(|path| path.contains(&target.occurrence));
        let later_moves = moves.get(index + 1..).unwrap_or_default();
        let inside = if later_moves.iter().any(|m| !outside(m) && on_top(m)) {
            let mut to = at_own.clone();
            for m in later_moves.iter().filter(|m| outside(m) || on_top(m)) {
                self.apply_captured_move(vals, m, &mut to, &by_id, &first_of)?;
            }
            Some((at_own, to))
        } else {
            None
        };
        let later = mat_mul(&local(&transforms), &mat_inverse(&after_own).ok_or_else(singular)?);
        let frame = mat_mul(&mat_mul(&parent(&transforms), &later), &own);
        Ok(Some(CapturedMoveFrame { frame, by_id, before, after: transforms, inside, own_frame }))
    }

    /// Apply one `CapturePosition` step to `self.occurrences` atomically.
    pub fn apply_capture_position_step(
        &mut self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        moves: &[crate::CapturedOccurrenceMove],
    ) -> Result<()> {
        let updates = self.compute_capture_position_step(vals, moves)?;
        for (idx, next) in updates {
            if let Some(occ) = self.occurrences.get_mut(idx) {
                occ.transform = next;
            }
        }
        Ok(())
    }

    /// Note that `occurrence` was put somewhere directly, without a timeline entry ([`Self::placed_after`]).
    pub fn note_placed(&mut self, occurrence: u64) {
        let marker = self.marker.unwrap_or(usize::MAX);
        let last = self.features.iter().take(marker).rfind(|f| !f.suppressed && captures(f, occurrence)).map(|f| f.id);
        match last {
            Some(entry) => self.placed_after.insert(occurrence, entry),
            None => self.placed_after.remove(&occurrence),
        };
    }

    /// After the features `gone` were deleted from `before`: the placements that were put somewhere after one of
    /// those entries stand where they stood (#42112). An entry holds a move and not a place, so without this the part
    /// would jump back by that move although it was placed again since. An entry made after the placing goes with its
    /// own move. The whole timeline counts, also past the marker, or the part would jump once it is rolled forward.
    /// Where an entry left can't be worked out (its parameter is gone), the parts are left to it, and it says so.
    pub fn keep_placed(&mut self, before: &Self, gone: &std::collections::BTreeSet<u64>) {
        let whole = |doc: &Self| {
            let mut doc = doc.clone();
            doc.marker = None;
            doc
        };
        let rolled = before.marker.is_some_and(|marker| marker < before.features.len());
        // By the place of the last entry before the placing: the parts, with the entry left to them.
        let mut held: std::collections::BTreeMap<usize, Vec<u64>> = Default::default();
        for (&occurrence, &last) in &before.placed_after {
            let Some(at) = before.features.iter().position(|f| f.id == last) else { continue };
            let moves = || before.features.iter().take(at + 1).filter(|f| !f.suppressed && captures(f, occurrence));
            if moves().any(|f| gone.contains(&f.id)) {
                match moves().rfind(|f| !gone.contains(&f.id)) {
                    Some(left) => self.placed_after.insert(occurrence, left.id),
                    None => self.placed_after.remove(&occurrence),
                };
                held.entry(at).or_default().push(occurrence);
            }
        }
        // Where each stands: as before, without what the entries deleted after its placing moved it by. Parents first,
        // as a move in the world is worked out in the parent's place.
        let mut stay: std::collections::BTreeMap<usize, Vec<(u64, Mat)>> = Default::default();
        for (at, occurrences) in held {
            let later = || before.features.iter().skip(at + 1).filter(|f| !f.suppressed && gone.contains(&f.id));
            let moved_later = rolled || later().any(|f| matches!(f.kind, FeatureKind::CapturePosition { .. }));
            let places = if moved_later {
                let mut shown = whole(before);
                for f in shown.features.iter_mut().skip(at + 1).filter(|f| gone.contains(&f.id)) {
                    f.suppressed = true;
                }
                let Ok((places, _)) = shown.replay_occurrence_transforms() else { continue };
                places
            } else {
                before.occurrences.iter().map(|o| (o.id, o.transform)).collect()
            };
            for occurrence in occurrences {
                let Some(o) = self.occurrences.iter().find(|o| o.id == occurrence) else { continue };
                if let Some(place) = places.get(&occurrence) {
                    stay.entry(self.levels_above(o.parent)).or_default().push((occurrence, *place));
                }
            }
        }
        for parts in stay.values() {
            // The moves left, from the origin: from the old base a part could pass the range placements have.
            let mut from_origin = whole(self);
            for o in &mut from_origin.occurrences {
                if o.base_transform.is_some() && parts.iter().any(|(id, _)| *id == o.id) {
                    o.base_transform = Some(IDENTITY);
                }
            }
            let Ok((moved, _)) = from_origin.replay_occurrence_transforms() else { return };
            for (occurrence, place) in parts {
                let Some(o) = self.occurrences.iter_mut().find(|o| o.id == *occurrence) else { continue };
                if let (Some(_), Some(moved)) = (o.base_transform, moved.get(occurrence)) {
                    o.base_transform = Some(IDENTITY);
                    o.adjust_base_for_direct_move(moved, place);
                }
                o.transform = *place;
            }
        }
        if rolled && let Ok((shown, _)) = self.replay_occurrence_transforms() {
            for (occurrence, _) in stay.values().flatten() {
                if let (Some(o), Some(now)) = (self.occurrences.iter_mut().find(|o| o.id == *occurrence), shown.get(occurrence)) {
                    o.transform = *now;
                }
            }
        }
    }

    /// How many components `component` lies in, by the first placement of each.
    fn levels_above(&self, mut component: u64) -> usize {
        for level in 0..MAX_PLACEMENT_DEPTH {
            match self.occurrences.iter().find(|o| o.component == component) {
                Some(o) if component != 0 => component = o.parent,
                _ => return level,
            }
        }
        MAX_PLACEMENT_DEPTH
    }

    /// Replay `base_transform` plus active (`!suppressed && i < marker`) `CapturePosition` steps in
    /// timeline order and return `(resolved_occurrence_transforms, resolved_joints)`.
    pub fn replay_occurrence_transforms(
        &self,
    ) -> Result<(std::collections::BTreeMap<u64, Mat>, std::collections::BTreeMap<u64, crate::CapturedJoint>)> {
        let vals = self.evaluation_values();
        let mut working = self.clone();
        for o in &mut working.occurrences {
            if let Some(base) = o.base_transform {
                o.transform = base;
            }
        }
        let mut joints = std::collections::BTreeMap::new();
        let marker = working.marker.unwrap_or(usize::MAX);
        for (i, f) in self.features.iter().enumerate() {
            if i >= marker || f.suppressed {
                continue;
            }
            if let FeatureKind::CapturePosition { moves, joints: step_joints } = &f.kind {
                working.apply_capture_position_step(&vals, moves)?;
                for cj in step_joints {
                    let resolved = eval_captured_joint(&working, &vals, cj)?;
                    joints.insert(resolved.joint, resolved);
                }
            }
        }
        let occs = working.occurrences.into_iter().map(|o| (o.id, o.transform)).collect();
        Ok((occs, joints))
    }
}

/// Whether `f` is a Capture Position entry that moves `occurrence`.
fn captures(f: &crate::Feature, occurrence: u64) -> bool {
    matches!(&f.kind, FeatureKind::CapturePosition { moves, .. } if moves.iter().any(|m| m.occurrence == occurrence))
}

fn transform_through_slice(component: u64, occurrences: &[Occurrence], transforms: &[Mat], first_of: &std::collections::HashMap<u64, usize>) -> Mat {
    let mut m = IDENTITY;
    let mut c = component;
    for _ in 0..MAX_PLACEMENT_DEPTH {
        if c == 0 {
            break;
        }
        let Some(&idx) = first_of.get(&c) else { break };
        let Some(o) = occurrences.get(idx) else { break };
        let Some(t) = transforms.get(idx) else { break };
        m = mat_mul(t, &m);
        c = o.parent;
    }
    m
}

fn path_parent_world(occurrences: &[Occurrence], transforms: &[Mat], path: &[u64], occ_id: u64, occ_parent: u64) -> Option<Mat> {
    if path.len() > MAX_PLACEMENT_DEPTH + 1 {
        return None;
    }
    let (&last, prefix) = path.split_last()?;
    if last != occ_id {
        return None;
    }
    let (mut m, mut c) = (IDENTITY, 0);
    for id in prefix {
        let (idx, o) = occurrences.iter().enumerate().find(|(_, o)| o.id == *id && o.parent == c)?;
        let t = transforms.get(idx)?;
        m = mat_mul(&m, t);
        c = o.component;
    }
    (c == occ_parent).then_some(m)
}

impl crate::CapturedOccurrenceMove {
    /// Evaluate this move's rigid delta matrix against `vals`.
    pub fn eval_delta(&self, vals: &std::collections::BTreeMap<String, crate::expr::Value>) -> Result<Mat> {
        let t = crate::eval::point(vals, &self.translate)?;
        if let Some(rot) = self.rotation {
            if !is_placement(&rot) || rot[3][..3].iter().any(|v| v.abs() >= 1e-9) {
                return Err(DocError::Invalid("invalid captured move rotation".into()));
            }
            let mut m = rot;
            m[3] = [t.x, t.y, t.z, 1.0];
            if !is_placement(&m) {
                return Err(DocError::Invalid("captured move placement is out of range".into()));
            }
            return Ok(m);
        }
        let origin = match &self.origin {
            Some(o) => crate::eval::point(vals, o)?,
            None => Vec3::ZERO,
        };
        let angle = match &self.angle {
            Some(a) => crate::eval::val(vals, a, crate::expr::Kind::Angle)?,
            None => 0.0,
        };
        if !angle.is_finite() {
            return Err(DocError::Invalid("captured move angle must be finite".into()));
        }
        let axis = match self.rotate_axis {
            Some([x, y, z]) => {
                let v = Vec3::new(x, y, z);
                if !v.is_finite() || (angle != 0.0 && v.x * v.x + v.y * v.y + v.z * v.z == 0.0) {
                    return Err(DocError::Invalid("captured move rotation axis must be finite and nonzero".into()));
                }
                v
            }
            None => Vec3::Z,
        };
        let m = rigid(t, origin, axis, angle);
        if !is_placement(&m) {
            return Err(DocError::Invalid("captured move placement is out of range".into()));
        }
        Ok(m)
    }
}

/// The value of `e`, which the timeline keeps for degree of freedom `i` of a joint. The joint holds
/// the same expression, so it is read as the joint reads it ([`crate::joints::expressed`]): a bare
/// number is a millimetre, even when `vals` carries the design's unit (#43120).
pub(crate) fn recorded_joint_value(
    vals: &std::collections::BTreeMap<String, crate::expr::Value>,
    joint: crate::joints::JointKind,
    i: usize,
    e: &str,
) -> Result<f64> {
    let kind = if joint.is_angle(i) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
    crate::expr::eval_with(e, &|n| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))))?.to_kind(kind)
}

/// Evaluate any parameter expressions on a [`crate::CapturedJoint`] against `vals`, updating its
/// resolved DOF values while leaving non-expressed DOFs unchanged.
pub fn eval_captured_joint(
    doc: &Document,
    vals: &std::collections::BTreeMap<String, crate::expr::Value>,
    cj: &crate::CapturedJoint,
) -> Result<crate::CapturedJoint> {
    let mut out = cj.clone();
    if !cj.exprs.is_empty()
        && let Some(joint) = doc.assembly.joints.iter().find(|j| j.id == cj.joint)
    {
        let dofs = joint.kind.dofs();
        for (i, expr) in out.exprs.iter_mut().enumerate().take(dofs.len()) {
            let Some(e) = expr.as_deref() else { continue };
            let v = recorded_joint_value(vals, joint.kind, i, e)?;
            if !v.is_finite() || v.abs() >= 1e9 {
                return Err(DocError::Invalid(format!("captured joint {} expression `{e}` is out of range", joint.name)));
            }
            if out.values.len() <= i {
                out.values.resize(i + 1, 0.0);
            }
            if let Some(slot) = out.values.get_mut(i) {
                *slot = v;
            }
            // Capture Position keeps the typed text on the feature, including literals like
            // "1 mm". As for joint.create, only a parameter reference drives the live joint.
            // A literal sets its pose without removing that degree of freedom (#32849).
            if crate::expr::references(e).is_empty() {
                *expr = None;
            }
        }
        while out.exprs.last().is_some_and(Option::is_none) {
            out.exprs.pop();
        }
    }
    if out.values.iter().any(|v| !v.is_finite() || v.abs() >= 1e9) {
        return Err(DocError::Invalid(format!("captured joint {} value is out of range", cj.joint)));
    }
    Ok(out)
}

/// The names of a design's placed bodies ([`Document::world_body_name`]), with what naming one
/// needs from the whole design worked out once: the occurrences by id, by name and by
/// component, the model's body names, and whether any name could alias a label or fallback key.
/// Naming each body of an assembly is then as cheap as its occurrence path, not a scan of the
/// whole design.
pub struct WorldNames<'a> {
    /// The first occurrence with each id.
    by_id: std::collections::HashMap<u64, &'a crate::Occurrence>,
    /// The occurrences with each name, in document order.
    by_name: std::collections::HashMap<&'a str, Vec<&'a crate::Occurrence>>,
    /// Each component's first occurrence ([`Document::occurrence_of`]).
    first_of: std::collections::HashMap<u64, &'a crate::Occurrence>,
    bodies: std::collections::HashSet<&'a str>,
    /// Some occurrence or body name has a slash or the fallback key's marker.
    reserved: bool,
}

impl<'a> WorldNames<'a> {
    pub fn new(doc: &'a Document, st: &'a crate::ModelState) -> WorldNames<'a> {
        let mut by_id = std::collections::HashMap::with_capacity(doc.occurrences.len());
        let mut by_name: std::collections::HashMap<&str, Vec<&crate::Occurrence>> = std::collections::HashMap::new();
        let mut first_of = std::collections::HashMap::new();
        for o in &doc.occurrences {
            by_id.entry(o.id).or_insert(o);
            by_name.entry(o.name.as_str()).or_default().push(o);
            first_of.entry(o.component).or_insert(o);
        }
        let reserved =
            doc.occurrences.iter().any(|o| o.name.contains('/') || o.name.contains("@occ[")) || st.bodies.iter().any(|b| b.name.contains("@occ["));
        let bodies = st.bodies.iter().map(|b| b.name.as_str()).collect();
        WorldNames { by_id, by_name, first_of, bodies, reserved }
    }

    /// The world name of the body `source` of `component` placed through `path`.
    pub fn name(&self, source: &str, component: u64, path: &[u64]) -> String {
        placed_name(self, source, component, path)
    }
}

/// [`WorldNames`] that a cache can keep beside the design and model it was made from: the same
/// indexes, holding positions in the design's occurrences and owned body names instead of
/// references. A cache asked for one placement at a time then indexes the design once, not once
/// for each placement it is asked for.
pub struct WorldNameIndex {
    /// The position of the first occurrence with each id.
    by_id: std::collections::HashMap<u64, usize>,
    /// The positions of the occurrences with each name, in document order.
    by_name: std::collections::HashMap<String, Vec<usize>>,
    /// The position of each component's first occurrence ([`Document::occurrence_of`]).
    first_of: std::collections::HashMap<u64, usize>,
    bodies: std::collections::HashSet<String>,
    /// Some occurrence or body name has a slash or the fallback key's marker.
    reserved: bool,
}

impl WorldNameIndex {
    pub fn new(doc: &Document, st: &crate::ModelState) -> WorldNameIndex {
        let mut by_id = std::collections::HashMap::with_capacity(doc.occurrences.len());
        let mut by_name: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        let mut first_of = std::collections::HashMap::new();
        for (i, o) in doc.occurrences.iter().enumerate() {
            by_id.entry(o.id).or_insert(i);
            by_name.entry(o.name.clone()).or_default().push(i);
            first_of.entry(o.component).or_insert(i);
        }
        let reserved =
            doc.occurrences.iter().any(|o| o.name.contains('/') || o.name.contains("@occ[")) || st.bodies.iter().any(|b| b.name.contains("@occ["));
        let bodies = st.bodies.iter().map(|b| b.name.clone()).collect();
        WorldNameIndex { by_id, by_name, first_of, bodies, reserved }
    }

    /// [`WorldNames::name`]: the world name of the body `source` of `component` placed through
    /// `path`, `doc` being the design this index was made from.
    pub fn name(&self, doc: &Document, source: &str, component: u64, path: &[u64]) -> String {
        placed_name(&IndexedNames { index: self, doc }, source, component, path)
    }
}

/// A [`WorldNameIndex`] with the design it indexes.
struct IndexedNames<'a> {
    index: &'a WorldNameIndex,
    doc: &'a Document,
}

impl NameLookup for IndexedNames<'_> {
    fn occurrence(&self, id: u64) -> Option<&crate::Occurrence> {
        self.index.by_id.get(&id).and_then(|i| self.doc.occurrences.get(*i))
    }
    fn each_named(&self, name: &str, f: &mut dyn FnMut(&crate::Occurrence)) {
        self.index.by_name.get(name).into_iter().flatten().filter_map(|i| self.doc.occurrences.get(*i)).for_each(f);
    }
    fn first_of(&self, component: u64) -> Option<&crate::Occurrence> {
        self.index.first_of.get(&component).and_then(|i| self.doc.occurrences.get(*i))
    }
    fn reserved(&self) -> bool {
        self.index.reserved
    }
    fn has_body(&self, name: &str) -> bool {
        self.index.bodies.contains(name)
    }
}

/// What naming a placed body looks up in the design: by scanning it ([`Scan`], for one name)
/// or through its indexes ([`WorldNames`], for many).
trait NameLookup {
    fn occurrence(&self, id: u64) -> Option<&crate::Occurrence>;
    fn each_named(&self, name: &str, f: &mut dyn FnMut(&crate::Occurrence));
    fn first_of(&self, component: u64) -> Option<&crate::Occurrence>;
    fn reserved(&self) -> bool;
    fn has_body(&self, name: &str) -> bool;
}

/// Lookups by scanning the design.
struct Scan<'a> {
    doc: &'a Document,
    st: &'a crate::ModelState,
}

impl NameLookup for Scan<'_> {
    fn occurrence(&self, id: u64) -> Option<&crate::Occurrence> {
        self.doc.occurrences.iter().find(|o| o.id == id)
    }
    fn each_named(&self, name: &str, f: &mut dyn FnMut(&crate::Occurrence)) {
        self.doc.occurrences.iter().filter(|o| o.name == name).for_each(f);
    }
    fn first_of(&self, component: u64) -> Option<&crate::Occurrence> {
        self.doc.occurrence_of(component)
    }
    fn reserved(&self) -> bool {
        self.doc.occurrences.iter().any(|o| o.name.contains('/') || o.name.contains("@occ["))
            || self.st.bodies.iter().any(|b| b.name.contains("@occ["))
    }
    fn has_body(&self, name: &str) -> bool {
        self.st.body(name).is_some()
    }
}

impl NameLookup for WorldNames<'_> {
    fn occurrence(&self, id: u64) -> Option<&crate::Occurrence> {
        self.by_id.get(&id).copied()
    }
    fn each_named(&self, name: &str, f: &mut dyn FnMut(&crate::Occurrence)) {
        self.by_name.get(name).into_iter().flatten().copied().for_each(f);
    }
    fn first_of(&self, component: u64) -> Option<&crate::Occurrence> {
        self.first_of.get(&component).copied()
    }
    fn reserved(&self) -> bool {
        self.reserved
    }
    fn has_body(&self, name: &str) -> bool {
        self.bodies.contains(name)
    }
}

/// `Pin (Part:2)`: the body `source` with the names of the occurrences it is placed through.
fn labelled_name(source: &str, names: &[&str]) -> String {
    format!("{source} ({})", names.join("/"))
}

/// The world name of the body `source` of `component` placed through `path` (see
/// [`Document::world_body_name`]).
fn placed_name(l: &impl NameLookup, source: &str, component: u64, path: &[u64]) -> String {
    // The occurrence path of the component's first placement ([`Document::first_path`]).
    let mut first = Vec::new();
    let mut c = component;
    for _ in 0..1000 {
        if c == 0 {
            break;
        }
        let Some(o) = l.first_of(c) else { break };
        first.insert(0, o.id);
        c = o.parent;
    }
    if path == first {
        return source.to_string();
    }
    let names: Vec<&str> = path.iter().filter_map(|id| l.occurrence(*id)).map(|o| o.name.as_str()).collect();
    let candidate = labelled_name(source, &names);
    let mut counts = std::collections::BTreeMap::from([(0, 1usize)]);
    for name in &names {
        let mut next = std::collections::BTreeMap::<u64, usize>::new();
        l.each_named(name, &mut |o| {
            if let Some(count) = counts.get(&o.parent) {
                let n = next.entry(o.component).or_default();
                *n = (*n + count).min(2);
            }
        });
        counts = next;
    }
    let ambiguous = counts.get(&component).copied().unwrap_or(0) > 1;
    // Slash and reserved-marker names could alias concatenated labels or fallback keys.
    if !ambiguous && !l.reserved() && !l.has_body(&candidate) {
        return candidate;
    }
    let ids = path.iter().map(u64::to_string).collect::<Vec<_>>().join("/");
    let encoded = serde_json::to_string(source).unwrap_or_else(|_| source.to_string());
    let mut key = format!("{encoded}@occ[{ids}]");
    while l.has_body(&key) {
        key.push('#');
    }
    key
}
