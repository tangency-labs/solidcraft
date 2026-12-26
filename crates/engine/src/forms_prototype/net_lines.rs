//! Whole rows, columns and regions of an edited face's control net, picked from some of its points
//! (Edit Face in Form mode), and the same picks as `surface.edit_face` takes them.
use super::EditFaceSource;
use std::collections::BTreeSet;

/// The two ways the net's lines run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetLine {
    /// A row: every point of one u index.
    Row,
    /// A column: every point of one v index.
    Column,
}

/// Points of a control net, by their u and v index, as a move names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetPick {
    Point([usize; 2]),
    Row(usize),
    Column(usize),
    /// Every point between two corners, both included.
    Region([[usize; 2]; 2]),
}

impl NetPick {
    /// The points picked on a net of `count` points along u and v; `None` where the pick reaches
    /// outside it. A line or a region takes the points tied to its own (a closed face's seam) with
    /// it. A single point is that point alone, wherever it is: the edit itself checks it.
    pub(crate) fn points(self, [rows, cols]: [usize; 2], ties: &[Vec<[usize; 2]>]) -> Option<BTreeSet<[usize; 2]>> {
        let ([i0, j0], [i1, j1]) = match self {
            Self::Point(at) => return Some(BTreeSet::from([at])),
            Self::Row(i) => ([i, 0], [i, cols.checked_sub(1)?]),
            Self::Column(j) => ([0, j], [rows.checked_sub(1)?, j]),
            Self::Region([[a, b], [c, d]]) => ([a.min(c), b.min(d)], [a.max(c), b.max(d)]),
        };
        if i1 >= rows || j1 >= cols {
            return None;
        }
        let mut out: BTreeSet<[usize; 2]> = (i0..=i1).flat_map(|i| (j0..=j1).map(move |j| [i, j])).collect();
        for tied in ties.iter().filter(|tied| tied.iter().any(|at| (i0..=i1).contains(&at[0]) && (j0..=j1).contains(&at[1]))) {
            out.extend(tied.iter().copied());
        }
        Some(out)
    }
}

/// After how many of `count` lines the net repeats (`same(a, b)`: lines `a` and `b` are one line of
/// points): `count` for a net open that way, less for a closed one.
fn period(count: usize, same: impl Fn(usize, usize) -> bool) -> usize {
    (1..count).find(|p| (0..count - p).all(|k| same(k, k + p))).unwrap_or(count)
}

/// The indices from the first to the last of `used`; round a closed net of `period` lines, the
/// shorter way round that holds them all.
fn span(used: &BTreeSet<usize>, period: usize, closed: bool) -> BTreeSet<usize> {
    let (Some(&first), Some(&last)) = (used.first(), used.last()) else { return BTreeSet::new() };
    if !closed {
        return (first..=last).collect();
    }
    // What is left out is the widest gap between two neighbours, the way round the end included.
    let mut widest = (first + period - last, last, first);
    for (&a, &b) in used.iter().zip(used.iter().skip(1)) {
        if b - a > widest.0 {
            widest = (b - a, a, b);
        }
    }
    let (gap, _, from) = widest;
    (0..=period - gap).map(|k| (from + k) % period).collect()
}

impl EditFaceSource {
    fn cage_point(&self, i: usize, j: usize) -> Option<usize> {
        self.point_of.get(i.checked_mul(self.count[1])?.checked_add(j)?).copied()
    }

    /// After how many rows and columns the net repeats.
    fn periods(&self) -> [usize; 2] {
        let [rows, cols] = self.count;
        [
            period(rows, |a, b| (0..cols).all(|j| self.cage_point(a, j) == self.cage_point(b, j))),
            period(cols, |a, b| (0..rows).all(|i| self.cage_point(i, a) == self.cage_point(i, b))),
        ]
    }

    /// The rows and the columns `ids` (cage points) lie on, each line of a closed net once.
    fn lines_of(&self, ids: &BTreeSet<usize>, [rows, cols]: [usize; 2]) -> [BTreeSet<usize>; 2] {
        let mut out = [BTreeSet::new(), BTreeSet::new()];
        for i in 0..rows {
            for j in 0..cols {
                if self.cage_point(i, j).is_some_and(|id| ids.contains(&id)) {
                    out[0].insert(i);
                    out[1].insert(j);
                }
            }
        }
        out
    }

    fn cage_points(&self, rows: &BTreeSet<usize>, cols: &BTreeSet<usize>) -> BTreeSet<usize> {
        rows.iter().flat_map(|&i| cols.iter().filter_map(move |&j| self.cage_point(i, j))).collect()
    }

