# Slime 2: the next steps

A plan, judged by `PILLARS.md`. Steps 1 to 3 are built, and part of step 4.


## 1. A benchmark that runs with one command (built)

`cargo run -- --benchmark`, and `--save-baseline` to change the baseline. The README says how it measures.

For every scene in `benchmark`:

- **Correctness:** draw it from one fixed camera and measure the PSNR against the scene's reference picture, typically a photo.
- **Context:** the lines of the scene, and of the language page and the small examples.
- **Time:** from code to screen, in the SDF view with a warm interpreter, and drawing by itself. Do it once first and leave that out. Then take the middle of a few.

It saves a baseline to compare with, which changes only on request. It draws few and small frames: 384 x 384 was enough to see a difference of 1%.

## 2. A terrain scene with a reference (built)

`benchmark/helens`: Mount St. Helens from Johnston Ridge, with a photo, a 16-bit height map of the same place, and the camera fitted to the skyline. There is no version without `DISPLACE` to compare with.

## 3. `DISPLACE` (built)

```clojure
(displace "terrain.png" :height 20 :scale 200 ground)
```

Pushes the surface out by a height map, read at `p.xz`. The language page says how to use it. How it works:

- **It has its own version of the shader,** used only for models with a `displace` in them. Lines marked `displace` are left out of the other.
- **Steep images need shorter steps.** One factor from the steepest slope of the image would be 6 for Helens and more than 100 where an image does not repeat cleanly. So `heights.rs` stores the highest, the lowest and the steepest around every cell of 8, 32, 128 pixels and so on. A sample takes the longest step that one of them proves safe.
- **Blends, offsets and a `displace` in another one** need a distance without jumps. They get the plain difference, marked raw, and a `CALM` after them makes the result safe.
- **The slope has no jumps,** since each height is blended from nine pixels. That rounds off the sharpest peaks by a fraction of a pixel.

## 4. Faster without changing the pictures

- **Tighter boxes around a turned `revolve`.** Today it gets the box of a cylinder around it. Measuring the profile itself gives a smaller one, so more can be skipped. Time it by itself.
- **Images are kept (built).** They stay in memory and on the GPU while the model uses them and their files do not change.
- **Repeated calls are remembered (built).** A function called again with the same arguments gives the shape it gave before, within one evaluation. With the images, this took code to screen from 259 to about 116 ms for Sanctum and from 374 to about 195 ms for Skyhaven, in the debug build.
- **Remembering calls between changes** would save more after a small edit. It needs to know what each function depends on, and shapes hold the numbers of their materials, which can change. Evaluating takes about 26 and 59 ms now.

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
