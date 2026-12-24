# Feedback on Slime from building Sanctum

Sanctum is a cathedral of about 1,700 lines and 109,000 records. These notes come from the workarounds in it. Nothing here is built yet.

**The rule: the language stays compact, and so does the interpreter.** It runs for every step of every ray, so a feature should be worked out when the file is read if it can be, and turned into records that exist already. A new instruction has to earn its place.

| | Feature | Decision | New in the interpreter |
|---|---|---|---|
| 1 | Arc, Bézier and polyline | Yes | Nothing at first: cut into short lines |
| 2 | `populate` | Yes, along a curve only | Nothing: becomes placed copies |
| 3 | `nth`, and unpacking rows in `for` | Yes | Nothing |
| 4 | `elongate` | Yes, in place of non-uniform scale | One small instruction, which replaces `CAPSULE` |
| 5 | Taper and twist | Yes, taper first | Taper: an addition to `extrude`. Twist: one instruction |
| 6 | Half-space and look-at | Yes | Nothing: a box, and a rotation |
| 7 | Foliage: `quad` and `scatter` | Yes | Nothing: quads are drawn beside the solids |
| | `ngon` | No, `polygon` covers it | |

## 1. Curves

**What the file does today.** A pointed arch is two circles cut together inside a union. A vault rib is a sweep through 17 points worked out with `sin`. A cypress is a revolved polygon of 25 points.

**Are arc, Bézier and polyline enough?** Yes, as segments. What is also needed is a way to join them, because most outlines mix them: a pointed arch is a line, two arcs and a line.

```clojure
(path [-1 0] (line [-1 3]) (arc [0 4.73] :r 2) (arc [1 3] :r 2) (line [1 0]))
```

- **One value, many users.** `polygon`, `stroke`, `sweep` and `populate` should all take a path. A plain list of points stays a polyline, so old files keep working.
- **2D and 3D.** Lines and Béziers work the same in 3D. An arc in 3D also needs its plane, which a third point on the arc gives: `(arc :through [x y z] [x y z])`.
- **A curve through points** is handy for vines, ropes and cables. It can be turned into Béziers when the file is read, so it needs nothing new in the renderer.

**In the renderer.** Start with nothing new: cut arcs and Béziers into lines when the file is read, to a tolerance, and pass them on as the vertices that `polygon`, `stroke` and `sweep` take today. The price is more vertices, and each one is measured on every step.

If that proves slow or shows corners, let the interpreter learn arcs, and only arcs. A vertex record has an unused number that could say how far its edge bulges, so no new instruction is needed, but the loop over the edges gets a branch. Béziers can become arcs when the file is read. Measure before doing this.

## 2. `populate`, along a curve

`(populate a curve)` places copies of `a` at equal distances along a path and turns each one to it. A profile goes along a 2D path and a solid along a 3D one.

```clojure
(populate :count 14 figure path)
(populate :spacing 0.8 leaf path :up [0 1 0])
```

This would have replaced the hand-written trigonometry for the 56 figures round the main portal and the leaves on the gate.

- **It is all done when the file is read.** The result is a union of moved and turned copies, so the interpreter does not change.
- **`:up` in 3D.** The direction of the curve leaves one turn open. Without an up, the copies roll. Default to +y.
- **The cost is one full copy per placement.** 100 copies of a 200-record figure are 20,000 records. A straight line can become `array` and a full circle `ring`, which cost two copies, where the copies do not overlap.
- **To decide: which axis follows the curve?** Suggestion: +x follows it. In 2D, +y then points away from the curve, and a figure that fronts -z keeps its front.
- **Ends.** On an open path, the first and last copies stand on the ends. On a closed one, the last does not land on the first.

Solids are not placed over a surface. Their copies have to become records, so the points would be needed while the file is being compiled. Quads do not have that problem: see `scatter` in item 7.

## 3. `nth` and unpacking

The file reads items out of rows with `(dot d [0 0 1 0])` 41 times.

```clojure
(nth d 2)
(for [[x y r] rows] (translate [x y 0] (sphere :r r)))
```

- Count from 0, like `range`.
- Let `let` unpack too, and function parameters if it comes for free.
- A row of the wrong length should be an error that names the line.
- `dot` only reads numbers. `nth` should return anything: a vector, a material or a shape.

