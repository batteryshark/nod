# Signing and distributing the Apple apps

The iPhone app is `com.batteryshark.Boop` and the Mac app `com.batteryshark.NodMac`. Keep the identifier of an installed app when
you update it: its push registration depends on it. `DEVELOPMENT_TEAM` is empty in the project; a release gets the team from
GitHub.

## Releases

GitHub's Macs build, sign and publish both apps ([release.yml](../../../.github/workflows/release.yml)); see
[Releasing](../../../docs/release-checklist.md). The keys are secrets of the repository's `release` environment, which only `main`
can use:

| Secret | What it is |
| --- | --- |
| `ASC_KEY_P8`, `ASC_KEY_ID`, `ASC_ISSUER_ID` | A **team** key from App Store Connect → Users and Access → Integrations, with the **Admin** role: signing for TestFlight with Apple's own certificate needs it |
| `APPLE_TEAM_ID` | The team's ID |
| `DEVELOPER_ID_P12`, `DEVELOPER_ID_P12_PASSWORD` | The Developer ID Application certificate with its private key, base64 of a `.p12`. It lasts five years, and only the account holder can make one |

To try the keys without a release, run the Release workflow by hand: it notarizes the Mac app and sends the iPhone app to
TestFlight.

### The Mac app

`scripts/release-macos` signs the app with the hardened runtime, notarizes and staples the app and its DMG, and checks both with
`spctl`. The app is signed without entitlements; it needs none. Builds from `scripts/build-macos-app` are for this Mac only:
Gatekeeper blocks them elsewhere.

The Mac app looks for a newer published release every six hours. When there is one, its menu bar icon offers
**Update to Nod X.Y.Z**: it downloads the DMG, checks that it is signed by the same team as the running app, swaps itself and
opens again. The DMG must be named `Nod-X.Y.Z.dmg`, as `release-macos` names it.

The first update of a copy you built yourself (Apple Development) to a released one (Developer ID) makes macOS ask for your
login password once, because the pairing in the Keychain belongs to the other certificate. Choose **Always Allow**.

### The iPhone app

`scripts/testflight-ios` uploads it for internal testers. Apple holds that certificate, so nothing on our side expires. TestFlight
needs an app record for `com.batteryshark.Boop` in App Store Connect and an internal group that gets every build.

A TestFlight build stops working after 90 days. When the newest release is over 45 days old, the Release workflow uploads the
same version again each month.

TestFlight builds use production APNs tokens, so the Nod server that receives
paired TestFlight devices should use the production Apple APNs provider:

```bash
NOD_APNS_DIRECT_ENVIRONMENT=production
NOD_APNS_DIRECT_BUNDLE_ID=com.batteryshark.Boop
```

## Building on Linux

`scripts/build-apple-apps` builds both apps without a Mac, in under a minute, from the same Xcode project:
`client/nod-apple/build/linux/Nod-<version>.ipa` and `.dmg`, unsigned. `scripts/send-apple-apps iphone` gets the iPhone app into
TestFlight and `scripts/send-apple-apps mac` gets the Mac app notarized. Each explains itself at the top. Releases don't use them
yet.

The signing keys aren't on the Linux machine. `send-apple-apps` hands the unsigned app to the owner's Tool Vault, a separate
machine that holds the keys: it checks that the file is Nod, asks the owner on Nod, then signs it and sends it to Apple.

They need a private folder, `~/.local/share/apple-sdk` (or `$APPLE_SDK`), which must never go into a repository, an image or an
upload:

- `tools`: made by `scripts/apple-tools/install`, with fixed versions.
- `Xcode.app`: the parts of Xcode that hold Apple's SDKs. Run this on a Mac with Xcode, with your Linux machine's name in place of
  `LINUX`, and again after a new Xcode:

```bash
cd "$(xcode-select -p)/../.." && COPYFILE_DISABLE=1 tar --no-xattrs --exclude prebuilt-modules -czf - Contents/{Info,version}.plist Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/{swift,swift_static,clang} Contents/Developer/Platforms/{iPhoneOS,MacOSX}.platform/{Info.plist,version.plist,Developer/SDKs} | ssh LINUX 'mkdir -p ~/.local/share/apple-sdk && cd ~/.local/share/apple-sdk && rm -rf new && mkdir new && tar --warning=no-unknown-keyword -xzf - -C new && [ -d new/Contents/Developer/Platforms/iPhoneOS.platform ] && rm -rf Xcode.app && mv new Xcode.app'
```

The build doesn't have the network. The same commit with the same `NOD_BUILD_NUMBER` gives the same two apps, byte for byte.

## Alerts

An alert's text comes through Apple and isn't signed, so an alert only opens its card. Answers are given in the app.

A phone gets its alerts from Apple. A Mac shows its own while Nod is running, by the same rules: muted channels, a pause,
and hidden text. Those settings belong to the device and are kept on the server.
