//! Exact analytic circular arc clipping (`Seg2::Arc` with `0 < |sweep| < TAU`).
//!
//! Every arc with `|sweep| > PI` is split at its midpoint into two minor arcs
//! (`0 < |sweep| <= PI`), so membership of a circle point in the open arc reduces
//! to a single chord half-plane test (`orient(a, b, P) * sweep_sign < 0`) with no
//! inverse trigonometry.

use std::f64::consts::PI;

use super::circle::{dist_sq_minus_sq_sign, square_root, Circle};
use super::{
    difference, event, orient, product, Bound, Budget, Event, Exact, Frame, Invalid, Key, Line,
    Result, Site, Vec2, MAX_LENGTH_MM, UNCERTAIN,
};
use crate::prism::profile::line_family::support::HatchVec;

/// Maximum trig-rounding gap accepted when closing an arc endpoint against an
/// adjacent segment endpoint, delegated to `cad_geom::profile::arc_closure_tol`.
pub(super) fn arc_closure_tol(a: Vec2, b: Vec2, radius: f64) -> f64 {
    cad_geom::profile::arc_closure_tol(
        cad_values::Vec2::new(a.x, a.y),
        cad_values::Vec2::new(b.x, b.y),
        radius,
    )
}

/// One minor circular arc (`0 < |sweep| <= PI`) between exact shared loop vertices `a` and `b`.
#[derive(Clone, Copy, Debug)]
pub(super) struct ArcEdge {
    pub(super) center: Vec2,
    pub(super) radius: f64,
    pub(super) a: Vec2,
    pub(super) b: Vec2,
    pub(super) a_key: usize,
    pub(super) b_key: usize,
    pub(super) ccw: bool,
    pub(super) arc_id: usize,
    pub(super) loop_idx: usize,
}

impl ArcEdge {
    /// Checks that the arc's supporting circle stays within `[-MAX_LENGTH_MM, MAX_LENGTH_MM]`.
    pub(super) fn check_bounds(&self, budget: &mut Budget) -> Result<()> {
        let radius_bound = Bound::point(self.radius)?;
        for component in [self.center.x, self.center.y] {
            budget.work(1)?;
            let center_bound = Bound::point(component)?;
            if center_bound.sub(radius_bound)?.lo < -MAX_LENGTH_MM
                || center_bound.add(radius_bound)?.hi > MAX_LENGTH_MM
            {
                return Err(Invalid("arc hatch boundary exceeds coordinate limit"));
            }
        }
        Ok(())
    }

    /// Supporting full circle of this arc.
    pub(super) fn circle(self) -> Circle {
        Circle {
            center: self.center,
            radius: self.radius,
        }
    }

    /// Certified conservative XY bounding box `[x_lo, x_hi, y_lo, y_hi]`.
    pub(super) fn xy_bounds(&self, budget: &mut Budget) -> Result<[f64; 4]> {
        budget.work(1)?;
        let mut x_lo = self.a.x.min(self.b.x);
        let mut x_hi = self.a.x.max(self.b.x);
        let mut y_lo = self.a.y.min(self.b.y);
        let mut y_hi = self.a.y.max(self.b.y);
        let cx = Bound::point(self.center.x)?;
        let cy = Bound::point(self.center.y)?;
        let r = Bound::point(self.radius)?;
        let cardinals = [
            (Vec2::new(self.center.x + self.radius, self.center.y), 0u8),
            (Vec2::new(self.center.x - self.radius, self.center.y), 1u8),
            (Vec2::new(self.center.x, self.center.y + self.radius), 2u8),
            (Vec2::new(self.center.x, self.center.y - self.radius), 3u8),
        ];
        for (pt, kind) in cardinals {
            if self.may_contain_point(pt)? {
                match kind {
                    0 => x_hi = x_hi.max(cx.add(r)?.hi),
                    1 => x_lo = x_lo.min(cx.sub(r)?.lo),
                    2 => y_hi = y_hi.max(cy.add(r)?.hi),
                    _ => y_lo = y_lo.min(cy.sub(r)?.lo),
                }
            }
        }
        Ok([x_lo, x_hi, y_lo, y_hi])
    }

