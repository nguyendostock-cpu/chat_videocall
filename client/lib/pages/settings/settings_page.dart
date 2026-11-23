import 'dart:async';

import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/features/settings/permission_health_controller.dart';
import 'package:chat_client/features/settings/settings_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:chat_client/widgets/safety/delete_account_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class SettingsPage extends ConsumerStatefulWidget {
  const SettingsPage({super.key});

  @override
  ConsumerState<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends ConsumerState<SettingsPage> {
  final _logPathController = TextEditingController(text: 'diagnostic_logs.jsonl');

  @override
  void dispose() {
    _logPathController.dispose();
    super.dispose();
  }

  Future<void> _logout() async {
    await ref.read(sessionProvider.notifier).logout();
    if (!mounted) return;
    context.go(AppRoutes.login);
  }

  Future<void> _openDeleteAccountDialog() async {
    final deleted = await showDialog<bool>(
      context: context,
      builder: (_) => DeleteAccountDialog(
        onConfirmDelete: (password) async {
          final ok = await ref.read(safetyControllerProvider.notifier).deleteAccount(password);
          if (ok) return null;
          return ref.read(safetyControllerProvider).errorMessage ??
              L10nKeys.resolve(L10nKeys.errorInternal);
        },
      ),
    );
    if (deleted == true && mounted) {
      context.go(AppRoutes.login);
    }
  }

  @override
  Widget build(BuildContext context) {
    final themeMode = ref.watch(themeModeProvider);
    final linuxKeyringMissing = ref.watch(linuxKeyringMissingProvider);
    final isRunningMaintenance = ref.watch(
      settingsControllerProvider.select((s) => s.isRunningMaintenance),
    );
    final isExportingLogs = ref.watch(
      settingsControllerProvider.select((s) => s.isExportingLogs),
    );
    final maintenanceReport = ref.watch(
      settingsControllerProvider.select((s) => s.maintenanceReport),
    );
    final exportedLogPath = ref.watch(
      settingsControllerProvider.select((s) => s.exportedLogPath),
    );
    final errorMessage = ref.watch(
      settingsControllerProvider.select((s) => s.errorMessage),
    );

    return Scaffold(
      appBar: AppBar(title: const Text('Cài đặt & Chẩn đoán')),
      body: SingleChildScrollView(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            if (linuxKeyringMissing) ...<Widget>[
              Card(
                color: Theme.of(context).colorScheme.errorContainer,
                child: const Padding(
                  padding: EdgeInsets.all(12),
                  child: Row(
                    children: <Widget>[
                      Icon(Icons.warning_amber),
                      SizedBox(width: 12),
                      Expanded(
                        child: Text(
                          'Không phát hiện Linux Keyring / Secret Service daemon. '
                          'Phiên đăng nhập đang dùng bộ nhớ RAM tạm thời.',
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 12),
            ],
            if (errorMessage != null) ...<Widget>[
              Text(
                errorMessage,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
              const SizedBox(height: 12),
            ],
            Text('Giao diện', style: Theme.of(context).textTheme.titleMedium),
            const SizedBox(height: 8),
            SegmentedButton<ThemeMode>(
              segments: const <ButtonSegment<ThemeMode>>[
                ButtonSegment<ThemeMode>(value: ThemeMode.system, label: Text('Hệ thống')),
                ButtonSegment<ThemeMode>(value: ThemeMode.light, label: Text('Sáng')),
                ButtonSegment<ThemeMode>(value: ThemeMode.dark, label: Text('Tối')),
              ],
              selected: <ThemeMode>{themeMode},
              onSelectionChanged: (selection) {
                ref.read(themeModeProvider.notifier).setThemeMode(selection.first);
              },
            ),
            const Divider(height: 24),
            ListTile(
              leading: const Icon(Icons.devices),
              title: const Text('Quản lý thiết bị'),
              onTap: () => context.push(AppRoutes.devices),
            ),
            ListTile(
              leading: const Icon(Icons.lock_reset),
              title: const Text('Đổi mật khẩu'),
              onTap: () => context.push(AppRoutes.changePassword),
            ),
            ListTile(
              leading: const Icon(Icons.contacts),
              title: const Text('Hồ sơ, Danh bạ & Chặn'),
              onTap: () => context.push(AppRoutes.contacts),
            ),
            const Divider(height: 24),
            Text('Bảo trì & Nhật ký Zero-PII', style: Theme.of(context).textTheme.titleMedium),
            const SizedBox(height: 8),
            FilledButton.tonalIcon(
              onPressed: isRunningMaintenance
                  ? null
                  : () => ref.read(settingsControllerProvider.notifier).runIdleMaintenance(),
              icon: const Icon(Icons.cleaning_services),
              label: Text(
                isRunningMaintenance ? 'Đang bảo trì SQLite...' : 'Chạy bảo trì bộ nhớ đệm',
              ),
            ),
            if (maintenanceReport != null)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  'Đã thu hồi ${maintenanceReport.reclaimedBytes} bytes '
                  '(WAL checkpoint: ${maintenanceReport.walCheckpointed ? 'OK' : 'Skipped'}).',
                ),
              ),
            const SizedBox(height: 12),
            Row(
              children: <Widget>[
                Expanded(
                  child: TextField(
                    controller: _logPathController,
                    decoration: const InputDecoration(
                      labelText: 'Đường dẫn xuất log chẩn đoán',
                      border: OutlineInputBorder(),
                      isDense: true,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: isExportingLogs
                      ? null
                      : () {
                          unawaited(
                            ref
                                .read(settingsControllerProvider.notifier)
                                .exportDiagnosticLogs(_logPathController.text),
                          );
                        },
                  child: const Text('Xuất log'),
                ),
              ],
            ),
            if (exportedLogPath != null)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text('Đã xuất nhật ký tại: $exportedLogPath'),
              ),
            const SizedBox(height: 24),
            SwitchListTile(
              title: Text(L10nKeys.resolve(L10nKeys.settingsDndTitle)),
              subtitle: Text(L10nKeys.resolve(L10nKeys.settingsDndSubtitle)),
              value: ref.watch(dndEnabledProvider),
              onChanged: (enabled) {
                ref.read(dndEnabledProvider.notifier).setEnabled(enabled);
              },
            ),
            if (ref.watch(permissionHealthProvider).value case final health?) ...<Widget>[
              const SizedBox(height: 12),
              PermissionHealthWizardCard(
                health: health,
                onOpenNotificationSettings: () {
                  unawaited(ref.read(permissionHealthProvider.notifier).openNotificationSettings());
                },
                onOpenFullScreenIntentSettings: () {
                  unawaited(
                    ref.read(permissionHealthProvider.notifier).openFullScreenIntentSettings(),
                  );
                },
                onOpenBatterySettings: () {
                  unawaited(ref.read(permissionHealthProvider.notifier).openBatterySettings());
                },
                onRefresh: () {
                  unawaited(ref.read(permissionHealthProvider.notifier).refresh());
                },
              ),
            ],
            const SizedBox(height: 24),
            OutlinedButton.icon(
              onPressed: _logout,
              icon: const Icon(Icons.logout),
              label: const Text('Đăng xuất'),
            ),
            const SizedBox(height: 12),
            TextButton.icon(
              style: TextButton.styleFrom(
                foregroundColor: Theme.of(context).colorScheme.error,
              ),
              onPressed: () => unawaited(_openDeleteAccountDialog()),
              icon: const Icon(Icons.delete_forever),
              label: Text(L10nKeys.resolve(L10nKeys.safetyDeleteTitle)),
            ),
          ],
        ),
      ),
    );
  }
}
