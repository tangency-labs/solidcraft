//! A procedural blend extended by its definition ([`Surface::extended_by_distance`] on a
//! [`ProceduralBlend`]): across its section, past a side the definition's t runs across.
//!
//! Not upstream: upstream extends a blend's net as any B-spline's (the base class), which
//! leaves the definition behind. Here the result is again a blend: the same definition, its
//! net continued, and its bound against the definition re-derived for the continued part.
//!
//! **Across (t).** The definition's section is exact in t: the chord (order 0, linear,
//! weight 1) or the ball's circle (order 1, the rational quadratic arc with weights 1,
//! `c = cos(theta / 2)`, 1, `c` in `(0, 1]` for an arc under a half turn). Past a foot, the
//! section continued is the same chord or circle. The net is continued Natural across the
//! side ([`Continuity::Natural`] on the net: on its homogeneous rows, the same rational
//! polynomial continued). Its distance from the definition there, at a fixed s (the map
//! `(s, t) = a + b (p, q)` is separable), follows from the source's bound `eps` in closed
//! form: with `W` the section's weight and `V` the net's (polynomials in t of degrees `d_S`
//! and `d_B`), `E = V (W S) - W (V B)` is a polynomial of degree `m = d_S + d_B` with
//! `|E| <= max W max V eps` on the source's t range `[t0, t1]`; past it, by Chebyshev's
//! extremal property, `|E(t)| <= max |E| T_m(x)`, `x = |2 t - t0 - t1| / (t1 - t0)`, so
//!
//! `|S - B|(t) <= eps T_m(x) (max_[t0, t1] W max V) / (min W min V)`
//!
//! over the extension. `W` is 1 for the chord; for the arc `1 - 2 t (1 - t) (1 - c)`: at
//! most `1 + 2 max(0, t (t - 1))` (1 on `[0, 1]`), at least 1 off `(0, 1)` and above 1/2 on
//! it. `max V` is the source net's largest control weight, `min V` the result's least (its
//! convex hull: every weight positive, as the Natural extension proves). The result's
//! bound is `max(eps, eps G + the extension's rounding)`, the growth `G` rounded up.
//!
//! A G^n section (order `n >= 2`) is the same argument with `d_S = 3 n + 1` and its weight
//! `W = A B^n C^n` (`A = (1 - t)^(n+1) + t^(n+1)`, `B = 1 - w + w t`, `C = 1 - w t`), bounded
//! in closed form over a proved range of its thumbweight `w`: a constant one, or the equal
//! area one's enclosure from its certificate's interval Newton roots (the stations' own w's
//! padded would be no proof). `A` grows with `|t - 1/2|`; `B` and `C` are bilinear in `(t,
//! w)`, their extremes at the corners of the (t range) x (w range) box. A corner past which
//! `B` or `C` is not positive is a weight that vanishes: refused.
//!
//! **Along the spine (s).** Past the definition's end station (the side its last or first
//! station, the net on its whole section `t in [0, 1]`, s along u): the definition is
//! continued to a new station `s_new` (its leader and law by their end spans' polynomials,
//! its seeds by a span to the new station, as the construction's seeds are the feet's
//! Hermite curves on the stations), and the net gains that span of the construction's:
//! the stations at the end and at `s_new` solved, the span's Hermite rows
//! ([`span_of_definition`], the construction's `NetForm::span`) certified against the
//! definition ([`gn_certify_span`]'s bound), and joined after the source's net at
//! multiplicity 3 (the construction's own joints), scaled to its weights. A side INSIDE the
//! spine (a piece of the blend cut across it) runs the definition's spans already there
//! first: each span the extension crosses solved and certified the same way, the part of
//! it past the side (or up to `s_new`) its Hermite rows' cubic Bezier cut there (blossoms),
//! each part joined at multiplicity 3 and scaled to the row before it; then past the end
//! as above. The source's net is kept bit for bit; each part's first row is the row before
//! it, so its bound against its span's rows is the joint's row difference
//! ([`net_distance`]). The result's bound: `max(eps, the largest part's certificate +
//! joint, + three floors + rounding)`. The distance is solved as any extension's
//! ([`Surface::extended_by_distance`]), measured on the net; an ask whose station does not
//! solve, whose foot leaves a B-spline support's box (an analytic support continued is still itself), or whose span is not proved, works as one
//! whose weights are not positive: the refusal names the longest that does.
//!
//! **Along the rim of a turned round** ([`along_turned`]): a G^2 round of a circular rim held as
//! its section turned with its leader, a rational circle
//! ([`crate::blend::fillet_section::turned_section`]), goes on by the same section turned
//! further: the spans of that form past the side, exact, up to a whole turn. Where the leader ends
//! before the turn does (a piece cut away from the ring's own start), the definition is turned
//! about the axis by whole spans, which is the same round, so that one leader covers it. The bound
//! is the whole net's certificate, made again.
//!
//! [`gn_certify_span`]: crate::blend::fillet_section::certificate::gn_certify_span
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::{
    keeps, op_err, solve, Continuity, ExtendRefusal, Extended, Local, Made, Net, H, OP, REL, STOP,
};
use crate::blend::fillet_section::continuation::{
    growth, net_weights, section_degree, section_weight_range,
};
use crate::blend::fillet_section::recertify::{
    net_distance, precision_floor, span_of_definition, DefinitionSpan,
};
use crate::blend::fillet_section::recertify::{rebound, recertify_with_thumbweight};
use crate::blend::fillet_section::section::{param, param_in, GN_THUMBWEIGHT_EQUAL_AREA};
use crate::blend::fillet_section::station::GnStation;
use crate::blend::fillet_section::turned_section::{
    over_a_turn, reads_back, AlongPiece, Turned, WholeTurn,
};
use crate::error::surface::SurfaceFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{gamma, CPoint, NOW};
use crate::surface::implicit::AnalyticSupport;
use crate::surface::procedural_blend::ProceduralBlend;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};