    /// Certified normal interval `[h_lo, h_hi]` of this arc in `frame`.
    pub(super) fn normal_bounds(&self, frame: &Frame, budget: &mut Budget) -> Result<(f64, f64)> {
        budget.work(1)?;
        let (_, a_h) = frame.project(self.a)?;
        let (_, b_h) = frame.project(self.b)?;
        let mut lo = a_h.lo.min(b_h.lo);
        let mut hi = a_h.hi.max(b_h.hi);
        let (c_lo, c_hi) = self.circle().normal_bounds(frame, budget)?;
        let n = frame.normal();
        let n_len = n.len();
        if n_len > 0.0 && n_len.is_finite() {
            let ux = n.x / n_len;
            let uy = n.y / n_len;
            let p_hi = Vec2::new(
                self.center.x + ux * self.radius,
                self.center.y + uy * self.radius,
            );
            let p_lo = Vec2::new(
                self.center.x - ux * self.radius,
                self.center.y - uy * self.radius,
            );
            if self.may_contain_point(p_hi)? {
                hi = hi.max(c_hi);
            }
            if self.may_contain_point(p_lo)? {
                lo = lo.min(c_lo);
            }
        } else {
            lo = lo.min(c_lo);
            hi = hi.max(c_hi);
        }
        let bounds = Bound::new(lo, hi)?;
        Ok((bounds.lo, bounds.hi))
    }

    /// Returns `true` if `p` lies on the arc side of chord `a -> b` (or on the chord).
    fn may_contain_point(&self, p: Vec2) -> Result<bool> {
        let side = orient(self.a, self.b, p)?;
        Ok(if self.ccw { side <= 0 } else { side >= 0 })
    }