## 4. `elongate`

Elongating beats non-uniform scale, because it does not distort distances. The two versions differ:

| | First: `p - clamp(p, -h, h)` | Second: `max(abs(p) - h, 0)` with a correction |
|---|---|---|
| Shapes that are not symmetric | Works | Wrong: `abs` mirrors one corner into all eight |
| Along one axis | Good inside and outside | Good inside and outside |
| Along two or three axes | The distance is flat in a core in the middle | The correction fills that core |
| Instructions | One, on the position | One on the position and one on the distance |

**Suggestion: the first.** It works on any shape, and it is a single step on the position, like `translate`. The second needs one more on the distance. The flat core never makes the tracer overshoot. It matters only to operations that use the depth inside, such as `shell`, a negative `offset` or a `smooth-union` deep in the shape.

```clojure
(elongate [1 0 0] (torus :r 0.5 :tube 0.1))   ; a chain link
```

- Take full lengths, as sizes do elsewhere, and halve them inside.
- The texture will stand still across the stretched part unless its coordinates are moved along with it.

**It replaces `CAPSULE`.** A capsule is a sphere elongated along y, with exactly the same distance. The same change adds `ELONGATE` and removes `CAPSULE`, and `ELONGATE` takes over its number, 33, so the interpreter stays at 40 instructions.

- **The language keeps `capsule`.** `(capsule :r 0.2 :h 2)`, `:from` and `:to` work as before, and become an `ELONGATE` and a `SPHERE` when the file is read.
- **Its texture has to stay as it is.** `capsule_uv` is `sphere_uv` plus how far up the wall the point is. Without that, v stands still along the wall and smears the image. `ELONGATE` has to remember how far it moved the sample, and `SPHERE` has to add the part along y to v.
- **Other elongated shapes smear** along the stretched part at first. Which way their coordinates should move depends on the shape and the direction, so each primitive would need its own correction. Plain colours are not affected.
- **The price:** a capsule becomes two records instead of one, and four where the position has to be saved around it.

**What it does not give.** An elongated sphere is a capsule or a rounded slab, not an ellipsoid. For heads and tree crowns, item 1 helps more: a curved outline through `revolve` gives any round egg shape. Only an ellipsoid with three different widths is still missing.

## 5. Taper and twist

As options on `extrude`:

```clojure
(extrude 4 :taper 0.3 p)
```

- **Taper first.** It is the more useful of the two: robes, leaves and horns. Taper to 0 makes a pyramid, where spires are now built by intersecting four slabs.
- **Twist later, if a model needs it.** Sanctum did not.
- **Both distort distances**, unlike `elongate`, so the result must be divided by the largest stretch or the tracer will step through thin parts. That makes such shapes slower to trace. A strong twist on a wide profile is the worst case.
- **Leave `sweep` as it is** for now, to keep its instruction simple.

## 6. Half-space, look-at, `ngon`

**Half-space.** The apse cuts its octagon in half with an oversized box. Give the plane and the side to keep:

```clojure
(intersection s (half-space :at [0 0 44] :normal [0 0 1]))
```

It needs no instruction of its own. When the file is read, it can become a box just large enough for the shape that it cuts, which also keeps the bounding box tight. It makes sense only inside `intersection` and `difference`, so using it anywhere else should be an error.

**Look-at.** About 39 rotations in the file are only quarter turns that point something along another axis.

```clojure
(look-at [1 0 0] (k-window 4 6 m-glass-blue))
```

- The file models everything with its front towards -z, so look-at should turn -z to the given direction and keep +y up.
- `:from` and `:to` already do this for cylinders, beams and extrusions. This is the same for any shape.
- It becomes a rotation when the file is read.

**`ngon`: not needed.** You are right that `polygon` with `for` makes one. What I was missing was the pyramid on top of it, and taper gives that.

## 7. Foliage: `quad` and `scatter`

Leaves, grass and tufts of hair are best drawn as textured quads with alpha clipping. Slime cannot make or export them today.

**Quads do not go through the interpreter.** A quad has no thickness, so it has no inside to measure, and clipping would mean reading an image at every step of a ray. They are a second kind of output beside the solids: a list of places, sizes and images.

