//! A selected detail view's region reshaped on its parent (#25423), on the sheet's shared grips
//! ([`super::grips`]): a circle has one handle on its edge for the radius, a rectangle its corners and
//! edge middles, and a drag on the see-through handle at its centre, or anywhere inside the outline,
//! moves the region. Only the outline previews while dragging; letting go runs one
//! `drawing.view.edit` with the new region on the sheet, so a drag is one undo step and nothing is
//! measured per frame. The outline on paper is the engine's: the detail's callout object
//! ([`ObjectKind::ViewLabel`] with a boundary) on its parent.
use egui::{Color32, CursorIcon, Modifiers, Pos2, Stroke, StrokeKind};
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{
    doc::{drawing::view::DetailBoundary, drawing::view::ViewKind, ids::encode},
    drawing_scene::{self, SheetObject},
    geom::{Aabb2, drawing_detail::MIN_WINDOW_MM, paper::ObjectKind},
};
use solidcraft_kernel::api::record::Vec2;

use super::OnScreen;
use super::grips::{GripSet, Handle, Look, Sheet};
use crate::plane_resize::{HANDLES, Side, follow_at_least, handle_at};

/// The least a region is dragged to across, paper millimetres: the least window a detail draws
/// ([`MIN_WINDOW_MM`]), so a drag never grows a small region the engine takes. The engine still
/// refuses one whose window, at the detail's scale, comes out smaller.
const LEAST: f64 = MIN_WINDOW_MM;

/// A region's outline on paper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shape {
    Circle { centre: Vec2, radius: f64 },
    Rectangle(Aabb2),
}

/// What a drag took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grip {
    Move,
    Radius,
    Side(Side),
}

/// A detail view's region as its grips have it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Region {
    view: u64,
    shape: Shape,
}

impl Region {
    /// Detail view `view`'s region as `sheet` draws it on its parent. None while it or its parent is
    /// drawn out of date: the outline is the parent's last drawing, and a region read from an old
    /// scale would be saved at the new one.
    pub(super) fn of(sheet: Sheet, view: u64) -> Option<Region> {
        let ViewKind::Detail { parent, boundary, .. } = sheet.drawing.view(view)?.kind else { return None };
        if sheet.stale.contains(&parent) || sheet.stale.contains(&view) {
            return None;
        }
        // The detail's own label is a ViewLabel object too, with no boundary, and the sheet lists it first.
        let outline = sheet.objects.iter().filter(|o| o.object == view && o.kind == ObjectKind::ViewLabel).find_map(|o| o.boundary_mm)?;
        let shape = match boundary {
            DetailBoundary::Circle { .. } => Shape::Circle { centre: outline.center(), radius: outline.size().x * 0.5 },
            DetailBoundary::Rectangle { .. } => Shape::Rectangle(outline),
        };
        Some(Region { view, shape })
    }
}

impl GripSet for Region {
    type Grip = Grip;

    fn command(&self) -> &'static str {
        "drawing.view.edit"
    }

    fn object(&self) -> u64 {
        self.view
    }

    fn handles(&self, _at: OnScreen) -> Vec<Handle<Grip>> {
        let named = |(grip, at): (Grip, Vec2)| {
            let (look, name) = match grip {
                Grip::Side((x, y)) => (Look::Square, format!("detail_region_{x}_{y}")),
                Grip::Move => (Look::Clear, "detail_region_centre".to_owned()),
                Grip::Radius => (Look::Square, "detail_region_radius".to_owned()),
            };
            Handle { grip, at, look, name }
        };
        handles(self.shape).into_iter().map(named).collect()
    }

    /// Inside the outline, the region moves. On a small region the centre and a size handle can both
    /// be in reach: the nearer wins ([`super::grips::grip_at`]).
    fn off_handle(&self, at: OnScreen, screen: Pos2) -> Option<Grip> {
        inside(self.shape, at.paper(screen)).then_some(Grip::Move)
    }

    /// A move, by the centre or from inside: a note or dimension placed there is still the drag's.
    fn yields(&self, grip: Grip) -> bool {
        grip == Grip::Move
    }

    /// Shift keeps a rectangle's middle.
    fn reshape(&self, grip: Grip, press: Vec2, by: Vec2, held: Modifiers) -> Region {
        Region { shape: reshape(self.shape, grip, press, by, held.shift), ..*self }
    }

    fn release(&self) -> Result<Value, String> {
        Ok(json!({"view": encode(self.view), "set": {"boundary_mm": boundary_mm(self.shape)}}))
    }

    fn paint_live(&self, painter: &egui::Painter, at: OnScreen, colour: Color32) {
        let line = Stroke::new(1.5, colour);
        match self.shape {
            Shape::Circle { centre, radius } => painter.circle_stroke(at.screen(centre), (radius * at.scale) as f32, line),
            Shape::Rectangle(b) => painter.rect_stroke(at.rect(&b), 0.0, line, StrokeKind::Middle),
        };
    }

    fn cursor(grip: Grip) -> CursorIcon {
        cursor(grip)
    }
}

