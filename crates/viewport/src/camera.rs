use crate::vec::{Bounds, Vec3Ops};
use cad_values::Vec3;
use serde::{Deserialize, Serialize};

/// Column-major 4×4 matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f64; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    pub fn mul(&self, o: &Mat4) -> Mat4 {
        let mut r = [[0.0; 4]; 4];
        for (c, col) in r.iter_mut().enumerate() {
            for (rr, cell) in col.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[k][rr] * o.0[c][k]).sum();
            }
        }
        Mat4(r)
    }
    /// Transform a point; returns (x, y, z, w).
    pub fn apply(&self, p: Vec3) -> [f64; 4] {
        let v = [p.x, p.y, p.z, 1.0];
        let mut out = [0.0; 4];
        for (r, o) in out.iter_mut().enumerate() {
            *o = (0..4).map(|c| self.0[c][r] * v[c]).sum();
        }
        out
    }
    pub fn to_f32(&self) -> [[f32; 4]; 4] {
        self.0.map(|c| c.map(|x| x as f32))
    }
    /// Each column's depth turned round (w - z) for a reversed depth buffer, worked out here in
    /// f64. With a near plane far smaller than the scene (the eye inside a large assembly's box)
    /// z and w differ only past an f32's digits, and turning them round after [`Mat4::to_f32`]
    /// leaves every point at the far plane.
    pub fn turned_depth_f32(&self) -> [f32; 4] {
        self.0.map(|c| (c[3] - c[2]) as f32)
    }
}

/// The step a depth is rounded by where the backend rewrites it as `2z - w` (wgpu on OpenGL and
/// WebGL, without clip control): 2⁻²⁴ of `w`, so reversed depth keeps none of its fine steps
/// near 0 and resolves `2⁻²⁴ · depth² / near` at `depth` from the eye.
const ROUNDED_DEPTH: f64 = 1.0 / 16_777_216.0;

/// The depth step such a rounded buffer is to resolve at the target, as a share of the orbit
/// distance: 2⁻¹⁴ (0.02 mm at 300 mm).
const TARGET_STEP: f64 = 1.0 / 16_384.0;

/// The nearest near plane at which a rounded depth ([`ROUNDED_DEPTH`]) still resolves `step` at
/// `depth` from the eye.
fn near_for_depth_step(depth: f64, step: f64) -> f64 {
    ROUNDED_DEPTH * depth * depth / step
}

/// Named view orientations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StandardView {
    Front,
    Back,
    Top,
    Bottom,
    Left,
    Right,
    Iso,
}

impl StandardView {
    pub fn parse(s: &str) -> Option<StandardView> {
        Some(match s.to_ascii_lowercase().as_str() {
            "front" => StandardView::Front,
            "back" => StandardView::Back,
            "top" => StandardView::Top,
            "bottom" => StandardView::Bottom,
            "left" => StandardView::Left,
            "right" => StandardView::Right,
            "iso" | "home" | "isometric" => StandardView::Iso,
            _ => return None,
        })
    }
    /// (yaw, pitch) in radians. Yaw 0 looks along +Y (front view); the iso view looks from the
    /// front-right-top corner. Pitch is the elevation above the XY plane.
    pub fn angles(self) -> (f64, f64) {
        use std::f64::consts::{FRAC_PI_2, PI};
        match self {
            StandardView::Front => (0.0, 0.0),
            StandardView::Back => (PI, 0.0),
            StandardView::Right => (-FRAC_PI_2, 0.0),
            StandardView::Left => (FRAC_PI_2, 0.0),
            StandardView::Top => (0.0, FRAC_PI_2),
            StandardView::Bottom => (0.0, -FRAC_PI_2),
            StandardView::Iso => (-std::f64::consts::FRAC_PI_4, 0.6154797086703874),
        }
    }
}

/// Smooth ease-in-out on [0, 1] (smoothstep: at its fastest, mid-way, 1.5 times the average
/// speed, so long turns stay gentle).
pub fn ease_in_out(t: f64) -> f64 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    t * t * (3.0 - 2.0 * t)
}

/// Whether any part of a pointer step reaches the dial's central circle.
pub fn dial_enters_circle(centre: [f64; 2], from: [f64; 2], to: [f64; 2], radius: f64) -> bool {
    let point = |p: [f64; 2]| Vec3::new(p[0], p[1], 0.0);
    // By its path: imported, the trait's `dot`, `dist` and others would clash with `Vec3Ops`.
    let distance = cad_geom::vec_geom::Vec3Geom::dist_to_segment(point(centre), point(from), point(to));
    // Not `<=`: a point that isn't a number has to count as inside, so that `dial_turn` gives 0.
    !(distance > radius.max(0.0))
}

/// How far a pointer moving from `from` to `to` turned around `centre`, as a dial turns: the
/// signed angle (radians) between the two directions from the centre, positive clockwise on a
/// screen whose y grows downwards (the way [`Camera::roll_by`] turns the picture). Motion straight
/// towards or away from the centre turns nothing. Within `dead_zone` of the centre, where a tiny
/// motion would swing the direction wildly, it is 0, as it is for points that aren't finite. So
/// is a step whose straight path passes through the dead zone: a fast drag straight across the
/// centre would otherwise read as a half turn.
pub fn dial_turn(centre: [f64; 2], from: [f64; 2], to: [f64; 2], dead_zone: f64) -> f64 {
    let (ax, ay) = (from[0] - centre[0], from[1] - centre[1]);
    let (bx, by) = (to[0] - centre[0], to[1] - centre[1]);
    if dial_enters_circle(centre, from, to, dead_zone) {
        return 0.0;
    }
    let turn = (ax * by - ay * bx).atan2(ax * bx + ay * by);
    if turn.is_finite() { turn } else { 0.0 }
}

/// The cosine of 15 degrees: from here on an axis counts as seen on end
/// ([`Camera::axis_drag_turn`]).
const AXIS_ON_END: f64 = 0.965_925_826_289_068_3;

/// A unit quaternion (w, x, y, z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    pub w: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Quat {
    /// From an orthonormal right-handed basis (the columns of a rotation matrix).
    pub fn from_basis(c0: Vec3, c1: Vec3, c2: Vec3) -> Quat {
        let (m00, m11, m22) = (c0.x, c1.y, c2.z);
        let tr = m00 + m11 + m22;
        let q = if tr > 0.0 {
            let s = (tr + 1.0).sqrt() * 2.0;
            Quat { w: 0.25 * s, x: (c1.z - c2.y) / s, y: (c2.x - c0.z) / s, z: (c0.y - c1.x) / s }
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            Quat { w: (c1.z - c2.y) / s, x: 0.25 * s, y: (c1.x + c0.y) / s, z: (c2.x + c0.z) / s }
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            Quat { w: (c2.x - c0.z) / s, x: (c1.x + c0.y) / s, y: 0.25 * s, z: (c2.y + c1.z) / s }
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            Quat { w: (c0.y - c1.x) / s, x: (c2.x + c0.z) / s, y: (c2.y + c1.z) / s, z: 0.25 * s }
        };
        q.normalized()
    }
    pub fn dot(self, o: Quat) -> f64 {
        self.w * o.w + self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    fn scale(self, k: f64) -> Quat {
        Quat { w: self.w * k, x: self.x * k, y: self.y * k, z: self.z * k }
    }
    fn add(self, o: Quat) -> Quat {
        Quat { w: self.w + o.w, x: self.x + o.x, y: self.y + o.y, z: self.z + o.z }
    }
    pub fn normalized(self) -> Quat {
        let l = self.len();
        if l > 1e-300 && l.is_finite() { self.scale(1.0 / l) } else { Quat { w: 1.0, x: 0.0, y: 0.0, z: 0.0 } }
    }
    /// Shortest-arc spherical interpolation.
    pub fn slerp(self, o: Quat, t: f64) -> Quat {
        let mut d = self.dot(o);
        let o = if d < 0.0 {
            d = -d;
            o.scale(-1.0)
        } else {
            o
        };
        if d > 0.9995 {
            return self.scale(1.0 - t).add(o.scale(t)).normalized();
        }
        let th = d.clamp(-1.0, 1.0).acos();
        let s = th.sin();
        self.scale(((1.0 - t) * th).sin() / s).add(o.scale((t * th).sin() / s)).normalized()
    }
    /// The rotated basis vectors (columns of the rotation matrix).
    pub fn basis(self) -> (Vec3, Vec3, Vec3) {
        let Quat { w, x, y, z } = self;
        (
            Vec3::new(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
            Vec3::new(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
            Vec3::new(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)),
        )
    }
}

/// A camera move in progress: from one camera to another over `duration` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraAnim {
    pub from: Camera,
    pub to: Camera,
    pub start: f64,
    pub duration: f64,
    screen_up_turn: Option<f64>,
    pivot: Option<Vec3>,
    /// A pan made while the move was under way ([`CameraAnim::carry`]): where the target the
    /// move gives lies from the panned one, along the view's own right, up and back axes.
    carried: Vec3,
    /// The factor a zoom made while the move was under way scaled the distance by.
    zoom: f64,
}

impl CameraAnim {
    /// The usual length of a view change, in seconds.
    pub const DURATION: f64 = 0.5;
    /// A view change: half a second, longer for turns past a quarter turn (so a big turn, such
    /// as from the home view to the bottom, never sweeps more than about 9 degrees a frame).
    pub fn new(from: Camera, to: Camera, now: f64) -> CameraAnim {
        let turn = if from.frame == to.frame && Camera::level_blend(&from, &to) {
            let dy = (to.yaw - from.yaw + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            dy.abs().max((to.pitch - from.pitch).abs())
        } else {
            // The angle of the one turn a rolled glide makes.
            2.0 * from.orientation().dot(to.orientation()).abs().clamp(0.0, 1.0).acos()
        };
        let k = if turn.is_finite() { (turn / std::f64::consts::FRAC_PI_2).clamp(1.0, 2.0) } else { 1.0 };
        CameraAnim { from, to, start: now, duration: CameraAnim::DURATION * k, screen_up_turn: None, pivot: None, carried: Vec3::ZERO, zoom: 1.0 }
    }
    /// Animate a signed turn about screen up, as measured by the caller's kernel service.
    /// `None` retains ordinary interpolation. A duration multiplier already applied by the
    /// caller stays; this shared renderer does not select or compute the geometric angle.
    pub fn around_screen_up(mut self, angle: Option<f64>) -> Self {
        let Some(angle) = angle.filter(|angle| angle.is_finite()) else {
            self.screen_up_turn = None;
            return self;
        };
        let duration = |angle: f64| CameraAnim::DURATION * (angle.abs() / std::f64::consts::FRAC_PI_2).clamp(1.0, 2.0);
        let previous = self.screen_up_turn.map_or_else(|| Self::new(self.from, self.to, self.start).duration, duration);
        self.duration *= duration(angle) / previous;
        self.screen_up_turn = Some(angle);
        self
    }
    /// Keep `pivot` where it is on screen for the whole move (#27674). The two cameras of a turn
    /// about a point show that point at the same place, but the straight line between their
    /// targets does not: halfway through a half turn it runs through the point's own axis, so
    /// the model swung to one side and back. `None` moves the target in a straight line.
    pub fn about(mut self, pivot: Option<Vec3>) -> Self {
        self.pivot = pivot.filter(|pivot| pivot.is_finite());
        self
    }
    /// Whether this move keeps the screen's vertical axis fixed.
    pub fn is_screen_up_turn(&self) -> bool {
        self.screen_up_turn.is_some()
    }
    /// Keep a pan or zoom the user made while the move was under way: `shown` is the camera the
    /// move gave, `moved` the same camera after the pan or zoom. The rest of the move carries it,
    /// the target offset along the view's own right, up and back axes and the distance scaled, so
    /// the turn still ends exactly on `to`'s direction (a sketch's view lands square on with the
    /// pan kept, owner 2026-12-11). When `moved` looks another way (an orbit), the user took the
    /// direction over: nothing is carried and this returns false, for the caller to stop the move.
    pub fn carry(&mut self, shown: &Camera, moved: &Camera) -> bool {
        let direction = |c: &Camera| (c.yaw, c.pitch, c.roll, c.up, c.frame);
        if direction(shown) != direction(moved) || !shown.is_valid() || !moved.is_valid() {
            return false;
        }
        // `moved` looks the same way as `shown`: its frame is the frame of the move's camera.
        let carried = self.carried + moved.frame_coords(shown.target);
        let zoom = self.zoom * (moved.distance / shown.distance);
        if !carried.is_finite() || !(zoom.is_finite() && zoom > 0.0) {
            return false;
        }
        (self.carried, self.zoom) = (carried, zoom);
        true
    }
    /// Where the move ends: `to`, with any pan and zoom carried ([`CameraAnim::carry`]).
    pub fn end(&self) -> Camera {
        self.with_carried(self.to)
    }
    /// `camera` with the carried pan and zoom applied in its own frame. Its direction is untouched.
    fn with_carried(&self, mut camera: Camera) -> Camera {
        if self.carried == Vec3::ZERO && self.zoom == 1.0 {
            return camera;
        }
        // The move's target goes where `carried` places it from the panned target.
        let target = camera.target;
        camera.place(target, self.carried);
        camera.distance *= self.zoom;
        camera
    }
    /// The camera at time `now`, and whether the move has finished.
    pub fn sample(&self, now: f64) -> (Camera, bool) {
        let (camera, done) = self.sample_move(now);
        (self.with_carried(camera), done)
    }
    /// [`CameraAnim::sample`] before any carried pan and zoom.
    fn sample_move(&self, now: f64) -> (Camera, bool) {
        let t = if self.duration > 0.0 { (now - self.start) / self.duration } else { 1.0 };
        if !(t < 1.0) {
            return (self.to, true);
        }
        let eased = ease_in_out(t);
        let mut camera = Camera::interpolate(&self.from, &self.to, eased);
        if let Some(angle) = self.screen_up_turn
            && eased > 0.0
            && eased < 1.0
        {
            let mut orientation = self.from;
            orientation.rotate_in_view(Vec3::new(0.0, angle * eased, 0.0));
            camera.yaw = orientation.yaw;
            camera.pitch = orientation.pitch;
            camera.roll = orientation.roll;
        }
        if let Some(pivot) = self.pivot
            && eased > 0.0
        {
            let (from, to) = (self.from.frame_coords(pivot), self.to.frame_coords(pivot));
            camera.place(pivot, from + (to - from) * eased);
        }
        (camera, false)
    }
}

/// Which world axis points up in the view (#3): Z (the default) or Y, as most STEP files from
/// other systems are modelled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpAxis {
    #[default]
    Z,
    Y,
}

impl UpAxis {
    /// The world's up direction.
    pub fn dir(self) -> Vec3 {
        match self {
            UpAxis::Z => Vec3::Z,
            UpAxis::Y => Vec3::Y,
        }
    }
    /// A world vector in the camera's Z-up frame (yaw turns about the frame's Z).
    pub fn to_frame(self, v: Vec3) -> Vec3 {
        match self {
            UpAxis::Z => v,
            UpAxis::Y => Vec3::new(v.x, -v.z, v.y),
        }
    }
    /// A Z-up frame vector in the world.
    pub fn from_frame(self, v: Vec3) -> Vec3 {
        match self {
            UpAxis::Z => v,
            UpAxis::Y => Vec3::new(v.x, v.z, -v.y),
        }
    }
}

/// A design's own view frame (#6455, Set as Front / Top in the axes navigator's menu): the world
/// directions its FRONT and TOP point to. It takes the place of the up axis preference for that
/// design: the standard views, Home and the orbit's up axis follow it. Both are principal world
/// axes at right angles; geometry doesn't move.
///
/// Stored compactly: each direction is one of the six signed world axes, so a frame is two bytes
/// (a camera carries one, and the host's per-task slot is budgeted). It saves as the two vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "WireFrame", try_from = "WireFrame")]
pub struct ViewFrame {
    /// Out of the FRONT face: from the target toward the eye of the front view.
    front: SignedAxis,
    /// Out of the TOP face.
    top: SignedAxis,
}

/// A signed world axis: one of the six directions a frame's FRONT or TOP points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SignedAxis {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl SignedAxis {
    fn of(v: Vec3) -> Option<SignedAxis> {
        [
            (Vec3::X, SignedAxis::PosX),
            (Vec3::new(-1.0, 0.0, 0.0), SignedAxis::NegX),
            (Vec3::Y, SignedAxis::PosY),
            (Vec3::new(0.0, -1.0, 0.0), SignedAxis::NegY),
            (Vec3::Z, SignedAxis::PosZ),
            (Vec3::new(0.0, 0.0, -1.0), SignedAxis::NegZ),
        ]
        .into_iter()
        .find(|(axis, _)| *axis == v)
        .map(|(_, s)| s)
    }
    fn vector(self) -> Vec3 {
        match self {
            SignedAxis::PosX => Vec3::X,
            // Literals: negating a zero component would save as "-0.0".
            SignedAxis::NegX => Vec3::new(-1.0, 0.0, 0.0),
            SignedAxis::PosY => Vec3::Y,
            SignedAxis::NegY => Vec3::new(0.0, -1.0, 0.0),
            SignedAxis::PosZ => Vec3::Z,
            SignedAxis::NegZ => Vec3::new(0.0, 0.0, -1.0),
        }
    }
}

