# Interim releases are unsigned until a certificate exists

**Status:** Accepted (interim)

Issue: #123

## Decision

Publish the per-user ZIP without Authenticode signing while no code-signing
certificate is configured. The release workflow signs only when both
`WINDOWS_SIGNING_PFX_BASE64` and `WINDOWS_SIGNING_PFX_PASSWORD` exist in the
`windows-release` environment; otherwise it packages unsigned and the release
notes and `RUNNING.txt` say so plainly, with the published SHA-256 for
integrity. [Windows release distribution](windows-release-distribution.md)
remains the target: once a certificate exists, the same workflow signs.

The owner confirmed on 2026-12-08 that the app was never signed, so no
certificate exists to reuse.

## Alternatives

- **Keep the release blocked:** rejected by the owner; the user story is a
  runnable download for non-builders, and an unsigned ZIP delivers it.
- **Self-signed certificate:** rejected; Windows does not trust it, so users
  would still see the same warning with extra machinery.
- **Buy a certificate first:** left open; the signing step activates
  automatically when the secrets are added.

## Why

An unsigned build still installs per-user and runs; the only cost is the
SmartScreen "unknown publisher" warning on first run. Pretending a build is
signed, or withholding it entirely, serves the user worse than an honest
warning plus a checksum.
