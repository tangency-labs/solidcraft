//! Dimensions shown as ordinate numbers, in the sketch being edited and over the model: laid out by
//! [`solidcraft_engine::sketch::ordinate_layout`] at the size they have on screen, and painted
//! along their lines.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use cad_geom::ordinate::{Drawing, Drawn, Placed, Straight};
use cad_values::Vec2;
use egui::{Color32, Galley, Pos2, Rect, Shape, Stroke, vec2};
use solidcraft_engine::sketch::{Constraint, RowScale, Sketch, ordinate_layout, ordinate_number};

use super::{gap, mm_per_pixel};

/// What the shared zero reads.
pub(crate) const ZERO: &str = "0";

/// How near straight over its point a dragged number snaps there (screen points).
const SNAP_PX: f64 = 6.0;

/// The shortest a direction of the sketch is taken to look beside the longer one, and the flattest
/// the two are taken to cross. Nearly edge-on, sizes that followed the view to the end would grow
/// without limit, and lines run across the window (#14826).
const LEAST: f64 = 0.25;

/// How long a pixel is at the sketch point `at` for the level values and for the upright ones.
fn row_scales(to: impl Fn(Vec2) -> Option<Pos2>, at: Vec2) -> Option<[RowScale; 2]> {
    let px = mm_per_pixel(&to, at)?;
    let origin = to(at)?;
    let [x, y] = [Vec2::X, Vec2::Y].map(|d| to(at + d).map_or(egui::Vec2::ZERO, |p| p - origin));
    let [level, upright] = [x, y].map(|d| (f64::from(d.length()) * px).clamp(LEAST, 1.0));
    let square = f64::from(x.length() * y.length());
    let sine = if square > 0.0 { (f64::from(x.x * y.y - x.y * y.x).abs() / square).clamp(LEAST, 1.0) } else { 1.0 };
    let lean = (1.0 - sine * sine).sqrt() / sine;
    let scale = |along: f64, across: f64| RowScale { along: px / (along * sine).max(LEAST), across: px / across, lean };
    Some([scale(level, upright), scale(upright, level)])
}

/// The ordinate dimensions of a sketch as laid out for one view.
#[derive(Default)]
pub(crate) struct Laid {
    numbers: HashMap<String, Placed>,
    pub zeros: Vec<Drawn>,
    /// How long a pixel is for the level values and for the upright ones.
    scales: Option<[RowScale; 2]>,
}