/// The blend `pb` extended `distance` past side `side` of `dom` (module docs). Across the
/// section the bound grows from `from`'s, the blend as it stood before this direction's sides
/// grew (`pb` itself when this side is the first): `pb`'s net is `from`'s over `from`'s box,
/// bit for bit, so `from`'s bound holds there and its t range is the source's.
pub(super) fn blend_extended(
    k: &Kernel,
    pb: &ProceduralBlend,
    from: &ProceduralBlend,
    dom: &Extent2d,
    at: &Extent2d,
    side: BoxSide,
    distance: f64,
) -> Result<Option<Extended>> {
    let (a, b, swapped) = pb.definition_map();
    // the definition's s is the net's u, its t the net's v (the other way round swapped)
    if side.is_u() != swapped {
        return along(k, pb, dom, at, side, distance);
    }
    let order = pb.order();
    // the section's degree in t: the chord's 1, the circle's 2, a G^n section's 3 n + 1
    let section_deg = section_degree(order);
    // the caller's blend's net (`ProceduralBlend::create` copies the net it is given as is)
    let source_net = pb.net.gw_nurb().ok_or_else(|| {
        Failure::new(OP, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    // a distance below the net side's resolution: none (the blend as it is)
    let Some(grown) = Surface::from(pb.net.clone()).extended_by_distance(
        k,
        dom,
        side,
        Continuity::Natural,
        distance,
    )?
    else {
        return Ok(None);
    };
    let SurfaceKind::BSpline(net) = grown.surface.kind() else {
        return Err(SolidError::port_invariant(
            OP,
            "the net's extension is not a B-spline",
        ));
    };
    let out_net = net.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the net's extension has no NURB, though the extension built it from a NURB",
            },
        )
    })?;
    // the source's t range: `from`'s box across, where `from`'s bound holds (this side is
    // still `from`'s; the opposite one may have grown already)
    let from_dom = from.net.natural_uv_domain();
    let (lo, hi) = if side.is_u() {
        (from_dom.min().x, from_dom.max().x)
    } else {
        (from_dom.min().y, from_dom.max().y)
    };
    let (ta, tb) = (side.at(dom), if side.is_high() { lo } else { hi });
    let te = side.at(&grown.surface.natural_uv_domain_with_nurb(k)?);
    let t_of = |q: f64| a[1] + b[1] * q;
    let (ts, tf, te) = (t_of(ta), t_of(tb), t_of(te));
    let (t0, t1) = (ts.min(tf), ts.max(tf));
    // (a NaN end fails too)
    if t1.partial_cmp(&t0) != Some(std::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(
            OP,
            "the blend's t range is empty",
        ));
    }
    let net_degree = if side.is_u() {
        source_net.p()
    } else {
        source_net.q()
    };
    let m = section_deg + net_degree;
    let x = (2.0 * te - t0 - t1).abs() / (t1 - t0);
    let (w_hi, w_lo) = section_weight_range(order, [t0, t1], [ts.min(te), ts.max(te)], || {
        thumbweight(k, pb)
    })?;
    // the source's largest weight: `from`'s net's (`pb`'s over the source's box)
    let from_net = from.net.gw_nurb().ok_or_else(|| {
        Failure::new(OP, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let (v_hi, _) = net_weights(from_net);
    let (_, v_lo) = net_weights(out_net);
    if !(v_lo > 0.0 && v_hi.is_finite()) {
        return Err(SolidError::port_invariant(
            OP,
            "a weight of the net is not positive",
        ));
    }
    let growth = growth(m, x, (w_hi, w_lo), (v_hi, v_lo));
    // `from`'s bound: |S - B| over the source's t range [t0, t1], the one `growth` carries past
    // this side; `pb`'s own bound holds over `pb`'s box, the opposite side's extension included
    let certified = from.bound();
    let bound = pb.bound().max(certified * growth + grown.extension) * (1.0 + gamma(2));
    if !bound.is_finite() {
        return Err(SolidError::ExtendRefused {
            operation: OP,
            refusal: ExtendRefusal::NotExact,
            distance: None,
        });
    }
    let mut out = ProceduralBlend {
        net: net.clone(),
        def: pb.def.clone(),
    };
    out.def.bound = bound;
    out.renew();
    Ok(Some(Extended {
        surface: Surface::from(out),
        ..grown
    }))
}

/// The thumbweight of `pb`'s G^n section over its face, `[lo, hi]`: a constant one, or the
/// equal area one's proved enclosure from its certificate's interval Newton roots
/// ([`recertify_with_thumbweight`]).
fn thumbweight(k: &Kernel, pb: &ProceduralBlend) -> Result<[f64; 2]> {
    let tw = pb.definition().thumbweight;
    if tw != GN_THUMBWEIGHT_EQUAL_AREA {
        return Ok([tw, tw]);
    }
    recertify_with_thumbweight(k, pb)?
        .1
        .ok_or(SolidError::Unsupported {
            operation: OP,
            reason: "the equal area thumbweight is not enclosed over the blend",
        })
}

/// Along the spine: the definition continued past its end station and its net by one more
/// span of the construction's (module docs).
fn along(
    k: &Kernel,
    pb: &ProceduralBlend,
    dom: &Extent2d,
    at: &Extent2d,
    side: BoxSide,
    distance: f64,
) -> Result<Option<Extended>> {
    let (a, b, swapped) = pb.definition_map();
    let t_of = |q: f64| a[1] + b[1] * q;
    let (q0, q1) = if swapped {
        (dom.min().x, dom.max().x)
    } else {
        (dom.min().y, dom.max().y)
    };
    let (t0, t1) = (t_of(q0), t_of(q1));
    let t_reversed = if t0 == 0.0 && t1 == 1.0 {
        false
    } else if t0 == 1.0 && t1 == 0.0 {
        true
    } else {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a blend is extended along its spine only on its whole section",
        });
    };
    if let Some(done) = along_turned(k, pb, dom, at, side, distance, [t0, t1])? {
        return Ok(done);
    }
    let def = pb.definition();
    let [seed, _] = &def.seeds;
    let sigma = seed.knots(None)?.0;
    let s_side = a[0] + b[0] * side.at(dom);
    // outward from the side, s grows (`up`) or falls
    let up = side.is_high() == (b[0] > 0.0);
    // the side on the definition's spine: at its end station, or inside it (extended by
    // the definition's spans already there, then past its end)
    let (Some(&first), Some(&last)) = (sigma.first(), sigma.last()) else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the seed curve's knots are empty, though `knots` read them from its NURB, whose knot vector holds degree + 1 knots at each end",
            },
        ));
    };
    let end = if up { last } else { first };
    if !(s_side == end || (s_side > first && s_side < last)) {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "the side is not on the definition's spine",
        });
    }
    // the caller's blend's net (`ProceduralBlend::create` copies the net it is given as is)
    let source_net = pb.net.gw_nurb().ok_or_else(|| {
        Failure::new(OP, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let source = Local::of(source_net, side)?;
    if source.p != 3 {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a blend's net is cubic along its spine",
        });
    }
    let target = pb.bound();
    let rate = b[0].abs();
    // the shortest span the net's knot fixup keeps where two pieces join, as at the side
    let least = source.least_step()?;
    // average span length in s of the source definition, used to pace multi-span
    // continuations past the end station so each added cubic span stays well-conditioned
    let avg_span = if sigma.len() >= 2 {
        (last - first) / ((sigma.len() - 1) as f64)
    } else {
        last - first
    };
    let least_s = least * rate;
    // Cache marched spans past `end` across `solve` probes so bracketing/bisection reuses
    // previously solved spans instead of re-solving from `end` on every probe.
    let march_cache: std::cell::RefCell<MarchCache> =
        std::cell::RefCell::new(MarchCache::new(pb.clone(), end, avg_span.max(least_s)));
    // Cache existing-span solves too (inside [first, last]).
    let existing_cache: std::cell::RefCell<
        std::collections::HashMap<usize, Option<DefinitionSpan>>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
    // the definition and its spans from the side to s_new for the ask e (in the net's
    // parameter), outward, each with its part `[x, y]` in s
    let pieces_of = |e: f64, finalize: bool| -> Result<Option<(ProceduralBlend, Vec<Piece>)>> {
        let ds = e * rate;
        let s_new = if up { s_side + ds } else { s_side - ds };
        let (lo, hi) = if up { (s_side, s_new) } else { (s_new, s_side) };
        let mut pieces = Vec::new();
        // 1. Existing spans of the definition between s_side and end.
        for (idx, (sa, sb)) in sigma.iter().zip(sigma.iter().skip(1)).enumerate() {
            let (x, y) = (sa.max(lo), sb.min(hi));
            if y <= x {
                continue;
            }
            let cached = existing_cache.borrow().get(&idx).cloned();
            let span = match cached {
                Some(Some(sp)) => sp,
                Some(None) => return Ok(None),
                None => {
                    let sp = span_of_ask(span_of_definition(k, pb, idx, target), |span| {
                        feet_on(k, pb, span)
                    })?;
                    existing_cache.borrow_mut().insert(idx, sp.clone());
                    let Some(sp) = sp else {
                        return Ok(None);
                    };
                    sp
                }
            };
            let length = (y - x) / rate;
            // a piece clipped shorter than a span the knot fixup keeps (the side just before a
            // station, or the ask just past one) would join on a knot it merges or spreads
            // (the source's net not kept): an ask that does not work, as a weight not positive
            if length < least {
                return Ok(None);
            }
            pieces.push(Piece {
                span,
                part: [(x - sa) / (sb - sa), (y - sa) / (sb - sa)],
                length,
            });
        }
        if !up {
            pieces.reverse();
        }
        // 2. Continuation past the end station, marched in adaptive cubic spans so long
        // extensions do not blow up the single-span Hermite error or fail certification.
        let past_end = (up && s_new > last) || (!up && s_new < first);
        let next = if past_end {
            let Some((grown_def, extra)) = march_cache
                .borrow_mut()
                .take_to(k, target, s_new, up, rate, least, least_s, finalize)?
            else {
                return Ok(None);
            };
            pieces.extend(extra);
            grown_def
        } else {
            pb.clone()
        };
        if pieces.is_empty() {
            return Ok(None);
        }
        Ok(Some((next, pieces)))
    };
    let made = |e: f64| -> Result<Option<Made>> {
        let Some((_, pieces)) = pieces_of(e, false)? else {
            return Ok(None);
        };
        let (ext, rows) = pieces_rows(&source, &pieces, up, t_reversed)?;
        // the pieces' own bounds wait for the met ask: here only that they are finite
        for (piece, scale) in &rows {
            if !piece_distance(piece, *scale)?.is_finite() {
                return Ok(None);
            }
        }
        let grown = source.joined(ext, &joints(source.end()?, e, &pieces))?;
        let mut grown = grown;
        // the scaled points' rounding, one product each, and each part's subdivision (three
        // levels of convex combinations, the part's ends a few more)
        grown.err = gamma(16) * grown.size();
        let bound = grown.bound();
        let out = grown.surface(side)?;
        Ok(Some((
            Some(Surface::from(BSplineSurface::from_gw_nurb(&out))),
            bound,
        )))
    };
    let across =
        |m: &Option<Surface>| match m.as_ref().map(|s| s.length_across_side(k, at, side, REL)) {
            None | Some(Err(SolidError::NotConverged { .. })) => Ok(None),
            Some(Ok(a)) => Ok(Some(a)),
            Some(Err(e)) => Err(e),
        };
    // a distance below the side's resolution: none (the blend as it is)
    let Some(((surface, extension), enclosure)) = solve(&made, &across, &source, distance)? else {
        return Ok(None);
    };
    let net = &grown_net(surface, source_net, side)?;
    let out_net = net.gw_nurb().ok_or_else(op_err)?;
    // the met ask's definition again (the same solves and certificates, deterministic);
    // past the end station its seeds the feet's Hermite curves on its new span's
    // stations; each piece's bound against its span
    let grown_end = Local::of(out_net, side)?.end()?;
    let e = grown_end - source.end()?;
    let (next, pieces) = pieces_of(e, true)?.ok_or_else(op_err)?;
    let (_, rows) = pieces_rows(&source, &pieces, up, t_reversed)?;
    let mut piece = 0.0_f64;
    for (p, (r, scale)) in pieces.iter().zip(&rows) {
        piece = piece.max(p.span.certified + piece_distance(r, *scale)?);
    }
    let floor = 3.0 * precision_floor(k, next.supports(), next.order(), net)?;
    let mut out = ProceduralBlend {
        net: net.clone(),
        def: next.def,
    };
    out.def.bound = pb.bound().max(piece + floor + extension) * (1.0 + gamma(2));
    out.renew();
    Ok(Some(Extended {
        surface: Surface::from(out),
        source: 0.0,
        extension,
        across: enclosure,
        dom: *dom,
        sides: BoxSide::ALL,
    }))
}

