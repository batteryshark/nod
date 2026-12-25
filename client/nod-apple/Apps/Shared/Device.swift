import CryptoKit
import Foundation
@preconcurrency import LocalAuthentication
import Security

/// The pairing in the Keychain, and signing with the two Secure Enclave keys it names.
enum Device {
  static let algorithm = "p256_mldsa65_v1"
  private static let label = Data("nod-composite-p256-mldsa65-v1".utf8)
  private static var item: [String: Any] {
    [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "Nod", kSecAttrAccount as String: "pairing"]
  }

  static func load() -> Pairing? {
    var found: CFTypeRef?
    let query = item.merging([kSecReturnData as String: true, kSecMatchLimit as String: kSecMatchLimitOne]) { $1 }
    guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data else { return nil }
    return try? JSONDecoder().decode(Pairing.self, from: data)
  }

  static func save(_ pairing: Pairing?) throws {
    SecItemDelete(item as CFDictionary)
    guard let pairing else { return }
    let status = SecItemAdd(item.merging([
      kSecValueData as String: try JSONEncoder().encode(pairing),
      kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    ]) { $1 } as CFDictionary, nil)
    guard status == errSecSuccess else {
      throw Trouble(message: "The Keychain refused the pairing (\(SecCopyErrorMessageString(status, nil) as String? ?? "\(status)")).")
    }
  }

  /// Using a key takes Face ID, Touch ID, or the device's passcode or password. The Secure Enclave enforces it, so
  /// nothing that clicks, and no other program, can answer in your place.
  private static func rule() throws -> SecAccessControl {
    guard let rule = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                                                     [.privateKeyUsage, .userPresence], nil) else {
      throw Trouble(message: "This device can't protect a key with Face ID, Touch ID or a password.")
    }
    return rule
  }

  /// New keys, as the server registers them. Only the public halves ever leave the device.
  static func makeKeys() throws -> (id: String, p256: Data, mldsa: Data, publicKey: String) {
    guard SecureEnclave.isAvailable else { throw Trouble(message: "Nod needs a device with a Secure Enclave.") }
    let rule = try rule()
    let p256 = try SecureEnclave.P256.Signing.PrivateKey(accessControl: rule)
    let mldsa = try SecureEnclave.MLDSA65.PrivateKey(accessControl: rule)
    return (UUID().uuidString.lowercased(), p256.dataRepresentation, mldsa.dataRepresentation,
            (Data([1]) + p256.publicKey.x963Representation + mldsa.publicKey.rawRepresentation).base64URL)
  }

  /// Ask once, then sign with both keys. Nil when the person said no.
  @MainActor
  static func sign(_ text: String, card: Card, option: Card.Option, reply: String?, pairing: Pairing) async throws -> [String: String]? {
    let person = LAContext()
    do {
      _ = try await person.evaluateAccessControl(rule(), operation: .useKeySign, localizedReason: "answer “\(plain(option.label, 100))” to “\(plain(card.title, 100))”")
    } catch let error as LAError where [.userCancel, .appCancel, .systemCancel, .authenticationFailed].contains(error.code) {
      return nil
    }
    let nonce = UUID().uuidString.lowercased()
    let at = Date().ISO8601Format(.init(includingFractionalSeconds: true))
    let digest = sha256(Data(("nod-card-v1\n" + text).utf8))
    let payload = signingText(card: card, digest: digest, option: option, text: reply, pairing: pairing, nonce: nonce, at: at, sha256: sha256)
    let p256 = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: pairing.p256, authenticationContext: person)
    let mldsa = try SecureEnclave.MLDSA65.PrivateKey(dataRepresentation: pairing.mldsa, authenticationContext: person)
    let signature = joinSignatures(p256: try p256.signature(for: label + [0] + payload).derRepresentation,
                                   mldsa: try mldsa.signature(for: payload, context: label))
    return ["key_id": pairing.keyId, "algorithm": algorithm, "nonce": nonce, "signed_at": at, "request_digest": digest, "signature": signature]
  }

  private static func sha256(_ data: Data) -> String { SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() }
}
