"""The film's schedule, and the parts of the craft in it. No rendering."""
import sys
from pathlib import Path

import numpy as np
import pytest

sys.path.insert(0, str(Path(__file__).parent))
import spacecraft_model as craft
from camera_policy import CUT_HOURS
from film import caption, frame_times, frame_times_around
from plot_common import states_at

AT = craft.EVENTS
SECOND = 1 / 3600
START, END = 0.63 * SECOND, 195.05


def position(part, t_hours):
    placed = craft.placement(part, t_hours)
    return None if placed is None else placed[0]


def test_film_runs_forward_from_end_to_end_in_three_and_a_half_minutes():
    times = frame_times(START, END, fps=30)
    assert len(times) == 210 * 30
    assert (times[0], times[-1]) == (START, END)
    assert np.all(np.diff(times) > 0)


@pytest.mark.parametrize("fps", [5, 30])
def test_single_frames_are_those_of_the_film_where_it_has_them(fps):
    times = frame_times(START, END, fps)
    for shown in [START, AT["docking"], 27.318, 80.399, 98.2, 150.0, END]:
        assert frame_times_around(shown, times) is times, shown
    for skipped in [0.2, 80.4, 110.0]:
        left_out = frame_times_around(skipped, times)
        assert left_out[-1] == skipped and left_out[0] >= START
        assert np.diff(left_out).max() < 10 * SECOND


@pytest.mark.parametrize("event", AT)
def test_events_are_slow_enough_to_see(event):
    times = frame_times(START, END, fps=30)
    around = np.diff(times)[np.searchsorted(times, AT[event]) - 1]
    assert around < 10 * SECOND
    assert caption(AT[event]) not in ("To the Moon", "Lunar orbit", "To Earth")


def test_parts_separate_and_dock_at_the_published_times():
    def gap(a, b, t):
        return position(a, t) - position(b, t)

    before, after = -SECOND, 60 * SECOND
    for event, ahead, behind in [
        ("CSM separation", "service module", "S-IVB"),
        ("ejection", "descent stage", "S-IVB"),
        ("undocking", "command module", "ascent stage"),
        ("jettison", "command module", "returning ascent stage"),
        ("CM/SM separation", "command module", "service module"),
    ]:
        t = AT[event]
        assert gap(ahead, behind, t + before) == pytest.approx(gap(ahead, behind, t))
        assert gap(ahead, behind, t + after) > gap(ahead, behind, t) + 1.0, event
    # These are gone within seconds.
    for event, ahead, behind in [
        ("first stage separation", "interstage", "first stage"),
        ("interstage jettison", "second stage", "interstage"),
        ("escape tower jettison", "escape tower", "command module"),
        ("second stage separation", "S-IVB", "second stage"),
    ]:
        t = AT[event]
        assert gap(ahead, behind, t + before) == pytest.approx(gap(ahead, behind, t))
        assert gap(ahead, behind, t + 3 * SECOND) > gap(ahead, behind, t) + 10.0, event
    for event, a, b in [("docking", "command module", "ascent stage"),
                        ("ascent docking", "command module", "returning ascent stage")]:
        t = AT[event]
        assert gap(a, b, t - after) > gap(a, b, t) + 1.0, event
        assert gap(a, b, t + after) == pytest.approx(gap(a, b, t))
    # Both dockings are roof to tip.
    assert gap("command module", "ascent stage", AT["docking"]) == pytest.approx(
        gap("command module", "returning ascent stage", AT["ascent docking"]))


def test_which_parts_are_there():
    def shown(t):
        return {part for part in craft.PARTS if craft.placement(part, t)}

    stack = {"first stage", "interstage", "second stage", "S-IVB", "service module",
             "command module", "escape tower"}
    assert shown(0.01) == stack
    assert shown(0.1) == stack - {"first stage", "interstage", "escape tower"}
    assert shown(1.0) == {"command module", "service module", "S-IVB"}
    assert shown(50.0) == {"command module", "service module", "descent stage", "ascent stage"}
    assert shown(110.0) == {"command module", "service module"}
    assert shown(129.0) == {"command module", "service module", "returning ascent stage"}
    assert shown(150.0) == {"command module", "service module"}
    assert shown(195.0) == {"command module"}


def test_shadow():
    sun, bodies = np.array([1.0, 0.0, 0.0]), [((0.0, 0.0, 0.0), 6.4)]
    assert craft.in_sunlight(np.array([7.0, 0.0, 0.0]), sun, bodies)
    assert not craft.in_sunlight(np.array([-7.0, 3.0, 0.0]), sun, bodies)
    assert craft.in_sunlight(np.array([-7.0, 6.5, 0.0]), sun, bodies)


def test_states_between_recorded_ones_stay_on_the_orbit():
    radius, rate = 6563.0, np.radians(4) / 60
    t = np.arange(0.0, 600.0, 60.0)

    def orbit(t):
        c, s = np.cos(rate * t), np.sin(rate * t)
        return np.column_stack([t, radius * c, radius * s, 0 * t,
                                -radius * rate * s, radius * rate * c, 0 * t])

    between = np.linspace(0.0, 540.0, 200)
    np.testing.assert_allclose(states_at(orbit(t), between), orbit(between), atol=1e-3)
