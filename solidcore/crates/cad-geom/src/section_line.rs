//! A section view's straight cutting line lined up on its sheet (#33230): turned about its middle to
//! lie horizontal or vertical on the paper, or moved across itself to pass through a point. The line
//! is on its parent view's plane and `map` takes that plane to paper, so it works on a turned view.

use cad_values::Vec2;

use crate::det;
use crate::profile::Similarity2;
use crate::vec_geom::Vec2Geom;

/// Where [`lined_up`] puts a cutting line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineUp {
    /// Horizontal on the paper.
    Horizontal,
    /// Vertical on the paper.
    Vertical,
    /// Through this point of the paper, in the direction it has.
    Through(Vec2),
}

/// The cutting line `a` to `b` on a view's plane lined up as `to` says, with `map` taking the plane
/// to paper. A turn keeps the line's middle, its length and its sense, the way it runs along the
/// axis (a line square to the axis runs along it positively), so the arrows stay on their side;
/// a move keeps its direction and its length. A line of no length stays where it is, a point that
/// isn't finite moves nothing.
#[must_use]
pub fn lined_up(map: &Similarity2, [a, b]: [Vec2; 2], to: LineUp) -> [Vec2; 2] {
    // The paper's axes on the plane: turned back by the map's turn; exact for an unturned view.
    let (sin, cos) = det::sin_cos(map.angle());
    let paper_axis = |x: f64, y: f64| Vec2::new(cos * x + sin * y, cos * y - sin * x);
    let axis = match to {
        LineUp::Horizontal => paper_axis(1.0, 0.0),
        LineUp::Vertical => paper_axis(0.0, 1.0),
        LineUp::Through(point) => {
            let centre = map.unapply(point);
            let Some(across) = (b - a).normalized().map(Vec2Geom::perp) else {
                return [a, b];
            };
            let by = across * (centre - a).dot(across);
            return if by.is_finite() {
                [a + by, b + by]
            } else {
                [a, b]
            };
        }
    };
    let half = axis * (b.dist(a) / 2.0);
    let middle = a.lerp(b, 0.5);
    if (b - a).dot(axis) < 0.0 {
        [middle + half, middle - half]
    } else {
        [middle - half, middle + half]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn near(p: [Vec2; 2], q: [Vec2; 2]) -> bool {
        p.iter().zip(q).all(|(p, q)| p.dist(q) < 1e-9)
    }

    /// On an unturned view a slanted line turns about its middle onto the horizontal or the
    /// vertical, its length and its sense kept; a line already level stays exactly where it is.
    #[test]
    fn a_line_turns_level_or_upright_about_its_middle() {
        let map = Similarity2::new(0.5, 0.0, v(150.0, 150.0)).unwrap();
        let slanted = [v(-30.0, -40.0), v(30.0, 40.0)];
        assert_eq!(
            lined_up(&map, slanted, LineUp::Horizontal),
            [v(-50.0, 0.0), v(50.0, 0.0)]
        );
        assert_eq!(
            lined_up(&map, slanted, LineUp::Vertical),
            [v(0.0, -50.0), v(0.0, 50.0)]
        );
        let backwards = [v(30.0, 40.0), v(-30.0, -40.0)];
        assert_eq!(
            lined_up(&map, backwards, LineUp::Horizontal),
            [v(50.0, 0.0), v(-50.0, 0.0)],
            "its sense kept"
        );
        let level = [v(-20.0, 7.0), v(20.0, 7.0)];
        assert_eq!(lined_up(&map, level, LineUp::Horizontal), level);
    }

    /// On a view turned a quarter turn, the paper's horizontal is the plane's vertical.
    #[test]
    fn on_a_turned_view_the_papers_horizontal_is_used() {
        let map = Similarity2::new(1.0, std::f64::consts::FRAC_PI_2, v(0.0, 0.0)).unwrap();
        let got = lined_up(&map, [v(-3.0, -4.0), v(3.0, 4.0)], LineUp::Horizontal);
        assert!(near(got, [v(0.0, -5.0), v(0.0, 5.0)]), "{got:?}");
        let on_paper = got.map(|p| map.apply(p));
        assert!(
            (on_paper[0].y - on_paper[1].y).abs() < 1e-9,
            "level on paper: {on_paper:?}"
        );
    }

    /// A line moved through a point keeps its direction and its length; one of no length, or a
    /// point that isn't a number, moves nothing.
    #[test]
    fn a_line_moves_across_itself_through_a_point() {
        let map = Similarity2::new(0.5, 0.0, v(150.0, 150.0)).unwrap();
        // Paper (150, 155) is the plane's (0, 10).
        let got = lined_up(
            &map,
            [v(-20.0, 3.0), v(20.0, 3.0)],
            LineUp::Through(v(150.0, 155.0)),
        );
        assert!(near(got, [v(-20.0, 10.0), v(20.0, 10.0)]), "{got:?}");
        let point = [v(1.0, 1.0), v(1.0, 1.0)];
        assert_eq!(lined_up(&map, point, LineUp::Through(v(0.0, 0.0))), point);
        let line = [v(-20.0, 3.0), v(20.0, 3.0)];
        assert_eq!(
            lined_up(&map, line, LineUp::Through(v(f64::NAN, 0.0))),
            line
        );
    }

    /// Fuzz (#32741): under maps turned any way and scaled from a millionth to a million, with lines
    /// anywhere from tiny to huge, a turn keeps the line's middle and its length and lies it level (or
    /// upright) on the paper; a move through a point keeps its direction and its length and passes
    /// through that point.
    #[test]
    fn lining_up_keeps_the_middle_the_length_and_the_way_under_any_map() {
        let mut rng = crate::test_rng::Rng::new(0x3274_1001);
        for case in 0..4000 {
            let scale = rng.wide();
            let map = Similarity2::new(scale, rng.range(-7.0, 7.0), rng.point(1e4)).unwrap();
            let size = rng.wide();
            let (a, b) = (rng.point(size), rng.point(size));
            let length = a.dist(b);
            let tol = 1e-9 * (1.0 + a.len().max(b.len()));
            for to in [LineUp::Horizontal, LineUp::Vertical] {
                let [p, q] = lined_up(&map, [a, b], to);
                assert!(
                    (p.dist(q) - length).abs() <= tol,
                    "case {case} {to:?}: length"
                );
                assert!(
                    p.lerp(q, 0.5).dist(a.lerp(b, 0.5)) <= tol,
                    "case {case} {to:?}: middle"
                );
                let (pp, qq) = (map.apply(p), map.apply(q));
                let off = if to == LineUp::Horizontal {
                    pp.y - qq.y
                } else {
                    pp.x - qq.x
                };
                assert!(
                    off.abs() <= 4.0 * tol * scale,
                    "case {case} {to:?}: {off} off the paper axis"
                );
            }
            let through = rng.point(1e4);
            let [p, q] = lined_up(&map, [a, b], LineUp::Through(through));
            let Some(way) = (b - a).normalized() else {
                assert_eq!([p, q], [a, b], "case {case}: a line of no length stays");
                continue;
            };
            let centre = map.unapply(through);
            let tol_c = 1e-9 * (1.0 + a.len().max(b.len()) + centre.len());
            assert!(
                (p.dist(q) - length).abs() <= tol_c,
                "case {case}: moved length"
            );
            assert!((q - p).cross(way).abs() <= tol_c, "case {case}: moved way");
            assert!(
                (centre - p).cross(way).abs() <= tol_c,
                "case {case}: not through the point"
            );
        }
    }
}
