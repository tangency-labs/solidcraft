//! Where a round's sections meet its supports, as the kernel solves and encloses them, for a
//! caller that asks where that is: the certificate proves a net against sections whose feet it
//! solves on the supports' polynomial pieces, each carried on past its ends, and does not say that
//! a foot stayed on the piece. Only the kernel's calls ([`Feet`]): how a spine is cut and what is
//! enough is the caller's.

use std::cell::RefCell;

use solidcore::blend::fillet_section::certificate::{
    gn_enclose_over, law_series, CertifiedLevel, CertifiedPiece, EndContinuation, GnLaw,
    NurbsCurve, OneRoot, SpanAt,
};
use solidcore::blend::fillet_section::definition_box::{gn_def_face_of, GnDefs};
use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::blend::fillet_section::recertify::recertify_certified;
use solidcore::blend::fillet_section::series::Trunc;
use solidcore::blend::fillet_section::shared_profile::SharedProfile;
use solidcore::blend::fillet_section::station::{
    as_b_spline, gn_solve_station_with, Nurbs, StationOptions,
};
use solidcore::kernel::Kernel;
use solidcore::nurbs::curve_enclosure::span;
use solidcore::surface::procedural_blend::convert::from_record;
use solidcore::surface::procedural_blend::record::{FaceDefinition, ProceduralBlendRecord};
use solidcore::surface::procedural_blend::ProceduralBlend;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::SolidError;
use solidcore_record::brep::blend::BlendDefinition;
use solidcore_record::Vec3;

use crate::error::{Error, Result};

/// A spline's knots and its degree in one direction.
pub type Knots<'a> = (&'a [f64], usize);

/// The piece of a spline of `points` control points that the kernel takes for the parameter `x`,
/// by the place of the knot it starts at. Its certificate takes a support over a span on the piece
/// at the middle of the feet solved at the span's two ends.
#[must_use]
pub fn piece_at((knots, degree): Knots<'_>, points: usize, x: f64) -> usize {
    span(knots, degree, points, x)
}

/// How far a foot stated at `stated` on a support lies at most from `rail`, where the round's net
/// meets that support. `held` is the nearest place to it on the support itself, and the last
/// argument the support's point and first derivatives there: past its ends a support is carried on
/// straight.
#[must_use]
pub fn off_the_rail(
    rail: Vec3,
    stated: [f64; 2],
    held: [f64; 2],
    (at, along_u, along_v): (Vec3, Vec3, Vec3),
) -> f64 {
    cad_geom::vec_geom::distance_carried_on(rail, at, [along_u, along_v], stated, held)
}

/// Something of the feet of one section, or of many: for each support, by `u` and `v`.
pub type OfFeet<T> = [[T; 2]; 2];

/// The feet of every section over a part of the spine, enclosed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeetOver {
    /// Where they are, least and most.
    pub on: OfFeet<[f64; 2]>,
    /// The box the equations of the section were proved to have exactly one solution in, at every
    /// place over the part. `on` is in it.
    pub one: OfFeet<[f64; 2]>,
    /// The longest a support's first derivative is over `on`, on the piece taken.
    pub speeds: OfFeet<f64>,
}

/// A piece of a span between two stations, as the certificate that proved the net took it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProofPiece {
    /// Each support's piece ([`piece_at`]).
    pub on: OfFeet<usize>,
    /// The spine's parameter half way, and about where the feet are there.
    pub middle: (f64, OfFeet<f64>),
    /// The boxes its enclosures were proved in, each with one solution at the middle. None where
    /// the enclosures are not all on the pieces `on`: then nothing says they are of one solution.
    pub one: Vec<OfFeet<[f64; 2]>>,
}

/// The certificate of the net over a span between two stations.
#[derive(Debug, Clone, PartialEq)]
pub struct ProofSpan {
    /// The two stations.
    pub ends: [f64; 2],
    /// The feet the certificate solved there, which the net's rows are of.
    pub feet: [OfFeet<f64>; 2],
    /// The pieces that took the net to its bound, in order, over all of the span.
    pub pieces: Vec<ProofPiece>,
}

/// A round by its definition, to ask for its feet.
pub struct Feet<'k> {
    k: &'k Kernel,
    supports: [&'k Surface; 2],
    blend: &'k ProceduralBlend,
    nets: [Nurbs; 2],
    leader: NurbsCurve,
    law: Option<GnLaw<'k>>,
    offsets: [f64; 2],
    sides: [f64; 2],
    /// The first station and the last.
    ends: [f64; 2],
    proof: Vec<ProofSpan>,
    nested: RefCell<GnDefs<'k>>,
    stopped: RefCell<Option<SolidError>>,
}

