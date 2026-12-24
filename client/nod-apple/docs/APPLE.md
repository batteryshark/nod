# Signing and distributing the Apple apps

The iPhone app is `com.batteryshark.Boop` and the Mac app `com.batteryshark.NodMac`. Keep the identifier of an installed app when
you update it: its push registration depends on it. `DEVELOPMENT_TEAM` is empty in the project; the scripts read
`NOD_APPLE_TEAM_ID`.

## Release builds (Developer ID + notarization)

The publishable macOS artifact is a Developer ID-signed, notarized, stapled
DMG produced by `scripts/release-macos`. Dev builds from
`scripts/build-macos-app` (Apple Development or ad-hoc signed) are testing
artifacts only — Gatekeeper blocks them on other machines.

One-time setup:

1. Create a **Developer ID Application** certificate: Xcode → Settings →
   Accounts → Manage Certificates → "+" → Developer ID Application (or via
   developer.apple.com → Certificates). Confirm with
   `security find-identity -v -p codesigning | grep "Developer ID"`.
2. Store notary credentials once, using an
   [app-specific password](https://support.apple.com/102654):

   ```bash
   xcrun notarytool store-credentials nod-notary \
     --apple-id you@example.com --team-id TEAMID
   ```

Then each release is one command:

```bash
scripts/release-macos 2.0.1
```

It rebuilds the app, signs inside-out with the hardened runtime,
notarizes and staples both the app and the DMG, verifies with `spctl`, and
writes `build/release/Nod-<version>.dmg` plus its SHA-256. The app is signed
without entitlements, same as the verified dev build.

The Mac app looks for a newer published release every six hours. When there is one, its menu bar icon offers
**Update to Nod X.Y.Z**: it downloads the DMG, checks that it is signed by the same team as the running app, swaps itself and
opens again. The DMG must be named `Nod-X.Y.Z.dmg`, as `release-macos` names it.

The first update of a copy you built yourself (Apple Development) to a released one (Developer ID) makes macOS ask for your
login password once, because the pairing in the Keychain belongs to the other certificate. Choose **Always Allow**.

## TestFlight

Apple requires an App Store Connect app record before uploaded builds can
appear in TestFlight. Create the app with bundle ID `com.batteryshark.Boop`,
then use a team App Store Connect API key to archive and upload from the
command line. A team key is preferred because the script allows Xcode to create
or update signing assets when automatic signing needs them.

Required local environment:

```bash
export APP_STORE_CONNECT_API_KEY_ID="..."
export APP_STORE_CONNECT_API_ISSUER_ID="..."
export APP_STORE_CONNECT_API_KEY_PATH="/path/to/AuthKey_....p8"
export NOD_APPLE_TEAM_ID="YOUR_TEAM_ID"
```

Then upload:

```bash
scripts/testflight-ios
```

By default, the script marks the upload as internal-TestFlight-only and uses a
UTC timestamp build number so each upload is accepted without editing project
files. To archive without uploading:

```bash
scripts/testflight-ios --archive-only
```

To allow the uploaded build to be distributed to external TestFlight testers
later:

```bash
scripts/testflight-ios --external
```

The script also accepts these optional overrides:

```bash
export NOD_MARKETING_VERSION="2.0.1"
export NOD_BUILD_NUMBER="202605271715"
export NOD_IOS_BUNDLE_ID="com.batteryshark.Boop"
```

TestFlight builds use production APNs tokens, so the Nod server that receives
paired TestFlight devices should use the production Apple APNs provider:

```bash
NOD_APNS_DIRECT_ENVIRONMENT=production
NOD_APNS_DIRECT_BUNDLE_ID=com.batteryshark.Boop
```

## Direct Ad-Hoc Installation and Renewal

For direct deployment without TestFlight, archive `NodIOS` in Release and export
locally for ad-hoc distribution using Xcode's automatic signing with the existing
paid Apple Developer team (`method: release-testing`). Preserve the installed
app's bundle identifier and production APNs entitlement so it stays paired.

Direct signing is not permanent and does not use TestFlight's 90-day build limit.
Inspect the actual exported provisioning profile and signing certificate for
their expiration dates; renew the required signing assets and export a newly
signed build before either expires. Install the exported app in place with
supported Xcode tooling (`xcrun devicectl device install app --device <device-id>
<path-to-Nod.app>`), without uninstalling, to preserve local data, keychain items,
and enrollment.

## Alerts

An alert's text comes through Apple and isn't signed, so an alert only opens its card. Answers are given in the app.

A phone gets its alerts from Apple. A Mac shows its own while Nod is running, by the same rules: muted channels, a pause,
and hidden text. Those settings belong to the device and are kept on the server.
