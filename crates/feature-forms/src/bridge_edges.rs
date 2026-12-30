//! Bridge between picked rim edges: rows of faces from one run of edges to another, where a Bridge
//! between openings joins all of both.
use super::symmetry::Symmetry;
use super::topology_tools::{BridgeOptions, Sides, bridge_rows};
use super::{Cage, Result, SubdivisionError, bad, key};
use solidcraft_kernel::form_services::form_cage::{face_opposite_ways, on_one_line};
use std::collections::{BTreeMap, BTreeSet};

/// The most points a run may have, as an opening of a Bridge.
const MAX_RUN: usize = 256;

/// The runs that `edges` make on the rim, each as its points in the direction its faces run.
fn runs(cage: &Cage, edges: &[[usize; 2]]) -> Result<Vec<Vec<usize>>> {
    // Every rim edge, from its start to its end as its one face runs along it.
    let mut rim = BTreeMap::new();
    for ring in cage.boundary_loops()? {
        rim.extend(ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)));
    }
    let picked: BTreeSet<_> = edges.iter().map(|&[a, b]| key(a, b)).collect();
    if picked.is_empty() || picked.len() != edges.len() {
        return Err(bad("select distinct rim edges to bridge"));
    }
    let mut next = BTreeMap::new();
    for &(a, b) in &picked {
        let (from, to) = if rim.get(&a) == Some(&b) {
            (a, b)
        } else if rim.get(&b) == Some(&a) {
            (b, a)
        } else {
            return Err(SubdivisionError(format!("edge {a}-{b} is not on the Form's open boundary; a bridge joins rim edges")));
        };
        next.insert(from, to);
    }
    let ends: BTreeSet<_> = next.values().copied().collect();
    let starts: Vec<_> = next.keys().copied().filter(|start| !ends.contains(start)).collect();
    let mut runs = Vec::new();
    for start in starts {
        let mut run = vec![start];
        while let Some(to) = run.last().and_then(|at| next.remove(at)) {
            run.push(to);
        }
        runs.push(run);
    }
    if !next.is_empty() {
        return Err(bad("the selected edges go all the way around an opening; bridge whole openings instead"));
    }
    Ok(runs)
}

impl Cage {
    /// Bridge the two runs that `edges` make on the rim with [`BridgeOptions::segments`] rows of
    /// four-sided faces. The runs may lie on one opening or on two. How the faces run gives the
    /// pairing, the start of one run to the end of the other, so [`BridgeOptions::offset`] has to be 0.
    ///
    /// With `symmetry` the copies of the two runs are bridged as well, unless the bridge is its own
    /// copy. The points of the cage keep their places and numbers.
    ///
    /// # Errors
    /// Edges off the rim, given twice, or all around an opening; more or fewer than two runs; an even
    /// and an odd number of edges; runs that face opposite ways or lie on one line; a bridge that would
    /// cross its own copy, or could not be one; `options` out of range.
    pub fn bridge_edges(&self, edges: &[[usize; 2]], options: BridgeOptions, symmetry: Option<&Symmetry>) -> Result<Self> {
        self.validate()?;
        options.check()?;
        if options.offset != 0 {
            return Err(bad("a bridge between picked edges takes no twist; the direction of the faces gives the pairing"));
        }
        let mut runs = runs(self, edges)?;
        let [first, second] = &mut runs[..] else {
            let one_side = if runs.len() > 2 && symmetry.is_some() { "; with symmetry on, select them on one side only" } else { "" };
            return Err(SubdivisionError(format!("select two separate runs of rim edges to bridge; these make {}{one_side}", runs.len())));
        };
        // Against its faces, so that the new faces run with both runs' neighbours.
        second.reverse();
        self.check_runs(first, second)?;
        let (strands, faces) = bridge_rows(first, second, Sides::Runs, options.segments, self.points.len())?;
        let out = match symmetry {
            Some(symmetry) => self.bridge_runs_symmetric(&strands, edges, faces, options, symmetry)?,
            None => self.with_bridge(self.bridge_rings(&strands, edges, options)?, faces)?,
        };
        for face in out.faces.iter().skip(self.faces.len()) {
            let corners = face.iter().map(|&point| out.point(point)).collect::<Result<Vec<_>>>()?;
            if on_one_line(&corners).map_err(|error| bad(&error.to_string()))? {
                return Err(bad("the selected edges lie on one line, so a face between them would have no area"));
            }
        }
        Ok(out)
    }

