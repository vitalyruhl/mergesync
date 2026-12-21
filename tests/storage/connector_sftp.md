# Local SFTP connector rehearsal

[Storage tests](README.md) · [Encrypted archives](../../docs/workflows/encrypted.md)

Run these checks from the repository root in a trusted, disposable environment. Use Python 3.10 or later and the OpenSSH server executable at `C:\Windows\System32\OpenSSH\sftp-server.exe` on Windows or `/usr/lib/openssh/sftp-server` on Linux. No SSH service or credentials are required. The fixture starts the executable directly over pipes, as in `sftp -D`. It speaks SFTP v3 using the Python standard library. It opens no listener and uses no network endpoint.

## Run the checks

```sh
python -IB tests/storage/connector_sftp.py --test
cargo build --locked --bin mergesync
python -IB tests/storage/connector_sftp.py --cli
```

The first command exercises the worker with synthetic binary data. The CLI test adds Git and Rust as prerequisites and uses the debug binary from `target` or the same trusted `CARGO_TARGET_DIR` as the build. Use a private local temporary directory outside source checkouts. Each run creates and removes its own `mergesync-sftp-*` directories there. After a forced stop, inspect only the affected run's directory for leftovers.

The CLI test compiles a temporary native launcher. It checks the fixed worker script against an embedded copy, uses the current Python interpreter in isolated mode and forwards standard input and output. Every CLI profile gets its own project, `MERGESYNC_HOME`, keys and local mirror. The test provisions each encrypted `mergesync.json` before connecting. The worker accepts only the fixed aliases `backup` and `shared` with matching purposes and flat archive object names. It receives no credentials, key files or project paths.

## What the tests verify

- **Worker protocol.** Fresh processes negotiate capabilities, exchange framed requests and return independent SFTP readbacks. The synthetic bodies have an age header so the fixture can check framing and byte preservation. Only the CLI test generates and verifies real signed, encrypted archives.
- **Publication.** Two writers contend for the same numbered manifest in each area. Each candidate must name the SHA-256 digest of the preceding ciphertext or the initial marker. Only one can create the object with exclusive access. The worker closes it, reads back every byte, then exclusively creates an empty `.complete` file. Readers require both files. This is a private storage convention for the test worker. The sidecars never enter the CLI mirror.
- **Capacity.** The worker counts every directory entry except `.` and `..`, including the marker, interrupted uploads, orphaned sidecars and unrelated files. A new bundle needs four free entries for the bundle, the next manifest and both sidecars. A new manifest needs two. The worker denies a write that falls short before creating any file. Tests race two distinct bundles for the last four entries, publish the manifest and verify inventory, reads and identical retries at the 1,024-entry limit.
- **Interruption and replay.** Killing the server after a partial write leaves the reservation invisible to readers and unavailable for replacement. A retry of an already published object must match the stored bytes. Stale predecessors, digest mismatches, invalid names and crossed purposes fail.
- **Backup.** The writer loses the reply after publishing revision 1. A retry must recover the same encrypted manifest. A separate recovery identity restores revision 1 and pulls revision 2 using its own local mirror populated by independent SFTP reads. The backup connector rejects a pull.
- **Shared work.** Two mutually trusted clients use the connector for sync, restore, push and pull. The second client writes revision 3 back to the first. A fresh server process reads all five backup objects and seven shared objects for SHA-256 comparison with both mirrors.

## Limits

The two directories share one operating-system account. A per-area lock in the local tools directory serializes each write from listing through publication. Contention returns `retryable`. This coordinates only workers sharing that directory on one host. It cannot reserve a specific writer's next revision across requests. Start a fresh disposable archive before capacity runs out. The fixture leaves interrupted reservations blocked and never reclaims space automatically.

The fixture caps bodies at 8 MiB and directory listings at 1,024 entries. This test cannot establish remote host identity, account permissions, SSH authentication, network failure behavior or crash durability. A shared server needs separate validation of concurrency, capacity and safe reclamation.
