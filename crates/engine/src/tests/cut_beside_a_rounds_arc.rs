use super::*;

/// A block `size` whose edge along Y at x = 0 is rounded with a radius that goes in straight lines
/// from `radii[0]` at y = 0 over `radii[1]` at the share `at` of the length to `radii[2]`, less the
/// box `corner`, `cut`; hollowed to a wall `wall` with the faces at `open` taken away. The volume
/// after the cut and after the Shell.
struct Part {
    size: [f64; 3],
    radii: [f64; 3],
    at: f64,
    corner: [f64; 3],
    cut: [f64; 3],
    wall: f64,
    open: Value,
}

impl Part {
    fn radius(&self, y: f64) -> f64 {
        let ([from, mid, to], place) = (self.radii, self.at * self.size[1]);
        if y < place { from + (mid - from) * y / place } else { mid + (to - mid) * (y - place) / (self.size[1] - place) }
    }

    /// What the round takes off between two stations: the corner outside a quarter circle,
    /// (1 - pi/4) r^2, over the length. r^2 is of degree 2 on each side of the middle station, so
    /// Simpson's rule is exact there. That the ball's arcs stand across a slope of 0.02 and not
    /// across the edge is left out: under 0.0003 mm3 here.
    fn round(&self, from: f64, to: f64) -> f64 {
        let place = (self.at * self.size[1]).clamp(from, to);
        let part = |a: f64, b: f64| {
            let r2 = |y: f64| self.radius(y) * self.radius(y);
            (b - a) / 6.0 * (r2(a) + 4.0 * r2(0.5 * (a + b)) + r2(b))
        };
        (1.0 - std::f64::consts::FRAC_PI_4) * (part(from, place) + part(place, to))
    }

    /// The closed form of the block, its round and the cut, which starts outside x = 0 and ends
    /// above the top.
    fn cut_volume(&self) -> f64 {
        let ([l, w, h], [x, y, z], [dx, dy, _]) = (self.size, self.corner, self.cut);
        l * w * h - self.round(0.0, w) - ((x + dx) * dy * (h - z) - self.round(y, y + dy))
    }

    fn build(&self) -> [f64; 2] {
        let mut s = Session::default();
        let ([l, w, h], [dx, dy, dz]) = (self.size, self.cut);
        let measure = |s: &mut Session| {
            let m = run(s, "inspect.measure", json!({}));
            let bodies = m["bodies"].as_array().unwrap();
            assert_eq!(bodies.len(), 1, "{m}");
            bodies[0]["volume_mm3"].as_f64().unwrap()
        };
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": h, "operation": "new", "body_name": "P"}));
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0.0, 0.5 * w, h]], "radius": self.radii[0], "type": "variable", "radius2": self.radii[2], "start": [0.0, 0.0, h], "mid": [[self.at, self.radii[1]]], "smooth": false, "body": "P"}),
        );
        run(&mut s, "solid.box", json!({"corner": self.corner, "length": dx, "width": dy, "height": dz, "operation": "cut", "targets": ["P"]}));
        let cut = measure(&mut s);
        run(&mut s, "solid.shell", json!({"body": "P", "faces": self.open, "thickness": self.wall}));
        [cut, measure(&mut s)]
    }
}

/// #44374: a cut whose side stands 2e-7 from the arc between the two pieces of a round whose radius
/// changes. The arc leaves the side's plane by 0.005 in its middle, and the sliver of the round
/// between the two failed the check, so the cut was refused; it is made again with the side ending on
/// the arc. The Shell's volume is the one 0.77.0 gives, and a cut moved by 0.01 mm comes within what
/// the move takes away.
#[test]
fn a_cut_beside_the_arc_where_a_rounds_radius_turns_builds_and_shells() {
    let part = Part {
        size: [34.534, 54.624, 18.254],
        radii: [2.516, 2.4258, 2.516],
        at: 0.6887,
        corner: [-2.028727, 37.619549, 12.315],
        cut: [8.923, 5.147, 6.939],
        wall: 1.482,
        open: json!([]),
    };
    let ([cut, shelled], hollow) = (part.build(), 9563.073149);
    assert!((cut - part.cut_volume()).abs() < 1e-3, "{cut}, not {}", part.cut_volume());
    assert!((shelled - hollow).abs() < 1e-4, "{shelled}, not {hollow}");
}