/// The net an extension along the spine was solved on, its source's part checked kept.
fn grown_net(surface: Option<Surface>, source: &Net, side: BoxSide) -> Result<BSplineSurface> {
    let surface = surface.ok_or_else(op_err)?;
    let SurfaceKind::BSpline(net) = surface.kind() else {
        return Err(SolidError::port_invariant(
            OP,
            "the extension is not a B-spline",
        ));
    };
    let out = net.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the blend's extension has no NURB, though `made` built it from a NURB",
            },
        )
    })?;
    if !keeps(source, out, side)? {
        return Err(SolidError::port_invariant(
            OP,
            "the extension moved the source's net",
        ));
    }
    Ok(net.clone())
}

/// `made`, or `None` where it failed other than by a cancel or an empty fuel tank.
fn or_none<T>(made: Result<Option<T>>) -> Result<Option<T>> {
    match made {
        Err(e) if e.is_cancelled() || e.is_out_of_fuel() => Err(e),
        made => Ok(made.unwrap_or(None)),
    }
}

/// [`over_a_turn`], its leader and seeds run on where the turn ends past them, with its form.
fn whole_turn(
    k: &Kernel,
    pb: &ProceduralBlend,
    far: f64,
    up: bool,
) -> Result<Option<(Turned, WholeTurn)>> {
    let Some(mut whole) = over_a_turn(k, pb, far, up)? else {
        return Ok(None);
    };
    // (a leader that reaches it is itself)
    whole.blend = continued_definition(&whole.blend, whole.end, up)?;
    Ok(Turned::of(k, &whole.blend)?.map(|form| (form, whole)))
}

