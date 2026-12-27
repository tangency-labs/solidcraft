//! The directions a body's caps face, and its outline along each, read when a pair first needs it.
//!
//! Two flat parts are compared along one direction: of those both can be read along, the first in the
//! order of the first part's outlines ([`Rank`], then the order of the body's faces), then in the order of
//! the second's. An outline's place in that order is only known once it is read, but the least it can be is
//! known before ([`Direction::least`]). So a direction is left unread where the other part has none parallel to
//! it, or where the least it can be comes after an outline that is read. Neither can change which two are
//! compared ([`matched`]).
use std::sync::{Mutex, OnceLock};

use solidcraft_kernel::{Body, FaceSurface, face_surface};
use solidcraft_math::Rigid3;
use solidcraft_math::prelude::*;

use cad_values::Vec3;

use crate::{Caps, MAX_AXES, MAX_FACES, Outline, Trace, caps_along, least_rank, outline_along, parallel, traces};

/// Where an outline comes among those of its body: whether holes pass across it, and its layers. Those that
/// are the part all the way through come before those with holes across them, then those of fewest layers.
pub(crate) type Rank = (bool, usize);

/// The directions the caps of a body face, in the order of its faces, less those along which its faces
/// alone tell that it is no flat part, and its outline along each. None for a body that is not read.
/// Nothing in it but what is read of the body, in whatever order.
pub struct Directions {
    surfaces: Vec<Option<FaceSurface>>,
    each: Vec<Direction>,
}

struct Direction {
    caps: Caps,
    /// The least its rank can be, found from its walls ([`least_rank`]); `None`: it is not read.
    least: OnceLock<Option<Rank>>,
    /// The traces that was found from, for the reading of the outline to take.
    traces: Mutex<Option<Vec<Trace>>>,
    outline: OnceLock<Option<Outline>>,
}

impl Directions {
    pub fn of(body: &Body) -> Self {
        let faces = body.face_count();
        if body.is_mesh() || faces > MAX_FACES || body.is_surface() {
            return Self { surfaces: Vec::new(), each: Vec::new() };
        }
        // A face with no analytic surface can only be a wall swept from a spline (`curves::wall_curve`).
        let surfaces: Vec<Option<FaceSurface>> = (0..faces).map(|f| face_surface(body, f)).collect();
        let mut axes: Vec<Vec3> = Vec::new();
        for surface in surfaces.iter().flatten() {
            if let FaceSurface::Plane { normal, .. } = surface
                && axes.len() < MAX_AXES
                && !axes.iter().any(|a| parallel(*a, normal.vec()))
            {
                axes.push(normal.vec());
            }
        }
        let new = |caps| Direction { caps, least: OnceLock::new(), traces: Mutex::default(), outline: OnceLock::new() };
        let each = axes.into_iter().filter_map(|n| caps_along(&surfaces, n, body.size())).map(new).collect();
        Self { surfaces, each }
    }

    /// Along how many of its directions the body has been read, those it was found to have no outline
    /// along with them.
    pub fn read(&self) -> usize {
        self.each.iter().filter(|d| d.outline.get().is_some()).count()
    }

    /// What was read, in the order of an outline's place among its body's ([`Rank`]).
    #[cfg(test)]
    pub(crate) fn into_read(self) -> Vec<Outline> {
        let mut read: Vec<Outline> = self.each.into_iter().filter_map(|d| d.outline.into_inner().flatten()).collect();
        read.sort_by_key(Outline::rank);
        read
    }
}

/// A body with its directions ([`Directions::of`] that body).
#[derive(Clone, Copy)]
pub struct Part<'a> {
    pub body: &'a Body,
    pub directions: &'a Directions,
}

