//! Canvases: reference images placed on a plane (Insert Canvas), kept in the design.
//! The image file travels inside the design, as a part of the container of its own, so it
//! reopens without the original. The design holds its bytes, never text.

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_image_orientation as image_orientation;

use crate::PlaneRef;
use crate::ids::ObjectId;

/// Largest image a canvas may hold (bytes).
pub const MAX_CANVAS_BYTES: usize = 16 << 20;

/// Four corners of a placed canvas or decal (bottom-left, bottom-right, top-right, top-left).
pub type CanvasCorners = [Vec3; 4];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Canvas {
    #[serde(deserialize_with = "read_numbered_canvas_id")]
    pub id: ObjectId,
    pub name: String,
    /// `png` or `jpeg`.
    pub format: String,
    /// The image file's bytes. Shared rather than owned: every edit clones the document (the undo
    /// history keeps the old one), and an image of up to 16 MiB copied into each of the 200 undo
    /// states would hold gigabytes. A container writes them to a part of their own; a plain JSON
    /// design can't hold them ([`crate::Document::binary_data`]), and an older one's base64 is
    /// decoded as it opens.
    #[serde(default, skip_serializing, deserialize_with = "crate::blob::lenient")]
    pub data: crate::blob::Blob,
    /// Pixel size of the image, as the file stores it.
    pub pixels: [u32; 2],
    /// The EXIF orientation the canvas shows its picture by, 1 to 8 (#19112): the file's, read when
    /// it was inserted, so a photo a phone stored on its side shows upright. A canvas from a design
    /// saved before has none and shows its picture as stored, as it always did. A value outside 1
    /// to 8 shows it as stored too ([`image_orientation::shown`]).
    #[serde(default = "as_stored", skip_serializing_if = "is_as_stored")]
    pub orientation: u8,
    pub plane: PlaneRef,
    /// Centre of the image on the plane (plane coordinates, mm).
    pub center: Vec2,
    /// Width on the plane (mm); the height follows the image's aspect unless `height` is set.
    pub width: f64,
    /// Optional explicit height on the plane (mm) for non-uniform stretching.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Rotation on the plane (radians).
    #[serde(default)]
    pub angle: f64,
    #[serde(default = "half")]
    pub opacity: f64,
    /// Mirrored left to right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
    #[serde(default = "yes")]
    pub visible: bool,
    /// Locked (#12310): its place, size, angle and flip stay as they are, and it is not deleted,
    /// until it is unlocked. Its opacity, visibility and name can still change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Shown whole although it lies on a face (#28785). Off, a picture on a face shows only on
    /// that face, as designs saved before always do. One on a plane shows whole either way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// The component it belongs to (its plane is in that component's frame, so it moves with
    /// the component's occurrence); 0 = the root.
    #[serde(default, skip_serializing_if = "is_root")]
    pub component: u64,
    /// The sketch points its corners follow, so dimensions and constraints in that sketch place
    /// and size the image. `None`: its own centre, width and angle place it, as they also do
    /// while the sketch or a point is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<CanvasAnchor>,
}

/// Sketch points a canvas's corners follow: its bottom-left and bottom-right corners, and its
/// top-left corner when the image may stretch; without it the height follows the image's shape.
/// The points are those of the solved sketch, so the image moves as the sketch solves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasAnchor {
    /// The sketch's feature id.
    pub sketch: u64,
    /// Point ids in that sketch.
    pub bottom_left: String,
    pub bottom_right: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_left: Option<String>,
}

/// The face of a linked design's body an image of that design is attached to, as the link that
/// brings the image in finds it again on its own copy of the body
/// ([`crate::Document::attach_linked_canvas`]). Points and planes are in the linked design's
/// coordinates, the frame its bodies come in.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkedCanvasFace {
    /// The face's name in the linked design.
    face: String,
    /// The point the face was picked at.
    at: Vec3,
    /// The image's plane, with the face's own plane as a fixed plane at its root.
    plane: PlaneRef,
}

// A canvas's id loads only as a whole number, as before canvases held an ObjectId: no version
// writes a text id yet. This refusal stays until the stage that gives canvases random ids (#1017).
fn read_numbered_canvas_id<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<ObjectId, D::Error> {
    u64::deserialize(d).map(ObjectId::numbered)
}

