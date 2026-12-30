use nalgebra::Vector3;

use crate::record::component::{Component, ComponentName};

/// 3D position in km.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position3D(pub Vector3<f64>);

impl Component for Position3D {
    fn component_name() -> ComponentName {
        "orts.Position3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 3 {
            Some(Position3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["x", "y", "z"]
    }
}

/// 3D velocity in km/s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Velocity3D(pub Vector3<f64>);

impl Component for Velocity3D {
    fn component_name() -> ComponentName {
        "orts.Velocity3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 3 {
            Some(Velocity3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["vx", "vy", "vz"]
    }
}

/// Gravitational parameter mu in km^3/s^2. Typically static.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GravitationalParameter(pub f64);

impl Component for GravitationalParameter {
    fn component_name() -> ComponentName {
        "orts.GravitationalParameter".into()
    }
    fn num_scalars() -> usize {
        1
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        data.first().map(|&v| GravitationalParameter(v))
    }
    fn field_names() -> Vec<&'static str> {
        vec!["mu"]
    }
}

/// Mean equatorial radius in km. Typically static.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyRadius(pub f64);

impl Component for BodyRadius {
    fn component_name() -> ComponentName {
        "orts.BodyRadius".into()
    }
    fn num_scalars() -> usize {
        1
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        data.first().map(|&v| BodyRadius(v))
    }
    fn field_names() -> Vec<&'static str> {
        vec!["radius"]
    }
}

/// Body-to-inertial quaternion [w, x, y, z] (Hamilton scalar-first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quaternion4D(pub nalgebra::Vector4<f64>);

impl Component for Quaternion4D {
    fn component_name() -> ComponentName {
        "orts.Quaternion4D".into()
    }
    fn num_scalars() -> usize {
        4
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0[0], self.0[1], self.0[2], self.0[3]]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 4 {
            Some(Quaternion4D(nalgebra::Vector4::new(
                data[0], data[1], data[2], data[3],
            )))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["qw", "qx", "qy", "qz"]
    }
}

/// Angular velocity in body frame [rad/s].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AngularVelocity3D(pub Vector3<f64>);

impl Component for AngularVelocity3D {
    fn component_name() -> ComponentName {
        "orts.AngularVelocity3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 3 {
            Some(AngularVelocity3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["wx", "wy", "wz"]
    }
}

/// Classical Keplerian orbital elements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeplerianState {
    pub semi_major_axis: f64,
    pub eccentricity: f64,
    pub inclination: f64,
    pub raan: f64,
    pub argument_of_periapsis: f64,
    pub true_anomaly: f64,
}

