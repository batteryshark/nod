<p align="center">
  <img src="../../assets/nod-icon.png" width="180" alt="Nod">
</p>

# Nod for iPhone and Mac

A small Swift shell around [the shared interface](../app/README.md). It does what a web page can't: hold the token and the
Secure Enclave keys, ask for Face ID or Touch ID, keep the live connection, and show alerts, the badge and the menu bar
icon. There are no packages to fetch and nothing to generate.

| | |
| --- | --- |
| `Apps/Shared/Card.swift` | reads a card's text and builds what gets signed |
| `Apps/Shared/Device.swift` | the pairing in the Keychain, and signing |
| `Apps/Shared/Server.swift` | requests and the live connection |
| `Apps/Shared/Shell.swift` | connects all of that to the interface |
| `Apps/NodIOS`, `Apps/NodMac` | the two apps; the Mac one also updates itself (`Updater.swift`) |

It needs Xcode 26 or later, and iOS 26 or macOS 26: the first releases whose Secure Enclave holds ML-DSA keys.

## Build for this Mac

```bash
./scripts/build-macos-app
open build/DerivedData/Build/Products/Release/Nod.app
```

It signs with your Apple Development certificate if you have one. Without it, macOS asks for the Keychain and alerts again
after every build.

## Build for your iPhone

Open `Nod.xcodeproj`, choose the **NodIOS** target, and under *Signing & Capabilities* pick your team and give the app a
bundle identifier of your own. Connect the phone and run.

For alerts while the app is closed, the server pushes to Apple with your team's key and that same bundle identifier: see
[Push to the iPhone app](../../server/nod-server/README.md#push-to-the-iphone-app). A build run straight from Xcode gets
sandbox push tokens; TestFlight and ad hoc builds get production ones. Set `NOD_APNS_DIRECT_ENVIRONMENT` to match.

[docs/APPLE.md](docs/APPLE.md) covers TestFlight, installing without it, and the signed Mac release.

## License

[AGPL-3.0](../../LICENSE)