    /// Emits all contact and crossing events of `self` with `line`.
    ///
    /// Uses the same half-open `(h > h_0)` parity invariant as straight edges:
    /// an on-line endpoint toggles parity iff the arc immediately leaves that
    /// endpoint into the positive-normal half-plane.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn events(
        &self,
        line: &Line<'_>,
        a_t: Bound,
        b_t: Bound,
        a_h: Bound,
        b_h: Bound,
        emit_a_vertex: bool,
        events: &mut Vec<Event>,
        budget: &mut Budget,
    ) -> Result<()> {
        budget.work(1)?;
        let offset = line.offset;
        let a_sign = if let Ok(sign) = a_h.sub(offset)?.sign() {
            sign
        } else {
            budget.work(1)?;
            line.scaled_height(self.a)?.bound()?.sign()?
        };
        let b_sign = if let Ok(sign) = b_h.sub(offset)?.sign() {
            sign
        } else {
            budget.work(1)?;
            line.scaled_height(self.b)?.bound()?.sign()?
        };

        if emit_a_vertex && a_sign == 0 {
            event(
                events,
                Event {
                    at: a_t,
                    key: Key::Vertex(self.a_key),
                    toggle: false,
                    boundary: 0,
                    site: Site::Point(self.a),
                },
                budget,
            )?;
        }

        let normal = line.frame.normal();
        if a_sign == 0 && enters_above(self.a, self.center, self.ccw, normal, budget)? {
            event(
                events,
                Event {
                    at: a_t,
                    key: Key::Vertex(self.a_key),
                    toggle: true,
                    boundary: 0,
                    site: Site::Point(self.a),
                },
                budget,
            )?;
        }
        if b_sign == 0 && enters_above(self.b, self.center, !self.ccw, normal, budget)? {
            event(
                events,
                Event {
                    at: b_t,
                    key: Key::Vertex(self.b_key),
                    toggle: true,
                    boundary: 0,
                    site: Site::Point(self.b),
                },
                budget,
            )?;
        }

        // A line meets a circle in at most two points: if both distinct endpoints
        // lie on the line, there are zero interior intersections.
        if a_sign == 0 && b_sign == 0 {
            return Ok(());
        }

        let (center_t, _) = line.frame.project(self.center)?;
        let radius = Exact::sum(&[self.radius])?;
        let squared = Exact::product(&radius, &radius)?;
        let height = line.scaled_height(self.center)?;
        let norm_squared = line.frame.norm_squared;
        let discriminant = Exact::product(&squared, &line.norm)?
            .plus_product(&height.clone().neg(), &height)?
            .bound()?
            .div(norm_squared.mul(norm_squared)?)?;
        budget.work(1)?;
        match discriminant.sign()? {
            -1 => {
                // If endpoint rounding placed `a` and `b` on strictly opposite sides of a
                // near-tangent line while the exact supporting circle misses by ~1 ULP,
                // preserve half-open crossing parity at the closest point `center_t`.
                if a_sign != 0 && b_sign != 0 && (a_sign > 0) != (b_sign > 0) {
                    event(
                        events,
                        Event {
                            at: center_t,
                            key: Key::Arc(self.arc_id, 0),
                            toggle: true,
                            boundary: 0,
                            site: Site::Arc {
                                a: self.a,
                                b: self.b,
                                center: self.center,
                                ccw: self.ccw,
                            },
                        },
                        budget,
                    )?;
                }
                Ok(())
            }
            0 => {
                if a_sign == 0 || b_sign == 0 {
                    // The unique tangent point is already accounted for at the on-line endpoint.
                    return Ok(());
                }
                if (a_sign > 0) != (b_sign > 0) {
                    // Endpoints lie on opposite sides of the tangent line due to 1-ULP
                    // endpoint rounding; emit one crossing at `center_t` to preserve parity.
                    event(
                        events,
                        Event {
                            at: center_t,
                            key: Key::Arc(self.arc_id, 0),
                            toggle: true,
                            boundary: 0,
                            site: Site::Arc {
                                a: self.a,
                                b: self.b,
                                center: self.center,
                                ccw: self.ccw,
                            },
                        },
                        budget,
                    )?;
                    return Ok(());
                }
                let (px, py) = line_point_bound(line.frame, offset, center_t)?;
                if point_strictly_on_arc_bound(self.a, self.b, self.ccw, px, py)? {
                    event(
                        events,
                        Event {
                            at: center_t,
                            key: Key::Arc(self.arc_id, 0),
                            toggle: false,
                            boundary: 0,
                            site: Site::Arc {
                                a: self.a,
                                b: self.b,
                                center: self.center,
                                ccw: self.ccw,
                            },
                        },
                        budget,
                    )?;
                }
                Ok(())
            }
            1 => {
                let reach = square_root(discriminant, budget)?;
                budget.work(2)?;
                let left = center_t.sub(reach)?;
                let right = center_t.add(reach)?;

                let mut skip_left = false;
                let mut skip_right = false;
                if a_sign == 0 {
                    if a_t.hi < center_t.lo {
                        skip_left = true;
                    } else if a_t.lo > center_t.hi {
                        skip_right = true;
                    } else {
                        // Line is tangent to the circle at `a`: no distinct second crossing.
                        skip_left = true;
                        skip_right = true;
                    }
                }
                if b_sign == 0 {
                    if b_t.hi < center_t.lo {
                        skip_left = true;
                    } else if b_t.lo > center_t.hi {
                        skip_right = true;
                    } else {
                        skip_left = true;
                        skip_right = true;
                    }
                }

                let mut eval = [None, None];
                for (slot, (root_t, skipped)) in [(left, skip_left), (right, skip_right)]
                    .into_iter()
                    .enumerate()
                {
                    if skipped {
                        continue;
                    }
                    // Guard against a root overlapping an already-handled on-line endpoint.
                    if (a_sign == 0 && root_t.lo <= a_t.hi && root_t.hi >= a_t.lo)
                        || (b_sign == 0 && root_t.lo <= b_t.hi && root_t.hi >= b_t.lo)
                    {
                        continue;
                    }
                    let (px, py) = line_point_bound(line.frame, offset, root_t)?;
                    let res = point_strictly_on_arc_bound(self.a, self.b, self.ccw, px, py);
                    if let Some(e) = eval.get_mut(slot) {
                        *e = Some(res);
                    }
                }
                // By parity on S^1, when neither endpoint lies on the line, both circle-line
                // roots lie on the same side of the chord iff `a` and `b` lie on the same side
                // of the line (`a_sign == b_sign`). If one root is within rounding of an
                // endpoint, the opposite root (far across the circle) certifies both. If BOTH
                // roots are within rounding of `{a, b}` (the hatch line is nearly coincident
                // with the chord `a -> b`), exact tangent direction (`enters_above`) at both
                // endpoints certifies which root(s) lie on the open arc.
                let [ev0, ev1] = eval;
                let (keep_left, keep_right) = match (ev0, ev1) {
                    (Some(Ok(l)), Some(Ok(r))) => (l, r),
                    (Some(Ok(l)), Some(Err(_))) if a_sign != 0 && b_sign != 0 => {
                        (l, if a_sign == b_sign { l } else { !l })
                    }
                    (Some(Err(_)), Some(Ok(r))) if a_sign != 0 && b_sign != 0 => {
                        (if a_sign == b_sign { r } else { !r }, r)
                    }
                    (Some(Err(_)), Some(Err(_))) if a_sign != 0 && b_sign != 0 => {
                        let a_is_left = if a_t.hi < center_t.lo && b_t.lo > center_t.hi {
                            true
                        } else if a_t.lo > center_t.hi && b_t.hi < center_t.lo {
                            false
                        } else {
                            return Err(UNCERTAIN);
                        };
                        let near_a_on = (a_sign > 0)
                            != enters_above(self.a, self.center, self.ccw, normal, budget)?;
                        let near_b_on = (b_sign > 0)
                            != enters_above(self.b, self.center, !self.ccw, normal, budget)?;
                        let expected_b = if a_sign == b_sign {
                            near_a_on
                        } else {
                            !near_a_on
                        };
                        if near_b_on != expected_b {
                            return Err(UNCERTAIN);
                        }
                        if a_is_left {
                            (near_a_on, near_b_on)
                        } else {
                            (near_b_on, near_a_on)
                        }
                    }
                    (Some(Ok(l)), None) => (l, false),
                    (None, Some(Ok(r))) => (false, r),
                    (None, None) => (false, false),
                    _ => return Err(UNCERTAIN),
                };
                for (root_idx, (root_t, keep)) in [(left, keep_left), (right, keep_right)]
                    .into_iter()
                    .enumerate()
                {
                    if keep {
                        event(
                            events,
                            Event {
                                at: root_t,
                                key: Key::Arc(self.arc_id, root_idx as u8),
                                toggle: true,
                                boundary: 0,
                                site: Site::Arc {
                                    a: self.a,
                                    b: self.b,
                                    center: self.center,
                                    ccw: self.ccw,
                                },
                            },
                            budget,
                        )?;
                    }
                }
                Ok(())
            }
            _ => Err(UNCERTAIN),
        }
    }
}