impl Feet<'_> {
    /// The knots of support `i`'s net, along `u` and `v`: a piece is named by the place of the
    /// knot it starts at.
    #[must_use]
    pub fn support(&self, i: usize) -> Option<[Knots<'_>; 2]> {
        let n = self.nets.get(i)?;
        Some([(n.u.as_slice(), n.p), (n.v.as_slice(), n.q)])
    }

    /// The spine's knots.
    #[must_use]
    pub fn spine(&self) -> Knots<'_> {
        (self.leader.u.as_slice(), self.leader.p)
    }

    /// What proved the net, span by span, in order; without a span that no one level proved. The
    /// feet asked for here are of the round where it was proved: solidcore moves it to the origin
    /// first, which rounds its numbers, so elsewhere the equations are not the same ones.
    #[must_use]
    pub fn proof(&self) -> &[ProofSpan] {
        &self.proof
    }

    /// The feet of the section at `s`, or at the end of the stated feet that `s` is past, solved
    /// from the feet stated there to within `near`; `None` where they are not.
    #[must_use]
    pub fn stand(&self, s: f64, near: f64) -> Option<OfFeet<f64>> {
        self.kept(self.solved(s, near))
    }

    /// The feet of the section at `s`, solved from `feet` on the supports to within `near`; `None`
    /// where they are not.
    #[must_use]
    pub fn stand_from(&self, s: f64, feet: OfFeet<f64>, near: f64) -> Option<OfFeet<f64>> {
        self.kept(self.solved_from(s, feet, near))
    }

    /// The feet of every section over the whole of `s` of the spine, looked for about `a` and `b`,
    /// with the spine on its piece `spine` and support `i` on its piece `[u, v]`, `pieces[i]`, each
    /// carried on past its ends. What holds of them holds of the round's own feet only as far as
    /// they stay on those pieces. `None` where they are not enclosed.
    ///
    /// # Which solution it is
    ///
    /// The certificate proves a net against sections of one solution of the equations, and this
    /// encloses one. That the two are the same goes by proved boxes only, never by how near two
    /// solved feet are:
    ///
    /// - *One solution to a box.* Krawczyk's test proves that at each `s` asked for the equations
    ///   have exactly one solution in [`FeetOver::one`]. Over a part that solution is one curve.
    /// - *One solution to two boxes.* Asked at a single `s` (both ends the same), what comes back
    ///   in [`FeetOver::on`] is a box that has a solution in it. Where it lies in two boxes that
    ///   each have only one there, both have that one. Neither box is made wider for it. Two
    ///   boxes that lie apart, however near, are never of one solution so.
    /// - *Along the spine.* Two curves of solutions that meet once, each the only one in its boxes,
    ///   are one as long as both go on: where they are the same is closed, and open too, as no
    ///   other solution is near one of a box. So parts are tied by one solution where they meet,
    ///   and a piece of the certificate by one anywhere in it, whichever of the two is the longer.
    ///
    /// The caller ties so its own parts to each other, the first and the last to the feet the
    /// certificate solved at the stations ([`ProofSpan::feet`]), and every piece the certificate
    /// used, however often it halved the span, at its middle ([`ProofPiece::one`]).
    ///
    /// This holds for the very equations: the same pieces of the supports, in the frame of the
    /// proof ([`Feet::proof`]), and a spine and a radius whose knots are at stations, so that over
    /// a part each is on one piece.
    #[must_use]
    pub fn over(
        &self,
        s: [f64; 2],
        [a, b]: [OfFeet<f64>; 2],
        spine: usize,
        pieces: OfFeet<usize>,
    ) -> Option<FeetOver> {
        self.kept(self.enclosed(s, [a, b], spine, pieces)).flatten()
    }

    /// What was worked out; a cancel or the end of the fuel is held for the call's own answer.
    fn kept<T>(&self, made: solidcore::Result<T>) -> Option<T> {
        match made {
            Ok(made) if self.stopped.borrow().is_none() => Some(made),
            Err(e) if e.is_cancelled() || e.is_out_of_fuel() => {
                self.stopped.borrow_mut().get_or_insert(e);
                None
            }
            Ok(_) | Err(_) => None,
        }
    }

    fn solved(&self, s: f64, near: f64) -> solidcore::Result<OfFeet<f64>> {
        self.k.check_cancelled(OP)?;
        let [Some(on0), Some(on1)] = [0, 1].map(|i| self.blend.seed(i)) else {
            return Err(SolidError::invalid_input(OP, "a round without its feet"));
        };
        let [first, last] = self.ends;
        let s = s.max(first).min(last);
        let (p, q) = (on0.evaluate_point(s)?, on1.evaluate_point(s)?);
        self.solved_from(s, [[p.x, p.y], [q.x, q.y]], near)
    }

    fn solved_from(&self, s: f64, feet: OfFeet<f64>, near: f64) -> solidcore::Result<OfFeet<f64>> {
        let law = law_series(self.law.as_ref(), s, 0, false)?;
        let options = StationOptions {
            law: law.as_ref(),
            rule: self.law.as_ref().and_then(GnLaw::rule),
            ..StationOptions::default()
        };
        let made = gn_solve_station_with(
            self.k,
            self.supports,
            self.blend.leader(),
            s,
            flat(feet),
            self.offsets,
            self.sides,
            Trunc::new(0, 0)?,
            near,
            options,
        );
        Ok(of_feet(made.0?.0.x.each_ref().map(|x| x.at(0, 0))))
    }

    fn enclosed(
        &self,
        s: [f64; 2],
        [a, b]: [OfFeet<f64>; 2],
        spine: usize,
        pieces: OfFeet<usize>,
    ) -> solidcore::Result<Option<FeetOver>> {
        self.k.check_cancelled(OP)?;
        let [[u0, v0], [u1, v1]] = pieces;
        let at = SpanAt {
            s: Ivl::new(s[0], s[1]),
            xa: flat(a),
            xb: flat(b),
            ku: [u0, u1],
            kv: [v0, v1],
            leader: Some(spine),
            piecewise: false,
        };
        let [n0, n1] = &self.nets;
        let mut nested = self.nested.borrow_mut();
        let any = nested.faces.iter().any(Option::is_some);
        let made = gn_enclose_over(
            self.k,
            [n0, n1],
            &self.leader,
            &at,
            self.offsets,
            self.sides,
            0,
            0,
            self.law.as_ref(),
            any.then_some(&mut *nested),
            [EndContinuation::default(); 2],
        )?;
        Ok(made.map(|e| FeetOver {
            on: boxes(e.x.each_ref().map(|x| x.at(0, 0))),
            one: boxes(e.root.within),
            speeds: e.ds,
        }))
    }
}

