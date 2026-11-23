import CoreVideo
import FlutterMacOS
import Foundation

/// Thread-safe CVPixelBuffer texture implementing FlutterTexture.
final class MacOsPixelBufferTexture: NSObject, FlutterTexture {
  private let lock = NSLock()
  private var pixelBuffer: CVPixelBuffer?
  let width: Int
  let height: Int

  init(width: Int, height: Int) {
    self.width = width
    self.height = height
    super.init()
    let attrs: [String: Any] = [
      kCVPixelBufferCGImageCompatibilityKey as String: true,
      kCVPixelBufferCGBitmapContextCompatibilityKey as String: true,
      kCVPixelBufferIOSurfacePropertiesKey as String: [:],
    ]
    var buffer: CVPixelBuffer?
    CVPixelBufferCreate(
      kCFAllocatorDefault, width, height, kCVPixelFormatType_32BGRA,
      attrs as CFDictionary, &buffer
    )
    self.pixelBuffer = buffer
  }

  func update(pixelBuffer newBuffer: CVPixelBuffer) {
    lock.lock()
    pixelBuffer = newBuffer
    lock.unlock()
  }

  func invalidate() {
    lock.lock()
    pixelBuffer = nil
    lock.unlock()
  }

  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    lock.lock()
    defer { lock.unlock() }
    return pixelBuffer.map { Unmanaged.passRetained($0) }
  }
}

/// Shared multi-texture GPU CVPixelBuffer pool clamped strictly to 1..=4096 (SEC-G2-L03).
/// Supports >= 18 simultaneous textures (1 local camera + 16 SFU remote tiles + 1 screen share).
final class MacOsGpuTexturePool {
  static let minDimension = 1
  static let maxDimension = 4096
  static let maxConcurrentTextures = 64

  private weak var textureRegistry: FlutterTextureRegistry?
  private let lock = NSLock()
  private var textures: [Int64: MacOsPixelBufferTexture] = [:]

  init(textureRegistry: FlutterTextureRegistry) {
    self.textureRegistry = textureRegistry
  }

  deinit {
    releaseAll()
  }

  static func clampDimension(_ value: Int64) -> Int {
    let clamped = min(Int64(maxDimension), max(Int64(minDimension), value))
    return Int(clamped)
  }

  static func clampAspectPreserving(width: Int64, height: Int64) -> (Int, Int) {
    let safeW = max(Int64(minDimension), width)
    let safeH = max(Int64(minDimension), height)
    if safeW <= Int64(maxDimension) && safeH <= Int64(maxDimension) {
      return (Int(safeW), Int(safeH))
    }
    let scale = min(Double(maxDimension) / Double(safeW), Double(maxDimension) / Double(safeH))
    return (clampDimension(Int64(Double(safeW) * scale)), clampDimension(Int64(Double(safeH) * scale)))
  }

  var activeCount: Int {
    lock.lock()
    defer { lock.unlock() }
    return textures.count
  }

  func allocate(width: Int64, height: Int64) -> Int64? {
    guard let registry = textureRegistry else { return nil }
    lock.lock()
    let atCapacity = textures.count >= Self.maxConcurrentTextures
    lock.unlock()
    if atCapacity { return nil }

    let w = Self.clampDimension(width)
    let h = Self.clampDimension(height)
    let texture = MacOsPixelBufferTexture(width: w, height: h)
    let id = registry.register(texture)
    lock.lock()
    textures[id] = texture
    lock.unlock()
    return id
  }

  func updateFrame(textureId: Int64, pixelBuffer: CVPixelBuffer) {
    lock.lock()
    let texture = textures[textureId]
    lock.unlock()
    guard let texture else { return }
    texture.update(pixelBuffer: pixelBuffer)
    DispatchQueue.main.async { [weak self] in
      self?.textureRegistry?.textureFrameAvailable(textureId)
    }
  }

  func release(textureId: Int64) -> Bool {
    lock.lock()
    let removed = textures.removeValue(forKey: textureId)
    lock.unlock()
    guard let texture = removed else { return false }
    texture.invalidate()
    textureRegistry?.unregisterTexture(textureId)
    return true
  }

  func releaseAll() {
    lock.lock()
    let snapshot = textures
    textures.removeAll()
    lock.unlock()
    for (id, tex) in snapshot {
      tex.invalidate()
      textureRegistry?.unregisterTexture(id)
    }
  }
}
