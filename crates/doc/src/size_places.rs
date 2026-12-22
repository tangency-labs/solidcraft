//! A size that varies between places, as a feature saves it: Surface Extend's distance along an
//! edge (tangency-labs/solidcraft#34041) and Thicken's thickness across a sheet (#34045). A command
//! takes it as `{"sizes": [{"at": [x, y, z], "size": length}, …]}` (the engine's `schema::sizes`).
//!
//! The first place's size is the feature's own (its `distance`, its `thickness`), so that each
//! size is one input, and an older build, which reads that one alone, has a size to build by. A
//! list holds the other places: a tool that comes to build a size between three or more needs no
//! other form.

use cad_geom::constraint::values::distinct_points;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use crate::{Expr, Position};

/// Where a feature's own size is, and the places where it is another; it changes evenly between.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct SizePlaces {
    /// Where the feature's own size is.
    pub at: Position,
    /// The other places, in the order they were given; one or more.
    pub then: Vec<SizePlace>,
}

/// A place, and the size there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct SizePlace {
    pub at: Position,
    #[walk(length = "Size at next place")]
    pub size: Expr,
}

/// Two places this near (mm) are one.
const ONE_PLACE: f64 = solidcraft_geom::LINEAR_TOL;

impl SizePlaces {
    /// What a feature saves of the places a command was given: its own size, the first one's, and
    /// the places with the other sizes. `None` where no place was given.
    pub fn of_given(given: Vec<(Vec3, Expr)>) -> Option<(Expr, SizePlaces)> {
        let mut given = given.into_iter();
        let (at, own) = given.next()?;
        let then = given.map(|(at, size)| SizePlace { at: Position(at), size }).collect();
        Some((own, SizePlaces { at: Position(at), then }))
    }

    /// Whether every place has the size written at the first, `own`. A tool that takes places
    /// anywhere can then save that size alone; one that checks where they are keeps them, so that
    /// a place that is off is refused whatever its size.
    pub fn all_one_size(&self, own: &Expr) -> bool {
        self.then.iter().all(|place| place.size == *own)
    }

    /// Move every place by `m`, for a feature that keeps them in a frame other than the one its
    /// component's geometry is in.
    pub fn move_by(&mut self, m: &crate::Mat) {
        for at in std::iter::once(&mut self.at).chain(self.then.iter_mut().map(|place| &mut place.at)) {
            at.0 = crate::apply_point(m, at.0);
        }
    }

    /// The points of all the places, the first one's first.
    pub fn points(&self) -> Vec<Vec3> {
        std::iter::once(&self.at).chain(self.then.iter().map(|place| &place.at)).map(|at| at.0).collect()
    }

    /// The two places and the size at the second, for a tool that builds a size between two
    /// ([`places_problem`]; `places` says where they go); `Err` with why there aren't two.
    pub(crate) fn two(&self, places: &str) -> Result<([Vec3; 2], &Expr), String> {
        // refused by their count before their points are gathered: a file may hold any number
        match self.then.as_slice() {
            [next] => match places_problem(&[self.at.0, next.at.0], places) {
                Some(problem) => Err(problem),
                None => Ok(([self.at.0, next.at.0], &next.size)),
            },
            then => Err(count_problem(then.len().saturating_add(1), places)),
        }
    }
}

/// Why a tool that builds a size between two places can't take these; `None` where it can.
/// `places` says where the two go ("one at each end of the edge").
pub fn places_problem(points: &[Vec3], places: &str) -> Option<String> {
    match points {
        [a, b] if !distinct_points(*a, *b, ONE_PLACE) => Some(format!("both sizes are at {a}: give two different places, {places}")),
        [_, _] => None,
        points => Some(count_problem(points.len(), places)),
    }
}

fn count_problem(count: usize, places: &str) -> String {
    if count < 2 {
        format!("a size that varies needs two places, {places}; a size that is the same everywhere is given on its own, without `sizes`")
    } else {
        format!("not supported yet: a size that varies between {count} places; give two, {places}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64) -> Vec3 {
        Vec3::new(x, 0.0, 0.0)
    }

    /// The first place's size is the feature's own and the others follow in the order given; one
    /// size at every place keeps its places, and is told apart.
    #[test]
    fn the_first_places_size_is_the_features_own() {
        let given = |sizes: &[&str]| sizes.iter().zip([0.0, 20.0, 40.0]).map(|(size, x)| (at(x), Expr::new(*size))).collect::<Vec<_>>();
        let (own, places) = SizePlaces::of_given(given(&["1", "w", "1"])).unwrap();
        assert_eq!((own.as_str(), places.points()), ("1", vec![at(0.0), at(20.0), at(40.0)]));
        assert!(!places.all_one_size(&own));
        assert_eq!(places.then.iter().map(|p| p.size.as_str()).collect::<Vec<_>>(), ["w", "1"]);
        let (own, places) = SizePlaces::of_given(given(&["5", "5"])).unwrap();
        assert!(places.all_one_size(&own));
        assert_eq!((own.as_str(), places.points()), ("5", vec![at(0.0), at(20.0)]));
        assert_eq!(SizePlaces::of_given(Vec::new()), None);
    }

    /// Two different places are taken as they are; one place, one point given twice (also within
    /// a millionth of a millimetre) and three places are refused, each saying what to give.
    #[test]
    fn a_size_is_read_between_two_different_places() {
        let places = |points: &[f64]| SizePlaces {
            at: Position(at(points[0])),
            then: points[1..].iter().map(|x| SizePlace { at: Position(at(*x)), size: Expr::new("3") }).collect(),
        };
        let ends = "one at each end";
        assert_eq!(places(&[0.0, 20.0]).two(ends).unwrap(), ([at(0.0), at(20.0)], &Expr::new("3")));
        for (points, says) in [
            (&[0.0][..], "needs two places, one at each end"),
            (&[4.0, 4.0], "both sizes are at [4, 0, 0]: give two different places"),
            (&[4.0, 4.0 + 5e-7], "both sizes are at"),
            (&[0.0, 10.0, 20.0], "not supported yet: a size that varies between 3 places; give two, one at each end"),
        ] {
            let e = places(points).two(ends).unwrap_err();
            assert!(e.contains(says), "{points:?}: {e}");
        }
    }
}
