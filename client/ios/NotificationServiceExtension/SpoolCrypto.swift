import CryptoKit
import Foundation
import Security

/// Wire-compatible AEAD codec matching `core-sdk/src/e2ee/nse_spool.rs` byte-for-byte.
/// Format: `"NSEP"` (4B) + `0x01` (1B) + `nonce` (12B) + `ChaChaPoly.seal` (`ciphertext || 16B tag`).
enum SpoolCrypto {
  static let magicBytes = Data([0x4E, 0x53, 0x45, 0x50]) // "NSEP"
  static let formatVersion: UInt8 = 0x01
  static let nonceByteCount = 12
  static let maxSpoolFileBytes = 65_536
  static let spoolAad = Data("chat-ios-nse-spool-v1".utf8)
  static let pushAad = Data("chat-ios-nse-push-v1".utf8)

  enum SpoolCryptoError: Error {
    case rngFailure
    case invalidEntry
    case payloadExceedsCap
    case malformedCipherEnvelope
  }

  /// Mirrors `NseSpoolEntry` in `core-sdk/src/e2ee/nse_spool.rs`.
  struct NseSpoolEntryPayload: Codable {
    let serverMsgId: String
    let clientMsgId: String
    let conversationId: String
    let timelineEpoch: Int64
    let seqId: Int64
    let senderId: String
    let msgType: String
    let bodyText: String
    let createdAtMs: Int64
    let receivedAtMs: Int64

    enum CodingKeys: String, CodingKey {
      case serverMsgId = "server_msg_id"
      case clientMsgId = "client_msg_id"
      case conversationId = "conversation_id"
      case timelineEpoch = "timeline_epoch"
      case seqId = "seq_id"
      case senderId = "sender_id"
      case msgType = "msg_type"
      case bodyText = "body_text"
      case createdAtMs = "created_at_ms"
      case receivedAtMs = "received_at_ms"
    }

    func validate() throws {
      let required = [serverMsgId, clientMsgId, conversationId, senderId]
      if required.contains(where: { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
        throw SpoolCryptoError.invalidEntry
      }
      if timelineEpoch < 1 || seqId < 0 {
        throw SpoolCryptoError.invalidEntry
      }
    }
  }

  static func sealSpoolFrame(
    entry: NseSpoolEntryPayload,
    using key: SymmetricKey
  ) throws -> Data {
    try entry.validate()

    let encoder = JSONEncoder()
    var jsonBytes = try encoder.encode(entry)
    defer {
      jsonBytes.resetBytes(in: 0..<jsonBytes.count)
    }

    let nonceBytes = try randomBytes(count: nonceByteCount)
    let nonce = try ChaChaPoly.Nonce(data: nonceBytes)
    let sealedBox = try ChaChaPoly.seal(
      jsonBytes,
      using: key,
      nonce: nonce,
      authenticating: spoolAad
    )

    let totalCount = magicBytes.count + 1 + nonceByteCount + sealedBox.ciphertext.count + sealedBox.tag.count
    guard totalCount <= maxSpoolFileBytes else {
      throw SpoolCryptoError.payloadExceedsCap
    }

    var frame = Data(capacity: totalCount)
    frame.append(magicBytes)
    frame.append(formatVersion)
    frame.append(nonceBytes)
    frame.append(sealedBox.ciphertext)
    frame.append(sealedBox.tag)
    return frame
  }

  /// Decrypts an incoming APNs E2EE notification envelope (`nonce` 12B || `ciphertext` || `tag` 16B).
  static func decryptPushPayload(
    combinedBase64: String,
    using pushKey: SymmetricKey
  ) throws -> NseSpoolEntryPayload {
    guard let raw = Data(base64Encoded: combinedBase64), raw.count >= nonceByteCount + 16 else {
      throw SpoolCryptoError.malformedCipherEnvelope
    }
    let sealedBox = try ChaChaPoly.SealedBox(combined: raw)
    var plaintext = try ChaChaPoly.open(sealedBox, using: pushKey, authenticating: pushAad)
    defer {
      plaintext.resetBytes(in: 0..<plaintext.count)
    }
    let decoded = try JSONDecoder().decode(NseSpoolEntryPayload.self, from: plaintext)
    try decoded.validate()
    return decoded
  }

  static func randomBytes(count: Int) throws -> Data {
    var buffer = Data(count: count)
    let status = buffer.withUnsafeMutableBytes { ptr -> OSStatus in
      guard let base = ptr.baseAddress else { return errSecParam }
      return SecRandomCopyBytes(kSecRandomDefault, count, base)
    }
    guard status == errSecSuccess else {
      throw SpoolCryptoError.rngFailure
    }
    return buffer
  }
}
