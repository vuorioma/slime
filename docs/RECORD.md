# Slime instruction format

The memory layout of a **packed** Slime program: the records that the encoder writes and the interpreter runs.

`--dump` prints a program this way, with what each record means.

These must agree with this file, and change together with it:

| Part | File |
| --- | --- |
| Instruction numbers, packing and the stack check | `src/slime/code.rs` |
| Encoder | `src/slime/emit.rs` |
| Disassembler, `--dump` | `src/slime/dump.rs` |
| CPU interpreter | `src/slime/measure.rs` |
| GPU interpreter | `src/interpreter.wgsl`, with `trace.wgsl`, `displace.wgsl` and `taper.wgsl` |

## 1. Records

A program is one array of records. A record is four 32-bit words, **w0** to **w3**: `[u32; 4]` in Rust, `vec4u` in WGSL.

| | |
| --- | --- |
| Size of a record | 16 bytes |
| Byte offset of word `k` of record `i` | `16 * i + 4 * k` |
| Byte order | little-endian |
| Most records | 2^27 = 134,217,728, or 2 GiB |

A word holds one of three things, and nothing in the record says which. The instruction decides.

- **f32**: the bits of a 32-bit float. The default in this file.
- **u32**: a whole number, such as a count. Marked as such below.
- **bits**: the instruction word, section 2.

There are two kinds of record. An **instruction** has its number in w0. A **data record** follows an instruction that expects it and has no number, so w0 can be any float. Records can therefore only be read from the start, one instruction at a time, using the lengths in section 4. Never search a program for a number in w0.

## 2. The instruction word

w0 of every instruction except the two `SKIP`s:

```text
 31           24 23  22  21  20  19   18 17                    6 5          0
+---------------+---+---+---+---+-------+-----------------------+------------+
|   spare = 0   |ROT|POS|POP|PSH|COMBINE|     material + 1      |instruction |
+---------------+---+---+---+---+-------+-----------------------+------------+
        8         1   1   1   1     2              12                 6
```

| Bits | Mask | Field | Meaning |
| --- | --- | --- | --- |
| 0-5 | `0x0000003f` | instruction | Its number, section 4 |
| 6-17 | `0x0003ffc0` | material + 1 | 0: do not paint. Otherwise paint with material `field - 1`, from 0 to 4,094 |
| 18-19 | `0x000c0000` | combine | 0 nothing, 1 union, 2 intersection, 3 difference |
| 20 | `0x00100000` | push | Save the position first |
| 21 | `0x00200000` | pop | Restore the position at the end |
| 22 | `0x00400000` | position | A position record follows |
| 23 | `0x00800000` | rotation | A rotation record follows |
| 24-31 | `0xff000000` | spare | Always 0, without meaning yet |

Material 0 is the default material. Painting with it is field 1, which is not the same as field 0: it claims the surface, so that no paint further out can.

### Order

Whatever the bits, one instruction always runs in this order:

1. **Push** the position.
2. **Placement**: apply the position record, then the rotation record.
3. **The instruction** itself.
4. **Paint** the top distance.
5. **Combine** the top two distances into one. The upper one is the operand: a difference cuts it away from the lower one.
6. **Pop** the position.

The combine is the last thing that touches the distances, and the pop the last that touches the position.

### Where the bits may be set

| Field | On |
| --- | --- |
| position | The solids and profiles, numbers 1 to 9 |
| rotation | The solids and profiles, and `MOVE` |
| push | Any, except `REGION` and `SKIP` |
| material, combine, pop | Any that leaves a finished distance on top, and `NOTHING`. Not `REGION` or `SKIP` |

A `NOTHING` that ends a `REGION` may only have the material set, section 5.

## 3. Placement records

They come right after their instruction, position first, before any other data.

| Record | w0 | w1 | w2 | w3 |
| --- | --- | --- | --- | --- |
| position | x | y | z | spare = 0 |
| rotation | qx | qy | qz | qw |

On a solid or profile they move a **copy** of the position that only this instruction sees. It needs no push or pop for that. On `MOVE` they change the position itself, for everything that follows.

The position record says where the shape's origin stands. The rotation is a unit quaternion that turns the shape about that origin. A sample goes the other way, from the outside in:

```text
p = p - position
p = conjugate(q) * p * q
```

With `v = q.xyz` that is `t = 2 * cross(p, v)`, then `p + q.w * t + cross(t, v)`.

A `rotate` by the angles (a, b, c) turns about x, then y, then z, so `q = qz(c) * qy(b) * qx(a)`. A shape that is moved first and turned afterwards needs its position turned too before it fits these records.

## 4. The instructions

38 of the 64 numbers are used. 0 and 39 to 63 are invalid, so zeroed memory is never a valid program.

