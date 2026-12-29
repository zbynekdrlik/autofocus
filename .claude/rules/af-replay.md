---
paths:
  - "crates/af-replay/**"
  - "scripts/**"
---

# af-replay: the recordings of real services

- `scripts/recordings.sh` on dev1 plays all clips, each five times (three to six minutes) on a clean, pushed commit and notes the result on its tree, unless the sources changed meanwhile (`git notes`, `refs/notes/recordings`; the GitHub token of this account may not set a commit status). The release job looks for it, so merge only when the head of the pull request has passed. When `main` was changed meanwhile, the tree is another one: merge it into `dev` and play again.
- The clips are in `~/autofocus-clips/` on dev1 (0700). They show people: never into git, GitHub, a log or a public place. `clips/<name>.txt` says who is where, `numbers/<name>.txt` is what the detectors saw, without pictures and prints; `cargo test` plays those in half a second.
- A new clip (its header names the recording and the second it begins at, and the clock time follows from the two): every 4th picture of the recording, `hevc_nvenc -bf 0 -rc constqp -qp 14` (with B pictures the result was another one than with the recording), start it where the person to hold is seen from the front. Then the list, by looking at the pictures, and `af-replay numbers <name>`. After a change of the detectors take the numbers of all clips again.
- `af-replay one <name> --moments` tells the square of every picture. `--recording <file> --from <s> --seconds <s>` plays the original instead.
- One play is luck: `turned-among-singers` was held 6 to 57 %, `hidden-and-back` 33 or 69 %, by when an answer came or how the clip was compressed. So every clip is played several times (`pictures::PLAYS`, `numbers::ANSWERS_MS` and `BEGINS`), with the answers sooner and later and another first picture. The seconds on others are judged by the worst play and by the mean, the percent by the mean and the worst play: one that loses the person completely is not seen in the mean. Answers less than a detection apart may be the same play (270, 330 and 400 ms were).
- The limits (`pictures`, `numbers`: seconds on others in the worst play, in the mean, in one piece, percent held in the mean and in the worst play) are what the last version reached, set anew on 28.12.2026 when the way of judging changed: first what 1.3.0 reaches in this way, and 1.4.0 against that. Never by hand and never from one play. The seconds on others only get stricter; a percent may be lower only within the spread between the plays, when the seconds got better, with the reason in the commit. Anything else needs the owner's yes.
- From a recording of the service to a test: `af-replay trace <answers of GET /api/recording>...` gives one line for each picture with a face: ms, sharpness of the face and of the chest and the size against what is usual within 20 s, and where the lens was. What the real lens did is still in the sharpness, so take stretches where it stood right. `tests/trace.rs` shows how to play it.
