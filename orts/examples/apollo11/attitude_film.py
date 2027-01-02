"""Apollo 11's attitude as simulated, in three scenes: the burn into lunar orbit,
the slow roll of the second night, and the rest period in lunar orbit, with the
attitude held against the stars.

Usage: uv run python attitude_film.py            # apollo11_attitude.mp4
       uv run python attitude_film.py --frame 20 # one picture, 20 s into it

Which way the spacecraft, the Moon and the Sun are is from the simulation. Made
up: the flame, where it is seen from, how the lunar module is turned about the
long axis, and the size of the circle and the lines. The engine's own swivelling,
1.5 degrees at most in this burn, is not shown.
"""
import sys

import imageio
import numpy as np
import pyvista as pv
import vtk

from body_orientation import moon_to_gcrs
from plot_common import (OUTPUT_DIR, R_MOON, get_textures, load_attitudes,
                         parse_quality_arg, sun_direction_eci)
from plot_3d_pyvista import clock, make_textured_sphere, placed
from spacecraft_model import flame_actors, in_sunlight, load_parts, textured_actors, transform

FPS = 30
SIZE = (1280, 720)

# Metres along the body's x axis, from the middle of the command and service
# modules, which is at station 968.5 in.
MIDDLE_STATION = 968.5
LM_ROOF = 3.1
NOZZLE = -3.6
REACH = 24.0  # of the circle and the line to the nose, from the centre of mass

WHITE, BLUE, ORANGE, GREY = "#ffffff", "#6fb1ff", "#ff8a4c", "#9a9a94"
ECLIPTIC_NORTH = np.array([0.0, -np.sin(np.radians(23.439)), np.cos(np.radians(23.439))])


def rotation(q):
    """The matrix of a quaternion (w, x, y, z), from body axes to GCRS."""
    w, x, y, z = q / np.linalg.norm(q)
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - w * z), 2 * (x * z + w * y)],
        [2 * (x * y + w * z), 1 - 2 * (x * x + z * z), 2 * (y * z - w * x)],
        [2 * (x * z - w * y), 2 * (y * z + w * x), 1 - 2 * (x * x + y * y)],
    ])


def at(motion, t):
    """Position and attitude at `t`, between two states."""
    times, positions, attitudes = motion
    i = np.clip(np.searchsorted(times, t, side="right") - 1, 0, len(times) - 2)
    u = np.clip((t - times[i]) / (times[i + 1] - times[i]), 0, 1)
    a, b = attitudes[i], attitudes[i + 1]
    # Three degrees apart at most, where the chord is as good as the arc.
    attitude = a * (1 - u) + b * (u if a @ b > 0 else -u)
    return positions[i] * (1 - u) + positions[i + 1] * u, rotation(attitude)


def angle(a, b):
    return np.degrees(np.arccos(np.clip(a @ b / np.linalg.norm(a) / np.linalg.norm(b), -1, 1)))


def noses(motion):
    """Where the nose points in each state."""
    return np.array([rotation(q)[:, 0] for q in motion[2]])


def beside_orbit(motion, t, down):
    """Looking across the orbit and `down` degrees: the look, and what is up."""
    times, positions, _ = motion
    here = at(motion, t)[0]
    up = here / np.linalg.norm(here)
    across = np.cross(positions[0], at(motion, times[0] + 300.0)[0])
    across /= np.linalg.norm(across)
    look = np.cos(np.radians(down)) * across - np.sin(np.radians(down)) * up
    return look, up


