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

+X is right, +Y is up and +Z towards the model. Angles are in radians. Rotations in X-Y-Z order. A shape is either a solid or a profile.

- number `0.5`: Whole or with a fraction. Both are the same type.
- boolean `true`: `true` or `false`: the answer of a test, or a switch. It is not a number, so `(+ 1 true)` is an error.
- list `[a b …]`: Any values, also other lists. Points and colours are lists of numbers.
- string `"wood.png"`: Text in double quotes. An image is given as the path of a PNG file, starting from the folder of the `.slime` file.
- function `(fn [x] (* x x))`: Made with `fn`. It can be named, put in a list, passed to a function and returned by one, like any other value.
- solid `(sphere)`: A 3D shape.
- profile `(circle)`: A flat shape in the XY plane. `extrude`, `sweep` and `revolve` make solids from it.
- curve `(polyline [[0 0] [1 0] [1 1]])`: A line in 2D or 3D, made with `polyline`, `path`, `arc`, `bezier` or `join`. A list of points is not a curve yet: `polyline` joins the points with straight lines, and `path` with a smooth line.
- material `(material)`: What a surface is made of, for `paint`.
- volume `(volume)`: What a solid is filled with instead of having a surface, such as smoke, for `paint`.
- field `position`: A number that is different at each point in space, for the options of a `material` or `volume`, or to mix them with `interpolate`. You can calculate with fields as with numbers, but not compare them or test them with `if`. A `volume` does not take `normal`, `uv`, `edge` or `cavity`.

## 2. Construction

A `def` can only use what is defined above it. The body of a `defn` can use everything in the file, also what comes later. Required arguments are given in the order listed: `(translate [1 0 0] s)`. Optional arguments are given by name anywhere in the call.

- `(def n 6)`: Name a value for the whole file.
- `(defn ball [size [dent :default 0.1]] body)`: Define a function. The body is one expression, and its value is the result. The function cannot have the name of a builtin.
- `(ball 0.4 :dent 0.2)`: Call it. Give arguments without a default in order, and those with a default by name.
- `(fn [x] (* x x))`: A function as a value. It has parameters as in `defn`, and can use the names around it. Name it to call it: `(let [square (fn [x] (* x x))] (square 3))` → 9. Or pass it to another function: `(defn each [f list] (for [x list] (f x)))`. The name cannot be that of a builtin. Builtins and functions made with `defn` are not values, so wrap them to pass them on: `(fn [x] (ball x))`.
- `(let [x 2 y (* x x)] y)`: Name values for use in the body only. Later ones can use earlier ones.
- `(for [i (range 3)] (translate [(* 2 i) 0 0] (sphere)))`: Evaluate the body for each item, and collect the results in a list: here the union of three spheres, which can be used as one shape. With more pairs, as in `[i (range 3) j (range 2)]`, the loops are nested, and the result is still one flat list.
- `(for [[x r] [[1 2] [3 4]]] …)`: A list of names unpacks each item: here `x` is 1 and `r` is 2, then 3 and 4. There must be as many names as the item has values. `let` can unpack too.
- `(if (< i 3) a b)`: `a` when the test is `true`, `b` when it is `false`. The test must be a boolean: write `(> n 0)`, not `n`. Only the chosen one is evaluated, so a function can call itself in the other. Without `b`, a `false` test gives an empty list, which adds nothing to a union.
- `; note`: A comment, to the end of the line. Commas count as spaces.
- `(defn f [size] ...)`: `size` is required, and given by position.
- `(defn f [[r :default 0.2]] ...)`: `r` has a default, which can be of any type. Pass `:r 0.5`, or leave it out.
- `(defn f [[open :default true]] ...)`: A boolean default. Pass `:open false`. The viewer shows it as a checkbox.
- `(defn f [[legs :default 3 :range [0 5]]] ...)`: `:range` sets the two ends of the slider in the viewer, for a parameter with a number as its default. It does not limit the value: a call can pass any number.

## 3. Builtins

`:smooth` and `:bevel` also work on `box`, `sphere`, `cylinder`, `cone`, `capsule`, `torus`, `rectangle`, `polygon`, `extrude` and `sweep`.

### Maths

