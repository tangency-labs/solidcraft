//! A design saved on a kernel route other than all solidcore records it in a top-level `kernel`
//! field (`docs/design/kernel-layer.md` §5): `route` (each operation not on solidcore by name, `*`
//! for the kernel asked first for the rest), `versions` (each kernel on the route with its
//! version) and `names` (per feature, `F<id>`, a digest of the face and edge names of the bodies
//! it made or changed). Builds we ship run all solidcore and never write it, so their designs keep
//! their bytes. Older designs need no transformation: no field means all solidcore. The last
//! release warns about the newer format, opens what it can read, and keeps the field it cannot
//! read when saving.
