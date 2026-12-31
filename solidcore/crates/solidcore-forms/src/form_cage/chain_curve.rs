//! Edit by Curve: a chain of cage points carried by one smooth curve through a few handles.
//!
//! The curve is the cubic spline that interpolates its handles. Through the handles of an open
//! chain it is the natural one, with no curvature at its two ends (a straight line through two
//! handles): of all curves through the handles it bends least, so a moved handle moves the
//! curve beside it and sways it only a little further off (a sixth of the handle's way at most
//! on five evenly spaced handles). A spline without end conditions (The NURBS Book, algorithm
//! A9.1) is close to one polynomial through so few handles, and the one polynomial through
//! five evenly spaced handles throws the far spans more than half as far the other way.
//! Through the handles of a closed chain the curve is the periodic cubic spline. Both are the
//! kernel's periodic interpolation in a cubic spline space with a knot at every handle
//! ([`Interpolant::periodic`]); the natural spline is the periodic one of its handles less
//! their chord, reflected about an end (see [`Shape::new`]).
//!
//! Every chain point has a parameter on the curve, its length along the chain as a fraction of
//! the whole, and handle `j` sits at the parameter of the chain point `stations[j]`: the first
//! and the last point of an open chain, the others spread evenly by count. Where a symmetry
//! takes the chain onto itself, the handles sit at points that it takes onto each other (see
//! [`stations`]), so that handles which are images of each other carry a curve that is its own
//! image. For that the parameters are images of each other too: edges of the chain that the
//! symmetry takes onto each other count with one length, their mean ([`parameters`]).
//!
//! The spline is linear in its handles, so the curve at a chain point's parameter is
//! `sum(weight[j] * handle[j])` with weights that depend on the parameters alone and sum to
//! one. The fitted handles are the least-squares solution of that system for the chain as it
//! is; with as many handles as points they are the points themselves.
//!
//! A chain point keeps its offset from the curve: it moves by as much as the curve moves at its
//! parameter when the handles leave their fitted places, `sum(weight[j] * (handle[j] -
//! fitted[j]))`, so the fitted curve moves nothing, however few its handles. On request the
//! points go onto the curve instead, which evens the chain out.

use super::projection::bounded;
use super::{bad, MAX_POINTS};
use solidcore_kernel::geom::ordered_solve::{self, Normal};
use solidcore_kernel::geom::spline_space::{Interpolant, Space};
use solidcore_kernel::{Result, Vec3};

/// The most handles a curve takes.
pub const MAX_HANDLES: usize = 16;
/// The pieces the drawn curve has between two handles.
const SPAN_PIECES: usize = 12;
/// Two neighbouring points of a chain are in one place when they are nearer than this (mm).
const SAME_PLACE: f64 = 1e-9;
/// Or nearer than this fraction of the chain's length. A handle at one end of a span that is
/// the fraction `e` of the length has weights of about `3 / (16 e)` farther along the curve
/// (187500 for a millionth), and [`Carrier::fit`] squares them: a millionth leaves the fit
/// its digits.
const SAME_PLACE_SHARE: f64 = 1e-6;

/// The weight of each handle at one parameter; the entries past the handle count are zero.
type Weights = [f64; MAX_HANDLES];

/// A chain on its curve.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainCurve {
    /// The handles, which the curve passes through in this order.
    pub handles: Vec<Vec3>,
    /// For each handle, the index in the chain of the point whose parameter it sits at.
    pub stations: Vec<usize>,
    /// Where each point of the chain goes, in the chain's order: by as much as the curve has
    /// moved at its parameter since it was fitted, or onto the curve when that was asked.
    pub points: Vec<Vec3>,
    /// The curve as a polyline to draw, from the first handle on; a closed curve ends where it
    /// begins.
    pub curve: Vec<Vec3>,
    /// How far each point of the chain is from where it was given (mm), in the chain's order.
    pub moves: Vec<f64>,
}

/// The weights of the handles at the chain points and along the drawn curve.
struct Carrier {
    stations: Vec<usize>,
    points: Vec<Weights>,
    drawn: Vec<Weights>,
}

/// The chain point whose parameter handle `handle` of `count` sits at: evenly by count over the
/// `points` of the chain, to the nearest point. On an open chain the last handle is at the last
/// point, and the handles of the second half mirror those of the first, a place midway between
/// two points going to the one nearer its own end: the handles of a chain lie alike from both
/// ends. Around a closed chain such a place goes to the later point.
fn station(handle: usize, count: usize, points: usize, closed: bool) -> usize {
    let place = |handle: usize, steps: usize, spans: usize| {
        handle as f64 * steps as f64 / spans.max(1) as f64
    };
    if closed {
        return place(handle, points, count).round() as usize;
    }
    let (steps, spans) = (points.saturating_sub(1), count.saturating_sub(1));
    let mirrored = spans.saturating_sub(handle);
    let toward_end = |handle: usize| (place(handle, steps, spans) - 0.5).ceil() as usize;
    if handle <= mirrored {
        toward_end(handle)
    } else {
        steps.saturating_sub(toward_end(mirrored))
    }
}

/// How a symmetry takes the points of a chain onto each other, by their places in the chain.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Image {
    /// Each point onto itself.
    Same,
    /// Around a ring: point `i` onto point `i + steps`.
    Turned(usize),
    /// Over: point `i` onto point `sum - i`, around a ring or from end to end.
    Mirrored(usize),
}

impl Image {
    /// What `image[i]`, the place of the image of point `i`, is for a chain of `points`: none
    /// (`None`), or one of the ways that take neighbours onto neighbours.
    fn of(image: Option<&[usize]>, points: usize, closed: bool) -> Result<Self> {
        let Some(image) = image else {
            return Ok(Self::Same);
        };
        if image.len() != points || image.iter().any(|&to| to >= points) {
            return Err(bad("the image of the chain is not of its points"));
        }
        let first = image.first().copied().unwrap_or(0);
        let ends = points.saturating_sub(1);
        let kinds = [
            Self::Same,
            Self::Turned(first),
            Self::Mirrored(if closed { first } else { ends }),
        ];
        kinds
            .into_iter()
            .filter(|kind| closed || !matches!(kind, Self::Turned(_)))
            .find(|kind| {
                image
                    .iter()
                    .enumerate()
                    .all(|(point, &to)| kind.at(point, points) == to)
            })
            .ok_or_else(|| bad("the chain is not its own image under its symmetry"))
    }

    /// Where point `point` of `points` goes.
    fn at(self, point: usize, points: usize) -> usize {
        match self {
            Self::Same => point,
            Self::Turned(steps) => (point + steps).checked_rem(points).unwrap_or(0),
            Self::Mirrored(sum) => (sum + points - point).checked_rem(points).unwrap_or(0),
        }
    }

    /// Where the edge from point `edge` to the next goes: onto the edge between the images of
    /// its two points. Mirrored, those are the point `sum - edge` and the one before it.
    fn edge(self, edge: usize, points: usize) -> usize {
        match self {
            Self::Mirrored(sum) => (sum + points)
                .saturating_sub(edge + 1)
                .checked_rem(points)
                .unwrap_or(0),
            other => other.at(edge, points),
        }
    }

    /// The `lengths` of the edges of a chain of `points` with those alike that are images of
    /// each other: each has the mean of all the edges it goes onto in turn. The points of such
    /// edges can be images of each other only nearly; with lengths that are equal exactly, the
    /// places along the chain are images of each other to rounding.
    fn alike(self, lengths: &[f64], points: usize) -> Vec<f64> {
        let mut alike = lengths.to_vec();
        if self == Self::Same {
            return alike;
        }
        let mut done = vec![false; lengths.len()];
        for first in 0..lengths.len() {
            if done.get(first).copied().unwrap_or(true) {
                continue;
            }
            // The edges this one goes onto in turn, from the lowest of them, until it is back:
            // no more than there are edges.
            let mut images = vec![first];
            let mut edge = self.edge(first, points);
            while edge != first && images.len() < lengths.len() {
                images.push(edge);
                edge = self.edge(edge, points);
            }
            let sum: f64 = images.iter().filter_map(|&edge| lengths.get(edge)).sum();
            let mean = sum / images.len() as f64;
            for edge in images {
                if let Some(length) = alike.get_mut(edge) {
                    *length = mean;
                }
                if let Some(done) = done.get_mut(edge) {
                    *done = true;
                }
            }
        }
        alike
    }
}

/// The refusal of an odd number of handles on a chain mirrored onto itself between its points.
const EVEN_HANDLES: &str = "a chain that is its own image under its symmetry, with no point that stays in place, takes an even number of handles";

/// The refusal of a handle count that does not go into the sectors of a ring turned onto itself.
const SECTOR_HANDLES: &str = "a ring that its symmetry turns onto itself takes as many handles as the symmetry has sectors, or a multiple of them; with more than 16 sectors select the edges of one sector";

