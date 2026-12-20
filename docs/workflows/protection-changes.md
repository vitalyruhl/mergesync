# Change who can read an archive

[Encrypted workflow](encrypted.md) · [Publisher trust](signed.md) · [Coverage](../coverage.md)

**Experimental in 0.4.0-dev.3.** Rehearse on disposable copies. A change creates a **new archive and a new local profile**. The old project, its signing policy, local history and storage remain available. No user or device is switched automatically.

## Choose the new audience

| Goal | Preparation in the fresh project |
| --- | --- |
| Encrypt an existing plaintext archive | Create an identity, verify the other public recipients and include a separate recovery recipient. |
| Add a reader | Retain the desired readers and add the verified new recipient. That reader gains access to the entire copied history. |
| Replace a lost device or rotate keys | Use an independent surviving reader of the source. Generate a new identity for the replacement and omit the lost recipient. Review signing authority and storage access separately. |
| Keep a local identity | Use `encryption reuse` to copy a working local identity from a previous encrypted profile into the fresh private profile. Keep both locations protected. |
| Return to plaintext | Skip identity creation and configuration in the fresh project. Treat the destination and every copy of it as readable plaintext. Review the extra confirmation below. |

A removed recipient can still decrypt previous copies. The old store must be retired separately if writers are to stop publishing there. Losing all reader identities prevents recovery. The public recipient list and signing keys cannot replace them.

## Check the source

1. Pause all writers and retain an independent recoverable copy. Use the original project to review `mergesync coverage --json`, `mergesync diff --json`, `mergesync status --json` and `mergesync signing status --json`. Check the expected archive, head, revision and trustees through an independent trusted channel. Stop on pending work, a conflict or an unexpected revision.
2. For an encrypted source, review `mergesync encryption recipients --json`. Each `id` is the SHA-256 digest of one public recipient. Verify changes with the intended readers.
3. Prepare a separate empty destination directory, a new local project with empty selection roots and the same project ID, exact policy bytes, roots, optional local rules and nested selection behavior. Use the same private configuration home so that both projects can be located. Keep all projects, states and archives separate.

The source must have a clean, fully applied history of at least one revision. This command supports ordinary, single-generation file archives. It rejects protected profiles, connectors and restricted publisher scopes. It preserves signed or unsigned operation. Signed successors have a fresh archive ID and publisher key. Other publishers must be approved again.

## Prepare and preview

Run the following commands in the **new** project. Substitute the original ID and roots. Do not initialize a remote there.

```sh
mergesync init --id demo --root notes
```

For encrypted output, choose exactly one identity operation.

```sh
mergesync encryption keygen --json
```

To keep a previously verified local identity instead, use the previous project's absolute path.

```sh
mergesync encryption reuse "PREVIOUS_PROJECT" --json
```

Follow the [recipient file instructions](encrypted.md#prepare-two-devices-and-a-recovery-recipient). Include the local recipient. Configure a new group and review its fingerprint. Skip this step for plaintext output.

```sh
mergesync encryption configure "RECIPIENT_FILE" --json
mergesync encryption recipients --json
```

Preview with absolute paths. Use the original project directory for `SOURCE_PROJECT` and the new storage directory for `DESTINATION`.

```sh
mergesync encryption migrate "SOURCE_PROJECT" "DESTINATION" --dry-run --json
```

Compare `source_head`, `source_archive`, `revision`, both modes and available fingerprints with your independent records. Review `unsigned_source_revisions`, the `added`, `retained` and `removed` recipient IDs and the plaintext exposure flags. `path_counts` describes the selected files at the current revision. Protection changes keep every selected path and do not delete working files. Older versions can contain additional paths. `peers_must_rejoin` means each client needs an explicit new binding. An existing plaintext source stays readable after encryption. The preview does not publish objects. Proceed only with an approved result.

## Publish and verify

For encrypted output, use the exact `expect` token from that preview.

```sh
mergesync encryption migrate "SOURCE_PROJECT" "DESTINATION" --expect TOKEN --json
```

For explicitly authorized plaintext output, the additional flag is mandatory. This exposes **all revisions**, including prior content removed from current files. Check the destination, temporary storage, backups and audience first.

```sh
mergesync encryption migrate "SOURCE_PROJECT" "DESTINATION" --expect TOKEN --dangerous-plaintext --json
```

MergeSync stages the successor privately, verifies the source again, copies the objects and publishes the archive marker last. It independently imports the destination and compares the files for each revision with the source history before activating the new profile. Each copied revision retains its commit and earlier statement. History shows the earliest `original_mode` and, where signed, `original_signer`. An originally unsigned revision remains identifiable as unsigned. Signatures attest to the signed bytes. Prior trust depends on the reviewed source checkpoint.

Require `activated: true`, the expected `verified_revisions` and no pending cleanup. Review the new signing checkpoint. Restore only into the prepared empty selection.

```sh
mergesync signing status --json
mergesync history --json
mergesync restore
mergesync status --json
```

Verify independent recovery and compare the selected files before enrolling other clients or resuming publication. Rejoin using the new checkpoint and recipient policy. Keep writers on one archive. If a rehearsal fails, retain both sides and reconcile any new work before choosing which side to resume.

## Interrupted publication

Keep the private `successor.pending` directory and the destination intact. A matching retry can reuse the exact ciphertext. Repeat the preview, verify the same token and review the reported resume state. Retry only when the source, destination, policy and permission still match. Changes, unexpected objects and different bytes require investigation. A failure can leave published objects even if the new local profile was never activated. Do not delete the original, edit the local record or initialize over a partially populated directory.
