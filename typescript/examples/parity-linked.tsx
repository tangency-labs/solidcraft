/** @jsxImportSource solidcraft */
import { defineParams, model } from "solidcraft";

export const params = defineParams({});

export default model(params, ({}) => (
  <assembly id="bench">
    <linkedDesign id="left" asset="mounts" name="Rails" translate={[0,0,0]} />
    <linkedDesign id="right" asset="mounts" name="Rails" translate={[100,0,0]} />
  </assembly>
));
