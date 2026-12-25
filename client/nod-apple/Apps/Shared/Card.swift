import Foundation

/// A card as the server wrote it. The device signs these exact characters and reads the choices from them, so what
/// is on screen, what is signed and what is asked for can't differ.
struct Card: Decodable {
  struct Option: Decodable {
    let id: String
    let label: String
    let kind: String
    /// Yes and no are signed, note included, and need Face ID, Touch ID or the password.
    var mustBeSigned: Bool { ["approve", "approve_with_text", "reject", "reject_with_text"].contains(kind) }
  }
  let id: String
  let title: String
  let options: [Option]
}

/// What a device needs to talk to its server and sign for it. The two keys are Secure Enclave handles.
struct Pairing: Codable, Sendable {
  var server: String
  var token: String
  var user: String
  var device: String
  var keyId: String
  var p256: Data
  var mldsa: Data
}

/// The layout both signatures cover, `nod-decision-v1`. Every character counts; docs/signing.md has it too.
func signingText(card: Card, digest: String, option: Card.Option, text: String?, pairing: Pairing, nonce: String,
                 at: String, sha256: (Data) -> String) -> Data {
  Data("""
    nod-decision-v1
    request_id:\(card.id)
    request_digest:\(digest)
    option_id:\(option.id)
    option_kind:\(option.kind)
    user_id:\(pairing.user)
    device_id:\(pairing.device)
    key_id:\(pairing.keyId)
    nonce:\(nonce)
    signed_at:\(at)
    text_sha256:\(sha256(Data((text ?? "").trimmingCharacters(in: .whitespacesAndNewlines).utf8)))

    """.utf8)
}

/// `0x01`, the P-256 signature's length in two bytes, that signature, the ML-DSA-65 signature.
func joinSignatures(p256 der: Data, mldsa: Data) -> String {
  (Data([1, UInt8(der.count >> 8), UInt8(der.count & 0xff)]) + der + mldsa).base64URL
}

extension Data {
  var base64URL: String {
    base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: "=", with: "")
  }
}

/// Characters nobody can see, or that turn the text around them, are spelled out as on the card itself (`plain` in
/// markdown.js). Those that are part of an emoji stay. A cut shows as "…".
func plain(_ text: String, _ limit: Int) -> String {
  let all = Array(text.unicodeScalars), kinds: [Unicode.GeneralCategory] = [.control, .format, .lineSeparator, .paragraphSeparator]
  let emoji = { (i: Int) -> Bool in all.indices.contains(i) && all[i].value > 0x7f && all[i].properties.isEmoji }
  let selects = { (i: Int) -> Bool in i >= 0 && (all[i] == "\u{FE0E}" || all[i] == "\u{FE0F}") }
  var shown = ""
  for (i, c) in all.enumerated() {
    let unseen = kinds.contains(c.properties.generalCategory) || c.properties.isDefaultIgnorableCodePoint || c == "\u{2800}"
    let joins = c == "\u{200D}" && emoji(i + 1) && (emoji(i - 1) || (selects(i - 1) && emoji(i - 2)))
    let keycap = i > 0 && i + 1 < all.count && all[i + 1] == "\u{20E3}" && "0123456789#*".unicodeScalars.contains(all[i - 1])
    let fine = !unseen || c == "\t" || c == "\n" || c == "\r" || joins || (selects(i) && (emoji(i - 1) || keycap))
    shown += fine ? String(c) : "‹U+" + String(format: "%04X", c.value) + "›"
  }
  return shown.count > limit ? shown.prefix(limit - 1) + "…" : shown
}

/// "nod.example.net" and "https://nod.example.net/" are the same server.
func serverAddress(_ typed: String) -> String? {
  var text = typed.trimmingCharacters(in: .whitespacesAndNewlines)
  if !text.contains("://") { text = "https://" + text }
  while text.hasSuffix("/") { text.removeLast() }
  guard let url = URLComponents(string: text), ["http", "https"].contains(url.scheme ?? ""), url.host?.isEmpty == false,
        url.user == nil, url.query == nil, url.fragment == nil else { return nil }
  return text
}

/// The server and code from a scanned `nod://enroll` link.
func pairingLink(_ url: URL) -> [String: String]? {
  guard let link = URLComponents(url: url, resolvingAgainstBaseURL: false), link.scheme == "nod", link.host == "enroll",
        let server = link.queryItems?.first(where: { $0.name == "server" })?.value, let address = serverAddress(server),
        let code = link.queryItems?.first(where: { $0.name == "code" })?.value else { return nil }
  return ["server": address, "code": code]
}
