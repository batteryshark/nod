import SwiftUI
@preconcurrency import UserNotifications
import WebKit
#if os(macOS)
import ServiceManagement
#endif

/// Everything the page can't do itself: hold the token and keys, keep the live connection, show alerts and the badge.
/// The calls and events are listed in ../../../app/README.md.
@MainActor
final class Shell: NSObject, ObservableObject {
  static let shared = Shell()
  @Published private(set) var waiting = 0
  let view: WKWebView

  #if os(iOS)
  private let platform = "ios"
  #else
  private let platform = "macos"
  #endif
  #if os(iOS)
  private let scanner = Scanner()
  #endif
  private var pairing = Device.load()
  private var pushToken: String?
  private var ready = false
  private var show: String?
  private var link: [String: String]?
  private lazy var live = Live(online: { [weak self] in self?.emit("online", $0) }, heard: { [weak self] in self?.heard($0) })
  private let saved = URL.applicationSupportDirectory.appending(path: "Nod/cards.json")

  private override init() {
    let setup = WKWebViewConfiguration()
    setup.setURLSchemeHandler(Pages(), forURLScheme: Pages.scheme)
    view = WKWebView(frame: .zero, configuration: setup)
    super.init()
    setup.userContentController.addUserScript(WKUserScript(source: """
      window.nod = { async call(name, args) {
        const reply = await webkit.messageHandlers.nod.postMessage(JSON.stringify([name, args ?? {}]));
        return reply == null ? null : JSON.parse(reply);
      } };
      """, injectionTime: .atDocumentStart, forMainFrameOnly: true))
    setup.userContentController.addScriptMessageHandler(self, contentWorld: .page, name: "nod")
    view.navigationDelegate = self
    #if os(iOS)
    view.scrollView.isScrollEnabled = false
    view.scrollView.contentInsetAdjustmentBehavior = .never
    view.isOpaque = false
    #endif
    #if DEBUG
    view.isInspectable = true
    #endif
    view.load(URLRequest(url: Pages.start))
    UNUserNotificationCenter.current().delegate = self
    // An alert's own text isn't signed, so an alert only ever opens the card.
    UNUserNotificationCenter.current().setNotificationCategories([UNNotificationCategory(identifier: "NOD_DEFAULT", actions: [], intentIdentifiers: [])])
  }

  // MARK: What the app tells it

  func active() {
    connect()
    emit("resume")
    Task { await askForAlerts() }
  }
  func connect() { if let pairing { live.start(pairing) } }
  func disconnect() { live.stop() }
  func opened(_ url: URL) {
    guard let found = pairingLink(url) else { return }
    if ready { emit("link", found) } else { link = found }
  }
  func registered(_ token: Data) {
    pushToken = token.map { String(format: "%02x", $0) }.joined()
    Task { await sendPushToken() }
  }

  // MARK: To the page

  private func emit(_ name: String, _ value: Any = NSNull()) {
    guard ready, let data = try? JSONSerialization.data(withJSONObject: [name, value]) else { return }
    view.evaluateJavaScript("window.nodEvent?.(...\(String(decoding: data, as: UTF8.self)))", completionHandler: nil)
  }

  // MARK: From the page

  private struct Args: Decodable {
    var server, code, name, method, path, id, card, option, text, url: String?
    var count: Int?
    var on: Bool?
  }

