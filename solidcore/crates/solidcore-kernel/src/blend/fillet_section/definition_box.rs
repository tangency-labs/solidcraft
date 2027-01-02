//! A face that is a blend by its definition, enclosed over a box of its `(u, v)` for the
//! certificate of a blend on it (not upstream): its feet over the box's s by
//! Krawczyk's operator on the faces under them (every polynomial piece the feet's box
//! covers, hulled), then its arc in rounded interval arithmetic, in the centred form where
//! one order more is held. The blend certificate reads a constant-radius circular section
//! between NURBS faces. The volume enclosure also reads circular sections with a single
//! linear radius span and constant-radius G^n sections with a fixed or the equal area
//! thumbweight.
//!
//! Not in the pinned upstream: the SolidCraft fork's `source/SMLib/src/SmFilletSection.cpp`
//! (tangency-labs/smlib@c5b6bb7, smlib#101, merged at 852dd8c). A round of one radius
//! is built on such a face as its definition (WR-714), the inner one too.
//!
//! | Rust                                  | Fork (`SmFilletSection.cpp`)                     |
//! |---------------------------------------|--------------------------------------------------|
//! | [`DefPiece`]                          | `sm_GnDefPiece`                                  |
//! | [`GnDefFace`], [`GnDefs`]             | `sm_GnDefFace`, `sm_GnDefs`                      |
//! | [`definition_enclosable`]             | `sm_DefinitionEnclosable`                        |
//! | [`gn_def_face_of`]                    | `sm_GnDefFaceOf`                                 |
//! | `def_piece_at` (private)              | `sm_DefPieceAt`                                  |
//! | [`bern_taylor_over`]                  | `sm_BernTaylorOver`                              |
//! | [`definition_partials_naive`]         | `sm_DefinitionPartialsNaive`                     |
//! | [`definition_partials_over_box`]      | `sm_DefinitionPartialsOverBox`                   |
//! | [`definition_partials_tm`]            | none (the feet's Taylor models, not the fork's)  |
//!
//! Deviations:
//! - **Ownership.** `sm_GnDefFace` points at the definition and its supports; here they
//!   are borrowed for the certificate's lifetime. Its pieces' cache is a `Vec` grown to
//!   the net's knot count on first use, as the fork's.
//! - **Out-params.** Every function returns its results; `SM_ERR` is
//!   [`SolidError::sm_err`], which the certificate takes as nothing proved.
//! - **Bounds.** The enclosure of the inner definition's feet takes no definition of its
//!   own (its supports are NURBS faces), so the nesting is one deep.
//! - **Pieces (#2570).** The fork takes, over every box, the faces' and the leader's
//!   polynomial pieces at the station in the middle of the net's piece the box is in,
//!   continued: the surfaces only where the net has a station wherever a foot crosses a
//!   knot line or the leader's knot, which a net with knots removed, refitted or edited
//!   does not, and a box past a station continues the pieces across it. Here every box
//!   is cut at the leader's knots it crosses, and its feet's box at the faces' knot lines,
//!   each part enclosed on its own pieces (exact there) and the hull taken: the
//!   definition piecewise, whatever the net. A part whose feet cross a knot line takes
//!   the direct enclosure, not the centred form. The net's piece only seeds the feet,
//!   except where a part's feet's box crosses a face's knot line below `C^2` at order 2 or
//!   more and is not proved there (T-4812, a support's tangent extension seam): that part
//!   takes the face's piece at the net's piece's middle station, continued, the fork's
//!   reading, on the station invariant (`on_the_held_pieces`).

use super::certificate::{
    every_crossing_face_held, feet_cross_a_knot, gn_enclose_on_held_pieces, gn_enclose_over_using,
    gn_w_root, is_foot_past_domain_end, knot_cuts, law_series, no_part_of_the_box,
    onto_leader_ends, partials_hull, Enclosure, EndContinuation, GnLaw, NurbsCurve, SpanAt,
};
use super::definition::{t2_pow, tv_dot, T2Of, TvOf};
use super::feet_tm::Ft;
use super::form::{gn_form, gn_form_t, GnSectionForm};
use super::interval::{cmax, cmin, Ivl};
use super::section::{gn_equal_area_w, GN_MAX_ORDER, GN_THUMBWEIGHT_EQUAL_AREA};
use super::series::{Trunc, VSer, MAX_S, V3};
use super::station::{
    as_b_spline, gn_solve_station_with, knot, smax, Nurbs, Partials, StationOptions,
};
use super::tay::{gn_half_angle, gn_invert, gn_target, gn_wedge_cos, GnAreaCells, Tay, TAY};
use crate::error::blend::{BlendFailure, SectionLimit, SectionProof};
use crate::error::{Failure, Result, SolidError};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::NOW;
use crate::surface::procedural_blend::{ProceduralBlend, PROCEDURAL_BLEND_TYPE};
use crate::surface::surface::{Surface, SurfaceKind};
use std::sync::Arc;

/// The operation this module's failures name.
pub const OP: &str = "blend::fillet_section::definition_box";

/// `sm_T2Of<sm_Ivl>`: a series in `(sigma, dt)` enclosed.
type T2 = T2Of<Ivl>;

/// `sm_TVT<sm_Ivl>`.
type Tv = TvOf<Ivl>;

/// `sm_GnDefPiece`: the station at the middle of one piece of a definition's net along s,
/// solved once: the feet's guesses over the piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DefPiece {
    /// `lState`: 0 not solved yet, 1 solved, -1 the station did not solve.
    state: i8,
    /// `dS`: the piece's middle.
    s: f64,
    /// `ax`: the feet there, their first s-derivatives and second over 2.
    ax: [[f64; 4]; 3],
}

impl DefPiece {
    /// Not solved yet.
    const NONE: Self = Self {
        state: 0,
        s: 0.0,
        ax: [[0.0; 4]; 3],
    };
}

/// Cache key for [`partials_on`]'s `s`-only feet enclosure (`t`-independent).
type EnclosureKey = (usize, u64, u64, usize, usize, usize);

/// Cached proved feet enclosure for one `(kk, s, leader, feet_order, use_lk)` query.
#[derive(Clone, Debug)]
struct CachedEnclosure {
    key: EnclosureKey,
    enclosure: Arc<Enclosure>,
    crossed: bool,
    held: bool,
}

/// Maximum number of recent `s`-only enclosures memoized per [`GnDefFace`].
const ENCLOSURE_CACHE_CAP: usize = 8;

/// `sm_GnDefFace`: a face that is a blend by its definition, for the certificate of a
/// blend on it: its definition's partials over a box of its `(u, v)` enclosed
/// ([`definition_partials_over_box`]), on the faces it rolls on.
#[derive(Clone, Debug)]
pub struct GnDefFace<'a> {
    /// `pDef`.
    def: &'a ProceduralBlend,
    /// `apSup`: the faces it rolls on.
    sup: [&'a Surface; 2],
    /// `asSup`: their NURBS data.
    sup_n: [Nurbs; 2],
    /// `sLeader`.
    leader: NurbsCurve,
    /// `adR`, `adSide`.
    pub r: [f64; 2],
    side: [f64; 2],
    /// The radius along the leader, for a circular section with one linear law span.
    law: Option<GnLaw<'a>>,
    /// Not the fork's: how its stations close on supports of one height profile
    /// ([`super::shared_profile`]); `None` for the offsets of fixed lengths.
    closes: Option<GnLaw<'static>>,
    /// `adA`, `adB`, `bSwapped`: its `(s, t) = (A + B p, ...)`
    /// ([`ProceduralBlend::definition_map`]).
    pub a: [f64; 2],
    /// `adB`: the slope of the map from the blend's parameters.
    pub b: [f64; 2],
    /// `bSwapped`: the blend's parameters are the definition's in the other order.
    pub swapped: bool,
    /// `sPieces`: by the net's knot span along s.
    pieces: Vec<DefPiece>,
    /// Not upstream's: by the same span, the failure a piece whose station did not solve
    /// (`state` -1) reports on every later read, as built when it failed.
    failed: Vec<Option<SolidError>>,
    /// Not the fork's (#14284): which of each support's directions continue past its net's
    /// ends for the feet's box, by the support's kind ([`EndContinuation::of`]).
    ends: [EndContinuation; 2],
    /// Not the fork's (#13644): the jets the feet's series hold across, a G^n section's
    /// order n (2 to [`GN_MAX_ORDER`], [`section_enclosable`]); 0 for the ball's circle,
    /// which takes the feet alone.
    n: usize,
    /// Not the fork's (#13644): a G^n section's form at its fixed thumbweight
    /// ([`gn_form`]), `None` for the ball's circle and the equal area thumbweight.
    form: Option<Arc<GnSectionForm>>,
    /// Not the fork's (#13644): for a G^n section at the equal area thumbweight, the
    /// enclosures of the area integral `I(w)` its w is resolved from ([`equal_area_w`]),
    /// each summed once and shared by the face's copies; `None` otherwise.
    area: Option<GnAreaCells>,
    /// Not upstream (#20432): a probe box is cut to the net and the leader's ends before its
    /// partials are enclosed ([`net_box_st`], [`leader_parts`]). Only the gap check of an
    /// offset's loops sets it ([`gn_chord_or_arc_face_of`]); the certificate, the section and
    /// the other queries read every box as `main` does.
    ends_cut: bool,
    /// Small LRU/ring cache of proved `s`-only feet enclosures for [`partials_on`]: avoids
    /// re-running inner Krawczyk + series enclosures across outer Krawczyk iterations that
    /// keep the same midpoint `s` or identical `s` span.
    enclosures: std::collections::VecDeque<CachedEnclosure>,
}

/// `sm_GnDefs`: the enclosed definitions among a blend's two faces (`None`: a NURBS
/// face).
#[derive(Clone, Debug, Default)]
pub struct GnDefs<'a> {
    /// `ap`.
    pub faces: [Option<GnDefFace<'a>>; 2],
}

