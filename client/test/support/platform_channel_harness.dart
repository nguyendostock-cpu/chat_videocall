import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// Simulates a native EventChannel success payload on [channelName] during unit tests.
Future<void> emitEventChannelPayload(
  TestDefaultBinaryMessenger messenger,
  String channelName,
  Object? payload,
) async {
  await messenger.handlePlatformMessage(
    channelName,
    const StandardMethodCodec().encodeSuccessEnvelope(payload),
    (_) {},
  );
}

/// Registers a no-op mock handler on [channelName] so EventChannel listen/cancel succeeds.
void attachMockEventChannel(TestDefaultBinaryMessenger messenger, String channelName) {
  messenger.setMockMethodCallHandler(MethodChannel(channelName), (call) async => null);
}
