//! Bevel Edge: a band two faces wide along selected cage edges, so that the
//! subdivided surface turns in a tight round whose size the band's width sets.
//!
//! Every source control keeps its index and position, and every source face its
//! index and side count. A new control stands beside each end of a beveled edge,
//! one for each fan of faces between two beveled edges or between a beveled edge
//! and the open boundary. The faces of that fan take it for the source control,
//! and a quad on each side of the edge joins the edge to the new controls. Where
//! a chain ends at a control inside the cage nothing is added, and the last edge
//! becomes one quad between that control and the two new controls of its far end.
//!
//! Where three or more beveled edges meet at a control inside the cage, each of
//! them also gets a new control on it, beside the meeting control, and one quad
//! for each fan closes the corner: the meeting control, the new controls on the
//! two edges and the fan's control. The bands then start at those controls, so
//! the corner is as tight as the edges. The result is the cage that a loop of
//! edges on each side of every beveled edge would give.

use super::projection::bounded;
use super::{bad, unit, vector_area, CageGeometry, MAX_FACES, MAX_POINTS};
use solidcore_kernel::{Result, SolidError, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// The smallest accepted width in millimetres.
pub const MIN_WIDTH: f64 = 0.001;
/// Share of a face edge's length that must remain between its two ends.
const ROOM: f64 = 1e-6;
/// Smallest mean sine between the line a new control moves on and the beveled
/// edges beside it.
const MIN_SINE: f64 = 1e-3;
const MANIFOLD: &str = "bevel requires an oriented manifold cage";
const EDGES: &str = "select distinct existing cage edges to bevel";

/// One control that a bevel appends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placed {
    /// Index of the new control in the result.
    pub point: usize,
    /// The control of a beveled edge that it stands beside.
    pub origin: usize,
    /// Far ends of the source edges at `origin` that end at `point` in the
    /// result: the open boundary edge the control stands on first, then the
    /// inner edges in the order of the faces around `origin`. Empty for a
    /// control inside a single face and for one on a beveled edge.
    pub toward: Vec<usize>,
}

/// A beveled cage and the identity of its new controls.
pub struct Bevel {
    /// Source controls and faces under their indices, then the new ones.
    pub cage: CageGeometry,
    /// The appended controls in index order.
    pub placed: Vec<Placed>,
}

/// Why a well-formed selection cannot be beveled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// The edge has a face on one side only.
    OpenEdge([usize; 2]),
    /// The edge is a whole chain and both its ends lie inside the cage.
    Lone([usize; 2]),
    /// Both edges at this inner control end a chain, which would leave it with
    /// two edges.
    Stranded(usize),
    /// The edges at this control leave no direction to place a control in.
    NoDirection(usize),
    /// The band does not fit between the neighbouring edges.
    TooWide {
        /// The largest width that fits, rounded down to a micrometre.
        limit: f64,
    },
}

enum Stop {
    Invalid(SolidError),
    Refused(Refusal),
}

impl From<SolidError> for Stop {
    fn from(error: SolidError) -> Self {
        Self::Invalid(error)
    }
}

impl From<Refusal> for Stop {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

type Step<T> = std::result::Result<T, Stop>;
type Pair = (usize, usize);

fn key(a: usize, b: usize) -> Pair {
    (a.min(b), a.max(b))
}

/// One face's corner at a control.
#[derive(Clone, Copy)]
struct Corner {
    /// The control before it in the face.
    prev: usize,
    /// The control after it in the face.
    next: usize,
    face: usize,
    slot: usize,
}

/// The faces at a control between two beveled edges, or between one and the
/// open boundary.
struct Sector {
    corners: Vec<Corner>,
    /// The far end of the open boundary edge the sector ends at.
    rim: Option<usize>,
    /// Far ends of the beveled edges that bound it.
    bounds: Vec<usize>,
}

impl Sector {
    /// Far ends of the edges between two faces of the sector.
    fn sides(&self) -> impl Iterator<Item = usize> + '_ {
        let inner = self.corners.split_last().map_or(&[][..], |(_, rest)| rest);
        inner.iter().map(|corner| corner.next)
    }
}

#[derive(Default)]
struct Plan {
    placed: Vec<Placed>,
    /// Each new control's displacement for a width of 1.
    offsets: Vec<Vec3>,
    /// The slot of a control in a face and the new control that takes it, as
    /// an index into `placed`, by `(control, face)`.
    corners: BTreeMap<Pair, (usize, usize)>,
    /// Chain ends inside the cage, which get no new control.
    pointed: BTreeSet<usize>,
    /// The new control on a beveled edge beside a control where three or more
    /// of them meet, as an index into `placed`, by `(control, far end)`.
    hubs: BTreeMap<Pair, usize>,
    /// The quads that close such a corner: the meeting control, the far end of
    /// the beveled edge its fan ends at, the fan's control as an index into
    /// `placed`, and the far end of the beveled edge the fan starts at.
    wedges: Vec<(usize, usize, usize, usize)>,
}

impl Plan {
    fn offset(&self, at: usize, face: usize) -> Option<Vec3> {
        let &(_, index) = self.corners.get(&(at, face))?;
        self.offsets.get(index).copied()
    }

    fn hub(&self, at: usize, far: usize) -> Option<Vec3> {
        let &index = self.hubs.get(&(at, far))?;
        self.offsets.get(index).copied()
    }
}

struct Layout<'a> {
    points: &'a [Vec3],
    faces: &'a [Vec<usize>],
    /// The corner at a control of the face that leaves it toward `next`, by
    /// `(control, next)`.
    out: BTreeMap<Pair, Corner>,
    /// Where the face that reaches a control from `prev` leaves it to, by
    /// `(control, prev)`.
    back: BTreeMap<Pair, usize>,
    /// The edges to bevel, each as its lower and higher control.
    selected: BTreeSet<Pair>,
    /// The controls each control shares a beveled edge with.
    chain: BTreeMap<usize, Vec<usize>>,
}

impl<'a> Layout<'a> {
    fn new(points: &'a [Vec3], faces: &'a [Vec<usize>], edges: &[[usize; 2]]) -> Step<Self> {
        let mut out = BTreeMap::new();
        let mut back = BTreeMap::new();
        for (face, cycle) in faces.iter().enumerate() {
            let sides = cycle.len();
            let distinct: BTreeSet<_> = cycle.iter().copied().collect();
            if sides < 3 || distinct.len() != sides || cycle.iter().any(|&v| v >= points.len()) {
                return Err(bad(MANIFOLD).into());
            }
            let before = cycle.iter().cycle().skip(sides - 1);
            let after = cycle.iter().cycle().skip(1);
            for (slot, ((&prev, &at), &next)) in before.zip(cycle).zip(after).enumerate() {
                let corner = Corner {
                    prev,
                    next,
                    face,
                    slot,
                };
                if out.insert((at, next), corner).is_some()
                    || back.insert((at, prev), next).is_some()
                {
                    return Err(bad(MANIFOLD).into());
                }
            }
        }
        if edges.is_empty() || edges.len() > out.len() {
            return Err(bad(EDGES).into());
        }
        let mut selected = BTreeSet::new();
        let mut chain = BTreeMap::<usize, Vec<usize>>::new();
        for &[a, b] in edges {
            match (out.contains_key(&(a, b)), out.contains_key(&(b, a))) {
                (true, true) => {}
                (false, false) => return Err(bad(EDGES).into()),
                _ => return Err(Refusal::OpenEdge([a.min(b), a.max(b)]).into()),
            }
            if !selected.insert(key(a, b)) {
                return Err(bad(EDGES).into());
            }
            chain.entry(a).or_default().push(b);
            chain.entry(b).or_default().push(a);
        }
        Ok(Self {
            points,
            faces,
            out,
            back,
            selected,
            chain,
        })
    }

