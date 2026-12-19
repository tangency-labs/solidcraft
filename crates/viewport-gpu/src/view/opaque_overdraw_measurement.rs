//! Explicit manual measurement of the opaque model pass on overlapping hollow bodies; ignored by
//! normal CI. Set WGPU_BACKEND, VIEWPORT_TEST_GPU=hardware|software and VIEWPORT_BENCH_OUTPUT_DIR.
//!
//! The fixture is welded frames of square hollow tubes (40 × 40 × 2; a table's legs, rails and a
//! brace, 13 tubes a frame), procedural: under most of a tube's pixels lie four of its faces (the
//! outer and inner walls, front and back), and more where tubes cross. The model's triangles are
//! drawn with no face culling, so how much of that the GPU shades depends on whether it can skip
//! the fragments that nearer faces hide. Each picture's resolved pixels are written next to the
//! timings, so two builds can be checked to draw the same pictures.
use super::*;
use serde_json::json;
use solidcraft_viewport::Camera;
use std::{sync::Arc, time::Duration};

const TUBE: f64 = 40.0;
const WALL: f64 = 2.0;
/// A frame's size: length, width and height.
const FRAME: [f64; 3] = [800.0, 500.0, 600.0];

#[test]
#[ignore = "manual timestamp measurement; no CI performance threshold"]
fn measure_opaque_overdraw() -> Result<(), Box<dyn std::error::Error>> {
    let (adapter, _) = crate::select::pick(crate::test_env::policy()).ok_or("no matching adapter")?;
    let info = adapter.get_info();
    // Timestamps at the pass's start and end, as the frame-rate readout takes them (`pass_times`):
    // Apple's GPUs take none between commands.
    let flags = wgpu::Features::TIMESTAMP_QUERY;
    if !adapter.features().contains(flags) {
        return Err("no timestamps".into());
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("opaque overdraw"),
        required_features: flags,
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))?;
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let target = GpuTarget {
        format: wgpu::TextureFormat::Rgba8Unorm,
        depth: Some(wgpu::TextureFormat::Depth24PlusStencil8),
        samples: 4,
        tess: false,
        oit: false,
        edges: false,
    };
    // One frame seen whole, and a rack of nine seen whole, orthographic and iso, each filling about
    // 85% of the view's height.
    let scenes = [
        ("1 frame", 1, Camera { target: Vec3::new(400.0, 250.0, 300.0), distance: 1150.0, ..Default::default() }),
        ("9 frames", 3, Camera { target: Vec3::new(1350.0, 900.0, 300.0), distance: 3200.0, ..Default::default() }),
    ];
    // A body's plain colour with the viewport's material finish off (Preferences › Graphics) and
    // on, as by default, where every opaque face is shaded by `finished`; and the library's "Steel -
    // Satin PBR" (sRGB 158, 164, 172, metallic 1, roughness 0.4), whose brushed metal costs more to
    // shade. The finish is bit 1 of `sky.w`, beside the world's up, as the modeling viewport sends it.
    let satin = Material {
        base: [0.342, 0.371, 0.411],
        metallic: 1.0,
        roughness: 0.4,
        ior: 1.5,
        pbr: true,
        procedure: 0,
        two_sided: false,
        turn: None,
        sphere: false,
    };
    let finishes = [("finish off", None, false), ("plain", None, true), ("satin steel", Some(satin), true)];
    let (samples, warm) = if info.device_type == wgpu::DeviceType::Cpu { (12, 3) } else { (200, 500) };
    // A pair of timestamps for each frame, all resolved once the frames are drawn: on Metal, a
    // pass's end time resolved right after the pass read the pass before's.
    let stamps = 2 * samples as u32;
    let query = device.create_query_set(&wgpu::QuerySetDescriptor { label: None, ty: wgpu::QueryType::Timestamp, count: stamps });
    let buffer = |size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false });
    let resolve = buffer(u64::from(stamps) * 8, wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(u64::from(stamps) * 8, wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let output = std::env::var_os("VIEWPORT_BENCH_OUTPUT_DIR").map(std::path::PathBuf::from).ok_or("set VIEWPORT_BENCH_OUTPUT_DIR")?;
    std::fs::create_dir_all(&output)?;
    let mut rows = Vec::new();
    for (scene_name, side, cam) in &scenes {
        for (finish_name, finish, finished) in &finishes {
            let mut model = GpuScene::default();
            let color = model.color([158, 164, 172, 255]);
            if let Some(m) = finish {
                Arc::make_mut(&mut model.palette).set_material(color, *m);
            }
            let tubes = append_frames(&mut model, *side, color);
            let triangles = model.tris.len() / (3 * TRI_SIZE);
            // A laptop window's working size, and the same window at a Retina display's device pixels.
            for (width, height) in [(1670u32, 838u32), (2770, 1442)] {
                let scene = GpuScene { tris: model.tris.clone(), palette: model.palette.clone(), ..Default::default() };
                let frame = overdraw_frame(scene, cam, width, height, *finished);
                let mut renderer = Renderer::new(&device, target, None);
                let mut encoder = device.create_command_encoder(&Default::default());
                renderer.prepare(&device, &queue, &mut encoder, &frame);
                let submitted = queue.submit([encoder.finish()]);
                device.poll(wgpu::PollType::Wait { submission_index: Some(submitted), timeout: Some(Duration::from_secs(30)) })?;
                let texture = |format, samples, usage| {
                    device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("opaque overdraw target"),
                        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: samples,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                };
                let color_view = texture(target.format, 4, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
                let depth_view =
                    texture(wgpu::TextureFormat::Depth24PlusStencil8, 4, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
                let resolved = texture(target.format, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
                let resolved_view = resolved.create_view(&Default::default());
                let paint = |encoder: &mut wgpu::CommandEncoder, resolve_target: Option<&wgpu::TextureView>, timed: Option<u32>| {
                    let mut pass = encoder
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("opaque overdraw"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &color_view,
                                depth_slice: None,
                                resolve_target,
                                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                            })],
                            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                                view: &depth_view,
                                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                                stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                            }),
                            timestamp_writes: timed.map(|k| wgpu::RenderPassTimestampWrites {
                                query_set: &query,
                                beginning_of_pass_write_index: Some(2 * k),
                                end_of_pass_write_index: Some(2 * k + 1),
                            }),
                            ..Default::default()
                        })
                        .forget_lifetime();
                    renderer.paint(&frame, &mut pass, [0.0, 0.0, width as f32, height as f32]);
                };
                // Back to back, as a view being orbited draws them, so the GPU keeps its clock up
                // (waiting for each frame left it idle between them, and the times jumped between
                // two speeds), after untimed frames that bring it up from the setup's idle (20 of
                // them left the smaller window's runs at two speeds). Frames on the same targets run
                // one after the other.
                let mut last = None;
                for k in 0..(samples + warm) as u32 {
                    let mut encoder = device.create_command_encoder(&Default::default());
                    paint(&mut encoder, None, k.checked_sub(warm as u32));
                    last = Some(queue.submit([encoder.finish()]));
                }
                device.poll(wgpu::PollType::Wait { submission_index: last, timeout: Some(Duration::from_secs(30)) })?;
                let mut encoder = device.create_command_encoder(&Default::default());
                encoder.resolve_query_set(&query, 0..stamps, &resolve, 0);
                encoder.copy_buffer_to_buffer(&resolve, 0, &read, 0, u64::from(stamps) * 8);
                let submitted = queue.submit([encoder.finish()]);
                read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
                device.poll(wgpu::PollType::Wait { submission_index: Some(submitted), timeout: Some(Duration::from_secs(30)) })?;
                let times: Vec<u64> = read.slice(..).get_mapped_range()?.as_chunks::<8>().0.iter().map(|t| u64::from_le_bytes(*t)).collect();
                read.unmap();
                let period = f64::from(queue.get_timestamp_period());
                let mut gpu: Vec<f64> =
                    times.as_chunks::<2>().0.iter().filter(|[a, b]| *a > 0 && b > a).map(|[a, b]| (b - a) as f64 * period / 1e6).collect();
                // The picture, resolved and read back (rows padded to the copy alignment, then trimmed).
                let row = width as usize * 4;
                let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
                let pixels = buffer((padded * height as usize) as u64, wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
                let mut encoder = device.create_command_encoder(&Default::default());
                paint(&mut encoder, Some(&resolved_view), None);
                encoder.copy_texture_to_buffer(
                    resolved.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &pixels,
                        layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: Some(height) },
                    },
                    wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                );
                let submitted = queue.submit([encoder.finish()]);
                pixels.slice(..).map_async(wgpu::MapMode::Read, |_| {});
                device.poll(wgpu::PollType::Wait { submission_index: Some(submitted), timeout: Some(Duration::from_secs(30)) })?;
                let image: Vec<u8> = pixels.slice(..).get_mapped_range()?.chunks(padded).flat_map(|r| r[..row].to_vec()).collect();
                let covered = image.as_chunks::<4>().0.iter().filter(|p| **p != [255, 255, 255, 255]).count();
                let name = format!("opaque-overdraw-{}-{}-{width}x{height}.rgba", scene_name.replace(' ', "-"), finish_name.replace(' ', "-"));
                std::fs::write(output.join(&name), &image)?;
                rows.push(json!({"scene":scene_name,"finish":finish_name,"tubes":tubes,"triangles":triangles,"width":width,"height":height,
                    "pass_gpu_ms":summary(&mut gpu),"covered_share":covered as f64 / f64::from(width * height),"pixels":name}));
            }
        }
    }
    if let Some(error) = pollster::block_on(scope.pop()) {
        return Err(error.to_string().into());
    }
    let result = json!({"adapter":info.name,"backend":format!("{:?}",info.backend),"rows":rows,
        "fixture":"Table frames of 13 square hollow tubes, 40 x 40 x 2 (800 x 500 x 600), procedural: one frame, and nine in a 3 x 3 rack; iso, orthographic; a plain colour with the viewport's material finish off and on (the default), and the library's Steel - Satin PBR with it on.",
        "notes":"The opaque model pass alone: clear, then the model's triangles (no section, no ambient occlusion, as by default), MSAA 4 with stored attachments, frames submitted back to back, timed by the pass's own timestamps; resolve, presentation and readback excluded. pixels: the resolved picture (RGBA8, rows top to bottom, no padding) for comparing builds."});
    std::fs::write(output.join("opaque-overdraw.json"), serde_json::to_vec_pretty(&result)?)?;
    println!("opaque overdraw measured: {} {:?}", info.name, info.backend);
    Ok(())
}

