use super::*;
use std::{env, fs, path::PathBuf, thread, time::Instant};

const CONFIG: &str =
    "target=shared\nuser=lab-user\nhost=192.0.2.1\nport=2222\ndirectory=/sub/team\n";
const HEADER: &str = r#"{"version":1,"job":"test1","attempt":1,"target":"shared","purpose":"shared","role":"storage","hook":"transfer","timeout_ms":30000"#;
const INITIAL: &str = "ca580812650894b077cf69e20dca8cdb551ff6e82d572c0460e622f953010f0a";
const FIRST: &str = "0000000000000001.json";
const SECOND: &str = "0000000000000002.json";
const ONE: &[u8] = b"age-encryption.org/v1\none";
const ONE_HASH: &str = "90e568f269e83d37f7f2e9e235cb3df6a96bbd1e31322bbf0c615699f0d39507";
const TWO: &[u8] = b"age-encryption.org/v1\ntwo";
const SERVER: &str = r"C:\Windows\System32\OpenSSH\sftp-server.exe";

struct Lab(PathBuf);
impl Lab {
    fn new(name: &str) -> Self {
        let root = env::temp_dir().join(format!("pilot lab {} {name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("archive")).unwrap();
        fs::write(
            root.join("archive").join(MARKER),
            b"age-encryption.org/v1\nmarker",
        )
        .unwrap();
        Self(root)
    }
    fn run(&self, action: Action) -> Result<Reply> {
        let mut cmd = Command::new(SERVER);
        cmd.current_dir(&self.0)
            .env_clear()
            .env("PROGRAMDATA", &self.0)
            .args(["-p", "open,close,read,write,opendir,readdir"]);
        exchange(cmd, "archive".into(), action, Duration::from_secs(8))
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(env::temp_dir().as_path()));
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn one_bound_endpoint_only() {
    let b = Binding::parse(CONFIG).expect("dedicated binding");
    assert_eq!(
        (&*b.host, b.port, &*b.user, &*b.target, &*b.directory),
        ("192.0.2.1", 2222, "lab-user", "shared", "/sub/team")
    );
    for host in ["archive.invalid", "2001:db8::1"] {
        assert!(
            Binding::parse(&CONFIG.replace("192.0.2.1", host).replace("/sub/team", "/")).is_ok()
        );
    }
    for path in ["/storage", "/lab", "/"] {
        let binding = Binding::parse(&CONFIG.replace("/sub/team", path)).unwrap();
        assert_eq!(binding.directory, path);
    }
    for bad in ["sub", "/../team", "/a/./b", "/a//b", "/a\\b", "/x?", "/x/"] {
        assert!(Binding::parse(&CONFIG.replace("/sub/team", bad)).is_err());
    }
    for bad in [
        "-V",
        "a@b",
        "user://host",
        "[::1]:22",
        "a:222",
        "a b",
        "a..b",
        "127.1",
    ] {
        assert!(Binding::parse(&CONFIG.replace("192.0.2.1", bad)).is_err());
    }
    for bad in ["target=backup\n", "ssh=anything\n", "IdentityFile=x\n"] {
        assert!(Binding::parse(&format!("{CONFIG}{bad}")).is_err());
    }
}

#[test]
fn marker_is_independently_readable_and_cannot_have_a_sidecar() {
    let lab = Lab::new("marker");
    let Reply::Bytes(data) = lab.run(Action::Read(MARKER.into())).unwrap() else {
        panic!()
    };
    assert_eq!(digest(&data).unwrap(), INITIAL);
    fs::write(lab.0.join("archive/mergesync.json.complete"), []).unwrap();
    assert_eq!(lab.run(Action::Inventory), Err(Denied));
}

fn bundle(bytes: &[u8]) -> Action {
    Action::Write {
        name: format!("{}.bundle", digest(bytes).unwrap()),
        data: bytes.to_vec(),
        predecessor: None,
    }
}

fn stage_revisions(lab: &Lab, count: usize) {
    let root = lab.0.join("archive");
    for n in 1..=count {
        let data = [AGE, &n.to_be_bytes()].concat();
        for (name, bytes) in [
            (format!("{n:016}.json"), ONE),
            (format!("{}.bundle", digest(&data).unwrap()), &data[..]),
        ] {
            fs::write(root.join(&name), bytes).unwrap();
            fs::write(root.join(format!("{name}.complete")), []).unwrap();
        }
    }
}

#[test]
fn rollover_before_new_bundle_and_recover_legacy_2049_entries() {
    let lab = Lab::new("rollover");
    stage_revisions(&lab, 510);
    let archive = lab.0.join("archive");
    assert_eq!(lab.run(bundle(ONE)), Ok(Reply::Written));
    assert_eq!(
        lab.run(write("0000000000000511.json", ONE, ONE_HASH)),
        Ok(Reply::Written)
    );
    assert_eq!(fs::read_dir(&archive).unwrap().count(), 2045);
    assert_eq!(lab.run(bundle(TWO)), Err(Denied));
    assert_eq!(fs::read_dir(&archive).unwrap().count(), 2045);
    // Simulate the former writer's final r512 and a competing abandoned upload.
    for name in [
        format!("{}.bundle", digest(TWO).unwrap()),
        "0000000000000512.json".into(),
    ] {
        fs::write(archive.join(&name), TWO).unwrap();
        fs::write(archive.join(format!("{name}.complete")), []).unwrap();
    }
    assert_eq!(fs::read_dir(&archive).unwrap().count(), 2049);
    let Reply::Objects(objects) = lab.run(Action::Inventory).unwrap() else {
        panic!()
    };
    assert_eq!(objects.len(), 1025);
    fs::write(
        archive.join(format!("{}.bundle", "a".repeat(64))),
        b"unfinished",
    )
    .unwrap();
    assert_eq!(lab.run(Action::Inventory), Ok(Reply::Objects(objects)));
    assert_eq!(
        lab.run(Action::Read("0000000000000512.json".into())),
        Ok(Reply::Bytes(TWO.to_vec()))
    );
    assert_eq!(lab.run(bundle(TWO)), Ok(Reply::Written));
    assert_eq!(
        lab.run(write("0000000000000513.json", ONE, &digest(TWO).unwrap())),
        Err(Denied)
    );
}

#[test]
fn unfinished_claims_cost_their_eventual_sidecars_even_in_a_race() {
    let lab = Lab::new("claims");
    let archive = lab.0.join("archive");
    for n in 0..1021 {
        fs::write(archive.join(format!("{n:064x}.bundle")), b"partial").unwrap();
    }
    let results = thread::scope(|s| {
        let a = s.spawn(|| lab.run(bundle(ONE)));
        let b = s.spawn(|| lab.run(bundle(TWO)));
        [a.join().unwrap(), b.join().unwrap()]
    });
    let mut visible = vec![MARKER.to_owned()];
    for (result, bytes) in results.into_iter().zip([ONE, TWO]) {
        match result {
            Ok(Reply::Written) => visible.push(format!("{}.bundle", digest(bytes).unwrap())),
            Err(Denied | Unknown) => {}
            other => panic!("unexpected publication result {other:?}"),
        }
    }
    // Both can be left reserved if neither has room after the competing claim.
    assert!(visible.len() <= 2);
    visible.sort();
    assert_eq!(
        lab.run(bundle(b"age-encryption.org/v1\nanother")),
        Err(Denied)
    );
    assert_eq!(lab.run(Action::Inventory), Ok(Reply::Objects(visible)));
    assert_eq!(
        lab.run(Action::Read(MARKER.into())),
        Ok(Reply::Bytes(b"age-encryption.org/v1\nmarker".to_vec()))
    );
}

#[test]
fn oversized_data_is_denied_before_the_child_can_start() {
    let mut data = vec![0; 64 * 1024 * 1024 + 1];
    data[..AGE.len()].copy_from_slice(AGE);
    let action = Action::Write {
        name: FIRST.into(),
        data,
        predecessor: Some(INITIAL.into()),
    };
    let cmd = Command::new(env::temp_dir().join("no-such-pilot-child.exe"));
    assert_eq!(
        exchange(cmd, "/storage".into(), action, Duration::from_secs(2)),
        Err(Denied)
    );
}

#[test]
fn pinned_ssh_configuration_offline() {
    let lab = Lab::new("pins");
    let b = Binding::parse(CONFIG).unwrap();
    fs::write(lab.0.join("id_ed25519"), "synthetic").unwrap();
    let hosts = lab.0.join("known_hosts");
    let key = "AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let pin = format!("[192.0.2.1]:2222 ssh-ed25519 {key}\n");
    for bad in [
        "".into(),
        pin.replace("2222", "22"),
        pin.replace("[192.0.2.1]:2222", "*"),
        format!("{pin}{pin}"),
        pin.replace("ssh-ed25519", "ssh-rsa"),
    ] {
        fs::write(&hosts, bad).unwrap();
        assert!(b.ssh(&lab.0).is_err());
    }
    fs::write(hosts, pin).unwrap();
    let cmd = b.ssh(&lab.0).unwrap();
    assert_eq!(cmd.get_program(), SSH);
    // -G prints effective options and exits. No login, host lookup or transfer.
    let output = Command::new(SSH)
        .arg("-G")
        .args(cmd.get_args())
        .env_clear()
        .envs(cmd.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))))
        .current_dir(&lab.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let effective = String::from_utf8(output.stdout)
        .unwrap()
        .to_ascii_lowercase();
    for setting in [
        "hostname 192.0.2.1",
        "user lab-user",
        "port 2222",
        "batchmode yes",
        "stricthostkeychecking true",
        "identitiesonly yes",
        "identityagent none",
        "preferredauthentications publickey",
        "hostkeyalgorithms ssh-ed25519",
        "updatehostkeys false",
        "clearallforwardings yes",
    ] {
        assert!(effective.lines().any(|line| line == setting), "{setting}");
    }
    assert_eq!(effective.matches("identityfile ").count(), 1);
    let local = lab
        .0
        .to_str()
        .unwrap()
        .replace('\\', "/")
        .to_ascii_lowercase();
    for (field, file) in [
        ("identityfile", "id_ed25519"),
        ("userknownhostsfile", "known_hosts"),
        ("globalknownhostsfile", "known_hosts"),
    ] {
        let expected = format!("{field} {local}/{file}");
        let actual = effective
            .lines()
            .find(|line| line.starts_with(field))
            .unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn direct_requests_bind_alias_body_and_predecessor() {
    let line = format!(
        r#"{HEADER},"action":"write_new","name":"{FIRST}","sha256":"{ONE_HASH}","predecessor":"{INITIAL}"}}"#
    );
    assert_eq!(digest(ONE).unwrap(), ONE_HASH);
    let (a, t) = parse(&line, ONE.to_vec(), "shared").unwrap();
    assert_eq!(a, write(FIRST, ONE, INITIAL));
    assert_eq!(t, Duration::from_secs(30));
    assert!(parse(&line, TWO.to_vec(), "shared").is_err());
    assert!(parse(&line, ONE.to_vec(), "backup").is_err());
    for wrong in [
        line.replace(FIRST, MARKER),
        line.replace(FIRST, "../escape"),
        line.replace("test1", "bad\\n"),
        line.replace("30000", "0"),
        line.replace("shared", "backup"),
        line.replace("storage", "connection"),
        line.replace("predecessor", "handle"),
        line.replace("predecessor", "sha256"),
    ] {
        assert!(parse(&wrong, ONE.to_vec(), "shared").is_err());
    }
    let valid = format!(r#"{HEADER},"action":"read","name":"{MARKER}"}}"#);
    assert_eq!(
        parse(&valid, vec![], "shared").unwrap().0,
        Action::Read(MARKER.into())
    );
    assert!(parse(&valid, ONE.to_vec(), "shared").is_err());
    assert!(parse(&valid.replace(MARKER, "../secret"), vec![], "shared").is_err());
}

fn write(name: &str, data: &[u8], previous: &str) -> Action {
    Action::Write {
        name: name.into(),
        data: data.into(),
        predecessor: Some(previous.into()),
    }
}

#[test]
fn completed_only_and_reconcile_after_lost_reply() {
    let lab = Lab::new("readback");
    assert_eq!(
        lab.run(Action::Inventory),
        Ok(Reply::Objects(vec![MARKER.into()]))
    );
    assert_eq!(lab.run(write(FIRST, ONE, INITIAL)), Ok(Reply::Written));
    assert_eq!(
        lab.run(Action::Read(FIRST.into())),
        Ok(Reply::Bytes(ONE.to_vec()))
    );
    assert_eq!(lab.run(write(FIRST, ONE, INITIAL)), Ok(Reply::Written));
    assert_eq!(lab.run(write(FIRST, TWO, INITIAL)), Err(Conflict));
    assert_eq!(lab.run(write(SECOND, TWO, INITIAL)), Err(Conflict));
    assert_eq!(lab.run(write(SECOND, TWO, ONE_HASH)), Ok(Reply::Written));
    let body = [AGE, &vec![23; 110_000]].concat();
    let name = format!("{}.bundle", digest(&body).unwrap());
    assert_eq!(
        lab.run(Action::Write {
            name: name.clone(),
            data: body.clone(),
            predecessor: None
        }),
        Ok(Reply::Written)
    );
    assert_eq!(lab.run(Action::Read(name)), Ok(Reply::Bytes(body)));
}

#[test]
fn an_interrupted_writer_keeps_its_reservation() {
    let lab = Lab::new("interrupt");
    let file = lab.0.join("archive").join(FIRST);
    fs::write(&file, b"incomplete").unwrap();
    assert_eq!(
        lab.run(Action::Inventory),
        Ok(Reply::Objects(vec![MARKER.into()]))
    );
    assert_eq!(lab.run(Action::Read(FIRST.into())), Err(Unknown));
    assert_eq!(lab.run(write(FIRST, ONE, INITIAL)), Err(Unknown));
    assert_eq!(lab.run(write(SECOND, TWO, ONE_HASH)), Err(Conflict));
    assert_eq!(fs::read(&file).unwrap(), b"incomplete");
}

#[test]
fn dangling_or_nonempty_commit_flag_blocks_the_archive() {
    let lab = Lab::new("dangling");
    let flag = lab.0.join("archive").join(format!("{FIRST}.complete"));
    fs::write(&flag, []).unwrap();
    assert_eq!(lab.run(Action::Inventory), Err(Unknown));
    fs::write(&flag, b"unexpected").unwrap();
    assert_eq!(lab.run(Action::Inventory), Err(Denied));
}

#[test]
fn one_winner_per_slot() {
    let lab = Lab::new("race");
    thread::scope(|s| {
        let first = s.spawn(|| lab.run(write(FIRST, ONE, INITIAL)));
        let second = s.spawn(|| lab.run(write(FIRST, TWO, INITIAL)));
        let results = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "{results:?}"
        );
        let winner = if results[0].is_ok() { ONE } else { TWO };
        assert_eq!(
            lab.run(Action::Read(FIRST.into())),
            Ok(Reply::Bytes(winner.into()))
        );
    });
}

#[test]
fn bounded_silent_child() {
    let start = Instant::now();
    let lab = Lab::new("timeout");
    let mut cmd = Command::new(SERVER);
    cmd.current_dir(&lab.0)
        .env_clear()
        .env("PROGRAMDATA", &lab.0);
    let result = supervise(cmd, Duration::from_millis(150), |_stdin, mut stdout| {
        let mut data = [0u8; 1];
        stdout.read_exact(&mut data)?;
        Ok(Reply::Written)
    });
    assert_eq!(result, Err(Unavailable));
    assert!(start.elapsed() >= Duration::from_millis(130));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn replies_echo_validated_requests_and_keep_binary_after_lf() {
    let query = format!(r#"{}{}"#, HEADER.replace("transfer", "describe"), "}");
    assert_eq!(parse(&query, vec![], "shared").unwrap().0, Action::Describe);
    let mut bytes = Vec::new();
    respond(&mut bytes, &query, Ok(Reply::Capabilities)).unwrap();
    let header = std::str::from_utf8(&bytes).unwrap();
    assert!(
        header.contains(&query)
            && header.ends_with("}\n")
            && header.contains("\"conditional_publish\"")
    );
    let read = format!(r#"{HEADER},"action":"read","name":"{MARKER}"}}"#);
    let body = [AGE, b"\x00\xff\n"].concat();
    let mut out = Vec::new();
    respond(&mut out, &read, Ok(Reply::Bytes(body.clone()))).unwrap();
    assert_eq!(
        out,
        [
            format!("{{\"request\":{read},\"status\":\"completed\"}}\n").as_bytes(),
            &body
        ]
        .concat()
    );
}