    fn point(&self, at: usize) -> Result<Vec3> {
        self.points.get(at).copied().ok_or_else(|| bad(MANIFOLD))
    }

    /// The corners at a control in the order the faces follow one another
    /// around it, and whether the control lies on the open boundary. A closed
    /// fan starts behind a beveled edge.
    fn fan(&self, at: usize) -> Result<(Vec<Corner>, bool)> {
        let around: Vec<Corner> = self
            .out
            .range((at, 0)..=(at, usize::MAX))
            .map(|(_, corner)| *corner)
            .collect();
        let mut rims = around
            .iter()
            .filter(|corner| !self.out.contains_key(&(at, corner.prev)));
        let (first, open) = match (rims.next(), rims.next()) {
            (Some(first), None) => (*first, true),
            (None, _) => {
                let first = around
                    .iter()
                    .find(|corner| self.selected.contains(&key(at, corner.prev)))
                    .ok_or_else(|| bad(MANIFOLD))?;
                (*first, false)
            }
            _ => return Err(bad(MANIFOLD)),
        };
        let mut fan = vec![first];
        let mut current = first;
        let mut closed = false;
        while fan.len() <= around.len() {
            if current.next == first.prev {
                closed = true;
                break;
            }
            let Some(&next) = self.back.get(&(at, current.next)) else {
                break;
            };
            current = *self.out.get(&(at, next)).ok_or_else(|| bad(MANIFOLD))?;
            fan.push(current);
        }
        if fan.len() != around.len() || closed == open {
            return Err(bad(MANIFOLD));
        }
        Ok((fan, open))
    }

    /// The fan at a control of a beveled edge, cut at its beveled edges. Empty
    /// for the end of a chain inside the cage.
    fn sectors(&self, at: usize) -> Result<Vec<Sector>> {
        let (fan, open) = self.fan(at)?;
        let mut runs = vec![Vec::new()];
        for corner in fan {
            if let Some(run) = runs.last_mut() {
                run.push(corner);
            }
            if self.selected.contains(&key(at, corner.next)) {
                runs.push(Vec::new());
            }
        }
        runs.retain(|run| !run.is_empty());
        if !open && runs.len() < 2 {
            return Ok(Vec::new());
        }
        let last_run = runs.len().saturating_sub(1);
        Ok(runs
            .into_iter()
            .enumerate()
            .filter_map(|(index, corners)| {
                let (first, last) = (*corners.first()?, *corners.last()?);
                let starts = open && index == 0;
                let ends = open && index == last_run;
                let rim = if starts {
                    Some(first.prev)
                } else if ends {
                    Some(last.next)
                } else {
                    None
                };
                let bounds = [
                    (!starts).then_some(first.prev),
                    (!ends).then_some(last.next),
                ];
                Some(Sector {
                    corners,
                    rim,
                    bounds: bounds.into_iter().flatten().collect(),
                })
            })
            .collect())
    }

    /// The unit direction from `origin` to a control.
    fn toward(&self, origin: Vec3, other: usize) -> Option<Vec3> {
        self.points
            .get(other)
            .and_then(|&point| unit(point - origin))
    }

    /// The direction from a control into the single face of a fan between two
    /// beveled edges: between the two edges, on the side the face lies on, so
    /// that it also holds where the face turns back around the control. Where
    /// the two edges run on in one line it is square to them.
    fn inside(&self, origin: Vec3, sector: &Sector) -> Option<Vec3> {
        let [corner] = sector.corners.as_slice() else {
            return None;
        };
        let before = self.toward(origin, corner.prev)? * -1.0;
        let after = self.toward(origin, corner.next)?;
        let cycle = self.faces.get(corner.face)?;
        let normal = vector_area(cycle, |index| self.point(index)).ok()??;
        // The face lies to the left of the way round it.
        let left = normal.cross(before + after);
        match unit(after - before) {
            Some(between) if between.dot(left) < 0.0 => Some(between * -1.0),
            Some(between) => Some(between),
            None => unit(left),
        }
    }

    /// How far a new control moves from `at` along `guide` for a width of 1:
    /// to the width from the beveled edges to `beside`, measured square to
    /// them. With two such edges that `guide` does not leave at the same
    /// angle, the width holds for the mean of the two, or for the `nearer`
    /// edge alone.
    fn reach(&self, at: usize, guide: Option<Vec3>, beside: &[usize], nearer: bool) -> Step<Vec3> {
        let lost = || Stop::Refused(Refusal::NoDirection(at));
        let origin = self.point(at)?;
        let guide = guide.ok_or_else(lost)?;
        let (mut sum, mut most) = (0.0, 0.0_f64);
        for &other in beside {
            let sine = guide
                .cross(self.toward(origin, other).ok_or_else(lost)?)
                .length();
            sum += sine;
            most = most.max(sine);
        }
        let sine = match beside {
            [_] => sum,
            [_, _] if nearer => most,
            [_, _] => sum / 2.0,
            _ => return Err(lost()),
        };
        if sine.is_nan() || sine < MIN_SINE {
            return Err(lost());
        }
        Ok(guide / sine)
    }

    /// How far a sector's control moves from `at` for a width of 1. It moves
    /// along the open boundary, else along the sector's one inner edge, else
    /// between its inner edges, and in a single face between the two beveled
    /// edges. The length puts it at the width from the beveled edges, measured
    /// square to them; from two edges at different angles, on their mean.
    fn offset(&self, at: usize, sector: &Sector) -> Step<Vec3> {
        let origin = self.point(at)?;
        let toward = |other: &usize| self.toward(origin, *other);
        let between = |ends: &[usize]| {
            ends.iter()
                .try_fold(Vec3::ZERO, |sum, end| Some(sum + toward(end)?))
                .and_then(unit)
        };
        let sides: Vec<usize> = sector.sides().collect();
        let guide = match (sector.rim, sides.as_slice()) {
            (Some(rim), _) => toward(&rim),
            (None, [side]) => toward(side),
            (None, []) => self.inside(origin, sector),
            (None, sides) => between(sides),
        };
        self.reach(at, guide, &sector.bounds, false)
    }

    /// How far the control on the beveled edge from `at` to `far` moves from
    /// `at` for a width of 1, where three or more beveled edges meet: to where
    /// the nearer of the bands of the two beveled edges `beside` it crosses it.
    fn hub(&self, at: usize, far: usize, beside: [usize; 2]) -> Step<Vec3> {
        let guide = self.toward(self.point(at)?, far);
        self.reach(at, guide, &beside, true)
    }

