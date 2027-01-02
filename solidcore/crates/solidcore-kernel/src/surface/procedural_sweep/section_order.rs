//! Periodic screw sections, land extinction and the surviving radial band.
//!
//! At fixed radius a regular meridian is a height graph G(R,d). Its derivative
//! along a moving cylinder is `G_d*d'+G_x*(rho'-R_d*d')/R_x`. Two such graphs and their
//! pitch translates stay disjoint exactly when their ordered gap stays in (0,P).
//! A fixed sign of the radial gap derivative reduces that test to both radial
//! ends. This checks a continuum of offsets; no sampled section is a certificate.
//! A land can vanish while the band survives, bounded by a unique flank crossing.
//! Its final section closure is distinct from a finite body's global fit limit.
//! The separate focal, global and boundary events follow the distinction in
//! Wallner et al., Self-Intersections of Offset Curves and Surfaces (2001).
//! Deviations: new construction. Interval inverses use at most 48 contractions;
//! family subdivision uses at most 4096 cells and depth 32, without recursion.

mod cylinder_slab;
pub use cylinder_slab::{slab_cylinder_band, CylinderSlab};

use super::screw_offset::ScrewOffsetSection;
use crate::blend::fillet_section::interval::box3::{
    boxed, cross, dot, norm, scale as scale_box, subtract, Box3,
};
use crate::blend::fillet_section::interval::Ivl;
use crate::error::{Result, SolidError};
use crate::kernel::CancelToken;
use crate::math::Vec3;

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

#[derive(Clone, Copy)]
/// A displacement family with one shared, linear operation parameter.
pub struct Affine {
    /// Enclosure of the original value.
    pub origin: Ivl,
    /// Enclosure of its rate through the operation.
    pub rate: Ivl,
}

impl Affine {
    /// Enclose the value over the supplied operation interval.
    pub fn at(self, t: Ivl) -> Ivl {
        self.origin + self.rate * t
    }

    /// Range the difference with its shared family parameter. Ranging the two
    /// radii separately loses common motion and can make ordered lands overlap.
    pub fn stays_above(self, other: Self, family: Ivl) -> bool {
        (self.origin - other.origin + (self.rate - other.rate) * family).lo > 0.0
    }
}

/// A retained thread wall and its displacement through the move.
pub struct Flank {
    /// The exact affine screw section defining the wall.
    pub section: ScrewOffsetSection,
    /// Original radial coordinate is radius.origin+radius.rate*x.
    pub radius: Affine,
    /// The signed normal distance through the operation.
    pub distance: Affine,
    /// How far the operation moves the wall along the axis, where it does. The section stays
    /// the wall's before the move; a move along the axis changes its heights alone.
    pub slide: Option<Affine>,
    /// The shared radial reference direction.
    pub radial: Vec3,
    /// The operation's cancel token, checked in each budgeted search.
    pub cancel: Option<CancelToken>,
}

const OP: &str = "surface::procedural_sweep::section_order";

/// Stops a budgeted search when the operation is cancelled.
fn cancelled(cancel: Option<&CancelToken>) -> Result<()> {
    cancel.map_or(Ok(()), |token| token.check(OP))
}

/// Certified section coordinates at a moving cylindrical boundary.
pub struct Inverse {
    source: Ivl,
    /// Phase-corrected axial height.
    pub height: Ivl,
    /// Its derivative as the section and radius move together.
    pub height_rate: Ivl,
    /// Derivative of the height graph with respect to radius at fixed offset.
    pub height_by_radius: Ivl,
}

impl Inverse {
    pub(super) const fn parameter(&self) -> Ivl {
        self.source
    }

    /// The moving section meets a cylinder with radius rho(phi, h, lambda).
    /// Include the height dependence in both the edit and azimuth derivatives.
    ///
    /// # Errors
    /// A motion bound is non-finite, or the coupled radial intersection is not
    /// proved transverse or bounded.
    pub fn follow_cylinder(
        mut self,
        radius_rate: Ivl,
        radius_by_angle: f64,
        radius_by_height: f64,
        rise: Ivl,
    ) -> Result<(Self, Ivl, f64)> {
        if !radius_rate.is_finite()
            || !radius_by_angle.is_finite()
            || !radius_by_height.is_finite()
            || !rise.is_finite()
        {
            return Err(bad(
                "thread flank crossing has unbounded cylindrical motion",
            ));
        }
        if radius_by_height == 0.0 {
            return Ok((self, radius_rate, radius_by_angle));
        }
        let rho_h = Ivl::new(-radius_by_height, radius_by_height);
        // From h = G(r,lambda) + rise*phi and r = rho(phi,h,lambda):
        // (1 - G_r*rho_h) h_lambda = G_lambda + G_r*rho_lambda.
        let transverse = Ivl::from(1.0) - self.height_by_radius * rho_h;
        if !transverse.is_finite() || transverse.lo <= 0.0 {
            return Err(bad(
                "thread flank crossing does not prove a transverse cylinder intersection",
            ));
        }
        self.height_rate = self.height_rate / transverse;
        let rate = radius_rate + rho_h * self.height_rate;
        let azimuth = ((Ivl::from(radius_by_angle)
            + Ivl::from(radius_by_height) * Ivl::from(rise.mag()))
            / transverse)
            .hi;
        if !self.height_rate.is_finite() || !rate.is_finite() || !azimuth.is_finite() {
            return Err(bad(
                "thread flank crossing has unbounded cylindrical motion",
            ));
        }
        Ok((self, rate, azimuth))
    }
}

struct GraphDerivative {
    radius: Ivl,
    height_by_radius: Ivl,
}

