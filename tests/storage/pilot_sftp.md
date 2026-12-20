# Windows SFTP pilot

This standalone [connector v1](../../docs/connectors.md#provider-interface-v1) worker is for authorized, isolated tests with synthetic signed encrypted archives. Each request starts one Windows OpenSSH SFTP subsystem over an existing route. `describe` checks the local binding without logging in. There is no interactive login, installer, listener or background queue.

## Build and check offline

From the repository root, set `$out` to an existing private absolute directory outside any checkout, mirror or client state. Use Windows 10 or later with Rust 2024 support. The tests need local OpenSSH `ssh.exe` and `sftp-server.exe`. They use [`ssh -G`](https://man.openbsd.org/ssh) and a disposable stdio server with no network endpoint. SHA-256 uses [Windows CNG](https://learn.microsoft.com/en-us/windows/win32/api/bcrypt/nf-bcrypt-bcrypthash).

```powershell
rustc --edition 2024 --test tests/storage/pilot_sftp.rs -o "$out/pilot_sftp_tests.exe"
& "$out/pilot_sftp_tests.exe"
rustc --edition 2024 -D warnings -O tests/storage/pilot_sftp.rs -o "$out/pilot_sftp.exe"
Get-FileHash -Algorithm SHA256 -LiteralPath "$out/pilot_sftp.exe"
```

## Bind one destination

Use a separate private, access-controlled directory and identity for each binding. Put the verified executable beside `id_ed25519`, `known_hosts` and `pilot.conf` on a local drive. Avoid links, junctions and paths containing `%` or `$`. MergeSync pins the executable. Protect the other files separately. The identity must work without prompts or an agent.

Replace the example values in this five-line ASCII configuration. Use no BOM, extra fields or comments. The host can be a DNS name, IPv4 address or bare IPv6 address. The directory is absolute inside the account's chroot, including `/` when appropriate.

```ini
target=shared
user=lab-user
host=archive.example.invalid
port=2222
directory=/storage
```

Verify the server's Ed25519 host key through an independent channel. The entire `known_hosts` file is one line, `[archive.example.invalid]:2222 ssh-ed25519 BASE64`, with the actual key and endpoint. Use just the host in the first field for port 22. The worker uses [strict host checking](https://man.openbsd.org/ssh_config), a fixed `C:\Windows\System32\OpenSSH\ssh.exe` and only the configured identity.

Use `connector set shared direct EXE 30000` for the shared binding. A separate backup binding needs `target=backup` and `connector set backup direct EXE 30000 backup`. Substitute the absolute executable path. Use the [encrypted setup](../../docs/workflows/encrypted.md) and provision the exact encrypted `mergesync.json` independently in the fresh dedicated directory. Compare its SHA-256 with the local mirror before starting. The marker has no sidecar.

## Optional one-time marker bootstrap

The [operator utility](pilot_sftp_bootstrap.rs) is a separate build for an explicitly authorized bootstrap area. Keep it outside the product package and connector registration. Use a fresh build directory. The ordinary worker has no marker upload command.

```powershell
rustc --edition 2024 --cfg pilot_bootstrap --test tests/storage/pilot_sftp.rs -o "$out/bootstrap_tests.exe"
& "$out/bootstrap_tests.exe"
rustc --edition 2024 --cfg pilot_bootstrap -D warnings -O tests/storage/pilot_sftp.rs -o "$out/pilot_sftp_bootstrap.exe"
Get-FileHash -Algorithm SHA256 -LiteralPath "$out/pilot_sftp_bootstrap.exe"
```

Place the approved utility beside the same private binding files. Accepted `directory` values are `/lab`, `/storage` and `/bootstrap`. The only upload destination is **`/bootstrap/mergesync.json`**. The account must have a dedicated bootstrap directory and permission for SFTP LSTAT, exclusive create, write, close and read.

Run `pilot_sftp_bootstrap.exe ABSOLUTE_MARKER_PATH LOWERCASE_SHA256 DECIMAL_BYTE_LENGTH` once with independently verified expected values. Supply a regular single-link file on a local fixed or RAM drive. The utility checks the binary age envelope, length and SHA-256 before connecting. It has no decryption key. It requests mode `0400` on exclusive creation, checks the remote file type and length, and compares all bytes on the same connection. It never replaces an existing marker, creates a sidecar, retries or promotes the file into the archive.

Exit 0 (`VERIFIED`) confirms readback. Exit 2 (`REFUSED`) indicates a failed local check. Exit 1 (`UNCONFIRMED`), a 30-second transfer timeout or any interruption requires independent inspection. An upload may have succeeded. Preserve the existing file until its status is known. The operator must independently verify and authorize any subsequent archive provisioning.

## Publication and recovery

The worker requests mode `0640` for new files. Verify directory permissions, group inheritance and umask for each participating account. Only archive objects and empty `.complete` sidecars belong here. The worker checks the preceding ciphertext digest, creates each new object exclusively, closes and rereads it, then exclusively creates the sidecar. Unfinished objects stay reserved and invisible. A lost reply requires fresh readback and reconciliation. Never take over an uncertain reservation. Verify recovery through an independent reader and trusted signing checkpoint.

## Capacity and rollover

Use the existing dedicated directory, for example `/storage` or `/lab`. The worker creates no directories. It checks the 4 KiB request header and 64 MiB ciphertext limit before starting SSH. The encrypted object size includes encryption overhead.

Plan a fresh, separately verified archive **before revision 500**, earlier if there are abandoned uploads or storage quotas. One marker and two files per object allow 511 ordinary revisions within the 2,048-entry write budget. Unfinished objects count at their full eventual cost. The worker reserves room for the manifest when admitting a bundle and rechecks after claiming an object. Contention can leave hidden reservations. Pause writers on denial or an unknown outcome, keep the old archive and queue, and verify independent recovery before any rollover.

Recovery can still list up to 2,048 completed objects plus the marker, including a legacy 512-revision archive. The worker bounds and reaps its SSH child on a normal timeout. Offline tests cannot establish server access controls, resistance to other writers modifying files, abrupt host failure behavior or safe reclamation.
