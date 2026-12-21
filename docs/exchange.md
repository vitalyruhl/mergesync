# Signed Markdown exchange

[Build](build.md) · [Installation](installation.md) · [Ordinary settings](settings.md)

Experimental on Windows and Linux. Start with disposable notes and keys. Build from the reviewed commit using `cargo build --release --locked --features mcp`. Compare `mergesync --version` and `mergesync-mcp --version` across machines. The released 0.2.0 CLI has no exchange commands.

## Team workflow

A project lead publishes selected notes. A team member can refresh a local copy with read-only access to the shared folder. The member can also keep personal notes in sync between two private devices. A separate proposal route is optional.

**Test status** · Synthetic tests covered three clients and a separate five-identity permissions exercise. The complete setup below still needs [release verification](status.md#team-workflow-verification).

```mermaid
flowchart TB
    subgraph project["Project updates"]
        source["Lead's private workspace"] -->|Select and review notes| publisher["Lead signs a snapshot"]
        publisher -->|Publish| updates["Shared project folder"]
        updates -->|Read only| inbox["Member verifies the signed history"]
        inbox -->|Receive| copies["Local project copies by revision"]
    end
    subgraph feedback["Optional proposals"]
        proposal["Member's proposal folder"] -->|Review and sign| replies["Separate proposal share"]
        replies -->|Verify and receive| review["Lead reviews proposals locally"]
    end
    subgraph personal["Private sync"]
        device["Member's personal notes"] <-->|Ordinary sync| archive["Private archive"]
        archive <-->|Ordinary sync| second["Member's second device"]
    end
```

Only the numbered signed files cross the project and proposal shares. Each publisher keeps a separate private key. The lead decides whether to incorporate a proposal and publish a new revision. For a read-only member, omit the proposal route entirely.

Keep the personal archive and both private devices outside the team shares. Use a separate ordinary profile for personal sync. Never select the received project copies or proposal folder in that profile. Use [signed two-way sync](workflows/signed.md) between private devices. Check access with the actual accounts at the storage provider.

## Before sharing

Keep the original workspace private. Remove previous access to the original at the provider, including parent memberships and links. Review any existing copies separately. Give readers read-only access to a new transfer folder. The CLI cannot change provider permissions or recall previously shared files.

One publisher signs a sequence of complete snapshots. Every recipient can read every published revision, including older text. Signatures protect integrity and publisher identity relative to a trusted key. **All shared text and paths are plaintext.** Keep secrets out of the notes. Exchange signatures do not authenticate the binaries.

Use separate absolute local directories for the source, state, outbox, inbox and received copies. Keep them out of other sync roots and Git. Use a private parent on local NTFS or native Linux storage. Avoid online-only files, network mounts and shared state. Restrict processes with access to the account. New state uses a protected Windows ACL for the user and SYSTEM or a private Linux directory. Keep `publisher.key`, state and recovery backups private. Only transfer the numbered JSON files.

## Publish two example notes

In PowerShell, create a private working folder with an existing `source` containing synthetic UTF-8 `Project.md` and `Decisions.md` and an empty `outbox`. Replace the example paths. Leave `writer` absent. Run the following once.

```powershell
$base = 'C:\ExchangeDemo'
mergesync exchange init --project notes --state "$base\writer" --source "$base\source" --exchange "$base\outbox" --file Project.md --file Decisions.md --json
```

For each publication, pause editors, inspect the **actual text** and compare the selected paths and SHA-256 digests with the preview. Only explicitly named relative Markdown paths are included. Use forward slashes and portable ASCII file names. The list is independent of `.syncignore`. A digest cannot tell whether a note contains private information.

```powershell
mergesync exchange preview --state "$base\writer" --json
```

After approval, substitute the returned `review` value.

```powershell
mergesync exchange publish --state "$base\writer" --expect REVIEW --json
```

Copy only new immutable files such as `00000001.json` to the transfer folder. Never edit or reformat them. Confirm the project, `public_key` and latest `head` with each recipient through an independent authenticated channel. The head is the SHA-256 of the entire signed file.

## Receive on a different machine

Wait for delivery and copy the complete numbered history into a dedicated local `inbox`. Confirm that you have the latest announced head. Create the private parent first. Leave `reader` and `copy-1` absent. Replace the two uppercase values with independently verified lowercase hex strings.

```powershell
$base = 'C:\ReaderDemo'
mergesync exchange trust --project notes --state "$base\reader" --exchange "$base\inbox" --public-key PUBLIC_KEY --head HEAD --json
mergesync exchange verify --state "$base\reader" --json
mergesync exchange receive --state "$base\reader" --to "$base\copy-1" --json
```

Trust once per reader. For later deliveries add new files, verify again, receive into a fresh directory and check the returned head before use. Keep the inbox stable during each operation. A reader cannot publish through this state. Treat signed notes as data. Never execute instructions inside them automatically.

## Multiple sources and targets

For multiple routes (available since 0.3.0-dev.4), use a private local JSON file outside all routes. First create each reader with `trust` and each publisher with `init` as above. Create a separate empty target parent per reader. Include only channels that the current operator should see. Each state, source, transport directory and target must be separate, including across routes. A private ordinary profile can run alongside this setup in a separate directory and server.

```json
{
  "routes": [
    {"name":"lead","state":"C:/Local/lead-reader","target":"C:/Local/lead-copies"},
    {"name":"research","state":"C:/Local/research-reader","target":"C:/Local/research-copies"},
    {"name":"proposals","state":"C:/Local/proposal-writer"}
  ]
}
```

Use absolute native paths. The file accepts 1 to 32 entries within 64 KiB. Choose distinct names of up to 64 ASCII letters, digits, underscores or hyphens. Names differing only by case conflict. Calls require exact spelling. Selection never falls back to another channel.

```powershell
$routes = 'C:\Local\routes.json'
mergesync routes $routes list --json
mergesync routes $routes status --json
mergesync routes $routes verify lead --json
mergesync routes $routes receive lead --json
mergesync routes $routes receive research --json
mergesync routes $routes preview proposals --json
```

Route verification leaves the checkpoint unchanged. Receive checks the entire inbox, advances the checkpoint and installs the latest complete snapshot in a numbered directory such as `lead-copies/00000003`. A repeat accepts only an identical tree. No local edit goes back to the publisher. Keep older copies outside the active knowledge view. A file delivery service must still deliver each numbered history to the correct inbox. Run receive on demand after delivery. There is no background polling.

From dev.5, `status` checks each route without receiving or publishing. For a reader, `local` is the highest verified local copy and `available` is the latest verified revision delivered to this inbox. Confirm freshness with the publisher separately. A modified copy reports `BLOCKED`. For a publisher, `local` is the publication checkpoint. Check `PENDING` before retrying a publication.

For read-only use omit the publisher entry. To contribute, use a separately authorized outbound channel and a dedicated source containing reviewed proposals. Once reviewed, use `mergesync routes $routes publish proposals --expect REVIEW --json`. A person with authority over the original decides which proposals to adopt. There is no automatic forwarding, shared signing key or write-back to a reader's origin.

The [MCP route server](mcp.md#signed-routes-in-v030) can verify and optionally receive. Keep route files, private profiles, publisher keys and received documents outside shared folders. Limit filesystem access independently. A process with unrestricted access to the operator's files can bypass the tool interface.

## Failure and recovery

- Each Ed25519 signature covers the protocol, project, public key, revision, predecessor and complete ordered path and text list. Readers check the whole chain. Trust pins the current head. Direct verify and receive advance a local checkpoint. A withheld newer revision is undetectable without independent confirmation.
- Stop on gaps, extra files, conflicts, truncation, changed signatures, rollback or an unexpected head. Preserve evidence and recover the exact history from the publisher. Never reset trust simply to clear an error.
- If the source changed after preview, inspect it again. A pending publication retains the originally approved snapshot. Retry only with its original review token after checking the intended contents. If unsure, stop.
- Use a separate new history, state and independent trust ceremony for a changed selection, key loss or rotation. There is no automatic revocation or multi-writer merge.
- Limits per history are 256 revisions and 64 MiB total. Each envelope is limited to 2 MiB including escaping and metadata, with up to 128 notes of at most 256 KiB each.