impl GnDefs<'_> {
    /// Merge newly solved [`DefPiece`]s and recent `s`-only enclosures from a worker's
    /// cloned [`GnDefs`] back into `self` without overwriting already-populated slots.
    pub(crate) fn absorb_pieces(&mut self, other: &Self) {
        for (dst, src) in self.faces.iter_mut().zip(&other.faces) {
            let (Some(d), Some(s)) = (dst.as_mut(), src.as_ref()) else {
                continue;
            };
            if d.pieces.len() < s.pieces.len() {
                d.pieces.resize(s.pieces.len(), DefPiece::NONE);
            }
            if d.failed.len() < s.failed.len() {
                d.failed.resize(s.failed.len(), None);
            }
            for ((dp, df), (sp, sf)) in d
                .pieces
                .iter_mut()
                .zip(d.failed.iter_mut())
                .zip(s.pieces.iter().zip(s.failed.iter()))
            {
                if dp.state == 0 && sp.state != 0 {
                    *dp = *sp;
                    df.clone_from(sf);
                }
            }
            for entry in &s.enclosures {
                if !d.enclosures.iter().any(|e| e.key == entry.key) {
                    if d.enclosures.len() >= ENCLOSURE_CACHE_CAP {
                        d.enclosures.pop_front();
                    }
                    d.enclosures.push_back(entry.clone());
                }
            }
        }
    }
}

/// `sm_DefinitionEnclosable`: a definition the certificate encloses, the ball's circle of
/// one radius between two NURBS faces (its partials of total order up to `SM_GN_MAXS`: the
/// order its feet's series hold in s).
#[must_use]
pub fn definition_enclosable(surface: &Surface) -> bool {
    enclosable_of_order(surface, |order| order == 1)
}

/// [`definition_enclosable`], or a chamfer's: the chord between the two rails (order 0, #2486)
/// between NURBS faces, which [`gn_chord_or_arc_face_of`] encloses. Only the gap check of an
/// offset's loops takes it (#20432); the certificate, the section and the queries keep
/// [`definition_enclosable`]. Not a chamfer held to one setback in the local wedge at every
/// station: its offsets follow the faces' normals, while the enclosure takes the definition's
/// fixed offsets.
#[must_use]
pub fn definition_enclosable_chord_or_arc(surface: &Surface) -> bool {
    enclosable_of_order(surface, |order| order <= 1) && !follows_the_local_wedge(surface)
}

/// A chamfer whose setback holds in the local wedge at every station
/// (`ChamferDefinition::station_size`): the offsets of its definition change along it.
fn follows_the_local_wedge(surface: &Surface) -> bool {
    matches!(surface.kind(), SurfaceKind::ProceduralBlend(d)
        if d.chamfer().is_some_and(|c| c.station_size().is_some()))
}

/// A blend by its definition of an order `takes` accepts, no law, between two NURBS faces.
fn enclosable_of_order(surface: &Surface, takes: impl Fn(u32) -> bool) -> bool {
    let SurfaceKind::ProceduralBlend(d) = surface.kind() else {
        return false;
    };
    // (the leader and the seeds are always there)
    if !takes(d.order()) || d.law().is_some() {
        return false;
    }
    has_nurbs_supports(d)
}

fn has_nurbs_supports(d: &ProceduralBlend) -> bool {
    for i in 0..2 {
        let Some(sup) = d.support(i) else {
            return false;
        };
        let nurbs = sup.is_kind_of(BSplineSurface::TYPE).unwrap_or(false);
        let blend = sup.is_kind_of(PROCEDURAL_BLEND_TYPE).unwrap_or(true);
        if !nurbs || blend {
            return false;
        }
    }
    true
}

/// One finite, non-rational span of degree one. Raw curve data can have a knot
/// count or control weights that disagree with the degree.
fn is_linear_radius_law(law: &BSplineCurve) -> bool {
    let Ok(curve) = law.nurb_ref() else {
        return false;
    };
    let [first, lo, hi, last] = curve.knots() else {
        return false;
    };
    let [a, b] = curve.cpts() else {
        return false;
    };
    curve.degree() == 1
        && first.is_finite()
        && last.is_finite()
        && first <= lo
        && lo < hi
        && hi <= last
        && (hi - lo).is_finite()
        && [a, b]
            .into_iter()
            .all(|p| p.w == NOW && p.to_array().into_iter().all(f64::is_finite))
}

/// Not the fork's (#13644): a definition the volume enclosure reads on its section, the
/// ball's circle at constant radius or with one linear radius span, or a G^n section (order 2 to
/// [`GN_MAX_ORDER`]) of a fixed thumbweight below 1, of constant offsets (no radius law;
/// the feet are enclosed on each support's offset) between two NURBS faces, whose form's
/// coefficients are finite (a thumbweight far enough below 0 overflows them), or at the
/// equal area thumbweight ([`GN_THUMBWEIGHT_EQUAL_AREA`], the default).
/// A G^n section's rows are then one rational form in t ([`gn_form`]) over the feet's jets,
/// `S = sum_ik c_ik(s) G_ik(t) / W(t)`, which `EvaluateDefinition` makes and the
/// enclosure takes as it is. The equal area thumbweight is resolved at every station, so
/// the form varies along s: its w is enclosed as a series in s from the feet's
/// ([`equal_area_w`]), and the form's rows with it.
#[must_use]
pub fn section_enclosable(surface: &Surface) -> bool {
    let SurfaceKind::ProceduralBlend(d) = surface.kind() else {
        return false;
    };
    let order = d.order() as usize;
    if order == 1 {
        let Some(law) = d.law() else {
            return definition_enclosable(surface);
        };
        // The feet's solve reads the supports themselves. The interval solve must see
        // those same surfaces in their NURBS form, including supports with kept definitions.
        return has_nurbs_supports(d)
            && (0..2).all(|i| d.support(i).is_some_and(|s| !s.net_is_fitted()))
            && is_linear_radius_law(law);
    }
    let w = d.def.thumbweight;
    let equal_area = w == GN_THUMBWEIGHT_EQUAL_AREA;
    let fixed = !equal_area && w.is_finite() && w < 1.0;
    if !(2..=GN_MAX_ORDER).contains(&order) || !(fixed || equal_area) || d.law().is_some() {
        return false;
    }
    if equal_area {
        return has_nurbs_supports(d);
    }
    let form = gn_form(order, w);
    let finite = form
        .w
        .iter()
        .chain(form.g.iter().flatten().flatten())
        .all(|x| x.is_finite());
    finite && has_nurbs_supports(d)
}

/// `sm_GnDefFaceOf`: the face `surface`, a blend by its definition, for the certificate.
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` for a definition that is not enclosed ("a blend by its definition
/// that is not enclosed (only the ball's circle of one radius between NURBS faces is)");
/// those of the supports' and the leader's NURBS data.
pub fn gn_def_face_of<'a>(k: &Kernel, surface: &'a Surface) -> Result<GnDefFace<'a>> {
    match surface.kind() {
        SurfaceKind::ProceduralBlend(d) if definition_enclosable(surface) => def_face(k, d),
        _ => Err(SolidError::invalid_input(
            OP,
            "a blend by its definition that is not enclosed (only the ball's circle of one radius between NURBS faces is)",
        )),
    }
}

/// [`gn_def_face_of`], also for a chamfer's chord ([`definition_enclosable_chord_or_arc`]): the
/// gap check of an offset's loops (#20432).
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` for a definition that is neither; those of [`gn_def_face_of`].
pub fn gn_chord_or_arc_face_of<'a>(k: &Kernel, surface: &'a Surface) -> Result<GnDefFace<'a>> {
    match surface.kind() {
        SurfaceKind::ProceduralBlend(d) if definition_enclosable_chord_or_arc(surface) => {
            let mut face = def_face(k, d)?;
            face.ends_cut = true;
            Ok(face)
        }
        _ => Err(SolidError::invalid_input(
            OP,
            "a blend by its definition that is not enclosed (only the ball's circle or the chord between its rails, of one radius between NURBS faces, is)",
        )),
    }
}

