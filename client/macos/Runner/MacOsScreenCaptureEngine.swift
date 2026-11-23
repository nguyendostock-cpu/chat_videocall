import Cocoa
import CoreGraphics
import CoreMedia
import CoreVideo
import Foundation
import ScreenCaptureKit

struct MacOsCaptureSource {
  let id: String
  let title: String
  let isWindow: Bool
  let isPrimary: Bool
  let width: Int
  let height: Int
  let dpiScalePercent: Int
  let displayId: CGDirectDisplayID?
  let windowId: CGWindowID?

  func toChannelMap() -> [String: Any] {
    return [
      "id": id,
      "sourceId": id,
      "title": title,
      "kind": isWindow ? "window" : "display",
      "isWindow": isWindow,
      "isPrimary": isPrimary,
      "width": width,
      "height": height,
      "dpiScalePercent": dpiScalePercent,
    ]
  }
}

/// Enumerates displays/windows and manages macOS ScreenCaptureKit capture ONLY after
/// CGPreflightScreenCaptureAccess() confirms TCC Screen Recording consent.
final class MacOsScreenCaptureEngine: NSObject {
  private let captureQueue = DispatchQueue(label: "com.chatvideocall.client.macos.screencapture")
  private var stream: AnyObject?
  private var streamOutput: AnyObject?
  private var livenessTimer: DispatchSourceTimer?
  private var activeSource: MacOsCaptureSource?
  private var onClosed: ((String) -> Void)?

  static func preflightAccess() -> Bool {
    return CGPreflightScreenCaptureAccess()
  }

  static func requestAccess() -> Bool {
    return CGRequestScreenCaptureAccess()
  }

  static func listSources() -> [MacOsCaptureSource] {
    guard preflightAccess() else { return [] }
    var sources = enumerateDisplays()
    sources.append(contentsOf: enumerateWindows())
    return sources
  }