  private func call(_ name: String, _ args: Args, body: Any?) async throws -> String? {
    switch name {
    case "start":
      ready = true
      var facts: [String: Any] = ["platform": platform, "version": version, "deviceName": deviceName, "alerts": await alerts()]
      #if os(macOS)
      facts["login"] = SMAppService.mainApp.status == .enabled
      #endif
      facts["paired"] = pairing.map { ["server": $0.server] }
      facts["saved"] = pairing == nil ? nil : try? String(contentsOf: saved, encoding: .utf8)
      facts["show"] = show
      facts["link"] = link
      show = nil
      link = nil
      connect()
      return try text(facts)
    case "pair":
      guard let server = serverAddress(args.server ?? ""), let code = args.code, let device = args.name else {
        throw Trouble(message: "Check the server's address.")
      }
      let keys = try Device.makeKeys()
      let reply = try await ask("POST", "/api/v1/enroll", at: server, token: nil, body: json([
        "code": code.uppercased(), "device_name": device, "platform": platform,
        "signing_key": ["key_id": keys.id, "algorithm": Device.algorithm, "public_key": keys.publicKey],
      ]))
      let said = reply.object()
      guard reply.status == 200, let token = said?["token"] as? String, let user = said?["user_id"] as? String,
            let id = said?["device_id"] as? String else {
        throw Trouble(message: said?["message"] as? String ?? "The server answered \(reply.status).")
      }
      let new = Pairing(server: server, token: token, user: user, device: id, keyId: keys.id, p256: keys.p256, mldsa: keys.mldsa)
      try Device.save(new)
      pairing = new
      connect()
      await askForAlerts()
      await sendPushToken()
      return try text(["paired": ["server": server]])
    case "unpair":
      live.stop()
      pairing = nil
      try Device.save(nil)
      try? FileManager.default.removeItem(at: saved)
      badge(0, keep: [])
      return nil
    case "api":
      let pairing = try paired()
      return try await ask(args.method ?? "GET", args.path ?? "", at: pairing.server, token: pairing.token, body: body.map(json)).json
    case "answer":
      return try await answer(args)
    #if os(iOS)
    case "scan":
      return try await scanner.scan().map(text)
    #endif
    #if os(macOS)
    case "login":
      return try openAtLogin(args.on) ? "true" : "false"
    #endif
    case "save":
      try? FileManager.default.createDirectory(at: saved.deletingLastPathComponent(), withIntermediateDirectories: true)
      #if os(iOS)
      try Data((args.text ?? "").utf8).write(to: saved, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      #else
      try Data((args.text ?? "").utf8).write(to: saved, options: .atomic)
      #endif
      return nil
    case "badge":
      badge(args.count ?? 0, keep: body as? [String] ?? [])
      return nil
    case "copy":
      #if os(iOS)
      UIPasteboard.general.string = args.text
      #else
      NSPasteboard.general.clearContents()
      NSPasteboard.general.setString(args.text ?? "", forType: .string)
      #endif
      return nil
    case "open":
      // The web, or a conversation in OpenChamber. Not its other links: `connect` pairs it with a server.
      guard let url = URL(string: args.url ?? ""), ["http", "https"].contains(url.scheme ?? "")
              || (url.scheme == "openchamber" && url.host() == "session") else { throw Trouble(message: "Nod doesn't open this kind of link.") }
      #if os(iOS)
      let opened = await UIApplication.shared.open(url)
      #else
      let opened = NSWorkspace.shared.open(url)
      #endif
      guard opened else { throw Trouble(message: "No app on this device opens this link.") }
      return nil
    case "alerts":
      await alertSettings()
      return nil
    default:
      throw Trouble(message: "Nod doesn't know “\(name)”.")
    }
  }

  private func answer(_ args: Args) async throws -> String {
    let pairing = try paired()
    guard let id = args.id, let option = args.option, let path = option.addingPercentEncoding(withAllowedCharacters: .alphanumerics),
          // The id is one line of what gets signed. Foundation reads only up to a NUL, so the length counts too.
          UUID(uuidString: id) != nil, id.utf8.count == 36 else { throw Trouble(message: "That card can't be answered.") }
    var body: [String: Any] = [:]
    body["text"] = args.text
    if let text = args.card {
      let card = try JSONDecoder().decode(Card.self, from: Data(text.utf8))
      guard card.id == id else { throw Trouble(message: "This card doesn't match what the server says it is.") }
      if let choice = card.options.first(where: { $0.id == option }), choice.mustBeSigned {
        guard let signature = try await Device.sign(text, card: card, option: choice, reply: args.text, pairing: pairing) else {
          return #"{"cancelled":true}"#
        }
        body["signature"] = signature
      }
    }
    return try await ask("POST", "/api/v1/requests/\(id)/options/\(path)", at: pairing.server, token: pairing.token, body: json(body)).json
  }

  #if os(macOS)
  /// Whether Nod opens when the Mac starts, after changing it if asked to.
  private func openAtLogin(_ on: Bool?) throws -> Bool {
    let app = SMAppService.mainApp
    if let on, on != (app.status == .enabled) {
      if !on { try app.unregister() } else {
        try? app.register()
        if app.status != .enabled {
          SMAppService.openSystemSettingsLoginItems()
          throw Trouble(message: "Turn Nod on under Login Items in System Settings.")
        }
      }
    }
    return app.status == .enabled
  }
  #endif

  private func paired() throws -> Pairing {
    guard let pairing else { throw Trouble(message: "This device isn't paired.") }
    return pairing
  }
  private func json(_ value: Any) -> Data { (try? JSONSerialization.data(withJSONObject: value)) ?? Data() }
  private func text(_ value: Any) throws -> String { String(decoding: try JSONSerialization.data(withJSONObject: value), as: UTF8.self) }
  private var version: String {
    let facts = Bundle.main.infoDictionary
    return "\(facts?["CFBundleShortVersionString"] ?? "?") (\(facts?["CFBundleVersion"] ?? "?"))"
  }
  private var deviceName: String {
    #if os(iOS)
    UIDevice.current.name
    #else
    Host.current().localizedName ?? "Mac"
    #endif
  }

  // MARK: Alerts

  private func heard(_ message: Data) {
    emit("changed")
    emit("online", true)
    #if os(macOS)
    // Phones get theirs from Apple, through the server. A Mac shows its own, by the same rules.
    guard let update = try? JSONDecoder().decode(Update.self, from: message), update.kind == "created", let card = update.payload.request else { return }
    let rules = (try? Data(contentsOf: saved)).flatMap { try? JSONDecoder().decode(Saved.self, from: $0) }?.device?.notification_preferences
    if rules?.muted_channels.contains(card.channel_id) == true { return }
    if let until = rules?.snoozed_until, let end = try? Date(until, strategy: .iso8601), end > .now { return }
    if let until = rules?.snoozed_until, let end = try? Date(until, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)), end > .now { return }
    let hide = rules?.hide_content == true || card.notification?.redact == true
    let filled = { (text: String?) in text?.isEmpty == false ? text : nil }
    let content = UNMutableNotificationContent()
    content.title = plain((rules?.hide_content == true ? nil : filled(card.notification?.title)) ?? (hide ? "Nod" : card.title), 200)
    content.body = plain((rules?.hide_content == true ? nil : filled(card.notification?.body)) ?? (hide ? nil : filled(card.summary)) ?? "Open Nod to see this card.", 500)
    content.sound = .default
    content.threadIdentifier = card.channel_id
    content.userInfo = ["request_id": card.id]
    UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: card.id, content: content, trigger: nil))
    #endif
  }

  #if os(macOS)
  private struct Update: Decodable {
    struct Payload: Decodable { let request: Sent? }
    struct Sent: Decodable {
      struct Hints: Decodable { let redact: Bool; let title, body: String? }
      let id, channel_id, title, summary: String
      let notification: Hints?
    }
    let kind: String
    let payload: Payload
  }
  private struct Saved: Decodable {
    struct Rules: Decodable { let hide_content: Bool; let muted_channels: [String]; let snoozed_until: String? }
    struct Own: Decodable { let notification_preferences: Rules }
    let device: Own?
  }
  #endif

  private func badge(_ count: Int, keep: [String]) {
    waiting = count
    let center = UNUserNotificationCenter.current()
    center.setBadgeCount(count)
    // An answered card's alert goes away on every device.
    Task {
      let old = await center.deliveredNotifications().filter { note in
        ((note.request.content.userInfo["request_id"] ?? (note.request.content.userInfo["nod"] as? [String: Any])?["request_id"]) as? String).map { !keep.contains($0) } ?? false
      }
      center.removeDeliveredNotifications(withIdentifiers: old.map(\.request.identifier))
    }
  }

  private func alerts() async -> String {
    switch await UNUserNotificationCenter.current().notificationSettings().authorizationStatus {
    case .denied: "off"
    case .notDetermined: "ask"
    default: "on"
    }
  }
  private func askForAlerts() async {
    guard pairing != nil else { return }
    if await alerts() == "ask" { _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .badge, .sound]) }
    #if os(iOS)
    UIApplication.shared.registerForRemoteNotifications()
    #endif
    emit("alerts", await alerts())
  }
  private func alertSettings() async {
    #if os(iOS)
    if let url = URL(string: UIApplication.openNotificationSettingsURLString) { await UIApplication.shared.open(url) }
    #else
    if let url = URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=\(Bundle.main.bundleIdentifier ?? "")") { NSWorkspace.shared.open(url) }
    #endif
  }
  private func sendPushToken() async {
    guard let pairing, let pushToken, let app = Bundle.main.bundleIdentifier else { return }
    _ = try? await ask("PUT", "/api/v1/devices/me/push-token", at: pairing.server, token: pairing.token,
                       body: json(["provider": "apple_apns", "token": pushToken, "native_app_id": app]))
  }
}

