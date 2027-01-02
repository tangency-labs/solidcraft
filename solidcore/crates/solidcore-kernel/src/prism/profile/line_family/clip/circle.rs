//! Complete circles recognized from the documented two-semicircle encoding.
//! This is structural semantics, not a tolerance for closing arbitrary arc joins.

use std::f64::consts::{PI, TAU};

use crate::prism::profile::line_family::support::HatchSeg;
use crate::prism::profile::Loop2;

use super::{
    difference, event, product, push, sum, sweep, Bound, Budget, ClippedLine, Event, Exact, Frame,
    Invalid, Key, Limits, Line, Region2, Result, Seg2, Site, Vec2, MAX_LENGTH_MM, UNCERTAIN,
};

#[derive(Clone, Copy, Debug)]
pub(super) struct Circle {
    pub(super) center: Vec2,
    pub(super) radius: f64,
}

#[derive(Debug)]
pub(super) struct CircularRegion {
    outer: Circle,
    holes: Vec<Circle>,
    /// True when there is at most one concentric hole, enabling exact `Site::Circle`
    /// ordering even at sub-ULP concentric radial gaps.
    concentric: bool,
}

impl CircularRegion {
    pub(super) fn new(region: &Region2, budget: &mut Budget) -> Result<Self> {
        budget.work(1)?;
        if region.holes.len() > Limits::default().input_pieces {
            return Err(Invalid("too many region holes"));
        }
        // Charge the original Arc records, before reducing each boundary to one
        // circle. No unchecked traversal or allocation precedes these charges.
        for boundary in region.loops() {
            budget.input_pieces(boundary.segs.len())?;
            budget.work(boundary.segs.len())?;
        }
        let outer = Circle::new(&region.outer, budget)?;
        let mut holes = Vec::new();
        for boundary in &region.holes {
            let hole = Circle::new(boundary, budget)?;
            budget.work(1)?;
            if hole.radius >= outer.radius
                || dist_sq_minus_sq_sign(
                    hole.center,
                    outer.center,
                    outer.radius,
                    -hole.radius,
                    budget,
                )? >= 0
            {
                return Err(Invalid(
                    "circular hatch hole must be strictly inside outer circle",
                ));
            }
            push(&mut holes, hole)?;
        }
        if holes.len() > 1 {
            sweep::validate_circle_pairs(&holes, budget)?;
        }
        let concentric = holes.len() <= 1 && holes.first().is_none_or(|h| h.center == outer.center);
        Ok(Self {
            outer,
            holes,
            concentric,
        })
    }

    pub(super) fn outer(&self) -> Circle {
        self.outer
    }

    pub(super) fn holes(&self) -> &[Circle] {
        &self.holes
    }

    pub(super) fn is_concentric(&self) -> bool {
        self.concentric
    }

    pub(super) fn normal_bounds(&self, frame: &Frame, budget: &mut Budget) -> Result<(f64, f64)> {
        self.outer.normal_bounds(frame, budget)
    }

    pub(super) fn clip(&self, line: &Line<'_>, budget: &mut Budget) -> Result<ClippedLine> {
        budget.work(1)?;
        let mut events = Vec::new();
        if self.concentric {
            self.outer.events(line, 0, 2, &mut events, budget)?;
            if let Some(&inner) = self.holes.first() {
                inner.events(line, 1, 1, &mut events, budget)?;
            }
        } else {
            self.outer.events_with_site(
                line,
                0,
                Site::Enclosed,
                Site::Enclosed,
                &mut events,
                budget,
            )?;
            for (i, &hole) in self.holes.iter().enumerate() {
                let boundary = i.checked_add(1).ok_or(UNCERTAIN)?;
                hole.events_with_site(
                    line,
                    boundary,
                    Site::Enclosed,
                    Site::Enclosed,
                    &mut events,
                    budget,
                )?;
            }
        }
        sweep(events, line.frame.tangent, budget)
    }
}

