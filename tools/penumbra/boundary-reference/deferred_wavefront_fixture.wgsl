// Isolated primary-exterior qualification only. Never compiled by the application.
struct DeferredFixture {
    arm: u32,
    epoch: u32,
    response_epoch: u32,
    response_sample: u32,
    primitive: u32,
    distance: f32,
    response_slot: u32,
    reserved: u32,
    state: u32, // 0 inactive, 1 waiting, 2 ready
    sample: u32,
    pixel: u32,
    slot: u32,
};
@group(0) @binding(8) var<storage, read_write> deferred: DeferredFixture;

fn fixture_wait(i: u32, ray: Ray) -> bool {
    if deferred.arm != 1u || deferred.state != 0u || i != 0u || ray.medium.w != 0.0 ||
        ray.state.y != MISS || ray.value.w != 0.0 || ray.d.w != 0.0 {
        return false;
    }
    deferred.sample = camera.dims.w;
    deferred.pixel = full_film_index(full_film_xy(i));
    deferred.slot = i;
    deferred.state = 1u;
    return true;
}

@compute @workgroup_size(1)
fn resume_fixture() {
    if deferred.state != 1u || deferred.response_epoch != deferred.epoch ||
        deferred.response_sample != deferred.sample ||
        deferred.response_slot != deferred.slot || deferred.slot != 0u ||
        deferred.primitive >= arrayLength(&triangles) ||
        !(deferred.distance > 0.0 && deferred.distance < FAR) {
        return;
    }
    let i = deferred.slot;
    let ray = rays[i];
    if camera.dims.w != deferred.sample || deferred.pixel != full_film_index(full_film_xy(i)) ||
        ray.medium.w != 0.0 || ray.state.y != MISS || ray.value.w != 0.0 ||
        ray.d.w != 0.0 || camera.optical_meta.x != 0u ||
        triangles[deferred.primitive].glass.w != 0.0 {
        return;
    }
    rays[i] = install_intersection(ray, Hit(deferred.distance, deferred.primitive, 0u));
    deferred.state = 2u;
}
