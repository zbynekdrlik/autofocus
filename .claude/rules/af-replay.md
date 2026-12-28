---
paths:
  - "crates/af-replay/**"
  - "scripts/**"
---

# af-replay: the recordings of real services

- `scripts/recordings.sh` on dev1 plays all clips (about a minute and a half) on a clean, pushed commit and notes the result on its tree (`git notes`, `refs/notes/recordings`; the GitHub token of this account may not set a commit status). The release job looks for it, so merge only when the head of the pull request has passed. When `main` was changed meanwhile, the tree is another one: merge it into `dev` and play again.
- The clips are in `~/autofocus-clips/` on dev1 (0700). They show people: never into git, GitHub, a log or a public place. `clips/<name>.txt` says who is where, `numbers/<name>.txt` is what the detectors saw, without pictures and prints; `cargo test` plays those in half a second.
- A new clip (its header names the recording and the second it begins at, and the clock time follows from the two): every 4th picture of the recording, `hevc_nvenc -bf 0 -rc constqp -qp 14` (with B pictures the result was another one than with the recording), start it where the person to hold is seen from the front. Then the list, by looking at the pictures, and `af-replay numbers <name>`. After a change of the detectors take the numbers of all clips again.
- `af-replay one <name> --moments` tells the square of every picture. `--recording <file> --from <s> --seconds <s>` plays the original instead.
- The seconds on others are steady. The percent held are not: the same clip compressed a little differently gave 33 % and 69 % (`hidden-and-back`), because it is luck whether the person is known before they are hidden. The same pictures always give the same result. So when only a percent gets worse, look at all clips together before believing it.
- The limits are what 1.1.1 reached. They may only get stricter; a looser one needs the owner's yes and its reason in the list.
