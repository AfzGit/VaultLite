## Summary

## Testing

- [ ] `./scripts/check.sh`
- [ ] `npm test` for UI changes after rebuilding with `cargo build --locked`
- [ ] Manual platform testing noted where applicable

## Safety

- [ ] No private vault content in commits or fixtures
- [ ] New server-rendered fields use `esc`; untrusted client text uses DOM text APIs
