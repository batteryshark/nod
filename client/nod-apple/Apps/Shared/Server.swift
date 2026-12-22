import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct Trouble: Error { let message: String }

struct Reply: Sendable {
  let status: Int
  let body: Data

  func object() -> [String: Any]? { (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] }
  /// As the page gets it: `{"status":200,"body":…}`.
  var json: String {
    let valid = (try? JSONSerialization.jsonObject(with: body)) != nil
    return #"{"status":\#(status),"body":\#(valid ? String(decoding: body, as: UTF8.self) : "null")}"#
  }
}

/// One request to the paired server, or to one being paired with.
func ask(_ method: String, _ path: String, at server: String, token: String?, body: Data? = nil) async throws -> Reply {
  // The page never sees the token and can't send it anywhere but the server's own API.
  guard path.hasPrefix("/api/v1/"), let url = URL(string: server + path) else { throw Trouble(message: "That address is not Nod's.") }
  var request = URLRequest(url: url, timeoutInterval: 15)
  request.httpMethod = method
  request.httpBody = body
  request.setValue("application/json", forHTTPHeaderField: "Content-Type")
  request.setValue("single-value-v1", forHTTPHeaderField: "Nod-Request-Contract")
  if let token { request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization") }
  do {
    let (data, response) = try await URLSession.shared.data(for: request)
    return Reply(status: (response as? HTTPURLResponse)?.statusCode ?? 0, body: data)
  } catch {
    throw Trouble(message: "Can't reach the server.")
  }
}

/// The live connection. It says only that something changed; the page then asks for the cards.
@MainActor
final class Live {
  private var task: Task<Void, Never>?
  private let online: (Bool) -> Void
  private let heard: (Data) -> Void

  init(online: @escaping (Bool) -> Void, heard: @escaping (Data) -> Void) {
    self.online = online
    self.heard = heard
  }

  func stop() {
    task?.cancel()
    task = nil
  }

  func start(_ pairing: Pairing) {
    stop()
    task = Task { [weak self] in
      var wait = 1
      while !Task.isCancelled {
        let began = Date()
        await self?.listen(pairing)
        if Task.isCancelled { return }
        self?.online(false)
        // Back off while the server is away, and start over once a connection has held.
        wait = Date().timeIntervalSince(began) > 60 ? 1 : min(wait * 2, 30)
        try? await Task.sleep(for: .seconds(wait))
      }
    }
  }

  private func listen(_ pairing: Pairing) async {
    guard var url = URLComponents(string: pairing.server + "/api/v1/sync") else { return }
    url.scheme = url.scheme == "http" ? "ws" : "wss"
    guard let address = url.url else { return }
    var request = URLRequest(url: address)
    request.setValue("Bearer " + pairing.token, forHTTPHeaderField: "Authorization")
    request.setValue("single-value-v1", forHTTPHeaderField: "Nod-Request-Contract")
    let socket = URLSession.shared.webSocketTask(with: request)
    socket.maximumMessageSize = 8 << 20
    socket.resume()
    // A sleeping Mac or a changed network leaves a socket that looks fine and hears nothing.
    let pulse = Task {
      while !Task.isCancelled {
        try? await Task.sleep(for: .seconds(30))
        socket.sendPing { error in if error != nil { socket.cancel() } }
      }
    }
    defer { pulse.cancel(); socket.cancel() }
    await withTaskCancellationHandler {
      while let message = try? await socket.receive() {
        if Task.isCancelled { return }
        switch message {
        case .string(let text): heard(Data(text.utf8))
        case .data(let data): heard(data)
        @unknown default: break
        }
      }
    } onCancel: { socket.cancel() }
  }
}
