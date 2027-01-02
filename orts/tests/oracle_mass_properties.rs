//! The mass properties against rigid bodies made of point masses, whose torques
//! and motion follow from Newton's laws without an inertia tensor.

use arika::epoch::Epoch;
use arika::frame::{Eci, Gcrs, Rotation, Vec3};
use nalgebra::{Matrix3, UnitQuaternion, Vector3, Vector4};
use orts::OrbitalState;
use orts::attitude::{AttitudeState, CoupledGravityGradient};
use orts::model::{HasAttitude, Model};
use orts::orbital::gravity::PointMass;
use orts::plugin::command::ThrusterCommand;
use orts::spacecraft::{
    G0, MassProperties, MassPropertiesTable, PanelDrag, PanelOptics, PanelSrp, PropellantPool,
    SpacecraftDynamics, SpacecraftShape, SpacecraftState, SurfacePanel, ThrusterAssembly,
    ThrusterAssemblyCore, ThrusterSpec,
};
use utsuroi::{Integrator, Rk4};

const MU_MOON: f64 = 4902.800;

/// Point masses [kg] at positions in body axes [m], with no symmetry.
const BODY: [(f64, [f64; 3]); 5] = [
    (900.0, [4.0, 0.3, -0.2]),
    (500.0, [-3.0, 1.1, 0.4]),
    (300.0, [0.5, -1.7, 0.9]),
    (200.0, [-1.0, 0.6, -2.1]),
    (100.0, [2.0, 1.5, 1.8]),
];

/// Of the first `n` point masses: their mass and where it is.
fn properties(n: usize) -> (f64, MassProperties) {
    let parts = BODY[..n].iter().map(|(m, r)| (*m, Vector3::from(*r)));
    let mass: f64 = parts.clone().map(|(m, _)| m).sum();
    let center_of_mass = parts.clone().map(|(m, r)| r * m).sum::<Vector3<f64>>() / mass;
    let inertia = parts
        .map(|(m, r)| {
            let r = r - center_of_mass;
            (Matrix3::identity() * r.norm_squared() - r * r.transpose()) * m
        })
        .sum();
    let properties = MassProperties {
        center_of_mass,
        inertia,
    };
    (mass, properties)
}

fn table() -> MassPropertiesTable {
    MassPropertiesTable::new([properties(4), properties(5)])
}

fn state<F: Eci>(mass: f64, position: Vector3<f64>) -> SpacecraftState<F> {
    let turned = UnitQuaternion::from_euler_angles(0.4, -0.9, 2.1).into_inner();
    SpacecraftState {
        orbit: OrbitalState::new_in_frame(position, Vector3::new(0.0, 1.6, 0.0)),
        attitude: AttitudeState {
            quaternion: Vector4::new(turned.w, turned.i, turned.j, turned.k),
            angular_velocity: Vector3::zeros(),
        },
        mass,
    }
}

/// The torque is the sum of `r × F` over the point masses.
#[test]
fn gravity_gradient_is_the_sum_over_the_point_masses() {
    let position = Vector3::new(1100.0, -1300.0, 700.0);
    for n in [4, 5] {
        let (mass, MassProperties { center_of_mass, .. }) = properties(n);
        let state = state::<Gcrs>(mass, position);
        let to_body: Rotation<Gcrs, _> = state.attitude_from_inertial();
        let from_the_moon = to_body.transform(&Vec3::from_raw(position)).into_inner() * 1e3;
        // The pull on each mass beyond that on the centre of mass, whose torque
        // about it is zero and would only add to the rounding.
        let pull = |r: Vector3<f64>| -r * MU_MOON * 1e9 / r.norm().powi(3);
        let expected: Vector3<f64> = BODY[..n]
            .iter()
            .map(|(m, r)| {
                let arm = Vector3::from(*r) - center_of_mass;
                arm.cross(&((pull(from_the_moon + arm) - pull(from_the_moon)) * *m))
            })
            .sum();
        let torque = CoupledGravityGradient::new(MU_MOON, table())
            .eval(0.0, &state, None)
            .torque_body
            .into_inner();
        assert!(expected.norm() > 1e-3);
        assert!(
            (torque - expected).norm() < 1e-4 * expected.norm(),
            "{n} masses: {torque} N·m against {expected} N·m"
        );
    }
}

