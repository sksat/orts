# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy>=1.24"]
# ///
"""Shared data loading and constants for Apollo 11 visualization scripts."""
import subprocess
import sys
from datetime import datetime
from pathlib import Path

import numpy as np

R_EARTH = 6378.137  # at the equator
FLATTENING = 1 / 298.257  # of Earth
R_MOON = 1737.4
# Range zero: the recording's times are ground elapsed times (GET).
EPOCH_UTC = datetime(1969, 7, 16, 13, 32, 0)
# EPOCH_UTC as a Julian Date, counted from J2000.0 (JD 2451545.0)
EPOCH_JD = 2451545.0 + (EPOCH_UTC - datetime(2000, 1, 1, 12)).total_seconds() / 86400

SCRIPT_DIR = Path(__file__).parent
CACHE_DIR = SCRIPT_DIR / ".cache"
OUTPUT_DIR = SCRIPT_DIR
RRD_PATH = SCRIPT_DIR / "apollo11.rrd"
ATTITUDE_RRD_PATH = SCRIPT_DIR / "apollo11_attitude.rrd"

# Texture URLs per quality level.
# "low" uses cached 2K JPGs (fast rendering, no download needed if cached).
# "high" uses an 8K JPG and a 16K TIF (converted to JPG on first download).
# Earth is NASA's Blue Marble 2002 with clouds. NASA now serves it only at 2K, so
# the 8K one is Wikimedia Commons' copy of the NASA original (public domain):
# https://commons.wikimedia.org/wiki/File:Land_ocean_ice_cloud_hires.jpg
TEXTURE_URLS = {
    "low": {
        "earth": ("https://assets.science.nasa.gov/content/dam/science/esd/eo/content-feature/bluemarble/images/land_ocean_ice_cloud_2048.jpg", "earth_2k.jpg"),
        "moon": ("https://assets.science.nasa.gov/content/dam/science/cds/svs/a000000/a004700/a004720/lroc_color_poles_1k.jpg", "moon_1k.jpg"),
    },
    "high": {
        "earth": ("https://upload.wikimedia.org/wikipedia/commons/6/6b/Land_ocean_ice_cloud_hires.jpg", "earth_8k.jpg"),
        "moon": ("https://assets.science.nasa.gov/content/dam/science/cds/svs/a000000/a004700/a004720/lroc_color_poles_16k.tif", "moon_16k.tif"),
    },
}
DEFAULT_QUALITY = "high"


def _outdated(path, what):
    print(f"{path.name} {what}. Write it again:\n"
          "  cargo run --example apollo11 -p orts --features rerun", file=sys.stderr)
    sys.exit(1)


def _csv_lines(path):
    """A recording as CSV, by the orts CLI. Its time has to be from the launch."""
    # Run from workspace root so cargo finds the correct Cargo.toml
    workspace_root = SCRIPT_DIR.parents[2]  # orts/examples/apollo11 → orts
    result = subprocess.run(
        ["cargo", "run", "--bin", "orts", "-q", "--",
         "convert", str(path), "--format", "csv"],
        capture_output=True, text=True,
        cwd=str(workspace_root),
    )
    if result.returncode != 0:
        print(result.stderr, file=sys.stderr)
        sys.exit(1)
    lines = result.stdout.strip().split("\n")
    epochs = [float(line.split("=")[1]) for line in lines if line.startswith("# epoch_jd =")]
    if not epochs or abs(epochs[0] - EPOCH_JD) * 86400 > 1:
        _outdated(path, f"does not count time from {EPOCH_UTC} UTC")
    return lines


def load_attitudes():
    """The motions in the recording of the attitudes: for each, its times [s],
    positions [km, GCRS] from the body it flies around, and quaternions (w, x, y, z)
    from body axes to GCRS. And the Moon's times and positions from Earth."""
    rows = {}
    names = []
    for line in _csv_lines(ATTITUDE_RRD_PATH):
        if line.startswith("# entity,"):
            names = [cell.split("[")[0] for cell in line[2:].split(",")]
        elif line and not line.startswith("#"):
            row = dict(zip(names, line.split(",")))
            columns = ["t", "x", "y", "z"] + (["qw", "qx", "qy", "qz"] if row["qw"] else [])
            rows.setdefault(row["entity"].split("/")[-1], []).append([float(row[c]) for c in columns])
    moon = np.array(rows.pop("moon"))
    motions = {}
    for name, motion in rows.items():
        motion = np.array(motion)
        t, position, attitude = motion[:, 0], motion[:, 1:4], motion[:, 4:]
        if not name.startswith("roll"):
            position = position - np.column_stack([np.interp(t, moon[:, 0], c) for c in moon.T[1:]])
        motions[name] = (t, position, attitude)
    missing = {"loi1", "roll_median", "roll_most", "rest"} - set(motions)
    if missing:
        _outdated(ATTITUDE_RRD_PATH, f"does not have {', '.join(sorted(missing))}")
    return motions, (moon[:, 0], moon[:, 1:])