fn corners(b: Aabb2) -> [f64; 4] {
    [b.min.x, b.min.y, b.max.x, b.max.y]
}

/// A shape's handles on paper: its size handles, then its centre, which moves it.
fn handles(shape: Shape) -> Vec<(Grip, Vec2)> {
    let (mut handles, centre) = match shape {
        Shape::Circle { centre, radius } => (vec![(Grip::Radius, centre + Vec2::new(radius, 0.0))], centre),
        Shape::Rectangle(b) => (HANDLES.iter().map(|side| (Grip::Side(*side), handle_at(corners(b), *side))).collect(), b.center()),
    };
    handles.push((Grip::Move, centre));
    handles
}

fn inside(shape: Shape, p: Vec2) -> bool {
    match shape {
        Shape::Circle { centre, radius } => (p - centre).len() <= radius,
        Shape::Rectangle(b) => b.contains(p),
    }
}

/// Whether `hit` at `point` on paper is a detail's outline on its parent, not the detail's own
/// label: both are the detail's [`ObjectKind::ViewLabel`] objects, the outline the one with a
/// boundary. A drag there is the region's, never the label's.
pub(super) fn is_outline(objects: &[SheetObject], hit: &drawing_scene::Hit, point: Vec2, band: f64) -> bool {
    hit.kind == ObjectKind::ViewLabel
        && objects.iter().any(|o| {
            o.object == hit.object
                && o.kind == ObjectKind::ViewLabel
                && o.boundary_mm.is_some()
                && Aabb2 { min: o.bounds_mm.min - Vec2::new(band, band), max: o.bounds_mm.max + Vec2::new(band, band) }.contains(point)
        })
}

/// `from` as the pointer's way `by` reshapes it; `symmetric` keeps a rectangle's middle.
fn reshape(from: Shape, grip: Grip, press: Vec2, by: Vec2, symmetric: bool) -> Shape {
    match (from, grip) {
        (Shape::Circle { centre, radius }, Grip::Move) => Shape::Circle { centre: centre + by, radius },
        (Shape::Rectangle(b), Grip::Move) => Shape::Rectangle(Aabb2 { min: b.min + by, max: b.max + by }),
        // The edge follows the pointer from where it was taken, not from the handle's centre.
        (Shape::Circle { centre, radius }, Grip::Radius) => {
            let taken = (press - centre).len() - radius;
            Shape::Circle { centre, radius: ((press + by - centre).len() - taken).max(LEAST * 0.5) }
        }
        (Shape::Rectangle(b), Grip::Side(side)) => {
            let e = follow_at_least(corners(b), side, handle_at(corners(b), side) + by, symmetric, LEAST);
            Shape::Rectangle(Aabb2 { min: Vec2::new(e[0], e[1]), max: Vec2::new(e[2], e[3]) })
        }
        (shape, _) => shape,
    }
}

/// The region on the sheet, as `drawing.view.edit`'s `boundary_mm` takes it.
fn boundary_mm(shape: Shape) -> Value {
    match shape {
        Shape::Circle { centre, radius } => json!({"circle": {"centre": [centre.x, centre.y], "radius": radius}}),
        Shape::Rectangle(b) => json!({"rectangle": {"min": [b.min.x, b.min.y], "max": [b.max.x, b.max.y]}}),
    }
}