/// The saved form of a [`ViewFrame`]: its two vectors.
#[derive(Serialize, Deserialize)]
struct WireFrame {
    front: Vec3,
    top: Vec3,
}

impl From<ViewFrame> for WireFrame {
    fn from(f: ViewFrame) -> WireFrame {
        WireFrame { front: f.front(), top: f.top() }
    }
}

impl TryFrom<WireFrame> for ViewFrame {
    type Error = &'static str;
    fn try_from(w: WireFrame) -> Result<ViewFrame, Self::Error> {
        ViewFrame::new(w.front, w.top).ok_or("a frame is two principal axes at right angles")
    }
}

/// A saved frame loads only when both directions are exact principal axes at right angles; any
/// other saved frame reads as none, so a file with a bad one still opens on the up axis preference.
pub fn frame_or_none<'de, D>(d: D) -> Result<Option<ViewFrame>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<serde_json::Value>::deserialize(d)?.and_then(exact_frame))
}

/// A frame written out as `{front, top}`, two exact principal axes at right angles; None for
/// anything else.
fn exact_frame(v: serde_json::Value) -> Option<ViewFrame> {
    #[derive(Deserialize)]
    struct Saved {
        front: Vec3,
        top: Vec3,
    }
    let exact = |v: Vec3| nearest_axis(v) == Some(v);
    serde_json::from_value::<Saved>(v).ok().and_then(|s| if exact(s.front) && exact(s.top) { ViewFrame::new(s.front, s.top) } else { None })
}

/// Which frame a camera given as JSON says its angles are in (#6455). The rule every camera
/// reader follows: a camera the view commands or `ui.camera` give back always carries `frame`,
/// `{front, top}` or `null` for no design frame (the up axis), so replayed after the design's
/// frame changed it still shows the view it was captured at. A camera with no `frame` key is
/// written by hand and is read in the design's current frame.
///
/// `Ok(None)`: no `frame` key. `Ok(Some(None))`: `null`. `Ok(Some(Some(f)))`: that frame. A
/// `frame` that is neither is refused, never read as none.
pub fn stated_frame(camera: &serde_json::Value) -> Result<Option<Option<ViewFrame>>, String> {
    match camera.get("frame") {
        None => Ok(None),
        Some(serde_json::Value::Null) => Ok(Some(None)),
        Some(f) => exact_frame(f.clone())
            .map(|f| Some(Some(f)))
            .ok_or_else(|| "camera `frame` must be null or {front, top}: two principal world axes at right angles".to_string()),
    }
}

/// A camera as the view commands and `ui.camera` give it back: like [`Camera`]'s own form, with
/// `frame` always there, `null` when it has none ([`stated_frame`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Captured(pub Camera);

impl Serialize for Captured {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error as _;
        let mut v = serde_json::to_value(self.0).map_err(S::Error::custom)?;
        if let Some(o) = v.as_object_mut() {
            o.insert("frame".into(), serde_json::to_value(self.0.frame).map_err(S::Error::custom)?);
        }
        v.serialize(s)
    }
}

/// `serialize_with` for a reply's camera: its [`Captured`] form.
pub fn serialize_captured<S: serde::Serializer>(camera: &Camera, s: S) -> Result<S::Ok, S::Error> {
    Captured(*camera).serialize(s)
}

/// Which face Set as names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameFace {
    Front,
    Top,
}

/// The principal axis nearest `v` (None for a zero or non-finite vector).
pub fn nearest_axis(v: Vec3) -> Option<Vec3> {
    if !v.is_finite() {
        return None;
    }
    let (ax, ay, az) = (v.x.abs(), v.y.abs(), v.z.abs());
    let m = ax.max(ay).max(az);
    if !(m > 1e-12) {
        return None;
    }
    Some(if ax == m {
        Vec3::new(v.x.signum(), 0.0, 0.0)
    } else if ay == m {
        Vec3::new(0.0, v.y.signum(), 0.0)
    } else {
        Vec3::new(0.0, 0.0, v.z.signum())
    })
}

impl ViewFrame {
    /// A frame from two directions, each rounded to its nearest principal axis; None unless they
    /// end up at right angles.
    pub fn new(front: Vec3, top: Vec3) -> Option<ViewFrame> {
        let (front, top) = (nearest_axis(front)?, nearest_axis(top)?);
        (front.dot(top).abs() < 0.5).then_some(ViewFrame { front: SignedAxis::of(front)?, top: SignedAxis::of(top)? })
    }
    /// Out of the FRONT face.
    pub fn front(self) -> Vec3 {
        self.front.vector()
    }
    /// Out of the TOP face.
    pub fn top(self) -> Vec3 {
        self.top.vector()
    }
    /// Out of the RIGHT face.
    pub fn right(self) -> Vec3 {
        self.top().cross(self.front())
    }
    /// A world vector in the Z-up frame yaw and pitch are measured in (front along −Y).
    pub fn to_frame(self, w: Vec3) -> Vec3 {
        Vec3::new(w.dot(self.right()), -w.dot(self.front()), w.dot(self.top()))
    }
    /// A frame vector in the world.
    pub fn from_frame(self, v: Vec3) -> Vec3 {
        self.right() * v.x - self.front() * v.y + self.top() * v.z
    }
    /// Set as Front (or Top) from `cam`'s view: the principal axis nearest the view becomes
    /// `face`. The other face stays where it was when it is at right angles to the new one; else
    /// it becomes the principal axis nearest the screen's up (#6455).
    pub fn set_from_view(cam: &Camera, face: FrameFace) -> Option<ViewFrame> {
        let (_, screen_up, back) = cam.basis();
        // Midway between two faces the nearest one is rounding, not the view: refused.
        let mut sizes = [back.x.abs(), back.y.abs(), back.z.abs()];
        sizes.sort_by(|a, b| b.total_cmp(a));
        if sizes[0] - sizes[1] < 5f64.to_radians().sin() {
            return None;
        }
        let chosen = nearest_axis(back)?;
        let (kept, toward) = match face {
            FrameFace::Front => (cam.from_frame(Vec3::Z), screen_up),
            FrameFace::Top => (cam.from_frame(-Vec3::Y), screen_up),
        };
        let other = nearest_axis(kept)
            .filter(|k| k.dot(chosen).abs() < 0.5)
            .or_else(|| nearest_axis(toward - chosen * toward.dot(chosen)))
            .filter(|k| k.dot(chosen).abs() < 0.5)?;
        match face {
            FrameFace::Front => ViewFrame::new(chosen, other),
            FrameFace::Top => ViewFrame::new(other, chosen),
        }
    }
}

/// Orbit camera around `target`. Yaw and pitch are about the up axis (Z, or Y for a Y-up
/// world): with Y up, the front view looks along −Z and the top view down −Y. A design's own
/// [`ViewFrame`] takes the place of the up axis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub target: Vec3,
    /// Rotation about Z; 0 = looking along +Y (from the front).
    pub yaw: f64,
    /// Elevation above the XY plane, in [−π/2, π/2]. Roll preserves orientation across poles.
    pub pitch: f64,
    /// Rotation about the viewing direction. Zero keeps the world's up axis vertical.
    #[serde(default)]
    pub roll: f64,
    /// Distance from target to eye.
    pub distance: f64,
    /// Vertical field of view (radians); 0 = orthographic, also when a camera leaves it out.
    #[serde(default)]
    pub fov: f64,
    /// The world's up axis.
    #[serde(default)]
    pub up: UpAxis,
    /// The design's own view frame, when it has one: it takes the place of `up`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "frame_or_none")]
    pub frame: Option<ViewFrame>,
}

impl Default for Camera {
    fn default() -> Self {
        let (yaw, pitch) = StandardView::Iso.angles();
        Camera { target: Vec3::ZERO, yaw, pitch, roll: 0.0, distance: 200.0, fov: 0.0, up: UpAxis::Z, frame: None }
    }
}

/// Returns the largest absolute component of `v` (avoids squaring overflow on huge coordinates).
pub fn max_abs(v: Vec3) -> f64 {
    v.x.abs().max(v.y.abs()).max(v.z.abs())
}

/// Shift a plane's signed offset `d` (for `normal · p = d`) into coordinates shifted by `origin`
/// (`p' = p - origin`, giving `normal · p' = d - normal · origin`) in `f64`.
pub fn shift_plane_offset(normal: Vec3, d: f64, origin: Vec3) -> f64 {
    if origin == Vec3::ZERO { d } else { d - cad_geom::vector::dot([normal.x, normal.y, normal.z], [origin.x, origin.y, origin.z]) }
}

/// Keep world positions near the origin before narrowing them to `f32` for GPU drawing.
///
/// Returns `current` while `cam.target` stays within `64` half-heights of it (returning
/// [`Vec3::ZERO`] near the world origin, with hysteresis so small moves do not rebuild the
/// scene), otherwise `cam.target`. At `64` half-heights, `f32` coordinate spacing at the
/// target stays under `2^-17` of half-height (below 0.01 px even on high-DPI views).
pub fn render_origin(current: Vec3, cam: &Camera) -> Vec3 {
    const KEEP_SPAN: f64 = 64.0;
    let hh = cam.half_height();
    if !cam.target.is_finite() || !hh.is_finite() {
        return Vec3::ZERO;
    }
    let keep = KEEP_SPAN * hh.max(1e-3);
    if !keep.is_finite() {
        return Vec3::ZERO;
    }
    let current = if current.is_finite() { current } else { Vec3::ZERO };
    let home = if current == Vec3::ZERO { keep } else { keep * 0.5 };
    if max_abs(cam.target) <= home {
        return Vec3::ZERO;
    }
    if current != Vec3::ZERO && max_abs(cam.target - current) <= keep {
        return current;
    }
    cam.target
}

/// Express a column-major affine transform `m` (`p -> R p + t`) in coordinates shifted by
/// `origin` (`p' = p - origin`, giving `p' -> R p' + (R origin + t - origin)`), computed in
/// `f64` so rotations around a pivot far from the world origin keep full precision.
pub fn shift_affine(mut m: [[f64; 4]; 4], origin: Vec3) -> [[f64; 4]; 4] {
    if origin == Vec3::ZERO || !origin.is_finite() {
        return m;
    }
    let o = [origin.x, origin.y, origin.z];
    for r in 0..3 {
        let moved = (0..3).map(|c| m[c][r] * o[c]).sum::<f64>() + m[3][r] - o[r];
        if moved.is_finite() {
            m[3][r] = moved;
        }
    }
    m
}

/// Shift a local-to-world placement transform `m` (`p_local -> R p_local + t`) so its output lies
/// in coordinates shifted by `origin` (`p_local -> R p_local + (t - origin)`).
///
/// Unlike [`shift_affine`], the input vertices are unshifted part-local coordinates, so the
/// translation is subtracted directly without conjugating by `R`.
pub fn shift_placement(mut m: [[f64; 4]; 4], origin: Vec3) -> [[f64; 4]; 4] {
    if origin == Vec3::ZERO || !origin.is_finite() {
        return m;
    }
    let o = [origin.x, origin.y, origin.z];
    for r in 0..3 {
        let moved = m[3][r] - o[r];
        if moved.is_finite() {
            m[3][r] = moved;
        }
    }
    m
}

