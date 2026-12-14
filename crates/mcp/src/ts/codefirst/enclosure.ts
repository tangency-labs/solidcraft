// Electronics enclosure: an open-top box with 2 mm walls, four PCB standoffs on the floor and a
// row of vent slots in the front wall. Helpers make a standoff and the vents; loops place them.
const L = param("L", 100); // outside length, along X
const W = param("W", 70); // outside width, along Y
const H = param("H", 35); // outside height
const wall = param("wall", 2);

box("Enclosure", { length: L, width: W, height: H, center: [0, 0, "H/2"], feature: "Block" });
solid.shell({ name: "Hollow", faces: [[0, 0, 35]], thickness: wall });

/** A PCB standoff: a 7 mm post 8 mm tall on the floor, with a pilot hole for a self-tapping screw. */
function standoff(name: string, x: number, y: number, pilot = 2.5) {
  solid.cylinder({ name, base: [x, y, "wall"], diameter: 7, height: 8, operation: "join" });
  solid.hole({ name: name + "Pilot", position: [x, y, "wall + 8 mm"], diameter: pilot, depth: 6 });
}

/** `count` vertical vent slots through the front wall (-Y), `pitch` apart, centred on it. */
function vents(count: number, pitch: number, slot = { width: 3, height: 15 }) {
  for (let k = 0; k < count; k++) {
    const x = (k - (count - 1) / 2) * pitch;
    solid.box({ name: `Vent${k + 1}`, operation: "cut", center: [x, -W.value / 2 + wall.value / 2, H.value / 2 + 2],
      length: slot.width, width: wall.value * 3, height: slot.height });
  }
}

// Standoffs 6 mm in from the inside of the walls, one at each corner.
const inset = 6;
const sx = L.value / 2 - wall.value - inset;
const sy = W.value / 2 - wall.value - inset;
const corners = [[1, 1], [-1, 1], [-1, -1], [1, -1]];
corners.forEach(([i, j], k) => standoff(`Standoff${k + 1}`, i * sx, j * sy));

vents(5, 8);