/// A thruster whose line of thrust misses the centre of mass more and more as
/// propellant leaves one end of the spacecraft.
#[test]
fn a_burn_turns_the_spacecraft_about_the_moving_centre_of_mass() {
    let inertia = Matrix3::from_diagonal(&Vector3::new(800.0, 2500.0, 2500.0));
    let at = |x: f64| MassProperties {
        center_of_mass: Vector3::new(x, 0.0, 0.0),
        inertia,
    };
    let table = MassPropertiesTable::new([(900.0, at(0.5)), (1000.0, at(0.1))]);

    // Thrust along +y at x = 0.1 m, where the centre of mass is at first.
    let (thrust, flow, time) = (400.0, 1.0, 60.0);
    let spec = ThrusterSpec::new(thrust, thrust / (flow * G0), Vector3::y())
        .with_offset(Vector3::new(0.1, 0.0, 0.0));
    let core = ThrusterAssemblyCore::new(vec![spec]);
    let mut thruster = ThrusterAssembly::new(core);
    thruster.command = ThrusterCommand::Throttles(vec![1.0]);
    let dynamics = SpacecraftDynamics::<_, Gcrs>::new(MU_MOON, PointMass, table)
        .with_propellant(PropellantPool::new(800.0))
        .with_propulsion(thruster);

    let mut start = state(1000.0, Vector3::new(1850.0, 0.0, 0.0));
    start.attitude = AttitudeState::identity();
    let end = Rk4.integrate(
        &dynamics,
        dynamics.initial_augmented_state(start),
        0.0,
        time,
        0.5,
        |_, _| {},
    );

    // The centre of mass moves 0.4 m over 100 kg, and so the arm grows by 4 mm/s.
    let rate = -thrust * 0.004 * time.powi(2) / 2.0 / 2500.0;
    assert!((end.plant.mass - 940.0).abs() < 1e-9);
    let omega = end.plant.attitude.angular_velocity;
    assert!(
        (omega - Vector3::new(0.0, 0.0, rate)).amax() < 1e-12,
        "{omega} against {rate} rad/s about z"
    );
}