impl Flank {
    /// Prove the graph and its orientation on a covering of the source interval.
    /// A single wide interval may lose the normal's algebraic dependencies even
    /// though every point is regular. Subdivision tightens that enclosure; all
    /// accepted cells contribute to the global derivative hull.
    fn graph_derivative(&self, source: Ivl, family: Ivl) -> Result<GraphDerivative> {
        let increasing = self.radius.rate.lo > 0.0;
        if !increasing && self.radius.rate.hi >= 0.0 {
            return Err(bad("thread source radial direction is unresolved"));
        }
        let mut pending = vec![(source, 0_u32)];
        let mut budget = 4096_usize;
        let mut result: Option<GraphDerivative> = None;
        while let Some((cell, depth)) = pending.pop() {
            cancelled(self.cancel.as_ref())?;
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| bad("thread graph certificate budget exceeded"))?;
            let value = self.section.meridian_family_chart_bounds(
                cell.lo,
                cell.hi,
                self.radial,
                self.distance.at(family),
            )?;
            if let Some(value) = value.filter(|value| {
                value.oriented_area.lo > 0.0
                    && if increasing {
                        value.section.radius_rate.lo > 0.0
                    } else {
                        value.section.radius_rate.hi < 0.0
                    }
            }) {
                let radius = value.section.radius_rate;
                let slope = value.section.height_rate / radius;
                result = Some(match result {
                    None => GraphDerivative {
                        radius,
                        height_by_radius: slope,
                    },
                    Some(previous) => GraphDerivative {
                        radius: previous.radius.hull(radius),
                        height_by_radius: previous.height_by_radius.hull(slope),
                    },
                });
                continue;
            }
            let mid = cell.mid();
            if depth >= 32 || !(cell.lo < mid && mid < cell.hi) {
                return Err(bad("thread radial graph or regularity is not proved"));
            }
            pending.push((Ivl::new(mid, cell.hi), depth + 1));
            pending.push((Ivl::new(cell.lo, mid), depth + 1));
        }
        result.ok_or_else(|| bad("thread graph has no source interval"))
    }

    /// ||C+d*n|| differs from the original radius by at most |d|. Add the
    /// operation's `displacement` ([`Band::displacement`]) once more to put the
    /// boundary roots strictly inside the search interval; this is the offset
    /// reach margin, not a body bounding-box multiplier. It is the whole
    /// operation's, not this flank's own move: a flank that stays, its section
    /// starting on a land's radius, has that root at its support's end, which
    /// no endpoint sign proves. Original support endpoints are retained.
    /// A support interval enclosing both radial boundaries with a displacement margin.
    ///
    /// # Errors
    /// The required support reaches the axis or is unbounded.
    pub fn domain(&self, radii: [Affine; 2], family: Ivl, displacement: f64) -> Result<Ivl> {
        let [a, b] = radii.map(|r| r.at(family));
        let delta = self.distance.at(family).mag();
        let margin = (Ivl::from(displacement) * Ivl::from(family.mag().max(1.0))).hi;
        let padding = Ivl::from(delta) + Ivl::from(margin);
        let radial = Ivl::new(a.lo.min(b.lo), a.hi.max(b.hi)) + Ivl::new(-padding.hi, padding.hi);
        if radial.lo <= 0.0 || self.radius.rate.mig() <= 0.0 {
            return Err(bad(
                "thread section support reaches its axis or has constant radius",
            ));
        }
        let x = ((radial - self.radius.origin) / self.radius.rate).hull(Ivl::new(0.0, 1.0));
        if !x.lo.is_finite() || !x.hi.is_finite() || x.lo >= x.hi {
            return Err(bad("thread radial inverse has no finite support"));
        }
        Ok(x)
    }

    /// Invert the radial section over a previously placed support interval.
    ///
    /// # Errors
    /// A unique regular intersection cannot be isolated.
    pub fn inverse(&self, x: Ivl, radius: Affine, family: Ivl) -> Result<Inverse> {
        self.inverse_cell(x, radius, family)?
            .ok_or_else(|| bad("thread radial inverse chart is unresolved"))
    }

    fn inverse_cell(&self, mut x: Ivl, radius: Affine, family: Ivl) -> Result<Option<Inverse>> {
        let enclose = |source: Ivl| {
            self.section.meridian_family_chart_bounds(
                source.lo,
                source.hi,
                self.radial,
                self.distance.at(family),
            )
        };
        let derivative = self.graph_derivative(x, family)?;
        let increasing = derivative.radius.lo > 0.0;
        let target = radius.at(family);
        let (Some(left), Some(right)) = (enclose(Ivl::from(x.lo))?, enclose(Ivl::from(x.hi))?)
        else {
            return Ok(None);
        };
        let (left, right) = (left.section.radius, right.section.radius);
        if !(if increasing {
            left.hi < target.lo && right.lo > target.hi
        } else {
            right.hi < target.lo && left.lo > target.hi
        }) {
            return Ok(None);
        }
        // Strict endpoint signs and R_x of one sign prove one root for every
        // family member. Interval Newton only contracts their common enclosure.
        for _ in 0..48 {
            let mid = x.mid();
            let Some(at) = enclose(Ivl::from(mid))? else {
                return Ok(None);
            };
            let next = Ivl::from(mid) - (at.section.radius - target) / derivative.radius;
            let next = Ivl::new(x.lo.max(next.lo), x.hi.min(next.hi));
            if next.lo > next.hi {
                return Err(bad("thread radial inverse lost its proved root"));
            }
            if next == x {
                break;
            }
            x = next;
        }
        let Some(value) = enclose(x)? else {
            return Ok(None);
        };
        // Both enclosures contain the actual derivative at every root. The
        // independently proved global graph bound preserves its strict sign.
        let root_derivative = Ivl::new(
            value.section.radius_rate.lo.max(derivative.radius.lo),
            value.section.radius_rate.hi.min(derivative.radius.hi),
        );
        if root_derivative.lo > root_derivative.hi {
            return Err(bad("thread radial derivative enclosures disagree"));
        }
        let dx = (radius.rate - value.radius_distance * self.distance.rate) / root_derivative;
        let height_rate =
            value.height_distance * self.distance.rate + value.section.height_rate * dx;
        let (height, height_rate) = match self.slide {
            Some(slide) => (
                value.section.height + slide.at(family),
                height_rate + slide.rate,
            ),
            None => (value.section.height, height_rate),
        };
        Ok(Some(Inverse {
            source: x,
            height,
            height_rate,
            height_by_radius: value.section.height_rate / root_derivative,
        }))
    }
}

/// A pair of periodic screw flanks bounded radially by two cylindrical lands.
pub struct Band {
    /// The ordered flanks under their common screw motion.
    pub flanks: [Flank; 2],
    /// The inner and outer radii through the operation, respectively.
    pub radii: [Affine; 2],
    /// Positive axial spacing between consecutive turns.
    pub pitch: f64,
    /// Integer pitch translate putting the second section above the first.
    pub winding: i64,
    /// The operation's cancel token, checked in each budgeted search.
    pub cancel: Option<CancelToken>,
}

/// Boundary of the retained section after the cylinder lands are clipped by
/// the periodic flank ordering. Wall parameters belong to the retained sources.
pub enum SectionBoundary {
    /// A retained cylindrical land.
    Cylinder {
        /// Index of the cylinder in the pair of lands.
        index: usize,
        /// Radius during the final move.
        radius: Ivl,
        /// Source parameter enclosure on each flank.
        sources: [Ivl; 2],
    },
    /// A unique intersection of consecutive screw sections after a land vanishes.
    Crossing {
        /// Second height plus this many turns equals first height.
        winding: i64,
        /// Enclosure of the common radius.
        radius: Ivl,
        /// Source parameter enclosure on each flank.
        sources: [Ivl; 2],
    },
}

struct State {
    gaps: [Ivl; 4],
    rates: [Ivl; 4],
    radial_rate: Ivl,
}

fn hull_four([a, b, c, d]: [Ivl; 4], [e, f, g, h]: [Ivl; 4]) -> [Ivl; 4] {
    [a.hull(e), b.hull(f), c.hull(g), d.hull(h)]
}

impl State {
    /// A continuous strictly increasing D(R) has some 0<D<P exactly when
    /// D(upper)>0 and D(lower)<P. Reverse the ends for a decreasing D.
    fn fit_indices(&self) -> Result<[usize; 2]> {
        if self.radial_rate.lo > 0.0 {
            Ok([2, 1])
        } else if self.radial_rate.hi < 0.0 {
            Ok([0, 3])
        } else {
            Err(bad("thread radial order changes over the offset family"))
        }
    }
}

impl Band {
    /// The operation's displacement per unit family: the largest rate of either
    /// flank's offset and move along the axis and of either land's radius.
    #[must_use]
    pub fn displacement(&self) -> f64 {
        self.flanks
            .iter()
            .flat_map(|flank| {
                [
                    Some(flank.distance.rate),
                    flank.slide.map(|slide| slide.rate),
                ]
            })
            .flatten()
            .map(Ivl::mag)
            .chain(self.radii.iter().map(|r| r.rate.mag()))
            .fold(0.0, f64::max)
    }

    /// Prove a nonempty ordered section throughout [0,end], including after a
    /// land vanishes, and return its two boundaries at end. Since `D_R` never
    /// vanishes, each clipping root is unique and continues by the implicit
    /// function theorem until it reaches the other radial boundary. Restricting
    /// to 0<D<P excludes every non-neighboring pitch translate as well.
    pub fn surviving_section(&self, end: f64) -> Result<[SectionBoundary; 2]> {
        if !end.is_finite() || end <= 0.0 {
            return Err(bad("invalid thread section family"));
        }
        if self.fit_event(end)?.is_some() {
            return Err(bad("offset thread section has disappeared"));
        }
        let state = self.state(Ivl::from(end))?;
        let [lower, _, upper, _] = state.gaps;
        let increasing = state.radial_rate.lo > 0.0;
        let bounds = [(0, lower), (1, upper)].map(|(index, gap)| {
            let radius = self
                .radii
                .get(index)
                .copied()
                .ok_or_else(|| bad("invalid thread radial boundary"))?
                .at(Ivl::from(end));
            let target = if gap.hi < 0.0 {
                Some(0.0)
            } else if gap.lo > self.pitch {
                Some(self.pitch)
            } else if gap.lo > 0.0 && gap.hi < self.pitch {
                None
            } else {
                return Err(bad("thread section is at an unresolved land event"));
            };
            match target {
                None => Ok(SectionBoundary::Cylinder {
                    index,
                    radius,
                    sources: self.sources_at(radius, end)?,
                }),
                Some(target) => {
                    // The strict endpoint signs and D_R prove one root; interval
                    // Newton contracts it without changing its branch identity.
                    if (index == 0) != (increasing == (target == 0.0)) {
                        return Err(bad("thread section has no surviving radial interval"));
                    }
                    let radius = self.crossing_radius(target, end, state.radial_rate)?;
                    Ok(SectionBoundary::Crossing {
                        winding: self.winding - i64::from(target != 0.0),
                        radius,
                        sources: self.sources_at(radius, end)?,
                    })
                }
            }
        });
        let [lower, upper] = bounds;
        let bounds = [lower?, upper?];
        for boundary in &bounds {
            let (radius, sources) = match boundary {
                SectionBoundary::Cylinder {
                    radius, sources, ..
                } => (radius, sources),
                SectionBoundary::Crossing {
                    winding,
                    radius,
                    sources,
                } => {
                    if *winding != self.winding && *winding != self.winding - 1 {
                        return Err(bad("thread crossing is not a neighboring periodic branch"));
                    }
                    (radius, sources)
                }
            };
            if !radius.lo.is_finite()
                || !radius.hi.is_finite()
                || sources
                    .iter()
                    .any(|s| !s.lo.is_finite() || !s.hi.is_finite())
            {
                return Err(bad("thread boundary enclosure is not finite"));
            }
        }
        Ok(bounds)
    }

