"""Draw the map's controller views from Valve's dimensioned reference drawing.

    python views.py page-1.png page-2.png out/

The pages are the reference PDF rendered at 200 dpi (15.75 px per mm). The shell, bumper,
trigger and back-button outlines are traced from the drawing's lines, smoothed, and written as
cubic curves through the traced points; the face controls are primitives at the drawing's
dimensions. Writes map-front.svg (the top edge above the face) and map-back.svg (the back seen
from behind) into out/, every input under its yakin element id, in plain absolute coordinates.

Valve names: L1/R1 are lb/rb, L2/R2 lt/rt, L4/L5 grip-l1/grip-l2, R4/R5 grip-r1/grip-r2.
"""

import math
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage
from scipy.ndimage import gaussian_filter1d
from skimage import measure

# Page pixels per mm, and per pixel of the 70 dpi layout the probes below were picked on
PX = 15.75
PROBE = 2.857
# Drawing units per mm: the shell is 1000 units wide
UNIT = 1000 / 159.2
WIDTH = 1000
# The top edge is drawn this much smaller than the face, above it with this gap (mm)
TOP_SCALE = 0.6
GAP = 4.0
# The face's control positions are measured from Valve's control frame; the traced shell's
# origin is the top of the face, this far above it (mm)
Z = 9.9

NOTICE = "Derived from Valve's Steam Controller reference drawing, CC BY-NC-SA 4.0; see LICENSE"


def lines(page: Path) -> np.ndarray:
    return np.array(Image.open(page).convert("L")) < 160


def silhouette(
    page: np.ndarray,
    box: tuple[int, int, int, int],
    opening: int,
) -> tuple[np.ndarray, int, int]:
    """The largest filled shape in a box of the page, and the box's corner."""
    x0, y0, x1, y1 = (int(v * PROBE) for v in box)
    crop = page[y0:y1, x0:x1]
    mask = ndimage.binary_fill_holes(ndimage.binary_dilation(crop, iterations=2))
    mask = ndimage.binary_opening(mask, iterations=opening)
    labels, count = ndimage.label(mask)
    sizes = ndimage.sum(mask, labels, range(1, count + 1))
    return labels == np.argmax(sizes) + 1, x0, y0


def region(
    page: np.ndarray,
    probe: tuple[int, int],
) -> tuple[np.ndarray, int, int]:
    """The area enclosed by lines around a probe point, and its window's corner."""
    free = ~ndimage.binary_dilation(page, iterations=1)
    px, py = int(probe[0] * PROBE), int(probe[1] * PROBE)
    x0, y0 = px - 700, py - 700
    labels, _ = ndimage.label(free[y0 : py + 700, x0 : px + 700])
    mask = ndimage.binary_fill_holes(labels == labels[700, 700])
    if mask.sum() > 4e5:
        raise ValueError(f"The region at {probe} is not closed")
    return ndimage.binary_dilation(mask, iterations=2), x0, y0


def contour(
    mask: np.ndarray,
    corner: tuple[int, int],
    origin: tuple[float, float],
    count: int,
    sigma: float,
) -> list[tuple[float, float]]:
    """The mask's outline smoothed and resampled to `count` points, in mm from `origin`."""
    found = measure.find_contours(np.pad(mask, 2).astype(float), 0.5)
    c = max(found, key=len)
    p = np.stack([c[:, 1] - 2 + corner[0], c[:, 0] - 2 + corner[1]], 1)
    smooth = np.stack(
        [gaussian_filter1d(p[:, i], sigma * len(p) / 400, mode="wrap") for i in (0, 1)], 1
    )
    along = np.r_[0, np.cumsum(np.hypot(*np.diff(smooth, axis=0).T))]
    at = np.linspace(0, along[-1], count, endpoint=False)
    q = np.stack([np.interp(at, along, smooth[:, i]) for i in (0, 1)], 1)
    return [((x - origin[0]) / PX, (y - origin[1]) / PX) for x, y in q]


def trace(
    page1: np.ndarray,
    page2: np.ndarray,
) -> dict[str, list[tuple[float, float]]]:
    """Every traced outline in mm: x from the centre line, y down from the view's top."""
    traced = {}
    face, fx, fy = silhouette(page1, (440, 480, 1340, 1115), 6)
    rows, _ = np.nonzero(face)
    traced["front"] = contour(face, (fx, fy), (2540, fy + rows.min()), 96, 2)
    top, tx, ty = silhouette(page2, (610, 260, 1510, 640), 4)
    rows, _ = np.nonzero(top)
    origin = (1060 * PROBE, ty + rows.min())
    traced["top"] = contour(top, (tx, ty), origin, 96, 2)
    for name, probe in {"rb": (800, 395), "rt": (800, 450), "lb": (1300, 395), "lt": (1310, 450)}.items():
        mask, x0, y0 = region(page2, probe)
        traced[name] = contour(mask, (x0, y0), origin, 40, 4)
    back, bx, by = silhouette(page2, (610, 800, 1510, 1430), 4)
    rows, _ = np.nonzero(back)
    origin = (1060 * PROBE, by + rows.min())
    probes = {
        "grip-r1": (810, 1105),
        "grip-r2": (785, 1225),
        "grip-l1": (1305, 1105),
        "grip-l2": (1330, 1225),
    }
    for name, probe in probes.items():
        mask, x0, y0 = region(page2, probe)
        traced[name] = contour(mask, (x0, y0), origin, 40, 4)
    # The trace picks up a dimension line at the top centre of the face; bridge it
    kept = [(x, y) for x, y in traced["front"] if not (abs(x) < 34 and y < 9)]
    traced["front"] = resample(kept, 96)
    return traced


