//! A weld bead's section (#15129, the welds epic): the circular arc through the two rails at
//! sagitta `h` over the chord between them. `h > 0` is a convex bead (the arc bulges away from
//! the edge), `h < 0` a concave one (it dips towards the edge); `h = 0` is the flat bead, the
//! chord itself (the chamfer's section). The rails sit at the chamfer's setbacks: a bead is a chamfer's sizes
//! ([`ChamferDefinition`]) and its sagitta.
//!
//! In the plane square to the edge, the supports meet at the wedge angle `alpha`; the feet sit
//! at the setbacks `d_1`, `d_2` from the edge, so the chord between them is
//! `c = sqrt(d_1^2 + d_2^2 - 2 d_1 d_2 cos alpha)` and meets support i at the toe angle
//! `beta_i` of the triangle the edge and the feet make (`beta_1 + beta_2 = pi - alpha`).
//!
//! An arc at sagitta `h` over a chord `c` has radius `R = (c^2 / 4 + h^2) / (2 |h|)` and turns
//! through the central angle `Theta = 4 atan(2 |h| / c)`; it leaves the chord at each toe at
//! the angle `phi = Theta / 2`, so `|h| = (c / 2) tan(phi / 2)`. It stays clear of the faces
//! while:
//! - concave: `phi < beta_i` at both toes (past it the arc cuts into the face), so
//!   `|h| < (c / 2) tan(min(beta_i) / 2)`;
//! - convex: `phi < pi - beta_i` at both toes (past it the arc reaches the face beyond the toe),
//!   so `h < (c / 2) tan((pi - max(beta_i)) / 2)`. A convex arc may overhang its toes
//!   (`h > c / 2`, `phi > pi / 2`): it is refused only where it reaches the face.
//!
//! Both bounds are open: a sagitta at the bound touches the face. [`BeadDefinition::new`] refuses
//! a sagitta past its bound and names the bound ([`SagittaRefused`]).
//!
//! A face may instead be two arcs meeting on the chord's middle point ([`BeadFace::Halves`]),
//! each over its own half-chord at its own sagitta ([`half_rows`]) and bounded by the same law
//! at its own toe ([`half_sagitta_bound`]), by the other face's line ([`other_face_bound`]) and
//! by the half circle one piece can turn ([`half_bound`]).
//!
//! A bead need not run the whole edge: its spans ([`BeadSpan`]) say where along the edge it
//! runs, each from one fraction of the edge's length to another, closed at both ends by the
//! plane square to the edge (a planar cap). Several spans on one edge break the bead into
//! pieces, as an intermittent weld is.
//!
//! Not upstream (solidcore's, #15129). Deviations: none. No recursion.

use crate::error::blend::BlendFailure;
use crate::error::blend::NoRoomReason;
use crate::error::{Bound, Failure, Fit, FitMeasure, Result, SolidError};
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::math::PI;

use super::chamfer::{ChamferDefinition, ChamferSize};

const OP: &str = "surface::procedural_blend::bead";

/// A sagitta past the bound its side allows: the bound (mm, unsigned), an open one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SagittaRefused {
    /// The sagitta asked.
    pub asked: f64,
    /// The open bound on `|h|` on the asked side: every `|h|` below it builds, the bound
    /// itself does not.
    pub bound: f64,
}

/// A weld bead's sizes: the rails' setbacks (a chamfer's sizes) and the sagitta.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeadDefinition {
    /// The setbacks of the rails and the wedge they were converted at.
    pub chamfer: ChamferDefinition,
    /// The arc's height over the chord's middle (mm): `> 0` convex, `< 0` concave.
    pub sagitta: f64,
}

