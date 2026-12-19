/** @jsxImportSource solidcraft */
import { defineParams, model, ref, Pelvis, Leg } from "solidcraft";

export const params = defineParams({
  bend: { type: "number", default: 30, unit: "deg" },
});

const pelvis = ref(Pelvis);
const leftLeg = ref(Leg);

export default model(params, ({ bend }) => (
  <assembly id="walker">
    <component id="pelvis" ref={pelvis} source={Pelvis} grounded />
    <component id="leftLeg" ref={leftLeg} source={Leg} />
    <revolute id="leftHip" parent={pelvis.leftMount} child={leftLeg.hip} angle={bend} />
  </assembly>
));