/// A design link's canvas pairs (`DesignLink::canvases`) load only as whole numbers, as canvas
/// ids do.
pub(crate) fn read_numbered_canvas_pairs<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Vec<(ObjectId, ObjectId)>>, D::Error> {
    let pairs = Option::<Vec<(u64, u64)>>::deserialize(d)?;
    Ok(pairs.map(|pairs| pairs.into_iter().map(|(there, here)| (ObjectId::numbered(there), ObjectId::numbered(here))).collect()))
}

fn is_root(c: &u64) -> bool {
    *c == 0
}

fn as_stored() -> u8 {
    1
}

fn is_as_stored(o: &u8) -> bool {
    *o == 1
}

fn half() -> f64 {
    0.5
}
fn yes() -> bool {
    true
}

impl Canvas {
    /// Its width and height in pixels as it shows, its orientation applied: what it is shaped by.
    pub fn shown_pixels(&self) -> [u32; 2] {
        image_orientation::shown(self.pixels, self.orientation)
    }
    /// Whether the canvas lies on a face itself, turned over or not (a decal), rather than on a
    /// plane offset, turned or passed through a point from one (#25562).
    pub fn on_face(&self) -> bool {
        let mut plane = &self.plane;
        while let PlaneRef::Flipped { base, .. } = plane {
            plane = base;
        }
        matches!(plane, PlaneRef::Face { .. })
    }
    pub fn height(&self) -> f64 {
        if let Some(h) = self.height {
            return h;
        }
        let [w, h] = self.shown_pixels();
        if w == 0 { self.width } else { self.width * f64::from(h) / f64::from(w) }
    }
    /// The four corners on the plane (plane coordinates): bottom-left, bottom-right, top-right,
    /// top-left of the image.
    pub fn corners(&self) -> [Vec2; 4] {
        let (hw, hh) = (self.width / 2.0, self.height() / 2.0);
        let (s, c) = self.angle.det_sin_cos();
        let rot = |x: f64, y: f64| self.center + Vec2::new(x * c - y * s, x * s + y * c);
        let f = if self.flip { -1.0 } else { 1.0 };
        [rot(-hw * f, -hh), rot(hw * f, -hh), rot(hw * f, hh), rot(-hw * f, hh)]
    }
    /// Corners on `plane` (in whatever frame the plane is given).
    pub fn world_corners(&self, plane: &Plane) -> [Vec3; 4] {
        self.corners().map(|p| plane.to_world(p))
    }
    /// The corners, in the order of [`Canvas::corners`], of the frame whose bottom edge runs from
    /// `bl` to `br` and whose top-left corner is `tl`; without `tl`, the frame is as high as the
    /// image's shape makes it, its top to the left of the bottom edge's direction. Mirrored left
    /// to right like the canvas. `None` for a frame with no area.
    pub fn frame_corners(&self, bl: Vec2, br: Vec2, tl: Option<Vec2>) -> Option<[Vec2; 4]> {
        let [pw, ph] = self.shown_pixels();
        let aspect = if pw == 0 { 1.0 } else { f64::from(ph) / f64::from(pw) };
        // The kernel's frame: both edges long enough and not along one line.
        let xy = |p: Vec2| [p.x, p.y];
        let [bl, br, tr, tl] = solidcraft_kernel::affine::rect_of_aspect(xy(bl), xy(br), tl.map(xy), aspect)?.map(|[x, y]| Vec2::new(x, y));
        Some(if self.flip { [br, bl, tl, tr] } else { [bl, br, tr, tl] })
    }
    /// The image file.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }
}

impl crate::Document {
    /// A canvas's plane in its own component's frame: resolved without applying any occurrence
    /// transform, so each placement of that component can place it at its own world transform.
    /// Face attachments follow the current face in the same frame as attached sketches.
    pub fn canvas_plane_local(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        c: &Canvas,
        state: &crate::ModelState,
    ) -> crate::Result<Plane> {
        if let Some(anchor) = crate::face_anchor::plane_face_anchor(&c.plane) {
            // These wrappers need only the resolved face, so avoid copying the model every frame.
            let mut base = &c.plane;
            while let PlaneRef::Offset { base: next, .. }
            | PlaneRef::Flipped { base: next, .. }
            | PlaneRef::AtAngle { base: next, line: None, pivot: None, .. } = base
            {
                base = next;
            }
            let framed = if matches!(base, PlaneRef::Face { .. }) {
                std::borrow::Cow::Borrowed(state)
            } else {
                crate::state_in_face_anchor_frame(self, state, anchor, c.component)?
            };
            self.resolve_attached_plane(vals, &c.plane, c.component, state, &framed)
        } else {
            self.resolve_plane_in(vals, &c.plane, 0, c.component, Some(state))
        }
    }

