import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Controller loading Android 14+ notification, Full-Screen Intent, and OEM battery (`US-022`).
final permissionHealthProvider =
    AsyncNotifierProvider.autoDispose<PermissionHealthController, AndroidCallPermissionHealth>(
  PermissionHealthController.new,
);

class PermissionHealthController extends AsyncNotifier<AndroidCallPermissionHealth> {
  @override
  Future<AndroidCallPermissionHealth> build() {
    return ref.watch(androidCallBridgeProvider).checkPermissionHealth();
  }

  Future<void> refresh() async {
    state = const AsyncValue.loading();
    state = await AsyncValue.guard(
      () => ref.read(androidCallBridgeProvider).checkPermissionHealth(),
    );
  }

  Future<void> openNotificationSettings() async {
    await ref.read(androidCallBridgeProvider).openNotificationSettings();
  }

  Future<void> openFullScreenIntentSettings() async {
    await ref.read(androidCallBridgeProvider).openFullScreenIntentSettings();
  }

  Future<void> openBatterySettings() async {
    await ref.read(androidCallBridgeProvider).openBatterySettings();
  }
}
