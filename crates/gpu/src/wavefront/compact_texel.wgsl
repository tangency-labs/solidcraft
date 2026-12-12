    if encoding==6u || encoding==7u {
        let packed=texture_words[offset+pixel];
        let lut=texture_words[2]+select(0u,256u,encoding==7u);
        return bitcast<vec3<f32>>(vec3<u32>(
            texture_words[lut+(packed&255u)],
            texture_words[lut+((packed>>8u)&255u)],
            texture_words[lut+((packed>>16u)&255u)]));
    }
