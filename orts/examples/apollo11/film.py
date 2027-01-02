"""How the three and a half minutes of video are spent on the eight days of the flight.

The climb to orbit takes 12 minutes, coasting passes in hours per second, what
happens in minutes is slowed down to be seen, and most of the thirty orbits around the Moon are left out.
"""
import numpy as np

from launch_view import INSERTION
from spacecraft_model import EVENTS as AT

_SECOND = 1 / 3600
_START, _END = -np.inf, np.inf  # of the recording
# From and to a ground elapsed time [h], seconds of video, caption.
_SCENES = [
    (_START, 60 * _SECOND, 6, "Lift-off"),
    (60 * _SECOND, 155 * _SECOND, 4, "First stage"),
    (155 * _SECOND, 172 * _SECOND, 5, "Separation of the first stage"),
    (172 * _SECOND, 206 * _SECOND, 5, "Jettison of the interstage and the escape tower"),
    (206 * _SECOND, 540 * _SECOND, 4, "Second stage"),
    (540 * _SECOND, 566 * _SECOND, 5, "Separation of the second stage"),
    (566 * _SECOND, INSERTION, 4, "Third stage, to orbit"),
    (1.25, 2.70, 7, "Earth orbit"),
    (2.70, 2.90, 6, "Translunar injection"),
    (2.90, AT["CSM separation"] - 0.01, 3, "To the Moon"),
    (AT["CSM separation"] - 0.01, AT["docking"] + 0.02, 16, "Transposition and docking"),
    (AT["docking"] + 0.02, AT["ejection"] - 0.01, 3, "To the Moon"),
    (AT["ejection"] - 0.01, AT["ejection"] + 0.08, 6, "Ejection from the S-IVB"),
    (AT["ejection"] + 0.08, 75.60, 24, "To the Moon"),
    (75.60, 76.00, 5, "Lunar orbit insertion"),
    (76.00, 80.40, 12, "Lunar orbit"),
    (98.20, AT["undocking"] - 0.02, 6, "Lunar orbit"),
    (AT["undocking"] - 0.02, AT["undocking"] + 0.20, 7, "Undocking of the lunar module"),
    (AT["undocking"] + 0.20, 102.40, 6, "Lunar orbit"),
    (125.90, AT["ascent docking"] - 0.20, 6, "Lunar orbit"),
    (AT["ascent docking"] - 0.20, AT["ascent docking"] + 0.03, 7, "Docking of the ascent stage"),
    (AT["ascent docking"] + 0.03, AT["jettison"] - 0.02, 6, "Lunar orbit"),
    (AT["jettison"] - 0.02, AT["jettison"] + 0.15, 6, "Jettison of the ascent stage"),
    (133.30, 135.20, 6, "Lunar orbit"),
    (135.20, 135.60, 5, "Transearth injection"),
    (135.60, AT["CM/SM separation"] - 0.02, 24, "To Earth"),
    (AT["CM/SM separation"] - 0.02, AT["CM/SM separation"] + 0.08, 9,
     "Separation of the command and service modules"),
    (AT["CM/SM separation"] + 0.08, _END, 7, "To entry"),
]


def frame_times(start, end, fps):
    """The ground elapsed time [h] of each frame of a recording's video."""
    return np.concatenate([
        np.linspace(max(since, start), min(until, end), seconds * fps, endpoint=until > end)
        for since, until, seconds, _ in _SCENES])


def frame_times_around(t_hours, times):
    """Times for a camera schedule that has a frame at, or next to, `t_hours`.

    Those of the film where it shows that moment, so that the camera is the same.
    Where the film leaves it out, half an hour for the camera to settle.
    """
    if any(since <= t_hours < until for since, until, *_ in _SCENES):
        return times
    return np.linspace(max(t_hours - 0.5, times[0]), t_hours, 300)


def caption(t_hours):
    """What is going on at a ground elapsed time [h]."""
    return [text for since, _, _, text in _SCENES if since <= t_hours][-1]