### `quad`

```clojure
(quad :size [0.1 0.4] :color "grass.png" :cutoff 0.5)
```

- **It carries its own look**, not a `material`. `:cutoff` means nothing on a solid, and `:scale` means nothing on a quad, whose image fills it once.
- `:color` is an image or `[r g b]`, as in `material`. `:cutoff` defaults to 0.5 and `:roughness` to matte.
- Seen from both sides.
- The origin is the middle of the bottom edge, so that grass grows out of a surface.
- It can be moved, turned, scaled, mirrored, repeated and put in a union with solids. Cutting, blending or offsetting it is an error.
- `paint` leaves it alone, as it already has a colour: `(paint m-bark (tree))` paints the trunk and not the leaves.
- Quads do not count towards the 255 materials.
- Unlike `rectangle`, it is not a profile: it cannot be extruded, revolved or swept.

### `scatter`

```clojure
(defn grass [] (quad :size [0.1 0.4] :color "grass.png"))
(scatter :count 5000 :seed 1 :facing [0 1 0] (grass) lawn)
```

| | `populate` | `scatter` |
|---|---|---|
| Places copies | Evenly along a curve | At random over the surface of a solid |
| Copies | Solids, profiles or quads | Quads only |
| Options | `:count` or `:spacing`, `:up` | `:count`, `:seed`, `:facing`, perhaps `:apart` for the smallest gap |

**It works before meshing.** Compile the file first, then ask the finished shape for points:

1. Shoot random lines through the box of the solid, their places and directions evenly spread, from the seed.
2. Trace each line and keep every place where it crosses the surface, not only the first. The crossings are then even over the area. Random points pulled to the nearest surface would bunch up at edges and corners.
3. Take the normal from the gradient. The quad stands along it, with a random turn around it.
4. Drop points that face the wrong way, stand too close to another, or lie inside another solid of the model.

This is a new compute pass beside the ones in `Field`, and no new instruction. Changing a parameter means scattering again. A few thousand points should be quick, but that is not measured, and the copies may jump as the shape changes.

### What each part needs

| Part | Today | Needed |
|---|---|---|
| Image reader | Keeps alpha | Nothing |
| Interpreter | | Nothing |
| Mesh view | Triangles with depth | A pass that discards clipped pixels |
| Export | One baked, opaque material for the file | A clipped, double-sided material for each image, and one mesh that many nodes share |
| SDF view | The traced picture writes no depth | Write depth, so that quads and solids hide each other |

The SDF view is the hard part. Until it is done, quads would be missing from the view that is used most.

**Later:** long hair needs a strip that bends along a path, for which the name `ribbon` is free.

## Also found on the way

Not discussed yet.

1. **Export fails on large meshes.** `surfaces` in `src/gpu/field.rs` sends every point in one buffer, so about 2.8 million points is the limit: "3051924 points are too many for this GPU". Sending them in runs of 2 million fixed it in a private copy, in about ten lines.
2. **An export has one texture of 2048 for the whole model** unless `--bake-resolution` says more. On a large scene the stone turns blurry up close. An option to keep the original images and their coordinates would help. The walkthrough needed its own exporter for this.
3. **Some bounding boxes are far too large.** The crossing tower's is 36 m wide, about twice its real size, and the apse's reaches some 30 m into the nave. Rotation is the likely cause, as a turned box gets a new box around it each time. Not measured.
4. **Cuts that end exactly on a face leave a speckled film.** Arches cut down to y = 0 did this at the doors. A warning would be hard, but a line in the reference would help: cut a little past the face.
5. **There are no lights.** `m-glow` is only a bright colour, so all the lamps of the walkthrough were placed in Blender.

## Suggested order

Steps 1 to 3 leave the interpreter as it is.

1. `nth`, unpacking, half-space and look-at.
2. Paths with lines, arcs and Béziers, cut into lines.
3. `populate` along a path.
4. `elongate`, and remove `CAPSULE` in the same change: still 40 instructions. Check that a textured capsule looks the same, and time a large scene such as Skyhaven before and after.
5. Taper, timed the same way.
6. Quads: `quad` in the mesh view and the export, then `scatter`, then depth in the SDF view.
7. Only if needed: true arcs, twist, and `ribbon`.
