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
- [ ] With an alert showing, cut the iPhone off from the server (not from the internet) and open Nod: the alert is still there
- [ ] Approve and reject on each device: it asks for Face ID, Touch ID or the password, and `nod-verify` accepts the result against
      keys pinned from the admin page
- [ ] An ordinary choice and a typed reply don't ask
- [ ] Clearing an alert on one device clears it on the other
- [ ] Update both apps in place: they stay paired
- [ ] The Mac download opens on another Mac without a warning (`spctl --assess --type execute -vv Nod.app`)

## Cutting it

1. `scripts/prepare-release X.Y.Z` stamps the version and starts the notes. Write them, and the changelog entry.
2. Open a pull request with it. **Merging it publishes the release**: GitHub builds the server and publishes it, then adds the
   signed Mac app and sends the iPhone app to TestFlight. The apps can come an hour later, because GitHub is often out of Macs;
   it keeps asking by itself. If a server job fails, nothing is published; run it again from the Actions page.
3. On the server's VM: `sudo nodctl update`.

`client/app/tests/screens.mjs` makes the pictures in the README again.
