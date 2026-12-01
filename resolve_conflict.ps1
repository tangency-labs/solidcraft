$content = Get-Content "crates/kernel/src/body.rs" -Raw

$replacement = @"
    /// Whether the plane normals of two faces of this body are parallel (same or
    /// opposite direction). Returns `false` when either face is not planar or has no normal.
    pub fn face_normals_are_parallel(&self, face_a: usize, face_b: usize) -> Result<bool> {
        let form = self.ops_body().ok_or_else(|| KernelError::Invalid("body has no solidcore ops representation".into()))?;
        let (body, order) = &*form;
        body.face_normals_are_parallel(order, face_a, face_b).map_err(|e| KernelError::Failed(e.to_string()))
    }

    /// Whether face `index` is the current output of an `OffsetFace` feature whose recorded
    /// pick point is `pick_point` and whose offset distance is `distance` (in the same units).
    /// Verifies that the pick point lies at the expected signed distance from the face's current
    /// plane (matching `-distance` to catch a normal flip), projects inside the face's 2D
    /// bounds (bounding circle from area/centroid). All geometry is computed in solidcore;
    /// the app/kernel holds no geometry. Returns `Ok(false)` when the face is not planar,
    /// not the offset's output, or the body has no solidcore-ops representation.
    pub fn is_offset_face_output(&self, index: usize, pick_point: solidcore_record::Vec3, distance: f64, tolerance: f64) -> Result<bool> {
        let form = self.ops_body().ok_or_else(|| KernelError::Failed("no ops body".to_string()))?;
        let (ops, order) = &*form;
        ops.is_offset_face_output(order, index, [pick_point.x, pick_point.y, pick_point.z], distance, tolerance)
            .map_err(|e| KernelError::Failed(e.to_string()))
    }

    /// For each edge of `self`, the faces it bounds (each once) and its exact polyline points.
    pub fn edge_faces_and_points(&self) -> Vec<(Vec<u32>, Vec<Vec3>)> {
        if self.is_mesh() {
            return Vec::new();
        }
        let chord = (self.size() * 1e-3).max(1e-4);
        // A body another kernel holds: the faces by the topology it gives, the points on the
        // exact curves it gives ([`Body::edge_exact`]).
        if let RecordCell::Held(cell) = &self.record
            && let Some(held) = cell.topology()
        {
            let topology = crate::topology::BodyTopology::Held(held);
            return (0..held.edges.len())
                .map(|e| {
                    let fs: Vec<u32> = topology.edge_faces(e).into_iter().filter_map(|f| u32::try_from(f).ok()).collect();
                    let pts = self.edge_exact(e).and_then(|x| edge_points(&edge_of_exact(x), chord).ok()).unwrap_or_default();
                    (fs, pts)
                })
                .collect();
        }
        self.record
            .edges
            .iter()
            .map(|e| {
                // Each face once: a seam bounds its one face from both sides.
                let fs: Vec<u32> = crate::history::faces_of(e).into_iter().map(|f| f as u32).collect();
                let pts = edge_points(e, chord).unwrap_or_default();
                (fs, pts)
            })
            .collect();
    }
"@

$pattern = '(?s)<<<<<<< HEAD.*?=======.*?>>>>>>> upstream/main'

$newContent = $content -replace $pattern, $replacement

Set-Content "crates/kernel/src/body.rs" -Value $newContent -Encoding UTF8