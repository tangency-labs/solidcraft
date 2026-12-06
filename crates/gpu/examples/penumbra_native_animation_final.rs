//! Two-frame native Final smoke: CAD joint, camera and finite light tracks.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use solidcraft_engine::{EngineError, Session, product_scene, render_preparation};
use solidcraft_gpu::wavefront;
use solidcraft_render::job::{AreaLights, JobId, Phase};
use std::{error::Error, fs, path::PathBuf, time::Duration};

fn main() -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected new output directory")?,
    );
    fs::create_dir(&output)?;
    let output = output.canonicalize()?;
    let mut source = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        source.execute("component.activate", &json!({"component":"root"}))?;
        source.execute("component.create", &json!({"name":name}))?;
        source.execute(
            "solid.box",
            &json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name}),
        )?;
    }
    source.execute("component.activate", &json!({"component":"root"}))?;
    source.execute(
        "occurrence.ground",
        &json!({"occurrence":"A","grounded":true}),
    )?;
    source.execute(
        "joint.create",
        &json!({"type":"slider","a":{"face":[10,5,5]},"b":{"face":[20,5,5]},"name":"Rail"}),
    )?;
    source.register_render_job_host(wavefront::tiled_final_host()?)?;
    let before = source.doc.to_json();
    let revision = source.revision;
    let base = serde_json::from_value(
        json!({"target":[13.,4.,5.],"yaw":0.2,"pitch":0.32,"distance":65.,"fov":0.7,"up":"z"}),
    )?;
    let camera_keys = json!([{"at":0.0,"yaw":0.2},{"at":1.0,"yaw":0.4,"target":[19.,4.,5.]}]);
    let cameras = Session::sample_animation_cameras(base, Some(&camera_keys), 2, 0..2)?;
    let rig: AreaLights = serde_json::from_value(
        json!([{"center":[0.,-15.,38.],"u":[8.,0.,0.],"v":[0.,-8.,0.],"radiance":[4.,3.,2.]}]),
    )?;
    let tracks = json!([{"kind":"area","slot":0,"keys":[{"at":0.0},{"at":1.0,"position_mm":[25.,-15.,38.],"output":[2.,3.,5.]}]}]);
    let lights = Session::sample_animation_lights(Default::default(), rig, &tracks, 2, 0..2)?;
    assert_ne!(
        serde_json::to_value(cameras[0])?,
        serde_json::to_value(cameras[1])?
    );
    assert_eq!(lights[0].1.iter().next().unwrap().center, [0., -15., 38.]);
    assert_eq!(lights[1].1.iter().next().unwrap().center, [25., -15., 38.]);
    let mut records: Vec<Value> = Vec::new();
    let mut jobs = Vec::new();
    let stop = source.visit_animation_poses(&json!({"joint":"Rail","from":0.,"to":12.}),2,0..2,||false,|index,staged| {
        let run = || -> Result<(Value,JobId),Box<dyn Error>> {
            let bound = product_scene::extract(staged)?.bounds.max.x;
            let mut frame = staged.scratch();
            let params=json!({"experimental_executor":"penumbra","settings":{
                "width":96,"height":64,"mode":"final","camera":cameras[index],
                "job":{"method":"gpu_path","options":{"samples":8,"max_depth":4,"seed":912,
                  "linear_exr":true,"lighting":{"environment":[0.04,0.04,0.04],"area_lights":lights[index].1}}}}});
            let mut prep=render_preparation::prepare(frame.scratch(),render_preparation::Kind::Start,params,Default::default())?;
            let reply=render_preparation::finish_retained(&mut frame,&mut prep)?;
            assert_eq!(reply["resolved"]["executor"],wavefront::EXECUTOR_ID);
            let job:JobId=serde_json::from_value(reply["job"].clone())?;
            let handle=frame.render_job_handle(job)?;
            let result=handle.wait_timeout(Duration::from_secs(60))?;
            assert_eq!(result.progress.phase,Phase::Completed,"{:?}",result.error);
            let status=frame.execute("render.status",&json!({"job":job}))?;
            assert_eq!(status["scene_generation"],staged.revision);
            let work=handle.frame()?.ok_or("frame missing")?;
            let master=work.linear_exr().ok_or("EXR missing")?;
            let path=output.join(format!("frame-{index}.exr"));
            frame.execute("render.export",&json!({"job":job,"path":path,"format":"exr","overwrite":false}))?;
            assert_eq!(fs::read(path)?,master);
            let png=output.join(format!("frame-{index}.png"));
            frame.execute("render.export",&json!({"job":job,"path":png,"format":"png","overwrite":false}))?;
            assert_eq!(fs::read(png)?,work.png());
            let deadline=std::time::Instant::now()+Duration::from_secs(3);
            while !handle.work_released() && std::time::Instant::now()<deadline { std::thread::sleep(Duration::from_millis(5)); }
            assert!(handle.work_released());
            assert!(source.render_job_handle(job).is_err());
            let sha=format!("{:x}",Sha256::digest(master));
            Ok((json!({"index":index,"bounds_max_x_mm":bound,"camera":cameras[index],
                "area_lights":lights[index].1,"exr_sha256":sha,"dimensions":[96,64]}),job))
        };
        let (record,job)=run().map_err(|e|EngineError::Other(format!("frame {index}: {e}")))?;
        records.push(record);
        jobs.push(job);
        Ok(())
    })?;
    assert!(stop.is_none(), "{stop:?}");
    assert_eq!(records.len(), 2);
    assert_ne!(records[0]["bounds_max_x_mm"], records[1]["bounds_max_x_mm"]);
    assert_ne!(records[0]["exr_sha256"], records[1]["exr_sha256"]);
    assert_ne!(jobs[0], jobs[1]);
    assert_eq!(source.revision, revision);
    assert_eq!(source.doc.to_json(), before);
    fs::write(
        output.join("capture.json"),
        serde_json::to_vec_pretty(&records)?,
    )?;
    println!("{}", serde_json::to_string(&records)?);
    Ok(())
}
