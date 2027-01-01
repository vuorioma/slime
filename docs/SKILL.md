---
name: slime
description: Write, render and check 3D models in Slime, a Clojure-like language based on signed distance fields. Use when asked to make or change a .slime file, or to model a 3D shape or scene with Slime.
---

# Slime

Slime builds solids from functions. A file draws the function that has its name, with a dash for each underscore: `my_cup.slime` needs `my-cup`. Every parameter of that function needs a default.

```clojure
(def clay (material :color [0.7 0.35 0.2] :roughness 0.8))

(defn handle []
  (sweep (arc [0.45 0.3 0] [0.45 -0.3 0] :through [0.8 0 0])
    (circle :radius 0.07)))

(defn my-cup [[height :default 1.2 :range [0.8 2]]]
  (paint clay
    (difference
      (union :smooth 0.05 (cylinder :radius 0.5 :height height) (handle))
      (translate [0 0.1 0] (cylinder :radius 0.42 :height height)))))
```

## How to work

Run these in the folder of the Slime repository. With an executable, write `slime` instead of `cargo run -q --release --`.

1. Write a function for each part, and name it after the part. Pick a unit, such as 1 for a metre, and keep to it.
2. Render, and look at the picture. An error names its line. It shows the front, the right, the back and the left.
   `cargo run -q --release -- --render out.png my_cup.slime`
3. Look closer where it matters.
   `cargo run -q --release -- --render out.png --camera-position 2,1,-3 --camera-target 0,0,0 --size 1280x720 my_cup.slime`
4. Find mistakes that a finished model hides, and fix them.
   - `--overlaps my_cup.slime` lists parts that are inside each other, how deep and where.
   - `--floaters my_cup.slime` lists parts that touch nothing.
   - `--boxes my_cup.slime` prints where each part is and how large.
   - Names after the option pick the functions, as in `--overlaps cup,plate table.slime`. Parts that are joined on purpose overlap too.
5. Render again after every change.

More options for `--render`: `--shape handle` draws one function alone, if it paints its shape itself, `--set height=2` changes a parameter, and `--samples 32` follows real light, which lamps, glass and shadows need. Real light is expensive, so ask for permission before rendering high resolution images. `--export out.glb` writes a mesh. `--help` has the rest. 

<!-- From here on made from docs/index.html by cargo test. Edit that page instead. -->

## 1. Data types

- number `0.5`: Angles are in radians.
- boolean `true`: `true` or `false`: the answer of a test, or a switch. It is not a number, so `(+ 1 true)` is an error.
- list `[a b …]`: Any values, also other lists. Points, directions, sizes and colours are lists of numbers too.
- string `"wood.png"`: Text in double quotes. An image is the path of a PNG, from the folder of the `.slime` file.
- function `(fn [x] (* x x))`: Made with `fn`. It can be named, put in a list, passed to a function and returned by one, like any other value.
- solid `(sphere)`: A 3D shape. Y is up and the front faces −Z.
- profile `(circle)`: A flat shape in the XY plane. `extrude`, `sweep` and `revolve` make solids from it.
- curve `(polyline [[0 0] [1 0] [1 1]])`: A line in 2D or 3D, made with `polyline`, `path`, `arc`, `bezier` or `join`. A list of points is not a curve: `polyline` joins the points with straight lines, and `path` with a smooth one.
- material `(material)`: What a surface is made of, for `paint`.
- volume `(volume)`: What a solid is filled with instead of having a surface, such as smoke, for `paint`.
- field `position`: A number that differs from point to point in space, for the `:color`, `:roughness`, `:metallic` and `:bump` of a `material`, for everything in a `volume`, and to mix either by. The maths takes fields as it takes numbers, except `<`, `>` and `=`, and `if` cannot decide by one: use it as the number of an `interpolate`.
- surface field `(edge 0.1)`: A field that only a surface has, so only a `material` takes it.
- volume field `depth`: A field that only the inside of a `volume` has, so only a `volume` takes it. What is calculated from a surface field or a volume field is one too.

## 2. Construction