    fn sources_at(&self, radius: Ivl, end: f64) -> Result<[Ivl; 2]> {
        let [a, b] = self.flanks.each_ref().map(|flank| {
            let family = Ivl::from(end);
            flank
                .inverse(
                    flank.domain(self.radii, family, self.displacement())?,
                    Affine {
                        origin: radius,
                        rate: Ivl::from(0.0),
                    },
                    family,
                )
                .map(|value| value.source)
        });
        Ok([a?, b?])
    }

    fn crossing_radius(&self, target: f64, end: f64, derivative: Ivl) -> Result<Ivl> {
        let family = Ivl::from(end);
        let [lower, upper] = self.radii.map(|r| r.at(family));
        let mut radius = Ivl::new(lower.lo, upper.hi);
        for _ in 0..48 {
            let mid = radius.mid();
            let [a, b] = self.flanks.each_ref().map(|flank| {
                flank
                    .inverse(
                        flank.domain(self.radii, family, self.displacement())?,
                        Affine {
                            origin: Ivl::from(mid),
                            rate: Ivl::from(0.0),
                        },
                        family,
                    )
                    .map(|value| value.height)
            });
            let gap = b? - a? + Ivl::from(self.winding as f64) * Ivl::from(self.pitch)
                - Ivl::from(target);
            let next = Ivl::from(mid) - gap / derivative;
            let next = Ivl::new(radius.lo.max(next.lo), radius.hi.min(next.hi));
            if next.lo > next.hi {
                return Err(bad("thread flank crossing lost its proved root"));
            }
            if next == radius {
                break;
            }
            radius = next;
        }
        Ok(radius)
    }

    /// Enclose the first of all four boundary extinction events through `end`.
    /// Every other boundary gap is proved positive up to that event, by its
    /// signed family derivative or a positive whole-family enclosure. `state`
    /// also proves radial ordering and local regularity over the entire path.
    pub fn first_event(&self, end: f64) -> Result<Option<Ivl>> {
        self.boundary_event(end, false)
    }

    /// The first disappearance of the surviving radial section, allowing a
    /// cylindrical land to be replaced by the flanks' unique helical meeting.
    /// This is a section event, not a largest offset for a finite B-rep: caps,
    /// other walls, and the construction of changed adjacency are separate.
    pub fn fit_event(&self, end: f64) -> Result<Option<Ivl>> {
        self.boundary_event(end, true)
    }

    /// Whether, at `end`, consecutive flanks have crossed at the inner land, so that nothing
    /// of the ridge that tapers outwards from it is left anywhere in the band.
    ///
    /// Of the two gaps between consecutive flanks, the ridge's and the groove's, whose sum is
    /// the pitch, one narrows with the radius: `D_R` keeps one sign over the family, so that
    /// gap is widest at the inner land, and where it is negative there it is negative at every
    /// radius of the band. The original sections are proved ordered and the family regular up
    /// to `end`, so the gaps keep their identity through the move.
    ///
    /// # Errors
    /// The original sections are not proved ordered, or the family not proved regular.
    pub fn closed_at_inner_land(&self, end: f64) -> Result<bool> {
        if !end.is_finite()
            || end <= 0.0
            || !self.pitch.is_finite()
            || self.pitch <= 0.0
            || self.winding.unsigned_abs() > 12_000
        {
            return Err(bad("invalid thread closing family"));
        }
        let initial = self.state(Ivl::from(0.0))?;
        if initial.gaps.iter().any(|gap| gap.lo <= 0.0) {
            return Err(bad("original thread sections are not proved ordered"));
        }
        let whole = self.state(Ivl::new(0.0, end))?;
        let [lower, rest, _, _] = self.state(Ivl::from(end))?.gaps;
        let narrowing = if whole.radial_rate.hi < 0.0 {
            lower
        } else if whole.radial_rate.lo > 0.0 {
            rest
        } else {
            return Err(bad("thread radial order changes over the offset family"));
        };
        Ok(narrowing.hi < 0.0)
    }

    fn boundary_event(&self, end: f64, surviving: bool) -> Result<Option<Ivl>> {
        if !end.is_finite()
            || end <= 0.0
            || !self.pitch.is_finite()
            || self.pitch <= 0.0
            || self.winding.unsigned_abs() > 12_000
        {
            return Err(bad("invalid thread event family"));
        }
        let initial = self.state(Ivl::from(0.0))?;
        let final_state = self.state(Ivl::from(end))?;
        let whole = self.state(Ivl::new(0.0, end))?;
        let mut result: Option<Ivl> = None;
        for (index, (((start, finish), gap), rate)) in initial
            .gaps
            .into_iter()
            .zip(final_state.gaps)
            .zip(whole.gaps)
            .zip(whole.rates)
            .enumerate()
        {
            if surviving && !whole.fit_indices()?.contains(&index) {
                continue;
            }
            if start.lo <= 0.0 {
                return Err(bad("original thread sections are not proved ordered"));
            }
            if gap.lo > 0.0 || rate.lo >= 0.0 || (rate.hi < 0.0 && finish.lo > 0.0) {
                continue;
            }
            if finish.lo > 0.0 {
                self.positive_gap_through(index, end)?;
                continue;
            }
            if finish.hi >= 0.0 {
                return Err(bad("first thread boundary event is not resolved"));
            }
            let event = self.event_bracket(index, end)?;
            result = Some(match result {
                None => event,
                Some(previous) => Ivl::new(previous.lo.min(event.lo), previous.hi.min(event.hi)),
            });
        }
        Ok(result)
    }

