# Encrypted workflow

[Overview](../../README.md) · [Settings](../settings.md) · [Signed workflow](signed.md)

**Planned for v0.4.0.** The v0.3 development line supports [signed](signed.md) and [unsigned plaintext](insecure.md). This example describes the intended workflow. No encryption commands or key formats are available yet.

The plan allows an existing plaintext archive to migrate to encrypted storage. Disabling encryption requires an explicit dangerous-operation confirmation. A routine upgrade, missing key or failed read must never switch the archive to plaintext.

## Example with two recipients and a recovery key

A and B need to share private notes without giving the storage operator access to the contents.

1. Register A and B as recipients and add an independent recovery recipient. Store the recovery secret offline.
2. Decide whether to require [publisher signatures](signed.md) as well. Recipient access and publisher trust are separate settings.
3. A packages the selected files and encrypts the update for the authorized recipients. B verifies the required protection and decrypts locally before applying it.
4. A client without a valid recipient key must stop without changing its working files. An update below the configured protection level must also be rejected.
5. Test recovery into a fresh client with the original computer offline. Compare the restored files with the expected contents before relying on this setup.

## Limits

The plan keeps encryption optional and independent of signing. Existing plaintext revisions, local working files and earlier backups remain readable wherever they were stored. Protect local storage separately and plan migration of old snapshots before moving to less trusted storage.