    /// A canvas's plane in the world: resolved in its component's frame, then placed where the
    /// component's first occurrence puts it. Use the evaluated state so planes built from sketch
    /// points, paths or other model geometry resolve as they do when the canvas is inserted.
    /// Face attachments follow the current face in the same frame as attached sketches.
    pub fn canvas_plane(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        c: &Canvas,
        state: &crate::ModelState,
    ) -> crate::Result<Plane> {
        let p = self.canvas_plane_local(vals, c, state)?;
        let m = self.component_transform(c.component);
        if crate::is_identity(&m) {
            return Ok(p);
        }
        Ok(Plane::new(crate::apply_point(&m, p.origin), crate::apply_vector(&m, p.x), crate::apply_vector(&m, p.y)).unwrap_or(p))
    }

    /// Point the canvases on the faces of body `old` (as it is in `state`) at its new name. A piece
    /// split off the body may have taken the face with it ([`Document::anchored_body`]). A piece a
    /// join split off is named after the body, so its canvas is renamed too; a piece another
    /// feature made (a cut's) keeps its name, and its canvas stays as it was.
    pub fn rename_canvas_body(&mut self, old: &str, new: &str, state: &crate::ModelState) {
        self.rename_canvas_bodies_slice(&[(old, new)], state);
    }