fn of_feet<T>([u0, v0, u1, v1]: [T; 4]) -> OfFeet<T> {
    [[u0, v0], [u1, v1]]
}

fn flat<T>([[u0, v0], [u1, v1]]: OfFeet<T>) -> [T; 4] {
    [u0, v0, u1, v1]
}

fn boxes(x: [Ivl; 4]) -> OfFeet<[f64; 2]> {
    of_feet(x.map(|x| [x.lo, x.hi]))
}

/// What the certificate made of a span at the level that proved it.
fn proof_of(level: &CertifiedLevel) -> Option<ProofSpan> {
    // the enclosure over the piece, else the Taylor models' (which come after the middle's own):
    // both are about the feet solved at its ends
    let over = |p: &CertifiedPiece| {
        let long = p.roots.iter().find(|r| r.at.s.lo < r.at.s.hi);
        long.or_else(|| p.roots.get(1)).map(|r| r.at)
    };
    let (first, last) = (level.pieces.first()?, level.pieces.last()?);
    let pieces = level.pieces.iter().map(|p| {
        let of = over(p)?;
        let at = p.roots.iter().find(|r| r.at.s.lo == r.at.s.hi)?;
        let middle = at.at.s.lo;
        // the enclosure at the middle has the supports on the pieces its own feet are on
        let same = |r: &OneRoot| {
            r.at.ku == of.ku && r.at.kv == of.kv && r.at.s.lo <= middle && middle <= r.at.s.hi
        };
        let one: Vec<_> = p.roots.iter().map(|r| boxes(r.within)).collect();
        let ([u0, u1], [v0, v1]) = (of.ku, of.kv);
        Some(ProofPiece {
            on: [[u0, v0], [u1, v1]],
            middle: (middle, of_feet(at.within.map(Ivl::mid))),
            one: if p.roots.iter().all(same) {
                one
            } else {
                Vec::new()
            },
        })
    });
    Some(ProofSpan {
        ends: [first.s[0], last.s[1]],
        feet: [of_feet(over(first)?.xa), of_feet(over(last)?.xb)],
        pieces: pieces.collect::<Option<_>>()?,
    })
}

const OP: &str = "blend_feet::feet";