impl Laid {
    /// Lays out `members`, each with the sketch it is measured in and its value box's size on
    /// screen, clear of the curves of `sk`; `to` takes a sketch point to the screen. The ones that
    /// can't be ordinate as the sketch is now (a distance that became slanted) are left out.
    pub(crate) fn new<'a>(
        sk: &Sketch,
        members: impl Iterator<Item = (&'a Sketch, &'a Constraint, egui::Vec2)>,
        zero: egui::Vec2,
        to: impl Fn(Vec2) -> Option<Pos2>,
    ) -> Self {
        let sized = members.filter_map(|(sk, c, size)| Some((c.id.clone(), ordinate_number(sk, c, Vec2::ZERO)?, size)));
        let sized: Vec<_> = sized.collect();
        // One scale for all of a direction: they share its rows.
        let larger = |a: RowScale, b: RowScale| RowScale { along: a.along.max(b.along), across: a.across.max(b.across), lean: a.lean.max(b.lean) };
        let scales = sized.iter().filter_map(|(_, n, _)| row_scales(&to, n.ends[1])).reduce(|[a, b], [c, d]| [larger(a, c), larger(b, d)]);
        let Some([level, upright]) = scales else { return Self::default() };
        let half = |size: egui::Vec2| Vec2::new(f64::from(size.x), f64::from(size.y)) * 0.5;
        let (ids, numbers): (Vec<_>, Vec<_>) =
            sized.into_iter().map(|(id, n, size)| (id, cad_geom::ordinate::Number { half: half(size), ..n })).unzip();
        let Drawing { numbers, zeros } = ordinate_layout(sk, &numbers, half(zero), level, upright);
        Self { numbers: ids.into_iter().zip(numbers).collect(), zeros, scales }
    }

    pub(crate) fn number(&self, id: &str) -> Option<&Placed> {
        self.numbers.get(id)
    }

    /// Where a drag of `number` snaps to a straight line.
    pub(super) fn straight(&self, number: &Placed) -> Straight {
        number.straight(SNAP_PX * self.scale(&number.drawn).map_or(0.0, |s| s.along))
    }

    /// How long a pixel is for `drawn`: a level number reads along the sketch's Y.
    fn scale(&self, drawn: &Drawn) -> Option<RowScale> {
        self.scales.map(|[level, upright]| if drawn.reads == Vec2::Y { level } else { upright })
    }

    /// Paints `drawn` with its value `galley`, and gives the value's box and the line, on screen.
    pub(crate) fn paint(
        &self,
        painter: &egui::Painter,
        drawn: &Drawn,
        galley: Arc<Galley>,
        ink: &Ink<'_>,
        to: impl Fn(Vec2) -> Option<Pos2>,
    ) -> Option<(Rect, Vec<Pos2>)> {
        let line: Vec<Pos2> = drawn.line.iter().filter_map(|p| to(*p)).collect();
        for run in ink.curves.map_or_else(|| vec![line.clone()], |curves| curves.clear_runs(&line)) {
            if let Some(rim) = ink.rim {
                crate::icons::markers::rounded_rim_line(painter, &run, 3.0, rim);
            }
            painter.add(Shape::line(run, Stroke::new(1.0, ink.colour)));
        }
        let (centre, angle) = self.stands(drawn, to)?;
        let text = paint_turned(painter, centre, angle, galley, ink);
        Some((text, line))
    }

    /// The middle of `drawn`'s value and the angle it reads at, on screen.
    fn stands(&self, drawn: &Drawn, to: impl Fn(Vec2) -> Option<Pos2>) -> Option<(Pos2, f32)> {
        let (centre, ahead) = (to(drawn.centre)?, to(drawn.centre + drawn.reads * (20.0 * self.scale(drawn)?.across))?);
        Some((centre, upright_angle((ahead - centre).angle())))
    }
}

/// What a value and its line are painted with.
pub(crate) struct Ink<'a> {
    pub colour: Color32,
    /// Behind the value.
    pub back: Color32,
    /// Round the value's box.
    pub outline: Stroke,
    /// Round the line.
    pub rim: Option<Color32>,
    /// How far the box reaches round the value.
    pub pad: egui::Vec2,
    /// The curves the line stops short of.
    pub curves: Option<&'a gap::Curves>,
}

/// `angle` turned half round when text along it would read upside down. Text straight up the screen
/// reads from below, and so does text a hair past it, so it doesn't flip as the view moves.
fn upright_angle(angle: f32) -> f32 {
    const PAST: f32 = 0.01;
    if angle >= FRAC_PI_2 - PAST {
        angle - PI
    } else if angle < -FRAC_PI_2 - PAST {
        angle + PI
    } else {
        angle
    }
}

/// The corners of a box of half size `h` turned by `angle` about its middle `centre`.
fn turned_box(centre: Pos2, angle: f32, h: egui::Vec2) -> [Pos2; 4] {
    let turn = egui::emath::Rot2::from_angle(angle);
    [vec2(-h.x, -h.y), vec2(h.x, -h.y), h, vec2(-h.x, h.y)].map(|v| centre + turn * v)
}

