//! A sketch started by 3D Sketch saves `no_plane_chosen: true` in its `view`: its 3D tools draw on
//! the frame plane facing the view. A sketch on a picked plane, with 3D turned on afterwards, has no
//! such field and draws on its plane. Older designs have none either, so all their sketches keep
//! drawing on their plane, as before, and nothing is rewritten. No geometry depends on it. The last
//! release warns about the newer format number, opens the design with every curve and keeps the rest.