/// Not the fork's (#13644): [`gn_def_face_of`] for the volume enclosure, which also reads a
/// G^n section of a fixed or the equal area thumbweight or a round with one linear radius
/// span on its definition ([`section_enclosable`]).
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` for a definition [`section_enclosable`] does not take; as
/// [`gn_def_face_of`] otherwise.
pub fn gn_section_face_of<'a>(k: &Kernel, surface: &'a Surface) -> Result<GnDefFace<'a>> {
    match surface.kind() {
        SurfaceKind::ProceduralBlend(d) if section_enclosable(surface) => def_face(k, d),
        _ => Err(SolidError::invalid_input(
            OP,
            "a blend whose section is not enclosed (circular sections with a constant or linear radius and G^n sections of a fixed or the equal area thumbweight with constant offsets, between NURBS faces, are enclosed)",
        )),
    }
}

/// The face of the definition `def`, which the caller's check took.
fn def_face<'a>(k: &Kernel, def: &'a ProceduralBlend) -> Result<GnDefFace<'a>> {
    let (Some(s0), Some(s1)) = (def.support(0), def.support(1)) else {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "the definition has no support on a side, though the enclosable check \
                      just found both",
            },
        ));
    };
    let nurbs_of = |s: &Surface| -> Result<Nurbs> {
        let bs = as_b_spline(k, s)?.ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "a support has no NURBS form, though the enclosable check found \
                              it a B-spline surface",
                },
            )
        })?;
        Nurbs::of(&bs)
    };
    let sup_n = [nurbs_of(s0)?, nurbs_of(s1)?];
    let (a, b, swapped) = def.definition_map();
    let order = def.order() as usize;
    let n = if order >= 2 { order } else { 0 };
    let equal_area = n >= 2 && def.def.thumbweight == GN_THUMBWEIGHT_EQUAL_AREA;
    Ok(GnDefFace {
        def,
        sup: [s0, s1],
        sup_n,
        leader: NurbsCurve::of(def.leader())?,
        r: [
            def.offset(0).unwrap_or(f64::NAN),
            def.offset(1).unwrap_or(f64::NAN),
        ],
        law: def.law().map(GnLaw::of).transpose()?,
        side: [
            def.side(0).unwrap_or(f64::NAN),
            def.side(1).unwrap_or(f64::NAN),
        ],
        closes: def.definition().shared.map(GnLaw::SharedProfile),
        a,
        b,
        swapped,
        pieces: Vec::new(),
        failed: Vec::new(),
        ends: [EndContinuation::of(s0), EndContinuation::of(s1)],
        n,
        form: (n >= 2 && !equal_area).then(|| Arc::new(gn_form(n, def.def.thumbweight))),
        area: equal_area.then(|| {
            let mut cells = GnAreaCells::default();
            cells.order = n;
            cells
        }),
        ends_cut: false,
        enclosures: std::collections::VecDeque::new(),
    })
}

impl GnDefFace<'_> {
    /// The touch circle takes one more order of the ball centre for its tangent. The equal
    /// area thumbweight's series hold [`TAY`] orders ([`equal_area_w`]).
    fn max_partials_order(&self) -> usize {
        if self.area.is_some() {
            return TAY;
        }
        MAX_S - usize::from(self.law.is_some())
    }

    fn law_covers(&self, s: Ivl) -> bool {
        match &self.law {
            None => true,
            Some(GnLaw::Curve { curve, .. }) => {
                let domain = curve.natural_interval();
                curve.is_out_of_bounds_enabled() || (s.lo >= domain.min() && s.hi <= domain.max())
            }
            Some(GnLaw::EqualSetback(_) | GnLaw::HeldAngle(_) | GnLaw::SharedProfile(_)) => false,
        }
    }

    /// What the enclosure of the feet reads besides the offsets: the radius law, or how the
    /// stations close on a shared profile. A definition has at most one of them, since a
    /// shared profile is only derived for a ball of one radius.
    fn enclosure_law(&self) -> Option<&GnLaw<'_>> {
        self.law.as_ref().or(self.closes.as_ref())
    }
}

#[cfg(any(test, feature = "test-support"))]
impl GnDefFace<'_> {
    /// The face with no support continued past its net's ends, as before #14284: a test's
    /// comparison (which pieces this change newly encloses).
    #[must_use]
    pub fn without_ends(mut self) -> Self {
        self.ends = [EndContinuation::default(); 2];
        self
    }
}

/// `sm_DefPieceAt`: the station at the middle of the net's piece `kk` along s, solved
/// once: the feet's Taylor terms there (the guesses over the piece; the fork's also names
/// the faces' and the leader's pieces there, which the enclosure does not take).
///
/// # Errors
///
/// `SM_ERR` for a piece that is not one (an index outside, or two equal knots) or whose
/// station did not solve; those of the seeds' and the leader's evaluations. A later read of
/// a failed piece returns the failure recorded when it failed ([`solve_piece`]).
pub fn def_piece_at(k: &Kernel, d: &mut GnDefFace<'_>, net: &Nurbs, kk: usize) -> Result<DefPiece> {
    let knots = if d.swapped { &net.v } else { &net.u };
    let (Some(&k0), Some(&k1)) = (knots.get(kk), knots.get(kk + 1)) else {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "the net's piece index is past its knots: the certificate takes it from \
                      the knot cuts of the same net",
            },
        ));
    };
    let piece = k1 > k0;
    if !piece {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "the net's piece has two equal knots: the knot cuts name only spans of \
                      positive length",
            },
        ));
    }
    if d.pieces.len() < knots.len() {
        d.pieces.resize(knots.len(), DefPiece::NONE);
    }
    if d.failed.len() < knots.len() {
        d.failed.resize(knots.len(), None);
    }
    let state = d.pieces.get(kk).map_or(-1, |p| p.state);
    if state == 0 {
        let mut p = DefPiece::NONE;
        p.state = -1;
        p.s = d.a[0] + d.b[0] * 0.5 * (k0 + k1);
        if let Some(slot) = d.pieces.get_mut(kk) {
            *slot = p;
        }
        match solve_piece(k, d, p.s) {
            Ok(ax) => {
                p.ax = ax;
                p.state = 1;
                if let Some(slot) = d.pieces.get_mut(kk) {
                    *slot = p;
                }
            }
            // the piece stays failed (-1, as upstream), and later reads report `later`
            Err(pair) => {
                let (now, later) = *pair;
                if let Some(slot) = d.failed.get_mut(kk) {
                    *slot = Some(later);
                }
                return Err(now);
            }
        }
    }
    match (d.pieces.get(kk), d.failed.get(kk)) {
        (Some(p), _) if p.state == 1 => Ok(*p),
        // the piece's station failed on an earlier call: the failure that call recorded
        (Some(_), Some(Some(e))) => Err(e.clone()),
        _ => Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "a failed piece has no slot or no recorded failure: both are sized to \
                      the knots above, and a piece fails only where its failure is recorded",
            },
        )),
    }
}

/// `sm_DefPieceAt`'s solve: the feet at the station `s` in the middle of a piece of the
/// net, their first s-derivatives and their second over 2.
///
/// # Errors
///
/// A pair (boxed): the error this read returns, and the one every later read of the piece returns
/// (not upstream's, which keeps only that the piece failed). A seed's or the leader's
/// evaluation fails with its own error now, and later as the cause of an `SM_ERR` defect of
/// this operation (`SM_ERR` there before); the station's solve fails as
/// `StationDidNotConverge` with the solve's error its cause, the same now and later.
fn solve_piece(
    k: &Kernel,
    d: &GnDefFace<'_>,
    s: f64,
) -> std::result::Result<[[f64; 4]; 3], Box<(SolidError, SolidError)>> {
    let def = d.def;
    let set_up = || -> Result<([f64; 4], Trunc, f64)> {
        let mut seed = [0.0_f64; 4];
        for f in 0..2 {
            let w = def
                .seed(f)
                .ok_or_else(|| {
                    SolidError::blend(
                        OP,
                        BlendFailure::Defect {
                            why: "the definition has no seed for a face: a blend by its \
                                  definition always holds both seeds",
                        },
                    )
                })?
                .evaluate_point(s)?;
            if let Some(x) = seed.get_mut(2 * f) {
                *x = w.x;
            }
            if let Some(x) = seed.get_mut(2 * f + 1) {
                *x = w.y;
            }
        }
        let l = def.leader().evaluate_point(s)?;
        let tr = Trunc::new(2, 0)?;
        Ok((seed, tr, 1.0e-9 * smax(1.0, l.length())))
    };
    let (seed, tr, tol) = set_up().map_err(|e| {
        let later = Failure::new(
            OP,
            BlendFailure::Defect {
                why: "the station at a piece's middle was not set up: a seed or the leader \
                      did not evaluate at the middle of a piece of the definition's own net",
            },
        )
        .caused_by(e.clone())
        .into_error();
        Box::new((e, later))
    })?;
    let station = law_series(d.law.as_ref(), s, tr.s(), false).and_then(|radius| {
        let opts = StationOptions {
            law: radius.as_ref(),
            rule: d.closes.as_ref().and_then(GnLaw::rule),
            ..StationOptions::default()
        };
        gn_solve_station_with(k, d.sup, def.leader(), s, seed, d.r, d.side, tr, tol, opts).0
    });
    match station {
        Ok((st, _)) => {
            let mut ax = [[0.0_f64; 4]; 3];
            for (i, row) in ax.iter_mut().enumerate() {
                for (q, x) in row.iter_mut().enumerate() {
                    *x = st.x.get(q).map_or(f64::NAN, |sq| sq.at(i, 0));
                }
            }
            Ok(ax)
        }
        Err(e) => {
            // the solve's error is the cause, and its numbers are kept where it reports them
            let (residual, step, iterations) = match e.blend_failure() {
                Some(&BlendFailure::StationDidNotConverge {
                    residual,
                    step,
                    iterations,
                    ..
                }) => (residual, step, iterations),
                _ => (None, None, None),
            };
            let failed = Failure::new(
                OP,
                BlendFailure::StationDidNotConverge {
                    s,
                    residual,
                    tolerance: tol,
                    step,
                    iterations,
                },
            )
            .caused_by(e)
            .into_error();
            Err(Box::new((failed.clone(), failed)))
        }
    }
}

/// `sm_BernTaylorOver`: `p^(j)(t) / j!`, `j <= lj`, of the polynomial of Bernstein
/// coefficients `b`, at every t in `t`.
#[must_use]
pub fn bern_taylor_over(b: &[f64], t: Ivl, lj: usize) -> Vec<Ivl> {
    let d: Vec<Ivl> = b.iter().map(|&x| Ivl::from(x)).collect();
    bern_taylor_ivl_over(&d, t, lj)
}

/// Not the fork's (#13644): [`bern_taylor_over`] of Bernstein coefficients each known only
/// within an interval, at every t in `t`.
#[must_use]
pub fn bern_taylor_ivl_over(b: &[Ivl], t: Ivl, lj: usize) -> Vec<Ivl> {
    let mut out = vec![Ivl::from(0.0); lj + 1];
    let mut d = b.to_vec();
    let mut fact = 1.0_f64;
    let mut j_fact = 1.0_f64;
    let mut j = 0;
    while j <= lj && !d.is_empty() {
        if j > 0 {
            j_fact *= j as f64;
        }
        // de Casteljau at every t of the interval
        let mut w = d.clone();
        for r in 1..w.len() {
            for q in 0..(w.len() - r) {
                let (Some(&a), Some(&c)) = (w.get(q), w.get(q + 1)) else {
                    continue;
                };
                if let Some(x) = w.get_mut(q) {
                    *x = (Ivl::from(1.0) - t) * a + t * c;
                }
            }
        }
        if let (Some(o), Some(&w0)) = (out.get_mut(j), w.first()) {
            *o = Ivl::from(fact) * w0 / Ivl::from(j_fact);
        }
        // the derivative's coefficients: deg (b_{q+1} - b_q)
        let deg = (d.len() - 1) as f64;
        let next: Vec<Ivl> = d
            .windows(2)
            .map(|p| match p {
                [a, b] => *b - *a,
                _ => Ivl::from(0.0),
            })
            .collect();
        fact *= deg;
        d = next;
        j += 1;
    }
    out
}

/// Not the fork's (#13644): the range of the polynomial of Bernstein coefficients `b` over
/// every t of `t`, enclosed by the hull of its Bernstein coefficients on `[t.lo, t.hi]`, the
/// blossom values `P(a^(n-k), c^k)` (`a`, `c` the box's ends, de Casteljau's steps at `a`
/// then at `c`; the convex hull property, Farin, "Curves and Surfaces for CAGD", ch. 5).
/// De Casteljau over the interval `t` itself takes `1 - t` and `t` apart, so over a box
/// across most of `[0, 1]` a positive polynomial's lower end falls to about 0; the hull
/// keeps it. `None` where the box is empty or not finite.
#[must_use]
pub fn bern_range_over(b: &[Ivl], t: Ivl) -> Option<Ivl> {
    if !(t.lo.is_finite() && t.hi.is_finite()) || t.lo > t.hi || b.is_empty() {
        return None;
    }
    let (a, c) = (Ivl::from(t.lo), Ivl::from(t.hi));
    let n = b.len() - 1;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..=n {
        let mut w = b.to_vec();
        for r in 1..=n {
            let u = if r <= n - k { a } else { c };
            for q in 0..=(n - r) {
                let (Some(&x), Some(&y)) = (w.get(q), w.get(q + 1)) else {
                    return None;
                };
                if let Some(z) = w.get_mut(q) {
                    *z = (Ivl::from(1.0) - u) * x + u * y;
                }
            }
        }
        let p = *w.first()?;
        lo = cmin(lo, p.lo);
        hi = cmax(hi, p.hi);
    }
    Some(Ivl::new(lo, hi))
}

/// Not upstream (#20432): the box `[ua, ub] x [va, vb]` cut to the net's knots in each
/// direction where it overlaps them. The face is the net's domain mapped onto the definition, so
/// a probe box around a point on the net's edge reaches past it (by 2e-12 on `wr698`'s chamfer)
/// into definition that is not the face: there, the chamfer's net ends on an inner knot of its
/// leader where the leader is only `C^0`, and the uncut box crossed it and was refused. The cut
/// box holds every point of the face the whole box does. A side wholly past the knots, or with an
/// end that is not finite, is left as it is, for the later checks to refuse.
pub(crate) fn onto_net(net: &Nurbs, [ua, ub, va, vb]: [f64; 4]) -> [f64; 4] {
    let cut = |lo: f64, hi: f64, knots: &[f64], p: usize, n: usize| {
        let (first, last) = (knot(knots, p as isize), knot(knots, n as isize));
        if !(lo.is_finite() && hi.is_finite()) || hi < first || lo > last {
            (lo, hi)
        } else {
            (lo.max(first), hi.min(last))
        }
    };
    let (ua, ub) = cut(ua, ub, &net.u, net.p, net.nu);
    let (va, vb) = cut(va, vb, &net.v, net.q, net.nv);
    [ua, ub, va, vb]
}

/// Not upstream (#20432): the box `[ua, ub] x [va, vb]` of the net's `(u, v)`, cut to the net
/// ([`onto_net`]), in the definition's `(s, t)`; where the box ends at the net's end along `s`
/// and that end is a station on a leader knot, rounded past it (by 2 ulp on `wr698`'s chamfer,
/// whose net ends at an inner `C^0` knot of its leader), `s` ends on that knot. The face has no
/// point past its end station, so the box keeps every point of the face; a box that ends
/// anywhere else is left as `box_st` gives it, and so is one whose two ends would both be cut
/// onto one knot (a span within rounding of that knot): it keeps the face's whole span, for the
/// knots' check to judge as before.
fn net_box_st(
    d: &GnDefFace<'_>,
    net: &Nurbs,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
) -> Result<(Ivl, Ivl)> {
    if !d.ends_cut {
        return box_st(d, ua, ub, va, vb);
    }
    let [ua, ub, va, vb] = onto_net(net, [ua, ub, va, vb]);
    let (mut s, t) = box_st(d, ua, ub, va, vb)?;
    let (lo, hi, knots, p, n) = if d.swapped {
        (va, vb, &net.v, net.q, net.nv)
    } else {
        (ua, ub, &net.u, net.p, net.nu)
    };
    let (first, last) = (knot(knots, p as isize), knot(knots, n as isize));
    // the end of s each net end maps to (the map's slope may reverse s)
    let at_net_end = if d.b[0] < 0.0 {
        (hi == last, lo == first)
    } else {
        (lo == first, hi == last)
    };
    let near = |x: f64, k: f64| (x - k).abs() <= 8.0 * f64::EPSILON * (1.0 + k.abs());
    // both cuts read the box as `box_st` gave it, so one cut never hides the other's knot
    let (mut lo, mut hi) = (s.lo, s.hi);
    for &k in &d.leader.u {
        let inside = s.lo < k && k < s.hi;
        if at_net_end.0 && inside && near(s.lo, k) {
            lo = k;
        }
        if at_net_end.1 && inside && near(s.hi, k) {
            hi = k;
        }
    }
    if lo < hi {
        s = Ivl::new(lo, hi);
    }
    Ok((s, t))
}

/// The box `[ua, ub] x [va, vb]` of the definition's `(u, v)` in its `(s, t)`.
fn box_st(d: &GnDefFace<'_>, ua: f64, ub: f64, va: f64, vb: f64) -> Result<(Ivl, Ivl)> {
    let (ps, pt) = if d.swapped {
        (Ivl::new(va, vb), Ivl::new(ua, ub))
    } else {
        (Ivl::new(ua, ub), Ivl::new(va, vb))
    };
    let s = Ivl::from(d.a[0]) + Ivl::from(d.b[0]) * ps;
    let t = Ivl::from(d.a[1]) + Ivl::from(d.b[1]) * pt;
    let finite = s.lo.is_finite() && s.hi.is_finite() && t.lo.is_finite() && t.hi.is_finite();
    if !finite {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::BoundFinite),
        ));
    }
    Ok((s, t))
}

/// The parts of `s` between the leader's knots it crosses, each with the leader's piece it
/// lies on (a point on a knot: once with each side's piece), so each part's definition is
/// that of one polynomial piece of the leader, exact (#2570).
fn leader_parts(d: &GnDefFace<'_>, s: Ivl) -> Result<Vec<(Ivl, usize)>> {
    // The box proof continues its polynomial. With continuation disabled, the
    // definition clamps the law outside its domain.
    if !d.law_covers(s) {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a box outside the domain of a radius law without continuation",
        });
    }
    let l = &d.leader;
    let s = if d.ends_cut {
        onto_leader_ends(l, s)
    } else {
        s
    };
    Ok(knot_cuts(&l.u, l.p, l.n, s.lo, s.hi, 0)?
        .into_iter()
        .map(|(a, b, k)| (Ivl::new(a, b), k))
        .collect())
}

/// Not upstream (#20432): whether the leader is at least `continuity` times continuously
/// differentiable at every knot strictly inside the `s` the box `[ua, ub] x [va, vb]` of the
/// definition's `(u, v)` sweeps ([`knot_cuts`]); `false` for a box past its knots. The
/// definition's station plane turns with the leader's tangent, so the definition is one order
/// less smooth in `s` than its leader there.
///
/// # Errors
///
/// Those of the box's `(s, t)`.
pub(crate) fn leader_continuous_over(
    d: &GnDefFace<'_>,
    net: &Nurbs,
    [ua, ub, va, vb]: [f64; 4],
    continuity: usize,
) -> Result<bool> {
    let (s, _) = net_box_st(d, net, ua, ub, va, vb)?;
    let l = &d.leader;
    let s = onto_leader_ends(l, s);
    Ok(knot_cuts(&l.u, l.p, l.n, s.lo, s.hi, continuity).is_ok())
}

/// `sm_DefinitionPartialsNaive`: the definition's partials over the box
/// `[ua, ub] x [va, vb]` of its `(u, v)`, to total order `lk`, enclosed: `P[a][b]` holds
/// `d^(a+b) S / du^a dv^b` at every point of the box (at a station inside it, where the
/// definition is only as smooth as its faces and its leader, both sides' partials). The
/// box's s is cut at the leader's knots it crosses, each part enclosed on its own
/// ([`partials_on`]), and the hull taken. No station invariant is assumed: a net with knots
/// removed, refitted or edited is enclosed on its definition all the same (#2570); `(ku,
/// kv)` names the net's piece whose middle station seeds the feet. Refused where the feet's
/// box crosses a face's knot line below [`super::certificate::FEET_BOX_CONTINUITY`] for
/// `lk >= 2` and the face's piece the net's piece holds does not prove it either
/// (`on_the_held_pieces`; for `lk <= 1` such a box is taken cell by cell,
/// [`super::certificate::gn_enclose_over`], and refused by name, `Unsupported`, only where a
/// cell is not decided, two feet are apart or the box runs past the knots), or a box lies
/// past a face's or the leader's knots.
///
/// # Errors
///
/// `SM_ERR` where an enclosure is not proved, or `lk` is past `SM_GN_MAXS`;
/// [`SolidError::Unsupported`] for a box past the leader's knots.
#[allow(clippy::too_many_arguments)]
pub fn definition_partials_naive(
    k: &Kernel,
    d: &mut GnDefFace<'_>,
    net: &Nurbs,
    ku: usize,
    kv: usize,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
) -> Result<Partials<Ivl>> {
    let kk = if d.swapped { kv } else { ku };
    let (s, t) = net_box_st(d, net, ua, ub, va, vb)?;
    let mut out: Option<Partials<Ivl>> = None;
    for (part, leader) in leader_parts(d, s)? {
        let (p, _, _) = partials_on(k, d, net, kk, part, leader, t, lk, lk)?;
        out = Some(match out {
            None => p,
            Some(h) => partials_hull(h, &p, lk),
        });
    }
    out.ok_or_else(|| no_part_of_the_box(OP))
}

/// The definition's partials over `s x t` (`s` on the leader's piece `leader`), to total
/// order `lk` in its `(u, v)`, enclosed, whether its feet's box crosses a knot line of
/// a face (where the definition is only as smooth as the face), and whether the feet were
/// enclosed on the faces' pieces the net's piece holds with every face whose feet cross a
/// knot line on its held piece (`on_the_held_pieces` and
/// [`super::certificate::every_crossing_face_held`]: the definition there is that of those
/// pieces continued, smooth across the line; a hulled face across a line of `C^2` or more
/// is not, so such a part is not held). Its feet's series in s
/// over `s` are enclosed by Krawczyk's operator on the faces it rolls on themselves
/// ([`super::certificate::gn_enclose_over`] piecewise: the feet's box cut at the faces' knot
/// lines, each part on its own piece, hulled) and the leader's piece, seeded from the
/// station in the middle of the net's piece `kk` along s; then the arc in `(sigma, dt)` over
/// t, as `EvaluateDefinition` makes it (the circle's centre the ball's: a constant radius),
/// in rounded interval arithmetic. `use_lk`: the order the caller's own use takes (the
/// centred form asks for `lk = use_lk + 1`); at 1 or less a feet's box across a knot line
/// below `C^2` is taken cell by cell ([`gn_enclose_over_using`]).
///
/// # Errors
///
/// `SM_ERR` where an enclosure is not proved, or `lk` is past `SM_GN_MAXS`; the cell path's
/// named refusals (`Unsupported`) and `FootPastDomainEnd` as they come.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn partials_on(
    k: &Kernel,
    d: &mut GnDefFace<'_>,
    net: &Nurbs,
    kk: usize,
    s: Ivl,
    leader: usize,
    t: Ivl,
    lk: usize,
    use_lk: usize,
) -> Result<(Partials<Ivl>, bool, bool)> {
    let most = d.max_partials_order();
    if lk > most {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionUnsupported(SectionLimit::OrderPastSeries { order: lk, most }),
        ));
    }
    // the net's piece that holds the part: the caller names the piece its own box's middle is
    // in, and a box across a knot of the net puts a part of it on the next piece
    let kk = holding_piece(d, net, kk, s);
    let feet_order = lk + usize::from(d.law.is_some());
    let cache_key: EnclosureKey = (
        kk,
        s.lo.to_bits(),
        s.hi.to_bits(),
        leader,
        feet_order,
        use_lk,
    );
    let (e_arc, crossed, held) = if let Some(hit) = d.enclosures.iter().find(|c| c.key == cache_key)
    {
        k.check_cancelled(OP)?;
        (Arc::clone(&hit.enclosure), hit.crossed, hit.held)
    } else {
        let piece = def_piece_at(k, d, net, kk)?;
        // the feet over s, guessed at its ends from the piece's middle
        let [x0, x1, x2] = piece.ax;
        let mut at = SpanAt {
            s,
            xa: [0.0; 4],
            xb: [0.0; 4],
            ku: [0; 2],
            kv: [0; 2],
            leader: Some(leader),
            piecewise: true,
        };

        let da = s.lo - piece.s;
        let db = s.hi - piece.s;
        for (q, (xa, xb)) in at.xa.iter_mut().zip(at.xb.iter_mut()).enumerate() {
            let (c0, c1, c2) = (
                x0.get(q).copied().unwrap_or(f64::NAN),
                x1.get(q).copied().unwrap_or(f64::NAN),
                x2.get(q).copied().unwrap_or(f64::NAN),
            );
            *xa = c0 + da * (c1 + da * c2);
            *xb = c0 + db * (c1 + db * c2);
        }
        let [n0, n1] = &d.sup_n;
        let mut on_piece: Option<[bool; 2]> = None;
        let e = match gn_enclose_over_using(
            k,
            [n0, n1],
            &d.leader,
            &at,
            d.r,
            d.side,
            d.n,
            feet_order,
            d.enclosure_law(),
            None,
            d.ends,
            use_lk,
        ) {
            Ok(Some(e)) => e,
            // a foot past its support's domain end, refused by name (#14284)
            Err(e) if is_foot_past_domain_end(&e) => return Err(e),
            // the feet across a knot line below C^2, refused by name (cell by cell, #14284)
            Err(e @ SolidError::Unsupported { .. }) => return Err(e),
            // the enclosure not proved over the feet's box (a narrower box may prove it); across a
            // face's knot line below C^2, on the face's piece the net's piece holds (T-4812)
            Ok(None) => match on_the_held_pieces(k, d, net, kk, &piece, &at, feet_order)? {
                Some((e, p)) => {
                    on_piece = Some(p);
                    e
                }
                None => match reseeded(k, d, net, kk, &piece, &at, feet_order, use_lk)? {
                    Some((e, p)) => {
                        on_piece = p;
                        e
                    }
                    None => {
                        return Err(SolidError::blend(
                            OP,
                            BlendFailure::SectionNotProved(SectionProof::Enclosure),
                        ))
                    }
                },
            },
            // any other failure of the enclosure, kept as the cause
            Err(e) => {
                return Err(Failure::new(
                    OP,
                    BlendFailure::SectionNotProved(SectionProof::Enclosure),
                )
                .caused_by(e)
                .into_error())
            }
        };
        let crossed = feet_cross_a_knot([n0, n1], &e).iter().any(|&c| c);
        // held only where every face whose feet cross a knot line is on its held piece: a face
        // the held enclosure hulled may cross a line of C^2 or more, past which the definition is
        // only as smooth as that line (T-4812 kernel review)
        let held = on_piece.is_some_and(|p| every_crossing_face_held([n0, n1], &e, p));
        let e_arc = Arc::new(e);
        if d.enclosures.len() >= ENCLOSURE_CACHE_CAP {
            d.enclosures.pop_front();
        }
        d.enclosures.push_back(CachedEnclosure {
            key: cache_key,
            enclosure: Arc::clone(&e_arc),
            crossed,
            held,
        });
        (e_arc, crossed, held)
    };
    let e = &*e_arc;

    let sum = match (&d.form, &mut d.area) {
        (Some(form), _) => form_over(e, form, d.n, t, lk)?,
        (None, Some(cells)) => equal_area_over(k, cells, e, d.n, d.r, t, lk)?,
        (None, None) => arc_over(e, t, lk, d.def.order() == 0, d.law.is_some())?,
    };

    // to the surface's (u, v): d/du = b_s d/ds (b_t d/dt when swapped), d/dv the other
    let mut out = Partials::default();
    let mut fa = 1.0_f64;
    for a in 0..=lk {
        if a > 0 {
            fa *= a as f64;
        }
        let mut fb = 1.0_f64;
        for b in 0..=(lk - a) {
            if b > 0 {
                fb *= b as f64;
            }
            let (i, j) = if d.swapped { (b, a) } else { (a, b) };
            let mut scale = Ivl::from(fa * fb);
            for _ in 0..i {
                scale = scale * Ivl::from(d.b[0]);
            }
            for _ in 0..j {
                scale = scale * Ivl::from(d.b[1]);
            }
            let [sx, sy, sz] = &sum.a;
            out.set(
                a,
                b,
                V3 {
                    x: sx.at(i, j) * scale,
                    y: sy.at(i, j) * scale,
                    z: sz.at(i, j) * scale,
                },
            );
        }
    }
    Ok((out, crossed, held))
}