impl Camera {
    /// This camera with its target expressed relative to `origin` in `f64`.
    pub fn shifted(self, origin: Vec3) -> Camera {
        if origin == Vec3::ZERO || !origin.is_finite() {
            return self;
        }
        Camera { target: self.target - origin, ..self }
    }
    /// Direction from the target toward the eye.
    pub fn back(&self) -> Vec3 {
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        self.from_frame(Vec3::new(-self.yaw.sin() * cp, -self.yaw.cos() * cp, sp).normalized().unwrap_or(Vec3::Z))
    }
    /// The world's up direction (the design's TOP when it has its own frame).
    pub fn up_dir(&self) -> Vec3 {
        self.frame.map_or(self.up.dir(), |f| f.top())
    }
    /// A world vector in the camera's Z-up frame (where yaw and pitch are measured).
    pub fn to_frame(&self, v: Vec3) -> Vec3 {
        match self.frame {
            Some(f) => f.to_frame(v),
            None => self.up.to_frame(v),
        }
    }
    /// A Z-up frame vector in the world.
    pub fn from_frame(&self, v: Vec3) -> Vec3 {
        match self.frame {
            Some(f) => f.from_frame(v),
            None => self.up.from_frame(v),
        }
    }
    pub fn eye(&self) -> Vec3 {
        self.target + self.back() * self.distance
    }
    /// Camera basis: right, up, back (orthonormal).
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let b = self.back();
        let right = self.from_frame(Vec3::new(self.yaw.cos(), -self.yaw.sin(), 0.0));
        let up = b.cross(right).normalized().unwrap_or(self.up_dir());
        let (s, c) = self.roll.sin_cos();
        (right * c + up * s, up * c - right * s, b)
    }
    pub fn view(&self) -> Mat4 {
        let (r, u, b) = self.basis();
        let e = self.eye();
        Mat4([[r.x, u.x, b.x, 0.0], [r.y, u.y, b.y, 0.0], [r.z, u.z, b.z, 0.0], [-r.dot(e), -u.dot(e), -b.dot(e), 1.0]])
    }
    /// Half the visible height at the target distance.
    pub fn half_height(&self) -> f64 {
        if self.fov > 0.0 { self.distance * (self.fov * 0.5).tan() } else { self.distance * 0.4 }
    }
    /// Half the visible height at the depth of world point `p`: what [`Camera::half_height`] is at
    /// the target, taken where `p` is. A widget that keeps a share of the view's height (the origin
    /// planes and axes, #24137) takes its size from this at its own position, so it keeps that share
    /// wherever the target is.
    ///
    /// Orthographic views have no depth scale: exactly [`Camera::half_height`]. In perspective it is
    /// `depth * tan(fov / 2)`, the depth being `p`'s distance from the eye along the view axis. The
    /// size an object of world length `L = k * half_height_at(p)` takes on screen is then
    /// `L / (2 * depth * tan(fov / 2)) = k / 2`, the same at every depth in front of the eye.
    /// Measured at the target instead, `zoom_at` and panning can leave the target far behind `p`
    /// (depth(p) << distance) and the widget grows by `distance / depth(p)` until it fills the view.
    ///
    /// A point at or behind the eye plane, or nearer than the near-plane floor [`Camera::clip`] keeps
    /// (a thousandth of the distance), is taken at that floor: the size stays finite and positive,
    /// shrinks continuously to it as the point nears the eye, and never turns negative, zero or
    /// infinite. The point itself is clipped there; a widget reaching it from just in front of the
    /// eye keeps a constant share of the view down to the floor, where a larger value would flare
    /// it up in the instant before it leaves the view.
    /// A non-finite depth falls back to [`Camera::half_height`].
    pub fn half_height_at(&self, p: Vec3) -> f64 {
        if self.fov > 0.0 {
            // From the target, not the eye: at the target this is exactly `distance`, so a widget
            // sized at the target keeps the size `half_height` gave it.
            let depth = self.distance + (self.target - p).dot(self.back());
            if depth.is_finite() {
                return depth.max((self.distance * 1e-3).max(1e-9)) * (self.fov * 0.5).tan();
            }
        }
        self.half_height()
    }
    /// Near/far planes that keep a scene of radius `radius` around the target visible.
    pub fn clip(&self, radius: f64) -> (f64, f64) {
        let r = radius.max(1e-3);
        if self.fov > 0.0 {
            ((self.distance - r * 2.0).max(self.distance * 1e-3).max(1e-3), self.distance + r * 2.0)
        } else {
            (self.distance - r * 4.0 - 1.0, self.distance + r * 4.0 + 1.0)
        }
    }
    /// Clip a known scene, retaining the radius-based margin for grids and overlays.
    /// In perspective the orbit distance is not the nearest geometry's depth: a deep assembly
    /// can reach almost to the eye. Cap the usual near plane at half that nearest depth so the
    /// distance-based precision floor cannot clip its front components after a projection change.
    pub fn clip_bounds(&self, bounds: &Bounds) -> (f64, f64) {
        let fallback = self.clip((self.half_height() * 2.0).max(50.0));
        if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() {
            return fallback;
        }
        let radius = bounds.diagonal() * 0.5 + bounds.center().dist(self.target);
        if !radius.is_finite() {
            return fallback;
        }
        let (near, far) = self.clip(radius.max(self.half_height() * 2.0).max(10.0));
        if self.fov <= 0.0 {
            return (near, far);
        }
        let back = self.back();
        let nearest = Vec3::new(
            if back.x >= 0.0 { bounds.max.x } else { bounds.min.x },
            if back.y >= 0.0 { bounds.max.y } else { bounds.min.y },
            if back.z >= 0.0 { bounds.max.z } else { bounds.min.z },
        );
        let depth = self.distance + (self.target - nearest).dot(back);
        if !depth.is_finite() {
            return (near, far);
        }
        // A box crossing the eye uses the minimum positive near plane; points behind the eye
        // still cannot be projected. The floor is one micrometre, scaled down with the distance
        // so a close view (see `hold_min_distance`) still sees what is in front of the eye (#16628).
        (near.min((depth * 0.5).max((self.distance * 1e-3).clamp(1e-6, 1e-3))), far)
    }
    /// [`Camera::clip_bounds`] for a depth buffer that loses the floats' fine steps near 0
    /// (OpenGL): in perspective the near plane stays far enough out, 1/1024 of the orbit
    /// distance, for the faces at the target to keep their order. What is nearer the eye than
    /// that is clipped. With the near plane at 1 µm, a face 300 mm away was resolved to 5 mm
    /// and hidden faces showed through (#36345).
    pub fn clip_bounds_rounded(&self, bounds: &Bounds) -> (f64, f64) {
        let (near, far) = self.clip_bounds(bounds);
        if self.fov <= 0.0 {
            return (near, far);
        }
        (near.max(near_for_depth_step(self.distance, self.distance * TARGET_STEP)), far)
    }
    /// Projection to clip space (OpenGL/wgpu style, depth 0..1).
    pub fn proj(&self, aspect: f64, near: f64, far: f64) -> Mat4 {
        let aspect = if aspect.is_finite() && aspect > 1e-6 { aspect } else { 1.0 };
        let (n, f) = (near, far.max(near + 1e-6));
        if self.fov > 0.0 {
            let t = 1.0 / (self.fov * 0.5).tan();
            Mat4([[t / aspect, 0.0, 0.0, 0.0], [0.0, t, 0.0, 0.0], [0.0, 0.0, f / (n - f), -1.0], [0.0, 0.0, n * f / (n - f), 0.0]])
        } else {
            let h = self.half_height();
            let w = h * aspect;
            Mat4([[1.0 / w, 0.0, 0.0, 0.0], [0.0, 1.0 / h, 0.0, 0.0], [0.0, 0.0, 1.0 / (n - f), 0.0], [0.0, 0.0, n / (n - f), 1.0]])
        }
    }
    pub fn view_proj(&self, aspect: f64, radius: f64) -> Mat4 {
        let (n, f) = self.clip(radius);
        self.proj(aspect, n, f).mul(&self.view())
    }
    /// View-projection using the current scene bounds to admit nearby components.
    pub fn view_proj_bounds(&self, aspect: f64, bounds: &Bounds) -> Mat4 {
        let (n, f) = self.clip_bounds(bounds);
        self.proj(aspect, n, f).mul(&self.view())
    }
    /// [`Camera::view_proj_bounds`] with the planes of [`Camera::clip_bounds_rounded`].
    pub fn view_proj_bounds_rounded(&self, aspect: f64, bounds: &Bounds) -> Mat4 {
        let (n, f) = self.clip_bounds_rounded(bounds);
        self.proj(aspect, n, f).mul(&self.view())
    }
    /// World point → pixel coordinates (x right, y down) and depth (0 near … 1 far).
    pub fn to_screen(&self, p: Vec3, w: f64, h: f64, radius: f64) -> Option<(f64, f64, f64)> {
        let c = self.view_proj(w / h.max(1.0), radius).apply(p);
        if c[3].abs() < 1e-12 {
            return None;
        }
        let (x, y, z) = (c[0] / c[3], c[1] / c[3], c[2] / c[3]);
        (c[3] > 0.0).then_some(((x + 1.0) * 0.5 * w, (1.0 - y) * 0.5 * h, z))
    }
    /// Picking ray through pixel (x, y): origin and unit direction.
    pub fn ray(&self, x: f64, y: f64, w: f64, h: f64) -> (Vec3, Vec3) {
        let (r, u, b) = self.basis();
        let hh = self.half_height();
        let aspect = w / h.max(1.0);
        let nx = (x / w.max(1.0)) * 2.0 - 1.0;
        let ny = 1.0 - (y / h.max(1.0)) * 2.0;
        if self.fov > 0.0 {
            let d = (r * (nx * hh * aspect) + u * (ny * hh) - b * self.distance).normalized().unwrap_or(-b);
            (self.eye(), d)
        } else {
            let o = self.target + r * (nx * hh * aspect) + u * (ny * hh) + b * (self.distance * 4.0);
            (o, -b)
        }
    }
    /// Zoom by `factor` (< 1 zooms in) toward a world point that stays put on screen. The distance
    /// stays within 1e-3 to 1e7, except that a camera already past a bound (Fit frames a model
    /// some kilometres across from farther than 1e7) is never pulled to it: zooming in from there
    /// goes by the factor, and zooming further out leaves the distance as it is.
    pub fn zoom_at(&mut self, factor: f64, anchor: Option<Vec3>) {
        let f = if factor.is_finite() { factor.clamp(0.05, 20.0) } else { 1.0 };
        let (low, high) =
            if self.distance.is_finite() && self.distance > 0.0 { (self.distance.min(1e-3), self.distance.max(1e7)) } else { (1e-3, 1e7) };
        let nd = (self.distance * f).clamp(low, high);
        if let Some(a) = anchor {
            if self.fov > 0.0 {
                self.target = a + (self.target - a) * (nd / self.distance);
            } else {
                // Orthographic: the view scale changes, the depth does not. The target moves only within the
                // view plane, so zooming at a point nearer or farther than the target never drifts it along the
                // view direction (#16601).
                let (_, _, b) = self.basis();
                let d = a - self.target;
                let plane = d - b * d.dot(b);
                self.target += plane * (1.0 - nd / self.distance);
            }
        }
        self.distance = nd;
    }
    /// Keep a perspective eye at least `min` from the target (#16628). Zooming in shrinks the
    /// distance geometrically, so left alone it collapses toward zero: the near plane then clips the
    /// model and the origin planes fill the screen. At the bound the eye keeps going where the
    /// zoom put it, and the TARGET is dollied forward along the view ray instead (eye and target
    /// move together, the eye does not jump): the view never degenerates, and the user can still
    /// fly close, in steps that shrink with the bound. Orthographic views have no eye, so are left alone.
    pub fn hold_min_distance(&mut self, min: f64) {
        if self.fov > 0.0 && min.is_finite() && min > 0.0 && self.distance.is_finite() && self.distance < min {
            self.target -= self.back() * (min - self.distance);
            self.distance = min;
        }
    }
    /// Pan by a screen delta in pixels for a viewport of height `h`.
    pub fn pan(&mut self, dx: f64, dy: f64, h: f64) {
        let (r, u, _) = self.basis();
        let k = 2.0 * self.half_height() / h.max(1.0);
        self.target = self.target - r * (dx * k) + u * (dy * k);
    }
    /// Orbit by pixel deltas. The model follows the cursor: dragging right turns the side
    /// facing the viewer to the right.
    pub fn orbit(&mut self, dx: f64, dy: f64) {
        let lim = std::f64::consts::FRAC_PI_2 - 1e-4;
        self.yaw = (self.yaw + dx * 0.008) % std::f64::consts::TAU;
        self.pitch = (self.pitch + dy * 0.008).clamp(-lim, lim);
    }
    /// Orbit by pixel deltas about `pivot`: the camera turns rigidly about it, so the pivot keeps
    /// its place in the camera's frame and on screen, in perspective as in parallel views.
    pub fn orbit_about(&mut self, dx: f64, dy: f64, pivot: Vec3) {
        let keep = self.frame_coords(pivot);
        self.orbit(dx, dy);
        self.place(pivot, keep);
    }
    /// Where `p` lies from the target along the camera's right, up and back axes.
    pub fn frame_coords(&self, p: Vec3) -> Vec3 {
        let (r, u, b) = self.basis();
        let d = p - self.target;
        Vec3::new(d.dot(r), d.dot(u), d.dot(b))
    }
    /// Move the target so `p` lies at `coords` (from [`Camera::frame_coords`]) in the camera's
    /// frame: with the distance unchanged, `p` is where it was on screen.
    pub fn place(&mut self, p: Vec3, coords: Vec3) {
        let (r, u, b) = self.basis();
        self.target = p - (r * coords.x + u * coords.y + b * coords.z);
    }
    /// Rotate the image about the viewing direction.
    pub fn roll_by(&mut self, radians: f64) {
        if radians.is_finite() {
            self.roll = (self.roll + radians) % std::f64::consts::TAU;
        }
    }
    /// Rotate about the current screen right, up and back axes (radians), without a pole
    /// limit. Reconstruct both heading and roll so crossing a pole keeps the image continuous.
    pub fn rotate_in_view(&mut self, radians: Vec3) {
        if !self.is_valid() || !radians.is_finite() {
            return;
        }
        let angle = radians.x.hypot(radians.y).hypot(radians.z);
        if !(angle > 1e-12) || !angle.is_finite() {
            return;
        }
        let (right, up, back) = self.basis();
        let Some(axis) = (right * (radians.x / angle) + up * (radians.y / angle) + back * (radians.z / angle)).normalized() else { return };
        let (sin, cos) = angle.sin_cos();
        let rotate = |v: Vec3| v * cos + axis.cross(v) * sin + axis * (axis.dot(v) * (1.0 - cos));
        if let Some(turned) = self.with_frame(rotate(right), rotate(back)) {
            *self = turned;
        }
    }
    /// Turn the model on screen by `radians` about the unit world direction `axis`, counter-clockwise as
    /// seen by a viewer the axis points at.
    pub fn turn_model(&mut self, axis: Vec3, radians: f64) {
        // The camera goes the other way round for the model to turn this way.
        self.rotate_in_view(self.seen_direction(axis) * -radians);
    }
    /// The unit world direction `v` along the camera's right, up and back axes.
    fn seen_direction(&self, v: Vec3) -> Vec3 {
        Camera { target: Vec3::ZERO, ..*self }.frame_coords(v)
    }
    /// One step of a drag that turns the model about the unit world direction `axis` alone, as `turn_model`
    /// takes it. The side facing the viewer follows the pointer at the orbit's own rate: only the
    /// motion across the axis counts. An axis within 15 degrees of the line of sight has no side to
    /// pull, so there the pointer goes around `centre` (where the axis is on screen) like a dial.
    pub fn axis_drag_turn(&self, axis: Vec3, centre: [f64; 2], from: [f64; 2], to: [f64; 2], dead_zone: f64) -> f64 {
        let seen = self.seen_direction(axis);
        // The way a point on the near side goes on the screen (whose y grows downwards).
        let Some(way) = cad_geom::vector::unit([seen.y, seen.x, 0.0]).filter(|_| seen.z.abs() < AXIS_ON_END) else {
            return -dial_turn(centre, from, to, dead_zone) * seen.z.signum();
        };
        let turn = cad_geom::vector::distance_along([to[0], to[1], 0.0], [from[0], from[1], 0.0], way) * 0.008;
        if turn.is_finite() { turn } else { 0.0 }
    }
    /// This camera as the view commands give it back, with its frame always stated.
    pub fn captured(&self) -> Captured {
        Captured(*self)
    }
    /// The same view in `frame`: the picture and the look direction are kept, and the angles are
    /// read again in that frame.
    pub fn in_frame(&self, frame: Option<ViewFrame>) -> Camera {
        if self.frame == frame {
            return *self;
        }
        let (right, _, back) = self.basis();
        let target = Camera { frame, ..*self };
        target.with_frame(right, back).unwrap_or(target)
    }
    /// Express this view using a different up axis without moving or rolling it on screen.
    pub fn in_up_axis(&self, up: UpAxis) -> Camera {
        let target = Camera { up, ..*self };
        if self.up == up || self.frame.is_some() {
            return target;
        }
        let (right, _, back) = self.basis();
        target.with_frame(right, back).unwrap_or(target)
    }

    /// The same camera turned so its screen right and back are `right` and `back` (world
    /// directions). Straight up or down the heading is kept and roll carries the turn. `None`
    /// when the frame gives no finite angles.
    pub fn with_frame(&self, right: Vec3, back: Vec3) -> Option<Camera> {
        let back = back.normalized()?;
        let framed = self.to_frame(back);
        let yaw = if framed.x.hypot(framed.y) < 1e-10 { self.yaw } else { (-framed.x).atan2(-framed.y) };
        let pitch = framed.z.clamp(-1.0, 1.0).asin();
        let base_right = self.from_frame(Vec3::new(yaw.cos(), -yaw.sin(), 0.0));
        let base_up = back.cross(base_right).normalized()?;
        let roll = right.dot(base_up).atan2(right.dot(base_right));
        (yaw.is_finite() && pitch.is_finite() && roll.is_finite()).then_some(Camera { yaw, pitch, roll, ..*self })
    }
    /// Orbit by pixel deltas like [`Camera::orbit`], without its pole limit: sideways turns
    /// about the world's up axis and up/down tilts about the screen's right, on over the top.
    /// Upside down (past a pole) sideways turns the other way, so the model still follows the
    /// cursor.
    pub fn orbit_unlimited(&mut self, dx: f64, dy: f64) {
        if !self.is_valid() || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let upright = self.basis().1.dot(self.up_dir()) >= 0.0;
        let turn = if upright { dx } else { -dx } * 0.008;
        self.yaw = (self.yaw + turn) % std::f64::consts::TAU;
        self.rotate_in_view(Vec3::new(-dy * 0.008, 0.0, 0.0));
    }
    /// [`Camera::orbit_unlimited`] with the pointer's motion taken through the view's roll
    /// (#12458): the part of it across the world's up axis as the screen shows it turns about
    /// that axis, the part along it tilts about the level axis across the screen. The model
    /// follows the cursor upright, upside down or rolled on its side, and the roll is kept.
    /// Upright and upside down it is the same as [`Camera::orbit_unlimited`]; looking straight
    /// along the up axis, the screen's own axes are used.
    pub fn orbit_unlimited_through_roll(&mut self, dx: f64, dy: f64) {
        if !self.is_valid() || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let (right, up, _) = self.basis();
        let world_up = self.up_dir();
        // The world's up axis on screen (y down).
        let (ux, uy) = (world_up.dot(right), -world_up.dot(up));
        let len = ux.hypot(uy);
        let (ux, uy) = if len > 1e-6 { (ux / len, uy / len) } else { (0.0, -1.0) };
        let turn = (dy * ux - dx * uy) * 0.008;
        let along = dx * ux + dy * uy;
        self.yaw = (self.yaw + turn) % std::f64::consts::TAU;
        self.rotate_in_view(Vec3::new(-along * uy * 0.008, -along * ux * 0.008, 0.0));
    }
    pub fn set_view(&mut self, v: StandardView) {
        let lim = std::f64::consts::FRAC_PI_2 - 1e-6;
        let (y, p) = v.angles();
        self.yaw = y;
        self.pitch = p.clamp(-lim, lim);
        self.roll = 0.0;
    }
    /// The standard axis view this camera faces, if its view direction is within `tol` radians
    /// of one of the six axis views (Front, Back, Left, Right, Top, Bottom). Iso is never
    /// reported. At the poles (Top/Bottom) the yaw is degenerate, so any yaw counts as aligned.
    /// Used by the "perspective while orbiting, orthographic on faces" view mode (#2682).
    pub fn aligned_standard_view(&self, tol: f64) -> Option<StandardView> {
        use std::f64::consts::FRAC_PI_2;
        if !self.yaw.is_finite() || !self.pitch.is_finite() || !(tol > 0.0) {
            return None;
        }
        // Top / Bottom: aligned when the elevation reaches the pole within the tolerance
        // (`set_view` stops a hair short of pi/2, so the slack covers the exact views too).
        if FRAC_PI_2 - self.pitch.abs() <= tol {
            return Some(if self.pitch >= 0.0 { StandardView::Top } else { StandardView::Bottom });
        }
        // The four side views sit at pitch 0 with yaw on a multiple of pi/2.
        if self.pitch.abs() > tol {
            return None;
        }
        let quarter = (self.yaw / FRAC_PI_2).round().rem_euclid(4.0);
        let off = (self.yaw / FRAC_PI_2).rem_euclid(1.0);
        let off = off.min(1.0 - off) * FRAC_PI_2;
        if off > tol {
            return None;
        }
        Some(match quarter as i32 {
            0 => StandardView::Front,
            1 => StandardView::Left,
            2 => StandardView::Back,
            _ => StandardView::Right,
        })
    }
    /// Frame a bounding box.
    pub fn fit(&mut self, b: &Bounds) {
        if b.is_empty() {
            return;
        }
        self.target = b.center();
        let r = (b.diagonal() * 0.5).max(1.0);
        self.distance = if self.fov > 0.0 { r / (self.fov * 0.5).sin() * 1.1 } else { r / 0.4 * 1.15 };
    }
    /// [`Camera::fit`] for a picture of `aspect` (width over height). The fit frames the
    /// bounding sphere by the picture's height; a picture taller than wide also needs it inside
    /// the sides, so the camera moves back by the ratio (the orthographic width grows with the
    /// distance; in perspective the sphere's angular radius shrinks with it, which the fit's
    /// margin covers). A wide picture, or an aspect that is not a positive number, keeps the
    /// plain fit. Returns false, leaving the camera alone, when there is nothing to fit or the
    /// fitted camera would not be valid (a distance that overflows).
    pub fn fit_aspect(&mut self, b: &Bounds, aspect: f64) -> bool {
        if b.is_empty() {
            return false;
        }
        let mut fitted = *self;
        fitted.fit(b);
        if aspect.is_finite() && aspect > 0.0 && aspect < 1.0 {
            fitted.distance /= aspect;
        }
        if !fitted.is_valid() {
            return false;
        }
        *self = fitted;
        true
    }
    /// The same camera turned the shortest way to look from `back` (target → eye), as a
    /// navigator click turns the view (#21480). The axis of the turn keeps its place on the
    /// screen, so how the screen is turned carries over: from Top, looking from X keeps Y up
    /// and swings Z to the side. Turning right round has no shortest way, so it turns about the
    /// screen's up axis. With `square`, for a view along a world axis, the picture then turns
    /// to the nearest quarter turn that lays a world axis across the screen; a halfway tie takes
    /// the first of X, Y, Z, −X, −Y, −Z in the up-axis frame. An upright view, looking neither
    /// straight up nor down, stays upright unless it turns to straight up or down: the shortest
    /// turn would roll it on the way to a side that faces between the axes. Unchanged for a
    /// direction that isn't finite and nonzero.
    pub fn turned_to(&self, back: Vec3, square: bool) -> Camera {
        let Some(back) = back.normalized() else { return *self };
        let level = |c: f64| 1.0 - c.abs() > 1e-9;
        let roll = self.roll.rem_euclid(std::f64::consts::TAU);
        let upright = roll < 1e-9 || std::f64::consts::TAU - roll < 1e-9;
        if upright && level(self.pitch.sin()) && level(self.to_frame(back).z) {
            return self.looking_from(back);
        }
        let (right, up, old_back) = self.basis();
        // The new direction in screen coordinates; the turn is about their cross product.
        let (x, y, z) = (back.dot(right), back.dot(up), back.dot(old_back));
        let side = x.hypot(y);
        let mut cam = *self;
        if side > 1e-12 {
            cam.rotate_in_view(Vec3::new(-y, x, 0.0) * (side.atan2(z) / side));
        } else if z < 0.0 {
            cam.rotate_in_view(Vec3::new(0.0, std::f64::consts::PI, 0.0));
        }
        let right = cam.basis().0;
        let mut across = right;
        if square {
            let mut best = f64::NEG_INFINITY;
            for axis in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::X * -1.0, Vec3::Y * -1.0, Vec3::Z * -1.0] {
                let axis = self.up.from_frame(axis);
                if axis.dot(right) > best + 1e-9 {
                    best = axis.dot(right);
                    across = axis;
                }
            }
        }
        // Rebuilt on the exact direction, so the view looks along it without rounding drift.
        let Some(mut to) = cam.with_frame(across, back) else { return cam };
        // Straight up or down, heading and roll turn the picture the same way. Keep the turn in
        // the heading, so a square Top or Bottom is stored upright as before: other code reads
        // the heading alone there, and an upright view keeps the usual glide (#21480).
        let pole = to.pitch.signum();
        if (to.pitch.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-9 && to.roll != 0.0 {
            let yaw = to.yaw - pole * to.roll;
            to.yaw = yaw.sin().atan2(yaw.cos());
            to.roll = 0.0;
        }
        to
    }
    /// The same camera looking from direction `back` (target → eye) with `up` at the top of the
    /// screen, as far as it lies in the screen. `None` when `up` runs along the view, so that it
    /// says nothing about the top, or a direction isn't finite and nonzero.
    pub fn looking_from_with_top(&self, back: Vec3, up: Vec3) -> Option<Camera> {
        let angles = cad_geom::view_orientation::eye_angles(self.to_frame(back), Vec3::ZERO, Some(self.to_frame(up))).ok()?;
        let to = Camera { yaw: angles.yaw, pitch: angles.pitch, roll: angles.roll, ..*self };
        // Already looking there: this only stores the turn of a view straight up or down upright.
        Some(to.turned_to(back, false))
    }
    /// The same camera looking from direction `back` (target → eye). Straight up or down
    /// keeps the yaw, rounded to the nearest quarter turn so the view stays square.
    pub fn looking_from(&self, back: Vec3) -> Camera {
        let Some(b) = self.to_frame(back).normalized() else { return *self };
        let lim = std::f64::consts::FRAC_PI_2 - 1e-6;
        let pitch = b.z.clamp(-1.0, 1.0).asin().clamp(-lim, lim);
        let yaw = if b.x.hypot(b.y) < 1e-6 {
            let q = std::f64::consts::FRAC_PI_2;
            (self.yaw / q).round() * q
        } else {
            (-b.x).atan2(-b.y)
        };
        Camera { yaw, pitch, roll: 0.0, ..*self }
    }
    /// Orientation as a unit quaternion (camera → world rotation).
    pub fn orientation(&self) -> Quat {
        let (r, u, b) = self.basis();
        Quat::from_basis(r, u, b)
    }
    /// Whether a blend from `a` to `b` keeps the world's up axis level on screen: both ends
    /// are upright (no roll). Otherwise a blend of the angles one by one would wobble, so the
    /// glide turns the shortest way instead (#15633).
    fn level_blend(a: &Camera, b: &Camera) -> bool {
        let upright = |c: &Camera| {
            let r = c.roll.rem_euclid(std::f64::consts::TAU);
            r < 1e-9 || std::f64::consts::TAU - r < 1e-9
        };
        upright(a) && upright(b)
    }
    /// Blend between two cameras at `s` in [0, 1]. Upright ends in one frame blend heading and
    /// elevation, heading taking the shorter way; a rolled end, or ends in two frames (whose
    /// angles measure different things), turns the shortest way about one axis in the world and
    /// is read in `b`'s frame.
    pub fn interpolate(a: &Camera, b: &Camera, s: f64) -> Camera {
        if !(s > 0.0) {
            return *a;
        }
        if s >= 1.0 {
            return *b;
        }
        let same_frame = a.frame == b.frame;
        // The angles blended below are read in `b`'s frame; the start keeps its picture.
        let a = &a.in_frame(b.frame);
        let dy = (b.yaw - a.yaw + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        let blended = Camera {
            target: a.target + (b.target - a.target) * s,
            yaw: a.yaw + dy * s,
            pitch: a.pitch + (b.pitch - a.pitch) * s,
            roll: 0.0,
            distance: a.distance + (b.distance - a.distance) * s,
            fov: a.fov + (b.fov - a.fov) * s,
            up: b.up,
            frame: b.frame,
        };
        // Keep heading and elevation smooth near straight up or down. A quaternion slerp
        // swings the heading sharply there when moving to Top.
        if same_frame && Camera::level_blend(a, b) {
            return blended;
        }
        let (right, _, back) = a.orientation().slerp(b.orientation(), s).basis();
        blended.with_frame(right, back).unwrap_or(blended)
    }
    pub fn is_valid(&self) -> bool {
        self.target.is_finite()
            && self.yaw.is_finite()
            && self.pitch.is_finite()
            && self.roll.is_finite()
            && self.distance.is_finite()
            && self.distance > 0.0
            && (0.0..std::f64::consts::PI).contains(&self.fov)
    }
    /// The view's orientation in degrees, as the viewport's View angles readout shows it (#6032).
    /// These are the camera's own angles: yaw in (−180, 180], pitch in [−90, 90], roll in
    /// (−180, 180]. A camera whose pitch passed a pole is read from its basis, as the same view
    /// with the angles in range; there, straight up or down, yaw and roll turn the image the same
    /// way, so roll reads 0 and yaw carries the turn. An invalid camera reads all zeros.
    pub fn view_angles(&self) -> ViewAngles {
        use std::f64::consts::FRAC_PI_2;
        let angles = if !self.is_valid() {
            (0.0, 0.0, 0.0)
        } else if self.pitch.abs() <= FRAC_PI_2 {
            (wrap_half_turn(self.yaw), self.pitch, wrap_half_turn(self.roll))
        } else {
            let (right, _, back) = self.basis();
            let (right, back) = (self.to_frame(right), self.to_frame(back));
            let pitch = back.z.clamp(-1.0, 1.0).asin();
            if back.x.hypot(back.y) < 1e-9 {
                // Straight up or down: the camera's right vector lies in the ground plane.
                ((-right.y).atan2(right.x), pitch, 0.0)
            } else {
                let yaw = (-back.x).atan2(-back.y);
                let base_right = Vec3::new(yaw.cos(), -yaw.sin(), 0.0);
                let base_up = back.cross(base_right).normalized().unwrap_or(Vec3::Z);
                (yaw, pitch, right.dot(base_up).atan2(right.dot(base_right)))
            }
        };
        let degrees = |a: f64| if a.is_finite() { a.to_degrees() + 0.0 } else { 0.0 };
        ViewAngles { yaw: degrees(wrap_half_turn(angles.0)), pitch: degrees(angles.1).clamp(-90.0, 90.0), roll: degrees(wrap_half_turn(angles.2)) }
    }
    /// The same camera turned to `angles` (degrees, as [`Camera::view_angles`] reads them):
    /// target, distance, projection and up axis are kept. Yaw and roll may be any number of
    /// turns; pitch is held to ±90°. `None` when an angle is not finite.
    pub fn with_view_angles(&self, angles: ViewAngles) -> Option<Camera> {
        let ViewAngles { yaw, pitch, roll } = angles;
        if !(yaw.is_finite() && pitch.is_finite() && roll.is_finite()) {
            return None;
        }
        let radians = |a: f64| wrap_half_turn(a.to_radians());
        Some(Camera { yaw: radians(yaw), pitch: pitch.clamp(-90.0, 90.0).to_radians(), roll: radians(roll), ..*self })
    }
}

