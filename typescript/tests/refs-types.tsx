/** @jsxImportSource solidcraft */
import { ref, useRef, Leg, Pelvis, defineComponent } from "solidcraft";
const frame = ref(Pelvis);
const arm = useRef(Leg);
const payload = defineComponent({ name:"Payload", box:{ corner:[0,0,0], length:30, width:20, height:1 },
  ports:{ latch:{ kind:"frame", point:[0,0,1], x:[1,0,0], z:[0,0,1] }, skin:{kind:"face"} } });
const load = ref(payload);
<revolute id="latch" parent={frame.rightMount} child={load.latch} />;
// @ts-expect-error the Leg descriptor has no ankle
<revolute id="bad" parent={frame.leftMount} child={arm.ankle} />;
// @ts-expect-error a body is not a frame
<revolute id="bad" parent={frame.body} child={arm.hip} />;
// @ts-expect-error a face is not a frame
<revolute id="bad" parent={frame.leftMount} child={load.skin} />;
// @ts-expect-error custom descriptors infer exact member names
<revolute id="bad" parent={frame.leftMount} child={load.hinge} />;
// @ts-expect-error endpoints require a frame, not the whole component
<revolute id="bad" parent={frame.leftMount} child={arm} />;
// @ts-expect-error a component binding requires a ref token
<component id="bad" ref={arm.hip} source={Leg} />;
