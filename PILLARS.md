# The three pillars of Slime

Slime should be able to make any real-world shape, quickly, from little code. Three numbers say how close it is. Higher is better for the first, and lower for the other two.

| Pillar | Unit |
|---|---|
| 1. Correctness | PSNR, in decibels |
| 2. Code to screen | Milliseconds |
| 3. Minimal context | Lines of code |

They are measured on the scenes in `benchmark`, with `cargo run -- --benchmark`. A scene is something we want to make, with a reference to compare with. It goes in whether or not Slime can make it well today.

**To test a new feature,** make the same scene with it and without it. Give both versions equal effort: a fresh agent, the same number of renders, and more than one try. The feature is worth adding if it comes much closer to the reference, or as close with less code or in less time. The other scenes should not get worse. The agent shows the pictures, the code and the numbers, and a person decides.

## 1. Correctness

How far the picture is from the reference. This covers both what Slime cannot express and what it draws wrongly, such as holes and torn surfaces.
Correctness comes first. A change in the language should not change how the benchmarks look, unless it is intended.

- **The reference is typically one photo** of something real. Place the camera to match it.
- **Light and texture drown out the shape in a photo,** so the PSNR is only a hint. Compare it between versions of the same scene, never between scenes. Let someone who does not know which version is which pick the closer one.
- **Sanctum and Skyhaven had no reference,** so Slime's own picture of each stands in for one. It shows what a change altered, not how good the scenes are.
- **For a change that should not alter the picture,** compare with Slime's own picture from before. The goal is an identical one.

## 2. Code to screen

The time that a change to the code takes to appear as a picture in the SDF view: read the file, encode it, send it to the GPU and draw it. The interpreter is warm: leave out compiling the shader, and the first time after it, which also loads the images.

- Look at each scene, not only the total, and compare with a fixed baseline. Many small losses add up.
- Adding an one more instruction to the interpreter costs about 0.15% of a frame, but adding or removing one can also set off a jump of 16 to 18%, for reasons not yet known. So measure every change to it.

On 24 December 2026, on an RTX 4070 and in the debug build, Sanctum takes about 116 ms from code to screen at 384 x 384, and Skyhaven about 195 ms. Runs of the same code differ by up to about 4%, and once by 13%. So run it again before believing a small change.

## 3. Minimal context

Everything an agent needs to write Slime: `web/slime.html` and the contents of `examples`.
The context should be minimal: any change that enlarges the context should be justified by an improvement in Code to screen time or the correctness measure.

- Moving a helper from a scene into Slime does not count as saving it. A builtin has to do what a Slime function cannot, or shorten several unrelated scenes.
- Lines are laid out as usual. Making them longer saves nothing.

On 24 December 2026 the language page has 138 lines, the small examples 292, and the first two scenes 5,462.

