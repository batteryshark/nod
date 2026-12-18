import CryptoKit
import Foundation
import NodClientFFI
import XCTest

@testable import NodKit

final class NodSigningKeyStoreTests: XCTestCase {
  func testSigningKeyCreatesSecureEnclaveBackedKeyPair() throws {
    let keychain = TestKeychainStore()
    let provider = TestSecureEnclaveSigningKeyProvider()
    let store = NodSigningKeyStore(keychain: keychain, signingKeys: provider)

    let signingKey = try store.signingKey(account: "decisionSigningKey.test")

    XCTAssertEqual(signingKey.algorithm, NodSigningKeyStore.algorithm)
    XCTAssertNoThrow(try NodClientFFI.validatePublicKey(publicKey: signingKey.publicKey))
    XCTAssertEqual(provider.generateCount, 1)

    // The Keychain holds the two key references, never private-key bytes.
    let key = try XCTUnwrap(provider.generated.first)
    let stored = try storedJSON(from: keychain.value(for: "decisionSigningKey.test"))
    XCTAssertEqual(Set(stored.keys), ["keyId", "p256Key", "mldsa65Key"])
    XCTAssertEqual(stored["p256Key"] as? String, base64URL(key.p256DataRepresentation))
    XCTAssertEqual(stored["mldsa65Key"] as? String, base64URL(key.mldsa65DataRepresentation))

    // Loading again restores the same pair instead of minting a new one.
    XCTAssertEqual(try store.signingKey(account: "decisionSigningKey.test"), signingKey)
    XCTAssertEqual(provider.generateCount, 1)
  }

  func testSigningKeyDoesNotReplaceInvalidStoredKey() throws {
    let account = "decisionSigningKey.invalid"
    let keychain = TestKeychainStore()
    keychain.values[account] = try keychainValue(for: ["unexpected": "shape"])
    let provider = TestSecureEnclaveSigningKeyProvider()
    let store = NodSigningKeyStore(keychain: keychain, signingKeys: provider)

    XCTAssertThrowsError(try store.signingKey(account: account))
    XCTAssertEqual(provider.generateCount, 0)
    XCTAssertNotNil(try storedJSON(from: keychain.value(for: account))["unexpected"])
  }

  /// A key stored before decisions carried two signatures cannot sign anything
  /// the server accepts: it reads as not enrolled, and enrolling replaces it.
  func testRetiredP256KeyReadsAsMissingAndIsReplacedOnEnrollment() throws {
    let account = "decisionSigningKey.retired"
    let keychain = TestKeychainStore()
    keychain.values[account] = try keychainValue(
      for: ["keyId": "old-key", "secureEnclaveKey": "b2xkLXNlLWJsb2I"])
    let provider = TestSecureEnclaveSigningKeyProvider()
    let store = NodSigningKeyStore(keychain: keychain, signingKeys: provider)

    XCTAssertNil(store.existingSigningKey(account: account))
    XCTAssertThrowsError(try store.signPayload(Data("payload".utf8), account: account))
    XCTAssertEqual(provider.generateCount, 0)

    let enrolled = try store.signingKey(account: account)
    XCTAssertNotEqual(enrolled.keyId, "old-key")
    XCTAssertEqual(provider.generateCount, 1)
    XCTAssertEqual(store.existingSigningKey(account: account), enrolled)
  }
}

private final class TestKeychainStore: NodKeychainStoring {
  var values: [String: String] = [:]

  func save(_ value: String, account: String) throws {
    values[account] = value
  }

  func load(account: String) throws -> String? {
    values[account]
  }

  func delete(account: String) throws {
    values.removeValue(forKey: account)
  }

  func value(for account: String) throws -> String {
    try XCTUnwrap(values[account])
  }
}

/// Software keys standing in for the Secure Enclave: real P-256 and ML-DSA-65,
/// restorable from their raw representations.
final class SoftwareSigningKeyProvider: NodSecureEnclaveSigningKeyProvider {
  private(set) var generated: [SoftwareSigningKey] = []
  var generateCount: Int { generated.count }

  func generate() throws -> any NodSecureEnclaveSigningPrivateKey {
    let key = SoftwareSigningKey(p256: P256.Signing.PrivateKey(), mldsa65: try MLDSA65.PrivateKey())
    generated.append(key)
    return key
  }

  func restore(
    p256DataRepresentation: Data,
    mldsa65DataRepresentation: Data
  ) throws -> any NodSecureEnclaveSigningPrivateKey {
    SoftwareSigningKey(
      p256: try P256.Signing.PrivateKey(rawRepresentation: p256DataRepresentation),
      mldsa65: try MLDSA65.PrivateKey(seedRepresentation: mldsa65DataRepresentation, publicKey: nil)
    )
  }
}

struct SoftwareSigningKey: NodSecureEnclaveSigningPrivateKey {
  let p256: P256.Signing.PrivateKey
  let mldsa65: MLDSA65.PrivateKey

  var p256DataRepresentation: Data { p256.rawRepresentation }
  var mldsa65DataRepresentation: Data { mldsa65.seedRepresentation }
  var p256PublicKeyX963Representation: Data { p256.publicKey.x963Representation }
  var mldsa65PublicKeyRawRepresentation: Data { mldsa65.publicKey.rawRepresentation }

  func p256SignatureDER(for data: Data) throws -> Data {
    try p256.signature(for: data).derRepresentation
  }

  func mldsa65Signature(for data: Data, context: Data) throws -> Data {
    try mldsa65.signature(for: data, context: context)
  }
}

private typealias TestSecureEnclaveSigningKeyProvider = SoftwareSigningKeyProvider

private func keychainValue<Value: Encodable>(for value: Value) throws -> String {
  try JSONEncoder().encode(value).base64EncodedString()
}

private func storedJSON(from value: String) throws -> [String: Any] {
  let data = try XCTUnwrap(Data(base64Encoded: value))
  let json = try JSONSerialization.jsonObject(with: data)
  return try XCTUnwrap(json as? [String: Any])
}

private func base64URL(_ data: Data) -> String {
  data.base64EncodedString()
    .replacingOccurrences(of: "+", with: "-")
    .replacingOccurrences(of: "/", with: "_")
    .replacingOccurrences(of: "=", with: "")
}