impl BeadDefinition {
    /// The bead of `chamfer`'s setbacks at sagitta `sagitta`, checked.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a sagitta that is not finite (0 is the flat bead); for a
    /// sagitta past its bound ([`BeadDefinition::check`]) the refusal
    /// [`NoRoomReason::BeadCutsFace`] with the largest sagitta below the open bound as its fit
    /// ([`FitMeasure::Sagitta`], a magnitude), so a retry at the fit builds.
    pub fn new(chamfer: ChamferDefinition, sagitta: f64) -> Result<Self> {
        if !sagitta.is_finite() {
            return Err(SolidError::invalid_input(OP, "a bead's sagitta is finite"));
        }
        let bead = Self { chamfer, sagitta };
        bead.check().map_err(|r| {
            // the float below the open bound; bits, not next_down, for the 1.85 MSRV
            let fit = if r.bound > 0.0 {
                f64::from_bits(r.bound.to_bits() - 1)
            } else {
                0.0
            };
            Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::BeadCutsFace))
                .with_fit(Fit::closed(fit, FitMeasure::Sagitta, Bound::AtMost, None))
                .into_error()
        })?;
        Ok(bead)
    }

    /// The chord between the rails.
    #[must_use]
    pub fn chord(&self) -> f64 {
        let [d1, d2] = self.chamfer.setbacks();
        (d1 * d1 + d2 * d2 - 2.0 * d1 * d2 * det::cos(self.chamfer.wedge))
            .max(0.0)
            .sqrt()
    }

    /// The toe angles `[beta_1, beta_2]` between the chord and supports 1 and 2.
    #[must_use]
    pub fn toe_angles(&self) -> [f64; 2] {
        let [d1, d2] = self.chamfer.setbacks();
        let (s, c) = det::sin_cos(self.chamfer.wedge);
        [
            det::atan2(d2 * s, d1 - d2 * c),
            det::atan2(d1 * s, d2 - d1 * c),
        ]
    }

    /// The open bound on `|h|` on the side of `sagitta`'s sign: concave below
    /// `(c / 2) tan(min(beta_i) / 2)`, convex below `(c / 2) tan((pi - max(beta_i)) / 2)`.
    #[must_use]
    pub fn bound(&self, sagitta: f64) -> f64 {
        sagitta_bound(self.chord(), self.toe_angles(), sagitta)
    }

    /// The open bound below which a convex bead does not overhang its toes: the arc leaves the
    /// chord at `phi` and the chord meets support i at `beta_i`, so it leans back over the face
    /// past the toe where `beta_i + phi > pi / 2`, `h > (c / 2) tan((pi / 2 - max(beta_i)) / 2)`
    /// (0 where a toe is already obtuse). The geometry allows such a bead up to [`Self::bound`];
    /// a blend that trims its faces at the rails takes the wrong side of a rail there (the
    /// weld's beads are built apart from the part and are not trimmed, so they are built).
    #[must_use]
    pub fn overhang_bound(&self) -> f64 {
        overhang_bound(self.chord(), self.toe_angles())
    }

    /// Whether the sagitta is inside its bound.
    ///
    /// # Errors
    ///
    /// [`SagittaRefused`] with the bound when it is not (a NaN bound refuses too).
    pub fn check(&self) -> core::result::Result<(), SagittaRefused> {
        let bound = self.bound(self.sagitta);
        if self.sagitta.abs() < bound {
            Ok(())
        } else {
            Err(SagittaRefused {
                asked: self.sagitta,
                bound,
            })
        }
    }

    /// The throat thickness `a` (ISO 2553's nominal throat; EN 1993-1-8's effective throat
    /// of a fillet weld): the distance from the root (the edge) to the weld's face, convexity
    /// excluded. For a chord or a convex bead it is the height of the triangle the root and the
    /// feet make, over the chord: `d_1 d_2 sin(alpha) / c`, whatever the legs. For a concave
    /// bead the face dips towards the root and the throat is the root's distance to the arc,
    /// `|root - centre| - R` where the circle's nearest point lies on the arc (the root over
    /// the chord between the feet: both toe angles under 90 degrees, as wherever the chamfer's
    /// offsets are positive), else the distance to the nearer foot.
    #[must_use]
    pub fn throat(&self) -> f64 {
        let [d1, _] = self.chamfer.setbacks();
        let c = self.chord();
        let height = triangle_height(self.chamfer.setbacks(), self.chamfer.wedge, c);
        if self.sagitta >= 0.0 {
            return height;
        }
        // the chord along x with its middle at 0, the root above it at (p, height)
        let [b1, _] = self.toe_angles();
        let p = -c / 2.0 + d1 * det::cos(b1);
        concave_reach(c, self.sagitta, p, height).unwrap_or(height)
    }

    /// The bead's section area in the plane square to the edge: the triangle the edge and the
    /// feet make, plus the circular segment between arc and chord (convex) or less it
    /// (concave).
    #[must_use]
    pub fn section_area(&self) -> f64 {
        let [d1, d2] = self.chamfer.setbacks();
        let triangle = 0.5 * d1 * d2 * det::sin(self.chamfer.wedge);
        triangle + self.sagitta.signum() * segment(self.chord(), self.sagitta)
    }
}

/// The circular segment between `chord` and its arc at `sagitta` (unsigned; 0 for no arc).
fn segment(chord: f64, sagitta: f64) -> f64 {
    let arc = BeadArc::radius_and_turn(chord, sagitta);
    arc.map_or(0.0, |(r, turn)| 0.5 * r * r * (turn - det::sin(turn)))
}

