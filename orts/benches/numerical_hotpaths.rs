//! Benchmark suite for numerical computation hot paths across `tobari`, `arika`,
//! `utsuroi`, and `orts`.
//!
//! Run:
//!   cargo bench -p orts --bench numerical_hotpaths

use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;

use arika::earth::eop::{NutationCorrections, PolarMotion, Ut1Offset};
use arika::earth::geodetic::Geodetic;
use arika::earth::iau2006::cip::cip_coordinates;
use arika::earth::{GcrsEopStorage, J2 as J2_EARTH, MU as MU_EARTH, R as R_EARTH};
use arika::epoch::Epoch;
use arika::frame::{Gcrs, Itrs, Rotation};
use criterion::{Criterion, criterion_group, criterion_main};
use nalgebra::Vector3;
use orts::OrbitalState;
use orts::orbital::OrbitalSystem;
use orts::orbital::gravity::PointMass;
use orts::orbital::kepler::KeplerianElements;
use orts::perturbations::{AtmosphericDrag, SphericalHarmonicGravity, ZonalGravity};
use tobari::gravity::{SphericalHarmonicCoefficients, SphericalHarmonicField};
use tobari::magnetic::{Igrf, MagneticFieldInput, MagneticFieldModel};
use tobari::{AtmosphereInput, AtmosphereModel, ConstantWeather, Nrlmsise00};
use utsuroi::{Dop853, DormandPrince, Tolerances};

struct ZeroEop;
impl Ut1Offset for ZeroEop {
    fn dut1(&self, _mjd: f64) -> f64 {
        0.0
    }
}
impl PolarMotion for ZeroEop {
    fn x_pole(&self, _mjd: f64) -> f64 {
        0.0
    }
    fn y_pole(&self, _mjd: f64) -> f64 {
        0.0
    }
}
impl NutationCorrections for ZeroEop {
    fn dx(&self, _mjd: f64) -> f64 {
        0.0
    }
    fn dy(&self, _mjd: f64) -> f64 {
        0.0
    }
}

fn load_geopotential_70x70() -> Arc<SphericalHarmonicCoefficients> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let gfc_path = manifest_dir.join("../tobari/tests/fixtures/orekit_geopotential_70x70.gfc");
    Arc::new(
        SphericalHarmonicCoefficients::from_icgem_file(&gfc_path, Some(70))
            .expect("load 70x70 gfc fixture"),
    )
}

fn leo_initial_state() -> OrbitalState {
    let elements = KeplerianElements {
        semi_major_axis: R_EARTH + 415.0,
        eccentricity: 0.001,
        inclination: 51.64_f64.to_radians(),
        raan: 0.5,
        argument_of_periapsis: 0.3,
        true_anomaly: 0.0,
    };
    let (pos, vel) = elements.to_state_vector(MU_EARTH);
    OrbitalState::new(pos, vel)
}

fn bench_spherical_harmonics(c: &mut Criterion) {
    let coeffs = load_geopotential_70x70();
    let field_20 = SphericalHarmonicField::new(Arc::clone(&coeffs), 20, 20).unwrap();
    let field_70 = SphericalHarmonicField::new(Arc::clone(&coeffs), 70, 70).unwrap();
    let pos = Vector3::new(4000.0, -3000.0, 5000.0);

    let mut group = c.benchmark_group("tobari_geopotential");
    group.bench_function("eval_20x20", |b| {
        b.iter(|| field_20.acceleration_body_fixed(black_box(&pos)))
    });
    group.bench_function("eval_70x70", |b| {
        b.iter(|| field_70.acceleration_body_fixed(black_box(&pos)))
    });
    group.finish();
}

fn bench_iau2006(c: &mut Criterion) {
    let utc = Epoch::from_gregorian(2024, 12, 9, 8, 15, 0.0);
    let tt = utc.to_tt();
    let t = tt.centuries_since_j2000();

    let mut group = c.benchmark_group("arika_iau2006");
    group.bench_function("cip_coordinates", |b| {
        b.iter(|| cip_coordinates(black_box(t)))
    });
    group.bench_function("gcrs_to_itrs_full_from_utc", |b| {
        b.iter(|| Rotation::<Gcrs, Itrs>::iau2006_full_from_utc(black_box(&utc), &ZeroEop))
    });
    group.finish();
}

