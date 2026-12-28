//! `scripts/recordings.sh` in a repository of its own, with a player that does nothing but what the test
//! wants to happen while the clips are played.

use std::path::{Path, PathBuf};
use std::process::Command;

fn bash(at: &Path, script: &str) -> (bool, String) {
    let done = Command::new("bash")
        .args(["-euo", "pipefail", "-c", script])
        .current_dir(at)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    let told = [done.stdout, done.stderr].concat();
    (
        done.status.success(),
        String::from_utf8_lossy(&told).into_owned(),
    )
}

/// Play while `meanwhile` happens. Returns whether the script was content, and the first line of the
/// note on the tree that was played.
fn play(name: &str, meanwhile: &str) -> (bool, String) {
    let at = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.join("work/scripts")).unwrap();
    std::fs::create_dir_all(at.join("bin")).unwrap();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/recordings.sh");
    std::fs::copy(script, at.join("work/scripts/recordings.sh")).unwrap();
    let cargo = format!(
        "#!/bin/bash\nmkdir -p target/replay\nprintf '%s\\n' '#!/bin/bash' '{meanwhile}' 'echo played' \
         > target/replay/af-replay\nchmod +x target/replay/af-replay\n"
    );
    std::fs::write(at.join("bin/cargo"), cargo).unwrap();
    let (ok, told) = bash(
        &at,
        "chmod +x bin/cargo; git init -q --bare origin.git; cd work; git init -q -b dev
         git config user.name test; git config user.email test@example.com
         echo target > .gitignore; echo 1 > source; git add .; git commit -qm one
         git remote add origin ../origin.git; git push -q origin dev",
    );
    assert!(ok, "{told}");
    let work = at.join("work");
    let (_, tree) = bash(&work, "git rev-parse 'HEAD^{tree}'");
    let (content, _) = bash(&work, "PATH=\"$PWD/../bin:$PATH\" scripts/recordings.sh");
    let note = format!("git notes --ref recordings show {} | head -1", tree.trim());
    let (noted, note) = bash(&work, &note);
    let note = if noted { note.trim() } else { "" };
    (content, note.to_owned())
}

#[test]
fn a_tree_that_was_played_is_noted() {
    assert_eq!(play("clean", ":"), (true, "passed".to_owned()));
    assert_eq!(play("broken", "exit 1"), (false, "failed".to_owned()));
}

/// Fifth review of #31: only the start was checked, and the note may have been for other sources.
#[test]
fn nothing_is_noted_when_the_sources_changed_meanwhile() {
    let commit = "echo 2 > source; git commit -qam two";
    for (name, meanwhile) in [("edited", "echo 2 > source"), ("committed", commit)] {
        assert_eq!(play(name, meanwhile), (false, String::new()), "{name}");
    }
}
