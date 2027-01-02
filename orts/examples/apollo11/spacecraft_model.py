"""NASA's Apollo models, drawn in front of the view from the spacecraft.

The recording has the trajectory of the command module alone. Here, when parts
separate and dock is the real time; how far they go apart, how fast they turn and
which way the craft faces are made up to show it. The sunlight is real again.

Models: https://science.nasa.gov/3d-resources/ (apollo-soyuz, apollo-lunar-module
and saturn-v). NASA has no model of the command and service modules alone, so
they are taken out of the one docked to a Soyuz. The lunar module's legs are
always out; the crew unfolded them just before the undocking.
"""
import numpy as np
import pyvista as pv
import trimesh
import vtk

from launch_view import INSERTION
from plot_common import download_cached

_NASA = "https://assets.science.nasa.gov/content/dam/science/cds/3d/resources/model"
_MODELS = {
    "apollo_soyuz.glb": f"{_NASA}/apollo-soyuz/Apollo%20Soyuz.glb",
    "lunar_module.glb": f"{_NASA}/apollo-lunar-module/Apollo%20Lunar%20Module.glb",
    "saturn_v.glb": f"{_NASA}/saturn-v/Saturn%20V.glb",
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
_ADAPTER = 6.1  # length of the adapter between them and the S-IVB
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

# The launch vehicle's model, along its height: where the parts begin and end, and
# the third stage's front end. Its first two stages are shorter than in reality.
_HEIGHTS = {
    "first stage": (-1.0, 5.5),
    "interstage": (5.5, 5.9),
    "second stage": (5.9, 8.43),
    "S-IVB": (8.43, 10.22),
    "escape tower": (11.5, 13.0),
}
_FRONT = 10.22
_SCALE = 6.6 / 0.854  # the third stage is 6.6 m across
_TAIL = (-0.14 - _FRONT) * _SCALE  # of the whole vehicle, behind the front end

# What burns: from and to [h], the part it is on, the end of its nozzles behind
# the front end of the S-IVB, length and radii at the two ends [m], colour and
# opacity. Hydrogen burns almost without a light.
_FLAMES = [
    (0.0, _get(0, 2, 41.63), "first stage", _TAIL, 55.0, (4.0, 6.0), "#ffb347", 1.0),
    (_get(0, 2, 44.0), _get(0, 9, 8.22), "second stage", (5.9 - _FRONT) * _SCALE, 22.0,
     (3.5, 7.0), "#9fc4ff", 0.5),
    (_get(0, 9, 12.2), _get(0, 11, 42.6), "S-IVB", (8.43 - _FRONT) * _SCALE, 14.0,
     (1.2, 4.0), "#9fc4ff", 0.5),
    (_get(2, 44, 16.2), _get(2, 50, 3.0), "S-IVB", (8.43 - _FRONT) * _SCALE, 14.0,
     (1.2, 4.0), "#9fc4ff", 0.5),
]

# The middle [m] and the length [m] of what the picture shows.
_FRAMING = [
    (_FIRST_STAGE, -40.0, 105.0),
    (_FIRST_STAGE + 4 * _SECOND, -45.0, 125.0),
    (_FIRST_STAGE + 9 * _SECOND, -18.0, 65.0),
    (_INTERSTAGE, -18.0, 65.0),
    (_TOWER + 2 * _SECOND, -14.0, 80.0),
    (_TOWER + 7 * _SECOND, -18.0, 60.0),
    (_SECOND_STAGE, -18.0, 60.0),
    (_SECOND_STAGE + 5 * _SECOND, -24.0, 75.0),
    (_SECOND_STAGE + 14 * _SECOND, -11.0, 36.0),
    (INSERTION, -11.0, 36.0),
    (1.2, -11.0, 30.0),
    (_SEPARATION, -11.0, 30.0),
    (_SEPARATION + 1.5 * _MINUTE, -3.0, 50.0),
    (_SEPARATION + 5.5 * _MINUTE, -3.0, 50.0),
    (_DOCKING, -9.0, 32.0),
    (_EJECTION, -9.0, 32.0),
    (_EJECTION + 2 * _MINUTE, -13.0, 42.0),
    (_EJECTION + 5 * _MINUTE, -3.5, 19.0),
    (_UNDOCKING, -3.5, 19.0),
    (_UNDOCKING + 8 * _MINUTE, -14.0, 40.0),
    (_UNDOCKING + 14 * _MINUTE, _DOCKED, 12.0),
    (_RETURN - 14 * _MINUTE, _DOCKED, 12.0),
    (_RETURN - 10 * _MINUTE, -14.0, 40.0),
    (_RETURN, -1.5, 15.0),
    (_JETTISON, -1.5, 15.0),
    (_JETTISON + 4 * _MINUTE, -12.0, 38.0),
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


def _load():
    """Each part's (mesh, look) in metres, about the point that `PARTS` places."""
    parts = {name: [] for name in [*PARTS, *(f"panel {k}" for k in range(4))]}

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

    # The adapter, from the third stage on to 11.01, comes in quarters.
    axis = (-0.01, 0.743)
    s_ivb = _to_metres([0, 1, 0], [1, 0, 0], _SCALE, [axis[0], _FRONT, axis[1]])

    def between(mesh, low, high):
        return mesh.clip("y", origin=(0, low, 0), invert=False).clip("y", origin=(0, high, 0))

    for _, _, mesh, look in _meshes("saturn_v.glb"):
        pieces = {name: between(mesh, *heights) for name, heights in _HEIGHTS.items()}
        adapter = between(mesh, _FRONT, 11.01)
        for k in range(4):
            half = adapter.clip("x", origin=(axis[0], 0, 0), invert=k in (1, 2))
            pieces[f"panel {k}"] = half.clip("z", origin=(0, 0, axis[1]), invert=k in (2, 3))
        for name, piece in pieces.items():
            if piece.n_cells:
                piece = piece.extract_surface(algorithm="dataset_surface").transform(s_ivb, inplace=False)
                parts[name].append((piece, look))
    return parts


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


def _axes(x, y):
    """The rotation with `x` as its first axis and the second towards `y`."""
    z = np.cross(x, y)
    z = z / np.linalg.norm(z)
    return np.column_stack([x, np.cross(z, x), z])


def _transform(rotation, position):
    matrix = np.eye(4)
    matrix[:3, :3], matrix[:3, 3] = rotation, position
    return matrix


def _turn(degrees):
    c, s = np.cos(np.radians(degrees)), np.sin(np.radians(degrees))
    return np.array([[c, 0, s], [0, 1, 0], [-s, 0, c]])


def _flame(length, radii, colour, opacity):
    """A cone along -x from the origin that fades to its end."""
    flame = pv.Cylinder(center=(-length / 2, 0, 0), direction=(1, 0, 0), radius=1.0,
                        height=length, resolution=32, capping=False)
    along = -flame.points[:, 0] / length
    flame.points[:, 1:] *= (radii[0] + along * (radii[1] - radii[0]))[:, None]
    flame["colour"] = np.column_stack([
        np.tile(pv.Color(colour).int_rgb, (flame.n_points, 1)), 255 * opacity * (1 - along),
    ]).astype(np.uint8)
    return flame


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
        self._actors = {name: self._add(pieces) for name, pieces in _load().items()}
        for k, (*_, length, radii, colour, opacity) in enumerate(_FLAMES):
            actor = pv.Actor(mapper=pv.DataSetMapper(_flame(length, radii, colour, opacity)))
            actor.mapper.dataset.set_active_scalars("colour")
            actor.mapper.color_mode = "direct"
            actor.mapper.scalar_visibility = True
            actor.prop.lighting = False
            self._renderer.AddActor(actor)
            self._actors[f"flame {k}"] = [actor]

    def _add(self, pieces):
        actors = []
        for mesh, look in pieces:
            actor = pv.Actor(mapper=pv.DataSetMapper(mesh))
            actor.mapper.scalar_visibility = False
            if isinstance(look, pv.Texture):
                actor.texture = look
                actor.prop.color = "white"
            else:
                actor.prop.color = look
            actor.prop.ambient, actor.prop.diffuse = 0.35, 0.8
            self._renderer.AddActor(actor)
            actors.append(actor)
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
            axes = _axes(_AXIS, np.array([0.0, 1.0, 0.0]))
        else:
            axes = _axes(view @ nose, np.array([0.0, 0.0, 1.0]))
        picture = _transform(scale * axes, 0.0)
        picture[:3, 3] = (*_PLACE, -_DISTANCE) - picture[:3, 0] * middle

        for name in PARTS:
            placed = placement(name, t_hours)
            self._place(name, placed and picture @ _transform(_turn(placed[1]), (placed[0], 0, 0)))
        for k in range(4):
            away = max(0.0, t_hours - _SEPARATION) / _SECOND
            outwards = -np.radians(45 + 90 * k)
            # Forward and out, at the 5 mph that the springs gave them.
            position = (_S_IVB + 0.8 * away, 1.5 * away * np.cos(outwards), 1.5 * away * np.sin(outwards))
            self._place(f"panel {k}", picture @ _transform(_turn(2.0 * away), position)
                        if t_hours < _PANELS_GONE else None)

        for k, (since, until, part, nozzle, *_) in enumerate(_FLAMES):
            placed = placement(part, t_hours)
            burns = placed is not None and since <= t_hours < until
            self._place(f"flame {k}", picture @ _transform(np.eye(3), (placed[0] + nozzle, 0, 0))
                        if burns else None)

        self._sun.SetPosition(*(view @ sun))
        self._sun.SetFocalPoint(0, 0, 0)
        self._sun.SetIntensity(1.0 if sunlit else 0.0)

    def _place(self, name, matrix):
        for actor in self._actors[name]:
            actor.visibility = matrix is not None
            if matrix is not None:
                actor.user_matrix = matrix
