//! Which hard rows follow from the others, and rows for the rest that the solver can tell apart.
//!
//! A row's distance from the space of the rows kept is what is left of it when their directions
//! are taken away: Gram and Schmidt's way, gone over again, after which the directions are at right
//! angles to rounding however near the rows were (Giraud, Langou, Rozložník and van den Eshof,
//! "Rounding error analysis of the classical Gram-Schmidt orthogonalization process", Numerische
//! Mathematik 101, 2005). Rows on a patch are local, and a direction falls off quickly away from
//! its row, so each is kept as far as it can be heard.

use super::rows::LocalRow;
use super::solve::{add_scaled, dot, within};
use super::Result;

/// How far a row of length one must be from the space of the rows kept to join them in the first
/// pass, which goes over the whole patch before nearer rows get their turn. Rows taken as they come
/// would settle one end of a side and work out the other from it, and rounding would grow with
/// every knot cell on the way.
const FAR: f64 = 0.5;
/// By how much that distance comes down from one pass to the next.
const NEARER: f64 = 0.25;
/// A row nearer than this says nothing new.
const NEAR: f64 = 1e-8;
/// Most times the directions are gone over for one row.
const PROJECTIONS: usize = 4;
/// What cannot be heard in a direction of length one.
const FAINT: f64 = 1e-14;

/// A hard row, with its place among the caller's rows.
pub(super) type Hard<'a> = (usize, &'a LocalRow);

/// As many rows as are independent, which say what all of these do, and the indices of those that
/// follow from the others.
pub(super) fn independent(mut rows: Vec<Hard<'_>>) -> Result<(Vec<LocalRow>, Vec<usize>)> {
    rows.sort_by_key(|(_, row)| row.first);
    let mut dependent = Vec::new();
    let mut work = 0;
    // Each knot cell alone first, then neighbours together, two and two: however many rows there
    // are, few in each part can be independent, and only those go on.
    let mut parts: Vec<Vec<Hard>> = cells(&rows).map(<[_]>::to_vec).collect();
    loop {
        for part in &mut parts {
            *part = choose(part, &mut dependent, &mut work)?;
        }
        if parts.len() <= 1 {
            break;
        }
        parts = parts.chunks(2).map(<[_]>::concat).collect();
    }
    dependent.sort_unstable();

    // The rows of one cell at right angles to each other: they touch what the cell's rows do, and
    // however near one another those were, these can be solved for. (Stable: in a cell the rows
    // that were furthest apart stay first.)
    let mut kept = parts.concat();
    kept.sort_by_key(|(_, row)| row.first);
    let mut squared = Vec::with_capacity(kept.len());
    for cell in cells(&kept) {
        let mut space = Space::new(cell);
        for (_, row) in cell {
            let (_, direction) = space.apart(row, &mut work);
            squared.push(space.row(row, &direction));
            space.directions.push(direction);
        }
    }
    Ok((squared, dependent))
}

/// The rows, sorted by their first control point, knot cell by knot cell.
fn cells<'r, 'a>(rows: &'r [Hard<'a>]) -> impl Iterator<Item = &'r [Hard<'a>]> {
    rows.chunk_by(|(_, a), (_, b)| a.first == b.first)
}

/// The rows of these that are independent; the others' indices join `dependent`, and the
/// multiplications it takes `work`.
fn choose<'a>(
    rows: &[Hard<'a>],
    dependent: &mut Vec<usize>,
    work: &mut u64,
) -> Result<Vec<Hard<'a>>> {
    let mut kept = Vec::new();
    let mut space = Space::new(rows);
    // With the distance each was found at last: more rows kept only bring it down.
    let mut waiting: Vec<(Hard, f64)> = rows.iter().map(|row| (*row, 1.0)).collect();
    let mut enough = FAR;
    while !waiting.is_empty() {
        for (row, last) in std::mem::take(&mut waiting) {
            if last <= enough {
                waiting.push((row, last));
                continue;
            }
            if space.directions.len() == 3 * space.points.len() {
                // They hold every point.
                dependent.push(row.0);
                continue;
            }
            within("multiplications to compare its hard rows", *work)?;
            let (distance, direction) = space.apart(row.1, work);
            if distance > enough {
                space.directions.push(direction);
                kept.push(row);
            } else if distance > NEAR {
                waiting.push((row, distance));
            } else {
                dependent.push(row.0);
            }
        }
        enough = NEAR.max(NEARER * enough);
    }
    Ok(kept)
}

