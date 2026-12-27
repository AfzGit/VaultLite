# Release checklist

- [ ] Add release notes under `## Unreleased` in `CHANGELOG.md`.
- [ ] Confirm CI is green on `main`.
- [ ] Run **Actions → Release → Run workflow** with the next semantic version (`v` prefix is optional).
- [ ] Confirm the release notes, desktop archives, and Android APK were published; smoke-test Windows and Linux archives.

Local alternative: run `node scripts/prepare-release.mjs <version>`, commit, tag, and push as documented in `README.md`.