/// Evaluates whether leaving `pt` along a circle centered at `center` in direction
/// `tangent_ccw` immediately enters the positive-normal (`normal`) half-plane.
fn enters_above(
    pt: Vec2,
    center: Vec2,
    tangent_ccw: bool,
    normal: Vec2,
    budget: &mut Budget,
) -> Result<bool> {
    budget.work(1)?;
    let dx = difference(pt.x, center.x)?;
    let dy = difference(pt.y, center.y)?;
    let (tx, ty) = if tangent_ccw {
        (dy.neg(), dx)
    } else {
        (dy, dx.neg())
    };
    let dot_fast = tx
        .mul(Bound::point(normal.x)?)?
        .add(ty.mul(Bound::point(normal.y)?)?)?;
    let t_sign = if let Ok(s) = dot_fast.sign() {
        s
    } else {
        budget.work(1)?;
        let edx = Exact::sum(&[pt.x, -center.x])?;
        let edy = Exact::sum(&[pt.y, -center.y])?;
        let (etx, ety) = if tangent_ccw {
            (edy.neg(), edx)
        } else {
            (edy, edx.neg())
        };
        Exact::product(&etx, &Exact::sum(&[normal.x])?)?
            .plus_product(&ety, &Exact::sum(&[normal.y])?)?
            .bound()?
            .sign()?
    };
    if t_sign != 0 {
        return Ok(t_sign > 0);
    }
    // Tangent to the hatch line at `pt`: curvature points toward `center - pt`.
    let curv_fast = dx
        .neg()
        .mul(Bound::point(normal.x)?)?
        .add(dy.neg().mul(Bound::point(normal.y)?)?)?;
    let c_sign = if let Ok(s) = curv_fast.sign() {
        s
    } else {
        budget.work(1)?;
        let edx = Exact::sum(&[center.x, -pt.x])?;
        let edy = Exact::sum(&[center.y, -pt.y])?;
        Exact::product(&edx, &Exact::sum(&[normal.x])?)?
            .plus_product(&edy, &Exact::sum(&[normal.y])?)?
            .bound()?
            .sign()?
    };
    Ok(c_sign > 0)
}

