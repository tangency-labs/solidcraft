//! A curve projected onto a face (`LinkSource::OnSurface`) can be projected along the face's own
//! normal (#34067): `direction: "face_normal"`, each point of the curve going to its foot on the
//! face's surface. Its source may now also be a 3D curve of a sketch (a wire id in `curve`),
//! which saves as before. Older designs need no transformation: a projection without the value
//! saves as before, along the sketch's normal or the curve's sketch's. The last release opens a
//! design saved by this build with a warning about its newer format number; it cannot read
//! `face_normal`, and a projection from a 3D curve no longer resolves there (it reports the curve
//! as gone).