impl<'a> Part<'a> {
    /// Its outline along direction `i`, read if it is not yet; `None` where it has none.
    pub(crate) fn outline(self, i: usize) -> Option<&'a Outline> {
        let Directions { surfaces, each } = self.directions;
        let direction = each.get(i)?;
        let read = || {
            let known = direction.traces.lock().ok().and_then(|mut t| t.take());
            outline_along(self.body, surfaces, &direction.caps, known)
        };
        direction.outline.get_or_init(read).as_ref()
    }

    /// Its outlines along all its directions, read where they are not yet, in the order of its faces.
    pub fn outlines(self) -> impl Iterator<Item = &'a Outline> {
        (0..self.directions.each.len()).filter_map(move |i| self.outline(i))
    }

    /// Of each direction, the least the rank of its outline can be, told before it is read, and that rank.
    #[cfg(test)]
    pub(crate) fn least_and_ranks(self) -> Vec<(Option<Rank>, Option<Rank>)> {
        let each = 0..self.directions.each.len();
        each.map(|i| {
            self.find_least(i);
            let least = self.directions.each.get(i).and_then(Direction::least);
            (least, self.outline(i).map(Outline::rank))
        })
        .collect()
    }

    /// Finds the least the rank of its outline along direction `i` can be, where that is not yet known.
    fn find_least(self, i: usize) {
        let Directions { surfaces, each } = self.directions;
        let Some(direction) = each.get(i) else { return };
        direction.least.get_or_init(|| {
            let found = traces(self.body, surfaces, &direction.caps.plane)?;
            let least = least_rank(surfaces, &direction.caps, &found, self.body.size());
            if let Ok(mut kept) = direction.traces.lock() {
                *kept = Some(found);
            }
            Some(least)
        });
    }
}

impl Direction {
    /// The least the rank of its outline can be by what is known of it: its rank where it is read. `None`
    /// where it is known to have no outline.
    fn least(&self) -> Option<Rank> {
        match (self.outline.get(), self.least.get()) {
            (Some(read), _) => read.as_ref().map(Outline::rank),
            (None, Some(least)) => *least,
            (None, None) => Some((false, 1)),
        }
    }

    fn is_read(&self) -> bool {
        self.outline.get().is_some()
    }

    fn is_least_found(&self) -> bool {
        self.is_read() || self.least.get().is_some()
    }
}

/// Something of a body to be read before two can be compared: its outline along one direction, or the
/// least the rank of that can be.
pub(crate) struct Reading<'a> {
    part: Part<'a>,
    along: usize,
    outline: bool,
}

impl Reading<'_> {
    pub(crate) fn read(&self) {
        if self.outline {
            self.part.outline(self.along);
        } else {
            self.part.find_least(self.along);
        }
    }
}

/// The two directions two parts are compared along.
pub(crate) enum Matched<'a> {
    Along(usize, usize),
    /// They are compared along none.
    Nowhere,
    /// Not known before all of these are read.
    Unread(Vec<Reading<'a>>),
}

/// The directions of `a` and `b`, placed by `at_a` and `at_b`, that the two are compared along: of the pairs
/// parallel there that both parts have an outline along, the first by the rank of `a`'s, its place, the rank
/// of `b`'s and its place. Told as soon as the first by the least each can be is read: any other comes after
/// the least it can be, and so after that one.
pub(crate) fn matched<'a>(a: Part<'a>, at_a: &Rigid3, b: Part<'a>, at_b: &Rigid3) -> Matched<'a> {
    let (mut first, mut others) = (None, false);
    for (ia, da) in a.directions.each.iter().enumerate() {
        let Some(ra) = da.least() else { continue };
        let n = at_a.vector(da.caps.plane.normal());
        for (ib, db) in b.directions.each.iter().enumerate() {
            let Some(rb) = db.least() else { continue };
            if !parallel(n, at_b.vector(db.caps.plane.normal())) {
                continue;
            }
            let this = (ra, ia, rb, ib);
            others |= first.is_some();
            if first.is_none_or(|first| this < first) {
                first = Some(this);
            }
        }
    }
    let Some((_, ia, _, ib)) = first else { return Matched::Nowhere };
    let (Some(da), Some(db)) = (a.directions.each.get(ia), b.directions.each.get(ib)) else { return Matched::Nowhere };
    if da.is_read() && db.is_read() {
        return Matched::Along(ia, ib);
    }
    let both = [(a, ia, da), (b, ib, db)];
    let needs = |outline: bool| -> Vec<Reading> {
        let left = both.iter().filter(|(.., d)| !(if outline { d.is_read() } else { d.is_least_found() }));
        left.map(|(part, along, _)| Reading { part: *part, along: *along, outline }).collect()
    };
    // With others to choose from, the least the ranks can be comes first: that may put another before it.
    let mut unread = if others { needs(false) } else { Vec::new() };
    if unread.is_empty() {
        unread = needs(true);
        // What passes across a part may not be the wall of a hole, which leaves it no outline: the one of
        // fewer faces is read first then, and the other only where that has one.
        if others && both.iter().any(|(.., d)| !d.caps.across.is_empty()) {
            unread.sort_by_key(|r| r.part.directions.surfaces.len());
            unread.truncate(1);
        }
    }
    Matched::Unread(unread)
}
