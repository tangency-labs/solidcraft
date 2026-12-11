//! OPUS Extreme staged derivative, not a reconstruction of OPUS IV.
//! Real SolidCraft CAD bodies, explicit plan, bounded render, native exports.
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{CpuHost, JobId, Phase};
use std::{
    error::Error,
    fs,
    time::{Duration, Instant},
};

fn color(s: &mut Session, n: &str, c: &str, metal: Option<f64>) -> Result<(), Box<dyn Error>> {
    let v = if let Some(r) = metal {
        json!({"bodies":[n],"color":c,"pbr":{"metallic":1,"roughness":r,"dielectric_ior":1.5}})
    } else {
        json!({"bodies":[n],"color":c,"opacity":1.0})
    };
    s.execute("appearance.assign", &v)?;
    Ok(())
}

fn make_stage(s: &mut Session, detail: u32) -> Result<(), Box<dyn Error>> {
    // Optic first gives an unambiguous producer-captured occurrence ordinal.
    s.execute("sketch.create", &json!({"plane":"XY","offset":3,"name":"Optical prism section"}))?;
    s.execute("sketch.line", &json!({"points":[[-44,-23],[-12,-23],[-27,1]],"closed":true}))?;
    s.execute("sketch.finish", &json!({}))?;
    s.execute("solid.extrude", &json!({"distance":22,"body_name":"Prism witness","operation":"new"}))?;
    s.execute("solid.box", &json!({"length":162,"width":122,"height":3,"corner":[-81,-61,-3],"body_name":"Slate stage","operation":"new"}))?;
    color(s, "Slate stage", "#344661", None)?;

    for (i, (c, r)) in [("#d7dee8", 0.10), ("#aabfce", 0.33), ("#b78561", 0.63)].into_iter().enumerate() {
        let n = format!("Metal sphere {i}");
        s.execute("solid.sphere", &json!({"center":[-59.+36.*i as f64,19.,10.5],"radius":10.5,"body_name":n,"operation":"new"}))?;
        color(s, &n, c, Some(r))?;
    }
    for (i, (c, r)) in [("#a1aeb7", 0.15), ("#c5a052", 0.36), ("#a6bacf", 0.69)].into_iter().enumerate() {
        let n = format!("Drilled coupon {i}");
        let x = 22. + 18. * i as f64;
        s.execute("solid.box", &json!({"length":15,"width":17,"height":8.0+3.*i as f64,"corner":[x,-23.,0.],"body_name":n,"operation":"new"}))?;
        s.execute("solid.cylinder", &json!({"radius":3.9,"height":20,"base":[x+7.5,-14.5,-1.],"operation":"cut","targets":[n]}))?;
        color(s, &n, c, Some(r))?;
    }
    for (i, c) in ["#25a89b", "#d37595", "#374b91", "#9879cf", "#efe3cc"].into_iter().enumerate() {
        let n = format!("Matte pin {i}");
        s.execute(
            "solid.cylinder",
            &json!({"radius":4.3,"height":8.+3.*i as f64,"base":[21.+12.0*i as f64,14.,0.],"body_name":n,"operation":"new"}),
        )?;
        color(s, &n, c, None)?;
    }
    for i in 0..detail {
        let n = format!("Dense thin rib {i:03}");
        let (x, y) = (-70. + 7.2 * f64::from(i % 20), 37. + 5.0 * f64::from(i / 20));
        s.execute(
            "solid.box",
            &json!({"length":1.3+f64::from(i%3)*0.7,"width":3.0,"height":3.+1.9*f64::from(i%7),
            "corner":[x,y,0.],"body_name":n,"operation":"new"}),
        )?;
        color(s, &n, if i % 3 == 0 { "#deecf8" } else { "#414661" }, None)?;
    }
    Ok(())
}