/// The root's distance to the concave arc at `sagitta` over `chord`, the chord along x with its
/// middle at 0 and the root over it at `(p, height)`; `None` where there is no arc
/// ([`BeadArc::radius_and_turn`]).
fn concave_reach(chord: f64, sagitta: f64, p: f64, height: f64) -> Option<f64> {
    let (radius, _) = BeadArc::radius_and_turn(chord, sagitta)?;
    // the circle's centre below the chord, `radius - |h|` from it
    let h = sagitta.abs();
    let below = radius - h;
    let up = height + below;
    let reach = (p * p + up * up).sqrt();
    // the circle's nearest point to the root, `radius` from the centre towards it, lies on
    // the arc (over the chord) unless the root lies past a foot (an obtuse toe); then the
    // arc's nearest point is the nearer foot
    if reach > 0.0 && -below + radius * up / reach < 0.0 {
        let foot = |x: f64| ((p - x) * (p - x) + height * height).sqrt();
        return Some(foot(-chord / 2.0).min(foot(chord / 2.0)));
    }
    // `reach - radius` without subtracting two near-equal lengths (a shallow sagitta):
    // `reach^2 - radius^2 = p^2 + (height - h) (height - h + 2 radius)`
    Some((p * p + (height - h) * (height - h + 2.0 * radius)) / (reach + radius))
}

/// A bead's face between the feet: one arc over the whole chord, or two that meet on the
/// chord's middle point, each over its own half-chord at its own sagitta (`> 0` convex, `< 0`
/// concave, 0 a straight half). The halves need not be tangent where they meet; a kink there is
/// allowed. The first half runs from foot 1, the second to foot 2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BeadFace {
    /// One arc at this sagitta over the chord ([`BeadDefinition::sagitta`]).
    Arc(f64),
    /// Two arcs at these sagittas over the half-chords, foot 1's first ([`half_rows`]).
    Halves([f64; 2]),
}

impl BeadFace {
    /// Every sagitta the face has (an arc's twice).
    fn sagittas(self) -> [f64; 2] {
        match self {
            Self::Arc(s) => [s, s],
            Self::Halves(s) => s,
        }
    }

    /// Whether every sagitta is 0: the face is the chord.
    #[must_use]
    pub fn is_flat(self) -> bool {
        self.sagittas().iter().all(|&s| s == 0.0)
    }

    /// The face with every sagitta times `k` (a bead's ramp shrinking it towards a tip).
    #[must_use]
    pub fn scaled(self, k: f64) -> Self {
        match self {
            Self::Arc(s) => Self::Arc(s * k),
            Self::Halves([a, b]) => Self::Halves([a * k, b * k]),
        }
    }

    /// Whether some part of the face is concave (a negative sagitta).
    #[must_use]
    pub fn any_concave(self) -> bool {
        self.sagittas().iter().any(|&s| s < 0.0)
    }

    /// Whether some part of the face is convex (a positive sagitta).
    #[must_use]
    pub fn any_convex(self) -> bool {
        self.sagittas().iter().any(|&s| s > 0.0)
    }

    /// Whether every sagitta is finite.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a sagitta that is not finite.
    pub fn check(self) -> Result<()> {
        if self.sagittas().iter().all(|s| s.is_finite()) {
            Ok(())
        } else {
            Err(SolidError::invalid_input(
                OP,
                "a bead's sagittas are finite",
            ))
        }
    }
}

impl From<f64> for BeadFace {
    /// One arc at the sagitta (what a bead's lone `sagitta` has always been).
    fn from(sagitta: f64) -> Self {
        Self::Arc(sagitta)
    }
}

/// The least weight a half's rational quadratic piece takes ([`half_rows`]): its weight is
/// `cos(turn / 2)`, which falls to 0 as the half nears a half circle, where its corner runs off
/// to infinity and its net no longer builds (a retry at a sagitta a millionth below the half
/// circle was refused, one a thousandth below built). A numeric robustness limit, not an
/// engineering value: it keeps a half's turn at most `2 acos(0.05)`, about 174 degrees, so its
/// sagitta at most `sqrt(0.95 / 1.05)`, about 0.951, of the half circle's
/// ([`half_circle_bound`]), and every fit a refusal names builds.
pub const MIN_HALF_WEIGHT: f64 = 0.05;
// a kernel reason is a static string, so `half_rows`' refusal words the floor as a literal:
// this keeps the two the same
const _: () = assert!(
    MIN_HALF_WEIGHT.to_bits() == 0.05_f64.to_bits(),
    "half_rows' refusal says 0.05: change its words with MIN_HALF_WEIGHT"
);