/// Certified world-coordinate enclosure of `origin + normal * offset + tangent * t`.
fn line_point_bound(frame: &Frame, offset: Bound, t: Bound) -> Result<(Bound, Bound)> {
    let u = frame.tangent();
    let n = frame.normal();
    let ox = Bound::point(frame.origin().x)?;
    let oy = Bound::point(frame.origin().y)?;
    let px = ox
        .add(Bound::point(n.x)?.mul(offset)?)?
        .add(Bound::point(u.x)?.mul(t)?)?;
    let py = oy
        .add(Bound::point(n.y)?.mul(offset)?)?
        .add(Bound::point(u.y)?.mul(t)?)?;
    Ok((px, py))
}

/// Returns `Ok(true)` iff the enclosed point `(px, py)` lies strictly on the arc side
/// of chord `a -> b`, `Ok(false)` if strictly on the complement side, and `Err(UNCERTAIN)`
/// if the enclosure straddles the chord line.
fn point_strictly_on_arc_bound(a: Vec2, b: Vec2, ccw: bool, px: Bound, py: Bound) -> Result<bool> {
    let abx = difference(b.x, a.x)?;
    let aby = difference(b.y, a.y)?;
    let apx = px.sub(Bound::point(a.x)?)?;
    let apy = py.sub(Bound::point(a.y)?)?;
    let cross = abx.mul(apy)?.sub(aby.mul(apx)?)?;
    let s = cross.sign()?;
    Ok(if ccw { s < 0 } else { s > 0 })
}

/// Returns `true` if `(px, py)` may lie on the closed arc (i.e. is NOT certified
/// strictly on the complement side of chord `a -> b`).
fn bound_may_be_on_closed_arc(a: Vec2, b: Vec2, ccw: bool, px: Bound, py: Bound) -> Result<bool> {
    let abx = difference(b.x, a.x)?;
    let aby = difference(b.y, a.y)?;
    let apx = px.sub(Bound::point(a.x)?)?;
    let apy = py.sub(Bound::point(a.y)?)?;
    let cross = abx.mul(apy)?.sub(aby.mul(apx)?)?;
    match cross.sign() {
        Ok(s) => Ok(if ccw { s <= 0 } else { s >= 0 }),
        Err(_) => Ok(true),
    }
}

