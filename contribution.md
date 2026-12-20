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

Open your pull request against `main` and keep it focused on one change. If you contribute from a fork, select this repository’s `main` as the base branch and your fork’s topic branch as the source.

We reserve `main` for approved releases. A maintainer may change the base branch to the appropriate development branch before review. If the base changes, check the updated diff and rerun the applicable tests against the new base.

**Review precedes integration.** A maintainer reviews the changes, test results, compatibility and documentation. Resolve review comments and make sure all applicable checks pass. The maintainer must approve the final revision before integration. Accepted contributions ship in a future release.

## Development versions

The minor version follows the active development line. On `dev-v0.3.x` use `0.3.0-dev.N` and reserve `0.3.0` for the release. The suffix is the test build counter. Use the next unused number whenever changed code goes to another participant for testing, including a fix on the same branch or a new cross-client CI run with changed code. For example, `0.3.0-dev.1` is followed by `0.3.0-dev.2`. Local iterations within one candidate, unchanged reruns, rebuilds and documentation edits keep the version. Start the next minor line at `0.4.0-dev.1`. Increment the regular patch for maintenance releases. Keep `Cargo.toml` and `Cargo.lock` aligned.

Check `mergesync --version` and `mergesync-mcp --version` on every test machine using both programs. Compare the running server's initialization version with the CLI as well. Resolve any mismatch before running a shared test.

Group related changes in [Versions.md](Versions.md). Keep unreleased milestones separate from delivered builds.

## Pull request contents

Use the [review checklist](.github/CONTRIBUTING.md). Include the problem, scope, linked issue when required, tests and platform limits. Document any changes to file selection, deletion, recovery or compatibility. Keep local plans, personal configuration, real project data and machine-specific paths out of the submission.
