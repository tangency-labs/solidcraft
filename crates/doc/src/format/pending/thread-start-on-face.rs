//! A Thread saves `start_on_face: true` when its modelled groove starts round the axis on the y
//! axis of the frame the face's cylinder was built on (#16875), so the groove turns with the part:
//! threading a shaft and then turning it gives the same solid as turning it and then threading
//! it. Older designs need no transformation: their threads have no `start_on_face` and keep their
//! groove started where the thread's axis crossed with world X (world Y for an axis near X)
//! points, as they were made. The last release warns about the newer format, opens the design and
//! starts every modelled groove on the world axes.
