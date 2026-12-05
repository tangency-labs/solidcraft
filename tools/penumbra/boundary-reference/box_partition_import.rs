use serde_json::{json,Value};
use solidcraft_doc::{Document,FeatureKind,MeshData};
use solidcraft_engine::Session;
fn run(s:&mut Session,id:&str,p:Value)->Value {
    s.execute(id,&p).unwrap_or_else(|e|panic!("{id}: {e}"))
}
fn rectangle_mesh(name:&str,a:[f64;3],b:[f64;3])->MeshData {
    let v=[[0,0,0],[1,0,0],[1,1,0],[0,1,0],[0,0,1],[1,0,1],[1,1,1],[0,1,1]];
    let mut p=Vec::new();
    for x in v { for j in 0..3 {p.push(if x[j]==0 {a[j]} else {b[j]});} }
    let faces=[[0,2,1],[0,3,2],[4,5,6],[4,6,7],[0,1,5],[0,5,4],[1,2,6],[1,6,5],[2,3,7],[2,7,6],[3,0,4],[3,4,7]];
    MeshData {name:name.into(),positions:p.into(),triangles:faces.into_iter().flatten().collect::<Vec<u32>>().into(),
        color:None,corner_normals:Default::default()}
}
fn volume(s:&mut Session,body:&str)->f64{
    run(s,"inspect.measure",json!({"bodies":[body]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}
fn main(){
    let mut source=Document::default();
    source.add_feature(FeatureKind::MeshImport {file:"test-only.obj".into(),meshes:vec![
        rectangle_mesh("GlassMesh",[0.,0.,0.],[2.,2.,2.]),
        rectangle_mesh("CarrierMesh",[1.,0.5,0.5],[3.,1.5,1.5])]},Some("Synthetic closed meshes")).unwrap();
    let mut trial=Session::new(source.clone());
    let names=["GlassMesh","CarrierMesh"];
    let interference=json!({"bodies":names,"budget_s":5});
    let unknown=run(&mut trial,"inspect.interference",interference.clone());
    assert!(unknown["unchecked"].as_array().is_some_and(|x|!x.is_empty()),"{unknown}");
    for name in names {
        run(&mut trial,"mesh.convert",json!({"body":name,"tolerance":"0.0001 mm"}));
        assert!(!trial.model.state().body(name).unwrap().body.is_mesh());
    }
    let before=volume(&mut trial,"GlassMesh");
    let carrier_before=volume(&mut trial,"CarrierMesh");
    let converted=run(&mut trial,"inspect.interference",interference.clone());
    assert_eq!(converted["count"],1,"{converted}");
    assert_eq!(converted["pairs_not_checked"],0);
    run(&mut trial,"solid.combine",json!({"target":"GlassMesh","tools":["CarrierMesh"],"operation":"cut","keep_tools":true}));
    let glass_after=volume(&mut trial,"GlassMesh");
    let carrier_after=volume(&mut trial,"CarrierMesh");
    assert!((before-8.).abs()<1e-8 && (carrier_before-2.).abs()<1e-8);
    assert!((glass_after-7.).abs()<1e-8 && (carrier_after-2.).abs()<1e-8);
    let after=run(&mut trial,"inspect.interference",interference);
    assert_eq!(after["count"],0);
    assert_eq!(after["pairs_not_checked"],0,"{after}");
    let contact=[1.,2./3.,4./5.];
    let g=run(&mut trial,"inspect.classify_points",json!({"body":"GlassMesh","points":[contact]}));
    let m=run(&mut trial,"inspect.classify_points",json!({"body":"CarrierMesh","points":[contact]}));
    assert_eq!(g["results"][0]["class"],"on");
    assert_eq!(m["results"][0]["class"],"on");
    let dot:f64=(0..3).map(|i|g["results"][0]["normal"][i].as_f64().unwrap()*m["results"][0]["normal"][i].as_f64().unwrap()).sum();
    assert!((dot+1.).abs()<1e-9);
    let untouched=Session::new(source);
    for name in names {assert!(untouched.model.state().body(name).unwrap().body.is_mesh());}
    println!("{}",json!({"original_mesh_untouched":true,"original_unchecked":unknown["unchecked"].as_array().unwrap().len(),"volumes":[before,glass_after,carrier_after],"before_overlap":converted["count"],"after_overlap":after["count"],"contact_normals_dot":dot}));
}
