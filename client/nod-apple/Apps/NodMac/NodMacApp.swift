import AppKit
import SwiftUI

@main
struct NodMacApp: App {
  @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
  @Environment(\.openWindow) private var openWindow
  @ObservedObject private var shell = Shell.shared
  @ObservedObject private var updater = Updater.shared

  var body: some Scene {
    Window("Nod", id: "nod") {
      Screen().frame(minWidth: 640, minHeight: 440)
        .onOpenURL { shell.opened($0) }
    }
    .defaultSize(width: 1000, height: 660)

    MenuBarExtra {
      Button("Open Nod") { open() }
      if let release = updater.found {
        Button(updater.working ? "Updating Nod…" : "Update to Nod \(release.version)") { updater.install() }.disabled(updater.working)
      }
      Divider()
      Button("Quit Nod") { NSApp.terminate(nil) }
    } label: {
      HStack {
        Image("NodMenuBarIcon")
        if shell.waiting > 0 { Text("\(shell.waiting)") }
      }
      .accessibilityLabel(shell.waiting > 0 ? "Nod, \(shell.waiting) waiting" : "Nod")
      .onReceive(NotificationCenter.default.publisher(for: .openNod)) { _ in open() }
    }
  }

  private func open() {
    openWindow(id: "nod")
    NSApp.activate()
  }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
  private var awake: (any NSObjectProtocol)?

  func applicationDidFinishLaunching(_ note: Notification) {
    // App Nap would hold back new cards while only the menu bar icon shows. The Mac itself may still sleep.
    awake = ProcessInfo.processInfo.beginActivity(options: .userInitiatedAllowingIdleSystemSleep, reason: "Waiting for cards")
    NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(woke), name: NSWorkspace.didWakeNotification, object: nil)
    Shell.shared.active()
    Updater.shared.start()
  }
  func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { false }
  @objc private func woke() { Shell.shared.active() }
}