/// The circle over `s x t` from the feet's enclosure `e` (its rails and centre in s):
/// the arc from the first rail to the second about the ball's or touch circle's centre, weights 1,
/// cos(theta / 2), 1, as `EvaluateDefinition` makes it, in `(sigma, dt)` to total order `lk`
/// (the rest is not asked for). With `chord`, a chamfer's chord between the rails instead,
/// `(1 - t) rho_1 + t rho_2` (#20432).
///
/// # Errors
///
/// `SM_ERR` where a radius or the arc's weight is not proved positive.
fn arc_over(e: &Enclosure, t: Ivl, lk: usize, chord: bool, touch: bool) -> Result<Tv> {
    let one = Ivl::from(1.0);
    let mut rho1 = Tv::zero_with_order(lk, lk, lk);
    let mut rho2 = rho1.clone();
    let mut m = rho1.clone();
    let [f0, f1] = &e.f;
    for c in 0..3 {
        for i in 0..=lk {
            let get = |v: &VSer<Ivl>| v.a.get(c).map_or_else(|| Ivl::from(0.0), |x| x.at(i, 0));
            if let (Some(r1), Some(r2), Some(mc)) =
                (rho1.a.get_mut(c), rho2.a.get_mut(c), m.a.get_mut(c))
            {
                r1.set(i, 0, get(f0));
                r2.set(i, 0, get(f1));
                mc.set(i, 0, get(&e.v));
            }
        }
    }
    if chord {
        // the chord (#2486): (1 - t) rho_1 + t rho_2, as `EvaluateDefinition` makes it, the linear
        // Bernstein basis about every t of the box (#20432)
        let lj = if lk < 1 { lk } else { 1 };
        let basis = [[1.0, 0.0], [0.0, 1.0]].map(|u| {
            let mut bb = T2::with_order(lk, lk, Ivl::from(0.0), lk);
            for (j, &x) in bern_taylor_over(&u, t, lj).iter().enumerate() {
                bb.set(0, j, x);
            }
            bb
        });
        let [bs0, bs1] = &basis;
        return Ok(rho1.times(bs0).add(&rho2.times(bs1)));
    }
    if touch {
        let mut tangent = Tv::zero_with_order(lk, lk, lk);
        for (dc, c) in tangent.a.iter_mut().zip(&e.v.a) {
            for i in 0..=lk {
                dc.set(i, 0, Ivl::from((i + 1) as f64) * c.at(i + 1, 0));
            }
        }
        let inv_speed2 = t2_pow(&tv_dot(&tangent, &tangent), -1.0)?;
        let along = tv_dot(&rho1.sub(&m), &tangent).mul(&inv_speed2);
        m = m.add(&tangent.times(&along));
    }
    let b1 = rho1.sub(&m);
    let b2 = rho2.sub(&m);
    let i1 = t2_pow(&tv_dot(&b1, &b1), -0.5)?;
    let i2 = t2_pow(&tv_dot(&b2, &b2), -0.5)?;
    // cos^2(theta / 2)
    let half = tv_dot(&b1, &b2)
        .mul(&i1)
        .mul(&i2)
        .add(&T2::with_order(lk, lk, one, lk))
        .scale(Ivl::from(0.5));
    let w = t2_pow(&half, 0.5)?;
    let inv_w2 = t2_pow(&half, -1.0)?;
    let p1 = m.add(&rho1.add(&rho2).scale(Ivl::from(0.5)).sub(&m).times(&inv_w2));
    // the quadratic Bernstein basis about every t of the box: B0 = (1 - t)^2,
    // B1 = 2 t (1 - t), B2 = t^2
    let unit = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let lj = if lk < 2 { lk } else { 2 };
    let basis = unit.map(|u| {
        let mut bb = T2::with_order(lk, lk, Ivl::from(0.0), lk);
        for (j, &x) in bern_taylor_over(&u, t, lj).iter().enumerate() {
            bb.set(0, j, x);
        }
        bb
    });
    let [bs0, bs1, bs2] = &basis;
    let wb1 = w.mul(bs1);
    let inv_den = t2_pow(&bs0.add(&wb1).add(bs2), -1.0)?;
    Ok(rho1
        .times(bs0)
        .add(&p1.times(&wb1))
        .add(&rho2.times(bs2))
        .times(&inv_den))
}

