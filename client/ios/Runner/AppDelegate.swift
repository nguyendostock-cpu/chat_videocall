import Flutter
import UIKit

@main
@objc class AppDelegate: FlutterAppDelegate {
  private let audioController = CallKitAudioController()
  private lazy var pushKitBridge = PushKitCallBridge(audioController: audioController)

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    GeneratedPluginRegistrant.register(with: self)

    if let registrar = self.registrar(forPlugin: "ChatVideocallNativeBridge") {
      audioController.attachMediaChannel(registrar: registrar)
      pushKitBridge.attachFlutterChannels(registrar: registrar)
    }

    // Register PushKit immediately at launch so VoIP pushes are always reported synchronously.
    pushKitBridge.registerPushKit()

    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }
}
