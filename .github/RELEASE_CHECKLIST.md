# Release checklist

The **Release** workflow automates version bumps, verification, desktop/Android builds, and publishing.

## Before releasing

- [ ] Add user-facing notes under `## Unreleased` in `CHANGELOG.md`.
- [ ] Confirm CI passes on `main` (`scripts/check.sh` + Playwright suite).
- [ ] Pick the next semantic version.

## Release

- [ ] Run **Actions → Release → Run workflow** with the version (no leading `v`).
- [ ] Confirm the release contains the changelog notes and all archives/APK.
- [ ] Smoke-test the Windows and Linux archives.

## Local alternative

```sh
node scripts/prepare-release.mjs 0.9.1
git add Cargo.toml Cargo.lock README.md CHANGELOG.md
git commit -m "chore(release): v0.9.1"
git tag -a v0.9.1 -m "VaultLite v0.9.1"
git push origin main && git push origin v0.9.1
```

The tag push verifies `scripts/verify-release.mjs` and publishes via the same workflow.
