import Flutter
import UIKit

@main
@objc class AppDelegate: FlutterAppDelegate {
  private let audioController = CallKitAudioController()
  private lazy var pushKitBridge = PushKitCallBridge(audioController: audioController)
  private var texturePool: IosGpuTexturePool?
  private var screenShareChannel: IosScreenShareChannel?
  private var platformStorageChannel: PlatformStorageChannel?
  private var mediaPickerPlugin: MediaPickerPlugin?

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    GeneratedPluginRegistrant.register(with: self)

    if let registrar = self.registrar(forPlugin: "ChatVideocallNativeBridge") {
      let pool = IosGpuTexturePool(textureRegistry: registrar.textures())
      texturePool = pool
      platformStorageChannel = PlatformStorageChannel(registrar: registrar)
      mediaPickerPlugin = MediaPickerPlugin(registrar: registrar)
      audioController.attachMediaChannel(registrar: registrar, texturePool: pool)
      pushKitBridge.attachFlutterChannels(registrar: registrar)
      screenShareChannel = IosScreenShareChannel(registrar: registrar, texturePool: pool)
    }

    // Register PushKit immediately at launch so VoIP pushes are always reported synchronously.
    pushKitBridge.registerPushKit()

    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }
}
