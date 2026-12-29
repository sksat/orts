# /// script
# requires-python = ">=3.11"
# dependencies = ["scipy==1.16.2", "numpy"]
# ///
"""Print SciPy's DOP853 error norm for single steps, as Rust table rows.

Reference for `composite_norm_matches_scipy` in
utsuroi/src/solver/dop853/mod.rs. SciPy's `DOP853` is an independent port of
Hairer's dop853.f. The problem, start state and tolerances here must match the
ones in that test.

Run with:  uv run tools/generate_dop853_norm_fixtures.py
"""

import numpy as np
from scipy.integrate import DOP853
from scipy.integrate._ivp.rk import rk_step

T0 = 0.3
Y0 = np.array([1.0, 0.1, -0.2, 0.05, 1.1, 0.3])
ATOL = 1e-9
RTOL = 1e-7


def driven_kepler(t, s):
    drive = np.array([0.02 * np.sin(3 * t), 0.01 * np.cos(2 * t), 0.03 * np.sin(t)])
    return np.concatenate([s[3:], -s[:3] / np.linalg.norm(s[:3]) ** 3 + drive])


for h in (0.8, 0.4, 0.2):
    s = DOP853(driven_kepler, T0, Y0, 100.0, atol=ATOL, rtol=RTOL, first_step=h)
    y_new, _ = rk_step(driven_kepler, T0, Y0, s.f, h, s.A, s.B, s.C, s.K)
    scale = ATOL + np.maximum(np.abs(Y0), np.abs(y_new)) * RTOL
    print(f"({h}, {s._estimate_error_norm(s.K, h, scale):.10e}),")