**Length** counts all records, the first included. **P** and **R** are 1 when the position and rotation bits are set, and 0 otherwise. **V** is the number of corner records: n with arcs, and n / 2 rounded up without. **Stack** is the change in the number of distances, before any combine. A dash is a word that is written as 0.

| No. | Name | w1 | w2 | w3 | Length | Stack |
| --- | --- | --- | --- | --- | --- | --- |
| | **Solids** | | | | | |
| 1 | `BOX` | half x | half y | half z | 1+P+R | +1 |
| 2 | `SPHERE` | radius | half length along y, 0 for a ball | - | 1+P+R | +1 |
| 3 | `CYLINDER` | radius | half height, along y | how round its rims are | 1+P+R | +1 |
| 4 | `CONE` | bottom radius | top radius | half height, along y | 1+P+R | +1 |
| 5 | `TORUS` | ring radius, around y | tube radius | - | 1+P+R | +1 |
| | **Profiles** | | | | | |
| 6 | `CIRCLE` | radius | - | - | 1+P+R | +1 |
| 7 | `RECTANGLE` | half x | half y | how round its corners are, below 0 how much is cut off | 1+P+R | +1 |
| 8 | `POLYGON` | u32 n, vertices | u32 1 with arcs, else 0 | - | 1+P+R+V | +1 |
| 9 | `STROKE` | u32 n, vertices | half width | u32 1 with arcs, else 0 | 1+P+R+V | +1 |
| | **Profile to solid** | | | | | |
| 10 | `SLAB` | height | taper: width gained per unit of z | taper: width at z = 0, else 0 | 1 | +1 |
| 11 | `EXTRUDE` | taper: safety factor | as `SLAB`; after `TAPERED` a factor for the slope of a circle, else 0 | as `SLAB`; -1 after `TAPERED` | 1 | -1 |
| 12 | `REVOLVE` | radius that a turn is measured at | - | - | 1 | 0 |
| 13 | `REVOLVED` | - | - | - | 1 | 0 |
| 14 | `SWEEP` | u32 n, path records | u32 1 if closed, else 0 | - | 1+n | +1 |
| 15 | `TAPERED` | u32 n, path records | width at the end of the path | extent of the profile | 1+n | +1 |
| 38 | `TRIM` | for the next `EXTRUDE`: as w3 of `RECTANGLE` | safety factor | u32 3 for a path, else 0 | 1 or 4 | 0 |
| | **Moving** | | | | | |
| 16 | `MOVE` | x | y | z | 1+R | 0 |
| 17 | `SCALE` | factor | - | - | 1 | 0 |
| 18 | `ELONGATE` | half x | half y | half z | 1 | 0 |
| 19 | `REFLECT` | normal x | normal y | normal z | 1 | 0 |
| 20 | `MIRROR` | normal x | normal y | normal z | 1 | 0 |
| | **Repeating** | | | | | |
| 21 | `ARRAY` | copies | 0 nearest, 1 second nearest | middle, in steps | 2 | 0 |
| 22 | `RING` | copies | 0 nearest, 1 second nearest | angle of the middle | 1 | 0 |
| 23 | `RING_FLAT` | copies | 0 nearest, 1 second nearest | angle of the middle | 1 | 0 |
| | **Changing the distance** | | | | | |
| 24 | `OFFSET` | distance, or half the thickness of a shell | u32 1 for a shell, else 0 | - | 1 | 0 |
| 25 | `SCALE_DISTANCE` | factor | - | - | 1 | 0 |
| 26 | `DISPLACE` | u32 height map; bit 31 set if raw | height of white | width of the image | 1 | 0 |
| 27 | `CALM` | height the raw maps reach | their smallest scale | - | 1 | 0 |
| 36 | `CHAMFER_BOX` | most of x + y | most of y + z | most of z + x | 1 | 0 |
| 37 | `CHAMFER_CONE` | m | most of r + m y | most of m r - y | 1 | 0 |
| | **The rest** | | | | | |
| 28 | `SMOOTH` | width of the blend, below 0 for a bevel | 1, or -1 to turn the lower operand and the result inside out | 1, or -1 to turn the upper operand inside out | 1 | -1 |
| 29 | `SEED` | part to grow by | - | - | 1 | +1 |
| 30 | `REGION` | u32 jump, section 5 | fade | - | 1 | +1 or 0 |
| 31 | `SKIP_ADD` | margin | centre x | centre y | 2 | 0 |
| 32 | `SKIP_CUT` | margin | centre x | centre y | 2 | 0 |
| 33 | `NOTHING` | fade, if it ends a region | u32 1 if it ends a region, else 0 | - | 1 | 0, or -1 |
| 34 | `MORPH` | how much the upper operand counts, 0 to 1 | - | - | 1 | -1 |
| 35 | `WIRE` | u32 n, records of points and arcs | - | - | 1+n | +1 |