/// The rounding [`half_rows`] allows below [`MIN_HALF_WEIGHT`]: a sagitta just under
/// [`half_circle_bound`] (a named fit) has its weight at the floor to within rounding.
pub(crate) const HALF_WEIGHT_ROUNDING: f64 = 1e-9;

/// The open bound on one half's sagitta over `half_chord` from its one piece
/// ([`MIN_HALF_WEIGHT`]): the weight `(1 - x^2) / (1 + x^2)`, `x = 2 |h| / l`, is the floor `w`
/// at `|h| = (l / 2) sqrt((1 - w) / (1 + w))`, a little under the half circle `l / 2`.
#[must_use]
pub fn half_circle_bound(half_chord: f64) -> f64 {
    half_chord / 2.0 * ((1.0 - MIN_HALF_WEIGHT) / (1.0 + MIN_HALF_WEIGHT)).sqrt()
}

/// `(1 + sqrt 2)^2 = 3 + 2 sqrt 2`, the factor in [`other_face_bound`].
const OTHER_FACE: f64 = 5.828_427_124_746_19;

/// The open bound on one half's sagitta over `half_chord` that keeps it on the bead's side of
/// the other face's line: the line through the root and the other foot, which meets the chord at
/// that foot at the angle `other_toe` (half `i` runs from foot `i` to the chord's middle, foot
/// `j` lies past the middle on the chord). A concave half dips towards the root, towards that
/// line; the circle through its ends first reaches the line on the half's own arc at
/// `|h| = (1 + sqrt 2)^2 (l / 2) tan(gamma / 2)`, `l` the half-chord and `gamma` the angle
/// (the larger root of `h^2 - 3 l tan(gamma / 2) h + (l / 2)^2 tan^2(gamma / 2) = 0`, the
/// circle tangent to the line; at the smaller root the circle touches it off the half's arc).
/// A convex half bulges away from the root, towards the line's part beyond the other foot,
/// which meets the chord there at `pi - gamma`: the same law at that angle. It is above the
/// half circle for a concave half where `gamma` is over about 19.5 degrees, and for a convex
/// one where it is under about 160.5 ([`half_bound`] takes the least).
#[must_use]
pub fn other_face_bound(half_chord: f64, other_toe: f64, sagitta: f64) -> f64 {
    let angle = if sagitta < 0.0 {
        other_toe
    } else {
        PI - other_toe
    };
    OTHER_FACE * half_chord / 2.0 * det::tan(angle / 2.0)
}

/// The open bound on one half's sagitta: the least of `own` (the bound at its own toe, as the
/// caller's law reads it: [`half_sagitta_bound`] between two planes), the other face's
/// ([`other_face_bound`], `other_toe` the angle at the other foot between the chord and the
/// line to the root) and its one piece's ([`half_circle_bound`], a little under the half
/// circle, [`MIN_HALF_WEIGHT`]). NaN where any of them is.
#[must_use]
pub fn half_bound(own: f64, half_chord: f64, other_toe: f64, sagitta: f64) -> f64 {
    let bounds = [
        own,
        other_face_bound(half_chord, other_toe, sagitta),
        half_circle_bound(half_chord),
    ];
    bounds.into_iter().fold(f64::INFINITY, |least, b| {
        if least.is_nan() || b.is_nan() {
            f64::NAN
        } else {
            least.min(b)
        }
    })
}