/// The pointer over `grip`. Paper y runs up and the screen's down, so the paper's (1, 1) corner is
/// the screen's north-east: a corner whose sides share a sign resizes north-east to south-west.
fn cursor(grip: Grip) -> CursorIcon {
    match grip {
        Grip::Move => CursorIcon::Move,
        Grip::Radius | Grip::Side((_, 0)) => CursorIcon::ResizeHorizontal,
        Grip::Side((0, _)) => CursorIcon::ResizeVertical,
        Grip::Side((x, y)) if x == y => CursorIcon::ResizeNeSw,
        Grip::Side(_) => CursorIcon::ResizeNwSe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a press at `screen` takes on `shape`, through the grips' one rule.
    fn grip_at(shape: Shape, at: OnScreen, screen: Pos2) -> Option<Grip> {
        crate::drawing_sheet_page::grips::grip_at(&Region { view: 0, shape }, at, screen)
    }

    #[test]
    fn a_radius_handle_keeps_where_it_was_taken_and_a_least_radius() {
        let circle = Shape::Circle { centre: Vec2::new(10.0, 10.0), radius: 5.0 };
        // Taken a millimetre inside the edge: the edge stays a millimetre beyond the pointer.
        let grown = reshape(circle, Grip::Radius, Vec2::new(14.0, 10.0), Vec2::new(4.0, 0.0), false);
        assert_eq!(grown, Shape::Circle { centre: Vec2::new(10.0, 10.0), radius: 9.0 });
        let tiny = reshape(circle, Grip::Radius, Vec2::new(15.0, 10.0), Vec2::new(-5.0, 0.0), false);
        assert_eq!(tiny, Shape::Circle { centre: Vec2::new(10.0, 10.0), radius: LEAST * 0.5 });
    }

    /// The centre handle moves the region. On a region small enough for the centre and the radius
    /// handle to be in reach together, the nearer one wins.
    #[test]
    fn the_centre_handle_moves_and_the_nearer_handle_wins() {
        let at = OnScreen::for_test();
        let circle = Shape::Circle { centre: Vec2::ZERO, radius: 6.0 };
        let near = |x: f64| grip_at(circle, at, at.screen(Vec2::new(x, 0.0)));
        assert_eq!(near(1.0), Some(Grip::Move), "beside the centre");
        assert_eq!(near(5.0), Some(Grip::Radius), "beside the edge");
        assert_eq!(near(-7.0), Some(Grip::Move), "outside, but in reach of the centre");
        let square = Shape::Rectangle(Aabb2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(40.0, 40.0) });
        assert_eq!(handles(square).last(), Some(&(Grip::Move, Vec2::new(20.0, 20.0))), "a rectangle's centre");
        let moved = reshape(square, Grip::Move, Vec2::new(20.0, 20.0), Vec2::new(5.0, -3.0), false);
        assert_eq!(moved, Shape::Rectangle(Aabb2 { min: Vec2::new(5.0, -3.0), max: Vec2::new(45.0, 37.0) }));
    }

    #[test]
    fn each_corner_shows_its_own_diagonal() {
        assert_eq!(cursor(Grip::Side((1, 1))), CursorIcon::ResizeNeSw, "north-east");
        assert_eq!(cursor(Grip::Side((-1, -1))), CursorIcon::ResizeNeSw, "south-west");
        assert_eq!(cursor(Grip::Side((-1, 1))), CursorIcon::ResizeNwSe, "north-west");
        assert_eq!(cursor(Grip::Side((1, -1))), CursorIcon::ResizeNwSe, "south-east");
    }

    /// A small region the engine takes stays small: its edge follows the pointer, not a least size
    /// meant for planes. A rectangle 0.5 mm wide, its right edge moved 0.1 mm out, is 0.6 mm wide;
    /// a circle of radius 0.25, its edge 0.1 mm out, has radius 0.35.
    #[test]
    fn a_small_region_follows_the_pointer() {
        let small = Shape::Rectangle(Aabb2 { min: Vec2::new(0.0, 0.0), max: Vec2::new(0.5, 0.5) });
        let Shape::Rectangle(b) = reshape(small, Grip::Side((1, 0)), Vec2::new(0.5, 0.25), Vec2::new(0.1, 0.0), false) else { panic!("a rectangle") };
        assert!((b.max.x - 0.6).abs() < 1e-12 && b.min.x == 0.0, "{b:?}");
        let circle = Shape::Circle { centre: Vec2::ZERO, radius: 0.25 };
        let Shape::Circle { radius, .. } = reshape(circle, Grip::Radius, Vec2::new(0.25, 0.0), Vec2::new(0.1, 0.0), false) else {
            panic!("a circle")
        };
        assert!((radius - 0.35).abs() < 1e-12, "{radius}");
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(400))]
        /// Fuzz (#32741): a circle or rectangle region, dragged by its centre, its radius or any side
        /// or corner, pressed anywhere and moved any way, stays a region of numbers no smaller than
        /// the least window (a circle half of it across its radius, as its grip keeps it).
        #[test]
        fn any_drag_keeps_a_region_of_at_least_the_least_window(
            circle in proptest::bool::ANY,
            centre in (-1e3f64..1e3, -1e3f64..1e3),
            size in (0.0f64..1e3, 0.0f64..1e3),
            pick in 0usize..10,
            press in (-2e3f64..2e3, -2e3f64..2e3),
            by in (-1e6f64..1e6, -1e6f64..1e6),
            symmetric in proptest::bool::ANY,
        ) {
            let centre = Vec2::new(centre.0, centre.1);
            let half = Vec2::new(size.0.max(LEAST), size.1.max(LEAST)) * 0.5;
            let shape = if circle {
                Shape::Circle { centre, radius: half.x.max(LEAST * 0.5) }
            } else {
                Shape::Rectangle(Aabb2 { min: centre - half, max: centre + half })
            };
            let grip = match pick {
                0 => Grip::Move,
                1 => Grip::Radius,
                k => Grip::Side(HANDLES[(k - 2) % HANDLES.len()]),
            };
            let got = reshape(shape, grip, Vec2::new(press.0, press.1), Vec2::new(by.0, by.1), symmetric);
            match got {
                Shape::Circle { centre, radius } => {
                    proptest::prop_assert!(centre.is_finite() && radius.is_finite(), "{got:?}");
                    proptest::prop_assert!(radius >= LEAST * 0.5, "{got:?}");
                }
                Shape::Rectangle(b) => {
                    proptest::prop_assert!(b.min.is_finite() && b.max.is_finite(), "{got:?}");
                    let least = LEAST * (1.0 - 1e-9) - 1e-9;
                    proptest::prop_assert!(b.max.x - b.min.x >= least && b.max.y - b.min.y >= least, "{got:?}");
                }
            }
        }
    }
}
