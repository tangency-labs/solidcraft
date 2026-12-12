//! Consistent winding of indexed source facets. Only edges with exactly two uses join a sheet.

use super::mesh::Refusal;
use std::collections::{hash_map::Entry, HashMap};
use std::hash::{Hash, Hasher};

type Tri = [u32; 3];
const UNPAIRED: u32 = u32::MAX;

fn edges([a, b, c]: Tri) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

// Keep edge-table entries aligned to a u32 while hashing both indices in a single write.
#[derive(PartialEq, Eq)]
struct Edge(u32, u32);

impl Hash for Edge {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64((u64::from(self.0) << 32) | u64::from(self.1));
    }
}

fn paired_sides(triangles: &[Tri]) -> Result<Vec<Tri>, Refusal> {
    if triangles.len() > (u32::MAX / 3) as usize {
        return Err(Refusal::Limit);
    }
    let mut links = vec![[UNPAIRED; 3]; triangles.len()];
    let sides = links.as_flattened_mut();
    let mut first_sides = HashMap::new();
    for (i, &t) in (0u32..).zip(triangles) {
        for (slot, (a, b)) in (0u32..).zip(edges(t)) {
            let current = 3 * i + slot;
            let key = Edge(a.min(b), a.max(b));
            let first = match first_sides.entry(key) {
                Entry::Vacant(entry) => {
                    entry.insert(current);
                    continue;
                }
                Entry::Occupied(entry) => entry.into_mut(),
            };
            if *first == UNPAIRED {
                continue;
            }
            let link = sides.get_mut(*first as usize).ok_or(Refusal::Invalid)?;
            if *link == UNPAIRED {
                *link = current;
                *sides.get_mut(current as usize).ok_or(Refusal::Invalid)? = *first;
            } else {
                // A third use disconnects the first pair. Further uses stay unpaired.
                let second = std::mem::replace(link, UNPAIRED);
                *sides.get_mut(second as usize).ok_or(Refusal::Invalid)? = UNPAIRED;
                *first = UNPAIRED;
            }
        }
    }
    Ok(links)
}

/// Choose the consistent winding that keeps the most source facets on each connected sheet.
/// An even split keeps the first facet's winding. `on_reverse` can swap corresponding
/// corner attributes each time a facet's second and third corners change places.
/// Returns whether every edge has two opposite uses after repair.
pub fn orient_like_source(
    triangles: &mut [Tri],
    on_reverse: impl FnMut(usize),
) -> Result<bool, Refusal> {
    orient_sheets(triangles, on_reverse, |_, sheet, reversed, _| {
        Ok(reversed > sheet.len() / 2)
    })
}

/// First propagate the seed's winding across paired sides, then let the caller choose
/// the direction of the entire sheet. The closure receives the number of source facets
/// reversed so far and whether every side had a partner.
pub(super) fn orient_sheets(
    triangles: &mut [Tri],
    mut on_reverse: impl FnMut(usize),
    mut reverse_sheet: impl FnMut(&[Tri], &mut [u32], usize, bool) -> Result<bool, Refusal>,
) -> Result<bool, Refusal> {
    let mut links = paired_sides(triangles)?;
    let mut seen = vec![false; triangles.len()];
    let mut stack = Vec::new();
    let mut sheet = Vec::new();
    let mut all_closed = !triangles.is_empty();
    for start in (0u32..).take(triangles.len()) {
        if std::mem::replace(seen.get_mut(start as usize).ok_or(Refusal::Invalid)?, true) {
            continue;
        }
        let mut closed = true;
        let mut reversed = 0;
        sheet.clear();
        stack.push(start);
        while let Some(i) = stack.pop() {
            sheet.push(i);
            let tri = *triangles.get(i as usize).ok_or(Refusal::Invalid)?;
            let sides = *links.get(i as usize).ok_or(Refusal::Invalid)?;
            for (edge, side) in edges(tri).into_iter().zip(sides) {
                if side == UNPAIRED {
                    closed = false;
                    continue;
                }
                let next = side / 3;
                let j = next as usize;
                let t = triangles.get_mut(j).ok_or(Refusal::Invalid)?;
                let same = edges(*t).contains(&edge);
                if std::mem::replace(seen.get_mut(j).ok_or(Refusal::Invalid)?, true) {
                    // Contradictory directions around a cycle cannot form a closed shell.
                    all_closed &= !same;
                    continue;
                }
                if same {
                    let [a, b, c] = *t;
                    *t = [a, c, b];
                    let l = links.get_mut(j).ok_or(Refusal::Invalid)?;
                    let [ab, bc, ca] = *l;
                    *l = [ca, bc, ab];
                    on_reverse(j);
                    reversed += 1;
                }
                stack.push(next);
            }
        }
        all_closed &= closed;
        if reverse_sheet(triangles, &mut sheet, reversed, closed)? {
            for &i in &sheet {
                let j = i as usize;
                let t = triangles.get_mut(j).ok_or(Refusal::Invalid)?;
                let [a, b, c] = *t;
                *t = [a, c, b];
                on_reverse(j);
            }
        }
    }
    Ok(all_closed)
}
