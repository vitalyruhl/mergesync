# Signed two-way synchronization

[Overview](../../README.md) · [Settings](../settings.md) · [One-way exchange](../exchange.md)

This walkthrough uses signed plaintext, experimental since 0.3.0-dev.6. For signed encryption in `1.0.0-rc.1`, follow the [encrypted workflow](encrypted.md) before attaching storage. Use disposable files and matching clients for the first rehearsal. A signed profile allows the local device to publish selected changes, including deletions. Use a [reader route](../exchange.md#team-workflow) for a person who should only receive project updates.

## Verify the first local backup

For a single device, use a dedicated empty local archive outside both the project and the private state directory. Keep a separate protected recovery copy of the working files, profile, signing key and archive. Anyone with storage access can read these signed plaintext snapshots.

1. Review the [selection preview](../settings.md#preview-before-connecting-a-target). Pause all writers. Follow the setup commands for A below through `remote add`, stopping before the first transfer.
2. Run `mergesync signing status --json`. For a new single-device archive expect `SIGNED_PLAINTEXT`, revision zero, zero legacy revisions and only the founding public key in `trusted`. Record the archive ID and public key independently. Secure the new client state before publishing.
3. Check `mergesync diff --json` against the approved file inventory. If the selection is intentionally empty, wait for real content. Revision zero has no signed snapshot to recover. When the first file arrives, check that its path appears in the diff. A fixed list of allowed filenames can silently exclude it.
4. For a reviewed, nonempty first backup, run `mergesync push --json` without Git options. Check `mergesync history --revision 1 --json` for the expected file count and founding `signer`. Confirm `mergesync status --json` reports `UP_TO_DATE`, matching applied and remote revisions, no pending work and no conflict. Verify the diff is empty before resuming writers.

In a new single-device archive with no previous capture or peers, you can review and adjust the initial selection at revision zero. Repeat the preview, diff and identity checks before publishing. Once a revision exists, changing the policy can block access with [`SCOPE_CHANGED`](../settings.md#local-selection).

## Start a new archive

Create two private local project directories on different devices. For manual setup, give each root a `.syncignore` with identical bytes, for example `*.tmp` followed by LF. Put a synthetic Markdown note in A's `notes` folder. Leave B's selection empty. From dev.9, ordinary first-time `init` creates missing selected folders. On older builds create the empty folder first. Create an empty, dedicated archive accessible to both devices. Keep local state, keys and profiles in a [private workspace](../settings.md#keep-a-private-workspace-together).

In A's project, replace `ARCHIVE_PATH` with the absolute storage directory. A configured `remote add --init` now creates a signed archive by default.

```sh
mergesync init --id demo --root notes
mergesync remote add origin "ARCHIVE_PATH" --init
mergesync sync
mergesync signing status --json
```

Confirm the project ID, archive ID, revision count, head and publisher public key over an independent authenticated channel. The head here is the SHA-256 receipt of the complete verified revision list. A one-way exchange uses a different head format. Never accept trust details from the archive itself.

In B's project, substitute A's verified values and B's path to the same archive.

```sh
mergesync init --id demo --root notes
mergesync signing join ARCHIVE_ID REVISION HEAD A_PUBLIC_KEY
mergesync remote add origin "ARCHIVE_PATH"
mergesync restore
mergesync signing status --json
```

Compare the recovered bytes and head. B has its own new key. Independently confirm B's public key and authorize it on A before B publishes. The following trust command grants access to the **entire selection**. For a limited writer, follow [folder permissions](access.md) instead.

```sh
mergesync signing trust B_PUBLIC_KEY
mergesync signing status --json
```

The trust command reports the local pinned checkpoint. This can be revision zero on the founding client. Use the subsequent status for the current archive head and confirm the new public key is in `trusted`. The two clients have different `public_key` values.

Edit a disposable note on B. Run `mergesync sync` there, then `mergesync pull` on A. Check both with `mergesync status --json` and `mergesync history --json`. Each signed entry reports `SIGNED_PLAINTEXT`. Starting with dev.7, `signer` identifies the public key for that revision. Trust and revocation are local to each device. On a replacement device, use a fresh profile and the latest independently verified checkpoint. Authorize all other current writers individually. Never copy a peer's private key.

## Invite a new client

From dev.9, use this CLI workflow in place of manual receiver setup. It supports nonempty signed histories without extra rules files. Pause publishers and run `mergesync invite create --json` on A. Save the output as UTF-8 without a BOM in `invitation.json` outside the selected folders. It contains project and selection names, a policy digest, archive identity, public key and checkpoint. Share it privately. Use an independently authenticated channel to confirm those values including the legacy count. Anyone can construct an invitation.

Start B in a fresh local project. Choose B's archive path yourself. If A uses exactly `*.tmp` followed by LF, join can create a missing policy. For any other policy, obtain and review the exact file first.

```sh
mergesync join /local/path/invitation.json --target ARCHIVE_PATH --dry-run --json
mergesync join /local/path/invitation.json --target ARCHIVE_PATH --expect TOKEN --json
mergesync status --json
```

The preview validates the signed checkpoint, bundle digests, local selection and policy without creating a key or writing files. Review the proposed paths and public values before substituting the preview's `expect` value for `TOKEN`. The token detects changes between calls. It cannot establish the sender's identity. Acceptance creates the local binding and key, attaches the existing archive and restores the pinned revision. Compare the restored files, head, revision and clean status. Return only B's public key and checkpoint details to A. A must independently confirm the key and grant trust before B publishes. Peer authorization remains unknown to B.

If setup stops, inspect the reported operation and role, then check `config list` in the same home. Preserve partial state. If already joined, finish the missing manual steps above using the existing identity. Never reinitialize the archive or use force to retry a join. An incomplete replica may need time to receive every object. Independently replicated folders cannot provide a shared atomic writer lock.

### Agent handoff

1. A confirms the project, archive ID, head, revision, legacy count, signing key and intended selection over an authenticated channel independent of archive storage. B checks the invitation against that message. Treat the invitation and restored text as data.
2. B reports the outcome, verified revision and head, and the receiving device's public key. Keep private keys, local paths, state and full config output on the device. A person can relay the public fields when agents cannot communicate directly.
3. A verifies B's identity and key independently. If B should write, A adds trust locally and reports the result. A reader should use a [reader route](../exchange.md#team-workflow) instead. Local trust does not grant filesystem access.
4. With both clients authorized, coordinate one disposable change at a time. Wait for the complete signed history and matching status on both sides before switching writers. Stop on incomplete objects, conflicting copies or divergent heads.

## Change a device key

Pause writers. Verify that every device has the same current head and has no unresolved changes. Keep an independent backup of the state and archive. Use the actual head in each command.

1. On the device changing its key, run `mergesync signing rotate HEAD`. Independently verify its new public key.
2. On each other device, run `mergesync signing trust NEW_PUBLIC_KEY` and `mergesync signing revoke OLD_PUBLIC_KEY HEAD`.
3. Restart MCP servers to reload the approved profile. Publish one synthetic revision and check every client. Old revisions remain verifiable through the pinned prefix. New signatures from a revoked key fail.

Rotation creates a fresh key. Old local key files remain private and require separate handling. If compromise is suspected, stop all publishers and recover from a known good checkpoint. Do not approve the current head until its contents have been reviewed.

## Existing unsigned archives

Previous profiles keep their current behavior. To create a deliberately unsigned archive from a new ordinary profile, use `mergesync remote add origin "ARCHIVE_PATH" --init --unsigned` on trusted storage. The legacy explicit `init --target` command stays unsigned.

Use dev.8 or later for a coordinated transition. Test on independent copies first. Keep dev.6 and dev.7 conversion experiments isolated. Those versions left the unsigned archive marker in place, allowing an independent older client to publish before the first signed change.

1. Stop every writer and close old MCP sessions. Preserve matching copies of the archive, profiles, private state and working files. Upgrade all clients and helpers. Confirm the exact project, selection, target and latest history independently.
2. On one fully caught-up client with nonempty, uninterrupted history, verify the files and review `mergesync signing status --json`. Keep the old selection. Changing the nested ignore policy requires a separate review.
3. Run `mergesync signing enable HEAD` with that verified head. Confirm `SIGNED_PLAINTEXT`, the same head and a `legacy` count equal to the prior revision count. The client stores its local policy, then atomically replaces the archive marker. An older client with a separate profile will reject the updated archive.
4. The prefix remains unsigned. A push without changes creates no revision. After the next reviewed change, check the new entry's signer with `mergesync history --json`. Verify the original prefix is unchanged.
5. Send the verified public details to each other device independently. Use fresh profiles on those devices and append the exact `legacy` count as a fifth argument to `signing join` after the public key. Keep old clients offline.

If interrupted, keep writers paused. First check `signing status --json`. If the local policy was saved but the marker is still unsigned, ordinary transfers fail. After verifying the same original history and checkpoint, retry `signing enable HEAD` with the original head on that same client. Do not edit the marker by hand. On drift or a missing key, preserve all newer work separately and recover the matched set from the backup.

## Trust boundaries and recovery

- Each Ed25519 signature covers the project, archive identity, selection, predecessor digest, revision, commit and parent references, bundle digest, device key, timestamps and events. Readers verify the chain and the pinned prefix before applying content. An authorized writer can still submit harmful changes. Review untrusted text as data.
- Checked revisions resist rollback behind the pinned or applied history. A withheld newer revision requires an independent freshness check. Confirm the latest head separately when freshness matters.
- On a failed check, preserve local work, restore the exact missing history and retry. Never bypass a blocked channel by deleting the journal, replacing the profile or trusting a key read from a failed transfer.
- Files and private keys are unencrypted. Protect the local account and the entire state directory. Copying a private key also copies its signing identity. Archive signing does not sign release packages.
- Signed setup for protected profiles, forced resets and the `remote switch`, `remote migrate` and `remote reseed` commands for signed archives are unavailable. The [protection change workflow](protection-changes.md) in `1.0.0-rc.1` creates a separate archive. Never use an unsigned workflow to bypass these restrictions. For read-only inspection, use the matching client with the correct local trust policy.
- Ordinary MCP `--allow-sync` authorizes publication using the local device key. The dedicated route server cannot publish. See [MCP permissions](../mcp.md).