- `(def n 6)`: Name a value for the whole file.
- `(defn ball [size [dent :default 0.1]] body)`: Define a function. The body is one expression, and its value is the result. A builtin’s name cannot be used.
- `(ball 0.4 :dent 0.2)`: Call it. Arguments without a default go by position, those with one by name.
- `(fn [x] (* x x))`: A function without a name, as a value. Parameters are as in `defn`, and it can use the names around it. Call it by the name it is given: `(let [square (fn [x] (* x x))] (square 3))` → 9. Or pass it on: `(defn each [f list] (for [x list] (f x)))`. The name cannot be a builtin’s. To pass a function made with `defn`, wrap it: `(fn [x] (ball x))`.
- `(let [x 2 y (* x x)] y)`: Name values in order, for the body only. Later ones can use earlier ones.
- `(for [i (range 3)] (* i i))`: Evaluate the body for each item, and collect the results in a list: `[0 1 4]`. More pairs nest loops, but the result stays one flat list.
- `(for [[x r] [[1 2] [3 4]]] …)`: A list of names unpacks an item, here `x` 1 and `r` 2, then 3 and 4. It needs as many names as the item has values. `let` does it too.
- `(if (< i 3) a b)`: `a` when the test is `true`, `b` when it is `false`. A number is an error: write `(> n 0)`, not `n`. Only that one is evaluated, so a function can call itself. Without `b` the result is an empty list, which adds nothing to a union.
- `; note`: A comment, to the end of the line. Commas count as spaces.
- `(defn f [size] ...)`: size is required, and given by position.
- `(defn f [[r :default 0.2]] ...)`: With a default of any type. Pass `:r 0.5`, or leave it out.
- `(defn f [[open :default true]] ...)`: A switch. Pass `:open false`. In the viewer it is a checkbox.
- `(defn f [[legs :default 3 :range [0 5]]] ...)`: A numeric default with the ends of its slider, such as the seconds that an animation lasts. They are no limit: a call can pass any number.

## 3. Builtins

Arguments are listed in order. One without a colon is required and goes by position: `(translate [1 0 0] s)`. Its name can be written too, as in `(array :count 3 :axis [2 0 0] s)`. One with a colon always goes by name, in any place. After `=` stands its default. `…` means one or more. In the examples `→` shows the result, and `gold` and `oak` are materials named with `def`.

### Maths

- **`+ - * /`** `x` numeric … → numeric. Item by item. Lists nested equally deep go item by item, and must be equally long. Otherwise the shallower one goes with every item of the deeper: a number with every number, a point with every point of a list. With one argument, `-` negates and `/` gives 1/x. E.g. `(+ [[1 2] [3 4]] [0 1]) → [[1 3] [3 5]]`; `(- 2) → -2`
- **`min max`** `x` numeric … → numeric. The smallest or largest, item by item. To get one from a list, give its items as arguments. E.g. `(max [1 5] 3) → [3 5]`
- **`abs sqrt floor`** `x` numeric → numeric. Of every number in it: without its sign, its square root, or rounded down. E.g. `(abs [-1 2]) → [1 2]`; `(floor 2.7) → 2`
- **`sin cos`** `x` numeric → numeric. Of every number in it, in radians. E.g. `(sin (/ pi 2)) → 1`
- **`mod`** `x` numeric; `y` numeric → numeric. What is left of `x` after whole steps of `y`, never negative. E.g. `(mod 7 3) → 1`; `(mod -1 3) → 2`
- **`< > <= >=`** `x` number; `y` number → boolean. Compare two numbers. E.g. `(< 2 3) → true`; `(>= 2 3) → false`
- **`=`** `x` number, boolean, string or list; `y` the same type → boolean. Whether the two are equal. Lists are equal when they are equally long and every item is equal. Comparing two types, such as a number and a boolean, is an error. E.g. `(= 2 3) → false`; `(= [1 2] [1 2]) → true`
- **`and or`** `tests` boolean … → boolean. Whether all tests are true, or at least one. From left to right, and only until the answer is known. So one test can guard the next: `(and (< i (count list)) (> (pick list i) 0))`. E.g. `(and (< 1 2) (= 1 3)) → false`; `(or (< 1 2) (= 1 3)) → true`
- **`not`** `x` boolean → boolean. The opposite. E.g. `(not (= 1 2)) → true`
- **`dot`** `x` list of numbers, or list of those; `y` list of numbers, or list of those → number or list. The dot product. The lists can have any length. With a list of lists, one result for each. E.g. `(dot [1 2 3] [0 1 0]) → 2`; `(dot [[1 0] [0 1]] [3 4]) → [3 4]`
- **`cross`** `x` 3D vector, or list of them; `y` 3D vector, or list of them → 3D vector or list. The cross product. With a list of vectors, one result for each. E.g. `(cross [1 0 0] [0 1 0]) → [0 0 1]`
- **`length`** `x` list of numbers, or list of those → number or list. How far the point is from the origin: the square root of the sum of squares. The list can have any length. With a list of lists, one result for each. For the size of a list, use `count`. E.g. `(length [3 4]) → 5`; `(length [[3 4] [0 2]]) → [5 2]`
- **`normalize`** `x` list of numbers, or list of those → as `x`. The list divided by its `length`, which gives a direction of length 1. All zeros is an error. E.g. `(normalize [0 3 0]) → [0 1 0]`
- **`pi tau`** none → number. Half a turn and a full turn. These are values: write `pi`, not `(pi)`. E.g. `(* 2 pi) → tau`
- **`randf`** `low` number; `high` number; `seed` number or list of numbers → number. A random number from `low` up to `high`. The same seed always gives the same number, so put the loop variable in it. For more numbers from one loop, use a list such as `[i 2]`. E.g. `(for [i (range 3)] (randf 0 tau i))`
- **`randn`** `from` whole number; `to` whole number; `seed` number or list of numbers → number. A random whole number, both ends included. E.g. `(randn 1 6 42)`

