//! Base-view orientation maths: turning a [`NamedView`] in the paper plane and reading back
//! which named view and in-plane turn a view basis represents.

use cad_geom::view_orientation::{in_plane_degrees, paper_sight, same_sight, turned_looking};
use cad_values::Vec3;
use solidcraft_geom::drawing_view::NamedView;

/// Direction and `up` vectors for `view` turned anticlockwise on paper by an angle whose sine
/// and cosine are `sin` and `cos`.
pub fn rotated_looking(view: NamedView, sin: f64, cos: f64) -> ([f64; 3], [f64; 3]) {
    let basis = view.basis();
    let (direction, up) = turned_looking(basis.x, basis.y, sin, cos);
    (vec3_array(direction), vec3_array(up))
}

/// Which [`NamedView`] a view basis `(x, y)` looks along and its anticlockwise in-plane turn
/// in degrees, when its line of sight matches one of [`NamedView::ALL`].
pub fn match_named_view(x: Vec3, y: Vec3) -> Option<(NamedView, f64)> {
    let dir = paper_sight(x, y);
    for named in NamedView::ALL {
        let base = named.basis();
        if same_sight(dir, paper_sight(base.x, base.y)) {
            return Some((named, in_plane_degrees(y, base.x, base.y)));
        }
    }
    None
}

fn vec3_array(v: Vec3) -> [f64; 3] {
    let clean = |c: f64| if c == 0.0 { 0.0 } else { c };
    [clean(v.x), clean(v.y), clean(v.z)]
}