class Stage:
    """The Moon in one layer, and the spacecraft and the lines in metres, about its
    centre of mass, in another."""

    def __init__(self, quality):
        self.plotter = pv.Plotter(off_screen=True, window_size=SIZE)
        self.plotter.set_background("black")
        self.plotter.remove_all_lights()
        [moon] = get_textures(quality, ["moon"])
        mesh, texture = make_textured_sphere((0, 0, 0), R_MOON / 1000, moon, 120, 240)
        self.moon = self.plotter.add_mesh(mesh, texture=texture, smooth_shading=True)
        self.moon.prop.ambient, self.moon.prop.diffuse, self.moon.prop.specular = 0.3, 0.8, 0
        self.near = vtk.vtkRenderer()
        window = self.plotter.render_window
        self.near.SetLayer(window.GetNumberOfLayers())
        window.SetNumberOfLayers(window.GetNumberOfLayers() + 1)
        window.AddRenderer(self.near)
        self.suns = [vtk.vtkLight(), vtk.vtkLight()]
        for sun, renderer in zip(self.suns, [self.plotter.renderer, self.near]):
            sun.SetPositional(False)
            renderer.AddLight(sun)

        parts = load_parts()
        # The model has its jets halfway between its axes, the spacecraft 7.25
        # degrees from them. Nothing else tells the model's sides apart.
        c, s = np.cos(np.radians(45 - 7.25)), np.sin(np.radians(45 - 7.25))
        jets = np.array([[1, 0, 0], [0, c, -s], [0, s, c]])
        facing = np.array([[-1, 0, 0], [0, 1, 0], [0, 0, -1]])
        self.parts = [
            (self._add(textured_actors(parts[name])), transform(turn, (x, 0, 0)))
            for name, turn, x in [
                ("command module", jets, 0), ("service module", jets, 0),
                ("ascent stage", facing, LM_ROOF), ("descent stage", facing, LM_ROOF),
            ]
        ]
        self.flame = self._add(flame_actors(9.0, (1.1, 2.6), "#ffb27a", "#fff1e0", 0.55))
        self.lines = []
        self.texts = [self._text(0.02, 0.92, 26), self._text(0.02, 0.05, 22)]
        # The first picture sets the camera by itself.
        self.plotter.screenshot(return_img=True)

    def _add(self, actors):
        for actor in actors:
            self.near.AddActor(actor)
        return actors

    def _text(self, x, y, size):
        mapper = vtk.vtkTextMapper()
        mapper.GetTextProperty().SetFontSize(size)
        mapper.GetTextProperty().SetColor(1, 1, 1)
        mapper.GetTextProperty().ShadowOn()
        actor = vtk.vtkActor2D()
        actor.SetMapper(mapper)
        actor.GetPositionCoordinate().SetCoordinateSystemToNormalizedDisplay()
        actor.GetPositionCoordinate().SetValue(x, y)
        self.near.AddViewProp(actor)
        return mapper

    def line(self, points, colour, radius=0.05, dashed=False):
        points = np.asarray(points, float)
        pieces = ([pv.lines_from_points(points)] if not dashed else
                  [pv.Line(a, a + 0.55 * (b - a)) for a, b in zip(points[:-1], points[1:])])
        for piece in pieces:
            actor = pv.Actor(mapper=pv.DataSetMapper(piece.tube(radius=radius)))
            actor.mapper.scalar_visibility = False
            actor.prop.color, actor.prop.lighting = colour, False
            self.near.AddActor(actor)
            self.lines.append(actor)

    def draw(self, t, position, attitude, look, up, *, near_moon, center_of_mass, fires, lines,
             texts, distance=46.0, middle=0.0, view_angle=30.0):
        """`position` [km] from the Moon if it is near, `look` and `up` in GCRS. The
        picture's middle is `middle` metres above the spacecraft's."""
        for actor in self.lines:
            self.near.RemoveActor(actor)
        self.lines = []
        for points, options in lines:
            self.line(points, **options)
        craft = transform(attitude, (0, 0, 0)) @ transform(np.eye(3), (-center_of_mass, 0, 0))
        for actors, place in self.parts:
            for actor in actors:
                actor.user_matrix = craft @ place
        for actor in self.flame:
            actor.visibility = bool(fires)
            actor.user_matrix = craft @ transform(np.eye(3), (NOZZLE, 0, 0))

        self.moon.visibility = near_moon
        if near_moon:
            self.moon.SetUserTransform(placed(moon_to_gcrs(t / 3600), -position / 1000))
        to_sun = sun_direction_eci(t / 3600)
        for sun in self.suns:
            sun.SetPosition(*to_sun)
            sun.SetFocalPoint(0, 0, 0)
        shaded = near_moon and not in_sunlight(position, to_sun, [(np.zeros(3), R_MOON)])
        self.suns[1].SetIntensity(0.0 if shaded else 1.0)
        cameras = [(self.plotter.renderer.GetActiveCamera(), np.zeros(3), look, (1e-3, 20.0)),
                   (self.near.GetActiveCamera(), middle * up - distance * look, middle * up, (1.0, 200.0))]
        for camera, where, towards, clipping in cameras:
            camera.SetPosition(*where)
            camera.SetFocalPoint(*towards)
            camera.SetViewUp(*up)
            camera.SetViewAngle(view_angle)
            camera.SetClippingRange(*clipping)
        for mapper, text in zip(self.texts, texts):
            mapper.SetInput(text)
        self.plotter.render()
        return self.plotter.screenshot(return_img=True)


