# Slime guide

How to use the viewer, the materials, the command line and the benchmark. For what Slime is, start with the [README](../README.md).

Slime is a small, Clojure-like language for procedural 3D modeling. You describe how to build a solid in a `.slime` file. A Rust encoder turns that description into a compact program, and a GPU interpreter draws the solid directly from its signed distance field (SDF).

**Today, Slime is a working Windows prototype.** You can write reusable shape functions, adjust parameters, reload a model while it runs, and inspect the instructions sent to the GPU. The viewer shows the model in its materials and can export it as a glTF mesh with its materials baked into textures. Point rendering is future work.

[Gallery source](../examples/gallery.slime) · [Language reference](../web/slime.html) · [How it works](#how-it-works) · [Vision](#vision)

## Run the viewer

You'll need Windows, a graphics adapter with Vulkan or DirectX 12 support, stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools and a Windows SDK. The first build downloads dependencies from crates.io.

Double-click **`run.cmd`** in the project directory. It runs the tests, builds the viewer and opens `target\session\scratchpad.slime`, a cube. Edit that file and save it to see your changes. The viewer resets `scratchpad.slime` to the cube every time it starts without a file argument, so save anything you want to keep under another name. To open another file, drag it from Explorer and drop it on the window.

To open the gallery shown above, run `.\run.cmd examples\gallery.slime` from PowerShell. Its three objects share one scene, one camera and one draw call. All six adjustable parameters are declared in the file's final function, `gallery`.

| Input | Action |
| --- | --- |
| Drag with the left button | Turn the camera around the point it looks at. |
| Drag with the right or middle button | Slide that point, and the view with it. |
| Scroll | Move the camera nearer or farther. |
| M | Switch between the Mesh view and the Fast view. |
| B | Switch between the Box view and the Fast view. Box draws only the bounding boxes, without the surface: the whole model's, and one for every hard union of solids. An `array` shows those of its first copy. The slider below the dropdown says how deeply nested a union may be, and starts where there are at most 5000 boxes. Their colour shows nesting: blue for the whole model, then cyan, green, yellow, orange and red for unions inside unions. |
| Tab | Switch between the Fast view and the Render view. |
| Space | Fly through the model, or stop. The mouse is locked and turns the camera where it stands, W, A, S and D move it, Shift makes that four times faster, and the wheel changes the speed. It starts at 4 units a second. |
| Enter | Start or stop the time: play the parameter `t`, if the function has one. |
| R | Reload the file and put the parameters back to their defaults. |
| Esc | Stop flying, or close the viewer. |

The **Parameters** window has a slider for every numeric parameter of the function being drawn, and a checkbox for every boolean one. A slider runs from zero to twice the parameter's default, or as far as the parameter's `:range` says; type into the number box to go further. The shape follows while you drag a slider, if a rebuild takes less than 0.15 seconds. Otherwise, and in the mesh views, it follows when you release the mouse button. **reset** restores the default. **play** runs the value through the slider again and again, by one unit a second. If the pictures take longer than 1/12 of a second it plays in slow motion, and shows each picture sharp before the next. **Save** writes the values into the file as the new defaults and leaves the rest of the file as it is; a default that was a formula becomes a number if you moved its slider. It also has **Reload**. The **Display** window in the top left corner says how the model is shown. Its dropdown picks the view: **Fast**, **Render**, **Box**, **SDF + UV**, **Mesh**, **Wireframe** or **Mesh + UV**. For the traced views it also has the sky, **contact shadows**, sliders for the light, described under the materials below, and for **Render** the number of samples. The last sliders say where rays give up, which makes heavy scenes faster. **Bounces** (`--bounces`), only for **Render**, is how many times light goes on from a surface: 2 at first, and from 1 to 32. The light of further ones is not lost: the light on places all over the model is kept from path to path, and a path that ends takes what is known about its last place. So fewer are faster and nearly as bright, but light can blur or leak by the size of such a place, 2 to 4 percent of how far away it is. What is known stays while the camera moves, and starts over when the light or the model changes. **Max steps** (`--max-steps`) is how many steps a ray takes: 512 at first, and too few leave holes and dark spots. A model with displacement can need 2048. **Max distance** (`--max-distance`) is how far a ray goes, from the camera and from each surface: 1000 at first, and at most 4000. What is farther away is not there, and the sky shows and shines in instead. A third window, **Mesh**, has the mesh resolution, the bake resolution and **Export glTF**, which writes the model beside the `.slime` file with the extension `.glb`. **Parameters** sits in the bottom left corner and **Mesh** in the bottom right. These two start folded; click the arrow in a title to open it. The time the last frame took to draw is in the top right corner.

The viewer shows the model as a mesh or as a distance field. The **Mesh** view draws triangles in their materials and stays fast while you move the camera. The GPU interpreter samples distances on a grid over the model's box, and a dual-contouring mesher turns them into triangles: each cell that the surface passes through gets one vertex, placed where the planes of the surface at the cell's crossings meet, so a vertex lands on an edge or a corner of the model if its cell holds one. The mesh is then finished: triangles on flat parts are merged, so a wall is a few triangles however fine the grid, and the mesh is cut along sharp edges and along the borders between materials, so each side has its own normals, material and texture coordinates. **Mesh resolution** is the number of grid cells along the model's longest side, 96 unless you change it and at most 1024. An `array` at the top of a model is meshed once and drawn for every copy, so the resolution counts along one copy. The mesher samples only near the surface; parts thinner than a cell are lost. The mesh is made again when the model or the resolution changes. That goes on in the background: the last mesh stays on the screen, the corner of the window shows how far it is, as in `meshing 40%`, and the **Mesh** window also says which step it is at. Changing something meanwhile starts over with the new values. **Export glTF** works in the background too. **Wireframe** draws the edges of the same triangles, hidden where a triangle covers them. **Mesh + UV** draws the mesh under a checkerboard of its texture coordinates. The **Fast** view, which the viewer starts in, sphere-traces the exact surface and draws it in its materials, with one ray for each pixel: it has no shadows, no light from lamps and no clear glass. **Render** has all of these. It follows random paths of light through the model, as `--samples` does. While you move the camera it is coarse and noisy, and once the view rests it adds one sample after another until each pixel has as many as the **samples** slider says, 8 at first. The corner of the window counts them. **Denoise** takes out the noise that is left, each time a pixel has twice as many samples, so the picture looks finished long before it is. It is on if Open Image Denoise is there, as described under `--samples`. The first time a model has both lamps and glass, the window can stand still for some seconds while the driver compiles the shader. Cards are left out. **Box** draws the bounding boxes without the surface, and **SDF + UV** a checkerboard of the texture coordinates instead of the materials. Tracing is slower, so it draws one picture when something changes and keeps showing it until the next change. For a long program that picture starts at a low resolution. The viewer times it, estimates how long twice the width and height would take, and goes on only while that stays well under the 2 seconds after which Windows resets the graphics driver. Past that point it traces the full picture over the coarse one in tiles, each a short command of its own, from the centre outwards. The corner of the window shows how far it is, as in `refining 40%`. Moving the camera starts over with a coarse picture. The viewer remembers how long the last full picture took: if that was at most 100 milliseconds, the next one is sharp at once, also while the camera moves, and in the Fast view one of at most a second is traced in one go, without tiles.

To export without opening a window, run `slime --export out.glb [--resolution n] file.slime`.

An export is one mesh with the name of the file. The mesh resolution is the number of cells along the longest side of the whole model, so a long row of small things needs a higher one, or an export of each with `--shape`.

### Texture coordinates

Every point of the surface has texture coordinates. The interpreter works them out beside the distance, the **SDF + UV** view draws them, every mesh vertex has them, and the exported glTF carries them as `TEXCOORD_0`. They follow the primitive that owns the surface and are measured in units of length, so a texture one unit wide repeats along u and v at the same size everywhere. They are not unique: two points a unit apart share a place in the texture.

| Surface | u | v |
| --- | --- | --- |
| `box` | Across the face | Up the face |
| `sphere` | Along the equator, from the front | Along a meridian |
| Wall of a `cylinder`, `cone` or `capsule` | Around the Y axis, from the front | Up the wall |
| Cap of a `cylinder` or `cone` | Along x | Along z |
| `torus` | Around the Y axis | Around the tube |
| `sweep` | Along the path | Around the profile's outline |
| `wire` | Along the curve | Around it |
| Wall of an `extrude` | Along the extrusion | Around the profile's outline |
| Cap of an `extrude` | The profile's x | The profile's y |
| `revolve` | Around the Y axis | Around the profile's outline |

A turn around a `revolve` is as long in the texture as the circle through the middle of its profile, or through the profile's far side when the profile reaches the axis. A hard `union`, `intersection` or `difference` keeps the coordinates of the operand that owns the surface. With `:smooth` they blend the coordinates of their operands across the blend. `--render out.png --uv` draws the checkerboard without a window.

On the mesh, a triangle whose corners lie on both sides of a jump in the coordinates, at the line where a turn closes or where one primitive meets another, smears the texture across itself.

### Arrays

`(array :count 10 :axis [2 0 0] shape)` repeats a shape in a row. `:axis` is the step from one copy to the next: its direction and its length. Nest two arrays for a grid and three for a block:

```clojure
(defn town [[n :default 10]]
  (array :count n :axis [24 0 0]
    (array :count n :axis [0 0 20] (block))))
```

An array does not copy the shape. It folds space: the interpreter moves each sample into the place of the first copy, as seen from the copy the sample is nearest to and from the next nearest, and measures the shape there. So the program holds the shape twice whatever the count, and a million copies cost what two do. Every copy is the same, down to its texture coordinates and materials.

The copies must not reach into each other: a shape that is longer along the axis than the step is an error, because two copies would no longer be enough to find the nearest surface. The count goes from 1 to 1,000,000 and its fraction is dropped, so a slider can drive it.

### Materials

`(paint material shape)` gives a solid a material. `(material ...)` makes a material from a colour, a roughness and a metalness, each given by name. Name the material with `def`:

```clojure
(def stone (material :color [0.5 0.5 0.5] :roughness 0.9 :metallic 0))
(def moss (material :color [0.2 0.5 0.1]))

(defn rock []
  (union :smooth 0.3
    (paint stone (sphere :r 0.8))
    (paint moss (translate [0 0.7 0] (sphere :r 0.5)))))
```

`:color` is `[r g b]` with each number from 0 to 1, or a string: the path of a PNG image, from the folder of the `.slime` file, as in `(material :color "textures/bark.png")`. The image tiles. It is one unit wide and high on the surface, or as many units as `:scale` says: `(material :color "bricks.png" :scale 8)`. Its upper left corner is where the texture coordinates are 0, such as the middle of a box's face. `:offset [x y]` puts another point of the image there, from 0 to 1 to the right and down, so `[0.5 0.5]` centres it. That also picks one picture from a sheet of many: on a sheet of 4 by 4 labels, `:offset [0.375 0.125]` centres the second one of the top row, and painting it with `:region` hides the others. With `:scale 4` each label is one unit wide. Images have no smaller copies for distant surfaces, so a fine pattern far away shimmers; a larger scale helps. An image follows the texture coordinates of the shape, unless the material has `:mapping "triplanar"`: then it is laid through the world along the three axes and mixed by the way the surface faces, so it neither swirls nor smears, but a shape that moves slides through it. An export bakes that in; with **keep original images** the image follows the texture coordinates after all. `:roughness` goes from 0, a mirror, to 1, matte, and `:metallic` from 0 to 1. `:orm` is the path of an ORM map, an image of plain numbers for the same surface: how open it is in red (occlusion), its roughness in green and its metalness in blue, as glTF has them and as many texture sites offer them. It lies on the surface as the colour image does, with the same `:scale`, `:offset` and `:mapping`, and `:color` may still be plain. Beside it `:roughness` and `:metallic` are factors that the map is multiplied by, and both are 1 unless you give them: `(material :color "floor.png" :orm "floor_orm.png" :scale 7.2)`. It counts as one of the 256 images. `:emission` is the light that a surface gives off by itself, `[r g b]` from 0 up, as a lamp or a screen does. It is added to the light that the surface reflects. In the render mode it lights other shapes too, and a lamp for a large room needs more than 1. An export carries it. If an image is not there, what it was for is bright green instead, in every view and in an export, and the **Display** window names what is missing. So a file still opens without its pictures. A height map changes the shape, so without one the model does not load. An argument that is left out takes the value of the default material: grey, roughness 0.5, not a metal.

A material can also differ from point to point. `position`, `normal` and `uv` are where a point of the surface is, the way it faces and its texture coordinates, `image` is the colour of an image there, and `edge` and `cavity` tell how near an edge or a corner is. The usual maths works on them, and `interpolate` mixes whole materials by them: `(interpolate [[0.6 rock] [0.7 snow]] (nth normal 1))` puts snow where the ground is level. `:bump` takes such a height as well, and tilts the light on the surface as if it stood out, without changing the shape. That costs little, where `displace` slows down every ray. The Fast and the Render view work this out for each point that they show, with a small program for each such material, and other models do not pay for it. The mesh views and an export do not: they show the first material of a mix, and the default grey for a calculated colour.

Under the hood the interpreter still works with numbers. Each different material gets a number when a `paint` first uses it, and the instructions that paint carry that number. Number 0 is the default material, and a model can use 4,094 materials besides it, with 256 different images. Materials with the same image share it. Beside the distance the interpreter keeps up to four materials and a weight for each: the four that weigh most at that point. Where a smooth `union` blends five or more differently painted shapes at one point, the lightest are left out and their weight goes to the four that stay. A hard `union`, `intersection` or `difference` keeps the weights of the operand that owns the surface, so a painted cutter colours the cut it leaves. With `:smooth` they blend the weights of their operands across the blend, half of each where they meet.

The inner paint wins. `paint` gives its material only the weight that nothing inside has claimed, so `(paint moss (union (paint stone a) b))` leaves `a` stone and makes `b` moss. What no paint reaches gets the default material. `paint` takes a solid, not a profile.

`(paint gravel :region road land)` paints only the part of `land` that is inside the solid `road`, which is not drawn itself. `:blend 0.5` makes the edge soft: half of the weight is gravel on the edge, all of it 0.5 units inside and none 0.5 units outside. No surface moves, unlike in a smooth `union`. What the region leaves goes to the paints around it, so the first to choose is the innermost: `(paint grass (paint snow :region high :blend 2 (paint gravel :region road :blend 0.5 land)))` has gravel on the road, snow on the high ground beside it, and grass on the rest. The fade follows the distance to the region, which can be uneven near the corners of an `intersection` or a `difference`. The interpreter measures a region only where a ray has hit the shape, not while it looks for the surface: the records between a `REGION` and its `PAINT` are jumped over then. The mesh keeps its triangles small where the paint fades.

The **Fast**, **Render** and **Mesh** views and `--render out.png` draw the materials. The Fast view has one light, the sun of the photographed sky below, which stays where it is when the camera moves, with a highlight that the roughness spreads. A model can have a sky of its own: a file named `sky.hdr` in the folder of the `.slime` file takes the place of the photo in every view and in `--render`. It is a Radiance picture, twice as wide as high, and 64, 128, 256 and so on up to 8192 pixels wide. It is used as it is, so it need not be a sky: the inside of a hall works too. **Sky contribution** only matters above 1 with it, where it makes everything brighter. The viewer loads it again when it changes. **Contact shadows**, in the **Display** window, or `--contact-shadows 1` with `--render`, darkens a surface where something near keeps the light away: under a table, between things on a shelf, in a corner. They are on at first in the window, and off with `--render`. A slider, or the number, says how dark they are, from 0 to 3. Four more distances for each pixel tell how much room there is, up to one unit away, or an eighth of the model's longest side if that is less. So nothing is baked, but what is farther away casts no shadow. For real shadows, use **Render** or `--samples`; contact shadows are not in those. One light falls from one direction, which is that of the brightest place in the sky picture until you move it. **Light strength** (`--light`) goes from 0 to 3, and starts at 1. A sky of the model's own gets darker by as much, and is as bright as its picture at 0. **Light azimuth** (`--light-azimuth`) is the side that the light comes from, in degrees around the Y axis: 0 is +Z, and 90 is +X. **Light altitude** (`--light-altitude`) is how many degrees it stands above the horizon, and 90 is straight down. **reset** puts it back at the brightest place. **Soft shadow** (`--light-size`) is how wide the light is, in degrees: at 0 the shadows are hard, and a wider light makes them softer the farther they fall. Only the render mode has shadows. With a sky of the model's own, only metals reflect that picture sharply in the Fast view. Anything else blurs it as at a roughness of 0.5, since a sharp one would show through the walls and shelves of a hall. Two sliders in the same window, or options with `--render`, change the light of the traced views. Each goes from 0 to 3, and at 0, where both start with `--render`, the look is plain. In the window they start at 1 and 0.3. **Sky contribution** (`--sky-light`) lights matte surfaces with the photographed sky, as in the Mesh view: 0 is a plain light, 1 is the sky as it is, and more makes everything but its sun brighter. Shapes still show on the side away from the sun. **Warm and cool** (`--warm-cool`) makes the sun warmer and the shadows bluer. Both cost next to nothing. In the render mode only **Sky contribution** above 1 does anything. They do not change the Mesh view or an export. Smooth surfaces and metals reflect the sky, sharply or blurred by their roughness, and the model itself only in the render mode. **Sky behind** shows the sky behind the model or black, and `--sky` shows it in `--render`. The Mesh view, and `--render` with `--mesh`, use physically based shading: a photographed sky lights the model from all around, and every surface reflects it, sharply or blurred by its roughness. Corners, and places that something near covers, get less of that light (ambient occlusion). It is baked after each meshing: the mesh is cut into flat charts, each with a place of its own in one texture, and the distance field tells how open every texel is. **Bake resolution**, or `--bake-resolution` with `--render`, is the longest side of that texture, 2048 texels unless you change it and from 256 to 8192. Changing it bakes again without meshing again. A mesh with more charts than the texture can hold gets a larger one. The Mesh view has no shadows, so the sun also shines through what is farther away, and does not draw the sky itself. The sky is [Kloofendal 48d Partly Cloudy (Pure Sky)](https://polyhaven.com/a/kloofendal_48d_partly_cloudy_puresky) from Poly Haven, CC0, in `resources/sky.hdr`. On the mesh each vertex carries its four materials and their weights, so a border between two materials is as soft as the triangles are large. All images share one size on the GPU: each is brought to 1024 by 1024 pixels when it loads. An export carries the materials baked into two textures, colour and roughness with metalness, which use a second set of texture coordinates, `TEXCOORD_1`, where no two parts overlap. The occlusion is multiplied into the colour, so it shows in every program. One texture for a large model is blurry up close. **Keep original images** in the **Mesh** window, or `--keep-images` with `--export`, exports a material for each of the model's instead, with its image at full size, tiling by `TEXCOORD_0`. Only the occlusion is baked then, as a texture of its own, which not every program shows. Each triangle gets the one material that weighs most on it, so a smooth blend between two becomes an edge. The viewer keeps an image in memory and on the GPU while the model uses it, and reads it again if its file has changed. It does not watch the file: press R after changing one. [duck.slime](../examples/duck.slime) is painted.

The viewer also reloads the file by itself whenever you save it. The sliders keep their values then.

When the viewer opens a file, the camera looks at the whole model from the front, a bit from the side and from above, with +y up. **Max distance** grows if rays could not get to the far side of the model otherwise. Saving the file or pressing R leaves the camera where it is.

If a reload fails, the previous model stays visible. The panel shows the error in red and the console has it too. If Windows reports that `slime.exe` is locked during a rebuild, close the running viewer first. Editing a `.slime` file only requires saving it.

## Build a shape

The viewer draws the solid returned by the function that has the file's name, so `disk.slime` needs a function called `disk`. An underscore in the file's name is a dash in the function's: `my_shape.slime` needs `my-shape`. This example cuts six holes in a circular profile and extrudes it into a tilted disk.

```clojure
(def count 6)

(defn cutter [angle radius]
  (rotate angle (translate [0.6 0] (circle :radius radius))))

(defn disk [[hole :default 0.12] [depth :default 0.3]]
  (let [step (/ tau count)
        cuts (for [i (range count)]
               (cutter (* step i) hole))]
    (rotate [-0.28 0.45 0]
      (extrude depth (difference (circle :radius 1) cuts)))))
```

Save it as `disk.slime` beside `run.cmd`. From PowerShell in that directory, run `.\run.cmd disk.slime`.

Try moving the **`hole`** slider. The holes grow or shrink. Now change **`count`** in the file from 6 to 8 and press **R**. Both edits make the encoder produce the program again. The first comes from the panel and lasts until you press **R**. The second is in the file.

A parameter written as `[name :default value]` is optional: a call gives it by name, as `:name value`, or leaves it out. A bare parameter is required, and a call gives it by position. The primitives follow the same rule, so a radius or a size is always named: `(sphere :radius 0.4)`, `(box :size [1 2 3])`. Nothing calls the function being drawn, so each of its parameters needs a default. Numeric and boolean parameters are adjustable in the viewer, and the numbers are written into the instructions like any other number, so a parameter can also set a loop count. Write `[legs :default 3 :range [0 5]]` to say where the slider starts and ends. The range is no limit: calls, `--set` and typed values can go past it. Strings and vectors are fixed in the file. Use `[]` for no parameters.

To draw another function of the file, name it with `--shape`. It must return a solid, and each of its parameters needs a default; the numeric ones become sliders and the boolean ones checkboxes. This draws only the roof of the gallery's lantern:

```powershell
.\run.cmd --shape roof examples\gallery.slime
```

`--shape` works the same way with `--dump`, `--render` and `--export`. If the file has no function of that name, the error lists the ones it has.

### Geometry vocabulary

| Category | Type rule | Forms |
| --- | --- | --- |
| Primitives | Create a solid or a profile from values | `box`, `sphere`, `cylinder`, `cone`, `capsule`, `torus` · `circle`, `rectangle`, `polygon`, `fill`, `stroke` |
| Operations | Take one or more shapes of the same type and return that type | `translate`, `rotate`, `scale`, `union`, `intersection`, `difference`, `offset`, `shell`, `array`, `ring`, `mirror`, and `paint` and `displace` for solids |
| Conversions | Change a profile into a solid | `extrude` along Z or `:axis`, `revolve` around Y, `sweep` along a path |

`union`, `intersection` and `difference` have hard edges. `:smooth 0.1` blends their operands instead, over that width: `(difference :smooth 0.1 a b)`. A width of 0 is a hard edge again, so a parameter can go all the way down.

The [compact language reference](../web/slime.html) covers syntax, arguments, vector arithmetic and dimensions. Open it locally in a browser.

### Examples to explore

| File | What to look for |
| --- | --- |
| `target\session\scratchpad.slime` | The startup file, which the viewer writes. A tilted cube that encodes to one instruction. |
| [boxes.slime](../examples/boxes.slime) | Three translated boxes share a parent rotation. |
| [lantern.slime](../examples/lantern.slime) | A revolved polygon forms the lantern roof. A loop places the four posts. |
| [gear.slime](../examples/gear.slime) | The same radial pattern places teeth and cuts holes before extrusion. |
| [solids.slime](../examples/solids.slime) | Intersection, shell, subtraction and smooth union shape a hollow block. |
| [demo.slime](../examples/demo.slime) | A carousel that shows `ring`, `mirror`, `sweep`, `stroke`, `if`, the random numbers and metals. Look at it in the Mesh view. |
| [arch](../examples/arch.slime), [fence](../examples/fence.slime), [railway](../examples/railway.slime) | `populate` stands stones, pickets and sleepers along a path, and a `sweep` follows the same path. |
| [bowling](../examples/bowling.slime), [teapot](../examples/teapot.slime), [balloon](../examples/balloon.slime), [hourglass](../examples/hourglass.slime) | A Bézier outline, revolved. |
| [guitar](../examples/guitar.slime), [sailboat](../examples/sailboat.slime), [padlock](../examples/padlock.slime), [scissors](../examples/scissors.slime), [anchor](../examples/anchor.slime), [easel](../examples/easel.slime) | Flat outlines, combined and extruded. |
| [birdcage](../examples/birdcage.slime), [bicycle](../examples/bicycle.slime), [column](../examples/column.slime), [clock](../examples/clock.slime), [waterwheel](../examples/waterwheel.slime), [soccer_ball](../examples/soccer_ball.slime), [umbrella](../examples/umbrella.slime) | `ring`, for solids and for profiles. |
| [piano](../examples/piano.slime), [shelves](../examples/shelves.slime), [abacus](../examples/abacus.slime), [chain](../examples/chain.slime), [fireplace](../examples/fireplace.slime), [cabin](../examples/cabin.slime), [tennis](../examples/tennis.slime) | Nested arrays. |
| [bookshelf](../examples/bookshelf.slime), [snowman](../examples/snowman.slime), [xylophone](../examples/xylophone.slime) | Functions that call themselves. |
| [chess](../examples/chess.slime), [orrery](../examples/orrery.slime) | Tables whose rows are unpacked. |
| [donut](../examples/donut.slime), [lighthouse](../examples/lighthouse.slime), [plant](../examples/plant.slime) | Seeded random numbers. |
| [pineapple](../examples/pineapple.slime), [snail](../examples/snail.slime), [staircase](../examples/staircase.slime), [notebook](../examples/notebook.slime), [harp](../examples/harp.slime) | Spirals and curves from `sin` and `cos`, and `look-at`. |
| [watermelon](../examples/watermelon.slime), [jack_o_lantern](../examples/jack_o_lantern.slime), [phonebox](../examples/phonebox.slime) | Cuts that show or carry a material. |
| [doorway](../examples/doorway.slime), [gate](../examples/gate.slime) | Parameters that switch a shape or open a door. |
| [landscape](../examples/landscape.slime) | `displace`: snowy hills with pines, from a 16-bit height map. |
| [mountain](../examples/mountain.slime), [metal](../examples/metal.slime) | Materials that look at the surface: grass, rock and snow by height, metal with rust around the pits of a bump map. Look at them in the Fast or the Render view. |
| [grass](../examples/grass.slime) | `scatter`: 18,500 grass cards and a few stones stand on uneven ground. Look at it in the Fast view, since the mesh leaves cards out. |
| [skyhaven.slime](../benchmark/skyhaven/skyhaven.slime) | A floating island of about 52,000 records with textured materials, from the `textures` folder beside it. |
| [sanctum.slime](../benchmark/sanctum/sanctum.slime) | A Gothic cathedral of about 63,000 records behind an arcaded forecourt, furnished inside. Its textures are in the `textures` folder beside it. |
| [classroom.slime](../benchmark/classroom/classroom.slime) | A classroom of about 100,000 records and 10,000 lines, built after a photo. |
| [isometric_city_100k.slime](../benchmark/isometric_city_100k/isometric_city_100k.slime) | A city of about 1.6 million records and 108,000 lines, written by a script. It shows what a very large scene costs. |
| [supermarket.slime](../benchmark/supermarket/supermarket.slime) | A supermarket with its goods, its tills and its customers, of about 9.3 million records. Its pictures are in the `textures` folder and its light in `sky.hdr`, both beside it. |

## How it works

Every solid answers a question about a point in space. A negative value means the point is inside, a positive value means it is outside, and zero marks the surface. The viewer uses the distance estimate to advance a ray toward that surface. This is called **sphere tracing**.

| When | Work |
| --- | --- |
| On load, reload or a parameter change | The [Rust evaluator](../src/slime/eval.rs) expands functions and loops and folds constants. The [encoder](../src/slime/emit.rs) emits instructions in evaluation order, with boxes to skip by, and checks both stack depths. |
| At each sample | The [WGSL interpreter](../src/interpreter.wgsl) runs the instructions. A position stack saves sampling points across branches. A distance stack holds results until an operation combines them. |

The [viewer](../src/main.rs) uses winit for the window and [wgpu](../src/gpu.rs) for rendering. It draws with Vulkan and falls back to Direct3D 12 when no Vulkan adapter is available. The gallery currently encodes to 269 records, or 4,304 bytes. It needs two saved positions and four distance slots.

### Inspect the instructions

Every load prints a summary: the size of the program, a box around the model on the world's axes, the box that rays are clipped to, which turns with a rotated model, and the parameters. The viewer prints it at startup and after a successful reload, and `--render` and `--export` print it too.

```text
target\session\scratchpad.slime: ok
  program    2 records, 32 bytes, stacks 0 position / 2 distance
  world box  x -1.035 to 1.035, y -0.882 to 0.882, z -1.095 to 1.095
  clip box   centre 0 0 0, half size 0.651 0.651 0.651, turned 0.5 0.6 0
```

To see the instructions as well, add `--dump`, which prints them after the summary and exits without opening a window.

```powershell
cargo run -- --dump target\session\scratchpad.slime
cargo run -q -- --dump examples\gallery.slime > gallery.txt
```

```text
  PC  WORD0    WORD1    WORD2    WORD3     DECODED
0000  00840001 3f266666 3f266666 3f266666  BOX 0.65 0.65 0.65, rotation, union
0001  3e7206ca 3e929a44 bd95bc34 3f6cf692    rotation 0.23635402 0.2863332 -0.073112875 0.92563736
```

Each record contains four 32-bit words. Multiply the record index by 16 for its byte offset. The first word of an instruction has its number and what happens around it: paint, a combine, and saving the position. Data follows in records of its own, such as where a shape stands. [INSTRUCT.md](../INSTRUCT.md) explains the layout. The summary and the listing both come from the [disassembler](../src/slime/dump.rs).

### Measure the parts

`--boxes` prints where parts of a model are, without drawing it. A part is what a call of one of the file's functions made. Name the functions with commas between them:

```powershell
cargo run -q -- --boxes oven,chimney,lamp bakery.slime
```

```text
part     line  x           y         z
oven     148   1.2 to 3.4  0 to 2.1  6 to 8.8
chimney  150   1.8 to 2.8  2 to 9.4  6.5 to 7.5
lamp#1   152   5 to 5.4    2 to 3    0 to 0.3
lamp#2   153   8 to 8.4    2 to 3    0 to 0.3

oven     chimney  overlap 1 x 0.1 x 1
oven     lamp#1   apart 5.93
...
```

Every call is a part of its own, with the line of the call. `bakery/lamp` finds only the lamps somewhere inside a bakery. The numbers are on the axes of the function that is drawn, so add `--shape bakery` to measure inside the bakery, wherever the town puts it. Without names, `--boxes` prints every part and compares none; it then leaves out functions that are given a shape, which mostly just move it. What follows `--boxes` is taken as names unless it ends in `.slime` or starts with `--`.

A box holds its whole part, so parts that are apart do not touch, and the gap is at least that wide. Parts whose boxes overlap may still not touch: a box does not turn with its part, and it does not shrink where something else cuts the part. An `array` or a `ring` is one part, with one box around all its copies. `cuts` marks a part that is cut away from another. With more than 45 pairs, only those that overlap or touch are printed, and the nearest of each part.

### Render a preview image

To check a model without opening a window, write it to a PNG.

```powershell
cargo run -q -- --render preview.png target\session\scratchpad.slime
cargo run -q -- --render wide.png --set hole=0.2 --set depth=0.5 disk.slime
cargo run -q -- --render corner.png --camera-position 4,3,-6 --camera-target 1,0,0 target\session\scratchpad.slime
```

The image is 768 pixels square, or as large as `--size 1280x720` says, and holds four views, with the camera a quarter turn further around the model in each: front and right on top, back and left below. Parameters keep their defaults unless `--set name=value` gives one a value, a number or `true` or `false`; `--set` works the same way with `--dump` and when opening the viewer. Add `--shape name` to render one function of the file by itself, which shows what a part looks like without the rest of the model. Add `--camera-position x,y,z`, `--camera-target x,y,z` or both to fill the image with one view instead: the camera stands at the position, 0,0,−5 unless given, and looks at the target, the origin unless given. The view always keeps +y up; there is no roll. `--samples 256` draws in the render mode instead: it follows that many random paths of light for each pixel, so shapes with `:emission` light what is around them and light bounces between surfaces. Fewer are faster and leave more noise. `--denoise` takes that noise out with [Open Image Denoise](https://www.openimagedenoise.org), a trained network, so that 16 or 32 samples are often enough to judge a picture. Fine detail that the noise still hides can come out blurred or broken; more samples bring it back. Slime does not come with it: `powershell -ExecutionPolicy Bypass -File get-oidn.ps1` downloads it, about 55 MB, into the folder `oidn` of the project, or put that folder beside `slime.exe`. It runs on the graphics card where it can, and otherwise on the processor. The render mode leaves cards out, and is a prototype. For an animation, `--render folder --frames list.txt` draws a picture for each line of a file into that folder, as `0000.png`, `0001.png` and so on. A line looks like `--camera-position 4,3,-6 --camera-target 1,0,0 --set hole=0.2`, with any of the three left out: then it is as the command line has it, and without that the default. Lines that start with `#` are left out. The model stays loaded, so a line that changes no parameter costs only the tracing, and one that does also the encoding. Pictures of an earlier run with the same numbers are replaced, and others stay. A program such as `ffmpeg` joins them. Add `--bounds` to draw the bounding boxes of the model and of every hard union instead of the surface. Add `--uv` to draw a checkerboard of the texture coordinates, instead of the materials. Add `--mesh` to draw the mesh of the model instead of tracing its surface, at `--resolution`, or `--wireframe` to draw the edges of its triangles. Add `--no-cull` to encode without `SKIP` records or a bounding box, which is useful for comparing pictures. After the first run, a render takes about a quarter of a second.

### Measure the benchmark

```powershell
cargo run --release -- --benchmark
```

This measures every scene in `benchmark` as [PILLARS.md](../PILLARS.md) says: how close the picture is to the scene's reference, the lines of code, and the milliseconds from code to screen. It shows how each number changed from the baseline in `benchmark/baseline.txt`, which changes only with `--save-baseline`. Closeness is the PSNR, in decibels: higher is closer, and `identical` means that no pixel differs. Code to screen is the time a change to the code takes to appear in the Fast view: read and encode the file, send it to the GPU and draw it. Drawing is also timed by itself, and the rest is preparation. A time is the middle of five, after a first that warms up the interpreter, loads the images and does not count. It leaves out the up to 200 ms until the viewer notices that a file was saved. Times are compared only with a baseline from the same graphics card and the same kind of build.

A scene is a folder in `benchmark`:

| File | What it holds |
| --- | --- |
| `name/name.slime` | The scene. |
| `name/reference.png` | What it should look like: one picture, typically a photo. |
| `name/camera.txt` | Where the camera stands and what it looks at, as in `30,28,-120 0,22,0`. Place it to match the reference. A third value, as in `0,2,-9 0,1,0 34.6`, is the field of view of a photo across its shorter side, in degrees. It cannot be more than Slime's own 44.4. |

The picture is drawn in the shape of the reference, with its longer side at 384 pixels, and written to `target/benchmark/name.png`. Next to it, `name_shape.npy` holds the normals and the depth of the picture. Against a photo the PSNR mostly measures light, so score the shapes with:

```powershell
pip install numpy opencv-python onnxruntime
python benchmark/benchmark.py
```

This compares the pictures that `--benchmark` drew with the photos and gives each scene scores from 0 to 100: 40% of the overall score is normals, 35% depth, 20% edges and 5% colour. The normals and the depth of the picture come from Slime itself, so its light cannot change them. Those of the photo are estimated by two models, which the first run downloads to `target`, 250 MB together. `target/benchmark/name_normals.png` and `name_depth.png` show the photo, the picture, and where they differ. Look at the two pictures side by side as well: a camera that is a little off lowers the scores even where the shape is right.

Helens is a real landscape and Classroom a real room: the `sources.txt` of each says where its photo comes from. Sanctum, Skyhaven, the city and the supermarket were made without a reference, so Slime's own picture stands in for one. After changing such a scene on purpose, copy its new picture from `target/benchmark` over its `reference.png`.

### Current limits

- Scaling is uniform and positive. Boolean operations preserve the intended surface but can lose exact interior distance. Shells and inward offsets can show seams near overlaps.
- The ray marcher clips every ray to a bounding box around the whole model, so rays that miss it never run the interpreter. When the whole model is rotated, the box turns with it. Boxes are measured at the current parameter values, so the viewer encodes the program again each time a parameter changes.
- The interpreter skips distant geometry. Each step of a ray tells how far the surface can be from the next sample. The interpreter starts with that limit on its stack and merges the model into it, so the top of the stack is the nearest surface known so far. Before a run of at least five records the encoder stores a `SKIP_ADD` or `SKIP_CUT` instruction with a bounding box, and the interpreter jumps over the run when the box is farther than that. A long union gets boxes around ever shorter runs of its operands, so one test can pass half of a scene. The operands of a `union` are skipped beyond the width of its blend, and the cutters of a `difference` where they, or the blend, do not reach the surface. Every operand of an `intersection` is evaluated. A rotated operand whose turned box is much larger than its own gets a second one after its turn. The result is the same as without skipping. The viewer draws at most 256 boxes.
- A `sweep` has the exact surface, but its distance can be too short near a corner. Its corners are mitres, so a sharp one sticks out. With a `:taper` it takes longer to draw, because the interpreter works out the width at every piece of the path. For something round, `wire` is faster.
- Each stack holds 16 entries. A program can contain 134,217,728 records, or 2 GiB, if the graphics card has room for them, and a ray travels 4,000 units. A polygon can have 1,024 vertices and a range can produce 4,096 elements. Construction also has work and nesting limits.

## Vision

The goal is to describe a wide variety of shapes with a small geometric vocabulary, then use the same description for interactive rendering and mesh generation. The gear illustrates the design principle. Its teeth are repeated polygons, its holes are circles, and a single extrusion gives it thickness. The interpreter needs no special instruction for gears.

The following directions are proposals.

- **Curves.** Add curves as a geometry type, for `stroke` and `sweep` to follow instead of straight pieces. Expose points and local frames along that path so other shapes can follow it.
- **Larger scenes.** Share repeated geometry that is not in a row or a ring. Measure the effect on both editing latency and rendering time.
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
