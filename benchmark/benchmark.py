"""Scores the shapes in Slime's pictures against photos, whatever the light.

    pip install numpy opencv-python onnxruntime
    cargo run --release -- --benchmark             draws the pictures
    python benchmark/benchmark.py        scores every scene that is not drawn exactly
    python benchmark/benchmark.py helens scores one scene

Scores go from 0 to 100. Compare versions of one scene, not two scenes.

overall  The others together, weighted by WEIGHTS. Nearly all of it is shape.
normals  Whether surfaces face the same way. Blind to how far away they are.
depth    Whether the same things are nearer than others. Blind to what is flat.
edges    How near the edges of each lie to those of the other. Prints count too.
colour   Whether the hues are alike. Brightness, which is mostly light, is left out.

Slime writes the normals and the depth of its picture itself, so its light and
colours cannot change those two scores. Models estimate them for the photo. They
make mistakes, so even a perfect scene stays below 100.

In target/benchmark, name_normals.png and name_depth.png show the photo, the
picture and, bright, where they differ.
"""

import hashlib
import sys
import urllib.request
from pathlib import Path

import cv2
import numpy as np
import onnxruntime

SCENES = Path(__file__).resolve().parent
TARGET = SCENES.parent / "target"
PICTURES = TARGET / "benchmark"

WEIGHTS = {"normals": 0.4, "depth": 0.35, "edges": 0.2, "colour": 0.05}

HUB = "https://huggingface.co/onnx-community"
# Depth Anything V2, small. Apache 2.0.
DEPTH_MODEL = (
    "depth-anything-v2-small.onnx",
    f"{HUB}/depth-anything-v2-small/resolve/main/onnx/model.onnx",
    "afb6a5c28f3b6bf1618c6e43f02073ef9dfdc70e937502d51603e57b0a1df10c",
)
# Metric3D v2, small. The code is BSD 2-Clause, this copy of the model CC0.
NORMAL_MODEL = (
    "metric3d-vit-small.onnx",
    f"{HUB}/metric3d-vit-small/resolve/main/onnx/model.onnx",
    "674a665052f01bb2b64687200182f3380f0a462f4b6ef2e51fefd06c84d8ee75",
)
# Both take sides that are multiples of 14. The first was trained on 518, and
# the second takes pictures of one size, with a border of its mean colour.
PATCH, SHORT_SIDE = 14, 518
NORMAL_SIZE = (1064, 616)
MEAN, DEVIATION = np.array([[0.485, 0.456, 0.406], [0.229, 0.224, 0.225]])

# What is less than this part as near as the nearest thing counts as sky.
SKY = 0.02
# Normals this many degrees apart, or more, count nothing.
WRONG = 45
# An edge this far from the other picture's, as a part of the longer side, counts nothing.
EDGE_REACH = 1 / 120
# Hues this far apart in CIELAB, or more, count nothing.
HUE_REACH = 40


def model(name, url, sha256):
    path = TARGET / name
    if not path.exists():
        print(f"downloading {name}, 100 to 150 MB")
        path.parent.mkdir(exist_ok=True)
        with urllib.request.urlopen(url) as reply:
            data = reply.read()
        if hashlib.sha256(data).hexdigest() != sha256:
            sys.exit(f"the downloaded {name} is not the expected file")
        path.write_bytes(data)
    return onnxruntime.InferenceSession(str(path), providers=["CPUExecutionProvider"])


def run(session, pixels):
    pixels = pixels.transpose(2, 0, 1)[None].astype(np.float32)
    return [out.squeeze() for out in session.run(None, {session.get_inputs()[0].name: pixels})]


def blurred(image, reach):
    return cv2.GaussianBlur(image, (0, 0), reach)


def unit(vectors):
    return vectors / np.maximum(np.linalg.norm(vectors, axis=2, keepdims=True), 1e-6)


def estimated_nearness(session, photo, size):
    """How near each pixel is: 1 over its depth, but for an unknown scale and shift."""
    scale = SHORT_SIDE / min(photo.shape[:2]) / PATCH
    sides = [round(side * scale) * PATCH for side in photo.shape[1::-1]]
    rgb = cv2.resize(photo, sides, interpolation=cv2.INTER_CUBIC)[..., ::-1] / 255
    return cv2.resize(run(session, (rgb - MEAN) / DEVIATION)[0], size, interpolation=cv2.INTER_AREA)


def estimated_normals(session, photo, size):
    """Where each pixel faces: x to the right, y up and z away from the camera."""
    width, height = NORMAL_SIZE
    scale = min(width / photo.shape[1], height / photo.shape[0])
    wide, high = round(photo.shape[1] * scale), round(photo.shape[0] * scale)
    left, top = (width - wide) // 2, (height - high) // 2
    pixels = np.tile(MEAN * 255, (height, width, 1))
    inside = np.s_[top : top + high, left : left + wide]
    pixels[inside] = cv2.resize(photo, (wide, high), interpolation=cv2.INTER_CUBIC)[..., ::-1]
    normals = run(session, pixels)[1].transpose(1, 2, 0)[inside]
    # The model has y down.
    return unit(cv2.resize(normals, size, interpolation=cv2.INTER_AREA) * np.float32([1, -1, 1]))


def ranks(near):
    """The part of the pixels that are farther away than each. All sky is equally far."""
    near = np.maximum(near, SKY * near.max())
    _, places, counts = np.unique(near, return_inverse=True, return_counts=True)
    return ((np.cumsum(counts) - counts / 2) / near.size)[places].reshape(near.shape)