def load_data(most=None):
    """Load trajectory CSV from RRD via orts CLI.

    `most` limits how many states of the spacecraft come back, for plots that
    grow heavy with each. Between 1200 of them it moves 30 degrees in lunar
    orbit, so the videos take all.
    """
    lines = _csv_lines(RRD_PATH)
    sat_rows, moon_rows = [], []
    for line in lines:
        if line.startswith("#") or not line:
            continue
        entity, *cells = line.split(",")
        numbers = tuple(float(c) for c in cells[:7] if c)
        if entity == "/world/celestial_body/moon":
            moon_rows.append(numbers)
        elif entity.startswith("/world/sat/"):
            sat_rows.append(numbers)
    sat = np.array(sat_rows)
    moon = np.array(moon_rows)
    if sat[0, 0] > 60:
        _outdated(RRD_PATH, "does not have the launch")
    if most is not None and len(sat) > most:
        sat = sat[np.linspace(0, len(sat) - 1, most).astype(int)]
    return sat, moon


def states_at(sat, times):
    """The spacecraft's rows of (t, x, y, z, vx, vy, vz) at `times` [s].

    States are a minute apart, in which it turns 4 degrees around Earth: the
    cubics between them go by the velocities, too.
    """
    i = np.clip(np.searchsorted(sat[:, 0], times, side="right") - 1, 0, len(sat) - 2)
    a, b = sat[i], sat[i + 1]
    span = (b[:, 0] - a[:, 0])[:, None]
    u = (np.asarray(times)[:, None] - a[:, :1]) / span
    p, q, v, w = a[:, 1:4], b[:, 1:4], a[:, 4:7] * span, b[:, 4:7] * span
    position = (p * (1 + 2 * u) * (1 - u) ** 2 + q * u**2 * (3 - 2 * u)
                + v * u * (1 - u) ** 2 - w * u**2 * (1 - u))
    velocity = 6 * (q - p) * u * (1 - u) + v * (1 - u) * (1 - 3 * u) + w * u * (3 * u - 2)
    return np.column_stack([times, position, velocity / span])


def compute_derived(sat, moon):
    """Compute all derived quantities from raw trajectory data."""
    t_h = sat[:, 0] / 3600
    sx, sy, sz = sat[:, 1], sat[:, 2], sat[:, 3]
    mt = moon[:, 0]
    mx = np.interp(sat[:, 0], mt, moon[:, 1])
    my = np.interp(sat[:, 0], mt, moon[:, 2])
    mz = np.interp(sat[:, 0], mt, moon[:, 3])
    r_earth = np.sqrt(sx**2 + sy**2 + sz**2)
    r_moon = np.sqrt((sx - mx)**2 + (sy - my)**2 + (sz - mz)**2)
    # Earth-Moon rotating frame
    em_dist = np.sqrt(mx**2 + my**2 + mz**2)
    ex = np.column_stack([mx / em_dist, my / em_dist, mz / em_dist])
    emv = np.column_stack([np.gradient(mx, t_h * 3600),
                           np.gradient(my, t_h * 3600),
                           np.gradient(mz, t_h * 3600)])
    ez = np.cross(np.column_stack([mx, my, mz]), emv)
    ez = ez / np.linalg.norm(ez, axis=1, keepdims=True)
    ey = np.cross(ez, ex)
    s_eci = np.column_stack([sx, sy, sz])
    rot_x = np.sum(s_eci * ex, axis=1) / em_dist
    rot_y = np.sum(s_eci * ey, axis=1) / em_dist
    # Moon-centered (time-varying)
    mc_x, mc_y, mc_z = sx - mx, sy - my, sz - mz
    velocity = sat[:, 4:7]
    # Over an hour, as the table of the Moon has one decimal of a metre.
    moon_velocity = np.column_stack([
        np.interp(sat[:, 0] + 1800, mt, column) - np.interp(sat[:, 0] - 1800, mt, column)
        for column in moon.T[1:]]) / (np.clip(sat[:, 0] + 1800, mt[0], mt[-1])
                                      - np.clip(sat[:, 0] - 1800, mt[0], mt[-1]))[:, None]
    return dict(
        v=velocity, v_moon=velocity - moon_velocity,
        t_h=t_h, sx=sx, sy=sy, sz=sz, mx=mx, my=my, mz=mz,
        r_earth=r_earth, r_moon=r_moon, rot_x=rot_x, rot_y=rot_y,
        mc_x=mc_x, mc_y=mc_y, mc_z=mc_z,
    )