- **`+ - * /`** `x` number or list … → number or list. Add, subtract, multiply or divide, from left to right. Two lists are combined item by item, and must be equally long. A number is combined with every number of a list, and a point with every point of a list of points. With one argument, `-` negates and `/` gives 1/x. E.g. `(+ [[1 2] [3 4]] [0 1]) → [[1 3] [3 5]]`; `(- 2) → -2`
- **`min max`** `x` number or list … → number or list. The smallest or largest of the arguments. Lists are compared item by item, as in `+`. It does not find the smallest or largest item within one list. E.g. `(max [1 5] 3) → [3 5]`
- **`abs sqrt floor`** `x` number or list → number or list. The absolute value, the square root, or the number rounded down. In a list, of every number. E.g. `(abs [-1 2]) → [1 2]`; `(floor 2.7) → 2`
- **`sin cos`** `x` number or list → number or list. The sine or cosine of an angle in radians. In a list, of every number. E.g. `(sin (/ pi 2)) → 1`
- **`mod`** `x` number or list; `y` number or list → number or list. The remainder of `x` divided by `y`. It is never negative, also when `x` is. E.g. `(mod 7 3) → 1`; `(mod -1 3) → 2`
- **`< > <= >=`** `x` number; `y` number → boolean. Compare two numbers. Fields cannot be compared. E.g. `(< 2 3) → true`; `(>= 2 3) → false`
- **`=`** `x` number, boolean, string or list; `y` the same type → boolean. Whether the two are equal. Lists are equal when they are equally long and every item is equal. Comparing two types, such as a number and a boolean, is an error. E.g. `(= 2 3) → false`; `(= [1 2] [1 2]) → true`
- **`and or`** `tests` boolean … → boolean. `and`: whether all tests are true. `or`: whether at least one is. Tests are evaluated from left to right, and only until the answer is known, so one can protect the next: `(and (< i (count list)) (> (pick list i) 0))`. E.g. `(and (< 1 2) (= 1 3)) → false`; `(or (< 1 2) (= 1 3)) → true`
- **`not`** `x` boolean → boolean. `true` for `false`, and `false` for `true`. E.g. `(not (= 1 2)) → true`
- **`dot`** `x` list of numbers, or list of those; `y` list of numbers, or list of those → number or list. The dot product of two lists of any, equal length. A list of lists gives one result for each list in it. E.g. `(dot [1 2 3] [0 1 0]) → 2`; `(dot [[1 0] [0 1]] [3 4]) → [3 4]`
- **`cross`** `x` 3D point, or list of them; `y` 3D point, or list of them → 3D point or list. The cross product. A list of points gives one result for each. E.g. `(cross [1 0 0] [0 1 0]) → [0 0 1]`
- **`length`** `x` list of numbers, or list of those → number or list. The distance of a point from the origin: the square root of the sum of squares. A list of points gives one result for each. For the number of items in a list, use `count`. E.g. `(length [3 4]) → 5`; `(length [[3 4] [0 2]]) → [5 2]`
- **`normalize`** `x` list of numbers, or list of those → as `x`. The same direction with a length of 1. A list of only zeros has no direction, and is an error. E.g. `(normalize [0 3 0]) → [0 1 0]`
- **`pi tau`** none → number. π and 2π: half a turn and a full turn in radians. These are values, not functions: write `pi`, not `(pi)`. E.g. `(* 2 pi) → tau`
- **`randf`** `low` number; `high` number; `seed` number or list of numbers → number. A random number from `low` up to `high`. The same seed always gives the same number, so use the loop variable as the seed. If a loop needs several random numbers, give each its own seed, such as `[i 1]` and `[i 2]`. E.g. `(for [i (range 3)] (randf 0 tau i))`
- **`randn`** `from` whole number; `to` whole number; `seed` number or list of numbers → number. A random whole number from `from` to `to`, both included. The seed is as in `randf`. E.g. `(randn 1 6 42)`

### Lists and points

