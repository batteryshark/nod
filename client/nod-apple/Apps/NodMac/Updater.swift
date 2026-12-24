import AppKit
import Security

/// Looks for a newer Nod on GitHub and installs it when you choose it from the menu. It accepts only an app signed by the
/// same developer as this one, so a changed download can't replace it.
@MainActor
final class Updater: ObservableObject {
  static let shared = Updater()
  @Published private(set) var found: Release?
  @Published private(set) var working = false

  struct Release: Decodable, Sendable {
    struct File: Decodable, Sendable { let name: String; let browser_download_url: URL }
    let tag_name: String
    let html_url: URL
    let assets: [File]
    var version: String { String(tag_name.trimmingPrefix("v")) }
    var download: URL? { assets.first { $0.name == "Nod-\(version).dmg" }?.browser_download_url }
  }

  func start() {
    Task {
      while true {
        await look()
        try? await Task.sleep(for: .seconds(6 * 60 * 60))
      }
    }
  }

  private func look() async {
    let latest = URL(string: "https://api.github.com/repos/batteryshark/nod/releases/latest")!
    guard !working, let (data, _) = try? await URLSession.shared.data(from: latest),
          let release = try? JSONDecoder().decode(Release.self, from: data) else { return }
    found = release.download != nil && newer(release.version) ? release : nil
  }

  private func newer(_ version: String) -> Bool {
    guard let mine = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String else { return false }
    return version.compare(mine, options: .numeric) == .orderedDescending
  }

  func install() {
    guard let release = found, let download = release.download, !working else { return }
    working = true
    Task {
      do {
        try await replace(with: download)
        // Nod opens again once this copy is gone.
        let opener = Process()
        opener.executableURL = URL(filePath: "/bin/sh")
        opener.arguments = ["-c", #"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; open "$1""#,
                            "\(ProcessInfo.processInfo.processIdentifier)", Bundle.main.bundlePath]
        try opener.run()
        NSApp.terminate(nil)
      } catch {
        working = false
        let alert = NSAlert()
        alert.messageText = "Nod wasn't updated"
        alert.informativeText = (error as? Trouble)?.message ?? error.localizedDescription
        alert.addButton(withTitle: "Open the Download Page")
        alert.addButton(withTitle: "Cancel")
        NSApp.activate()
        if alert.runModal() == .alertFirstButtonReturn { NSWorkspace.shared.open(release.html_url) }
      }
    }
  }

  private func replace(with download: URL) async throws {
    guard let team = Self.team(), let id = Bundle.main.bundleIdentifier else {
      throw Trouble(message: "This copy was built without a developer certificate, so it can't check a downloaded one.")
    }
    let files = FileManager.default
    let mine = Bundle.main.bundleURL
    // On the same disk as this app, so the last step only swaps names.
    let work = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: mine, create: true)
    defer { try? files.removeItem(at: work) }
    let image = work.appending(path: "Nod.dmg"), disk = work.appending(path: "disk"), new = work.appending(path: "Nod.app")
    let (file, reply) = try await URLSession.shared.download(from: download)
    guard (reply as? HTTPURLResponse)?.statusCode == 200 else { throw Trouble(message: "The download failed.") }
    try files.moveItem(at: file, to: image)
    try await run("/usr/bin/hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", disk.path, image.path)
    do { try await run("/usr/bin/ditto", disk.appending(path: "Nod.app").path, new.path) } catch {
      try? await run("/usr/bin/hdiutil", "detach", "-force", disk.path)
      throw error
    }
    try? await run("/usr/bin/hdiutil", "detach", "-force", disk.path)
    let ours = "=anchor apple generic and identifier \"\(id)\" and certificate leaf[subject.OU] = \"\(team)\""
    do { try await run("/usr/bin/codesign", "--verify", "--deep", "--strict", "-R", ours, new.path) } catch {
      throw Trouble(message: "The download isn't signed by this app's developer, so it was thrown away.")
    }
    let facts = NSDictionary(contentsOf: new.appending(path: "Contents/Info.plist"))
    guard let version = facts?["CFBundleShortVersionString"] as? String, newer(version) else {
      throw Trouble(message: "The download isn't newer than this copy.")
    }
    _ = try files.replaceItemAt(mine, withItemAt: new)
  }

  private func run(_ tool: String, _ arguments: String...) async throws {
    let task = Process()
    task.executableURL = URL(filePath: tool)
    task.arguments = arguments
    task.standardOutput = FileHandle.nullDevice
    task.standardError = FileHandle.nullDevice
    try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, any Error>) in
      task.terminationHandler = { ended in
        if ended.terminationStatus == 0 { done.resume() } else {
          done.resume(throwing: Trouble(message: "\(URL(filePath: tool).lastPathComponent) failed (\(ended.terminationStatus))."))
        }
      }
      do { try task.run() } catch { done.resume(throwing: error) }
    }
  }

  /// The developer team that signed the copy that is running.
  private static func team() -> String? {
    var me: SecCode?, onDisk: SecStaticCode?, facts: CFDictionary?
    guard SecCodeCopySelf([], &me) == errSecSuccess, let me, SecCodeCopyStaticCode(me, [], &onDisk) == errSecSuccess, let onDisk,
          SecCodeCopySigningInformation(onDisk, SecCSFlags(rawValue: kSecCSSigningInformation), &facts) == errSecSuccess else { return nil }
    return (facts as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String
  }
}