`SMOOTH` is a smooth union with 1 and 1, an intersection with -1 and -1, and a difference with -1 and 1. A hard one is a combine instead. With `w` the width and `h = max(w - abs(lower - upper), 0)`, a smooth one takes `h * h / (4 * w)` off the smaller distance, and a bevel `h / 2`.

`CHAMFER_BOX` cuts the edges off the `BOX` before it: it takes the largest of its distance and those to 12 planes, which the signs of x, y and z turn into three. `CHAMFER_CONE` does the same to the rims of a `CYLINDER` or `CONE`, where `r` is the distance from the y axis. Both look at the sample, so the solid is moved with a `MOVE`. An edge that is round needs neither: a box and a cone are smaller then, with an `OFFSET`.

`TRIM` comes before the `SLAB`, `SWEEP` or `TAPERED`. `EXTRUDE` joins the distance beyond the ends, `x`, and that to the wall, `y`, as the corner of a box. With a `TRIM` of width `w` it also takes the distance to the edge, if that is larger: `corner(x + w, y + w) - w` for a round one and `x + y + |w|` for a cut one, times the safety factor. Leaning walls and bends near an end make that grow too fast otherwise. For a path three records follow: the planes of its first and its last end, as what to multiply x, y, z and 1 with, and then up to which place along the path the first counts and from which the last. There `x` is how far the sample is beyond that plane. The `EXTRUDE` uses the `TRIM` up. Only a model with one of these three gets the shader that knows them.

`MORPH` does `d = mix(lower, upper, w1)`. Both operands are measured in full, so neither has a `SKIP` around it. Only a model with a `MORPH` gets the shader that knows it.

The table shows only the first record of each instruction. `SKIP_ADD` and `SKIP_CUT` both have a second one, with centre z, half x, half y and half z: section 5.

`MOVE` has its position in its own words, so it never uses the position bit. A pure rotation is a `MOVE` by 0 0 0 with the rotation bit.

A `SPHERE` with a half length is a capsule: `p.y -= clamp(p.y, -half, half)` on its own copy of the position, then the ball. Its texture goes on up the wall by the same amount. `ELONGATE` is for every other shape.

`OFFSET` does `d = d - w1`. For a shell it does `d = abs(d) - w1`, which leaves a wall around the old surface, half on each side.

`NOTHING` only runs its bits. It holds a push, paint, combine or pop that has no other record to go into.

### Data records

| Record | After | w0 | w1 | w2 | w3 |
| --- | --- | --- | --- | --- | --- |
| two corners | `POLYGON`, `STROKE` without arcs | x | y | next x | next y |
| corner | `POLYGON`, `STROKE` with arcs | x | y | bend of the arc to it, 0 if straight | 0 |
| path point | `SWEEP`, `TAPERED` | x | y | z | 0 |
| path side, as long as the width there after `TAPERED`, else 1 | `SWEEP`, `TAPERED` | x | y | z | 0 |
| step | `ARRAY` | x | y | z | 0 |
| wire point | `WIRE`, even records | x | y | z | radius there |
| wire arc, as long as it is, in the direction it sets out in | `WIRE`, odd records | x | y | z | how fast the radius grows there |

Without arcs, corner `k` is in record `k / 2`, in w0 and w1 if `k` is even and in w2 and w3 if it is odd. When n is odd, the last two words are 0 and are not a corner.

A path starts and ends with a point and has a side between each two: point, side, point, side, point. So n is odd. A side is the direction of the profile's x along that piece.

## 5. Jumps

### SKIP

`SKIP` takes two records and has a first word of its own. It has none of the fields of section 2 except the number.

| Record | w0 | w1 | w2 | w3 |
| --- | --- | --- | --- | --- |
| first | bits 0-5 instruction, bits 6-31 jump | margin | centre x | centre y |
| second | centre z | half x | half y | half z |

The interpreter measures `away`, the distance from the sample to the box, and compares it with `d`, the top of the stack. It jumps when the box is too far away to matter:

| | Jumps when | Used for |
| --- | --- | --- |
| `SKIP_ADD` | `away > d + margin` | The operands of a union, or of a smooth one, with its width as the margin |
| `SKIP_CUT` | `away > margin - d` | The cutters of a difference, with margin 0, or of a smooth one, with its width as the margin |

The **jump** counts records from the one after the second record. With the `SKIP` at `i`, it goes to `i + 2 + jump`. The most is 2^26 - 1 = 67,108,863. A `SKIP` that would need more is left out.

