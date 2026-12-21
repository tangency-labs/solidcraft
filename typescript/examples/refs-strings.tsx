/** @jsxImportSource solidcraft */
import { defineParams, model, Pelvis, Leg } from "solidcraft";

export const params = defineParams({
  bend: { type: "number", default: 30, unit: "deg" },
});

export default model(params, ({ bend }) => (
  <assembly id="walker">
    <component id="pelvis" source={Pelvis} grounded />
    <component id="leftLeg" source={Leg} />
    <revolute id="leftHip" parent="pelvis.leftMount" child="leftLeg.hip" angle={bend} />
  </assembly>
));
