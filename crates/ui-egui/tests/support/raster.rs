//! Deterministic software rasterisation of the actual egui meshes and texture uploads.
use egui::{Color32, ColorImage, Rect, TextureId, pos2, vec2};

use super::Harness;
use std::collections::HashMap;

pub fn paint(h: &mut Harness, textures: &mut HashMap<TextureId, ColorImage>, events: Vec<egui::Event>) -> egui::FullOutput {
    paint_at(h, textures, events, vec2(1100.0, 1500.0))
}

pub fn paint_at(h: &mut Harness, textures: &mut HashMap<TextureId, ColorImage>, events: Vec<egui::Event>, size: egui::Vec2) -> egui::FullOutput {
    let time = h.ctx.cumulative_frame_nr() as f64 / 15.0;
    let mut out = h.ctx.run_ui(
        egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| {
            h.app.logic(ui.ctx());
            h.app.ui(ui);
        },
    );
    collect_textures(textures, &mut out);
    out
}

pub fn collect_textures(textures: &mut HashMap<TextureId, ColorImage>, out: &mut egui::FullOutput) {
    for (id, deltas) in &out.textures_delta.set {
        for delta in deltas {
            let egui::ImageData::Color(image) = &delta.image;
            if let Some([x, y]) = delta.pos {
                let dest = textures.get_mut(id).unwrap();
                let dest_width = dest.width();
                for row in 0..image.height() {
                    let dst_off = (y + row) * dest_width + x;
                    let src_off = row * image.width();
                    dest.pixels_mut()[dst_off..dst_off + image.width()].copy_from_slice(&image.pixels()[src_off..src_off + image.width()]);
                }
            } else {
                textures.insert(*id, (**image).clone());
            }
        }
    }
    out.textures_delta.clear();
}

/// Write a standard lossless RGBA PNG using fast compression (pixel-identical to `RgbaImage::save`).
#[allow(dead_code)]
pub fn save_png(image: &image::RgbaImage, path: &std::path::Path) {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let file = std::fs::File::create(path).unwrap();
    let writer = std::io::BufWriter::new(file);
    PngEncoder::new_with_quality(writer, CompressionType::Fast, FilterType::NoFilter)
        .write_image(image.as_raw(), image.width(), image.height(), image::ExtendedColorType::Rgba8)
        .unwrap();
}

#[inline]
fn sample_bilinear(tex_pixels: &[Color32], tw: usize, th: usize, tw_f: f32, th_f: f32, u: f32, v: f32) -> [f32; 4] {
    let tx = (u * tw_f - 0.5).clamp(0.0, tw_f - 1.0);
    let ty = (v * th_f - 0.5).clamp(0.0, th_f - 1.0);
    let ix = tx.floor() as usize;
    let iy = ty.floor() as usize;
    let ix1 = (ix + 1).min(tw - 1);
    let iy1 = (iy + 1).min(th - 1);
    let c00 = tex_pixels[iy * tw + ix];
    let c10 = tex_pixels[iy * tw + ix1];
    let c01 = tex_pixels[iy1 * tw + ix];
    let c11 = tex_pixels[iy1 * tw + ix1];
    if c00 == c10 && c00 == c01 && c00 == c11 {
        let a = c00.to_array();
        const INV255: f32 = 1.0 / 255.0;
        return [a[0] as f32 * INV255, a[1] as f32 * INV255, a[2] as f32 * INV255, a[3] as f32 * INV255];
    }
    let fx = tx.fract();
    let fy = ty.fract();
    let w00 = (1.0 - fx) * (1.0 - fy) * (1.0 / 255.0);
    let w10 = fx * (1.0 - fy) * (1.0 / 255.0);
    let w01 = (1.0 - fx) * fy * (1.0 / 255.0);
    let w11 = fx * fy * (1.0 / 255.0);
    let a00 = c00.to_array();
    let a10 = c10.to_array();
    let a01 = c01.to_array();
    let a11 = c11.to_array();
    [
        a00[0] as f32 * w00 + a10[0] as f32 * w10 + a01[0] as f32 * w01 + a11[0] as f32 * w11,
        a00[1] as f32 * w00 + a10[1] as f32 * w10 + a01[1] as f32 * w01 + a11[1] as f32 * w11,
        a00[2] as f32 * w00 + a10[2] as f32 * w10 + a01[2] as f32 * w01 + a11[2] as f32 * w11,
        a00[3] as f32 * w00 + a10[3] as f32 * w10 + a01[3] as f32 * w01 + a11[3] as f32 * w11,
    ]
}