/// `look` at the feet of the round `definition`, a rolled one, where its net `net` is proved to be
/// it, whether the kernel is asked to certify or not.
///
/// # Errors
///
/// [`Error::Argument`] for another definition or a net that is no spline; the kernel's refusals of
/// the definition, and of a net not proved to be it, as the operation's; a cancel
/// or the end of the fuel, whatever `look` made of it.
pub fn feet<T>(
    definition: &BlendDefinition,
    net: &solidcore_record::brep::Surface,
    look: impl FnOnce(&Feet<'_>) -> T,
) -> Result<T> {
    let net = solidcore_convert::blend::net(net).ok_or(Error::Argument)?;
    let FaceDefinition::Procedural(definition) = solidcore_convert::blend::blend(definition) else {
        return Err(Error::Argument);
    };
    let record = ProceduralBlendRecord {
        definition: *definition,
        net,
    };
    let seen = crate::session::run("blend_feet", |k| {
        let k: &Kernel = k;
        let blend = from_record(k, &record)?;
        let Some(proved) = recertify_certified(k, &blend)? else {
            return Err(SolidError::invalid_input(OP, "a proof without its pieces"));
        };
        let mut feet = of(k, &proved.frame)?;
        feet.proof = proved.levels.iter().filter_map(proof_of).collect();
        let seen = look(&feet);
        match feet.stopped.into_inner() {
            Some(e) => Err(e),
            None => Ok(Some(seen)),
        }
    })?;
    seen.ok_or_else(|| Error::Internal("the feet were not looked at".into()))
}

/// The round `blend` as the certificate has it: its supports' nets, those that are rounds by
/// their definitions, and how its sections close.
fn of<'k>(k: &'k Kernel, blend: &'k ProceduralBlend) -> solidcore::Result<Feet<'k>> {
    let not_there = || SolidError::invalid_input(OP, "a round without its two supports");
    let (Some(s0), Some(s1)) = (blend.support(0), blend.support(1)) else {
        return Err(not_there());
    };
    let supports = [s0, s1];
    let mut nested = GnDefs::default();
    for (face, slot) in supports.into_iter().zip(&mut nested.faces) {
        if matches!(face.kind(), SurfaceKind::ProceduralBlend(_)) {
            *slot = Some(gn_def_face_of(k, face)?);
        }
    }
    let net = |s: &Surface| match as_b_spline(k, s)? {
        Some(net) => Nurbs::of(&net),
        None => Err(SolidError::invalid_input(OP, "a support without a net")),
    };
    let (Some(side0), Some(side1)) = (blend.side(0), blend.side(1)) else {
        return Err(not_there());
    };
    let (Some(d0), Some(d1)) = (blend.offset(0), blend.offset(1)) else {
        return Err(not_there());
    };
    let sides = [side0, side1];
    let stations = match blend.seed(0) {
        Some(on) => on.knots(None)?.0,
        None => Vec::new(),
    };
    let (Some(from), Some(to)) = (stations.first(), stations.last()) else {
        return Err(SolidError::invalid_input(
            OP,
            "a round without its stations",
        ));
    };
    let ends = [*from, *to];
    // a law's radius at its first section stands for the offsets, as the certificate has it
    let first = match blend.law() {
        Some(law) => Some(law.evaluate_point(*from)?.x),
        None => None,
    };
    let law = match (blend.law(), blend.chamfer()) {
        (Some(law), _) => Some(GnLaw::of(law)?),
        (None, chamfer) => match chamfer.and_then(|c| c.station_size()) {
            Some(size) => Some(GnLaw::from(size)),
            None if blend.order() == 1 => {
                shared(k, blend, supports, sides)?.map(GnLaw::SharedProfile)
            }
            None => None,
        },
    };
    Ok(Feet {
        k,
        supports,
        blend,
        nets: [net(s0)?, net(s1)?],
        leader: NurbsCurve::of(blend.leader())?,
        law,
        offsets: first.map_or([d0, d1], |r| [r, r]),
        sides,
        ends,
        proof: Vec::new(),
        nested: RefCell::new(nested),
        stopped: RefCell::new(None),
    })
}

/// The profile both supports share, by which the kernel closes such a round's sections
/// ([`SharedProfile`]), found as [`ProceduralBlend::create`] finds it.
fn shared(
    k: &Kernel,
    blend: &ProceduralBlend,
    supports: [&Surface; 2],
    sides: [f64; 2],
) -> solidcore::Result<Option<SharedProfile>> {
    let (Some(on0), Some(on1)) = (blend.seed(0), blend.seed(1)) else {
        return Ok(None);
    };
    let mut feet = Vec::new();
    for s in on0.knots(None)?.0 {
        let (p, q) = (on0.evaluate_point(s)?, on1.evaluate_point(s)?);
        feet.push([p.x, p.y, q.x, q.y]);
    }
    SharedProfile::of(k, supports, sides, &feet, blend.bound())
}