/// [`along`] of a round whose net is its section turned with its leader (module docs), over the
/// section's `t`; the outer `None` for any other net.
#[allow(clippy::option_option, clippy::type_complexity)] // outer: no such net, inner: not carried on
fn along_turned(
    k: &Kernel,
    pb: &ProceduralBlend,
    dom: &Extent2d,
    at: &Extent2d,
    side: BoxSide,
    distance: f64,
    t: [f64; 2],
) -> Result<Option<Option<Extended>>> {
    let def = pb.definition();
    if def.order != 2 || !def.leader.is_rational()? {
        return Ok(None);
    }
    let Some(form) = or_none(Turned::of(k, pb))? else {
        return Ok(None);
    };
    let source_net = pb.net.gw_nurb().ok_or_else(op_err)?;
    let source = Local::of(source_net, side)?;
    if source.p != def.leader.degree()? || source.rows.len() != form.width() || !source.rational {
        return Ok(None);
    }
    let (a, b, _) = pb.definition_map();
    let (lo, hi) = if side.is_u() {
        (dom.min().x, dom.max().x)
    } else {
        (dom.min().y, dom.max().y)
    };
    let (near, far) = if side.is_high() { (hi, lo) } else { (lo, hi) };
    let (near, far) = (a[0] + b[0] * near, a[0] + b[0] * far);
    let (up, rate) = (near > far, b[0].abs());
    let way = if up { rate } else { -rate };

    let whole = or_none(whole_turn(k, pb, far, up))?;
    let least = source.least_step()?;
    let end = source.end()?;
    // by the round's own definition where its leader reaches, else by that one
    let pieces_of = |e: f64| -> Result<Option<((Vec<AlongPiece>, f64), bool)>> {
        let ask = [near, near + way * e];
        let own = form.along(&def.leader, ask, t, least * rate)?;
        match (own, &whole) {
            (Some(own), _) => Ok(Some((own, false))),
            (None, Some((form, whole))) => {
                let leader = &whole.blend.definition().leader;
                let ask = ask.map(|s| s + whole.shift);
                let pieces = form.along(leader, ask, t, least * rate)?;
                Ok(pieces.map(|pieces| (pieces, true)))
            }
            (None, None) => Ok(None),
        }
    };
    let made = |e: f64| -> Result<Option<Made>> {
        let Some(((pieces, rounding), _)) = pieces_of(e)? else {
            return Ok(None);
        };
        let mut ext: Vec<Vec<H>> = vec![Vec::new(); source.rows.len()];
        let mut knots = Vec::new();
        // each piece scaled to the weight of the row before it
        let mut before = source
            .rows
            .first()
            .and_then(|r| r.last())
            .ok_or_else(op_err)?[3];
        let (mut reached, mut err) = (end, 0.0_f64);
        for (i, (net, length)) in pieces.iter().enumerate() {
            let weight = |row: Option<&Vec<(Vec3, f64)>>| {
                row.and_then(|r| r.first()).map(|x| x.1).ok_or_else(op_err)
            };
            let scale = before / weight(net.first())?;
            for row in net.iter().skip(1) {
                for (x, &(p, w)) in ext.iter_mut().zip(row) {
                    x.push([p.x, p.y, p.z, w].map(|c| scale * c));
                }
            }
            before = scale * weight(net.last())?;
            err = err.max(scale * rounding);
            reached += length / rate;
            if i + 1 == pieces.len() {
                knots.extend(vec![end + e; source.p + 1]);
            } else {
                knots.extend(vec![reached; source.p]);
            }
        }
        let mut grown = source.joined(ext, &knots)?;
        if !grown.is_positive() {
            return Ok(None);
        }
        // (and the points' own rounding: a sum of three products, scaled)
        grown.err = err + gamma(8) * grown.size();
        grown.err_w = grown.err;
        let bound = grown.bound();
        let out = grown.surface(side)?;
        Ok(Some((
            Some(Surface::from(BSplineSurface::from_gw_nurb(&out))),
            bound,
        )))
    };
    let across =
        |m: &Option<Surface>| match m.as_ref().map(|s| s.length_across_side(k, at, side, REL)) {
            None | Some(Err(SolidError::NotConverged { .. })) => Ok(None),
            Some(Ok(a)) => Ok(Some(a)),
            Some(Err(e)) => Err(e),
        };
    let refused = |refusal, distance| {
        Err(SolidError::ExtendRefused {
            operation: OP,
            refusal,
            distance,
        })
    };
    // no further than the turn the round leaves open, as Natural on a row that closes
    if let Some((_, WholeTurn { turn, .. })) = &whole {
        let left = (turn - (near - far).abs()) / rate;
        if left < least {
            return refused(ExtendRefusal::OverATurn, None);
        }
        let most = match made(left)? {
            Some(m) => across(&m.0)?.filter(|a| a.converged),
            None => None,
        };
        if let Some(most) = most.filter(|a| distance > a.enclosure.upper * (1.0 + STOP)) {
            return refused(ExtendRefusal::OverATurn, Some(most.enclosure.lower));
        }
    }
    let Some(((surface, extension), enclosure)) = solve(&made, &across, &source, distance)? else {
        return Ok(Some(None));
    };
    let net = grown_net(surface, source_net, side)?;
    let e = Local::of(net.gw_nurb().ok_or_else(op_err)?, side)?.end()? - end;
    let mut def = pb.def.clone();
    if let (Some((_, true)), Some((_, whole))) = (pieces_of(e)?, &whole) {
        def = whole.blend.def.clone();
        def.map_a[0] += whole.shift;
    }
    let mut out = ProceduralBlend { net, def };
    out.renew();
    // the whole net proved again, as an edited one: its new part is the form to rounding, so its
    // bound is the source's or the rounding of a longer net
    let Some(bound) = rebound(k, &out, 4.0 * pb.bound())? else {
        return refused(ExtendRefusal::NotExact, None);
    };
    out.def.bound = pb.bound().max(bound) * (1.0 + gamma(2));
    if !reads_back(k, &out)? {
        return refused(ExtendRefusal::NotExact, None);
    }
    Ok(Some(Some(Extended {
        surface: Surface::from(out),
        source: 0.0,
        extension,
        across: enclosure,
        dom: *dom,
        sides: BoxSide::ALL,
    })))
}