- **`range`** `stop` number; or `start stop`; or `start stop step` → list. Numbers from `start` up to, but not including, `stop`. Without them, `start` is 0 and `step` is 1. A negative step counts down. At most 4,096 numbers. E.g. `(range 3) → [0 1 2]`; `(range 1 7 2) → [1 3 5]`
- **`pick`** `list` list; `index` whole number → any. One item, counted from 0. An index past the end is an error. E.g. `(pick [5 6 7] 0) → 5`
- **`x y z`** `list` list → any. The first, second or third item of a list, such as a point. You can still use these names for values: in `(let [[x y] p] (+ x (z q)))`, `x` is a number and `(z q)` is a call. E.g. `(y [5 6 7]) → 6`; `(y position)`
- **`count`** `list` list → number. How many items a list has. E.g. `(count [5 6 7]) → 3`
- **`interpolate`** `list` list of `[number value]`; `at` number; `:ease` string = `"linear"` → number or list. The value at the number `at`, blended from the two stops around it. Each stop is a number and the value there. Before the first stop and after the last, the value stays the same. The numbers of the stops must go up. The same number twice makes a sudden jump. All values must have the same structure, such as all 3D points. `"smooth"` eases in and out at each stop. E.g. `(interpolate [[0 1] [2 5]] 1) → 3`; `(interpolate [[0 [0 0]] [1 [2 4]]] 0.5) → [1 2]`
  - `list` list of `[number shape]`; `at` number; `:ease` string = `"linear"` → as the shapes. Morph from one shape into the next, and fade their materials. The shapes must be all solids or all profiles, and not cards. Let them overlap: shapes that are far apart do not move, but shrink away in one place and grow in the other. For movement, `translate` the result by another `interpolate`. A morph takes as long to draw as both shapes together. E.g. `(interpolate [[0 (box)] [1 (sphere)]] 0.5)`
  - `list` list of `[number material]`; `at` number or field; `:ease` string = `"linear"` → material, or volume if they are volumes. Mix materials. With a field for `at`, the mix is different at each point of the surface: here snow where it is level, and rock where it is steep. A mix can be mixed again, up to 64 materials in all. Materials with `:transmission` in one mix need the same `:ior`. Numbers and colours can be blended by a field in the same way. E.g. `(interpolate [[0.6 rock] [0.7 snow]] (y normal))`
- **`rotate`** `angles` list of 3 numbers; `points` 3D point or list of points → as `points`. Turn points about the origin as `rotate` turns a solid: around X, then Y, then Z. E.g. `(rotate [0 (/ pi 2) 0] [1 0 0]) → [0 0 -1]`
  - `angle` number; `points` 2D point or list of points → as `points`. Turn 2D points about the origin, counterclockwise. E.g. `(rotate (/ pi 2) [[1 0] [2 0]]) → [[0 1] [0 2]]`
- **`axes`** `direction` 3D point; `:up` 3D point = `[0 1 0]` → list of 3D points. The directions in which `look-at` turns +X, +Y and +Z, each with a length of 1. Use them to place things relative to a solid turned by `look-at`: the example goes 2 along its X and 3 along its Y. `(dot (axes d) p)` does the reverse, and gives the coordinates of `p` along them. `:up` cannot be in line with `direction`. E.g. `(let [[x y z] (axes [1 0 0])] (+ (* 2 x) (* 3 y))) → [0 3 2]`
- **`reach`** `target` point; `index` whole number, from 1; `points` list of points → list of points. Bend a chain of points, such as an arm or a leg, so that the point at `index` reaches `target`. The first point stays in place, and so do the distances between neighbours. All joints open or close by the same factor, so the points you give decide which way it bends. Points after `index` move along. If the target is too far away, the chain is stretched out straight toward it. E.g. `(reach [1 1 0] 2 [[0 0 0] [1 0.1 0] [2 0 0]])`

### Curves

- **`arc`** `start` 2D point; `end` 2D point; `:radius` number, required; `:tolerance` number → curve. Part of a circle with this radius, the short way from start to end. Going from start to end, a positive radius curves to the right and a negative one to the left. E.g. `(arc [0 0] [2 0] :radius 1.5)`
  - `start` point; `end` point; `:through` point, required; `:tolerance` number → curve. Part of a circle from start to end, through another point on the way. In 3D, an arc is always made this way. E.g. `(arc [0 0 0] [2 0 0] :through [1 1 0])`
- **`bezier`** `start` point; `control` point, one or two; `end` point; `:tolerance` number → curve. A Bézier curve, pulled toward its control points. E.g. `(bezier [0 0] [0 1] [1 1] [1 0])`
- **`polyline`** `points` list of points → curve. Straight lines from each point to the next. End at the first point to close it. E.g. `(polyline [[0 0] [1 0] [1 1]])`
- **`path`** `points` list of points; `:tolerance` number → curve. A smooth curve through all the points. End at the first point to close it smoothly. For a corner, `join` two paths. E.g. `(path [[0 0] [1 2] [3 1] [4 3]])`
- **`join`** `curves` curve or list of curves …; `:tolerance` number → curve. Connect curves in order. The example is a round arch. Where one does not start at the end of the one before, a straight line fills the gap. A curve is never reversed, so each must run in the direction of the whole. Only `fill`, `stroke` and `wire` draw curves exactly. Elsewhere they become short straight lines. E.g. `(join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [1 3] :radius 1) (polyline [[1 3] [1 0]]))`