    /// Every cage point on the rows (or columns) that `ids` lie on.
    pub fn whole_lines(&self, ids: &BTreeSet<usize>, line: NetLine) -> BTreeSet<usize> {
        let [rows, cols] = self.periods();
        let [used_rows, used_cols] = self.lines_of(ids, [rows, cols]);
        match line {
            NetLine::Row => self.cage_points(&used_rows, &(0..cols).collect()),
            NetLine::Column => self.cage_points(&(0..rows).collect(), &used_cols),
        }
    }

    /// Every cage point of the smallest block of the net that holds `ids`; on a closed face the
    /// shorter way round.
    pub fn region(&self, ids: &BTreeSet<usize>) -> BTreeSet<usize> {
        let periods = self.periods();
        let [rows, cols] = self.lines_of(ids, periods);
        self.cage_points(&span(&rows, periods[0], periods[0] < self.count[0]), &span(&cols, periods[1], periods[1] < self.count[1]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A net of `count` points, each its own cage point but a closed way's last line, its first.
    fn source(count: [usize; 2], closed: [bool; 2]) -> EditFaceSource {
        let wrap = |k: usize, n: usize, closed: bool| if closed && k + 1 == n { 0 } else { k };
        let point_of =
            (0..count[0]).flat_map(|i| (0..count[1]).map(move |j| 100 * wrap(i, count[0], closed[0]) + wrap(j, count[1], closed[1]))).collect();
        EditFaceSource {
            body: "Body".into(),
            face: [0.0; 3],
            count,
            point_of,
            start: Vec::new(),
            locks: serde_json::Value::Null,
            freeform: false,
            frame: crate::doc::forms::Placement::default(),
        }
    }

    fn ids(ids: &[usize]) -> BTreeSet<usize> {
        ids.iter().copied().collect()
    }

    #[test]
    fn points_grow_to_their_rows_columns_and_the_region_between_them() {
        let open = source([4, 5], [false, false]);
        assert_eq!(open.whole_lines(&ids(&[203]), NetLine::Row), ids(&[200, 201, 202, 203, 204]));
        assert_eq!(open.whole_lines(&ids(&[203, 1]), NetLine::Column), ids(&[1, 101, 201, 301, 3, 103, 203, 303]));
        assert_eq!(open.region(&ids(&[103, 201])), ids(&[101, 102, 103, 201, 202, 203]));
        assert_eq!(open.region(&ids(&[103])), ids(&[103]));
        assert!(open.region(&ids(&[])).is_empty() && open.whole_lines(&ids(&[]), NetLine::Row).is_empty());
    }

    /// Closed along v: columns 0 to 7, and column 8 is column 0 again.
    #[test]
    fn a_region_on_a_closed_face_takes_the_shorter_way_round() {
        let round = source([2, 9], [false, true]);
        assert_eq!(round.whole_lines(&ids(&[103]), NetLine::Row), (100..108).collect());
        assert_eq!(round.whole_lines(&ids(&[0]), NetLine::Column), ids(&[0, 100]), "the seam is one column");
        assert_eq!(round.region(&ids(&[1, 3])), ids(&[1, 2, 3]));
        assert_eq!(round.region(&ids(&[7, 101])), ids(&[7, 0, 1, 107, 100, 101]), "over the seam");
        assert_eq!(round.region(&ids(&[0, 1, 2, 3, 4, 5, 6, 7])), (0..8).collect());
    }

    #[test]
    fn a_line_picked_by_index_takes_the_points_tied_to_it() {
        let ties = [vec![[0, 0], [3, 0]], vec![[0, 1], [3, 1]]];
        let seam = BTreeSet::from([[0, 0], [0, 1], [3, 0], [3, 1]]);
        assert_eq!(NetPick::Row(0).points([4, 2], &ties), Some(seam.clone()));
        assert_eq!(NetPick::Row(3).points([4, 2], &ties), Some(seam));
        assert_eq!(NetPick::Column(1).points([4, 2], &ties), Some(BTreeSet::from([[0, 1], [1, 1], [2, 1], [3, 1]])));
        assert_eq!(NetPick::Region([[2, 1], [1, 0]]).points([4, 2], &ties), Some(BTreeSet::from([[1, 0], [1, 1], [2, 0], [2, 1]])));
        assert_eq!(NetPick::Point([0, 0]).points([4, 2], &ties), Some(BTreeSet::from([[0, 0]])));
        assert_eq!(NetPick::Row(4).points([4, 2], &ties), None);
        assert_eq!(NetPick::Region([[0, 0], [1, 2]]).points([4, 2], &ties), None);
    }
}