fn shot(yaw: f64, ordinal: usize) -> Value {
    json!({
        "progressive":true,"experimental_executor":"wavefront_v2","samples":24,"max_depth":10,"seed":4619,"linear_exr":true,
        "lighting":{"environment":[0.24,0.30,0.41],"area_lights":[
            {"center":[-47.,-38.,68.],"u":[32.,0.,0.],"v":[0.,-13.,0.],"radiance":[5.3,4.7,4.25]},
            {"center":[50.,6.,56.],"u":[15.,0.,0.],"v":[0.,-22.,0.],"radiance":[1.9,3.0,4.8]},
            {"center":[-12.,46.,49.],"u":[27.,0.,0.],"v":[0.,-7.,0.],"radiance":[4.5,2.1,3.1]}
        ]},
        "settings":{"width":240,"height":162,"camera":{"target":[0.,5.,8.],"yaw":yaw,"pitch":0.64+0.035*ordinal as f64,
                "distance":250.,"fov":0.51},"background":[15,20,28]},
        "raytrace":{"dielectrics":[{"body_index":0,"body_name":"Prism witness","boundary":"closed_mesh","ior":1.52,
            "absorption_per_mm":[0.003,0.0015,0.0004],"thickness_mm":0,"model":{"dispersion":{"abbe_number":25}}}]}
    })
}

fn geometry_counts(s: &mut Session) -> Result<(usize, u64), Box<dyn Error>> {
    let v = s.execute("render.scene", &json!({}))?;
    let list = v["bodies"].as_array().ok_or("missing native scene bodies")?;
    let n =
        list.iter().try_fold(0u64, |sum, b| sum.checked_add(b["triangles"].as_u64().ok_or("missing triangles")?).ok_or("triangle count overflow"))?;
    Ok((list.len(), n))
}

fn add_sphere(s: &mut Session, i: u32) -> Result<(), Box<dyn Error>> {
    let (x, y) = (122.0 + 25.0 * f64::from(i % 8), -78.0 + 25.0 * f64::from(i / 8));
    s.execute("solid.sphere", &json!({"radius":10.5,"center":[x,y,10.5],"operation":"new","body_name":format!("Mezzanine sphere {i:03}")}))?;
    Ok(())
}

fn boundary_frame(s: &mut Session, out: &std::path::Path, original: &Value) -> Result<Value, Box<dyn Error>> {
    let mut params = original.clone();
    params["samples"] = json!(24);
    params["settings"] = json!({"width":460,"height":248,"camera":{"target":[115.,-24.,4.],"yaw":0.0,"pitch":0.80,
        "distance":640.,"fov":0.43},"background":[15,20,28]});
    params["lighting"]["area_lights"].as_array_mut().ok_or("missing area lights")?.push(json!({
        "center":[179.,-26.,128.],"u":[61.,0.,0.],"v":[0.,-23.,0.],"radiance":[3.4,4.0,5.2]
    }));
    for i in 0..26 {
        let n = format!("Mezzanine sphere {i:03}");
        color(s, &n, ["#305667", "#4c89af", "#acb5c3", "#ad7860"][i % 4], Some(0.13 + 0.12 * (i % 4) as f64))?;
    }
    let pre = s.execute("render.preflight", &params)?;
    if pre["resolved"]["executor"] != wavefront::EXECUTOR_ID {
        return Err("unexpected boundary frame producer".into());
    }
    let start = Instant::now();
    let id: JobId = serde_json::from_value(s.execute("render.start", &params)?["job"].clone())?;
    if s.render_job_handle(id)?.wait_timeout(Duration::from_secs(90))?.progress.phase != Phase::Completed {
        return Err(format!("boundary frame failed: {}", s.execute("render.status", &json!({"job":id}))?).into());
    }
    let render_ms = start.elapsed().as_millis();
    for format in ["png", "exr"] {
        s.execute("render.export", &json!({"job":id,"path":out.join(format!("boundary-frame.{format}")),"format":format}))?;
    }
    Ok(json!({"preflight":pre,"params":params,"status":s.execute("render.status",&json!({"job":id}))?,"render_ms":render_ms}))
}

