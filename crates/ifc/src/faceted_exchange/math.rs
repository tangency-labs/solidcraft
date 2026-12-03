use solidcraft_kernel::api::{Vec2, Vec3};

pub(crate) trait Vec2Math {
    fn length(self) -> f64;
}

impl Vec2Math for Vec2 {
    fn length(self) -> f64 {
        self.x.hypot(self.y)
    }
}

pub(crate) trait Vec3Math {
    fn dot(self, other: Vec3) -> f64;
    fn cross(self, other: Vec3) -> Vec3;
    fn length(self) -> f64;
    fn length_squared(self) -> f64;
    fn project_to_plane(self, normal: Vec3) -> Vec3;
    fn distance_along(self, origin: Vec3, axis: Vec3) -> f64;
    fn to_array(self) -> [f64; 3];
}

impl Vec3Math for Vec3 {
    fn dot(self, other: Vec3) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    fn cross(self, other: Vec3) -> Vec3 {
        Vec3::new(self.y * other.z - self.z * other.y, self.z * other.x - self.x * other.z, self.x * other.y - self.y * other.x)
    }

    fn length(self) -> f64 {
        self.length_squared().sqrt()
    }

    fn length_squared(self) -> f64 {
        self.dot(self)
    }

    fn project_to_plane(self, normal: Vec3) -> Vec3 {
        let length_squared = normal.length_squared();
        if length_squared == 0. { self } else { self - normal * (self.dot(normal) / length_squared) }
    }

    fn distance_along(self, origin: Vec3, axis: Vec3) -> f64 {
        (self - origin).dot(axis)
    }

    fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
}