/// Handles alike on both sides of a ring of `points` that its symmetry mirrors, point `i` onto
/// point `sum - i`: `count` of them as evenly around as the points allow, each the image of
/// one of them.
///
/// Places are counted in half steps from the mirror, the place `sum / 2`, so that a place
/// midway between two points is a whole number. The handles want to be `2 points / count` half
/// steps apart, with one on the mirror where a point is there (and across the ring too, for an
/// even count), else astride it. A handle on the near side of the mirror goes to the nearest
/// point, a place midway between two to the farther one, and its image to that point's image.
fn mirrored_ring(count: usize, points: usize, sum: usize) -> Result<Vec<usize>> {
    // Around an odd ring the mirror passes through one point: count from there.
    let sum = if points % 2 == 1 && sum % 2 == 1 {
        sum + points
    } else {
        sum
    };
    // Points are at the half steps of one parity from the mirror: even where a point is on it.
    let parity = sum % 2;
    let on_mirror = parity == 0 && (count % 2 == 1 || points % 2 == 0);
    if !on_mirror && count % 2 == 1 {
        return Err(bad(EVEN_HANDLES));
    }
    let around = 2 * points;
    let mut stations: Vec<usize> = (0..count)
        .map(|handle| {
            // How far around the handle wants to be, in half steps, times `count`.
            let wanted = if on_mirror {
                2 * handle * points
            } else {
                (2 * handle + 1) * points
            };
            let near = wanted.min(around * count - wanted);
            let whole = (near + count - parity * count)
                .checked_div(2 * count)
                .unwrap_or(0);
            let steps = parity + 2 * whole;
            let place = if wanted == near {
                sum + steps
            } else {
                sum + around - steps
            };
            place.checked_rem(around).unwrap_or(0) / 2
        })
        .collect();
    stations.sort_unstable();
    stations.dedup();
    if stations.len() != count {
        return Err(bad("two handles of a mirrored ring fall onto one point"));
    }
    Ok(stations)
}

/// The chain points that `count` handles sit at, in the chain's order: spread evenly by count
/// over the `points` of the chain ([`station`]).
///
/// `image[i]` is the place in the chain of the point that the chain's symmetry takes point `i`
/// onto (`None`: no symmetry, or none of its points onto another). Then the handles sit at
/// points that are images of each other: at the usual places where those are, else around a
/// mirrored ring from its mirror ([`mirrored_ring`]).
///
/// Refused in words for a handle count out of range (2 to 16 on an open chain, 3 to 16 on a
/// closed one) or above the number of points, for an image that is not the chain turned or
/// mirrored onto itself, and for a count that has no such places: an odd one on a mirrored
/// chain with no point on the mirror, and one that is no multiple of the turns that lead around
/// a turned ring.
pub fn stations(
    points: usize,
    closed: bool,
    count: usize,
    image: Option<&[usize]>,
) -> Result<Vec<usize>> {
    if closed && !(3..=MAX_HANDLES).contains(&count) {
        return Err(bad("a curve through a closed chain takes 3 to 16 handles"));
    }
    if !(2..=MAX_HANDLES).contains(&count) {
        return Err(bad("a curve through an open chain takes 2 to 16 handles"));
    }
    if points < count {
        return Err(bad("the chain has fewer points than the curve has handles"));
    }
    let usual: Vec<usize> = (0..count)
        .map(|handle| station(handle, count, points, closed))
        .collect();
    let kind = Image::of(image, points, closed)?;
    if usual
        .iter()
        .all(|&station| usual.contains(&kind.at(station, points)))
    {
        return Ok(usual);
    }
    match kind {
        Image::Mirrored(sum) if closed => mirrored_ring(count, points, sum),
        Image::Turned(_) => Err(bad(SECTOR_HANDLES)),
        _ => Err(bad(EVEN_HANDLES)),
    }
}

/// The parameter of each chain point: its length along the chain from the first point as a
/// fraction of the whole, and for a closed chain the whole (1) once more for the way back to
/// the first point.
///
/// Where the chain's symmetry takes it onto itself (`image`), edges that are images of each
/// other count with one length, their mean ([`Image::alike`]): the parameters of points that
/// are images of each other are then images too, to rounding, and so are the weights of
/// handles that are, also where the points are images of each other only nearly.
fn parameters(chain: &[Vec3], closed: bool, image: Image) -> Result<Vec<f64>> {
    let back = chain.first().filter(|_| closed);
    let lengths: Vec<f64> = chain
        .iter()
        .zip(chain.iter().skip(1).chain(back))
        .map(|(&from, &to)| (to - from).length())
        .collect();
    let total: f64 = lengths.iter().sum();
    if lengths
        .iter()
        .any(|&length| !(length > SAME_PLACE && length > SAME_PLACE_SHARE * total))
    {
        return Err(bad("two neighbouring points of the chain are in one place"));
    }
    let lengths = image.alike(&lengths, chain.len());
    let total: f64 = lengths.iter().sum();
    let mut along = 0.0;
    let mut out = vec![0.0];
    for length in lengths {
        along += length;
        out.push(along / total);
    }
    // The end of the chain is the whole of it, whatever the sum rounded to.
    if let Some(last) = out.last_mut() {
        *last = 1.0;
    }
    Ok(out)
}

/// The curve of handles that have no place yet: a cubic spline space, and for each control of
/// that space the share each handle has in it. For a closed chain `controls[i][j]` is control
/// `i` of the periodic spline that is 1 at handle `j` and 0 at the others. For an open chain
/// the splines are those of the handles less their chord (see [`Shape::new`]), and `chord` is
/// the last handle.
struct Shape {
    space: Space,
    controls: Vec<Weights>,
    chord: Option<usize>,
}

impl Shape {
    /// The spline through handles at the increasing parameters `nodes`, from 0: the periodic
    /// cubic spline that goes on from the last node to the first again at 1, or the natural
    /// one up to the last node, at 1.
    ///
    /// The natural spline has no condition on its curvature here (the kernel's general
    /// interpolation does not scale such a row, and refused a short first or last span). Less
    /// the chord from first to last handle, the data are 0 at both ends; reflected about the
    /// last node with their sign turned they have the period 2, and their periodic spline is
    /// odd about both ends, so without curvature there: the natural spline less the chord.
    ///
    /// The kernel factors the interpolation once and solves it for each handle's unit data.
    fn new(nodes: &[f64], closed: bool) -> Result<Self> {
        let last = nodes.len().saturating_sub(1);
        let mut breaks = nodes.to_vec();
        if closed {
            breaks.push(1.0);
        } else {
            breaks.extend(nodes.iter().rev().skip(1).map(|t| 2.0 - t));
        }
        // A value at every break but the last, where the period begins again.
        let values: Vec<f64> = breaks
            .iter()
            .take(breaks.len().saturating_sub(1))
            .copied()
            .collect();
        let space = Space::with_breaks(3, &breaks)?;
        let interpolant = Interpolant::periodic(space, values)?;
        let conditions = interpolant.conds().len();
        let mut controls = vec![[0.0; MAX_HANDLES]; interpolant.space().count()];
        for (handle, &node) in nodes.iter().enumerate() {
            // The ends of an open chain have no data but the chord.
            if !closed && (handle == 0 || handle == last) {
                continue;
            }
            let mut unit = vec![0.0; conditions];
            if let Some(value) = unit.get_mut(handle) {
                *value = 1.0;
            }
            // The reflection of handle `k` of `n` is value `2 n - 2 - k` of the `2 n - 2`.
            if let Some(value) = unit.get_mut(conditions - handle).filter(|_| !closed) {
                *value = -1.0;
            }
            for (control, share) in controls.iter_mut().zip(interpolant.fit(&unit)?) {
                if let Some(slot) = control.get_mut(handle) {
                    *slot = share;
                }
                if closed {
                    continue;
                }
                // The handle's share of the chord is taken from it.
                if let Some(slot) = control.first_mut() {
                    *slot -= (1.0 - node) * share;
                }
                if let Some(slot) = control.get_mut(last) {
                    *slot -= node * share;
                }
            }
        }
        Ok(Self {
            space: interpolant.space().clone(),
            controls,
            chord: (!closed).then_some(last),
        })
    }

    /// The weights of the handles at `t`: the interpolant of the unit data there.
    fn weights(&self, t: f64) -> Result<Weights> {
        let mut out = [0.0; MAX_HANDLES];
        let (first, values) = self.space.basis(t, 0)?;
        for (value, control) in values.iter().zip(self.controls.iter().skip(first)) {
            for (weight, share) in out.iter_mut().zip(control) {
                *weight += value * share;
            }
        }
        if let Some(last) = self.chord {
            if let Some(weight) = out.first_mut() {
                *weight += 1.0 - t;
            }
            if let Some(weight) = out.get_mut(last) {
                *weight += t;
            }
        }
        Ok(out)
    }
}