fn summary(values: &mut [f64]) -> serde_json::Value {
    values.sort_by(f64::total_cmp);
    json!({"median":values.get(values.len()/2),"p95":values.get(values.len().saturating_mul(95)/100),"samples":values.len()})
}

/// `side` × `side` table frames in a rack, a tube's width and a bit more apart. Returns how many
/// tubes.
fn append_frames(scene: &mut GpuScene, side: usize, color: PaletteIndex) -> usize {
    let mut tubes = 0;
    for i in 0..side {
        for j in 0..side {
            let at = Vec3::new(i as f64 * (FRAME[0] + 150.0), j as f64 * (FRAME[1] + 150.0), 0.0);
            tubes += append_frame(scene, at, color);
        }
    }
    tubes
}

/// A table frame of square hollow tubes from `at`: four legs, four rails at the top and four at
/// the bottom, and a brace across the middle. Returns how many tubes.
fn append_frame(scene: &mut GpuScene, at: Vec3, color: PaletteIndex) -> usize {
    let ([l, w, h], t) = (FRAME, TUBE);
    let mut tubes = Vec::new();
    for (x, y) in [(0.0, 0.0), (l - t, 0.0), (0.0, w - t), (l - t, w - t)] {
        tubes.push((Vec3::new(x, y, 0.0), 2, h));
    }
    for z in [0.0, h - t] {
        tubes.push((Vec3::new(t, 0.0, z), 0, l - 2.0 * t));
        tubes.push((Vec3::new(t, w - t, z), 0, l - 2.0 * t));
        tubes.push((Vec3::new(0.0, t, z), 1, w - 2.0 * t));
        tubes.push((Vec3::new(l - t, t, z), 1, w - 2.0 * t));
    }
    tubes.push((Vec3::new(t, (w - t) / 2.0, h / 2.0), 0, l - 2.0 * t));
    for &(from, axis, length) in &tubes {
        append_tube(scene, at + from, axis, length, color);
    }
    tubes.len()
}

