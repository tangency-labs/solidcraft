//! A Thread saves `start_on_face: true` when its modelled groove starts on the frame the face's
//! cylinder was built on (#16875), on the side of a Cylinder or of an extruded sketch circle: round
//! the axis on its y axis, and along the axis at the end its
//! own axis starts from. So the groove turns with the part: threading a shaft and then turning it
//! gives the same solid as turning it and then threading it, end over end too. Older designs need
//! no transformation: their threads have no `start_on_face` and keep their groove started where
//! the thread's axis crossed with world X (world Y for an axis near X) points, as they were made.
//! The last release warns about the newer format, opens the design and starts every modelled
//! groove on the world axes.