def _earth_pole():
    """Precession has moved the pole of 1969 along x only, to this order. Nutation,
    0.005° at most, is left out."""
    x = np.radians(2004.191903 / 3600) * (EPOCH_JD - 2451545.0) / 36525.0
    return np.array([x, 0.0, np.sqrt(1.0 - x * x)])


EARTH_POLE = _earth_pole()  # In GCRS.


def earth_radius_below(position):
    """Earth's radius [km] in the direction of (..., 3) GCRS positions: 5 km less at
    the launch pad than at the equator."""
    position = np.asarray(position)
    sine = position @ EARTH_POLE / np.linalg.norm(position, axis=-1)
    return R_EARTH / np.sqrt(1 + ((1 - FLATTENING) ** -2 - 1) * sine**2)


def sun_direction_eci(t_hours):
    """Sun direction (unit vector) in GCRS at epoch + t_hours.

    Port of arika::sun::sun_direction_eci (Meeus Ch.25).
    Accuracy ~1 arcminute — sufficient for lighting.
    """
    jd = EPOCH_JD + t_hours / 24.0
    # Julian centuries from J2000.0
    t = (jd - 2451545.0) / 36525.0
    # Mean longitude [deg]
    l0 = 280.46646 + 36000.76983 * t
    # Mean anomaly [rad]
    m = np.radians(357.52911 + 35999.05029 * t)
    # Equation of center [deg]
    c = (1.9146 - 0.004817 * t) * np.sin(m) + 0.019993 * np.sin(2 * m)
    # Ecliptic longitude [rad], from the equinox of date back to that of J2000,
    # which is 0.43 degrees further in 1969 (5029.0966 arcseconds a century).
    lam = np.radians(l0 + c - 5029.0966 / 3600 * t)
    # Obliquity at J2000 [rad]
    eps = np.radians(23.439291)
    x = np.cos(lam)
    y = np.cos(eps) * np.sin(lam)
    z = np.sin(eps) * np.sin(lam)
    norm = np.sqrt(x**2 + y**2 + z**2)
    return np.array([x / norm, y / norm, z / norm])


def download_cached(url, name):
    """Download a file with local caching.  TIF files are auto-converted to JPG."""
    import urllib.request

    # For TIF URLs, convert to JPG after download
    jpg_name = name.rsplit(".", 1)[0] + ".jpg" if name.endswith(".tif") else None
    if jpg_name:
        jpg_path = CACHE_DIR / jpg_name
        if jpg_path.exists():
            return str(jpg_path)

    path = CACHE_DIR / name
    if path.exists() and jpg_name is None:
        return str(path)

    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    if not path.exists():
        print(f"  Downloading {name}...")
        # Wikimedia answers 403 to urllib's default User-Agent.
        opener = urllib.request.build_opener()
        opener.addheaders = [("User-Agent", "apollo11-example/1.0")]
        urllib.request.install_opener(opener)
        # A transfer that breaks off raises here and leaves no `path` behind.
        partial = path.with_name(path.name + ".part")
        urllib.request.urlretrieve(url, partial)
        partial.rename(path)

    if jpg_name:
        from PIL import Image
        print(f"  Converting {name} -> {jpg_name}...")
        img = Image.open(path)
        img.save(jpg_path, "JPEG", quality=95)
        return str(jpg_path)

    return str(path)


def get_textures(quality=None, bodies=("earth", "moon")):
    """Download the textures of `bodies` and return their paths, in that order.

    Args:
        quality: "low" (2K, fast) or "high" (8K/16K, slow). Defaults to DEFAULT_QUALITY.
    """
    q = quality or DEFAULT_QUALITY
    urls = TEXTURE_URLS[q]
    return tuple(download_cached(*urls[body]) for body in bodies)


def parse_quality_arg():
    """Parse --low / --high from sys.argv. Returns quality string."""
    import sys
    if "--low" in sys.argv:
        sys.argv.remove("--low")
        return "low"
    if "--high" in sys.argv:
        sys.argv.remove("--high")
        return "high"
    return DEFAULT_QUALITY
