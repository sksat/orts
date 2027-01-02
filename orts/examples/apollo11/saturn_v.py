"""The Saturn V of Apollo 11, built from its dimensions and painted as in photos.

Heights are vehicle stations, in inches as the drawings have them: 1541 is where
the second stage stands on the first one.

Dimensions: Saturn V Flight Manual SA-504 (MSFC-MAN-504), figures 1-3, 4-1, 5-1
and 6-1. https://www.ibiblio.org/apollo/Documents/Saturn_V_Flight_Manual_SA_504.pdf
Paint: NASA's photos of the roll-out (624109main_1969-05-20-2_full) and of the
lift-off (6900553), to about 0.5 m. Of the cone between the second and the third
stage they show three quarters; the fourth is a guess.
"""
import numpy as np
import pyvista as pv
from PIL import Image, ImageDraw, ImageFont

INCH = 0.0254
FRONT = 3258  # the front end of the instrument unit, on the third stage
TAIL = -115  # the end of the first stage's nozzles
TIP = 4240  # of the escape tower
# Where the vehicle comes apart.
CUTS = {
    "first stage": (TAIL, 1564),
    "interstage": (1564, 1760),
    "second stage": (1760, 2746.5),
    "S-IVB": (2746.5, FRONT),
    "adapter": (FRONT, 3594),
}
# Radius [m] of the hull over the station.
_HULL = [(112, 5.03), (2519, 5.03), (2746.5, 3.30), (FRONT, 3.30), (3594, 1.96)]
# The nozzles' ends: of the five engines of the second stage and of the third's.
SECOND_STAGE_NOZZLES, THIRD_STAGE_NOZZLE = 1640, 2610

_WHITE, _BLACK, _RED = (238, 238, 234), (22, 22, 26), (178, 44, 36)
_METAL = (196, 199, 192)  # the bare, corrugated skirts
_BLUE = (38, 48, 98)
# Around the vehicle [deg], black panels are about 0 and every quarter on, and the
# fins half-way between them.
_QUARTERS = (0, 90, 180, 270)
_FINS = (45, 135, 225, 315)
_PER_INCH = 2  # texels


def position(station):
    """Metres ahead of the front end of the third stage."""
    return (station - FRONT) * INCH


def _radius(station):
    return np.interp(station, *np.transpose(_HULL))


# ---------------------------------------------------------------------------
# Paint
# ---------------------------------------------------------------------------

def _paint():
    """The hull from station 0 up to the adapter's top, unrolled: 360 degrees wide."""
    width, height = round(2 * np.pi * 198 * _PER_INCH), 3594 * _PER_INCH
    image = Image.new("RGB", (width, height), _WHITE)
    draw = ImageDraw.Draw(image)

    def box(low, high, middle=180.0, span=360.0):
        """Corners of stations and degrees, also for what crosses the seam."""
        for turn in (-360, 0, 360):
            left = (middle - span / 2 + turn) / 360 * width
            yield (left, height - high * _PER_INCH,
                   left + span / 360 * width - 1, height - low * _PER_INCH - 1)

    def fill(colour, *where):
        for corners in box(*where):
            draw.rectangle(corners, fill=colour)

    def write(text, top, pitch, size, middle):
        """Letters below one another, `size` inches high and `pitch` apart."""
        font = ImageFont.load_default(1.37 * size * _PER_INCH)
        for turn in (0, 360):
            for k, letter in enumerate(text):
                at = ((middle + turn) / 360 * width,
                      height - (top - size / 2 - k * pitch) * _PER_INCH)
                draw.text(at, letter, fill=_RED, font=font, anchor="mm",
                          stroke_width=2 * _PER_INCH, stroke_fill=_RED)

    for low, high in [(655, 912), (2387, 2519), (2746.5, 2830), (3100, 3166)]:
        fill(_METAL, low, high)
    # Corrugated.
    for x in range(0, width, 8 * _PER_INCH):
        draw.rectangle((x, height - 912 * _PER_INCH, x + 2 * _PER_INCH,
                        height - 655 * _PER_INCH), fill=(176, 179, 173))
    fill(_BLACK, 3166, FRONT)
    fill(_BLACK, 2826, 2836)
    fill(_BLACK, 1764, 1818)
    for quarter in _QUARTERS:
        fill(_BLACK, 0, 645, quarter, 45)
        fill(_BLACK, 1401, 1764, quarter, 45)
        write("UNITED STATES", 2358, 35.5, 27, quarter)
    # Quarters of the cone: white, black, and twice black in the lower half.
    fill(_BLACK, 2519, 2746.5, 113, 90)
    for middle in (203, 293):
        fill(_BLACK, 2519, 2632, middle, 90)

    for fin in _FINS:
        write("USA", 636, 82, 60, fin)
        for left, top, right, bottom in box(1114, 1201, fin, 45):
            stripe = (bottom - top) / 13
            for k in range(13):
                draw.rectangle((left, top + k * stripe, right, top + (k + 1) * stripe),
                               fill=_WHITE if k % 2 else _RED)
            right = left + 0.4 * (right - left)
            bottom = top + 7 * stripe
            draw.rectangle((left, top, right, bottom), fill=_BLUE)
            for row in range(9):
                for column in range(row % 2, 11, 2):
                    x = left + (column + 1) / 12 * (right - left)
                    y = top + (row + 1) / 10 * (bottom - top)
                    draw.ellipse((x - 2, y - 2, x + 2, y + 2), fill=_WHITE)
    return image