    /// A nonmonotone gap can still remain strictly positive. Cover the whole
    /// family by positive interval enclosures rather than infer its sign from
    /// endpoint evaluations or require one global derivative enclosure.
    fn positive_gap_through(&self, gap: usize, end: f64) -> Result<()> {
        let mut pending = vec![(Ivl::new(0.0, end), 0_u32)];
        let mut budget = 4096_usize;
        while let Some((family, depth)) = pending.pop() {
            cancelled(self.cancel.as_ref())?;
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| bad("thread gap positivity budget exceeded"))?;
            let value = self
                .state(family)?
                .gaps
                .get(gap)
                .copied()
                .ok_or_else(|| bad("invalid thread event index"))?;
            if value.lo > 0.0 {
                continue;
            }
            let mid = family.mid();
            if value.hi <= 0.0 || depth >= 32 || !(family.lo < mid && mid < family.hi) {
                return Err(bad(
                    "thread gap is not proved positive throughout the family",
                ));
            }
            pending.push((Ivl::new(mid, family.hi), depth + 1));
            pending.push((Ivl::new(family.lo, mid), depth + 1));
        }
        Ok(())
    }

    fn state(&self, family: Ivl) -> Result<State> {
        let mut pending = vec![(family, 0_u32)];
        let mut budget = 4096_usize;
        let mut result: Option<State> = None;
        while let Some((cell, depth)) = pending.pop() {
            cancelled(self.cancel.as_ref())?;
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| bad("thread family chart budget exceeded"))?;
            if let Some(state) = self.state_cell(cell)? {
                result = Some(match result {
                    None => state,
                    Some(previous) => State {
                        gaps: hull_four(previous.gaps, state.gaps),
                        rates: hull_four(previous.rates, state.rates),
                        radial_rate: previous.radial_rate.hull(state.radial_rate),
                    },
                });
                continue;
            }
            let mid = cell.mid();
            if depth >= 32 || !(cell.lo < mid && mid < cell.hi) {
                return Err(bad(
                    "thread radial ordering is not proved over its offset family",
                ));
            }
            pending.push((Ivl::new(mid, cell.hi), depth + 1));
            pending.push((Ivl::new(cell.lo, mid), depth + 1));
        }
        result.ok_or_else(|| bad("thread family has no interval"))
    }

    /// A chart enclosure can lose the sign of the radial gap derivative over
    /// a wide offset interval. None requests subdivision of that interval;
    /// every accepted cell still proves regularity and ordering everywhere.
    fn state_cell(&self, family: Ivl) -> Result<Option<State>> {
        let [lower, upper] = self.radii;
        if !upper.stays_above(lower, family) {
            return Ok(None);
        }
        let [a, b] = &self.flanks;
        let xa = a.domain(self.radii, family, self.displacement())?;
        let xb = b.domain(self.radii, family, self.displacement())?;
        let [a_lower, a_upper] = self.radii.map(|r| a.inverse_cell(xa, r, family));
        let [b_lower, b_upper] = self.radii.map(|r| b.inverse_cell(xb, r, family));
        let (Some(a_lower), Some(a_upper), Some(b_lower), Some(b_upper)) =
            (a_lower?, a_upper?, b_lower?, b_upper?)
        else {
            return Ok(None);
        };
        // The search support has padding to bracket the inverse. Radial gap
        // ordering is needed only between the two cylinder roots, not on that
        // padding, where even a regular continued wall can turn in height.
        // Monotone R(x) proves these endpoint-root hulls cover the entire band.
        let aa = a.graph_derivative(a_lower.source.hull(a_upper.source), family)?;
        let bb = b.graph_derivative(b_lower.source.hull(b_upper.source), family)?;
        let radial_rate = bb.height_by_radius - aa.height_by_radius;
        if radial_rate.mig() <= 0.0 {
            return Ok(None);
        }
        let [(lower, dlower), (upper, dupper)] =
            [(a_lower, b_lower), (a_upper, b_upper)].map(|(first, second)| {
                (
                    second.height - first.height
                        + Ivl::from(self.winding as f64) * Ivl::from(self.pitch),
                    second.height_rate - first.height_rate,
                )
            });
        let period = Ivl::from(self.pitch);
        Ok(Some(State {
            gaps: [lower, period - lower, upper, period - upper],
            rates: [
                dlower,
                Ivl::from(0.0) - dlower,
                dupper,
                Ivl::from(0.0) - dupper,
            ],
            radial_rate,
        }))
    }

    /// Proves every intermediate offset on [0,1] remains a regular, ordered
    /// periodic band. Returns the final roots needed for support continuation.
    pub fn certify(&self) -> Result<[[Ivl; 2]; 2]> {
        if !self.pitch.is_finite() || self.pitch <= 0.0 || self.winding.unsigned_abs() > 12_000 {
            return Err(bad(
                "thread band needs a finite positive pitch and bounded winding",
            ));
        }
        // This constructor still requires two cylindrical lands. The surviving
        // section certificate is also valid after their extinction, but using
        // its Crossing boundary requires the topology builder to change adjacency.
        let boundaries = self.surviving_section(1.0)?;
        for (expected, boundary) in boundaries.iter().enumerate() {
            match boundary {
                SectionBoundary::Cylinder {
                    index,
                    radius,
                    sources,
                } => {
                    if *index != expected
                        || !radius.lo.is_finite()
                        || sources
                            .iter()
                            .any(|s| !s.lo.is_finite() || !s.hi.is_finite())
                    {
                        return Err(bad("thread cylinder boundary is unresolved"));
                    }
                }
                SectionBoundary::Crossing { .. } => {
                    return Err(bad(
                        "thread land is replaced by a helical crossing; changed adjacency is required",
                    ));
                }
            }
        }
        let initial = self.state(Ivl::from(0.0))?;
        if initial.gaps.iter().any(|gap| gap.lo <= 0.0) {
            return Err(bad("original thread sections are not proved ordered"));
        }
        let mut pending = vec![(Ivl::new(0.0, 1.0), 0_u32)];
        let mut budget = 4096_usize;
        while let Some((family, depth)) = pending.pop() {
            cancelled(self.cancel.as_ref())?;
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| bad("thread ordering certificate budget exceeded"))?;
            let state = self.state(family)?;
            if state.gaps.iter().all(|gap| gap.lo > 0.0) {
                continue;
            }
            if state.gaps.iter().any(|gap| gap.hi <= 0.0) {
                return Err(bad("offset thread sections reach a land-extinction event"));
            }
            let mid = family.mid();
            if depth >= 32 || !(family.lo < mid && mid < family.hi) {
                return Err(bad(
                    "thread section ordering is unresolved at a boundary event",
                ));
            }
            pending.push((Ivl::new(mid, family.hi), depth + 1));
            pending.push((Ivl::new(family.lo, mid), depth + 1));
        }
        let final_family = Ivl::from(1.0);
        let [first, second] = self.flanks.each_ref().map(|flank| -> Result<[Ivl; 2]> {
            let source = flank.domain(self.radii, Ivl::new(0.0, 1.0), self.displacement())?;
            let [a, b] = self.radii;
            Ok([
                flank.inverse(source, a, final_family)?.source,
                flank.inverse(source, b, final_family)?.source,
            ])
        });
        Ok([first?, second?])
    }

    /// A zero of a strictly decreasing endpoint gap is the unique first event
    /// for that gap. Returned root enclosures come from interval signs,
    /// never from rebuilding offsets or a sampled geometric predicate.
    pub fn event_bracket(&self, gap: usize, end: f64) -> Result<Ivl> {
        let rate = self.decreasing_gap_rate(gap, end)?;
        let value = |t: f64| -> Result<Ivl> {
            self.state(Ivl::from(t))?
                .gaps
                .get(gap)
                .copied()
                .ok_or_else(|| bad("invalid thread event index"))
        };
        if value(0.0)?.lo <= 0.0 || value(end)?.hi >= 0.0 {
            return Err(bad("thread event has no proved sign bracket"));
        }
        let (mut lo, mut hi) = (0.0, end);
        for _ in 0..64 {
            let mid = lo + (hi - lo) * 0.5;
            if !(lo < mid && mid < hi) {
                break;
            }
            let at = value(mid)?;
            if at.lo > 0.0 {
                lo = mid;
            } else if at.hi < 0.0 {
                hi = mid;
            } else {
                // The root enclosure follows from the mean-value theorem and
                // the proved derivative over the complete original bracket.
                let root = Ivl::from(mid) - at / rate;
                return Ok(Ivl::new(lo.max(root.lo), hi.min(root.hi)));
            }
        }
        Ok(Ivl::new(lo, hi))
    }

    /// The implicit radius root varies with the requested offset. Enclosing
    /// that entire motion in one interval can lose the sign of dG/dlambda.
    /// Prove that sign over a covering of the complete family, and retain the
    /// hull as the mean-value bound used by event root isolation.
    fn decreasing_gap_rate(&self, gap: usize, end: f64) -> Result<Ivl> {
        if !end.is_finite() || end <= 0.0 {
            return Err(bad("invalid thread event family"));
        }
        let mut pending = vec![(Ivl::new(0.0, end), 0_u32)];
        let mut budget = 4096_usize;
        let mut result: Option<Ivl> = None;
        while let Some((family, depth)) = pending.pop() {
            cancelled(self.cancel.as_ref())?;
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| bad("thread event derivative budget exceeded"))?;
            let rate = self
                .state(family)?
                .rates
                .get(gap)
                .copied()
                .ok_or_else(|| bad("invalid thread event index"))?;
            if rate.hi < 0.0 {
                result = Some(result.map_or(rate, |old| old.hull(rate)));
                continue;
            }
            let mid = family.mid();
            if rate.lo >= 0.0 || depth >= 32 || !(family.lo < mid && mid < family.hi) {
                return Err(bad("thread event monotonicity is not proved"));
            }
            pending.push((Ivl::new(mid, family.hi), depth + 1));
            pending.push((Ivl::new(family.lo, mid), depth + 1));
        }
        result.ok_or_else(|| bad("thread event has no offset interval"))
    }
}

/// Enclose the unit direction of the stored screw axis, preserving exact
/// coordinate axes as point intervals.
///
/// # Errors
/// A finite nonzero axis is not proved.
pub fn unit_screw_axis(axis: Vec3) -> Result<Box3> {
    let v = boxed(axis.to_array());
    if [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].contains(&axis) {
        return Ok(v);
    }
    let length = norm(v);
    if !length.is_finite() || length.lo <= 0.0 {
        return Err(bad("thread cap needs a finite nonzero axis"));
    }
    Ok(scale_box(v, Ivl::from(1.0) / length))
}

