import Cocoa
import FlutterMacOS

class MainFlutterWindow: NSWindow {
  private var desktopCallBridge: DesktopCallBridge?
  private var platformStorageChannel: PlatformStorageChannel?
  private var mediaPickerPlugin: MediaPickerPlugin?

  override func awakeFromNib() {
    let flutterViewController = FlutterViewController()
    let windowFrame = self.frame
    self.contentViewController = flutterViewController
    self.setFrame(windowFrame, display: true)

    RegisterGeneratedPlugins(registry: flutterViewController)
    let messenger = flutterViewController.engine.binaryMessenger
    desktopCallBridge = DesktopCallBridge(controller: flutterViewController, window: self)
    platformStorageChannel = PlatformStorageChannel(messenger: messenger)
    mediaPickerPlugin = MediaPickerPlugin(messenger: messenger, window: self)

    super.awakeFromNib()
  }
}
