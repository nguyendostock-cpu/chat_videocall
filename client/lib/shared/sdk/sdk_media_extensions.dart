import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Extended media transfer SDK contract (`Sub-Wave 5.1B M1`) implemented by [FrbChatCoreSdk]
/// without breaking existing [ChatCoreSdk] test mocks.
abstract interface class ChatMediaExtendedSdk {
  Future<MessageDto> sendMediaFileWithOptions({
    required String conversationId,
    required String localFilePath,
    required bool preserveOriginalQuality,
    String? caption,
  });

  Future<String> downloadMediaThumbnail(String mediaId);

  Future<bool> cancelMediaTransfer(String transferId);
}

/// Resolves [ChatMediaExtendedSdk] from [chatCoreSdkProvider] when supported by the active SDK.
final chatMediaExtendedSdkProvider = Provider<ChatMediaExtendedSdk?>((ref) {
  try {
    final coreSdk = ref.watch(chatCoreSdkProvider);
    if (coreSdk case final ChatMediaExtendedSdk extended) {
      return extended;
    }
  } on Object {
    // Fallback cleanly in isolated widget tests that do not override chatCoreSdkProvider.
  }
  return null;
});