extension Shell: WKScriptMessageHandlerWithReply {
  func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage,
                             replyHandler: @escaping @MainActor @Sendable (Any?, String?) -> Void) {
    guard let data = (message.body as? String)?.data(using: .utf8),
          let sent = try? JSONSerialization.jsonObject(with: data) as? [Any], sent.count == 2, let name = sent[0] as? String,
          let fields = sent[1] as? [String: Any] else { return replyHandler(nil, "Nod didn't understand that.") }
    // `body` is whatever the server should get, or the cards still waiting, so it isn't decoded here.
    let plain = fields.filter { $0.key != "body" && !($0.value is NSNull) }
    let body = fields["body"].flatMap { $0 is NSNull ? nil : $0 }
    Task {
      do {
        let args = try JSONDecoder().decode(Args.self, from: JSONSerialization.data(withJSONObject: plain))
        replyHandler(try await call(name, args, body: body), nil)
      } catch let trouble as Trouble {
        replyHandler(nil, trouble.message)
      } catch {
        replyHandler(nil, error.localizedDescription)
      }
    }
  }
}

extension Shell: WKNavigationDelegate {
  /// The page is part of the app. It never goes anywhere, and no other page gets its powers.
  func webView(_ view: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
    action.request.url?.scheme == Pages.scheme ? .allow : .cancel
  }
  func webViewWebContentProcessDidTerminate(_ view: WKWebView) {
    ready = false
    view.load(URLRequest(url: Pages.start))
  }
}

