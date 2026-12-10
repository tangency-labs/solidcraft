//! A detail view's window as the paper clip its lines and its pictures are cut to (#25425), and
//! that clip moved with its view.

use solidcraft_geom::drawing_detail::Shape;
use solidcraft_geom::paper::Clip;
use solidcraft_math::{Aabb2, Vec2};

/// `window` as a clip, in the window's own coordinates: a sheet's from
/// [`solidcraft_geom::drawing_detail::Detail::window`].
pub fn to_clip(window: Shape) -> Clip {
    match window {
        Shape::Circle { centre, radius } => Clip::Circle { center: centre, radius },
        Shape::Rectangle(Aabb2 { min, max }) => Clip::Rect { min, max },
    }
}

/// `clip` moved `by`, as its view is moved on the sheet.
pub fn moved(clip: Clip, by: Vec2) -> Clip {
    match clip {
        Clip::Rect { min, max } => Clip::Rect { min: min + by, max: max + by },
        Clip::Circle { center, radius } => Clip::Circle { center: center + by, radius },
    }
}

#[cfg(test)]
#[path = "detail_window_tests.rs"]
mod tests;
