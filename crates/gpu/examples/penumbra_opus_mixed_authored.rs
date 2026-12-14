//! Exact original OPUS IV: geometry and authored atlas in a bounded isolated host.
use serde_json::{Value, json};
use solidcraft_engine::{
    Session,
    render_preparation::{Kind, finish_retained, prepare},
};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CancelToken, CpuHost, JobId, Phase};
use std::{error::Error, fs, path::Path, time::Duration};

fn capture(s: &mut Session, p: &Value, o: &Path, k: &str) -> Result<(Vec<u8>, Vec<u8>), Box<dyn Error>> {
    let checked = s.execute("render.preflight", p)?;
    assert_eq!(checked["resolved"]["executor"], wavefront::EXECUTOR_ID);
    fs::write(o.join(format!("{k}-preflight.json")), serde_json::to_vec_pretty(&checked)?)?;
    let mut capsule = prepare(s.scratch(), Kind::Start, p.clone(), CancelToken::default())?;
    let submitted = finish_retained(s, &mut capsule)?;
    let id: JobId = serde_json::from_value(submitted["job"].clone())?;
    let h = s.render_job_handle(id)?;
    let status = h.wait_timeout(Duration::from_secs(120))?;
    if status.progress.phase != Phase::Completed {
        return Err(format!("{k}: {:?}", status.error).into());
    }
    let frame = h.frame()?.ok_or("missing frame")?;
    let png = frame.png().to_vec();
    let exr = frame.linear_exr().ok_or("missing master")?.to_vec();
    fs::write(o.join(format!("{k}.png")), &png)?;
    fs::write(o.join(format!("{k}.exr")), &exr)?;
    fs::write(o.join(format!("{k}.json")), serde_json::to_vec_pretty(&status)?)?;
    Ok((png, exr))
}
fn refusal(s: &mut Session, input: &Value, guard: &str) -> Result<Value, Box<dyn Error>> {
    let mut matched = Vec::new();
    for command in ["render.preflight", "render.start"] {
        match s.execute(command, input) {
            Err(e) if e.to_string().contains(guard) => matched.push(e.to_string()),
            other => return Err(format!("{command} failed the {guard} witness: {other:?}").into()),
        }
    }
    assert_eq!(matched[0].replace("render.preflight", "render.start"), matched[1]);
    Ok(json!(matched))
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    use solidcraft_engine::doc::{apply_point, apply_vector, render_resources::HdrId};
    use solidcraft_kernel_api::Vec3;
    let a: Vec<_> = std::env::args_os().collect();
    let geometry_audit = false;
    let full_studio = true;
    let full = true;
    let presentation = false;
    let detail = a.get(5).is_some_and(|x| x == "--detail");
    let quality = a.get(5).is_some_and(|x| x == "--quality");
    let quality_wide = a.get(5).is_some_and(|x| x == "--quality-wide");
    let detail = detail || quality;
    let quality = quality || quality_wide;
    if !(a.len() == 5 || a.len() == 6 && (detail || quality)) {
        return Err("usage: penumbra_opus_mixed SUBSET.sc PROVENANCE.json REPO_ROOT NEW_OUT".into());
    }
    let bytes = fs::read(&a[1])?;
    assert!(bytes.len() < (8 << 20));
    let info: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    assert_eq!(HdrId::of(&bytes).to_string(), info["subset_sha256"].as_str().ok_or("subset sha")?);
    let bodies = info["bodies"].as_u64().ok_or("bodies")? as usize;
    let triangle_count = info["triangles"].as_u64().ok_or("triangles")?;
    let triangle_range = if full { 400001..=550000 } else { 150001..=400000 };
    assert!(triangle_range.contains(&triangle_count));
    assert_eq!(info["unique_maps"], if full { 74 } else { 29 });
    let no_coats = Vec::new();
    let coats = info["coats"].as_array().unwrap_or(&no_coats);
    assert!(matches!(coats.len(), 0 | 6));
    if full {
        assert_eq!(info["retained_source_transfer_feature_ids"], json!([89]));
        assert_eq!(coats.len(), 6);
    }
    let mut scene = Session::new(solidcraft_io::read_design(&bytes)?);
    scene.set_render_job_host(Some(CpuHost::cooperative()))?;
    let original_doc = scene.doc.to_json();
    let out = Path::new(&a[4]);
    fs::create_dir(out)?;
    let inv = scene.execute("render.scene", &json!({}))?;
    assert_eq!(inv["bodies"].as_array().ok_or("native rows")?.len(), bodies);
    let world = scene.world_state()?;
    let meshes = solidcraft_engine::product_scene::extract(&scene)?;
    let source_rows = info["native_scene"].as_array().ok_or("source rows")?;
    let actual = inv["bodies"].as_array().ok_or("actual rows")?;
    assert_eq!(source_rows.len(), bodies);
    assert_eq!(actual.len(), bodies);
    for w in source_rows {
        let n = actual.iter().position(|b| b["stable_target"] == w["stable_target"] && b["name"] == w["name"]).ok_or("exact native target")?;
        for key in ["name", "bounds", "triangles", "opacity", "face_appearances", "color"] {
            assert_eq!(actual[n][key], w[key], "{}:{key}", w["name"]);
        }
        let name = w["name"].as_str().ok_or("body name")?;
        let source = &info["original_appearance"][name]["pbr"];
        if !source.is_null() {
            let surface = meshes.meshes[n].surface.ok_or("source PBR")?;
            assert_eq!(surface.roughness(), source["roughness"].as_f64().ok_or("roughness")?);
            assert_eq!(surface.metallic(), source["metallic"].as_f64().ok_or("metallic")?);
            assert_eq!(surface.dielectric_ior(), source["dielectric_ior"].as_f64().ok_or("IOR")?);
        }
    }
    if geometry_audit {
        use solidcraft_geom::Vec3Geom;
        let origin = Vec3::new(-110., -30., 145.);
        let mut results = Vec::new();
        for b in &meshes.meshes {
            let mut original_zero = 0;
            let mut float_zero_only = 0;
            let mut examples = Vec::new();
            for (i, t) in b.mesh.triangles.iter().enumerate() {
                let input = t.map(|j| b.mesh.positions[j as usize]);
                let base = input.map(|v| v - origin).map(|p| [p.x as f32, p.y as f32, p.z as f32]);
                let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
                let [x, y, z] = sub(base[1], base[0]);
                let [a, b, c] = sub(base[2], base[0]);
                let n = [y * c - z * b, z * a - x * c, x * b - y * a];
                let nsq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
                if nsq <= 1e-20 {
                    let before = (input[1] - input[0]).cross(input[2] - input[0]);
                    let before = before.dot(before);
                    if before == 0. {
                        original_zero += 1;
                    } else {
                        float_zero_only += 1;
                    }
                    if examples.len() < 12 {
                        examples.push(json!({"triangle_index":i,"mesh_vertex_ids":t,
                            "positions_world":input,"f64_area_squared_times_four":before,"f32_area_squared_times_four":nsq,
                            "duplicate_world_corners":input[0]==input[1]||input[0]==input[2]||input[1]==input[2]}));
                    }
                }
            }
            if original_zero + float_zero_only > 0 {
                results.push(json!({"body":b.name,"original_zero_area":original_zero,"narrowed_or_floor_only":float_zero_only,"examples":examples}));
            }
        }
        let result = json!({"authored_geometry_sha_verified":true,"triangles":triangle_count,"bodies":bodies,"reported_degenerates":results});
        fs::write(out.join("geometry-audit.json"), serde_json::to_vec_pretty(&result)?)?;
        println!("{result}");
        return Ok(());
    }
    let mut mapped = Vec::new();
    let mut atlas = std::collections::BTreeSet::new();
    let point = |v: &Value| -> Result<Vec3, Box<dyn Error>> {
        let q: [f64; 3] = serde_json::from_value(v.clone())?;
        Ok(Vec3::new(q[0], q[1], q[2]))
    };
    let arr = |v: Vec3| [v.x, v.y, v.z];
    for p in info["bindings"].as_array().ok_or("bindings")? {
        let n = actual.iter().position(|b| b["stable_target"] == p["target"]).ok_or("actual mapped target")?;
        let name = actual[n]["name"].as_str().ok_or("exact native title")?;
        let placement = &world.body(name).ok_or("exact world target")?.source_transform;
        let local = &p["local_frame"];
        // Same coordinate and flip convention as the built-in saved binding resolver.
        let frame = json!({"origin":arr(apply_point(placement,point(&local["origin"])?)),
                         "u":arr(apply_vector(placement,point(&local["u"])?)),
                         "v":arr(apply_vector(placement,point(&local["v"])?))});
        let id = p["source"]["id"].as_str().ok_or("catalog id")?;
        assert!(id.len() == 8 && id.starts_with("SURF-") && id[5..].bytes().all(|b| b.is_ascii_digit()));
        let mut wire = json!({"body_index":n,"body_name":name,"base_color_mode":"replace","flip_v":true,
                            "frame":frame,"normal_strength":p["normal_strength"]});
        for (field, role, sha) in [
            ("base_color_srgb", "base_color", "base_color_sha256"),
            ("normal_opengl", "normal_open_gl", "normal_sha256"),
            ("roughness_linear", "roughness", "roughness_sha256"),
            ("metallic_linear", "metallic", "metallic_sha256"),
        ] {
            let from_root = Path::new(&a[3]);
            let root = if id == "SURF-027" && role == "base_color" {
                from_root.join("crates/doc/inputs")
            } else if id == "SURF-001" {
                from_root.join("crates/render/inputs")
            } else {
                from_root.to_owned()
            };
            let resource = root.join("assets/render/starter/materials/exports").join(id).join(format!("{role}.png"));
            let observed = HdrId::of(&fs::read(resource)?).to_string();
            assert_eq!(observed, p["source"][sha].as_str().ok_or("expected digest")?);
            atlas.insert((role, observed));
            wire[field] = json!(format!("builtin://{id}/{role}"));
        }
        mapped.push(wire);
    }
    assert_eq!(
        mapped.len(),
        if full {
            104
        } else if coats.is_empty() {
            26
        } else {
            30
        }
    );
    for c in coats {
        assert!(actual.iter().any(|b| b["stable_target"] == c["target"]));
    }
    let mapped_count = mapped.len();
    assert_eq!(atlas.len(), if full { 74 } else { 29 });
    let tris: u64 = actual.iter().map(|b| b["triangles"].as_u64().unwrap()).sum();
    assert_eq!(tris, triangle_count);
    let mut p = json!({"progressive":true,"experimental_executor":"wavefront_v2","samples":24,"max_depth":8,"seed":37,
         "linear_exr":true,"metal_energy_compensation":true,
         "settings":{"width":432,"height":272,"camera":{"target":[-110,-30,145],"yaw":-0.31,"pitch":0.45,"distance":1660,"fov":0.60},"background":[13,17,29]},
         "lighting":{"environment":[0.19,0.22,0.30],"area_lights":[
            {"center":[-370,-350,660],"u":[0,255,0],"v":[250,0,0],"radiance":[5.1,4.0,3.2]},
            {"center":[210,80,540],"u":[0,135,0],"v":[160,0,0],"radiance":[3.2,4.4,6.1]},
            {"center":[170,-430,190],"u":[140,0,0],"v":[0,0,110],"radiance":[2.8,3.2,4.2]}]}});
    if presentation {
        p["samples"] = json!(48);
        p["settings"]["exposure_ev"] = json!(0.65);
        p["settings"]["width"] = json!(480);
        p["settings"]["height"] = json!(272);
        p["settings"]["camera"]["distance"] = json!(1550.0);
    }
    if full {
        p["samples"] = json!(if full_studio { 48 } else { 16 });
        p["settings"]["width"] = json!(if full_studio { 480 } else { 400 });
        p["settings"]["height"] = json!(if full_studio { 272 } else { 240 });
        p["settings"]["exposure_ev"] = json!(0.65);
    }
    p["raytrace"] = json!({"textures":mapped});
    if !coats.is_empty() {
        p["settings"]["coats"] = json!(coats);
    }
    if detail {
        p["settings"]["camera"] = json!({"target":[-44.0,-20.0,56.0],"yaw":-0.31,
            "pitch":0.44,"distance":420.0,"fov":0.48});
    }
    let authored_optics = info["optics_from_original"].as_array().ok_or("optics")?;
    assert_eq!(authored_optics.len(), 2);
    assert_eq!(bodies, 346);
    p["settings"]["optics"] = Value::Array(authored_optics.clone());
    let mut old = Session::new(solidcraft_io::read_design(&bytes)?);
    old.set_render_job_host(Some(CpuHost::cooperative()))?;
    old.register_render_job_host(wavefront::extended_authored_benchmark_host()?)?;
    let old_check = old.execute("render.preflight", &p).err().ok_or("opaque-only profile unexpectedly accepted full optics")?.to_string();
    let old_start = old.execute("render.start", &p).err().ok_or("opaque-only profile unexpectedly started full optics")?.to_string();
    assert_eq!(old_check.replace("render.preflight", "render.start"), old_start);
    scene.register_render_job_host(if quality {
        wavefront::mixed_authored_glass_quality_benchmark_host()?
    } else {
        wavefront::mixed_authored_glass_benchmark_host()?
    })?;
    let original_proxy_refused = refusal(&mut scene, &p, "straight transparent shadows")?;
    for a in p["settings"]["optics"].as_array_mut().ok_or("staged optics")? {
        assert_eq!(a["optics"]["shadow_transmission"], true);
        a["optics"]["shadow_transmission"] = json!(false);
    }
    let mut no_map = p.clone();
    no_map["raytrace"].as_object_mut().unwrap().remove("textures");
    let no_map_refused = refusal(&mut scene, &no_map, "requires an opaque atlas")?;
    let mut over = p.clone();
    over["samples"] = json!(49);
    let oversampling_refused = if quality { Value::Null } else { refusal(&mut scene, &over, "48 samples")? };
    if quality {
        let mut too_many = p.clone();
        too_many["samples"] = json!(193);
        refusal(&mut scene, &too_many, "192 samples")?;
        let mut proxy = p.clone();
        proxy["settings"]["optics"] = Value::Array(authored_optics.clone());
        refusal(&mut scene, &proxy, "straight transparent shadows")?;
        for (samples, seed) in if quality_wide { vec![(192, 37)] } else { vec![(48, 37), (48, 113), (192, 37), (192, 113)] } {
            let mut arm = p.clone();
            arm["samples"] = json!(samples);
            arm["seed"] = json!(seed);
            capture(&mut scene, &arm, out, &format!("quality-{samples}-{seed}"))?;
        }
        assert_eq!(scene.doc.to_json(), original_doc);
        return Ok(());
    }
    let check = scene.execute("render.preflight", &p)?;
    let limit = check["admission"]["estimated_total_bytes"].as_u64().ok_or("checked total")?;
    assert!(limit <= 768 << 20);
    assert_eq!(check["admission"]["triangles"], tris);
    fs::write(out.join("checked.json"), serde_json::to_vec_pretty(&check)?)?;
    let enabled = capture(&mut scene, &p, out, "mixed-opus")?;
    let mut matched = p.clone();
    for a in matched["settings"]["optics"].as_array_mut().ok_or("staged optics")? {
        a["optics"]["ior"] = json!(1.0);
        a["optics"]["absorption_per_mm"] = json!([0.0, 0.0, 0.0]);
    }
    let unity = capture(&mut scene, &matched, out, "matched-opus")?;
    assert_ne!(enabled.0, unity.0);
    assert_ne!(enabled.1, unity.1);
    assert_eq!(scene.doc.to_json(), original_doc);
    fs::write(out.join("combined-parameters.json"), serde_json::to_vec_pretty(&p)?)?;
    fs::write(
        out.join("verified-combined.json"),
        serde_json::to_vec_pretty(&json!({
            "true_opus_source_positions_and_targets_match":true,"triangles":triangle_count,"bodies":bodies,
            "distinct_role_map_digests":atlas,"authored_mapped_targets":mapped_count,"remaining_bodies_genuinely_unbound":bodies-mapped_count-2,
            "original_coats":coats,"original_optics":authored_optics,"unity_optical_control_changed_linear_and_display":true,
            "original_proxy_refused_check_and_start":original_proxy_refused,"no_map_refused_check_and_start":no_map_refused,"oversampling_refused_check_and_start":oversampling_refused,
            "previous_opaque_profile_refused_check_and_start":old_check,"full_authored_opaque_plus_two_disjoint_original_glass_meshes":true,
            "retained_source_transfer_feature_ids":info["retained_source_transfer_feature_ids"],
            "native_admission_total_estimate_bytes":limit,"original_design_unmodified":true
        }))?,
    )?;
    Ok(())
}
