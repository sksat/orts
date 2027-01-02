"""NASA's Apollo models, drawn in front of the view from the spacecraft.

The recording has the trajectory of the command module alone. Here, when parts
separate and dock is the real time; how far they go apart, how fast they turn and
which way the craft faces are made up to show it. The sunlight is real again.

Models: https://science.nasa.gov/3d-resources/ (apollo-soyuz and
apollo-lunar-module). NASA has no model of the command and service modules alone,
so they are taken out of the one docked to a Soyuz. The lunar module's legs are
always out; the crew unfolded them just before the undocking. The launch vehicle
is built in `saturn_v.py`, as NASA's model of it is 10 m too short and has other
colours than the one that flew.
"""
import numpy as np
import pyvista as pv
import trimesh
import vtk

import saturn_v
from launch_view import INSERTION
from plot_common import download_cached

_NASA = "https://assets.science.nasa.gov/content/dam/science/cds/3d/resources/model"
_MODELS = {
    "apollo_soyuz.glb": f"{_NASA}/apollo-soyuz/Apollo%20Soyuz.glb",
    "lunar_module.glb": f"{_NASA}/apollo-lunar-module/Apollo%20Lunar%20Module.glb",
}


def _get(hours, minutes, seconds=0.0):
    return hours + minutes / 60 + seconds / 3600


# Ground elapsed times [h].
# https://www.nasa.gov/wp-content/uploads/static/history/SP-4029/Apollo_11i_Timeline.htm
EVENTS = {
    "first stage separation": _get(0, 2, 42.30),
    "interstage jettison": _get(0, 3, 12.3),
    "escape tower jettison": _get(0, 3, 17.9),
    "second stage separation": _get(0, 9, 9.0),
    "CSM separation": _get(3, 15, 23.0),
    "docking": _get(3, 24, 3.7),
    "ejection": _get(4, 17, 3.0),
    "undocking": _get(100, 12),
    "ascent docking": _get(128, 3),
    "jettison": _get(130, 9, 31.2),
    "CM/SM separation": _get(194, 49, 12.7),
}


def in_sunlight(position, sun, bodies):
    """Whether no body, a (centre, radius) pair, is between the craft and the Sun.

    `sun` is a unit vector, as the Sun is far beyond all of them.
    """
    for centre, radius in bodies:
        to_body = np.asarray(centre) - position
        along = to_body @ sun
        if along > 0 and np.linalg.norm(to_body - along * sun) < radius:
            return False
    return True


# ---------------------------------------------------------------------------
# Where the parts are
# ---------------------------------------------------------------------------

# All along one axis, in metres from the middle of the command and service
# modules on the launch vehicle, positive to the command module's tip.
_TIP = 3.6  # from that middle to the tip, and from there back to the engine
_ADAPTER = 8.43  # from there to the S-IVB
_S_IVB = -_TIP - _ADAPTER  # front end of the S-IVB
_ROOF = _S_IVB + 6.65  # of the lunar module, standing on it
_DOCKED = _ROOF + _TIP - 0.5  # the tip has the docking tunnel where the cone ends

(_FIRST_STAGE, _INTERSTAGE, _TOWER, _SECOND_STAGE,
 _SEPARATION, _DOCKING, _EJECTION, _UNDOCKING, _RETURN, _JETTISON, _LAST) = EVENTS.values()
_SECOND, _MINUTE = 1 / 3600, 1 / 60
_ALWAYS = (-np.inf, np.inf)

_CSM_KEYS = [
    (_SEPARATION, 0.0, 0),
    (_SEPARATION + 1.5 * _MINUTE, 16.0, 0),
    (_SEPARATION + 4.5 * _MINUTE, 16.0, 180),
    (_SEPARATION + 5.5 * _MINUTE, 16.0, 180),
    (_DOCKING, _DOCKED, 180),
    (150.0, _DOCKED, 180),  # on the way home, to face the heat shield forward
    (175.0, _DOCKED, 360),
]


