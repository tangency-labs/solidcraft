// Live-preview display resolve: the same arithmetic as
// `solidcraft_render::job::presentation::Display::encode_bloom_at` (exposure, tone map,
// RGB gain, contrast, saturation, vignette, background or backdrop composite, sRGB8), run on
// the accumulated film so only four bytes per pixel cross the bus. Looks, bloom and the
// photographic stack stay on the CPU producer; the host code never selects this entry
// point for them.
struct Params {
    // width, height, tone map (0 Reinhard, 1 ACES fitted), flags
    // flags: bit 0 transparent, bit 1 backdrop, bits 2..3 backdrop mode (0 vertical, 1 horizontal, 2 radial)
    size: vec4<u32>,
    // exposure, film divisor (samples), contrast, saturation
    grade: vec4<f32>,
    // rgb gain, vignette
    gain: vec4<f32>,
    // flat background (linear) or backdrop first colour (linear)
    first: vec4<f32>,
    // backdrop second colour (linear)
    second: vec4<f32>,
    // backdrop centre x, centre y, radius, unused
    backdrop: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: Params;
@group(0) @binding(1) var<storage, read> film: array<vec4<f32>>;
// One word per pixel (R | G << 8 | B << 16 | A << 24), then one flag word: nonzero when the
// film held a nonfinite or negative value.
@group(0) @binding(2) var<storage, read_write> out_words: array<atomic<u32>>;

fn bad_value(v: vec4<f32>) -> bool {
    let bits = bitcast<vec4<u32>>(v);
    let nonfinite = any((bits & vec4<u32>(0x7f800000u)) == vec4<u32>(0x7f800000u));
    // The sign bit set on anything but zero: -0.0 is a valid (zero) radiance.
    let negative = any(((bits >> vec4<u32>(31u)) != vec4<u32>(0u)) & ((bits & vec4<u32>(0x7fffffffu)) != vec4<u32>(0u)));
    return nonfinite || negative;
}

fn tone(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    if u.size.z == 1u {
        // Narkowicz (2016) fit, as ToneMap::AcesFitted.
        return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return x / (1.0 + x);
}

fn encode_channel(linear: f32) -> u32 {
    let l = clamp(linear, 0.0, 1.0);
    let encoded = select(1.055 * pow(max(l, 0.0031308), 1.0 / 2.4) - 0.055, 12.92 * l, l <= 0.0031308);
    // Round half away from zero, as the CPU encoder.
    return u32(floor(clamp(encoded, 0.0, 1.0) * 255.0 + 0.5));
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let width = u.size.x;
    let height = u.size.y;
    if gid.x >= width || gid.y >= height {
        return;
    }
    let index = gid.y * width + gid.x;
    let sample_value = film[index];
    if bad_value(sample_value) {
        atomicOr(&out_words[width * height], 1u);
    }
    let pixel = sample_value / u.grade.y;
    let alpha = clamp(pixel.w, 0.0, 1.0);
    var c = vec3<f32>(0.0);
    if alpha > 0.0 {
        c = pixel.xyz * u.grade.x / alpha * u.gain.xyz;
    }
    var mapped = tone(c);
    let position = vec2<f32>((f32(gid.x) + 0.5) / f32(width), (f32(gid.y) + 0.5) / f32(height));
    // Finishing::display without looks.
    if u.grade.z != 1.0 {
        mapped = (mapped - 0.18) * u.grade.z + 0.18;
    }
    if u.grade.w != 1.0 {
        let y = mapped.x * 0.2126 + mapped.y * 0.7152 + mapped.z * 0.0722;
        mapped = y + (mapped - y) * u.grade.w;
    }
    if u.gain.w != 0.0 {
        let p = 2.0 * position - 1.0;
        let radius = clamp((p.x * p.x + p.y * p.y) * 0.5, 0.0, 1.0);
        mapped = mapped * (1.0 - u.gain.w * radius * radius);
    }
    var background = u.first.xyz;
    if (u.size.w & 2u) != 0u {
        let mode = (u.size.w >> 2u) & 3u;
        var t = position.y;
        if mode == 1u {
            t = position.x;
        } else if mode == 2u {
            t = length(position - u.backdrop.xy) / u.backdrop.z;
        }
        t = clamp(t, 0.0, 1.0);
        background = u.first.xyz * (1.0 - t) + u.second.xyz * t;
    }
    let transparent = (u.size.w & 1u) != 0u;
    var value = mapped * alpha + background * (1.0 - alpha);
    var out_alpha = 255u;
    if transparent {
        value = mapped;
        out_alpha = u32(floor(alpha * 255.0 + 0.5));
    }
    let rgb = vec3<u32>(encode_channel(value.x), encode_channel(value.y), encode_channel(value.z));
    atomicStore(&out_words[index], rgb.x | (rgb.y << 8u) | (rgb.z << 16u) | (out_alpha << 24u));
}