/// The face of two halves from foot `f1` to foot `f2` as two rational quadratic Bezier pieces
/// meeting on the chord's middle `m`: control points `[f1, c1, m, c2, f2]` and weights `[1, w1,
/// 1, w2, 1]`. Each piece is the exact arc over its half-chord at its own sagitta, on the side
/// `convex` gives for a positive one ([`BeadArc::new`] for that half): its corner where the
/// half-arc's end tangents meet, `2 h / (1 - x^2)` off the half-chord's middle (`x = 2 |h| /
/// l`, `l` the half-chord), its weight `(1 - x^2) / (1 + x^2)` (`cos(turn / 2)`), as each piece
/// of [`BeadArc::rows`] is. A half at 0 is the straight piece: its corner the half-chord's
/// middle, its weight 1.
///
/// # Errors
///
/// `InvalidInput` for a sagitta that is not finite, feet that coincide, a `convex` along the
/// chord or the edge (flat halves too), or a half whose weight is below [`MIN_HALF_WEIGHT`]
/// (less rounding): one that turns near a half circle (its sagitta past [`half_circle_bound`]),
/// whose one piece's corner runs off to infinity.
pub fn half_rows(
    f1: Point3,
    f2: Point3,
    along: Vec3,
    convex: Vec3,
    sagittas: [f64; 2],
) -> Result<([Point3; 5], [f64; 5])> {
    BeadFace::Halves(sagittas).check()?;
    let chord = (f2 - f1).length();
    if !(chord.is_finite() && chord > 0.0) {
        return Err(SolidError::invalid_input(OP, "a bead's feet are apart"));
    }
    // the section's plane and its convex side, whether or not a half bends
    let c = (f2 - f1).unitize()?;
    let n = along.unitize()?;
    let toward = (convex - c * convex.dot(c) - n * convex.dot(n)).unitize()?;
    let m = f1 + (f2 - f1) * 0.5;
    // with `x = 2 |h| / l` over the half-chord `l`, the end tangents leave the chord at
    // `2 atan(x)`: they meet `2 h / (1 - x^2)` off the half-chord's middle, and the weight is
    // `(1 - x^2) / (1 + x^2)`; read off the middle, not the circle's centre, so a shallow half's
    // corner is not the difference of two large lengths (`arc_rows_at`'s form)
    let half = chord / 2.0;
    let piece = |a: Point3, b: Point3, sagitta: f64| -> Result<(Point3, f64)> {
        let x = 2.0 * sagitta / half;
        let (under, over) = (1.0 - x * x, 1.0 + x * x);
        let w = under / over;
        if !(w.is_finite() && w >= MIN_HALF_WEIGHT - HALF_WEIGHT_ROUNDING) {
            return Err(SolidError::invalid_input(
                OP,
                "a bead's half stops short of a half circle (its piece's weight at least 0.05)",
            ));
        }
        Ok((a + (b - a) * 0.5 + toward * (2.0 * sagitta / under), w))
    };
    let (c1, w1) = piece(f1, m, sagittas[0])?;
    let (c2, w2) = piece(m, f2, sagittas[1])?;
    Ok(([f1, c1, m, c2, f2], [1.0, w1, 1.0, w2, 1.0]))
}

/// The open bound on one half's sagitta over `half_chord`, the half meeting its face at the toe
/// angle `toe` (half `i` takes toe `i`; the chord's middle touches no face): concave `(c / 2)
/// tan(toe / 2)`, convex `(c / 2) tan((pi - toe) / 2)`, [`sagitta_bound`]'s law on the half.
#[must_use]
pub fn half_sagitta_bound(half_chord: f64, toe: f64, sagitta: f64) -> f64 {
    sagitta_bound(half_chord, [toe, toe], sagitta)
}

/// The open bound on half `half`'s sagitta (0 the first, from foot 1; 1 the second) on the side
/// of `sagitta`, for the bead of `chamfer`'s setbacks between two planes: [`half_bound`] at the
/// flat bead's toes, the half's own toe for [`half_sagitta_bound`] and the other foot's for
/// [`other_face_bound`] (the line to the root is the other face there). The closed form a bead
/// on a straight edge between two planes is bounded by.
#[must_use]
pub fn planar_half_bound(chamfer: &ChamferDefinition, half: usize, sagitta: f64) -> f64 {
    let flat = BeadDefinition {
        chamfer: *chamfer,
        sagitta: 0.0,
    };
    let (l, [t1, t2]) = (flat.chord() / 2.0, flat.toe_angles());
    let (own, other) = if half == 0 { (t1, t2) } else { (t2, t1) };
    half_bound(half_sagitta_bound(l, own, sagitta), l, other, sagitta)
}

/// The throat of the bead of `chamfer`'s setbacks with the face `face` (the distance from the
/// root to the face, convexity excluded): an arc's is [`BeadDefinition::throat`]; two halves'
/// is the triangle's height over the chord, less how far a concave half comes nearer the root
/// than the chord does (the root's distance to that half-arc, its nearest point clamped to the
/// half's ends). A convex half counts as its chord (convexity excluded, as an arc's). The face
/// is not checked here: a caller validates it first ([`BeadFace::check`]).
#[must_use]
pub fn throat_of(chamfer: &ChamferDefinition, face: BeadFace) -> f64 {
    let sagittas = match face {
        BeadFace::Arc(sagitta) => {
            return BeadDefinition {
                chamfer: *chamfer,
                sagitta,
            }
            .throat()
        }
        BeadFace::Halves(s) => s,
    };
    let flat = BeadDefinition {
        chamfer: *chamfer,
        sagitta: 0.0,
    };
    let c = flat.chord();
    let height = flat.throat();
    // as in [`BeadDefinition::throat`]: the chord along x with its middle at 0, foot 1 at
    // `-c / 2`, the root at (p, height); half 1's middle at `-c / 4`, half 2's at `c / 4`
    let [d1, _] = chamfer.setbacks();
    let [b1, _] = flat.toe_angles();
    let p = -c / 2.0 + d1 * det::cos(b1);
    let mut throat = height;
    for (sagitta, middle) in [(sagittas[0], -c / 4.0), (sagittas[1], c / 4.0)] {
        if sagitta < 0.0 {
            if let Some(reach) = concave_reach(c / 2.0, sagitta, p - middle, height) {
                throat = throat.min(reach);
            }
        }
    }
    throat
}