impl Component for KeplerianState {
    fn component_name() -> ComponentName {
        "orts.KeplerianState".into()
    }
    fn num_scalars() -> usize {
        6
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![
            self.semi_major_axis,
            self.eccentricity,
            self.inclination,
            self.raan,
            self.argument_of_periapsis,
            self.true_anomaly,
        ]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 6 {
            Some(KeplerianState {
                semi_major_axis: data[0],
                eccentricity: data[1],
                inclination: data[2],
                raan: data[3],
                argument_of_periapsis: data[4],
                true_anomaly: data[5],
            })
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["sma", "ecc", "inc", "raan", "aop", "ta"]
    }
}

/// MTQ command (magnetic dipole moment) in body frame [A·m²], 3-axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MtqCommand3D(pub Vector3<f64>);

impl Component for MtqCommand3D {
    fn component_name() -> ComponentName {
        "orts.MtqCommand3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 3 {
            Some(MtqCommand3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["mtq_mx", "mtq_my", "mtq_mz"]
    }
}

/// The disturbance torque one model produces, in the body frame [N·m].
///
/// One of these per model, each logged under a name carrying the model it came
/// from, so a reader can tell SRP from aerodynamics rather than seeing only
/// their sum. [`torque_columns`] builds those names; the values come from
/// `SpacecraftDynamics::torque_breakdown`.
///
/// The vector rather than a magnitude: a magnitude carries neither the sign nor
/// the axis, and a disturbance turning the spacecraft the wrong way reads the
/// same as one turning it the right way.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelTorqueBody3D(pub Vector3<f64>);

impl Component for ModelTorqueBody3D {
    fn component_name() -> ComponentName {
        "orts.ModelTorqueBody3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() == 3 {
            Some(ModelTorqueBody3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["torque_body_x_Nm", "torque_body_y_Nm", "torque_body_z_Nm"]
    }
}

/// The force one model puts on the spacecraft, in the body frame [N].
///
/// Beside the model's torque ([`ModelTorqueBody3D`]), under the names
/// [`force_columns`] builds; the values come from
/// `SpacecraftDynamics::load_breakdown`.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelForceBody3D(pub Vector3<f64>);

impl Component for ModelForceBody3D {
    fn component_name() -> ComponentName {
        "orts.ModelForceBody3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() == 3 {
            Some(ModelForceBody3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["force_body_x_N", "force_body_y_N", "force_body_z_N"]
    }
}

/// The force one model puts on one panel, and the point it acts at, in the body
/// frame [N, m].
///
/// Under the names [`panel_force_columns`] builds; the values come from
/// `LoadBreakdown::surface_loads`. A panel without a force is not recorded there.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelForceBody3D {
    pub force: Vector3<f64>,
    /// From the centre of mass.
    pub point: Vector3<f64>,
}

impl Component for PanelForceBody3D {
    fn component_name() -> ComponentName {
        "orts.PanelForceBody3D".into()
    }
    fn num_scalars() -> usize {
        6
    }
    fn to_scalars(&self) -> Vec<f64> {
        let (f, p) = (self.force, self.point);
        vec![f.x, f.y, f.z, p.x, p.y, p.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        let &[fx, fy, fz, px, py, pz] = data else {
            return None;
        };
        Some(Self {
            force: Vector3::new(fx, fy, fz),
            point: Vector3::new(px, py, pz),
        })
    }
    fn field_names() -> Vec<&'static str> {
        vec![
            "force_body_x_N",
            "force_body_y_N",
            "force_body_z_N",
            "point_body_x_m",
            "point_body_y_m",
            "point_body_z_m",
        ]
    }
}

/// How far a joint has turned [rad], under the name [`joint_columns`] builds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointRotation(pub f64);

impl Component for JointRotation {
    fn component_name() -> ComponentName {
        "orts.JointRotation".into()
    }
    fn num_scalars() -> usize {
        1
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        let &[rotation] = data else { return None };
        Some(Self(rotation))
    }
    fn field_names() -> Vec<&'static str> {
        vec!["rotation_rad"]
    }
}

/// Whether a mechanism has failed, under the name [`mechanism_columns`] builds.
///
/// 0 or 1 in a recording, whose columns hold numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MechanismFault(pub bool);

impl Component for MechanismFault {
    fn component_name() -> ComponentName {
        "orts.MechanismFault".into()
    }
    fn num_scalars() -> usize {
        1
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![f64::from(u8::from(self.0))]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        match data {
            [0.0] => Some(Self(false)),
            [1.0] => Some(Self(true)),
            _ => None,
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["faulted"]
    }
}

/// Encode a name, such as a model's, into the part of a column name that
/// carries it, using only `[A-Za-z0-9_]`.
///
/// The restriction has two reasons. A model chooses its own `name()`, and a
/// comma or a newline in one would break the CSV header the column name ends up
/// in. A column name also travels as part of an entity path when the recording
/// is written to an `.rrd`, and that path does not carry every character back:
/// measured on a round trip, `plain_x` and `dot.x` return while `brack_x[Nm]`,
/// `star_N*m_x` and `mark_x#2` are gone. That is also why the unit in
/// [`ModelTorqueBody3D`]'s field names is written `_Nm`.
///
/// The encoding is reversible, which is what keeps two models apart: every
/// byte outside the alphabet becomes `_xHH`, so `a-b` and `a_b` — one
/// substitution away from each other — arrive as `a_x2Db` and `a_b` rather
/// than as one column presenting two models as one. An underscore stays as it
/// is, so the names models actually use read as themselves
/// (`panel_srp`, `gravity_gradient`). Two of them are written `_x5F` instead,
/// each so that decoding has a single answer: the one that would read as an
/// escape (`_` before `x` and two hex digits), and the one that starts the
/// name — which leaves a lone `_` for the empty name, a value no other name
/// can encode to.
///
/// No encoded name contains `.`, which is what lets [`torque_columns`] mark a
/// repeat with one.
fn encoded(model: &str) -> String {
    let bytes = model.as_bytes();
    let mut out = String::with_capacity(model.len());
    for (i, byte) in bytes.iter().enumerate() {
        match byte {
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => out.push(*byte as char),
            b'_' => {
                let reads_as_escape = bytes.get(i + 1) == Some(&b'x')
                    && bytes.get(i + 2).is_some_and(|c| c.is_ascii_hexdigit())
                    && bytes.get(i + 3).is_some_and(|c| c.is_ascii_hexdigit());
                if reads_as_escape || i == 0 {
                    out.push_str("_x5F");
                } else {
                    out.push('_');
                }
            }
            other => out.push_str(&format!("_x{other:02X}")),
        }
    }
    if out.is_empty() {
        // Unreachable from a non-empty name: the first byte of one is either
        // alphanumeric or an escape.
        "_".to_string()
    } else {
        out
    }
}

/// The name that [`encoded`] wrote as `column`, or `None` for a column it
/// cannot have written.
fn decoded(column: &str) -> Option<String> {
    // The empty name.
    if column == "_" {
        return Some(String::new());
    }
    let mut bytes = Vec::with_capacity(column.len());
    let mut rest = column.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let escape = tail
            .strip_prefix(b"x")
            .and_then(|hex| hex.get(..2))
            .filter(|hex| first == b'_' && hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match escape {
            Some(byte) => {
                bytes.push(byte);
                rest = &tail[3..];
            }
            None => {
                bytes.push(first);
                rest = tail;
            }
        }
    }
    let name = String::from_utf8(bytes).ok()?;
    (encoded(&name) == column).then_some(name)
}

/// The component name and column names to log each model's torque under, in
/// the order the names arrive.
///
/// [`Model::name`](crate::model::Model::name) is not unique — nothing stops two
/// models of a spacecraft from answering the same name — and two values logged
/// under one name at one time point are two samples of it, which would open a
/// second row rather than sit beside each other. Repeats therefore get `.2`,
/// `.3`, counted per name, so every column is distinct and the numbering does
/// not depend on how many other models there are. The mark is a `.` because
/// [`encoded`] never produces one and a file returns it, which `#` does not.
pub fn torque_columns<'a>(
    models: impl IntoIterator<Item = &'a str>,
) -> Vec<(ComponentName, Vec<String>)> {
    model_columns::<ModelTorqueBody3D>(models)
}

/// The component name and column names to log each model's force under, marked as
/// [`torque_columns`] marks them: the force and the torque of one model share
/// what comes before `force_body_` and `torque_body_`.
pub fn force_columns<'a>(
    models: impl IntoIterator<Item = &'a str>,
) -> Vec<(ComponentName, Vec<String>)> {
    model_columns::<ModelForceBody3D>(models)
}

/// The component name and column names to log the force on each panel under, for
/// models given with the panels they push: `panel_drag.panel.0.force_body_x_N` and
/// so on. In the order given, all panels of one model together.
///
/// What comes before `.panel.` is what [`force_columns`] gives the model, so
/// `models` has to list all of them, those that push no panel too.
pub fn panel_force_columns<'a, P: IntoIterator<Item = usize>>(
    models: impl IntoIterator<Item = (&'a str, P)>,
) -> Vec<(ComponentName, Vec<String>)> {
    let (names, panels): (Vec<&str>, Vec<P>) = models.into_iter().unzip();
    model_keys(names)
        .zip(panels)
        .flat_map(|(key, panels)| {
            panels
                .into_iter()
                .map(move |panel| columns_of::<PanelForceBody3D>(&format!("{key}.panel.{panel}")))
        })
        .collect()
}

fn model_columns<'a, C: Component>(
    models: impl IntoIterator<Item = &'a str>,
) -> Vec<(ComponentName, Vec<String>)> {
    model_keys(models)
        .map(|key| columns_of::<C>(&key))
        .collect()
}

