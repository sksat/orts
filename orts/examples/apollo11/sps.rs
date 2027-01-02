//! The burns of the service propulsion engine, with the spacecraft's attitude.
//!
//! The engine pushes along the spacecraft, and swivels in its gimbals to steer
//! it. So the direction of the thrust follows from the attitude, and the
//! attitude from the torque of the thrust about the centre of mass, which moves
//! as the propellant burns. The guidance turns the spacecraft to where velocity
//! is still to be gained, as the flight's did.
//!
//! Body axes are the spacecraft's: x forward, y to the crew's right, z down to
//! their feet. Positions are from where the gimbal axes cross.

use arika::frame::Gcrs;
use nalgebra::{Matrix3, UnitQuaternion, Vector2, Vector3};
use orts::attitude::{AttitudeState, CoupledGravityGradient};
use orts::orbital::gravity::PointMass;
use orts::plugin::command::ThrusterCommand;
use orts::spacecraft::{
    G0, MassProperties, MassPropertiesTable, PropellantPool, SpacecraftDynamics, SpacecraftState,
    ThrusterAssembly, ThrusterAssemblyCore, ThrusterSpec,
};
use utsuroi::{Integrator, Rk4};

use crate::flight::{Motion, Profile, Track, forces, output_interval};
use crate::frames::{Craft, ephemeris_epoch};
use crate::nasa::{MassRow, Sps, sps};

/// How the autopilot answers an attitude error: the natural frequency [rad/s]
/// and damping ratio of the turn, and the rate [1/s] at which the gimbals' trim
/// takes up a torque that stays.
///
/// The flight's gains are not reproduced. These were set before the first
/// comparison, slower with the lunar module in front, and the numbers compared
/// are those that are left once the engine has settled.
struct Autopilot {
    frequency: f64,
    trim_rate: f64,
    /// Interval between two commands [s].
    period: f64,
}

const DAMPING: f64 = 0.7;
const DOCKED: Autopilot = Autopilot {
    frequency: 0.5,
    trim_rate: 0.1,
    period: 0.08,
};
const ALONE: Autopilot = Autopilot {
    frequency: 1.0,
    trim_rate: 0.2,
    period: 0.04,
};

/// Interval between two looks of the guidance at the velocity to be gained [s].
const GUIDANCE_PERIOD: f64 = 2.0;
/// Turning rate [rad/s] per radian between the thrust and that velocity.
const STEERING_GAIN: f64 = 0.1;
/// What is still to be gained points nowhere at the end, so the guidance stops
/// steering this long before [s].
const STEERING_ENDS: f64 = 4.0;
/// By this long after ignition the start is over [s].
pub const SETTLED: f64 = 10.0;

/// What a burn did besides moving the spacecraft.
#[derive(Debug, Clone)]
pub struct Firing {
    pub craft: Craft,
    /// From body axes to GCRS, at ignition.
    pub attitude: UnitQuaternion<f64>,
    /// Velocity change by the thrust [km/s], in GCRS axes.
    pub delta_v: Vector3<f64>,
    /// Times from ignition [s], and the pitch and yaw that the crew's indicator
    /// shows for the engine from then on [deg].
    gimbal: Vec<(f64, [f64; 2])>,
    /// About once a second.
    pub motion: Motion,
}

impl Firing {
    /// Pitch and yaw of the engine `t` seconds after ignition, or at cut-off if
    /// that is earlier.
    pub fn gimbal_at(&self, t: f64) -> [f64; 2] {
        let after = self.gimbal.partition_point(|(start, _)| *start <= t);
        self.gimbal[after.max(1) - 1].1
    }
}

/// Slopes of the thrust against the x axis, towards y and z.
type Slopes = Vector2<f64>;

fn slopes(along: &Vector3<f64>) -> Slopes {
    Vector2::new(along.y / along.x, along.z / along.x)
}

