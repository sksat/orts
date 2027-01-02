use nalgebra::{Matrix3, Vector3};

/// Where the mass of a spacecraft is, at one value of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassProperties {
    /// Centre of mass [m], in body axes, from the point that positions on the
    /// spacecraft are measured from.
    pub center_of_mass: Vector3<f64>,
    /// Inertia tensor about the centre of mass [kg·m²], in body axes.
    ///
    /// The off-diagonal elements are those of the tensor: `-∫xy dm`, and not the
    /// products of inertia `∫xy dm`.
    pub inertia: Matrix3<f64>,
}

/// The centre of mass and the inertia tensor of a spacecraft as functions of its
/// mass, which change as it burns propellant.
///
/// Both are interpolated linearly in the mass. Outside the masses given, those
/// of the nearest one hold.
///
/// An inertia tensor alone converts into a table that holds it at every mass,
/// with the centre of mass at the origin.
///
/// Every model that turns the spacecraft by a force at some place on it needs the
/// table that [`SpacecraftDynamics`](super::SpacecraftDynamics) has: without it
/// the model takes the torque about the origin. See `with_mass_properties` of
/// [`Thruster`](super::Thruster), [`ThrusterAssemblyCore`](super::ThrusterAssemblyCore),
/// [`PanelDrag`](super::PanelDrag) and [`PanelSrp`](super::PanelSrp).
#[derive(Debug, Clone, PartialEq)]
pub struct MassPropertiesTable {
    /// By increasing mass [kg]. Never empty.
    rows: Vec<(f64, MassProperties)>,
    /// That of the only row, where there is one: the inertia then never changes.
    /// `None` too for a tensor that has no inverse, such as that of a thin rod,
    /// which has a gravity gradient but no rotation to propagate.
    inverse: Option<Matrix3<f64>>,
}

impl MassPropertiesTable {
    /// From the properties at each of some masses [kg], in any order.
    ///
    /// # Panics
    ///
    /// Panics if there is no row, if a mass is not a positive number or is given
    /// twice, if a centre of mass or an inertia tensor is not finite, and if an
    /// inertia tensor is not symmetric or not positive definite.
    pub fn new(rows: impl IntoIterator<Item = (f64, MassProperties)>) -> Self {
        let mut rows: Vec<_> = rows.into_iter().collect();
        assert!(!rows.is_empty(), "a table of mass properties needs a row");
        for (mass, properties) in &mut rows {
            assert!(
                mass.is_finite() && *mass > 0.0,
                "a mass must be a positive number, got {mass} kg"
            );
            assert!(
                properties.center_of_mass.iter().all(|x| x.is_finite()),
                "the centre of mass at {mass} kg is not finite"
            );
            let inertia = properties.inertia;
            assert!(
                inertia.iter().all(|x| x.is_finite()),
                "the inertia tensor at {mass} kg is not finite: {inertia}"
            );
            assert!(
                (inertia - inertia.transpose()).amax() <= 1e-9 * inertia.amax(),
                "the inertia tensor at {mass} kg is not symmetric: {inertia}"
            );
            // The rounding between the two halves goes, so that what is checked
            // here is what propagates.
            properties.inertia = (inertia + inertia.transpose()) / 2.0;
            assert!(
                properties.inertia.cholesky().is_some(),
                "the inertia tensor at {mass} kg is not positive definite: {inertia}"
            );
        }
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(
            rows.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "a mass is given twice"
        );
        Self::from_sorted(rows)
    }

    fn from_sorted(rows: Vec<(f64, MassProperties)>) -> Self {
        let inverse = match rows.as_slice() {
            [(_, only)] => only.inertia.try_inverse(),
            _ => None,
        };
        Self { rows, inverse }
    }

    /// The properties at a mass [kg].
    pub fn at(&self, mass: f64) -> MassProperties {
        let above = self.rows.partition_point(|(m, _)| *m <= mass);
        match (
            above.checked_sub(1).map(|i| &self.rows[i]),
            self.rows.get(above),
        ) {
            (Some((m0, p0)), Some((m1, p1))) => {
                let share = (mass - m0) / (m1 - m0);
                MassProperties {
                    center_of_mass: p0.center_of_mass.lerp(&p1.center_of_mass, share),
                    inertia: p0.inertia * (1.0 - share) + p1.inertia * share,
                }
            }
            (Some((_, nearest)), None) | (None, Some((_, nearest))) => *nearest,
            (None, None) => unreachable!("a table has a row"),
        }
    }

    /// # Panics
    ///
    /// Panics if the only tensor has no inverse. Those of several rows all have.
    pub(crate) fn assert_invertible(&self) {
        assert!(
            self.rows.len() > 1 || self.inverse.is_some(),
            "Inertia tensor must be invertible"
        );
    }