/// A square hollow tube from `at` (its section's low corner) along `axis` (0 x, 1 y, 2 z): outer
/// and inner walls and its two end rings.
fn append_tube(scene: &mut GpuScene, at: Vec3, axis: usize, length: f64, color: PaletteIndex) {
    // Tube coordinates (along, across, up) to the scene's.
    let place = |a: f64, u: f64, v: f64| {
        let mut p = [0.0; 3];
        p[axis] = a;
        p[(axis + 1) % 3] = u;
        p[(axis + 2) % 3] = v;
        at + Vec3::new(p[0], p[1], p[2])
    };
    let dir = |a: f64, u: f64, v: f64| place(a, u, v) - at;
    let mut quad = |corners: [Vec3; 4], n: Vec3| {
        for i in [0, 1, 2, 0, 2, 3] {
            scene.tri(corners[i].to_f32(), n.to_f32(), color);
        }
    };
    let (s, i0, i1) = (TUBE, WALL, TUBE - WALL);
    // The outer walls, then the inner ones (their normals into the bore).
    for (u, nu, lo, hi) in [(0.0, -1.0, 0.0, s), (s, 1.0, 0.0, s), (i0, 1.0, i0, i1), (i1, -1.0, i0, i1)] {
        quad([place(0.0, u, lo), place(length, u, lo), place(length, u, hi), place(0.0, u, hi)], dir(0.0, nu, 0.0));
        quad([place(0.0, lo, u), place(length, lo, u), place(length, hi, u), place(0.0, hi, u)], dir(0.0, 0.0, nu));
    }
    // Each end's ring: four strips between the outer and inner squares.
    for (a, na) in [(0.0, -1.0), (length, 1.0)] {
        let n = dir(na, 0.0, 0.0);
        quad([place(a, 0.0, 0.0), place(a, s, 0.0), place(a, s, i0), place(a, 0.0, i0)], n);
        quad([place(a, 0.0, i1), place(a, s, i1), place(a, s, s), place(a, 0.0, s)], n);
        quad([place(a, 0.0, i0), place(a, i0, i0), place(a, i0, i1), place(a, 0.0, i1)], n);
        quad([place(a, i1, i0), place(a, s, i0), place(a, s, i1), place(a, i1, i1)], n);
    }
}

