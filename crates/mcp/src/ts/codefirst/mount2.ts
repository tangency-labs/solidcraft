// Motor mount: a plate with a boss and bore, a bolt circle, four corner mounting holes and a pocket.
const L = param("L", 120);
const W = param("W", 80);
const T = param("T", 8);
const boss_d = param("boss_d", 30);
const boss_h = param("boss_h", 15);
const pcd = param("pcd", 50);
const n = param("n", 4, "none");

sketch.create({ plane: "XY", name: "BaseSketch" });
sketch.draw.dimensioned({ command: "sketch.rectangle.center", params: { center: [0, 0], corner: [60, 40] }, dimensions: { width: L, height: W } });
sketch.finish({});
solid.extrude({ name: "Plate", distance: T, body_name: "MotorMount" });

sketch.create({ plane: "XY", offset: T, name: "BossSketch" });
sketch.circle.center({ center: [0, 0], radius: "boss_d/2" });
sketch.finish({});
solid.extrude({ name: "Boss", distance: boss_h, operation: "join" });
solid.hole({ name: "Bore", position: [0, 0, "T + boss_h"], diameter: "16 mm" });

// The motor's bolt circle.
solid.hole({ name: "BoltHole", position: ["pcd/2", 0, "T"], clearance: "M5" });
solid.pattern.circular({ name: "BoltPattern", features: ["BoltHole"], axis: "Z", count: n });

// Corner mounting holes: one placed by a sketch, mirrored to the other three corners.
sketch.create({ plane: "XY", offset: T, name: "MountSketch" });
const p = sketch.point({ point: [50, 30] }).point;
sketch.dimension({ entities: ["origin", p], type: "horizontal", value: "50 mm" });
sketch.dimension({ entities: ["origin", p], type: "vertical", value: "30 mm" });
sketch.finish({});
solid.hole({ name: "MountHole", sketch: "MountSketch", clearance: "M6" });
solid.mirror({ name: "MountMirrorX", features: ["MountHole"], plane: "YZ" });
solid.mirror({ name: "MountMirrorY", features: ["MountHole", "MountMirrorX"], plane: "XZ" });

// A cable pocket in the top of the plate.
sketch.create({ plane: "XY", offset: T, name: "PocketSketch" });
sketch.rectangle.two_point({ p0: [-50, -15], p1: [-30, 15] });
sketch.finish({});
solid.extrude({ name: "Pocket", distance: "4 mm", operation: "cut", direction: "negative" });

// Picks by meaning, so they still hold when L, W, T or boss_h move the edges.
solid.fillet({ name: "PlateCorners", edges: edgesOf("Plate", { type: "line", axis: [0, 0, 1] }), radius: "8 mm" });
solid.fillet({ name: "PocketCorners", edges: edgesOf("Pocket", { type: "line", axis: [0, 0, 1] }), radius: "3 mm" });
solid.chamfer({ name: "BoreChamfer", edges: edgesOf("Bore", { type: "circle", furthest: [0, 0, 1] }), distance: "1 mm" });
