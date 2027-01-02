"""The climb to orbit: which way the vehicle points, and where to watch it from.

After it, the other views take over.
"""
import numpy as np

from body_orientation import earth_to_gcrs

INSERTION = 709.33 / 3600  # ground elapsed time [h]
PAD = (28.5, -80.6)  # latitude and longitude [deg], roughly
MU_EARTH = 398_600.4418  # [km^3/s^2]


def _unit(v):
    return v / np.linalg.norm(v, axis=-1, keepdims=True)


def nose_directions(sat, times):
    """Where the vehicle points at `times` [s]: along its thrust.

    That is what the velocity gains beyond gravity. Drag, less than a twentieth of
    it, is left in. Between two stages nothing burns, and the vehicle turns evenly.
    """
    climb = sat[sat[:, 0] <= INSERTION * 3600 + 1]
    middle = (climb[1:] + climb[:-1]) / 2
    gained = np.diff(climb[:, 4:7], axis=0) / np.diff(climb[:, :1], axis=0)
    position = middle[:, 1:4]
    gained += MU_EARTH * position / np.linalg.norm(position, axis=1, keepdims=True) ** 3
    burning = np.linalg.norm(gained, axis=1) > 2e-3
    return _unit(np.column_stack([np.interp(times, middle[burning, 0], column)
                                  for column in _unit(gained[burning]).T]))


def side_view(position, velocity):
    """Look, up and right of a camera beside the climb, which goes to the right.

    `velocity` is the last one, whose orbit the climb is in all along.
    """
    up = _unit(position)
    right = _unit(np.cross(np.cross(position[-1], velocity), up))
    return np.cross(up, right), up, right


def overview(position, look, up, done):
    """Focal point and camera of the overview, `done` of the climb (0 to 1)."""
    focal = position
    back = 1.2 + 3.8 * done
    return focal, focal + back * (0.75 * up - 0.66 * look)


def sky(altitude_km):
    """Colour of the sky: a guess, blue on the ground and black from 50 km on."""
    return np.array([0.36, 0.58, 0.88]) * np.exp(-(max(altitude_km, 0.0) / 16.0) ** 1.3)


def track_over_ground(position, t_hours):
    """Earth-fixed positions: what the climb passes over, while Earth turns."""
    return np.array([earth_to_gcrs(t).T @ p for t, p in zip(t_hours, position)])
