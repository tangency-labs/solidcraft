//! A grid over the rectangles of the picture that faces lie in, to find the ones near a
//! place without looking at every one.
//!
//! What it finds is what a look at every rectangle would find, in the order they were given,
//! so no result depends on how fine it is. A rectangle over many cells is kept in a list of
//! its own that every search looks at, so faces that each span the whole picture cannot make
//! the grid large.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

use super::{Halt, Poll};

/// A rectangle of the picture: the least `[x, y]` and the greatest.
pub(super) type Rect = [[f64; 2]; 2];

/// The most cells one rectangle is listed in.
const MOST_CELLS: usize = 16;

pub(super) struct Grid {
    rects: Vec<Rect>,
    /// The least `[x, y]` of them all.
    low: [f64; 2],
    /// Cells to one unit of x and of y.
    scale: [f64; 2],
    /// Cells a side.
    side: usize,
    /// The rectangles over each cell, row after row.
    cells: Vec<Vec<usize>>,
    /// The rectangles over more than [`MOST_CELLS`] cells.
    wide: Vec<usize>,
}

impl Grid {
    /// A grid of `side` cells a side over `rects`. To list a rectangle in a cell counts as `step`
    /// steps.
    ///
    /// # Errors
    ///
    /// [`Halt`] when the poll says so.
    pub(super) fn new(
        rects: Vec<Rect>,
        side: usize,
        step: u32,
        poll: &mut Poll<'_>,
    ) -> Result<Grid, Halt> {
        let side = side.max(1);
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for [min, max] in &rects {
            low = [low[0].min(min[0]), low[1].min(min[1])];
            high = [high[0].max(max[0]), high[1].max(max[1])];
        }
        let scale = |from: f64, to: f64| {
            if to > from {
                side as f64 / (to - from)
            } else {
                0.0
            }
        };
        let mut grid = Grid {
            low,
            scale: [scale(low[0], high[0]), scale(low[1], high[1])],
            side,
            cells: vec![Vec::new(); side.saturating_mul(side)],
            wide: Vec::new(),
            rects: Vec::new(),
        };
        for (i, rect) in rects.iter().enumerate() {
            let [columns, rows] = grid.span(rect);
            let listed = count(columns, rows);
            if listed > MOST_CELLS {
                poll.tick(step)?;
                grid.wide.push(i);
                continue;
            }
            poll.tick(step.saturating_mul(u32::try_from(listed).unwrap_or(u32::MAX)))?;
            for row in rows.0..=rows.1 {
                for column in columns.0..=columns.1 {
                    if let Some(cell) = grid.cells.get_mut(row * side + column) {
                        cell.push(i);
                    }
                }
            }
        }
        grid.rects = rects;
        Ok(grid)
    }

    /// The first and last column, and the first and last row, a rectangle reaches.
    fn span(&self, [min, max]: &Rect) -> [(usize, usize); 2] {
        // It never falls as `at` grows, so two rectangles that meet share a cell.
        let cell = |at: f64, low: f64, scale: f64| {
            let t = (at - low) * scale;
            if t > 0.0 {
                (t as usize).min(self.side - 1)
            } else {
                0
            }
        };
        let ([low_x, low_y], [by_x, by_y]) = (self.low, self.scale);
        [
            (cell(min[0], low_x, by_x), cell(max[0], low_x, by_x)),
            (cell(min[1], low_y, by_y), cell(max[1], low_y, by_y)),
        ]
    }