/// Not the fork's (#13644): a G^n section of the fixed form `form` over `s x t` from the
/// feet's enclosure `e`, whose series hold the jets `c_ik` to `n` across, as
/// `EvaluateDefinition` makes it: `sum_ik c_ik(sigma) G_ik(t) / W(t)`, `G_ik` and `W` the
/// form's rows of jet k of face i and its weights in the Bernstein basis of degree `3n + 1`
/// over every t of the box ([`bern_taylor_over`]), in `(sigma, dt)` to total order `lk`.
///
/// # Errors
///
/// `SM_ERR` where the weight `W` is not proved positive over `t`.
fn form_over(e: &Enclosure, form: &GnSectionForm, n: usize, t: Ivl, lk: usize) -> Result<Tv> {
    let across = |b: &[f64]| {
        let mut x = T2::with_order(lk, lk, Ivl::from(0.0), lk);
        for (j, c) in bern_taylor_over(b, t, lk).into_iter().enumerate() {
            x.set(0, j, c);
        }
        x
    };
    let inv_w = t2_pow(&across(&form.w), -1.0)?;
    let mut sum = Tv::zero_with_order(lk, lk, lk);
    for (ff, gf) in e.f.iter().zip(&form.g) {
        for (kk, gk) in gf.iter().enumerate().take(n + 1) {
            let mut c = Tv::zero_with_order(lk, lk, lk);
            for (cq, fq) in c.a.iter_mut().zip(&ff.a) {
                for i in 0..=lk {
                    cq.set(i, 0, fq.at(i, kk));
                }
            }
            sum = sum.add(&c.times(&across(gk).mul(&inv_w)));
        }
    }
    Ok(sum)
}