/// The section area of the bead of `chamfer`'s setbacks with the face `face`: an arc's is
/// [`BeadDefinition::section_area`]; two halves' the triangle plus each half's circular segment
/// over its half-chord (convex) or less it (concave). The face is not checked here: a caller
/// validates it first ([`BeadFace::check`]).
#[must_use]
pub fn section_area_of(chamfer: &ChamferDefinition, face: BeadFace) -> f64 {
    let sagittas = match face {
        BeadFace::Arc(sagitta) => {
            return BeadDefinition {
                chamfer: *chamfer,
                sagitta,
            }
            .section_area()
        }
        BeadFace::Halves(s) => s,
    };
    let flat = BeadDefinition {
        chamfer: *chamfer,
        sagitta: 0.0,
    };
    let half = flat.chord() / 2.0;
    sagittas.iter().fold(flat.section_area(), |area, &s| {
        area + s.signum() * segment(half, s)
    })
}

/// The equal legs that give a bead with the face `face` the throat `throat` at `wedge`
/// ([`throat_of`]'s inverse for equal legs): an arc's are [`equal_legs_for_throat`]; two
/// halves' are found by bisection (at most 100 steps) between `throat` (a throat is at most its
/// legs) and twice the legs whose triangle alone would be the throat plus the deepest concave
/// half's dip (no half comes nearer the root than its sagitta).
///
/// # Errors
///
/// `InvalidInput` for a sagitta, throat or wedge that is not finite, a throat that is not
/// positive or a wedge outside `(0, pi)`; for two halves, legs that do not bracket the throat.
pub fn legs_for_throat(throat: f64, wedge: f64, face: BeadFace) -> Result<f64> {
    face.check()?;
    if !(throat.is_finite() && throat > 0.0 && wedge.is_finite() && wedge > 0.0 && wedge < PI) {
        return Err(SolidError::invalid_input(
            OP,
            "a bead's throat is finite and positive, its wedge between 0 and pi",
        ));
    }
    let sagittas = match face {
        BeadFace::Arc(sagitta) => return Ok(equal_legs_for_throat(throat, wedge, sagitta)),
        BeadFace::Halves(s) => s,
    };
    let at = |z: f64| -> Result<f64> {
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([z; 2]), wedge)?;
        Ok(throat_of(&chamfer, face))
    };
    let dip = -sagittas[0].min(sagittas[1]).min(0.0);
    let mut lo = throat;
    let mut hi = 2.0 * (throat + dip) / det::cos(wedge / 2.0);
    if !(at(lo)? <= throat && at(hi)? >= throat) {
        return Err(SolidError::invalid_input(
            OP,
            "a bead's equal legs for its throat lie between the throat and its legs past the dip",
        ));
    }
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        if at(mid)? < throat {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(0.5 * (lo + hi))
}

/// The height a concave half `half` (0 or 1) of the face `halves` takes, refused with the fit
/// `fit` (a magnitude) at the equal legs [`legs_for_throat`] gives each of `throats` (a throat and
/// its wedge) for `halves`, once that fit is applied at the same throats: its dip grows each
/// throat's legs, so a shallower half shrinks them and its bound with them. The bound taken as
/// growing with the legs in proportion (exact between two planes, where it is a length of the
/// section), it is the largest `h <= fit` with `h <= fit z(h) / z(halves)` on every throat (by
/// bisection, at most 100 steps), times `1 - 1e-9` for the rounding of the bound read at other
/// legs. `None` where no such `h` is above 0, or the legs are not found.
#[must_use]
pub fn half_fit_at_throats(
    halves: [f64; 2],
    half: usize,
    fit: f64,
    throats: &[(f64, f64)],
) -> Option<f64> {
    let with = |h: f64| {
        let mut s = halves;
        if let Some(s) = s.get_mut(half) {
            *s = -h;
        }
        BeadFace::Halves(s)
    };
    let legs = |face: BeadFace| -> Option<Vec<f64>> {
        throats
            .iter()
            .map(|&(a, wedge)| legs_for_throat(a, wedge, face).ok())
            .collect()
    };
    let from = legs(BeadFace::Halves(halves))?;
    // whether `h` is within the fit, grown or shrunk with every throat's legs
    let within = |h: f64| -> bool {
        let Some(to) = legs(with(h)) else {
            return false;
        };
        let ratio = from
            .iter()
            .zip(&to)
            .map(|(z0, z)| z / z0)
            .fold(f64::INFINITY, f64::min);
        ratio.is_finite() && ratio > 0.0 && h <= fit * ratio
    };
    if !(fit.is_finite() && fit > 0.0) {
        return None;
    }
    let (mut lo, mut hi) = (0.0, fit);
    if within(hi) {
        lo = hi;
    } else {
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if mid <= lo || mid >= hi {
                break;
            }
            if within(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
    }
    let h = lo * (1.0 - 1e-9);
    (h > 0.0).then_some(h)
}

/// One section's arc: its circle's centre and radius, the unit axes `x` (from the centre to
/// the first foot) and `y` (square to it in the section's plane, towards the arc), and the
/// angle it turns through from `x` towards `y` to the second foot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeadArc {
    /// The circle's centre.
    pub centre: Point3,
    /// The circle's radius, `(c^2 / 4 + h^2) / (2 |h|)`.
    pub radius: f64,
    /// The unit vector from the centre to the first foot.
    pub x: Vec3,
    /// The unit vector square to `x` in the section's plane, towards the arc's apex.
    pub y: Vec3,
    /// The central angle from the first foot to the second, `4 atan(2 |h| / c)`.
    pub turn: f64,
}

