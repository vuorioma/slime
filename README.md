
<div align="center">

<img width=128 src="resources/icon.png"></img>

**A 3D modeling language and renderer built for coding agents, based on signed distance fields and interpreted on the GPU.**

**[Get started](#get-started) · [Language reference](https://vuorioma.github.io/slime/) · [Examples](examples) · [SKILL.md](docs/SKILL.md)**

</div>

> [!WARNING]  
> Slime is early pre-alpha and will change a lot, with no backward compatibility before 1.0. 

Slime is a Clojure-like language for procedural 3D modeling and rendering. The program is encoded in Rust and interpreted on the GPU. 

- **Shapes read like sentences.** A box over there, combined with a cylinder over there.
- **Fits in a single prompt.** The whole language is [one page](https://vuorioma.github.io/slime/).
- **Rapid feedback loop.** A structural code change re-draws in about 50-500ms.
- **Animate anything.** Any literal used to construct the shape can be animated per frame.
- **Massive scale.** The interpreter handles large scenes gracefully by skipping over large distances.
- **Looks real.** The language supports procedural materials and volumes.

## Get started

You need Windows, a graphics card with Vulkan or DirectX 12, [Rust](https://rustup.rs/) and the Visual Studio C++ Build Tools with a Windows SDK.

```powershell
git clone https://github.com/vuorioma/slime
cd slime
.\scripts\run.cmd examples\teapot.slime
```

Opens the viewer. Drag to turn, scroll to zoom, and edit the file while it is open. See [the viewer](#the-viewer) for the rest of the controls. Without a file, `scripts\run.cmd` opens a cube to play with in `target\session\scratchpad.slime`, which every start resets.

### Linux

Slime builds on Linux with `cargo build --release`, which needs a C compiler. Use `target/release/slime` where this page has `cargo run -q --release --`. Rendering with `--render` needs a Vulkan driver, but no screen. `sh scripts/get-oidn.sh` downloads what `--denoise` needs.

## A first shape

```clojure
(def steel (material :color [0.6 0.62 0.65] :roughness 0.3 :metallic 1))

(defn cog [[teeth :default 12] [hole :default 0.3 :range [0.1 0.6]]]
  (paint steel
    (rotate [-0.3 0.5 0]
      (extrude 0.4
        (difference
          (union :smooth 0.05
            (circle :radius 0.9)
            (ring teeth (translate [0.95 0] (rectangle :size [0.35 0.24]))))
          (circle :radius hole))))))
```

Save it as `cog.slime` and drag-and-drop the file to the viewer. `teeth` and `hole` become sliders.

The viewer draws the function that has the file's name, with a dash for each underscore: `my_shape.slime` needs `my-shape`. Each of its parameters needs a default. `--shape name` draws another function of the file.

## The viewer

Saving the file reloads the model and keeps the camera and the sliders. If the new code has an error, the last model stays and the error is shown in red. To open another file, drop it on the window.

| Input | Action |
| --- | --- |
| Left drag | Turn around the model |
| Right or middle drag | Slide the view |
| Scroll | Move nearer or farther |
| Space | Fly, or stop: the mouse looks around, W A S D move, Shift is four times faster, and the wheel sets the speed |
| Tab | Switch between Fast and Render |
| M | Switch between Mesh and Fast |
| B | Switch between Box and Fast |
| Enter | Play or stop the parameter `t`, if there is one |
| R | Reload the file, and put the parameters back to their defaults |
| Esc | Stop flying, or close the viewer |

### Views

| View | Shows |
| --- | --- |
| **Fast** | The exact surface in its materials, without real shadows, light from lamps or clear glass. The viewer starts here. |
| **Render** | Paths of light: shadows, lamps, glass and reflections. Cards cast no shadows and have no reflections. It gets cleaner while the camera rests. |
| **Box** | The bounding boxes of the model and its unions. **depth** sets how deeply nested they may be. |
| **SDF + UV** | The exact surface with a checkerboard of its texture coordinates |
| **Mesh** | The triangles that an export has, in their materials. Volumes and cards are left out, and materials that vary by a field are simplified. |
| **Wireframe** | The edges of those triangles |
| **Mesh + UV** | The triangles with a checkerboard of their texture coordinates |

### Parameters

A slider for each number and a checkbox for each boolean of the drawn function. A slider goes from 0 to twice the default, or as far as `:range` says, and you can type a number beyond it. **play** runs a number through its slider, one unit a second. **Save** writes the values into the file as the new defaults.

### Display

These are for the Fast, Render and SDF + UV views. Each works from the command line too, with `--render`.

| Setting | Option | Range | In the viewer | With `--render` | Meaning |
| --- | --- | --- | --- | --- | --- |
| sky behind | `--sky` | | on | off | Show the sky behind the model instead of black |
| samples | `--samples` | 1 to 4096 | 16 | off | Render only: paths of light for each pixel. More leave less noise. The option also turns the render mode on, and goes to 65536. |
| denoise | `--denoise` | | on, if installed | off | Render only: take out the noise that is left. `scripts\get-oidn.ps1`, or `get-oidn.sh` on Linux, downloads what it needs, Open Image Denoise. |
| contact shadows, darkness | `--contact-shadows` | 0 to 3 | 1 | off | Not in Render: darken places where something near keeps the light away |
| light azimuth | `--light-azimuth` | −180 to 180° | from the sky | from the sky | The side the light comes from: 0 is +Z, 90 is +X |
| light altitude | `--light-altitude` | 5 to 90° | from the sky | from the sky | How high the light stands |
| light strength | `--light` | 0 to 3 | 1 | 1 | How strong it is |
| soft shadow | `--light-size` | 0 to 40° | 5 | 5 | Render only: how wide the light is. 0 makes hard shadows. |
| sky contribution | `--sky-light` | 0 to 3 | 1 | 0 | How much the sky lights matte surfaces. In Render only values above 1 matter. |
| warm and cool | `--warm-cool` | 0 to 3 | 0.3 | 0 | Not in Render: a warmer sun and bluer shadows |
| bounces | `--bounces` | 1 to 32 | 2 | 2 | Render only: how often light goes on from a surface |
| max steps | `--max-steps` | 16 to 4096 | 512 | 512 | Raise it if there are holes or dark spots, as with `displace` |
| max distance | `--max-distance` | 1 to 4000 | 1000 | 1000 | How far a ray goes. Beyond it is only sky. |

To light a model with a sky of its own, put a Radiance picture named `sky.hdr` beside the `.slime` file, twice as wide as high.

### Mesh

**mesh resolution** (`--resolution`, 96) is the number of cells along the model's longest side. Parts thinner than a cell are lost. **bake resolution** (`--bake-resolution`, 2048) is the size of the texture that materials and occlusion are baked into. **keep original images** (`--keep-images`) exports the images of the materials at full size instead. **Export glTF** writes a `.glb` beside the file.

## The command line

These options do their work without opening a window. Run them with `cargo run -q --release --`, or with `slime` if you have the executable. `--help` lists everything.

### Find overlaps and floating parts

```powershell
cargo run -q --release -- --overlaps can,bottle,brush table.slime
cargo run -q --release -- --floaters can,bottle,brush table.slime
```

```text
part    other  deep   x     y     z
bottle  brush  0.053  3.59  0.32  0.039

part   gap    nearest
brush  0.208  table
```

A part is what one call of a function in the file made. Give the functions to check, or leave the names out to check every function that adds a shape of its own.

- **`--overlaps`** lists parts that are inside each other, the deepest first, with how deep and where. It goes by the real shapes. The search is limited, so a shallow overlap can be missed in a large scene: name fewer parts for a closer look.
- **`--floaters`** lists parts that touch nothing, with the gap to the nearest other thing. The lowest point of the model counts as a floor. Two parts that touch only each other are not found.
- **`--margin 0.01`** ignores overlaps and gaps up to that size, in units of the scene. Without it, that is 0.001 for overlaps and 0.002 for gaps.

### Measure the parts

```powershell
cargo run -q --release -- --boxes oven,chimney,bakery/lamp bakery.slime
```

`--boxes` prints the bounding box of each part, and how far apart they are or how much their boxes overlap. `bakery/lamp` finds only the lamps in a bakery. Without names it prints every part. Boxes can overlap where the shapes do not: `--overlaps` tells.

### Render a picture

```powershell
cargo run -q --release -- --render cog.png cog.slime
cargo run -q --release -- --render cog.png --samples 32 --denoise --size 1280x720 --camera-position 2,1,-4 cog.slime
```

Without a camera, the picture has four views: front and right on top, back and left below.

| Option | Meaning |
| --- | --- |
| `--camera-position x,y,z`, `--camera-target x,y,z` | One view from this position, 0,0,-5 unless given, toward this point, the origin unless given |
| `--size 1280x720` | The size in pixels, 768x768 unless given |
| `--set teeth=20` | Give a parameter a value. Repeat it for more. It works with every command and with the viewer. |
| `--shape name` | Draw this function of the file. It works everywhere too. |
| `--frames list.txt` | Make an animation: `--render` names a folder, and each line of the list is a picture, as in `--camera-position 4,3,-6 --set t=0.5` |
| `--bounds`, `--box-depth n` | Draw the bounding boxes, nested this deeply |
| `--mesh`, `--wireframe` | Draw the mesh, or its edges |
| `--uv` | Draw a checkerboard of the texture coordinates |
| `--gpu-share 50` | Use the GPU at most this percent of the time, if a long render freezes the screen |

The settings under [Display](#display) go with it as well.

### Export, inspect and benchmark

| Command | Does |
| --- | --- |
| `--export cog.glb cog.slime` | Write the model as binary glTF, with the settings under [Mesh](#mesh) |
| `--dump cog.slime` | Print the size of the model and its instructions, which [docs/INSTRUCT.md](docs/INSTRUCT.md) explains |
| `--no-cull` | Encode without the boxes that let rays skip, to compare |
| `--benchmark` | Measure the scenes in `benchmark` and compare them with the baseline |
| `--save-baseline` | The same, and make the numbers the new baseline |

A benchmark scene is a folder `benchmark/name` with `name.slime`, a `reference.png` and a `camera.txt`, which has the camera's position and target, as in `30,28,-120 0,22,0`. A third number is the field of view of a photo in degrees, at most 44.4.

## Licence

The code is under the [MIT licence](LICENSE). 
