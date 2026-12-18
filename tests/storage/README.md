# Two-client storage checks

Build the matching CLI and MCP binaries with `cargo build --locked --release --all-features`. Run `python -IB tests/storage/flow.py target/release` from the repository root. This creates disposable local projects, profiles and archives and removes them on exit. Git and Python 3 must be available. The [CI workflow](../../.github/workflows/ci.yml) runs the sequence on Windows and Ubuntu.

Two clients verify CLI and stdio MCP versions, reject MCP overrides and divergent history, migrate and rebind, write only to the new target, provoke a conflict, reseed from reviewed bytes and compare a fresh restore by SHA-256. After migration the test compares relative CLI and MCP history, checks the peer change and local save receipt, reads an older file and verifies a temporary copy. The SMB run also checks protected content denial. The divergent archive and stale peer are independent fixtures.

## Hosted SMB test

Only run `bash tests/storage/smb.sh` on a disposable Linux runner configured like CI. It needs Docker, sudo, cifs-utils and kernel CIFS support. The runner mounts one private Samba service twice with separate sockets and passes a different mount to each isolated client. The clients have no external network. The script checks the filesystem types and device identities. No host ports are published. Only the test scripts and compiled programs enter the image build context.

After the server restarts, each client writes a probe outside the archives and reads its peer's probe through the existing mount. Only this readiness check retries. The migration must succeed on its first attempt after both sessions recover.

A file size limit interrupts an actual bundle upload. A temporary Git wrapper pauses a retry at independent verification so the test can stop Samba and terminate the writer before activation. After restart the original binding must still be active and ordinary sync blocked. The same confirmation must finish migration. The second client uses the Linux approval helper with a test-only scoped sudo rule inside the container. Noninteractive confirmation must fail before terminal approval succeeds.

The workflow bounds test time and removes test containers, mounts, network, image and temporary files. Treat missing CIFS support as a failure. The runner is disposable in case of abrupt host loss. Do not copy the test sudo rule to an operator machine. Windows UAC, independent Windows hosts, actual NAS behavior and sustained network faults require separate acceptance tests.
