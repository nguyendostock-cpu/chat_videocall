import CryptoKit
import Foundation

/// Writes append-only `*.spool.enc` files into the App Group container using atomic temp-file
/// creation followed by `moveItem`, ensuring Main App ingestion never observes partial writes.
enum SpoolFileWriter {
  static let appGroupIdentifier = "group.com.chatvideocall.client"
  static let spoolSubdirectory = "nse_spool"
  static let spoolFileExtension = ".spool.enc"

  enum WriterError: Error {
    case appGroupUnavailable
  }

  @discardableResult
  static func writeSpoolEntry(
    _ entry: SpoolCrypto.NseSpoolEntryPayload,
    using spoolKey: SymmetricKey,
    spoolDirectory: URL? = nil
  ) throws -> URL {
    let targetDir = try spoolDirectory ?? resolveSpoolDirectory()
    try FileManager.default.createDirectory(at: targetDir, withIntermediateDirectories: true)

    let frame = try SpoolCrypto.sealSpoolFrame(entry: entry, using: spoolKey)
    let randBytes = try SpoolCrypto.randomBytes(count: 6)
    let randHex = randBytes.map { String(format: "%02x", $0) }.joined()
    let clampedTs = UInt64(max(0, entry.receivedAtMs))
    let tsHex = String(format: "%016llx", clampedTs)

    let fileName = "\(tsHex)_\(randHex)\(spoolFileExtension)"
    let tempURL = targetDir.appendingPathComponent(".\(fileName).tmp", isDirectory: false)
    let finalURL = targetDir.appendingPathComponent(fileName, isDirectory: false)

    try frame.write(
      to: tempURL,
      options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
    )
    do {
      try FileManager.default.moveItem(at: tempURL, to: finalURL)
    } catch {
      try? FileManager.default.removeItem(at: tempURL)
      throw error
    }
    return finalURL
  }

  static func resolveSpoolDirectory() throws -> URL {
    guard let groupRoot = FileManager.default.containerURL(
      forSecurityApplicationGroupIdentifier: appGroupIdentifier
    ) else {
      throw WriterError.appGroupUnavailable
    }
    return groupRoot.appendingPathComponent(spoolSubdirectory, isDirectory: true)
  }
}
