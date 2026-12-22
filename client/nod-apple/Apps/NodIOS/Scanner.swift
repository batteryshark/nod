import AVFoundation
import UIKit
import VisionKit

/// Reads the pairing code off the admin page. Any other code in view is ignored.
@MainActor
final class Scanner: NSObject, DataScannerViewControllerDelegate {
  private var screen: UINavigationController?
  private var done: CheckedContinuation<[String: String]?, Never>?

  func scan() async throws -> [String: String]? {
    guard DataScannerViewController.isSupported else { throw Trouble(message: "This device can't scan codes. Type it instead.") }
    guard await AVCaptureDevice.requestAccess(for: .video) else {
      throw Trouble(message: "Nod isn't allowed to use the camera. Turn it on in the Settings app, under Nod.")
    }
    let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
    guard screen == nil, let root = window?.rootViewController else { return nil }
    let camera = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])], isHighlightingEnabled: true)
    camera.delegate = self
    camera.title = "Scan the code"
    camera.navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: UIAction { [weak self] _ in self?.finish(nil) })
    let screen = UINavigationController(rootViewController: camera)
    screen.modalPresentationStyle = .fullScreen
    self.screen = screen
    return await withCheckedContinuation { waiting in
      done = waiting
      root.present(screen, animated: true) { try? camera.startScanning() }
    }
  }

  func dataScanner(_ camera: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
    for case .barcode(let code) in items {
      if let url = code.payloadStringValue.flatMap(URL.init(string:)), let link = pairingLink(url) { return finish(link) }
    }
  }

  private func finish(_ link: [String: String]?) {
    screen?.dismiss(animated: true)
    screen = nil
    done?.resume(returning: link)
    done = nil
  }
}
