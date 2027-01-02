"""Which way Earth and the Moon are turned, for placing their textures.

Each function gives the 3x3 rotation from body-fixed axes (x to longitude 0 on
the equator, z to the north pole) to GCRS, `t_hours` after range zero.
"""
import numpy as np

from plot_common import EPOCH_JD

J2000 = 2451545.0


def _rotation_z(angle):
    c, s = np.cos(angle), np.sin(angle)
    return np.array([[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]])


def earth_to_gcrs(t_hours):
    """Earth rotation angle about the celestial pole of 1969 (IERS Conventions
    2010, section 5.4), with UT1 = UTC. Nutation, 0.005° at most, is left out.
    """
    days = EPOCH_JD - J2000 + t_hours / 24.0
    turn = 2 * np.pi * ((0.7790572732640 + 1.00273781191135448 * days) % 1.0)
    # Precession has moved the pole along x only, to this order.
    x = np.radians(2004.191903 / 3600) * days / 36525.0
    z = np.sqrt(1.0 - x * x)
    tilt = np.array([[z, 0.0, x], [0.0, 1.0, 0.0], [-x, 0.0, z]])
    return tilt @ _rotation_z(turn)


def moon_to_gcrs(t_hours):
    """The Moon's pole and prime meridian (Archinal et al. 2011, Table 2), down
    to terms of 0.1°."""
    days = EPOCH_JD - J2000 + t_hours / 24.0
    e1, e2, e3 = np.radians([125.045 - 0.0529921 * days,
                             250.089 - 0.1059842 * days,
                             260.008 + 13.0120009 * days])
    ra = np.radians(269.9949 - 3.8787 * np.sin(e1) - 0.1204 * np.sin(e2)
                    + 0.0700 * np.sin(e3))
    dec = np.radians(66.5392 + 1.5419 * np.cos(e1) + 0.0239 * np.cos(e2)
                     - 0.0278 * np.cos(e3))
    meridian = np.radians(38.3213 + 13.17635815 * days + 3.5610 * np.sin(e1)
                          + 0.1208 * np.sin(e2) - 0.0642 * np.sin(e3))
    pole = np.array([np.cos(dec) * np.cos(ra), np.cos(dec) * np.sin(ra), np.sin(dec)])
    node = np.array([-np.sin(ra), np.cos(ra), 0.0])
    return np.column_stack([node, np.cross(pole, node), pole]) @ _rotation_z(meridian)
