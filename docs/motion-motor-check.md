# Motors and their supply against a motion run

`motion.motor_check` runs the simulation of `motion.simulate` and checks whether the motors on its
joints, and the supply they share, can deliver what the run asks for: the current and voltage each
instant takes, where that first falls short, the losses and the energy fed back. The run is not
changed and the design does not move.

```json
{"command":"motion.motor_check","params":{
  "simulation":{"duration":2,"output_interval":0.002,
                "drives":[{"joint":"Hinge","profile":{"type":"harmonic","amplitude":30,"frequency":1}}]},
  "axes":[{"joint":"Hinge",
           "motor":{"name":"M1","torque_constant":0.1,"back_emf_constant":0.1,"resistance":2,
                    "rotor_inertia":10,"peak_current":8,"continuous_current":3},
           "load_includes_rotor_inertia":false,
           "transmission":{"ratio":5,"efficiency":0.9},
           "converter":{"max_duty":0.95,"efficiency":0.92,"standing_loss":0.5}}],
  "supply":{"voltage":24,"peak_current":10,"continuous_current":5,"accepts_regeneration":false},
  "duty_period":4,
  "output_path":"hinge-motor.csv"}}
```

`simulation` takes the inputs of `motion.simulate` (`output_path`, `summary_only` and
`include_reactions` are refused there). A run whose joints come apart is refused: its loads are not
real ones.

## What the motor has to deliver

Effort and rate are read from the same joint value at the same instants, so their product is the
power put into the mechanism; it is negative while the mechanism drives the motor. The effort is
what the run's drive on the value takes, or, without a drive, the effort of the run's motors on it
(`source` chooses). Motors on a driven value are loads the drive works against.

The motor's shaft turns `ratio` times as fast as the joint (a length: one turn per `lead` mm),
backwards with `reversed`. A transmission of efficiency `η` costs the motor `T / (ratio · η)` while
it drives, and at rest, and leaves `T · η / ratio` to hold while the mechanism drives it.

`rotor_inertia` needs `load_includes_rotor_inertia`: when the run's parts don't include the rotor,
`J · α` of the shaft is added. `α` is the drive profile's own acceleration; for a run driven by
motors it is taken from the speeds at neighbouring instants.

## The motor

Steady-state brushed DC, inductance left out, with `ω` and `T` at the shaft:

```
I = T / Kt        V = R·I + Ke·ω        copper loss = R·I²
```

An instant is infeasible when `|V|` is above `max_duty · supply voltage`, or `|I|` above
`peak_current`. The torque there is, in the direction asked for, is `Kt` times the smaller of
`peak_current` and `(max_duty · U ∓ Ke·ω) / R`. With Kt = 0.1 N·m/A, Ke = 0.1 V·s/rad and R = 2 Ω,
0.4 N·m at 100 rad/s take 4 A and 18 V; from 12 V there is 1 A, which makes 0.1 N·m, 10 W at the
shaft and 2 W in the winding.

Turned faster than its voltage holds, a motor carries at least a braking current: at 200 rad/s from
12 V, 4 A to 16 A. Where no current in the direction asked for keeps both limits (0.1 N·m of braking
there with a peak current of 1 A), `available_current_a` and `available_torque_nm` are null, their
CSV columns empty, and a warning says from when to when.

Kt and Ke are the same number in these units. Data sheets often give Ke in V per 1000 rpm: divide by
104.72. The check warns when the two are more than 1 % apart.

## The supply

The converter takes `P / η` for the electrical power `P` it gives the motor and passes `P · η` on
when `P` is negative, and takes its standing loss at all times. The axes add up at each instant,
so what one feeds back another uses first. What is left over goes into the supply when
`accepts_regeneration` is true, and is reported as rejected otherwise. The supply's voltage is held
at any load.

## Limits and the duty period

- `infeasible`: stretches past the voltage or a peak current. The motion can't be had as asked.
  What would really happen needs a new run with the torque there is.
- `overloads`: stretches past a continuous current. They are allowed for a while.
- `within_continuous`: the RMS current over the duty period against the continuous one, because the
  heat goes with its square. After the run the motors are off until the period ends.

A stretch starts and ends where the straight line between two instants passes the limit;
`first_sample` and `last_sample` count the run's instants from 0. Peaks between two instants are
missed: choose an `output_interval` well below the shortest pulse.

`heat` gives a thermal analysis what it needs: the motor and its part, the duty period, and the
winding's loss. Its loss in W over time is in `axes[].samples[].copper_loss_w`, which the reply has
only with `include_samples: true`; a file written with `output_path` always has it. At a stall that
loss is there with no shaft power at all.

`assumptions` lists what was taken as ideal, `unchecked` the checks that need an input that was not
given. A number the check can't do without is an error that names every one missing.

## CSV

One row per instant and motor, the instants of one motor together, the supply's last:

```
time_s,motor,joint_effort,joint_velocity,speed_rad_s,torque_nm,available_torque_nm,current_a,available_current_a,voltage_v,mechanical_power_w,copper_loss_w,converter_loss_w,supply_power_w,rejected_w
```

`joint_effort` and `joint_velocity` are N·m and deg/s for an angle, N and mm/s for a length. The
rows of the supply have `supply` as their motor and leave a motor's own columns empty; its current
is negative while it takes power back.

Every motor needs a name of its own, and none can be called `supply`. A motor without a
`motor.name` has its joint's, so two axes on one joint need names.