impl BeadArc {
    /// The radius and central angle of the arc at `sagitta` over `chord`; `None` for a chord
    /// or sagitta that is 0 or not finite, or a radius or angle that is not finite.
    #[must_use]
    pub fn radius_and_turn(chord: f64, sagitta: f64) -> Option<(f64, f64)> {
        let h = sagitta.abs();
        if !(chord.is_finite() && chord > 0.0 && h.is_finite() && h > 0.0) {
            return None;
        }
        let radius = (chord * chord / 4.0 + h * h) / (2.0 * h);
        let turn = 4.0 * det::atan(2.0 * h / chord);
        (radius.is_finite() && turn.is_finite()).then_some((radius, turn))
    }

    /// The arc from foot `f1` to foot `f2` at `sagitta`, bulging along `convex` for a positive
    /// sagitta: `convex` is any vector in the section's plane on the convex side of the chord
    /// (away from the edge), `along` the edge's direction (the plane's normal).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for feet that coincide, a sagitta of 0, or a `convex` along the chord or
    /// the edge.
    pub fn new(f1: Point3, f2: Point3, along: Vec3, convex: Vec3, sagitta: f64) -> Result<Self> {
        let chord = f2 - f1;
        let (radius, turn) = Self::radius_and_turn(chord.length(), sagitta)
            .ok_or_else(|| SolidError::invalid_input(OP, "a bead's chord and sagitta"))?;
        let c = chord.unitize()?;
        let n = along.unitize()?;
        // the convex side, square to the chord and the edge
        let side = convex - c * convex.dot(c) - n * convex.dot(n);
        let toward = side.unitize()?;
        let middle = f1 + chord * 0.5;
        let apex = middle + toward * sagitta;
        let centre = apex - toward * (sagitta.signum() * radius);
        let x = (f1 - centre).unitize()?;
        let to_apex = apex - centre;
        let y = (to_apex - x * to_apex.dot(x)).unitize()?;
        Ok(Self {
            centre,
            radius,
            x,
            y,
            turn,
        })
    }

    /// The point at angle `t` from `x` towards `y`.
    #[must_use]
    pub fn point(&self, t: f64) -> Point3 {
        let (s, c) = det::sin_cos(t);
        self.centre + self.x * (self.radius * c) + self.y * (self.radius * s)
    }

    /// The unit tangent at angle `t`, the way the arc runs (from the first foot to the second).
    #[must_use]
    pub fn tangent(&self, t: f64) -> Vec3 {
        let (s, c) = det::sin_cos(t);
        self.y * c - self.x * s
    }

    /// The arc as two rational quadratic Bezier pieces, first foot to apex to second foot:
    /// control points `[foot, corner, apex, corner, foot]` and weights `[1, w, 1, w, 1]`, `w =
    /// cos(turn / 4)`, each corner where the arc's tangents at its piece's ends meet (at
    /// `radius / w` from the centre). Exact: a rational quadratic piece is a circular arc of
    /// any turn under `pi`, and each piece turns half the arc's (under `pi`, as the whole arc
    /// turns under `2 pi`).
    #[must_use]
    pub fn rows(&self) -> ([Point3; 5], [f64; 5]) {
        let half = self.turn / 2.0;
        let w = det::cos(half / 2.0);
        let corner = |t: f64| {
            let (s, c) = det::sin_cos(t);
            self.centre + (self.x * c + self.y * s) * (self.radius / w)
        };
        (
            [
                self.point(0.0),
                corner(half / 2.0),
                self.point(half),
                corner(1.5 * half),
                self.point(self.turn),
            ],
            [1.0, w, 1.0, w, 1.0],
        )
    }
}