/// What the crew's indicator shows with the thrust along `slopes` [deg]: pitch
/// and yaw from the angles that the engine is mounted at.
pub fn indicated(slopes: &Slopes) -> [f64; 2] {
    [
        -slopes.y.atan().to_degrees() - sps::MOUNTED_PITCH,
        slopes.x.atan().to_degrees() - sps::MOUNTED_YAW,
    ]
}

/// Where the actuators, told to go to the slopes `to`, are after `time` [s].
fn reach(from: &Slopes, to: &Slopes, time: f64) -> Slopes {
    let largest_step = sps::GIMBAL_RATE * time;
    let limit = sps::GIMBAL_LIMIT.to_radians();
    let mounted = Vector2::new(sps::MOUNTED_YAW, -sps::MOUNTED_PITCH).map(f64::to_radians);
    let [from, to] = [from, to].map(|slopes| slopes.map(f64::atan));
    let step = (to - from).map(|step| step.clamp(-largest_step, largest_step));
    let angle = (from + step - mounted).map(|angle| angle.clamp(-limit, limit)) + mounted;
    angle.map(f64::tan)
}

/// From the units and the axes of the mission report.
pub fn mass_properties(row: &MassRow) -> (f64, MassProperties) {
    let [x, y, z] = row.center_of_mass;
    let [xx, yy, zz] = row.moments;
    let [xy, xz, yz] = row.products;
    (
        row.mass,
        MassProperties {
            center_of_mass: Vector3::new(x - sps::GIMBAL_STATION, y, z),
            inertia: Matrix3::new(xx, -xy, -xz, -xy, yy, -yz, -xz, -yz, zz),
        },
    )
}

/// The spacecraft, without its engines, from where `from` is.
pub fn spacecraft(
    from: &Craft,
    mass_properties: &MassPropertiesTable,
) -> SpacecraftDynamics<PointMass, Gcrs> {
    let (mu, models) = forces(from.body);
    models.into_iter().fold(
        SpacecraftDynamics::new(mu, PointMass, mass_properties.clone())
            .with_epoch(ephemeris_epoch(from.get))
            .with_body_radius(from.body.properties().radius)
            .with_model(CoupledGravityGradient::new(mu, mass_properties.clone())),
        |dynamics, model| dynamics.with_model(model),
    )
}

/// The attitude with the thrust, through the centre of mass, along `thrust` and
/// the crew's heads as near to `heads` as that leaves.
fn pointing(
    center_of_mass: &Vector3<f64>,
    thrust: &Vector3<f64>,
    heads: &Vector3<f64>,
) -> UnitQuaternion<f64> {
    let axes = |x: &Vector3<f64>, towards: &Vector3<f64>| UnitQuaternion::face_towards(x, towards);
    axes(thrust, heads) * axes(center_of_mass, &-Vector3::z()).inverse()
}

/// The rotation vector [rad] that takes `from` to `to`, in the axes of `from`.
fn turn(from: &UnitQuaternion<f64>, to: &UnitQuaternion<f64>) -> Vector3<f64> {
    (from.inverse() * to).scaled_axis()
}

