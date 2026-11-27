import 'dart:async';

import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/features/settings/permission_health_controller.dart';
import 'package:chat_client/features/settings/settings_controller.dart';
import 'package:chat_client/features/settings/telemetry_transport_controller.dart';
import 'package:chat_client/pages/storage/lan_qr_transfer_page.dart';
import 'package:chat_client/pages/storage/storage_management_page.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:chat_client/widgets/safety/delete_account_dialog.dart';
import 'package:chat_client/widgets/settings/settings_section_card.dart';
import 'package:chat_client/widgets/settings/telemetry_opt_in_card.dart';
import 'package:chat_client/widgets/settings/transport_diagnostics_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class SettingsPage extends ConsumerStatefulWidget {
  const SettingsPage({this.embeddedMode = false, super.key});

  final bool embeddedMode;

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

  void _open(BuildContext context, String route, Widget fallbackPage) {
    if (GoRouter.maybeOf(context) != null) {
      unawaited(context.push(route));
      return;
    }
    unawaited(Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => fallbackPage)));
  }

  Future<void> _previewTelemetrySample(BuildContext context) async {
    final sample =
        await ref.read(telemetryTransportControllerProvider.notifier).loadSamplePreview();
    if (!context.mounted || sample == null) return;
    await showTelemetrySamplePreviewDialog(context: context, jsonSample: sample);
  }

  Widget _navTile({required IconData icon, required String title, required VoidCallback onTap}) {
    return ListTile(
      contentPadding: EdgeInsets.zero,
      leading: Icon(icon),
      title: Text(title),
      trailing: const Icon(Icons.chevron_right),
      onTap: onTap,
    );
  }

  @override
  Widget build(BuildContext context) {
    final themeMode = ref.watch(themeModeProvider);
    final linuxKeyringMissing = ref.watch(linuxKeyringMissingProvider);
    final isRunningMaintenance = ref.watch(
      settingsControllerProvider.select((s) => s.isRunningMaintenance),
    );
    final isExportingLogs = ref.watch(settingsControllerProvider.select((s) => s.isExportingLogs));
    final maintenanceReport = ref.watch(
      settingsControllerProvider.select((s) => s.maintenanceReport),
    );
    final exportedLogPath = ref.watch(settingsControllerProvider.select((s) => s.exportedLogPath));
    final errorMessage = ref.watch(settingsControllerProvider.select((s) => s.errorMessage));
    final telemetryTransport = ref.watch(telemetryTransportControllerProvider);
    final telemetryNotifier = ref.read(telemetryTransportControllerProvider.notifier);
    final permHealth = ref.watch(permissionHealthProvider).value;
    final permNotifier = ref.read(permissionHealthProvider.notifier);
    final colors = Theme.of(context).colorScheme;
    final locale = resolveAppLocale(context);
    void nav(String route, Widget page) => _open(context, route, page);

    return Scaffold(
      appBar: AppBar(
        automaticallyImplyLeading: !widget.embeddedMode,
        title: const Text('Cài đặt & Chẩn đoán'),
      ),
      body: LayoutBuilder(
        builder: (context, constraints) {
          final horizontalPadding = AppBreakpoints.horizontalPaddingFor(constraints.maxWidth);
          return AdaptiveScrollbar(
            builder: (context, scrollController) => SingleChildScrollView(
              controller: scrollController,
              physics: AppBreakpoints.scrollPhysicsFor(context),
              padding: EdgeInsets.symmetric(
                horizontal: horizontalPadding,
                vertical: AppSpacing.lg,
              ),
              child: Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      if (linuxKeyringMissing) ...<Widget>[
                        const AppNoticeBanner(
                          message: 'Không phát hiện Linux Keyring / Secret Service daemon. '
                              'Phiên đăng nhập đang dùng bộ nhớ RAM tạm thời.',
                          tone: AppNoticeTone.error,
                          liveRegion: true,
                        ),
                        const SizedBox(height: AppSpacing.md),
                      ],
                      if (errorMessage != null) ...<Widget>[
                        AppNoticeBanner(
                          message: errorMessage,
                          tone: AppNoticeTone.error,
                          liveRegion: true,
                        ),
                        const SizedBox(height: AppSpacing.md),
                      ],
                      SettingsSectionCard(
                        title: 'Giao diện & Thông báo',
                        icon: Icons.palette_outlined,
                        children: <Widget>[
                          SegmentedButton<ThemeMode>(
                            segments: const <ButtonSegment<ThemeMode>>[
                              ButtonSegment<ThemeMode>(
                                value: ThemeMode.system,
                                label: Text('Hệ thống'),
                              ),
                              ButtonSegment<ThemeMode>(value: ThemeMode.light, label: Text('Sáng')),
                              ButtonSegment<ThemeMode>(value: ThemeMode.dark, label: Text('Tối')),
                            ],
                            selected: <ThemeMode>{themeMode},
                            onSelectionChanged: (selection) {
                              ref.read(themeModeProvider.notifier).setThemeMode(selection.first);
                            },
                          ),
                          const SizedBox(height: AppSpacing.sm),
                          SwitchListTile.adaptive(
                            contentPadding: EdgeInsets.zero,
                            title: Text(L10nKeys.resolve(L10nKeys.settingsDndTitle)),
                            subtitle: Text(L10nKeys.resolve(L10nKeys.settingsDndSubtitle)),
                            value: ref.watch(dndEnabledProvider),
                            onChanged: (enabled) {
                              ref.read(dndEnabledProvider.notifier).setEnabled(enabled);
                            },
                          ),
                        ],
                      ),
                      const SizedBox(height: AppSpacing.lg),
                      SettingsSectionCard(
                        title: 'Tài khoản & Bảo mật',
                        icon: Icons.shield_outlined,
                        children: <Widget>[
                          _navTile(
                            icon: Icons.devices,
                            title: 'Quản lý thiết bị',
                            onTap: () => unawaited(context.push(AppRoutes.devices)),
                          ),
                          _navTile(
                            icon: Icons.lock_reset,
                            title: 'Đổi mật khẩu',
                            onTap: () => unawaited(context.push(AppRoutes.changePassword)),
                          ),
                          if (!widget.embeddedMode)
                            _navTile(
                              icon: Icons.contacts,
                              title: 'Hồ sơ, Danh bạ & Chặn',
                              onTap: () => unawaited(context.push(AppRoutes.contacts)),
                            ),
                          _navTile(
                            icon: Icons.pie_chart_outline,
                            title: L10nKeys.resolve(
                              L10nStorageMessages.dashboardTitle,
                              locale: locale,
                            ),
                            onTap: () => nav(
                              AppRoutes.storageManagement,
                              StorageManagementPage(locale: locale),
                            ),
                          ),
                          _navTile(
                            icon: Icons.enhanced_encryption,
                            title: L10nKeys.resolve(L10nKeys.storageSecurityTitle, locale: locale),
                            onTap: () =>
                                nav(AppRoutes.storageSecurity, const StorageSecurityPage()),
                          ),
                          _navTile(
                            icon: Icons.qr_code_2,
                            title: L10nKeys.resolve(L10nKeys.lanTransferTitle),
                            onTap: () => nav(AppRoutes.lanTransfer, const LanQrTransferPage()),
                          ),
                        ],
                      ),
                      const SizedBox(height: AppSpacing.lg),
                      SettingsSectionCard(
                        title: 'Mạng & Chẩn đoán',
                        icon: Icons.monitor_heart_outlined,
                        children: <Widget>[
                          if (permHealth != null) ...<Widget>[
                            PermissionHealthWizardCard(
                              health: permHealth,
                              onOpenNotificationSettings: () =>
                                  unawaited(permNotifier.openNotificationSettings()),
                              onOpenFullScreenIntentSettings: () =>
                                  unawaited(permNotifier.openFullScreenIntentSettings()),
                              onOpenBatterySettings: () =>
                                  unawaited(permNotifier.openBatterySettings()),
                              onRefresh: () => unawaited(permNotifier.refresh()),
                            ),
                            const SizedBox(height: AppSpacing.md),
                          ],
                          TelemetryOptInCard(
                            telemetry: telemetryTransport.telemetry,
                            onToggleOptIn: (enabled) =>
                                unawaited(telemetryNotifier.setTelemetryOptIn(enabled)),
                            onPreviewSample: () => unawaited(_previewTelemetrySample(context)),
                          ),
                          const SizedBox(height: AppSpacing.md),
                          TransportDiagnosticsCard(
                            status: telemetryTransport.transport,
                            onSelectRegion: (regionId) =>
                                unawaited(telemetryNotifier.setPreferredMediaRegion(regionId)),
                            onRefresh: () => unawaited(telemetryNotifier.refresh()),
                          ),
                          const Divider(height: AppSpacing.xxl),
                          Text(
                            'Bảo trì & Nhật ký Zero-PII',
                            style: Theme.of(context).textTheme.titleSmall,
                          ),
                          const SizedBox(height: AppSpacing.sm),
                          FilledButton.tonalIcon(
                            onPressed: isRunningMaintenance
                                ? null
                                : () => ref
                                    .read(settingsControllerProvider.notifier)
                                    .runIdleMaintenance(),
                            icon: isRunningMaintenance
                                ? const AdaptiveLoadingIndicator(size: 16)
                                : const Icon(Icons.cleaning_services),
                            label: Text(
                              L10nKeys.resolve(
                                isRunningMaintenance
                                    ? L10nStorageMessages.actionOptimizingSqlite
                                    : L10nStorageMessages.actionOptimizeSqlite,
                                locale: locale,
                              ),
                            ),
                          ),
                          if (maintenanceReport != null)
                            Padding(
                              padding: const EdgeInsets.only(top: AppSpacing.sm),
                              child: Text(
                                L10nKeys.resolveParams(
                                  L10nStorageMessages.sqliteReclaimedSummary,
                                  <String, String>{
                                    'size': formatFileSize(maintenanceReport.reclaimedBytes),
                                    'wal': maintenanceReport.walCheckpointed ? 'OK' : 'Skipped',
                                  },
                                  locale: locale,
                                ),
                              ),
                            ),
                          const SizedBox(height: AppSpacing.md),
                          Row(
                            children: <Widget>[
                              Expanded(
                                child: TextField(
                                  controller: _logPathController,
                                  decoration: const InputDecoration(
                                    labelText: 'Đường dẫn xuất log chẩn đoán',
                                    isDense: true,
                                  ),
                                ),
                              ),
                              const SizedBox(width: AppSpacing.sm),
                              FilledButton(
                                onPressed: isExportingLogs
                                    ? null
                                    : () => unawaited(
                                          ref
                                              .read(settingsControllerProvider.notifier)
                                              .exportDiagnosticLogs(_logPathController.text),
                                        ),
                                child: const Text('Xuất log'),
                              ),
                            ],
                          ),
                          if (exportedLogPath != null)
                            Padding(
                              padding: const EdgeInsets.only(top: AppSpacing.sm),
                              child: Text('Đã xuất nhật ký tại: $exportedLogPath'),
                            ),
                        ],
                      ),
                      const SizedBox(height: AppSpacing.lg),
                      SettingsSectionCard(
                        title: 'Phiên & Tài khoản',
                        icon: Icons.manage_accounts_outlined,
                        children: <Widget>[
                          OutlinedButton.icon(
                            onPressed: _logout,
                            icon: const Icon(Icons.logout),
                            label: const Text('Đăng xuất'),
                          ),
                          const SizedBox(height: AppSpacing.sm),
                          TextButton.icon(
                            style: TextButton.styleFrom(foregroundColor: colors.error),
                            onPressed: () => unawaited(_openDeleteAccountDialog()),
                            icon: const Icon(Icons.delete_forever),
                            label: Text(L10nKeys.resolve(L10nKeys.safetyDeleteTitle)),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}
