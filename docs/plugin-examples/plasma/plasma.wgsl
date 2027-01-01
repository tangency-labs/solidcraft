// Plasma: four drifting waves, coloured through a cosine palette, with a soft frame.
// sc.settings.x is the speed, sc.settings.y the size of the waves.

fn palette(t: f32) -> vec3<f32> {
    let phase = vec3<f32>(0.0, 0.33, 0.67);
    return 0.5 + 0.5 * cos(6.2831853 * (t + phase));
}

fn screen(px: ScScreen) -> vec4<f32> {
    let t = sc.time * sc.settings.x;
    let aspect = sc.size.x / max(sc.size.y, 1.0);
    let p = (px.uv - 0.5) * vec2<f32>(aspect, 1.0) * sc.settings.y * 6.0;
    var v = sin(p.x + t);
    v = v + sin((p.y + t) * 0.5);
    v = v + sin((p.x + p.y + t) * 0.5);
    let c = p + vec2<f32>(sin(t * 0.33), cos(t * 0.5)) * 3.0;
    v = v + sin(sqrt(dot(c, c) + 1.0) + t);
    let colour = palette(v * 0.25 + t * 0.05);
    // Darker towards the edges, as a screen behind glass.
    let edge = px.uv * (1.0 - px.uv);
    let shade = clamp(pow(edge.x * edge.y * 16.0, 0.25), 0.0, 1.0);
    return vec4<f32>(colour * colour * shade, 1.0);
}