/// How far `to - from` runs along `axis`, and the most it leaves the axis by.
///
/// # Errors
/// A finite nonzero axis is not proved.
pub fn along_and_across(from: Vec3, to: Vec3, axis: Vec3) -> Result<(Ivl, f64)> {
    if from == to {
        return Ok((Ivl::from(0.0), 0.0));
    }
    let unit = unit_screw_axis(axis)?;
    let step = subtract(boxed(to.to_array()), boxed(from.to_array()));
    let along = dot(step, unit);
    Ok((along, norm(subtract(step, scale_box(unit, along))).hi))
}

/// How far apart at most the axes of two screw motions are that are otherwise the same: turning
/// about the same direction with the same pitch, from an origin anywhere along the axis. A motion
/// does not depend on where along its axis the origin stands. `None` for motions that differ.
///
/// # Errors
/// A finite nonzero axis is not proved.
pub fn coaxial_drift(a: &super::ScrewMotion, b: &super::ScrewMotion) -> Result<Option<f64>> {
    if a.axis() != b.axis()
        || a.pitch() != b.pitch()
        || !a.has_zero_radial_displacement()
        || !b.has_zero_radial_displacement()
    {
        return Ok(None);
    }
    let (_, across) = along_and_across(a.origin(), b.origin(), a.axis())?;
    Ok(across.is_finite().then_some(across))
}

/// Axial motion of a helix/plane endpoint. Unlike an interior fixed-azimuth
/// point, the endpoint also changes azimuth to stay on the tilted plane.
///
/// # Errors
/// The cone of directions at the plane does not prove a transverse crossing.
pub fn cap_axial_motion(
    planes: [&crate::geom::axis2_placement::Axis2Placement; 2],
    axis: Vec3,
    rise: Ivl,
    radius: Ivl,
    root: &Inverse,
    radius_rate: Ivl,
    radius_by_angle: f64,
) -> Result<f64> {
    let [old, plane] = planes;
    if old.x_axis() != plane.x_axis() || old.y_axis() != plane.y_axis() {
        return Err(bad("a moving thread cap must keep its normal"));
    }
    let normal = cross(
        boxed(plane.x_axis().to_array()),
        boxed(plane.y_axis().to_array()),
    );
    let axis = unit_screw_axis(axis)?;
    let axial = dot(normal, axis);
    let transverse = norm(cross(normal, axis));
    // Differentiate n·(rho*e(phi)+axis*(G(rho, lambda)+h*phi)-p)=0.
    // At a fixed azimuth, root.height_rate includes the radial motion.
    // The angular derivative adds G_rho*rho_phi and rho_phi*e(phi),
    // which vanish for a coaxial circle.
    let rho_phi = Ivl::from(radius_by_angle);
    let height_by_angle = Ivl::from(root.height_by_radius.mag()) * rho_phi;
    let transverse_by_angle = Ivl::from(radius.mag()) + rho_phi;
    let denominator = Ivl::from(rise.mig()) * Ivl::from(axial.mig())
        - transverse * transverse_by_angle
        - Ivl::from(axial.mag()) * height_by_angle;
    if denominator.lo <= 0.0 {
        return Err(bad("thread cap crossing is not proved transverse"));
    }
    // Substituting phi_lambda cancels the axial part of the numerator. The
    // translated plane contributes h * n·(p_new - p_old) to it.
    let plane_motion = dot(
        normal,
        subtract(
            boxed(plane.origin().to_array()),
            boxed(old.origin().to_array()),
        ),
    );
    let rise = Ivl::from(rise.mag());
    let motion = (transverse
        * (transverse_by_angle * Ivl::from(root.height_rate.mag())
            + (rise + height_by_angle) * Ivl::from(radius_rate.mag()))
        + rise * Ivl::from(plane_motion.mag()))
        / denominator;
    if !motion.hi.is_finite() {
        return Err(bad("thread cap endpoint motion is unbounded"));
    }
    Ok(motion.hi)
}

/// Enclose the cap's axial coordinates over the complete radial disk and prove
/// every screw orbit crosses it transversely. Two returned slabs must also be
/// disjoint before their cap crossings are known to be ordered.
///
/// # Errors
/// The plane is not proved transverse to every orbit in the disk.
pub fn cap_slab(
    placement: &crate::geom::axis2_placement::Axis2Placement,
    origin: Vec3,
    axis: Vec3,
    rise: Ivl,
    radius_max: f64,
) -> Result<Ivl> {
    let n = cross(
        boxed(placement.x_axis().to_array()),
        boxed(placement.y_axis().to_array()),
    );
    let axis = unit_screw_axis(axis)?;
    let axial = dot(n, axis);
    let normal_perp = cross(n, axis);
    let amplitude = norm(normal_perp) * Ivl::from(radius_max);
    if axial.mig() <= 0.0 || (Ivl::from(rise.mig()) * Ivl::from(axial.mig())).lo <= amplitude.hi {
        return Err(bad(
            "thread endcap is not proved transverse to every screw orbit",
        ));
    }
    let c = dot(
        n,
        subtract(
            boxed(placement.origin().to_array()),
            boxed(origin.to_array()),
        ),
    );
    Ok((c + Ivl::new(-amplitude.hi, amplitude.hi)) / axial)
}

/// Prove a common meridian from a coordinate plane containing the exact screw
/// axis and both full affine sections. The radial vector need not itself be
/// a world axis. Projection onto its outward-rounded unit direction gives
/// the original radius in this plane, so the affine-domain proof still applies.
pub fn screw_meridian(origin: Vec3, axis: Vec3, points: &[Vec3]) -> Option<(Vec3, [Box3; 2])> {
    if points.is_empty() {
        return None;
    }
    let aligned = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
    let positive = |unit: Box3| {
        points.iter().all(|p| {
            let from_origin = subtract(boxed(p.to_array()), boxed(origin.to_array()));
            dot(from_origin, unit).lo > 0.0
        })
    };
    for normal in [Vec3::X, Vec3::Y, Vec3::Z] {
        if axis.dot(normal) != 0.0 || points.iter().any(|p| p.dot(normal) != origin.dot(normal)) {
            continue;
        }
        let radial = axis.cross(normal);
        let components = boxed(radial.to_array());
        let length = norm(components);
        if length.lo <= 0.0 || !length.hi.is_finite() {
            continue;
        }
        let unit = if aligned.contains(&radial) {
            components
        } else {
            scale_box(components, Ivl::from(1.0) / length)
        };
        if positive(unit) {
            return Some((radial, [unit, boxed(normal.to_array())]));
        }
        let opposite = unit.map(|component| Ivl::new(-component.hi, -component.lo));
        if positive(opposite) {
            return Some((-radial, [opposite, boxed(normal.to_array())]));
        }
    }
    None
}

/// [`screw_meridian`], or the half-plane through the first point where rounding left the
/// sections off a coordinate plane: a hole away from the origin, a groove started at any
/// angle. Every point lies within `tolerance` of the half-plane, on its open side. The
/// directions enclose an orthonormal frame, and nothing is moved onto it: a flank's bounds
/// carry each point's own phase out of the half-plane
/// ([`ScrewOffsetSection::meridian_family_chart_bounds`]).
pub fn near_screw_meridian(
    origin: Vec3,
    axis: Vec3,
    points: &[Vec3],
    tolerance: f64,
) -> Option<(Vec3, [Box3; 2])> {
    if let Some(exact) = screw_meridian(origin, axis, points) {
        return Some(exact);
    }
    let from_origin = *points.first()? - origin;
    let radial = from_origin - axis * (from_origin.dot(axis) / axis.length_squared());
    let unit_axis = unit_screw_axis(axis).ok()?;
    let reference = boxed(radial.to_array());
    let reference = subtract(reference, scale_box(unit_axis, dot(reference, unit_axis)));
    let length = norm(reference);
    if !length.is_finite() || length.lo <= 0.0 {
        return None;
    }
    let e = scale_box(reference, Ivl::from(1.0) / length);
    let f = cross(unit_axis, e);
    points
        .iter()
        .all(|p| {
            let q = subtract(boxed(p.to_array()), boxed(origin.to_array()));
            dot(q, e).lo > 0.0 && dot(q, f).mag() <= tolerance
        })
        .then_some((radial, [e, f]))
}