def metres(station):
    return (station - MIDDLE_STATION) * 0.0254


class Burn:
    title = "LOI-1: the main engine brakes into lunar orbit"
    seconds = 12

    def __init__(self, motions, moon):
        self.motion = motions["loi1"]
        self.start, self.end = self.motion[0][[0, -1]]

    def draw(self, stage, t):
        position, attitude = at(self.motion, t)
        look, up = beside_orbit(self.motion, t, 13.0)
        burnt = (t - self.start) / (self.end - self.start)
        speed = (self.end - self.start) / self.seconds
        return stage.draw(
            t, position, attitude, look, up, near_moon=True,
            center_of_mass=metres(1038.6 + burnt * (1079.1 - 1038.6)), fires=t < self.end, lines=[],
            texts=[f"{self.title}\nGET {clock(t / 3600)}   {speed:.0f}x",
                   f"{t - self.start:.0f} s into the burn, {np.linalg.norm(position) - R_MOON:.0f} km up\n"
                   "The engine swivels to keep the thrust through the centre of mass"])


class Roll:
    title = "Second night: rolling slowly to even out the Sun's heat"
    seconds = 15
    shown = 7200.0

    def __init__(self, motions, moon):
        self.motion = motions["roll_median"]
        self.traces = [(motion[0], REACH * noses(motion), colour) for motion, colour in
                       [(motions["roll_most"], BLUE), (self.motion, ORANGE)]]
        self.start = self.motion[0][0]
        self.end = self.start + self.shown
        # From ahead and the side, with the Sun behind the left shoulder.
        sun = sun_direction_eci(self.start / 3600)
        aside = np.cross(ECLIPTIC_NORTH, sun)
        level = 0.75 * sun + 0.66 * aside
        self.look = -(0.62 * level / np.linalg.norm(level) + 0.78 * ECLIPTIC_NORTH)
        self.held = rotation(self.motion[2][0])[:, 0]
        self.circle = self._circle(self.held)

    @staticmethod
    def _circle(middle):
        a = np.cross(middle, [1.0, 0.0, 0.0])
        a /= np.linalg.norm(a)
        around = np.linspace(0, 2 * np.pi, 73)[:, None]
        edge = np.cos(around) * a + np.sin(around) * np.cross(middle, a)
        ten = np.radians(10.0)
        return REACH * (np.cos(ten) * middle + np.sin(ten) * edge)

    def draw(self, stage, t):
        position, attitude = at(self.motion, t)
        lines = [
            (self.circle, dict(colour=GREY, radius=0.04, dashed=True)),
            ([(0, 0, 0), REACH * attitude[:, 0]], dict(colour=ORANGE, radius=0.03)),
        ]
        for times, trace, colour in self.traces:
            past = trace[times <= t]
            if len(past) > 1:
                lines.append((past, dict(colour=colour, radius=0.06)))
        off = angle(attitude[:, 0], self.held)
        return stage.draw(
            t, position, attitude, self.look, ECLIPTIC_NORTH, near_moon=False,
            center_of_mass=metres(1038.4), fires=False, lines=lines, distance=60.0, middle=13.0,
            texts=[f"{self.title}\nGET {clock(t / 3600)}   {self.shown / self.seconds:.0f}x",
                   f"Nose {off:.1f} deg from where it started, near the north of the ecliptic\n"
                   "Dashed: 10 deg, which the ground saw it stay well within\n"
                   "The rates before the roll are not known.  Orange, as drawn: the median of 33 tries.  Blue: the most"])