def _left_behind(at, seconds, gone):
    """Keys of a part of the launch vehicle that drops back, `gone` metres by then."""
    return ((-np.inf, at + seconds * _SECOND), [
        (at, _S_IVB, 0),
        (at + seconds / 3 * _SECOND, _S_IVB - gone / 6, 0),
        (at + seconds * _SECOND, _S_IVB - gone, 0),
    ])


_LM_KEYS = [
    (_UNDOCKING, _ROOF, 0),
    (_UNDOCKING + 8 * _MINUTE, _ROOF - 25.0, 0),
    (_UNDOCKING + 30 * _MINUTE, _ROOF - 200.0, 0),
]
# Of each part: when it is in the picture, and (time [h], position [m], turn
# [deg]), between which it moves evenly, as it does between firings.
PARTS = {
    "command module": (_ALWAYS, _CSM_KEYS),
    "service module": ((-np.inf, _LAST + 6 * _MINUTE), _CSM_KEYS + [
        (_LAST, _DOCKED, 360),
        (_LAST + 6 * _MINUTE, _DOCKED - 60.0, 420),
    ]),
    "first stage": _left_behind(_FIRST_STAGE, 10, 250.0),
    "interstage": _left_behind(_INTERSTAGE, 8, 200.0),
    "second stage": _left_behind(_SECOND_STAGE, 15, 300.0),
    "escape tower": ((-np.inf, _TOWER + 6 * _SECOND), [
        (_TOWER, _S_IVB, 0),
        (_TOWER + 2 * _SECOND, _S_IVB + 20.0, 0),
        (_TOWER + 6 * _SECOND, _S_IVB + 200.0, 0),
    ]),
    "S-IVB": ((-np.inf, _EJECTION + 20 * _MINUTE), [
        (_EJECTION, _S_IVB, 0),
        (_EJECTION + 4 * _MINUTE, _S_IVB - 30.0, 0),
        (_EJECTION + 20 * _MINUTE, _S_IVB - 400.0, 0),
    ]),
    "descent stage": ((_SEPARATION, _UNDOCKING + 30 * _MINUTE), _LM_KEYS),
    "ascent stage": ((_SEPARATION, _UNDOCKING + 30 * _MINUTE), _LM_KEYS),
    "returning ascent stage": ((_RETURN - 30 * _MINUTE, _JETTISON + 20 * _MINUTE), [
        (_RETURN - 30 * _MINUTE, _ROOF - 200.0, 0),
        (_RETURN - 10 * _MINUTE, _ROOF - 25.0, 0),
        (_RETURN, _ROOF, 0),
        (_JETTISON, _ROOF, 0),
        (_JETTISON + 5 * _MINUTE, _ROOF - 30.0, 20),
        (_JETTISON + 20 * _MINUTE, _ROOF - 200.0, 80),
    ]),
}
# The adapter's four panels fly off as the command and service modules leave.
_PANELS_GONE = _SEPARATION + 2 * _MINUTE

# What burns: from and to [h], the part it is on, the station where its nozzles
# end, length and radii at the two ends [m], colours of the edge and the core, and
# opacity. Hydrogen burns almost without a light.
_HYDROGEN = ("#9fc4ff", "#dbe8ff", 0.5)
_THIRD_BURN = ("S-IVB", saturn_v.THIRD_STAGE_NOZZLE, 14.0, (1.0, 4.0), *_HYDROGEN)
_FLAMES = [
    (0.0, _get(0, 2, 41.63), "first stage", saturn_v.TAIL, 110.0, (6.4, 12.0),
     "#ff8c1f", "#fff6d8", 0.97),
    (_get(0, 2, 44.0), _get(0, 9, 8.22), "second stage", saturn_v.SECOND_STAGE_NOZZLES,
     22.0, (3.7, 8.0), *_HYDROGEN),
    (_get(0, 9, 12.2), _get(0, 11, 42.6), *_THIRD_BURN),
    (_get(2, 44, 16.2), _get(2, 50, 3.0), *_THIRD_BURN),
]

