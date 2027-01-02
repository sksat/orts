# /// script
# requires-python = ">=3.11"
# dependencies = [
#     "pyvista>=0.47",
#     "numpy>=1.24",
#     "pillow>=10.1",
#     "imageio[ffmpeg]>=2.31",
#     "trimesh>=4.0",
#     "dracopy>=1.4",
# ]
# ///
"""Apollo 11 — 3D visualization with PyVista (GPU-rendered).

Usage: uv run orts/examples/apollo11/plot_3d_pyvista.py

Outputs (in orts/examples/apollo11/):
  apollo11_3d_overview.png
  apollo11_3d_earth.png
  apollo11_3d_moon.png
  apollo11_3d_approach.png
  apollo11_spacecraft.mp4    — animated spacecraft POV
  apollo11_overview.mp4      — animated overview
  apollo11_combined.mp4      — side-by-side overview + spacecraft
"""
import sys
import time
from datetime import timedelta
from pathlib import Path

import numpy as np
import pyvista as pv
import vtk

sys.path.insert(0, str(Path(__file__).parent))
from plot_common import (EPOCH_UTC, FLATTENING, OUTPUT_DIR, R_EARTH, R_MOON,
                         compute_derived, earth_radius_below, get_textures,
                         load_data, parse_quality_arg, states_at,
                         sun_direction_eci)
from body_orientation import earth_to_gcrs, moon_to_gcrs
from camera_policy import (CameraSchedule, build_camera_schedule,
                           build_trajectory_context)
from film import caption, frame_times, frame_times_around
import launch_view
from spacecraft_model import SpacecraftLayer, in_sunlight

pv.global_theme.background = "black"
pv.global_theme.font.color = "white"


def placed(rotation, position=(0.0, 0.0, 0.0)):
    """The transform that turns a mesh by a 3x3 matrix, then moves it."""
    matrix = np.eye(4)
    matrix[:3, :3] = rotation
    matrix[:3, 3] = position
    transform = vtk.vtkTransform()
    transform.SetMatrix(matrix.ravel())
    return transform


def make_textured_sphere(center, radius, texture_path, n_lat=100, n_lon=200, fine=None):
    """Create a UV-mapped sphere without texture seam artifacts.

    `fine` is a latitude and a longitude [deg] around which the grid is finer,
    2° or more from the poles and the date line.

    Builds the mesh from a parametric lat/lon grid with n_lon+1 columns
    so the seam (lon=0 and lon=2π) has separate vertices with u=0 and u=1.
    This prevents triangles from spanning the UV discontinuity.
    """
    cx, cy, cz = center

    lats = np.linspace(-90.0, 90.0, n_lat)
    # Start at -180° so u=0.5 (texture center) maps to +X direction,
    # which is longitude 0, as in `body_orientation`.
    lons = np.linspace(-180.0, 180.0, n_lon + 1)  # +1 for seam
    if fine is not None:
        around = np.linspace(-2.0, 2.0, 81)
        lats, lons = (np.unique(np.round(np.append(grid, middle + around), 6))
                      for grid, middle in zip((lats, lons), fine))
    u_arr, v_arr = (lons + 180.0) / 360.0, (lats + 90.0) / 180.0
    lats, lons = np.radians(lats), np.radians(lons)
    lon_g, lat_g = np.meshgrid(lons, lats)

    x = cx + radius * np.cos(lat_g) * np.cos(lon_g)
    y = cy + radius * np.cos(lat_g) * np.sin(lon_g)
    z = cz + radius * np.sin(lat_g)
    points = np.column_stack([x.ravel(), y.ravel(), z.ravel()])

    # UV: u along longitude [0, 1], v along latitude [0, 1]
    u_g, v_g = np.meshgrid(u_arr, v_arr)
    uvs = np.column_stack([u_g.ravel(), v_g.ravel()])

    # Build triangle faces (vectorized, two triangles per quad)
    cols = len(lons)
    ii, jj = np.meshgrid(np.arange(len(lats) - 1), np.arange(cols - 1), indexing="ij")
    ii, jj = ii.ravel(), jj.ravel()
    p00 = ii * cols + jj
    p01 = ii * cols + jj + 1
    p10 = (ii + 1) * cols + jj
    p11 = (ii + 1) * cols + jj + 1
    n_quads = len(p00)
    faces = np.empty((n_quads * 2, 4), dtype=np.intp)
    faces[0::2] = np.column_stack([np.full(n_quads, 3), p00, p10, p11])
    faces[1::2] = np.column_stack([np.full(n_quads, 3), p00, p11, p01])

    mesh = pv.PolyData(points, faces.ravel())
    mesh.active_texture_coordinates = uvs
    mesh.compute_normals(inplace=True)

    tex = pv.read_texture(texture_path)
    tex.SetInterpolate(True)
    return mesh, tex


