"""Reading and placing the simulated attitudes. No rendering."""
import sys
from pathlib import Path

import numpy as np
import pytest

sys.path.insert(0, str(Path(__file__).parent))
import attitude_film
import plot_common

# A quarter turn about z: the nose, the body's x axis, points along y.
HALF = np.sqrt(0.5)
QUARTER_ABOUT_Z = np.array([HALF, 0, 0, HALF])


def test_rotation_takes_body_axes_to_gcrs():
    turned = attitude_film.rotation(QUARTER_ABOUT_Z)
    assert turned @ [1, 0, 0] == pytest.approx([0, 1, 0])
    assert turned @ [0, 1, 0] == pytest.approx([-1, 0, 0])
    assert turned @ [0, 0, 1] == pytest.approx([0, 0, 1])


@pytest.mark.parametrize("sign", [1, -1])
def test_halfway_between_two_states(sign):
    """A quaternion and its negative are the same attitude."""
    two_degrees = np.radians(2.0) / 2
    after = sign * np.array([np.cos(two_degrees), 0, 0, np.sin(two_degrees)])
    motion = (np.array([10.0, 20.0]), np.array([[0.0, 0, 0], [4.0, 0, 0]]),
              np.array([[1.0, 0, 0, 0], after]))
    position, attitude = attitude_film.at(motion, 15.0)
    assert position == pytest.approx([2, 0, 0])
    one_degree = np.radians(1.0)
    assert attitude[:, 0] == pytest.approx([np.cos(one_degree), np.sin(one_degree), 0])


RECORDING = [
    "# entity,t[s],qw,qx,qy,qz,x[km],y[km],z[km]",
    "/world/moon,0,,,,,100,0,0",
    "/world/moon,10,,,,,110,0,0",
    "/world/loi1,5,0.5,-0.5,0.25,0.75,107,2,3",
    "/world/rest,5,1,0,0,0,107,2,3",
    "/world/roll_most,5,1,0,0,0,7,8,9",
    "/world/roll_median,5,1,0,0,0,7,8,9",
]


def test_a_recording_without_a_scene_is_to_be_written_again(monkeypatch, capsys):
    monkeypatch.setattr(plot_common, "_csv_lines", lambda path: RECORDING[:-1])
    with pytest.raises(SystemExit):
        plot_common.load_attitudes()
    assert "does not have roll_median" in capsys.readouterr().err


def test_attitudes_are_read_by_name_and_lunar_ones_from_the_moon(monkeypatch):
    monkeypatch.setattr(plot_common, "_csv_lines", lambda path: RECORDING)
    motions, moon = plot_common.load_attitudes()
    assert set(motions) == {"loi1", "rest", "roll_median", "roll_most"}
    times, positions, attitudes = motions["loi1"]
    assert times == pytest.approx([5])
    assert positions[0] == pytest.approx([2, 2, 3])
    assert attitudes[0] == pytest.approx([0.5, -0.5, 0.25, 0.75])
    assert motions["roll_median"][1][0] == pytest.approx([7, 8, 9])
    assert moon[0] == pytest.approx([0, 10])
    assert moon[1][1] == pytest.approx([110, 0, 0])