# The middle [m] and the length [m] of what the picture shows.
_FRAMING = [
    (_FIRST_STAGE, -40.0, 118.0),
    (_FIRST_STAGE + 4 * _SECOND, -46.0, 140.0),
    (_FIRST_STAGE + 9 * _SECOND, -19.0, 76.0),
    (_INTERSTAGE, -19.0, 76.0),
    (_TOWER + 2 * _SECOND, -14.0, 90.0),
    (_TOWER + 7 * _SECOND, -21.0, 66.0),
    (_SECOND_STAGE, -21.0, 66.0),
    (_SECOND_STAGE + 5 * _SECOND, -27.0, 82.0),
    (_SECOND_STAGE + 14 * _SECOND, -12.0, 39.0),
    (INSERTION, -12.0, 39.0),
    (1.2, -12.0, 33.0),
    (_SEPARATION, -12.0, 33.0),
    (_SEPARATION + 1.5 * _MINUTE, -4.0, 53.0),
    (_SEPARATION + 5.5 * _MINUTE, -4.0, 53.0),
    (_DOCKING, -11.0, 34.0),
    (_EJECTION, -11.0, 34.0),
    (_EJECTION + 2 * _MINUTE, -15.0, 44.0),
    (_EJECTION + 5 * _MINUTE, -5.8, 19.0),
    (_UNDOCKING, -5.8, 19.0),
    (_UNDOCKING + 8 * _MINUTE, -16.3, 40.0),
    (_UNDOCKING + 14 * _MINUTE, _DOCKED, 12.0),
    (_RETURN - 14 * _MINUTE, _DOCKED, 12.0),
    (_RETURN - 10 * _MINUTE, -16.3, 40.0),
    (_RETURN, -3.8, 15.0),
    (_JETTISON, -3.8, 15.0),
    (_JETTISON + 4 * _MINUTE, -14.3, 38.0),
    (_JETTISON + 9 * _MINUTE, _DOCKED, 12.0),
    (_LAST, _DOCKED, 12.0),
    (_LAST + 2 * _MINUTE, _DOCKED - 9.0, 34.0),
    (_LAST + 5 * _MINUTE, _DOCKED + 2.0, 8.0),
]


def _between(keys, t_hours):
    keys = np.array(keys)
    return [np.interp(t_hours, keys[:, 0], column) for column in keys.T[1:]]


def placement(part, t_hours):
    """The part's position [m] and turn [deg], or None when it is not shown."""
    (since, until), keys = PARTS[part]
    return _between(keys, t_hours) if since <= t_hours < until else None


# ---------------------------------------------------------------------------
# What the parts look like
# ---------------------------------------------------------------------------

def _meshes(name):
    """The model's (node, material, mesh, texture or colour), with nodes in place."""
    scene = trimesh.load(download_cached(_MODELS[name], name), force="scene")
    meshes = []
    for node in scene.graph.nodes_geometry:
        transform, geometry = scene.graph[node]
        part = scene.geometry[geometry].copy()
        part.apply_transform(transform)
        mesh = pv.PolyData.from_regular_faces(part.vertices, part.faces)
        material = part.visual.material
        if material.baseColorTexture is not None:
            mesh.active_texture_coordinates = np.array(part.visual.uv)
            look = pv.Texture(np.array(material.baseColorTexture.convert("RGB")))
        else:
            colour = material.baseColorFactor
            look = (1.0, 1.0, 1.0) if colour is None else tuple(colour[:3] / 255)
        mesh = mesh.compute_normals(feature_angle=30, split_vertices=True)
        meshes.append((node, material.name, mesh, look))
    return meshes


def _to_metres(nose, side, scale, origin):
    """The transform with +x to the nose and `origin` of the model at 0."""
    nose, side = np.array(nose, float), np.array(side, float)
    matrix = np.eye(4)
    matrix[:3, :3] = scale * np.array([nose, side, np.cross(nose, side)])
    matrix[:3, 3] = -matrix[:3, :3] @ origin
    return matrix


_COMMAND_MODULE = {"blinn14SG"}
_SERVICE_MODULE = {"blinn11SG", "blinn4SG", "blinn13SG", "apollohorns_blin", "apollohorns_bli1"}
_DESCENT_STAGE = ("group31", "group73", "group74", "group75", "pCyl", "pCube3", "pPlane",
                  "polySurfa1")