/// The space of some rows, by directions of length one at right angles to each other.
struct Space {
    /// The control points that the rows touch, increasing: a direction counts along these.
    points: Vec<usize>,
    directions: Vec<Direction>,
}

/// A direction, with the value that the rows it is made of ask for along it.
struct Direction {
    /// Along x, y and z: rows on one coordinate alone, as positions are, have nothing to do with
    /// those on another.
    along: [Stretch; 3],
    value: f64,
}

/// Entries from the first that can be heard to the last.
#[derive(Clone, Default)]
struct Stretch {
    from: usize,
    entries: Vec<f64>,
}

impl Stretch {
    fn to(&self) -> usize {
        self.from + self.entries.len()
    }
}

impl Space {
    /// The empty space, for rows like these.
    fn new(rows: &[Hard]) -> Self {
        let entries = rows.iter().flat_map(|(_, row)| &row.entries);
        let mut points: Vec<usize> = entries.map(|(unknown, _)| unknown / 3).collect();
        points.sort_unstable();
        points.dedup();
        Self {
            points,
            directions: Vec::new(),
        }
    }

    /// How far the row is from the space, and the direction of what is left of it.
    fn apart(&self, row: &LocalRow, work: &mut u64) -> (f64, Direction) {
        let count = self.points.len();
        *work += count as u64;
        let mut value = row.value;
        // Along each axis what is left, and from where to where it is not nought.
        let mut left = [(); 3].map(|()| (vec![0.0; count], count, 0));
        for (unknown, c) in &row.entries {
            let (Ok(at), Some((left, from, to))) = (
                self.points.binary_search(&(unknown / 3)),
                left.get_mut(unknown % 3),
            ) else {
                continue;
            };
            (*from, *to) = ((*from).min(at), (*to).max(at + 1));
            if let Some(left) = left.get_mut(at) {
                *left = *c;
            }
        }
        let mut size = 1.0;
        for _ in 0..PROJECTIONS {
            for direction in &self.directions {
                let mut share = 0.0;
                for ((left, from, to), along) in left.iter().zip(&direction.along) {
                    // Where both are.
                    let (from, to) = (*from.max(&along.from), *to.min(&along.to()));
                    if from < to {
                        *work += (to - from) as u64;
                        let left = left.get(from..to).unwrap_or_default();
                        let along = along.entries.get(from - along.from..to - along.from);
                        share += dot(left, along.unwrap_or_default());
                    }
                }
                if share.abs() <= FAINT * size {
                    continue;
                }
                value -= share * direction.value;
                for ((left, from, to), along) in left.iter_mut().zip(&direction.along) {
                    if let Some(left) = left.get_mut(along.from..along.to()) {
                        if !left.is_empty() {
                            *work += left.len() as u64;
                            add_scaled(left, -share, &along.entries);
                            (*from, *to) = ((*from).min(along.from), (*to).max(along.to()));
                        }
                    }
                }
            }
            let last = size;
            size = left
                .iter()
                .map(|(left, ..)| dot(left, left))
                .sum::<f64>()
                .sqrt();
            if size > 0.5 * last || size < 0.1 * NEAR {
                break;
            }
        }
        let along = left.map(|(left, ..)| {
            let heard = |x: &f64| x.abs() > FAINT * size;
            let from = left.iter().position(heard).unwrap_or(0);
            let to = left.iter().rposition(heard).map_or(0, |last| last + 1);
            let entries = left.get(from..to).unwrap_or_default();
            Stretch {
                from,
                entries: entries.iter().map(|x| x / size).collect(),
            }
        });
        let value = value / size;
        (size, Direction { along, value })
    }

    /// The direction as a row of the same knot cell as `like`.
    fn row(&self, like: &LocalRow, direction: &Direction) -> LocalRow {
        let mut entries: Vec<(usize, f64)> = Vec::with_capacity(3 * self.points.len());
        for (axis, along) in direction.along.iter().enumerate() {
            let points = self.points.iter().skip(along.from);
            let unknowns = points.map(|point| 3 * point + axis);
            entries.extend(unknowns.zip(along.entries.iter().copied()));
        }
        entries.retain(|(_, c)| *c != 0.0);
        entries.sort_unstable_by_key(|(unknown, _)| *unknown);
        LocalRow {
            entries,
            value: direction.value,
            ..*like
        }
    }
}
