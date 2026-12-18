import CryptoKit
import Foundation
import NodClientFFI

public enum NodSigningError: Error, LocalizedError {
    case missingSigningKey
    case secureEnclaveUnavailable

    public var errorDescription: String? {
        switch self {
        case .missingSigningKey:
            return "This device is missing its decision signing key."
        case .secureEnclaveUnavailable:
            return "Secure Enclave is required for Nod decision signing on this device."
        }
    }
}

/// What the Keychain holds for one server profile: the key id and the two
/// Secure Enclave key references (restorable handles, not private-key bytes).
public struct NodStoredSigningKey: Codable, Hashable, Sendable {
    public let keyId: String
    public let p256Key: String
    public let mldsa65Key: String

    public init(keyId: String, p256Key: String, mldsa65Key: String) {
        self.keyId = keyId
        self.p256Key = p256Key
        self.mldsa65Key = mldsa65Key
    }
}

/// The shape stored before decisions were signed with two keys. It cannot sign
/// anything the server accepts, so it reads as "no key": the profile enrolls
/// again and the new key replaces it.
private struct RetiredP256SigningKey: Decodable {
    let keyId: String
    let secureEnclaveKey: String
}

public final class NodSigningKeyStore {
    public static let algorithm = "p256_mldsa65_v1"

    private let keychain: any NodKeychainStoring
    private let signingKeys: any NodSecureEnclaveSigningKeyProvider

    public init(keychain: NodKeychainStore = NodKeychainStore()) {
        self.keychain = keychain
        self.signingKeys = CryptoKitSecureEnclaveSigningKeyProvider()
    }

    init(
        keychain: any NodKeychainStoring,
        signingKeys: any NodSecureEnclaveSigningKeyProvider
    ) {
        self.keychain = keychain
        self.signingKeys = signingKeys
    }

    /// Keychain account namespace for a server profile's decision-signing key.
    /// The single source for this literal — NodStore and the Secure Enclave
    /// signer both key off it.
    public static func account(for profileId: String) -> String {
        "decisionSigningKey.\(profileId)"
    }

    public func signingKey(account: String) throws -> NodDeviceSigningKey {
        let stored = try loadOrCreate(account: account)
        let privateKey = try restorePrivateKey(from: stored)
        return try deviceSigningKey(stored: stored, privateKey: privateKey)
    }

    /// The existing key for `account`, or nil if none is stored. Unlike
    /// `signingKey(account:)` this never creates a key — used to answer "is this
    /// profile enrolled?" without provisioning.
    public func existingSigningKey(account: String) -> NodDeviceSigningKey? {
        guard let stored = try? load(account: account),
              let privateKey = try? restorePrivateKey(from: stored) else {
            return nil
        }
        return try? deviceSigningKey(stored: stored, privateKey: privateKey)
    }

    /// Sign already-canonicalized payload bytes with both Secure Enclave keys
    /// for `account`. The shared Rust runtime builds the canonical decision
    /// payload (`build_decision_signature`), says what each key signs, and packs
    /// the result; the only thing that happens in Swift is the two hardware
    /// signatures. Returns the base64url composite signature.
    public func signPayload(_ payload: Data, account: String) throws -> String {
        let stored = try load(account: account)
        let privateKey = try restorePrivateKey(from: stored)
        return try composeSignature(
            p256Der: privateKey.p256SignatureDER(for: p256SigningInput(payload: payload)),
            mldsa65: privateKey.mldsa65Signature(for: payload, context: mldsa65SigningContext())
        )
    }

    public func delete(account: String) throws {
        try keychain.delete(account: account)
    }

    private func loadOrCreate(account: String) throws -> NodStoredSigningKey {
        do {
            let existing = try load(account: account)
            return existing
        } catch NodSigningError.missingSigningKey {
            return try create(account: account)
        }
    }

    private func create(account: String) throws -> NodStoredSigningKey {
        let privateKey = try signingKeys.generate()
        // Secure Enclave keys expose a restorable key reference, not raw private-key bytes.
        let stored = NodStoredSigningKey(
            keyId: UUID().uuidString.lowercased(),
            p256Key: privateKey.p256DataRepresentation.base64URLEncodedString(),
            mldsa65Key: privateKey.mldsa65DataRepresentation.base64URLEncodedString()
        )
        let data = try JSONEncoder().encode(stored)
        try keychain.save(data.base64EncodedString(), account: account)
        return stored
    }

    private func load(account: String) throws -> NodStoredSigningKey {
        guard let encoded = try keychain.load(account: account),
              let data = Data(base64Encoded: encoded) else {
            throw NodSigningError.missingSigningKey
        }
        do {
            return try JSONDecoder().decode(NodStoredSigningKey.self, from: data)
        } catch {
            if (try? JSONDecoder().decode(RetiredP256SigningKey.self, from: data)) != nil {
                throw NodSigningError.missingSigningKey
            }
            throw error
        }
    }