/// Splits a `Seg2::Arc` with `|sweep| > PI` into two minor arcs at its midpoint;
/// returns one minor arc when `|sweep| <= PI`.
pub(super) fn minor_arcs(
    center: Vec2,
    radius: f64,
    start: f64,
    sweep: f64,
    a: Vec2,
    b: Vec2,
) -> Result<Vec<(Vec2, Vec2, bool)>> {
    let ccw = sweep > 0.0;
    if sweep.abs() <= PI {
        if a == b {
            return Err(Invalid("collapsed arc segment"));
        }
        return Ok(vec![(a, b, ccw)]);
    }
    let mid_angle = start + sweep * 0.5;
    let mid = center + Vec2::from_angle(mid_angle) * radius;
    if !mid.is_finite() || mid == a || mid == b {
        return Err(Invalid("invalid arc midpoint"));
    }
    Ok(vec![(a, mid, ccw), (mid, b, ccw)])
}

/// Certifies that minor arc `arc` and closed segment `seg_a -> seg_b` do not
/// intersect except at explicitly permitted shared endpoints (`share_a` / `share_b`).
pub(super) fn disjoint_arc_segment(
    arc: &ArcEdge,
    seg_a: Vec2,
    seg_b: Vec2,
    share_a: bool,
    share_b: bool,
    budget: &mut Budget,
) -> Result<()> {
    budget.work(1)?;
    let vx = difference(seg_b.x, seg_a.x)?;
    let vy = difference(seg_b.y, seg_a.y)?;
    let wx = difference(seg_a.x, arc.center.x)?;
    let wy = difference(seg_a.y, arc.center.y)?;
    let a_coef = vx.mul(vx)?.add(vy.mul(vy)?)?;
    if a_coef.sign()? != 1 {
        return Err(Invalid("collapsed curve"));
    }
    let b_coef = wx.mul(vx)?.add(wy.mul(vy)?)?;
    let r_sq = product(arc.radius, arc.radius)?;
    let c_coef = wx.mul(wx)?.add(wy.mul(wy)?)?.sub(r_sq)?;
    let disc_fast = b_coef.mul(b_coef)?.sub(a_coef.mul(c_coef)?)?;
    let disc = if let Ok(s) = disc_fast.sign() {
        if s < 0 {
            return Ok(());
        }
        disc_fast
    } else {
        budget.work(1)?;
        let evx = Exact::sum(&[seg_b.x, -seg_a.x])?;
        let evy = Exact::sum(&[seg_b.y, -seg_a.y])?;
        let ewx = Exact::sum(&[seg_a.x, -arc.center.x])?;
        let ewy = Exact::sum(&[seg_a.y, -arc.center.y])?;
        let ea = Exact::product(&evx, &evx)?.plus_product(&evy, &evy)?;
        let eb = Exact::product(&ewx, &evx)?.plus_product(&ewy, &evy)?;
        let er = Exact::sum(&[arc.radius])?;
        let er_sq = Exact::product(&er, &er)?;
        let ec = Exact::product(&ewx, &ewx)?
            .plus_product(&ewy, &ewy)?
            .plus_product(&er_sq.neg(), &Exact::sum(&[1.0])?)?;
        let ed = Exact::product(&eb, &eb)?
            .plus_product(&ea.neg(), &ec)?
            .bound()?;
        if ed.sign()? < 0 {
            return Ok(());
        }
        ed
    };

    let sqrt_d = if disc.lo <= 0.0 && disc.hi >= 0.0 {
        Bound::new(0.0, square_root(Bound::new(0.0, disc.hi)?, budget)?.hi)?
    } else {
        square_root(disc, budget)?
    };
    let s1 = b_coef.neg().sub(sqrt_d)?.div(a_coef)?;
    let s2 = b_coef.neg().add(sqrt_d)?.div(a_coef)?;

    let seg_len = seg_a.dist_approx(seg_b);
    let tol_s = if seg_len > 0.0 {
        (arc_closure_tol(seg_a, seg_b, arc.radius) / seg_len).min(1e-9)
    } else {
        1e-9
    };

    for s in [s1, s2] {
        if s.hi < 0.0 || s.lo > 1.0 {
            continue;
        }
        if share_a && s.lo <= tol_s && s.hi >= -tol_s {
            continue;
        }
        if share_b && s.lo <= 1.0 + tol_s && s.hi >= 1.0 - tol_s {
            continue;
        }
        let px = Bound::point(seg_a.x)?.add(vx.mul(s)?)?;
        let py = Bound::point(seg_a.y)?.add(vy.mul(s)?)?;
        if bound_may_be_on_closed_arc(arc.a, arc.b, arc.ccw, px, py)? {
            return Err(Invalid("region boundaries touch or intersect"));
        }
    }
    Ok(())
}

