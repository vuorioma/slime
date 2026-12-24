# Slime 2: the next steps

A plan, judged by `PILLARS.md`. Nothing here is built yet.


## 1. A benchmark that runs with one command

For every scene in `benchmark`:

- **Correctness:** draw it from a few fixed cameras and count the pixels that visibly differ from the saved pictures.
- **Context:** the lines of the scene, and of the language page and the small examples.
- **Time:** reading and encoding, and drawing, each by itself. Draw one frame first and leave it out. Then take the middle of a few.

It saves a baseline to compare with, which changes only on request. It draws few and small frames: 384 x 384 was enough to see a difference of 1%.

## 2. A terrain scene with a reference

A real landscape as a 3D model, made from a height map, with fixed cameras. Make it in Slime as well as it goes today, and measure how far off the outline and the depth are. This is what `DISPLACE` has to beat.

## 3. `DISPLACE`

```clojure
(displace "terrain.png" :height 20 :scale 200 ground)
```

Pushes the surface out along its normal by a height map. The image is read at `p.xz`, seen from above, and `:scale` is how many units one image covers. On flat ground this gives exactly the terrain in the image.

**In the interpreter,** it is one instruction with the image, the height and the scale, and a data record with the safety factor below. It subtracts the height from the distance on top of the stack.

- **It gets its own version of the shader,** used only for models with a `displace` in them. In a test, an unused instruction that reads an image made Sanctum 18% slower and Skyhaven 15%. All other models keep the shader they have today. The lines of `DISPLACE` can be marked and left out, as the `uv` lines are.
- **Every place that runs the interpreter** needs the image: the tracer, and the passes that sample the mesh.
- **Steep images need shorter steps.** The encoder finds the steepest slope in the image and works out a factor for the distance. Without it the tracer steps through the surface and leaves holes.
- **Far from the surface,** it can subtract the whole height and skip the image.
- **The position** has to be the one from before the shape moved it, so the encoder saves it where needed.
- **The box** grows by the height.

**Known limits,** for the language page where they matter:

- The sides of the ground swell too. Cut the terrain a little inside its edges.
- An 8-bit image makes terraces: a height of 20 gives steps of about 0.08. Check whether the image reader keeps 16 bits.

**Done when** the terrain scene is much closer to its reference, or as close with fewer lines, and Sanctum and Skyhaven have not changed in pictures or time.

## 4. Faster without changing the pictures

- **Tighter boxes around a turned `revolve`.** Today it gets the box of a cylinder around it. Measuring the profile itself gives a smaller one, so more can be skipped. Time it by itself.
- **Reading and encoding** took 350 to 390 ms for the two scenes. That includes listing the program and comes from the debug build. Find out how much is really encoding, and where it goes.

## Waiting for a scene

| Idea | What it needs |
|---|---|
| `TWIST`, as an option on `extrude` | A twisted column, a drill or a rope. Nothing in the interpreter can do it today |
| `:project "triplanar"` for `displace` | A planet or a boulder. Three image reads, blended by the direction from the middle of the shape |
| `:project "uv"` for `displace` | Bumps that line up with a colour image, such as bricks. The fast version of the interpreter has no texture coordinates |

## Dropped

| Idea | Why |
|---|---|
| `INTERSECTION` + `DIFFERENCE`, `OFFSET` + `SHELL`, `RING` + `RING_FLAT` | Only tidier inside. Any change to the shader can make it 16 to 18% slower |
| `MIRROR` without `REFLECT` | The same, and paint can change where two copies overlap |
| Removing `CONE` | Sanctum has 832 of them. It got 0.6% slower, 14 of 147,456 pixels visibly differed, and the textures on the caps would change |
| Removing `TORUS` | 4 records in place of 1, and nothing gained |
| A ceiling on the number of instructions | One more costs about 0.15% of a frame. Measuring each change says more |
