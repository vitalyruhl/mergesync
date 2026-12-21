//! Opt-in test. Point MERGESYNC_TEST_DIRECTORY at a trusted, disposable
//! parent directory. Only a new, private temporary subdirectory is used.
use mergesync::sync::{self, Action, Client};
use std::{env, fs, path::Path, sync::Barrier, thread};

fn race(parent: &Path) {
    let target = tempfile::Builder::new()
        .prefix("mergesync-race-")
        .tempdir_in(parent)
        .unwrap();
    let work = tempfile::tempdir().unwrap();
    let a = work.path().join("a");
    let b = work.path().join("b");
    let state_a = work.path().join("state-a");
    let state_b = work.path().join("state-b");
    for (project, state) in [(&a, &state_a), (&b, &state_b)] {
        fs::create_dir_all(project.join("notes")).unwrap();
        fs::create_dir(state).unwrap();
        fs::write(project.join(".syncignore"), "*.tmp\n").unwrap();
    }
    sync::init(target.path(), "race").unwrap();
    let left = Client {
        encryption: None,
        signing: None,
        id: "race",
        project: &a,
        state: &state_a,
        target: target.path(),
        roots: vec!["notes"],
        rules: None,
        nested_ignore: false,
    };
    let right = Client {
        project: &b,
        state: &state_b,
        roots: vec!["notes"],
        ..left
    };
    fs::write(a.join("notes/base"), "seed").unwrap();
    left.execute(Action::Sync).unwrap();
    right.execute(Action::Restore(None)).unwrap();
    let gate = Barrier::new(2);
    for round in 1..=3 {
        for (dir, name) in [(&a, "left"), (&b, "right")] {
            fs::write(dir.join("notes").join(name), round.to_string()).unwrap();
        }
        let write = |c: &Client| {
            gate.wait();
            c.execute(Action::Sync)
        };
        let (x, y) = thread::scope(|s| {
            let worker = s.spawn(|| write(&left));
            let other = write(&right);
            (worker.join().unwrap(), other)
        });
        for (label, r) in [("A", x), ("B", y)] {
            if let Err(e) = r {
                panic!("concurrent writer {label}, round {round}: {e:?}")
            }
        }
        for client in [&left, &right] {
            let result = client.execute(Action::Sync).unwrap();
            assert_eq!(result.revision, Some(1 + round * 2));
            assert_eq!(result.pending, 0);
            for name in ["left", "right"] {
                assert_eq!(
                    fs::read_to_string(client.project.join("notes").join(name)).unwrap(),
                    round.to_string()
                );
            }
        }
    }
    target.close().unwrap();
}

#[test]
#[ignore = "requires an explicitly designated disposable file target"]
fn shared_directory_concurrent_publication() {
    let path = env::var_os("MERGESYNC_TEST_DIRECTORY").expect("Set MERGESYNC_TEST_DIRECTORY");
    let dir = Path::new(&path);
    assert!(dir.is_absolute() && dir.is_dir() && dir.parent().is_some());
    race(dir);
}

#[test]
#[ignore = "requires an explicitly designated disposable file target"]
fn shared_directory_preserves_first_claim() {
    use std::io::Write;
    let parent = env::var_os("MERGESYNC_TEST_DIRECTORY").expect("Set MERGESYNC_TEST_DIRECTORY");
    let dir = Path::new(&parent);
    assert!(dir.is_absolute() && dir.is_dir() && dir.parent().is_some());
    let target = tempfile::Builder::new()
        .prefix("mergesync-claim-")
        .tempdir_in(dir)
        .unwrap();
    let path = target.path().join("slot.json");
    fs::write(&path, b"first").unwrap();
    let mut second = tempfile::NamedTempFile::new_in(target.path()).unwrap();
    second.write_all(b"second").unwrap();
    let rejected = second
        .persist_noclobber(&path)
        .expect_err("storage must not replace the first claim");
    eprintln!("No-replace collision on this target: {:?}", rejected.error);
    assert_eq!(fs::read(path).unwrap(), b"first");
    drop(rejected);
    target.close().unwrap();
}