def load_parts():
    """Each part's (mesh, look) in metres, about the point that `PARTS` places."""
    parts = {name: [] for name in PARTS}

    # The command module is 3.91 m across.
    csm = _to_metres([1, 0, 0], [0, 1, 0], 3.91 / 5.12, [-5.13, 0.23, -0.02])
    for _, material, mesh, look in _meshes("apollo_soyuz.glb"):
        for name, materials in [("command module", _COMMAND_MODULE),
                                ("service module", _SERVICE_MODULE)]:
            if material in materials:
                parts[name].append((mesh.transform(csm, inplace=False), look))

    # The footpads are 9.4 m apart. Its roof is at y = 4.64.
    lm = _to_metres([0, 1, 0], [1, 0, 0], 9.4 / 6.42, [0, 4.64, 0])
    for node, _, mesh, look in _meshes("lunar_module.glb"):
        piece = (mesh.transform(lm, inplace=False), look)
        if node.startswith(_DESCENT_STAGE):
            parts["descent stage"].append(piece)
        else:
            parts["ascent stage"].append(piece)
            parts["returning ascent stage"].append(piece)

    # About the front end of the third stage, like the adapter's panels.
    return parts | saturn_v.build()


# ---------------------------------------------------------------------------
# The picture
# ---------------------------------------------------------------------------

_VIEW_ANGLE = 30.0
_DISTANCE = 10.0  # from the camera to the craft
_LENGTH = 3.2  # in the picture, of what `_FRAMING` shows
_PLACE = (1.2, -0.9)  # right and up of the picture's centre
# The axis points right and towards the camera. At entry, where the camera looks
# ahead, that is the heat shield first.
_AXIS = np.array([0.78, 0.22, 0.58]) / np.linalg.norm([0.78, 0.22, 0.58])


def axes_from(x, y):
    """The rotation with `x` as its first axis and the second towards `y`."""
    z = np.cross(x, y)
    z = z / np.linalg.norm(z)
    return np.column_stack([x, np.cross(z, x), z])


def transform(rotation, position):
    matrix = np.eye(4)
    matrix[:3, :3], matrix[:3, 3] = rotation, position
    return matrix


def _turn(degrees):
    c, s = np.cos(np.radians(degrees)), np.sin(np.radians(degrees))
    return np.array([[c, 0, s], [0, 1, 0], [-s, 0, c]])


def flame_shells(length, radii, edge, core, opacity):
    """Cones along -x from the origin that fade to their end, one in another, so
    that the flame is thin at its edge. The innermost one comes first."""
    shells = 10
    for share in np.linspace(0.1, 1.0, shells):
        flame = pv.Cylinder(center=(-length / 2, 0, 0), direction=(1, 0, 0), radius=share,
                            height=length, resolution=32, capping=False).triangulate().subdivide(2)
        along = -flame.points[:, 0] / length
        flame.points[:, 1:] *= (radii[0] + along * (radii[1] - radii[0]))[:, None]
        colour = (np.array(pv.Color(core).int_rgb) * (1 - share**4)
                  + np.array(pv.Color(edge).int_rgb) * share**4)
        flame["colour"] = np.column_stack([
            np.tile(colour, (flame.n_points, 1)),
            # The line of sight crosses the front and the back of every shell.
            255 * (1 - (1 - opacity * (1 - along)) ** (1 / (2 * shells))),
        ]).round().astype(np.uint8)
        yield flame


def textured_actors(pieces):
    """An actor for each (mesh, look) of a part."""
    actors = []
    for mesh, look in pieces:
        actor = pv.Actor(mapper=pv.DataSetMapper(mesh))
        actor.mapper.scalar_visibility = False
        if isinstance(look, pv.Texture):
            actor.texture = look
            actor.prop.color = "white"
        else:
            actor.prop.color = look
        actor.prop.ambient, actor.prop.diffuse = 0.5, 0.75
        actors.append(actor)
    return actors


