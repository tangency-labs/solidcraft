//! Where a point stands from a hatch line, held without rounding.
//!
//! A line that passes a corner of the outline, or runs along one of its edges, can do so within
//! the rounding of the coordinates. The enclosures of [`super::Bound`] then cannot tell the sides
//! of the line apart. Here the height of a point over the line is a sum of doubles that do not
//! overlap (`geom::expansion`), so its sign is exact and its enclosure is narrow for its own size.

use crate::geom::expansion::{grow_into_checked, product_pair};
use crate::math::Vec2;
use crate::prism::profile::line_family::phase::Param;

use super::{product, Bound, Frame, Result, UNCERTAIN};

/// A real number: the sum of `terms`, plus a number in `rest`. Only products too small for their
/// rounding error to be a double go in `rest`; without one it is zero, and the value is exact.
#[derive(Clone, Debug)]
pub(super) struct Exact {
    terms: Vec<f64>,
    rest: Bound,
}

impl Exact {
    pub(super) fn sum(values: &[f64]) -> Result<Self> {
        let mut terms = Vec::new();
        for &value in values {
            grow_into_checked(&mut terms, value).ok_or(UNCERTAIN)?;
        }
        Ok(Self {
            terms,
            rest: Bound::point(0.0)?,
        })
    }

    pub(super) fn product(a: &Self, b: &Self) -> Result<Self> {
        Self::sum(&[])?.plus_product(a, b)
    }

    /// The exact value of a family member's offset. One with a part below the normal doubles is
    /// only enclosed.
    pub(super) fn parameter(value: Param) -> Result<Self> {
        match value.terms() {
            Some(terms) => Self::sum(&terms),
            None => Ok(Self {
                terms: Vec::new(),
                rest: Bound::parameter(value)?,
            }),
        }
    }

    pub(super) fn neg(mut self) -> Self {
        for term in &mut self.terms {
            *term = -*term;
        }
        self.rest = self.rest.neg();
        self
    }

    /// `self + a b`.
    pub(super) fn plus_product(mut self, a: &Self, b: &Self) -> Result<Self> {
        for &x in &a.terms {
            for &y in &b.terms {
                if let Some((error, rounded)) = product_pair(x, y) {
                    grow_into_checked(&mut self.terms, error).ok_or(UNCERTAIN)?;
                    grow_into_checked(&mut self.terms, rounded).ok_or(UNCERTAIN)?;
                } else {
                    self.rest = self.rest.add(product(x, y)?)?;
                }
            }
        }
        let rest = a.rest.mul(b.bound()?)?.add(a.terms_bound()?.mul(b.rest)?)?;
        self.rest = self.rest.add(rest)?;
        Ok(self)
    }

    /// Encloses the value within a few units in the last place of its own size, when `rest` is
    /// zero: each term is larger than all the smaller ones together.
    pub(super) fn bound(&self) -> Result<Bound> {
        self.terms_bound()?.add(self.rest)
    }

    fn terms_bound(&self) -> Result<Bound> {
        self.terms
            .iter()
            .try_fold(Bound::point(0.0)?, |sum, &term| {
                sum.add(Bound::point(term)?)
            })
    }
}

/// One member of a line family: the points at its exact offset along the frame's normal.
pub(super) struct Line<'a> {
    pub frame: &'a Frame,
    pub offset: Bound,
    /// `u·u` for the frame's stored tangent `u`.
    pub norm: Exact,
    /// `-(u·u) offset`.
    level: Exact,
}

impl<'a> Line<'a> {
    pub(super) fn new(frame: &'a Frame, offset: Exact) -> Result<Self> {
        let [x, y] = [
            Exact::sum(&[frame.tangent.x])?,
            Exact::sum(&[frame.tangent.y])?,
        ];
        let norm = Exact::product(&x, &x)?.plus_product(&y, &y)?;
        Ok(Self {
            frame,
            offset: offset.bound()?,
            level: Exact::product(&offset.neg(), &norm)?,
            norm,
        })
    }

    /// `(u·u) h` for the height `h` of `p` over this line, along the frame's normal.
    pub(super) fn scaled_height(&self, p: Vec2) -> Result<Exact> {
        let Frame {
            origin, tangent, ..
        } = self.frame;
        let [x, y] = [
            Exact::sum(&[p.x, -origin.x])?,
            Exact::sum(&[p.y, -origin.y])?,
        ];
        self.level
            .clone()
            .plus_product(&Exact::sum(&[tangent.x])?, &y)?
            .plus_product(&Exact::sum(&[-tangent.y])?, &x)
    }
}