/// Panels placed from the origin of the table push as the same panels placed from
/// the centre of mass.
#[test]
fn panels_push_about_the_centre_of_mass() {
    let epoch = Epoch::from_gregorian(2027, 1, 2, 0, 0, 0.0);
    let (mass, MassProperties { center_of_mass, .. }) = properties(4);
    let wings = |origin: Vector3<f64>| {
        let wing = |area, normal: Vector3<f64>, at: Vector3<f64>| {
            SurfacePanel::at_com(area, normal.normalize(), 2.2, PanelOptics::absorber())
                .with_cp_offset(at - origin)
        };
        vec![
            wing(
                5.0,
                Vector3::new(1.0, 0.3, -0.2),
                Vector3::new(2.0, 4.0, 0.0),
            ),
            wing(
                3.0,
                Vector3::new(-0.4, -1.0, 0.5),
                Vector3::new(0.0, -2.0, 1.0),
            ),
            wing(
                4.0,
                Vector3::new(-0.3, 0.8, -1.0),
                Vector3::new(-1.0, 0.0, 3.0),
            ),
            wing(
                2.0,
                Vector3::new(0.3, -0.8, 1.0),
                Vector3::new(1.0, 2.0, -3.0),
            ),
        ]
    };
    let state = state(mass, Vector3::new(6378.0 + 300.0, 0.0, 0.0));
    let check = |from_the_table: Box<dyn Model<SpacecraftState>>,
                 from_the_center: Box<dyn Model<SpacecraftState>>| {
        let on = |properties: MassPropertiesTable, model| {
            SpacecraftDynamics::new(arika::earth::MU, PointMass, properties)
                .with_epoch(epoch)
                .with_model(model)
        };
        let moved = on(table(), from_the_table);
        let fixed = on(table().at(mass).inertia.into(), from_the_center);
        let moved = moved.load_breakdown(0.0, &moved.initial_augmented_state(state.clone()));
        let fixed = fixed.load_breakdown(0.0, &fixed.initial_augmented_state(state.clone()));
        let expected = fixed.torques[0].1.into_inner();
        assert!(expected.norm() > 0.0);
        assert!((moved.torques[0].1.into_inner() - expected).norm() < 1e-12 * expected.norm());
        assert_eq!(moved.forces, fixed.forces);
        let sum: Vector3<f64> = moved.surface_loads[0]
            .1
            .iter()
            .map(|load| {
                let arm = load.point_body.into_inner() - center_of_mass;
                arm.cross(load.force_body.inner())
            })
            .sum();
        assert!((sum - expected).norm() < 1e-12 * expected.norm());
    };
    check(
        Box::new(PanelSrp::panels(wings(Vector3::zeros()))),
        Box::new(PanelSrp::panels(wings(center_of_mass))),
    );
    let drag = |origin| PanelDrag::for_earth(SpacecraftShape::panels(wings(origin)));
    check(
        Box::new(drag(Vector3::zeros())),
        Box::new(drag(center_of_mass)),
    );
}

/// A gravity gradient made for another tensor turns the spacecraft by that of the
/// spacecraft, whether it is registered or swapped in later.
#[test]
fn a_registered_model_takes_over_the_mass_properties() {
    let (mass, _) = properties(4);
    let other = || CoupledGravityGradient::new(MU_MOON, Matrix3::identity());
    let own = CoupledGravityGradient::new(MU_MOON, table());
    let state = state::<Gcrs>(mass, Vector3::new(1100.0, -1300.0, 700.0));
    let expected = own.eval(0.0, &state, None).torque_body;
    let mut dynamics =
        SpacecraftDynamics::<_, Gcrs>::new(MU_MOON, PointMass, table()).with_model(other());
    let state = dynamics.initial_augmented_state(state);
    assert_eq!(dynamics.load_breakdown(0.0, &state).torques[0].1, expected);
    dynamics.replace_model("gravity_gradient", Box::new(other()));
    assert_eq!(dynamics.load_breakdown(0.0, &state).torques[0].1, expected);
}

/// The same torque turns a spacecraft that has burnt propellant faster.
#[test]
fn the_rotation_is_that_of_the_tensor_at_the_mass_of_the_moment() {
    use utsuroi::DynamicalSystem;
    let dynamics = SpacecraftDynamics::<_, Gcrs>::new(MU_MOON, PointMass, table());
    for n in [4, 5] {
        let (mass, properties) = properties(n);
        let mut state = state(mass, Vector3::new(1850.0, 0.0, 0.0));
        let omega = Vector3::new(0.02, -0.01, 0.03);
        state.attitude.angular_velocity = omega;
        let rates = dynamics.derivatives(0.0, &dynamics.initial_augmented_state(state));
        let alpha = rates.plant.attitude.angular_velocity;
        // No torque: the angular momentum, summed over the point masses, stays
        // as it is, and so its rate in body axes is -ω × L.
        let momentum = |w: Vector3<f64>| -> Vector3<f64> {
            BODY[..n]
                .iter()
                .map(|(m, r)| {
                    let arm = Vector3::from(*r) - properties.center_of_mass;
                    arm.cross(&w.cross(&arm)) * *m
                })
                .sum()
        };
        let residual = momentum(alpha) + omega.cross(&momentum(omega));
        assert!(
            residual.amax() < 1e-12 * momentum(omega).amax(),
            "{residual}"
        );
    }
}
