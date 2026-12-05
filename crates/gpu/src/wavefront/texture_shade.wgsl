    let texture_id=texture_record(t.a.w);
    if texture_id!=0u {
        let gradients=wavefront_texture_gradients(texture_id,ng,ray.d.xyz,ray.hit.w,primary_hit);
        let mapped=texture_surface(texture_id,albedo,metallic,sqrt(ggx),ray.hit.xyz,gradients,false);
        albedo=mapped.color;
        metallic=mapped.metallic;
        if ggx>0.0 && texture_words[texture_id+16u]!=0u {
            ggx=mapped.roughness*mapped.roughness;
        }
        if mapped.normal.w>0.0 && bitcast<f32>(texture_words[texture_id+15u])>0.0 {
            let normal=texture_normal(texture_id,mapped.normal,n,ng);
            if dot(normal,v)>0.0 && dot(normal,ng)>0.0 {
                n=normal;
                use_normals=true;
            }
        }
    }
