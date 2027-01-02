//! Whether pushes that are none below 0 balance the weights, and the motion that shows it when
//! they don't: the first phase of the simplex method, kept as the inverse of its basis, so that a
//! step costs what the contacts of a part touch and not the whole table.

use super::equilibrium::{Effort, ROUNDING, UNBALANCED};

/// The cells of a column that are not 0, by their row.
pub(super) type Column = Vec<(usize, f64)>;

pub(super) enum Balance {
    /// Pushes that balance the weights exist.
    Held,
    /// They do but for parts too light to show among the others, which nothing holds: those
    /// parts, by their place.
    Loose(Vec<usize>),
    /// None do: per row, the motion that shows it.
    Moves(Vec<f64>),
}

/// A row of the basis: the column it holds, how much of it, and its row of the inverse.
struct Row {
    /// Its column; past the last of them the helper of a row.
    holds: usize,
    share: f64,
    inverse: Vec<f64>,
}

impl Row {
    /// How much of this row a unit of `column` takes.
    fn takes(&self, column: &Column) -> f64 {
        sum(&self.inverse, column)
    }

    /// Takes `by` of `other` off, whose `cells` are the ones of its inverse that are not 0 when
    /// they are few.
    fn less(&mut self, by: f64, other: &Row, cells: Option<&[(usize, f64)]>) {
        if let Some(cells) = cells {
            for (at, p) in cells {
                if let Some(x) = self.inverse.get_mut(*at) {
                    *x -= by * p;
                }
            }
        } else {
            for (x, p) in self.inverse.iter_mut().zip(&other.inverse) {
                *x -= by * p;
            }
        }
        // A share a rounding put below nothing is nothing.
        self.share = (self.share - by * other.share).max(0.0);
    }
}

fn sum(line: &[f64], column: &Column) -> f64 {
    let cell = |(r, x): &(usize, f64)| line.get(*r).map_or(0.0, |v| v * x);
    column.iter().map(cell).sum()
}

/// Whether shares of `columns`, none below 0, add up to `weights` (none below 0), on one helper
/// column per row whose total it brings down. `None` when `effort` ends first.
pub(super) fn balance(columns: &[Column], weights: &[f64], effort: &mut Effort) -> Option<Balance> {
    let rows = weights.len();
    let cells: usize = columns.iter().map(Vec::len).sum();
    let mut basis: Vec<Row> = weights
        .iter()
        .enumerate()
        .map(|(r, weight)| Row {
            holds: columns.len() + r,
            share: *weight,
            inverse: (0..rows).map(|h| f64::from(u8::from(h == r))).collect(),
        })
        .collect();
    // How much each equation's helper is worth: what a column takes off their total is the sum of
    // this over its cells, and where none takes any it is the motion.
    let mut worth = vec![1.0; rows];
    loop {
        effort.spend(cells)?;
        let helpers = basis.iter().filter(|row| row.holds >= columns.len());
        let settled = helpers.map(|row| row.share).sum::<f64>() <= UNBALANCED;
        let left = if settled {
            loose(columns, weights, &basis)
        } else {
            Vec::new()
        };
        if settled && left.is_empty() {
            return is_exact(columns, weights, &basis).then_some(Balance::Held);
        }
        // The column that takes most off goes in.
        let mut takes: Vec<(usize, f64)> = columns
            .iter()
            .map(|column| sum(&worth, column))
            .enumerate()
            .filter(|(_, gain)| *gain > 1e-10)
            .collect();
        // One that no row can take in is a rounding above nothing.
        let step = loop {
            let most = takes
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
                .map(|(i, _)| i);
            let Some(most) = most else { break None };
            let (enters, gain) = takes.swap_remove(most);
            effort.spend(rows * 12)?;
            let column = columns.get(enters)?;
            let down: Vec<f64> = basis.iter().map(|row| row.takes(column)).collect();
            if let Some(leaves) = leaving(&basis, &down) {
                break Some((enters, gain, down, leaves));
            }
        };
        let Some((enters, gain, down, leaves)) = step else {
            if settled {
                return is_exact(columns, weights, &basis).then_some(Balance::Loose(left));
            }
            // No push stops this motion, and the weights go down in it.
            let down: f64 = worth.iter().zip(weights).map(|(x, w)| x * w).sum();
            return (down > 0.5 * UNBALANCED).then_some(Balance::Moves(worth));
        };
        let by = *down.get(leaves)?;
        let row = basis.get_mut(leaves)?;
        let pivot = Row {
            holds: enters,
            share: row.share / by,
            inverse: row.inverse.iter().map(|x| x / by).collect(),
        };
        let inverse = pivot.inverse.iter().copied().enumerate();
        let cells: Vec<(usize, f64)> = inverse.filter(|(_, x)| *x != 0.0).collect();
        let few = (cells.len() * 4 < rows).then_some(&cells[..]);
        let others = || {
            down.iter()
                .enumerate()
                .filter(|(r, by)| *r != leaves && **by != 0.0)
        };
        effort.spend(others().count() * few.map_or(rows, |few| few.len() * 4))?;
        for (row, (r, by)) in basis.iter_mut().zip(down.iter().enumerate()) {
            if r != leaves && *by != 0.0 {
                row.less(*by, &pivot, few);
            }
        }
        for (x, p) in worth.iter_mut().zip(&pivot.inverse) {
            *x -= gain * p;
        }
        *basis.get_mut(leaves)? = pivot;
    }
}