def make_textured_earth(radius, texture_path):
    """A sphere, flattened: else the launch pad, 5 km nearer to the centre than
    the equator, would be under the ground. Around the pad the grid is finer: the
    middle of a flat piece one degree wide is 0.4 km under the ground."""
    mesh, texture = make_textured_sphere((0, 0, 0), radius, texture_path, 181, 360,
                                         fine=launch_view.PAD)
    mesh.points[:, 2] *= 1 - FLATTENING
    return mesh, texture


def setup_sun_light(pl, t_hours, ambient_intensity=0.5):
    """Replace default lights with a directional sun light + ambient.

    Ambient is applied via VTK's ambient lighting coefficient on actors,
    not a headlight (which only illuminates surfaces facing the camera).

    Returns (sun_light, ambient_value) so they can be updated per frame.
    """
    pl.remove_all_lights()
    sun_dir = sun_direction_eci(t_hours)
    light_pos = tuple(sun_dir * 500.0)
    light = pv.Light(position=light_pos, focal_point=(0, 0, 0),
                     intensity=0.6, light_type="scene light")
    light.positional = False
    pl.add_light(light)
    return light, ambient_intensity


def _set_actor_ambient(actor, value):
    """Set ambient lighting coefficient on an actor's property."""
    actor.GetProperty().SetAmbient(value)
    actor.GetProperty().SetDiffuse(0.6)   # reduce diffuse to prevent wash-out
    actor.GetProperty().SetSpecular(0.0)   # no specular highlights


