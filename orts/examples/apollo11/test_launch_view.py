"""The climb as the recording has it (requires the RRD). No rendering."""
import sys
from pathlib import Path

import numpy as np
import pytest
from PIL import Image

sys.path.insert(0, str(Path(__file__).parent))
import launch_view
import plot_3d_pyvista
from body_orientation import earth_to_gcrs
from plot_common import R_EARTH, earth_radius_below, load_data, states_at


@pytest.fixture(scope="module")
def sat():
    return load_data()[0]


def angle(a, b):
    return np.degrees(np.arccos(np.clip(np.sum(a * b, axis=-1), -1.0, 1.0)))


def test_the_vehicle_points_where_nasa_says(sat):
    # Angle from the pad's vertical (`nasa.rs`, `PITCH`). Drag makes up to 1 degree.
    at = np.array([5.0, 60.0, 100.0, 130.0, 180.0])
    program = [0.0, 21.85, 48.62, 61.87, 69.71]
    pad = sat[0, 1:4] / np.linalg.norm(sat[0, 1:4])
    np.testing.assert_allclose(
        angle(launch_view.nose_directions(sat, at), pad), program, atol=1.5)


def test_the_pad_is_as_high_as_nasa_says(sat):
    pad = sat[0, 1:4]
    assert np.linalg.norm(pad) - earth_radius_below(pad) == pytest.approx(0.059, abs=0.005)


def test_the_climb_begins_at_the_pad_and_goes_to_the_right(sat):
    climb = sat[sat[:, 0] < launch_view.INSERTION * 3600 + 1]
    over_ground = launch_view.track_over_ground(climb[:, 1:4], climb[:, 0] / 3600)
    x, y, z = over_ground[0]
    assert np.degrees(np.arctan2(y, x)) == pytest.approx(-80.604, abs=0.01)
    assert np.degrees(np.arctan2(z, np.hypot(x, y))) == pytest.approx(28.447, abs=0.01)

    look, up, right = launch_view.side_view(climb[:, 1:4], climb[-1, 4:7])
    for a, b in [(look, up), (up, right), (right, look)]:
        np.testing.assert_allclose(np.sum(a * b, axis=1), 0.0, atol=1e-12)
    np.testing.assert_allclose(np.cross(look, up), right, atol=1e-12)
    speed_to_the_right = np.sum(climb[:, 4:7] * right, axis=1)
    assert np.all(speed_to_the_right > 0.35)


def test_states_between_recorded_ones_follow_the_climb(sat):
    """Leave every second state out, and get it back."""
    climb = sat[sat[:, 0] < launch_view.INSERTION * 3600 + 1]
    missing = climb[1:-1:2]
    between = states_at(climb[::2], missing[:, 0])
    assert np.linalg.norm(between[:, 1:4] - missing[:, 1:4], axis=1).max() < 0.1


def test_the_drawn_ground_is_at_its_height_around_the_pad(sat, tmp_path):
    """The flat triangles lie below the ellipsoid, and the pad is 59 m above it."""
    texture = tmp_path / "earth.png"
    Image.new("RGB", (2, 2)).save(texture)
    earth, _ = plot_3d_pyvista.make_textured_earth(R_EARTH / 1000.0, str(texture))
    pad = launch_view.track_over_ground(sat[:1, 1:4], sat[:1, 0] / 3600)[0]
    lon, lat = np.arctan2(pad[1], pad[0]), np.arcsin(pad[2] / np.linalg.norm(pad))
    for dlat, dlon in [(0, 0), (0.02, 0.01), (-0.13, 0.21), (1.0, -1.0)]:
        la, lo = lat + np.radians(dlat), lon + np.radians(dlon)
        up = np.array([np.cos(la) * np.cos(lo), np.cos(la) * np.sin(lo), np.sin(la)])
        drawn, _ = earth.ray_trace((0, 0, 0), up * 7.0)
        true = earth_radius_below(earth_to_gcrs(0.0) @ up * 7000.0)
        assert np.linalg.norm(drawn[0]) * 1000.0 == pytest.approx(true, abs=0.003)
