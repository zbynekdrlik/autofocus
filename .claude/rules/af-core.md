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
- Facts of the test of 22.12.2026 (cam5, one person): in focus the sharpness does not depend on the size of the face nor on the zoom; completely blurred it is 0 to 1, faces and bodies are still found then; a face of size 1.3 (pixels per mm) is sharp at the still-target curve minus 0.0074, and coming closer the focus changes less and less (`by_size`). The simulated lenses in the tests have these facts: change them only with a new measurement.
- Without the noise estimate total blur passes for sharp: never compare raw gradients.
- The recording and the logs of that test are in `~/.claude/work-products/autofocus-2026-12-22/` on dev1 (a person: never into the repository).
- The width of the sharp range depends on the aperture: half width at 150 mm 0.013 to 0.023 on 20.12.2026, 0.009 on 22.12.2026. A search must not assume it: the guide learns it from the three places around a peak (`Scan::peak`, 1/sharpness is a parabola).
- Lenses: the numbers of each are in `lens.rs`, chosen by the setting `lens`. The Canon EF 24-105 f/4L IS II (cam3) shifts its focus scale by up to 0.04 when it is sent to an end (0.0 or 1.0): a position in numbers is good only until then. Before measuring it touch 1.0, and never send it to 0.0. How its focus goes with the size of a face is only estimated (#11). Behind the reducer of cam2 the sharp place is at the end 1.0 or beyond it from 45 mm down: the panel shows 100 % for as sharp as it gets there, and the owner leaves the reducer as it is (#22).
- The Pocket 6K (software 8.6) answers a focus command after 5 ms with the commanded position, not with where the glass is, and tells no lens name.
- What may move the lens is one set of rules (#1, 27.12.2026, agreed with the owner): a picture that shows nothing (`Reading::Nothing`) is neither sharp nor blurred, and only the operator gives the permission for a whole search (`Asked`). A new situation goes into `crates/af-service/tests/situations.rs` first, and all of them have to pass: no exception for one state or one mark. The permission ends when it is used, when the person is seen sharp, with a break of the relay of more than 3 s and after 20 s.
- A resting lens cannot tell less light from less focus, and a test move during a fade explains the light by the move. So test moves, following the estimate and small searches are tries with an end and growing pauses (`Tried`), which count only while the person stands (the size is averaged for that: its noise alone looks like walking, and at 280 mm it still does). Without any test move a picture 0.7 to 1.2 widths soft stays soft. Tune it with `tests/real_walks.rs` too: two versions that were good in every situation blurred the recorded walks.
- The held person is known by the face (`memory.rs`, `target.rs`, #1 27.12.2026). Being "them" is a claim: a look of 0.50 or more proves it, a jump, a gap or somebody beside opens it, a look below 0.30 ends it (with somebody beside of any quality, alone only a sharp one, turned far two). A blurred or dark look says nothing when alone. After that nobody is held and the lens rests until a look proves them. The body ends where it can be somebody else's.
- Limits measured on 27.12.2026: nobody else reached 0.50 in 140,981 comparisons, a new look is kept from 0.60. The memory may begin with a look that is only turned (nose up to 0.6 eye distances aside), never with a blurred or cut one: blurred faces resemble each other up to 0.93, and such a memory took anybody.
- Judge every change of who is held with the list of who is where, `~/.claude/work-products/autofocus-2026-12-27/truth/` on dev1 (`measure.py`; made by looking at the pictures), over all parts. Counting only faces that the recogniser knows hid two thirds of the mistakes. It costs held time: cam5 10:37 went from 18.5 s on others and 83 % held to 6 s and 60 %.
- A resting lens is not left where the picture is never sharp for 8 s (`NEVER_SHARP_MS`). After a picture without a reading `now_seen` jumps, so compare the reading itself there.
- Sideways a body gets narrower and stays as high. Only both smaller together is farther away.
- The size of the followed face has to be smoothed on every way into `Target`: with raw detections the lens swings back 18 times a minute on the recorded walks instead of 3, and moves 30 times a minute in front of somebody who stands still.