/// Not the fork's (#13644): the equal area thumbweight `w(s)` of a G^n section of order `n`,
/// as `EvaluateDefinition` resolves it at every station: the root of `I(w) = Tg(u(s))`, `u`
/// half the angle between the ball's radii to its contacts, from their cosine's series `x`
/// (`x = (F1 - V).(F2 - V) / (r1 r2)`, `u = acos(x) / 2`). Its Taylor coefficients in s to
/// [`TAY`], each holding the coefficient at every s at which `x`'s hold theirs: the root by
/// interval Newton about the float one ([`gn_w_root`], as the certificate proves it), the
/// rest by the inversion of `I`'s series over it ([`gn_invert`]), the operations of the
/// definition's series in interval arithmetic. `None` where the root is not proved or a
/// coefficient is not finite.
///
/// # Errors
///
/// The caller's stop (checked first: the root's sums are the costly part), a defect or a
/// caller's stop from the float root.
pub(crate) fn equal_area_w(
    k: &Kernel,
    cells: &mut GnAreaCells,
    n: usize,
    x: &Tay<Ivl>,
) -> Result<Option<Tay<Ivl>>> {
    k.check_cancelled(OP)?;
    let u = gn_half_angle(x);
    let u0 = u.at(0);
    if !u0.is_finite() {
        return Ok(None);
    }
    let guess = match gn_equal_area_w(k, n, u0.mid()) {
        Ok(w) => w,
        Err(e) if e.is_defect() || e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let tg = gn_target(&u);
    let Some(w0) = gn_w_root(k, cells, guess, tg.at(0)) else {
        return Ok(None);
    };
    let w = gn_invert(&tg, &cells.over(k, w0), w0);
    Ok(w.c.iter().all(|c| c.is_finite()).then_some(w))
}

/// Not the fork's (#13644): a G^n section at the equal area thumbweight over `s x t` from
/// the feet's enclosure `e`, as [`form_over`] takes a fixed form: its w as a series in
/// sigma ([`equal_area_w`], from the cosine `x` of the feet's and the centre's series over
/// the box, offsets `r`), the form's rows and weights over it ([`gn_form_t`]), so each
/// row's Bernstein coefficients are series in sigma, taken to `(sigma, dt)` over every t of
/// the box ([`bern_taylor_ivl_over`]).
///
/// # Errors
///
/// `SM_ERR` where w is not proved over the box or `W` is not proved positive over it; those
/// of [`equal_area_w`].
#[allow(clippy::too_many_arguments)]
fn equal_area_over(
    k: &Kernel,
    cells: &mut GnAreaCells,
    e: &Enclosure,
    n: usize,
    r: [f64; 2],
    t: Ivl,
    lk: usize,
) -> Result<Tv> {
    let mut x = gn_wedge_cos::<Ivl>(&e.f, &e.v, 1.0, TAY);
    let inv_rr = Ivl::from(1.0) / (Ivl::from(r[0]) * Ivl::from(r[1]));
    for xi in &mut x.c {
        *xi = *xi * inv_rr;
    }
    let Some(w) = equal_area_w(k, cells, n, &x)? else {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::Enclosure),
        ));
    };
    let form = gn_form_t(n, w);
    let across = |b: &[Tay<Ivl>]| {
        let mut x = T2::with_order(lk, lk, Ivl::from(0.0), lk);
        for i in 0..=lk.min(TAY) {
            let row: Vec<Ivl> = b.iter().map(|c| c.at(i)).collect();
            for (j, c) in bern_taylor_ivl_over(&row, t, lk - i)
                .into_iter()
                .enumerate()
            {
                x.set(i, j, c);
            }
        }
        x
    };
    // W over the box, its lower end kept by the hull of its Bernstein coefficients there
    let mut weights = across(&form.w);
    let range: Vec<Ivl> = form.w.iter().map(|c| c.at(0)).collect();
    if let Some(r) = bern_range_over(&range, t) {
        let w00 = weights.at(0, 0);
        let (lo, hi) = (cmax(w00.lo, r.lo), cmin(w00.hi, r.hi));
        // (both hold W over the box: apart, neither is proved)
        if lo.is_nan() || hi.is_nan() || lo > hi {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionNotProved(SectionProof::Enclosure),
            ));
        }
        weights.set(0, 0, Ivl::new(lo, hi));
    }
    let inv_w = t2_pow(&weights, -1.0)?;
    let mut sum = Tv::zero_with_order(lk, lk, lk);
    for (ff, gf) in e.f.iter().zip(&form.g) {
        for (kk, gk) in gf.iter().enumerate().take(n + 1) {
            let mut c = Tv::zero_with_order(lk, lk, lk);
            for (cq, fq) in c.a.iter_mut().zip(&ff.a) {
                for i in 0..=lk {
                    cq.set(i, 0, fq.at(i, kk));
                }
            }
            sum = sum.add(&c.times(&across(gk).mul(&inv_w)));
        }
    }
    Ok(sum)
}

/// The net's piece (by its knot span along s) that holds the part `s` of the definition:
/// `kk` where the part's middle lies in its span (to the stations' placement tolerance, as
/// [`on_the_held_pieces`] reads it), else the span of positive length the middle lies in.
///
/// The caller names the piece its feet's box's middle is in (`span_at`'s reading). A box
/// across a knot of the net, cut at the leader's knots ([`leader_parts`]), puts a part on
/// the next piece, where the feet are on the faces' pieces that piece holds, not `kk`'s.
/// Seeded from `kk`'s middle station, that part's guesses are `kk`'s series carried across
/// the knot, and [`on_the_held_pieces`] declines it (its middle is outside `kk`'s span), so
/// across a face's knot line below `C^2` it was never proved, however far it was halved
/// (#27669: a round of 2 on a closed-form round of 10, whose net's knot sits where the
/// round's wall foot crosses the wall's `C^0` line at u = 1; its parts beside the knot,
/// 5e-9 to 4e-7 wide, were seeded from the piece on the knot's other side, 1.2 to 1.7
/// away). Any piece's middle is a valid seed (Krawczyk's operator proves what it proves);
/// the held pieces need the piece that holds the part.
fn holding_piece(d: &GnDefFace<'_>, net: &Nurbs, kk: usize, s: Ivl) -> usize {
    let knots = if d.swapped { &net.v } else { &net.u };
    let at = |i: usize| knots.get(i).map(|&x| d.a[0] + d.b[0] * x);
    let m = s.mid();
    let holds = |i: usize| match (at(i), at(i + 1)) {
        (Some(e0), Some(e1)) if e1 != e0 => {
            let (lo, hi) = (cmin(e0, e1), cmax(e0, e1));
            let pad = 1.0e-12 * (1.0 + cmax(lo.abs(), hi.abs()));
            m >= lo - pad && m <= hi + pad
        }
        _ => false,
    };
    if holds(kk) {
        return kk;
    }
    (0..knots.len().saturating_sub(1))
        .find(|&i| {
            matches!((at(i), at(i + 1)), (Some(e0), Some(e1)) if e1 != e0
                && m >= cmin(e0, e1) && m <= cmax(e0, e1))
        })
        .unwrap_or(kk)
}

/// [`partials_on`]'s enclosure of the part `at` tried again where neither its guesses nor the
/// held pieces prove it, with the feet at the part's ends solved there ([`solve_piece`]) as
/// the guesses instead of the piece's middle station's second-order series: over the feet's
/// box (the held flags `None`), then on the held pieces (their flags). `None` where a solve
/// fails, the guesses do not change, or neither proves it. The guesses only centre the box
/// Krawczyk's operator is tried on, so a better guess changes what is proved, never what a
/// proof means. The middle's series is good on a traced net's short pieces; a closed-form
/// net's pieces are the offset fit's long spans (#27669), where a part 1.2 to 1.7 from its
/// piece's middle is guessed 2e-4 to 1.2e-3 off while its box is about 3e-7 wide, and
/// halving the part does not shrink that miss.
#[allow(clippy::too_many_arguments)]
fn reseeded(
    k: &Kernel,
    d: &GnDefFace<'_>,
    net: &Nurbs,
    kk: usize,
    piece: &DefPiece,
    at: &SpanAt,
    lk: usize,
    use_lk: usize,
) -> Result<Option<(Enclosure, Option<[bool; 2]>)>> {
    // a stop the caller asked for (a cancel, the work budget spent) passes through, even as
    // the cause of a station that did not solve; any other failed solve is no better guess
    let (xa, xb) = match (solve_piece(k, d, at.s.lo), solve_piece(k, d, at.s.hi)) {
        (Ok([xa, _, _]), Ok([xb, _, _])) => (xa, xb),
        (Err(pair), _) | (_, Err(pair)) => {
            let (now, _) = *pair;
            return match stop_in(&now) {
                Some(stop) => Err(stop),
                None => Ok(None),
            };
        }
    };
    if xa == at.xa && xb == at.xb {
        return Ok(None);
    }
    let mut at = *at;
    at.xa = xa;
    at.xb = xb;
    let [n0, n1] = &d.sup_n;
    match gn_enclose_over_using(
        k,
        [n0, n1],
        &d.leader,
        &at,
        d.r,
        d.side,
        d.n,
        lk,
        d.enclosure_law(),
        None,
        d.ends,
        use_lk,
    ) {
        Ok(Some(e)) => Ok(Some((e, None))),
        Err(e) if is_foot_past_domain_end(&e) => Err(e),
        Err(e @ SolidError::Unsupported { .. }) => Err(e),
        Err(e) if stop_in(&e).is_some() => Err(e),
        Ok(None) | Err(_) => {
            Ok(on_the_held_pieces(k, d, net, kk, piece, &at, lk)?.map(|(e, p)| (e, Some(p))))
        }
    }
}

