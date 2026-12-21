---
paths:
  - "crates/af-service/**"
---

# af-service

- The HTTP side follows dcontroller's rig-service contract 2 (`docs/rig-service-contract.md` in zbynekdrlik/dcontroller). Types for the machine and the on/off state come from vstack's `rig-service` crate.
- Nothing saved means off: the lens must never move unasked.
- The camera box has a read-only root. The settings directory needs a writable place from camera-box's install; a change that cannot be saved is refused, not applied.
- The operator always wins: a resting lens that is not where autofocus left it was moved by somebody.
- `GET /api/faces` is polled by vcapture for the cameraman's monitor (zbynekdrlik/vstack#119): do not change its shape without telling vstack. The HFR button arrives as `offSpeed` in the relay's focus-assist answer; every change of it is one press (#5).