def resample(
    points: list[tuple[float, float]],
    count: int,
) -> list[tuple[float, float]]:
    """The closed outline through the points, `count` points evenly spaced along it."""
    p = np.array(points + points[:1])
    along = np.r_[0, np.cumsum(np.hypot(*np.diff(p, axis=0).T))]
    at = np.linspace(0, along[-1], count, endpoint=False)
    return [(float(np.interp(t, along, p[:, 0])), float(np.interp(t, along, p[:, 1]))) for t in at]


class View:
    """Places a view's mm coordinates in the drawing: centred, scaled, `top` mm down."""

    def __init__(
        self,
        top: float,
        scale: float = 1.0,
    ):
        self.top = top
        self.scale = scale

    def point(
        self,
        x: float,
        y: float,
    ) -> tuple[float, float]:
        return WIDTH / 2 + x * UNIT * self.scale, (self.top + y * self.scale) * UNIT

    def curve(self, points: list[tuple[float, float]]) -> str:
        """A closed Catmull-Rom spline through the points, as cubic beziers."""
        p = [self.point(x, y) for x, y in points]
        n = len(p)
        d = f"M{p[0][0]:.1f},{p[0][1]:.1f}"
        for i in range(n):
            p0, p1, p2, p3 = p[(i - 1) % n], p[i], p[(i + 1) % n], p[(i + 2) % n]
            c1 = (p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6)
            c2 = (p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6)
            d += f" C{c1[0]:.1f},{c1[1]:.1f} {c2[0]:.1f},{c2[1]:.1f} {p2[0]:.1f},{p2[1]:.1f}"
        return d + " Z"

    def rounded(
        self,
        cx: float,
        cy: float,
        w: float,
        h: float,
        r: float,
        turn: float = 0.0,
    ) -> str:
        """A rounded rectangle turned `turn` degrees: straight sides, arcs at the corners."""
        t = math.radians(turn)

        def at(x: float, y: float) -> str:
            px, py = self.point(
                cx + x * math.cos(t) - y * math.sin(t), cy + x * math.sin(t) + y * math.cos(t)
            )
            return f"{px:.1f},{py:.1f}"

        rr = r * UNIT * self.scale
        a, b = w / 2, h / 2
        return (
            f"M{at(-a + r, -b)} L{at(a - r, -b)} A{rr:.1f},{rr:.1f} 0 0 1 {at(a, -b + r)}"
            f" L{at(a, b - r)} A{rr:.1f},{rr:.1f} 0 0 1 {at(a - r, b)}"
            f" L{at(-a + r, b)} A{rr:.1f},{rr:.1f} 0 0 1 {at(-a, b - r)}"
            f" L{at(-a, -b + r)} A{rr:.1f},{rr:.1f} 0 0 1 {at(-a + r, -b)} Z"
        )

    def circle(
        self,
        name: str,
        cx: float,
        cy: float,
        r: float,
        kind: str = "control",
    ) -> str:
        x, y = self.point(cx, cy)
        return f'<circle id="{name}" class="{kind}" cx="{x:.1f}" cy="{y:.1f}" r="{r * UNIT * self.scale:.1f}"/>'


def path(
    name: str,
    d: str,
    kind: str = "control",
) -> str:
    return f'<path id="{name}" class="{kind}" d="{d}"/>'


