# Check what a selection covers

The `1.0.0-rc.1` candidate includes `coverage`, introduced in `0.4.0-dev.2`. The stable v0.3.0 CLI lacks this command. Run these checks from a configured project before transferring changes. They read the local working files and private client history. They do not contact the archive, invoke a connector, change the selection or delete files.

```sh
mergesync coverage --json
mergesync diff --json
mergesync clean scan --json
mergesync clean preview --json
```

For example, a policy might include only `notes/current.md`. A new `notes/next.md` can leave the diff empty and the remote status at `UP_TO_DATE`. Coverage counts the omitted file in `unlisted`. Renaming the original file to that new name can leave a deletion as the only selected change. An ordinary sync or push can propagate that deletion.

**Review deletions before transferring.** Check the selected paths in `diff` and compare them with the intended files locally. Preserve the existing policy, profile, history and an independent copy of the omitted work. Changing the policy on an established history can trigger `SCOPE_CHANGED`. See [local selection](settings.md#local-selection) and [selection upgrades](settings.md#nested-policies-and-upgrades-in-030-dev1).

## Reading the coverage report

| Field | What it tells you |
| --- | --- |
| `selection` | `NEEDS_ROOTS` means no directories are approved. `NEEDS_POLICY` means the project policy is missing or has no effective rules. Both are successful diagnostic results. `READY` allows an intentionally empty set. |
| `selected` | Number of current selected files. |
| `unlisted` | Regular files excluded by the project policy in a directory the scanner visited. Counts include hidden files. These files can be intentionally omitted or newly added. |
| `uninspected.directories` | Directory boundaries skipped by the policy or name rules, or roots left unscanned while the policy is missing. Their descendants are unknown. |
| `uninspected.filtered` | Files skipped by name filters, including restricted names already excluded by policy and legacy nested `.syncignore` files. |
| `applied` | Last locally applied revision. Zero means no revision is currently applied. |
| `first_revision_pending` | True when this client has no local baseline. Another client may already have published a revision. Verify the archive and recovery separately. |
| `added`, `modified`, `deleted` | Selected changes against the local baseline. Without a baseline the selected files count as additions. |
| `warnings` | Review hints and local comparison errors. If the selection is incomplete or the baseline cannot be checked, revision and change fields are null. |
| `truncated` | The link index reached its limit. Selection and coverage counts still include the entire permitted scan. |

`UNLISTED_FILES` calls attention to policy omissions. `DELETION_ONLY` means the selected changes consist entirely of deletions. `DELETION_REVIEW` means other selected changes are also present. The diff carries the same deletion code in `warning`. Coverage adds `POSSIBLE_RENAME` when a deletion coincides with additions or unlisted files. That hint does not establish a match. Unlisted files have no recorded arrival time or content comparison.

Coverage shares the [normal scanner](settings.md#local-selection) and its safety checks. Excluded directories stay closed. No filenames or contents from omitted entries appear in the report. An unsafe selected link, a case collision or a sensitive selected file can stop the scan. Use a stable working directory and pause writers for an accurate review.

## Reviewing Markdown with Clean

Clean includes the same `coverage` object. Findings refer to a selected source path and a one-based line number. Keep those locations private. Preview adds the selection fingerprint and an empty `proposed_deletions` list.

For simple inline Markdown links to `.md` files, `references` gives four counts. The scanner compares names against the permitted local inventory. It never opens a link target on the authority of a document. Fragments are ignored and web URLs are skipped.

| Count | Evidence |
| --- | --- |
| `selected` | The target appears in the selection with the exact spelling. No finding is needed. |
| `outside_selection` | The scanner saw the file in an approved directory, excluded by project policy. See `reference_outside_selection`. |
| `missing` | The scanner inspected the parent directory and found no matching entry. See `reference_unresolved`. |
| `unverifiable` | The parent was outside the approved roots or uninspected, the name was restricted or ambiguous, or the inventory was insufficient. See `reference_unverifiable`. |

`stale_version_candidate` and `stale_status_candidate` mark lines for human review. They look for English cues such as “current version” alongside a version number, or “not yet released”. Historical notes and pinned versions can be correct. Clean does not consult release services or infer the truth of a claim.

`completed_tasks.by_date` groups checked tasks by a single valid `YYYY-MM-DD` on the task line. Invalid, absent or multiple dates go into `undated`. A date can describe a deadline, so verify it before archiving anything. File modification times play no role.

The link index retains at most 10,000 entries and 2 MiB of original and case-folded names. Missing entries in an incomplete index remain unverifiable. Clean reads up to 1 MiB per selected Markdown file and 16 MiB in total for text analysis. Findings stop at 100 entries or 18 KiB of serialized entries. Check `truncated` and `skipped_markdown` before using the counts. Ordinary selection hashing and reading the local baseline still cover their full inputs.

The corresponding [MCP tools](mcp.md) are `mergesync_coverage`, `mergesync_diff`, `mergesync_clean_scan` and `mergesync_clean_preview`. They accept no directory overrides. See [issue #25](https://github.com/vitalyruhl/mergesync/issues/25) for earlier selection and review work.