    /// The inertia tensor at a mass [kg], and its inverse.
    ///
    /// # Panics
    ///
    /// As [`assert_invertible`](Self::assert_invertible).
    pub(crate) fn inertia_and_inverse(&self, mass: f64) -> (Matrix3<f64>, Matrix3<f64>) {
        match self.inverse {
            Some(inverse) => (self.rows[0].1.inertia, inverse),
            None => {
                let inertia = self.at(mass).inertia;
                let inverse = inertia
                    .try_inverse()
                    .expect("Inertia tensor must be invertible");
                (inertia, inverse)
            }
        }
    }
}

/// Where the centre of mass is at a mass [kg], for a model that may have been
/// given a table: at the origin without one.
pub(super) fn center_of_mass(table: &Option<MassPropertiesTable>, mass: f64) -> Vector3<f64> {
    table
        .as_ref()
        .map_or_else(Vector3::zeros, |table| table.at(mass).center_of_mass)
}

/// The same inertia tensor at every mass.
impl From<Matrix3<f64>> for MassPropertiesTable {
    fn from(inertia: Matrix3<f64>) -> Self {
        // Not held to what `new` asks for: it is one tensor for all masses, and
        // so its row stands at none in particular.
        Self::from_sorted(vec![(
            1.0,
            MassProperties {
                center_of_mass: Vector3::zeros(),
                inertia,
            },
        )])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(mass: f64, x: f64, inertia: [f64; 3]) -> (f64, MassProperties) {
        (
            mass,
            MassProperties {
                center_of_mass: Vector3::new(x, 0.1, -0.2),
                inertia: Matrix3::from_diagonal(&Vector3::from(inertia)),
            },
        )
    }

    fn two() -> MassPropertiesTable {
        MassPropertiesTable::new([
            row(200.0, 3.0, [20.0, 60.0, 80.0]),
            row(100.0, 1.0, [10.0, 40.0, 50.0]),
        ])
    }

    #[test]
    fn between_two_masses_the_properties_are_between() {
        let quarter = two().at(125.0);
        assert!((quarter.center_of_mass - Vector3::new(1.5, 0.1, -0.2)).amax() < 1e-15);
        let expected = Matrix3::from_diagonal(&Vector3::new(12.5, 45.0, 57.5));
        assert!((quarter.inertia - expected).amax() < 1e-13);
    }

    #[test]
    fn at_a_given_mass_they_are_those_given() {
        assert_eq!(two().at(100.0), row(100.0, 1.0, [10.0, 40.0, 50.0]).1);
        assert_eq!(two().at(200.0), row(200.0, 3.0, [20.0, 60.0, 80.0]).1);
    }

    #[test]
    fn outside_the_masses_the_nearest_holds() {
        assert_eq!(two().at(-5.0), two().at(100.0));
        assert_eq!(two().at(1e6), two().at(200.0));
    }

    #[test]
    fn the_inverse_is_that_of_the_tensor_at_that_mass() {
        for mass in [100.0, 130.0, 200.0, 500.0] {
            let (inertia, inverse) = two().inertia_and_inverse(mass);
            assert_eq!(inertia, two().at(mass).inertia);
            assert!((inertia * inverse - Matrix3::identity()).amax() < 1e-14);
        }
    }

    #[test]
    fn a_tensor_alone_holds_at_every_mass() {
        let inertia = Matrix3::new(4.0, 1.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 6.0);
        let table = MassPropertiesTable::from(inertia);
        for mass in [-1.0, 0.5, 3e5] {
            assert_eq!(table.at(mass).inertia, inertia);
            assert_eq!(table.at(mass).center_of_mass, Vector3::zeros());
        }
    }

    #[test]
    #[should_panic(expected = "not finite")]
    fn a_tensor_that_is_not_finite_is_refused() {
        MassPropertiesTable::new([
            row(100.0, 0.0, [1.0, 2.0, 3.0]),
            row(200.0, 0.0, [f64::INFINITY, 2.0, 3.0]),
        ]);
    }

    #[test]
    #[should_panic(expected = "not symmetric")]
    fn a_tensor_that_is_not_symmetric_is_refused() {
        let mut bad = row(100.0, 0.0, [1.0, 2.0, 3.0]);
        bad.1.inertia[(0, 1)] = 0.5;
        MassPropertiesTable::new([bad]);
    }

    #[test]
    #[should_panic(expected = "not positive definite")]
    fn a_tensor_that_is_not_positive_definite_is_refused() {
        MassPropertiesTable::new([row(100.0, 0.0, [1.0, -2.0, 3.0])]);
    }

    #[test]
    #[should_panic(expected = "given twice")]
    fn a_mass_given_twice_is_refused() {
        MassPropertiesTable::new([
            row(100.0, 0.0, [1.0, 2.0, 3.0]),
            row(100.0, 1.0, [1.0, 2.0, 3.0]),
        ]);
    }
}