/// One span of a definition an extension along its spine runs: the span, the part of it
/// it runs (`[x, y]` of its own parameter in `[0, 1]`, in s's direction) and that part's
/// length in the net's parameter.
#[derive(Clone)]
struct Piece {
    span: DefinitionSpan,
    part: [f64; 2],
    length: f64,
}

/// The span an ask along the spine runs (`span`, [`span_of_definition`]'s), or `None` for an
/// ask that does not work, as a weight not positive: a station that does not solve, a foot
/// off its support (`feet`, [`feet_on`]), a span not proved, or a span that failed with an
/// invalid input or a routine's failure ([`SolidError::is_failed_routine`]). Work given up (a
/// cancellation, or a certificate that spent its work budget:
/// [`SolidError::is_unported_or_cancelled`]) is passed on, never another ask.
pub(super) fn span_of_ask(
    span: Result<DefinitionSpan>,
    feet: impl FnOnce(&DefinitionSpan) -> Result<bool>,
) -> Result<Option<DefinitionSpan>> {
    Ok(Some(match span {
        Ok(span) if span.certified.is_finite() && feet(&span)? => span,
        Ok(_) | Err(SolidError::InvalidInput { .. }) => return Ok(None),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) if e.is_failed_routine() => return Ok(None),
        Err(e) => return Err(e),
    }))
}

/// The knots after the source's joint for `pieces` from `end` by `e` in all: each part's
/// end at multiplicity 3 (the construction's own joints), the last clamped (4), at exactly
/// `end + e`.
fn joints(end: f64, e: f64, pieces: &[Piece]) -> Vec<f64> {
    let mut knots = Vec::new();
    let mut at = end;
    let n = pieces.len();
    for (i, p) in pieces.iter().enumerate() {
        if i + 1 == n {
            knots.extend([end + e; 4]);
        } else {
            at += p.length;
            knots.extend([at; 3]);
        }
    }
    knots
}