    /// Refuses runs that no rows of four-sided faces join. The second is against its faces.
    fn check_runs(&self, first: &[usize], second: &[usize]) -> Result<()> {
        if first.len().max(second.len()) > MAX_RUN {
            return Err(SubdivisionError(format!("a bridge takes at most {MAX_RUN} points on each side")));
        }
        if !(first.len() + second.len()).is_multiple_of(2) {
            return Err(SubdivisionError(format!(
                "the two sides have {} and {} edges; a bridge needs both numbers even or both odd, so that every new face has four sides",
                first.len() - 1,
                second.len() - 1
            )));
        }
        let ([start, .., end], [other_start, .., other_end]) = (first, second) else { return Err(bad("empty bridge side")) };
        if face_opposite_ways([self.point(*start)?, self.point(*end)?], [self.point(*other_start)?, self.point(*other_end)?]) {
            return Err(bad("the two sides face opposite ways, so a bridge between them would cross itself"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::MAX_FACES;
    use super::*;
    use cad_geom::symmetry::{CircularAxis, SymmetryMap};
    use cad_values::Vec3;
    use solidcraft_geom::Vec3Geom;

    const ONE_ROW: BridgeOptions = BridgeOptions { segments: 1, offset: 0, blend: 1.0 };

    /// A flat strip of `along` by `across` faces of 10 mm with its first corner at (x, y), its faces
    /// anticlockwise seen from +Z.
    fn strip([x, y]: [f64; 2], along: usize, across: usize) -> Cage {
        let id = |i: usize, j: usize| j * (along + 1) + i;
        let points = (0..=across).flat_map(|j| (0..=along).map(move |i| Vec3::new(x + 10.0 * i as f64, y + 10.0 * j as f64, 0.0))).collect();
        let faces = (0..across).flat_map(|j| (0..along).map(move |i| vec![id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)])).collect();
        Cage { points, faces, ..Default::default() }
    }
    fn at(cage: &Cage, [x, y]: [f64; 2]) -> usize {
        cage.points.iter().position(|point| point.dist(Vec3::new(x, y, 0.0)) < 1e-9).unwrap_or_else(|| panic!("no point at {x}, {y}"))
    }
    /// The edges between neighbours of `points`.
    fn path(cage: &Cage, points: &[[f64; 2]]) -> Vec<[usize; 2]> {
        points.windows(2).map(|pair| [at(cage, pair[0]), at(cage, pair[1])]).collect()
    }
    /// How many points, faces and openings a cage has. All its faces have four sides and are
    /// anticlockwise seen from +Z, so none crosses itself or lies upside down.
    fn counts(cage: &Cage) -> [usize; 3] {
        for face in &cage.faces {
            let corners: Vec<_> = face.iter().map(|&id| cage.points[id]).collect();
            assert_eq!(corners.len(), 4);
            for k in 0..4 {
                let (a, b, c) = (corners[k], corners[(k + 1) % 4], corners[(k + 2) % 4]);
                assert!((b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x) > -1e-9, "{corners:?}");
            }
        }
        [cage.points.len(), cage.faces.len(), cage.boundary_loops().unwrap().len()]
    }
    fn refusal(cage: &Cage, edges: &[[usize; 2]]) -> String {
        cage.bridge_edges(edges, ONE_ROW, None).unwrap_err().to_string()
    }

    #[test]
    fn the_end_of_one_strip_joins_the_end_of_another() {
        // A strip of three faces along X, and one of two along X that starts 20 mm past its end.
        let pair = strip([0.0, 0.0], 3, 1).disjoint_union(&strip([50.0, 0.0], 2, 1)).unwrap();
        assert_eq!(counts(&pair), [14, 5, 2]);
        let ends = [path(&pair, &[[30.0, 0.0], [30.0, 10.0]]), path(&pair, &[[50.0, 0.0], [50.0, 10.0]])].concat();
        let joined = pair.bridge_edges(&ends, ONE_ROW, None).unwrap();
        assert_eq!(counts(&joined), [14, 6, 1]);
        assert_eq!(joined.points, pair.points);
        // The order and the direction of the picks do not matter.
        assert_eq!(pair.bridge_edges(&[[ends[1][1], ends[1][0]], ends[0]], ONE_ROW, None).unwrap(), joined);
        // Two rows of faces: the sides of the strips run straight on, so the new points are half way.
        for blend in [0.0, 1.0] {
            let rows = pair.bridge_edges(&ends, BridgeOptions { segments: 2, offset: 0, blend }, None).unwrap();
            assert_eq!(counts(&rows), [16, 7, 1]);
            for y in [0.0, 10.0] {
                at(&rows, [40.0, y]);
            }
        }
    }

    #[test]
    fn two_runs_of_one_opening_close_a_notch() {
        // A U: three faces along the bottom, and one more on each end of them. Its two inner
        // sides, at x = 10 and x = 20, are joined across the gap.
        let u = Cage {
            faces: strip([0.0, 0.0], 3, 2).faces.into_iter().enumerate().filter(|(id, _)| *id != 4).map(|(_, face)| face).collect(),
            ..strip([0.0, 0.0], 3, 2)
        };
        assert_eq!(counts(&u), [12, 5, 1]);
        let sides = [path(&u, &[[10.0, 10.0], [10.0, 20.0]]), path(&u, &[[20.0, 10.0], [20.0, 20.0]])].concat();
        let filled = u.bridge_edges(&sides, ONE_ROW, None).unwrap();
        // The bottom of the gap had a face already, so the bridge closes it.
        assert_eq!(counts(&filled), [12, 6, 1]);
        // With a row of points between them the bridge lies on its own above the bottom of the
        // gap: there is a slit between the two.
        assert_eq!(counts(&u.bridge_edges(&sides, BridgeOptions { segments: 2, ..ONE_ROW }, None).unwrap()), [14, 7, 2]);
        // Where the gap goes on below, the bridge leaves an opening of its own.
        let c = Cage {
            faces: strip([0.0, 0.0], 3, 3).faces.into_iter().enumerate().filter(|(id, _)| ![4, 7].contains(id)).map(|(_, face)| face).collect(),
            ..strip([0.0, 0.0], 3, 3)
        };
        let sides = [path(&c, &[[10.0, 20.0], [10.0, 30.0]]), path(&c, &[[20.0, 20.0], [20.0, 30.0]])].concat();
        assert_eq!(counts(&c.bridge_edges(&sides, ONE_ROW, None).unwrap()), [16, 8, 2]);
    }

    #[test]
    fn sides_with_different_numbers_of_edges_keep_four_sided_faces() {
        // Three edges to one: a face with three corners on the longer side, and the ends go corner to corner.
        let pair = strip([0.0, 0.0], 1, 3).disjoint_union(&strip([30.0, 10.0], 1, 1)).unwrap();
        let ends = [path(&pair, &[[10.0, 0.0], [10.0, 10.0], [10.0, 20.0], [10.0, 30.0]]), path(&pair, &[[30.0, 10.0], [30.0, 20.0]])].concat();
        for (segments, faces) in [(1, 2), (3, 4)] {
            let joined = pair.bridge_edges(&ends, BridgeOptions { segments, offset: 0, blend: 0.0 }, None).unwrap();
            assert_eq!(counts(&joined), [12 + 2 * (segments - 1), 4 + faces, 1]);
        }
        let even = strip([0.0, 0.0], 1, 2).disjoint_union(&strip([30.0, 0.0], 1, 1)).unwrap();
        let ends = [path(&even, &[[10.0, 0.0], [10.0, 10.0], [10.0, 20.0]]), path(&even, &[[30.0, 0.0], [30.0, 10.0]])].concat();
        assert!(
            refusal(&even, &ends).contains("the two sides have 2 and 1 edges") || refusal(&even, &ends).contains("the two sides have 1 and 2 edges")
        );
    }

    fn all(parts: &[Cage]) -> Cage {
        parts[1..].iter().try_fold(parts[0].clone(), |all, part| all.disjoint_union(part)).unwrap()
    }
    /// A row of `edges` edges of 10 mm along X at height `y`, from `x` on.
    fn row(cage: &Cage, [x, y]: [f64; 2], edges: usize) -> Vec<[usize; 2]> {
        path(cage, &(0..=edges).map(|i| [x + 10.0 * i as f64, y]).collect::<Vec<_>>())
    }
    /// A strip of `low` faces along X whose first corner is at `x`, and one of `high` faces 30 mm above
    /// it whose first corner is at `over`, each with its mirror image in x = 0 where that is apart from it.
    fn stacked([x, low]: [f64; 2], [over, high]: [f64; 2]) -> Cage {
        let one = |x: f64, y: f64, n: f64| {
            let mirrored = -x - 10.0 * n;
            [Some(strip([x, y], n as usize, 1)), (mirrored != x).then(|| strip([mirrored, y], n as usize, 1))]
        };
        all(&[one(x, 0.0, low), one(over, 40.0, high)].into_iter().flatten().flatten().collect::<Vec<_>>())
    }
    /// Bridged with the symmetry, which the result has with every partner where the map puts it.
    fn mirrored(cage: &Cage, edges: &[[usize; 2]], segments: usize, symmetry: &Symmetry) -> Cage {
        let joined = cage.bridge_edges(edges, BridgeOptions { segments, ..ONE_ROW }, Some(symmetry)).unwrap();
        symmetry.rederive(&joined).unwrap().validate_reflection(&joined).unwrap();
        joined
    }

    #[test]
    fn a_mirrored_form_gets_the_mirror_image_of_the_bridge() {
        // Beside the plane, with as many edges on both sides, more below and more above.
        for (low, high, faces) in [([10.0, 2.0], [10.0, 2.0], [2, 2]), ([10.0, 3.0], [20.0, 1.0], [2, 1]), ([20.0, 2.0], [10.0, 4.0], [2, 3])] {
            let cage = stacked(low, high);
            let symmetry = Symmetry::new(&cage, 0).unwrap();
            let edges = [row(&cage, [low[0], 10.0], low[1] as usize), row(&cage, [high[0], 40.0], high[1] as usize)].concat();
            let [points, before, openings] = counts(&cage);
            let one = mirrored(&cage, &edges, 1, &symmetry);
            assert_eq!(counts(&one), [points, before + 2 * faces[0].max(faces[1]), openings - 2]);
            let two = mirrored(&cage, &edges, 2, &symmetry);
            let ring = low[1].min(high[1]) as usize + 1;
            assert_eq!(counts(&two), [points + 2 * ring, before + 2 * (faces[0] + faces[1]), openings - 2]);
        }
    }

    #[test]
    fn a_bridge_across_the_mirror_plane_is_its_own_image() {
        // Both runs reach over the plane: four edges to two, five to one.
        for (low, high, rows) in [([-20.0, 4.0], [-10.0, 2.0], [3, 2]), ([-25.0, 5.0], [-5.0, 1.0], [3, 1])] {
            let cage = stacked(low, high);
            let symmetry = Symmetry::new(&cage, 0).unwrap();
            let edges = [row(&cage, [low[0], 10.0], low[1] as usize), row(&cage, [high[0], 40.0], high[1] as usize)].concat();
            let [points, faces, _] = counts(&cage);
            assert_eq!(counts(&mirrored(&cage, &edges, 1, &symmetry)), [points, faces + rows[0], 1]);
            assert_eq!(counts(&mirrored(&cage, &edges, 2, &symmetry)), [points + high[1] as usize + 1, faces + rows[0] + rows[1], 1]);
        }
        // Three to one has one face with three corners below and one ordinary face: no order of them is symmetric.
        let cage = stacked([-15.0, 3.0], [-5.0, 1.0]);
        let symmetry = Symmetry::new(&cage, 0).unwrap();
        let edges = [row(&cage, [-15.0, 10.0], 3), row(&cage, [-5.0, 40.0], 1)].concat();
        assert!(cage.bridge_edges(&edges, ONE_ROW, None).is_ok());
        assert!(cage.bridge_edges(&edges, ONE_ROW, Some(&symmetry)).unwrap_err().to_string().contains("would not be its own copy"));
        // The halves on one side of the plane come with their images and share the points on it.
        let cage = stacked([-20.0, 4.0], [-20.0, 4.0]);
        let symmetry = Symmetry::new(&cage, 0).unwrap();
        let half = [row(&cage, [0.0, 10.0], 2), row(&cage, [0.0, 40.0], 2)].concat();
        assert_eq!(counts(&mirrored(&cage, &half, 2, &symmetry)), [25, 16, 1]);
        // Three edges of the four, one of them with its image.
        let part = [row(&cage, [-10.0, 10.0], 3), row(&cage, [-10.0, 40.0], 3)].concat();
        assert!(cage.bridge_edges(&part, ONE_ROW, Some(&symmetry)).unwrap_err().to_string().contains("only in part"));
    }

    #[test]
    fn a_run_is_bridged_to_its_own_mirror_image_and_not_past_it() {
        // Four squares about the plane x = 0, at x = ±5..15 and ±25..35.
        let four = all(&[-35.0, -15.0, 5.0, 25.0].map(|x| strip([x, 0.0], 1, 1)));
        let symmetry = Symmetry::new(&four, 0).unwrap();
        let upright = |x: f64| path(&four, &[[x, 0.0], [x, 10.0]]);
        assert_eq!(counts(&mirrored(&four, &[upright(15.0), upright(25.0)].concat(), 2, &symmetry)), [20, 8, 2]);
        assert_eq!(counts(&mirrored(&four, &[upright(-5.0), upright(5.0)].concat(), 2, &symmetry)), [18, 6, 3]);
        let refusal = |edges: Vec<[usize; 2]>| four.bridge_edges(&edges, ONE_ROW, Some(&symmetry)).unwrap_err().to_string();
        assert!(refusal([upright(-5.0), upright(25.0)].concat()).contains("would cross its mirror image"));
        let both = [upright(15.0), upright(25.0), upright(-15.0), upright(-25.0)].concat();
        assert!(refusal(both).ends_with("these make 4; with symmetry on, select them on one side only"));
    }

    /// Two upright squares whose picked edges stand 1 mm beside the plane x = 0, 20 mm apart, and which
    /// lean toward it by 45 degrees, each with its mirror image. With full Blend the middle row of a
    /// bridge between them follows both and lies 2.54 mm past the plane.
    #[test]
    fn a_bridge_that_swings_over_the_mirror_plane_is_refused() {
        let squares = [[[1.0, 0.0], [11.0, -10.0]], [[11.0, 30.0], [1.0, 20.0]]];
        let mut cage = Cage::default();
        for ([[x, y], [u, v]], side) in squares.into_iter().flat_map(|square| [(square, 1.0), (square, -1.0)]) {
            let first = cage.points.len();
            cage.points.extend([[x, y, 0.0], [x, y, 10.0], [u, v, 10.0], [u, v, 0.0]].map(|[x, y, z]| Vec3::new(side * x, y, z)));
            let face = [0, 1, 2, 3].map(|corner| first + corner);
            cage.faces.push(if side > 0.0 { face.to_vec() } else { face.into_iter().rev().collect() });
        }
        let symmetry = Symmetry::new(&cage, 0).unwrap();
        // The squares have the points 0..4 and 8..12, and their images the ones between and after.
        let edges = [[0, 1], [10, 11]];
        let bridge = |segments, blend| cage.bridge_edges(&edges, BridgeOptions { segments, offset: 0, blend }, Some(&symmetry));
        assert!(bridge(2, 1.0).unwrap_err().to_string().contains("would swing over the mirror plane"));
        for (segments, blend) in [(1, 1.0), (2, 0.0)] {
            let joined = bridge(segments, blend).unwrap();
            assert_eq!(joined.faces.len(), 4 + 2 * segments);
            assert!(joined.points.iter().all(|point| point.x.abs() > 0.9));
        }
    }

    #[test]
    fn copies_around_an_axis_are_bridged_too() {
        let turned = |cage: &Cage, quarters: usize| {
            let mut out = cage.clone();
            for point in &mut out.points {
                for _ in 0..quarters {
                    *point = Vec3::new(-point.y, point.x, point.z);
                }
            }
            out
        };
        let symmetry = |cage: &Cage, order: usize| {
            Symmetry::of(SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, order).unwrap()), Vec::new()).rederive(cage).unwrap()
        };
        // In every quarter a square at 10..20 mm from the axis and one at 40..50 mm.
        let quarter = all(&[strip([10.0, -5.0], 1, 1), strip([40.0, -5.0], 1, 1)]);
        let star = all(&[0, 1, 2, 3].map(|quarters| turned(&quarter, quarters)));
        let upright = |cage: &Cage, x: f64| path(cage, &[[x, -5.0], [x, 5.0]]);
        let edges = [upright(&star, 20.0), upright(&star, 40.0)].concat();
        assert_eq!(counts(&mirrored(&star, &edges, 2, &symmetry(&star, 4))), [40, 16, 4]);
        // Two squares half a turn apart, from one to the other through the axis.
        let square = strip([10.0, -5.0], 1, 1);
        let pair = all(&[square.clone(), turned(&square, 2)]);
        let edges = [upright(&pair, 10.0), upright(&pair, -10.0)].concat();
        assert_eq!(counts(&mirrored(&pair, &edges, 2, &symmetry(&pair, 2))), [10, 4, 1]);
    }

    #[test]
    fn copies_over_the_budget_are_refused_before_they_are_made() {
        // 250 edges by 64 rows are 16 000 faces, and their mirror images as many again.
        let cage = stacked([10.0, 250.0], [10.0, 250.0]);
        let symmetry = Symmetry::new(&cage, 0).unwrap();
        let edges = [row(&cage, [10.0, 10.0], 250), row(&cage, [10.0, 40.0], 250)].concat();
        assert!(cage.faces.len() + 2 * 250 * 64 > MAX_FACES);
        let refusal = cage.bridge_edges(&edges, BridgeOptions { segments: 64, ..ONE_ROW }, Some(&symmetry)).unwrap_err().to_string();
        assert!(refusal.ends_with("the bridge and its copies exceed the editing budget"), "{refusal}");
    }

    #[test]
    fn picks_that_make_no_bridge_are_refused_in_words() {
        let pair = strip([0.0, 0.0], 3, 1).disjoint_union(&strip([50.0, 0.0], 2, 1)).unwrap();
        let end = path(&pair, &[[30.0, 0.0], [30.0, 10.0]]);
        let start = path(&pair, &[[50.0, 0.0], [50.0, 10.0]]);
        assert!(refusal(&pair, &[]).ends_with("select distinct rim edges to bridge"));
        assert!(refusal(&pair, &[end[0], end[0]]).ends_with("select distinct rim edges to bridge"));
        assert!(refusal(&pair, &end).ends_with("these make 1"));
        let far = path(&pair, &[[70.0, 0.0], [70.0, 10.0]]);
        assert!(refusal(&pair, &[end.clone(), start.clone(), far].concat()).ends_with("these make 3"));
        let inner = path(&pair, &[[10.0, 0.0], [10.0, 10.0]]);
        assert!(refusal(&pair, &[inner, start.clone()].concat()).contains("is not on the Form's open boundary"));
        assert!(refusal(&pair, &[[0, 999], start[0]]).contains("is not on the Form's open boundary"));
        let around = path(&pair, &[[50.0, 0.0], [60.0, 0.0], [70.0, 0.0], [70.0, 10.0], [60.0, 10.0], [50.0, 10.0], [50.0, 0.0]]);
        assert!(refusal(&pair, &around).contains("all the way around an opening"));
        // Two strips one of which lies upside down.
        let mut turned = strip([50.0, 0.0], 2, 1);
        turned.faces.iter_mut().for_each(|face| face.reverse());
        let pair = strip([0.0, 0.0], 3, 1).disjoint_union(&turned).unwrap();
        assert!(refusal(&pair, &[end.clone(), start].concat()).contains("face opposite ways"));
        // Two runs with a corner in common, around the notch of an L.
        let l =
            Cage { faces: strip([0.0, 0.0], 2, 2).faces[..3].to_vec(), points: strip([0.0, 0.0], 2, 2).points[..8].to_vec(), ..Default::default() };
        let notch = path(&l, &[[10.0, 20.0], [10.0, 10.0], [20.0, 10.0]]);
        assert!(refusal(&l, &notch).ends_with("these make 1"));
        // Two edges of one straight side: a face between them has no area.
        let side = strip([0.0, 0.0], 3, 1);
        let line = [path(&side, &[[0.0, 0.0], [10.0, 0.0]]), path(&side, &[[20.0, 0.0], [30.0, 0.0]])].concat();
        assert!(refusal(&side, &line).contains("lie on one line"));
        // Good picks with options no bridge takes.
        let pair = strip([0.0, 0.0], 3, 1).disjoint_union(&strip([50.0, 0.0], 2, 1)).unwrap();
        assert!(pair.bridge_edges(&[end[0], start_of(&pair)], ONE_ROW, None).is_ok());
        for options in [
            BridgeOptions { segments: 0, ..ONE_ROW },
            BridgeOptions { segments: 65, ..ONE_ROW },
            BridgeOptions { offset: 1, ..ONE_ROW },
            BridgeOptions { blend: f64::NAN, ..ONE_ROW },
        ] {
            assert!(pair.bridge_edges(&[end[0], start_of(&pair)], options, None).is_err());
        }
    }
    /// The edge at x = 50 mm.
    fn start_of(pair: &Cage) -> [usize; 2] {
        [at(pair, [50.0, 0.0]), at(pair, [50.0, 10.0])]
    }
}
