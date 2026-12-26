//! Rings of a profile's controls stacked along a second direction into a cage of quads, and
//! the grids that close its two ends.
use super::{ProfileCage, Refused, cap, controls_through};
use cad_values::Vec3;

/// Rings of a profile's controls along a second direction: a distance, a turn about an axis, a
/// path.
pub(super) struct Stack<'a> {
    /// For each ring, where the profile's controls are carried to, as many in each.
    pub(super) rings: Vec<Vec<Vec3>>,
    /// The profile's stations at sharp corners: the column of edges at each stays sharp.
    pub(super) sharp: &'a [bool],
    /// The rings at sharp corners of the second direction, none where it has no entry: the
    /// edges round each stay sharp, and the curve of a solved column has a corner there.
    pub(super) creased: &'a [bool],
    /// How the profile ends.
    pub(super) columns: Columns,
    /// The last ring is followed by the first.
    pub(super) closed: bool,
    /// Whether the rings are points the curve of each column passes through, and its controls
    /// are solved from them. Otherwise the rings are those controls already.
    pub(super) solve: bool,
    /// Whether the quad from one column and ring to the next column, then to the next ring,
    /// faces outward as it is. Otherwise every quad is turned over.
    pub(super) keep: bool,
}

/// How a profile's columns of controls end.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Columns {
    /// The profile closes on itself: its last column is followed by its first.
    Closed,
    /// The profile has two ends. Whether its first and its last column are free edges of a
    /// sheet: where one meets the first or the last of rings that do not close, the sheet has
    /// a corner, which stays where it is.
    Open([bool; 2]),
}

/// The quad as given, or turned over.
fn outward([a, b, c, d]: [usize; 4], keep: bool) -> Vec<usize> {
    if keep {
        vec![a, b, c, d]
    } else {
        vec![d, c, b, a]
    }
}

/// The cage of `stack`: its controls ring by ring, a quad between two neighbouring columns and
/// rings, a sharp edge from ring to ring along each sharp column and from column to column
/// round each creased ring, and the corners of a sheet.
pub(super) fn stacked(stack: Stack) -> ProfileCage {
    let Stack {
        mut rings,
        sharp,
        creased,
        columns: ends,
        closed,
        solve,
        keep,
    } = stack;
    let columns = rings.first().map_or(0, Vec::len);
    let count = rings.len();
    if solve {
        // A creased ring is a corner of every column, and so are a column's ends when the
        // rings do not close.
        for column in 0..columns {
            let through: Vec<Vec3> = rings
                .iter()
                .filter_map(|ring| ring.get(column).copied())
                .collect();
            let controls = controls_through(&through, creased, closed);
            for (ring, control) in rings.iter_mut().zip(controls) {
                if let Some(slot) = ring.get_mut(column) {
                    *slot = control;
                }
            }
        }
    }
    let next = |index: usize| if index + 1 == columns { 0 } else { index + 1 };
    let layers = if closed {
        count
    } else {
        count.saturating_sub(1)
    };
    let sides = if ends == Columns::Closed {
        columns
    } else {
        columns.saturating_sub(1)
    };
    let mut faces = Vec::new();
    let mut creases = Vec::new();
    for layer in 0..layers {
        let low = layer * columns;
        let high = if layer + 1 == count { 0 } else { low + columns };
        for index in 0..columns {
            if index < sides {
                let quad = [
                    low + index,
                    low + next(index),
                    high + next(index),
                    high + index,
                ];
                faces.push(outward(quad, keep));
            }
            if sharp.get(index) == Some(&true) {
                creases.push([low + index, high + index]);
            }
        }
    }
    for (ring, _) in creased.iter().enumerate().filter(|(_, creased)| **creased) {
        let first = ring * columns;
        creases.extend((0..sides).map(|index| [first + index, first + next(index)]));
    }
    let mut corners = Vec::new();
    if let (Columns::Open(free), false, true) = (ends, closed, columns > 0 && count > 0) {
        for (free, column) in free.into_iter().zip([0, columns - 1]) {
            if free {
                corners.extend([column, (count - 1) * columns + column]);
            }
        }
    }
    ProfileCage {
        points: rings.into_iter().flatten().collect(),
        faces,
        creases,
        corners,
        around: columns,
    }
}

/// Closes rings of `cage`, the sides of a closed profile, each with the grid of quads that
/// fills the profile's own ring of `controls`, which runs anticlockwise about `normal` and has
/// its `sharp` corners. `ends` names each ring and whether the grid faces outward there as it
/// is, or turned over; `place` carries a control of the grid to a ring. Every rim stays sharp.
pub(super) fn capped(
    cage: &mut ProfileCage,
    controls: &[Vec3],
    sharp: &[bool],
    normal: Vec3,
    ends: impl IntoIterator<Item = (usize, bool)>,
    place: impl Fn(usize, Vec3) -> Vec3,
) -> Result<(), Refused> {
    if cap::sharp_corner_turns_inward(controls, sharp, normal) {
        return Err(Refused::InwardCorner);
    }
    let cap = cap::grid(controls, normal).ok_or(Refused::Cap)?;
    let around = cage.around;
    let next = |index: usize| if index + 1 == around { 0 } else { index + 1 };
    for (ring, keep) in ends {
        let (first, inner) = (ring * around, cage.points.len());
        let inside = cap.points.iter().map(|&point| place(ring, point));
        cage.points.extend(inside);
        let placed = |node: usize| {
            if node < around {
                first + node
            } else {
                inner + node - around
            }
        };
        for quad in &cap.faces {
            cage.faces.push(outward(quad.map(placed), keep));
        }
        let rim = (0..around).map(|index| [first + index, first + next(index)]);
        cage.creases.extend(rim);
    }
    Ok(())
}