impl Circle {
    pub(super) fn new(boundary: &Loop2, budget: &mut Budget) -> Result<Self> {
        budget.work(1)?;
        let (center, radius) = match boundary.segs.as_slice() {
            [one @ Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            }] if (*start == 0.0 && *sweep == TAU) || (*start == TAU && *sweep == -TAU) => {
                one.check(MAX_LENGTH_MM).map_err(Invalid)?;
                (*center, *radius)
            }
            [first, second] => {
                // These two checks are covered by the original-piece work charge.
                first.check(MAX_LENGTH_MM).map_err(Invalid)?;
                second.check(MAX_LENGTH_MM).map_err(Invalid)?;
                let (
                    Seg2::Arc {
                        center,
                        radius,
                        start: a,
                        sweep: sa,
                    },
                    Seg2::Arc {
                        center: other_center,
                        radius: other_radius,
                        start: b,
                        sweep: sb,
                    },
                ) = (*first, *second)
                else {
                    return Err(Invalid("not supported yet: mixed circular hatch boundary"));
                };
                let forward =
                    sa == PI && sb == PI && ((a == 0.0 && b == PI) || (b == 0.0 && a == PI));
                let reversed =
                    sa == -PI && sb == -PI && ((a == TAU && b == PI) || (b == TAU && a == PI));
                if center != other_center || radius != other_radius || !(forward || reversed) {
                    return Err(Invalid(
                        "not supported yet: noncanonical circular hatch boundary",
                    ));
                }
                (center, radius)
            }
            _ => {
                return Err(Invalid(
                    "not supported yet: noncanonical circular hatch boundary",
                ))
            }
        };
        // Evaluated sin/cos endpoints do not certify a closed circle. Only the
        // exact signatures above mean a full circle here, including signed zero
        // equivalence, reversal and cyclic order. No other seam is repaired.
        let radius_bound = Bound::point(radius)?;
        for component in [center.x, center.y] {
            budget.work(1)?;
            let center_bound = Bound::point(component)?;
            if center_bound.sub(radius_bound)?.lo < -MAX_LENGTH_MM
                || center_bound.add(radius_bound)?.hi > MAX_LENGTH_MM
            {
                return Err(Invalid("circular hatch boundary exceeds coordinate limit"));
            }
        }
        Ok(Self { center, radius })
    }

    pub(super) fn scaled_radius_squared(self, frame: &Frame) -> Result<Bound> {
        // The represented u and u.perp are orthogonal but need not have unit
        // length. In this frame (t-tc)^2 + (h-hc)^2 = radius^2 / (u dot u).
        product(self.radius, self.radius)?.div(frame.norm_squared)
    }

    /// Certified normal interval `[h_lo, h_hi]` of this circle in `frame`.
    pub(super) fn normal_bounds(self, frame: &Frame, budget: &mut Budget) -> Result<(f64, f64)> {
        budget.work(1)?;
        let (_, height) = frame.project(self.center)?;
        budget.work(1)?;
        let radius = square_root(self.scaled_radius_squared(frame)?, budget)?;
        budget.work(1)?;
        Ok((height.sub(radius)?.lo, height.add(radius)?.hi))
    }

    /// The contacts of `line` with this circle, the region's `boundary`. `place` orders them
    /// among concentric circles (`Site::Circle`); pass `None` for non-concentric circular holes
    /// (`Site::Enclosed`).
    pub(super) fn events(
        self,
        line: &Line<'_>,
        boundary: usize,
        place: i8,
        events: &mut Vec<Event>,
        budget: &mut Budget,
    ) -> Result<()> {
        self.events_with_site(
            line,
            boundary,
            Site::Circle(-place),
            Site::Circle(place),
            events,
            budget,
        )
    }

    /// Emits contact events for `self` against `line` using explicit left/right `Site` tags.
    pub(super) fn events_with_site(
        self,
        line: &Line<'_>,
        boundary: usize,
        left_site: Site,
        right_site: Site,
        events: &mut Vec<Event>,
        budget: &mut Budget,
    ) -> Result<()> {
        budget.work(1)?;
        let (center, _) = line.frame.project(self.center)?;
        budget.work(1)?;
        // With n = u·u and the centre's height h over the line, the contacts lie at
        // (t - tc)^2 = radius^2 / n - h^2. Its n^2 multiple is worked out exactly: near a
        // tangency the two terms cancel, and rounding them would move the contacts by the
        // square root of that rounding.
        let radius = Exact::sum(&[self.radius])?;
        let squared = Exact::product(&radius, &radius)?;
        let height = line.scaled_height(self.center)?;
        let norm_squared = line.frame.norm_squared;
        let discriminant = Exact::product(&squared, &line.norm)?
            .plus_product(&height.clone().neg(), &height)?
            .bound()?
            .div(norm_squared.mul(norm_squared)?)?;
        // Charge even a miss or a tangent that paints nothing. A discriminant
        // straddling zero is unresolved, not a reason to clamp it to zero.
        budget.work(1)?;
        match discriminant.sign()? {
            -1 => Ok(()),
            0 => event(
                events,
                Event {
                    at: center,
                    key: Key::Circle(boundary, 0),
                    toggle: false,
                    boundary: 0,
                    site: left_site,
                },
                budget,
            ),
            1 => {
                let reach = square_root(discriminant, budget)?;
                budget.work(2)?;
                let left = center.sub(reach)?;
                let right = center.add(reach)?;
                // Keep distinct root identities and enclosures. The shared
                // sweep orders them and splits at tangent contacts.
                event(
                    events,
                    Event {
                        at: left,
                        key: Key::Circle(boundary, 0),
                        toggle: true,
                        boundary: 0,
                        site: left_site,
                    },
                    budget,
                )?;
                event(
                    events,
                    Event {
                        at: right,
                        key: Key::Circle(boundary, 1),
                        toggle: true,
                        boundary: 0,
                        site: right_site,
                    },
                    budget,
                )
            }
            _ => Err(UNCERTAIN),
        }
    }
}

