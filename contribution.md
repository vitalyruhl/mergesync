# Contributing to MergeSync

[Overview](README.md) · [Build and test](docs/build.md) · [Versions](Versions.md)

## When to open an issue

Open or link an issue before starting a feature, a breaking change, a change to permissions, storage or deletion behavior, or a substantial refactor. Describe the user problem, expected behavior and acceptance checks. Agree on scope with a maintainer before starting a large task.

A focused bug fix with a reproducible case, a test improvement or a small documentation correction can go directly to a pull request. Put the reproduction and expected result in the PR when there is no issue. Use a private reporting channel for suspected vulnerabilities. Never post credentials or sensitive project files.

## Test-driven development

Test-driven development is required for behavior changes and bug fixes.

1. Write a focused test that captures the new behavior or reproduces the defect. Run it against the original code and check that it fails for the expected reason.
2. Make the smallest change that passes the test.
3. Refactor with the test passing. Run the [applicable checks](docs/build.md#verification) and record the results. Include the failing and passing cases in the PR.
4. For changes involving storage, deletion or permissions, verify denied operations and compare unrelated files before and after the operation. Use disposable synthetic fixtures.

For a behavior-preserving refactor, establish coverage before changing the implementation. For documentation-only edits, check links and examples and clearly label planned functionality.

## Branches and integration

Reserve `main` for approved releases. Target `dev-v0.1.x` for development pull requests. Coordinate with the maintainer to keep one active task branch at a time. Start from the current integration branch. Avoid stacked or parallel task branches.

**Review precedes integration.** A maintainer reviews the current diff, tests, compatibility and documentation. Resolve feedback, obtain approval for the final revision and complete the applicable checks before merging. Recheck material changes after review. Direct contributions to `main` are outside the development workflow.

After merging, verify the integrated revision and applicable CI. Confirm the exact task branch tips are integrated before deleting local and remote task branches. Preserve `main` and `dev-v0.1.x`. Start the next task from the updated integration branch.

## Development versions

Until the first 1.0.0 release candidate, assign the next unused patch version to every testable branch and every subsequent code change, including fixes on the same branch. Update the package version in `Cargo.toml` and the matching entry in `Cargo.lock` together. Rebuilding unchanged code or editing documentation alone keeps the version. Reserve `0.1.0` for the first public CLI release on a trusted SMB share. After publication, attempt WinGet distribution and test an APT installation on Ubuntu before developing the optional MCP server for `0.2.0`. Follow the [roadmap](Versions.md) for subsequent milestones. After RC1, group changes into patch or minor releases.

Check `mergesync --version` on every test machine. Once the MCP server is available, compare its reported version with the CLI on each machine. Resolve any mismatch before running a shared test.

Group related changes in [Versions.md](Versions.md). Keep unreleased milestones separate from delivered builds.

## Pull request contents

Use the [review checklist](.github/CONTRIBUTING.md). Include the problem, scope, linked issue when required, tests and platform limits. Document any changes to file selection, deletion, recovery or compatibility. Keep local plans, personal configuration, real project data and machine-specific paths out of the submission.
