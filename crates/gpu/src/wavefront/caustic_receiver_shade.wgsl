    // The alternate host validates the only CAD body as the canonical box.
    // True 3D intersections set ray.hit; atlas addressing never reads pixels.
    let y_screen = optical_receiver.centre_side.w < 0.0;
    let side = abs(optical_receiver.centre_side.w);
    if side > 0.0 && ggx == 0.0 && t.a.w == 1.0 && select(unflipped.x,unflipped.y,y_screen) < -0.99999 && dot(unflipped, ray.d.xyz) < 0.0 {
        let local = ray.hit.xyz - optical_receiver.centre_side.xyz;
        let uv = select(local.yz,local.xz,y_screen) / side + 0.5;
        if abs(select(local.x,local.y,y_screen)) < 0.00005 && all(uv >= vec2(0.0)) && all(uv < vec2(1.0)) {
            let index = vec2<u32>(uv * 128.0);
            let e = optical_receiver.irradiance[index.y * 128u + index.x];
            ray.value = vec4(ray.value.xyz + incoming_weight * t.color.xyz * (e / PI), ray.value.w);
        }
    }
