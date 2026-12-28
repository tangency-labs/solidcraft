//! Where a round's sections meet its supports, as the kernel solves and encloses them, for a
//! caller that asks where that is: the certificate proves a net against sections whose feet it
//! solves on the supports' polynomial pieces, each carried on past its ends, and does not say that
//! a foot stayed on the piece. Only the kernel's calls ([`Feet`]): how a spine is cut and what is
//! enough is the caller's.

use std::cell::RefCell;

use solidcore::blend::fillet_section::certificate::{
    gn_enclose_over, law_series, EndContinuation, GnLaw, NurbsCurve, SpanAt,
};
use solidcore::blend::fillet_section::definition_box::{gn_def_face_of, GnDefs};
use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::blend::fillet_section::series::Trunc;
use solidcore::blend::fillet_section::shared_profile::SharedProfile;
use solidcore::blend::fillet_section::station::{
    as_b_spline, gn_solve_station_with, GnStation, Nurbs, StationOptions,
};
use solidcore::kernel::Kernel;
use solidcore::nurbs::curve_enclosure::span;
use solidcore::surface::procedural_blend::convert::from_record;
use solidcore::surface::procedural_blend::record::{FaceDefinition, ProceduralBlendRecord};
use solidcore::surface::procedural_blend::ProceduralBlend;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::SolidError;
use solidcore_record::brep::blend::BlendDefinition;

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

/// The feet of one section, solved.
pub struct Stand(Box<GnStation>);

impl Stand {
    /// Where on each support, as `[u, v]`.
    #[must_use]
    pub fn feet(&self) -> [[f64; 2]; 2] {
        let [u0, v0, u1, v1] = self.0.x.each_ref().map(|x| x.at(0, 0));
        [[u0, v0], [u1, v1]]
    }
}

/// The feet of every section over a part of the spine, enclosed: for each support, by `u` and `v`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeetOver {
    /// Where they are, least and most.
    pub on: [[[f64; 2]; 2]; 2],
    /// Their derivative by the spine's parameter, least and most.
    pub rates: [[[f64; 2]; 2]; 2],
    /// The longest a support's first derivative is over `on`, on the piece taken.
    pub speeds: [[f64; 2]; 2],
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

    /// The section at `s`, or at the end of the stated feet that `s` is past, solved from the feet
    /// stated there to within `near`; `None` where it is not.
    #[must_use]
    pub fn stand(&self, s: f64, near: f64) -> Option<Stand> {
        self.kept(self.solved(s, near))
    }

    /// The feet of every section over the whole of `s` of the spine, looked for about those of `a`
    /// and `b`, with the spine on its piece `spine` and support `i` on its piece `[u, v]`,
    /// `pieces[i]`, each carried on past its ends. What holds of them holds of the round's own feet
    /// only as far as they stay on those pieces. `None` where they are not enclosed.
    #[must_use]
    pub fn over(
        &self,
        s: [f64; 2],
        [a, b]: [&Stand; 2],
        spine: usize,
        pieces: [[usize; 2]; 2],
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

    fn solved(&self, s: f64, near: f64) -> solidcore::Result<Stand> {
        self.k.check_cancelled(OP)?;
        let [Some(on0), Some(on1)] = [0, 1].map(|i| self.blend.seed(i)) else {
            return Err(SolidError::invalid_input(OP, "a round without its feet"));
        };
        let stations = on0.knots(None)?.0;
        let (Some(first), Some(last)) = (stations.first(), stations.last()) else {
            return Err(SolidError::invalid_input(
                OP,
                "a round without its stations",
            ));
        };
        let s = s.max(*first).min(*last);
        let (p, q) = (on0.evaluate_point(s)?, on1.evaluate_point(s)?);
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
            [p.x, p.y, q.x, q.y],
            self.offsets,
            self.sides,
            Trunc::new(0, 0)?,
            near,
            options,
        );
        Ok(Stand(Box::new(made.0?.0)))
    }

    fn enclosed(
        &self,
        s: [f64; 2],
        [a, b]: [&Stand; 2],
        spine: usize,
        pieces: [[usize; 2]; 2],
    ) -> solidcore::Result<Option<FeetOver>> {
        self.k.check_cancelled(OP)?;
        let [[u0, v0], [u1, v1]] = pieces;
        let at = SpanAt {
            s: Ivl::new(s[0], s[1]),
            xa: a.0.x.each_ref().map(|x| x.at(0, 0)),
            xb: b.0.x.each_ref().map(|x| x.at(0, 0)),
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
            1,
            self.law.as_ref(),
            any.then_some(&mut *nested),
            [EndContinuation::default(); 2],
        )?;
        Ok(made.map(|e| {
            let of = |i: usize| {
                let [u0, v0, u1, v1] = e.x.each_ref().map(|x| {
                    let x = x.at(i, 0);
                    [x.lo, x.hi]
                });
                [[u0, v0], [u1, v1]]
            };
            FeetOver {
                on: of(0),
                rates: of(1),
                speeds: e.ds,
            }
        }))
    }
}

const OP: &str = "blend_feet::feet";

/// `look` at the feet of the round `definition`, a rolled one, on its net `net`.
///
/// # Errors
///
/// [`Error::Argument`] for another definition or a net that is no spline; the kernel's refusals of
/// the definition, and of a support its certificate does not enclose, as the operation's; a cancel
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
        let feet = of(k, &blend)?;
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
    // a law's radius at its first section stands for the offsets, as the certificate has it
    let first = match (blend.law(), blend.seed(0)) {
        (Some(law), Some(on)) => match on.knots(None)?.0.first() {
            Some(s) => Some(law.evaluate_point(*s)?.x),
            None => None,
        },
        _ => None,
    };
    let law = match (blend.law(), blend.chamfer()) {
        (Some(law), _) => Some(GnLaw::of(law)?),
        (None, Some(chamfer)) => chamfer.station_size().map(GnLaw::from),
        (None, None) if blend.order() == 1 => {
            shared(k, blend, supports, sides)?.map(GnLaw::SharedProfile)
        }
        (None, None) => None,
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