/// The cubic Bezier `p` over `[t0, t1]` of its parameter: its blossoms `B(t0^(3-i), t1^i)`.
fn sub_bezier(p: [H; 4], t0: f64, t1: f64) -> [H; 4] {
    let blossom = |u: [f64; 3]| -> H {
        let mut q = p;
        for (level, &t) in u.iter().enumerate() {
            for i in 0..3 - level {
                if let (Some(&a), Some(&b)) = (q.get(i), q.get(i + 1)) {
                    if let Some(x) = q.get_mut(i) {
                        *x = super::lin(1.0 - t, a, t, b);
                    }
                }
            }
        }
        q.first().copied().unwrap_or([f64::NAN; 4])
    };
    [
        blossom([t0, t0, t0]),
        blossom([t0, t0, t1]),
        blossom([t0, t1, t1]),
        blossom([t1, t1, t1]),
    ]
}

/// The extension's rows past the source's joint for `pieces` (outward), each part's rows
/// scaled to the weight of the row before it (the source's joint row for the first), and
/// for each piece its rows against its span's ([`piece_distance`]) with its scale.
#[allow(clippy::type_complexity)]
fn pieces_rows(
    source: &Local,
    pieces: &[Piece],
    up: bool,
    t_reversed: bool,
) -> Result<(Vec<Vec<H>>, Vec<(Vec<(Vec<H>, Vec<H>)>, f64)>)> {
    let mut ext: Vec<Vec<H>> = vec![Vec::new(); source.rows.len()];
    let mut out = Vec::new();
    // the row before each piece, across: the source's joint row first
    let mut before: Vec<H> = source
        .rows
        .iter()
        .map(|r| r.last().copied().ok_or_else(op_err))
        .collect::<Result<_>>()?;
    for p in pieces {
        let ld = p.span.ld;
        if source.rows.len() != ld {
            return Err(SolidError::port_invariant(
                OP,
                "the net is not the section's width",
            ));
        }
        // the span's part at across index j, outward from the joint
        let part = |j: usize| -> Result<[H; 4]> {
            let span_j = if t_reversed {
                ld.checked_sub(1)
                    .and_then(|last| last.checked_sub(j))
                    .ok_or_else(op_err)?
            } else {
                j
            };
            let mut c = [[0.0; 4]; 4];
            for (i, ci) in c.iter_mut().enumerate() {
                let at = i
                    .checked_mul(ld)
                    .and_then(|x| x.checked_add(span_j))
                    .ok_or_else(op_err)?;
                let (q, w) = (
                    p.span.homog.get(at).ok_or_else(op_err)?,
                    p.span.weights.get(at).ok_or_else(op_err)?,
                );
                *ci = [q.x, q.y, q.z, *w];
            }
            let mut sub = sub_bezier(c, p.part[0], p.part[1]);
            if !up {
                sub.reverse();
            }
            Ok(sub)
        };
        let (Some(b0), Ok(h0)) = (before.first(), part(0)) else {
            return Err(op_err());
        };
        let scale = b0[3] / h0[0][3];
        let mut rows = Vec::new();
        for (j, (e, bj)) in ext.iter_mut().zip(before.iter_mut()).enumerate() {
            let h = part(j)?;
            let (mut hs, mut bs) = (vec![h[0]], vec![*bj]);
            for x in h.iter().skip(1) {
                let y = x.map(|c| scale * c);
                e.push(y);
                hs.push(*x);
                bs.push(y);
            }
            *bj = *bs.last().ok_or_else(op_err)?;
            rows.push((bs, hs));
        }
        out.push((rows, scale));
    }
    Ok((ext, out))
}

/// `|B - H|` over the piece: `piece[j]` the net's rows along s at across index j (the
/// source's joint row, then the scaled span rows) and the span's own rows (scaled by
/// `scale`, the same surface), as [`net_distance`] bounds two nets.
fn piece_distance(piece: &[(Vec<H>, Vec<H>)], scale: f64) -> Result<f64> {
    let hpt = |x: &H| (Vec3::new(x[0], x[1], x[2]), x[3]);
    let len = piece.first().map_or(0, |(b, _)| b.len());
    let b: Vec<Vec<(Vec3, f64)>> = (0..len)
        .map(|i| {
            piece
                .iter()
                .filter_map(|(b, _)| b.get(i))
                .map(hpt)
                .collect()
        })
        .collect();
    let h: Vec<Vec<(Vec3, f64)>> = (0..len)
        .map(|i| {
            piece
                .iter()
                .filter_map(|(_, h)| h.get(i))
                .map(|x| hpt(&x.map(|c| scale * c)))
                .collect()
        })
        .collect();
    net_distance(&b, &h)
}