### Solids

- **`box`** `:size` number or `[width height depth]` = 1.3 → solid. Centred on the origin. The size is the full width, height and depth. One number makes a cube. E.g. `(box :size [1 2 3])`
  - `:corners` list of two 3D points → solid. From one corner to the opposite one, instead of a size. E.g. `(box :corners [[1 2 3] [4 5 6]])`
  - `:from :to` 3D points; `:size` number or `[width thickness]` = 1.3 → solid. A beam between the middles of its two ends, with its width kept level. A large one can cut a solid along any plane, as in the second example: their `intersection` keeps the part past `:from`, on the side of `:to`. E.g. `(box :size 0.1 :from [0 0 0] :to [1 2 0])`; `(intersection (sphere) (box :size 9 :from [0 0.2 0] :to [0 9 4]))`
- **`sphere`** `:radius` number = 0.8 → solid. A ball centred on the origin. E.g. `(sphere :radius 0.4)`
- **`cylinder`** `:radius` number = 0.5; `:height` number = 1.3; or `:from :to` 3D points → solid. Upright along Y and centred on the origin. E.g. `(cylinder :radius 0.5 :height 2)`; `(cylinder :radius 0.1 :from [0 0 0] :to [1 2 0])`
- **`cone`** `:radius` number = 0.5; `:top` number = 0; `:height` number = 1.3; or `:from :to` 3D points → solid. Like a cylinder, with a radius for each end: `:radius` at the bottom or `:from`, and `:top` at the top or `:to`. E.g. `(cone :radius 0.5 :top 0.2 :height 2)`
- **`capsule`** `:radius` number = 0.5; `:height` number = 1.3; or `:from :to` 3D points → solid. Like a cylinder with round ends. `:height` includes the round ends. With `:from` and `:to`, they extend past the two points. E.g. `(capsule :radius 0.2 :height 2)`
- **`torus`** `:radius` number = 0.6; `:tube` number = 0.2 → solid. A ring around Y, lying flat. `:radius` goes from the centre to the middle of the tube, and `:tube` is the tube’s radius. E.g. `(torus :radius 0.6 :tube 0.1)`
- **`card`** `image` string; `:size` number = 1 → solid. A flat picture with a transparent background, for leaves and the like. `:size` is its height. The middle of its lower edge is at the origin. It faces −Z and is visible from both sides. You can move, turn, scale, repeat and `union` it, but not cut or blend it, and `paint` has no effect. Cards are cheap: a model can have thousands. Meshes and exports leave them out. E.g. `(card "leaf.png" :size 0.1)`

### Profiles

- **`circle`** `:radius` number = 0.8 → profile. A filled disk centred on the origin. E.g. `(circle :radius 1)`
- **`rectangle`** `:size` number or `[width height]` = 1.3 → profile. Centred on the origin. The size is the full width and height. One number makes a square. E.g. `(rectangle :size [2 1])`
  - `:corners` list of two 2D points → profile. From one corner to the opposite one, instead of a size. E.g. `(rectangle :corners [[0 0] [2 1]])`
- **`polygon`** `points` list of 2D points → profile. The area between straight edges. Give 3 to 1,024 corners in order around the outline, which closes by itself. Where the outline crosses itself, the overlap becomes a hole. E.g. `(polygon [[0 0] [1 0] [0 1]])`
- **`fill`** `curve` 2D curve → profile. The area inside a curve, for outlines with round parts. An open curve is closed with a straight line. At most 1,024 corners. Where the curve crosses itself, the overlap becomes a hole. E.g. `(fill (join (polyline [[-1 0] [-1 3]]) (arc [-1 3] [1 3] :radius 1) (polyline [[1 3] [1 0]])))`
- **`stroke`** `curve` 2D curve; `:width` number = 0.1 → profile. A band along a curve, with round ends and corners. `:width` is its full width. E.g. `(stroke :width 0.1 (arc [0 0] [2 0] :radius 1.5))`; `(stroke :width 0.1 (polyline [[0 0] [1 0] [1 1]]))`

### Profile to solid