/// Fire the engine for a velocity change towards `delta_v` [km/s], in GCRS axes.
///
/// The crew lies heads down: heads towards the body that the craft is near.
pub fn fire(
    from: &Craft,
    engine: &Sps,
    profile: &Profile,
    delta_v: Vector3<f64>,
    mut track: Option<&mut Track>,
) -> Firing {
    let autopilot = if engine.docked { DOCKED } else { ALONE };
    let Autopilot {
        frequency,
        trim_rate,
        period,
    } = autopilot;
    let table = MassPropertiesTable::new(engine.mass_properties.iter().map(mass_properties));
    let [ignition, cutoff] = engine.mass_properties.map(|row| row.mass);
    let (thrust, exhaust_speed) = profile.thrust(ignition);

    let center_of_mass = table.at(ignition).center_of_mass;
    let attitude = pointing(&center_of_mass, &delta_v, &-from.state.position());
    let engine_along = |slopes: &Slopes| {
        let direction = Vector3::new(1.0, slopes.x, slopes.y);
        let spec = ThrusterSpec::new(thrust, exhaust_speed / G0, direction);
        let mut engine = ThrusterAssembly::new(ThrusterAssemblyCore::new(vec![spec]));
        engine.command = ThrusterCommand::Throttles(vec![1.0]);
        engine
    };
    // The trim that the ground works out from the centre of mass and the crew
    // sets before the burn.
    let mut trim = slopes(&center_of_mass);
    let mut slope = trim;

    let mut dynamics = spacecraft(from, &table)
        // The tanks are not empty at cut-off; the clock ends the burn.
        .with_propellant(PropellantPool::new(cutoff / 2.0))
        .with_propulsion(engine_along(&slope));
    let mut state = dynamics.initial_augmented_state(SpacecraftState {
        orbit: from.state.clone(),
        attitude: AttitudeState::new(attitude, Vector3::zeros()),
        mass: ignition,
    });

    let commands = (profile.duration / period).ceil() as usize;
    let per_look = (GUIDANCE_PERIOD / period).round() as usize;
    let per_output = (output_interval(from.get) / period).round() as usize;
    let time = |command: usize| (command as f64 * period).min(profile.duration);
    let acceleration = |state: &SpacecraftState<_>, slope: &Slopes| {
        let along = Vector3::new(1.0, slope.x, slope.y).normalize();
        state.attitude.orientation() * along * (thrust / state.mass / 1e3)
    };

    let mut wanted = attitude;
    // In GCRS axes, as the craft turns under it.
    let mut steering = Vector3::zeros();
    let mut gained = Vector3::zeros();
    let mut gimbal = vec![(0.0, indicated(&slope))];
    let mut motion = vec![(from.clone(), attitude)];
    let per_second = (1.0 / period).round() as usize;
    for command in 0..commands {
        let [start, end] = [command, command + 1].map(time);
        let plant = &state.plant;
        let orientation = plant.attitude.orientation();
        if command % per_look == 0 {
            // The turn from the thrust towards what is still to be gained.
            let left = (delta_v - gained).normalize();
            let along = acceleration(plant, &slope).normalize();
            steering = along.cross(&left) * STEERING_GAIN;
        }
        if profile.duration - start <= STEERING_ENDS {
            steering = Vector3::zeros();
        }

        let error = turn(&orientation, &wanted);
        let rate_error = orientation.inverse() * steering - plant.attitude.angular_velocity;
        let angular_acceleration =
            error * frequency.powi(2) + rate_error * (2.0 * DAMPING * frequency);
        // The thrust at the gimbals turns the craft about y when it leans to z,
        // and about -z when it leans to y.
        let here = table.at(plant.mass);
        let leverage = thrust * here.center_of_mass.x;
        let lean = Vector2::new(
            -here.inertia[(2, 2)] * angular_acceleration.z,
            here.inertia[(1, 1)] * angular_acceleration.y,
        ) / leverage;
        trim += lean * (trim_rate * (end - start));
        let reached = reach(&slope, &(trim + lean), end - start);
        // The swing within a step is not followed: held halfway instead of at
        // its end, the angles compared with NASA's change by 0.002° at most.
        let halfway = (slope + reached) / 2.0;
        slope = reached;
        gimbal.push((end, indicated(&slope)));

        let before = acceleration(plant, &halfway);
        dynamics
            .replace_model("thruster_assembly", Box::new(engine_along(&halfway)))
            .expect("the engine is registered under this name");
        state = Rk4.integrate(&dynamics, state, start, end, end - start, |_, _| {});
        // The accelerometers' sum.
        gained += (before + acceleration(&state.plant, &halfway)) * ((end - start) / 2.0);
        wanted = UnitQuaternion::from_scaled_axis(steering * (end - start)) * wanted;

        if (command + 1) % per_second == 0 || command + 1 == commands {
            let plant = &state.plant;
            motion.push((from.later(end, &plant.orbit), plant.attitude.orientation()));
        }
        if let Some(track) = &mut track
            && ((command + 1) % per_output == 0 || command + 1 == commands)
        {
            track.push(from.later(end, &state.plant.orbit));
        }
    }
    Firing {
        craft: from.later(profile.duration, &state.plant.orbit),
        attitude,
        delta_v: gained,
        gimbal,
        motion,
    }
}

