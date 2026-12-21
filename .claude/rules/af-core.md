---
paths:
  - "crates/af-core/**"
---

# af-core: tuning and measurements

- Compare settings over many noises (`a_walking_subject_stays_sharp` prints the shares with `-- --nocapture`). One noise differs by a few percent, so it picks a winner by luck.
- Measure the three positions in the direction the subject moves. In a fixed order the lens goes away from the subject in half of the cases (86 % instead of 94 % sharp).
- cam5 facts, 20.12.2026, 103 mm: command to picture 65-104 ms, smallest step about 0.0006, sharpness curve half width 0.013, noise of the measure about 1.5 %.
- A picture test on the rig without the tap: receive the box's NDI on dev1, send the focus commands from the box, and compare with the NDI send stamp. Check the picture first: in dev rig mode the box shows a test console, not the camera.
- Read the focus position before a test and set it back in a `finally`.
- `tests/real_walks.rs` replays real faces. Tune there, over all worlds, never on one: a setting that wins as expected may get lost for a minute when the lens is another one.
- The camera drops a command that comes less than about 45 ms after another one, and answers 204.
- The peaking and frame guide buttons can be read (`monitoring/{display}/focusAssist`, `frameGuide`): button 2 is good for marking bad moments during a test.
- The cam5 zoom has play: measure a lens both zooming in and out, with the region on the target only (a light that flashes or a region beside the target gave wrong peaks).
- The cam5 lens (LUMIX G VARIO 100-300 II, see `slates/nextClip` of the camera) ignores focus commands while it is zoomed and up to 2 s after, answers 204, and drifts by itself. A test lens that always obeys hides this (`tests/zoom.rs` has a deaf one).
- `Frame.size` is the size divided by the focal length (distance). How much zooming alone coarsens the detail of a face is not known, so `COARSER` in `lens.rs` is 0. The service logs `sharp face` lines (sharpness, size, zoom) to measure it. Do not guess: 0.75 left the picture blurred after 5 of 108 simulated zooms when the truth was 0.