/// Paints a value turned by `angle` about its middle `centre`, and gives the box round it.
pub(crate) fn paint_turned(painter: &egui::Painter, centre: Pos2, angle: f32, galley: Arc<Galley>, ink: &Ink<'_>) -> Rect {
    let turn = egui::emath::Rot2::from_angle(angle);
    let h = galley.size() * 0.5 + ink.pad;
    let corners = turned_box(centre, angle, h);
    let r = Rect::from_points(&corners);
    painter.add(Shape::convex_polygon(corners.to_vec(), ink.back, ink.outline));
    let mut text = egui::epaint::TextShape::new(centre + turn * (ink.pad - h), galley, ink.colour);
    text.angle = angle;
    painter.add(text);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use serde_json::json;

    /// Text up the screen reads from below whichever way its line runs, without flipping when the
    /// view is a hair off straight.
    #[test]
    fn text_never_reads_upside_down() {
        for hair in [-0.005, 0.0, 0.005] {
            for up in [-FRAC_PI_2, FRAC_PI_2] {
                assert!((upright_angle(up + hair) + FRAC_PI_2).abs() < 0.006, "{up} {hair}");
            }
        }
        assert_eq!(upright_angle(0.0), 0.0);
        assert!(upright_angle(PI).abs() < 1e-6 && upright_angle(-3.0) > 0.0);
    }

    /// A curved edge measured at `points` places close together, across from the left edge and up
    /// from the base, all ordinate, and the base's length and the right edge's height as normal
    /// dimensions near their rows. Gives the ordinate ids: across, then up, each in point order.
    fn curved_edge(points: usize) -> (crate::scenario::Harness, [Vec<String>; 2]) {
        crate::dim_view::cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let at = |i: usize| {
            let t = i as f64 / points as f64;
            [40.0 * t, 5.0 + 15.0 * (1.0 - (1.0 - t) * (1.0 - t))]
        };
        let edge: Vec<[f64; 2]> = (0..=points).map(at).collect();
        let outline = [vec![[40.0, 0.0], [0.0, 0.0]], edge].concat();
        h.app.run("sketch.line", json!({"points": outline, "closed": true, "infer": false})).unwrap();
        let mut add = |to: String, orientation: &str| {
            let p = json!({"entities": ["l1.end", to], "orientation": orientation, "driven": true});
            h.app.run("sketch.dimension", p).unwrap();
            h.app.session.doc.sketch(1).unwrap().constraints.last().unwrap().id.clone()
        };
        let ids = ["horizontal", "vertical"].map(|way| (1..points).map(|i| add(format!("l{}.end", i + 2), way)).collect::<Vec<_>>());
        for (entity, at) in [("l1", [20.0, -2.0]), (&*format!("l{}", points + 3), [43.0, 9.0])] {
            h.app.run("sketch.dimension", json!({"entities": [entity], "driven": true, "text_at": at})).unwrap();
        }
        h.app.run("sketch.dimension_style", json!({"dimensions": ids.concat(), "style": "ordinate"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.settle();
        (h, ids)
    }

    /// Zoomed in and out, the values as drawn never touch, normal ones beside ordinate ones
    /// included, and keep the order of their points; and coming back to a zoom puts every value
    /// back where it was.
    #[test]
    fn values_stay_apart_and_in_order_at_every_zoom() {
        let (mut h, [across, up]) = curved_edge(14);
        let fit = h.app.cam.distance;
        let mut seen: Vec<(f64, Vec<(String, Rect)>)> = Vec::new();
        for zoom in [1.0, 0.6, 1.5, 2.2, 3.3, 5.0, 1.0] {
            h.app.cam.distance = fit * zoom;
            h.settle();
            let rects = crate::dim_view::text_rects();
            assert_eq!(rects.len(), 28, "every value is drawn");
            for (i, (a, r)) in rects.iter().enumerate() {
                for (b, q) in &rects[i + 1..] {
                    assert!(!r.shrink(0.5).intersects(q.shrink(0.5)), "zoom {zoom}: {a} {r:?} touches {b} {q:?}");
                }
            }
            let centre = |id: &String| rects.iter().find(|(d, _)| d == id).unwrap().1.center();
            assert!(across.windows(2).all(|w| centre(&w[0]).x < centre(&w[1]).x), "zoom {zoom}: across");
            assert!(up.windows(2).all(|w| centre(&w[0]).y > centre(&w[1]).y), "zoom {zoom}: up");
            if let Some((_, before)) = seen.iter().find(|(z, _)| *z == zoom) {
                assert_eq!(*before, rects, "back at zoom {zoom}");
            }
            seen.push((zoom, rects));
        }
    }

    /// Whether two turned boxes overlap: no side of either has them wholly on its two sides.
    fn boxes_touch(a: &[Pos2; 4], b: &[Pos2; 4]) -> bool {
        let apart = |side: egui::Vec2| {
            let reach = |c: &[Pos2; 4]| c.map(|p| p.to_vec2().dot(side)).into_iter().fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(x), h.max(x)));
            let ((a0, a1), (b0, b1)) = (reach(a), reach(b));
            a1 <= b0 + 0.05 || b1 <= a0 + 0.05
        };
        ![a, b].iter().any(|c| apart((c[1] - c[0]).normalized()) || apart((c[3] - c[0]).normalized()))
    }

    /// Seen at a slant, one direction of the sketch is shorter on screen than the other and the two
    /// are no longer square, while the values keep their size: none touches another.
    #[test]
    fn values_stay_apart_seen_at_a_slant() {
        let (h, ids) = curved_edge(14);
        let sk = &h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let size = egui::vec2(38.0, 14.0);
        let mut touching = Vec::new();
        for (yaw, pitch) in [(0.0, 90.0), (0.0, 60.0), (0.0, 35.0), (0.0, 20.0), (40.0, 45.0), (-60.0, 30.0), (45.0, 35.0)] {
            for px in [0.02, 0.1, 0.4] {
                let ((s, c), up) = (f64::to_radians(yaw).det_sin_cos(), f64::to_radians(pitch).det_sin());
                let to = |p: Vec2| Some(Pos2::new(((p.x * c - p.y * s) / px) as f32, (-(p.x * s + p.y * c) * up / px) as f32));
                let laid = Laid::new(sk, sk.constraints.iter().filter(|c| c.ordinate.is_some()).map(|c| (*sk, c, size)), egui::vec2(12.0, 14.0), to);
                assert_eq!(laid.numbers.len(), ids.concat().len());
                let numbers = laid.numbers.values().map(|n| (&n.drawn, size)).chain(laid.zeros.iter().map(|z| (z, egui::vec2(12.0, 14.0))));
                let boxes: Vec<[Pos2; 4]> = numbers
                    .map(|(drawn, size)| {
                        let (centre, angle) = laid.stands(drawn, to).unwrap();
                        turned_box(centre, angle, size * 0.5)
                    })
                    .collect();
                let pairs = boxes.iter().enumerate().map(|(i, a)| boxes[i + 1..].iter().filter(|b| boxes_touch(a, b)).count()).sum::<usize>();
                if pairs > 0 {
                    touching.push(format!("yaw {yaw}, pitch {pitch}, {px} mm a pixel: {pairs} pairs"));
                }
            }
        }
        assert!(touching.is_empty(), "{touching:#?}");
    }

    /// A drag moves one value where it goes, in one undo step, and one let go near straight over
    /// its point lands exactly there.
    #[test]
    fn a_dragged_value_stays_put_and_snaps_straight() {
        let (mut h, [across, _]) = curved_edge(14);
        let id = across[0].clone();
        let place = |h: &crate::scenario::Harness| {
            let sk = h.app.session.doc.sketch(1).unwrap();
            let c = sk.constraints.iter().find(|c| c.id == id).unwrap();
            (c.ordinate.unwrap().text, ordinate_number(sk, c, Vec2::ZERO).unwrap().ends[1].x)
        };
        let shown = || crate::dim_view::text_rects().into_iter().find(|(d, _)| *d == id).unwrap().1.center();
        let before = h.app.session.doc.to_json();
        let steps = h.app.session.undo.len();
        assert_eq!(place(&h).0, None, "nothing is saved for an automatic place");
        let from = shown();
        let drag = |h: &mut crate::scenario::Harness, by: egui::Vec2| {
            h.frames(40);
            let from = shown();
            h.step(&json!({"drag":[[from.x, from.y], [from.x + by.x, from.y + by.y]], "steps": 6})).unwrap();
            h.frames(5);
        };
        drag(&mut h, vec2(-40.0, 10.0));
        assert!(shown().distance(from + vec2(-40.0, 10.0)) < 1.5, "{from:?} -> {:?}", shown());
        assert_eq!(h.app.session.undo.len(), steps + 1);
        // To 4 px beside its point.
        let world = h.app.session.active_sketch.map(|_| place(&h).1).unwrap();
        let over = h.at(&json!({"world": [world, 0.0, 0.0]})).unwrap()[0] as f32;
        let to = over - 4.0 - shown().x;
        drag(&mut h, vec2(to, 0.0));
        assert_eq!(place(&h).0.unwrap().x, 0.0, "straight over the point");
        for _ in 0..2 {
            h.app.run("edit.undo", json!({})).unwrap();
        }
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}
