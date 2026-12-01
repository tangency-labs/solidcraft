# Read upstream file
$upstream = Get-Content "body_upstream.rs" -Raw

# My two functions to insert
$myFunctions = @"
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

"@

# Find the position of the first occurrence of edge_faces_and_points
$searchString = "/// For each edge of `self`, the faces it bounds"
$index = $upstream.IndexOf($searchString)

if ($index -ge 0) {
    # Insert before this position
    $merged = $upstream.Substring(0, $index) + $myFunctions + $upstream.Substring($index)
    Set-Content "crates/kernel/src/body.rs" -Value $merged -Encoding UTF8
    Write-Host "Inserted at position $index"
} else {
    Write-Host "Search string not found!"
}