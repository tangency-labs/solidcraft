//! A relief on a mesh body: it has triangles rather than faces, so the image is laid along the
//! direction it faces at the centre (as [`Mapping::Project`] lays it on a solid's face), onto the
//! patch of triangles round the centre that faces that way. Those triangles are cut finer where
//! the image has detail (each cut halves a triangle's longest side, and its neighbour's, so the
//! mesh stays closed and its triangles keep their shape), and their points then move by the
//! image's level under them: along that direction when projected, along the surface's own
//! normals when wrapped. The points the shape does not need are then taken out (`thin`), but none
//! of the body's own that the image did not raise. The patch's border points stay, so it still meets the rest of the body;
//! a relief's own mesh body takes another relief the same way.

use cad_geom::relief::patch::{self, FrameError, MeshFrame, Patch};
use cad_values::Vec3;
use solidcraft_kernel::Body;

use crate::border::Border;
use crate::picture::Picture;
use crate::{Laid, Mapping, Relief, ReliefError, Under, go_on, within};

#[cfg(test)]
pub(crate) use patch::CUT;

/// Where an image `width` wide lies on the mesh `positions`, `triangles` with its centre at the
/// point found for `anchor` and `facing`, turned by `angle` ([`patch::mesh_frame`]).
pub(crate) fn mesh_frame(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    anchor: Vec3,
    angle: f64,
    width: f64,
    facing: Option<Vec3>,
) -> Result<MeshFrame, ReliefError> {
    patch::mesh_frame(positions, triangles, anchor, angle, width, facing).map_err(|e| {
        ReliefError::Input(
            match e {
                FrameError::NoFacing => "no part of the mesh body faces the way the image did; pick its place again",
                FrameError::NoDirection => "the mesh has no direction at the image's centre; move it",
            }
            .into(),
        )
    })
}

/// Lays `image` on the mesh body `body` as `r` asks (see the module's comment), its steep walls'
/// triangles at most `finer` times finer than the resolution.
pub(crate) fn lay_on_mesh(body: &Body, image: &crate::Grey, r: &Relief, finer: f64) -> Result<Laid, ReliefError> {
    let Some((positions, triangles)) = body.triangle_mesh() else {
        return Err(ReliefError::Input("the body has no triangles".into()));
    };
    go_on()?;
    let frame = mesh_frame(positions, triangles, r.anchor, r.angle, r.width, r.facing)?;
    go_on()?;
    let (w, h) = (image.width() as f64, image.height() as f64);
    let picture = Picture::new(image, r, r.width, r.width * h / w, finer);

    let (bodys_own, bodys_triangles) = (positions.len(), triangles.len());
    let mut patch = Patch::new(positions, triangles, frame.start, frame.normal, r.mapping == Mapping::Wrap);
    // The patch's border: its sides to the rest of the body, whose points stay.
    let border = Border::new(&patch.rim(), r, finer, picture.has_detail(), |p| Some(picture.level(frame.image_xy(p))));
    // Cut the patch finer where the image asks it.
    if picture.has_detail() || !border.is_level() {
        let size_at = |p: Vec3| picture.size(frame.image_xy(p)).min(border.size(p));
        let checked = |count: usize| {
            within(count, bodys_triangles, r, true)?;
            go_on()
        };
        patch.refine(size_at, checked, || ReliefError::TooFine)?;
    }
    within(patch.triangle_count(), bodys_triangles, r, true)?;
    go_on()?;

    // The patch's points move; its border points (on a triangle outside it too) stay.
    let under = (patch.moving().into_iter().enumerate())
        .map(|(i, moves)| {
            if !moves {
                return None;
            }
            let way = match r.mapping {
                Mapping::Project => frame.normal,
                Mapping::Wrap => patch.normal(i)?,
            };
            Some(Under { way, level: picture.level(frame.image_xy(patch.point(i)?)) })
        })
        .collect();
    let (positions, triangles, region) = patch.into_parts();
    let part = region.iter().map(|&inside| u32::from(!inside)).collect();
    go_on()?;
    let shaded = body.triangle_corner_normals().filter(|n| !n.is_empty()).zip(body.triangle_mesh()).map(|(n, (_, t))| (t.to_vec(), n.to_vec()));
    let along = (r.mapping == Mapping::Project).then_some(frame.normal);
    Ok(Laid { positions, triangles, part, under, resolution: r.resolution, bodys_own, bodys_triangles, along, shaded })
}
