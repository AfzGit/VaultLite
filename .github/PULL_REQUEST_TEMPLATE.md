## Summary

## Testing

- [ ] `./scripts/check.sh`
- [ ] `cargo build --locked && npm test` for UI changes
- [ ] Noted manual testing on affected platforms (Windows/macOS/Android) where applicable

## Safety

- [ ] No private vault content in commits or fixtures
- [ ] New server-rendered fields are escaped; vault text uses DOM text APIs
