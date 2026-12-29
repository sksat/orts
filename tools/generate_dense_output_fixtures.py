# /// script
# requires-python = ">=3.11"
# dependencies = ["scipy==1.16.2", "numpy"]
# ///
"""Print SciPy's interpolated states inside one step, as Rust table rows.

Reference for `interpolated_states_match_scipy` in utsuroi/src/sampling.rs. The
problem, start state and step width here must match the ones in that test.

Run with:  uv run tools/generate_dense_output_fixtures.py
"""

import numpy as np
from scipy.integrate import DOP853, RK45

T0 = 0.3
Y0 = np.array([1.0, 0.1, -0.2, 0.05, 1.1, 0.3])
WIDTH = 0.4
TIMES = (0.35, 0.5, 0.65)


def driven_kepler(t, s):
    drive = np.array([0.02 * np.sin(3 * t), 0.01 * np.cos(2 * t), 0.03 * np.sin(t)])
    return np.concatenate([s[3:], -s[:3] / np.linalg.norm(s[:3]) ** 3 + drive])


for name, method in (("DP45", RK45), ("DOP853", DOP853)):
    # Loose enough that the one step of WIDTH is accepted.
    s = method(driven_kepler, T0, Y0, 100.0, atol=1.0, rtol=1.0, first_step=WIDTH)
    s.step()
    assert abs(s.t - (T0 + WIDTH)) < 1e-15
    dense = s.dense_output()
    print(f"// {name}")
    for t in TIMES:
        print(f"({t}, [{', '.join(f'{v:.16e}' for v in dense(t))}]),")