/// A view's orientation in degrees about the up axis (#6032). Yaw is the heading of the line of
/// sight: 0 looks along +Y (Front), 90 along +X (Left), 180 along −Y (Back), −90 along −X
/// (Right). Pitch is the eye's elevation above the ground plane: 90 looks straight down (Top),
/// −90 straight up (Bottom). Roll turns the image about the line of sight; positive turns the
/// model clockwise on screen. With Y up the same angles turn about Y, the front view looking
/// along −Z.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewAngles {
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
}

/// An angle in radians brought into (−π, π]; any finite angle, however many turns.
fn wrap_half_turn(a: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    if a.is_finite() { PI - (PI - a).rem_euclid(TAU) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        a.dist(b) < 1e-5
    }

    /// The default frame is the Z-up world: front −Y, top +Z, right +X.
    #[test]
    fn the_default_frame_is_the_z_up_world() {
        let f = ViewFrame::new(-Vec3::Y, Vec3::Z).unwrap();
        assert!(close(f.right(), Vec3::X));
        for v in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(0.3, -0.4, 0.8)] {
            assert!(close(f.from_frame(v), v) && close(f.to_frame(v), v));
        }
        let framed = Camera { frame: Some(f), ..Default::default() };
        let plain = Camera::default();
        assert!(close(framed.back(), plain.back()));
    }

    /// #6455: the face nearest the view becomes FRONT; TOP stays when it can, and the front view
    /// then looks from the chosen face.
    #[test]
    fn set_as_front_takes_the_face_nearest_the_view() {
        // Looking from the right (+X), a little from above.
        let mut cam = Camera::default();
        cam.set_view(StandardView::Right);
        cam.pitch = 0.2;
        let f = ViewFrame::set_from_view(&cam, FrameFace::Front).unwrap();
        assert!(close(f.front(), Vec3::X) && close(f.top(), Vec3::Z), "{f:?}");
        let mut framed = Camera { frame: Some(f), ..cam };
        framed.set_view(StandardView::Front);
        assert!(close(framed.back(), Vec3::X));
        framed.set_view(StandardView::Top);
        assert!(close(framed.back(), Vec3::Z));
        assert!(close(framed.up_dir(), Vec3::Z));
    }

    /// Set as Top from the front view: the old front is now on top, and the displaced FRONT goes to
    /// the face nearest the screen's up.
    #[test]
    fn set_as_top_turns_the_design_over() {
        let mut cam = Camera::default();
        cam.set_view(StandardView::Front);
        let f = ViewFrame::set_from_view(&cam, FrameFace::Top).unwrap();
        assert!(close(f.top(), -Vec3::Y), "{f:?}");
        assert!(close(f.front(), Vec3::Z), "{f:?}");
        let mut framed = Camera { frame: Some(f), ..cam };
        framed.set_view(StandardView::Top);
        assert!(close(framed.back(), -Vec3::Y));
        assert!(close(framed.up_dir(), -Vec3::Y), "the orbit turns about the new top");
        // Every standard view is square to the model and the frame is right-handed.
        assert!(close(f.right().cross(-f.front()), f.top()));
    }

    /// A frame change keeps the picture on screen, roll included.
    #[test]
    fn a_frame_change_keeps_the_picture_with_its_roll() {
        let cam = Camera { yaw: 0.3, pitch: 0.5, roll: 0.4, ..Default::default() };
        let (right, _, back) = cam.basis();
        let f = ViewFrame::new(Vec3::X, Vec3::Z).unwrap();
        let turned = Camera { frame: Some(f), ..cam }.with_frame(right, back).unwrap();
        let (r2, _, b2) = turned.basis();
        assert!(close(r2, right) && close(b2, back));
    }

    /// A saved frame writes plain zeros, as it did before frames were stored as axes: no "-0.0".
    #[test]
    fn a_saved_frame_writes_plain_zeros() {
        for (front, top, want) in [
            (-Vec3::Y, Vec3::Z, r#"{"front":[0.0,-1.0,0.0],"top":[0.0,0.0,1.0]}"#),
            (-Vec3::X, Vec3::Z, r#"{"front":[-1.0,0.0,0.0],"top":[0.0,0.0,1.0]}"#),
            (Vec3::Y, -Vec3::Z, r#"{"front":[0.0,1.0,0.0],"top":[0.0,0.0,-1.0]}"#),
        ] {
            let f = ViewFrame::new(front, top).unwrap();
            let text = serde_json::to_string(&f).unwrap();
            assert!(!text.contains("-0.0"), "{text}");
            assert_eq!(text, want);
        }
    }

    #[test]
    fn frames_are_principal_axes_at_right_angles() {
        assert!(ViewFrame::new(Vec3::X, Vec3::X).is_none());
        assert!(ViewFrame::new(Vec3::X, -Vec3::X).is_none());
        assert!(ViewFrame::new(Vec3::ZERO, Vec3::Z).is_none());
        assert!(ViewFrame::new(Vec3::new(f64::NAN, 0.0, 0.0), Vec3::Z).is_none());
        let f = ViewFrame::new(Vec3::new(0.9, 0.1, 0.0), Vec3::new(0.0, 0.2, 0.7)).unwrap();
        assert!(close(f.front(), Vec3::X) && close(f.top(), Vec3::Z));
        // A frame survives a save.
        let json = serde_json::to_value(Camera { frame: Some(f), ..Default::default() }).unwrap();
        assert_eq!(serde_json::from_value::<Camera>(json).unwrap().frame, Some(f));
        assert!(serde_json::to_value(Camera::default()).unwrap().get("frame").is_none(), "no frame, nothing saved");
    }

    /// Past a pole, the angles are read in the design's frame: the same picture comes back from them.
    #[test]
    fn view_angles_past_the_pole_read_in_the_design_frame() {
        let f = ViewFrame::new(Vec3::Z, Vec3::Y).unwrap();
        let cam = Camera { frame: Some(f), yaw: 0.4, pitch: 2.0, roll: 0.3, ..Default::default() };
        let a = cam.view_angles();
        let again = Camera { frame: Some(f), yaw: a.yaw.to_radians(), pitch: a.pitch.to_radians(), roll: a.roll.to_radians(), ..Default::default() };
        let (r1, u1, b1) = cam.basis();
        let (r2, u2, b2) = again.basis();
        assert!(close(r1, r2) && close(u1, u2) && close(b1, b2), "{a:?}");
    }

    /// Midway between two faces the nearest one is rounding, so Set as is refused there (the Home
    /// view is one).
    #[test]
    fn set_as_is_refused_midway_between_two_faces() {
        assert!(ViewFrame::set_from_view(&Camera::default(), FrameFace::Top).is_none());
        assert!(ViewFrame::set_from_view(&Camera::default(), FrameFace::Front).is_none());
        let mut cam = Camera::default();
        cam.set_view(StandardView::Front);
        assert!(ViewFrame::set_from_view(&cam, FrameFace::Top).is_some());
    }

    /// Turning a view into another frame keeps its picture and its look direction.
    #[test]
    fn in_frame_keeps_the_view_it_shows() {
        let f1 = ViewFrame::new(Vec3::X, Vec3::Z).unwrap();
        let f2 = ViewFrame::new(Vec3::Z, Vec3::Y).unwrap();
        let cam = Camera { frame: Some(f1), yaw: 0.3, pitch: 0.5, roll: 0.4, ..Default::default() };
        let turned = cam.in_frame(Some(f2));
        assert_eq!(turned.frame, Some(f2));
        let ((r1, u1, b1), (r2, u2, b2)) = (cam.basis(), turned.basis());
        assert!(close(r1, r2) && close(u1, u2) && close(b1, b2));
    }

    /// A glide from a camera in one frame to a camera in another turns smoothly from the start's
    /// picture: the angles of the two frames are not blended as if they measured the same thing
    /// (both are the Front view here, a quarter turn apart in the world).
    #[test]
    fn a_glide_between_two_frames_is_continuous() {
        let angle = |a: Vec3, b: Vec3| a.dot(b).clamp(-1.0, 1.0).acos();
        let mut from = Camera::default();
        from.set_view(StandardView::Front);
        let mut to = Camera { frame: ViewFrame::new(Vec3::X, Vec3::Z), ..Camera::default() };
        to.set_view(StandardView::Front);
        assert!(close(from.back(), -Vec3::Y) && close(to.back(), Vec3::X));
        let first = Camera::interpolate(&from, &to, 1e-3);
        assert!(angle(first.back(), from.back()) < 1f64.to_radians(), "no jump at the first sample: {:?}", first.back());
        assert_eq!(first.frame, to.frame, "a sample is read in the destination's frame");
        let anim = CameraAnim::new(from, to, 0.0);
        let mut last = from;
        for i in 1..=100 {
            let (cam, _) = anim.sample(anim.duration * f64::from(i) / 100.0);
            let ((r0, u0, b0), (r1, u1, b1)) = (last.basis(), cam.basis());
            let step = angle(b0, b1).max(angle(r0, r1)).max(angle(u0, u1));
            assert!(step < 5f64.to_radians(), "sample {i} turns {}°", step.to_degrees());
            last = cam;
        }
        assert!(close(last.back(), to.back()));
        // In one frame the angle blend is kept: upright ends stay upright.
        let mut side = Camera::default();
        side.set_view(StandardView::Right);
        let mid = Camera::interpolate(&from, &side, 0.5);
        assert_eq!((mid.roll, mid.pitch), (0.0, 0.0));
    }

    /// The camera readers' rule (#6455): `frame` there means the angles are in it (null: no
    /// design frame); no `frame` key means the design's current one; a bad `frame` is refused.
    #[test]
    fn a_camera_states_its_frame_or_is_refused() {
        let f = ViewFrame::new(Vec3::X, Vec3::Z);
        let angles = serde_json::json!({"target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 10});
        assert_eq!(stated_frame(&angles), Ok(None));
        let with = |frame: serde_json::Value| {
            let mut c = angles.clone();
            c["frame"] = frame;
            c
        };
        assert_eq!(stated_frame(&with(serde_json::Value::Null)), Ok(Some(None)));
        assert_eq!(stated_frame(&with(serde_json::to_value(f).unwrap())), Ok(Some(f)));
        for bad in [
            serde_json::json!({"front": [0.9, 0.1, 0.0], "top": [0.0, 0.0, 1.0]}),
            serde_json::json!({"front": [1.0, 0.0, 0.0], "top": [1.0, 0.0, 0.0]}),
            serde_json::json!({"front": [1.0, 0.0, 0.0]}),
            serde_json::json!("front"),
            serde_json::json!(3),
        ] {
            assert!(stated_frame(&with(bad.clone())).is_err(), "{bad}");
        }
        // A captured camera always says its frame; a plain one keeps its saved form.
        let plain = Camera::default();
        assert_eq!(serde_json::to_value(plain.captured()).unwrap()["frame"], serde_json::Value::Null);
        assert!(serde_json::to_value(plain).unwrap().get("frame").is_none());
        let framed = Camera { frame: f, ..plain };
        assert_eq!(serde_json::to_value(framed.captured()).unwrap()["frame"], serde_json::to_value(f).unwrap());
        assert_eq!(serde_json::from_value::<Camera>(serde_json::to_value(framed.captured()).unwrap()).unwrap(), framed);
    }

    #[test]
    fn camera_validation_refuses_nonfinite_and_inverted_perspective_lenses() {
        for fov in [0.0, 0.6, std::f64::consts::PI - 1e-6] {
            assert!(Camera { fov, ..Default::default() }.is_valid());
        }
        for fov in [-0.1, std::f64::consts::PI, 4.0, f64::NAN, f64::INFINITY] {
            assert!(!Camera { fov, ..Default::default() }.is_valid());
        }
    }

    /// With the eye inside a large assembly's box the near plane is tiny beside the scene. The
    /// depth turned round in f64 still tells a nearer point from a farther one in f32; turned
    /// round after the f32 conversion both land on the far plane.
    #[test]
    fn turned_depth_keeps_its_order_with_the_eye_inside_the_scene() {
        let cam = Camera { target: Vec3::new(54091.0, 1654.2, -695.2), distance: 13261.2, yaw: -0.785, pitch: 0.615, fov: 0.6, ..Camera::default() };
        let bounds = Bounds { min: Vec3::new(-2000.0, -90000.0, -2000.0), max: Vec3::new(120000.0, 90000.0, 6000.0) };
        let vp = cam.view_proj_bounds(1.6, &bounds);
        let (m, turned) = (vp.to_f32(), vp.turned_depth_f32());
        let depth = |p: Vec3, row: [f32; 4]| {
            let v = [p.x as f32, p.y as f32, p.z as f32, 1.0];
            let w: f32 = (0..4).map(|c| m[c][3] * v[c]).sum();
            (0..4).map(|c| row[c] * v[c]).sum::<f32>() / w
        };
        let back = cam.basis().2;
        let (near, far) = (cam.target + back * 5.0, cam.target - back * 5.0);
        let (dn, df) = (depth(near, turned), depth(far, turned));
        assert!(dn > df && df > 0.0, "nearer {dn:e}, farther {df:e}");
        let late = [0, 1, 2, 3].map(|c| m[c][3] - m[c][2]);
        assert!(
            depth(near, late) <= depth(far, late) || depth(near, late) <= 0.0,
            "the f32 turn is exact here; this test no longer covers the fault"
        );
    }

    /// A depth rewritten as `2z - w` is rounded by 2⁻²⁴, so it resolves `2⁻²⁴ · z² / near` at
    /// `z`. For a step of z / 2¹⁴ the near plane is z / 2¹⁰: 300 / 1024 = 0.29296875 at 300.
    #[test]
    fn a_rounded_depth_keeps_the_near_plane_out() {
        assert_eq!(near_for_depth_step(300.0, 300.0 / 16_384.0), 0.292_968_75);
        let around = Bounds { min: Vec3::new(-1000.0, -1000.0, -1000.0), max: Vec3::new(1000.0, 1000.0, 1000.0) };
        let cam = Camera { distance: 300.0, fov: 0.6, ..Default::default() };
        // The eye is inside the box: the usual near plane is 1 µm.
        assert_eq!(cam.clip_bounds(&around).0, 1e-3);
        assert_eq!(cam.clip_bounds_rounded(&around), (0.292_968_75, cam.clip_bounds(&around).1));
        // A close view's near plane (distance / 1000) is already further out than distance / 1024.
        let close = Camera { distance: 0.5, ..cam };
        assert_eq!(close.clip_bounds_rounded(&around), close.clip_bounds(&around));
        let flat = Camera { fov: 0.0, ..cam };
        assert_eq!(flat.clip_bounds_rounded(&around), flat.clip_bounds(&around));
    }

    /// Orbiting about a point keeps it on its pixel, with and without perspective and roll.
    #[test]
    fn orbit_about_keeps_the_pivot_on_screen() {
        let pivot = Vec3::new(12.0, -7.0, 9.0);
        for fov in [0.0, 0.6] {
            for roll in [0.0, 0.4] {
                let mut cam = Camera { target: Vec3::new(3.0, 4.0, -2.0), distance: 150.0, yaw: 0.3, pitch: 0.5, roll, fov, ..Camera::default() };
                let before = cam.to_screen(pivot, 800.0, 600.0, 100.0).unwrap();
                for _ in 0..10 {
                    cam.orbit_about(25.0, -12.0, pivot);
                }
                let after = cam.to_screen(pivot, 800.0, 600.0, 100.0).unwrap();
                assert!((after.0 - before.0).abs() < 1e-6 && (after.1 - before.1).abs() < 1e-6, "fov {fov}, roll {roll}: {before:?} -> {after:?}");
                assert!((cam.eye() - pivot).len() > 1.0);
            }
        }
    }

    #[test]
    fn screen_rotation_crosses_both_poles_and_returns_after_a_full_turn() {
        for up in [UpAxis::Z, UpAxis::Y] {
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                let mut cam = Camera { yaw: 0.0, pitch: 0.0, up, ..Default::default() };
                let initial = cam;
                let step = std::f64::consts::TAU / 256.0;
                for _ in 0..256 {
                    let before = cam.basis();
                    cam.rotate_in_view(axis * step);
                    let after = cam.basis();
                    assert!(cam.is_valid());
                    // An X or Y turn moves the viewing direction every step, including at a pole.
                    if axis != Vec3::Z {
                        assert!((before.2.dot(after.2) - step.cos()).abs() < 1e-10);
                    }
                    assert!(before.0.dot(after.0) > 0.999 && before.1.dot(after.1) > 0.999);
                    assert!(after.0.cross(after.1).dist(after.2) < 1e-10);
                }
                let (r, u, b) = initial.basis();
                let (rr, uu, bb) = cam.basis();
                assert!(r.dist(rr) < 1e-9 && u.dist(uu) < 1e-9 && b.dist(bb) < 1e-9, "{up:?} {axis:?}: {cam:?}");
                assert_eq!((cam.target, cam.distance, cam.fov, cam.up), (initial.target, initial.distance, initial.fov, initial.up));
            }
        }
    }

    #[test]
    fn screen_rotation_ignores_invalid_motion_and_reverses_combined_axes() {
        let initial = Camera { roll: 1.2, ..Default::default() };
        let mut cam = initial;
        for motion in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(0.0, f64::INFINITY, 0.0), Vec3::new(f64::MAX, f64::MAX, 0.0)] {
            cam.rotate_in_view(motion);
            assert_eq!(cam, initial);
        }
        let motion = Vec3::new(0.3, -0.4, 0.2);
        cam.rotate_in_view(motion);
        cam.rotate_in_view(-motion);
        assert!(cam.basis().0.dist(initial.basis().0) < 1e-12 && cam.back().dist(initial.back()) < 1e-12);
    }

    #[test]
    fn screen_up_half_turn_animations_keep_the_axis_at_every_frame() {
        use std::f64::consts::{FRAC_PI_2, PI};
        for up in [UpAxis::Z, UpAxis::Y] {
            for (pitch, roll) in [(0.6, 0.4), (0.0, 0.0), (FRAC_PI_2, 0.7), (-FRAC_PI_2, -1.2)] {
                let from = Camera { target: Vec3::new(4.0, 8.0, -3.0), distance: 120.0, yaw: 0.3, pitch, roll, up, ..Default::default() };
                let mut to = from;
                to.rotate_in_view(Vec3::new(0.0, PI, 0.0));
                let anim = CameraAnim::new(from, to, 7.0).around_screen_up(Some(PI));
                assert!(anim.is_screen_up_turn());
                assert!((anim.duration - 1.0).abs() < 1e-12, "a half turn takes twice the quarter-turn duration");
                assert_eq!(anim.sample(6.0), (from, false));
                assert_eq!(anim.sample(7.0), (from, false));
                assert_eq!(anim.sample(8.0), (to, true));
                assert_eq!(anim.sample(9.0), (to, true));
                assert_eq!(anim.sample(f64::NAN), (to, true));
                assert_eq!(anim.sample(f64::INFINITY), (to, true));
                assert_eq!(anim.sample(f64::NEG_INFINITY), (to, false), "retain the ordinary non-finite-time fallback");
                let (right, screen_up, back) = from.basis();
                for frame in 1..60 {
                    let fraction = f64::from(frame) / 60.0;
                    let (at, done) = anim.sample(7.0 + fraction);
                    let angle = PI * ease_in_out(fraction);
                    let (_, at_up, at_back) = at.basis();
                    assert!(!done && at.is_valid());
                    assert!(at_up.dist(screen_up) < 1e-9, "{up:?}, pitch {pitch}, roll {roll}, frame {frame}");
                    assert!((at_back.dot(back) - angle.cos()).abs() < 1e-9);
                    assert!((at_back.dot(right) - angle.sin()).abs() < 1e-9);
                    assert_eq!((at.target, at.distance, at.fov, at.up), (from.target, from.distance, from.fov, from.up));
                }
            }
        }
    }

    /// #27674: a half turn about a point away from the camera's target keeps that point where
    /// it is on screen at every frame, not only at the two ends.
    #[test]
    fn a_half_turn_about_a_pivot_keeps_the_pivot_in_place_at_every_frame() {
        use std::f64::consts::PI;
        let pivot = Vec3::new(40.0, -25.0, 10.0);
        for (pitch, roll) in [(0.6, 0.0), (0.0, 0.0), (-0.9, 0.4)] {
            let from = Camera { target: Vec3::new(4.0, 8.0, -3.0), distance: 120.0, yaw: 0.3, pitch, roll, ..Default::default() };
            let coords = from.frame_coords(pivot);
            let mut to = from;
            to.rotate_in_view(Vec3::new(0.0, PI, 0.0));
            to.place(pivot, coords);
            let plain = CameraAnim::new(from, to, 0.0).around_screen_up(Some(PI));
            let anim = plain.about(Some(pivot));
            assert_eq!(anim.sample(0.0), (from, false));
            assert_eq!(anim.sample(anim.duration), (to, true));
            let mut swing: f64 = 0.0;
            for frame in 1..60 {
                let now = anim.duration * f64::from(frame) / 60.0;
                let (at, done) = anim.sample(now);
                let old = plain.sample(now).0;
                assert!(!done && at.is_valid());
                assert!(at.frame_coords(pivot).dist(coords) < 1e-9, "pitch {pitch}, roll {roll}, frame {frame}");
                assert_eq!((at.yaw, at.pitch, at.roll, at.distance), (old.yaw, old.pitch, old.roll, old.distance));
                swing = swing.max(old.frame_coords(pivot).dist(coords));
            }
            assert!(swing > 10.0, "without the pivot the point leaves its place: {swing}");
        }
        let from = Camera::default();
        let anim = CameraAnim::new(from, Camera { yaw: 1.0, ..from }, 0.0);
        assert_eq!(anim.about(Some(Vec3::new(f64::NAN, 0.0, 0.0))), anim, "a pivot that is no point is left out");
    }

    #[test]
    fn screen_up_animations_keep_fit_interpolation_and_the_callers_speed() {
        let from = Camera { roll: 0.9, target: Vec3::new(10.0, 20.0, 30.0), distance: 120.0, ..Default::default() };
        let mut to = from;
        to.rotate_in_view(Vec3::new(0.0, std::f64::consts::PI, 0.0));
        to.target = Vec3::new(20.0, -10.0, 40.0);
        to.distance = 80.0;
        to.fov = 0.6;
        let mut anim = CameraAnim::new(from, to, 3.0);
        anim.duration /= 2.5;
        let anim = anim.around_screen_up(Some(std::f64::consts::PI));
        assert!((anim.duration - 0.4).abs() < 1e-12);
        assert_eq!(anim.around_screen_up(Some(std::f64::consts::PI)), anim, "applying the policy twice does not change the speed");
        let (at, done) = anim.sample(3.2);
        assert!(!done);
        assert!(at.target.dist(Vec3::new(15.0, 5.0, 35.0)) < 1e-9);
        assert!((at.distance - 100.0).abs() < 1e-9);
        assert!((at.fov - 0.3).abs() < 1e-9);
        assert!(at.back().dist(from.basis().0) < 1e-9, "at halfway, back points along the old screen right");
        assert!(at.basis().1.dist(from.basis().1) < 1e-9);
        assert_eq!(anim.sample(3.5), (to, true));
    }

    #[test]
    fn a_second_screen_up_turn_can_return_from_the_middle_of_the_first() {
        let from = Camera { roll: -0.7, up: UpAxis::Y, ..Default::default() };
        let mut opposite = from;
        opposite.rotate_in_view(Vec3::new(0.0, std::f64::consts::PI, 0.0));
        let first = CameraAnim::new(from, opposite, 0.0).around_screen_up(Some(std::f64::consts::PI));
        let middle = first.sample(0.35).0;
        let reverse_angle = -std::f64::consts::PI * ease_in_out(0.35 / first.duration);
        let reverse = CameraAnim::new(middle, from, 0.35).around_screen_up(Some(reverse_angle));
        assert!(reverse.is_screen_up_turn());
        let mut previous = middle.back().dist(from.back());
        for frame in 1..=60 {
            let (at, _) = reverse.sample(0.35 + reverse.duration * f64::from(frame) / 60.0);
            assert!(at.basis().1.dist(from.basis().1) < 1e-9);
            let remaining = at.back().dist(from.back());
            assert!(remaining <= previous + 1e-9, "the new click returns directly instead of adding another half turn");
            previous = remaining;
        }
        assert_eq!(reverse.sample(0.35 + reverse.duration), (from, true));
    }

    #[test]
    fn front_view_projects_target_to_centre() {
        let mut c = Camera { target: Vec3::new(1.0, 2.0, 3.0), distance: 50.0, ..Default::default() };
        c.set_view(StandardView::Front);
        let (x, y, z) = c.to_screen(c.target, 800.0, 600.0, 10.0).unwrap();
        assert!((x - 400.0).abs() < 1e-6 && (y - 300.0).abs() < 1e-6 && (0.0..=1.0).contains(&z));
        // Front view looks along +Y: +X is to the right, +Z up.
        let (xr, _, _) = c.to_screen(c.target + Vec3::X, 800.0, 600.0, 10.0).unwrap();
        let (_, yu, _) = c.to_screen(c.target + Vec3::Z, 800.0, 600.0, 10.0).unwrap();
        assert!(xr > 400.0 && yu < 300.0);
        let (o, d) = c.ray(400.0, 300.0, 800.0, 600.0);
        assert!(d.dist(Vec3::Y) < 1e-9, "{d:?}");
        assert!((o - c.target).cross(d).len() < 1e-6);
    }

    #[test]
    fn horizontal_orbit_follows_the_cursor() {
        let mut c = Camera { distance: 50.0, ..Default::default() };
        c.set_view(StandardView::Front);
        // Front view looks along +Y, so -Y is the side facing the viewer.
        let near = Vec3::new(0.0, -1.0, 0.0);
        let x0 = c.to_screen(near, 800.0, 600.0, 10.0).unwrap().0;
        c.orbit(20.0, 0.0);
        let x1 = c.to_screen(near, 800.0, 600.0, 10.0).unwrap().0;
        assert!(x1 > x0, "dragging right must move the near side right: {x0} -> {x1}");
    }

    #[test]
    fn dial_entry_counts_a_crossing_or_tangent_but_not_a_near_miss() {
        let c = [20., 30.];
        assert!(dial_enters_circle(c, [10., 30.], [30., 30.], 5.));
        assert!(dial_enters_circle(c, [10., 35.], [30., 35.], 5.));
        assert!(!dial_enters_circle(c, [10., 36.], [30., 36.], 5.));
        assert!(!dial_enters_circle(c, [10., 30.], [10., 30.], 5.));
        // A step of no length counts by its point, inside or exactly on the rim.
        assert!(dial_enters_circle(c, [22., 31.], [22., 31.], 5.));
        assert!(dial_enters_circle(c, [25., 30.], [25., 30.], 5.));
        // A point that isn't a number counts as inside.
        assert!(dial_enters_circle(c, [f64::NAN, 30.], [30., 36.], 5.));
        assert!(dial_enters_circle(c, [10., 36.], [30., f64::NAN], 5.));
    }

    /// #5398: a drag held to one axis turns the model about that axis and nothing else, and the
    /// side facing the viewer goes with the pointer.
    #[test]
    fn an_axis_drag_turns_about_that_axis_only() {
        use std::f64::consts::FRAC_PI_2;
        let c = [400.0, 300.0];
        let mut front = Camera::default();
        front.set_view(StandardView::Front);
        // From the front X is to the right and Z is up: 100 points across an axis are 0.8 radians,
        // and motion along it is nothing.
        let turn = |cam: &Camera, axis, dx: f64, dy: f64| cam.axis_drag_turn(axis, c, [500.0, 300.0], [500.0 + dx, 300.0 + dy], 12.0);
        assert!((turn(&front, Vec3::Z, 100.0, 0.0) - 0.8).abs() < 1e-12);
        assert!(turn(&front, Vec3::Z, 0.0, 100.0).abs() < 1e-12);
        assert!((turn(&front, Vec3::X, 0.0, 100.0) - 0.8).abs() < 1e-12);
        assert!(turn(&front, Vec3::X, 100.0, 0.0).abs() < 1e-12);
        // Y goes straight into the screen: from right of the centre to 45 degrees below it is an
        // eighth turn clockwise as the viewer sees it, which is counter-clockwise from behind.
        assert!((turn(&front, Vec3::Y, 0.0, 100.0) - FRAC_PI_2 / 2.0).abs() < 1e-12);
        assert_eq!(front.axis_drag_turn(Vec3::Z, c, [f64::NAN, 0.0], [1.0, 1.0], 12.0), 0.0);
        // Along Z the drag is the turntable orbit's own sideways turn.
        let mut turned = front;
        turned.turn_model(Vec3::Z, 0.8);
        let mut orbited = front;
        orbited.orbit(100.0, 0.0);
        assert!(turned.back().dist(orbited.back()) < 1e-12 && turned.basis().0.dist(orbited.basis().0) < 1e-12);
        // Whatever the view, the axis stays where it was on screen and the rest turns.
        let start = Camera { yaw: 0.5, pitch: 0.6, roll: 0.3, ..Default::default() };
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let on_screen = |cam: &Camera, v: Vec3| {
                let (r, u, b) = cam.basis();
                Vec3::new(v.dot(r), v.dot(u), v.dot(b))
            };
            let mut cam = start;
            for _ in 0..40 {
                let step = turn(&cam, axis, 12.0, 9.0);
                assert!(step != 0.0);
                cam.turn_model(axis, step);
            }
            assert!(on_screen(&cam, axis).dist(on_screen(&start, axis)) < 1e-9, "{axis:?} held still");
            assert!(cam.back().dist(start.back()) > 1e-2, "{axis:?}: the view turned");
        }
    }

    #[test]
    fn a_dial_turn_follows_the_pointer_around_the_centre_and_ignores_the_middle() {
        use std::f64::consts::FRAC_PI_2;
        let c = [400.0, 300.0];
        // Right of the centre to below it: a quarter turn clockwise on a y-down screen.
        assert!((dial_turn(c, [500.0, 300.0], [400.0, 400.0], 8.0) - FRAC_PI_2).abs() < 1e-12);
        assert!((dial_turn(c, [400.0, 400.0], [500.0, 300.0], 8.0) + FRAC_PI_2).abs() < 1e-12);
        // Straight out from the centre turns nothing; so does a step inside the dead zone.
        assert_eq!(dial_turn(c, [450.0, 300.0], [600.0, 300.0], 8.0), 0.0);
        assert_eq!(dial_turn(c, [403.0, 300.0], [400.0, 350.0], 8.0), 0.0);
        assert_eq!(dial_turn(c, [f64::NAN, 300.0], [400.0, 350.0], 8.0), 0.0);
        // A fast step straight across the centre is no half turn; one that passes just outside
        // the dead zone still turns nearly half way.
        assert_eq!(dial_turn(c, [410.0, 300.0], [390.0, 300.0], 8.0), 0.0);
        assert_eq!(dial_turn(c, [410.0, 303.0], [390.0, 297.0], 8.0), 0.0);
        assert!(dial_turn(c, [410.0, 309.0], [390.0, 309.0], 8.0) > 1.5, "a step past the zone still turns");
        // Rolling the camera by that turn carries a point under the pointer along with it.
        let mut cam = Camera::default();
        cam.set_view(StandardView::Front);
        let (x0, y0, _) = cam.to_screen(Vec3::X, 800.0, 600.0, 10.0).unwrap();
        let turn = dial_turn(c, [x0, y0], [400.0, 300.0 + (x0 - 400.0)], 0.5);
        assert!((turn - FRAC_PI_2).abs() < 1e-9, "{turn}");
        cam.roll_by(turn);
        let (x1, y1, _) = cam.to_screen(Vec3::X, 800.0, 600.0, 10.0).unwrap();
        assert!((x1 - 400.0).abs() < 1e-9 && y1 > 300.0, "the point follows the pointer below the centre: ({x1}, {y1})");
    }

    #[test]
    fn roll_rotates_the_picture_and_standard_views_level_it() {
        let mut c = Camera::default();
        c.set_view(StandardView::Front);
        let (_, before_y, _) = c.to_screen(Vec3::X, 800.0, 600.0, 10.0).unwrap();
        c.roll_by(std::f64::consts::FRAC_PI_2);
        let (after_x, after_y, _) = c.to_screen(Vec3::X, 800.0, 600.0, 10.0).unwrap();
        assert!((before_y - 300.0).abs() < 1e-9);
        assert!((after_x - 400.0).abs() < 1e-9 && after_y > 300.0);
        let (r, u, b) = c.basis();
        assert!(r.dot(u).abs() < 1e-12 && r.dot(b).abs() < 1e-12 && u.dot(b).abs() < 1e-12);
        c.set_view(StandardView::Front);
        assert_eq!(c.roll, 0.0);
        let saved = serde_json::to_value(c).unwrap();
        let mut old = saved.as_object().unwrap().clone();
        old.remove("roll");
        let restored: Camera = serde_json::from_value(serde_json::Value::Object(old)).unwrap();
        assert_eq!(restored.roll, 0.0);
    }

    /// A pan or zoom while a view glides (a sketch turning to face the user, owner 2026-12-11)
    /// no longer stops the turn half way: it lands exactly on the end's direction with the pan
    /// and zoom kept. An orbit is not carried: the caller stops the glide.
    #[test]
    fn a_pan_or_zoom_during_a_view_change_keeps_its_end_direction() {
        let a = Camera { target: Vec3::new(1.0, 2.0, 3.0), distance: 80.0, ..Default::default() };
        // Facing a tilted plane, rolled to square its axes: a rolled glide, the sketch case.
        let mut b = Camera { target: Vec3::new(-5.0, 0.0, 10.0), distance: 120.0, ..Default::default() }.looking_from(Vec3::new(0.3, -0.5, 0.8));
        b.roll = 0.4;
        for perspective in [false, true] {
            let (a, b) = if perspective { (Camera { fov: 0.6, ..a }, Camera { fov: 0.6, ..b }) } else { (a, b) };
            let mut anim = CameraAnim::new(a, b, 10.0);
            let duration = anim.duration;
            let frame = |i: u32| 10.0 + duration * f64::from(i) / 60.0;
            // Ten frames of panning and zooming from a third of the way in, each on the camera
            // the glide drew that frame.
            for i in 20..30 {
                let (shown, done) = anim.sample(frame(i));
                assert!(!done);
                let mut moved = shown;
                moved.pan(12.0, -5.0, 800.0);
                moved.zoom_at(0.97, Some(shown.target + shown.basis().0 * 7.0));
                assert!(anim.carry(&shown, &moved));
                // The glide goes on from the moved camera: no jump back.
                let (again, _) = anim.sample(frame(i));
                assert!(again.target.dist(moved.target) < 1e-9 && (again.distance / moved.distance - 1.0).abs() < 1e-12, "frame {i}");
            }
            let (end, done) = anim.sample(frame(61));
            assert!(done);
            assert_eq!(end, anim.end());
            assert_eq!(
                (end.yaw, end.pitch, end.roll, end.fov, end.up, end.frame),
                (b.yaw, b.pitch, b.roll, b.fov, b.up, b.frame),
                "the end's direction, bit for bit"
            );
            assert!(end.back().dist(Vec3::new(0.3, -0.5, 0.8).normalized().unwrap()) < 1e-12);
            // The pan stays: the target moved in the view's own plane (and along it, by the
            // anchored zoom), and the zoom kept.
            let offset = b.frame_coords(end.target);
            assert!(offset.x.hypot(offset.y) > 1.0, "{offset:?}");
            assert!(end.distance < b.distance * 0.8 && end.distance > b.distance * 0.7, "{}", end.distance);
            // An orbit is the user turning the view: not carried.
            let (shown, _) = anim.sample(frame(40));
            let mut turned = shown;
            turned.orbit(5.0, 0.0);
            let before = anim;
            assert!(!anim.carry(&shown, &turned));
            assert_eq!(anim, before);
        }
        // Untouched, the end is `to` exactly.
        let anim = CameraAnim::new(a, b, 0.0);
        assert_eq!((anim.sample(anim.duration).0, anim.end()), (b, b));
    }

    #[test]
    fn view_animation_interpolates() {
        let mut a = Camera { target: Vec3::new(1.0, 2.0, 3.0), distance: 80.0, ..Default::default() };
        a.set_view(StandardView::Iso);
        let mut b = Camera { target: Vec3::new(-5.0, 0.0, 10.0), distance: 120.0, ..Default::default() };
        b.set_view(StandardView::Top);
        let anim = CameraAnim::new(a, b, 10.0);
        // Endpoints are exact.
        assert_eq!(anim.sample(10.0).0, a);
        assert_eq!(anim.sample(10.0 + anim.duration), (b, true));
        assert_eq!(anim.sample(99.0), (b, true));
        // Midpoint: half way in heading, elevation, target and distance.
        let (m, done) = anim.sample(10.0 + anim.duration / 2.0);
        assert!(!done && m.is_valid());
        let dy = (b.yaw - a.yaw + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        assert!((m.yaw - (a.yaw + dy / 2.0)).abs() < 1e-12 && (m.pitch - (a.pitch + b.pitch) / 2.0).abs() < 1e-12);
        assert!(m.target.dist(Vec3::new(-2.0, 1.0, 6.5)) < 1e-9 && (m.distance - 100.0).abs() < 1e-9);
        // Quaternion round trip of a basis.
        let (r, u, bk) = a.basis();
        let (r2, u2, b2) = a.orientation().basis();
        assert!(r.dist(r2) < 1e-12 && u.dist(u2) < 1e-12 && bk.dist(b2) < 1e-12);
        // Ease: fixed ends, symmetric, monotonic.
        assert_eq!((ease_in_out(0.0), ease_in_out(1.0), ease_in_out(0.5)), (0.0, 1.0, 0.5));
        assert!(ease_in_out(0.25) < 0.25 && ease_in_out(0.75) > 0.75);
        // Looking from a corner direction.
        let c = a.looking_from(Vec3::new(1.0, -1.0, 1.0));
        assert!(c.back().dist(Vec3::new(1.0, -1.0, 1.0).normalized().unwrap()) < 1e-9);
    }

    #[test]
    fn top_view_and_perspective() {
        let mut c = Camera { distance: 100.0, fov: 0.8, ..Default::default() };
        c.set_view(StandardView::Top);
        let (xr, _, _) = c.to_screen(Vec3::X, 800.0, 600.0, 10.0).unwrap();
        let (_, yu, _) = c.to_screen(Vec3::Y, 800.0, 600.0, 10.0).unwrap();
        assert!(xr > 400.0 && yu < 300.0, "{xr} {yu}");
        let near = c.to_screen(Vec3::new(0.0, 0.0, 10.0), 800.0, 600.0, 20.0).unwrap().2;
        let far = c.to_screen(Vec3::new(0.0, 0.0, -10.0), 800.0, 600.0, 20.0).unwrap().2;
        assert!(near < far);
        let (o, d) = c.ray(600.0, 300.0, 800.0, 600.0);
        let hit = o + d * (o.z / -d.z);
        let (sx, sy, _) = c.to_screen(hit, 800.0, 600.0, 20.0).unwrap();
        assert!((sx - 600.0).abs() < 1e-6 && (sy - 300.0).abs() < 1e-6);
    }

    /// The #2682 alignment policy: each axis view is detected, off-axis and iso are not, and
    /// the tolerance admits near-aligned cameras (set_view's Top stops a hair short of pi/2).
    #[test]
    fn aligned_standard_view_detects_axis_views_within_tolerance() {
        let tol = 1.0_f64.to_radians();
        for v in [StandardView::Front, StandardView::Back, StandardView::Top, StandardView::Bottom, StandardView::Left, StandardView::Right] {
            let mut cam = Camera::default();
            cam.set_view(v);
            assert_eq!(cam.aligned_standard_view(tol), Some(v), "{v:?}");
        }
        // Iso and off-axis orientations are never aligned.
        let iso = Camera { yaw: StandardView::Iso.angles().0, pitch: StandardView::Iso.angles().1, ..Camera::default() };
        assert_eq!(iso.aligned_standard_view(tol), None);
        let off = Camera { yaw: 0.5, pitch: 0.3, ..Camera::default() };
        assert_eq!(off.aligned_standard_view(tol), None);
        // Within tolerance of Front (yaw and pitch each a half-degree off) it still counts.
        let near = Camera { yaw: 0.5_f64.to_radians(), pitch: 0.5_f64.to_radians(), ..Camera::default() };
        assert_eq!(near.aligned_standard_view(tol), Some(StandardView::Front));
        // Just outside the tolerance it does not.
        let past = Camera { yaw: 2.0_f64.to_radians(), pitch: 0.0, ..Camera::default() };
        assert_eq!(past.aligned_standard_view(tol), None);
        // Yaw wraps: 3*pi/2 is Right, negative yaw works, and at the poles any yaw counts.
        assert_eq!(
            Camera { yaw: 3.0 * std::f64::consts::FRAC_PI_2, pitch: 0.0, ..Camera::default() }.aligned_standard_view(tol),
            Some(StandardView::Right)
        );
        assert_eq!(
            Camera { yaw: -std::f64::consts::FRAC_PI_2, pitch: 0.0, ..Camera::default() }.aligned_standard_view(tol),
            Some(StandardView::Right)
        );
        assert_eq!(
            Camera { yaw: 2.0, pitch: std::f64::consts::FRAC_PI_2 - 1e-6, ..Camera::default() }.aligned_standard_view(tol),
            Some(StandardView::Top)
        );
        assert_eq!(
            Camera { yaw: 2.0, pitch: -std::f64::consts::FRAC_PI_2 + 1e-6, ..Camera::default() }.aligned_standard_view(tol),
            Some(StandardView::Bottom)
        );
        // Non-finite angles and a zero tolerance never align.
        assert_eq!(Camera { yaw: f64::NAN, pitch: 0.0, ..Camera::default() }.aligned_standard_view(tol), None);
        assert_eq!(Camera::default().aligned_standard_view(0.0), None);
    }

    #[test]
    fn large_scene_projection_toggle_keeps_near_and_far_components_in_clip_range() {
        for scale in [1.0, 100.0] {
            let bounds = Bounds { min: Vec3::new(-0.25, -10_000.0, -0.25) * scale, max: Vec3::new(0.25, 10_000.0, 0.25) * scale };
            let mut cam = Camera { yaw: 0.0, pitch: 0.0, distance: 10_002.0 * scale, ..Default::default() };
            let original = cam.view_proj_bounds(16.0 / 9.0, &bounds);
            for fov in [0.0, 0.6, 0.0, 0.6, 0.0] {
                cam.fov = fov;
                let vp = cam.view_proj_bounds(16.0 / 9.0, &bounds);
                let gpu = vp.to_f32();
                assert!(gpu.iter().flatten().all(|v| v.is_finite()));
                for x in [bounds.min.x, bounds.max.x] {
                    for y in [bounds.min.y, bounds.max.y] {
                        for z in [bounds.min.z, bounds.max.z] {
                            let p = Vec3::new(x, y, z);
                            let c = vp.apply(p);
                            assert!(c[3] > 0.0 && (0.0..=c[3]).contains(&c[2]), "scale={scale}, fov={fov}, {p:?}: {c:?}");
                            assert!(c[0].abs() <= c[3] && c[1].abs() <= c[3]);
                            let p = p.to_f32();
                            let c: [f32; 4] = std::array::from_fn(|r| gpu[0][r] * p[0] + gpu[1][r] * p[1] + gpu[2][r] * p[2] + gpu[3][r]);
                            assert!(c[3] > 0.0 && (0.0..=c[3]).contains(&c[2]), "GPU scale={scale}, fov={fov}: {c:?}");
                        }
                    }
                }
                if fov == 0.0 {
                    assert_eq!(vp, original);
                }
            }
        }
    }

    #[test]
    fn a_close_perspective_eye_is_held_off_the_target_and_keeps_its_place() {
        let mut cam = Camera { distance: 0.01, fov: 0.6, ..Camera::default() };
        let eye = cam.eye();
        cam.hold_min_distance(0.5);
        assert_eq!(cam.distance, 0.5);
        assert!(cam.eye().dist(eye) < 1e-9, "the eye must not jump");
        let mut ortho = Camera { distance: 0.01, ..Camera::default() };
        ortho.hold_min_distance(0.5);
        assert_eq!(ortho.distance, 0.01);
        let cam = Camera { distance: 0.01, fov: 0.6, ..Camera::default() };
        let (near, _) = cam.clip_bounds(&Bounds { min: Vec3::new(-1.0, -1.0, -1.0), max: Vec3::new(1.0, 1.0, 1.0) });
        assert!(near > 0.0 && near <= 1e-5 + 1e-12, "near {near}");
    }

    #[test]
    fn bounds_clipping_handles_eye_crossing_and_invalid_bounds() {
        let cam = Camera { yaw: 0.0, pitch: 0.0, distance: 10_000.0, fov: 0.6, ..Default::default() };
        let crossing = Bounds { min: Vec3::new(-1.0, -10_001.0, -1.0), max: Vec3::new(1.0, 10_001.0, 1.0) };
        let (near, far) = cam.clip_bounds(&crossing);
        assert_eq!(near, 1e-3);
        assert!(far.is_finite() && far > near);
        let c = cam.view_proj_bounds(1.0, &crossing).apply(Vec3::new(0.0, -9_999.0, 0.0));
        assert!(c[3] > 0.0 && (0.0..=c[3]).contains(&c[2]));
        let fallback = cam.clip((cam.half_height() * 2.0).max(50.0));
        for bounds in [
            Bounds::EMPTY,
            Bounds { min: Vec3::new(f64::NAN, 0.0, 0.0), max: Vec3::ZERO },
            Bounds { min: Vec3::ZERO, max: Vec3::new(f64::INFINITY, 1.0, 1.0) },
            Bounds { min: Vec3::new(-f64::MAX, -1.0, -1.0), max: Vec3::new(f64::MAX, 1.0, 1.0) },
        ] {
            assert_eq!(cam.clip_bounds(&bounds), fallback);
            assert!(cam.view_proj_bounds(1.0, &bounds).0.iter().flatten().all(|v| v.is_finite()));
        }
    }

    /// A fit whose distance would overflow (a subnormal aspect, a huge product) is refused
    /// and leaves the finite camera as it was.
    #[test]
    fn fit_aspect_refuses_an_overflowing_fit() {
        let before = Camera { distance: 80.0, ..Default::default() };
        let small = Bounds { min: Vec3::ZERO, max: Vec3::new(40.0, 30.0, 20.0) };
        let huge = Bounds { min: Vec3::new(-1e307, -1e307, -1e307), max: Vec3::new(1e307, 1e307, 1e307) };
        for (b, aspect) in [(&small, 1e-320), (&huge, 1e-6)] {
            let mut c = before;
            assert!(!c.fit_aspect(b, aspect), "aspect {aspect}");
            assert_eq!(c, before);
        }
    }

    #[test]
    fn fit_and_hostile() {
        let mut c = Camera::default();
        let b = Bounds { min: Vec3::ZERO, max: Vec3::new(40.0, 30.0, 20.0) };
        c.fit(&b);
        assert!(c.target.dist(Vec3::new(20.0, 15.0, 10.0)) < 1e-9);
        c.zoom_at(f64::NAN, None);
        c.orbit(1e9, -1e9);
        assert!(c.is_valid());
        c.fit(&Bounds::EMPTY);
        assert!(c.is_valid());
    }

    /// Fit frames a model 10 km across from farther than the zoom's 1e7 bound. A zoom from there
    /// goes the way it was asked, by its factor, with the anchor kept on screen; it used to snap
    /// to 1e7, so zooming out zoomed in about twice.
    #[test]
    fn a_zoom_from_past_the_distance_bound_goes_the_way_it_was_asked() {
        let site = Bounds { min: Vec3::new(-5e6, -5e6, 0.0), max: Vec3::new(5e6, 5e6, 1e3) };
        let anchor = Vec3::new(2e6, -1e6, 0.0);
        for fov in [0.0, 0.6] {
            let mut fitted = Camera { fov, ..Camera::default() };
            fitted.fit(&site);
            let d = fitted.distance;
            assert!(d > 1e7, "fov {fov}: the fit is past the bound ({d})");
            let mut out = fitted;
            out.zoom_at(1.25, None);
            assert_eq!(out.distance, d, "fov {fov}: zooming out stays at the fitted distance");
            let mut closer = fitted;
            let before = closer.to_screen(anchor, 800.0, 600.0, 1e7).unwrap();
            closer.zoom_at(0.8, Some(anchor));
            assert!((closer.distance - d * 0.8).abs() < 1e-6 * d, "fov {fov}: {} for {}", closer.distance, d * 0.8);
            let after = closer.to_screen(anchor, 800.0, 600.0, 1e7).unwrap();
            assert!((after.0 - before.0).abs() < 1e-6 && (after.1 - before.1).abs() < 1e-6, "fov {fov}: {before:?} -> {after:?}");
            // Within the bounds the limits are as before.
            let mut far = Camera { fov, distance: 9e6, ..Camera::default() };
            far.zoom_at(2.0, None);
            assert_eq!(far.distance, 1e7);
            let mut near = Camera { fov, distance: 1.5e-3, ..Camera::default() };
            near.zoom_at(0.5, None);
            assert_eq!(near.distance, 1e-3);
        }
    }

    /// #38905: the top asked for points up the screen from every direction, a top or bottom view
    /// stays stored upright, and a direction along the view says nothing about its top.
    #[test]
    fn looking_from_with_top_puts_a_direction_at_the_top_of_the_screen() {
        let own = ViewFrame::new(-Vec3::Y, Vec3::X).unwrap();
        let ways = [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(-0.6, 0.0, 0.8), Vec3::new(1.0, -2.0, 0.5), Vec3::new(3.0, 1.0, -7.0)];
        for (axis, frame) in [(UpAxis::Z, None), (UpAxis::Y, None), (UpAxis::Z, Some(own))] {
            let cam = Camera { yaw: 0.6, pitch: 0.5, roll: 1.1, distance: 77.0, fov: 0.6, up: axis, frame, ..Camera::default() };
            for back in ways.into_iter().flat_map(|v| [v, -v]) {
                let from = back.normalized().unwrap();
                assert_eq!(cam.looking_from_with_top(back, back * 3.0), None);
                assert_eq!(cam.looking_from_with_top(back, back * -1.0), None);
                for top in ways.into_iter().filter(|top| top.normalized().unwrap().cross(from).len() > 1e-6) {
                    let to = cam.looking_from_with_top(back, top).unwrap();
                    let up = (top - from * top.dot(from)).normalized().unwrap();
                    assert!(to.back().dist(from) < 1e-9 && to.basis().1.dist(up) < 1e-9, "{back:?} {top:?}: {to:?}");
                    assert_eq!((to.target, to.distance, to.fov, to.up, to.frame), (cam.target, cam.distance, cam.fov, cam.up, cam.frame));
                    if (to.pitch.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-9 {
                        assert_eq!(to.roll, 0.0, "straight up or down the heading holds the turn");
                    }
                }
            }
        }
        for bad in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0)] {
            assert_eq!(Camera::default().looking_from_with_top(bad, Vec3::Z), None);
            assert_eq!(Camera::default().looking_from_with_top(Vec3::Z, bad), None);
        }
    }

    /// #21480: a navigator click turns the view the shortest way. The turn's axis keeps its place
    /// on the screen, so from Top, looking from X keeps Y up and swings Z to the side. A view
    /// along an axis squares up to a quarter turn; a slanted one keeps its exact tilt.
    #[test]
    fn turned_to_turns_the_shortest_way_and_squares_views_along_an_axis() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-9;
        let frame = |c: &Camera| c.basis();
        // With a design frame of its own, upright means along its top (here the world's X): the
        // world's Z is a side there, and the view stays upright turning to it.
        let own = ViewFrame::new(-Vec3::Y, Vec3::X).unwrap();
        let framed = Camera { frame: Some(own), yaw: 0.6, pitch: 0.5, roll: 0.0, ..Camera::default() };
        let to = framed.turned_to(Vec3::Z, false);
        let (_, up, back) = frame(&to);
        assert!(near(back, Vec3::Z) && near(up, Vec3::X), "{up:?} {back:?}");
        // The issue's case: Top, then X. Y stays up the screen and Z points left.
        let front = Camera { yaw: 0.0, pitch: 0.0, roll: 0.0, ..Camera::default() };
        let top = Camera { pitch: FRAC_PI_2, ..front };
        let (r, u, b) = frame(&top.turned_to(Vec3::X, true));
        assert!(near(b, Vec3::X) && near(u, Vec3::Y) && near(r, Vec3::Z * -1.0), "{r:?} {u:?} {b:?}");
        // Upright views turn as they always did: Front to Top has Y up, Front to Right has Z up.
        let (_, u, b) = frame(&front.turned_to(Vec3::Z, true));
        assert!(near(b, Vec3::Z) && near(u, Vec3::Y), "{u:?} {b:?}");
        let (_, u, b) = frame(&front.turned_to(Vec3::X, true));
        assert!(near(b, Vec3::X) && near(u, Vec3::Z), "{u:?} {b:?}");
        // From the isometric view, Top squares up; the halfway tie lays X across the screen.
        let iso = Camera { yaw: -PI / 4.0, pitch: 0.6155, ..front };
        let (r, u, b) = frame(&iso.turned_to(Vec3::Z, true));
        assert!(near(b, Vec3::Z) && near(r, Vec3::X) && near(u, Vec3::Y), "{r:?} {u:?} {b:?}");
        // Straight up or down a view is stored upright, its turn kept in the heading, as the
        // old upright views were: Iso to Top is heading 0, and from the back-left -90.
        let deg = |c: Camera| (c.yaw.to_degrees(), c.roll.to_degrees());
        let (yaw, roll) = deg(iso.turned_to(Vec3::Z, true));
        assert!(yaw.abs() < 1e-6 && roll == 0.0, "{yaw} {roll}");
        let back_left = Camera { yaw: -3.0 * PI / 4.0, ..iso };
        let (yaw, roll) = deg(back_left.turned_to(Vec3::Z, true));
        assert!((yaw + 90.0).abs() < 1e-6 && roll == 0.0, "{yaw} {roll}");
        for up in [UpAxis::Z, UpAxis::Y] {
            for (yaw, pitch) in [(0.0, 0.0), (FRAC_PI_2, 0.0), (0.0, FRAC_PI_2), (PI, -FRAC_PI_2)] {
                for roll in [0.0, FRAC_PI_2, PI, -FRAC_PI_2] {
                    // A square start (along an axis, a quarter turn) to each axis: the turn's axis
                    // keeps its place on screen, and the result is square without squaring.
                    let cam = Camera { up, yaw, pitch, roll, ..Camera::default() };
                    let (r0, u0, b0) = frame(&cam);
                    for axis in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::X * -1.0, Vec3::Y * -1.0, Vec3::Z * -1.0] {
                        let to = cam.turned_to(axis, true);
                        let msg = format!("{axis:?} from {cam:?}");
                        let (r, u, b) = frame(&to);
                        assert!(near(b, axis), "looks from {axis:?}: {msg}");
                        let pivot = match b0.cross(axis).normalized() {
                            Some(p) => p,
                            // Right round: the screen's up axis; no turn: anything stays.
                            None => u0,
                        };
                        assert!((pivot.dot(r) - pivot.dot(r0)).abs() < 1e-9 && (pivot.dot(u) - pivot.dot(u0)).abs() < 1e-9, "{msg}");
                    }
                    // A slanted direction: the turn's axis keeps its place and the tilt is exact.
                    // (An upright side view stays upright instead, below.)
                    if roll == 0.0 && pitch == 0.0 {
                        continue;
                    }
                    for dir in [Vec3::new(1.0, 1.0, 1.0), Vec3::new(0.0, 0.3, -0.9), Vec3::new(-0.2, 0.7, 0.1)] {
                        let to = cam.turned_to(dir, false);
                        let (r, u, b) = frame(&to);
                        let d = dir.normalized().unwrap();
                        let pivot = b0.cross(d).normalized().unwrap();
                        assert!(near(b, d), "{dir:?} from {cam:?}");
                        assert!((pivot.dot(r) - pivot.dot(r0)).abs() < 1e-9 && (pivot.dot(u) - pivot.dot(u0)).abs() < 1e-9, "{dir:?} from {cam:?}");
                    }
                }
            }
        }
        // An upright view stays upright on a side facing between the axes (a navigator face or
        // a slanted one), and looks along it.
        for up in [UpAxis::Z, UpAxis::Y] {
            let from = Camera { up, ..iso };
            for dir in [Vec3::new(0.5, -0.866, 0.0), Vec3::new(-0.8, 0.1, 0.6), Vec3::new(1.0, 1.0, 1.0)] {
                let dir = up.from_frame(dir.normalized().unwrap());
                let to = from.turned_to(dir, false);
                assert!(to.roll == 0.0 && near(to.back(), dir), "{dir:?}: {to:?}");
            }
        }
        // Nothing to look from leaves the camera alone.
        for bad in [Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0), Vec3::new(f64::INFINITY, 0.0, 0.0)] {
            assert_eq!(top.turned_to(bad, true), top);
        }
    }

    /// #15633: a quarter turn about a screen axis glides about that axis, over the top too: from
    /// Top to an upside-down Back the blend keeps the heading instead of swinging sideways. A
    /// rolled glide turns the shortest way, and the ends stay exactly as they were.
    #[test]
    fn quarter_turns_glide_about_the_screen_axis_across_the_poles() {
        use std::f64::consts::FRAC_PI_2;
        let front = Camera { yaw: 0.0, pitch: 0.0, ..Camera::default() };
        for start in [front, Camera { roll: 0.7, ..front }, Camera { up: UpAxis::Y, ..front }] {
            for (about, keep) in [(Vec3::new(-FRAC_PI_2, 0.0, 0.0), 0), (Vec3::new(0.0, FRAC_PI_2, 0.0), 1)] {
                let mut from = start;
                for turn in 1..=4 {
                    let mut to = from;
                    to.rotate_in_view(about);
                    let anim = CameraAnim::new(from, to, 0.0);
                    assert!((anim.duration - CameraAnim::DURATION).abs() < 1e-6, "a quarter turn takes the usual time");
                    assert_eq!((anim.sample(0.0).0, anim.sample(anim.duration).0), (from, to));
                    let axis = |c: &Camera| [c.basis().0, c.basis().1][keep];
                    for f in 1..20 {
                        let m = anim.sample(anim.duration * f64::from(f) / 20.0).0;
                        assert!(axis(&m).dist(axis(&from)) < 1e-9, "turn {turn} frame {f} keeps its axis from {start:?}");
                    }
                    from = to;
                }
            }
        }
    }

    /// A view change sampled every frame (60 fps) moves smoothly to the very end: no frame
    /// turns the view, moves the target or changes the distance by much more than the average
    /// step, and the last frame lands exactly on the target camera.
    #[test]
    fn view_animations_have_no_jumps() {
        let base = Camera { target: Vec3::new(5.0, -3.0, 2.0), distance: 150.0, ..Default::default() };
        let views = [
            StandardView::Iso,
            StandardView::Top,
            StandardView::Front,
            StandardView::Right,
            StandardView::Bottom,
            StandardView::Back,
            StandardView::Left,
        ];
        let mut cams: Vec<Camera> = views
            .iter()
            .map(|v| {
                let mut c = base;
                c.set_view(*v);
                c
            })
            .collect();
        // Corners and edges of the axis view, and a fit (new target and distance).
        cams.push(base.looking_from(Vec3::new(1.0, -1.0, 1.0)));
        cams.push(base.looking_from(Vec3::new(-1.0, 0.0, 1.0)));
        cams.push(base.looking_from(Vec3::new(0.0, 0.0, 1.0)));
        cams.push(Camera { target: Vec3::new(-40.0, 10.0, 0.0), distance: 60.0, ..base });
        for a in &cams {
            for b in &cams {
                let anim = CameraAnim::new(*a, *b, 0.0);
                let frames = (anim.duration * 60.0).round() as usize;
                let mut prev = anim.sample(0.0).0;
                let (mut steps, mut done_at) = (Vec::new(), None);
                for f in 1..=frames + 2 {
                    let (c, done) = anim.sample(f as f64 / 60.0);
                    let turn = c.back().dist(prev.back()) + c.basis().0.dist(prev.basis().0);
                    let moved =
                        c.target.dist(prev.target) / a.distance.max(b.distance) + (c.distance - prev.distance).abs() / a.distance.max(b.distance);
                    steps.push((f, turn, moved));
                    prev = c;
                    if done && done_at.is_none() {
                        done_at = Some(f);
                        assert_eq!(c, *b);
                    }
                }
                assert!(done_at.is_some_and(|f| f >= frames), "ended early at {done_at:?}");
                let total_turn: f64 = steps.iter().map(|s| s.1).sum();
                let total_move: f64 = steps.iter().map(|s| s.2).sum();
                for (f, turn, moved) in &steps {
                    // The eased curve's fastest frame is 1.5x the average: allow 2x.
                    assert!(*turn <= 2.0 * total_turn / frames as f64 + 1e-9, "turn jump at frame {f}: {turn} of {total_turn} ({a:?} -> {b:?})");
                    assert!(*moved <= 2.0 * total_move / frames as f64 + 1e-9, "move jump at frame {f}: {moved} of {total_move}");
                }
            }
        }
    }

    /// With Y up: the front view looks along −Z (eye on +Z), the top view looks down −Y with X
    /// to the right, orbiting turns about Y, and the picture's up is the world's up.
    #[test]
    fn y_up_views() {
        let mut c = Camera { up: UpAxis::Y, distance: 100.0, ..Default::default() };
        c.set_view(StandardView::Front);
        assert!(c.back().dist(Vec3::Z) < 1e-9, "front eye {:?}", c.back());
        let (r, u, b) = c.basis();
        assert!(r.dist(Vec3::X) < 1e-9 && u.dist(Vec3::Y) < 1e-9 && b.dist(Vec3::Z) < 1e-9);
        c.set_view(StandardView::Top);
        assert!(c.back().dist(Vec3::Y) < 1e-5, "top eye {:?}", c.back());
        assert!(c.basis().0.dist(Vec3::X) < 1e-9);
        // Orbiting sideways keeps the eye's height above the XZ ground.
        c.set_view(StandardView::Iso);
        let h = c.back().y;
        c.orbit(120.0, 0.0);
        assert!((c.back().y - h).abs() < 1e-12);
        // Looking from a world direction lands on it.
        let d = Vec3::new(1.0, 1.0, 1.0).normalized().unwrap();
        assert!(c.looking_from(d).back().dist(d) < 1e-9);
        // Frames round-trip.
        let v = Vec3::new(1.0, 2.0, 3.0);
        assert!(UpAxis::Y.from_frame(UpAxis::Y.to_frame(v)).dist(v) < 1e-12);
    }

    fn same_view(a: &Camera, b: &Camera) -> bool {
        let ((ar, au, ab), (br, bu, bb)) = (a.basis(), b.basis());
        ar.dist(br) < 1e-9 && au.dist(bu) < 1e-9 && ab.dist(bb) < 1e-9
    }

    /// The View angles readout (#6032): the named views read round numbers, with Front 0/0/0,
    /// in both up frames.
    #[test]
    fn named_views_read_round_view_angles() {
        let iso_pitch = (1.0_f64 / 3.0_f64.sqrt()).asin().to_degrees();
        for up in [UpAxis::Z, UpAxis::Y] {
            for (view, expected) in [
                (StandardView::Front, (0.0, 0.0, 0.0)),
                (StandardView::Back, (180.0, 0.0, 0.0)),
                (StandardView::Left, (90.0, 0.0, 0.0)),
                (StandardView::Right, (-90.0, 0.0, 0.0)),
                (StandardView::Top, (0.0, 90.0, 0.0)),
                (StandardView::Bottom, (0.0, -90.0, 0.0)),
                (StandardView::Iso, (-45.0, iso_pitch, 0.0)),
            ] {
                let mut cam = Camera { up, roll: 0.7, ..Default::default() };
                cam.set_view(view);
                let a = cam.view_angles();
                assert!(
                    (a.yaw - expected.0).abs() < 1e-3 && (a.pitch - expected.1).abs() < 1e-3 && (a.roll - expected.2).abs() < 1e-9,
                    "{up:?} {view:?}: {a:?}"
                );
            }
        }
        // Yaw is the heading of the line of sight; positive roll turns the model clockwise.
        let cam = Camera::default().with_view_angles(ViewAngles { yaw: 90.0, pitch: 0.0, roll: 0.0 }).unwrap();
        assert!(cam.back().dist(-Vec3::X) < 1e-12, "yaw 90 looks along +X: {:?}", cam.back());
        let cam = Camera::default().with_view_angles(ViewAngles { yaw: 0.0, pitch: 0.0, roll: 30.0 }).unwrap();
        let (x, y, _) = cam.to_screen(cam.target + Vec3::X * 10.0, 800.0, 600.0, 50.0).unwrap();
        assert!(x > 400.0 && y > 300.0, "+X turned clockwise, below the centre: {x}, {y}");
    }

    /// Angles read from a camera turn a camera to the same view, and set angles read back, for
    /// any orientation, including straight up and down and cameras whose stored pitch passed a pole.
    #[test]
    fn view_angles_round_trip_without_nan_at_the_poles() {
        use std::f64::consts::{FRAC_PI_2, TAU};
        for up in [UpAxis::Z, UpAxis::Y] {
            let base = Camera { up, target: Vec3::new(1.0, -2.0, 3.0), distance: 80.0, fov: 0.6, ..Default::default() };
            for yaw in [-180.0, -135.0, -90.0, -12.5, 0.0, 45.0, 90.0, 179.0, 180.0] {
                for pitch in [-90.0, -89.9, -35.0, 0.0, 15.0, 89.9, 90.0] {
                    for roll in [-170.0, -90.0, 0.0, 30.0, 180.0] {
                        let set = ViewAngles { yaw, pitch, roll };
                        let cam = base.with_view_angles(set).unwrap();
                        assert_eq!((cam.target, cam.distance, cam.fov, cam.up), (base.target, base.distance, base.fov, base.up));
                        let read = cam.view_angles();
                        let turn = |a: f64, b: f64| ((a - b + 540.0).rem_euclid(360.0) - 180.0).abs();
                        assert!(
                            turn(read.yaw, yaw) < 1e-9 && (read.pitch - pitch).abs() < 1e-9 && turn(read.roll, roll) < 1e-9,
                            "{set:?} -> {read:?}"
                        );
                        assert!(same_view(&cam, &cam.with_view_angles(read).unwrap()));
                    }
                }
            }
            // Stored angles out of range (a pitch over a pole, many turns) read in range as the same view.
            for (yaw, pitch, roll) in [
                (0.3, 2.0, 0.2),
                (-1.0, -3.0, 1.0),
                (7.0 * TAU + 0.5, 0.4, -9.0 * TAU),
                (0.8, FRAC_PI_2 + TAU, 0.3),
                (-0.6, -FRAC_PI_2 - TAU, 1.1),
                (1e6, 1e6, -1e6),
            ] {
                let cam = Camera { yaw, pitch, roll, ..base };
                let a = cam.view_angles();
                assert!(a.yaw.is_finite() && a.pitch.is_finite() && a.roll.is_finite(), "{cam:?}: {a:?}");
                assert!((-180.0..=180.0).contains(&a.yaw) && (-90.0..=90.0).contains(&a.pitch) && (-180.0..=180.0).contains(&a.roll));
                assert!(same_view(&cam, &cam.with_view_angles(a).unwrap()), "{cam:?}: {a:?}");
            }
        }
    }

    #[test]
    fn hostile_view_angles_are_refused_or_held_in_range() {
        let cam = Camera::default();
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for a in [
                ViewAngles { yaw: bad, ..Default::default() },
                ViewAngles { pitch: bad, ..Default::default() },
                ViewAngles { roll: bad, ..Default::default() },
            ] {
                assert_eq!(cam.with_view_angles(a), None);
            }
            assert_eq!(Camera { yaw: bad, ..cam }.view_angles(), ViewAngles::default());
            assert_eq!(Camera { pitch: bad, ..cam }.view_angles(), ViewAngles::default());
        }
        let huge = cam.with_view_angles(ViewAngles { yaw: f64::MAX, pitch: f64::MAX, roll: -f64::MAX }).unwrap();
        assert!(huge.is_valid() && (huge.pitch - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{huge:?}");
        let a = huge.view_angles();
        assert!(a.yaw.is_finite() && a.roll.is_finite() && a.pitch == 90.0, "{a:?}");
    }

    /// #24137: sized at the target, a widget grows without bound when the target sits far behind
    /// it; `half_height_at` takes the depth of the point itself.
    #[test]
    fn half_height_at_follows_the_depth_of_the_point_in_perspective() {
        let cam = Camera { target: Vec3::new(3.0, -2.0, 1.0), distance: 120.0, fov: 0.7, ..Default::default() };
        assert_eq!(cam.half_height_at(cam.target), cam.half_height(), "at the target it is the target's half height");
        // Halfway to the eye: half the depth, half the height.
        let mid = cam.target + cam.back() * (cam.distance * 0.5);
        assert!((cam.half_height_at(mid) - 0.5 * cam.half_height()).abs() < 1e-9);
        // As far beyond the target as the eye is before it: twice.
        let far = cam.target - cam.back() * cam.distance;
        assert!((cam.half_height_at(far) - 2.0 * cam.half_height()).abs() < 1e-9);
        // Sideways in the view plane: the same depth, the same height.
        let (r, u, _) = cam.basis();
        assert!((cam.half_height_at(cam.target + r * 50.0 + u * 20.0) - cam.half_height()).abs() < 1e-9);
    }

    #[test]
    fn half_height_at_is_the_half_height_in_orthographic_views() {
        let cam = Camera { target: Vec3::new(50.0, 40.0, -30.0), distance: 80.0, fov: 0.0, ..Default::default() };
        for p in [Vec3::ZERO, cam.target, cam.eye(), cam.target - cam.back() * 1e6, Vec3::new(f64::NAN, 0.0, 0.0)] {
            assert_eq!(cam.half_height_at(p), cam.half_height(), "{p:?}");
        }
    }

    #[test]
    fn half_height_at_stays_finite_and_positive_at_and_behind_the_eye() {
        let cam = Camera { target: Vec3::new(0.0, 0.0, 400.0), distance: 100.0, fov: 0.6, ..Default::default() };
        let floor = cam.distance * 1e-3 * (cam.fov * 0.5).tan();
        // The point `depth` in front of the eye along the view axis.
        let ahead = |depth: f64| cam.eye() - cam.back() * depth;
        for depth in [100.0, 1.0, 0.2, 0.1, 0.05, 0.0, -1e-9, -50.0, -1e9] {
            let h = cam.half_height_at(ahead(depth));
            assert!(h.is_finite() && h > 0.0 && h >= floor * (1.0 - 1e-12), "depth {depth}: {h}");
        }
        // Continuous down to the floor, then flat.
        assert!((cam.half_height_at(ahead(0.1)) - floor).abs() < 1e-9);
        assert_eq!(cam.half_height_at(ahead(0.0)), cam.half_height_at(ahead(-50.0)));
        // A hostile point falls back to the target's half height.
        assert_eq!(cam.half_height_at(Vec3::new(f64::NAN, 0.0, 0.0)), cam.half_height());
        assert_eq!(cam.half_height_at(Vec3::new(f64::INFINITY, 0.0, 0.0)), cam.half_height());
    }

    /// The reported case: the target far behind the origin (the origin 100 from the eye, the target
    /// 10000), so the half height at the target is a hundred times the one at the origin.
    #[test]
    fn half_height_at_the_origin_is_small_when_the_target_is_far_behind_it() {
        let mut cam = Camera { distance: 10_000.0, fov: 0.7, ..Default::default() };
        cam.target = Vec3::ZERO - cam.back() * 9_900.0;
        assert!((cam.eye().dist(Vec3::ZERO) - 100.0).abs() < 1e-6);
        let ratio = cam.half_height() / cam.half_height_at(Vec3::ZERO);
        assert!((ratio - 100.0).abs() < 1e-6, "{ratio}");
    }

    #[test]
    fn render_origin_stays_zero_near_origin_and_rebases_far_views() {
        let near = Camera { target: Vec3::new(0.3, 0.2, 0.125), distance: 1.6, ..Default::default() };
        assert_eq!(render_origin(Vec3::ZERO, &near), Vec3::ZERO);

        let far = Camera { target: Vec3::new(100_000.3, -200_000.2, 50_000.125), distance: 1.6, ..Default::default() };
        let origin = render_origin(Vec3::ZERO, &far);
        assert_eq!(origin, far.target);

        // Small pans and zooms near the rebased target keep the same origin.
        let panned = Camera { target: far.target + Vec3::new(5.0, -3.0, 2.0), distance: 1.6, ..far };
        assert_eq!(render_origin(origin, &panned), origin);

        // Moving past the keep window rebases to the new target.
        let jumped = Camera { target: far.target + Vec3::new(100.0, 0.0, 0.0), distance: 1.6, ..far };
        assert_eq!(render_origin(origin, &jumped), jumped.target);

        // Zooming out far enough brings the target back inside the home window around zero.
        let zoomed_out = Camera { distance: 100_000.0, ..far };
        assert_eq!(render_origin(origin, &zoomed_out), Vec3::ZERO);

        // Non-finite inputs never propagate NaN or infinity.
        let bad = Camera { target: Vec3::new(f64::NAN, 0.0, 0.0), distance: 1.6, ..Default::default() };
        assert_eq!(render_origin(origin, &bad), Vec3::ZERO);
        assert_eq!(render_origin(Vec3::new(f64::INFINITY, 0.0, 0.0), &far), far.target);
        assert_eq!(far.shifted(origin).target, Vec3::ZERO);
    }

    #[test]
    fn shift_affine_preserves_rotation_about_a_far_pivot() {
        let pivot = Vec3::new(100_000.0, -200_000.0, 50_000.0);
        // 90° rotation about Z through `pivot`: (x, y) -> (px - (y - py), py + (x - px)).
        let t = [pivot.x + pivot.y, pivot.y - pivot.x, 0.0, 1.0];
        let m = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], t];
        let origin = pivot + Vec3::new(0.3, 0.2, 0.125);
        let shifted = shift_affine(m, origin);
        let p = pivot + Vec3::new(0.6, 0.4, 0.25);
        let want = Mat4(m).apply(p);
        let got = Mat4(shifted).apply(p - origin);
        let shifted_back = [got[0] + origin.x, got[1] + origin.y, got[2] + origin.z, got[3]];
        for (a, b) in shifted_back.iter().zip(want.iter()) {
            assert!((a - b).abs() < 1e-9, "{shifted_back:?} vs {want:?}");
        }
        // In shifted coordinates the translation is tiny, keeping full f32 precision.
        assert!(shifted[3][0].abs() < 1.0 && shifted[3][1].abs() < 1.0 && shifted[3][2].abs() < 1.0);
        assert_eq!(shift_affine(m, Vec3::ZERO), m);
    }

    #[test]
    fn shift_placement_subtracts_origin_without_conjugating() {
        let origin = Vec3::new(100_000.0, -200_000.0, 50_000.0);
        // 90° rotation about Z placing a part's local origin at `origin + (0.2, 0.3, 0.1)`.
        let t = [origin.x + 0.2, origin.y + 0.3, origin.z + 0.1, 1.0];
        let m = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], t];
        let shifted = shift_placement(m, origin);
        let local = Vec3::new(0.125, -0.25, 0.5);
        let want = Mat4(m).apply(local);
        let got = Mat4(shifted).apply(local);
        let shifted_back = [got[0] + origin.x, got[1] + origin.y, got[2] + origin.z, got[3]];
        for (a, b) in shifted_back.iter().zip(want.iter()) {
            assert!((a - b).abs() < 1e-9, "{shifted_back:?} vs {want:?}");
        }
        assert!((shifted[3][0] - 0.2).abs() < 1e-9 && (shifted[3][1] - 0.3).abs() < 1e-9 && (shifted[3][2] - 0.1).abs() < 1e-9);
        assert_eq!(shift_placement(m, Vec3::ZERO), m);
        // Identity placement at `origin` maps local (0.125, 0, 0) to (0.125, 0, 0), not `origin`.
        let id = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [origin.x, origin.y, origin.z, 1.0]];
        let id_shifted = shift_placement(id, origin);
        assert_eq!(Mat4(id_shifted).apply(Vec3::new(0.125, 0.0, 0.0)), [0.125, 0.0, 0.0, 1.0]);
    }
}
