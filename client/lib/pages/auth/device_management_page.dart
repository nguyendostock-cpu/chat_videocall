import 'dart:async';

import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

class DeviceManagementPage extends ConsumerStatefulWidget {
  const DeviceManagementPage({super.key});

  @override
  ConsumerState<DeviceManagementPage> createState() => _DeviceManagementPageState();
}

class _DeviceManagementPageState extends ConsumerState<DeviceManagementPage> {
  List<DeviceDto>? _lastDevices;

  IconData _platformIcon(ClientPlatform platform) {
    return switch (platform) {
      ClientPlatform.android => Icons.phone_android,
      ClientPlatform.ios => Icons.phone_iphone,
      ClientPlatform.windows => Icons.desktop_windows,
      ClientPlatform.macos => Icons.laptop_mac,
      ClientPlatform.linux => Icons.computer,
    };
  }

  Future<void> _confirmRevoke(BuildContext context, DeviceDto device) async {
    final confirmed = await showAdaptiveConfirmDialog(
      context: context,
      title: device.isCurrent ? 'Cảnh báo tự thu hồi thiết bị' : 'Thu hồi phiên thiết bị',
      message: device.isCurrent
          ? 'Bạn đang thu hồi chính thiết bị hiện tại (${device.deviceName}). '
              'Thao tác này sẽ đăng xuất bạn ngay lập tức và xóa khóa phiên cục bộ.'
          : 'Đăng xuất từ xa thiết bị "${device.deviceName}"?',
      confirmLabel: device.isCurrent ? 'Thu hồi & Đăng xuất' : 'Thu hồi',
      isDestructive: device.isCurrent,
    );
    if (confirmed != true || !mounted) return;
    await ref.read(deviceManagementProvider.notifier).revokeDevice(device);
  }

  @override
  Widget build(BuildContext context) {
    final devicesAsync = ref.watch(deviceManagementProvider);
    final loadedData = devicesAsync.asData?.value;
    if (loadedData != null) {
      _lastDevices = loadedData;
    }
    final existing = loadedData ?? _lastDevices;
    final showRefreshBar =
        devicesAsync.isRefreshing || (devicesAsync.isLoading && existing != null);

    return Scaffold(
      appBar: AppBar(
        title: const Text('Thiết bị đã đăng nhập'),
        actions: <Widget>[
          IconButton(
            tooltip: 'Làm mới',
            onPressed: () => unawaited(ref.read(deviceManagementProvider.notifier).refresh()),
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      body: Column(
        children: <Widget>[
          if (showRefreshBar) const LinearProgressIndicator(minHeight: 2),
          Expanded(
            child: _buildBody(context, devicesAsync, existing),
          ),
        ],
      ),
    );
  }

  Widget _buildBody(
    BuildContext context,
    AsyncValue<List<DeviceDto>> devicesAsync,
    List<DeviceDto>? existing,
  ) {
    if (existing == null) {
      if (devicesAsync.hasError) {
        return Center(
          child: Padding(
            padding: const EdgeInsets.all(AppSpacing.xxl),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  resolveCoreErrorMessage(devicesAsync.error!),
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: AppSpacing.md),
                FilledButton.tonalIcon(
                  onPressed: () => unawaited(ref.read(deviceManagementProvider.notifier).refresh()),
                  icon: const Icon(Icons.refresh),
                  label: const Text('Thử lại'),
                ),
              ],
            ),
          ),
        );
      }
      return const Center(child: AdaptiveLoadingIndicator());
    }

    final colors = Theme.of(context).colorScheme;
    return LayoutBuilder(
      builder: (context, constraints) {
        final horizontalPadding = AppBreakpoints.horizontalPaddingFor(constraints.maxWidth);
        return RefreshIndicator(
          onRefresh: () => ref.read(deviceManagementProvider.notifier).refresh(),
          child: AdaptiveScrollbar(
            builder: (context, scrollController) {
              if (existing.isEmpty) {
                return ListView(
                  controller: scrollController,
                  physics: AlwaysScrollableScrollPhysics(
                    parent: AppBreakpoints.scrollPhysicsFor(context),
                  ),
                  padding: EdgeInsets.symmetric(
                    horizontal: horizontalPadding,
                    vertical: AppSpacing.xxl,
                  ),
                  children: <Widget>[
                    Center(
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Icon(Icons.devices_other, size: 48, color: colors.onSurfaceVariant),
                            const SizedBox(height: AppSpacing.md),
                            const Text('Không có thiết bị nào đang hoạt động.'),
                          ],
                        ),
                      ),
                    ),
                  ],
                );
              }

              return Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
                  child: ListView.separated(
                    controller: scrollController,
                    physics: AlwaysScrollableScrollPhysics(
                      parent: AppBreakpoints.scrollPhysicsFor(context),
                    ),
                    padding: EdgeInsets.symmetric(
                      horizontal: horizontalPadding,
                      vertical: AppSpacing.lg,
                    ),
                    itemCount: existing.length,
                    separatorBuilder: (_, __) => const SizedBox(height: AppSpacing.sm),
                    itemBuilder: (context, index) {
                      final device = existing[index];
                      return Card(
                        margin: EdgeInsets.zero,
                        child: ListTile(
                          leading: CircleAvatar(
                            backgroundColor: device.isCurrent
                                ? colors.primaryContainer
                                : colors.surfaceContainerHighest,
                            foregroundColor: device.isCurrent
                                ? colors.onPrimaryContainer
                                : colors.onSurfaceVariant,
                            child: Icon(_platformIcon(device.platform)),
                          ),
                          title: Row(
                            children: <Widget>[
                              Flexible(
                                child: Text(
                                  device.deviceName,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                              if (device.isCurrent) ...<Widget>[
                                const SizedBox(width: AppSpacing.sm),
                                const Chip(
                                  label: Text('Thiết bị này'),
                                  visualDensity: VisualDensity.compact,
                                ),
                              ],
                            ],
                          ),
                          subtitle: Text(
                            '${device.platform.name.toUpperCase()} • v${device.appVersion}',
                          ),
                          trailing: TextButton(
                            onPressed: () => unawaited(_confirmRevoke(context, device)),
                            child: const Text('Thu hồi'),
                          ),
                        ),
                      );
                    },
                  ),
                ),
              );
            },
          ),
        );
      },
    );
  }
}
