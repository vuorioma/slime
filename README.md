# Slime

Slime is a small, Clojure-like language for procedural 3D modeling. You describe how to build a solid in a `.slime` file. A Rust compiler turns that description into a compact program, and a GPU interpreter draws the solid directly from its signed distance field (SDF).

**Today, Slime is a working Windows prototype.** You can write reusable shape functions, animate and adjust parameters, reload a model while it runs, and inspect the instructions sent to the GPU. The viewer renders in monochrome. Mesh export, materials and point rendering are future work.

![A lantern, a perforated gear and a hollow block rendered together in Slime](gallery.png)

[Gallery source](gallery.slime) · [Language reference](slime.html) · [How it works](#how-it-works) · [Vision](#vision)

## Run the gallery

You'll need Windows, a DirectX 12 adapter, stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools and a Windows SDK. The first build downloads dependencies from crates.io.

Double-click **`run.cmd`** in the project directory. It runs the tests, builds the viewer and opens [gallery.slime](gallery.slime). The three objects share one scene, one camera and one draw call. All six adjustable parameters are declared in the file's final function, `myshape`.

| Key | Action |
| --- | --- |
| Tab | Select the next parameter. Its name and value appear in the title bar. |
| ← / → | Decrease or increase the selected value. |
| Home | Restore the selected value's default. |
| ↑ / ↓ | Zoom in or out. |
| Space | Pause or resume animation. |
| R | Reload the file and reset the controls and zoom. |
| Esc | Close the viewer. |

If a reload fails, the previous model stays visible. Check the console for the error. If Windows reports that `slime.exe` is locked during a rebuild, close the running viewer first. Editing a `.slime` file only requires a reload.

## Build a shape

A file defines one entry function, `myshape`, that returns a solid. This example cuts six holes in a circular profile and extrudes it into a rotating disk.

```clojure
(def count 6)

(defn cutter [angle radius]
  (rotate angle (translate [0.6 0] (circle radius))))

(defn myshape [rotation (hole 0.12) (depth 0.3)]
  (let [step (/ tau count)
        cuts (for [i (range count)]
               (cutter :angle (* step i) :radius hole))]
    (rotate [-0.28 0.45 rotation]
      (extrude depth (difference (circle 1) cuts)))))
```

Save it as `disk.slime` beside `run.cmd`. From PowerShell in that directory, run `.\run.cmd disk.slime`.

Try changing **`hole`** with the arrow keys. The holes grow or shrink while the disk rotates. Now change **`count`** in the file from 6 to 8 and press **R**. The first edit changes a number in the running program. The second changes how many cutters the compiler builds.

A bare first parameter of `myshape` receives the animated angle in radians. Other bare parameters start at 1. Write a default as `(name default)`. Numeric defaults are adjustable at runtime. Strings and vectors are construction values. Use `[]` for no parameters.

### Geometry vocabulary

| Category | Type rule | Forms |
| --- | --- | --- |
| Primitives | Create a solid or a profile from values | `box`, `sphere` · `circle`, `rectangle`, `polygon` |
| Operations | Take one or more shapes of the same type and return that type | `translate`, `rotate`, `scale`, `union`, `intersection`, `difference`, `smooth-union`, `offset`, `shell` |
| Conversions | Change a profile into a solid | `extrude` along Z, `revolve` around Y |

The [compact language reference](slime.html) covers syntax, arguments, vector arithmetic and dimensions. Open it locally in a browser.

### Examples to explore

| File | What to look for |
| --- | --- |
| [myshape.slime](myshape.slime) | A rotating box that compiles to two instructions. |
| [myshape2.slime](myshape2.slime) | Three translated boxes share a parent rotation. |
| [myshape3.slime](myshape3.slime) | A revolved polygon forms the lantern roof. A loop places the four posts. |
| [gear.slime](gear.slime) | The same radial pattern places teeth and cuts holes before extrusion. |
| [solids.slime](solids.slime) | Intersection, shell, subtraction and smooth union shape a hollow block. |

## How it works

Every solid answers a question about a point in space. A negative value means the point is inside, a positive value means it is outside, and zero marks the surface. The viewer uses the distance estimate to advance a ray toward that surface. This is called **sphere tracing**.

| When | Work |
| --- | --- |
| On load or reload | The [Rust evaluator](src/slime/eval.rs) expands functions and loops and folds constants. The [compiler](src/slime.rs) emits instructions in evaluation order and checks both stack depths. |
| Once per frame | The [parameter evaluator](src/slime/params.rs) computes expressions that depend on live values and updates a uniform buffer. The instruction buffer stays fixed. |
| At each sample | The [WGSL interpreter](src/trace.wgsl) runs the instructions. A position stack saves sampling points across branches. A distance stack holds results until an operation combines them. |

The [viewer](src/main.rs) uses winit for the window and [wgpu with Direct3D 12](src/gpu.rs) for rendering. The gallery currently compiles to 296 records, or 4,736 bytes. It needs two saved positions and four distance slots.

### Inspect the instructions

The console prints the encoding at startup and after a successful reload. After building, you can also inspect a file without opening a window.

```powershell
.\target\debug\slime.exe --dump myshape.slime
.\target\debug\slime.exe --dump gallery.slime > gallery.txt
```

```text
  PC  OPCODE   ARG0     ARG1     ARG2      DECODED
0000  00000201 00000000 00000000 00000000  ROTATE 0 $rotation 0
0001  00000002 3f266666 3f266666 3f266666  BOX_HALF_EXTENTS 0.65 0.65 0.65
```

Each record contains four 32-bit words. Multiply the record index by 16 for its byte offset. The first word's low byte selects the instruction. Bits 8–10 flag operands that reference uniform slots. Other numeric operands store float bits. A polygon stores an integer count followed by vertex records. The [disassembler](src/slime/dump.rs) lists named parameters and derived expressions above the instructions.

### Current limits

- Scaling is uniform and positive. Boolean operations preserve the intended surface but can lose exact interior distance. Shells and inward offsets can show seams near overlaps.
- The interpreter evaluates the full program at every sample. Repetition expands the instruction stream, so a large array can be expensive even when most copies are off screen.
- Each stack holds 16 entries. A program can contain 8,192 records and 256 runtime scalars including derived values. A polygon can have 1,024 vertices and a range can produce 4,096 elements. Construction also has work and nesting limits.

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