/// Certifies that two minor arcs `a1` and `a2` do not intersect except at any
/// shared vertices in `shared` (bitmask: 1 = a1.a==a2.a, 2 = a1.a==a2.b, 4 = a1.b==a2.a, 8 = a1.b==a2.b).
pub(super) fn disjoint_arc_arc(
    a1: &ArcEdge,
    a2: &ArcEdge,
    shared: &[Vec2],
    budget: &mut Budget,
) -> Result<()> {
    budget.work(1)?;
    if a1.center == a2.center && a1.radius == a2.radius {
        // Same supporting circle: check if any non-shared endpoint or midpoint of one
        // lies strictly inside the other.
        for pt in [a1.a, a1.b] {
            if !shared.contains(&pt) && a2.may_contain_point(pt)? {
                return Err(Invalid("region boundaries touch or intersect"));
            }
        }
        for pt in [a2.a, a2.b] {
            if !shared.contains(&pt) && a1.may_contain_point(pt)? {
                return Err(Invalid("region boundaries touch or intersect"));
            }
        }
        // Check midpoints to catch identical or overlapping arcs sharing both endpoints.
        let m1 = arc_midpoint_approx(a1);
        let m2 = arc_midpoint_approx(a2);
        if (orient(a2.a, a2.b, m1)? * if a2.ccw { -1 } else { 1 } > 0)
            || (orient(a1.a, a1.b, m2)? * if a1.ccw { -1 } else { 1 } > 0)
        {
            return Err(Invalid("region boundaries touch or intersect"));
        }
        return Ok(());
    }

    // Distinct supporting circles: check strict exterior or strict nesting first.
    if dist_sq_minus_sq_sign(a1.center, a2.center, a1.radius, a2.radius, budget)? > 0 {
        return Ok(());
    }
    if dist_sq_minus_sq_sign(a1.center, a2.center, a1.radius, -a2.radius, budget)? < 0 {
        return Ok(());
    }
    if a1.center == a2.center {
        // Concentric with equal radii was handled above; unequal radii are strictly nested.
        return Ok(());
    }

    // Solve circle-circle intersections via radical axis in certified `Bound` arithmetic.
    let dx = difference(a2.center.x, a1.center.x)?;
    let dy = difference(a2.center.y, a1.center.y)?;
    let d_sq = dx.mul(dx)?.add(dy.mul(dy)?)?;
    if d_sq.sign()? != 1 {
        return Err(UNCERTAIN);
    }
    let r1_sq = product(a1.radius, a1.radius)?;
    let r2_sq = product(a2.radius, a2.radius)?;
    let two_d_sq = d_sq.mul(Bound::point(2.0)?)?;
    let alpha = d_sq.add(r1_sq)?.sub(r2_sq)?.div(two_d_sq)?;
    let h_sq = r1_sq.div(d_sq)?.sub(alpha.mul(alpha)?)?;
    let h = if h_sq.hi < 0.0 {
        return Ok(());
    } else if h_sq.lo < 0.0 {
        Bound::new(0.0, square_root(Bound::new(0.0, h_sq.hi)?, budget)?.hi)?
    } else {
        square_root(h_sq, budget)?
    };
    let fx = Bound::point(a1.center.x)?.add(dx.mul(alpha)?)?;
    let fy = Bound::point(a1.center.y)?.add(dy.mul(alpha)?)?;
    let tol = arc_closure_tol(a1.center, a2.center, a1.radius.max(a2.radius));

    for sign in [-1.0_f64, 1.0_f64] {
        let s = Bound::point(sign)?;
        let px = fx.sub(dy.mul(h)?.mul(s)?)?;
        let py = fy.add(dx.mul(h)?.mul(s)?)?;
        let is_shared = shared.iter().any(|&v| {
            px.lo - tol <= v.x && v.x <= px.hi + tol && py.lo - tol <= v.y && v.y <= py.hi + tol
        });
        if is_shared {
            continue;
        }
        if bound_may_be_on_closed_arc(a1.a, a1.b, a1.ccw, px, py)?
            && bound_may_be_on_closed_arc(a2.a, a2.b, a2.ccw, px, py)?
        {
            return Err(Invalid("region boundaries touch or intersect"));
        }
    }
    Ok(())
}

