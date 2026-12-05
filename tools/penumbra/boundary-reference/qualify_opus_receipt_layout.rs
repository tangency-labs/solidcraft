//! Check the producer normalization offsets against Naga's actual native
//! WGSL layout. No renderer or GPU dispatch.
#[allow(dead_code)]
#[path = "qualify_opus_receipt.rs"]
mod producer;
use naga::{TypeInner, front::wgsl::parse_str};
use producer::{CAMERA_BYTES, FILM_WINDOW_OFFSET, SAMPLE_OFFSET, TILE_DIMS_OFFSET};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("missing native shader path")?;
    let shader = std::fs::read_to_string(path)?;
    let st = shader
        .find("struct OpticalVolume {")
        .ok_or("missing OpticalVolume")?;
    let cam = shader.find("struct Camera {").ok_or("missing Camera")?;
    let end = cam + shader[cam..].find("};").ok_or("unterminated Camera")? + 2;
    let scene = &shader[st..end];
    let module = parse_str(scene).map_err(|e| e.emit_to_string(scene))?;
    let (_, t) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("Camera"))
        .ok_or("camera type missing")?;
    let TypeInner::Struct { members, span } = &t.inner else {
        return Err("Camera mismatches producer".into());
    };
    let offset = |key| {
        members
            .iter()
            .find(|m| m.name.as_deref() == Some(key))
            .unwrap()
            .offset as usize
    };
    assert_eq!(offset("dims"), TILE_DIMS_OFFSET);
    assert_eq!(offset("dims") + 12, SAMPLE_OFFSET);
    assert_eq!(offset("film_window"), FILM_WINDOW_OFFSET);
    assert_eq!(*span as usize, CAMERA_BYTES);
    println!("Native WGSL camera normalization offsets and byte span match receipt producer.");
    Ok(())
}
