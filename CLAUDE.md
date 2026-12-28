# autofocus

Switchable autofocus for the long-lens camera during the sermon. Rust, runs on the camera box (N100/N150). Design: `docs/superpowers/specs/2026-12-20-autofocus-design.md`. Work: issue #1.

<!-- airuleset:tray=n/a headless service on a camera box -->

## Limits that apply to every change

- Capture comes first: autofocus may never cost the box captured frames. CPU, core and memory limits: zbynekdrlik/vstack#114.
- The shading relay is the only program that talks to the camera (zbynekdrlik/shading#74). Frames come from vcapture's tap (vstack#114).
- camera-box installs the service on the boxes.

## Commands

    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked
    (cd crates/af-ui && trunk build --release --locked)
    cargo build -p af-service --features ui --example simulated
    (cd crates/af-ui/e2e && npm ci && npx playwright test)
    scripts/recordings.sh    # dev1 only, on the pushed head of a pull request: without it no release

## Playbook router

- tuning and rig measurements → `.claude/rules/af-core.md` (auto-loads on `crates/af-core/**`)
- service, HTTP, settings → `.claude/rules/af-service.md` (auto-loads on `crates/af-service/**`)
- recordings of real services as tests → `.claude/rules/af-replay.md` (auto-loads on `crates/af-replay/**`)