# ---------------------------------------------------------------------------
# Shapes: +x to the nose, metres from the front end of the third stage
# ---------------------------------------------------------------------------

def _turned(profile, start=0.0, stop=360.0, around=(0.0, 0.0), sides=96):
    """What the (x, radius) points sweep between two angles [deg] about an axis
    through (y, z)."""
    x, radius = np.transpose(np.asarray(profile, float))
    angle = np.radians(np.linspace(start, stop, round(sides * (stop - start) / 360) + 1))
    surface = pv.StructuredGrid(
        np.tile(x[:, None], (1, len(angle))),
        around[0] + np.outer(radius, np.cos(angle)),
        around[1] + np.outer(radius, np.sin(angle)),
    ).extract_surface(algorithm="dataset_surface")
    return surface.compute_normals(feature_angle=30, split_vertices=True)


def _shell(low, high, start=0.0, stop=360.0):
    """The hull between two stations, with the place of each point in the paint."""
    low = max(low, _HULL[0][0])
    stations = [low, *(s for s, _ in _HULL if low < s < high), high]
    # Each straight piece on its own, so that the edge between them stays sharp.
    pieces = []
    for a, b in zip(stations, stations[1:]):
        rows = np.linspace(a, b, 9)
        angle = np.linspace(start, stop, round(96 * (stop - start) / 360) + 1)
        grid = pv.StructuredGrid(
            np.tile(position(rows)[:, None], (1, len(angle))),
            np.outer(_radius(rows), np.cos(np.radians(angle))),
            np.outer(_radius(rows), np.sin(np.radians(angle))),
        )
        u, v = np.meshgrid(angle / 360, rows / 3594)
        grid["paint"] = np.column_stack([u.ravel("F"), v.ravel("F")])
        pieces.append(grid.extract_surface(algorithm="dataset_surface"))
    shell = pv.merge(pieces, merge_points=False).compute_normals(feature_angle=30)
    shell.active_texture_coordinates = np.array(shell["paint"])
    return shell


def _disc(station, bulge=0.0):
    """Closes the hull, bulging forward [m]."""
    edge = np.linspace(0, np.pi / 2, 9)
    radius = 0.985 * _radius(station)
    return _turned(np.column_stack([position(station) + bulge * np.cos(edge), radius * np.sin(edge)]))


def _nozzle(end, mount, length, throat, exit_radius, around=(0.0, 0.0)):
    """A bell that opens to station `end`, and the engine from it to `mount`."""
    along = np.linspace(0, 1, 12)
    bell = throat + (exit_radius - throat) * along ** 0.6
    x = position(end) + length * (1 - along)
    return [_turned(np.column_stack([x, bell]), around=around, sides=32),
            _turned([(x[0], throat), (x[0] + 0.1 * length, 1.5 * throat),
                     (position(mount), 1.5 * throat)], around=around, sides=24)]


def _at(radius, angle):
    return radius * np.cos(np.radians(angle)), radius * np.sin(np.radians(angle))


def _fin(angle):
    """A plate that sweeps back, and the fairing over an engine that carries it."""
    y, z = _at(4.6, angle)
    lean = np.linspace(0, 1, 9)
    # Its axis runs out from inside the hull.
    fairing = _turned([(position(390 - 330 * k), 0.02 + 2.35 * k) for k in lean],
                      angle - 100, angle + 100, sides=48)
    drift = (fairing.points[:, 0] - position(390)) / (position(60) - position(390))
    fairing.points[:, 1] += y * (0.94 + 0.06 * drift)
    fairing.points[:, 2] += z * (0.94 + 0.06 * drift)
    outline = np.array([(210, 5.2), (135, 9.6), (70, 9.6), (75, 6.2)])  # from inside the fairing
    across = np.array(_at(0.12, angle + 90))
    corners = [(position(s), *(np.array(_at(r, angle)) + side * across))
               for side in (-1, 1) for s, r in outline]
    faces = np.hstack([[4, 0, 1, 2, 3], [4, 7, 6, 5, 4], *(
        [4, k, (k + 1) % 4, (k + 1) % 4 + 4, k + 4] for k in range(4))])
    plate = pv.PolyData(np.array(corners), faces).compute_normals(feature_angle=30, split_vertices=True)
    return fairing, plate


