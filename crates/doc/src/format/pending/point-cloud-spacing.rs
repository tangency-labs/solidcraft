//! A point cloud thinned to a least distance between its points saves it (`spacing`, mm), so
//! `pointcloud.reload` thins its file the same way again. Clouds saved before have none and are
//! thinned by count alone, as they were. The last release opens such a design with a warning about
//! its newer format number, shows the same points, and reloads the cloud by count.
