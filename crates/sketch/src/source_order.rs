//! The order in which a spline of another sketch runs through its points, by their ids.
//!
//! Reversing a spline turns the order of its points round and keeps their ids. Whatever moves,
//! turns, mirrors or reshapes it keeps both, and so do a point more and a point less for the others.
//! So a piece cut from a projection of it ([`crate::cut_piece`]) keeps the order its share of the
//! length was taken in, and that tells whether the spline was reversed since, whatever else was done
//! to it meanwhile. The projection itself can't tell: its points have ids of their own.

use std::collections::BTreeMap;

use cad_values::Vec2;
use serde::{Deserialize, Serialize};

use crate::link::near_point;
use crate::model::{CurveKind, Sketch};

/// The ids of the points of a spline or conic, in the order it runs through them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceOrder {
    /// None for a drawn 3D curve, which nothing reverses. A closed spline by fit points has its first
    /// point again at the end, one by control points doesn't.
    pub points: Vec<String>,
    /// It ends where it starts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// [`Sketch::replaced`] of each sketch from the one that is projected to the one the curve is
    /// drawn in. With other numbers the same ids are other points.
    #[serde(default)]
    pub replaced: Vec<u32>,
}

/// What a piece keeps of its source ([`crate::Curve::cut_order`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutOrder {
    pub source: SourceOrder,
    /// Where the projection started and ended then, a closed one at its last point before the start.
    /// A release that doesn't know this record can keep it and store the projection again, from the
    /// source as that is by then. The ends are elsewhere if it was reversed, and the record says
    /// nothing any more.
    pub ends: [Vec2; 2],
}

/// The orders that the projections of a sketch were read in, by link: whoever updates a link says
/// so first ([`Sketch::note_source_order`]). Read from the design, not a part of the sketch, so two
/// sketches compare equal whatever they are.
#[derive(Clone, Debug, Default)]
pub struct SourceOrders(pub(crate) BTreeMap<String, SourceOrder>);

impl PartialEq for SourceOrders {
    fn eq(&self, _: &SourceOrders) -> bool {
        true
    }
}

impl SourceOrder {
    /// Its points, each once.
    pub(crate) fn once(&self) -> &[String] {
        match self.points.as_slice() {
            [first, between @ .., last] if first == last => self.points.get(..=between.len()).unwrap_or(&[]),
            all => all,
        }
    }

    /// Closed, it starts at its first point. One by control points starts between some of them.
    pub(crate) fn starts_at_a_point(&self) -> bool {
        self.points.len() > 1 && self.points.first() == self.points.last()
    }

    /// Whether the curve runs the other way in the order `now`. Where an open one has both ends still,
    /// they tell, and otherwise most of the points that both orders have. `None` where they don't tell,
    /// or the ids are those of other points.
    pub fn turned_to(&self, now: &SourceOrder) -> Option<bool> {
        if self.replaced != now.replaced {
            return None;
        }
        if self.points.is_empty() && now.points.is_empty() {
            return Some(false);
        }
        let (was, is) = (self.once(), now.once());
        let places: BTreeMap<&str, usize> = is.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        let place = |id: &String| places.get(id.as_str()).copied();
        let mut order: Vec<usize> = was.iter().filter_map(place).collect();
        if now.closed {
            // From the same point round.
            let (first, rest) = order.split_first()?;
            order = rest.iter().map(|i| (i + is.len() - first) % is.len()).collect();
        } else if let (Some(a), Some(b)) = (was.first().and_then(place), was.last().and_then(place)) {
            return (a != b).then_some(a > b);
        }
        let pairs = order.iter().enumerate().flat_map(|(k, a)| order.iter().skip(k + 1).map(move |b| a < b));
        let (kept, turned) = pairs.fold((0_usize, 0_usize), |(kept, turned), onward| if onward { (kept + 1, turned) } else { (kept, turned + 1) });
        (kept != turned).then_some(turned > kept)
    }
}

impl Sketch {
    /// The order of the points of curve or 3D curve `curve`, which is drawn in this sketch. `None` for
    /// a projected one, and for a curve that is no spline and no conic. `replaced` is left empty.
    pub fn point_order(&self, curve: &str) -> Option<SourceOrder> {
        let Some(ci) = self.curve_index(curve) else {
            return self.wires.get(self.wire_index(curve)?)?.link.is_none().then(SourceOrder::default);
        };
        let curve = self.curves.get(ci).filter(|c| c.link.is_none())?;
        let (points, closed) = match &curve.kind {
            CurveKind::Spline { pts, periodic, .. } => (pts.clone(), *periodic || pts.first() == pts.last()),
            CurveKind::Conic { a, b, .. } => (vec![*a, *b], false),
            _ => return None,
        };
        let points = points.into_iter().map(|p| self.points.get(p).map(|p| p.id.clone())).collect::<Option<_>>()?;
        Some(SourceOrder { points, closed, replaced: Vec::new() })
    }

    /// Say in which order the source of link `id` runs through its points, before an update of the
    /// link reads it: `None` for a source that isn't a curve of another sketch.
    pub fn note_source_order(&mut self, id: &str, order: Option<SourceOrder>) {
        match order {
            Some(order) => drop(self.source_orders.0.insert(id.into(), order)),
            None => drop(self.source_orders.0.remove(id)),
        }
    }

    /// Forget the orders of all links ([`Sketch::note_source_order`]).
    pub fn forget_source_orders(&mut self) {
        self.source_orders.0.clear();
    }

    /// The order that the projected curve `source` was read in, by a piece cut from it. `None` where
    /// that is not known, or the curve is no longer the one it was then ([`CutOrder::ends`]).
    pub(crate) fn order_of_pieces(&self, source: usize) -> Option<&SourceOrder> {
        let [a, b] = self.copy_ends(source)?;
        let of_source = self.cut_splines().into_iter().filter(|(_, s)| *s == source);
        of_source.filter_map(|(ci, _)| self.curves.get(ci)?.cut_order.as_ref()).find_map(|order| {
            let [c, d] = order.ends;
            (near_point(a, c) && near_point(b, d)).then_some(&order.source)
        })
    }

    /// Keep with piece `ci` that its source, as it is in this sketch, was read in `order`.
    pub(crate) fn set_cut_order(&mut self, ci: usize, order: Option<SourceOrder>) {
        let ends = self.cut_spline_source(ci).and_then(|source| self.copy_ends(source));
        let order = order.zip(ends).map(|(source, ends)| CutOrder { source, ends });
        // Writing copies the curves where a snapshot shares them, so only what changed is written.
        if self.curves.get(ci).is_some_and(|c| c.cut_order != order)
            && let Some(c) = self.curves.get_mut(ci)
        {
            c.cut_order = order;
        }
    }

    /// Where the points of curve `ci` start and end, a closed one at the last that isn't its start.
    fn copy_ends(&self, ci: usize) -> Option<[Vec2; 2]> {
        let points = match &self.curves.get(ci)?.kind {
            CurveKind::Spline { pts, .. } => pts.clone(),
            CurveKind::Conic { a, b, .. } => vec![*a, *b],
            _ => return None,
        };
        let first = self.point(*points.first()?)?;
        let last = points.iter().rev().filter_map(|p| self.point(*p)).find(|p| !near_point(*p, first))?;
        Some([first, last])
    }
}