#[inline]
fn scanline_span(len: u32, w0: f32, dw0: f32, w1: f32, dw1: f32, w2: f32, dw2: f32) -> Option<(u32, u32)> {
    const EPS: f32 = -1e-5;
    let mut xs = 0.0_f32;
    let mut xe = (len - 1) as f32;
    for (v0, dv) in [(w0, dw0), (w1, dw1), (w2, dw2)] {
        if dv > 1e-12 {
            xs = xs.max((EPS - v0) / dv);
        } else if dv < -1e-12 {
            xe = xe.min((EPS - v0) / dv);
        } else if v0 < EPS {
            return None;
        }
    }
    let ix0 = xs.ceil() as i32;
    let ix1 = xe.floor() as i32;
    if ix0 > ix1 {
        return None;
    }
    let start = (ix0.max(0) as u32).min(len);
    let end = ((ix1 + 1).max(0) as u32).min(len);
    (start < end).then_some((start, end))
}

pub fn raster(h: &mut Harness, textures: &HashMap<TextureId, ColorImage>, out: egui::FullOutput) -> image::RgbaImage {
    let ppp = out.pixels_per_point;
    let size = h.ctx.viewport_rect().size();
    let (width, height) = ((size.x * ppp) as u32, (size.y * ppp) as u32);
    raster_sub(h, textures, out, [0, 0], [width, height])
}

