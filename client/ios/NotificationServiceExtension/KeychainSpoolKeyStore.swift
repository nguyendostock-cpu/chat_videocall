import CryptoKit
import Foundation
import Security

/// Reads 256-bit symmetric keys shared between Main App and NSE via Keychain Access Group.
/// Strictly confined to Security.framework; zero database access (< 24 MB Jetsam budget).
enum KeychainSpoolKeyStore {
  static let keychainService = "com.chatvideocall.client.nse"
  static let spoolKeyAccount = "nse_spool_key"
  static let pushKeyAccount = "nse_push_decrypt_key"
  static let defaultSharedAccessGroupSuffix = "com.chatvideocall.client.shared"

  enum KeyStoreError: Error {
    case missingKey
    case invalidKeyLength
    case keychainFailure(OSStatus)
  }

  static func loadSpoolKey(accessGroup: String? = resolvedAccessGroup()) throws -> SymmetricKey {
    try loadSymmetricKey(account: spoolKeyAccount, accessGroup: accessGroup)
  }

  static func loadPushDecryptKey(accessGroup: String? = resolvedAccessGroup()) throws -> SymmetricKey {
    try loadSymmetricKey(account: pushKeyAccount, accessGroup: accessGroup)
  }

  static func resolvedAccessGroup() -> String? {
    if let teamPrefix = Bundle.main.object(forInfoDictionaryKey: "AppIdentifierPrefix") as? String,
       !teamPrefix.isEmpty {
      return "\(teamPrefix)\(defaultSharedAccessGroupSuffix)"
    }
    return nil
  }

  private static func loadSymmetricKey(account: String, accessGroup: String?) throws -> SymmetricKey {
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: keychainService,
      kSecAttrAccount as String: account,
      kSecReturnData as String: true,
      kSecMatchLimit as String: kSecMatchLimitOne,
    ]
    if let accessGroup, !accessGroup.isEmpty {
      query[kSecAttrAccessGroup as String] = accessGroup
    }

    var item: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &item)
    if status == errSecItemNotFound {
      throw KeyStoreError.missingKey
    }
    guard status == errSecSuccess else {
      throw KeyStoreError.keychainFailure(status)
    }
    guard var keyData = item as? Data else {
      throw KeyStoreError.invalidKeyLength
    }
    defer {
      keyData.resetBytes(in: 0..<keyData.count)
    }
    guard keyData.count == 32 else {
      throw KeyStoreError.invalidKeyLength
    }
    return SymmetricKey(data: keyData)
  }
}
