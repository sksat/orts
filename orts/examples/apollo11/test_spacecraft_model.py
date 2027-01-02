"""The spacecraft's exhaust. No rendering."""
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).parent))
import spacecraft_model


@pytest.mark.parametrize("opacity", [0.97, 0.5])
def test_exhaust_is_as_opaque_as_stated(opacity):
    """Along a line of sight through the axis, halfway down the exhaust."""
    seen_through = 1.0
    for shell in spacecraft_model.flame_shells(20.0, (4.0, 8.0), "#ffffff", "#ffffff", opacity):
        _, cells = shell.ray_trace((-10.01, -50.0, 0.03), (-10.01, 50.0, 0.03))
        for cell in cells:
            # The ray passes at the corners nearest the nozzle, the most opaque.
            alpha = shell["colour"][shell.get_cell(cell).point_ids, 3].max() / 255
            seen_through *= 1 - alpha
    assert 1 - seen_through == pytest.approx(opacity / 2, abs=0.03)
