//! Isolated Vulkan replay: lifted production input helpers, experimental exact picker.
use std::{fs, path::Path, time::Duration};
use wgpu::{BufferUsages as B, util::DeviceExt};
type R<T> = Result<T, Box<dyn std::error::Error>>;
fn main() -> R<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 3 && args.len() != 4 {
        return Err("expected fixture-dir output device-mode [boundaries|transverse]".into());
    }
    let path = Path::new(&args[0]);
    let software = match args[2].to_str() {
        Some("software") => true,
        Some("radeon") => false,
        _ => return Err("unrecognized adapter mode".into()),
    };
    let (a_len, b_len, output_len, groups) = match args.get(3).and_then(|mode| mode.to_str()) {
        None => (4096, 16000, 48000, 8),
        Some("boundaries") => {
            let bytes = fs::metadata(path.join("queries.bin"))?.len();
            if !bytes.is_multiple_of(32) || !(32..=32 * 4096).contains(&bytes) {
                return Err("unbounded finite-light boundary fixture".into());
            }
            let n = bytes / 32;
            (4096, bytes as usize, 96 * n, n.div_ceil(64) as u32)
        }
        Some("transverse") => {
            let bytes = fs::metadata(path.join("studios.bin"))?.len();
            if !bytes.is_multiple_of(64) || !(64..=64 * 1024).contains(&bytes) {
                return Err("unbounded transverse fixture".into());
            }
            let n = bytes / 64;
            (
                bytes as usize,
                (48 * n) as usize,
                16 * n,
                n.div_ceil(64) as u32,
            )
        }
        Some(_) => return Err("unrecognized fixture mode".into()),
    };
    if fs::metadata(path.join("studios.bin"))?.len() != a_len as u64
        || fs::metadata(path.join("queries.bin"))?.len() != b_len as u64
        || fs::metadata(path.join("replay.wgsl"))?.len() > 65536
    {
        return Err("fixture shape changed".into());
    }
    let studios = fs::read(path.join("studios.bin"))?;
    let queries = fs::read(path.join("queries.bin"))?;
    let shader = fs::read_to_string(path.join("replay.wgsl"))?;
    if studios.len() != a_len || queries.len() != b_len || shader.len() > 65536 {
        return Err("fixture shape changed".into());
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: None,
        force_fallback_adapter: software,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    if (software && info.device_type != wgpu::DeviceType::Cpu)
        || (!software && !info.name.contains("9070 XT"))
    {
        return Err(format!("wrong adapter {info:?}").into());
    }
    eprintln!("{info:?}");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let up = |contents| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage: B::STORAGE,
        })
    };
    let storage = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: output_len,
            usage,
            mapped_at_creation: false,
        })
    };
    let (a, b, c, read) = (
        up(&studios),
        up(&queries),
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &vec![0xff; output_len as usize],
            usage: B::STORAGE | B::COPY_SRC,
        }),
        storage(B::MAP_READ | B::COPY_DST),
    );
    let entries = [&a, &b, &c]
        .into_iter()
        .enumerate()
        .map(|(i, f)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: f.as_entire_binding(),
        })
        .collect::<Vec<_>>();
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    if let Some(error) = pollster::block_on(scope.pop()) {
        return Err(error.into());
    }
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(groups, 1, 1);
    }
    enc.copy_buffer_to_buffer(&c, 0, &read, 0, output_len);
    let sub = queue.submit([enc.finish()]);
    let slice = read.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(sub),
        timeout: Some(Duration::from_secs(30)),
    })?;
    rx.recv_timeout(Duration::from_secs(5))??;
    use std::io::Write;
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(Path::new(&args[1]))?
        .write_all(&slice.get_mapped_range()?)?;
    Ok(())
}