class Rest:
    title = "Crew asleep in lunar orbit: the autopilot holds the attitude against the stars"
    seconds = 16
    shown = 7200.0  # a revolution

    def __init__(self, motions, moon):
        self.motion, self.moon = motions["rest"], moon
        self.start = self.motion[0][0]
        self.end = self.start + self.shown
        # The camera keeps to the stars as well, and looks across the orbit, with
        # Earth straight down in the picture.
        self.look, _ = beside_orbit(self.motion, self.start, 0.0)
        earth = self.to_earth(self.start, at(self.motion, self.start)[0])
        earth -= (earth @ self.look) * self.look
        self.up = -earth / np.linalg.norm(earth)
        self.held = rotation(self.motion[2][0])[:, 0]

    def to_earth(self, t, position):
        times, positions = self.moon
        way = -np.array([np.interp(t, times, axis) for axis in positions.T]) - position
        return way / np.linalg.norm(way)

    def draw(self, stage, t):
        position, attitude = at(self.motion, t)
        to_earth = self.to_earth(t, position)
        # Where the Moon is in the way of Earth just as it can be of the Sun.
        in_view = in_sunlight(position, to_earth, [(np.zeros(3), R_MOON)])
        nose = attitude[:, 0]
        ahead = np.linspace(0, 13.0, 14)[:, None]
        down = np.linspace(4.0, 8.5, 8)[:, None]
        return stage.draw(
            t, position, attitude, self.look, self.up, near_moon=True,
            center_of_mass=metres(1081.5), fires=False, distance=22.0, view_angle=60.0,
            lines=[(ahead * self.held, dict(colour=GREY, radius=0.03, dashed=True)),
                   ([(0, 0, 0), 13.0 * nose], dict(colour=ORANGE, radius=0.03)),
                   (down * to_earth, dict(colour=BLUE if in_view else GREY, radius=0.05,
                                          dashed=not in_view))],
            texts=[f"{self.title}\nGET {clock(t / 3600)}   {self.shown / self.seconds:.0f}x",
                   f"Nose {angle(nose, self.held):.0f} deg from where it is held (dashed); "
                   "the jets fire at 10 deg about an axis\n"
                   "Earth is straight down: " + ("in view" if in_view else "behind the Moon")])


def main():
    quality = parse_quality_arg()
    frame = float(sys.argv[sys.argv.index("--frame") + 1]) if "--frame" in sys.argv else None
    motions, moon = load_attitudes()
    scenes = [scene(motions, moon) for scene in (Burn, Roll, Rest)]
    frames = [(scene, t) for scene in scenes
              for t in np.linspace(scene.start, scene.end, scene.seconds * FPS, endpoint=False)]
    if frame is not None and not 0 <= frame < len(frames) / FPS:
        sys.exit(f"The film is {len(frames) / FPS:g} s long: no picture at {frame:g} s")
    stage = Stage(quality)
    if frame is not None:
        scene, t = frames[int(frame * FPS)]
        imageio.imwrite(OUTPUT_DIR / f"test_attitude{frame:g}.png", scene.draw(stage, t))
        return
    out = OUTPUT_DIR / "apollo11_attitude.mp4"
    with imageio.get_writer(out, fps=FPS, quality=8) as film:
        for scene, t in frames:
            film.append_data(scene.draw(stage, t))
    print(f"Saved {out.name}")


if __name__ == "__main__":
    main()