/// Rasterise only a sub-rectangle (in physical pixel coordinates) of the viewport, producing
/// pixels identical to `image::imageops::crop_imm(&raster(...), x, y, width, height)`.
#[allow(dead_code)]
pub fn raster_pixels(
    h: &mut Harness,
    textures: &HashMap<TextureId, ColorImage>,
    out: egui::FullOutput,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> image::RgbaImage {
    raster_sub(h, textures, out, [x, y], [width, height])
}

/// Rasterise only a logical-point sub-rectangle of the viewport, producing pixels identical to
/// cropping `raster(h, textures, out)` at `(rect.left()*ppp, rect.top()*ppp, rect.width()*ppp, rect.height()*ppp)`.
#[allow(dead_code)]
pub fn raster_rect(h: &mut Harness, textures: &HashMap<TextureId, ColorImage>, out: egui::FullOutput, rect: Rect) -> image::RgbaImage {
    let ppp = out.pixels_per_point;
    let size = h.ctx.viewport_rect().size();
    let (full_w, full_h) = ((size.x * ppp) as u32, (size.y * ppp) as u32);
    let x = (rect.left() * ppp).max(0.0) as u32;
    let y = (rect.top() * ppp).max(0.0) as u32;
    let w = ((rect.width() * ppp) as u32).min(full_w.saturating_sub(x));
    let h_px = ((rect.height() * ppp) as u32).min(full_h.saturating_sub(y));
    raster_sub(h, textures, out, [x, y], [w, h_px])
}

fn raster_sub(
    h: &mut Harness,
    textures: &HashMap<TextureId, ColorImage>,
    out: egui::FullOutput,
    origin: [u32; 2],
    dims: [u32; 2],
) -> image::RgbaImage {
    let ppp = out.pixels_per_point;
    let [ox, oy] = origin;
    let [out_w, out_h] = dims;
    let mut pixels = vec![255u8; (out_w as usize) * (out_h as usize) * 4];
    if out_w == 0 || out_h == 0 {
        return image::RgbaImage::from_raw(out_w, out_h, pixels).unwrap();
    }
    let ox_f = ox as f32;
    let oy_f = oy as f32;
    let max_x_f = (ox + out_w) as f32;
    let max_y_f = (oy + out_h) as f32;
    let primitives = h.ctx.tessellate(out.shapes, out.pixels_per_point);
    for clipped in primitives {
        let egui::epaint::Primitive::Mesh(mesh) = clipped.primitive else { continue };
        let Some(texture) = textures.get(&mesh.texture_id) else { continue };
        let clip = clipped.clip_rect * ppp;
        let clip_l = clip.left().max(ox_f);
        let clip_r = clip.right().min(max_x_f);
        let clip_t = clip.top().max(oy_f);
        let clip_b = clip.bottom().min(max_y_f);
        if clip_l >= clip_r || clip_t >= clip_b {
            continue;
        }
        let tex_pixels = texture.pixels();
        let tw = texture.width();
        let th = texture.height();
        let tw_f = tw as f32;
        let th_f = th as f32;
        let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
        for indices in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [indices[0], indices[1], indices[2]].map(|i| {
                let mut v = mesh.vertices[i as usize];
                v.pos = pos2(v.pos.x * ppp, v.pos.y * ppp);
                v
            });
            let area = cross(b.pos - a.pos, c.pos - a.pos);
            if area.abs() < 1e-6 {
                continue;
            }
            let left = a.pos.x.min(b.pos.x).min(c.pos.x).max(clip_l).floor() as u32;
            let right = a.pos.x.max(b.pos.x).max(c.pos.x).min(clip_r).ceil() as u32;
            let top = a.pos.y.min(b.pos.y).min(c.pos.y).max(clip_t).floor() as u32;
            let bottom = a.pos.y.max(b.pos.y).max(c.pos.y).min(clip_b).ceil() as u32;
            let left = left.max(ox);
            let right = right.min(ox + out_w);
            let top = top.max(oy);
            let bottom = bottom.min(oy + out_h);
            if left >= right || top >= bottom {
                continue;
            }
            let len = right - left;
            let inv_area = 1.0 / area;
            let dw0_dx = (b.pos.y - c.pos.y) * inv_area;
            let dw1_dx = (c.pos.y - a.pos.y) * inv_area;
            let dw2_dx = (a.pos.y - b.pos.y) * inv_area;
            let dw0_dy = (c.pos.x - b.pos.x) * inv_area;
            let dw1_dy = (a.pos.x - c.pos.x) * inv_area;
            let dw2_dy = (b.pos.x - a.pos.x) * inv_area;
            let p0 = pos2(left as f32 + 0.5, top as f32 + 0.5);
            let mut row_w0 = cross(b.pos - p0, c.pos - p0) * inv_area;
            let mut row_w1 = cross(c.pos - p0, a.pos - p0) * inv_area;
            let mut row_w2 = cross(a.pos - p0, b.pos - p0) * inv_area;

            let same_color = a.color == b.color && b.color == c.color;
            let same_uv = a.uv == b.uv && b.uv == c.uv;
            if same_color && same_uv {
                let tex = sample_bilinear(tex_pixels, tw, th, tw_f, th_f, a.uv.x, a.uv.y);
                let col = a.color.to_array();
                let s0 = tex[0] * col[0] as f32;
                let s1 = tex[1] * col[1] as f32;
                let s2 = tex[2] * col[2] as f32;
                let sa = tex[3] * (col[3] as f32 / 255.0);
                if s0 == 0.0 && s1 == 0.0 && s2 == 0.0 && sa == 0.0 {
                    continue;
                }
                if sa >= 1.0 {
                    let fill = if tex[0] == 1.0 && tex[1] == 1.0 && tex[2] == 1.0 {
                        [col[0], col[1], col[2], 255]
                    } else {
                        [s0.clamp(0.0, 255.0) as u8, s1.clamp(0.0, 255.0) as u8, s2.clamp(0.0, 255.0) as u8, 255]
                    };
                    for y in top..bottom {
                        if let Some((xs, xe)) = scanline_span(len, row_w0, dw0_dx, row_w1, dw1_dx, row_w2, dw2_dx) {
                            let row_base = ((y - oy) as usize * out_w as usize + (left - ox + xs) as usize) * 4;
                            let span = &mut pixels[row_base..row_base + (xe - xs) as usize * 4];
                            for px in span.as_chunks_mut::<4>().0 {
                                px.copy_from_slice(&fill);
                            }
                        }
                        row_w0 += dw0_dy;
                        row_w1 += dw1_dy;
                        row_w2 += dw2_dy;
                    }
                } else {
                    let inv_a = 1.0 - sa;
                    for y in top..bottom {
                        if let Some((xs, xe)) = scanline_span(len, row_w0, dw0_dx, row_w1, dw1_dx, row_w2, dw2_dx) {
                            let row_base = ((y - oy) as usize * out_w as usize + (left - ox + xs) as usize) * 4;
                            let span = &mut pixels[row_base..row_base + (xe - xs) as usize * 4];
                            for px in span.as_chunks_mut::<4>().0 {
                                px[0] = (s0 + px[0] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                                px[1] = (s1 + px[1] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                                px[2] = (s2 + px[2] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                            }
                        }
                        row_w0 += dw0_dy;
                        row_w1 += dw1_dy;
                        row_w2 += dw2_dy;
                    }
                }
            } else if same_color {
                let col_arr = a.color.to_array();
                if col_arr == [0, 0, 0, 0] {
                    continue;
                }
                let c0 = col_arr[0] as f32;
                let c1 = col_arr[1] as f32;
                let c2 = col_arr[2] as f32;
                let ca = col_arr[3] as f32 / 255.0;
                let du_dx = a.uv.x * dw0_dx + b.uv.x * dw1_dx + c.uv.x * dw2_dx;
                let dv_dx = a.uv.y * dw0_dx + b.uv.y * dw1_dx + c.uv.y * dw2_dx;
                let white_axis_1to1 = col_arr == [255, 255, 255, 255] && dv_dx.abs() < 1e-6 && (du_dx * tw_f - 1.0).abs() < 1e-3;
                for y in top..bottom {
                    if let Some((xs, xe)) = scanline_span(len, row_w0, dw0_dx, row_w1, dw1_dx, row_w2, dw2_dx) {
                        let xsf = xs as f32;
                        let w0 = row_w0 + dw0_dx * xsf;
                        let w1 = row_w1 + dw1_dx * xsf;
                        let w2 = row_w2 + dw2_dx * xsf;
                        let mut u = a.uv.x * w0 + b.uv.x * w1 + c.uv.x * w2;
                        let mut v = a.uv.y * w0 + b.uv.y * w1 + c.uv.y * w2;
                        let row_base = ((y - oy) as usize * out_w as usize + (left - ox + xs) as usize) * 4;
                        let span = &mut pixels[row_base..row_base + (xe - xs) as usize * 4];
                        if white_axis_1to1 {
                            let tx0 = (u * tw_f - 0.5).clamp(0.0, tw_f - 1.0);
                            let ty = (v * th_f - 0.5).clamp(0.0, th_f - 1.0);
                            let ix0 = tx0.round() as usize;
                            let iy = ty.round() as usize;
                            let n_px = (xe - xs) as usize;
                            if (tx0 - ix0 as f32).abs() < 1e-2 && (ty - iy as f32).abs() < 1e-2 && ix0 + n_px <= tw && iy < th {
                                let src = &tex_pixels[iy * tw + ix0..iy * tw + ix0 + n_px];
                                for (px, c) in span.as_chunks_mut::<4>().0.iter_mut().zip(src) {
                                    let s = c.to_array();
                                    if s[3] == 255 {
                                        px[0] = s[0];
                                        px[1] = s[1];
                                        px[2] = s[2];
                                    } else if s[3] > 0 || s[0] > 0 || s[1] > 0 || s[2] > 0 {
                                        let inv_a = 1.0 - s[3] as f32 * (1.0 / 255.0);
                                        px[0] = (s[0] as f32 + px[0] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                                        px[1] = (s[1] as f32 + px[1] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                                        px[2] = (s[2] as f32 + px[2] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                                    }
                                }
                                row_w0 += dw0_dy;
                                row_w1 += dw1_dy;
                                row_w2 += dw2_dy;
                                continue;
                            }
                        }
                        for px in span.as_chunks_mut::<4>().0 {
                            let tex = sample_bilinear(tex_pixels, tw, th, tw_f, th_f, u, v);
                            let sa = tex[3] * ca;
                            if sa > 0.0 || tex[0] > 0.0 || tex[1] > 0.0 || tex[2] > 0.0 {
                                let inv_a = 1.0 - sa;
                                px[0] = (tex[0] * c0 + px[0] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                                px[1] = (tex[1] * c1 + px[1] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                                px[2] = (tex[2] * c2 + px[2] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                            }
                            u += du_dx;
                            v += dv_dx;
                        }
                    }
                    row_w0 += dw0_dy;
                    row_w1 += dw1_dy;
                    row_w2 += dw2_dy;
                }
            } else {
                let ca = a.color.to_array().map(f32::from);
                let cb = b.color.to_array().map(f32::from);
                let cc = c.color.to_array().map(f32::from);
                for y in top..bottom {
                    if let Some((xs, xe)) = scanline_span(len, row_w0, dw0_dx, row_w1, dw1_dx, row_w2, dw2_dx) {
                        let xsf = xs as f32;
                        let mut w0 = row_w0 + dw0_dx * xsf;
                        let mut w1 = row_w1 + dw1_dx * xsf;
                        let mut w2 = row_w2 + dw2_dx * xsf;
                        let row_base = ((y - oy) as usize * out_w as usize + (left - ox + xs) as usize) * 4;
                        let span = &mut pixels[row_base..row_base + (xe - xs) as usize * 4];
                        for px in span.as_chunks_mut::<4>().0 {
                            let u = a.uv.x * w0 + b.uv.x * w1 + c.uv.x * w2;
                            let v = a.uv.y * w0 + b.uv.y * w1 + c.uv.y * w2;
                            let tex = sample_bilinear(tex_pixels, tw, th, tw_f, th_f, u, v);
                            let sa = tex[3] * (ca[3] * w0 + cb[3] * w1 + cc[3] * w2) / 255.0;
                            let inv_a = 1.0 - sa;
                            px[0] = (tex[0] * (ca[0] * w0 + cb[0] * w1 + cc[0] * w2) + px[0] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                            px[1] = (tex[1] * (ca[1] * w0 + cb[1] * w1 + cc[1] * w2) + px[1] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                            px[2] = (tex[2] * (ca[2] * w0 + cb[2] * w1 + cc[2] * w2) + px[2] as f32 * inv_a).clamp(0.0, 255.0) as u8;
                            w0 += dw0_dx;
                            w1 += dw1_dx;
                            w2 += dw2_dx;
                        }
                    }
                    row_w0 += dw0_dy;
                    row_w1 += dw1_dy;
                    row_w2 += dw2_dy;
                }
            }
        }
    }
    image::RgbaImage::from_raw(out_w, out_h, pixels).unwrap()
}