- **`extrude`** `height` number; `profile` profile; `:axis` 3D point = `[0 0 1]`; `:taper` number = 1 → solid. Give a profile thickness: `height` in all, half to each side of the origin. `:axis` is the direction of the thickness. With `[0 1 0]` the profile lies flat like a floor plan, with its y along Z. With `[1 0 0]` it stands upright, with its x along Z. `:taper` is the size of the far end, the one toward `:axis`, compared to the near end: 0 ends in a point at the profile’s origin, and more than 1 widens. E.g. `(extrude 2 (circle))`; `(extrude 0.2 :axis [0 1 0] (rectangle :size [4 3]))`
  - `profile` profile; `:from :to` 3D points; `:taper` number = 1 → solid. Extrude from one point to another, with the profile’s x kept level. The far end, for `:taper`, is at `:to`. E.g. `(extrude :from [0 0 0] :to [1 2 0] (rectangle :size [0.2 0.1]))`
- **`sweep`** `curve` 3D curve; `profile` profile; `:taper` number = 1 → solid. Pull a profile along a curve, with sharp corners and flat ends. The profile’s x starts out level. End the curve at its first point for a closed loop, which should lie in one plane. `:taper` is the size at the end of the curve: 0.1 shrinks the profile evenly to a tenth, as for a blade of grass. A closed loop cannot taper. At most 1,024 points. For a round profile, `wire` is faster. E.g. `(sweep (arc [0 0 0] [2 0 0] :through [1 1 0]) (circle :radius 0.1) :taper 0.1)`; `(sweep (polyline [[0 0 0] [2 0 0] [2 0 2]]) (circle :radius 0.1))`
- **`wire`** `curve` 3D curve; `:radius` number or list of `[part radius]`, required → solid. A round tube along a curve, with round ends and corners, for cables, limbs, horns and branches. For a radius that changes, give a list: each `part` is how far along the curve it is, from 0 at the start to 1 at the end. In between, the radius changes smoothly. At most 1,024 points. E.g. `(wire :radius 0.1 (polyline [[0 0 0] [1 1 0] [2 0 0]]))`; `(wire :radius [[0 0.1] [0.3 0.14] [1 0.02]] (path [[0 0 0] [0 1 0.1] [0 2 0]]))`
- **`revolve`** `profile` profile → solid. Spin a profile around Y, as on a lathe. The profile’s x is the distance from the axis, and its y is the height. To leave no hole in the middle, let the profile reach slightly past x = 0. E.g. `(revolve (translate [1 0] (circle :radius 0.2)))`

### Combine

- **`union`** `shapes` shape …; `:smooth` or `:bevel` number = 0 → as `shapes`. Join shapes into one. E.g. `(union (box) (translate [0 0.8 0] (sphere)) :smooth 0.1)`
- **`intersection`** `shapes` shape …; `:smooth` or `:bevel` number = 0 → as `shapes`. Keep only what is inside all of the shapes. In a list, each shape counts separately, not as their union. E.g. `(intersection (box) (sphere))`
- **`difference`** `shape` shape; `cutters` shape …; `:smooth` or `:bevel` number = 0 → as `shape`. Cut the cutters out of the first shape. If a cutter is painted, the cut surface gets its material. Let a cutter reach a little past the surface: one that ends exactly on it leaves a thin speckled film. E.g. `(difference (box) (cylinder :radius 0.3 :height 2) :bevel 0.1)`

### Move and turn

- **`translate`** `offset` point; `shape` shape → as `shape`. Move a shape, by a 3D point for a solid and a 2D point for a profile. To move points, use `+`. E.g. `(translate [1 0 0] (sphere))`
- **`rotate`** `angles` list of 3 numbers; `shape` solid → solid. Turn about the origin: around X, then Y, then Z. To turn a shape in place, rotate it before you translate it. E.g. `(rotate [0 0.5 0] (box))`
  - `angle` number; `shape` profile → profile. Turn about the origin, counterclockwise. E.g. `(rotate 0.5 (rectangle))`
- **`scale`** `factor` number; `shape` shape → as `shape`. Make larger or smaller around the origin, equally in all directions. The factor must be positive. To lengthen in one direction, see `elongate`. E.g. `(scale 2 (torus))`
- **`look-at`** `direction` 3D point; `shape` solid → solid. Turn the front of a solid, which faces −Z, toward a direction, with Y kept up. To look at a point, subtract the position of the solid from it: `(look-at (- target place) s)`. E.g. `(look-at [1 0 0] (cone))`
- **`align`** `direction` 3D point along one axis; `target` solid; `shape` solid → solid. Move `shape` along one axis until it touches `target` from outside: `[0 1 0]` puts it on top, `[-1 0 0]` on the left. Its position along the other two axes stays the same. The result does not include `target`, so draw that separately. It uses bounding boxes, which can be larger than a slanted, hollow or blended solid, and then leave a gap. E.g. `(align [0 1 0] (box) (sphere :radius 0.3))`

