# Slime

Slime is a small, Clojure-like language for procedural 3D modeling. You describe how to build a solid in a `.slime` file. A Rust encoder turns that description into a compact program, and a GPU interpreter draws the solid directly from its signed distance field (SDF).

**Today, Slime is a working Windows prototype.** You can write reusable shape functions, adjust parameters, reload a model while it runs, and inspect the instructions sent to the GPU. The viewer renders in monochrome and can export the model as a glTF mesh. Materials and point rendering are future work.

![A lantern, a perforated gear and a hollow block rendered together in Slime](web/gallery.png)

[Gallery source](examples/gallery.slime) · [Language reference](web/slime.html) · [How it works](#how-it-works) · [Vision](#vision)

## Run the viewer

You'll need Windows, a graphics adapter with Vulkan or DirectX 12 support, stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools and a Windows SDK. The first build downloads dependencies from crates.io.

Double-click **`run.cmd`** in the project directory. It runs the tests, builds the viewer and opens [session.slime](session.slime), a cube. Edit that file and save it to see your changes. The viewer resets `session.slime` to the cube every time it starts without a file argument, so save anything you want to keep under another name.

To open the gallery shown above, run `.\run.cmd examples\gallery.slime` from PowerShell. Its three objects share one scene, one camera and one draw call. All six adjustable parameters are declared in the file's final function, `myshape`.

| Input | Action |
| --- | --- |
| Drag with the left button | Turn the camera around the point it looks at. |
| Drag with the right or middle button | Slide that point, and the view with it. |
| Scroll | Move the camera nearer or farther. |
| Double-click | Put the camera back at its start. |
| M | Switch between the mesh view and the SDF view. |
| B | In the SDF view, show or hide the bounding boxes: the whole model's, and one for every hard union of solids. Their colour shows nesting: blue for the whole model, then cyan, green, yellow, orange and red for unions inside unions. |
| R | Reload the file and put the parameters back to their defaults. |
| Esc | Close the viewer. |

The **Parameters** window has a slider for every numeric parameter of `myshape`. A slider runs from zero to twice the parameter's default; type into the number box to go further. **reset** restores the default. It also has the view switch, the mesh resolution, the bounding-box switch and **Reload**. A second window, **Export**, has **Export glTF**, which writes the mesh beside the `.slime` file with the extension `.glb`. **Parameters** sits in the bottom left corner and **Export** in the bottom right. Both start folded; click the arrow in a title to open it. The time the last frame took to draw is in the top right corner.

The viewer has two views of the model. The **mesh view**, which it starts in, draws triangles and stays fast while you move the camera. The GPU interpreter samples distances on a grid over the model's box, and a surface-nets mesher turns them into triangles. **Mesh resolution** is the number of grid cells along the model's longest side, 96 unless you change it; parts thinner than a cell are lost and sharp edges come out slightly rounded. The mesh is made again when the model or the resolution changes. The **SDF view** sphere-traces the exact surface. It is slower, so it draws one picture when something changes and keeps showing it until the next change.

To export without opening a window, run `slime --export out.glb [--resolution n] file.slime`.

The viewer also reloads the file by itself whenever you save it. The sliders keep their values then.

The camera starts at x = 0, y = 0, z = −5 and looks at the origin, with +x to the right and +y up. It does not move to fit the model.

If a reload fails, the previous model stays visible. The panel shows the error in red and the console has it too. If Windows reports that `slime.exe` is locked during a rebuild, close the running viewer first. Editing a `.slime` file only requires saving it.

## Build a shape

A file defines one entry function, `myshape`, that returns a solid. This example cuts six holes in a circular profile and extrudes it into a tilted disk.

```clojure
(def count 6)

(defn cutter [angle radius]
  (rotate angle (translate [0.6 0] (circle radius))))

(defn myshape [(hole 0.12) (depth 0.3)]
  (let [step (/ tau count)
        cuts (for [i (range count)]
               (cutter :angle (* step i) :radius hole))]
    (rotate [-0.28 0.45 0]
      (extrude depth (difference (circle 1) cuts)))))
```

Save it as `disk.slime` beside `run.cmd`. From PowerShell in that directory, run `.\run.cmd disk.slime`.

Try moving the **`hole`** slider. The holes grow or shrink. Now change **`count`** in the file from 6 to 8 and press **R**. Both edits make the encoder produce the program again. The first comes from the panel and lasts until you press **R**. The second is in the file.

A bare parameter of `myshape` starts at 1. Write a default as `(name default)`. Numeric parameters are adjustable in the viewer, and their values are written into the instructions like any other number, so a parameter can also set a loop count. Strings and vectors are fixed in the file. Use `[]` for no parameters.

### Geometry vocabulary

| Category | Type rule | Forms |
| --- | --- | --- |
| Primitives | Create a solid or a profile from values | `box`, `sphere` · `circle`, `rectangle`, `polygon` |
| Operations | Take one or more shapes of the same type and return that type | `translate`, `rotate`, `scale`, `union`, `intersection`, `difference`, `smooth-union`, `offset`, `shell` |
| Conversions | Change a profile into a solid | `extrude` along Z, `revolve` around Y |

The [compact language reference](web/slime.html) covers syntax, arguments, vector arithmetic and dimensions. Open it locally in a browser.

### Examples to explore

| File | What to look for |
| --- | --- |
| [session.slime](session.slime) | The startup file. A tilted cube that encodes to two instructions. |
| [boxes.slime](examples/boxes.slime) | Three translated boxes share a parent rotation. |
| [lantern.slime](examples/lantern.slime) | A revolved polygon forms the lantern roof. A loop places the four posts. |
| [gear.slime](examples/gear.slime) | The same radial pattern places teeth and cuts holes before extrusion. |
| [solids.slime](examples/solids.slime) | Intersection, shell, subtraction and smooth union shape a hollow block. |

## How it works

Every solid answers a question about a point in space. A negative value means the point is inside, a positive value means it is outside, and zero marks the surface. The viewer uses the distance estimate to advance a ray toward that surface. This is called **sphere tracing**.

| When | Work |
| --- | --- |
| On load, reload or a parameter change | The [Rust evaluator](src/slime/eval.rs) expands functions and loops and folds constants. The [encoder](src/slime.rs) emits instructions in evaluation order and checks both stack depths. |
| At each sample | The [WGSL interpreter](src/trace.wgsl) runs the instructions. A position stack saves sampling points across branches. A distance stack holds results until an operation combines them. |

The [viewer](src/main.rs) uses winit for the window and [wgpu](src/gpu.rs) for rendering. It draws with Vulkan and falls back to Direct3D 12 when no Vulkan adapter is available. The gallery currently encodes to 296 records, or 4,736 bytes. It needs two saved positions and four distance slots.

### Inspect the instructions

The console prints the encoding at startup and after a successful reload. After building, you can also inspect a file without opening a window.

```powershell
cargo run -- --dump session.slime
cargo run -q -- --dump examples\gallery.slime > gallery.txt
```

```text
  PC  OPCODE   ARG0     ARG1     ARG2      DECODED
0000  00000001 3f000000 3f19999a 00000000  ROTATE 0.5 0.6 0
0001  00000002 3f266666 3f266666 3f266666  BOX_HALF_EXTENTS 0.65 0.65 0.65
```

Each record contains four 32-bit words. Multiply the record index by 16 for its byte offset. The first word selects the instruction. Numeric operands store float bits. A polygon stores an integer count followed by vertex records. The [disassembler](src/slime/dump.rs) lists the parameters and their current values above the instructions.

### Render a preview image

To check a model without opening a window, write it to a PNG.

```powershell
cargo run -q -- --render preview.png session.slime
cargo run -q -- --render wide.png --set hole=0.2 --set depth=0.5 disk.slime
```

The image is 768 pixels square and holds four views, with the camera a quarter turn further around the model in each: front and right on top, back and left below. Parameters keep their defaults unless `--set name=value` gives one a value; `--set` works the same way with `--dump` and when opening the viewer. Add `--bounds` to draw the bounding boxes of the model and of every hard union in each view. Add `--no-cull` to encode without `SKIP` records or a bounding box, which is useful for comparing pictures. After the first run, a render takes about a quarter of a second.

### Current limits

- Scaling is uniform and positive. Boolean operations preserve the intended surface but can lose exact interior distance. Shells and inward offsets can show seams near overlaps.
- The ray marcher clips every ray to a bounding box around the whole model, so rays that miss it never run the interpreter. When the whole model is rotated, the box turns with it. Boxes are measured at the current parameter values, so the viewer encodes the program again each time a parameter changes.
- Only hard unions skip distant geometry. Before each operand of a `union` that is at least eight records long, the encoder stores a `SKIP` instruction and a bounding box on the operand's own axes, as a `CENTRE` and a `HALF_SIZE` record. The interpreter jumps over the operand when the sample is farther from that box than from the surface found so far, which leaves the result unchanged. A rotated operand whose turned box is much larger than its own gets a second `SKIP` after its `ROTATE`. All other operations are still evaluated at every sample. The viewer draws at most 256 boxes. Repetition also expands the instruction stream.
- Each stack holds 16 entries. A program can contain 65,536 records. A polygon can have 1,024 vertices and a range can produce 4,096 elements. Construction also has work and nesting limits.

## Vision

The goal is to describe a wide variety of shapes with a small geometric vocabulary, then use the same description for interactive rendering and mesh generation. The gear illustrates the design principle. Its teeth are repeated polygons, its holes are circles, and a single extrusion gives it thickness. The interpreter needs no special instruction for gears.

The following directions are proposals.

- **Curves and sweeps.** Add curves as a geometry type. Sweep a profile along a path to form a pipe, branch or rail. Expose points and local frames along that path so other shapes can follow it.
- **Larger scenes.** Derive spatial bounds from known geometry operations, skip distant branches during evaluation and share repeated geometry. Measure the effect on both editing latency and rendering time.
- **Materials and fine detail.** Carry material information through shape operations. A complementary point system could draw oriented quads for details such as leaves. A tree could use the same branch curves to build solid wood and place foliage.
- **Mesh generation.** Sample the same field used by the viewer to extract a surface mesh. A model should keep its proportions, cutouts and parameter values when it leaves the viewer.

A useful test for a new feature is whether it belongs in a reusable Slime function. New interpreter instructions are most valuable when they enable a new kind of geometry, preserve reliable distance estimates or make evaluation substantially faster.

## Development

From an x64 Visual Studio developer shell, run the following in the project directory.

```powershell
cargo test --locked
cargo test --locked -- --include-ignored
cargo clippy --locked --all-targets -- -D warnings
```

The first command tests the language and validates WGSL. The second also runs the DX12 distance checks on a real adapter. The third checks the Rust code for warnings.