impl Carrier {
    /// The curve of `count` handles over `chain`, before any handle has a place. `image`: see
    /// [`stations`].
    fn new(chain: &[Vec3], closed: bool, count: usize, image: Option<&[usize]>) -> Result<Self> {
        if chain.len() > MAX_POINTS {
            return Err(bad("the chain exceeds the editable cage budget"));
        }
        let stations = stations(chain.len(), closed, count, image)?;
        if !chain.iter().copied().all(bounded) {
            return Err(bad("the chain's points lie outside the editable range"));
        }
        let mut parameters = parameters(chain, closed, Image::of(image, chain.len(), closed)?)?;
        parameters.truncate(chain.len());
        // A closed curve begins at its first handle: the parameters from there, once around.
        let begin = stations
            .first()
            .and_then(|&station| parameters.get(station).copied())
            .filter(|_| closed)
            .unwrap_or(0.0);
        for t in &mut parameters {
            *t = if *t < begin {
                *t - begin + 1.0
            } else {
                *t - begin
            };
        }
        let mut nodes = stations
            .iter()
            .map(|&station| parameters.get(station).copied())
            .collect::<Option<Vec<f64>>>()
            .ok_or_else(|| bad("a handle has no point of the chain"))?;
        let shape = Shape::new(&nodes, closed)?;
        if closed {
            // Once around: the first handle again, at the whole length.
            nodes.push(1.0);
        }
        let points = parameters
            .iter()
            .map(|&t| shape.weights(t))
            .collect::<Result<Vec<_>>>()?;
        let mut drawn = Vec::new();
        for (&from, &to) in nodes.iter().zip(nodes.iter().skip(1)) {
            for piece in 0..SPAN_PIECES {
                let t = from + (to - from) * (piece as f64 / SPAN_PIECES as f64);
                drawn.push(shape.weights(t)?);
            }
        }
        // Where the curve ends: back at its first handle, or at the last one of an open chain.
        let end = if closed { 0.0 } else { 1.0 };
        drawn.push(shape.weights(end)?);
        Ok(Self {
            stations,
            points,
            drawn,
        })
    }

    /// The handles that bring the curve nearest the chain's points, by least squares: the
    /// normal equations of the points' weights. A row of weights at a handle's own station is
    /// that handle alone, so the matrix is the identity plus a positive part. The other part
    /// holds the weights squared, and they grow as a span between two handles shrinks: the
    /// solution keeps its digits down to the shortest span [`parameters`] lets through, and
    /// equations that have none all the same are refused in words.
    fn fit(&self, chain: &[Vec3]) -> Result<Vec<Vec3>> {
        let uneven = |_| bad("the handles lie too unevenly along the chain for a curve");
        let count = self.stations.len();
        // About the first point, so the size of the coordinates does not cost digits.
        let origin = chain.first().copied().unwrap_or(Vec3::ZERO);
        let mut solved = Vec::new();
        for axis in 0..3 {
            let mut matrix = Normal::new(count, count).map_err(ordered_solve::error)?;
            let mut right = vec![0.0; count];
            for (weights, &point) in self.points.iter().zip(chain) {
                let value = (point - origin)
                    .to_array()
                    .get(axis)
                    .copied()
                    .unwrap_or(0.0);
                for (row, (&a, sum)) in weights.iter().zip(right.iter_mut()).enumerate() {
                    *sum += a * value;
                    for (column, &b) in weights.iter().take(count).enumerate() {
                        matrix.add(row, column, a * b);
                    }
                }
            }
            solved.push(matrix.solve(right).map_err(uneven)?);
        }
        let [x, y, z] = solved.as_slice() else {
            return Err(bad("the curve has no handles"));
        };
        Ok(x.iter()
            .zip(y)
            .zip(z)
            .map(|((&x, &y), &z)| origin + Vec3::new(x, y, z))
            .collect())
    }

    /// The chain and the drawn curve for these handles. `rest` are the handles of the curve the
    /// chain is taken to lie along as it is. The points go onto the curve (`on_curve`), or each
    /// by as much as the curve has moved at its parameter from the one through `rest`.
    fn carry(
        self,
        chain: &[Vec3],
        rest: &[Vec3],
        handles: &[Vec3],
        on_curve: bool,
    ) -> Result<ChainCurve> {
        if rest.len() != handles.len() || handles.len() != self.stations.len() {
            return Err(bad(
                "the curve has another number of handles than it was fitted with",
            ));
        }
        if !handles.iter().chain(rest).copied().all(bounded) {
            return Err(bad("the handles lie outside the editable range"));
        }
        // The weights sum to one: about the first handle, a curve far from the origin keeps its
        // digits and a handle that is not moved adds nothing.
        let origin = handles.first().copied().unwrap_or(Vec3::ZERO);
        let place = |weights: &Weights| {
            let offset = weights
                .iter()
                .zip(handles)
                .fold(Vec3::ZERO, |sum, (&weight, &handle)| {
                    sum + (handle - origin) * weight
                });
            origin + offset
        };
        // How far the curve has gone from the one at rest where these weights are.
        let gone = |weights: &Weights| {
            weights
                .iter()
                .zip(handles.iter().zip(rest))
                .fold(Vec3::ZERO, |sum, (&weight, (&handle, &rest))| {
                    sum + (handle - rest) * weight
                })
        };
        let points: Vec<Vec3> = if on_curve {
            self.points.iter().map(place).collect()
        } else {
            self.points
                .iter()
                .zip(chain)
                .map(|(weights, &given)| given + gone(weights))
                .collect()
        };
        let curve: Vec<Vec3> = self.drawn.iter().map(place).collect();
        if !points.iter().chain(&curve).copied().all(bounded) {
            return Err(bad("the curve leaves the editable range"));
        }
        let moves = points
            .iter()
            .zip(chain)
            .map(|(&point, &given)| (point - given).length())
            .collect();
        Ok(ChainCurve {
            handles: handles.to_vec(),
            stations: self.stations,
            points,
            curve,
            moves,
        })
    }
}

/// The curve of `handles` handles nearest the points of `chain` (least squares), and the chain
/// with it, which stays as it is. `closed`: the chain goes on from its last point to its first,
/// which is not repeated. `image`: where the chain's symmetry takes each of its points, as for
/// [`stations`], which places the handles.
///
/// Refused in words as [`stations`], for two neighbouring points in one place, and for points
/// that are not finite or lie outside the editable range.
pub fn fitted(
    chain: &[Vec3],
    closed: bool,
    handles: usize,
    image: Option<&[usize]>,
) -> Result<ChainCurve> {
    let carrier = Carrier::new(chain, closed, handles, image)?;
    let handles = carrier.fit(chain)?;
    carrier.carry(chain, &handles, &handles, false)
}