### Lists and points

- **`range`** `stop` number; or `start stop`; or `start stop step` → list. Numbers from `start`, 0 unless given, up to but not including `stop`. A negative step counts down. At most 4,096. E.g. `(range 3) → [0 1 2]`; `(range 1 7 2) → [1 3 5]`
- **`pick`** `list` list; `index` whole number → any. One item, counted from 0. An index past the end is an error. E.g. `(pick [5 6 7] 0) → 5`
- **`x y z`** `list` list → any. The first, second or third item, such as of a point. A value can still have one of these names: in `(let [[x y] p] (+ x (z q)))`, `x` is a number and `(z q)` a call. E.g. `(y [5 6 7]) → 6`; `(y position)`
- **`count`** `list` list → number. How many items a list has. E.g. `(count [5 6 7]) → 3`
- **`interpolate`** `list` list of `[number value]`; `at` number; `:ease` string = `"linear"` → numeric. Look up the value at a number, blending the two stops around it. Outside the stops, the nearest one holds. Values are numeric and all built alike. The numbers go up, and the same one twice makes a jump. `"smooth"` starts and stops gently at each stop. E.g. `(interpolate [[0 1] [2 5]] 1) → 3`; `(interpolate [[0 [0 0]] [1 [2 4]]] 0.5) → [1 2]`
  - `list` list of `[number shape]`; `at` number; `:ease` string = `"linear"` → as the shapes. Morph from one shape into the next, and fade their materials. All are solids, or all profiles. Nothing moves: each shape changes where it stands, so let them overlap. Shapes that are far apart shrink away and grow back elsewhere. To move as well, `translate` the result by another `interpolate`. Between two stops both shapes are drawn in full. Cards cannot morph. E.g. `(interpolate [[0 (box)] [1 (sphere)]] 0.5)`
  - `list` list of `[number material]`; `at` number or field; `:ease` string = `"linear"` → material, or volume if they are volumes. Mix materials, here by how level the surface is: snow where it is flat, and rock where it is steep. With a field, each point of the surface has its own mix. Mixes can be mixed again. Clear materials in one need the same `:ior`. Numbers and colours can go by a field too. E.g. `(interpolate [[0.6 rock] [0.7 snow]] (y normal))`
- **`rotate`** `angles` 3D vector; `points` 3D point or list of points → as `points`. Turn points about the origin, exactly as `rotate` turns a solid: around X, then Y, then Z. E.g. `(rotate [0 (/ pi 2) 0] [1 0 0]) → [0 0 -1]`
  - `angle` number; `points` 2D point or list of points → as `points`. Turn 2D points about the origin, counterclockwise. E.g. `(rotate (/ pi 2) [[1 0] [2 0]]) → [[0 1] [0 2]]`
- **`axes`** `direction` 3D vector; `:up` 3D vector = `[0 1 0]` → list of 3 vectors. Right, up and back for something that looks in this direction, as unit vectors. They are where `look-at` turns X, Y and Z. The example goes 2 to the right and 3 up. `(dot (axes d) p)` is `p` as seen from there. E.g. `(let [[x y z] (axes [1 0 0])] (+ (* 2 x) (* 3 y))) → [0 3 2]`
- **`reach`** `target` point; `index` whole number, from 1; `points` list of points → list of points. Bend a limb so that the point at `index` gets to `target`, as a hand or a foot does. The first point stays and the distances between neighbours are kept. All bends open or close by the same factor. Points after `index` go along. A target too far away gives a straight line toward it. E.g. `(reach [1 1 0] 2 [[0 0 0] [1 0.1 0] [2 0 0]])`

### Curves

- **`arc`** `start` 2D point; `end` 2D point; `:radius` number, required; `:tolerance` number → curve. Part of a circle with this radius, the short way from start to end. A positive radius turns right on the way, a negative one left. E.g. `(arc [0 0] [2 0] :radius 1.5)`
  - `start` point; `end` point; `:through` point, required; `:tolerance` number → curve. Part of the circle through a point on the way. The only kind of arc in 3D. E.g. `(arc [0 0 0] [2 0 0] :through [1 1 0])`