def _progress(fi, n_frames, t_start, label=""):
    """Print progress with ETA, overwriting the same line."""
    elapsed = time.time() - t_start
    if fi == 0:
        eta_str = "..."
    else:
        eta = elapsed / fi * (n_frames - fi)
        eta_str = f"{eta:.0f}s"
    pct = fi * 100 // n_frames
    bar = "█" * (pct // 4) + "░" * (25 - pct // 4)
    print(f"\r  {label} {bar} {pct:3d}% ({fi}/{n_frames}) ETA {eta_str}   ", end="", flush=True)


def render_static_views(d, earth_tex_path, moon_tex_path):
    """Render 4 static views as PNG."""
    print("Rendering static 3D views...")
    s = 1000.0
    sx, sy, sz = d["sx"] / s, d["sy"] / s, d["sz"] / s
    mx, my, mz = d["mx"] / s, d["my"] / s, d["mz"] / s
    mc_x, mc_y, mc_z = d["mc_x"] / s, d["mc_y"] / s, d["mc_z"] / s
    er, mr = R_EARTH / s, R_MOON / s
    mi = np.argmin(d["r_moon"])
    moon_c = (mx[mi], my[mi], mz[mi])

    trajectory = np.column_stack([sx, sy, sz])
    mc_trajectory = np.column_stack([mc_x, mc_y, mc_z])

    views = [
        {
            "name": "overview",
            "title": "Apollo 11 — Overview",
            "traj": trajectory,
            "earth": {"center": (0, 0, 0), "r": er * 2},
            "moon": {"center": moon_c, "r": mr * 2},
            "camera": {
                "position": (moon_c[0]/2, moon_c[1]/2 - 500, moon_c[2]/2 + 300),
                "focal_point": (moon_c[0]/2, moon_c[1]/2, moon_c[2]/2),
            },
        },
        {
            "name": "earth",
            "title": "Apollo 11 — Earth (true scale)",
            "traj": trajectory,
            "earth": {"center": (0, 0, 0), "r": er},
            "moon": None,
            "camera": {"position": (0, -50, 25), "focal_point": (0, 0, 0)},
        },
        {
            "name": "moon",
            "title": "Apollo 11 — Moon-centered (true scale)",
            "traj": mc_trajectory,
            "earth": None,
            "moon": {"center": (0, 0, 0), "r": mr},
            "camera": {"position": (0, -15, 8), "focal_point": (0, 0, 0)},
        },
        {
            "name": "approach",
            "title": "Apollo 11 — Moon approach",
            "traj": trajectory[max(0, mi - 80):min(len(sx), mi + 80)],
            "earth": None,
            "moon": {"center": moon_c, "r": mr},
            "camera": {
                "position": (
                    (sx[mi] + moon_c[0]) / 2 + 5,
                    (sy[mi] + moon_c[1]) / 2 - 5,
                    (sz[mi] + moon_c[2]) / 2 + 3,
                ),
                "focal_point": moon_c,
            },
        },
    ]

    for view in views:
        pl = pv.Plotter(off_screen=True, window_size=[1600, 1200])
        pl.set_background("black")
        # Mid-mission sun direction for static views
        setup_sun_light(pl, d["t_h"][mi], ambient_intensity=0.6)

        # Trajectory
        traj_line = pv.Spline(view["traj"], n_points=len(view["traj"]))
        pl.add_mesh(traj_line, color="#66aaff", line_width=2)

        # Earth
        if view["earth"]:
            e = view["earth"]
            sphere, tex = make_textured_earth(e["r"], earth_tex_path)
            pl.add_mesh(sphere, texture=tex, smooth_shading=True)

        # Moon
        if view["moon"]:
            m = view["moon"]
            sphere, tex = make_textured_sphere(m["center"], m["r"], moon_tex_path)
            pl.add_mesh(sphere, texture=tex, smooth_shading=True)

        # Start/end markers
        if view["name"] == "overview":
            pl.add_points(np.array([[sx[0], sy[0], sz[0]]]),
                          color="green", point_size=10, render_points_as_spheres=True)
            pl.add_points(np.array([[sx[-1], sy[-1], sz[-1]]]),
                          color="red", point_size=10, render_points_as_spheres=True)

        pl.add_text(view["title"], font_size=14, color="white")
        cam = view["camera"]
        pl.camera.position = cam["position"]
        pl.camera.focal_point = cam["focal_point"]

        out = OUTPUT_DIR / f"apollo11_3d_{view['name']}.png"
        pl.screenshot(str(out))
        pl.close()
        print(f"  Saved {out.name}")


def overview_camera(r_earth, r_moon, moon_c):
    """Where the overview looks from, and how much larger than life the bodies are.

    Returns (Moon-centred, focal point, camera position, size) in 1000 km. It
    stays close while the craft is near Earth, and cuts to the Moon and back.
    """
    direction = np.array([0.0, -700.0, 400.0]) / np.hypot(700, 400)
    if r_moon < 20.0:
        return True, np.zeros(3), direction * max(9.0, 4.0 * r_moon), 1.0
    away = np.clip((r_earth - 15.0) / 105.0, 0.0, 1.0)
    away = away**2 * (3 - 2 * away)
    close = max(26.0, 4.0 * r_earth)
    focal = away * np.array(moon_c) / 2
    return False, focal, focal + direction * (close + away * (806.0 - close)), 1.0 + away


def render_overview_animation(d, full, earth_tex_path, moon_tex_path, fps=30):
    """Animated overview MP4. `full` has the states between the frames, too."""
    print("Rendering overview animation...")
    s = 1000.0
    er, mr = R_EARTH / s, R_MOON / s
    sc = np.column_stack([d["sx"], d["sy"], d["sz"]]) / s
    moon = np.column_stack([d["mx"], d["my"], d["mz"]]) / s
    track = np.column_stack([full["sx"], full["sy"], full["sz"]]) / s
    track_from_moon = np.column_stack([full["mc_x"], full["mc_y"], full["mc_z"]]) / s
    near_moon = np.flatnonzero(full["r_moon"] < 20_000.0)
    climb = full["t_h"] <= launch_view.INSERTION
    over_ground = launch_view.track_over_ground(track[climb], full["t_h"][climb])
    moon_c = moon[np.argmin(d["r_moon"])]
    n_frames = len(sc)
    t_hi = d["t_h"]

    e_mesh, e_tex = make_textured_earth(er, earth_tex_path)
    m_mesh, m_tex = make_textured_sphere((0, 0, 0), mr, moon_tex_path, 60, 120)

    out = OUTPUT_DIR / "apollo11_overview.mp4"
    pl = pv.Plotter(off_screen=True, window_size=[1280, 896])
    pl.set_background("black")
    pl.open_movie(str(out), framerate=int(round(fps)), quality=8)

    earth_actor = pl.add_mesh(e_mesh, texture=e_tex, smooth_shading=True)
    moon_actor = pl.add_mesh(m_mesh, texture=m_tex, smooth_shading=True)
    _set_actor_ambient(earth_actor, 0.4)
    _set_actor_ambient(moon_actor, 0.4)
    sun_light, _ambient = setup_sun_light(pl, t_hi[0], ambient_intensity=0.7)
    # Trajectory line actor (updated each frame)
    traj_actor = None
    dot_actor = None
    t_start = time.time()

    # Pre-create text mapper for fast updates
    ov_title_mapper = vtk.vtkTextMapper()
    ov_title_mapper.GetTextProperty().SetFontSize(24)
    ov_title_mapper.GetTextProperty().SetColor(1, 1, 1)
    ov_title_a2d = vtk.vtkActor2D()
    ov_title_a2d.SetMapper(ov_title_mapper)
    ov_title_a2d.GetPositionCoordinate().SetCoordinateSystemToNormalizedDisplay()
    ov_title_a2d.GetPositionCoordinate().SetValue(0.01, 0.95)
    pl.renderer.AddActor(ov_title_a2d)

    for fi in range(n_frames):
        if fi % 20 == 0:
            _progress(fi, n_frames, t_start, "overview")
            sun_light.position = tuple(sun_direction_eci(t_hi[fi]) * 500.0)

        at_moon, focal, camera, size = overview_camera(
            d["r_earth"][fi] / s, d["r_moon"][fi] / s, moon_c)
        earth_actor.SetUserTransform(placed(size * earth_to_gcrs(t_hi[fi])))
        earth_actor.SetVisibility(not at_moon)
        moon_actor.SetUserTransform(placed(
            size * moon_to_gcrs(t_hi[fi]), (0.0, 0.0, 0.0) if at_moon else moon[fi]))

        # Growing trajectory line (use PolyData line, not Spline — Spline is O(n²))
        if traj_actor is not None:
            pl.remove_actor(traj_actor)
        if dot_actor is not None:
            pl.remove_actor(dot_actor)
        end = np.searchsorted(full["t_h"], t_hi[fi])
        if t_hi[fi] <= launch_view.INSERTION:
            look, up, _ = launch_view.side_view(
                np.array([sc[fi], track[climb][-1]]), full["v"][climb][-1])
            focal, camera = launch_view.overview(
                sc[fi], look[0], up[0], t_hi[fi] / launch_view.INSERTION)
            pts, here = over_ground[:end] @ earth_to_gcrs(t_hi[fi]).T, sc[fi]
        elif at_moon:
            pts, here = track_from_moon[near_moon[0]:end], sc[fi] - moon[fi]
        else:
            pts, here = track[:end], sc[fi]
        pts = np.vstack([pts, here])
        if len(pts) >= 2:
            line = pv.PolyData(pts, lines=np.hstack([len(pts), np.arange(len(pts))]))
            traj_actor = pl.add_mesh(line, color="#66aaff", line_width=2)
        dot_actor = pl.add_points(
            here[None, :], color="yellow", point_size=10, render_points_as_spheres=True,
            lighting=False,
        )

        utc = EPOCH_UTC + timedelta(seconds=float(t_hi[fi] * 3600))
        ov_title_mapper.SetInput(
            f"Apollo 11 — GET {clock(t_hi[fi])}  {utc.strftime('%Y-%m-%d %H:%M UTC')}"
        )

        pl.camera.position = tuple(camera)
        pl.camera.focal_point = tuple(focal)
        pl.camera.up = tuple(up[0]) if t_hi[fi] <= launch_view.INSERTION else (0.0, 0.0, 1.0)
        pl.reset_camera_clipping_range()
        pl.write_frame()

    _progress(n_frames, n_frames, t_start, "overview")
    elapsed = time.time() - t_start
    print()
    pl.close()
    print(f"  Saved {out.name} ({elapsed:.0f}s)")


def render_spacecraft_view(d, earth_tex_path, moon_tex_path, fps=30):
    """Animated spacecraft POV — camera driven by CameraSchedule."""
    print("Rendering spacecraft view animation...")
    s = 1000.0
    er, mr = R_EARTH / s, R_MOON / s

    # Build camera schedule (all camera logic happens here, not in the render loop)
    ctx = build_trajectory_context(d)
    schedule = build_camera_schedule(ctx, fps)
    n_frames = len(schedule)

    e_mesh, e_tex = make_textured_earth(er, earth_tex_path)
    m_mesh, m_tex = make_textured_sphere((0, 0, 0), mr, moon_tex_path, 120, 240)

    # --- Render loop ---
    out = OUTPUT_DIR / "apollo11_spacecraft.mp4"
    pl = pv.Plotter(off_screen=True, window_size=[1280, 896])
    pl.set_background("black")
    pl.open_movie(str(out), framerate=int(round(fps)), quality=8)

    earth_actor = pl.add_mesh(e_mesh, texture=e_tex, smooth_shading=True)
    moon_actor = pl.add_mesh(m_mesh, texture=m_tex, smooth_shading=True)
    sun_light, _ambient_val = setup_sun_light(pl, ctx.t_hours[0], ambient_intensity=0.3)
    t_start = time.time()

    # VTK text mappers for fast per-frame updates
    title_mapper = vtk.vtkTextMapper()
    title_mapper.GetTextProperty().SetFontSize(24)
    title_mapper.GetTextProperty().SetColor(1, 1, 1)
    title_a2d = vtk.vtkActor2D()
    title_a2d.SetMapper(title_mapper)
    title_a2d.GetPositionCoordinate().SetCoordinateSystemToNormalizedDisplay()
    title_a2d.GetPositionCoordinate().SetValue(0.01, 0.95)
    pl.renderer.AddActor(title_a2d)

    info_mapper = vtk.vtkTextMapper()
    info_mapper.GetTextProperty().SetFontSize(22)
    info_mapper.GetTextProperty().SetColor(0.9, 0.9, 0.9)
    info_a2d = vtk.vtkActor2D()
    info_a2d.SetMapper(info_mapper)
    info_a2d.GetPositionCoordinate().SetCoordinateSystemToNormalizedDisplay()
    info_a2d.GetPositionCoordinate().SetValue(0.01, 0.02)
    pl.renderer.AddActor(info_a2d)

    craft = SpacecraftLayer(pl)

    for fi in range(n_frames):
        if fi % 20 == 0:
            _progress(fi, n_frames, t_start, "spacecraft")

        cam = schedule[fi]
        utc = EPOCH_UTC + timedelta(seconds=float(ctx.t_hours[fi] * 3600))

        # Sun light (update slowly)
        _set_actor_ambient(earth_actor, cam.ambient)
        _set_actor_ambient(moon_actor, cam.ambient)
        if fi % 50 == 0:
            sun_dir = sun_direction_eci(ctx.t_hours[fi])
            sun_light.position = tuple(sun_dir * 500.0)

        # Earth rotation
        earth_actor.SetUserTransform(placed(earth_to_gcrs(ctx.t_hours[fi])))

        # Moon position and rotation
        moon_actor.SetUserTransform(
            placed(moon_to_gcrs(ctx.t_hours[fi]), ctx.moon[fi]))

        # Camera (entirely from schedule — no logic here)
        pl.camera.position = tuple(cam.position)
        pl.camera.focal_point = tuple(cam.focal_point)
        pl.camera.up = tuple(cam.up)
        pl.camera.view_angle = cam.fov
        set_near_ground(pl, ctx, fi)
        draw_craft(craft, ctx, cam, fi)

        # Text
        title_mapper.SetInput(
            f"View from Apollo 11 — GET {clock(ctx.t_hours[fi])}  "
            f"{utc.strftime('%Y-%m-%d %H:%M UTC')}"
        )
        info_mapper.SetInput(
            f"{caption(ctx.t_hours[fi])}\n"
            f"Earth: {ctx.r_earth_km[fi]:.0f} km  |  Moon: {ctx.r_moon_km[fi]:.0f} km"
        )

        pl.write_frame()

    _progress(n_frames, n_frames, t_start, "spacecraft")
    elapsed = time.time() - t_start
    print()
    pl.close()
    print(f"  Saved {out.name} ({elapsed:.0f}s)")


def clock(t_hours):
    """Ground elapsed time as the reports print it, hhh:mm:ss."""
    seconds = round(t_hours * 3600)
    return f"{seconds // 3600:03d}:{seconds // 60 % 60:02d}:{seconds % 60:02d}"


def draw_craft(layer, ctx, cam, fi):
    """Draw the craft over frame `fi`, in the light it is in."""
    sun = sun_direction_eci(ctx.t_hours[fi])
    bodies = [(ctx.earth[fi], ctx.er), (ctx.moon[fi], ctx.mr)]
    nose = ctx.nose[fi] if ctx.t_hours[fi] <= launch_view.INSERTION else None
    layer.update(ctx.t_hours[fi], cam, sun, in_sunlight(ctx.sc[fi], sun, bodies), nose)


def set_near_ground(plotter, ctx, fi):
    """What is different close to the ground: the sky, and how near things are."""
    altitude = ctx.r_earth_km[fi] - earth_radius_below(ctx.sc[fi])
    plotter.set_background(launch_view.sky(altitude))
    plotter.camera.clipping_range = (np.clip(altitude / 3000.0, 1e-5, 0.001), 10000.0)


def combine_videos():
    """Merge overview and spacecraft MP4s side by side using ffmpeg."""
    import subprocess

    print("Combining overview + spacecraft MP4s...")
    ov_path = OUTPUT_DIR / "apollo11_overview.mp4"
    sc_path = OUTPUT_DIR / "apollo11_spacecraft.mp4"
    if not ov_path.exists() or not sc_path.exists():
        print("  Skipping: source MP4s not found")
        return

    out = OUTPUT_DIR / "apollo11_combined.mp4"
    subprocess.run([
        "ffmpeg", "-y",
        "-i", str(ov_path), "-i", str(sc_path),
        "-filter_complex", "hstack=inputs=2",
        "-c:v", "libx264", "-crf", "23", "-preset", "medium",
        str(out),
    ], check=True, capture_output=True)
    print(f"  Saved {out.name}")


def render_single_frame(d, earth_tex_path, moon_tex_path, get_h, fps):
    """Render the state nearest to `get_h` as the spacecraft sees it, for debugging."""
    s = 1000.0
    er, mr = R_EARTH / s, R_MOON / s

    ctx = build_trajectory_context(d)
    schedule = build_camera_schedule(ctx, fps)

    fi = np.argmin(np.abs(ctx.t_hours - get_h))
    print(f"Rendering the frame at GET {ctx.t_hours[fi]:.3f}h...")
    cam = schedule[fi]

    e_mesh, e_tex = make_textured_earth(er, earth_tex_path)
    m_mesh, m_tex = make_textured_sphere((0, 0, 0), mr, moon_tex_path, 120, 240)

    pl = pv.Plotter(off_screen=True, window_size=[1280, 896])
    pl.set_background("black")
    setup_sun_light(pl, ctx.t_hours[fi], ambient_intensity=0.3)

    ea = pl.add_mesh(e_mesh, texture=e_tex, smooth_shading=True)
    _set_actor_ambient(ea, cam.ambient)
    ea.SetUserTransform(placed(earth_to_gcrs(ctx.t_hours[fi])))

    ma = pl.add_mesh(m_mesh, texture=m_tex, smooth_shading=True)
    _set_actor_ambient(ma, cam.ambient)
    ma.SetUserTransform(
        placed(moon_to_gcrs(ctx.t_hours[fi]), ctx.moon[fi]))

    pl.camera.position = tuple(cam.position)
    pl.camera.focal_point = tuple(cam.focal_point)
    pl.camera.up = tuple(cam.up)
    pl.camera.view_angle = cam.fov
    set_near_ground(pl, ctx, fi)
    draw_craft(SpacecraftLayer(pl), ctx, cam, fi)

    out = OUTPUT_DIR / f"test_get{get_h:g}.png"
    pl.screenshot(str(out))
    pl.close()
    print(f"  Saved {out.name}")


if __name__ == "__main__":
    quality = parse_quality_arg()
    draft = "--draft" in sys.argv
    if draft:
        sys.argv.remove("--draft")

    # --frame GET_HOURS: render a single frame for debugging
    frame_get = None
    if "--frame" in sys.argv:
        i = sys.argv.index("--frame")
        frame_get = float(sys.argv[i + 1])
        sys.argv.pop(i + 1)
        sys.argv.pop(i)

    print(f"Quality: {quality}{' (draft)' if draft else ''}")

    sat, moon = load_data()
    d = compute_derived(sat, moon)

    earth_tex, moon_tex = get_textures(quality)
    fps = 5 if draft else 30
    times = frame_times(*d["t_h"][[0, -1]], fps)
    if frame_get is not None:
        frame_get = min(max(frame_get, times[0]), times[-1])
        times = frame_times_around(frame_get, times)
    film = compute_derived(states_at(sat, times * 3600), moon)
    film["nose"] = launch_view.nose_directions(sat, times * 3600)
    print(f"Frames: {len(times)}, FPS: {fps}, Duration: {len(times) / fps:.0f}s")

    if frame_get is not None:
        render_single_frame(film, earth_tex, moon_tex, frame_get, fps)
    else:
        render_static_views(d, earth_tex, moon_tex)
        render_overview_animation(film, d, earth_tex, moon_tex, fps)
        render_spacecraft_view(film, earth_tex, moon_tex, fps)
        combine_videos()