  func start(
    source: MacOsCaptureSource,
    targetFps: Int,
    width: Int,
    height: Int,
    onFrame: @escaping (CVPixelBuffer) -> Void,
    onClosed: @escaping (String) -> Void
  ) {
    stop()
    guard Self.preflightAccess() else {
      onClosed("permission_denied")
      return
    }
    self.activeSource = source
    self.onClosed = onClosed

    let clampedFps = min(15, max(5, targetFps))
    let (texW, texH) = MacOsGpuTexturePool.clampAspectPreserving(width: Int64(width), height: Int64(height))

    if #available(macOS 12.3, *) {
      startScreenCaptureKit(source: source, fps: clampedFps, width: texW, height: texH, onFrame: onFrame)
    }
    startLivenessWatchdog(source: source)
  }

  func stop() {
    livenessTimer?.cancel()
    livenessTimer = nil
    activeSource = nil
    onClosed = nil
    if #available(macOS 12.3, *), let scStream = stream as? SCStream {
      scStream.stopCapture { _ in }
    }
    stream = nil
    streamOutput = nil
  }

  private static func enumerateDisplays() -> [MacOsCaptureSource] {
    var count: UInt32 = 0
    guard CGGetActiveDisplayList(0, nil, &count) == .success, count > 0 else { return [] }
    var ids = [CGDirectDisplayID](repeating: 0, count: Int(count))
    guard CGGetActiveDisplayList(count, &ids, &count) == .success else { return [] }

    let screens = NSScreen.screens
    return ids.prefix(Int(count)).enumerated().map { idx, displayId in
      let screen = screens.first {
        ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value == displayId
      }
      let scalePct = Int(((screen?.backingScaleFactor ?? 1.0) * 100.0).rounded())
      let isPrimary = CGDisplayIsMain(displayId) != 0
      let baseName = screen?.localizedName ?? "Display \(idx + 1)"
      let title = isPrimary ? "\(baseName) (Primary)" : baseName
      return MacOsCaptureSource(
        id: "display:\(displayId)",
        title: title,
        isWindow: false,
        isPrimary: isPrimary,
        width: max(1, CGDisplayPixelsWide(displayId)),
        height: max(1, CGDisplayPixelsHigh(displayId)),
        dpiScalePercent: max(100, scalePct),
        displayId: displayId,
        windowId: nil
      )
    }
  }

  private static func enumerateWindows() -> [MacOsCaptureSource] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    guard let infoList = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else {
      return []
    }
    let selfPid = ProcessInfo.processInfo.processIdentifier
    let defaultScale = Int(((NSScreen.main?.backingScaleFactor ?? 1.0) * 100.0).rounded())
    var result: [MacOsCaptureSource] = []
    for entry in infoList {
      guard let layer = entry[kCGWindowLayer as String] as? Int, layer == 0,
            let winNum = entry[kCGWindowNumber as String] as? UInt32,
            let pid = entry[kCGWindowOwnerPID as String] as? Int32, pid != selfPid,
            let boundsDict = entry[kCGWindowBounds as String] as? [String: Any],
            let bounds = CGRect(dictionaryRepresentation: boundsDict as CFDictionary),
            bounds.width >= 32, bounds.height >= 32 else { continue }
      let owner = (entry[kCGWindowOwnerName as String] as? String) ?? ""
      let name = (entry[kCGWindowName as String] as? String) ?? ""
      let title = name.isEmpty ? owner : (owner.isEmpty ? name : "\(owner) — \(name)")
      guard !title.isEmpty else { continue }
      result.append(MacOsCaptureSource(
        id: "window:\(winNum)",
        title: title,
        isWindow: true,
        isPrimary: false,
        width: Int(bounds.width),
        height: Int(bounds.height),
        dpiScalePercent: max(100, defaultScale),
        displayId: nil,
        windowId: CGWindowID(winNum)
      ))
    }
    return result
  }

  @available(macOS 12.3, *)
  private func startScreenCaptureKit(
    source: MacOsCaptureSource,
    fps: Int,
    width: Int,
    height: Int,
    onFrame: @escaping (CVPixelBuffer) -> Void
  ) {
    SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { [weak self] content, _ in
      guard let self, let content, self.activeSource?.id == source.id else { return }
      let filter: SCContentFilter
      if source.isWindow, let wid = source.windowId,
         let scWin = content.windows.first(where: { $0.windowID == wid }) {
        filter = SCContentFilter(desktopIndependentWindow: scWin)
      } else if let did = source.displayId,
                let scDisp = content.displays.first(where: { $0.displayID == did }) {
        filter = SCContentFilter(display: scDisp, excludingWindows: [])
      } else if let firstDisp = content.displays.first {
        filter = SCContentFilter(display: firstDisp, excludingWindows: [])
      } else {
        return
      }

      let cfg = SCStreamConfiguration()
      cfg.width = width
      cfg.height = height
      cfg.pixelFormat = kCVPixelFormatType_32BGRA
      cfg.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(fps))
      cfg.showsCursor = true

      let delegateBridge = MacOsScStreamHandler(onFrame: onFrame) { [weak self] in
        self?.handleUnexpectedStop("source_closed")
      }
      let scStream = SCStream(filter: filter, configuration: cfg, delegate: delegateBridge)
      do {
        try scStream.addStreamOutput(delegateBridge, type: .screen, sampleHandlerQueue: self.captureQueue)
        scStream.startCapture { [weak self] error in
          if error != nil {
            self?.handleUnexpectedStop("source_closed")
          }
        }
        self.streamOutput = delegateBridge
        self.stream = scStream
      } catch {
        self.handleUnexpectedStop("source_closed")
      }
    }
  }

  private func startLivenessWatchdog(source: MacOsCaptureSource) {
    guard source.isWindow, let wid = source.windowId else { return }
    let timer = DispatchSource.makeTimerSource(queue: captureQueue)
    timer.schedule(deadline: .now() + .milliseconds(300), repeating: .milliseconds(300))
    timer.setEventHandler { [weak self] in
      let list = CGWindowListCopyWindowInfo([.optionIncludingWindow], wid) as? [[String: Any]]
      if list == nil || list?.isEmpty == true {
        self?.handleUnexpectedStop("source_closed")
      }
    }
    livenessTimer = timer
    timer.resume()
  }

  private func handleUnexpectedStop(_ reason: String) {
    let callback = onClosed
    DispatchQueue.main.async { [weak self] in
      self?.stop()
      callback?(reason)
    }
  }
}

@available(macOS 12.3, *)
private final class MacOsScStreamHandler: NSObject, SCStreamDelegate, SCStreamOutput {
  private let onFrame: (CVPixelBuffer) -> Void
  private let onStopped: () -> Void

  init(onFrame: @escaping (CVPixelBuffer) -> Void, onStopped: @escaping () -> Void) {
    self.onFrame = onFrame
    self.onStopped = onStopped
  }

  func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
    guard type == .screen, let buffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
    onFrame(buffer)
  }

  func stream(_ stream: SCStream, didStopWithError error: Error) {
    onStopped()
  }
}
