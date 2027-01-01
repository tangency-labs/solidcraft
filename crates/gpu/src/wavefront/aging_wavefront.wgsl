// The mask functions and packed parameters are shared with the legacy GPU path.
struct WeatheredMaterial {
    color: vec3<f32>, metallic: f32, roughness: f32, coat: vec3<f32>, applied: bool,
};
fn weathered_material(point:vec3<f32>, outward:vec3<f32>, occurrence:f32, stage:bool,
    color:vec3<f32>, metallic:f32, alpha:f32, coat:vec3<f32>)->WeatheredMaterial {
    var result=WeatheredMaterial(color,metallic,select(0.5,sqrt(alpha),alpha>0.0),coat,false);
    if stage {return result;}
    for(var i=0u;i<8u;i+=1u) {
        let start=5u*i;
        let identity=camera.aging[start];
        if identity.x==0.0 || (identity.y>0.0 && identity.y!=occurrence) {continue;}
        let class_id=u32(identity.z);
        if (class_id==1u && metallic<0.5) || (class_id==2u && metallic>=0.5) {continue;}
        let layer=AgingLayer(identity,camera.aging[start+1u],camera.aging[start+2u],
            camera.aging[start+3u],camera.aging[start+4u]);
        let mask=aging_mask(layer,point,outward);
        if mask.x<=0.0 {continue;}
        let kind=u32(identity.x);
        var tint=layer.color.xyz;
        if kind==1u || kind==2u || kind==4u {tint*=0.45+0.7*mask.y;}
        if kind==7u {tint=mix(result.color,layer.color.xyz,0.5);}
        result.color=mix(result.color,clamp(tint,vec3<f32>(0),vec3<f32>(1)),mask.x);
        result.metallic=mix(result.metallic,layer.finish.x,mask.x);
        result.roughness=mix(result.roughness,layer.color.w,mask.x);
        result.coat.x*=1.0-mask.x;
        result.applied=true;
    }
    return result;
}
fn evaluate_weathered(f:SurfaceFrame,v:vec3<f32>,l:vec3<f32>,color:vec3<f32>,
    metallic:f32,f0:f32,coat:vec3<f32>,ms:f32)->vec3<f32> {
    if coat.x>0.0 {
        return mix(eval_coated_dielectric(f,v,l,color,f0,coat),
            eval_coated_opaque(f,v,l,color,0.0,coat,ms),metallic);
    }
    return mix(eval_opaque_dielectric(f,v,l,color,f0),
        eval_conductor(f,v,l,color)+ggx_multiple(f,v,l,color,ms),metallic);
}
fn sample_weathered(f:SurfaceFrame,v:vec3<f32>,color:vec3<f32>,
    metal:bool,f0:f32,coat:vec3<f32>,ms:f32,rng:ptr<function,u32>)->DielectricSample {
    if coat.x>0.0 {return sample_coated_opaque(f,v,color,select(f0,0.0,metal),coat,ms,rng);}
    if !metal {return sample_opaque_dielectric(f,v,color,f0,rng);}
    let ev=ggx_energy(sqrt(f.a.x),max(0.0,dot(f.n,v))).x;
    let p=ms*clamp(1.0-ev,0.03,0.80);
    var l=vec3<f32>(0);
    if p>0.0 && random(rng)<p {
        l=cosine_direction(f.n,rng);
    } else {
        let h=ggx_half_normal(f,v,vec2(random(rng),random(rng)));
        l=reflect(-v,h);
    }
    let pdf=mix(ggx_pdf_iso(f,v,l),max(0.0,dot(f.n,l))/PI,p);
    var weight=vec3<f32>(0);
    if pdf>0.0 {weight=(eval_conductor(f,v,l,color)+ggx_multiple(f,v,l,color,ms))/pdf;}
    return DielectricSample(l,weight);
}
