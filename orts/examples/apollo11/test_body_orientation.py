"""The textures against the coordinates that NASA published. No rendering.

The craft is above these places in the recording (requires the RRD), so a body
turned wrongly shows it above another one.
"""
import sys
from pathlib import Path

import numpy as np
import pytest

sys.path.insert(0, str(Path(__file__).parent))
from body_orientation import earth_to_gcrs, moon_to_gcrs
from plot_common import load_data, sun_direction_eci


@pytest.fixture(scope="module")
def recording():
    return load_data()


# Ground elapsed time [s], latitude and longitude [deg]: `nasa.rs`.
@pytest.mark.parametrize("body, get, latitude, longitude", [
    ("moon", 272_990.4, -1.57, -169.58),  # LOI-1 ignition
    ("moon", 273_348.0, 0.16, 167.13),  # LOI-1 cut-off
    ("earth", 702_185.7, -3.19, 171.96),  # entry interface
])
def test_craft_is_above_the_published_place(recording, body, get, latitude, longitude):
    sat, moon = recording
    # States are at most a minute apart, which leaves the chord 0.02 degrees off.
    def at(rows):
        return np.array([np.interp(get, rows[:, 0], rows[:, k]) for k in (1, 2, 3)])

    position = at(sat) - (at(moon) if body == "moon" else 0.0)
    to_gcrs = {"moon": moon_to_gcrs, "earth": earth_to_gcrs}[body]
    x, y, z = to_gcrs(get / 3600).T @ position
    assert np.degrees(np.arctan2(z, np.hypot(x, y))) == pytest.approx(latitude, abs=0.05)
    assert np.degrees(np.arctan2(y, x)) == pytest.approx(longitude, abs=0.05)


@pytest.mark.parametrize("t_hours, expected", [
    # What `arika::sun::sun_direction_eci` gives.
    (0.0, [-0.41086114, 0.83644242, 0.36270815]),
    (100.0, [-0.47308709, 0.80829299, 0.35050113]),
    (195.0, [-0.53013086, 0.77792555, 0.33733234]),
])
def test_sun_is_in_the_axes_of_the_trajectory(t_hours, expected):
    # In those of 1969 it would be 7e-3 away.
    np.testing.assert_allclose(sun_direction_eci(t_hours), expected, atol=1e-4)
