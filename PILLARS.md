# The three pillars of Slime

Slime should be able to make any real-world shape, quickly, from little code. Three numbers say how close it is, and lower is better for all of them.

| Pillar | Unit |
|---|---|
| 1. Correctness | Wrong pixels |
| 2. Essential context | Lines of code |
| 3. Code to screen | Milliseconds |

They are measured on the scenes in `benchmark`. A scene is something we want to make, with a reference to compare with. It goes in whether or not Slime can make it well today.

**To test a new feature,** make the same scene with it and without it. Give both versions equal effort: a fresh agent, the same number of renders, and more than one try. The feature is worth adding if it comes much closer to the reference, or as close with less code or in less time. The other scenes should not get worse. The agent shows the pictures, the code and the numbers, and a person decides.

## 1. Correctness

How far the picture is from the reference. This covers both what Slime cannot express and what it draws wrongly, such as holes and torn surfaces.

- **The best reference is a 3D model.** Render it and the Slime scene from the same cameras, and count the pixels where the outline or the depth differs.
- **With a photo,** light and texture drown out the shape, so pixel counts are only a hint. Let someone who does not know which version is which pick the closer one.
- **For a change that should not alter the picture,** compare with Slime's own picture from before. The goal is zero wrong pixels.

## 2. Essential context

Everything an agent needs to write Slime: the language page, the small examples and the code of the scenes. A feature adds lines to the page and should take more out of the scenes.

- Moving a helper from a scene into Slime does not count as saving it. A builtin has to do what a Slime function cannot, or shorten several unrelated scenes.
- Lines are laid out as usual. Making them longer saves nothing.

On 24 December 2026 the language page has 138 lines, the small examples 291, and the first two scenes 5,462.

## 3. Code to screen

The time to read a file, encode it and draw it. Leave out compiling the shader, and the first frame after it.

- Look at each scene, not only the total, and compare with a fixed baseline. Many small losses add up.
- The number of instructions in the interpreter is not a goal. One more costs about 0.15% of a frame, but adding or removing one can also set off a jump of 16 to 18%, for reasons not yet known. So measure every change to it.

On 24 December 2026, on an RTX 4070, the first two scenes take 350 to 390 ms to read and encode, and 250 to 280 ms to draw at 384 x 384.
