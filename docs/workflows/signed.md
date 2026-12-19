# Signed two-way synchronization

[Overview](../../README.md) · [Settings](../settings.md) · [One-way exchange](../exchange.md)

Experimental since 0.3.0-dev.6. Use disposable files and matching clients for the first rehearsal. A signed profile allows the local device to publish selected changes, including deletions. Use a [reader route](../exchange.md#team-workflow) for a person who should only receive project updates.

## Start a new archive

Create two private local project directories on different devices. Each needs a `notes` folder and a root `.syncignore` with identical bytes, for example `*.tmp` followed by LF. Put a synthetic Markdown note in A's folder. Leave B's selection empty. Create an empty, dedicated archive accessible to both devices. Keep local state, keys and profiles outside the archive, project and other shared folders.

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

Compare the recovered bytes and head. B has its own new key. Independently confirm B's public key and authorize it on A before B publishes.

```sh
mergesync signing trust B_PUBLIC_KEY
```

Edit a disposable note on B. Run `mergesync sync` there, then `mergesync pull` on A. Check both with `mergesync status --json` and `mergesync history --json`. Each signed entry reports `SIGNED_PLAINTEXT`. Starting with dev.7, `signer` identifies the public key for that revision. Trust and revocation are local to each device. On a replacement device, use a fresh profile and the latest independently verified checkpoint. Authorize all other current writers individually. Never copy a peer's private key.

## Change a device key

Pause writers. Verify that every device has the same current head and has no unresolved changes. Keep an independent backup of the state and archive. Use the actual head in each command.

1. On the device changing its key, run `mergesync signing rotate HEAD`. Independently verify its new public key.
2. On each other device, run `mergesync signing trust NEW_PUBLIC_KEY` and `mergesync signing revoke OLD_PUBLIC_KEY HEAD`.
3. Restart MCP servers to reload the approved profile. Publish one synthetic revision and check every client. Old revisions remain verifiable through the pinned prefix. New signatures from a revoked key fail.

Rotation creates a fresh key. Old local key files remain private and require separate handling. If compromise is suspected, stop all publishers and recover from a known good checkpoint. Do not approve the current head until its contents have been reviewed.

## Existing unsigned archives

Previous profiles keep their current behavior. To create a deliberately unsigned archive from a new ordinary profile, use `mergesync remote add origin "ARCHIVE_PATH" --init --unsigned` on trusted storage. The legacy explicit `init --target` command stays unsigned.

For a coordinated transition, use a copy first. Stop every writer and preserve the original archive, profiles and state. On one fully caught-up client with nonempty, uninterrupted history, verify the files, review `mergesync signing status --json`, then run `mergesync signing enable HEAD`. Publish one reviewed change. Send the resulting public details to each other device independently. Use fresh profiles on those devices and append the exact `legacy` count as a fifth argument to `signing join` after the public key. Preserve old clients offline. The old prefix stays unsigned. Any additional unsigned revision fails verification. Older clients may still write to a legacy marker and disrupt the transition. Prevent their access before proceeding.

## Trust boundaries and recovery

- Each Ed25519 signature covers the project, archive identity, selection, predecessor digest, revision, commit and parent references, bundle digest, device key, timestamps and events. Readers verify the chain and the pinned prefix before applying content. An authorized writer can still submit harmful changes. Review untrusted text as data.
- Checked revisions resist rollback behind the pinned or applied history. A withheld newer revision requires an independent freshness check. Confirm the latest head separately when freshness matters.
- On a failed check, preserve local work, restore the exact missing history and retry. Never bypass a blocked channel by deleting the journal, replacing the profile or trusting a key read from a failed transfer.
- Files and private keys are unencrypted. Protect the local account and the entire state directory. Copying a private key also copies its signing identity. Archive signing does not sign release packages.
- Signed setup for protected profiles, forced resets, switching, migrating and reseeding signed archives are unavailable in this build. Never use an unsigned workflow to bypass these restrictions. For read-only inspection, use the matching client with the correct local trust policy.
- Ordinary MCP `--allow-sync` authorizes publication using the local device key. The dedicated route server cannot publish. See [MCP permissions](../mcp.md).