- **`bezier`** `start` point; `control` point, one or two; `end` point; `:tolerance` number → curve. A Bézier curve, pulled toward its control points. E.g. `(bezier [0 0] [0 1] [1 1] [1 0])`
- **`polyline`** `points` list of points → curve. Straight lines from each point to the next. End at the first point to close it. E.g. `(polyline [[0 0] [1 0] [1 1]])`
- **`path`** `points` list of points; `:tolerance` number → curve. A smooth curve through all the points. End at the first point to close it smoothly. For a corner, `join` two paths. E.g. `(path [[0 0] [1 2] [3 1] [4 3]])`
- **`join`** `curves` curve or list of curves …; `:tolerance` number → curve. Connect curves in order. The example is a round arch. Where one does not start at the end of the one before, a straight line fills the gap. A curve is never turned around, so give them all in the direction of the way. `fill`, `stroke` and `wire` draw curves smoothly. Elsewhere they become short lines. E.g. `(join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [1 3] :radius 1) (polyline [[1 3] [1 0]]))`

### Solids

- **`box`** `:size` number or 3D vector = 1.3 → solid. Centred on the origin. The size is the full width, height and depth. One number makes a cube. E.g. `(box :size [1 2 3])`
  - `:corners` list of two 3D points → solid. From one corner to the opposite one, instead of a size. E.g. `(box :corners [[1 2 3] [4 5 6]])`
  - `:from :to` 3D points; `:size` number or `[width thickness]` = 1.3 → solid. A beam between two points, with its width level. A large one cuts along any plane: its `intersection` with a solid keeps what lies past `:from`, toward `:to`. E.g. `(box :size 0.1 :from [0 0 0] :to [1 2 0])`; `(intersection (sphere) (box :size 9 :from [0 0.2 0] :to [0 9 4]))`
- **`sphere`** `:radius` number = 0.8 → solid. A ball centred on the origin. E.g. `(sphere :radius 0.4)`
- **`cylinder`** `:radius` number = 0.5; `:height` number = 1.3; or `:from :to` 3D points → solid. Upright along Y and centred on the origin. E.g. `(cylinder :radius 0.5 :height 2)`; `(cylinder :radius 0.1 :from [0 0 0] :to [1 2 0])`
- **`cone`** `:radius` number = 0.5; `:top` number = 0; `:height` number = 1.3; or `:from :to` 3D points → solid. As a cylinder, with radius `:radius` at the bottom, or at `:from`, and `:top` at the other end. E.g. `(cone :radius 0.5 :top 0.2 :height 2)`
- **`capsule`** `:radius` number = 0.5; `:height` number = 1.3; or `:from :to` 3D points → solid. As a cylinder with round ends. `:height` includes them, but with `:from` and `:to` they stick out past the two points. E.g. `(capsule :radius 0.2 :height 2)`
- **`torus`** `:radius` number = 0.6; `:tube` number = 0.2 → solid. A ring lying flat around Y. `:radius` goes from the centre to the middle of the tube, and `:tube` is the tube’s radius. E.g. `(torus :radius 0.6 :tube 0.1)`
- **`card`** `image` string; `:size` number = 1 → solid. A flat picture cut out by its alpha, for leaves and the like. `:size` is its height. The middle of its lower edge is at the origin, it faces −Z and shows from both sides. Move, turn, scale, repeat and `union` it, but do not cut or blend it. `paint` does not change it. Thousands cost next to nothing. Meshes and exports leave cards out. E.g. `(card "leaf.png" :size 0.1)`

### Profiles

- **`circle`** `:radius` number = 0.8 → profile. A filled disk centred on the origin. E.g. `(circle :radius 1)`
- **`rectangle`** `:size` number or 2D vector = 1.3 → profile. Centred on the origin. The size is the full width and height. One number makes a square. E.g. `(rectangle :size [2 1])`
  - `:corners` list of two 2D points → profile. From one corner to the opposite one, instead of a size. E.g. `(rectangle :corners [[0 0] [2 1]])`
- **`polygon`** `points` list of 2D points → profile. The area between straight edges. Give the corners in order around it. It closes by itself. Where the outline crosses itself, areas inside it an even number of times are holes. E.g. `(polygon [[0 0] [1 0] [0 1]])`
- **`fill`** `curve` 2D curve → profile. The area inside a curve, for outlines with round parts. A straight line closes it if it is open. Holes are as in `polygon`. E.g. `(fill (join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [1 3] :radius 1) (polyline [[1 3] [1 0]])))`
- **`stroke`** `curve` 2D curve; `:width` number = 0.1 → profile. A band of this full width along a curve, with round ends and corners. E.g. `(stroke :width 0.1 (arc [0 0] [2 0] :radius 1.5))`; `(stroke :width 0.1 (polyline [[0 0] [1 0] [1 1]]))`

