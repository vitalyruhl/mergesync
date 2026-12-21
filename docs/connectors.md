# Local connection and transfer providers

[Encrypted archives](workflows/encrypted.md) · [Settings](settings.md) · [Verification](build.md#verification)

**Experimental in `1.0.0` (CLI only).** An ordinary profile can run an explicitly approved local program to obtain a connection, transfer encrypted objects, or both. Without a connector the built-in file workflow starts immediately. MergeSync installs no helper, listener or background service. Use disposable profiles and synthetic data for evaluation.

## Choose a route

| Route | Connection | Storage |
| --- | --- | --- |
| Existing file workflow | No setup | MergeSync accesses the configured directory directly |
| Login before file access | Wait for the assigned helper | MergeSync accesses the configured directory in its own logon context |
| Transfer over an available route | `direct` | A provider exchanges opaque objects with a separate archive |
| Managed route and transfer | Wait for the assigned helper | The storage provider receives that operation's usage handle |

Use an ordinary profile with a configured remote. Protected profiles cannot register connectors. Keep the executable, its dependencies and its configuration under trusted local control. Supply an absolute native executable path outside the project, profile, client state, archive and other checkouts. Windows requires a local fixed or RAM drive and an `.exe`. Linux requires an executable ELF file. Use a regular file of up to 64 MiB with one link. Avoid symbolic links and junctions throughout the path.

Choose **one** of these example registrations. Replace the uppercase placeholders with absolute paths. The alias identifies a fixed destination configured independently in the provider. The timeout is per provider call and accepts 1–120000 milliseconds.

```sh
mergesync connector set office "LOGIN_EXE" none 30000
mergesync connector set private direct "TRANSFER_EXE" 30000 backup
mergesync connector set team "LOGIN_EXE" "TRANSFER_EXE" 30000
```

For example, a login helper can request an interactive SMB sign-in through the operating system. Reuse an existing connection when appropriate. Keep passwords, endpoint addresses, host keys, VPN rules and connection ownership in the provider. Its readiness response permits MergeSync to check the configured archive from the calling account. A connection visible only to the helper can still fail that check.

Registration records local paths and SHA-256 pins without starting a program. MergeSync checks the executable again before every call. It starts the program in its own directory, clears inherited environment variables, passes no arguments, ignores standard error and uses private pipes for data. The provider runs with the caller's OS permissions. A pin identifies the executable bytes only. Secure the containing directory, loaded libraries and provider configuration separately. Avoid credentials and sensitive identifiers in aliases and usage handles.

### Prepare a delegated archive

For a transfer provider, the profile's file target becomes a dedicated **local mirror**. Follow the [signed encrypted setup](workflows/encrypted.md) through `remote add`. Use a separate target and profile for each per-device backup and each collaborative archive. Provision the exact encrypted `mergesync.json` in the corresponding provider area before the first run. For an existing archive, provision its complete verified history in both places. Preserve the original ciphertext and the independently verified signing checkpoint. Re-encrypting the same marker changes its bytes.

The default purpose is `shared`. Add the trailing `backup` word for a per-device writer. A backup permits status, sync and push. It rejects incoming operations and unexpected peer revisions. An independent recovery client needs its own approved access, recipients, signing checkpoint and verified readback of that backup. Never share keys, queues or destination directories between private backups and collaborative work.

## Run and inspect

```sh
mergesync connector status --json
mergesync connector run status --json
mergesync connector run signing-status --json
mergesync connector run sync --json
```

`connector status` reads local settings only. It reports the alias, purpose, readiness mode, transfer setting, timeout and outstanding cleanup. `connector run status` invokes the providers and can stage verified encrypted objects in the mirror. It leaves working files and pending snapshots alone.

Use `connector run signing-status` for the verified archive checkpoint on a shared or backup profile. It uses the same read-only provider request as `status` and verifies the history before returning the signing report. Check the mode, archive ID and authorized publishers before saving the revision and head independently. This is the archive's tip. A device may still need to pull newer revisions. A failed operation supplies no usable checkpoint.

Only `connector run` starts a provider. Ordinary storage commands and MCP cannot activate the connector or fall back to direct storage. The existing `diff` command remains available locally. `connector run push` has the same archive behavior as `connector run sync`. Neither command pushes product Git. For shared profiles the following operations are also available, subject to the ordinary restore, local change and conflict checks.

```sh
mergesync connector run pull
mergesync connector run restore
mergesync connector run resolve --reviewed COMMIT
```

Sync and push capture changes in the private journal before a login can block. An unchanged retry preserves the pending snapshot. A newer edit queues a separate snapshot. Only one connector command can own a profile session. While a helper waits for login, MergeSync leaves the ordinary client lock free. Changed inputs or a changed profile stop the operation. The next explicit run can deliver pending snapshots in order.

The connector fetches the complete remote history into private temporary storage. It checks the marker, object names, ciphertext digests, signatures, selection, permissions and local checkpoint before adding verified objects to the mirror. Publication sends an encrypted bundle first. Only the next unused numbered manifest can commit that revision. MergeSync checks the bundle before and after the commit, the stored manifest and the remote head before confirming the journal. Orphaned bundles can remain after interrupted writes.

### Review a shared conflict

When two participants edit the same line, a sync can return `CONFLICT`. Keep both working copies. Run `mergesync connector run status --json` and record the `conflict` commit. Compare both participants' versions through an authorized channel. Check the entire selected snapshot, including independent edits and deletions. A commit identifier alone does not establish that the contents were reviewed.

After agreeing on the result, prepare it in the local working files. Substitute the reviewed commit for `COMMIT` in the resolve command above. If the archive has advanced, stop and review the new version before retrying. The other participant can then pull and verify the agreed text. Check that the revision, selected files and queue agree on both clients. Backups have no shared resolution operation.

### Failure and recovery

For a shared unsigned plaintext archive with a connection helper, a peer can restart the archive while you have pending work. Pause writers and back up your files, profile and state. Run `mergesync connector run status --json` and review the revision and token in `REMOTE_REINITIALIZED`. Follow the [shared restart choices](workflows/insecure.md) with the connector prefix. For example, `mergesync connector run sync --force --expect TOKEN` combines independent paths. Substitute `pull` to replace the local selection or `push` to replace the shared selection. **Pull at revision zero deletes all selected local files.** The previous queue is retained in the prior journal and is never replayed automatically. These choices are unavailable for backups, signed archives and encrypted archives.

| Result | Operator response |
| --- | --- |
| `CONNECTOR_REQUIRED` | Inspect `connector status` and use the explicit connector command. |
| `INVALID_CONNECTOR_PROVIDER` | Verify the pinned installation, path and permissions. Restore the approved binary if work remains pending. |
| `CONNECTOR_DENIED`, `CONNECTOR_CANCELLED`, `CONNECTOR_UNAVAILABLE` or `CONNECTOR_TIMEOUT` | Check the assigned provider and its endpoint. Retain the queue. An interrupted write may have committed. |
| `CONNECTOR_CONFLICT`, `CONNECTOR_TARGET_CHANGED` or `CONNECTOR_OUTCOME_UNKNOWN` | Inspect the remote history with a fresh `connector run status`. Reconcile the original job before another publication. Never replace an occupied revision. |
| `CONNECTOR_INVALID_REPLY`, `CONNECTOR_INVALID_INVENTORY` or `CONNECTOR_READBACK_FAILED` | Preserve both copies and investigate the provider and archive integrity before retrying. |
| `BACKUP_TARGET_ADVANCED` | Check the destination and writer identity. Preserve the original backup and local edits. |
| `CONNECTOR_OBJECT_TOO_LARGE` | Each encrypted bundle and manifest must fit in 64 MiB. Check the pending count. For a rejected new capture, preserve the original files separately and reduce the change before retrying. If an earlier job already exceeds the limit, preserve its entire profile, state and files. Stop and review recovery with the maintainer. Shrinking the current files cannot change queued bytes. |
| `CONNECTOR_CLEANUP_PENDING` | The transfer may already have succeeded. Check local `connector status`. The next authorized run first retries release of the original use. |

If work and release both fail, the operation reports the work error. Check `cleanup_pending` separately. The private usage record also survives a crash or a lost readiness reply. A provider must release only the named use and preserve other users' routes and pre-existing connections. A late reply cannot trigger another command or apply edits. A later authorized invocation reads back the remote archive and reconciles committed work against the existing local queue.

### Detach

Finish pending work, conflict resolution and release before changing the binding. Remove a connection-only helper with `mergesync connector remove`. To stop delegated transfer, review the verified local mirror and explicitly select `mergesync connector remove --keep-local-mirror`. This makes that directory an ordinary file target. Further ordinary synchronization affects only that target. The separate archive stays in place. Replacing a provider requires a new registration.

## Provider interface v1

Each child handles exactly one request and exits. Send a compact UTF-8 JSON object, LF, optional binary body and EOF in each direction. A reply is a JSON object with `request` equal to the original request object, `status` and only the extra fields listed below. Use exit status zero for a protocol result. Each header including LF is limited to 256 KiB. Each encrypted object is limited to 64 MiB. Use a smaller limit if the provider requires it. Do not retain open pipes in descendants.

Every request contains `version` 1, a random `job`, a fresh positive integer `attempt`, `target`, `purpose`, `role`, `hook` and `timeout_ms`. Roles are `connection` and `storage`. An alias or handle contains 1–128 ASCII letters, digits, periods, underscores or hyphens and starts with a letter or digit. The release request and managed storage transfers also include `handle` when available. Reject unknown destinations, cross-purpose use and any route that lacks authorization.

| Hook | Request details | Successful reply |
| --- | --- | --- |
| `describe` | Negotiate locally before connection or transfer | `capabilities` and a string array named `capabilities` |
| `acquire` | Obtain or reuse the route for this job | `ready` and an opaque `handle` |
| `transfer` | `action` is `inventory` | `completed` and an `objects` array of published flat names |
| `transfer` | `action` is `read` with `name` | `completed` followed by the stored ciphertext after LF |
| `transfer` | `action` is `write_new` with `name`, ciphertext `sha256` and the ciphertext after LF | `completed` after exclusive, complete publication |
| `release` | Return one use by job and handle. Accept a job alone after a lost acquisition reply | `released` even for a repeated release |

For a connection, advertise `acquire` and `release`. A reader needs `inventory`, `read` and `readback`. Publishing also requires `write_new` and `conditional_publish`. Failure statuses include `unavailable`, `denied`, `cancelled`, `retryable`, `conflict`, `unknown` and `cleanup_pending`. Mismatched, stale, oversized, malformed and duplicate replies fail closed.

Return the marker, contiguous numbered manifests such as `0000000000000001.json` and lowercase SHA-256 bundle names ending in `.bundle`. Hide intermediate files and provider metadata. Each manifest write also includes `predecessor`, the SHA-256 of the previous stored manifest or of the initial marker for revision 1. Check that predecessor and the unused slot before committing. Expose only complete objects. Preserve uncertain reservations until the provider can prove safe recovery.

### Inventory capacity

The client needs the entire inventory in one reply. Never truncate or split the list. Before accepting a new bundle, reserve room for both the bundle and its following manifest. For a manifest, check its remaining cost. Serialize admission or reserve capacity atomically across writers. Count the marker, published objects including unreferenced bundles, and the eventual cost of staged, concurrent and uncertain writes. Check both limits below.

- The largest complete inventory header must fit in 256 KiB. Include the echoed request with the longest supported alias and handle, JSON encoding, separators and the final LF.
- The provider must still be able to enumerate its directory. Count temporary files, sidecars and other entries even when they are hidden from the client.

If capacity is insufficient, return `denied` before creating anything. Keep inventory, reads and verification of identical retries available. Plan a move to a fresh archive well before either limit. Pause writers, preserve the old archive, local state and queued work, and verify independent recovery before switching. Never delete reservations or history to make a listing fit.

The local SFTP rehearsal in `tests/storage/connector_sftp.md` exercises this contract over pipes with synthetic data. A real destination needs separate tests of server identity, access isolation, contention, crash recovery, quotas and independent restore. See [transport testing #16](https://github.com/vitalyruhl/mergesync/issues/16) and [encryption #32](https://github.com/vitalyruhl/mergesync/issues/32).