/// Evaluates the exact sign of `(a.x - b.x)^2 + (a.y - b.y)^2 - r_sum_or_diff^2`.
/// Uses fast `Bound` interval arithmetic first and falls back to `Exact` expansion
/// arithmetic only when the interval straddles zero.
pub(super) fn dist_sq_minus_sq_sign(
    p: Vec2,
    q: Vec2,
    r1: f64,
    r2: f64,
    budget: &mut Budget,
) -> Result<i8> {
    budget.work(1)?;
    let dx = difference(p.x, q.x)?;
    let dy = difference(p.y, q.y)?;
    let r = sum(r1, r2)?;
    let fast = dx.mul(dx)?.add(dy.mul(dy)?)?.sub(r.mul(r)?)?;
    if let Ok(sign) = fast.sign() {
        return Ok(sign);
    }
    budget.work(1)?;
    let ex = Exact::sum(&[p.x, -q.x])?;
    let ey = Exact::sum(&[p.y, -q.y])?;
    let er = Exact::sum(&[r1, r2])?;
    Exact::product(&ex, &ex)?
        .plus_product(&ey, &ey)?
        .plus_product(&er.clone().neg(), &er)?
        .bound()?
        .sign()
}

/// Certifies that two circular holes `a` and `b` are strictly exterior to each
/// other (`||c1 - c2||^2 > (r1 + r2)^2`), distinguishing nesting from boundary touch.
pub(super) fn disjoint_circles(a: Circle, b: Circle, budget: &mut Budget) -> Result<()> {
    if dist_sq_minus_sq_sign(a.center, b.center, a.radius, b.radius, budget)? > 0 {
        return Ok(());
    }
    if dist_sq_minus_sq_sign(a.center, b.center, a.radius, -b.radius, budget)? < 0 {
        return Err(Invalid("holes must not overlap or nest"));
    }
    Err(Invalid("region boundaries touch or intersect"))
}

/// Returns `true` iff `p` lies strictly outside circle `c` (`||p - c||^2 > r^2`).
pub(super) fn point_strictly_outside(p: Vec2, c: Circle, budget: &mut Budget) -> Result<bool> {
    Ok(dist_sq_minus_sq_sign(p, c.center, c.radius, 0.0, budget)? > 0)
}

/// Returns `true` iff `p` lies strictly inside circle `c` (`||p - c||^2 < r^2`).
pub(super) fn point_strictly_inside(p: Vec2, c: Circle, budget: &mut Budget) -> Result<bool> {
    Ok(dist_sq_minus_sq_sign(p, c.center, c.radius, 0.0, budget)? < 0)
}