    fn plan(&self) -> Step<Plan> {
        let mut plan = Plan::default();
        let mut between = Vec::new();
        for (&at, ends) in &self.chain {
            let sectors = self.sectors(at)?;
            if sectors.is_empty() {
                plan.pointed.insert(at);
                continue;
            }
            if sectors.len() == 2 && ends.len() == 2 {
                between.push((at, ends));
            }
            // Three or more beveled edges meet here, inside the cage.
            let meeting = sectors.len() >= 3 && sectors.iter().all(|sector| sector.rim.is_none());
            for (sector, after) in sectors.iter().zip(sectors.iter().cycle().skip(1)) {
                let index = plan.placed.len();
                plan.offsets.push(self.offset(at, sector)?);
                for corner in &sector.corners {
                    plan.corners.insert((at, corner.face), (corner.slot, index));
                }
                let mut toward: Vec<usize> = sector.rim.into_iter().collect();
                toward.extend(sector.sides());
                plan.placed.push(Placed {
                    point: self.points.len() + index,
                    origin: at,
                    toward,
                });
                if !meeting {
                    continue;
                }
                // The control on the beveled edge this fan ends at.
                let (Some(&start), Some(&end), Some(&next)) = (
                    sector.bounds.first(),
                    sector.bounds.last(),
                    after.bounds.last(),
                ) else {
                    return Err(bad(MANIFOLD).into());
                };
                let hub = plan.placed.len();
                plan.offsets.push(self.hub(at, end, [start, next])?);
                plan.hubs.insert((at, end), hub);
                plan.wedges.push((at, end, index, start));
                plan.placed.push(Placed {
                    point: self.points.len() + hub,
                    origin: at,
                    toward: Vec::new(),
                });
            }
        }
        for &(a, b) in &self.selected {
            if plan.pointed.contains(&a) && plan.pointed.contains(&b) {
                return Err(Refusal::Lone([a, b]).into());
            }
        }
        for (at, ends) in between {
            if ends.iter().all(|end| plan.pointed.contains(end)) {
                return Err(Refusal::Stranded(at).into());
            }
        }
        Ok(plan)
    }

    /// The largest width at which every source face edge, and every beveled
    /// edge between the new controls on it, keeps its direction and `ROOM` of
    /// its length. So does every line across a source face from one corner
    /// to another, so that a new control does not pass a corner of its own
    /// face.
    fn room(&self, plan: &Plan) -> f64 {
        let mut limit = f64::INFINITY;
        // The edge from `from` to `to`, whose ends move by `start` and `end`
        // for a width of 1.
        let mut keep = |from: usize, to: usize, start: Option<Vec3>, end: Option<Vec3>| {
            if start.is_none() && end.is_none() {
                return;
            }
            let (Some(&a), Some(&b)) = (self.points.get(from), self.points.get(to)) else {
                return;
            };
            let along = b - a;
            let closing = (start.unwrap_or(Vec3::ZERO) - end.unwrap_or(Vec3::ZERO)).dot(along);
            if closing > 0.0 {
                limit = limit.min((1.0 - ROOM) * along.length_squared() / closing);
            }
        };
        // Every pair of corners of a face: its edges, and the lines across it.
        for (face, cycle) in self.faces.iter().enumerate() {
            for (slot, &from) in cycle.iter().enumerate() {
                let start = plan.offset(from, face);
                for &to in cycle.iter().skip(slot + 1) {
                    keep(from, to, start, plan.offset(to, face));
                }
            }
        }
        for &(a, b) in &self.selected {
            keep(a, b, plan.hub(a, b), plan.hub(b, a));
        }
        limit
    }

    fn assemble(&self, plan: Plan, width: f64) -> Result<Bevel> {
        let base = self.points.len();
        let mut cage = CageGeometry {
            points: self.points.to_vec(),
            faces: self.faces.to_vec(),
        };
        for (placed, &offset) in plan.placed.iter().zip(&plan.offsets) {
            let point = self.point(placed.origin)? + offset * width;
            if !bounded(point) {
                return Err(bad("bevel coordinates must remain within 100000 mm"));
            }
            cage.points.push(point);
        }
        for (&(_, face), &(slot, index)) in &plan.corners {
            *cage
                .faces
                .get_mut(face)
                .and_then(|cycle| cycle.get_mut(slot))
                .ok_or_else(|| bad(MANIFOLD))? = base + index;
        }
        let beside = |at: usize, face: usize| {
            plan.corners
                .get(&(at, face))
                .map(|&(_, index)| base + index)
        };
        // Where the band along the edge from `at` to `far` starts: at the new
        // control on that edge, or at `at` itself.
        let hub =
            |at: usize, far: usize| plan.hubs.get(&(at, far)).map_or(at, |&index| base + index);
        for &(a, b) in &self.selected {
            let (Some(left), Some(right)) = (self.out.get(&(a, b)), self.out.get(&(b, a))) else {
                return Err(bad(MANIFOLD));
            };
            let (left, right) = (left.face, right.face);
            match (
                beside(a, left),
                beside(b, left),
                beside(a, right),
                beside(b, right),
            ) {
                (Some(a_left), Some(b_left), Some(a_right), Some(b_right)) => {
                    cage.faces.push(vec![hub(a, b), hub(b, a), b_left, a_left]);
                    cage.faces
                        .push(vec![hub(b, a), hub(a, b), a_right, b_right]);
                }
                (None, Some(b_left), None, Some(b_right)) => {
                    cage.faces.push(vec![a, b_right, hub(b, a), b_left]);
                }
                (Some(a_left), None, Some(a_right), None) => {
                    cage.faces.push(vec![b, a_left, hub(a, b), a_right]);
                }
                _ => return Err(bad(MANIFOLD)),
            }
        }
        for &(at, end, index, start) in &plan.wedges {
            cage.faces
                .push(vec![at, hub(at, end), base + index, hub(at, start)]);
        }
        Ok(Bevel {
            cage,
            placed: plan.placed,
        })
    }
}

fn build(points: &[Vec3], faces: &[Vec<usize>], edges: &[[usize; 2]], width: f64) -> Step<Bevel> {
    if points.is_empty() || faces.is_empty() || points.len() > MAX_POINTS || faces.len() > MAX_FACES
    {
        return Err(bad("editable cage budget exceeded").into());
    }
    if points.iter().any(|&point| !bounded(point)) {
        return Err(bad("bevel requires finite cage coordinates within 100000 mm").into());
    }
    if !width.is_finite() || width < MIN_WIDTH {
        return Err(bad("bevel width must be at least 0.001 mm").into());
    }
    let layout = Layout::new(points, faces, edges)?;
    let plan = layout.plan()?;
    // A beveled edge gets one face where it ends in a point, else one on each side.
    let whole = |&&(a, b): &&Pair| !plan.pointed.contains(&a) && !plan.pointed.contains(&b);
    let bands = layout.selected.len() + layout.selected.iter().filter(whole).count();
    if points.len() + plan.placed.len() > MAX_POINTS
        || faces.len() + bands + plan.wedges.len() > MAX_FACES
    {
        return Err(bad("editable cage budget exceeded").into());
    }
    let limit = layout.room(&plan);
    if width > limit {
        let mut shown = (limit * 1000.0).floor() / 1000.0;
        if shown > limit {
            shown -= 0.001;
        }
        return Err(Refusal::TooWide {
            limit: shown.max(0.0),
        }
        .into());
    }
    Ok(layout.assemble(plan, width)?)
}

