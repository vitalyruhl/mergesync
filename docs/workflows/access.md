# Folder permissions for a signed archive

[Signed setup](signed.md) · [Settings](../settings.md) · [Command permissions](../permissions.md)

Experimental since 0.3.0-dev.10. Use this when everyone with access to the archive may read **all files, paths and previous revisions**. The private configuration on each client defines which changes that client will publish or accept from a signing key.

| Goal | Mechanism |
| --- | --- |
| Different readers for different folders | Separate archives and provider permissions for each audience, including parent shares and links. Review historical copies separately. |
| Read every folder, write none | Give the reader read-only storage access and configure a read-only key or use a [reader route](../exchange.md). |
| Read every folder, write selected paths | Apply the same explicit write list for the limited device on every participating client. |
| Full writer | A trusted key without a path restriction can publish across the selection. |

A local agent or editor can still modify its own files. MergeSync checks publication and acceptance. A participant with direct storage write access can still damage or block a shared archive. Maintain a separate backup. A person using several devices needs one grant per key. Processes sharing one device key have the same rights.

## Configure both clients

Start with two ordinary signed profiles at the same clean, verified revision. Pause writers and stop old clients. Verify the identities, archive and checkpoint independently. Keep a recoverable copy of each private profile. Older builds reject the new field in a restricted profile. Never open a duplicate unscoped profile to get around that error.

Assume B can read all of `notes` and should update only `notes/projects/`, `notes/shared/` and the single file `notes/index.md`. A remains a full writer. Run these steps first on A for B's public key, then on B for its **own** identical key. Do not separately grant full trust.

```sh
mergesync signing status --json
mergesync access set B_PUBLIC_KEY write notes/projects notes/shared file:notes/index.md --dry-run --json
mergesync access set B_PUBLIC_KEY write notes/projects notes/shared file:notes/index.md --expect TOKEN --json
mergesync access show --json
```

Check the proposed key, `read`, complete `write` list, revision and head before replacing `TOKEN` with that local preview's `expect` value. Each update replaces this key's entire write list. A folder covers its descendants. File rules match one exact selected file. Use existing directories, exact case and forward slashes. Other paths, including new siblings, are read-only. The ordinary selection and filters still apply. New files within a writable directory are included when selected. Renames require permission at both ends.

To remove all write access, preview and accept `mergesync access set B_PUBLIC_KEY read-only` using the same two flags in turn. Its write list is empty. Use `signing revoke` to remove peer trust entirely. Separately revoke storage access to stop future direct reads. Revocation cannot recall earlier copies.

Restart MCP after changes. Compare policies on all clients and make one disposable change at a time. General `signing trust` and invitation creation are blocked while limits are active. A new endpoint needs a separate reviewed enrollment. Settings stay local and a new endpoint cannot infer them from the shared history.

## Review and recovery

When resolving a conflict, keep every read-only path exactly as it appears in the reviewed remote revision. This includes files the other writer added or deleted. Combine the edits within your grant, then review the entire selection. A rejected change to a read-only path leaves the original queue intact.

The checkpoint freezes the prefix accepted under the previous policy. For later limited revisions the client compares each signed snapshot with its predecessor, including additions, replacements and deletions. A rejected intermediate revision blocks the chain even when a later commit reverses it. Verification may temporarily import bundles into a private scratch repository under the local state directory. Allow space for the history.

If any path is forbidden, the local client stops the whole publication before queueing mixed edits. Preserve local changes, inspect `mergesync diff --json` and review the grant. If a peer already published an invalid revision, pause all writers and preserve both sides. Recover from the last independently verified checkpoint into a separate archive. Never widen trust or manually edit the numbered records to make a denial disappear.

Use `mergesync history --revision N --json` to identify changed paths, the signing device key and UTC capture and publication times. The source Git commit records capture time. The signed manifest records the publisher key and publication time. These describe a snapshot. The person or agent that edited each file and the time of each edit may be unknown. Use `access show` for current grants and `audit --json` for [local policy changes](../settings.md#snapshot-identity-and-local-audit) recorded from dev.11 onward.