/// Certifies that circle `c` is strictly disjoint from closed line segment `a -> b`
/// using exact polynomial inequalities (no division or square root).
pub(super) fn disjoint_circle_segment(
    c: Circle,
    a: Vec2,
    b: Vec2,
    budget: &mut Budget,
) -> Result<()> {
    budget.work(1)?;
    // Conservative bounding-box rejection before exact polynomial evaluation.
    let cx = Bound::point(c.center.x)?;
    let cy = Bound::point(c.center.y)?;
    let r = Bound::point(c.radius)?;
    let c_x_lo = cx.sub(r)?.lo;
    let c_x_hi = cx.add(r)?.hi;
    let c_y_lo = cy.sub(r)?.lo;
    let c_y_hi = cy.add(r)?.hi;
    if a.x.max(b.x) < c_x_lo
        || a.x.min(b.x) > c_x_hi
        || a.y.max(b.y) < c_y_lo
        || a.y.min(b.y) > c_y_hi
    {
        return Ok(());
    }

    let vx = difference(b.x, a.x)?;
    let vy = difference(b.y, a.y)?;
    let wx = difference(c.center.x, a.x)?;
    let wy = difference(c.center.y, a.y)?;
    let t_num_sign = if let Ok(s) = vx.mul(wx)?.add(vy.mul(wy)?)?.sign() {
        s
    } else {
        budget.work(1)?;
        let evx = Exact::sum(&[b.x, -a.x])?;
        let evy = Exact::sum(&[b.y, -a.y])?;
        let ewx = Exact::sum(&[c.center.x, -a.x])?;
        let ewy = Exact::sum(&[c.center.y, -a.y])?;
        Exact::product(&evx, &ewx)?
            .plus_product(&evy, &ewy)?
            .bound()?
            .sign()?
    };
    if t_num_sign <= 0 {
        if point_strictly_outside(a, c, budget)? {
            return Ok(());
        }
        return Err(Invalid("region boundaries touch or intersect"));
    }

    // Check `t_num >= v_sq` equivalently via `(c - b) · (b - a) >= 0`.
    let wbx = difference(c.center.x, b.x)?;
    let wby = difference(c.center.y, b.y)?;
    let end_sign = if let Ok(s) = vx.mul(wbx)?.add(vy.mul(wby)?)?.sign() {
        s
    } else {
        budget.work(1)?;
        let evx = Exact::sum(&[b.x, -a.x])?;
        let evy = Exact::sum(&[b.y, -a.y])?;
        let ewbx = Exact::sum(&[c.center.x, -b.x])?;
        let ewby = Exact::sum(&[c.center.y, -b.y])?;
        Exact::product(&evx, &ewbx)?
            .plus_product(&evy, &ewby)?
            .bound()?
            .sign()?
    };
    if end_sign >= 0 {
        if point_strictly_outside(b, c, budget)? {
            return Ok(());
        }
        return Err(Invalid("region boundaries touch or intersect"));
    }

    // Closest point lies strictly inside `a -> b`: test `(v x w)^2 > r^2 * (v · v)`.
    let cross = vx.mul(wy)?.sub(vy.mul(wx)?)?;
    let v_sq = vx.mul(vx)?.add(vy.mul(vy)?)?;
    let r_sq = product(c.radius, c.radius)?;
    let sep_sign = if let Ok(s) = cross.mul(cross)?.sub(r_sq.mul(v_sq)?)?.sign() {
        s
    } else {
        budget.work(1)?;
        let evx = Exact::sum(&[b.x, -a.x])?;
        let evy = Exact::sum(&[b.y, -a.y])?;
        let ewx = Exact::sum(&[c.center.x, -a.x])?;
        let ewy = Exact::sum(&[c.center.y, -a.y])?;
        let ecross = Exact::product(&evx, &ewy)?.plus_product(&evy.clone().neg(), &ewx)?;
        let ev_sq = Exact::product(&evx, &evx)?.plus_product(&evy, &evy)?;
        let er = Exact::sum(&[c.radius])?;
        let er_sq = Exact::product(&er, &er)?;
        Exact::product(&ecross, &ecross)?
            .plus_product(&er_sq.neg(), &ev_sq)?
            .bound()?
            .sign()?
    };
    if sep_sign > 0 {
        Ok(())
    } else {
        Err(Invalid("region boundaries touch or intersect"))
    }
}

pub(super) fn square_root(value: Bound, budget: &mut Budget) -> Result<Bound> {
    budget.work(1)?;
    if value.lo < 0.0 {
        return Err(UNCERTAIN);
    }
    Bound::new(
        root_endpoint(value.lo, false, budget)?,
        root_endpoint(value.hi, true, budget)?,
    )
}

fn root_endpoint(value: f64, upper: bool, budget: &mut Budget) -> Result<f64> {
    budget.work(1)?;
    let mut root = value.sqrt();
    // sqrt supplies only a starting candidate. Each returned endpoint proves
    // its square inequality using conservative products; four attempts bound
    // the cost, not an assumed accuracy guarantee for the platform's sqrt.
    for _ in 0..4 {
        budget.work(1)?;
        if !root.is_finite() || root < 0.0 {
            return Err(UNCERTAIN);
        }
        let squared = product(root, root)?;
        let certified = if upper {
            squared.lo >= value
        } else {
            squared.hi <= value
        };
        if certified {
            return Ok(root);
        }
        root = if upper {
            crate::geom::certified::next_up(root)
        } else {
            -crate::geom::certified::next_up(-root)
        };
    }
    Err(UNCERTAIN)
}