    /// Simultaneous batch variant of [`Document::rename_canvas_body`] (safe for chains and cycles).
    pub fn rename_canvas_bodies_batch(&mut self, pairs: &[(String, String)], state: &crate::ModelState) {
        if self.canvases.is_empty() || pairs.is_empty() {
            return;
        }
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(old, new)| (old.as_str(), new.as_str())).collect();
        self.rename_canvas_bodies_slice(&refs, state);
    }

    fn rename_canvas_bodies_slice(&mut self, pairs: &[(&str, &str)], state: &crate::ModelState) {
        if self.canvases.is_empty() || pairs.is_empty() {
            return;
        }
        let renames: std::collections::HashMap<&str, &str> = pairs.iter().copied().collect();
        let renamed: Vec<Option<PlaneRef>> = self
            .canvases
            .iter()
            .map(|c| {
                let anchor = crate::face_anchor::plane_face_anchor(&c.plane)?;
                let old = anchor.target.body.as_str();
                let &new = renames.get(old)?;
                let own = state.body(old)?;
                let plane = crate::clipboard::renamed_face_plane(&c.plane, old, new)?;
                self.anchored_body(state, &anchor.target).is_some_and(|body| body.feature == own.feature).then_some(plane)
            })
            .collect();
        for (c, plane) in self.canvases.iter_mut().zip(renamed) {
            if let Some(plane) = plane {
                c.plane = plane;
            }
        }
    }

    /// The face canvas `c` is attached to, for a link that brings `c` into another design with the
    /// face's body. `None` for an image that is on no one exact face: on another plane, following a
    /// sketch, on a face an edit has cut in pieces, or on a plane that is more than the face
    /// turned over or offset.
    pub fn linked_canvas_face(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        c: &Canvas,
        state: &crate::ModelState,
    ) -> Option<LinkedCanvasFace> {
        // `plane` with each face and offset as it is now, in the design's coordinates.
        fn fixed(plane: &PlaneRef, depth: usize, resolve: &dyn Fn(&PlaneRef) -> Option<Plane>) -> Option<PlaneRef> {
            if depth > 64 {
                return None;
            }
            match plane {
                PlaneRef::Face { .. } => resolve(plane).map(|plane| PlaneRef::Custom { plane }),
                PlaneRef::Flipped { base, about_y } => {
                    Some(PlaneRef::Flipped { base: Box::new(fixed(base, depth + 1, resolve)?), about_y: *about_y })
                }
                // The other design's parameters stay there: the offset comes as its length.
                PlaneRef::Offset { base, .. } => {
                    let (from, to) = (resolve(base)?, resolve(plane)?);
                    let (n, xyz) = (from.normal(), |p: Vec3| [p.x, p.y, p.z]);
                    let distance = solidcraft_kernel::affine::distance_along(xyz(from.origin), [n.x, n.y, n.z], xyz(to.origin));
                    Some(PlaneRef::Offset { base: Box::new(fixed(base, depth + 1, resolve)?), distance: distance.to_string().into() })
                }
                _ => None,
            }
        }
        if c.anchor.is_some() {
            return None;
        }
        let mut root = &c.plane;
        while let PlaneRef::Flipped { base, .. } | PlaneRef::Offset { base, .. } = root {
            root = base;
        }
        let PlaneRef::Face { anchor: Some(anchor), at, plane: saved, .. } = root else { return None };
        let body = self.anchored_body(state, &anchor.target)?;
        let (faces, _) = self.attachment_face_indices(anchor, c.component, state, body, (saved, *at)).ok()?;
        let [face] = faces.as_slice() else { return None };
        let face = crate::naming::face_names(body).get(*face).filter(|name| !name.is_empty())?.clone();
        // Without the picture, which the plane does not depend on.
        let bare = Canvas { data: Default::default(), ..c.clone() };
        let resolve = |plane: &PlaneRef| self.canvas_plane(vals, &Canvas { plane: plane.clone(), ..bare.clone() }, state).ok();
        Some(LinkedCanvasFace { face, at: crate::apply_point(&self.component_transform(c.component), *at), plane: fixed(&c.plane, 0, &resolve)? })
    }

    /// Attach canvas `id`, which a link brought in on a fixed plane, to the face it is on in the
    /// linked design: the one `on` names on a body the link's Import `feature` made. The image is
    /// then part of the body's look here as it is there: it goes when the body does, and follows
    /// the face. Returns whether it was attached; an image whose face is not there exactly once
    /// stays as it is.
    pub fn attach_linked_canvas(&mut self, id: ObjectId, on: &LinkedCanvasFace, feature: u64, state: &crate::ModelState) -> bool {
        let Some(c) = self.canvases.iter().find(|c| c.id == id) else { return false };
        let author = c.component;
        let author_path = self.first_path(author);
        let mut plane = on.plane.clone();
        let mut root = &mut plane;
        while let PlaneRef::Flipped { base, .. } | PlaneRef::Offset { base, .. } = root {
            root = base;
        }
        let PlaneRef::Custom { plane: picked } = root else { return false };
        let picked = *picked;
        let name = format!("F{feature}:{}", crate::lineage::link_role(feature, &on.face, 0));
        // Two bodies of the design can have a face of one name (a body cut in two): only a face in
        // the image's plane that holds its pick is the one.
        let mut found = Vec::new();
        for body in state.bodies.iter().filter(|body| body.feature == feature) {
            let owner = self.model_body_component(body);
            let path = if owner == author { author_path.clone() } else { self.first_path(owner) };
            for (face, _) in crate::naming::face_names(body).iter().enumerate().filter(|(_, n)| **n == name) {
                if crate::merged_side_names::target_on_a_line(self, state, body, face).is_err() {
                    continue;
                }
                let Ok(mut anchor) = self.capture_face_anchor(body, face, &picked, &path, author, &author_path) else { continue };
                Self::hold_to_bend(&mut anchor, state, body, face);
                let at = anchor.source_to_author(self, author, body).ok().and_then(|m| crate::mat_inverse(&m)).map(|m| crate::apply_point(&m, on.at));
                let holds = at.is_some_and(|at| body.body.point_lies_on_face(face, at, 1e-6).ok().flatten().is_some());
                found.push((anchor, holds));
            }
        }
        if found.len() > 1 {
            found.retain(|(_, holds)| *holds);
        }
        if found.len() != 1 {
            return false;
        }
        let Some((anchor, _)) = found.pop() else { return false };
        *root = PlaneRef::Face { plane: picked, at: on.at, name: Some(name), anchor: Some(Box::new(anchor)), centred: false };
        let Some(c) = self.canvases.iter_mut().find(|c| c.id == id) else { return false };
        c.plane = plane;
        true
    }

    /// Whether `c` follows a sketch the timeline is rolled back past (#24326): the canvas takes
    /// its place in history from that sketch, so it is not shown until the sketch is.
    pub fn canvas_rolled_back(&self, c: &Canvas) -> bool {
        let (Some(anchor), Some(marker)) = (&c.anchor, self.marker) else { return false };
        self.feature_index(anchor.sketch).is_some_and(|i| i >= marker)
    }

    /// The names of the canvases that take their size and place from a sketch of this design that
    /// `next`, the design after a change, no longer has (#24348).
    pub fn canvases_losing_sketch(&self, next: &crate::Document) -> Vec<String> {
        let follows_lost = |c: &&Canvas| c.anchor.as_ref().is_some_and(|a| self.feature(a.sketch).is_some() && next.feature(a.sketch).is_none());
        next.canvases.iter().filter(follows_lost).map(|c| c.name.clone()).collect()
    }

    /// [`Self::canvases_losing_sketch`] for deleting `features` one after another, as
    /// `timeline.delete` does: a sketch that only several of them use goes with the last one, so
    /// the canvas that follows it shows in none of the checks of one feature.
    pub fn canvases_lost_by_deleting(&self, features: &[u64]) -> Vec<String> {
        if self.canvases.iter().all(|c| c.anchor.is_none()) {
            return Vec::new();
        }
        let mut next = self.clone();
        for id in features {
            // One an earlier delete took with it is gone already.
            let _ = next.delete_feature(*id);
        }
        self.canvases_losing_sketch(&next)
    }

    /// The face canvas `c` is placed on (its plane is the face, turned over or not), with the
    /// map from that body's own coordinates into `c`'s component frame: the face found as the
    /// plane resolves it, by its exact attachment ([`Document::anchored_face_indices`], every
    /// piece of it) or, on an older design, by its name at the picked point. `None` for a canvas
    /// on any other plane, or when the face is gone.
    pub fn canvas_face<'a>(&self, c: &Canvas, state: &'a crate::ModelState) -> Option<(&'a crate::ModelBody, Vec<usize>, crate::Mat)> {
        if !c.on_face() {
            return None;
        }
        let mut plane = &c.plane;
        while let PlaneRef::Flipped { base, .. } = plane {
            plane = base;
        }
        match plane {
            PlaneRef::Face { anchor: Some(anchor), plane: saved, at, .. } => {
                let body = self.anchored_body(state, &anchor.target)?;
                let (faces, _) = self.attachment_face_indices(anchor, c.component, state, body, (saved, *at)).ok()?;
                let to_canvas = anchor.source_to_author(self, c.component, body).ok()?;
                Some((body, faces, to_canvas))
            }
            PlaneRef::Face { at, name: Some(name), anchor: None, .. } => {
                let hit = crate::naming::locate_face(state, name, *at)?;
                Some((state.bodies.get(hit.body)?, vec![hit.face], crate::IDENTITY))
            }
            _ => None,
        }
    }

    /// The part of canvas `c` its face shows (#25562), for a canvas placed on a face (a decal):
    /// the face's exact region within the image, so that a hole cut after the image, or the
    /// face's own edge, leaves the image out there. Filled with triangles whose corners are
    /// image coordinates `[s, t]`: 0 to 1 from the bottom-left corner, along the bottom edge and
    /// up the left edge, as [`Document::canvas_local_corners`] gives the corners. Empty when the
    /// face does not reach the image. `None` for a canvas on any other plane, a face of a mesh
    /// body, or a face whose edges cannot be read: then the whole image shows, as on a plane.
    pub fn canvas_face_cover(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        c: &Canvas,
        state: &crate::ModelState,
    ) -> Option<Vec<[[f64; 2]; 3]>> {
        let (body, faces, to_canvas) = self.canvas_face(c, state)?;
        if body.body.is_mesh() || faces.is_empty() {
            return None;
        }
        let plane = self.canvas_plane_local(vals, c, state).ok()?;
        // A canvas following a sketch of another component is placed in that one's frame.
        let (owner, corners) = self.canvas_local_corners(vals, c, state).ok()?;
        if owner != c.component {
            return None;
        }
        // The face is read in the canvas's plane, carried into the body's own coordinates.
        let in_body = crate::map_plane(&solidcraft_kernel::affine::inverse(&to_canvas).ok()?, &plane)?;
        let size = body.body.size();
        let (tol, sag) = ((size * 1e-6).max(1e-6), (size * 1e-4).max(1e-4));
        let q = solidcraft_feature_sheet_metal::Query::of(&body.body);
        let mut face = Vec::with_capacity(faces.len());
        for f in faces {
            let (_, out) = crate::sheet_surface_convert::planar_face(&body.body, &q, f, tol)?;
            face.push(crate::sheet_surface_convert::face_region(&body.body, &q, &in_body, out, f, tol)?);
        }
        let on_plane = corners.map(|p| plane.to_local(p));
        let [bl, br, _, tl] = on_plane;
        let image = cad_values::Region2 { outer: cad_values::Loop2::polygon(&on_plane).ccw(), holes: Vec::new() };
        let shown = solidcraft_kernel::planar_regions_boolean(&face, &[image], solidcraft_kernel::BoolOp::Intersect, tol).ok()?;
        // Plane coordinates to image coordinates: the inverse of the map taking (s, t) to
        // bl + s (br - bl) + t (tl - bl).
        let frame = [[br.x - bl.x, br.y - bl.y, 0.0, 0.0], [tl.x - bl.x, tl.y - bl.y, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [bl.x, bl.y, 0.0, 1.0]];
        let to_image = solidcraft_kernel::affine::inverse(&frame).ok()?;
        let mut cover = Vec::new();
        for region in &shown {
            let loops: Vec<Vec<[f64; 2]>> = region.loops().map(|l| l.polyline(sag).into_iter().map(|p| [p.x, p.y]).collect()).collect();
            let (points, fill) = solidcraft_kernel::tessellate::triangulate_planar(&loops).ok()?;
            let st = |i: u32| {
                let [x, y] = *points.get(i as usize)?;
                let [s, t, _] = solidcraft_kernel::affine::apply_point(&to_image, [x, y, 0.0]);
                Some([s, t])
            };
            for [i, j, k] in fill {
                cover.push([st(i)?, st(j)?, st(k)?]);
            }
        }
        Some(cover)
    }

    /// A canvas's owner component and four corners in that component's frame (bottom-left,
    /// bottom-right, top-right and top-left), ready to be placed at each occurrence of that
    /// component. An anchored canvas follows its sketch's solved points in the sketch's component
    /// frame; while they give no frame (the sketch or a point is gone), its own centre, width
    /// and angle place it in `c.component`'s frame.
    pub fn canvas_local_corners(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        c: &Canvas,
        state: &crate::ModelState,
    ) -> crate::Result<(u64, [Vec3; 4])> {
        if let Some(anchor) = &c.anchor
            && let Ok(corners) = self.canvas_anchor_frame(c, anchor, state)
            && let Some(ss) = state.sketch(anchor.sketch)
        {
            let owner = self.feature(anchor.sketch).map_or(c.component, |f| f.component);
            return Ok((owner, corners.map(|p| ss.plane.to_world(p))));
        }
        let plane = self.canvas_plane_local(vals, c, state)?;
        Ok((c.component, c.world_corners(&plane)))
    }

    /// A canvas's corners in the world at its component's first occurrence: the bottom-left,
    /// bottom-right, top-right and top-left of the image. An anchored canvas follows its sketch's
    /// solved points; while they give no frame (the sketch or a point is gone), its own centre,
    /// width and angle place it.
    pub fn canvas_corners(
        &self,
        vals: &std::collections::BTreeMap<String, crate::expr::Value>,
        c: &Canvas,
        state: &crate::ModelState,
    ) -> crate::Result<[Vec3; 4]> {
        if let Some(anchor) = &c.anchor
            && let Ok(corners) = self.canvas_anchor_corners(c, anchor, state)
        {
            return Ok(corners);
        }
        let plane = self.canvas_plane(vals, c, state)?;
        Ok(c.world_corners(&plane))
    }

    /// The world corners `anchor` gives `c` (as [`Document::canvas_corners`] orders them), or why
    /// it gives none.
    pub fn canvas_anchor_corners(&self, c: &Canvas, anchor: &CanvasAnchor, state: &crate::ModelState) -> crate::Result<[Vec3; 4]> {
        let corners = self.canvas_anchor_frame(c, anchor, state)?;
        let ss = state.sketch(anchor.sketch).ok_or_else(|| crate::DocError::Invalid(format!("sketch {} is not there", anchor.sketch)))?;
        // The sketch's points are in its component's frame; the world is where that component's
        // occurrence puts it, as for the canvas's own plane.
        let m = self.component_transform(self.feature(anchor.sketch).map_or(c.component, |f| f.component));
        let placed = |p: Vec2| {
            let w = ss.plane.to_world(p);
            if crate::is_identity(&m) { w } else { crate::apply_point(&m, w) }
        };
        Ok(corners.map(placed))
    }

    /// The corners `anchor` gives `c` (as [`Document::canvas_corners`] orders them) in the
    /// coordinates of the anchor's sketch, or why it gives none.
    pub fn canvas_anchor_frame(&self, c: &Canvas, anchor: &CanvasAnchor, state: &crate::ModelState) -> crate::Result<[Vec2; 4]> {
        let invalid = |m: String| crate::DocError::Invalid(m);
        let ss = state.sketch(anchor.sketch).ok_or_else(|| invalid(format!("{} follows sketch {}, which is not there", c.name, anchor.sketch)))?;
        let point = |id: &str| {
            ss.sketch.points.iter().find(|p| p.id == id).map(|p| p.pos).ok_or_else(|| invalid(format!("sketch `{}` has no point `{id}`", ss.name)))
        };
        let (bl, br) = (point(&anchor.bottom_left)?, point(&anchor.bottom_right)?);
        let tl = anchor.top_left.as_deref().map(point).transpose()?;
        c.frame_corners(bl, br, tl).ok_or_else(|| {
            invalid(format!(
                "the corners {} follows in sketch `{}` make a frame with no area: its points coincide or lie on one line",
                c.name, ss.name
            ))
        })
    }
}