/// The stop the caller asked for ([`SolidError::is_cancelled`]: a cancel, or the work budget
/// spent) in `e` or its chain of causes, as it was raised; `None` where there is none.
fn stop_in(e: &SolidError) -> Option<SolidError> {
    let mut at = Some(e);
    while let Some(x) = at {
        if x.is_cancelled() {
            return Some(x.clone());
        }
        at = x.cause();
    }
    None
}

/// The feet of the definition's part `at` where [`partials_on`]'s enclosure is not proved
/// and its first feet's box crosses a face's knot line below
/// [`super::certificate::FEET_BOX_CONTINUITY`] (T-4812): each such face on the one
/// polynomial piece that holds the feet at the net's piece `kk`'s middle station, continued
/// over the box ([`super::certificate::gn_enclose_on_held_pieces`]). `None` for any other
/// part: no such line, or the part's middle outside the net's piece.
///
/// Why every foot over the part lies in that piece. The net is built with a station
/// wherever a foot crosses a knot line of a face it rolls on, and its knots are those
/// stations (the station invariant [`super::certificate::span_at`] relies on for a net
/// face), so between two of its knots the feet stay on one polynomial piece of each face:
/// the one they are in at the piece's middle station, which lies strictly between two
/// stations and so on no line. The part is that piece of the net, up to the box padding:
/// its middle is inside the piece's range (to the stations' placement tolerance), so it
/// reaches past a station by at most half its width, as the caller's feet's box does. Past
/// a station the face's piece continued is what the net's piece continued is (the
/// certificate's own reading of a net face past a knot of its box), and up to it the
/// piece's polynomial is the face, so every foot is a root of the continued system;
/// Krawczyk's operator proves that system's root unique in the box, so it encloses the
/// feet, and their s-series is the one-sided one the net's piece takes. A root off the
/// piece's closed span is not on the face and is refused. Without a knot line below
/// `C^2` in the box, or at order 1 or less (the cell path), nothing changes.
#[allow(clippy::too_many_arguments)]
fn on_the_held_pieces(
    k: &Kernel,
    d: &GnDefFace<'_>,
    net: &Nurbs,
    kk: usize,
    piece: &DefPiece,
    at: &SpanAt,
    lk: usize,
) -> Result<Option<(Enclosure, [bool; 2])>> {
    // A law round's net may have been refitted across a support knot. Its net
    // stations cannot certify which support piece contains the feet.
    if d.law.is_some() {
        return Ok(None);
    }
    let knots = if d.swapped { &net.v } else { &net.u };
    let (Some(&k0), Some(&k1)) = (knots.get(kk), knots.get(kk + 1)) else {
        return Ok(None);
    };
    let (e0, e1) = (d.a[0] + d.b[0] * k0, d.a[0] + d.b[0] * k1);
    let (lo, hi) = (cmin(e0, e1), cmax(e0, e1));
    let pad = 1.0e-12 * (1.0 + cmax(lo.abs(), hi.abs()));
    let m = at.s.mid();
    if !(m >= lo - pad && m <= hi + pad) {
        return Ok(None);
    }
    let [x0, _, _] = piece.ax;
    let [u0, v0, u1, v1] = x0;
    let [n0, n1] = &d.sup_n;
    gn_enclose_on_held_pieces(
        k,
        [n0, n1],
        &d.leader,
        at,
        d.r,
        d.side,
        d.n,
        lk,
        d.closes.as_ref(),
        d.ends,
        [[u0, v0], [u1, v1]],
    )
}

/// Smooth centred-form data returned alongside [`definition_partials_over_box_centred`]
/// when the box stays on one leader piece and crosses no support knot line, so both `mid`
/// (order `lk` at exact `(u_mid, v_mid)`) and `wide` (order `lk + 1` over the box) certify a
/// `C^{lk+1}` mean-value bound directly.
pub(crate) struct CentredPartials {
    pub(crate) mid: Partials<Ivl>,
    pub(crate) wide: Partials<Ivl>,
    pub(crate) u_mid: f64,
    pub(crate) v_mid: f64,
}

/// `sm_DefinitionPartialsOverBox`: [`definition_partials_naive`] in the centred form where
/// the box has room and one order more is held: the partials at the middle plus the next
/// order's over the box times the box's half widths (the mean value theorem), within the
/// direct enclosure, whose interval arithmetic widens with the box much more than the
/// centred form's does. The box's s is cut at the leader's knots it crosses and each part
/// taken on its own, then the hull (#2570); a part whose feet cross a knot line of a face,
/// where the definition is not smooth to the order the mean value theorem takes, is the
/// direct enclosure alone.
///
/// # Errors
///
/// `SM_ERR` where an enclosure is not proved, or the two enclosures do not meet.
#[allow(clippy::too_many_arguments)]
pub fn definition_partials_over_box(
    k: &Kernel,
    d: &mut GnDefFace<'_>,
    net: &Nurbs,
    ku: usize,
    kv: usize,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
) -> Result<Partials<Ivl>> {
    Ok(definition_partials_over_box_centred(k, d, net, ku, kv, ua, ub, va, vb, lk)?.0)
}

/// [`definition_partials_over_box`], also returning the underlying smooth midpoint and
/// next-order box partials ([`CentredPartials`]) when the box lies on a single leader
/// piece without crossing any support knot line.
#[allow(clippy::too_many_arguments)]
pub(crate) fn definition_partials_over_box_centred(
    k: &Kernel,
    d: &mut GnDefFace<'_>,
    net: &Nurbs,
    ku: usize,
    kv: usize,
    ua: f64,
    ub: f64,
    va: f64,
    vb: f64,
    lk: usize,
) -> Result<(Partials<Ivl>, Option<CentredPartials>)> {
    crate::profile::profile_scope!(k, "blend::certificate::definition_partials_over_box");
    if !(lk < d.max_partials_order() && (ub > ua || vb > va)) {
        return Ok((
            definition_partials_naive(k, d, net, ku, kv, ua, ub, va, vb, lk)?,
            None,
        ));
    }
    let kk = if d.swapped { kv } else { ku };
    let (s, t) = net_box_st(d, net, ua, ub, va, vb)?;
    let [ua, ub, va, vb] = if d.ends_cut {
        onto_net(net, [ua, ub, va, vb])
    } else {
        [ua, ub, va, vb]
    };
    let parts = leader_parts(d, s)?;
    let single_mid = (parts.len() == 1).then_some((0.5 * (ua + ub), 0.5 * (va + vb)));
    let mut out: Option<Partials<Ivl>> = None;
    let mut centred: Option<CentredPartials> = None;
    for (part, leader) in parts {
        let (p, c) = centred_on_with(k, d, net, kk, part, leader, t, lk, single_mid)?;
        if single_mid.is_some() {
            centred = c;
        }
        out = Some(match out {
            None => p,
            Some(h) => partials_hull(h, &p, lk),
        });
    }
    Ok((out.ok_or_else(|| no_part_of_the_box(OP))?, centred))
}

/// The most orders of the definition's Taylor expansion at the feet's middle that
/// [`definition_partials_tm`] takes: the feet's models hold degree `FEET_TM_N - 1`, so a
/// power of `(u - um, v - vm)` past that is bounded over the piece into the remainder
/// anyway.
const TM_DEPTH: usize = super::feet_tm::FEET_TM_N;