def _blister(low, high, angle, out, size):
    """A streamlined cover on the hull: of a pipe, or of small motors."""
    y, z = _at(out, angle)
    blister = pv.ParametricEllipsoid((high - low) / 2 * INCH, size, size,
                                     u_res=24, v_res=24, w_res=24)
    return blister.translate((position((low + high) / 2), y, z), inplace=False)


def _tower():
    """The escape tower, on the cover that it pulls off the command module."""
    cover = (12.9, 15.6)
    white = [_turned([(cover[0], 2.05), (13.4, 2.05), (cover[1], 0.6), (cover[1] + 0.3, 0.0)]),
             _turned([(18.6, 0.0), (18.6, 0.66), (19.3, 0.33), (23.9, 0.33), (24.5, 0.2),
                      (position(TIP), 0.0)], sides=32)]
    low, high = (cover[1] - 0.3, 0.62), (18.7, 0.42)
    dark = []
    for a in _FINS:
        foot, head = [(x, *_at(r, a)) for x, r in (low, high)]
        next_foot, next_head = [(x, *_at(r, a + 90)) for x, r in (low, high)]
        middle, next_middle = [tuple((np.array(p) + q) / 2) for p, q in
                               [(foot, head), (next_foot, next_head)]]
        for start, end in [(foot, head), (middle, next_middle), (foot, next_middle),
                           (middle, next_head)]:
            dark.append(pv.Line(start, end).tube(radius=0.05, n_sides=8))
    return white, dark


def build():
    """Each part's (mesh, texture or colour); the adapter's quarters are "panel k"."""
    paint = pv.Texture(np.array(_paint()))
    paint.mipmap = paint.interpolate = True
    white, black, metal, steel, soot = [
        tuple(np.array(c) / 255) for c in (_WHITE, _BLACK, _METAL, (150, 148, 144), (62, 58, 56))]
    parts = {name: [(_shell(*cut), paint)] for name, cut in CUTS.items() if name != "adapter"}
    for k in range(4):
        parts[f"panel {k}"] = [(_shell(*CUTS["adapter"], 90 * k, 90 * k + 90), paint)]

    first = parts["first stage"]
    first += [(_disc(118), soot), (_disc(1500, 1.5), metal)]
    for around in [(0.0, 0.0), *(_at(4.62, fin) for fin in _FINS)]:
        bell, chamber = _nozzle(TAIL, 118, 4.7, 0.5, 1.8, around)
        # The wrapped extension is the darker half.
        half = position(TAIL) + 2.3
        first += [(bell.clip("x", origin=(half, 0, 0), invert=True), soot),
                  (bell.clip("x", origin=(half, 0, 0), invert=False), steel), (chamber, steel)]
    for fin in _FINS:
        fairing, plate = _fin(fin)
        first += [(fairing, white), (plate, metal)]

    second = parts["second stage"]
    second += [(_disc(1800), metal), (_disc(2519, 1.2), metal)]
    for around in [(0.0, 0.0), *(_at(2.67, quarter) for quarter in _FINS)]:
        second += [(mesh, steel) for mesh in _nozzle(SECOND_STAGE_NOZZLES, 1800, 2.4, 0.25, 1.0, around)]
    # Over the pipes from the hydrogen tank to the engines.
    second += [(_blister(1770, 1990, angle, 5.05, 0.38), white) for angle in (28, 100, 172, 244, 316)]

    third = parts["S-IVB"]
    third += [(_disc(2765), metal), (_disc(3215, 0.8), metal)]
    third += [(mesh, steel) for mesh in _nozzle(THIRD_STAGE_NOZZLE, 2765, 2.4, 0.25, 1.0)]
    third += [(_blister(2750, 2840, angle, 3.35, 0.45), white) for angle in (68, 248)]

    tower, truss = _tower()
    parts["escape tower"] = [(mesh, white) for mesh in tower] + [(mesh, metal) for mesh in truss]
    return parts
