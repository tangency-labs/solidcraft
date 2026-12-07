//! Homogeneous trim restrictions start at the stored B-spline, before knot
//! insertion. Selection uses the intervals; the nominal coefficients are for
//! explicitly approximate callers and fast paths proven to be singletons.
use super::{enclosure, spend, Interval, Result, MAX_CONTROLS, MAX_DEGREE};
use crate::eval::form_guide_curves::restrict_bezier_spans;
use crate::eval::ray_tensor::Control;

/// One oriented Bernstein restriction in native UV.
#[derive(Clone, Debug)]
pub struct TrimPiece {
    pub(super) nominal: Vec<[f64; 4]>,
    pub(super) bounds: Option<Vec<Control>>,
}
impl TrimPiece {
    pub(super) fn stored(nominal: Vec<[f64; 4]>) -> Self {
        Self {
            nominal,
            bounds: None,
        }
    }
    /// Reverse parameter orientation, including its enclosure.
    pub fn reverse(&mut self) {
        self.nominal.reverse();
        if let Some(bounds) = &mut self.bounds {
            bounds.reverse();
        }
    }
    /// Return the nominal UV representation for scalar consumers.
    pub fn nominal_controls(&self) -> &[[f64; 4]] {
        &self.nominal
    }
    pub(super) fn end(&self, first: bool) -> Result<TrimEndpoint> {
        let i = if first {
            0
        } else {
            self.nominal.len().saturating_sub(1)
        };
        let h = *self.nominal.get(i).ok_or("missing native trim endpoint")?;
        let bound = self
            .bounds
            .as_ref()
            .and_then(|b| b.get(i))
            .copied()
            .unwrap_or_else(|| h.map(Interval::point));
        if h.iter().any(|x| !x.is_finite()) || h[3] < f64::MIN_POSITIVE {
            return Err("invalid Form trim endpoint".into());
        }
        let p = [h[0] / h[3], h[1] / h[3]];
        if p.iter().any(|x| !x.is_finite()) {
            return Err("unresolved native Form trim endpoint".into());
        }
        let uv = [bound[0], bound[1]].map(|x| x.div(bound[3]));
        if uv.iter().any(|b| !b.is_finite()) {
            return Err("unresolved native Form trim endpoint".into());
        }
        let nominal = [
            p[0].clamp(uv[0].lo, uv[0].hi),
            p[1].clamp(uv[1].lo, uv[1].hi),
        ];
        Ok(TrimEndpoint {
            nominal,
            uv,
            hom: bound,
        })
    }
}

/// A saved pcurve endpoint. Its nominal UV can be used as a connector only
/// together with its original projective endpoint enclosure.
#[derive(Clone, Copy, Debug)]
pub struct TrimEndpoint {
    pub(super) nominal: [f64; 2],
    pub(super) uv: [Interval; 2],
    hom: Control,
}
impl From<[f64; 2]> for TrimEndpoint {
    fn from([x, y]: [f64; 2]) -> Self {
        Self {
            nominal: [x, y],
            uv: [x, y].map(Interval::point),
            hom: [x, y, 0.0, 1.0].map(Interval::point),
        }
    }
}
impl TrimEndpoint {
    pub(super) fn same(self, other: Self) -> bool {
        if self
            .uv
            .into_iter()
            .zip(other.uv)
            .all(|(a, b)| a.lo == a.hi && a.lo == b.lo && a.lo == b.hi)
        {
            return true;
        }
        // Identical rational endpoints need no connector even if their common
        // Cartesian coordinate cannot be represented in binary64.
        if self.hom.iter().chain(&other.hom).any(|v| v.lo != v.hi) {
            return false;
        }
        self.hom.into_iter().zip(other.hom).take(2).all(|(a, b)| {
            crate::geom::expansion::diff_products_sign(a.lo, other.hom[3].lo, b.lo, self.hom[3].lo)
                == Some(0)
        })
    }
    pub(super) fn connector_control(self) -> Control {
        [self.uv[0], self.uv[1], Interval::ZERO, Interval::point(1.)]
    }
}

/// Restrict a stored rational pcurve to its native edge interval. The i-th
/// Bernstein coefficient on [a,b] is its blossom with p-i copies of a and i
/// copies of b; evaluating the interval blossom from the original knot span
/// covers both internal insertion and partial-span rounding.
pub fn restrict_trim(
    knots: &[f64],
    controls: &[[f64; 4]],
    range: [f64; 2],
    work: &mut usize,
) -> Result<Vec<TrimPiece>> {
    let n = controls.len();
    let p = knots
        .len()
        .checked_sub(n.saturating_add(1))
        .ok_or("invalid native trim degree")?;
    if !(1..=MAX_DEGREE).contains(&p) || n > MAX_CONTROLS || knots.len() > MAX_CONTROLS {
        return Err("invalid native trim size".into());
    }
    spend(work, knots.len() + n)?;
    let pieces = restrict_bezier_spans(knots.to_vec(), controls.to_vec(), range, work)?;
    let mut out: Vec<TrimPiece> = Vec::with_capacity(pieces.len());
    let mut total = 0usize;
    for piece in pieces {
        let [a, b] = piece.parameter;
        let k = knots
            .partition_point(|&x| x <= a)
            .checked_sub(1)
            .ok_or("missing native trim span")?;
        if k < p
            || k >= n
            || knots.get(k + 1).is_none_or(|&end| end < b)
            || piece.controls.len() != p + 1
        {
            return Err("native trim spans lost their parameter range".into());
        }
        total = total.saturating_add(p + 1);
        if total > MAX_CONTROLS {
            return Err("native Form trim exceeds its source coefficient budget".into());
        }
        let source = controls
            .get(k - p..=k)
            .ok_or("missing native trim coefficients")?;
        let (first, left) = knots
            .get(k - p..=k)
            .and_then(|ks| ks.split_first())
            .ok_or("missing native trim start knots")?;
        let right = knots
            .get(k + 1..=k + p)
            .ok_or("missing native trim end knots")?;
        // Multiplicity p suffices on either side of an uncut Bernstein span.
        let span = if left.iter().all(|&x| x == a) && right.iter().all(|&x| x == b) {
            TrimPiece::stored(source.to_vec())
        } else {
            spend(work, 8 * (p + 1).pow(3))?;
            let row: Vec<_> = source.iter().map(|h| h.map(Interval::point)).collect();
            let mut nominal = piece.controls;
            let mut enclosed = Vec::with_capacity(p + 1);
            for (i, h) in nominal.iter_mut().enumerate() {
                let bound = enclosure::de_boor(row.clone(), knots, k, |level| {
                    [if level > p - i { b } else { a }; 2]
                })?;
                if bound.iter().any(|v| !v.is_finite()) || bound[3].lo <= 0. {
                    return Err("unresolved native trim coefficient".into());
                }
                for (x, r) in h.iter_mut().zip(bound) {
                    *x = x.clamp(r.lo, r.hi);
                }
                enclosed.push(bound);
            }
            let exact = nominal
                .iter()
                .zip(&enclosed)
                .all(|(a, b)| a.iter().zip(b).all(|(x, r)| *x == r.lo && *x == r.hi));
            TrimPiece {
                nominal,
                bounds: (!exact).then_some(enclosed),
            }
        };

        // An internal multiplicity of p+1 permits a discontinuity. A stored
        // edge has no native vertex there to authorize a jump.
        if *first == a {
            if let Some(previous) = out.last() {
                if !previous.end(false)?.same(span.end(true)?) {
                    return Err("native Form pcurve is discontinuous at an internal knot".into());
                }
            }
        }
        out.push(span);
    }
    Ok(out)
}