/// Lay a band two faces wide along `edges`, with a new edge at `width` on each
/// side of every beveled edge. Source controls keep index and position, source
/// faces keep index and side count, and every new face is a quad.
///
/// The outer result is an error for a malformed cage or selection; the inner
/// one tells why a well-formed selection cannot be beveled.
pub fn bevel_edges(
    points: &[Vec3],
    faces: &[Vec<usize>],
    edges: &[[usize; 2]],
    width: f64,
) -> Result<std::result::Result<Bevel, Refusal>> {
    match build(points, faces, edges, width) {
        Ok(bevel) => Ok(Ok(bevel)),
        Err(Stop::Refused(refusal)) => Ok(Err(refusal)),
        Err(Stop::Invalid(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat sheet of `across` by `up` square faces of 10 mm: control
    /// `i + j * (across + 1)` at (10 i, 10 j, 0), face `i + j * across`
    /// counter-clockwise from its lower left control.
    fn sheet(across: usize, up: usize) -> (Vec<Vec3>, Vec<Vec<usize>>) {
        let row = across + 1;
        let points = (0..=up)
            .flat_map(|j| {
                (0..=across).map(move |i| Vec3::new(10.0 * i as f64, 10.0 * j as f64, 0.0))
            })
            .collect();
        let faces = (0..up)
            .flat_map(|j| {
                (0..across).map(move |i| {
                    let low = i + j * row;
                    vec![low, low + 1, low + 1 + row, low + row]
                })
            })
            .collect();
        (points, faces)
    }

    /// A cube of 10 mm with a corner at the origin, faces outward: bottom, top,
    /// front (y = 0), right (x = 10), back, left.
    fn cube() -> (Vec<Vec3>, Vec<Vec<usize>>) {
        let points = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
            [10.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [0.0, 10.0, 10.0],
        ];
        let faces = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        (
            points.into_iter().map(Vec3::from_array).collect(),
            faces.into_iter().map(Vec::from).collect(),
        )
    }

    fn bevel(cage: &(Vec<Vec3>, Vec<Vec<usize>>), edges: &[[usize; 2]], width: f64) -> Bevel {
        let Ok(Ok(result)) = bevel_edges(&cage.0, &cage.1, edges, width) else {
            panic!("the bevel was refused");
        };
        // Source controls keep index and position, source faces index and side count.
        assert_eq!(&result.cage.points[..cage.0.len()], &cage.0[..]);
        for (old, new) in cage.1.iter().zip(&result.cage.faces) {
            assert_eq!(old.len(), new.len());
        }
        assert!(result.cage.faces[cage.1.len()..]
            .iter()
            .all(|face| face.len() == 4));
        result
    }

    fn refusal(cage: &(Vec<Vec3>, Vec<Vec<usize>>), edges: &[[usize; 2]], width: f64) -> Refusal {
        match bevel_edges(&cage.0, &cage.1, edges, width) {
            Ok(Err(refusal)) => refusal,
            Ok(Ok(_)) => panic!("the bevel was accepted"),
            Err(error) => panic!("{error:?}"),
        }
    }

    fn invalid(
        cage: &(Vec<Vec3>, Vec<Vec<usize>>),
        edges: &[[usize; 2]],
        width: f64,
    ) -> &'static str {
        match bevel_edges(&cage.0, &cage.1, edges, width) {
            Err(SolidError::InvalidInput { reason, .. }) => reason,
            _ => panic!("expected an invalid input"),
        }
    }

    fn at(cage: &CageGeometry, id: usize, expected: [f64; 3]) {
        let point = cage.points[id];
        assert!(
            (point - Vec3::from_array(expected)).length() < 1e-12,
            "control {id} is at {point:?}, not {expected:?}"
        );
    }

    /// The number of edges with a face on one side only; every other edge must
    /// have one face on each side.
    fn open_edges(faces: &[Vec<usize>]) -> usize {
        let mut directed = BTreeSet::new();
        for face in faces {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
                assert!(directed.insert((a, b)), "two faces run along {a}-{b}");
            }
        }
        directed
            .iter()
            .filter(|&&(a, b)| !directed.contains(&(b, a)))
            .count()
    }

    fn toward(result: &Bevel) -> Vec<(usize, usize, Vec<usize>)> {
        result
            .placed
            .iter()
            .map(|p| (p.point, p.origin, p.toward.clone()))
            .collect()
    }

    #[test]
    fn a_seam_across_a_sheet_gets_a_rail_on_each_side_and_ends_square_on_the_rim() {
        // Controls 1, 4 and 7 are the seam x = 10 of a sheet of 2 by 2 faces.
        let cage = sheet(2, 2);
        let result = bevel(&cage, &[[1, 4], [4, 7]], 2.0);
        assert_eq!(result.cage.points.len(), 15);
        // On the rim the new controls stand on the rim, inside on the edges that cross the seam.
        for (id, expected) in [
            (9, [8.0, 0.0, 0.0]),
            (10, [12.0, 0.0, 0.0]),
            (11, [8.0, 10.0, 0.0]),
            (12, [12.0, 10.0, 0.0]),
            (13, [12.0, 20.0, 0.0]),
            (14, [8.0, 20.0, 0.0]),
        ] {
            at(&result.cage, id, expected);
        }
        assert_eq!(
            result.cage.faces,
            [
                vec![0, 9, 11, 3],
                vec![10, 2, 5, 12],
                vec![3, 11, 14, 6],
                vec![12, 5, 8, 13],
                vec![1, 4, 11, 9],
                vec![4, 1, 10, 12],
                vec![4, 7, 14, 11],
                vec![7, 4, 12, 13],
            ]
        );
        assert_eq!(
            toward(&result),
            [
                (9, 1, vec![0]),
                (10, 1, vec![2]),
                (11, 4, vec![3]),
                (12, 4, vec![5]),
                (13, 7, vec![8]),
                (14, 7, vec![6]),
            ]
        );
        // The rim had 8 edges; each seam end adds two.
        assert_eq!(open_edges(&result.cage.faces), 12);
    }

    #[test]
    fn a_chain_that_ends_inside_the_cage_closes_in_a_point() {
        // One edge from the rim to the middle of the sheet: its two faces keep the middle control,
        // and one quad lies between it and the two new rim controls.
        let cage = sheet(2, 2);
        let result = bevel(&cage, &[[4, 1]], 2.0);
        assert_eq!(result.cage.points.len(), 11);
        at(&result.cage, 9, [8.0, 0.0, 0.0]);
        at(&result.cage, 10, [12.0, 0.0, 0.0]);
        assert_eq!(
            result.cage.faces,
            [
                vec![0, 9, 4, 3],
                vec![10, 2, 5, 4],
                vec![3, 4, 7, 6],
                vec![4, 5, 8, 7],
                vec![4, 9, 1, 10],
            ]
        );
        assert_eq!(open_edges(&result.cage.faces), 10);

        // Three edges inside a sheet of 5 by 2 faces, controls 7 to 10 on the line y = 10: both
        // ends close in a point, the middle edge gets a quad on each side.
        let cage = sheet(5, 2);
        let result = bevel(&cage, &[[7, 8], [8, 9], [9, 10]], 2.0);
        assert_eq!(result.cage.points.len(), 22);
        for (id, expected) in [
            (18, [20.0, 8.0, 0.0]),
            (19, [20.0, 12.0, 0.0]),
            (20, [30.0, 8.0, 0.0]),
            (21, [30.0, 12.0, 0.0]),
        ] {
            at(&result.cage, id, expected);
        }
        let mut faces = cage.1.clone();
        faces[1] = vec![1, 2, 18, 7];
        faces[2] = vec![2, 3, 20, 18];
        faces[3] = vec![3, 4, 10, 20];
        faces[6] = vec![7, 19, 14, 13];
        faces[7] = vec![19, 21, 15, 14];
        faces[8] = vec![21, 10, 16, 15];
        faces.extend([
            vec![7, 18, 8, 19],
            vec![8, 9, 21, 19],
            vec![9, 8, 18, 20],
            vec![10, 21, 9, 20],
        ]);
        assert_eq!(result.cage.faces, faces);
        assert_eq!(open_edges(&result.cage.faces), 14);
    }

    #[test]
    fn a_closed_loop_around_a_cube_face_miters_in_the_face_and_slides_down_the_sides() {
        // The four edges of the top face. In the top face the two beveled edges at a corner bound
        // one face, and its control moves between them, 1 mm from each. On the sides the control
        // slides down the vertical edge.
        let cage = cube();
        let result = bevel(&cage, &[[4, 5], [5, 6], [6, 7], [7, 4]], 1.0);
        assert_eq!(result.cage.points.len(), 16);
        for (id, expected) in [
            (8, [0.0, 0.0, 9.0]),
            (9, [1.0, 1.0, 10.0]),
            (10, [10.0, 0.0, 9.0]),
            (11, [9.0, 1.0, 10.0]),
            (12, [10.0, 10.0, 9.0]),
            (13, [9.0, 9.0, 10.0]),
            (14, [0.0, 10.0, 9.0]),
            (15, [1.0, 9.0, 10.0]),
        ] {
            at(&result.cage, id, expected);
        }
        assert_eq!(
            result.cage.faces,
            [
                vec![0, 3, 2, 1],
                vec![9, 11, 13, 15],
                vec![0, 1, 10, 8],
                vec![1, 2, 12, 10],
                vec![2, 3, 14, 12],
                vec![3, 0, 8, 14],
                vec![4, 5, 11, 9],
                vec![5, 4, 8, 10],
                vec![4, 7, 14, 8],
                vec![7, 4, 9, 15],
                vec![5, 6, 13, 11],
                vec![6, 5, 10, 12],
                vec![6, 7, 15, 13],
                vec![7, 6, 12, 14],
            ]
        );
        assert_eq!(open_edges(&result.cage.faces), 0);
        // A control in a single face took no edge; one on a vertical edge took that edge.
        assert_eq!(toward(&result)[..2], [(8, 4, vec![0]), (9, 4, vec![])]);
    }

    #[test]
    fn three_edges_that_meet_at_a_cube_corner_get_a_corner_of_three_quads() {
        // The three edges at the origin, with a band of 2 mm. Each of the three faces there gets
        // a control 2 mm from both of its edges, and each edge a control 2 mm from the corner.
        let cage = cube();
        let result = bevel(&cage, &[[0, 1], [0, 3], [0, 4]], 2.0);
        assert_eq!(result.cage.points.len(), 14);
        at(&result.cage, 8, [2.0, 0.0, 2.0]);
        at(&result.cage, 9, [2.0, 0.0, 0.0]);
        at(&result.cage, 10, [2.0, 2.0, 0.0]);
        at(&result.cage, 11, [0.0, 2.0, 0.0]);
        at(&result.cage, 12, [0.0, 2.0, 2.0]);
        at(&result.cage, 13, [0.0, 0.0, 2.0]);
        assert!(toward(&result)
            .iter()
            .all(|(_, origin, ends)| *origin == 0 && ends.is_empty()));
        // The far ends of the three edges are chain ends inside the cage: each edge is one quad
        // from its far end to the control on it. Three quads close the corner.
        assert_eq!(
            result.cage.faces,
            [
                vec![10, 3, 2, 1],
                vec![4, 5, 6, 7],
                vec![8, 1, 5, 4],
                vec![1, 2, 6, 5],
                vec![2, 3, 7, 6],
                vec![3, 12, 4, 7],
                vec![1, 8, 9, 10],
                vec![3, 10, 11, 12],
                vec![4, 12, 13, 8],
                vec![0, 9, 8, 13],
                vec![0, 11, 10, 9],
                vec![0, 13, 12, 11],
            ]
        );
        assert_eq!(open_edges(&result.cage.faces), 0);
    }

    #[test]
    fn every_edge_of_a_cube_gives_the_cube_with_a_loop_beside_every_face() {
        // All twelve edges with a band of 2 mm: the result has the controls of the cube cut by
        // the planes 2 mm inside each of its six faces, where those lie on the cube's surface.
        // That is the grid of 0, 2, 8 and 10 mm in x, y and z without its eight inner controls.
        let cage = cube();
        let edges = [
            [0, 1],
            [1, 2],
            [2, 3],
            [3, 0],
            [4, 5],
            [5, 6],
            [6, 7],
            [7, 4],
            [0, 4],
            [1, 5],
            [2, 6],
            [3, 7],
        ];
        let result = bevel(&cage, &edges, 2.0);
        // Per corner three controls in the faces and three on the edges; per edge two quads, per
        // corner three.
        assert_eq!(result.cage.points.len(), 8 + 8 * 6);
        assert_eq!(result.cage.faces.len(), 6 + 12 * 2 + 8 * 3);
        let grid = [0.0, 2.0, 8.0, 10.0];
        let inner = |value: f64| value == 2.0 || value == 8.0;
        let mut expected = Vec::new();
        for x in grid {
            for y in grid {
                for z in grid {
                    if !(inner(x) && inner(y) && inner(z)) {
                        expected.push([x, y, z]);
                    }
                }
            }
        }
        assert_eq!(expected.len(), 56);
        for place in expected {
            let found = result
                .cage
                .points
                .iter()
                .filter(|&&point| (point - Vec3::from_array(place)).length() < 1e-12)
                .count();
            assert_eq!(found, 1, "{place:?}");
        }
        // Every face lies in one face of the cube, and the cage is closed.
        for face in &result.cage.faces {
            let flat = (0..3).any(|axis| {
                [0.0, 10.0].iter().any(|&side| {
                    face.iter()
                        .all(|&id| (result.cage.points[id].to_array()[axis] - side).abs() < 1e-12)
                })
            });
            assert!(flat, "{face:?}");
        }
        assert_eq!(open_edges(&result.cage.faces), 0);
        // The cube's corners keep three edges, and every new control has four.
        let mut edges_at = vec![BTreeSet::new(); result.cage.points.len()];
        for face in &result.cage.faces {
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
                edges_at[a].insert(b);
                edges_at[b].insert(a);
            }
        }
        for (id, beside) in edges_at.iter().enumerate() {
            assert_eq!(beside.len(), if id < 8 { 3 } else { 4 }, "control {id}");
        }
        // The bands of two parallel edges of a face meet in its middle, and so do the controls
        // on an edge of 10 mm.
        assert_eq!(
            refusal(&cage, &edges, 5.0),
            Refusal::TooWide { limit: 4.999 }
        );
    }

    #[test]
    fn a_branch_gets_a_control_on_each_of_its_edges() {
        // The middle control 4 at (10, 10) of a sheet of 2 by 2 faces, with the edges to the
        // rim controls 1 (south), 3 (west) and 5 (east), and a band of 2 mm.
        let result = bevel(&sheet(2, 2), &[[1, 4], [3, 4], [4, 5]], 2.0);
        assert_eq!(result.cage.points.len(), 21);
        for (id, expected) in [
            (9, [8.0, 0.0, 0.0]),
            (10, [12.0, 0.0, 0.0]),
            (11, [0.0, 12.0, 0.0]),
            (12, [0.0, 8.0, 0.0]),
            // Between east and south, then on the south edge.
            (13, [12.0, 8.0, 0.0]),
            (14, [10.0, 8.0, 0.0]),
            // Between south and west, then on the west edge. The east edge runs on in line with
            // the west edge and never crosses it; the south edge's band crosses it at 2 mm.
            (15, [8.0, 8.0, 0.0]),
            (16, [8.0, 10.0, 0.0]),
            // North of the middle, on the edge to control 7, then on the east edge.
            (17, [10.0, 12.0, 0.0]),
            (18, [12.0, 10.0, 0.0]),
            (19, [20.0, 8.0, 0.0]),
            (20, [20.0, 12.0, 0.0]),
        ] {
            at(&result.cage, id, expected);
        }
        assert_eq!(
            toward(&result)[4..10],
            [
                (13, 4, vec![]),
                (14, 4, vec![]),
                (15, 4, vec![]),
                (16, 4, vec![]),
                (17, 4, vec![7]),
                (18, 4, vec![]),
            ]
        );
        assert_eq!(
            result.cage.faces,
            [
                vec![0, 9, 15, 12],
                vec![10, 2, 19, 13],
                vec![11, 17, 7, 6],
                vec![17, 20, 8, 7],
                vec![1, 14, 15, 9],
                vec![14, 1, 10, 13],
                vec![3, 16, 17, 11],
                vec![16, 3, 12, 15],
                vec![18, 5, 20, 17],
                vec![5, 18, 13, 19],
                vec![4, 14, 13, 18],
                vec![4, 16, 15, 14],
                vec![4, 18, 17, 16],
            ]
        );
        assert_eq!(open_edges(&result.cage.faces), 14);
    }

    #[test]
    fn the_width_is_measured_square_to_the_edge() {
        // The edge from the middle control (10, 10) to control 3 leans: 3 moves to (2, 4), so the
        // edge runs along (-0.8, -0.6). A width of 2 needs 2 / 0.8 = 2.5 mm along it.
        let mut cage = sheet(2, 2);
        cage.0[3] = Vec3::new(2.0, 4.0, 0.0);
        let result = bevel(&cage, &[[1, 4], [4, 7]], 2.0);
        at(&result.cage, 11, [8.0, 8.5, 0.0]);
        at(&result.cage, 12, [12.0, 10.0, 0.0]);

        // A chain that turns at the middle control, from control 1 to control 5. Inside the turn
        // one face holds both edges, and its control lies 2 mm from each. Outside, the control lies
        // between the two edges it takes, toward (-1, 1), again 2 mm from each beveled edge.
        let cage = sheet(2, 2);
        let result = bevel(&cage, &[[1, 4], [4, 5]], 2.0);
        assert_eq!((result.cage.points.len(), result.cage.faces.len()), (15, 8));
        assert_eq!(
            toward(&result),
            [
                (9, 1, vec![0]),
                (10, 1, vec![2]),
                (11, 4, vec![]),
                (12, 4, vec![3, 7]),
                (13, 5, vec![2]),
                (14, 5, vec![8]),
            ]
        );
        at(&result.cage, 11, [12.0, 8.0, 0.0]);
        at(&result.cage, 12, [8.0, 12.0, 0.0]);
        at(&result.cage, 13, [20.0, 8.0, 0.0]);
        at(&result.cage, 14, [20.0, 12.0, 0.0]);
        assert_eq!(open_edges(&result.cage.faces), 12);
    }

    #[test]
    fn a_control_follows_the_rim_or_goes_between_several_inner_edges() {
        // Three faces around control 0 at the origin, which lies on the straight rim from
        // control 7 at (-10, 0) to control 1 at (10, 0). The edge to control 3 at (0, 10) runs
        // from rim to rim. Left of it the edge to control 5 at (-6, 8) leaves control 0 too, but
        // the new control stays on the rim: 3 mm toward control 7.
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [-6.0, 18.0],
            [-6.0, 8.0],
            [-16.0, 8.0],
            [-10.0, 0.0],
        ];
        let cage = (
            points.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
            vec![vec![0, 1, 2, 3], vec![0, 3, 4, 5], vec![0, 5, 6, 7]],
        );
        let result = bevel(&cage, &[[0, 3]], 3.0);
        at(&result.cage, 8, [-3.0, 0.0, 0.0]);
        at(&result.cage, 9, [3.0, 0.0, 0.0]);
        at(&result.cage, 10, [3.0, 10.0, 0.0]);
        // The rim leaves control 3 toward control 4 along (-0.6, 0.8), at a sine of 0.6 to the
        // beveled edge: 5 mm along it are 3 mm beside the edge.
        at(&result.cage, 11, [-3.0, 14.0, 0.0]);
        assert_eq!(
            toward(&result),
            [
                (8, 0, vec![7, 5]),
                (9, 0, vec![1]),
                (10, 3, vec![2]),
                (11, 3, vec![4]),
            ]
        );
        assert_eq!(
            result.cage.faces,
            [
                vec![9, 1, 2, 10],
                vec![8, 11, 4, 5],
                vec![8, 5, 6, 7],
                vec![0, 3, 11, 8],
                vec![3, 0, 9, 10],
            ]
        );

        // The seam x = 10 of a sheet of 2 by 2 faces, whose upper right face is two triangles
        // that share the edge from the middle control 4 to the corner 8. Right of the seam
        // control 4 has two inner edges, along +x and along the diagonal: the new control goes
        // between them, at 22.5 degrees, and so far that it is 2 mm beside the seam:
        // (12, 10 + 2 tan 22.5), and tan 22.5 is sqrt 2 - 1.
        let mut cage = sheet(2, 2);
        cage.1[3] = vec![4, 5, 8];
        cage.1.push(vec![4, 8, 7]);
        let result = bevel(&cage, &[[1, 4], [4, 7]], 2.0);
        at(&result.cage, 11, [8.0, 10.0, 0.0]);
        at(
            &result.cage,
            12,
            [12.0, 10.0 + 2.0 * (2.0_f64.sqrt() - 1.0), 0.0],
        );
        at(&result.cage, 13, [12.0, 20.0, 0.0]);
        assert_eq!(toward(&result)[3], (12, 4, vec![8, 5]));
        assert_eq!(result.cage.faces[3], [12, 5, 8]);
        assert_eq!(result.cage.faces[4], [12, 8, 13]);
        assert_eq!(open_edges(&result.cage.faces), 12);
    }

    #[test]
    fn a_face_that_is_straight_or_turns_back_at_a_control_gets_its_control_inside() {
        // The two left faces of a sheet of 2 by 2 faces as one face of six sides, which runs
        // straight on at the middle control 4. The seam x = 10 with a band of 2 mm: left of it
        // control 4 has no edge to follow, and the new control stands square to the seam.
        let mut cage = sheet(2, 2);
        cage.1 = vec![vec![0, 1, 4, 7, 6, 3], vec![1, 2, 5, 4], vec![4, 5, 8, 7]];
        let result = bevel(&cage, &[[1, 4], [4, 7]], 2.0);
        for (id, expected) in [
            (9, [8.0, 0.0, 0.0]),
            (10, [12.0, 0.0, 0.0]),
            (11, [12.0, 10.0, 0.0]),
            (12, [8.0, 10.0, 0.0]),
            (13, [12.0, 20.0, 0.0]),
            (14, [8.0, 20.0, 0.0]),
        ] {
            at(&result.cage, id, expected);
        }
        assert_eq!(
            result.cage.faces,
            [
                vec![0, 9, 12, 14, 6, 3],
                vec![10, 2, 5, 11],
                vec![11, 5, 8, 13],
                vec![1, 4, 12, 9],
                vec![4, 1, 10, 11],
                vec![4, 7, 14, 12],
                vec![7, 4, 11, 13],
            ]
        );
        // Two faces that share the straight line 0-1-2 and nothing else: each has the two
        // beveled edges in one line at control 1, and gets its control 1 mm to its own side.
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [20.0, 0.0],
            [10.0, 10.0],
            [10.0, -10.0],
        ];
        let flat = (
            points.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
            vec![vec![0, 1, 2, 3], vec![2, 1, 0, 4]],
        );
        let result = bevel(&flat, &[[0, 1], [1, 2]], 1.0);
        for (id, expected) in [
            (5, [1.0, 1.0, 0.0]),
            (6, [1.0, -1.0, 0.0]),
            (7, [10.0, -1.0, 0.0]),
            (8, [10.0, 1.0, 0.0]),
            (9, [19.0, -1.0, 0.0]),
            (10, [19.0, 1.0, 0.0]),
        ] {
            at(&result.cage, id, expected);
        }
        assert_eq!(
            result.cage.faces,
            [
                vec![5, 8, 10, 3],
                vec![9, 7, 6, 4],
                vec![0, 1, 8, 5],
                vec![1, 0, 6, 7],
                vec![1, 2, 10, 8],
                vec![2, 1, 7, 9],
            ]
        );
        // All but the upper right face as one face of eight sides, which turns back around
        // control 4 by 270 degrees. The chain from control 5 over 4 to 7 turns there: the upper
        // right face gets its control at (12, 12), and the large face its own at (8, 8), on its
        // side of the turn.
        let mut cage = sheet(2, 2);
        cage.1 = vec![vec![0, 1, 2, 5, 4, 7, 6, 3], vec![4, 5, 8, 7]];
        let result = bevel(&cage, &[[4, 5], [4, 7]], 2.0);
        for (id, expected) in [
            (9, [12.0, 12.0, 0.0]),
            (10, [8.0, 8.0, 0.0]),
            (11, [20.0, 8.0, 0.0]),
            (12, [20.0, 12.0, 0.0]),
            (13, [12.0, 20.0, 0.0]),
            (14, [8.0, 20.0, 0.0]),
        ] {
            at(&result.cage, id, expected);
        }
        assert_eq!(
            result.cage.faces,
            [
                vec![0, 1, 2, 11, 10, 14, 6, 3],
                vec![9, 12, 8, 13],
                vec![4, 5, 12, 9],
                vec![5, 4, 10, 11],
                vec![4, 7, 14, 10],
                vec![7, 4, 9, 13],
            ]
        );
    }

    #[test]
    fn two_beveled_edges_from_a_rim_control_get_no_control_on_them() {
        // The three faces around control 0 on the rim (see the test above the last), with both
        // inner edges, to control 3 at (0, 10) and control 5 at (-6, 8), and a band of 2 mm.
        // Control 0 gets one control on the rim on each side and one in the face between the
        // two edges, 2 mm from both: (-2, 6). None stands on the edges themselves.
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [-6.0, 18.0],
            [-6.0, 8.0],
            [-16.0, 8.0],
            [-10.0, 0.0],
        ];
        let cage = (
            points.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
            vec![vec![0, 1, 2, 3], vec![0, 3, 4, 5], vec![0, 5, 6, 7]],
        );
        let result = bevel(&cage, &[[0, 3], [0, 5]], 2.0);
        assert_eq!(result.cage.points.len(), 15);
        // On the rim toward control 7, the edge to control 5 leaves at a sine of 0.8: 2.5 mm.
        at(&result.cage, 8, [-2.5, 0.0, 0.0]);
        at(&result.cage, 9, [-2.0, 6.0, 0.0]);
        at(&result.cage, 10, [2.0, 0.0, 0.0]);
        at(&result.cage, 11, [2.0, 10.0, 0.0]);
        // The rims at controls 3 and 5 leave the beveled edges at a sine of 0.6 and 0.8.
        at(&result.cage, 12, [-2.0, 10.0 + 8.0 / 3.0, 0.0]);
        at(&result.cage, 13, [-6.0, 8.0 + 10.0 / 3.0, 0.0]);
        at(&result.cage, 14, [-8.5, 8.0, 0.0]);
        assert_eq!(
            toward(&result),
            [
                (8, 0, vec![7]),
                (9, 0, vec![]),
                (10, 0, vec![1]),
                (11, 3, vec![2]),
                (12, 3, vec![4]),
                (13, 5, vec![4]),
                (14, 5, vec![6]),
            ]
        );
        assert_eq!(
            result.cage.faces,
            [
                vec![10, 1, 2, 11],
                vec![9, 12, 4, 13],
                vec![8, 14, 6, 7],
                vec![0, 3, 12, 9],
                vec![3, 0, 10, 11],
                vec![0, 5, 14, 8],
                vec![5, 0, 9, 13],
            ]
        );
    }

    #[test]
    fn a_band_that_does_not_fit_is_refused_with_the_width_that_does() {
        // The rails slide on edges of 10 mm, and a millionth of the edge has to remain.
        let cage = sheet(2, 2);
        let seam = [[1, 4], [4, 7]];
        assert_eq!(
            refusal(&cage, &seam, 10.0),
            Refusal::TooWide { limit: 9.999 }
        );
        at(&bevel(&cage, &seam, 9.999).cage, 9, [0.001, 0.0, 0.0]);
        // Two seams 10 mm apart share the faces between them: half of that each.
        let cage = sheet(3, 2);
        let seams = [[1, 5], [5, 9], [2, 6], [6, 10]];
        assert_eq!(
            refusal(&cage, &seams, 5.0),
            Refusal::TooWide { limit: 4.999 }
        );
        let result = bevel(&cage, &seams, 4.999);
        assert_eq!(result.cage.points.len(), 24);
        // Faces 10 um wide leave no width to name.
        let mut cage = sheet(2, 2);
        for id in [0, 3, 6] {
            cage.0[id].x = 9.9995;
        }
        assert_eq!(
            refusal(&cage, &seam, 0.001),
            Refusal::TooWide { limit: 0.0 }
        );
        // The two left faces as one face of six sides, with its corner at control 3 pulled in to
        // (9, 10), 1 mm from the seam's middle control. That control has no edge to follow in
        // this face, so its new control moves square to the seam, toward control 3, and may not
        // pass it. The rails on the rim have their 10 mm as before.
        let mut cage = sheet(2, 2);
        cage.1 = vec![vec![0, 1, 4, 7, 6, 3], vec![1, 2, 5, 4], vec![4, 5, 8, 7]];
        cage.0[3] = Vec3::new(9.0, 10.0, 0.0);
        assert_eq!(
            refusal(&cage, &seam, 2.0),
            Refusal::TooWide { limit: 0.999 }
        );
        at(&bevel(&cage, &seam, 0.999).cage, 12, [9.001, 10.0, 0.0]);

        // Two branches of three edges at 120 degrees, at (0, 0) and (10, 0), joined by the edge
        // between them; the other ends are on the rim. The band of an edge crosses its
        // neighbour 1 / sin 120 = 1.1547 times the width from the branch, and the edge between
        // the branches has such a crossing at both ends: 10 / (2 * 1.1547) = 4.3301 mm fit.
        // Every other edge has room for 10 / 1.1547 = 8.66 mm.
        let h = 5.0 * 3.0_f64.sqrt();
        let points = [
            [0.0, 0.0],
            [10.0, 0.0],
            [-5.0, h],
            [-5.0, -h],
            [15.0, h],
            [15.0, -h],
            [5.0, 2.0 * h],
            [5.0, -2.0 * h],
            [-10.0, 0.0],
            [20.0, 0.0],
        ];
        let cage = (
            points.map(|[x, y]| Vec3::new(x, y, 0.0)).to_vec(),
            vec![
                vec![0, 1, 4, 6, 2],
                vec![1, 0, 3, 7, 5],
                vec![0, 2, 8, 3],
                vec![1, 5, 9, 4],
            ],
        );
        let branches = [[0, 1], [0, 2], [0, 3], [1, 4], [1, 5]];
        assert_eq!(
            refusal(&cage, &branches, 4.4),
            Refusal::TooWide { limit: 4.33 }
        );
        let result = bevel(&cage, &branches, 4.33);
        // Six controls at each branch and two at each of the four rim ends.
        assert_eq!(result.cage.points.len(), 10 + 2 * 6 + 4 * 2);
        // The two controls on the edge between the branches, 4.33 * 1.1547 = 4.99985 mm from
        // their ends, have 0.0003 mm between them.
        let on_edge: Vec<_> = result.cage.points[10..]
            .iter()
            .filter(|point| point.y.abs() < 1e-9 && point.x > 0.0 && point.x < 10.0)
            .map(|point| point.x)
            .collect();
        assert_eq!(on_edge.len(), 2);
        let reach = 4.33 * 2.0 / 3.0_f64.sqrt();
        assert!((on_edge[0] - reach).abs() < 1e-9 && (on_edge[1] - (10.0 - reach)).abs() < 1e-9);
    }

    #[test]
    fn selections_that_cannot_be_beveled_are_refused_by_name() {
        let cage = sheet(4, 2);
        // Controls 6 to 8 are inner controls on the line y = 10; 0 and 1 are on the rim.
        assert_eq!(refusal(&cage, &[[1, 0]], 1.0), Refusal::OpenEdge([0, 1]));
        assert_eq!(refusal(&cage, &[[7, 6]], 1.0), Refusal::Lone([6, 7]));
        assert_eq!(refusal(&cage, &[[6, 7], [7, 8]], 1.0), Refusal::Stranded(7));
    }

    #[test]
    fn an_edge_that_runs_along_the_beveled_edge_gives_no_direction() {
        // The edge from the middle control (10, 10) to control 3 nearly follows the seam x = 10:
        // with control 3 at (9.98, 0) it leaves the seam at a sine of 0.002, and a band of 1 um
        // puts the new control 0.5 mm along it. At (9.995, 0) the sine is 0.0005, below the limit
        // of 0.001.
        let seam = [[1, 4], [4, 7]];
        let mut cage = sheet(2, 2);
        cage.0[3] = Vec3::new(9.98, 0.0, 0.0);
        let result = bevel(&cage, &seam, 0.001);
        assert!((result.cage.points[11] - Vec3::new(9.999, 9.5, 0.0)).length() < 1e-6);
        cage.0[3] = Vec3::new(9.995, 0.0, 0.0);
        assert_eq!(refusal(&cage, &seam, 0.001), Refusal::NoDirection(4));
        // An edge without length gives none either.
        cage.0[3] = cage.0[4];
        assert_eq!(refusal(&cage, &seam, 0.001), Refusal::NoDirection(4));
    }

    #[test]
    fn a_bevel_stays_within_the_cage_budget() {
        // A strip of one face in height, with controls every 5 mm so that 20000 of them stay
        // within 100000 mm: an edge across it adds two controls on each rim.
        let budget = "editable cage budget exceeded";
        let strip = |across: usize| {
            let (points, faces) = sheet(across, 1);
            let points: Vec<_> = points.into_iter().map(|point| point * 0.5).collect();
            (points, faces)
        };
        let full = strip(MAX_POINTS / 2 - 1);
        assert_eq!(full.0.len(), MAX_POINTS);
        assert_eq!(invalid(&full, &[[1, 1 + MAX_POINTS / 2]], 1.0), budget);
        let room = strip(MAX_POINTS / 2 - 3);
        assert_eq!(
            bevel(&room, &[[1, MAX_POINTS / 2 - 1]], 1.0)
                .cage
                .points
                .len(),
            MAX_POINTS
        );
        // A sheet of 173 by 173 faces has 29929 of the 30000 faces; a seam across it adds 346.
        let wide = sheet(173, 173);
        let seam: Vec<_> = (0..173).map(|j| [1 + j * 174, 1 + (j + 1) * 174]).collect();
        assert_eq!(invalid(&wide, &seam, 1.0), budget);
        // 36 of its edges from the rim inward: two faces each, but one for the last, which ends
        // in a point. That fills the budget, and one more edge does not fit.
        assert_eq!(bevel(&wide, &seam[..36], 1.0).cage.faces.len(), 29929 + 71);
        assert_eq!(MAX_FACES, 30000);
        assert_eq!(invalid(&wide, &seam[..37], 1.0), budget);
        // 33 edges of the seam (65 faces) with an arm to each side of one of its controls, one
        // from the rim (2 faces) and one that ends in a point (1): four edges meet there, and the
        // four faces of that corner do not fit.
        let mut cross = seam[..33].to_vec();
        let at = 1 + 10 * 174;
        cross.extend([[at - 1, at], [at, at + 1]]);
        assert_eq!(invalid(&wide, &cross, 1.0), budget);
    }

    #[test]
    fn malformed_requests_are_errors_and_never_panic() {
        let cage = sheet(2, 2);
        let seam = [[1, 4]];
        for width in [0.0, 0.000_9, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                invalid(&cage, &seam, width),
                "bevel width must be at least 0.001 mm"
            );
        }
        for edges in [&[][..], &[[1, 4], [4, 1]], &[[0, 4]], &[[4, 4]], &[[4, 99]]] {
            assert_eq!(invalid(&cage, edges, 1.0), EDGES);
        }
        let mut far = sheet(2, 2);
        far.0[8].x = f64::NAN;
        assert_eq!(
            invalid(&far, &seam, 1.0),
            "bevel requires finite cage coordinates within 100000 mm"
        );
        for faces in [
            // A face with two sides, a control named twice, a missing control, two faces with the
            // same direction along an edge.
            vec![vec![0, 1]],
            vec![vec![0, 1, 4, 1]],
            vec![vec![0, 1, 4, 9]],
            vec![vec![0, 1, 4, 3], vec![1, 4, 5, 2]],
        ] {
            assert_eq!(invalid(&(cage.0.clone(), faces), &seam, 1.0), MANIFOLD);
        }
        // Two fans that touch at control 4 only.
        let bowtie = (
            cage.0.clone(),
            vec![cage.1[0].clone(), cage.1[3].clone(), vec![4, 3, 6, 7]],
        );
        assert_eq!(invalid(&bowtie, &[[4, 3]], 1.0), MANIFOLD);
        // Two cubes that touch at one corner only: control 6 of the first is control 0 of the
        // second, whose other controls are 8 to 14.
        let (mut points, mut faces) = cube();
        let renamed = |id: usize| if id == 0 { 6 } else { id + 7 };
        let (others, second) = cube();
        points.extend(
            others[1..]
                .iter()
                .map(|&point| point + Vec3::new(10.0, 10.0, 10.0)),
        );
        faces.extend(
            second
                .iter()
                .map(|face| face.iter().map(|&id| renamed(id)).collect()),
        );
        assert_eq!(invalid(&(points, faces), &[[6, 7]], 1.0), MANIFOLD);
        assert_eq!(
            invalid(&(Vec::new(), Vec::new()), &seam, 1.0),
            "editable cage budget exceeded"
        );
    }
}