### Profile to solid

- **`extrude`** `height` number; `profile` profile; `:axis` 3D vector = `[0 0 1]`; `:taper` number = 1 → solid. Give a profile thickness, half to each side of the origin. Along Y, `[0 1 0]`, the profile is a floor plan with its y along Z. Along X it stands upright with its x along Z. `:taper` is the size at the far end, toward `:axis`, scaled around the profile’s origin: 0 ends in a point, more than 1 widens. E.g. `(extrude 2 (circle))`; `(extrude 0.2 :axis [0 1 0] (rectangle :size [4 3]))`
  - `profile` profile; `:from :to` 3D points; `:taper` number = 1 → solid. From one point to another, with the profile’s x level. The far end is at `:to`. E.g. `(extrude :from [0 0 0] :to [1 2 0] (rectangle :size [0.2 0.1]))`
- **`sweep`** `curve` 3D curve; `profile` profile; `:taper` number = 1 → solid. Pull a profile along a curve, with mitred corners and flat ends. The profile’s x starts out level. End at the first point to close it, which should then lie flat. `:taper` is the size at the far end: 0.1 shrinks it evenly to a tenth, as for a blade of grass. A closed one cannot taper. For something round, `wire` is faster. E.g. `(sweep (arc [0 0 0] [2 0 0] :through [1 1 0]) (circle :radius 0.1) :taper 0.1)`; `(sweep (polyline [[0 0 0] [2 0 0] [2 0 2]]) (circle :radius 0.1))`
- **`wire`** `curve` 3D curve; `:radius` number or list of `[part radius]`, required → solid. What a ball leaves behind that rolls along a curve, for cables, limbs, horns and branches. Ends and corners are round. A list for `:radius` gives the radius at parts of the way, from 0 at the start to 1 at the end. In between it changes smoothly, and never goes beyond the radii of the two neighbours. Curves stay smooth and need few records. E.g. `(wire :radius 0.1 (polyline [[0 0 0] [1 1 0] [2 0 0]]))`; `(wire :radius [[0 0.1] [0.3 0.14] [1 0.02]] (path [[0 0 0] [0 1 0.1] [0 2 0]]))`
- **`revolve`** `profile` profile → solid. Spin a profile around Y, as on a lathe. Its x is the distance from the axis and its y the height. For a body without a hole, extend the profile slightly across the axis. E.g. `(revolve (translate [1 0] (circle :radius 0.2)))`

### Combine

- **`union`** `shapes` shape …; `:smooth` or `:bevel` number = 0 → as `shapes`. Everything inside any of them. E.g. `(union (box) (translate [0 0.8 0] (sphere)) :smooth 0.1)`
- **`intersection`** `shapes` shape …; `:smooth` or `:bevel` number = 0 → as `shapes`. Only what is inside all of them. A list counts as separate shapes here, not as their union. E.g. `(intersection (box) (sphere))`
- **`difference`** `shape` shape; `cutters` shape …; `:smooth` or `:bevel` number = 0 → as `shape`. Cut all the others from the first. The cut gets the material of a painted cutter. Cut a little past a face: a cut that ends exactly on one leaves a speckled film. E.g. `(difference (box) (cylinder :radius 0.3 :height 2) :bevel 0.1)`

### Move and turn

- **`translate`** `offset` vector; `shape` shape → as `shape`. Move by a vector, 3D for a solid and 2D for a profile. To move points, use `+`. E.g. `(translate [1 0 0] (sphere))`
- **`rotate`** `angles` 3D vector; `shape` solid → solid. Turn about the origin: around X, then Y, then Z. Turn before you translate to spin a shape in place. E.g. `(rotate [0 0.5 0] (box))`
  - `angle` number; `shape` profile → profile. Turn about the origin, counterclockwise. E.g. `(rotate 0.5 (rectangle))`
- **`scale`** `factor` number; `shape` shape → as `shape`. Make larger or smaller around the origin, by the same positive factor in all directions. To stretch one way, see `elongate`. E.g. `(scale 2 (torus))`
- **`look-at`** `direction` 3D vector; `shape` solid → solid. Turn the front, which faces −Z, toward a direction, with Y kept up. It takes a direction and not a point: for a point, subtract where the solid will stand. E.g. `(look-at [1 0 0] (cone))`
- **`align`** `direction` 3D vector along one axis; `target` solid; `shape` solid → solid. Move `shape` along one axis until it touches `target` from outside: `[0 1 0]` puts it on top, `[-1 0 0]` on the left. The other two axes stay as they are. `target` is not drawn: `union` it too. It goes by bounding boxes, which can be larger than slanted, hollow or blended solids. E.g. `(align [0 1 0] (box) (sphere :radius 0.3))`

