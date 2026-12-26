struct OpticalReceiver { centre_side: vec4<f32>, irradiance: array<f32> };
@group(0) @binding(8) var<storage, read> optical_receiver: OpticalReceiver;