    private func restorePrivateKey(from stored: NodStoredSigningKey) throws -> any NodSecureEnclaveSigningPrivateKey {
        try signingKeys.restore(
            p256DataRepresentation: Data(base64URLEncoded: stored.p256Key),
            mldsa65DataRepresentation: Data(base64URLEncoded: stored.mldsa65Key)
        )
    }

    private func deviceSigningKey(
        stored: NodStoredSigningKey,
        privateKey: any NodSecureEnclaveSigningPrivateKey
    ) throws -> NodDeviceSigningKey {
        NodDeviceSigningKey(
            keyId: stored.keyId,
            algorithm: Self.algorithm,
            publicKey: try composePublicKey(
                p256: privateKey.p256PublicKeyX963Representation,
                mldsa65: privateKey.mldsa65PublicKeyRawRepresentation
            )
        )
    }

}

protocol NodKeychainStoring: AnyObject {
    func save(_ value: String, account: String) throws
    func load(account: String) throws -> String?
    func delete(account: String) throws
}

extension NodKeychainStore: NodKeychainStoring {}

/// A device signing key is a pair: a P-256 key and an ML-DSA-65 key, both held
/// in the Secure Enclave. A decision carries a signature from each.
protocol NodSecureEnclaveSigningKeyProvider {
    func generate() throws -> any NodSecureEnclaveSigningPrivateKey
    func restore(
        p256DataRepresentation: Data,
        mldsa65DataRepresentation: Data
    ) throws -> any NodSecureEnclaveSigningPrivateKey
}

protocol NodSecureEnclaveSigningPrivateKey {
    var p256DataRepresentation: Data { get }
    var mldsa65DataRepresentation: Data { get }
    var p256PublicKeyX963Representation: Data { get }
    var mldsa65PublicKeyRawRepresentation: Data { get }

    func p256SignatureDER(for data: Data) throws -> Data
    func mldsa65Signature(for data: Data, context: Data) throws -> Data
}

struct CryptoKitSecureEnclaveSigningKeyProvider: NodSecureEnclaveSigningKeyProvider {
    func generate() throws -> any NodSecureEnclaveSigningPrivateKey {
        guard SecureEnclave.isAvailable else {
            throw NodSigningError.secureEnclaveUnavailable
        }
        // Both keys take CryptoKit's default access policy (usable after first
        // unlock, this device only), so a decision can be signed from a
        // notification while the device is locked, exactly as before.
        return CryptoKitSecureEnclaveSigningPrivateKey(
            p256: try SecureEnclave.P256.Signing.PrivateKey(),
            mldsa65: try SecureEnclave.MLDSA65.PrivateKey()
        )
    }

    func restore(
        p256DataRepresentation: Data,
        mldsa65DataRepresentation: Data
    ) throws -> any NodSecureEnclaveSigningPrivateKey {
        guard SecureEnclave.isAvailable else {
            throw NodSigningError.secureEnclaveUnavailable
        }
        return CryptoKitSecureEnclaveSigningPrivateKey(
            p256: try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: p256DataRepresentation),
            mldsa65: try SecureEnclave.MLDSA65.PrivateKey(dataRepresentation: mldsa65DataRepresentation)
        )
    }
}

private struct CryptoKitSecureEnclaveSigningPrivateKey: NodSecureEnclaveSigningPrivateKey {
    let p256: SecureEnclave.P256.Signing.PrivateKey
    let mldsa65: SecureEnclave.MLDSA65.PrivateKey

    var p256DataRepresentation: Data { p256.dataRepresentation }
    var mldsa65DataRepresentation: Data { mldsa65.dataRepresentation }
    var p256PublicKeyX963Representation: Data { p256.publicKey.x963Representation }
    var mldsa65PublicKeyRawRepresentation: Data { mldsa65.publicKey.rawRepresentation }

    func p256SignatureDER(for data: Data) throws -> Data {
        try p256.signature(for: data).derRepresentation
    }

    func mldsa65Signature(for data: Data, context: Data) throws -> Data {
        try mldsa65.signature(for: data, context: context)
    }
}

private extension Data {
    init(base64URLEncoded value: String) throws {
        var base64 = value.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        let padding = (4 - base64.count % 4) % 4
        if padding > 0 {
            base64.append(String(repeating: "=", count: padding))
        }
        guard let data = Data(base64Encoded: base64) else {
            throw NodSigningError.missingSigningKey
        }
        self = data
    }

    func base64URLEncodedString() -> String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}