def zone(
    shell: list[tuple[float, float]],
    keep,
) -> list[list[tuple[float, float]]]:
    """The parts of the shell where keep(x, y) holds (mm grid), as smoothed outlines."""
    xs = np.arange(-82, 82, 0.25)
    ys = np.arange(-2, 118, 0.25)
    grid_x, grid_y = np.meshgrid(xs, ys)
    s = np.array(shell)
    mask = measure.grid_points_in_poly(
        grid_x.shape, np.stack([(s[:, 1] + 2) / 0.25, (s[:, 0] + 82) / 0.25], 1)
    )
    mask &= keep(grid_x, grid_y)
    out = []
    for c in measure.find_contours(mask.astype(float), 0.5):
        if len(c) < 40:
            continue
        p = np.stack([xs[0] + c[:, 1] * 0.25, ys[0] + c[:, 0] * 0.25], 1)
        smooth = np.stack([gaussian_filter1d(p[:, i], 6, mode="wrap") for i in (0, 1)], 1)
        out.append([tuple(v) for v in smooth[:: max(1, len(smooth) // 48)]])
    return out


def front(traced: dict[str, list[tuple[float, float]]]) -> list[str]:
    """The top edge, turned so its front face points down at the face, above the face."""
    height = 65.0
    edge = View(0, TOP_SCALE)
    turn = lambda points: [(-x, height - y) for x, y in points]  # noqa: E731
    body = [path("shell-top", edge.curve(turn(traced["top"])), "shell")]
    body += [path(name, edge.curve(turn(traced[name]))) for name in ("lb", "lt", "rb", "rt")]
    face = View(66 * TOP_SCALE + GAP)
    shell = traced["front"]
    body.append(path("shell", face.curve(shell), "shell"))
    for side, sx in (("l", -1), ("r", 1)):
        for z in zone(shell, lambda x, y, sx=sx: (sx * x > 57 - 0.12 * (y - 62)) & (y > 62)):
            body.append(path(f"grip-{side}-touch", face.curve(z), "touch"))
    cx, cy = -49.0, 19.0 + Z
    arm, half = 8.2, 11.3
    length, mid = half - arm / 2 - 0.5, (half + arm / 2 + 0.5) / 2
    body += [
        path("dpad-centre", face.rounded(cx, cy, arm, arm, 1.0), "detail"),
        path("dpad-up", face.rounded(cx, cy - mid, arm, length, 1.6)),
        path("dpad-down", face.rounded(cx, cy + mid, arm, length, 1.6)),
        path("dpad-left", face.rounded(cx - mid, cy, length, arm, 1.6)),
        path("dpad-right", face.rounded(cx + mid, cy, length, arm, 1.6)),
    ]
    for name, x in (("lstick", -23.0), ("rstick", 23.0)):
        body.append(face.circle(name, x, 30.6 + Z, 8.5))
        body.append(face.circle(f"{name}-cap", x, 30.6 + Z, 5.9, "detail"))
    for name, x, y in (("btn-y", 49.0, 9.8), ("btn-x", 39.7, 19.1), ("btn-b", 58.2, 19.1), ("btn-a", 49.0, 28.3)):
        body.append(face.circle(name, x, y + Z, 4.6))
    body.append(face.circle("btn-steam", 0.1, 19.2 + Z, 5.4))
    body.append(path("btn-view", face.rounded(-28.4, 8.2 + Z, 10.2, 4.6, 2.3)))
    body.append(path("btn-menu", face.rounded(28.1, 8.2 + Z, 10.2, 4.6, 2.3)))
    body.append(path("lpad", face.rounded(-30.2, 60.2 + Z, 33.6, 33.1, 6.8, 9.5)))
    body.append(path("rpad", face.rounded(30.2, 60.2 + Z, 33.6, 33.1, 6.8, -9.5)))
    body.append(path("btn-qam", face.rounded(0, 60.8 + Z, 13.2, 5.3, 2.65)))
    # The marks printed on the buttons
    for i, dx in enumerate((-3.2, 0, 3.2)):
        body.append(face.circle(f"qam-dot-{i}", dx, 60.8 + Z, 0.75, "glyph"))
    view = face.rounded(-29.3, 7.6 + Z, 3.4, 2.2, 0.5) + " " + face.rounded(-27.6, 8.8 + Z, 3.4, 2.2, 0.5)
    body.append(path("view-glyph", view, "glyph"))
    menu = " ".join(face.rounded(28.1, 8.2 + Z + dy, 4.0, 0.5, 0.25) for dy in (-1.1, 0, 1.1))
    body.append(path("menu-glyph", menu, "glyph"))
    body.append(face.circle("steam-glyph", 1.6, 18.0 + Z, 1.6, "glyph"))
    return body


def back(traced: dict[str, list[tuple[float, float]]]) -> list[str]:
    """The back seen from behind: the controller's right on the left."""
    view = View(0)
    # The body from behind is the face's outline mirrored
    shell = [(-x, y) for x, y in traced["front"]][::-1]
    body = [path("shell-back", view.curve(shell), "shell")]
    for side, sx in (("r", -1), ("l", 1)):
        keep = lambda x, y, sx=sx: (sx * x > 27 + 0.2 * (y - 48)) & (y > 40 + 0.0035 * x * x)  # noqa: E731
        for z in zone(shell, keep):
            body.append(path(f"grip-{side}-touch", view.curve(z), "touch"))
    body += [path(name, view.curve(traced[name])) for name in ("grip-r1", "grip-r2", "grip-l1", "grip-l2")]
    return body


def svg(
    height: float,
    body: list[str],
) -> str:
    h = round(height * UNIT)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {h}" width="{WIDTH}" height="{h}">\n'
        f"<!-- {NOTICE} -->\n" + "\n".join(body) + "\n</svg>\n"
    )


def main():
    page1, page2, out = lines(Path(sys.argv[1])), lines(Path(sys.argv[2])), Path(sys.argv[3])
    traced = trace(page1, page2)
    out.mkdir(parents=True, exist_ok=True)
    (out / "map-front.svg").write_text(svg(66 * TOP_SCALE + GAP + 116, front(traced)))
    (out / "map-back.svg").write_text(svg(114, back(traced)))


if __name__ == "__main__":
    main()
