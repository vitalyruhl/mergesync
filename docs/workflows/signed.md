# Signed workflow

[Overview](../../README.md) · [Settings](../settings.md) · [Encrypted workflow](encrypted.md)

**Planned for v0.2.0.** The current CLI supports only [unsigned plaintext](insecure.md). The following example describes the intended behavior. Command names and key formats remain open.

## Example with two trusted publishers

A team wants both computers to read project notes. Each computer should be able to check who published a snapshot and whether anyone changed it.

1. Give A and B separate signing identities. Keep private keys off the shared target.
2. Exchange and verify the public identities through an independent trusted channel. Approve both publishers for the project.
3. A publishes newly selected notes with a signature covering the project, revision, predecessor and package digest.
4. B verifies the signature, publisher and expected history before applying any files. B signs its own return update.
5. If the signer is unknown or verification fails, stop and leave the working files unchanged. Verify key changes independently before retrying.

## Limits

Signatures leave the notes readable to storage readers. Use [encryption](encrypted.md) when confidentiality is required. Existing unsigned revisions retain their original trust status. The release plan calls for signing by default on new projects, with an explicit choice of unsigned mode on trusted storage.
