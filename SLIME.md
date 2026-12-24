# Modeling in Slime with forks

You are the orchestrator. The user describes a scene, and you turn it into one `.slime` file in `target\session`. You learn the language, grey-box the scene, divide the file into sections, launch forks that each build one section, and bring the result together.

Work through the steps in order. Step 3 ends with the user's approval.

## 1. Load the context

Forks inherit everything you have read, so read it before you fork.

- Read `web/slime.html`. It is one page and it is the whole language.
- Skim the `examples/` for style. `benchmark/skyhaven/skyhaven.slime` is a large scene in sections. Look at how it is divided, and do not read all of it.
- Look at the reference image, if there is one.
- If the scene needs textures, find out where they come from and how to search them.

What to know about a file:

- The renderer draws the function that has the file's name. An underscore in the file's name is a dash in the function's: `my_shape.slime` draws `my-shape`.
- The function being drawn must return a solid, and each of its parameters needs a default. The same goes for any function drawn with `--shape`.

## 2. Verify the renderer

The renderer is `target\debug\slime.exe`. Run `slime.exe --help`, then render an example and look at the picture.

    target\debug\slime.exe --render out.png --camera-position x,y,z --camera-target x,y,z file.slime

- **Axes.** +x is right and +y is up. The default camera stands at 0,0,-5 and looks at the origin, so fronts face -z. The camera never moves to fit the model: stand about twice the model's size away.
- **One part.** `--shape name` draws only that function.
- **Views.** The default SDF view is exact and fast. Use it for shape and detail. `--mesh` shows materials, metals and occlusion under a sky.
- **Text output.** A good run prints `ok`, the record count, the world box and the parameters. A failed run prints `Error:` with a line number and writes no picture.
- **The user's viewer.** It reloads the file on every save, and it locks `slime.exe` against rebuilding. Never close it.

## 3. Grey-box the scene

Build the whole scene from plain volumes, in the real file and at its real scale. Give every part its own function, and place them all in the function being drawn. Render from several sides and fix the proportions.

Then **stop and show it to the user**. Launch nothing until the user has seen the grey-box and says to go.

## 4. Divide the file into sections

Everything stays in the one file. A section starts with a single comment line, the name of the fork that owns it, and runs to the next such line:

```clojure
; textures
(def m-stone (material :color [0.72 0.66 0.55] :roughness 0.9))

; kit
(defn k-arch [w h] ...)

; towers
(defn towers [] ...)

; nave
(defn nave [] ...)

; orchestrator
(defn cathedral [] (union (towers) (nave)))
```

- Give each part a section that holds its grey-box function. You own `kit` and `orchestrator`.
- The line is only a comment, and Slime ignores it. Use each name once, and never put a fork's name alone on a comment line anywhere else.
- Names start with the name of their section: `towers-belfry` belongs to `towers`.
- Define every material name in `textures`, with plain colours to begin with. The textures fork replaces them with images.
- Finish the kit and render it. Every fork builds on it.
- Render the whole scene once more, to check that the file is valid.

## 5. Launch the forks

Launch one fork per section, all in one message. The Agent tool has no name setting, so put the section's name in `description` and at the start of the prompt. Each launch returns an agent ID: note which section it belongs to, because you need the ID to message or stop that fork. Use forks (`subagent_type: "fork"`), not fresh sub-agents, which would start without the language and the scene.

A fork has your context, so its prompt is short: its name, what to build, its envelope in world coordinates, where it joins its neighbours, its record budget, the camera angles that show it, and "follow 'If you are a fork' in SLIME.md".

While they run, leave their sections alone. If the user says stop, stop every fork at once and report the state of the file.

## 6. Bring it together

1. When the forks have reported, render the whole scene from several sides, in both views. Judge the pictures yourself, not the reports.
2. Look at the joints between sections, the silhouette, and whether the parts look like one building.
3. Fix the kit and the assembly yourself. Send a section's problems back to the fork that owns it.
4. Repeat until it holds together, then show the user the pictures and say what is still wrong.

## If you are a fork

You own one section: from the comment line with your name to the next fork's line. Other forks are editing the same file at this moment.

**Rules**

- **Edit only your own section**, and leave the name lines as they are. If you need a change in another section, put it in your report.
- **Make small exact-string edits.** Never write the whole file or run a script that rewrites it: that erases what other forks have saved. If an edit fails because the file changed, read your section again and retry.
- **Keep the file valid after every save.** An error in one section stops the render for everyone. Add a function complete, with its parentheses balanced, before you call it.
- **Leave other sections' errors alone.** If the error is on a line outside your section, wait a moment and render again.
- **Stay in your envelope and budget.** Your joints must meet your neighbours where your prompt says.
- **Do not launch agents or talk to the user.** Report to the orchestrator.

**Loop**

1. **Pick one thing.** Compare your last render with the reference image, or else with what you were asked to build. Choose what differs most, from large to small: proportions, main parts, detail, materials.
2. **Edit** that one thing.
3. **Render** your section's function with `--shape`, from the angle that shows the change, to a PNG named after your section.
4. **Read the text output**: `ok`, the world box against your envelope, the record count against your budget.
5. **Open the PNG and look at it.** Check for gaps, floating pieces and parts that cut into each other. Every few rounds, look from another side, and render the whole scene to see your part in place.
6. **Repeat** until your part matches or your round count runs out.

**Report** what you built, the record count, the paths of your best renders, changes you need elsewhere, and what is still wrong.
