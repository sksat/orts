"""The built Saturn V against the sizes in its flight manual. No rendering."""
import sys
from pathlib import Path

import numpy as np
import pytest

sys.path.insert(0, str(Path(__file__).parent))
import saturn_v
from saturn_v import CUTS, position

FOOT = 0.3048


@pytest.fixture(scope="module")
def parts():
    return saturn_v.build()


def ends(pieces):
    bounds = np.array([mesh.bounds for mesh, _ in pieces])
    return bounds[:, 0].min(), bounds[:, 1].max()


def test_sizes(parts):
    """Figure 1-3 of the manual."""
    low, high = zip(*map(ends, parts.values()))
    assert max(high) - min(low) == pytest.approx(363 * FOOT, abs=0.1)
    first = np.vstack([mesh.points for mesh, _ in parts["first stage"]])
    from_axis = np.hypot(first[:, 1], first[:, 2])
    assert 2 * from_axis.max() == pytest.approx(63 * FOOT, abs=0.1)  # over the fins
    hull = parts["first stage"][0][0].points
    assert 2 * np.hypot(hull[:, 1], hull[:, 2]).max() == pytest.approx(33 * FOOT, abs=0.05)
    hull = parts["S-IVB"][0][0].points
    assert 2 * np.hypot(hull[:, 1], hull[:, 2]).max() == pytest.approx(21.7 * FOOT, abs=0.05)
    assert position(1541) - position(saturn_v.TAIL) == pytest.approx(138 * FOOT, abs=0.1)
    assert position(2519) - position(1541) == pytest.approx(81.5 * FOOT, abs=0.1)


def test_the_hull_has_no_gaps(parts):
    cuts = list(CUTS.values())
    assert [low for low, _ in cuts[1:]] == [high for _, high in cuts[:-1]]
    for name, (low, high) in CUTS.items():
        for part in [f"panel {k}" for k in range(4)] if name == "adapter" else [name]:
            hull = parts[part][0][0].bounds
            # Below station 112 the first stage is engines.
            np.testing.assert_allclose(hull[:2], [position(max(low, 112)), position(high)], atol=1e-3)


def test_the_paint_reads_from_outside():
    """Unrolled, seen from outside with the nose up, degrees grow to the right."""
    paint = np.array(saturn_v._paint())
    height, width, _ = paint.shape
    at = lambda station, degrees: paint[round(height - station * saturn_v._PER_INCH),
                                        round(degrees / 360 * width)].tolist()
    black, white = list(saturn_v._BLACK), list(saturn_v._WHITE)
    for quarter in (0, 90, 180, 270):
        assert at(1500, quarter) == at(300, quarter + 10) == black
        assert at(1500, quarter + 45) == at(300, quarter + 45) == white
        # The flag's stars are on its left.
        assert at(1196, quarter + 45 - 20) == list(saturn_v._BLUE)
        assert at(1198, quarter + 45 + 15) == list(saturn_v._RED)
    # As the lift-off shows the cone from there: black below, white, black.
    for degrees, low, high in [(-30, black, white), (359, white, white), (1, white, white),
                               (60, white, white), (75, black, black), (150, black, black)]:
        assert (at(2560, degrees % 360), at(2700, degrees % 360)) == (low, high)
    # Across the seam.
    assert at(300, 1) == at(300, 359) == black


def test_fins_and_engines_are_attached(parts):
    for angle in (45, 135, 225, 315):
        fairing, plate = saturn_v._fin(angle)
        root = plate.points[np.hypot(plate.points[:, 1], plate.points[:, 2]) < 7.0]
        direction = np.array(saturn_v._at(1.0, angle))
        for x in np.unique(root[:, 0]):
            near = np.abs(fairing.points[:, 0] - x) < 0.6
            outermost = (fairing.points[near][:, 1:] @ direction).max()
            assert (root[root[:, 0] == x][:, 1:] @ direction).max() < outermost
    for stage, mount in [("first stage", 118), ("second stage", 1800), ("S-IVB", 2765)]:
        chambers = [mesh for mesh, _ in parts[stage]
                    if mesh.bounds[1] == pytest.approx(position(mount), abs=1e-3)
                    and mesh.length > 1.0 and np.ptp(mesh.points[:, 1]) < 2.0]
        assert len(chambers) == (1 if stage == "S-IVB" else 5)
