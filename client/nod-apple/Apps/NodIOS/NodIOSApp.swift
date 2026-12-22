import SwiftUI

@main
struct NodIOSApp: App {
  @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
  @Environment(\.scenePhase) private var phase

  var body: some Scene {
    WindowGroup {
      // Under the status bar and home indicator, but above the keyboard.
      Screen().ignoresSafeArea(.container)
        .onOpenURL { Shell.shared.opened($0) }
        .onChange(of: phase, initial: true) { _, now in
          if now == .active { Shell.shared.active() } else if now == .background { Shell.shared.disconnect() }
        }
    }
  }
}

final class AppDelegate: NSObject, UIApplicationDelegate {
  func application(_ app: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
    _ = Shell.shared  // before the system asks who handles a tapped alert
    return true
  }
  func application(_ app: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
    Shell.shared.registered(token)
  }
  func application(_ app: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: any Error) {
    NSLog("Nod could not register for alerts: %@", error.localizedDescription)
  }
}