/// The curve through `handles`, and where the points of `chain` go with it: each by as much as
/// the curve has moved at its parameter from the curve through `rest`, or with `on_curve` onto
/// the curve at the parameter it has on the chain as given.
///
/// `rest` are the handles of the curve the chain lies along as it is: those of [`fitted`], or
/// those made images of each other by the chain's symmetry, which keep a curve of such handles
/// its own image. Refused as [`fitted`], for handles that are not as many as `rest`, and for
/// handles that are not finite or lie outside the editable range.
pub fn through(
    chain: &[Vec3],
    closed: bool,
    image: Option<&[usize]>,
    rest: &[Vec3],
    handles: &[Vec3],
    on_curve: bool,
) -> Result<ChainCurve> {
    Carrier::new(chain, closed, handles.len(), image)?.carry(chain, rest, handles, on_curve)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_kernel::math::det;
    use solidcore_kernel::SolidError;

    /// The point of the circle of radius 20 about Z, `turns` of a full turn from +X.
    fn on_circle(turns: f64) -> Vec3 {
        let angle = std::f64::consts::TAU * turns;
        Vec3::new(20.0 * det::cos(angle), 20.0 * det::sin(angle), 0.0)
    }

    fn near(a: Vec3, b: Vec3, tolerance: f64) -> bool {
        (a - b).length() <= tolerance
    }

    fn reason<T: std::fmt::Debug>(result: Result<T>) -> &'static str {
        match result {
            Err(SolidError::InvalidInput { reason, .. }) => reason,
            other => panic!("not refused as invalid input: {other:?}"),
        }
    }

    /// The fitted curve of a chain without symmetry, the chain beside it as it is or on it.
    fn fit(chain: &[Vec3], closed: bool, handles: usize, on_curve: bool) -> Result<ChainCurve> {
        let fit = fitted(chain, closed, handles, None)?;
        if on_curve {
            through(chain, closed, None, &fit.handles, &fit.handles, true)
        } else {
            Ok(fit)
        }
    }

    /// The chain without symmetry with its curve moved from the fitted one to `handles`.
    fn moved_to(
        chain: &[Vec3],
        closed: bool,
        handles: &[Vec3],
        on_curve: bool,
    ) -> Result<ChainCurve> {
        let rest = fitted(chain, closed, handles.len(), None)?.handles;
        through(chain, closed, None, &rest, handles, on_curve)
    }

    /// Handles spread evenly by count: the ends of an open chain, and around a closed one
    /// from its first point.
    #[test]
    fn handles_sit_at_points_spread_evenly_by_count() {
        let stations = |count: usize, points: usize, closed: bool| -> Vec<usize> {
            stations(points, closed, count, None).unwrap()
        };
        // 4 handles over 5 points: 0, 4/3, 8/3 and 4, to the nearest point.
        assert_eq!(stations(4, 5, false), [0, 1, 3, 4]);
        // 4 over 6: 0, 5/3, 10/3, 5.
        assert_eq!(stations(4, 6, false), [0, 2, 3, 5]);
        assert_eq!(stations(2, 2, false), [0, 1]);
        assert_eq!(stations(5, 5, false), [0, 1, 2, 3, 4]);
        // 5 over 7: 0, 1.5, 3, 4.5 and 6. The two between points go each toward its own end,
        // to 1 and to 5, so the handles lie alike from both ends.
        assert_eq!(stations(5, 7, false), [0, 1, 3, 5, 6]);
        // 3 over 6: the middle one at 2.5 has no mirror image and goes to 2.
        assert_eq!(stations(3, 6, false), [0, 2, 5]);
        // 16 over 400: as many as a curve takes, each to its nearest point (399/15 = 26.6).
        assert_eq!(stations(16, 400, false)[..4], [0, 27, 53, 80]);
        assert_eq!(stations(16, 400, false)[12..], [319, 346, 372, 399]);
        // Around 16 points, every other one; 3 around 8: 0, 8/3, 16/3.
        assert_eq!(stations(8, 16, true), [0, 2, 4, 6, 8, 10, 12, 14]);
        assert_eq!(stations(3, 8, true), [0, 3, 5]);
        assert_eq!(stations(4, 4, true), [0, 1, 2, 3]);
    }

    /// A chain on a straight line stays where it is, however its points are spaced: the curve
    /// through handles on a line is the line, and each point keeps its length along it.
    #[test]
    fn a_straight_chain_stays_straight_and_keeps_its_spacing() {
        // Along the unit direction (1, 2, 2) / 3 from (5, -4, 7), at 0, 3, 9, 18, 30 and 45 mm.
        let at = |length: f64| {
            Vec3::new(
                5.0 + length / 3.0,
                -4.0 + length * 2.0 / 3.0,
                7.0 + length * 2.0 / 3.0,
            )
        };
        let lengths = [0.0, 3.0, 9.0, 18.0, 30.0, 45.0];
        let chain: Vec<Vec3> = lengths.into_iter().map(at).collect();
        for (count, stations) in [
            (2, vec![0, 5]),
            (3, vec![0, 2, 5]),
            (4, vec![0, 2, 3, 5]),
            (5, vec![0, 1, 2, 4, 5]),
            (6, vec![0, 1, 2, 3, 4, 5]),
        ] {
            // On the curve or beside it by its offset, which is none here: the same.
            let fit = fit(&chain, false, count, count % 2 == 0).unwrap();
            assert_eq!(fit.stations, stations);
            for (handle, &station) in fit.handles.iter().zip(&stations) {
                assert!(near(*handle, chain[station], 1e-9), "{count}: {handle:?}");
            }
            for (point, given) in fit.points.iter().zip(&chain) {
                assert!(near(*point, *given, 1e-9), "{count}: {point:?} {given:?}");
            }
            // The drawn curve: 12 pieces a span, from the first point to the last, on the line.
            assert_eq!(fit.curve.len(), 12 * (count - 1) + 1);
            assert!(
                near(fit.curve[0], chain[0], 1e-9)
                    && near(fit.curve[fit.curve.len() - 1], chain[5], 1e-9)
            );
            for drawn in &fit.curve {
                let length = (*drawn - chain[0]).length();
                assert!(
                    near(*drawn, at(length), 1e-9) && length < 45.0 + 1e-9,
                    "{count}: {drawn:?}"
                );
            }
        }
    }

    /// Five points 1 mm apart and four handles, at the points 0, 1, 3 and 4: steps of 1, 2 and
    /// 1 mm between the handles. For the natural spline that is 1 at the second handle and 0 at
    /// the others, the second derivatives M1 and M2 at the two handles between the ends obey
    /// `M1 + M2/3 = -1/2 - 1` and `M1/3 + M2 = 1/2`, so M2 = 9/8 and M1 = -15/8, and at the
    /// middle point, half way along the step of 2, the spline is
    /// `1/2 - 2²/16 (M1 + M2) = 11/16`. By symmetry the third handle weighs 11/16 there too,
    /// and the weights sum to 1, which leaves -3/16 for each end (from `M1 + M2/3 = 1`,
    /// `M1/3 + M2 = 0` for the first handle: M1 = 9/8, M2 = -3/8, and `-4/16 (M1 + M2)`). At a
    /// handle's own point its weight is 1 and the others' 0. The chain is straight and lies on
    /// its fitted curve, so its points move alike whether they keep their offset from the curve
    /// or go onto it.
    #[test]
    fn a_moved_handle_moves_each_point_by_its_weight() {
        let chain: Vec<Vec3> = (0..5).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
        let given = [0.0, 1.0, 3.0, 4.0].map(|x| Vec3::new(x, 0.0, 0.0));
        for on_curve in [false, true] {
            let fit = fit(&chain, false, 4, on_curve).unwrap();
            assert_eq!(fit.stations, [0, 1, 3, 4]);
            for (handle, expected) in fit.handles.iter().zip(given) {
                assert!(near(*handle, expected, 1e-12), "{handle:?}");
            }
            // The second handle up by 16 mm: its own point by 16, the middle point by 11.
            let mut handles = given;
            handles[1].y = 16.0;
            let moved = moved_to(&chain, false, &handles, on_curve).unwrap();
            let expected = [[0.0, 0.0], [1.0, 16.0], [2.0, 11.0], [3.0, 0.0], [4.0, 0.0]];
            for (point, [x, y]) in moved.points.iter().zip(expected) {
                assert!(near(*point, Vec3::new(x, y, 0.0), 1e-12), "{point:?}");
            }
            assert_eq!(moved.handles, handles);
            for (moved, expected) in moved.moves.iter().zip([0.0, 16.0, 11.0, 0.0, 0.0]) {
                assert!((moved - expected).abs() < 1e-12, "{moved}");
            }
            // The first handle by 16 mm along Z: its own point by 16, the middle point back by
            // 3, and the points of the other handles not at all.
            let mut handles = given;
            handles[0].z = 16.0;
            let moved = moved_to(&chain, false, &handles, on_curve).unwrap();
            let expected = [[0.0, 16.0], [1.0, 0.0], [2.0, -3.0], [3.0, 0.0], [4.0, 0.0]];
            for (point, [x, z]) in moved.points.iter().zip(expected) {
                assert!(near(*point, Vec3::new(x, 0.0, z), 1e-12), "{point:?}");
            }
            // The drawn curve passes through each handle: every twelfth of its points.
            for (drawn, handle) in moved.curve.iter().step_by(12).zip(handles) {
                assert!(near(*drawn, handle, 1e-12), "{drawn:?}");
            }
        }
    }

    /// Nine points 1 mm apart and five handles, at every other point: evenly spaced. For the
    /// natural spline that is 1 at the middle handle and 0 at the others, the second
    /// derivatives at the three handles between the ends obey (steps of 1, times 6)
    /// `4 M1 + M2 = 6`, `M1 + 4 M2 + M3 = -12` and `M2 + 4 M3 = 6`: M1 = M3 = 18/7 and
    /// M2 = -30/7. Half way between two handles the spline is their mean less a sixteenth of
    /// the two second derivatives there: `1/2 + (12/7)/16 = 17/28` beside the middle handle
    /// and `-(18/7)/16 = -9/56` in the two outer steps. So the middle handle lifted by 56 mm
    /// lifts the points beside it by 34 mm and lowers the two outer ones by 9 mm, a sixth of
    /// its way. (The one polynomial through five evenly spaced handles lowers them by more
    /// than half of it: `(1/8)(-1/8)(-5/8)(-7/8) / ((1/2)(1/4)(-1/4)(-1/2)) = -35/64`.)
    #[test]
    fn a_moved_handle_sways_the_far_spans_by_a_sixth_of_its_way_at_most() {
        let chain: Vec<Vec3> = (0..9).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
        let rest = fit(&chain, false, 5, false).unwrap();
        assert_eq!(rest.stations, [0, 2, 4, 6, 8]);
        let mut handles = rest.handles.clone();
        handles[2].z = 56.0;
        let moved = moved_to(&chain, false, &handles, false).unwrap();
        let lift = [0.0, -9.0, 0.0, 34.0, 56.0, 34.0, 0.0, -9.0, 0.0];
        for ((point, given), lift) in moved.points.iter().zip(&chain).zip(lift) {
            assert!(
                near(*point, *given + Vec3::new(0.0, 0.0, lift), 1e-9),
                "{point:?}"
            );
        }
        // In an outer step the spline is `(b³ - b) M1 / 6`, lowest at b = 1/√3 with
        // `-2/(3√3) (18/7)/6 = -0.16496`: 9.24 mm down, less than a sixth of the 56 mm. The
        // drawn curve goes no lower, and no higher than the handle.
        for drawn in &moved.curve {
            assert!(drawn.z > -9.24 && drawn.z < 56.0 + 1e-9, "{drawn:?}");
        }
        let lowest = moved.curve.iter().map(|drawn| drawn.z).fold(0.0, f64::min);
        assert!(lowest < -9.23, "{lowest}");
    }

    /// Sixteen points on a circle of radius 20 mm and eight handles, at every other point.
    /// The periodic cubic spline through eight points of a circle of radius r passes between
    /// them at r * c, c = b / a with a = (2 + cos 45°) / 3 and b = (23 cos 22.5° + cos 67.5°) /
    /// 24 (the values of the uniform cubic B-spline at a knot and at mid span): c = 0.99884833.
    /// The least squares over the eight points at the handles (r) and the eight between
    /// (r * c) give r = 20 (1 + c) / (1 + c²) = 20.011517, so the handles and their points
    /// stand 0.011517 mm outside the circle and the points between 0.011530 mm inside
    /// (19.988470): put onto the curve, the chain stays within 0.0006 of the radius, 0.012 mm.
    /// Left beside it, each point by its offset, the chain does not move at all.
    #[test]
    fn a_chain_on_a_circle_stays_within_six_ten_thousandths_of_its_radius() {
        let chain: Vec<Vec3> = (0..16).map(|k| on_circle(f64::from(k) / 16.0)).collect();
        let beside = fit(&chain, true, 8, false).unwrap();
        assert_eq!(beside.points, chain);
        assert_eq!(beside.moves, [0.0; 16]);
        let fit = fit(&chain, true, 8, true).unwrap();
        assert_eq!((&beside.handles, &beside.curve), (&fit.handles, &fit.curve));
        assert_eq!(fit.stations, [0, 2, 4, 6, 8, 10, 12, 14]);
        for (id, (point, given)) in fit.points.iter().zip(&chain).enumerate() {
            let radius = if id % 2 == 0 { 20.011_517 } else { 19.988_470 };
            assert!(
                near(*point, *given * (radius / 20.0), 1e-6),
                "{id}: {point:?}"
            );
            assert!((point.length() - 20.0).abs() < 0.012, "{id}");
        }
        for (handle, given) in fit.handles.iter().zip(chain.iter().step_by(2)) {
            assert!(
                near(*handle, *given * (20.011_517 / 20.0), 1e-6),
                "{handle:?}"
            );
        }
        // The drawn curve goes once around, 12 pieces a handle, and ends where it begins;
        // between a handle and the middle of its span it stays between their two radii.
        assert_eq!(fit.curve.len(), 12 * 8 + 1);
        assert!(
            near(fit.curve[0], fit.handles[0], 1e-9) && near(fit.curve[96], fit.handles[0], 1e-9)
        );
        for drawn in &fit.curve {
            assert!(
                drawn.z == 0.0 && (drawn.length() - 20.0).abs() < 0.012,
                "{drawn:?}"
            );
        }
    }

    /// A square of side 2 mm with the middles of its sides, eight points 1 mm apart, and four
    /// handles at the corners: a uniform periodic cubic spline. Its weight for one handle is
    /// 19/32 at the two points beside that handle and -3/32 at the two points across (from the
    /// spline's values at a knot, 2/3 and 1/6 twice, and at mid span, 23/48 twice and 1/48
    /// twice, by its three frequencies), 1 at its own point and 0 at the other corners.
    #[test]
    fn a_handle_of_a_closed_curve_moves_the_points_beside_it_and_across() {
        let chain = [
            [-1, -1],
            [0, -1],
            [1, -1],
            [1, 0],
            [1, 1],
            [0, 1],
            [-1, 1],
            [-1, 0],
        ]
        .map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0));
        let corners = [chain[0], chain[2], chain[4], chain[6]];
        let rest = moved_to(&chain, true, &corners, true).unwrap();
        assert_eq!(rest.stations, [0, 2, 4, 6]);
        let mut handles = corners;
        handles[0].z = 32.0;
        let moved = moved_to(&chain, true, &handles, true).unwrap();
        let lift = [32.0, 19.0, 0.0, -3.0, 0.0, -3.0, 0.0, 19.0];
        for ((moved, rest), lift) in moved.points.iter().zip(&rest.points).zip(lift) {
            assert!(
                near(*moved, *rest + Vec3::new(0.0, 0.0, lift), 1e-9),
                "{moved:?} {rest:?}"
            );
        }
        // On the curve through the corners, the corners are where they are; the middles of the
        // sides by the same weights: (19/32 + 19/32) of the side's coordinate and -3/32 twice
        // of the other side's, 1.375 mm from the centre where the square has 1.
        for (id, (point, given)) in rest.points.iter().zip(chain).enumerate() {
            let expected = if id % 2 == 0 { given } else { given * 1.375 };
            assert!(near(*point, expected, 1e-9), "{id}: {point:?}");
        }
        assert!(near(moved.curve[0], handles[0], 1e-9) && near(moved.curve[48], handles[0], 1e-9));

        // The fitted curve has its handles at f of the corners, where f makes the least of the
        // squares `4 * 2 (f - 1)² + 4 (1.375 f - 1)²` of the four corners (√2 from the centre)
        // and the four middles: `16 (f - 1) + 11 (1.375 f - 1) = 0`, f = 27 / 31.125 = 72/83.
        // The points keep their offsets from it: nothing moves.
        let fit = fit(&chain, true, 4, false).unwrap();
        for (handle, corner) in fit.handles.iter().zip(corners) {
            assert!(near(*handle, corner * (72.0 / 83.0), 1e-9), "{handle:?}");
        }
        assert_eq!(fit.points, chain);
        assert_eq!(fit.moves, [0.0; 8]);
        // One fitted handle lifted: each point by its weight of the lift, from where it is.
        let mut handles = fit.handles.clone();
        handles[0].z += 32.0;
        let moved = moved_to(&chain, true, &handles, false).unwrap();
        for ((moved, given), lift) in moved.points.iter().zip(chain).zip(lift) {
            assert!(
                near(*moved, given + Vec3::new(0.0, 0.0, lift), 1e-9),
                "{moved:?}"
            );
        }
        // The handles put on the corners: the curve has grown by 11/83 of each corner, which is
        // 11/83 of a corner at the corners and 1.375 times 11/83 of a middle at the middles.
        // Each point goes out by as much: to 94/83 and to 1 + 121/664 = 785/664 of where it is.
        let grown = moved_to(&chain, true, &corners, false).unwrap();
        for (id, (point, given)) in grown.points.iter().zip(chain).enumerate() {
            let scale = if id % 2 == 0 {
                94.0 / 83.0
            } else {
                785.0 / 664.0
            };
            assert!(near(*point, given * scale, 1e-9), "{id}: {point:?}");
        }
    }

    /// As many handles as points: the handles are the points and nothing moves, open or closed.
    #[test]
    fn as_many_handles_as_points_are_the_points() {
        let chain = [
            [0.0, 0.0, 0.0],
            [4.0, 1.0, 0.0],
            [7.0, 5.0, 2.0],
            [8.0, 9.0, 3.0],
            [3.0, 12.0, 1.0],
        ]
        .map(|[x, y, z]| Vec3::new(x, y, z));
        for (closed, on_curve) in [(false, false), (false, true), (true, false), (true, true)] {
            let fit = fit(&chain, closed, 5, on_curve).unwrap();
            assert_eq!(fit.stations, [0, 1, 2, 3, 4]);
            for ((handle, point), given) in fit.handles.iter().zip(&fit.points).zip(chain) {
                assert!(
                    near(*handle, given, 1e-9) && near(*point, given, 1e-9),
                    "{closed}: {handle:?} {point:?}"
                );
            }
        }
        // Far from the origin the same: the fit is about the chain's first point.
        let far: Vec<Vec3> = chain
            .iter()
            .map(|&p| p + Vec3::new(90_000.0, -90_000.0, 50_000.0))
            .collect();
        let fit = fit(&far, false, 5, true).unwrap();
        for (point, given) in fit.points.iter().zip(&far) {
            assert!(near(*point, *given, 1e-9), "{point:?}");
        }
    }

    #[test]
    fn what_cannot_be_a_curve_is_refused_in_words() {
        let chain: Vec<Vec3> = (0..5).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
        for count in [0, 1, 17, usize::MAX] {
            assert_eq!(
                reason(fit(&chain, false, count, false)),
                "a curve through an open chain takes 2 to 16 handles"
            );
        }
        for count in [0, 2, 17] {
            assert_eq!(
                reason(fit(&chain, true, count, false)),
                "a curve through a closed chain takes 3 to 16 handles"
            );
        }
        assert_eq!(
            reason(fit(&chain, false, 6, false)),
            "the chain has fewer points than the curve has handles"
        );
        assert_eq!(
            reason(fit(&[], false, 2, false)),
            "the chain has fewer points than the curve has handles"
        );
        assert_eq!(
            reason(moved_to(&chain, false, &[Vec3::ZERO; 6], false)),
            "the chain has fewer points than the curve has handles"
        );
        // Two points in one place, within the chain and across the way back of a closed one.
        let mut doubled = chain.clone();
        doubled[2] = doubled[1];
        assert_eq!(
            reason(fit(&doubled, false, 3, false)),
            "two neighbouring points of the chain are in one place"
        );
        let mut back = chain.clone();
        back[4] = back[0];
        assert!(fit(&back, false, 3, false).is_ok());
        assert_eq!(
            reason(fit(&back, true, 3, false)),
            "two neighbouring points of the chain are in one place"
        );
        for hostile in [f64::NAN, f64::INFINITY, 100_001.0] {
            let mut points = chain.clone();
            points[3].y = hostile;
            assert_eq!(
                reason(fit(&points, false, 3, false)),
                "the chain's points lie outside the editable range"
            );
            let mut handles = [chain[0], chain[2], chain[4]];
            handles[1].z = hostile;
            assert_eq!(
                reason(moved_to(&chain, false, &handles, false)),
                "the handles lie outside the editable range"
            );
        }
        // Handles within the range whose curve leaves it between them, with the points on it
        // and with the points beside it by as much as it has moved.
        let swung = [
            Vec3::new(0.0, 99_000.0, 0.0),
            Vec3::new(1.0, -99_000.0, 0.0),
            Vec3::new(3.0, 99_000.0, 0.0),
            Vec3::new(4.0, 99_000.0, 0.0),
        ];
        for on_curve in [false, true] {
            assert_eq!(
                reason(moved_to(&chain, false, &swung, on_curve)),
                "the curve leaves the editable range"
            );
        }
        let long = vec![Vec3::ZERO; MAX_POINTS + 1];
        assert_eq!(
            reason(fit(&long, false, 4, false)),
            "the chain exceeds the editable cage budget"
        );
    }

    /// Three handles on a line of 1000 mm, the middle one a fraction e of the length from an
    /// end. The natural spline that is 1 at the middle handle and 0 at the ends has there the
    /// second derivative `M = -3 / (e (1 - e))` (from `M / 3 = -1/e - 1/(1 - e)`), and half way
    /// along the long span, of length `1 - e`, it is
    /// `1/2 - (1 - e)² M / 16 = 1/2 + 3 (1 - e) / (16 e)`: 187.8125 for e = 1/1000, where the
    /// span is 1 mm, 62500.3125 for a span of 0.003 mm and 125000.3125 for one of 0.0015 mm,
    /// one and a half millionths of the length. The handle lifted by a thousandth of the span
    /// lifts the curve there by as many thousandths of the span, whichever end of the chain
    /// the short span is at.
    ///
    /// A span of a millionth of the length or less is two points in one place: 0.0009 mm and
    /// 0.00001 mm of 1000 are refused, at either end.
    ///
    /// With a fourth point at 500 mm the handles are fewer than the points and are fitted by
    /// least squares, which squares that weight. The chain is straight, so the fitted handles
    /// are its points 0, 1 and 3 and no point moves onto the curve: also with the short span
    /// between the first two handles, and, counted from the other end, between the last two
    /// points, where the handles are at 0, 500 and 1000 mm.
    #[test]
    fn a_short_span_at_either_end_of_a_chain_has_its_curve() {
        let same_place = "two neighbouring points of the chain are in one place";
        for span in [0.000_9, 0.000_01] {
            for xs in [[0.0, span, 1000.0], [0.0, 1000.0 - span, 1000.0]] {
                let chain = xs.map(|x| Vec3::new(x, 0.0, 0.0));
                assert_eq!(reason(fit(&chain, false, 3, false)), same_place);
            }
            for xs in [
                [0.0, span, 500.0, 1000.0],
                [0.0, 500.0, 1000.0 - span, 1000.0],
            ] {
                let chain = xs.map(|x| Vec3::new(x, 0.0, 0.0));
                assert_eq!(reason(fit(&chain, false, 3, false)), same_place);
            }
        }
        for span in [1.0, 0.003, 0.001_5] {
            for xs in [
                [0.0, span, 500.0, 1000.0],
                [0.0, 500.0, 1000.0 - span, 1000.0],
            ] {
                let chain = xs.map(|x| Vec3::new(x, 0.0, 0.0));
                for on_curve in [false, true] {
                    let fitted = fit(&chain, false, 3, on_curve).unwrap();
                    assert_eq!(fitted.stations, [0, 1, 3]);
                    for (handle, &station) in fitted.handles.iter().zip(&fitted.stations) {
                        assert!(near(*handle, chain[station], 1e-7), "{xs:?}: {handle:?}");
                    }
                    for (point, given) in fitted.points.iter().zip(chain) {
                        assert!(near(*point, given, 1e-7), "{xs:?}: {point:?}");
                    }
                    // The curve drawn is the chain's line, at its own length along it: 12
                    // pieces to each of the two spans.
                    let (first, second) = (chain[fitted.stations[1]].x, 1000.0);
                    for (piece, drawn) in fitted.curve.iter().enumerate() {
                        let part = piece as f64 / 12.0;
                        let along = if piece < 12 {
                            first * part
                        } else {
                            first + (second - first) * (part - 1.0)
                        };
                        assert!(
                            near(*drawn, Vec3::new(along, 0.0, 0.0), 1e-7),
                            "{xs:?} {piece}: {drawn:?} for {along}"
                        );
                    }
                }
            }
        }
        for (span, weight, tolerance) in [
            (1.0, 187.8125, 1e-10),
            (0.003, 62_500.312_5, 1e-8),
            (0.001_5, 125_000.312_5, 1e-8),
        ] {
            for at_end in [false, true] {
                let middle = if at_end { 1000.0 - span } else { span };
                let chain = [0.0, middle, 1000.0].map(|x| Vec3::new(x, 0.0, 0.0));
                let rest = fit(&chain, false, 3, true).unwrap();
                assert_eq!(rest.stations, [0, 1, 2]);
                for (point, given) in rest.points.iter().zip(chain) {
                    assert!(near(*point, given, 1e-9), "{span} {at_end}: {point:?}");
                }
                let mut handles = chain;
                handles[1].y = span / 1000.0;
                let moved = moved_to(&chain, false, &handles, false).unwrap();
                assert_eq!(moved.curve.len(), 25);
                // Half way along the long span: the sixth of the 12 pieces of that span.
                let half_way = moved.curve[if at_end { 6 } else { 18 }];
                let expected = weight * span / 1000.0;
                assert!(
                    (half_way.y - expected).abs() <= tolerance * expected,
                    "{span} {at_end}: {} for {expected}",
                    half_way.y
                );
                // Along the chain the curve is the chain: half way between the two handles.
                let along = (middle + if at_end { 0.0 } else { 1000.0 }) / 2.0;
                assert!(
                    (half_way.x - along).abs() <= tolerance * 10.0,
                    "{span} {at_end}: {} for {along}",
                    half_way.x
                );
            }
        }
        // 300 mm in five points with an edge of 0.002 mm at one end or the other: five handles,
        // one on each point, and one of them lifted takes its point alone.
        for xs in [
            [0.0, 0.002, 100.0, 200.0, 300.0],
            [0.0, 100.0, 200.0, 299.998, 300.0],
        ] {
            let chain = xs.map(|x| Vec3::new(x, 0.0, 0.0));
            for lifted in 0..5 {
                let mut handles = chain;
                handles[lifted].z = 2.0;
                for on_curve in [false, true] {
                    let moved = moved_to(&chain, false, &handles, on_curve).unwrap();
                    for (point, expected) in moved.points.iter().zip(handles) {
                        assert!(near(*point, expected, 1e-9), "{xs:?} {lifted}: {point:?}");
                    }
                }
            }
        }
    }

    /// Where a symmetry takes a chain onto itself, the handles sit at points that are images
    /// of each other.
    ///
    /// A ring of 8 mirrored `i -> 2 - i` has its points 1 and 5 on the mirror. Four handles at
    /// 0, 2, 4, 6 mirror already. Six want to be 8/6 points apart from point 1: at 1, 2.33,
    /// 3.67 and 5, and the two images, 6.33 and 7.67, so at 1, 2, 4, 5, 6 and 0. Five, 1.6
    /// apart: 1, 2.6, 4.2 and the images 5.8 and 7.4, at 1, 3, 4, 6, 7. Three, 2.67 apart: 1,
    /// 3.67 and 6.33, at 1, 4, 6.
    ///
    /// Mirrored `i -> 1 - i`, the mirror passes between the points 0 and 1 and across between
    /// 4 and 5. Handles go astride it: four, 2 apart, at 1.5 and 3.5 from point 0 with the
    /// images 5.5 and 7.5, each midway between two points and so at the farther one, at 2, 4,
    /// 5 and 7. Six, 1.33 apart, at 1.17, 2.5 and 3.83 with their images, at 1, 3, 4, 5, 6
    /// and 0. An odd number has no such places.
    ///
    /// A ring of 7 mirrored `i -> -i` has point 0 on the mirror. Three handles at 0, 2, 5
    /// mirror already. Four go astride: 7/8 and 21/8 from point 0, at 1 and 3, with the
    /// images 6 and 4. Mirrored `i -> 3 - i` the point on the mirror is 5: three handles, 2.33
    /// apart, at 5, 7.33 and 2.67, so at 5, 0 and 3.
    #[test]
    fn handles_of_a_chain_that_is_its_own_image_sit_at_points_that_are_images() {
        let mirrored = |points: usize, sum: usize| -> Vec<usize> {
            (0..points).map(|i| (sum + points - i) % points).collect()
        };
        let turned = |points: usize, steps: usize| -> Vec<usize> {
            (0..points).map(|i| (i + steps) % points).collect()
        };
        let at = |points: usize, closed: bool, count: usize, image: &[usize]| {
            stations(points, closed, count, Some(image))
        };
        let even = "a chain that is its own image under its symmetry, with no point that stays in place, takes an even number of handles";
        let sectors = "a ring that its symmetry turns onto itself takes as many handles as the symmetry has sectors, or a multiple of them; with more than 16 sectors select the edges of one sector";
        let ring = mirrored(8, 2);
        assert_eq!(at(8, true, 4, &ring).unwrap(), [0, 2, 4, 6]);
        assert_eq!(at(8, true, 6, &ring).unwrap(), [0, 1, 2, 4, 5, 6]);
        assert_eq!(at(8, true, 5, &ring).unwrap(), [1, 3, 4, 6, 7]);
        assert_eq!(at(8, true, 3, &ring).unwrap(), [1, 4, 6]);
        let ring = mirrored(8, 1);
        assert_eq!(at(8, true, 4, &ring).unwrap(), [2, 4, 5, 7]);
        assert_eq!(at(8, true, 6, &ring).unwrap(), [0, 1, 3, 4, 5, 6]);
        assert_eq!(reason(at(8, true, 5, &ring)), even);
        assert_eq!(at(7, true, 3, &mirrored(7, 0)).unwrap(), [0, 2, 5]);
        assert_eq!(at(7, true, 4, &mirrored(7, 0)).unwrap(), [1, 3, 4, 6]);
        assert_eq!(at(7, true, 3, &mirrored(7, 3)).unwrap(), [0, 3, 5]);
        // A ring of 8 turned two points on has four sectors: four handles or eight. Turned four
        // points on it has two: the usual six, at 0, 1, 3, 4, 5 and 7, are turned copies.
        assert_eq!(at(8, true, 4, &turned(8, 2)).unwrap(), [0, 2, 4, 6]);
        assert_eq!(
            at(8, true, 8, &turned(8, 2)).unwrap(),
            [0, 1, 2, 3, 4, 5, 6, 7]
        );
        assert_eq!(reason(at(8, true, 6, &turned(8, 2))), sectors);
        assert_eq!(at(8, true, 6, &turned(8, 4)).unwrap(), [0, 1, 3, 4, 5, 7]);
        assert_eq!(reason(at(8, true, 5, &turned(8, 4))), sectors);
        // A ring of 40 turned two points on has 20 sectors, more than a curve has handles.
        assert_eq!(reason(at(40, true, 16, &turned(40, 2))), sectors);
        // An open chain turned end for end: the usual handles lie alike from both ends, but for
        // a lone middle one where the chain has no middle point.
        assert_eq!(at(5, false, 4, &[4, 3, 2, 1, 0]).unwrap(), [0, 1, 3, 4]);
        assert_eq!(at(5, false, 3, &[4, 3, 2, 1, 0]).unwrap(), [0, 2, 4]);
        assert_eq!(at(6, false, 4, &[5, 4, 3, 2, 1, 0]).unwrap(), [0, 2, 3, 5]);
        for count in [3, 5] {
            assert_eq!(reason(at(6, false, count, &[5, 4, 3, 2, 1, 0])), even);
        }
        // Each point onto itself is no symmetry at all.
        assert_eq!(at(6, false, 3, &[0, 1, 2, 3, 4, 5]).unwrap(), [0, 2, 5]);
        // What is no image of the chain.
        for image in [vec![0, 1, 2], vec![0, 1, 2, 3, 9], vec![0, 1, 2, 3, 4, 5]] {
            assert_eq!(
                reason(at(5, true, 3, &image)),
                "the image of the chain is not of its points"
            );
        }
        let no_image = "the chain is not its own image under its symmetry";
        assert_eq!(reason(at(5, true, 3, &[1, 0, 2, 3, 4])), no_image);
        assert_eq!(reason(at(5, false, 3, &[1, 2, 3, 4, 0])), no_image);

        // Every way a ring of up to 24 points is turned or mirrored onto itself: the handles
        // are as many as asked, each at a point of its own, and images of each other; no two
        // neighbours are more than one point farther apart than an even spread has them. Only
        // an odd count on a mirrored ring without a point on its mirror, and a count that the
        // sectors of a turned ring do not divide, have no such places.
        for points in 3..=24_usize {
            for count in 3..=points.min(MAX_HANDLES) {
                for way in 0..points {
                    // A ring turned `way` points on has as many sectors as turns lead around.
                    let sectors = (1..=points)
                        .find(|turns| turns * way % points == 0)
                        .unwrap();
                    for (image, refused) in [
                        (
                            mirrored(points, way),
                            points % 2 == 0 && way % 2 == 1 && count % 2 == 1,
                        ),
                        (turned(points, way), count % sectors != 0),
                    ] {
                        let case = format!("{count} of {points}, {image:?}");
                        let Ok(stations) = at(points, true, count, &image) else {
                            assert!(refused, "{case}");
                            continue;
                        };
                        assert!(!refused, "{case}");
                        assert_eq!(stations.len(), count, "{case}");
                        assert!(
                            stations.windows(2).all(|pair| pair[0] < pair[1]),
                            "{case}: {stations:?}"
                        );
                        assert!(
                            stations
                                .iter()
                                .all(|&station| stations.contains(&image[station])),
                            "{case}: {stations:?}"
                        );
                        let widest = (0..count)
                            .map(|handle| {
                                (stations[(handle + 1) % count] + points - stations[handle] - 1)
                                    % points
                                    + 1
                            })
                            .max()
                            .unwrap();
                        assert!(widest <= points.div_ceil(count) + 1, "{case}: {stations:?}");
                    }
                }
            }
        }
    }

    /// A square ring of 20 mm with the middles of its sides, mirrored in the plane x = 0
    /// through two of those. Five handles sit at a point on the plane, the middles of the two
    /// sides beside it, and the two corners across: the fitted handles are mirror images of
    /// each other, the one on the plane in it, and the points put on their curve are mirror
    /// images too, each handle's own point on its handle.
    ///
    /// The ring counted from its next point on has the same handles at the same points: they
    /// are the first handle's there, and the fourth's here, where the curve's parameters begin
    /// at a handle that is not the chain's first point.
    #[test]
    fn a_mirrored_ring_has_a_curve_that_is_its_own_mirror_image() {
        let square = [
            [-10, -10],
            [0, -10],
            [10, -10],
            [10, 0],
            [10, 10],
            [0, 10],
            [-10, 10],
            [-10, 0],
        ]
        .map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0));
        let mirror = |p: Vec3| Vec3::new(-p.x, p.y, p.z);
        let image: Vec<usize> = (0..8).map(|i| (2 + 8 - i) % 8).collect();
        for count in [3, 4, 5, 6, 7, 8] {
            let fit = fitted(&square, true, count, Some(&image)).unwrap();
            assert_eq!(fit.points, square);
            for (handle, &station) in fit.handles.iter().zip(&fit.stations) {
                let partner = fit
                    .stations
                    .iter()
                    .position(|&other| other == image[station])
                    .unwrap();
                assert!(
                    near(mirror(*handle), fit.handles[partner], 1e-9),
                    "{count}: {handle:?}"
                );
            }
            let on = through(
                &square,
                true,
                Some(&image),
                &fit.handles,
                &fit.handles,
                true,
            )
            .unwrap();
            for (id, point) in on.points.iter().enumerate() {
                assert!(
                    near(mirror(*point), on.points[image[id]], 1e-9),
                    "{count}: {point:?}"
                );
            }
            for (handle, &station) in on.handles.iter().zip(&on.stations) {
                assert!(
                    near(*handle, on.points[station], 1e-9),
                    "{count}: {handle:?}"
                );
            }
        }
        let fit = fitted(&square, true, 5, Some(&image)).unwrap();
        assert_eq!(fit.stations, [1, 3, 4, 6, 7]);
        let mut next = square;
        next.rotate_left(1);
        let image: Vec<usize> = (0..8).map(|i| (8 - i) % 8).collect();
        let same = fitted(&next, true, 5, Some(&image)).unwrap();
        assert_eq!(same.stations, [0, 2, 3, 5, 6]);
        for (handle, expected) in same.handles.iter().zip(&fit.handles) {
            assert!(near(*handle, *expected, 1e-9), "{handle:?} {expected:?}");
        }
        let on = |chain: &[Vec3], image: &[usize], handles: &[Vec3]| {
            through(chain, true, Some(image), handles, handles, true).unwrap()
        };
        let here = on(
            &square,
            &(0..8).map(|i| (2 + 8 - i) % 8).collect::<Vec<_>>(),
            &fit.handles,
        );
        let there = on(&next, &image, &same.handles);
        for (id, point) in there.points.iter().enumerate() {
            assert!(
                near(*point, here.points[(id + 1) % 8], 1e-9),
                "{id}: {point:?}"
            );
        }
        // The curve is drawn from its first handle: here from the point on the plane.
        assert!(near(here.curve[0], fit.handles[0], 1e-9) && fit.handles[0].x.abs() < 1e-9);
        assert!(
            near(here.curve[0], there.curve[0], 1e-9)
                && near(here.curve[30], there.curve[30], 1e-9)
        );
    }

    /// The square of side 2 mm again, counted from the middle of a side, with four handles at
    /// the middles. A corner lies between two of them, where the weights are 19/32 of those two
    /// and -3/32 of the two across: with the handles at h times the middles it is at
    /// `(19/32 + 3/32) h = 11/16 h` of itself. The least of the squares
    /// `4 (h - 1)² + 4 * 2 (11/16 h - 1)²` of the four middles and the four corners is at
    /// `(h - 1) + 11/8 (11/16 h - 1) = 0`, h = 304/249, which puts the corners at 209/249.
    #[test]
    fn a_ring_counted_from_the_middle_of_a_side_has_its_handles_at_the_middles() {
        let chain = [
            [0, -1],
            [1, -1],
            [1, 0],
            [1, 1],
            [0, 1],
            [-1, 1],
            [-1, 0],
            [-1, -1],
        ]
        .map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0));
        // A quarter turn takes the ring two points on.
        let image: Vec<usize> = (0..8).map(|i| (i + 2) % 8).collect();
        let fit = fitted(&chain, true, 4, Some(&image)).unwrap();
        assert_eq!(fit.stations, [0, 2, 4, 6]);
        let on = through(&chain, true, Some(&image), &fit.handles, &fit.handles, true).unwrap();
        for (id, (point, given)) in on.points.iter().zip(chain).enumerate() {
            let scale = if id % 2 == 0 {
                304.0 / 249.0
            } else {
                209.0 / 249.0
            };
            assert!(near(*point, given * scale, 1e-9), "{id}: {point:?}");
        }
        // The curve at rest other than the handles: each point by its weights of the difference.
        // The handles at the middles, 55/249 of a middle less far out than the fitted ones,
        // take the middles in by that and the corners by 11/16 of it on each axis.
        let rest = fit.handles.clone();
        let handles = [chain[0], chain[2], chain[4], chain[6]];
        let moved = through(&chain, true, Some(&image), &rest, &handles, false).unwrap();
        for (id, (point, given)) in moved.points.iter().zip(chain).enumerate() {
            let scale = if id % 2 == 0 {
                1.0 - 55.0 / 249.0
            } else {
                1.0 - 11.0 / 16.0 * 55.0 / 249.0
            };
            assert!(near(*point, given * scale, 1e-9), "{id}: {point:?}");
        }
        assert_eq!(
            reason(through(
                &chain,
                true,
                Some(&image),
                &rest[..3],
                &handles,
                false
            )),
            "the curve has another number of handles than it was fitted with"
        );
    }

    /// Edges of a chain that its symmetry takes onto each other count with one length, their
    /// mean, so the places along the chain are images of each other where the points are so
    /// only nearly.
    ///
    /// Five points on a line at 0, 0.9, 2, 3 and 4 mm, turned end for end: the edges of 0.9 and
    /// 1 mm are images of each other and count 0.95 mm each, those of 1.1 and 1 mm count
    /// 1.05 mm, and the points are 0, 0.95, 2, 3.05 and 4 mm along the 4 mm.
    ///
    /// A ring of six points with edges of 3, 1, 1, 2, 2 and 3 mm, 12 mm around. Mirrored
    /// `i -> 1 - i`, its first edge and its fourth are their own images, the second goes onto
    /// the sixth (1 and 3 mm: 2 mm each) and the third onto the fifth (1 and 2 mm: 1.5 mm
    /// each). Turned three points on, each edge goes onto the one across: 2.5, 1.5 and 2 mm,
    /// twice. Turned two points on, every other edge is an image, 3, 1 and 2 mm and 1, 2 and
    /// 3 mm: 2 mm each. Without symmetry the edges count as they are.
    #[test]
    fn edges_that_are_images_of_each_other_count_with_one_length() {
        let along = |chain: &[Vec3], closed: bool, image: Image, whole: f64| -> Vec<f64> {
            parameters(chain, closed, image)
                .unwrap()
                .into_iter()
                .map(|t| t * whole)
                .collect()
        };
        let agree = |found: Vec<f64>, expected: &[f64]| {
            assert_eq!(found.len(), expected.len(), "{found:?}");
            for (found, expected) in found.iter().zip(expected) {
                assert!((found - expected).abs() < 1e-12, "{found} for {expected}");
            }
        };
        let line = [0.0, 0.9, 2.0, 3.0, 4.0].map(|x| Vec3::new(x, 0.0, 0.0));
        agree(
            along(&line, false, Image::Mirrored(4), 4.0),
            &[0.0, 0.95, 2.0, 3.05, 4.0],
        );
        agree(
            along(&line, false, Image::Same, 4.0),
            &[0.0, 0.9, 2.0, 3.0, 4.0],
        );
        let ring = [[0, 0], [3, 0], [3, 1], [2, 1], [2, 3], [0, 3]]
            .map(|[x, y]| Vec3::new(f64::from(x), f64::from(y), 0.0));
        for (image, expected) in [
            (Image::Mirrored(1), [0.0, 3.0, 5.0, 6.5, 8.5, 10.0, 12.0]),
            (Image::Turned(3), [0.0, 2.5, 4.0, 6.0, 8.5, 10.0, 12.0]),
            (Image::Turned(2), [0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 12.0]),
            (Image::Same, [0.0, 3.0, 4.0, 5.0, 7.0, 9.0, 12.0]),
        ] {
            agree(along(&ring, true, image, 12.0), &expected);
        }
    }

    /// Five points on a line at 0, 0.9, 2, 3 and 4 mm, turned end for end, and four handles, at
    /// the points 0, 1, 3 and 4. The edges count 0.95, 1.05, 1.05 and 0.95 mm, so the handles
    /// are steps of 0.95, 2.1 and 0.95 mm apart and the middle point is half way along the long
    /// step. For the natural spline that is 1 at the second handle and 0 at the others, the
    /// second derivatives M1 and M2 at the two handles between the ends obey
    /// `3.05/3 M1 + 0.35 M2 = -1/2.1 - 1/0.95` and `0.35 M1 + 3.05/3 M2 = 1/2.1`, so
    /// `M1 + M2 = -(1/0.95) / (4.1/3) = -3/3.895`, and at the middle point the spline is
    /// `1/2 - 2.1²/16 (M1 + M2) = 1/2 + 1323/6232 = 4439/6232`. The third handle is the image
    /// of the second and weighs as much there, and the weights sum to 1, which leaves
    /// -1323/6232 for each end. So the second handle lifted by 62.32 mm lifts the middle point
    /// by 44.39 mm, the third does the same, and either end lowers it by 13.23 mm.
    ///
    /// With the edges counted as they are, 0.9, 1.1, 1 and 1 mm, the middle point is not half
    /// way between the two handles, and the second handle lifts it otherwise than its image.
    #[test]
    fn handles_that_are_images_of_each_other_move_a_point_between_them_alike() {
        let chain = [0.0, 0.9, 2.0, 3.0, 4.0].map(|x| Vec3::new(x, 0.0, 0.0));
        let image = [4, 3, 2, 1, 0];
        let rest = fitted(&chain, false, 4, Some(&image)).unwrap();
        assert_eq!(rest.stations, [0, 1, 3, 4]);
        // How far each handle, lifted by 62.32 mm, lifts each point of the chain.
        let lifts: Vec<Vec<f64>> = (0..4)
            .map(|lifted| {
                let mut handles = rest.handles.clone();
                handles[lifted].z += 62.32;
                let moved = through(&chain, false, Some(&image), &rest.handles, &handles, false);
                let moved = moved.unwrap();
                for (point, given) in moved.points.iter().zip(chain) {
                    assert!(point.x == given.x && point.y == given.y, "{point:?}");
                }
                moved.points.iter().map(|point| point.z).collect()
            })
            .collect();
        let expected = [
            [62.32, 0.0, -13.23, 0.0, 0.0],
            [0.0, 62.32, 44.39, 0.0, 0.0],
            [0.0, 0.0, 44.39, 62.32, 0.0],
            [0.0, 0.0, -13.23, 0.0, 62.32],
        ];
        assert_eq!(lifts.iter().flatten().count(), 20, "{lifts:?}");
        assert!(
            lifts
                .iter()
                .flatten()
                .zip(expected.iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-9),
            "{lifts:?}"
        );
    }
}