### Change the form

- **`offset`** `amount` number; `shape` shape → as `shape`. Move the surface out by this distance, or in if it is negative. Moving it out rounds the outer edges. E.g. `(offset 0.1 (box))`
- **`shell`** `thickness` number; `shape` shape → as `shape`. Make a shape hollow, with a wall along its surface. Half of the thickness is inside the surface and half outside. It has no opening: cut one with `difference`. E.g. `(shell 0.1 (sphere))`
- **`elongate`** `by` point; `shape` shape → as `shape`. Cut the shape at the origin, pull the halves apart and fill the gap straight. `by` is how much longer it gets along each axis, never negative. The ends keep their form: the example makes a chain link out of a ring. Textures are stretched in the gap. E.g. `(elongate [1 0 0] (torus))`
- **`displace`** `image` string; `shape` solid; `:height` number = 1; `:scale` number = 1 → solid. Push the surface out by a height map: black stays in place, and white moves out by `:height`. The image is laid over the solid from above, with +X to its right and +Z at its top. It is centred on the origin, `:scale` units wide, and repeats. For terrain, use a flat box and a 16-bit image, as 8 bits give visible steps. The sides of the solid are pushed out too, so cut them off a little inside the edges. An image can be 4,096 pixels wide and high. E.g. `(displace "hills.png" :height 20 :scale 200 (box :size [200 1 200]))`

### Repeat

- **`array`** `count` number; `axis` point; `shape` shape → as `shape`. Copies in a straight row. `axis` is the step from one copy to the next, and the first is where `shape` is. Copies that overlap are an error: use `for` for those. Nest two for a grid. At most 1,000,000 copies, and a fraction of `count` is dropped. E.g. `(array :count 4 :axis [2 0 0] (sphere))`; `(array :count 4 :axis [0 0 3] (array :count 4 :axis [2 0 0] (box)))`
- **`ring`** `count` number; `shape` shape → as `shape`. Copies evenly around Y, or around the origin for a profile. The first is where `shape` is, so move it away from the centre first. At most 1,000,000 copies, or 4,096 if they overlap. E.g. `(ring 6 (translate [2 0 0] (sphere :radius 0.2)))`
- **`mirror`** `axis` point; `shape` shape → as `shape`. Keep the shape and add its mirror image. The mirror is at the origin, at a right angle to `axis`: `[1 0 0]` mirrors between left and right. E.g. `(mirror [1 0 0] (translate [2 0 0] (sphere)))`
- **`populate`** `shape` shape; `curve` curve; `:count` or `:spacing` number, one required → as `shape`. Copies at equal distances along a curve: solids along a 3D curve, or profiles along a 2D one. `:spacing` is the distance between them, adjusted a little to fit the curve. An open curve has a copy at both ends. Each copy’s x points along the curve. Its y points up in 3D, and to the left of the curve in 2D. At most 4,096 copies. E.g. `(populate :count 5 (sphere :radius 0.1) (arc [0 0 0] [2 0 0] :through [1 1 0]))`
  - `:up` 3D point = `[0 1 0]`. The direction that each copy’s y points to, as nearly as the curve allows. Solids only. E.g. `(populate :count 5 :up [0 0 1] (box :size 0.1) (polyline [[0 0 0] [2 0 0]]))`
  - `:turn` number = 0; `:turn-spread` number = 0. Turn each copy around the curve by this angle more than the one before. `:turn-spread` adds a random angle, up to this much either way. Solids only. E.g. `(populate :count 9 :turn 2.4 :turn-spread 0.5 (card "leaf.png") (polyline [[0 0 0] [0 9 0]]))`
  - `:radius` number = 0. Move each copy this far from the curve, along its y. E.g. `(populate :spacing 0.05 :turn 2.4 :radius 0.02 (card "leaf.png" :size 0.1) (polyline [[0 0 0] [0 1 0]]))`
  - `:taper` number or list of `[part size]` = 1. Change the size of the copies, and their `:radius`, along the curve. A number is the size at the end, where the start is 1. A list gives the size at several parts of the curve, as for `:radius` in `wire`. E.g. `(populate :count 5 :taper 0.1 (sphere :radius 0.1) (polyline [[0 0 0] [2 0 0]]))`