def flame_actors(*args):
    """Actors of `flame_shells`, which shine by themselves."""
    actors = []
    for flame in flame_shells(*args):
        actor = pv.Actor(mapper=pv.DataSetMapper(flame))
        actor.mapper.dataset.set_active_scalars("colour")
        actor.mapper.color_mode = "direct"
        actor.mapper.scalar_visibility = True
        actor.prop.lighting = False
        actors.append(actor)
    return actors


class SpacecraftLayer:
    """The craft, rendered over a plotter's scene.

    It has a layer of its own because metres are lost in the scene's single
    precision, which is 20 m at the Moon's distance.
    """

    def __init__(self, plotter):
        window = plotter.render_window
        self._renderer = vtk.vtkRenderer()
        self._renderer.SetLayer(window.GetNumberOfLayers())
        window.SetNumberOfLayers(window.GetNumberOfLayers() + 1)
        window.AddRenderer(self._renderer)
        camera = self._renderer.GetActiveCamera()
        camera.SetPosition(0, 0, 0)
        camera.SetFocalPoint(0, 0, -1)
        camera.SetViewUp(0, 1, 0)
        camera.SetViewAngle(_VIEW_ANGLE)
        camera.SetClippingRange(0.5, 200)
        self._sun = vtk.vtkLight()
        self._sun.SetPositional(False)
        self._renderer.AddLight(self._sun)
        self._actors = {name: self._add(pieces) for name, pieces in load_parts().items()}
        for k, (*_, length, radii, edge, core, opacity) in enumerate(_FLAMES):
            self._actors[f"flame {k}"] = flame_actors(length, radii, edge, core, opacity)
            for actor in self._actors[f"flame {k}"]:
                self._renderer.AddActor(actor)

    def _add(self, pieces):
        actors = textured_actors(pieces)
        for actor in actors:
            self._renderer.AddActor(actor)
        return actors

    def update(self, t_hours, camera, sun, sunlit, nose=None):
        """Draw the craft at `t_hours`, lit as the scene's camera sees it.

        It points to `nose`, or else, as it pleases the eye, to `_AXIS`.
        """
        look = camera.focal_point - camera.position
        look = look / np.linalg.norm(look)
        right = np.cross(look, camera.up)
        right /= np.linalg.norm(right)
        view = np.array([right, np.cross(right, look), -look])

        middle, length = _between(_FRAMING, t_hours)
        scale = _LENGTH / length
        if nose is None:
            axes = axes_from(_AXIS, np.array([0.0, 1.0, 0.0]))
        else:
            axes = axes_from(view @ nose, np.array([0.0, 0.0, 1.0]))
        picture = transform(scale * axes, 0.0)
        picture[:3, 3] = (*_PLACE, -_DISTANCE) - picture[:3, 0] * middle

        for name in PARTS:
            placed = placement(name, t_hours)
            self._place(name, placed and picture @ transform(_turn(placed[1]), (placed[0], 0, 0)))
        for k in range(4):
            away = max(0.0, t_hours - _SEPARATION) / _SECOND
            outwards = np.radians(45 + 90 * k)
            # Forward and out, at the 5 mph that the springs gave them.
            position = (_S_IVB + 0.8 * away, 1.5 * away * np.cos(outwards), 1.5 * away * np.sin(outwards))
            self._place(f"panel {k}", picture @ transform(_turn(2.0 * away), position)
                        if t_hours < _PANELS_GONE else None)

        for k, (since, until, part, nozzles, *_) in enumerate(_FLAMES):
            placed = placement(part, t_hours)
            burns = placed is not None and since <= t_hours < until
            self._place(f"flame {k}", picture @ transform(np.eye(3), (placed[0] + saturn_v.position(nozzles), 0, 0))
                        if burns else None)

        self._sun.SetPosition(*(view @ sun))
        self._sun.SetFocalPoint(0, 0, 0)
        self._sun.SetIntensity(1.0 if sunlit else 0.0)

    def _place(self, name, matrix):
        for actor in self._actors[name]:
            actor.visibility = matrix is not None
            if matrix is not None:
                actor.user_matrix = matrix