### Change the form

- **`offset`** `amount` number; `shape` shape → as `shape`. Move the surface out by this distance, or in when negative. Growing rounds the outer edges. E.g. `(offset 0.1 (box))`
- **`shell`** `thickness` number; `shape` shape → as `shape`. Keep only a wall along the surface, half of its thickness inside and half outside. It is closed: cut it to see the inside. E.g. `(shell 0.1 (sphere))`
- **`elongate`** `by` vector; `shape` shape → as `shape`. Pull the shape apart at the origin by these full lengths and fill the gap. The rest keeps its form. The example is a chain link. Textures smear along the gap. E.g. `(elongate [1 0 0] (torus))`
- **`displace`** `image` string; `shape` solid; `:height` number = 1; `:scale` number = 1 → solid. Push the surface out by a height map: black stays, white goes out by `:height`. The image lies over the XZ plane, seen from above, with +X right and +Z at its top. It is centred on the origin, `:scale` units wide, and repeats. For terrain use a flat box and a 16-bit image: 8 bits make terraces. The sides swell too, so cut a little inside the edges. E.g. `(displace "hills.png" :height 20 :scale 200 (box :size [200 1 200]))`

### Repeat

- **`array`** `count` number; `axis` vector; `shape` shape → as `shape`. Copies in a row. `axis` is the step from one to the next, and the first stands where `shape` is. Copies must not overlap. Nest for a grid. E.g. `(array :count 4 :axis [2 0 0] (sphere))`; `(array :count 4 :axis [0 0 3] (array :count 4 :axis [2 0 0] (box)))`
- **`ring`** `count` number; `shape` shape → as `shape`. Copies evenly around Y, or around the origin for a profile. The first stands where `shape` is, so move it away from the centre first. E.g. `(ring 6 (translate [2 0 0] (sphere :radius 0.2)))`
- **`mirror`** `axis` vector; `shape` shape → as `shape`. Keep the shape and add its mirror image. The mirror goes through the origin and faces along `axis`: `[1 0 0]` copies left to right. E.g. `(mirror [1 0 0] (translate [2 0 0] (sphere)))`
- **`populate`** `shape` shape; `curve` curve; `:count` or `:spacing` number, one required → as `shape`. Copies at equal distances along a curve: a solid along a 3D one, a profile along a 2D one. `:spacing` sets about how far apart. An open one has a copy on both ends. Each copy’s x follows the curve. Its y points to the left of the way in 2D, and up in 3D. E.g. `(populate :count 5 (sphere :radius 0.1) (arc [0 0 0] [2 0 0] :through [1 1 0]))`
  - `:up` 3D vector = `[0 1 0]`. Keep y as near to this as it can be. Solids only. E.g. `(populate :count 5 :up [0 0 1] (box :size 0.1) (polyline [[0 0 0] [2 0 0]]))`
  - `:turn` number = 0; `:turn-spread` number = 0. Turn each copy around the curve by that much more than the one before, and by a random angle of up to `:turn-spread` either way. Solids only. E.g. `(populate :count 9 :turn 2.4 :turn-spread 0.5 (card "leaf.png") (polyline [[0 0 0] [0 9 0]]))`
  - `:radius` number = 0. Move the copies this far off the curve, along their y. E.g. `(populate :spacing 0.05 :turn 2.4 :radius 0.02 (card "leaf.png" :size 0.1) (polyline [[0 0 0] [0 1 0]]))`
  - `:taper` number or list of `[part size]` = 1. Size the copies and their `:radius` along the way. A number is the size at the end. A list gives the size at parts of the way, from 0 to 1, and changes it smoothly in between, as `:radius` of `wire` does. E.g. `(populate :count 5 :taper 0.1 (sphere :radius 0.1) (polyline [[0 0 0] [2 0 0]]))`
- **`scatter`** `shape` solid; `ground` solid; `:count` number, required; `:up` 3D vector; `:steepest` number; `:seed` number = 0 → solid. `ground` with copies at random places all over its surface. Leave `ground` without paint to see only the copies, such as to scatter two things on one ground that is painted elsewhere. Each copy has its y along the way the surface faces, or along `:up` if given, and a random turn around it. `:steepest 0.6` leaves out places tilted by more than that angle from `:up`, or from Y. Another `:seed` gives other places. E.g. `(scatter :count 50 (paint gold (cone :radius 0.05 :height 0.2)) (paint oak (sphere :radius 2)))`

