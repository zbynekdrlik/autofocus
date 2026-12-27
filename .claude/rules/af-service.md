---
paths:
  - "crates/af-service/**"
---

# af-service

- The HTTP side follows dcontroller's rig-service contract 2 (`docs/rig-service-contract.md` in zbynekdrlik/dcontroller). Types for the machine and the on/off state come from vstack's `rig-service` crate.
- Nothing saved means off: the lens must never move unasked.
- The camera box has a read-only root. The settings directory needs a writable place from camera-box's install; a change that cannot be saved is refused, not applied.
- `picture_delay_ms` is the time from a command to the picture that shows it, one for each camera (#11). Too short a value makes a search read the sharpness of the place before.
- The operator always wins: a resting lens that is not where autofocus left it was moved by somebody.
- `GET /api/faces` is polled by vcapture for the cameraman's monitor (zbynekdrlik/vstack#119): do not change its shape without telling vstack. `back: true` is there only while the locked square is head and shoulders of somebody turned away. The same for `GET /api/panels`, the pixels of the two side panels (`src/panels.rs`; look at them with `cargo run -p af-service --example panels -- <dir>`). The HFR button arrives as `offSpeed` in the relay's focus-assist answer; every change of it is one press (#5). A Pocket 6K tells nothing about its displays (`unread: ["*"]`): no peaking button there, and no fault. There every press of HFR switches autofocus, and off and on within 2 s is the next person (owner, #11). A press first seen after more than 2 s without the relay never switches off.
- `GET /api/faces?always=true` (shading, #17) finds and gives the faces also while autofocus is off, without reading the lens. A request without it must start nothing, because vcapture asks all the time. An answer to it without `ageMs` means that nobody has looked, always so with a fixed area; the unfollowed faces may be a second older than `ageMs`.
- While autofocus is off and `/api/panels` is being read, the frames are still measured (`meter.rs`), so the frame tap is attached then. The lens is read 15 times a second (only its position tells a passed peak from a turn back), never moved. The picture is about 85 ms older than the position: test such things with `late` in `tests/zoom.rs`.
- The eye looks for bodies (YOLOX-nano) once a second while the face is seen and four times a second without it. `Sight::Back` is the same person turned away, with sharpness and size as if they were the face.
- `src/tally.rs` follows vswitcher (`--vswitcher`, #16): in program the lens hunts less, in preview sooner, and without vswitcher autofocus must work exactly as if this did not exist. In program a clear blur is still repaired, because a sermon can stay on one camera for half an hour. But when a whole search in program measured nothing anywhere, the lens rests at the last sharp place until something measurable is seen, the camera leaves program or the operator asks (#1). The eye still measures the old place of a face for 0.6 s after it was found last, and gets 0 there: in program such pictures teach the guide nothing. An older or unknown message of vswitcher is passed over; its API only grows.
