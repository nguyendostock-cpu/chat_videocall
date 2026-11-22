import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Root `core-sdk` provider overridden at app startup (`WP-10`).
final chatCoreSdkProvider = Provider<ChatCoreSdk>((ref) {
  throw UnimplementedError('ChatCoreSdk provider must be overridden at app startup (WP-10).');
});

/// Global auto-disposing stream of [CoreEvent] pushed from `core-sdk`.
final coreEventsProvider = StreamProvider.autoDispose<CoreEvent>((ref) {
  return ref.watch(chatCoreSdkProvider).events;
});

/// Global connection status derived from [ConnectionStateChangedEvent].
final connectionStateProvider = NotifierProvider<ConnectionStateController, ConnectionStateDto>(
  ConnectionStateController.new,
);

class ConnectionStateController extends Notifier<ConnectionStateDto> {
  @override
  ConnectionStateDto build() {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final ConnectionStateChangedEvent event)) {
        state = event.state;
      }
    });
    return ConnectionStateDto.connecting;
  }
}
