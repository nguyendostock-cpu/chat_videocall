import Cocoa
import FlutterMacOS

class MainFlutterWindow: NSWindow {
  private var desktopCallBridge: DesktopCallBridge?

  override func awakeFromNib() {
    let flutterViewController = FlutterViewController()
    let windowFrame = self.frame
    self.contentViewController = flutterViewController
    self.setFrame(windowFrame, display: true)

    RegisterGeneratedPlugins(registry: flutterViewController)
    desktopCallBridge = DesktopCallBridge(controller: flutterViewController, window: self)

    super.awakeFromNib()
  }
}