/// What the columns of each model start with.
fn model_keys<'a>(models: impl IntoIterator<Item = &'a str>) -> impl Iterator<Item = String> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    models.into_iter().map(move |model| {
        let base = encoded(model);
        let count = seen.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            base
        } else {
            format!("{base}.{count}")
        }
    })
}

fn columns_of<C: Component>(key: &str) -> (ComponentName, Vec<String>) {
    let name = format!("{}:{key}", C::component_name()).into();
    let fields = C::field_names()
        .into_iter()
        .map(|field| format!("{key}.{field}"))
        .collect();
    (name, fields)
}

/// The panel whose force the column called `<key>.panel.<i>.force_body_x_N` holds,
/// for the model whose columns start with `key`. `None` for any other column.
#[cfg(feature = "rerun")]
pub(crate) fn panel_of_force_column(key: &str, column: &str) -> Option<usize> {
    let panel = column
        .strip_prefix(key)?
        .strip_prefix(".panel.")?
        .strip_suffix(".force_body_x_N")?;
    let index: usize = panel.parse().ok()?;
    // Written one way: `+1` and `01` parse too.
    (index.to_string() == panel).then_some(index)
}

/// The model whose force the column called `<key>.force_body_x_N` holds, with the
/// `<key>` its other columns start with too. `None` for any other column.
#[cfg(any(test, feature = "rerun"))]
pub(crate) fn model_of_force_column(column: &str) -> Option<(String, &str)> {
    let key = column.strip_suffix(".force_body_x_N")?;
    let (model, repeat) = match key.split_once('.') {
        Some((model, repeat)) => (model, Some(repeat)),
        None => (key, None),
    };
    // What `model_columns` marks a repeat with: 2 and up, written one way.
    if let Some(repeat) = repeat {
        let count: usize = repeat.parse().ok().filter(|count| *count >= 2)?;
        (count.to_string() == repeat).then_some(())?;
    }
    Some((decoded(model)?, key))
}