/// Image kind and pixel size from the file header (PNG or JPEG), as the file stores them: before its
/// EXIF orientation ([`image_orientation`], which reads the header).
pub fn image_info(b: &[u8]) -> Option<(&'static str, [u32; 2])> {
    image_orientation::header(b).map(|header| (header.format, header.stored))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                out.push(char::from(B64[((n >> (18 - 6 * k)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip_and_headers() {
        for n in 0..10 {
            let b: Vec<u8> = (0..n).map(|i| (i * 37) as u8).collect();
            assert_eq!(base64_decode(&base64_encode(&b)).unwrap(), b);
        }
        assert_eq!(base64_encode(b"Man"), "TWFu");
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(640u32.to_be_bytes());
        png.extend(480u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0]);
        assert_eq!(image_info(&png), Some(("png", [640, 480])));
        let jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xC0, 0, 11, 8, 0, 100, 0, 200, 3, 0, 0, 0];
        assert_eq!(image_info(&jpg), Some(("jpeg", [200, 100])));
        assert_eq!(image_info(b"nope"), None);
    }

    fn canvas(pixels: [u32; 2], flip: bool) -> Canvas {
        Canvas {
            id: ObjectId::numbered(1),
            name: "Decal1".into(),
            format: "png".into(),
            data: b"bytes".into(),
            pixels,
            orientation: 1,
            plane: PlaneRef::Origin { name: "XY".into() },
            center: Vec2::new(0.0, 0.0),
            width: 10.0,
            height: None,
            angle: 0.0,
            opacity: 1.0,
            flip,
            visible: true,
            locked: false,
            whole: false,
            component: 0,
            anchor: None,
        }
    }

    /// A frame from its bottom edge takes its height from the image (2:1 here), its top to the
    /// left of the edge's direction; a top-left corner given stretches it; mirroring swaps the
    /// image's left and right.
    #[test]
    fn a_frame_follows_its_bottom_edge_and_the_image_shape_or_its_top_corner() {
        let (bl, br) = (Vec2::new(10.0, 5.0), Vec2::new(10.0, 25.0));
        // Edge 20 mm along +y: "up" is -x, half as high as wide for a 200 x 100 image.
        assert_eq!(canvas([200, 100], false).frame_corners(bl, br, None), Some([bl, br, Vec2::new(0.0, 25.0), Vec2::new(0.0, 5.0)]));
        let tl = Vec2::new(-30.0, 5.0);
        assert_eq!(canvas([200, 100], false).frame_corners(bl, br, Some(tl)), Some([bl, br, Vec2::new(-30.0, 25.0), tl]));
        assert_eq!(
            canvas([200, 100], true).frame_corners(bl, br, Some(tl)),
            Some([br, bl, tl, Vec2::new(-30.0, 25.0)]),
            "mirrored: the image's bottom-left is the frame's bottom-right"
        );
        // No area: coincident bottom corners, or a top corner on the bottom edge's line.
        assert_eq!(canvas([200, 100], false).frame_corners(bl, bl, None), None);
        assert_eq!(canvas([200, 100], false).frame_corners(bl, br, Some(Vec2::new(10.0, 40.0))), None);
        assert_eq!(canvas([200, 100], false).frame_corners(bl, Vec2::new(f64::NAN, 0.0), None), None);
    }
}