### Paint

- **`paint`** `material` material or volume; `shape` solid → solid. Give the material to what is not painted yet. What nothing paints is not drawn. So the inner paint wins: the sphere in the example stays gold. A shape without paint can still cut, be a `:region` and be scattered on. Paint a profile after it is made a solid. E.g. `(paint gold (sphere))`; `(paint oak (union (paint gold (sphere)) (box)))`
  - `material` material; `shape` solid; `:region` solid; `:blend` number = 0 → solid. Paint only the part inside `:region`, which is not drawn, and leave the rest to the paints around it. Without one the rest is not drawn. `:blend` fades the edge over that distance either way. E.g. `(paint gold :region (box :size 0.8) :blend 0.1 (sphere))`
- **`material`** `:color` 3D vector, list of 3 fields or image = `[0.8 0.8 0.8]` → material. Red, green and blue from 0 to 1, or an image that tiles over the surface. Name a material with `def` to use it again. E.g. `(def brass (material :color [1 0.8 0.3] :metallic 1))`; `(material :color "wood.png")`
  - `:roughness` number or field = 0.5. From 0, a mirror, to 1, matte. E.g. `(material :roughness 0.1)`
  - `:metallic` number or field = 0. From 0, not a metal, to 1, a metal. E.g. `(material :metallic 1)`
  - `:orm` image. Occlusion in red, roughness in green and metalness in blue. It lies as the colour image does. `:roughness` and `:metallic` then multiply it, and are 1 unless given. E.g. `(material :color "floor.png" :orm "floor_orm.png")`
  - `:emission` 3D vector = `[0 0 0]`. Light that the surface gives off, red, green and blue from 0, for a lamp or a screen. White paper in the sun sends back about 1. It lights other shapes only with `--samples`. E.g. `(material :emission [1 0.9 0.6])`
  - `:transmission` number = 0. How much light goes through, from 0 to 1, bent and tinted by the colour, for glass and water. With roughness the glass is frosted. Things can stand inside it. Only `--samples` shows it. Everywhere else it is opaque. E.g. `(material :color [0.8 0.95 0.9] :roughness 0 :transmission 1)`
  - `:ior` number = 1.5. The index of refraction, from 1 to 4: how much light bends on its way in and out. Ice 1.31, water 1.33, glass 1.5, diamond 2.4. Needs `:transmission`. For water in a glass, cut the space out of the glass with `difference` and make the water a little larger than that, such as by 0.004, so that they overlap. Light then bends between them, at any depth of one in another. A model can have 8 different values. E.g. `(material :color [0.85 0.96 0.98] :roughness 0 :transmission 1 :ior 1.33)`
  - `:bump` number or field. How far the surface stands out, in units, for its shading only: pits, grain and scratches. The shape and its outline stay as they are; for hills use `displace`. In a mix the heights are mixed too, so paint with a `:bump` of 0.004 has a visible thickness where it ends. An image in it needs `:mapping "triplanar"` or an `:at`. The mesh leaves it out. E.g. `(material :color [0.6 0.6 0.6] :bump (* -0.004 (x (image "pits.png" :mapping "triplanar"))))`
  - `:scale` number = 1. How many units wide and high the image is on the surface. E.g. `(material :color "wood.png" :scale 8)`
  - `:offset` 2D vector = `[0 0]`. The point of the image, from 0 to 1 to the right and down, that goes where its upper left corner would be, such as the middle of a box’s face. `[0.5 0.5]` centres the image. On a sheet of 4 by 4 labels, `:scale 4 :offset [0.375 0.125]` centres the second of the top row, one unit wide. Hide the others with the `:region` of `paint`. Needs an image. E.g. `(material :color "label.png" :offset [0.5 0.5])`
  - `:mapping` `"triplanar"`. Lay the image straight through the world along X, Y and Z, mixed by the way the surface faces. For rock and ground, where the usual mapping swirls or smears. The image stays put when the shape moves, so leave it out for moving parts and wood grain. Needs an image. E.g. `(material :color "rock.png" :mapping "triplanar")`
