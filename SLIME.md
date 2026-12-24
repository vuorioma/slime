# Modeling in scratchpad.slime

You are building a 3D shape in `target\session\scratchpad.slime` by editing the file and looking at rendered pictures of it. Do the three setup steps in order, then work in the loop.

## Read the language reference

Read `web/slime.html`. It is one page and it is the whole language. Skim over the `examples/` to see the style.

- The renderer draws the function that has the file's name. An underscore in the file's name is a dash in the function's. So `scratchpad.slime` draws `scratchpad`, and `my_shape.slime` would draw `my-shape`.
- Nothing calls the function being drawn, so each of its parameters needs a default. A function with a bare parameter cannot be drawn by itself, and the error says which parameter.
- The function being drawn must return a solid. A profile has to go through `extrude` or `revolve` first.

## Verify the renderer

The renderer is `target\debug\slime.exe`. Run `slime.exe --help`.

- Axes convention. +x is right, +y is up, and the default camera stands at 0,0,-5 looking at the origin. The camera never moves to fit the model. A model about 3 units across fills the frame from 5 units away.
- Rendering sub-shapes. `--shape myshape` renders a function with name `myshape`. Use this if you need to exclusively see the part you are working on.
- The text output matters. A good run prints `ok`, the record count, the world box and the parameters. The world box tells you the model's size and where it sits. A failed run prints `Error:` with a line number and writes no picture.

## Start the loop

1. **Look at the reference image**, if there is one. Look at it again every round, not only the first. Decide the one thing that differs most from your last render.
2. **Make one fast edit.** Change one thing: a proportion, a position, one added or removed part. Small edits keep each picture easy to read and each mistake easy to find.
3. **Render** the whole shape or one function, from the camera angle that shows what you changed.
4. **View the result.** Open the PNG and view the result.
5. **Repeat** until the user's round count runs out or the shape matches.