/// The field one magnetometer read [T, body frame].
///
/// Noise, the MTQs' field and any residual field included: this is the
/// observation, not the geomagnetic field ([`GeomagneticFieldBody3D`]). One per
/// magnetometer, under the names [`magnetometer_columns`] builds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MagnetometerReading3D(pub Vector3<f64>);

impl Component for MagnetometerReading3D {
    fn component_name() -> ComponentName {
        "orts.MagnetometerReading3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() == 3 {
            Some(MagnetometerReading3D(Vector3::new(
                data[0], data[1], data[2],
            )))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["reading_body_x_T", "reading_body_y_T", "reading_body_z_T"]
    }
}

/// The component name and column names for each of `count` magnetometers, in
/// the order of the sensor bundle: `magnetometer`, then `magnetometer.2`,
/// `magnetometer.3`, … — the repeat mark [`torque_columns`] uses.
pub fn magnetometer_columns(count: usize) -> Vec<(ComponentName, Vec<String>)> {
    (1..=count)
        .map(|i| {
            let key = if i == 1 {
                "magnetometer".to_string()
            } else {
                format!("magnetometer.{i}")
            };
            let name: ComponentName =
                format!("{}:{key}", MagnetometerReading3D::component_name()).into();
            let fields = MagnetometerReading3D::field_names()
                .into_iter()
                .map(|field| format!("{key}.{field}"))
                .collect();
            (name, fields)
        })
        .collect()
}

/// The component name and the column to record a joint of a spacecraft in, by the
/// name of the joint: `joint.<name>.rotation_rad`, whose value [`JointRotation`]
/// gives.
///
/// The names of a spacecraft's joints are distinct, so unlike a model's they need no
/// numbering.
pub fn joint_columns(joint: &str) -> (ComponentName, Vec<String>) {
    columns_of::<JointRotation>(&format!("joint.{}", encoded(joint)))
}

/// The component name and the column to record a mechanism of a spacecraft in, by the
/// name of the mechanism: `mechanism.<name>.faulted`, whose value [`MechanismFault`]
/// gives.
pub fn mechanism_columns(mechanism: &str) -> (ComponentName, Vec<String>) {
    columns_of::<MechanismFault>(&format!("mechanism.{}", encoded(mechanism)))
}

/// The joint that `column` holds the angle of, the inverse of [`joint_columns`].
/// `None` for any other column.
pub fn joint_of_column(column: &str) -> Option<String> {
    decoded(
        column
            .strip_prefix("joint.")?
            .strip_suffix(".rotation_rad")?,
    )
}

/// The mechanism that `column` holds the failure of, the inverse of
/// [`mechanism_columns`]. `None` for any other column.
pub fn mechanism_of_column(column: &str) -> Option<String> {
    decoded(
        column
            .strip_prefix("mechanism.")?
            .strip_suffix(".faulted")?,
    )
}

/// The geomagnetic field at the spacecraft [T, body frame], with no sensor in
/// between: no noise, no onboard field. Recorded beside the magnetometer
/// readings, for the same instant, so the difference is what the sensor added.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeomagneticFieldBody3D(pub Vector3<f64>);