fn overdraw_frame(scene: GpuScene, cam: &Camera, width: u32, height: u32, finished: bool) -> Frame {
    let up = cam.up.dir();
    let empty = || Arc::new(std::sync::Mutex::new(None));
    Frame {
        product_lights: None,
        upload_error: None,
        product: false,
        key: 1,
        slot: Arc::new(std::sync::Mutex::new(Some(scene))),
        sketch_key: 0,
        sketch_slot: empty(),
        hl_key: 0,
        hl_slot: empty(),
        pv_key: 0,
        pv_slot: empty(),
        pv_hide: false,
        preview_bounds: None,
        view_proj: cam.view_proj(f64::from(width) / f64::from(height), 3000.0).to_f32(),
        turned_depth: None,
        back: cam.back().to_f32(),
        size_px: [width as f32, height as f32],
        clip: [[0.0; 4]; MAX_SECTION_PLANES],
        clip_hatch: [0; MAX_SECTION_PLANES],
        selection_all: false,
        cap: [0.0; 4],
        images: Vec::new(),
        clouds: Vec::new(),
        analysis: [0.0; 8],
        analysis_colors: [0.0; 44],
        access: None,
        outline: false,
        eye: [0.0; 4],
        ao_radius: 0.0,
        ao_samples: AO_SAMPLES,
        hover_tint: [0.0; 3],
        hover_body: None,
        selection_tint: [0.0; 3],
        hatch: Default::default(),
        sky: [up.x as f32, up.y as f32, up.z as f32, if finished { 2.0 } else { 0.0 }],
        ssaa: 1.0,
        moving: None,
        motions: Default::default(),
        ground: None,
        occlusion: false,
        coarse_lod_px: None,
        edge_px: EDGE_PX,
    }
}
