fn unit(v:vec3<f32>)->vec3<f32> {return normalize(v);}
fn wavefront_texture_gradients(record:u32,n:vec3<f32>,d:vec3<f32>,distance:f32,primary:bool)->TextureGradients {
    let camera_dx=2.0*camera.right.xyz/f32(camera.film_window.x);
    let camera_dy=-2.0*camera.up.xyz/f32(camera.film_window.y);
    let inverse_u=texture_vector(record+4u);
    let inverse_v=texture_vector(record+8u);
    let sign_v=select(1.0,-1.0,(texture_words[record+19u]&1u)!=0u);
    let incidence=dot(n,d);
    let perspective=camera.eye.w>0.0;
    var dx=camera_dx;
    var dy=camera_dy;
    if primary && abs(incidence)>1e-6 {
        if perspective {
            // The back vector leans with a picture shift (eye.w 2); the line of sight does not.
            let back=select(camera.back.xyz,cross(unit(camera.right.xyz),unit(camera.up.xyz)),camera.eye.w>1.5);
            let scale=distance*dot(d,-back);
            dx=(dx-d*dot(d,dx))*scale;
            dy=(dy-d*dot(d,dy))*scale;
        }
        dx-=d*(dot(n,dx)/incidence);
        dy-=d*(dot(n,dy)/incidence);
    } else {
        // A finite secondary footprint, not specular differentials.
        let diameter=min(max(length(dx),length(dy))*select(1.0,max(1.0,distance),perspective)/max(1e-4,abs(incidence)),1e6);
        let seed=select(vec3(1.0,0.0,0.0),vec3(0.0,0.0,1.0),abs(n.z)<0.9);
        let axis=normalize(cross(n,seed));
        dx=axis*diameter;
        dy=cross(n,axis)*diameter;
    }
    return TextureGradients(vec2(dot(dx,inverse_u),dot(dx,inverse_v)*sign_v),vec2(dot(dy,inverse_u),dot(dy,inverse_v)*sign_v));
}