/// Whether the shares in `basis` add up to `weights` as they should, worked out afresh from the
/// columns: what was rounded off on the way is no part of the answer.
fn is_exact(columns: &[Column], weights: &[f64], basis: &[Row]) -> bool {
    let mut left = weights.to_vec();
    for row in basis {
        let helper = [(row.holds.saturating_sub(columns.len()), 1.0)];
        for (r, x) in columns.get(row.holds).map_or(&helper[..], |c| &c[..]) {
            if let Some(left) = left.get_mut(*r) {
                *left -= x * row.share;
            }
        }
    }
    left.iter().all(|x| x.abs() <= 0.1 * UNBALANCED)
}

/// The parts with more left unbalanced than their share of what presses on them. A part's rows
/// are scaled by all it could carry, so of one that is light beside that and carries none of it,
/// the whole weight is next to nothing in the total.
fn loose(columns: &[Column], weights: &[f64], basis: &[Row]) -> Vec<usize> {
    let parts = weights.len() / 6;
    let mut left = vec![0.0_f64; parts];
    let mut pressed = vec![0.0_f64; parts];
    for row in basis {
        let Some(column) = columns.get(row.holds) else {
            if let Some(left) = left.get_mut((row.holds - columns.len()) / 6) {
                *left += row.share;
            }
            continue;
        };
        let mut force = [(usize::MAX, 0.0_f64); 2];
        for (r, x) in column.iter().filter(|(r, _)| r % 6 < 3) {
            let part = r / 6;
            let own = force
                .iter_mut()
                .find(|(p, _)| *p == part || *p == usize::MAX);
            if let Some((p, most)) = own {
                *p = part;
                *most = most.max(x.abs());
            }
        }
        for (part, most) in force {
            if let Some(pressed) = pressed.get_mut(part) {
                *pressed += row.share * most;
            }
        }
    }
    let weight = weights.chunks(6).map(|own| own.iter().sum::<f64>());
    left.iter()
        .zip(&pressed)
        .zip(weight)
        .enumerate()
        .filter(|(_, ((left, pressed), weight))| {
            **left > (UNBALANCED * (weight + **pressed)).max(ROUNDING)
        })
        .map(|(part, _)| part)
        .collect()
}

/// The row whose column makes way for one that takes `down` of each row: the first to run out as
/// it grows. Of several that run out together, but for a rounding, one that it takes much of, as
/// a small share of a row would magnify what is rounded off it; and of those the one that would
/// run out first were every weight a little more, each by far less than the one before it: that
/// order never comes round again.
fn leaving(basis: &[Row], down: &[f64]) -> Option<usize> {
    let takes = || {
        let rows = basis.iter().zip(down.iter().copied()).enumerate();
        rows.filter(|(_, (_, by))| *by > 1e-9)
    };
    let least = takes()
        .map(|(_, (row, by))| (row.share + 1e-12) / by)
        .fold(f64::INFINITY, f64::min);
    let first = || takes().filter(|(_, (row, by))| row.share / by <= least);
    let most = first().map(|(_, (_, by))| by).fold(0.0, f64::max);
    let sooner = |(row, by): (&Row, f64), (had, had_by): (&Row, f64)| {
        let cells = row.inverse.iter().zip(&had.inverse);
        let mut ahead = cells.map(|(x, y)| x / by - y / had_by);
        ahead.find(|d| d.abs() > 1e-12).is_some_and(|d| d < 0.0)
    };
    first()
        .filter(|(_, (_, by))| *by >= 0.1 * most)
        .reduce(|had, next| if sooner(next.1, had.1) { next } else { had })
        .map(|(r, _)| r)
}