/// A curve of the definition (its leader, law or a seed) continued to `s_new` past its
/// high end (`up`) or its low end: its end span's polynomial continued
/// ([`Local::natural`]), its own points and knots kept. A curve already reaching `s_new`
/// is itself.
fn continued_curve(c: &BSplineCurve, s_new: f64, up: bool) -> Result<BSplineCurve> {
    let (knots, mult) = c.knots(None)?;
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return Err(op_err());
    };
    if (up && s_new <= hi) || (!up && s_new >= lo) {
        return Ok(c.clone());
    }
    let p = c.degree()?;
    let cps = c.control_points()?;
    let rational = cps.iter().any(|x| x.w != NOW);
    let mut all = Vec::new();
    for (&k, &m) in knots.iter().zip(&mult) {
        all.extend(std::iter::repeat_n(k, m));
    }
    let row: Vec<H> = cps
        .iter()
        .map(|x| {
            if x.w == NOW {
                [x.x, x.y, x.z, 1.0]
            } else {
                [x.x, x.y, x.z, x.w]
            }
        })
        .collect();
    let mut l = Local {
        rows: vec![row],
        knots: all,
        p,
        rational,
        err: 0.0,
        err_w: 0.0,
        q: 0,
        frame: None,
        across: Vec::new(),
    };
    if !up {
        l.reverse();
    }
    let e = if up { s_new - hi } else { lo - s_new };
    let mut grown = l.natural(e)?;
    if !up {
        grown.reverse();
    }
    let row = grown.rows.into_iter().next().ok_or_else(op_err)?;
    let pw: Vec<CPoint> = row
        .iter()
        .map(|x| CPoint::new(x[0], x[1], x[2], if rational { x[3] } else { NOW }))
        .collect();
    let curve = crate::nurbs::crv_basic::Curve::new(pw, p, grown.knots)?;
    let mut out = BSplineCurve::from_gw_nurb(c.dim(), &curve);
    out.set_out_of_bounds_enabled(true);
    Ok(out)
}

/// The definition continued to `s_new` past its end station (`up`: its last), on the
/// source's net: its leader and law continued ([`continued_curve`]), and its seeds given a
/// station at `s_new`, their end span continued (the stations' Newton guesses there).
fn continued_definition(pb: &ProceduralBlend, s_new: f64, up: bool) -> Result<ProceduralBlend> {
    let mut next = pb.clone();
    let d = &mut next.def;
    d.leader = continued_curve(&d.leader, s_new, up)?;
    if let Some(l) = d.law.as_ref() {
        d.law = Some(continued_curve(l, s_new, up)?);
    }
    for sd in &mut d.seeds {
        *sd = continued_curve(sd, s_new, up)?;
    }
    next.renew();
    Ok(next)
}

/// The seeds as the feet's Hermite curves on the stations (as the construction makes
/// them): each seed's new span's three points from the end span's stations `[lo, hi]` (in
/// s), its own points before kept.
fn hermite_seeds(next: &mut ProceduralBlend, stations: &[GnStation], up: bool) -> Result<()> {
    let (Some(lo), Some(hi)) = (stations.first(), stations.get(1)) else {
        return Err(op_err());
    };
    let h = hi.s - lo.s;
    for (f, sd) in next.def.seeds.iter_mut().enumerate() {
        let v = |st: &GnStation| Vec3::new(param(st, 2 * f, 0, 0), param(st, 2 * f + 1, 0, 0), 0.0);
        let d = |st: &GnStation| Vec3::new(param(st, 2 * f, 1, 0), param(st, 2 * f + 1, 1, 0), 0.0);
        let d_in = |st: &GnStation| {
            Vec3::new(
                param_in(st, 2 * f, 1, 0),
                param_in(st, 2 * f + 1, 1, 0),
                0.0,
            )
        };
        let mut cps: Vec<CPoint> = sd.control_points()?.to_vec();
        let len = cps.len();
        // the span's inner points and its new end: the seed's own joint point kept
        let new = if up {
            [
                v(lo) + d(lo) * (h / 3.0),
                v(hi) - d_in(hi) * (h / 3.0),
                v(hi),
            ]
        } else {
            [
                v(lo),
                v(lo) + d(lo) * (h / 3.0),
                v(hi) - d_in(hi) * (h / 3.0),
            ]
        };
        let first = if up {
            len.checked_sub(3).ok_or_else(op_err)?
        } else {
            0
        };
        let at = [first, first + 1, first + 2];
        for (i, x) in at.into_iter().zip(new) {
            let c = cps.get_mut(i).ok_or_else(op_err)?;
            *c = CPoint::new(x.x, x.y, c.z, c.w);
        }
        let (knots, mult) = sd.knots(None)?;
        let mut all = Vec::new();
        for (&k, &m) in knots.iter().zip(&mult) {
            all.extend(std::iter::repeat_n(k, m));
        }
        let curve = crate::nurbs::crv_basic::Curve::new(cps, sd.degree()?, all)?;
        let mut out = BSplineCurve::from_gw_nurb(sd.dim(), &curve);
        out.set_out_of_bounds_enabled(true);
        *sd = out;
    }
    Ok(())
}