/// The definition's partials `P[a][b]`, `a + b <= lk`, at the feet `(u(t), v(t))` given as
/// Taylor models (the feet Taylor models' counterpart of [`definition_partials_over_box`],
/// as [`super::feet_tm::nurbs_partials_tm`] is of a NURBS face's). Each partial is its
/// Taylor polynomial at `(um, vm)`, the middles of the models' constant terms, from the
/// definition's partials there (a point enclosure), plus the Lagrange remainder from its
/// partials of the order `D` over the models' box (the direct enclosure):
///
/// ```text
/// P_ab(um + h, vm + g) = sum over i + j < D of P_(a+i)(b+j)(um, vm) h^i g^j / (i! j!)
///                      + sum over i + j = D of P_(a+i)(b+j)(xi) h^i g^j / (i! j!)
/// ```
///
/// with `xi` on the segment, so in the box (it holds `(um, vm)` too), `D = min(TM_DEPTH,
/// L - a - b)` and `L` the highest order enclosed (`lk + TM_DEPTH`, at most `SM_GN_MAXS`).
/// Taylor's theorem takes the definition `C^D` over the box. It is analytic there (one
/// polynomial piece of each face and of the leader, and the feet the one root Krawczyk's
/// operator proves, smooth by the implicit function theorem) where the box's s lies on one
/// piece of the leader and its feet's box crosses no knot line of a face, or crosses one
/// and is enclosed on the faces' pieces the net's piece holds (`on_the_held_pieces`: the
/// part is those pieces continued), every face whose feet cross a line on its held piece
/// (a face hulled there is only as smooth as the line it crosses, so the box is refused
/// whatever that line's continuity), with the expansion point inside the net's piece (its
/// feet on those pieces, off every line). Any other box is refused (`SM_ERR`: the caller
/// keeps the interval enclosure). `h^i g^j` are models; a model times an enclosed partial
/// (an interval of numbers, one for each t) encloses the term for every t.
///
/// # Errors
///
/// `SM_ERR` where an enclosure is not proved, the box is refused (above), or `lk` is past
/// `SM_GN_MAXS`.
#[allow(clippy::too_many_arguments)]
pub fn definition_partials_tm(
    k: &Kernel,
    d: &mut GnDefFace<'_>,
    net: &Nurbs,
    ku: usize,
    kv: usize,
    u: Ft,
    v: Ft,
    lk: usize,
) -> Result<Partials<Ft>> {
    let refused = || SolidError::blend(OP, BlendFailure::SectionNotProved(SectionProof::Enclosure));
    let most = d.max_partials_order();
    if lk > most {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionUnsupported(SectionLimit::OrderPastSeries { order: lk, most }),
        ));
    }
    let um = u.c.first().map_or(f64::NAN, |c| c.mid());
    let vm = v.c.first().map_or(f64::NAN, |c| c.mid());
    let (ur, vr) = (u.range(), v.range());
    let finite = [um, vm, ur.lo, ur.hi, vr.lo, vr.hi]
        .iter()
        .all(|x| x.is_finite());
    if !finite {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::BoundFinite),
        ));
    }
    // the box holds the models' ranges and the expansion point
    let (ua, ub) = (cmin(ur.lo, um), cmax(ur.hi, um));
    let (va, vb) = (cmin(vr.lo, vm), cmax(vr.hi, vm));
    let kk = if d.swapped { kv } else { ku };
    let top = most.min(lk + TM_DEPTH);
    let (s, t) = box_st(d, ua, ub, va, vb)?;
    let parts = leader_parts(d, s)?;
    let [(part, leader)] = parts.as_slice() else {
        return Err(refused());
    };
    let (wide, crossed, held) = partials_on(k, d, net, kk, *part, *leader, t, top, top)?;
    let (sm, tm) = box_st(d, um, um, vm, vm)?;
    // across a support's seam the part is the held pieces continued, smooth over the box;
    // the expansion point's partials are theirs where it lies inside the net's piece (its
    // feet are on those pieces there, off every line)
    if crossed && !(held && inside_the_nets_piece(d, net, kk, sm)) {
        return Err(refused());
    }
    let (mid, crossed_mid, _) = partials_on(k, d, net, kk, sm, *leader, tm, top, top)?;
    if crossed_mid {
        return Err(refused());
    }

    // h^i g^j / (i! j!) as models, i + j <= TM_DEPTH
    let one = Ft::constant(Ivl::from(1.0));
    let du = u.add_ivl(Ivl::from(-um));
    let dv = v.add_ivl(Ivl::from(-vm));
    let cols = TM_DEPTH + 1;
    let mut pu = vec![one; cols];
    let mut pv = vec![one; cols];
    for i in 1..cols {
        let inv = Ivl::from(1.0) / Ivl::from(i as f64);
        if let (Some(&a), Some(&b)) = (pu.get(i - 1), pv.get(i - 1)) {
            if let Some(x) = pu.get_mut(i) {
                *x = (a * du).scale(inv);
            }
            if let Some(x) = pv.get_mut(i) {
                *x = (b * dv).scale(inv);
            }
        }
    }
    let mono = |i: usize, j: usize| -> Ft {
        match (pu.get(i), pv.get(j)) {
            (Some(&a), Some(&b)) => a * b,
            _ => Ft::whole(),
        }
    };
    let zero = Ft::constant(Ivl::from(0.0));
    let mut out = Partials::<Ft>::with_order(lk);
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            let depth = TM_DEPTH.min(top - a - b);
            let mut acc = [zero; 3];
            for i in 0..=depth {
                for j in 0..=(depth - i) {
                    let from = if i + j < depth { &mid } else { &wide };
                    let c = from.at(a + i, b + j);
                    let m = mono(i, j);
                    for (x, ci) in acc.iter_mut().zip([c.x, c.y, c.z]) {
                        *x = *x + m.scale(ci);
                    }
                }
            }
            let [x, y, z] = acc;
            out.set(a, b, V3 { x, y, z });
        }
    }
    Ok(out)
}

/// Whether `s` lies strictly inside the s range of the net's piece `kk`.
fn inside_the_nets_piece(d: &GnDefFace<'_>, net: &Nurbs, kk: usize, s: Ivl) -> bool {
    let knots = if d.swapped { &net.v } else { &net.u };
    let (Some(&k0), Some(&k1)) = (knots.get(kk), knots.get(kk + 1)) else {
        return false;
    };
    let (e0, e1) = (d.a[0] + d.b[0] * k0, d.a[0] + d.b[0] * k1);
    let (lo, hi) = (cmin(e0, e1), cmax(e0, e1));
    lo < s.lo && s.hi < hi
}

/// [`definition_partials_over_box`] on one part `s x t` (`s` on the leader's piece
/// `leader`).
#[allow(clippy::too_many_arguments)]
fn centred_on_with(
    k: &Kernel,
    d: &mut GnDefFace<'_>,
    net: &Nurbs,
    kk: usize,
    s: Ivl,
    leader: usize,
    t: Ivl,
    lk: usize,
    exact_uv_mid: Option<(f64, f64)>,
) -> Result<(Partials<Ivl>, Option<CentredPartials>)> {
    let (wide, crossed, _) = partials_on(k, d, net, kk, s, leader, t, lk + 1, lk)?;
    if crossed {
        return Ok((wide, None));
    }
    let (s_mid, t_mid, du, dv, kept_uv) = if let Some((u_mid, v_mid)) = exact_uv_mid {
        let (pm, qm) = if d.swapped {
            (Ivl::from(v_mid), Ivl::from(u_mid))
        } else {
            (Ivl::from(u_mid), Ivl::from(v_mid))
        };
        let sm = Ivl::from(d.a[0]) + Ivl::from(d.b[0]) * pm;
        let tm = Ivl::from(d.a[1]) + Ivl::from(d.b[1]) * qm;
        // Exact offsets in (u, v) from (u_mid, v_mid); use box_st's s, t mapped back if
        // needed, or directly when d.b is non-zero.
        let dp = (s - sm) / Ivl::from(d.b[0]);
        let dq = (t - tm) / Ivl::from(d.b[1]);
        let (du, dv) = if d.swapped { (dq, dp) } else { (dp, dq) };
        (sm, tm, du, dv, Some((u_mid, v_mid)))
    } else {
        let (sm, tm) = (s.mid(), t.mid());
        let dp = (s - Ivl::from(sm)) / Ivl::from(d.b[0]);
        let dq = (t - Ivl::from(tm)) / Ivl::from(d.b[1]);
        let (du, dv) = if d.swapped { (dq, dp) } else { (dp, dq) };
        (Ivl::from(sm), Ivl::from(tm), du, dv, None)
    };
    let (mid, _, _) = partials_on(k, d, net, kk, s_mid, leader, t_mid, lk, lk)?;
    let mut out = Partials::default();
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            let (cm, cu, cv, cw) = (
                mid.at(a, b),
                wide.at(a + 1, b),
                wide.at(a, b + 1),
                wide.at(a, b),
            );
            let comps = [
                (cm.x, cu.x, cv.x, cw.x),
                (cm.y, cu.y, cv.y, cw.y),
                (cm.z, cu.z, cv.z, cw.z),
            ];
            let mut got = [Ivl::from(0.0); 3];
            for (g, (m, u, v, w)) in got.iter_mut().zip(comps) {
                let c = m + u * du + v * dv;
                let x = Ivl::new(cmax(c.lo, w.lo), cmin(c.hi, w.hi));
                let meet = x.lo <= x.hi;
                if !meet {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::Defect {
                            why: "the centred form's and the wide enclosure of one partial are \
                                  disjoint: both enclose the definition's partial over the \
                                  part, so one of them is not an enclosure",
                        },
                    ));
                }
                *g = x;
            }
            let [x, y, z] = got;
            out.set(a, b, V3 { x, y, z });
        }
    }
    let extra = kept_uv.map(|(u_mid, v_mid)| CentredPartials {
        mid,
        wide,
        u_mid,
        v_mid,
    });
    Ok((out, extra))
}

pub mod rows;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linear_radius_law_requires_complete_finite_curve_data() {
        use crate::nurbs::math::CPoint;

        let points = [
            CPoint::new(1.0, 0.0, 0.0, NOW),
            CPoint::new(2.0, 0.0, 0.0, NOW),
        ];
        let full = [0.0, 0.0, 1.0, 1.0];
        let make =
            |u: &[f64], p: &[CPoint]| BSplineCurve::from_data(3, 1, u.len() - 1, 1, p, u).unwrap();
        assert!(is_linear_radius_law(&make(&full, &points)));
        assert!(!is_linear_radius_law(&make(&[0.0, 0.0, 1.0], &points)));
        let [a, b] = points;
        let nonfinite = [
            a,
            CPoint {
                x: f64::INFINITY,
                ..b
            },
        ];
        assert!(!is_linear_radius_law(&make(&full, &nonfinite)));
    }

    /// [`onto_net`] cuts a finite box to the net's knots, and leaves a side with a NaN or an
    /// infinite end as it is, so that the box is still refused later: `f64::max` and `min` drop
    /// a NaN, which turned `[NaN, 0.75]` into the finite `[0, 0.75]`.
    #[test]
    fn a_box_end_that_is_not_finite_is_not_cut_onto_the_net() {
        let net = Nurbs {
            p: 1,
            q: 1,
            nu: 2,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![0.0; 16],
        };
        assert_eq!(
            onto_net(&net, [-0.25, 0.75, 0.5, 1.5]),
            [0.0, 0.75, 0.5, 1.0]
        );
        let [ua, ub, va, vb] = onto_net(&net, [f64::NAN, 0.75, 0.25, 0.5]);
        assert!(ua.is_nan(), "{ua}");
        assert_eq!([ub, va, vb], [0.75, 0.25, 0.5]);
        let cut = onto_net(&net, [0.25, 0.5, f64::NEG_INFINITY, f64::INFINITY]);
        assert_eq!(cut, [0.25, 0.5, f64::NEG_INFINITY, f64::INFINITY]);
    }

    /// A cancel or the work budget spent is found in a failure's chain of causes and comes out
    /// as it was raised, so [`reseeded`] passes it through rather than reading it as "not
    /// proved"; any other failure has none.
    #[test]
    fn a_stop_is_found_in_a_failures_causes_and_nothing_else_is() {
        let cancel = SolidError::cancelled("blend::station");
        let spent = SolidError::OutOfFuel {
            operation: "blend::station",
            spent: 10,
            limit: 10,
        };
        let failed = |cause: Option<SolidError>| {
            let f = Failure::new(
                "blend::fillet_section::definition_box",
                BlendFailure::Defect {
                    why: "the station did not solve",
                },
            );
            match cause {
                Some(c) => f.caused_by(c).into_error(),
                None => f.into_error(),
            }
        };
        for stop in [cancel, spent] {
            assert_eq!(stop_in(&stop), Some(stop.clone()));
            assert_eq!(stop_in(&failed(Some(stop.clone()))), Some(stop.clone()));
            let deeper = failed(Some(failed(Some(stop.clone()))));
            assert_eq!(stop_in(&deeper), Some(stop));
        }
        assert_eq!(stop_in(&failed(None)), None);
        assert_eq!(stop_in(&failed(Some(failed(None)))), None);
    }
}