- **`scatter`** `shape` solid; `ground` solid; `:count` number, required; `:up` 3D point; `:steepest` number; `:seed` number = 0 → solid. `ground`, with copies of `shape` at random places all over its surface. Each copy’s y points away from the surface, or along `:up` if given, with a random turn around it. `:steepest` is an angle: nothing is placed where the surface is tilted further than that from `:up`, or from +Y without one. Change `:seed` for other places. If `ground` has no paint, only the copies are drawn, so you can scatter several things on one ground. At most 4,096 solids, or 8,388,608 cards. E.g. `(scatter :count 50 (paint gold (cone :radius 0.05 :height 0.2)) (paint oak (sphere :radius 2)))`

### Paint

- **`paint`** `material` material or volume; `shape` solid → solid. Give a material to every part of a solid that is not painted yet. Parts without paint are not drawn. The innermost paint wins: the sphere in the second example stays gold. A shape without paint still works as a cutter, as a `:region` and as the `ground` of `scatter`. A profile cannot be painted: make it a solid first. A model can have 4,094 different materials, with 256 different images. E.g. `(paint gold (sphere))`; `(paint oak (union (paint gold (sphere)) (box)))`
  - `material` material; `shape` solid; `:region` solid; `:blend` number = 0 → solid. Paint only the part of the surface inside `:region`. Put another `paint` around it for the rest, or that is not drawn. The region itself is never drawn. `:blend` fades the edge over this distance to either side. E.g. `(paint gold :region (box :size 0.8) :blend 0.1 (sphere))`
- **`material`** `:color` list of 3 numbers or fields, or image = `[0.8 0.8 0.8]` → material. Red, green and blue from 0 to 1, or an image that repeats over the surface. An image can be 8,192 pixels wide and high. Name a material with `def` to use it again. E.g. `(def brass (material :color [1 0.8 0.3] :metallic 1))`; `(material :color "wood.png")`
  - `:roughness` number or field = 0.5. From 0, smooth as a mirror, to 1, matte. E.g. `(material :roughness 0.1)`
  - `:metallic` number or field = 0. 1 for metal, 0 for everything else. E.g. `(material :metallic 1)`
  - `:orm` image. An image with occlusion in red, roughness in green and metalness in blue. It is placed like the colour image. `:roughness` and `:metallic` multiply its values, and are then 1 by default. E.g. `(material :color "floor.png" :orm "floor_orm.png")`
  - `:emission` list of 3 numbers = `[0 0 0]`. Light that the surface gives off, as red, green and blue from 0 up, for a lamp or a screen. For comparison, white paper in the sun reflects about 1. It lights other shapes only in the Render view or with `--samples`. It cannot be a field: mix a glowing material with another instead. E.g. `(material :emission [1 0.9 0.6])`
  - `:transmission` number = 0. How much light passes through, from 0 to 1, for glass and water. The light is bent, and tinted by the colour. Roughness makes frosted glass. Other solids can be inside it. Only the Render view and `--samples` show it: elsewhere the material is opaque. E.g. `(material :color [0.8 0.95 0.9] :roughness 0 :transmission 1)`
  - `:ior` number = 1.5. The index of refraction, from 1 to 4: how much light bends on its way in and out. Ice is 1.31, water 1.33, glass 1.5 and diamond 2.4. Needs `:transmission`. For water in a glass, hollow out the glass with `difference`, and make the water slightly larger than the hollow, such as by 0.004, so that the two overlap. A model can have 8 different values. E.g. `(material :color [0.85 0.96 0.98] :roughness 0 :transmission 1 :ior 1.33)`
  - `:bump` number or field. Make the surface look raised by this height, for pits, grain and scratches. Only the shading changes, not the shape: for real hills, use `displace`. In a mix of materials the heights are mixed too, so a layer of paint with a `:bump` of 0.004 gets a visible edge. An `image` in it needs `:mapping "triplanar"` or `:at`, and it cannot use `uv`. Meshes leave it out. E.g. `(material :color [0.6 0.6 0.6] :bump (* -0.004 (x (image "pits.png" :mapping "triplanar"))))`
  - `:scale` number = 1. How many units wide and high the image is on the surface. E.g. `(material :color "wood.png" :scale 8)`
  - `:offset` 2D point = `[0 0]`. Shift the image. This point of it, from 0 to 1 to the right and down, goes where its upper left corner would otherwise be, such as the middle of a box’s face. So `[0.5 0.5]` centres the image. On a sheet of 4 by 4 labels, `:scale 4 :offset [0.375 0.125]` centres the second of the top row, one unit wide. Hide the others with the `:region` of `paint`. Needs an image. E.g. `(material :color "label.png" :offset [0.5 0.5])`
  - `:mapping` `"triplanar"`. Project the image onto the surface along X, Y and Z, and blend the three by the direction that the surface faces. Use it for rock and ground, where the normal mapping looks distorted. The image does not move with the shape, so do not use it for moving parts, or for wood grain. Needs an image. E.g. `(material :color "rock.png" :mapping "triplanar")`