/// Whether every foot of the span's stations is on its support: on its natural box, or
/// anywhere on an analytic support (plane, cone, sphere, torus). The stations are solved on
/// the support's net continued past its knots ([`crate::blend::fillet_section::station`]);
/// an analytic's net continued is still on the analytic (its implicit equation composed
/// with the homogeneous net is a polynomial identity, so it holds on the continuation,
/// wherever the weight is not zero), so a foot off its box is still on the surface. A
/// B-spline's continuation is no longer its face's surface: a foot off its box is not on it.
fn feet_on(k: &Kernel, pb: &ProceduralBlend, span: &DefinitionSpan) -> Result<bool> {
    for (f, support) in pb.supports().into_iter().enumerate() {
        if AnalyticSupport::of(support).is_some() {
            let finite = span.stations.iter().all(|st| {
                param(st, 2 * f, 0, 0).is_finite() && param(st, 2 * f + 1, 0, 0).is_finite()
            });
            if !finite {
                return Ok(false);
            }
            continue;
        }
        let b = support.natural_uv_domain_with_nurb(k)?;
        for st in &span.stations {
            let (u, v) = (param(st, 2 * f, 0, 0), param(st, 2 * f + 1, 0, 0));
            if !(u >= b.min().x && u <= b.max().x && v >= b.min().y && v <= b.max().y) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Maximum number of cubic spans added past a blend's end station in a single spine extension.
const MAX_EXT_SPANS: usize = 32;

/// One marched span past the definition's end station, with the definition after its
/// certified Hermite seeds were installed.
struct MarchedSpan {
    s_start: f64,
    s_end: f64,
    span: DefinitionSpan,
    def_after: ProceduralBlend,
}

/// Incremental prefix cache of spans marched outward past a blend's end station.
struct MarchCache {
    base: ProceduralBlend,
    start_s: f64,
    cur_def: ProceduralBlend,
    s_cur: f64,
    h_cur: f64,
    spans: Vec<MarchedSpan>,
    /// True once further marching past `s_cur` cannot advance (failed certification or hit cap).
    blocked: bool,
}

impl MarchCache {
    fn new(base: ProceduralBlend, start_s: f64, h_init: f64) -> Self {
        Self {
            cur_def: base.clone(),
            base,
            start_s,
            s_cur: start_s,
            h_cur: h_init,
            spans: Vec::new(),
            blocked: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn take_to(
        &mut self,
        k: &Kernel,
        target: f64,
        s_new: f64,
        up: bool,
        rate: f64,
        least: f64,
        least_s: f64,
        finalize: bool,
    ) -> Result<Option<(ProceduralBlend, Vec<Piece>)>> {
        let total = (s_new - self.start_s).abs();
        if total / rate < least {
            return Ok(None);
        }
        // Extend cached prefix until it reaches or passes `s_new`.
        while if up {
            self.s_cur < s_new
        } else {
            self.s_cur > s_new
        } {
            if self.blocked || self.spans.len() >= MAX_EXT_SPANS {
                self.blocked = true;
                return Ok(None);
            }
            // Always march at the natural adaptive step `self.h_cur` (never shrink `self.h_cur`
            // because of a small probe `rem`, since the final span is sliced cleanly via `part`).
            let mut h = self.h_cur.max(least_s);
            let mut accepted = None;
            loop {
                let s_next = if up { self.s_cur + h } else { self.s_cur - h };
                let span_len = (s_next - self.s_cur).abs();
                if span_len / rate < least {
                    break;
                }
                let mut cand = continued_definition(&self.cur_def, s_next, up)?;
                let sig = cand
                    .definition()
                    .seeds
                    .first()
                    .ok_or_else(op_err)?
                    .knots(None)?
                    .0;
                let idx = if up {
                    sig.len().checked_sub(2).ok_or_else(op_err)?
                } else {
                    0
                };
                let span = span_of_ask(span_of_definition(k, &cand, idx, target), |sp| {
                    feet_on(k, &cand, sp)
                })?;
                let can_halve = h * 0.5 >= least_s && self.spans.len() + 1 < MAX_EXT_SPANS;
                match span {
                    Some(sp) if !(sp.certified > 2.0 * target && can_halve) => {
                        hermite_seeds(&mut cand, &sp.stations, up)?;
                        accepted = Some((cand, sp, s_next, span_len));
                        break;
                    }
                    _ if can_halve => {
                        h *= 0.5;
                    }
                    _ => break,
                }
            }
            let Some((cand, sp, s_next, span_len)) = accepted else {
                self.blocked = true;
                return Ok(None);
            };
            if sp.certified <= target {
                self.h_cur = span_len * 1.5;
            } else {
                self.h_cur = span_len;
            }
            let s_start = self.s_cur;
            self.s_cur = s_next;
            self.cur_def = cand.clone();
            self.spans.push(MarchedSpan {
                s_start,
                s_end: s_next,
                span: sp,
                def_after: cand,
            });
        }

        // Assemble pieces covering [start_s, s_new] from cached spans.
        let mut pieces = Vec::new();
        let mut last_full_def = self.base.clone();
        for ms in &self.spans {
            let full_len = (ms.s_end - ms.s_start).abs();
            let past = if up {
                ms.s_end <= s_new
            } else {
                ms.s_end >= s_new
            };
            if past {
                pieces.push(Piece {
                    span: ms.span.clone(),
                    part: [0.0, 1.0],
                    length: full_len / rate,
                });
                last_full_def = ms.def_after.clone();
                if (ms.s_end - s_new).abs() <= 1e-12 * total.max(1.0) {
                    return Ok(Some((last_full_def, pieces)));
                }
            } else {
                // Partial final span from ms.s_start to s_new.
                let partial_len = (s_new - ms.s_start).abs();
                if partial_len / rate < least {
                    return Ok(None);
                }
                if finalize {
                    let mut cand = continued_definition(&last_full_def, s_new, up)?;
                    let sig = cand
                        .definition()
                        .seeds
                        .first()
                        .ok_or_else(op_err)?
                        .knots(None)?
                        .0;
                    let idx = if up {
                        sig.len().checked_sub(2).ok_or_else(op_err)?
                    } else {
                        0
                    };
                    let Some(sp) = span_of_ask(span_of_definition(k, &cand, idx, target), |sp| {
                        feet_on(k, &cand, sp)
                    })?
                    else {
                        return Ok(None);
                    };
                    hermite_seeds(&mut cand, &sp.stations, up)?;
                    pieces.push(Piece {
                        span: sp,
                        part: [0.0, 1.0],
                        length: partial_len / rate,
                    });
                    return Ok(Some((cand, pieces)));
                }
                let frac = partial_len / full_len;
                let part = if up { [0.0, frac] } else { [1.0 - frac, 1.0] };
                pieces.push(Piece {
                    span: ms.span.clone(),
                    part,
                    length: partial_len / rate,
                });
                return Ok(Some((ms.def_after.clone(), pieces)));
            }
        }
        Ok(Some((last_full_def, pieces)))
    }
}