def depth_score(photo, picture):
    """Both are ranks."""
    if photo.std() == 0 or picture.std() == 0:
        return 0.0
    alike = float(np.corrcoef(photo.ravel(), picture.ravel())[0, 1])
    return 100 * (1 - np.sqrt(1 - min(max(alike, 0), 1) ** 2))


def smooth_normals(normals):
    """The photo's have no fine detail, so the picture's should not either."""
    return unit(blurred(normals, max(normals.shape) / 96))


def angles(photo, picture):
    """The degrees between two pictures of normals. Where one has none it is 90."""
    return np.degrees(np.arccos((photo * picture).sum(axis=2).clip(-1, 1)))


def normal_score(photo, picture, solid):
    """solid says which pixels of the photo are not sky."""
    if not solid.any():
        return 0.0
    right = 1 - np.minimum(angles(photo, picture)[solid] / WRONG, 1)
    # A direction that fills much of the photo, such as that of the floor,
    # counts more than a rare one, but only by the root of its share.
    boxes = np.floor((photo[solid] + 1) * 2.999).astype(int) @ [1, 6, 36]
    weights = 1 / np.sqrt(np.bincount(boxes)[boxes])
    return 100 * float((weights * right).sum() / weights.sum())


def edges_of(image):
    side = max(image.shape)
    grey = cv2.cvtColor(image, cv2.COLOR_BGR2GRAY).astype(np.float32)
    grey = blurred(grey, side * EDGE_REACH / 6)
    # The same contrast everywhere, so that dark places have edges too.
    away = grey - blurred(grey, side / 24)
    contrast = np.sqrt(blurred(away**2, side / 24))
    even = 128 + 40 * away / (contrast + 3)
    return cv2.Canny(even.clip(0, 255).astype(np.uint8), 60, 140) > 0


def edge_score(photo, picture):
    reach = max(photo.shape) * EDGE_REACH
    edges = [edges_of(image) for image in (photo, picture)]
    near = []
    for these, others in (edges, edges[::-1]):
        away = cv2.distanceTransform((~others).astype(np.uint8), cv2.DIST_L2, 5)
        near.append(1 - np.minimum(away[these], reach) / reach)
    near = np.concatenate(near)
    return 100 * float(near.mean()) if near.size else 0.0


def colour_score(photo, picture):
    hues = []
    for image in (photo, picture):
        soft = blurred(image, max(image.shape) / 96).astype(np.float32) / 255
        hues.append(cv2.cvtColor(soft, cv2.COLOR_BGR2LAB)[..., 1:])
    apart = np.linalg.norm(hues[0] - hues[1], axis=2)
    return 100 * float(1 - np.minimum(apart / HUE_REACH, 1).mean())


def bright(values):
    return cv2.applyColorMap((values.clip(0, 1) * 255).astype(np.uint8), cv2.COLORMAP_MAGMA)


def coloured(normals):
    return ((normals[..., ::-1] + 1) * 127.5).clip(0, 255).astype(np.uint8)


def score(name, photo, picture, shape, models):
    """Writes the pictures that compare the shapes, and gives each score."""
    size = picture.shape[1::-1]
    near = estimated_nearness(models[0], photo, size)
    solid = near > SKY * near.max()
    normals = [estimated_normals(models[1], photo, size), shape[..., :3]]
    normals = [smooth_normals(each) for each in normals]
    distance = shape[..., 3]
    depths = [ranks(near), ranks(np.where(distance > 0, 1 / np.maximum(distance, 1e-6), 0))]
    photo = cv2.resize(photo, size, interpolation=cv2.INTER_AREA)

    wrong = np.where(solid, angles(*normals) / WRONG, 0)
    apart = 2 * np.abs(depths[0] - depths[1])
    for what, images in (
        ("normals", [*map(coloured, normals), bright(wrong)]),
        ("depth", [*map(bright, depths), bright(apart)]),
    ):
        cv2.imwrite(str(PICTURES / f"{name}_{what}.png"), np.hstack(images))
    return {
        "normals": normal_score(*normals, solid),
        "depth": depth_score(*depths),
        "edges": edge_score(photo, picture),
        "colour": colour_score(photo, picture),
    }


def main():
    known = sorted(path.parent.name for path in SCENES.glob("*/reference.png"))
    names = sys.argv[1:] or known
    models = None
    print(" " * 12 + "".join(f"{what:>9}" for what in ("overall", *WEIGHTS)))
    for name in names:
        if name not in known:
            sys.exit(f"no scene {name} with a reference.png. There are: {', '.join(known)}")
        photo = cv2.imread(str(SCENES / name / "reference.png"))
        picture = cv2.imread(str(PICTURES / f"{name}.png"))
        shape = PICTURES / f"{name}_shape.npy"
        if picture is None or not shape.exists():
            sys.exit(f"no picture of {name} with its shape. Run cargo run --release -- --benchmark first")
        small = cv2.resize(photo, picture.shape[1::-1], interpolation=cv2.INTER_AREA)
        if np.array_equal(small, picture):
            print(f"{name:<12}{'identical':>9}")
            continue
        models = models or [model(*DEPTH_MODEL), model(*NORMAL_MODEL)]
        scores = score(name, photo, picture, np.load(shape), models)
        overall = sum(weight * scores[what] for what, weight in WEIGHTS.items())
        print(f"{name:<12}" + "".join(f"{each:>9.1f}" for each in (overall, *scores.values())))


if __name__ == "__main__":
    main()