- **`volume`** `:density` number or field = 1 → volume. Fill a solid with fog, smoke or fire. Use it in `paint` like a material. `:density` is how much light it stops: at 1, about a third of the light gets through one unit, and at 20 it looks solid. It has no surface, so combine it with solids only in a plain `union`: not one with `:smooth` or `:bevel`, not as a cutter, and not with a `:region`. Solids can be inside it. `interpolate` mixes volumes only with volumes. The Fast view shows it in simplified light, and the Render view and `--samples` in full. Meshes and exports leave it out. E.g. `(paint (volume :density 0.05) (box :size [40 6 40]))`
  - `:color` list of 3 numbers or fields = `[0.8 0.8 0.8]`. How much of the stopped light is scattered rather than absorbed, as red, green and blue from 0 to 1: near 1 for clouds and steam, and less for soot. E.g. `(volume :density 8 :color [0.4 0.37 0.35])`
  - `:emission` list of 3 numbers or fields = `[0 0 0]`. Light that it gives off, more where it is denser. Where it is too dense to see through, it is as bright as a surface with this `:emission`. It lights other shapes only in the Render view or with `--samples`. E.g. `(volume :density 6 :emission (interpolate [[0 [0 0 0]] [0.3 [3 1 0.1]]] depth))`
- **`position normal uv`** none → list of 3 fields; list of 3 fields; list of 2 fields. For each point: where it is in the world, the direction that the surface faces there, with a length of 1, and its texture coordinates. These are values, not functions: write `position`, not `(position)`. A pattern made from `position` stays in place when the shape moves. One made from `uv` moves along. E.g. `(def height (y position))`
- **`image`** `image` string; `:at` list of 2 fields; `:scale` `:offset` `:mapping` as in `material` → list of 3 fields. The red, green and blue of an image as fields, to calculate with. It is placed on the surface as in `material`, or by the coordinates in `:at`: the second example projects it from above. `:at` and `:mapping` do not go together, and a `volume` needs `:at`. For a mask, take one colour: `(x (image "rock.png"))`. The values are linear light, so a middle grey is about 0.2. E.g. `(material :color (* [1 0.8 0.7] (image "rock.png")))`; `(let [[x y z] position] (image "rock.png" :at [x z]))`
- **`edge`** `distance` number → field. For worn edges: 1 on a sharp edge, falling to 0 at this distance from it. Flat surfaces and inner corners are 0. A round surface is in between: the smaller its radius is compared to the distance, the nearer to 1. Let parts overlap where they meet, or the joint can show as a thin line. Next to a groove, use at most half the width of the groove as the distance. E.g. `(interpolate [[0.3 paint-red] [0.5 steel]] (edge 0.05))`
- **`cavity`** `distance` number → field. For dirt: 0 on open surfaces, and more in corners and gaps, where other surfaces are within this distance. Each different distance given to `edge` or `cavity` takes extra time to draw, so use the same one again where you can. E.g. `(interpolate [[0.2 paint-red] [0.6 dirt]] (cavity 0.15))`
- **`depth`** none → field. How deep a point is inside a `volume`, from 0 at its surface. For soft edges, and for fire that is hotter inside. A value, not a function: write `depth`. E.g. `(volume :density (* 10 (interpolate [[0 0] [0.2 1]] depth)))`
- **`noise`** `size` number; `:detail` number = 1; `:at` list of 3 fields = `position` → field. A random pattern with lumps of about this size, for smoke, dirt, and colours that vary. Its values go from 0 to 1, with an average of 0.5, and are the same every time. `:detail`, a whole number from 1 to 10, is the number of layers, each with lumps half as large and half as strong. More layers take longer to draw. Use `:at` to move or stretch the pattern, or to get a different one: `(noise 1 :at (+ position 50))`. E.g. `(noise 0.5 :detail 4)`; `(let [[x y z] position] (noise 1 :at [x (* 0.2 y) z]))`
