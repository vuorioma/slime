# The four pillars of Slime

Slime is a language and interpreter for procedural shape authoring. Four fundamental aspects drive what Slime should be: **1. correct, 2. fast, 3. compact and 4. readable**. 
Any change to Slime should verify the change is worth adding from these four perspectives as a whole.

## 1. Correct

Shapes authored in Slime should match the geometry of the real world. This covers both what shapes Slime can express and what it draws wrongly, such as holes and torn surfaces.

**How to measure correctness after a language change**: 

- Draw every scene in `benchmark` with `cargo run --release -- --benchmark`, before and after the change. Each run overwrites the pictures in `target/benchmark`, so copy the first ones elsewhere.
- **The change should not alter shapes:** the pictures should be identical to those from before. Sanctum and Skyhaven are compared with Slime's own earlier picture, so they should say `identical`. For a scene with a photo, compare the pictures from before and after yourself.
- **The change should make better shapes possible:** make the same scene with and without it, with equal effort, and compare both with the photo. Run `python benchmark/benchmark.py`, which gives an **overall match** from 0 to 100 and the four scores it is made of:
  - **Normals**, 40%: whether surfaces face the same way. It ignores light and colour, and how far away a surface is.
  - **Depth**, 35%: whether the same things are nearer than others. It ignores light and colour, but hardly notices what is flat.
  - **Edges**, 20%: how near the edges in the two pictures lie to each other. It catches fine shapes, but also prints.
  - **Colour**, 5%: whether the hues are alike, whatever the brightness.
- Compare versions of one scene, never two scenes. On the classroom, other light moves the overall match by about 0.1 points, turning the camera by a degree lowers it by 9, and leaving out all chairs by about 3. On Helens light moves it by up to 1.5, and the normals say little, because the model reads the far mountain in the photo badly.
- Look at the pictures too. `target/benchmark/name_normals.png` and `name_depth.png` show where the shapes differ.

## 2. Fast

A code change should appear on screen fast. This not only covers rendering time, but also what comes before that: reading the code, encoding it, and sending it to the GPU for interpretation.

**How to measure speed after a language change**:

- Run `cargo run --release -- --benchmark`. For each scene it gives the milliseconds from code to screen, and those of drawing alone.
- The interpreter is warm: leave out compiling the shader, and the first time after it, which also loads the images.
- Look at each scene, not only the total, and compare with a fixed baseline, `benchmark/baseline.txt`. Many small losses add up.
- Runs of the same code differ by up to about 4%, and by more when something else uses the graphics card. Close other viewers, and run the old and the new version in turns before believing a small change.
- Adding one more instruction to the interpreter costs about 0.15% of a frame, but adding or removing one can also set off a jump of 16 to 18%, for reasons not yet known. So measure every change to it.

## 3. Compact

Everything an agent needs to write Slime is contained in `web/slime.html` and the `examples`. This context should be kept minimal: any language change that enlarges the context should be justified by an improvement in speed, correctness or readability. This touches how the code is written and how verbose the built-in library is. Note that new examples and benchmarks are always welcome.

**How to measure compactness after a language change**:

- Count the amount of lines contained within `web/slime.html` and the `examples`. `cargo run --release -- --benchmark` prints both.
- Count lines as they are usually laid out. Making them longer saves nothing.
- If lines were added, name what they bought: the points of overall match, the milliseconds, or the questions answered right.

## 4. Readable

Slime should say how the shape is constructed, and not hide it under the syntax. An agent reading Slime without context should have a general idea what it constructs. For example, builtins have descriptive names and optional argument names are written out explicitly.

**How to measure readability after a language change**:

- Write the same shape with and without the change. Pick a few shapes of different kinds, each one function with the helpers it needs.
- Rename the main function to `shape` and take out the comments, so that neither gives the answer away.
- Give one version to a fresh agent that has no other context: not the language page, the scene, the photo or the other version.
- Ask the same ten questions about both versions, such as what it is, which parts it has and how many, how large it is, what touches what, and which way it faces. Write down the right answers from the render before asking.
- The score is the share of questions answered right, in percent. Use at least three agents for each version and take the average, since agents differ.
- As a second check, let the agent draw the shape from the code, and compare the drawing with the render.