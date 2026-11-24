import CryptoKit
import Foundation
import UserNotifications

/// iOS Notification Service Extension (< 24 MB Jetsam cap, 0 database access, US-033 AC#2).
/// Decrypts incoming E2EE push payload using Keychain Access Group key, displays local banner,
/// and appends an authenticated `.spool.enc` file into App Group for Main App ingestion.
final class NotificationService: UNNotificationServiceExtension {
  private var contentHandler: ((UNNotificationContent) -> Void)?
  private var bestAttemptContent: UNMutableNotificationContent?

  override func didReceive(
    _ request: UNNotificationRequest,
    withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
  ) {
    self.contentHandler = contentHandler
    let mutableContent = (request.content.mutableCopy() as? UNMutableNotificationContent)
      ?? UNMutableNotificationContent()
    self.bestAttemptContent = mutableContent

    autoreleasepool {
      processNotificationContent(mutableContent)
    }
    contentHandler(mutableContent)
  }

  override func serviceExtensionTimeWillExpire() {
    if let contentHandler, let bestAttemptContent {
      if bestAttemptContent.body.isEmpty {
        bestAttemptContent.body = "New encrypted message"
      }
      contentHandler(bestAttemptContent)
    }
  }

  private func processNotificationContent(_ content: UNMutableNotificationContent) {
    let userInfo = content.userInfo
    guard let entry = decodeEntry(from: userInfo) else {
      return
    }

    do {
      let spoolKey = try KeychainSpoolKeyStore.loadSpoolKey()
      _ = try SpoolFileWriter.writeSpoolEntry(entry, using: spoolKey)
      content.title = (userInfo["sender_display_name"] as? String) ?? content.title
      content.body = entry.bodyText.isEmpty ? "New encrypted message" : entry.bodyText
      content.threadIdentifier = entry.conversationId
    } catch {
      // Never lose push display on transient Keychain/storage errors; Main App syncs via delta.
      if content.body.isEmpty {
        content.body = "New encrypted message"
      }
    }
  }

  private func decodeEntry(from userInfo: [AnyHashable: Any]) -> SpoolCrypto.NseSpoolEntryPayload? {
    if let sealedPayloadB64 = userInfo["nse_ciphertext_b64"] as? String, !sealedPayloadB64.isEmpty {
      guard let pushKey = try? KeychainSpoolKeyStore.loadPushDecryptKey(),
            let entry = try? SpoolCrypto.decryptPushPayload(
              combinedBase64: sealedPayloadB64,
              using: pushKey
            ) else {
        return nil
      }
      return entry
    }

    guard let serverMsgId = nonEmpty(userInfo["server_msg_id"]),
          let clientMsgId = nonEmpty(userInfo["client_msg_id"]),
          let conversationId = nonEmpty(userInfo["conversation_id"]),
          let senderId = nonEmpty(userInfo["sender_id"]) else {
      return nil
    }

    let nowMs = Int64(Date().timeIntervalSince1970 * 1000.0)
    let epoch = (userInfo["timeline_epoch"] as? NSNumber)?.int64Value ?? 1
    let seqId = (userInfo["seq_id"] as? NSNumber)?.int64Value ?? 0
    let createdAtMs = (userInfo["created_at_ms"] as? NSNumber)?.int64Value ?? nowMs
    let receivedAtMs = (userInfo["received_at_ms"] as? NSNumber)?.int64Value ?? nowMs
    let msgType = nonEmpty(userInfo["msg_type"]) ?? "TEXT"
    let bodyText = (userInfo["body_text"] as? String) ?? ""

    return SpoolCrypto.NseSpoolEntryPayload(
      serverMsgId: serverMsgId,
      clientMsgId: clientMsgId,
      conversationId: conversationId,
      timelineEpoch: epoch,
      seqId: seqId,
      senderId: senderId,
      msgType: msgType,
      bodyText: bodyText,
      createdAtMs: createdAtMs,
      receivedAtMs: receivedAtMs
    )
  }

  private func nonEmpty(_ value: Any?) -> String? {
    guard let text = value as? String else { return nil }
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    return trimmed.isEmpty ? nil : trimmed
  }
}