### REGION

```text
REGION    jump, fade
...       records that measure the region
NOTHING   material, fade, 1
```

The jump counts the records after the `REGION`, up to and including the `NOTHING`. It is a whole word, so every jump fits.

- **For a distance**, the interpreter jumps. Paint does not change where the surface is.
- **For a surface**, it pushes the fade as a distance and measures the region. The `NOTHING` takes that distance off again and paints what is below it, as strongly as the distance and the fade say.

The `NOTHING` is one of the records that are jumped over. A combine or pop in it would be lost for a distance, so those go in a record after it.

### Rules for a skipped run

- The run leaves both stacks as deep as it found them.
- A step may only be folded into a record of the run if it belongs to the run. A step from outside goes in a record before the `SKIP` or after the run, in a `NOTHING` if need be.
- A jump always lands on an instruction or on the end of the program, never on a data record.

## 6. Folding

The encoder folds while it writes, so jump lengths are right from the start. A push goes into the next instruction. Paint, combine and pop go into the previous one.

A pop touches only the position, and paint and combine only the distances. So `pop, union` and `union, pop` are the same and both fold. What does not fit the order of section 2 starts a new record: a second push, paint, combine or pop, or paint after a combine. A second paint on what one paint has just covered is dropped, since nothing is left for it.

`DISPLACE` reads the position. A pop that comes before it goes into the record before it, never into the `DISPLACE` itself.

A primitive that is only moved, turned, scaled, painted or offset becomes one instruction: the moves and turns around it are worked out as one position and one rotation, and the scale goes into its numbers. Moves and turns around a group become one `MOVE` in the same way, except where a `SKIP` goes between them.

| Older instruction | Now |
| --- | --- |
| `TRANSLATE`, `ROTATE` | Placement records on a single shape, `MOVE` for a group |
| `PUSH_POSITION`, `POP_POSITION`, `PAINT`, `UNION`, `INTERSECTION`, `DIFFERENCE` | Bits, or a `NOTHING` |
| `SKIP`, `CENTRE`, `HALF_SIZE` | `SKIP_ADD` or `SKIP_CUT`, two records |
| `VERTEX`, `STEP`, `SIDE` | Data records without a number, two straight corners in one |
| `SHELL` | `OFFSET` with 1 in w2 |
| `ELONGATE` and `SPHERE` of a capsule | `SPHERE` with a half length |

## 7. A valid program

- Every instruction number is from 1 to 35, and all data records are there.
- Spare bits and unused words are 0.
- The fields are only set where section 2 allows them.
- The position stack starts and ends empty. The distance stack starts and ends with one distance, the limit that the model is merged into.
- Neither stack is ever deeper than 16. For the check, a `REGION` counts as +1 and its `NOTHING` as -1.
- Every material and height map exists.

## 8. Volumes

What is painted with a `volume` is not among the records of the solids. For the Fast view and the render mode, the records of the shapes that volumes fill come after those, as a program of their own, and then three data records, the last of all:

| Record | Words 1 to 3 | Word 4 |
| --- | --- | --- |
| 1 | the centre of a box around all volumes | **u32**: the index of their first record |
| 2 | half the size of that box | the greatest density in any of them |
| 3 | the material, if they have only one, or -1; then two zeros | 0 |

The interpreter then runs either the records before that index or those from there up to these three. `src/slime/volumes.rs` writes them and `src/volume.wgsl` reads them.

## 9. Examples

**A turned box.** `ROTATE 0.5 0.6 0`, `BOX` and `UNION` were three records and are now two.

```text
00840001 3f266666 3f266666 3f266666  BOX 0.65 0.65 0.65, rotation, union
3e7206ca 3e929a44 bd95bc34 3f6cf692    rotation 0.2364 0.2863 -0.0731 0.9256
```

`0x00840001` = instruction 1 + union `1 << 18` + rotation `1 << 23`.

**A placed, painted box.** Push, translate, box, paint, pop and union were six steps and are now one, in two records.

```text
00440101 3f800000 40000000 3f000000  BOX 1 2 0.5, position, material 3, union
40800000 00000000 c0000000 00000000    position 4 0 -2
```

`0x00440101` = instruction 1 + material `(3 + 1) << 6` + union `1 << 18` + position `1 << 22`.

**A skip** over the 12 records after it, for a box around (4, 0, -2) with half size (1.5, 2.5, 1).

```text
0000031f 00000000 40800000 00000000  SKIP_ADD 12 records, margin 0
c0000000 3fc00000 40200000 3f800000    centre 4 0 -2, half size 1.5 2.5 1
```

`0x0000031f` = instruction 31 + jump `12 << 6`.