fn bench_igrf(c: &mut Criterion) {
    let igrf = Igrf::earth();
    let utc = Epoch::from_gregorian(2025, 3, 15, 12, 0, 0.0);
    let input = MagneticFieldInput {
        geodetic: Geodetic {
            latitude: 35.68_f64.to_radians(),
            longitude: 139.76_f64.to_radians(),
            altitude: 415.0,
        },
        utc: &utc,
    };

    let mut group = c.benchmark_group("tobari_igrf");
    group.bench_function("field_ecef_deg13", |b| {
        b.iter(|| igrf.field_ecef(black_box(&input)))
    });
    group.finish();
}

fn bench_nrlmsise00(c: &mut Criterion) {
    let atmo = Nrlmsise00::new(ConstantWeather::new(150.0, 15.0));
    let utc = Epoch::from_gregorian(2024, 12, 9, 8, 15, 0.0);
    let input = AtmosphereInput {
        geodetic: Geodetic {
            latitude: 35.68_f64.to_radians(),
            longitude: 139.76_f64.to_radians(),
            altitude: 415.0,
        },
        utc: &utc,
    };

    let mut group = c.benchmark_group("tobari_nrlmsise00");
    group.bench_function("density_415km", |b| {
        b.iter(|| atmo.density(black_box(&input)))
    });
    group.finish();
}

fn bench_propagation(c: &mut Criterion) {
    let coeffs = load_geopotential_70x70();
    let field_20 = Arc::new(SphericalHarmonicField::new(Arc::clone(&coeffs), 20, 20).unwrap());
    let epoch = Epoch::from_gregorian(2024, 12, 9, 8, 15, 0.0);
    let init = leo_initial_state();
    let tol = Tolerances {
        atol: 1e-10,
        rtol: 1e-8,
    };

    let mut group = c.benchmark_group("orts_propagation");
    group.sample_size(20);

    // 1) SimpleEci + J2 + NRLMSISE-00, 1 day, DormandPrince (orbital_lifetime-style)
    let sys_lifetime = OrbitalSystem::new(MU_EARTH, Box::new(PointMass))
        .with_model(ZonalGravity::new(MU_EARTH, R_EARTH, J2_EARTH, None, None))
        .with_epoch(epoch)
        .with_body_radius(R_EARTH)
        .with_model(
            AtmosphericDrag::for_earth(Some(0.015))
                .with_atmosphere(Box::new(Nrlmsise00::new(ConstantWeather::new(170.0, 15.0)))),
        );

    group.bench_function("simple_eci_j2_nrlmsise00_1day_dp45", |b| {
        b.iter(|| {
            let mut stepper =
                DormandPrince.stepper(&sys_lifetime, init.clone(), 0.0, 10.0, tol.clone());
            stepper
                .advance_to(
                    86400.0,
                    |_, _| {},
                    |_, _| std::ops::ControlFlow::<()>::Continue(()),
                )
                .unwrap();
            black_box(stepper.state().clone())
        })
    });

    // 2) GCRS + 20x20 SphericalHarmonicGravity + NRLMSISE-00, 1 orbit (5400s), DOP853
    let init_gcrs = OrbitalState::<Gcrs>::new_in_frame(*init.position(), *init.velocity());
    let sys_gcrs = OrbitalSystem::<Gcrs>::new(field_20.gm(), Box::new(PointMass))
        .with_epoch(epoch)
        .with_body_radius(R_EARTH)
        .with_model(SphericalHarmonicGravity::<Gcrs>::new(
            Arc::clone(&field_20),
            GcrsEopStorage::new(ZeroEop),
        ))
        .with_model(
            AtmosphericDrag::<Gcrs>::for_earth_in_frame(Some(0.015), GcrsEopStorage::new(ZeroEop))
                .with_atmosphere(Box::new(Nrlmsise00::new(ConstantWeather::new(170.0, 15.0)))),
        );

    group.bench_function("gcrs_sh20x20_nrlmsise00_1orbit_dop853", |b| {
        b.iter(|| {
            let mut stepper = Dop853.stepper(&sys_gcrs, init_gcrs.clone(), 0.0, 30.0, tol.clone());
            stepper
                .advance_to(
                    5400.0,
                    |_, _| {},
                    |_, _| std::ops::ControlFlow::<()>::Continue(()),
                )
                .unwrap();
            black_box(stepper.state().clone())
        })
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_spherical_harmonics,
    bench_iau2006,
    bench_igrf,
    bench_nrlmsise00,
    bench_propagation,
);
criterion_main!(benches);