#[cfg(test)]
mod tests {
    use nalgebra::UnitVector3;

    use super::*;
    use crate::nasa;

    /// Each burn, from where NASA has it ignite, for the velocity change that the
    /// crew was asked for.
    fn firings() -> impl Iterator<Item = (nasa::Manoeuvre, Craft, Vector3<f64>, Firing)> {
        [
            (nasa::SEPARATION, nasa::SEPARATION_IGNITION),
            (nasa::MCC2, nasa::MCC2_IGNITION),
            (nasa::LOI1, nasa::LOI1_IGNITION),
            (nasa::LOI2, nasa::LOI2_IGNITION),
            (nasa::TEI, nasa::TEI_IGNITION),
        ]
        .into_iter()
        .map(|(burn, ignition)| {
            let craft = Craft::at(&ignition);
            let asked = burn.as_read_to_the_crew(&craft);
            let firing = burn.fire_sps(&craft, asked, None).unwrap();
            (burn, craft, asked, firing)
        })
    }

    #[test]
    fn the_actuators_reach_as_far_and_as_fast_as_they_can() {
        let to = Slopes::new(1.0, -1.0);
        let start = Slopes::new(0.02, 0.03);
        let moved = reach(&start, &to, 0.04).map(f64::atan) - start.map(f64::atan);
        assert!((moved - Vector2::new(0.006, -0.006)).amax() < 1e-12);
        let [pitch, yaw] = indicated(&reach(&start, &to, 10.0));
        assert!((pitch - 4.5).abs() < 1e-9 && (yaw - 4.5).abs() < 1e-9);
        let near = Slopes::new(0.021, 0.029);
        assert!((reach(&start, &near, 0.04) - near).amax() < 1e-15);
    }

    #[test]
    fn a_burn_gives_the_velocity_change_asked_for() {
        for (_, _, asked, firing) in firings() {
            let off = firing.delta_v.angle(&asked).to_degrees();
            let size = firing.delta_v.norm() / asked.norm() - 1.0;
            assert!(off < 0.05, "{off}° off");
            assert!(size.abs() < 1e-4, "{size}");
        }
    }

    /// Once the engine has settled, it pushes through where the centre of mass is
    /// by then.
    #[test]
    fn the_thrust_follows_the_centre_of_mass() {
        for (burn, _, _, firing) in firings() {
            let [_, cutoff] = burn.sps.unwrap().mass_properties;
            let [x, y, z] = cutoff.center_of_mass;
            let through = indicated(&Slopes::new(y, z).unscale(x - sps::GIMBAL_STATION));
            let simulated = firing.gimbal_at(f64::INFINITY);
            for (simulated, through) in simulated.into_iter().zip(through) {
                assert!((simulated - through).abs() < 0.05);
            }
        }
    }

    #[test]
    fn the_crew_lies_heads_down() {
        for (_, craft, asked, firing) in firings() {
            let heads = firing.attitude * -Vector3::z();
            let forward = firing.attitude * Vector3::x();
            let side = UnitVector3::new_normalize(asked.cross(craft.state.position()));
            assert!(heads.dot(&craft.state.position()) < 0.0);
            assert!(heads.dot(&side).abs() < 0.05);
            // The engine leans by this much to push through the centre of mass.
            assert!(forward.angle(&asked).to_degrees() < 4.0);
        }
    }
}