/// Certifies that minor arc `arc` and full circle `c` are strictly disjoint.
pub(super) fn disjoint_arc_circle(arc: &ArcEdge, c: Circle, budget: &mut Budget) -> Result<()> {
    budget.work(1)?;
    if arc.center == c.center {
        if arc.radius == c.radius {
            return Err(Invalid("region boundaries touch or intersect"));
        }
        return Ok(());
    }
    if dist_sq_minus_sq_sign(arc.center, c.center, arc.radius, c.radius, budget)? > 0 {
        return Ok(());
    }
    if dist_sq_minus_sq_sign(arc.center, c.center, arc.radius, -c.radius, budget)? < 0 {
        return Ok(());
    }
    let dx = difference(c.center.x, arc.center.x)?;
    let dy = difference(c.center.y, arc.center.y)?;
    let d_sq = dx.mul(dx)?.add(dy.mul(dy)?)?;
    let r1_sq = product(arc.radius, arc.radius)?;
    let r2_sq = product(c.radius, c.radius)?;
    let alpha = d_sq
        .add(r1_sq)?
        .sub(r2_sq)?
        .div(d_sq.mul(Bound::point(2.0)?)?)?;
    let h_sq = r1_sq.div(d_sq)?.sub(alpha.mul(alpha)?)?;
    let h = if h_sq.hi < 0.0 {
        return Ok(());
    } else if h_sq.lo < 0.0 {
        Bound::new(0.0, square_root(Bound::new(0.0, h_sq.hi)?, budget)?.hi)?
    } else {
        square_root(h_sq, budget)?
    };
    let fx = Bound::point(arc.center.x)?.add(dx.mul(alpha)?)?;
    let fy = Bound::point(arc.center.y)?.add(dy.mul(alpha)?)?;
    for sign in [-1.0_f64, 1.0_f64] {
        let s = Bound::point(sign)?;
        let px = fx.sub(dy.mul(h)?.mul(s)?)?;
        let py = fy.add(dx.mul(h)?.mul(s)?)?;
        if bound_may_be_on_closed_arc(arc.a, arc.b, arc.ccw, px, py)? {
            return Err(Invalid("region boundaries touch or intersect"));
        }
    }
    Ok(())
}

fn arc_midpoint_approx(arc: &ArcEdge) -> Vec2 {
    let chord_mid = Vec2::new(0.5 * (arc.a.x + arc.b.x), 0.5 * (arc.a.y + arc.b.y));
    let mut dir = chord_mid - arc.center;
    let len = dir.len();
    if len <= 1e-12 * arc.radius {
        // Semicircle: chord midpoint is at center; take perpendicular to `b - a` on the arc side.
        let ab = arc.b - arc.a;
        dir = if arc.ccw {
            Vec2::new(ab.y, -ab.x)
        } else {
            Vec2::new(-ab.y, ab.x)
        };
    }
    let dlen = dir.len();
    if dlen > 0.0 {
        arc.center + Vec2::new(dir.x / dlen, dir.y / dlen) * arc.radius
    } else {
        arc.a
    }
}

trait Vec2DistApprox {
    fn dist_approx(self, other: Vec2) -> f64;
}

impl Vec2DistApprox for Vec2 {
    fn dist_approx(self, other: Vec2) -> f64 {
        Vec2::new(self.x - other.x, self.y - other.y).len()
    }
}