fn geometry_scale(s: &mut Session, out: &std::path::Path, show: bool) -> Result<(), Box<dyn Error>> {
    const CAP: u64 = 150_000;
    // Keep material, camera, sample count and light transport identical. The
    // extra CAD surfaces sit disjoint from the optical body. No render starts.
    make_stage(s, 16)?;
    let base = geometry_counts(s)?;
    add_sphere(s, 0)?;
    let single = geometry_counts(s)?;
    let increment = single.1.checked_sub(base.1).filter(|n| *n > 0).ok_or("invalid sphere increment")?;
    let target = ((CAP - base.1) / increment).min(96);
    if !(2..96).contains(&target) {
        return Err(format!("unexpected tessellation density: {increment} triangles per sphere").into());
    }
    for i in 1..target as u32 {
        add_sphere(s, i)?;
    }
    let admit = geometry_counts(s)?;
    if admit.1 > CAP || CAP - admit.1 >= increment {
        return Err(format!("geometry boundary is not bracketed: {admit:?}").into());
    }
    let params = shot(-0.48, 0);
    let at = Instant::now();
    let pre = s.execute("render.preflight", &params)?;
    if pre["resolved"]["executor"] != wavefront::EXECUTOR_ID {
        return Err("unexpected producer at triangle limit".into());
    }
    let admitted_ms = at.elapsed().as_millis();
    let frame = if show {
        if target != 26 {
            return Err("showcase composition requires 26 additional spheres".into());
        }
        // Separate explicit mode: the default geometry test stops at preflight.
        let result = boundary_frame(s, out, &params)?;
        if geometry_counts(s)? != admit {
            return Err("showcase appearance changed geometry".into());
        }
        Some(result)
    } else {
        None
    };
    add_sphere(s, target as u32)?;
    let over = geometry_counts(s)?;
    if over.1 <= CAP || over.1 - admit.1 != increment {
        return Err(format!("one sphere did not cross the exact limit: {over:?}").into());
    }
    let above_error = match s.execute("render.preflight", &params) {
        Err(e) if e.to_string().contains("geometry is empty or over its admission bound") => e.to_string(),
        other => return Err(format!("too-large scene must be rejected explicitly: {other:?}").into()),
    };
    fs::write(
        out.join("geometry-scale.json"),
        serde_json::to_vec_pretty(&json!({
            "schema":1,"suite":"OPUS Extreme","profile":if show {"geometry-frame"} else {"geometry"},
            "renders_started":u32::from(frame.is_some()),"frame":frame,"triangle_limit":CAP,
            "baseline":{"bodies":base.0,"triangles":base.1},"per_added_sphere":increment,
            "last_accepted":{"bodies":admit.0,"triangles":admit.1,"preflight_ms":admitted_ms,"request":params,"preflight":pre},
            "first_rejected":{"bodies":over.0,"triangles":over.1,"reason":above_error}
        }))?,
    )?;
    Ok(())
}