/// Enclose the common point of a normal-offset flank, a cylinder and a
/// transverse cap. The height slab and pitch bound the unwrapped turn.
/// The cylinder's radius envelope and its axial drift bound the section radius.
///
/// # Errors
/// Invalid geometry or a crossing whose transversality cannot be proved.
pub fn thread_cap_corner(
    k: &crate::kernel::Kernel,
    wall: &super::ProceduralSweep,
    cylinder: &crate::surface::cone::Cone,
    cap: &crate::geom::axis2_placement::Axis2Placement,
    tolerance: f64,
) -> Result<Option<Vec3>> {
    Ok(thread_cap_corner_at(k, wall, cylinder, cap, tolerance)?.map(|(point, _)| point))
}

/// [`thread_cap_corner`], with the definition's profile and turn parameters there.
///
/// # Errors
/// As [`thread_cap_corner`].
pub fn thread_cap_corner_at(
    k: &crate::kernel::Kernel,
    wall: &super::ProceduralSweep,
    cylinder: &crate::surface::cone::Cone,
    cap: &crate::geom::axis2_placement::Axis2Placement,
    tolerance: f64,
) -> Result<Option<(Vec3, [f64; 2])>> {
    use crate::blend::fillet_section::interval::sin_cos_certified;
    let (Some(source), Some(motion)) = (wall.normal_offset_source(), wall.screw()) else {
        return Ok(None);
    };
    let axis = motion.axis();
    let origin = motion.origin();
    let lead =
        Ivl::from(motion.pitch()) / Ivl::checked(std::f64::consts::TAU, std::f64::consts::TAU);
    if lead.mig() <= 0.0 {
        return Ok(None);
    }
    let cap_height = |radius| cap_slab(cap, origin, axis, lead, radius);
    let (radius, angular, axial) =
        if let Some(band) = parallel_cylinder_band(cylinder, origin, axis, tolerance)? {
            (band.radius, band.radius_by_angle, 0.0)
        } else {
            let cylinder = cylinder.canonical();
            let limit = 2.0 * cylinder.radius;
            if cylinder.semi_angle_deg != 0.0 || !limit.is_finite() || limit <= 0.0 {
                return Ok(None);
            }
            let Some(band) = slab_cylinder_band(
                &cylinder.origin,
                origin,
                axis,
                cap_height(limit)?,
                Ivl::from(cylinder.radius),
            ) else {
                return Ok(None);
            };
            if band.radius.hi >= limit {
                return Ok(None);
            }
            (band.radius, band.radius_by_angle, band.radius_by_height)
        };
    let [start, end] = source.points;
    let Some((radial, [e, normal])) = near_screw_meridian(origin, axis, &source.points, tolerance)
    else {
        return Ok(None);
    };
    let k_axis = unit_screw_axis(axis)?;
    // The azimuth tangent has the orientation of k × e, while the
    // coordinate-plane proof provides its exact, signed cardinal direction.
    let f = if axis
        .cross(radial)
        .dot(Vec3::new(normal[0].lo, normal[1].lo, normal[2].lo))
        > 0.0
    {
        normal
    } else {
        normal.map(|x| Ivl::new(-x.hi, -x.lo))
    };
    let [w0, w1] = source.parameters.map(Ivl::from);
    let native = wall.profile().natural_interval();
    let domain = Ivl::new(
        ((Ivl::from(native.min()) - w0) / (w1 - w0)).hi,
        ((Ivl::from(native.max()) - w0) / (w1 - w0)).lo,
    );
    let fixed = |origin| Affine {
        origin,
        rate: Ivl::from(0.0),
    };
    let flank = Flank {
        section: source.section(motion)?,
        radius: Affine {
            origin: dot(
                subtract(boxed(start.to_array()), boxed(origin.to_array())),
                e,
            ),
            rate: dot(subtract(boxed(end.to_array()), boxed(start.to_array())), e),
        },
        distance: fixed(Ivl::from(source.distance)),
        slide: None,
        radial,
        cancel: k.cancel.clone(),
    };
    let (root, rate, azimuth) = flank
        .inverse(domain, fixed(radius), Ivl::from(0.0))?
        .follow_cylinder(Ivl::from(0.0), angular, axial, lead)?;
    if azimuth > 0.0 {
        cap_axial_motion([cap, cap], axis, lead, radius, &root, rate, azimuth)?;
    }
    let height = cap_height(radius.hi)?;
    let angle = (height - root.height) / lead;
    let profile = root.parameter();
    let phase = flank
        .section
        .meridian_bounds(profile.lo, profile.hi, radial)?
        .phase;
    let turn = angle - phase;
    let (Some(&first), Some(&last)) = (wall.stations().first(), wall.stations().last()) else {
        return Ok(None);
    };
    if !(first <= turn.lo && turn.hi <= last) {
        return Ok(None);
    }
    let (sin, cos) = sin_cos_certified(angle);
    let mut bounds = boxed(origin.to_array());
    for (((coordinate, k), e), f) in bounds.iter_mut().zip(k_axis).zip(e).zip(f) {
        *coordinate = *coordinate + k * height + radius * (e * cos + f * sin);
    }
    let point = bounds.map(Ivl::mid);
    let enclosure = bounds
        .into_iter()
        .zip(point)
        .fold(Ivl::from(0.0), |sum, (x, p)| {
            sum + Ivl::from((x - Ivl::from(p)).mag())
        })
        .hi;
    let [x, y, z] = point;
    let at = [(w0 + profile * (w1 - w0)).mid(), turn.mid()];
    Ok((enclosure.is_finite() && enclosure <= tolerance).then_some((Vec3::new(x, y, z), at)))
}

/// Prove that an unchanged non-neighbouring plane misses the whole thread band.
pub fn plane_clears_thread(
    p: &crate::geom::axis2_placement::Axis2Placement,
    origin: Vec3,
    axis: Vec3,
    height: Ivl,
    radius: f64,
    tolerance: f64,
) -> bool {
    let n = cross(boxed(p.x_axis().to_array()), boxed(p.y_axis().to_array()));
    let centre = dot(
        n,
        subtract(boxed(origin.to_array()), boxed(p.origin().to_array())),
    );
    let Ok(axis) = unit_screw_axis(axis) else {
        return false;
    };
    let axial = dot(n, axis) * height;
    let transverse = (norm(cross(n, axis)) * Ivl::from(radius)).hi;
    let signed = centre + axial + Ivl::new(-transverse, transverse);
    let margin = (norm(n) * Ivl::from(tolerance)).hi;
    signed.lo.is_finite()
        && signed.hi.is_finite()
        && margin.is_finite()
        && (signed.lo > margin || signed.hi < -margin)
}

/// Parameter enclosure of the entire cap disk. Inverting the plane's literal
/// Gram matrix retains its stored tilt and scale.
///
/// # Errors
/// The plane placement is singular.
pub fn cap_disk_parameters(
    placement: &crate::geom::axis2_placement::Axis2Placement,
    scale: [f64; 2],
    origin: Vec3,
    axis: Vec3,
    radius_max: f64,
    height: Ivl,
) -> Result<[Ivl; 2]> {
    let cardinal = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
    let disk = if cardinal.contains(&axis) {
        axis.to_array().map(|k| {
            if k == 0.0 {
                Ivl::new(-radius_max, radius_max)
            } else {
                Ivl::from(k) * height
            }
        })
    } else {
        let [x, y, z] = unit_screw_axis(axis)?;
        // The radius projected onto a world coordinate is the disk radius
        // times the length of the other two components of the unit axis.
        [(x, y, z), (y, z, x), (z, x, y)].map(|(k, a, b)| {
            let transverse = ((a.square() + b.square()).sqrt() * Ivl::from(radius_max)).hi;
            k * height + Ivl::new(-transverse, transverse)
        })
    };
    let [x, y, z] = boxed(origin.to_array());
    let [a, b, c] = disk;
    cap_box_parameters(placement, scale, [x + a, y + b, z + c])
}

/// Enclose the plane parameters of a world-space box.
///
/// # Errors
/// The plane placement is singular.
pub fn cap_box_parameters(
    placement: &crate::geom::axis2_placement::Axis2Placement,
    scale: [f64; 2],
    bounds: [Ivl; 3],
) -> Result<[Ivl; 2]> {
    let q = subtract(bounds, boxed(placement.origin().to_array()));
    let x = boxed(placement.x_axis().to_array());
    let y = boxed(placement.y_axis().to_array());
    let xx = dot(x, x);
    let xy = dot(x, y);
    let yy = dot(y, y);
    let determinant = xx * yy - xy * xy;
    let [sx, sy] = scale;
    if determinant.lo <= 0.0 || sx == 0.0 || sy == 0.0 {
        return Err(bad("thread endcap placement is singular"));
    }
    let u = (yy * dot(x, q) - xy * dot(y, q)) / determinant / Ivl::from(sx);
    let v = (xx * dot(y, q) - xy * dot(x, q)) / determinant / Ivl::from(sy);
    Ok([u, v])
}

