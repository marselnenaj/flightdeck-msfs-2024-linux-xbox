## Summary

<!-- Describe what this change does and the concrete launcher or simulator behavior it enables or fixes. -->

## Verification

- [ ] `cargo +1.98.0 fmt --all -- --check`
- [ ] `cargo +1.98.0 clippy --locked --workspace --all-targets -- -D warnings`
- [ ] `cargo +1.98.0 test --locked --workspace`
- [ ] `cargo +1.98.0 run --locked -p flightdeck-tools -- source-check`
- [ ] Tested against synthetic fixtures and/or real runtime (specify versions and scope below)

<!-- Record what was tested and what remains untested. -->

## Security & Privacy Checklist

- [ ] No live credentials, tokens, keyring files, user prefixes, or personal filesystem paths included
- [ ] No new `unsafe_code` or production `.unwrap()` calls introduced
- [ ] Updated `docs/changelog.md` and English/German docs if user-visible behavior changed
