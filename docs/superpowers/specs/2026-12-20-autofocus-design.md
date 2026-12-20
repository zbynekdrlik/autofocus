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

1. **Hold.** The lens stands still and sharpness of the chosen region is watched. Nothing moves while the picture stays sharp, so there is no constant hunting.
2. **Probe.** When sharpness stays clearly below its reference, measure at three positions around the current one. Measured on cam5, sharpness is close to `S0 / (1 + ((x - p) / g)^2)`, so `1/S` is a parabola and three points give the best position `p` directly, with no knowledge of the lens or zoom.
3. **Move** there, at most one bounded step, and probe again until it has settled. While the subject moves, the three positions are measured in the direction of the movement (the other way round the lens leaves the subject first), and the next round aims where the subject will be. If sharpness does not depend on focus (the person turned, a hand covers the face), stay and take the new sharpness as the reference.

Safety: focus never leaves a fixed travel around the position where autofocus was switched on. A focus change made by the operator is respected and becomes the new starting point.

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

## Simulated result

A lens with the delay, curve and noise measured on cam5, and a subject walking +-0.02 of focus, 60 s, 20 different noises. Share of time with at least 70 % of the best sharpness:

| One walk forth and back | With autofocus | Without |
|---|---|---|
| 15 s | 90 % | 27 % |
| 20 s | 94 % | 27 % |
| 30 s | 96 % | 27 % |

This is a simulation. The real test with a person is still to be done.

## Open

- Numbers are from the short end of the zoom. The probe size has to grow or shrink with the zoom.
- The region is fixed at first. Face finding comes after its cost on the N150 is measured.