/// The height of the triangle the root and the feet at `setbacks` make at `wedge`, over the
/// chord `chord` between the feet: `d_1 d_2 sin(alpha) / c` (twice its area over its base).
fn triangle_height(setbacks: [f64; 2], wedge: f64, chord: f64) -> f64 {
    setbacks[0] * setbacks[1] * det::sin(wedge) / chord
}

/// The equal legs `z` that give a bead the throat `a` at `wedge` and `sagitta`: `z = a /
/// cos(alpha / 2)` for a chord or a convex bead (at 90 degrees `z = a sqrt 2`), `(a + |h|) /
/// cos(alpha / 2)` for a concave one (its face dips `|h|` towards the root along the
/// bisector). The inverse of [`BeadDefinition::throat`] for equal legs.
#[must_use]
pub fn equal_legs_for_throat(throat: f64, wedge: f64, sagitta: f64) -> f64 {
    let dip = if sagitta < 0.0 { sagitta.abs() } else { 0.0 };
    (throat + dip) / det::cos(wedge / 2.0)
}

/// The sagitta's open bound over `chord` with the toe angles `toes` ([`BeadDefinition::bound`]
/// for the sign of `sagitta`): concave `(c / 2) tan(min(beta_i) / 2)`, convex `(c / 2)
/// tan((pi - max(beta_i)) / 2)`.
#[must_use]
pub fn sagitta_bound(chord: f64, toes: [f64; 2], sagitta: f64) -> f64 {
    let [b1, b2] = toes;
    let half = chord / 2.0;
    if sagitta < 0.0 {
        half * det::tan(b1.min(b2) / 2.0)
    } else {
        half * det::tan((PI - b1.max(b2)) / 2.0)
    }
}

/// The convex sagitta at which the arc over `chord` leaves its steeper toe square to the face
/// ([`BeadDefinition::overhang_bound`]): `(c / 2) tan((pi / 2 - max(beta_i)) / 2)`, 0 where a
/// toe angle is already square or past it.
#[must_use]
pub fn overhang_bound(chord: f64, toes: [f64; 2]) -> f64 {
    let [b1, b2] = toes;
    let lean = (PI / 2.0 - b1.max(b2)).max(0.0);
    chord / 2.0 * det::tan(lean / 2.0)
}

/// Where along its edge a bead runs: from `from` to `to`, fractions of the edge's length from
/// its start (`0 <= from < to <= 1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeadSpan {
    /// Where the bead starts.
    pub from: f64,
    /// Where it stops.
    pub to: f64,
}

impl BeadSpan {
    /// The whole edge.
    pub const WHOLE: Self = Self { from: 0.0, to: 1.0 };

    /// The span from `from` to `to`, checked.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an end that is not finite, outside `[0, 1]`, or a span of no length
    /// (`from >= to`).
    pub fn new(from: f64, to: f64) -> Result<Self> {
        if !(from.is_finite() && to.is_finite() && 0.0 <= from && from < to && to <= 1.0) {
            return Err(SolidError::invalid_input(
                OP,
                "a bead's span runs from 0 to 1 along its edge, its start before its end",
            ));
        }
        Ok(Self { from, to })
    }

    /// The span's share of the edge.
    #[must_use]
    pub fn share(&self) -> f64 {
        self.to - self.from
    }

    /// Spans along one edge, checked: each valid, in order along the edge, none overlapping
    /// the next. Two that meet end to start are one span: apart, each would end in its own
    /// cap on the same section.
    ///
    /// # Errors
    ///
    /// Those of [`Self::new`]; `InvalidInput` for no span, or spans out of order or
    /// overlapping.
    pub fn along(spans: &[(f64, f64)]) -> Result<Vec<Self>> {
        if spans.is_empty() {
            return Err(SolidError::invalid_input(
                OP,
                "a bead has at least one span",
            ));
        }
        let mut out: Vec<Self> = Vec::new();
        for &(from, to) in spans {
            let span = Self::new(from, to)?;
            if out.last().is_some_and(|last| span.from < last.to) {
                return Err(SolidError::invalid_input(
                    OP,
                    "a bead's spans are in order along the edge and do not overlap",
                ));
            }
            if let Some(last) = out.last_mut().filter(|last| last.to == span.from) {
                last.to = span.to;
            } else {
                out.push(span);
            }
        }
        Ok(out)
    }
}