    /// The rectangles that meet or touch `query`, by their places in the list, in order.
    ///
    /// # Errors
    ///
    /// [`Halt`] when the poll says so.
    pub(super) fn near(&self, query: &Rect, poll: &mut Poll<'_>) -> Result<Vec<usize>, Halt> {
        let meets = |i: &usize| {
            self.rects.get(*i).is_some_and(|[min, max]| {
                min[0] <= query[1][0]
                    && query[0][0] <= max[0]
                    && min[1] <= query[1][1]
                    && query[0][1] <= max[1]
            })
        };
        let [columns, rows] = self.span(query);
        // With more cells to visit than there are rectangles, the list is the shorter way.
        if count(columns, rows) > self.rects.len() {
            poll.tick(u32::try_from(self.rects.len()).unwrap_or(u32::MAX))?;
            return Ok((0..self.rects.len()).filter(meets).collect());
        }
        let mut found: Vec<usize> = Vec::new();
        let mut look = |list: &[usize], poll: &mut Poll<'_>| {
            poll.tick(u32::try_from(list.len()).unwrap_or(u32::MAX))?;
            found.extend(list.iter().copied().filter(meets));
            Ok(())
        };
        look(&self.wide, poll)?;
        for row in rows.0..=rows.1 {
            for column in columns.0..=columns.1 {
                if let Some(cell) = self.cells.get(row * self.side + column) {
                    look(cell, poll)?;
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }
}

/// The number of cells in a span of columns and rows.
fn count(columns: (usize, usize), rows: (usize, usize)) -> usize {
    (columns.1 - columns.0 + 1) * (rows.1 - rows.0 + 1)
}

#[cfg(test)]
mod tests {
    use super::super::Poll;
    use super::{Grid, MOST_CELLS, Rect};

    fn grid(rects: Vec<Rect>, side: usize) -> Grid {
        let stopped = || false;
        Grid::new(rects, side, 1, &mut Poll::new(&stopped, None)).unwrap()
    }

    fn near(grid: &Grid, query: Rect) -> Vec<usize> {
        let stopped = || false;
        grid.near(&query, &mut Poll::new(&stopped, None)).unwrap()
    }

    /// Rectangles of many sizes, spread by a fixed rule; some are lines or points.
    fn scattered(n: u32) -> Vec<Rect> {
        (0..n)
            .map(|i| {
                let at = |a: u32, m: u32| f64::from(i * a % m);
                let (x, y) = (at(37, 101), at(53, 97));
                let wide = if i % 17 == 0 { 80.0 } else { at(7, 5) };
                [[x, y], [x + wide, y + at(11, 4)]]
            })
            .collect()
    }

    #[test]
    fn it_finds_what_a_look_at_every_rectangle_finds() {
        let rects = scattered(300);
        let one = grid(rects.clone(), 1);
        let fine = grid(rects.clone(), 40);
        let mut queries = rects;
        queries.push([[-500.0, -500.0], [500.0, 500.0]]);
        queries.push([[-9.0, -9.0], [-8.0, -8.0]]);
        queries.push([[900.0, 0.0], [901.0, 200.0]]);
        for query in queries {
            let want: Vec<usize> = one
                .rects
                .iter()
                .enumerate()
                .filter(|(_, [min, max])| {
                    (0..2).all(|a| min[a] <= query[1][a] && query[0][a] <= max[a])
                })
                .map(|(i, _)| i)
                .collect();
            assert_eq!(near(&one, query), want, "{query:?}");
            assert_eq!(near(&fine, query), want, "{query:?}");
        }
    }

    #[test]
    fn rectangles_over_the_whole_picture_are_listed_once() {
        let rects = vec![[[0.0, 0.0], [10.0, 10.0]]; 1000];
        let listed = grid(rects, 32);
        assert_eq!(listed.wide.len(), 1000);
        assert!(listed.cells.iter().all(Vec::is_empty));
        assert_eq!(near(&listed, [[1.0, 1.0], [2.0, 2.0]]).len(), 1000);

        let listed = grid(scattered(300), 40);
        let listed: usize = listed.cells.iter().map(Vec::len).sum();
        assert!(listed <= MOST_CELLS * 300);
    }

    #[test]
    fn no_rectangles_and_one_point_are_no_trouble() {
        assert!(near(&grid(Vec::new(), 8), [[0.0, 0.0], [1.0, 1.0]]).is_empty());
        let point = [[2.0, 2.0], [2.0, 2.0]];
        assert_eq!(near(&grid(vec![point], 0), point), [0]);
    }
}
