# Releasing

## Checks that need no hands

```bash
cargo test --workspace --locked
cargo fmt --check && cargo clippy --all-targets -- -D warnings
cargo build -p nod-server -p nod-verify
(cd server/nod-server/admin-tests && npm ci && npx playwright install chromium && npm test)
(cd client/app/tests && npm ci && npx playwright install chromium && npm test)
server/nod-server/scripts/nod-smoke
```

CI runs these and compiles both Apple apps.

## Checks on real devices

- [ ] Pair an iPhone with its camera and a Mac by typing the code
- [ ] A card arrives with the iPhone app closed; tapping the alert opens that card and the app stays open
- [ ] Approve and reject on each device: it asks for Face ID, Touch ID or the password, and `nod-verify` accepts the result against
      keys pinned from the admin page
- [ ] An ordinary choice and a typed reply don't ask
- [ ] Clearing an alert on one device clears it on the other
- [ ] Update both apps in place: they stay paired
- [ ] The Mac download opens on another Mac without a warning (`spctl --assess --type execute -vv Nod.app`)

## Cutting it

`scripts/cut-release VERSION` runs the checks, stamps the version, commits, builds the notarized Mac app, tags and pushes,
waits for the draft release, then adds the Mac app with its checksum. If it stops, run it again: it carries on. `--help` lists
the options for a dry run, TestFlight and publishing.

Then open every download link on the draft once, check one file with `shasum -c SHA256SUMS`, and publish.

`client/app/tests/screens.mjs` makes the pictures in the README again.
