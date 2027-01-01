//! Places for labels in two columns beside a part, each on the side its leader ends nearer to and
//! none on top of another.

use cad_values::Vec2;

/// How the columns stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    /// How far the columns are from the part.
    pub gap: f64,
    /// How wide a label is: the left column stands this much further out.
    pub width: f64,
    /// How far apart two labels in a column are, at least.
    pub step: f64,
}

/// The box `points` lie in, as [`label_columns`] takes it. `None` without points.
#[must_use]
pub fn reach(points: impl IntoIterator<Item = Vec2>) -> Option<(Vec2, Vec2)> {
    points
        .into_iter()
        .map(|p| (p, p))
        .reduce(|(low, high), (p, _)| {
            (
                Vec2::new(low.x.min(p.x), low.y.min(p.y)),
                Vec2::new(high.x.max(p.x), high.y.max(p.y)),
            )
        })
}

/// Where the lower left corner of each label goes whose leader ends at `anchors`, beside the part
/// that fills the box from `low` to `high`. Each stands as high as its leader ends, moved up past
/// the one below it where they would touch. The answer is in the order of `anchors`.
#[must_use]
pub fn label_columns(anchors: &[Vec2], (low, high): (Vec2, Vec2), columns: Columns) -> Vec<Vec2> {
    let middle = low.x.midpoint(high.x);
    let mut out = vec![Vec2::new(0.0, 0.0); anchors.len()];
    for right in [false, true] {
        let mut side: Vec<(usize, Vec2)> = anchors
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, a)| (a.x >= middle) == right)
            .collect();
        side.sort_by(|(i, a), (j, b)| a.y.total_cmp(&b.y).then(i.cmp(j)));
        let x = if right {
            high.x + columns.gap
        } else {
            low.x - columns.gap - columns.width
        };
        let mut free = f64::NEG_INFINITY;
        for (i, a) in side {
            let y = a.y.max(free);
            free = y + columns.step;
            if let Some(place) = out.get_mut(i) {
                *place = Vec2::new(x, y);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_stand_beside_the_part_and_never_on_each_other() {
        let columns = Columns {
            gap: 10.0,
            width: 30.0,
            step: 9.0,
        };
        let part = (Vec2::new(0.0, 0.0), Vec2::new(80.0, 40.0));
        let anchors = [
            Vec2::new(70.0, 20.0),
            Vec2::new(10.0, 5.0),
            Vec2::new(60.0, 18.0),
            Vec2::new(60.0, 40.0),
            Vec2::new(70.0, 20.0),
        ];
        let places = label_columns(&anchors, part, columns);
        let at = |x: f64, y: f64| Vec2::new(x, y);
        assert_eq!(
            places,
            [
                at(90.0, 27.0),
                at(-40.0, 5.0),
                at(90.0, 18.0),
                at(90.0, 45.0),
                at(90.0, 36.0)
            ]
        );
        assert!(label_columns(&[], part, columns).is_empty());
        assert_eq!(reach(anchors), Some((at(10.0, 5.0), at(70.0, 40.0))));
        assert_eq!(reach([]), None);
    }
}