- **`volume`** `:density` number or field = 1 → volume. Fill a solid with fog, smoke or fire instead of covering it: `paint` with it as with a material. The density is how much of the light it stops on each unit of the way: at 1 about a third gets through a unit, and at 20 it looks solid. It has no surface, so put it beside solids with `union`, not in a blended one, as a cutter or as the paint of a `:region`. Solids can stand in it. `interpolate` mixes volumes with volumes. The Fast view shows it in simple light, and Render and `--samples` in full. Meshes and exports leave it out. E.g. `(paint (volume :density 0.05) (box :size [40 6 40]))`
  - `:color` 3D vector or list of 3 fields = `[0.8 0.8 0.8]`. How much of the light that it stops goes on in another direction: near 1 for clouds and steam, and less for soot. E.g. `(volume :density 8 :color [0.4 0.37 0.35])`
  - `:emission` 3D vector or list of 3 fields = `[0 0 0]`. Light that it gives off, for each unit of depth and of density. Where it is too dense to see through, it is as bright as a surface with this emission. It lights other shapes only with `--samples` and in Render. E.g. `(volume :density 6 :emission (interpolate [[0 [0 0 0]] [0.3 [3 1 0.1]]] depth))`
- **`position normal uv`** none → list of 3 fields; list of 3 surface fields; list of 2 surface fields. Where a point of the surface is in the world, the way it faces there, with length 1, and its texture coordinates. These are values: write `position`, not `(position)`. They do not move with a shape, so a pattern made from `position` stays put when the shape moves. `uv` goes along. E.g. `(def height (y position))`
- **`image`** `image` string; `:at` list of 2 fields; `:scale` `:offset` `:mapping` as in `material` → list of 3 surface fields, or with `:at` list of 3 fields. The red, green and blue of an image, to calculate with. It lies on the surface as in `material`, or by the coordinates in `:at`. The second example lays it on the ground from above. For a mask take one of the three: `(x (image "rock.png"))`. The numbers are those of light, so a middle grey is about 0.2. E.g. `(material :color (* [1 0.8 0.7] (image "rock.png")))`; `(let [[x y z] position] (image "rock.png" :at [x z]))`
- **`edge`** `distance` number → surface field. 1 on a sharp edge, falling to 0 at this distance from it, and 0 on flat places and in corners. For worn edges. A round surface is in between, by how small it is beside the distance. Let parts overlap where they meet, or the joint can show as a hairline. Beside a groove, keep the distance to half of its width at most, or its far side hides the edge. E.g. `(interpolate [[0.3 paint-red] [0.5 steel]] (edge 0.05))`
- **`cavity`** `distance` number → surface field. How much is near within this distance: 0 on open places, and more in corners and gaps. For dirt. Each `edge` or `cavity` with a distance of its own measures the shape four more times where a ray meets it. E.g. `(interpolate [[0.2 paint-red] [0.6 dirt]] (cavity 0.15))`
- **`depth`** none → volume field. How far inside its shape a point of a `volume` is, from 0 at the outside. For soft edges, and for fire that is hotter inside. A value, as `position` is. E.g. `(volume :density (* 10 (interpolate [[0 0] [0.2 1]] depth)))`
- **`noise`** `size` number; `:detail` number = 1; `:at` list of 3 fields = `position` → field. Random lumps about this large, from 0 to 1 and 0.5 on average, the same every time. For smoke, dirt, and colours that vary. With `:detail`, from 1 to 10, it is added to itself so many times, each at half the size and strength. Each time takes longer. Move or stretch it with `:at`. Add a number to the position for another noise. E.g. `(noise 0.5 :detail 4)`; `(let [[x y z] position] (noise 1 :at [x (* 0.2 y) z]))`

## 4. Shared options

These mean the same wherever they are listed above, and `:smooth` and `:bevel` also go with `box`, `sphere`, `cylinder`, `cone`, `capsule`, `torus`, `rectangle`, `polygon`, `extrude` and `sweep`.

- `:from [0 0 0] :to [1 2 0]`: Put the solid between two 3D points, instead of upright or along an axis at the origin. Give both. Their distance replaces `:height`, and in a `box` they go before `:corners`.
- `:smooth 0.1`: Round the edge where surfaces meet, over about this width on each of them, and blend their materials there. A `union` fills the corner, and an `intersection` or `difference` takes off the edge. 0 is sharp.
- `:bevel 0.1`: The same with a flat slope instead of a round one. Give one of the two.
- `(box :smooth 0.1)`: On one shape, either takes off its own edges, and its size stays the same. A width that is too large takes off as much as there is. A `sphere`, `capsule` and `torus` have no edges and stay as they are.
- `(extrude 1 :bevel 0.1 (polygon points :bevel 0.1))`: An `extrude` or `sweep` loses the edges around its two ends. Those along it are the corners of its profile, and so are all edges of a `revolve`: cut them in the `polygon` or `rectangle`. A corner of a polygon that points inwards is filled. Where a profile is thinner than twice the width, the ends get lower.
- `:tolerance 0.01`: How far the short lines may be off that a curve is made of where it is not drawn smoothly: 0.0005 of its size unless given. Every line costs time.