extension Shell: UNUserNotificationCenterDelegate {
  nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent note: UNNotification) async -> UNNotificationPresentationOptions {
    // Some pushes only change the number on the icon, and the open app counts for itself.
    note.request.content.title.isEmpty && note.request.content.body.isEmpty ? [] : [.banner, .sound, .list]
  }
  /// iOS closes the app if `done` is called off the main thread, which is what the async form of this method does.
  nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                          withCompletionHandler done: @escaping () -> Void) {
    let facts = response.notification.request.content.userInfo
    let id = (facts["request_id"] ?? (facts["nod"] as? [String: Any])?["request_id"]) as? String
    let finish = Finish(run: done)
    Task { @MainActor in
      if let id {
        NotificationCenter.default.post(name: .openNod, object: nil)
        if ready { emit("show", id) } else { show = id }
      }
      finish.run()
    }
  }
}

/// Only ever run on the main thread.
private struct Finish: @unchecked Sendable { let run: () -> Void }

extension Notification.Name { static let openNod = Notification.Name("OpenNod") }

/// Serves the interface from inside the app.
final class Pages: NSObject, WKURLSchemeHandler {
  static let scheme = "nod-app"
  static let start = URL(string: "nod-app://nod/index.html")!
  private let types = ["html": "text/html", "js": "text/javascript", "css": "text/css", "png": "image/png"]

  func webView(_ view: WKWebView, start task: any WKURLSchemeTask) {
    guard let url = task.request.url, let type = types[url.pathExtension],
          let folder = Bundle.main.url(forResource: "web", withExtension: nil),
          let data = try? Data(contentsOf: folder.appending(path: url.lastPathComponent)) else {
      return task.didFailWithError(URLError(.fileDoesNotExist))
    }
    task.didReceive(URLResponse(url: url, mimeType: type, expectedContentLength: data.count, textEncodingName: type.hasPrefix("text") ? "utf-8" : nil))
    task.didReceive(data)
    task.didFinish()
  }
  func webView(_ view: WKWebView, stop task: any WKURLSchemeTask) {}
}

#if os(iOS)
struct Screen: UIViewRepresentable {
  func makeUIView(context: Context) -> WKWebView { Shell.shared.view }
  func updateUIView(_ view: WKWebView, context: Context) {}
}
#else
struct Screen: NSViewRepresentable {
  func makeNSView(context: Context) -> WKWebView { Shell.shared.view }
  func updateNSView(_ view: WKWebView, context: Context) {}
}
#endif
