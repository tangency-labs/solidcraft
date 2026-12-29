//! Rasterise a compound mark once so translucent strokes have one coverage.

use egui::{Color32, Painter, Pos2, Rect, Shape, epaint::Mesh, pos2};
use tiny_skia::{FillRule, LineCap, LineJoin, Mask, PathBuilder, Stroke, Transform};

#[derive(Default)]
pub(super) struct Coverage {
    outline: PathBuilder,
}

impl Coverage {
    pub(super) fn stroke(&mut self, points: &[Pos2], width: f32, round_caps: bool) {
        let Some((&start, rest)) = points.split_first() else { return };
        let mut path = PathBuilder::new();
        path.move_to(start.x, start.y);
        for point in rest {
            path.line_to(point.x, point.y);
        }
        let cap = if round_caps { LineCap::Round } else { LineCap::Butt };
        let stroke = Stroke { width, line_cap: cap, line_join: LineJoin::Round, ..Stroke::default() };
        if let Some(outline) = path.finish().and_then(|path| path.stroke(&stroke, 2.0)) {
            self.outline.push_path(&outline);
        }
    }

    pub(super) fn circle(&mut self, at: Pos2, radius: f32) {
        self.outline.push_circle(at.x, at.y, radius);
    }

    pub(super) fn triangle(&mut self, [a, b, c]: [Pos2; 3]) {
        self.outline.move_to(a.x, a.y);
        self.outline.line_to(c.x, c.y);
        self.outline.line_to(b.x, b.y);
        self.outline.close();
    }

    pub(super) fn paint(self, painter: &Painter, color: Color32) {
        let Some(path) = self.outline.finish() else { return };
        let bounds = path.bounds();
        let clip = painter.clip_rect().intersect(Rect::from_min_max(pos2(bounds.left(), bounds.top()), pos2(bounds.right(), bounds.bottom())));
        if !clip.is_positive() {
            return;
        }
        let scale = painter.ctx().pixels_per_point();
        let min_px = clip.min.to_vec2() * scale;
        let max_px = clip.max.to_vec2() * scale;
        let min = pos2(min_px.x.floor(), min_px.y.floor());
        let extent = pos2(max_px.x.ceil(), max_px.y.ceil()) - min;
        let (width, height) = (extent.x as usize, extent.y as usize);
        let mut mesh = Mesh::default();
        const TILE: usize = 256;
        for y in (0..height).step_by(TILE) {
            for x in (0..width).step_by(TILE) {
                let origin = min + egui::vec2(x as f32, y as f32);
                let size = [(width - x).min(TILE) as u32, (height - y).min(TILE) as u32];
                paint_tile(&mut mesh, &path, color, origin, size, scale);
            }
        }
        if !mesh.is_empty() {
            painter.add(Shape::mesh(mesh));
        }
    }
}

fn paint_tile(mesh: &mut Mesh, path: &tiny_skia::Path, color: Color32, min: Pos2, [width, height]: [u32; 2], scale: f32) {
    let Some(mut mask) = Mask::new(width, height) else { return };
    let transform = Transform::from_row(scale, 0.0, 0.0, scale, -min.x, -min.y);
    mask.fill_path(path, FillRule::Winding, true, transform);
    // Emit disjoint runs on the device pixel grid. The same transform is
    // used for casing and ink, including exactly horizontal/vertical caps.
    for (y, line) in mask.data().chunks_exact(width as usize).enumerate() {
        let mut x = 0;
        for run in line.chunk_by(|a, b| a == b) {
            let end = x + run.len();
            if run[0] != 0 {
                let at = |x: usize, y: usize| pos2((min.x + x as f32) / scale, (min.y + y as f32) / scale);
                mesh.add_colored_rect(Rect::from_min_max(at(x, y), at(end, y + 1)), color.gamma_multiply(f32::from(run[0]) / 255.0));
            }
            x = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_handle_style_coverage_fills_the_shared_circle_and_triangle() {
        let mut compound = Coverage::default();
        compound.stroke(&[pos2(5.5, 16.5), pos2(20.5, 16.5)], 7.0, true);
        compound.circle(pos2(10.5, 16.5), 5.0);
        compound.triangle([pos2(16.5, 24.5), pos2(28.5, 16.5), pos2(16.5, 8.5)]);
        let path = compound.outline.finish().unwrap();
        let mut mask = Mask::new(32, 32).unwrap();
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        for x in 3..28 {
            assert_eq!(mask.data()[16 * 32 + x], 255, "the contour at x={x} must stay filled");
        }
    }

    #[test]
    fn viewport_handle_style_coverage_keeps_a_long_diagonal_across_tiles() {
        let mut compound = Coverage::default();
        compound.stroke(&[pos2(20.5, 20.5), pos2(600.5, 600.5)], 5.0, true);
        let path = compound.outline.finish().unwrap();
        let mut mesh = Mesh::default();
        for corner in [0.0, 256.0, 512.0] {
            paint_tile(&mut mesh, &path, Color32::WHITE, pos2(corner, corner), [256, 256], 1.0);
        }
        for point in [20.5, 255.5, 256.5, 511.5, 512.5, 600.5] {
            assert!(
                mesh.vertices
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|run| { run[0].color == Color32::WHITE && Rect::from_two_pos(run[0].pos, run[3].pos).contains(pos2(point, point)) })
            );
        }
    }
}
