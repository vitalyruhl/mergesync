# Encrypted workflow

[Overview](../../README.md) · [Settings](../settings.md) · [Signed workflow](signed.md)

**Experimental in 0.4.0-dev.1.** Use synthetic files, an empty dedicated directory on trusted storage and fresh ordinary profiles. Keep a separate backup. The released 0.3.0 programs cannot use this format. An upgrade leaves existing archives and the [signed exchange](../exchange.md) unchanged.

| Setup before the first transfer | Default signing | Explicit `--unsigned` |
| --- | --- | --- |
| Standard setup | `SIGNED_PLAINTEXT` | `UNSIGNED_PLAINTEXT` |
| Complete `encryption configure` first | `SIGNED_ENCRYPTED` | `UNSIGNED_ENCRYPTED` |

Encryption controls who can read the stored contents. Anyone with the public recipients can prepare encrypted data. Use signatures and a trusted checkpoint to verify publishers and history.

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
mergesync diff --json
```

Check for `SIGNED_ENCRYPTED` at revision zero and review the selection before publishing. To test unsigned encryption on trusted storage, add `--unsigned` to the creation command and expect `UNSIGNED_ENCRYPTED` instead.

```sh
mergesync sync --json
mergesync signing status --json
```

Require a verified transfer. For signed archives, confirm the archive ID, revision, head and publisher public key over an independent authenticated channel. Retain the current checkpoint outside the archive. Keep the project ID, exact selection rules, recipient list, group and fingerprint available for recovery.

## Join on B and rehearse recovery

Use A's verified group on B and the recovery device. Verify the fingerprint, group and recipient count before attaching a target. Signing uses separate keys. For an unsigned archive omit the `signing join` command.

```sh
mergesync encryption configure "RECIPIENT_FILE" GROUP --json
mergesync signing join ARCHIVE_ID REVISION HEAD A_PUBLIC_KEY
mergesync remote add origin "ARCHIVE_PATH"
mergesync restore
mergesync status --json
```

Compare the bytes with A's file. Before accepting publications from B, verify B's separate signing key from `mergesync signing status --json` and use `mergesync signing trust B_PUBLIC_KEY` on A. Review [publisher trust](signed.md) separately from recipient access.

For the recovery rehearsal keep A offline. Use the independent recovery profile, an up-to-date confirmed checkpoint and a separate verified copy of the archive. In the empty recovery project, substitute `mergesync restore --revision 1` for `restore`, check the original bytes and run `mergesync pull` to check the latest revision. This build cannot add recipients retroactively. Losing all enrolled identities makes the encrypted history inaccessible.

## What remains visible

MergeSync encrypts the archive marker, each revision manifest and each Git bundle using the [age library](https://docs.rs/age/0.13.0/age/). Filenames still reveal revision slots and bundle digests. Object counts, sizes, envelope information and access times remain observable. The operator can remove, withhold or replay files. Retain trusted checkpoints and independent copies.

Local working files, client history, inspection results, local saves, MCP responses, existing plaintext archives and their backups remain readable to anyone with sufficient local access. Protect them separately. A failed key check, invalid ciphertext or mismatched policy must stop the operation. Keep any pending changes and investigate before retrying.

## Planned connector workflow

This diagram shows the proposed handoff for an external destination. The file workflow above works without a connector. A direct target needs no reply from a connection helper. A target that requires a VPN or an interactive sign-in must receive a matching `ready` before storage access. The helper owns credentials and connection policy.

```mermaid
sequenceDiagram
    participant M as MergeSync
    participant C as Connection helper
    participant T as Transfer provider
    participant S as Archive storage
    M->>M: Save the exact snapshot and encrypt locally
    opt Managed connection required
        M->>C: acquire
        C->>C: Reuse a connection or request sign-in
        C-->>M: ready
    end
    M->>T: transfer
    T->>S: Publish encrypted objects without replacing a revision
    S-->>T: Read back stored objects
    T-->>M: completed
    M->>M: Verify the returned bytes and checkpoint
    opt Connection acquired
        M->>C: release
        C-->>M: released
    end
```

The diagram shows a successful transfer. A denial or timeout leaves the snapshot pending. Release the job's use of a connection even on failure. Other users can keep their sessions. A late reply can stage data for the next authorized sync. Only a still-authorized sync may apply a verified, conflict-free result after checking the local files again. A backup never applies incoming edits.

## Limits of this build

Use the CLI for setup. The optional [MCP server](../mcp.md) follows the configured profile and existing permissions. This preview covers ordinary file targets. Protected profiles, invitations, the WSL publication bridge, archive transitions, recipient rotation and connection providers are outside this workflow. There is no in-place conversion or switch to disable encryption. Do not edit the profile by hand or recreate an existing target to change its protection.
