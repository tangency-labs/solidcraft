use serde_json::{json,Value};
use solidcraft_engine::Session;
fn run(s:&mut Session,method:&str,p:Value)->Value {
    s.execute(method,&p).unwrap_or_else(|e|panic!("{method}: {e}"))
}
fn measure(s:&mut Session,name:&str)->f64 {
    let v=run(s,"inspect.measure",json!({"bodies":[name]}));
    v["bodies"].as_array().and_then(|a|a.first()).and_then(|b|b["volume_mm3"].as_f64())
        .unwrap_or_else(||panic!("no measured volume: {v}"))
}
fn point_class(s:&mut Session,name:&str,p:[f64;3])->Value {
    run(s,"inspect.classify_points",json!({"body":name,"points":[p]}))
}
fn main(){
    let mut scene=Session::default();
    run(&mut scene,"solid.box",json!({"length":2,"width":2,"height":2,"base":[0.,0.,0.],"body_name":"GlassFixture"}));
    run(&mut scene,"solid.box",json!({"length":2,"width":1,"height":1,"body_name":"OpaqueFixture"}));
    run(&mut scene,"solid.move",json!({"bodies":["OpaqueFixture"],"translate":[1.,0.5,0.5]}));
    let before=measure(&mut scene,"GlassFixture");
    let tool_before=measure(&mut scene,"OpaqueFixture");
    let overlap_before=run(&mut scene,"inspect.interference",json!({"bodies":["GlassFixture","OpaqueFixture"],"budget_s":5}));
    run(&mut scene,"solid.combine",json!({"target":"GlassFixture","tools":["OpaqueFixture"],"operation":"cut","keep_tools":true}));
    let overlap_after=run(&mut scene,"inspect.interference",json!({"bodies":["GlassFixture","OpaqueFixture"],"budget_s":5}));
    assert_eq!(overlap_before["count"],1,"{overlap_before}");
    assert_eq!(overlap_after["count"],0,"{overlap_after}");
    assert_eq!(overlap_after["pairs_not_checked"],0,"{overlap_after}");
    let glass=measure(&mut scene,"GlassFixture");
    let metal=measure(&mut scene,"OpaqueFixture");
    assert!((before-8.).abs()<1e-8 && (tool_before-2.).abs()<1e-8);
    assert!((glass-7.).abs()<1e-8 && (metal-2.).abs()<1e-8);
    let common=[1.,2./3.,4./5.];
    let conflict=[1.5,0.7,0.8];
    let cg=point_class(&mut scene,"GlassFixture",common);
    let cm=point_class(&mut scene,"OpaqueFixture",common);
    let pg=point_class(&mut scene,"GlassFixture",conflict);
    let pm=point_class(&mut scene,"OpaqueFixture",conflict);
    assert_eq!(cg["results"][0]["class"],"on");
    assert_eq!(cm["results"][0]["class"],"on");
    assert_eq!(pg["results"][0]["class"],"outside");
    assert_eq!(pm["results"][0]["class"],"inside");
    let gn=&cg["results"][0]["normal"];
    let mn=&cm["results"][0]["normal"];
    let dot:f64=(0..3).map(|i|gn[i].as_f64().unwrap()*mn[i].as_f64().unwrap()).sum();
    assert!((dot+1.).abs()<1e-10,"cut and carrier normals must oppose");
    let mesh = |name| {
        let st=scene.model.state();
        let body=st.body(name).unwrap();
        let m=body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.0001)).unwrap();
        json!({"xyz":m.positions.iter().map(|p|[p.x,p.y,p.z]).collect::<Vec<_>>(),
               "triangles":m.triangles,"triangle_faces":m.tri_face})
    };
    if std::env::args().nth(1).as_deref()==Some("--mesh") {
        use solidcraft_kernel::history::FaceOrigin;
        let st=scene.model.state();
        let glass=&st.body("GlassFixture").unwrap().body;
        let metal=&st.body("OpaqueFixture").unwrap().body;
        let history=glass.history().expect("checked native Boolean face history");
        assert_eq!(history.operands,2);
        let mut contacts=Vec::new();
        for (face,data) in history.faces.iter().enumerate() {
            match data.origins.as_slice() {
                [FaceOrigin::Face { operand:0,.. }] => {}
                [FaceOrigin::Face { operand:1,face:other }] if *other<metal.face_count() => contacts.push([face,*other]),
                _ => panic!("missing or ambiguous fixture face history"),
            }
        }
        let keys=contacts.iter().map(|p|p[0]).collect::<Vec<_>>();
        let rim=glass.rim_edges(&keys).expect("native cut patch rim");
        let g=glass.topology();
        let mut degree=std::collections::BTreeMap::new();
        for &e in &rim {
            assert!(glass.edge_exact(e).is_some());
            let neighbors=g.edge_faces(e);
            assert_eq!(neighbors.len(),2);
            assert_eq!(neighbors.iter().filter(|n|keys.contains(n)).count(),1);
            for v in g.edge_vertices(e).unwrap() {
                *degree.entry(v).or_insert(0u32)+=1;
            }
        }
        // The authored slot exits one side of the glass as a single square.
        assert_eq!(rim.len(),4);
        assert!(degree.len()==4 && degree.values().all(|n|*n==2));
        println!("{}",json!({"glass":mesh("GlassFixture"),"opaque":mesh("OpaqueFixture"),
            "carrier_derived_faces":contacts,"trim_rim_edges":rim.len()}));
        return;
    }
    println!("{}",json!({"glass_before":before,"glass_after":glass,"opaque_after":metal,"shared_analytic_point_glass":cg,
        "shared_analytic_point_opaque":cm,"previous_overlap_now_glass":pg,"previous_overlap_now_opaque":pm}));
}
