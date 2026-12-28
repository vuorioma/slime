
<div align="center">

<img width=128 src="resources/icon.png"></img>

**A 3D modeling language and renderer built for LLM agents, based on signed distance fields and interpreted on the GPU.**

**[Get started](#get-started) · [Language reference](https://vuorioma.github.io/slime/) · [Examples](examples) · [SKILL.md](docs/SKILL.md)**

</div>

> [!WARNING]  
> Slime is early pre-alpha and will change a lot, with no backward compatibility before 1.0. 

Slime is a Clojure-like language for procedural 3D modeling and rendering. The program is encoded in Rust and interpreted on the GPU. 


- **Shapes read like sentences.** Slime constructs shapes via language instead of triangles: A capsule here, blended with that, minus this.
- **It fits in a prompt.** The whole language is [one page](web/slime.html).
- **Rapid feedback loop.** A scene of 10K lines of code is drawn to screen in about 0.15 seconds.
- **Massive scale.** The renderer can handle scenes with up to 10M lines of code, equivalent to billions of triangles.
- **Animate anything.** Any parameter used to construct the shape can be animated without additional cost.

## Get started

You need Windows, a graphics card with Vulkan or DirectX 12, [Rust](https://rustup.rs/) and the Visual Studio C++ Build Tools with a Windows SDK.

```powershell
git clone https://github.com/vuorioma/slime
cd slime
.\run.cmd examples\teapot.slime
```

Drag to turn, scroll to zoom, and edit the file while it is open. The [guide](docs/GUIDE.md) has the rest: views, materials, lights, glTF export and the command line.

## A first shape

```clojure
(def steel (material :color [0.6 0.62 0.65] :roughness 0.3 :metallic 1))

(defn cog [[teeth :default 12] [hole :default 0.3 :range [0.1 0.6]]]
  (paint steel
    (rotate [-0.3 0.5 0]
      (extrude 0.4
        (difference
          (union :smooth 0.05
            (circle :r 0.9)
            (ring teeth (translate [0.95 0] (rectangle :size [0.35 0.24]))))
          (circle :r hole))))))
```

Save it as `cog.slime` and drag-and-drop the file to the viewer. `teeth` and `hole` become sliders.


## How it works

1. **Rust reads the code,** runs its functions and loops, and packs the result into a list of 16-byte instructions..
2. **One shader interprets that list.** For any point in space it answers how far away the surface is. Changing a scene changes data, not shader code.
3. **Rays step through space** by that distance until they reach the surface. The scene is split into bounding boxes to skip whatever is too far away to matter.

Export to mesh when you need one: Slime can export glTF with the materials baked into textures.

## What it can make

| [Sanctum](benchmark/sanctum/sanctum.slime), 1,700 lines | [Skyhaven](benchmark/skyhaven/skyhaven.slime), 3,800 lines |
| --- | --- |
| ![A Gothic cathedral behind an arcaded forecourt](docs/images/sanctum.jpg) | ![A floating island with a clock tower, a windmill and an airship](docs/images/skyhaven.jpg) |

![Fifteen of the examples, among them a teapot, a chessboard, a bicycle and a harp](docs/images/examples.jpg)

These are a few of the 56 [examples](examples). Half of them are 40 lines or shorter.

## Licence

The code is under the [MIT licence](LICENSE). 
