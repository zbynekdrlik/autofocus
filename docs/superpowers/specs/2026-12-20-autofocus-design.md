# Autofocus for the long-lens sermon camera: design

Decided by the owner on 20.12.2026 (#1): runs on the camera box (N100/N150), in Rust, can be switched on and off. strih-snv is only a fallback, for finding the face.

## Goal

Keep the preacher sharp while they move a little towards and away from the camera. The picture must look better than with nobody touching the focus, and the correction must not draw attention.

Not a goal: changing focus between people, following somebody across the stage, controlling exposure.

## Parts

    grabber -> vcapture -> frame tap (vstack#114) -> autofocus -> shading relay (shading#74) -> camera

- `af-core`: sharpness, peak search, controller. No input or output, so it is tested with recorded data and a simulated lens.
- `af-service`: axum service on the box. Reads the tap, sends focus through the relay, and follows dcontroller's rig-service contract 2 (status, settings, on/off). It starts switched off. Web control follows the house stack.
  - While the lens rests, its position is read once a second. If it is not where autofocus left it, the operator moved it, and autofocus goes on from there.
  - If the relay, the camera or the frames fail, autofocus stops moving the lens, says so in the status, and starts again from the lens's real position.

## How it decides

The first version rested, searched with three positions when sharpness dropped, and rested again. The tests with a person on 20.12.2026 showed that this is too slow and too busy. Since then (`af-core/src/guide.rs`):

1. **The face gives the region.** It is found about four times a second. Whose face it is, tells the face itself (last section).
2. **The size of the face gives the distance.** Measured on cam5: the sharp position moves by -0.095 when the face gets twice as big. The focus follows without a search.
3. **The rest is estimated.** For each possible offset the last two seconds are asked how well it explains the sharpness that was seen at the lens positions that were taken. The moves that follow the person are the measurement. Only when they do not tell enough, the lens makes small test moves.
4. **Lost for a second:** the positions around the last sharp one are tried, nearest first, until one is sharp.

5. **Calm before sharp to the last percent** (owner, 20.12.2026: the focus pulsed): turning round has to be worth 0.45 half widths, going on the same way only 0.2. A person who stands still sees about 6 moves a minute instead of 97.
6. **No face and the place is blurred:** after 4 seconds (1.5 in preview) the lens goes back once to the last sharp position and rests there. Only when the operator has asked (switched on, HFR) it looks at the usual positions of the last quarter of an hour and the ones beside, once. If the place is sharp (a person who turned round), it rests. The same holds for a face that shows nothing to measure (#1, 27.12.2026).

7. **Zooming:** the lens is not parfocal, and its zoom has play: the same focal length needs a focus up to 0.012 farther when it was reached by zooming out (measured on 20.12.2026, `af-core/src/lens.rs`). While the zoom moves, the person counts as standing still and the focus follows the curve of that direction. Afterwards the estimator finds the rest. The sharp range gets narrower with the 1.8th power of the focal length, so all steps and limits scale with it.

   **The lens is deaf while it is zoomed** (LUMIX 100-300 II, measured on 20.12.2026): it ignores focus commands without an error until 0.5-2 s after the zoom rests, and moves its focus by itself, by up to 0.045. So a zoom on air cannot stay sharp all the way with this lens. Autofocus sends the position from the curve until it is taken, and does not take that movement for the operator's hand.

Sharpness is fine detail in percent of coarse detail, so that a turned head and the light cancel out, and it is compared between near and far faces as `sharpness * size^1.5`.

Without the face size (a fixed area, or no focal length from the relay) the first version still steers (`controller.rs`).

Safety: focus never leaves a fixed travel around the position where autofocus was switched on. A focus change made by the operator is respected and becomes the new starting point. Without a face the lens rests.

## Approaches

- **Hold and probe (chosen):** visible movement only when needed.
- Constant small wobble: reacts sooner, but the lens never rests and it may be visible.
- The camera's own `doAutoFocus`: one shot over the camera's own decision; hunts visibly and cannot be bounded. Not tried.
- Everything on strih-snv: about 150 ms more delay per measurement.

## Existing software (searched on 20.12.2026)

No project was found that drives a Blackmagic lens from an HDMI picture; the GitHub hits for "autofocus" are small demos or other topics. The professional reference is the autofocus of libcamera for Raspberry Pi (`src/ipa/rpi/controller/rpi/af.cpp`), whose contrast part was read:

| libcamera | Here |
|---|---|
| Parabola through three measurements | Same, on `1/S`, which fits the cam5 data |
| Waits between a lens step and its measurement | Same, from the measured delay |
| A change of brightness or colour is a scene change: wait until it is steady, then scan | Taken over for brightness: an iris or ISO change by shading never looks like lost focus |
| Reports "failed" when the final contrast is poor | To do, with the status of the service |
| Limits the speed of the lens | Bounded step now; a smooth move to do if jumps are visible on air |
| Scans the whole range, starts from a 25 % loss | Not taken: a visible sweep is not acceptable on air, so a small search starts from an 8 % loss |
| Phase detection | Not possible from an HDMI picture |

The code is ours, written from the idea; nothing was copied.

## Result on the recorded walks

`af-core/tests/real_walks.rs` replays the faces of three real walks (9 minutes). The first version gives there what it gave on cam5 (about 177 moves a minute, searching 55 % of the time), so the replay can be trusted for comparisons. Share of time with at least 70 % of the best sharpness:

| | Sharp | Longest blur | Moves a minute |
|---|---|---|---|
| first version with the face size | 85 % | about 1.5 s | 177 |
| now | 92 % | 1 s | 28 |
| now, with wrong assumptions about lens, face or delay | 82-98 % | 2 s | 21-38 |

Not yet tried on a camera.

## Open

- Other lenses: the zoom curves and widths in `af-core/src/lens.rs` are those of the cam5 lens.
- Follow a person from behind and from the side, not only a face.
- Nothing of the new estimator was tried on a camera yet.
- A person who walks far at 290 mm: the sharp range is about three times narrower than at 150 mm, and the replay keeps them sharp only a bit more than half of the time. Standing is fine (96 %).

## Picking the face (#5)

The cameraman sees the found faces on the monitor (vcapture draws them from `GET /api/faces`) and goes on to the next one, from left to right, with the camera's HFR button. A Pocket 6K does not tell its peaking: there HFR off means autofocus off, whatever the web page has switched, HFR going on switches it on (since 1.6.1), and off and on within 2 s goes on to the next person (#11). The relay tells the button's state, autofocus counts its changes. Only the operator changes the person: somebody who is lost is waited for, and taken again only when the face is known (see the last section). When the person has left for good, the lens rests until HFR or until autofocus is switched off and on (since 1.1.0; before, anybody was taken after 3 s). The next person's head may have another size, so at a long zoom it takes up to about 4 s until they are sharp.

## Turned away, and where the lens may look (v0.8.0)

The test at the camera on 22.12.2026 showed three faults: total blur passed for sharp, a person who had been near the camera made every other picture look blurred, and without a face the lens jumped to and fro.

- **Sharpness** takes away the noise that is measured in the picture itself, and total blur is 0.
- **The size of the face tells where the focus can be.** The lens looks only within 0.045 of the place where faces of that size were sharp (0.06 before the first one).
- **A person detector ties the body to the face.** Nobody has to know who the preacher is: while the face is seen the body is his, and turned away it is followed by place, size and brightness. Others who are turned away are never chosen, because they had no face that was followed. When two bodies cannot be told apart, or the body is lost, the lens holds.
- Turned away, the lens goes with the size of the body and does not test. Only 2 s of blur start a search, and each one in vain doubles the time to the next.

## Knowing the held person by the face (27.12.2026, #1)

At the service of 27.12.2026 the lens went over to other people: place, height and size could not tell them from the speaker. Since then:

- Whoever is held is looked at closely (SFace, 128 numbers for a face), and up to 20 different looks are remembered, only in memory and only while autofocus is on.
- A face that goes on without a gap is the same person. After a gap, a jump, or when two faces could be it, it has to be known by the face again. Until then nobody is followed and the lens rests.
- A face is known, unknown or somebody else's. Unknown is not somebody else: a profile, a blur or the dark hide who it is.
- With somebody beside, the held person has to be proven by a look: within 2 s after somebody came when a gap or a jump is open, otherwise every 5 s. Else nobody is held.
- Nobody is held and one blurred face, not unlike them, is where they were: the lens goes once to where a face of that size is sharp, for 2.5 s, so that a look can tell. Without an answer it goes back, and there is no second try until they are known again. This is no search, so it is allowed on air.
- Only the operator changes the person: HFR, or off and on. The new one is remembered from then on.
- Where the lens was sure of a sharp face, it makes no test move while a face there is still as sharp.