impl Component for GeomagneticFieldBody3D {
    fn component_name() -> ComponentName {
        "orts.GeomagneticFieldBody3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() == 3 {
            Some(GeomagneticFieldBody3D(Vector3::new(
                data[0], data[1], data[2],
            )))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["geomag_body_x_T", "geomag_body_y_T", "geomag_body_z_T"]
    }
}

/// RW command (motor torque) per wheel [N·m], 3-axis orthogonal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RwTorqueCommand3D(pub Vector3<f64>);

impl Component for RwTorqueCommand3D {
    fn component_name() -> ComponentName {
        "orts.RwTorqueCommand3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 3 {
            Some(RwTorqueCommand3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["rw_tx", "rw_ty", "rw_tz"]
    }
}

/// Thruster throttle per thruster [0, 1], up to 3 thrusters (extras truncated).
///
/// Recorded so that downstream tools can see exactly when each thruster
/// fired without having to infer from orbit-element deltas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThrusterThrottle3D(pub Vector3<f64>);

impl Component for ThrusterThrottle3D {
    fn component_name() -> ComponentName {
        "orts.ThrusterThrottle3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 3 {
            Some(ThrusterThrottle3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["throttle_0", "throttle_1", "throttle_2"]
    }
}

/// RW momentum per wheel [N·m·s], 3-axis orthogonal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RwMomentum3D(pub Vector3<f64>);

impl Component for RwMomentum3D {
    fn component_name() -> ComponentName {
        "orts.RwMomentum3D".into()
    }
    fn num_scalars() -> usize {
        3
    }
    fn to_scalars(&self) -> Vec<f64> {
        vec![self.0.x, self.0.y, self.0.z]
    }
    fn from_scalars(data: &[f64]) -> Option<Self> {
        if data.len() >= 3 {
            Some(RwMomentum3D(Vector3::new(data[0], data[1], data[2])))
        } else {
            None
        }
    }
    fn field_names() -> Vec<&'static str> {
        vec!["rw_hx", "rw_hy", "rw_hz"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::component::Component;

    /// A joint and a mechanism of one name are two columns, and any name fits in one.
    #[test]
    fn joints_and_mechanisms_have_columns_of_their_own() {
        assert_eq!(
            [joint_columns("sap"), mechanism_columns("sap")],
            [
                (
                    "orts.JointRotation:joint.sap".into(),
                    vec!["joint.sap.rotation_rad".to_string()]
                ),
                (
                    "orts.MechanismFault:mechanism.sap".into(),
                    vec!["mechanism.sap.faulted".to_string()]
                ),
            ]
        );
        assert_eq!(
            joint_columns("+Y.hinge").1,
            ["joint._x2BY_x2Ehinge.rotation_rad"]
        );
        for name in ["+Y.hinge", "_sap", "a_x2B", "太陽電池", "a_", "_", ""] {
            let ([joint], [mechanism]) =
                (&joint_columns(name).1[..], &mechanism_columns(name).1[..])
            else {
                panic!("one column each");
            };
            assert_eq!(joint_of_column(joint).as_deref(), Some(name));
            assert_eq!(mechanism_of_column(mechanism).as_deref(), Some(name));
            assert_eq!(joint_of_column(mechanism), None);
            assert_eq!(mechanism_of_column(joint), None);
        }
        assert_roundtrip(&JointRotation(-0.25));
        assert_roundtrip(&MechanismFault(true));
        assert_roundtrip(&MechanismFault(false));
        assert_eq!(MechanismFault::from_scalars(&[0.5]), None);
    }

    fn assert_roundtrip<C: Component + PartialEq>(original: &C) {
        let scalars = original.to_scalars();
        assert_eq!(scalars.len(), C::num_scalars());
        let recovered = C::from_scalars(&scalars).expect("from_scalars should succeed");
        assert_eq!(original, &recovered);
    }

    #[test]
    fn sensor_components_roundtrip() {
        assert_roundtrip(&MagnetometerReading3D(Vector3::new(2e-5, -3e-5, 4e-6)));
        assert_roundtrip(&GeomagneticFieldBody3D(Vector3::new(1e-5, 0.0, -2e-5)));
    }

    /// One column set per magnetometer, the second and later marked `.2`, `.3`
    /// so two sensors never share a column, and only from characters that
    /// return from an `.rrd`.
    #[test]
    fn magnetometer_columns_are_distinct_per_sensor() {
        let columns = magnetometer_columns(3);
        let names: Vec<String> = columns.iter().map(|(n, _)| n.to_string()).collect();
        assert_eq!(
            names,
            vec![
                "orts.MagnetometerReading3D:magnetometer",
                "orts.MagnetometerReading3D:magnetometer.2",
                "orts.MagnetometerReading3D:magnetometer.3",
            ]
        );
        assert_eq!(
            columns[1].1,
            vec![
                "magnetometer.2.reading_body_x_T",
                "magnetometer.2.reading_body_y_T",
                "magnetometer.2.reading_body_z_T",
            ]
        );
        for (_, fields) in &columns {
            for f in fields {
                assert!(
                    f.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.'),
                    "{f}"
                );
            }
        }
        assert!(magnetometer_columns(0).is_empty());
    }

    #[test]
    fn a_force_column_names_its_model_and_shares_the_key_of_its_torque() {
        let models = ["panel_drag", "panel_drag", "", "a-b", "_x5F", "a.2"];
        let columns = force_columns(models)
            .into_iter()
            .zip(torque_columns(models));
        for (model, ((force_name, force), (torque_name, torque))) in models.iter().zip(columns) {
            let (read, key) = model_of_force_column(&force[0]).expect("a force column");
            assert_eq!(read, *model);
            assert_eq!(torque[1], format!("{key}.torque_body_y_Nm"));
            assert_ne!(force_name, torque_name);
        }
        for column in [
            "panel_drag.force_body_y_N",
            "panel_drag.torque_body_x_Nm",
            "panel_drag.1.force_body_x_N",
            "panel_drag.02.force_body_x_N",
            "a-b.force_body_x_N",
            "force_body_x_N",
        ] {
            assert_eq!(model_of_force_column(column), None, "{column}");
        }
        assert_roundtrip(&ModelForceBody3D(Vector3::new(1.0, -2.0, 3.0)));
    }

    #[test]
    fn position3d_roundtrip() {
        let p = Position3D(Vector3::new(6778.137, 0.0, -42.5));
        assert_roundtrip(&p);
        assert_eq!(Position3D::field_names(), vec!["x", "y", "z"]);
        assert_eq!(Position3D::component_name(), "orts.Position3D");
    }

    #[test]
    fn velocity3d_roundtrip() {
        let v = Velocity3D(Vector3::new(0.0, 7.669, -0.5));
        assert_roundtrip(&v);
        assert_eq!(Velocity3D::field_names(), vec!["vx", "vy", "vz"]);
    }

    #[test]
    fn gravitational_parameter_roundtrip() {
        let mu = GravitationalParameter(398600.4418);
        assert_roundtrip(&mu);
        assert_eq!(GravitationalParameter::num_scalars(), 1);
    }

    #[test]
    fn body_radius_roundtrip() {
        let r = BodyRadius(6378.137);
        assert_roundtrip(&r);
        assert_eq!(BodyRadius::field_names(), vec!["radius"]);
    }

    #[test]
    fn keplerian_state_roundtrip() {
        let k = KeplerianState {
            semi_major_axis: 6778.137,
            eccentricity: 0.001,
            inclination: 0.9,
            raan: 1.5,
            argument_of_periapsis: 0.3,
            true_anomaly: 2.1,
        };
        assert_roundtrip(&k);
        assert_eq!(KeplerianState::num_scalars(), 6);
        assert_eq!(KeplerianState::field_names().len(), 6);
    }

    #[test]
    fn from_scalars_too_short() {
        assert!(Position3D::from_scalars(&[1.0, 2.0]).is_none());
        assert!(Velocity3D::from_scalars(&[]).is_none());
        assert!(KeplerianState::from_scalars(&[1.0, 2.0, 3.0]).is_none());
    }

    #[test]
    fn from_scalars_empty_for_scalar_types() {
        assert!(GravitationalParameter::from_scalars(&[]).is_none());
        assert!(BodyRadius::from_scalars(&[]).is_none());
    }

    #[test]
    fn model_torque_round_trips_through_scalars() {
        let t = ModelTorqueBody3D(Vector3::new(1.5e-6, -2.0e-7, 3.25e-8));
        let scalars = t.to_scalars();
        assert_eq!(scalars.len(), ModelTorqueBody3D::num_scalars());
        assert_eq!(ModelTorqueBody3D::from_scalars(&scalars), Some(t));
        assert_eq!(ModelTorqueBody3D::from_scalars(&[1.0, 2.0]), None);
    }

    /// The column name says which model the torque came from, and the field
    /// names carry the frame and the unit: a reader meeting `panel_srp` beside
    /// inertial kilometres and an actuator command has nothing else to go on.
    #[test]
    fn torque_columns_name_the_model_the_frame_and_the_unit() {
        let columns = torque_columns(["panel_srp", "panel_drag"]);
        assert_eq!(
            columns[0].0.as_ref(),
            "orts.ModelTorqueBody3D:panel_srp",
            "the component name carries the model"
        );
        assert_eq!(
            columns[0].1,
            vec![
                "panel_srp.torque_body_x_Nm",
                "panel_srp.torque_body_y_Nm",
                "panel_srp.torque_body_z_Nm",
            ]
        );
        assert_eq!(columns[1].0.as_ref(), "orts.ModelTorqueBody3D:panel_drag");
        assert!(columns[1].1[0].starts_with("panel_drag."));
    }

    /// Two models answering one name would otherwise be logged under one
    /// column, which reads as two samples of it and opens a second row.
    #[test]
    fn torque_columns_separate_models_that_share_a_name() {
        let columns = torque_columns(["thruster", "thruster", "other", "thruster"]);
        let names: Vec<&str> = columns.iter().map(|(name, _)| name.as_ref()).collect();
        assert_eq!(
            names,
            vec![
                "orts.ModelTorqueBody3D:thruster",
                "orts.ModelTorqueBody3D:thruster.2",
                "orts.ModelTorqueBody3D:other",
                "orts.ModelTorqueBody3D:thruster.3",
            ],
            "the count is per name, so `other` does not shift the numbering"
        );
        assert!(columns[1].1[0].starts_with("thruster.2."));
    }

    /// A column name travels as part of an entity path in an `.rrd`, and that
    /// path does not carry every character back: `[`, `]`, `*` and `#` are
    /// lost, which a round trip measures
    /// (`a_per_model_torque_column_survives_the_file`). Keeping the names
    /// inside `[A-Za-z0-9_.]` is what makes them survive.
    #[test]
    fn torque_column_names_use_only_characters_a_file_returns() {
        for (name, fields) in torque_columns(["panel_srp", "panel_srp", "a b*c[1]#2"]) {
            let tail = name
                .split(':')
                .next_back()
                .expect("a model part")
                .to_string();
            for text in std::iter::once(tail).chain(fields) {
                assert!(
                    text.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.'),
                    "column name would not survive a file: {text:?}"
                );
            }
        }
    }

    /// Two models one substitution apart must not land in one column: their
    /// torques would be presented as a single model's, and the second write at
    /// a time point would open a row of its own.
    ///
    /// The repeat counter cannot cover this. It counts within one call, and the
    /// columns are built per satellite, so `a-b` on one satellite and `a_b` on
    /// another meet only in the CSV header.
    #[test]
    fn torque_columns_keep_names_apart_that_a_lossy_substitution_would_merge() {
        let distinct = [
            "a-b", "a_b", "a b", "a.b", "a/b", "AB", "ab", "_x2Db", "-b", "", "_", "unnamed",
        ];
        let mut keys: Vec<String> = distinct
            .iter()
            .map(|model| {
                torque_columns([*model])[0]
                    .0
                    .split(':')
                    .next_back()
                    .expect("a model part")
                    .to_string()
            })
            .collect();
        let before = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(
            keys.len(),
            before,
            "distinct model names collapsed into one column: {keys:?}"
        );
    }

    /// A model name is whatever the model says, and the column name ends up in
    /// a CSV header: a comma or a newline in one would split a row.
    #[test]
    fn torque_columns_keep_a_model_name_out_of_the_csv_syntax() {
        let columns = torque_columns(["a,b", "line\nbreak", "", "ok_1"]);
        let names: Vec<&str> = columns.iter().map(|(name, _)| name.as_ref()).collect();
        assert_eq!(
            names,
            vec![
                "orts.ModelTorqueBody3D:a_x2Cb",
                "orts.ModelTorqueBody3D:line_x0Abreak",
                "orts.ModelTorqueBody3D:_",
                "orts.ModelTorqueBody3D:ok_1",
            ]
        );
        for (_, fields) in &columns {
            for field in fields {
                assert!(
                    !field.contains(',') && !field.contains('\n'),
                    "field name would break a CSV row: {field:?}"
                );
            }
        }
    }
}
