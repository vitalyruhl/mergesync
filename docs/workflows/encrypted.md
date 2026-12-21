# Encrypted workflow

[Overview](../../README.md) · [Settings](../settings.md) · [Signed workflow](signed.md)

**Experimental in the `1.0.0-rc.1` release candidate.** Use matching builds on every device, synthetic files, an empty dedicated directory on trusted storage and fresh ordinary profiles. Keep a separate backup. The released 0.3.0 programs cannot read encrypted archives. A [binary upgrade](../installation.md#rehearse-an-upgrade-from-v030) leaves existing protection modes and the [signed exchange](../exchange.md) unchanged.

| Setup before the first transfer | Default signing | Explicit `--unsigned` |
| --- | --- | --- |
| Standard setup | `SIGNED_PLAINTEXT` | `UNSIGNED_PLAINTEXT` |
| Complete `encryption configure` first | `SIGNED_ENCRYPTED` | `UNSIGNED_ENCRYPTED` |

Encryption controls who can read the stored contents. Anyone with the public recipients can prepare encrypted data. Use signatures and a trusted checkpoint to verify publishers and history. Use unsigned modes only on trusted storage.

## Prepare two devices and a recovery recipient

Use three separate private project directories with independent client state. Give each project an identical `.syncignore`, for example `*.tmp` followed by one LF. Put one synthetic file under `notes` on A. Leave that folder empty on B and on the recovery device. Run these commands once in each project.

```sh
mergesync init --id demo --root notes
mergesync encryption keygen --json
```

Record only the public `recipient` from each result. To retrieve it again use `mergesync encryption status --json`. Keep the private `encryption/identity.agekey` beside the profile in private local storage. Never include a private key, profile directory or client state in the selection, on shared storage or in a support log. Protect the independent recovery profile offline. It needs its original identity to read the archive.

Verify each recipient independently. Save the verified public values to a UTF-8 text file outside the project, one complete recipient per line without a byte order mark, comments, blank lines or duplicates. Include the local recipient. This build accepts 1–32 distinct age PQ recipients. Share the list only with the intended participants. A local key without a complete configuration blocks remote setup.

## Create and verify the archive on A

Substitute the path of that file for `RECIPIENT_FILE`. The first configuration creates a random group identifier. Record the `group`, `fingerprint` and recipient count independently. Reusing the recipient list without that group creates a different policy.

```sh
mergesync encryption configure "RECIPIENT_FILE" --json
mergesync remote add origin "ARCHIVE_PATH" --init
mergesync signing status --json
mergesync coverage --json
mergesync diff --json
```

Check for `SIGNED_ENCRYPTED` at revision zero. Confirm the synthetic file appears in the diff and review [coverage](../coverage.md) for omissions. Revision zero has no snapshot to restore. To test unsigned encryption, add `--unsigned` to the creation command and expect `UNSIGNED_ENCRYPTED` instead.

```sh
mergesync sync --json
mergesync signing status --json
```

Require `remote` to be `VERIFIED` and check for revision 1. For signed archives, confirm the archive ID, revision, head and publisher public key over an independent authenticated channel. Retain the current checkpoint outside the archive. Keep the project ID, exact selection rules, recipient list, group and fingerprint available for recovery.

## Join on B and rehearse recovery

Use A's verified group on B and the recovery device. Verify the fingerprint, group and recipient count before attaching a target. Signing uses separate keys. For an unsigned archive omit the `signing join` command.

```sh
mergesync encryption configure "RECIPIENT_FILE" GROUP --json
mergesync signing join ARCHIVE_ID REVISION HEAD A_PUBLIC_KEY
mergesync remote add origin "ARCHIVE_PATH"
mergesync restore
mergesync status --json
```

Compare the bytes with A's file. For signed archives, verify B's separate signing key from `mergesync signing status --json` and use `mergesync signing trust B_PUBLIC_KEY` on A only if B should publish. Review [publisher trust](signed.md) separately from recipient access.

For the recovery rehearsal keep A offline. Use the independent recovery profile, an up-to-date confirmed checkpoint and a separate verified copy of the archive. In the empty recovery project, substitute `mergesync restore --revision 1` for `restore`, check the original bytes and run `mergesync pull` to check the latest revision. Compare every restored path and digest against an independent inventory. Check the revision and head with `mergesync signing status --json`.

**Recovery needs an enrolled private identity.** On `ENCRYPTION_KEY_UNAVAILABLE`, `NOT_AN_ENCRYPTION_RECIPIENT` or `DECRYPTION_FAILED`, stop and preserve the archive, profile and pending work. Check the saved identity, recipient policy and archive copy offline. Never reinitialize the target or fall back to plaintext. If every enrolled private identity is lost, the encrypted history is inaccessible. A new key or a signing key cannot recover it.

## Recovery across projects

One independent recovery recipient can be included in several projects. A person holding its private identity can decrypt **every archive that includes it**. For a smaller scope, generate a different recovery identity for an individual project and include only its public recipient there. Keep a separate group per archive in both cases. Device signing keys, device decryption identities and transport credentials remain independent.

1. In a separate recovery-only `MERGESYNC_HOME`, initialize a private project and generate an identity as above. Configure this source profile with its own single public recipient. Leave it without a remote. Keep an independently protected offline copy of the complete recovery material.
2. Provide only the public recipient for normal archive setup. Confirm that every intended archive includes it before the first publication. Keep the project ID, exact roots, selection rules, byte-exact ignore files, recipient list, group and trusted publisher checkpoints separately. For a connector, use `mergesync connector run signing-status --json`.
3. On the recovery machine, use the same recovery-only home and a different empty project directory for each restore. Initialize it with the original project ID and selection. Use `mergesync encryption reuse "RECOVERY_SOURCE_PROJECT"` in place of key generation, then configure the original recipients and group. Reuse copies the private identity into the new profile. Protect this profile like the original.
4. Verify the archive ID and trusted signing keys independently. Join at the confirmed revision and head with a complete verified archive copy through that revision. Restore and compare bytes. An outbound backup requires a separate recovery reader. Keep the recovery profile out of daily transfers.

The private recovery identity allows decryption. Publisher verification and a current checkpoint held outside the storage provider help detect unauthorized changes and replay. Retain independent copies for recovery if the provider deletes data.

### Restore from a saved identity file

A password manager attachment can supply the original private `identity.agekey`. The file has no additional passphrase. Keep the database and an independent offline copy protected. Never send the attachment to a storage provider or support channel.

1. Work offline in a private, empty recovery directory with a fresh `MERGESYNC_HOME` and an independent, verified archive copy. Recreate the project ID, exact roots, rules and ignore files. Run `init` without key generation or remote setup.
2. Locate the new profile's `config.json` in the empty home. Create a private sibling directory named `encryption`. On Windows restrict it to the recovery user and trusted system administrators. On Unix use mode `0700` for the directory and `0600` for the file. Export the original attachment directly into that directory as `identity.agekey` without changing the bytes. Stop if a destination already exists.
3. Compare the public recipient returned by `mergesync encryption status --json` against the independent record. Stop on any mismatch. Use the original recipient list and group with `encryption configure`. Verify the original fingerprint, then follow the signed join and restore steps above.
4. Verify the trusted head and compare every restored relative path and file digest to a preserved inventory. Keep the only saved copy safe when retiring the rehearsal profile and restored data.

## What remains visible

MergeSync encrypts the archive marker, each revision manifest and each Git bundle using the [age library](https://docs.rs/age/0.13.0/age/). Filenames still reveal revision slots and bundle digests. Object counts, sizes, envelope information and access times remain observable. The operator can remove, withhold or replay files. Retain trusted checkpoints and independent copies.

Local working files, client history, inspection results, local saves, MCP responses, existing plaintext archives and their backups remain readable to anyone with sufficient local access. Protect them separately. A failed key check, invalid ciphertext or mismatched policy must stop the operation. Keep any pending changes and investigate before retrying.

## Connector workflow

This example uses a [separate transfer provider](../connectors.md) for a signed, encrypted destination. The file workflow above works without a connector. A direct target needs no reply from a connection helper. A target that requires a VPN or an interactive sign-in must receive a matching `ready` before storage access. The helper owns credentials and connection policy.

```mermaid
sequenceDiagram
    participant M as MergeSync
    participant C as Connection helper
    participant T as Transfer provider
    participant S as Archive storage
    M->>M: Save the exact snapshot in the private local queue
    opt Managed connection required
        M->>C: acquire
        C->>C: Reuse a connection or request sign-in
        C-->>M: ready
    end
    M->>T: Request inventory and read objects
    T-->>M: Return encrypted archive data
    M->>M: Verify the history and recheck the local snapshot
    M->>M: Prepare encrypted objects locally
    M->>T: Request publication against the expected predecessor
    T->>S: Publish encrypted objects without replacing a revision
    S-->>T: Confirm storage
    T-->>M: completed
    M->>T: Request readback
    T->>S: Read committed objects
    S-->>T: Return stored bytes
    T-->>M: Return ciphertext
    M->>M: Verify the returned bytes and checkpoint
    opt Connection acquired
        M->>C: release
        C-->>M: released
    end
```

The diagram shows a successful transfer. A denial or timeout leaves the snapshot pending. Release the job's use of a connection even on failure. Other users can keep their sessions. A late reply cannot apply changes. A later authorized run reconciles any objects already published. Only a still-authorized sync may apply a verified, conflict-free result after checking the local files again. A backup never applies incoming edits.

## Limits of this build

Use the CLI for setup and [protection changes](protection-changes.md). The optional [MCP server](../mcp.md) follows the configured file profile and existing permissions. Protected profiles, invitations and the WSL publication bridge remain outside this encrypted workflow. Do not edit the profile by hand or recreate an existing target to change its protection.

Only the CLI can run [connectors](../connectors.md). MergeSync bundles no SFTP client. Each encrypted object transferred through a provider is limited to 64 MiB. Verify each provider and destination separately, including interruption and recovery. Multi-provider acceptance remains open.