/// Radius and angular derivative bounds for a parallel cylindrical support.
pub struct CylinderBand {
    /// Effective radius about the cylinder's own centre, including placement scale.
    pub circle_radius: Ivl,
    /// Derivative of radial distance along a fixed screw ray by effective circle radius.
    pub radius_by_circle: Ivl,
    /// All radial distances measured from the screw axis.
    pub radius: Ivl,
    /// Upper bound on the absolute derivative of that distance with azimuth.
    pub radius_by_angle: f64,
}

/// Prove coaxiality about a signed coordinate axis and enclose the circle radius.
///
/// # Errors
/// A proved coaxial support has a nonpositive or unbounded radius.
pub fn coaxial_cylinder_radius(
    cone: &crate::surface::cone::Cone,
    origin: Vec3,
    axis: Vec3,
) -> Result<Option<Ivl>> {
    Ok(parallel_cylinder_band(cone, origin, axis, 0.0)?.map(|band| band.radius))
}

/// Enclose a parallel circular cylinder whose axis differs from the screw axis by
/// at most `centre_budget`. With transverse centre displacement q and ray direction e,
/// the positive root is q·e + sqrt(R² - |q|² + (q·e)²).
///
/// # Errors
/// A proved parallel support has a nonpositive or unbounded radius.
pub fn parallel_cylinder_band(
    cone: &crate::surface::cone::Cone,
    origin: Vec3,
    axis: Vec3,
    centre_budget: f64,
) -> Result<Option<CylinderBand>> {
    let frame = cone.canonical();
    if frame.semi_angle_deg != 0.0
        || ![Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].contains(&axis)
    {
        return Ok(None);
    }
    let x = frame.origin.x_axis();
    let y = frame.origin.y_axis();
    if (axis.x != 0.0 && (x.x != 0.0 || y.x != 0.0))
        || (axis.y != 0.0 && (x.y != 0.0 || y.y != 0.0))
        || (axis.z != 0.0 && (x.z != 0.0 || y.z != 0.0))
        || (y != axis.cross(x) && y != -axis.cross(x))
    {
        return Ok(None);
    }
    let centre = frame.origin.origin();
    let displacement = |centre, origin, axis| {
        if axis != 0.0 || centre == origin {
            Ivl::from(0.0)
        } else {
            Ivl::from(centre) - Ivl::from(origin)
        }
    };
    let transverse = [
        displacement(centre.x, origin.x, axis.x),
        displacement(centre.y, origin.y, axis.y),
        displacement(centre.z, origin.z, axis.z),
    ];
    let circle = Ivl::from(frame.radius) * norm(boxed(x.to_array()));
    if circle.lo <= 0.0 || !circle.hi.is_finite() {
        return Err(bad("parallel circle radius is not finite and positive"));
    }
    if transverse.iter().all(|x| x.lo == 0.0 && x.hi == 0.0) {
        return Ok(Some(CylinderBand {
            circle_radius: circle,
            radius_by_circle: Ivl::from(1.0),
            radius: circle,
            radius_by_angle: 0.0,
        }));
    }
    let e = Ivl::from(norm(transverse).hi);
    if e.hi > centre_budget || circle.lo <= e.hi {
        return Ok(None);
    }
    let smallest_circle = Ivl::from(circle.lo);
    let square_root = (smallest_circle * smallest_circle - e * e).sqrt();
    // The positive root's derivative is R/sqrt(R²-|q|²+(q·e)²).
    // It is at least one, and its upper bound decreases as R grows.
    let gain = (smallest_circle / square_root).hi;
    let radius_by_angle = (e * (Ivl::from(1.0) + e / square_root)).hi;
    if !radius_by_angle.is_finite() || !gain.is_finite() {
        return Ok(None);
    }
    Ok(Some(CylinderBand {
        circle_radius: circle,
        radius_by_circle: Ivl::new(1.0, gain),
        radius: circle + Ivl::new(-e.hi, e.hi),
        radius_by_angle,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::procedural_sweep::ScrewMotion;

    #[test]
    fn cylinder_motion_refuses_non_finite_bounds_before_the_zero_height_shortcut() {
        let root = || Inverse {
            source: Ivl::from(0.5),
            height: Ivl::from(0.0),
            height_rate: Ivl::from(0.5),
            height_by_radius: Ivl::from(0.5),
        };
        let rate = Ivl::new(-0.25, 0.5);
        let angle = 0.125;
        let rise = Ivl::from(0.75);
        let (unchanged, returned_rate, returned_angle) =
            root().follow_cylinder(rate, angle, 0.0, rise).unwrap();
        assert_eq!(unchanged.height_rate, Ivl::from(0.5));
        assert_eq!(returned_rate, rate);
        assert_eq!(returned_angle, angle);

        for value in [f64::NEG_INFINITY, f64::INFINITY, f64::NAN] {
            let unbounded = Ivl::from(value);
            for result in [
                root().follow_cylinder(unbounded, angle, 0.0, rise),
                root().follow_cylinder(rate, value, 0.0, rise),
                root().follow_cylinder(rate, angle, value, rise),
                root().follow_cylinder(rate, angle, 0.0, unbounded),
            ] {
                assert!(matches!(
                    result,
                    Err(SolidError::InvalidInput { operation: OP, .. })
                ));
            }
        }
    }

    #[test]
    fn a_translating_perpendicular_cap_adds_its_axial_travel() {
        use crate::geom::axis2_placement::Axis2Placement;

        let cap = Axis2Placement::new(Vec3::new(0.0, 0.0, 15.0), Vec3::X, Vec3::Y);
        let moved = Axis2Placement::new(Vec3::new(0.0, 0.0, 14.75), Vec3::X, Vec3::Y);
        let tilted = Axis2Placement::new(Vec3::new(0.0, 0.0, 14.75), Vec3::X, Vec3::Z);
        let root = Inverse {
            source: Ivl::from(0.5),
            height: Ivl::from(0.0),
            height_rate: Ivl::from(0.5),
            height_by_radius: Ivl::from(0.5),
        };
        let bound = |new| {
            cap_axial_motion(
                [&cap, new],
                Vec3::Z,
                Ivl::from(0.5),
                Ivl::from(9.0),
                &root,
                Ivl::from(-0.25),
                0.0,
            )
        };

        // A plane perpendicular to the screw axis fixes the endpoint's height.
        // Its motion is exactly the plane's own axial travel.
        assert!(bound(&cap).unwrap() <= 1e-12);
        assert!((0.25..=0.25 + 1e-12).contains(&bound(&moved).unwrap()));
        assert!(bound(&tilted).is_err());
    }

    #[test]
    fn a_tilted_cap_disk_keeps_its_transverse_projection() {
        use crate::geom::axis2_placement::Axis2Placement;

        let [u, v] = cap_disk_parameters(
            &Axis2Placement::IDENTITY,
            [1.0; 2],
            Vec3::ZERO,
            Vec3::new(0.0, 0.6, 0.8),
            2.0,
            Ivl::from(0.0),
        )
        .unwrap();
        assert!(u.lo <= -2.0 && u.hi >= 2.0);
        assert!(v.lo <= -1.6 && v.hi >= 1.6);
    }

    #[test]
    fn a_parallel_land_bounds_the_actual_radius_and_azimuthal_rate() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::kernel::Kernel;
        use crate::surface::cone::Cone;

        let k = Kernel::default();
        let cylinder = |centre, radius| {
            let frame = Axis2Placement::new(centre, Vec3::X, Vec3::Y);
            Cone::create_canonical_cylinder(&k, &frame, radius).unwrap()
        };
        let coaxial = cylinder(Vec3::new(0.0, 0.0, 40.0), 5.0);
        let radius = coaxial_cylinder_radius(&coaxial, Vec3::ZERO, Vec3::Z)
            .unwrap()
            .unwrap();
        assert!(radius.lo <= 5.0 && radius.hi >= 5.0);

        let shifted = cylinder(Vec3::new(0.001, 0.0, 40.0), 5.0);
        assert!(coaxial_cylinder_radius(&shifted, Vec3::ZERO, Vec3::Z)
            .unwrap()
            .is_none());
        let band = parallel_cylinder_band(&shifted, Vec3::ZERO, Vec3::Z, 0.002)
            .unwrap()
            .unwrap();
        assert!(band.radius.lo <= 4.999 && band.radius.hi >= 5.001);
        assert!(band.radius_by_angle >= 0.001);

        let moved = cylinder(Vec3::new(0.001, 0.0, 40.0), 4.8);
        let after = parallel_cylinder_band(&moved, Vec3::ZERO, Vec3::Z, 0.002)
            .unwrap()
            .unwrap();
        let gain = band.radius_by_circle.hull(after.radius_by_circle);
        let radial_motion = (after.circle_radius - band.circle_radius) * gain;
        let e = Ivl::from(0.001);
        // Along the ray perpendicular to the centre shift, the crossing is
        // sqrt(R²-e²). Along the parallel ray it moves exactly by the radius change.
        let perpendicular = |radius: Ivl| (radius * radius - e * e).sqrt();
        let normal_motion = perpendicular(Ivl::from(4.8)) - perpendicular(Ivl::from(5.0));
        assert!(radial_motion.lo <= normal_motion.lo && radial_motion.hi >= normal_motion.hi);
        assert!(radial_motion.lo <= -0.2 && radial_motion.hi >= -0.2);

        let touching_axis = cylinder(Vec3::new(5.0, 0.0, 0.0), 5.0);
        assert!(
            parallel_cylinder_band(&touching_axis, Vec3::ZERO, Vec3::Z, 6.0)
                .unwrap()
                .is_none()
        );
    }

    fn band() -> Band {
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let flanks = [-1.0, 1.0].map(|sign| Flank {
            section: ScrewOffsetSection::new(
                Vec3::new(4.0, 0.0, sign * 0.2),
                Vec3::new(5.2, 0.0, sign * 0.62),
                &motion,
                0.0,
            )
            .unwrap(),
            radius: Affine {
                origin: Ivl::from(4.0),
                rate: Ivl::from(1.2),
            },
            distance: Affine {
                origin: Ivl::from(0.0),
                rate: Ivl::from(0.02),
            },
            slide: None,
            radial: Vec3::X,
            cancel: None,
        });
        Band {
            flanks,
            radii: [4.1, 5.0].map(|r| Affine {
                origin: Ivl::from(r),
                rate: Ivl::from(0.0),
            }),
            pitch: 1.5,
            winding: 0,
            cancel: None,
        }
    }

    #[test]
    fn a_finite_thread_move_certifies_both_lands_throughout_the_move() {
        let band = band();
        assert!(band.first_event(1.0).unwrap().is_none());
        let roots = band.certify().unwrap();
        assert!(roots
            .into_iter()
            .flatten()
            .all(|x| 0.0 < x.lo && x.hi < 1.0));
        let [left, right] = band.surviving_section(1.0).unwrap();
        assert!(matches!(left, SectionBoundary::Cylinder { index: 0, .. }));
        assert!(matches!(right, SectionBoundary::Cylinder { index: 1, .. }));
    }

    /// A flank moved along the axis closes the gap ahead of it by as much. At the land of radius r
    /// the flanks of [`band`] stand 2 (0.2 + 0.35 (r - 4)) apart: 0.47 at 4.1 and 1.1 at 5, which
    /// leaves 0.4 of the pitch between the turns there. So the upper flank moved up by 0.3 keeps
    /// the band open and moved up by 0.5 closes it at 0.4 / 0.5 of the way; the lower one moved up
    /// by 0.5 meets the upper at 0.47 / 0.5.
    #[test]
    fn a_flank_moved_along_the_axis_closes_the_gap_ahead_of_it() {
        let moved = |index: usize, by: f64| {
            let mut band = band();
            // (the walls stand still otherwise: their own offset tilts the two gaps apart)
            for flank in &mut band.flanks {
                flank.distance.rate = Ivl::from(0.0);
            }
            band.flanks[index].slide = Some(Affine {
                origin: Ivl::from(0.0),
                rate: Ivl::from(by),
            });
            band
        };
        let open = moved(1, 0.3);
        assert!(open.first_event(1.0).unwrap().is_none());
        assert!(open.certify().is_ok());
        for (index, at) in [(1, 0.4 / 0.5), (0, 0.47 / 0.5)] {
            let event = moved(index, 0.5).first_event(1.0).unwrap().unwrap();
            assert!(
                event.lo - 1e-9 <= at && at <= event.hi + 1e-9 && event.hi - event.lo < 1e-6,
                "{index}: {event:?} for {at}"
            );
        }
    }

    /// Where its origin stands along the axis does not change a motion; anything else does.
    #[test]
    fn motions_about_one_axis_are_the_same_wherever_their_origins_stand_on_it() {
        let motion = |origin, axis, pitch| ScrewMotion::new(origin, axis, pitch, None).unwrap();
        let base = motion(Vec3::new(1.0, 2.0, 3.0), Vec3::Z, 1.5);
        assert_eq!(coaxial_drift(&base, &base).unwrap(), Some(0.0));
        let along = motion(Vec3::new(1.0, 2.0, 3.25), Vec3::Z, 1.5);
        assert!(coaxial_drift(&base, &along).unwrap().unwrap() < 1e-15);
        let beside = motion(Vec3::new(1.5, 2.0, 3.0), Vec3::Z, 1.5);
        let drift = coaxial_drift(&base, &beside).unwrap().unwrap();
        assert!((drift - 0.5).abs() < 1e-12, "{drift}");
        for other in [
            motion(Vec3::new(1.0, 2.0, 3.0), Vec3::Z, 1.75),
            motion(Vec3::new(1.0, 2.0, 3.0), Vec3::X, 1.5),
        ] {
            assert!(coaxial_drift(&base, &other).unwrap().is_none());
        }
    }

    /// A 60 degree ridge of pitch 1.75 on a land of radius 5, 1.3 wide there, inset by `t`
    /// with its lands (solidcraft#29672). Without a lead, each flank moves `t sec 30` along the
    /// axis into the ridge while the sinking land uncovers `t tan 30` more of it, so half the
    /// ridge is `0.65 - t (sec 30 - tan 30) = 0.65 - t / sqrt(3)` wide at the land and closes
    /// at `t = 0.65 sqrt(3) = 1.1258`. The lead tilts the normal, which only adds to the axial
    /// move: solving the offset point `p + t n` of the wall for the radius `5 - t` and height 0
    /// puts the closing at `t = 1.1220`. So 1.11 leaves a ridge and 1.13 does not.
    #[test]
    fn a_ridge_closes_at_its_root_once_the_inset_passes_its_half_width() {
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.75, None).unwrap();
        let slope = 1.0 / 3.0_f64.sqrt();
        let closed = |t: f64| {
            // the ridge lies between z = -h(r) and z = h(r), h(r) = 0.65 - (r - 5) / sqrt(3);
            // both walls' normals, profile tangent cross turn tangent, point up the axis, so
            // the lower flank moves into the ridge along its normal and the upper one against
            let flanks = [(-1.0, t), (1.0, -t)].map(|(side, distance)| Flank {
                section: ScrewOffsetSection::new(
                    Vec3::new(5.0, 0.0, side * 0.65),
                    Vec3::new(6.0, 0.0, side * (0.65 - slope)),
                    &motion,
                    distance,
                )
                .unwrap(),
                radius: Affine {
                    origin: Ivl::from(5.0),
                    rate: Ivl::from(1.0),
                },
                distance: Affine {
                    origin: Ivl::from(0.0),
                    rate: Ivl::from(distance),
                },
                slide: None,
                radial: Vec3::X,
                cancel: None,
            });
            let inset = Band {
                flanks,
                radii: [5.0, 6.0].map(|r| Affine {
                    origin: Ivl::from(r),
                    rate: Ivl::from(-t),
                }),
                pitch: 1.75,
                winding: 0,
                cancel: None,
            };
            inset.closed_at_inner_land(1.0).unwrap()
        };
        assert!(!closed(0.2));
        assert!(!closed(1.11));
        assert!(closed(1.13));
        assert!(closed(1.2));
    }

    #[test]
    fn cancellation_stops_section_certification() {
        let mut band = band();
        let token = CancelToken::new();
        token.cancel();
        band.cancel = Some(token);
        assert!(band
            .first_event(1.0)
            .is_err_and(|error| error.is_unported_or_cancelled()));
    }
}