fn large(s: &mut Session, out: &std::path::Path, profile: &str) -> Result<(), Box<dyn Error>> {
    make_stage(s, 16)?;
    let show = profile != "large-inventory";
    let target = if profile == "large-frame" { 72u32 } else { 147u32 };
    // Keep independently tessellated B-rep spheres, not duplicated mesh rows.
    // Count is set explicitly, actual capture geometry is measured below.
    let insert = |s: &mut Session, i: u32| -> Result<(), Box<dyn Error>> {
        let n = format!("High-density machined sphere {i:03}");
        let (x, y) = (115. + 24. * f64::from(i % 12), -72. + 24. * f64::from(i / 12));
        s.execute("solid.sphere", &json!({"radius":10.5,"center":[x,y,10.5],"operation":"new","body_name":n}))?;
        color(s, &n, ["#3f778f", "#9cb6cf", "#c19165", "#9d879c"][(i % 4) as usize], Some(0.18 + 0.12 * f64::from(i % 4)))?;
        Ok(())
    };
    for i in 0..target {
        insert(s, i)?;
    }
    let (bodies, triangles) = geometry_counts(s)?;
    if bodies != 29 + target as usize || triangles != 22620 + 4832 * u64::from(target) {
        return Err(format!("large native geometry differs: {bodies}/{triangles}").into());
    }
    fs::write(out.join("OPUS-Extreme-Large.solidcraft"), solidcraft_io::write_design_container(&s.doc)?)?;
    let mut params = shot(0.0, 0);
    params["samples"] = json!(18);
    params["settings"] = json!({"width":460,"height":248,"camera":{"target":[148.,16.,3.],"yaw":0.0,"pitch":0.92,
        "distance":720.,"fov":0.49},"background":[15,20,28]});
    if profile == "large-full-frame" {
        params["settings"]["camera"] = json!({"target":[149.,71.,3.],"yaw":0.0,"pitch":1.12,
            "distance":845.,"fov":0.49});
    }
    params["lighting"]["area_lights"].as_array_mut().ok_or("missing area lights")?.push(json!({
        "center":[214.,-12.,145.],"u":[100.,0.,0.],"v":[0.,-37.,0.],"radiance":[3.5,4.0,5.2]
    }));
    let t = Instant::now();
    let pre = s.execute("render.preflight", &params)?;
    let pre_ms = t.elapsed().as_millis();
    if pre["resolved"]["executor"] != wavefront::EXECUTOR_ID {
        return Err("unexpected producer for large geometry".into());
    }
    let mut over_pixels = params.clone();
    over_pixels["settings"]["height"] = json!(320);
    let oversampling = match s.execute("render.preflight", &over_pixels) {
        Err(e) if e.to_string().contains("large-geometry benchmark is limited") => e.to_string(),
        other => return Err(format!("large image accepted above its qualification workload: {other:?}").into()),
    };
    let frame = if show {
        // Only this explicit submode launches a bounded near-density image.
        let t = Instant::now();
        let id: JobId = serde_json::from_value(s.execute("render.start", &params)?["job"].clone())?;
        if s.render_job_handle(id)?.wait_timeout(Duration::from_secs(120))?.progress.phase != Phase::Completed {
            return Err(format!("large test render failed: {}", s.execute("render.status", &json!({"job":id}))?).into());
        }
        let complete = t.elapsed().as_millis();
        for f in ["png", "exr"] {
            s.execute("render.export", &json!({"job":id,"path":out.join(format!("large-frame.{f}")),"format":f}))?;
        }
        Some(json!({"render_ms":complete,"status":s.execute("render.status",&json!({"job":id}))?}))
    } else {
        None
    };
    let over_geometry = if !show {
        for i in target..151 {
            insert(s, i)?;
        }
        let (b, t) = geometry_counts(s)?;
        if t <= wavefront::LARGE_GEOMETRY_BENCHMARK_TRIANGLES {
            return Err("large boundary not crossed".into());
        }
        match s.execute("render.preflight", &params) {
            Err(e) if e.to_string().contains("geometry is empty or over its admission bound") => {
                Some(json!({"bodies":b,"triangles":t,"reason":e.to_string()}))
            }
            other => return Err(format!("large cap refused the wrong thing or admitted too much: {other:?}").into()),
        }
    } else {
        None
    };
    fs::write(
        out.join("large-geometry.json"),
        serde_json::to_vec_pretty(&json!({
            "schema":1,"suite":"OPUS Extreme","profile":profile,
            "original_opus_iv":false,"bodies":bodies,"triangles":triangles,"preflight_ms":pre_ms,
            "triangle_limit":wavefront::LARGE_GEOMETRY_BENCHMARK_TRIANGLES,"request":params,"preflight":pre,
            "oversized_image_refusal":oversampling,"oversized_geometry_refusal":over_geometry,
            "renders_started":u32::from(frame.is_some()),"frame":frame
        }))?,
    )?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let mut args = std::env::args_os().skip(1);
    let output = args
        .next()
        .ok_or("usage: penumbra_opus_extreme NEW_OUTPUT_DIR [pilot|topology|geometry|geometry-frame|large-frame|large-inventory|large-full-frame]")?;
    let profile = args.next().unwrap_or_else(|| "pilot".into());
    let (detail, frames) = match profile.to_str() {
        Some("pilot") => (16, 3),
        Some("topology") => (80, 0), // admission only, not a hardware stress run
        Some("large-frame" | "large-inventory" | "large-full-frame") => (16, 0),
        Some("geometry" | "geometry-frame") => (16, 0), // separate triangle-boundary admission only
        _ => {
            return Err(
                "unsupported profile; choose pilot, topology, geometry, geometry-frame, large-frame, large-inventory or large-full-frame".into()
            );
        }
    };
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    fs::create_dir(&output)?;
    let out = fs::canonicalize(output)?;
    let started = Instant::now();
    let mut s = Session::default();
    s.set_render_job_host(Some(CpuHost::cooperative()))?;
    if matches!(profile.to_str(), Some("large-frame" | "large-inventory" | "large-full-frame")) {
        s.register_render_job_host(wavefront::large_geometry_benchmark_host()?)?;
        return large(&mut s, &out, profile.to_str().ok_or("invalid profile encoding")?);
    }
    s.register_render_job_host(wavefront::host()?)?;
    if profile == "geometry" || profile == "geometry-frame" {
        return geometry_scale(&mut s, &out, profile == "geometry-frame");
    }
    make_stage(&mut s, detail)?;
    let scene = s.execute("render.scene", &json!({}))?;
    let bodies = scene["bodies"].as_array().ok_or("missing native scene bodies")?;
    if bodies.len() != 13 + detail as usize {
        return Err(format!("unexpected body count: {}", bodies.len()).into());
    }
    let mut triangles = 0u64;
    for b in bodies {
        triangles = triangles.checked_add(b["triangles"].as_u64().ok_or("missing triangle count")?).ok_or("triangle count overflow")?;
    }
    fs::write(out.join("OPUS-Extreme-pilot.solidcraft"), solidcraft_io::write_design_container(&s.doc)?)?;
    fs::write(out.join("scene.json"), serde_json::to_vec_pretty(&scene)?)?;
    let mut results = Vec::new();
    for (k, yaw) in [-0.48, 0.02, 0.54].into_iter().enumerate().take(if frames == 0 { 1 } else { frames }) {
        let params = shot(yaw, k);
        let t = Instant::now();
        let checked = s.execute("render.preflight", &params)?;
        let check_ms = t.elapsed().as_millis();
        if checked["resolved"]["executor"] != wavefront::EXECUTOR_ID {
            return Err(format!("wrong executor: {checked}").into());
        }
        let mut record = json!({"frame":k,"params":params,"preflight_ms":check_ms,"preflight":checked});
        if frames > 0 {
            let t = Instant::now();
            let id: JobId = serde_json::from_value(s.execute("render.start", &params)?["job"].clone())?;
            if s.render_job_handle(id)?.wait_timeout(Duration::from_secs(90))?.progress.phase != Phase::Completed {
                return Err(format!("frame {k}: {}", s.execute("render.status", &json!({"job":id}))?).into());
            }
            record["end_to_end_ms"] = json!(t.elapsed().as_millis());
            for format in ["png", "exr"] {
                s.execute("render.export", &json!({"job":id,"path":out.join(format!("frame-{k:02}.{format}")),"format":format}))?;
            }
            record["status"] = s.execute("render.status", &json!({"job":id}))?;
        }
        results.push(record);
    }
    if scene != s.execute("render.scene", &json!({}))? {
        return Err("render changed the CAD scene".into());
    }
    let report = json!({"schema":1,"suite":"OPUS Extreme","profile":profile.to_string_lossy(),"original_opus_iv":false,
        "bodies":bodies.len(),"triangles":triangles,"motion":"camera orbit only; not motion blur",
        "wall_ms":started.elapsed().as_millis(),"frames":results});
    fs::write(out.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}
