import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

class DeviceManagementPage extends ConsumerWidget {
  const DeviceManagementPage({super.key});

  Future<void> _confirmRevoke(
    BuildContext context,
    WidgetRef ref,
    DeviceDto device,
  ) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) {
        return AlertDialog(
          title: Text(
            device.isCurrent ? 'Cảnh báo tự thu hồi thiết bị' : 'Thu hồi phiên thiết bị',
          ),
          content: Text(
            device.isCurrent
                ? 'Bạn đang thu hồi chính thiết bị hiện tại (${device.deviceName}). '
                    'Thao tác này sẽ đăng xuất bạn ngay lập tức và xóa khóa phiên cục bộ.'
                : 'Đăng xuất từ xa thiết bị "${device.deviceName}"?',
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(false),
              child: const Text('Hủy'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(dialogContext).pop(true),
              child: Text(device.isCurrent ? 'Thu hồi & Đăng xuất' : 'Thu hồi'),
            ),
          ],
        );
      },
    );
    if (confirmed != true || !context.mounted) return;
    await ref.read(deviceManagementProvider.notifier).revokeDevice(device);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final devicesAsync = ref.watch(deviceManagementProvider);

    return Scaffold(
      appBar: AppBar(
        title: const Text('Thiết bị đã đăng nhập'),
        actions: <Widget>[
          IconButton(
            onPressed: () => ref.read(deviceManagementProvider.notifier).refresh(),
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      body: switch (devicesAsync) {
        AsyncLoading() => const Center(child: CircularProgressIndicator()),
        AsyncError(:final error) => Center(
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: Text(resolveCoreErrorMessage(error)),
            ),
          ),
        AsyncData(:final value) => value.isEmpty
            ? const Center(child: Text('Không có thiết bị nào đang hoạt động.'))
            : ListView.separated(
                itemCount: value.length,
                separatorBuilder: (_, __) => const Divider(height: 1),
                itemBuilder: (context, index) {
                  final device = value[index];
                  return ListTile(
                    leading: Icon(
                      device.platform == ClientPlatform.android ||
                              device.platform == ClientPlatform.ios
                          ? Icons.smartphone
                          : Icons.computer,
                    ),
                    title: Row(
                      children: <Widget>[
                        Flexible(child: Text(device.deviceName)),
                        if (device.isCurrent) ...<Widget>[
                          const SizedBox(width: 8),
                          const Chip(label: Text('Thiết bị này')),
                        ],
                      ],
                    ),
                    subtitle: Text(
                      '${device.platform.name.toUpperCase()} • v${device.appVersion}',
                    ),
                    trailing: TextButton(
                      onPressed: () => _confirmRevoke(context, ref, device),
                      child: const Text('Thu hồi'),
                    ),
                  );
                },
              ),
      },
    );
  }
}
