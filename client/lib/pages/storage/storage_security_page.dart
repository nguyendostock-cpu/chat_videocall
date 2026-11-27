import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/features/storage/backup_transfer_controller.dart';
import 'package:chat_client/features/storage/encrypted_db_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/storage/encrypted_backup_wizard_page.dart';
import 'package:chat_client/pages/storage/lan_qr_transfer_page.dart';
import 'package:chat_client/pages/storage/storage_management_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/storage/backup_password_form.dart';
import 'package:chat_client/widgets/storage/encrypted_db_status_card.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:chat_client/widgets/storage/storage_banner_host_scope.dart';
import 'package:chat_client/widgets/storage/storage_cleanup_consent_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

/// Local SQLite Encrypted VFS (`Encrypt-in-Place`), AEAD Backup, LAN QR, and `< 50 MB` page.
class StorageSecurityPage extends ConsumerWidget {
  const StorageSecurityPage({
    this.locale,
    super.key,
  });

  final String? locale;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final effectiveLocale = locale ?? resolveAppLocale(context);
    final dbState = ref.watch(encryptedDbControllerProvider);
    final backupState = ref.watch(backupTransferControllerProvider);
    final storageHealth = ref.watch(storagePressureControllerProvider);
    final db = ref.read(encryptedDbControllerProvider.notifier);
    final backup = ref.read(backupTransferControllerProvider.notifier);
    final storage = ref.read(storagePressureControllerProvider.notifier);
    final isHosted = StorageBannerHostScope.isHosted(context);
    final lanTitle = L10nKeys.resolve(L10nKeys.lanTransferTitle, locale: effectiveLocale);
    final isMigrating = dbState.status == EncryptedDbStatus.migrating;

    return PopScope(
      canPop: !isMigrating,
      child: Scaffold(
        appBar: AppBar(
          title: Text(L10nKeys.resolve(L10nKeys.storageSecurityTitle, locale: effectiveLocale)),
        ),
        body: LayoutBuilder(
          builder: (context, constraints) {
            final horizontal = AppBreakpoints.horizontalPaddingFor(constraints.maxWidth);
            return AdaptiveScrollbar(
              builder: (context, controller) => SingleChildScrollView(
                controller: controller,
                physics: AppBreakpoints.scrollPhysicsFor(context),
                padding: EdgeInsets.symmetric(horizontal: horizontal, vertical: AppSpacing.lg),
                child: Center(
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        if (!isHosted) ...<Widget>[
                          LowStorageBanner(
                            health: storageHealth,
                            locale: effectiveLocale,
                            onQuickClearMediaCache: () => unawaited(storage.quickClearMediaCache()),
                            onOpenStorageManagement: () => _openDashboard(context, effectiveLocale),
                            onRefresh: () => unawaited(storage.refresh()),
                          ),
                          if (storageHealth.isLowStorage) const SizedBox(height: AppSpacing.md),
                        ],
                        Card(
                          child: ListTile(
                            leading: const Icon(Icons.pie_chart_outline),
                            title: Text(
                              L10nKeys.resolve(
                                L10nStorageMessages.dashboardTitle,
                                locale: effectiveLocale,
                              ),
                            ),
                            subtitle: Text(
                              L10nKeys.resolve(
                                L10nStorageMessages.dashboardSubtitle,
                                locale: effectiveLocale,
                              ),
                            ),
                            trailing: const Icon(Icons.chevron_right),
                            onTap: () => _openDashboard(context, effectiveLocale),
                          ),
                        ),
                        const SizedBox(height: AppSpacing.md),
                        Card(
                          child: ListTile(
                            leading: const Icon(Icons.cleaning_services_outlined),
                            title: Text(
                              L10nKeys.resolve(
                                L10nStorageMessages.cleanupSecurityCardTitle,
                                locale: effectiveLocale,
                              ),
                            ),
                            subtitle: Text(
                              L10nKeys.resolve(
                                L10nStorageMessages.cleanupSecurityCardSubtitle,
                                locale: effectiveLocale,
                              ),
                            ),
                            trailing: const Icon(Icons.chevron_right),
                            onTap: () => unawaited(
                              _openCleanupConsent(
                                context,
                                storageHealth,
                                storage,
                                effectiveLocale,
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(height: AppSpacing.md),
                        EncryptedDbStatusCard(
                          dbState: dbState,
                          locale: effectiveLocale,
                          onStartEncryption: () => _confirmEncrypt(context, db, effectiveLocale),
                          onUnlockWithPassphrase: (pass) {
                            unawaited(db.unlockDatabase(recoveryPassphrase: pass));
                          },
                          onRetry: () => unawaited(db.refresh()),
                        ),
                        const SizedBox(height: AppSpacing.md),
                        BackupPasswordForm(
                          state: backupState,
                          isLowStorage: storageHealth.isLowStorage,
                          locale: effectiveLocale,
                          onModeChanged: backup.setMode,
                          onSubmitExport: (path, pass) {
                            unawaited(backup.startExport(outputPath: path, passphrase: pass));
                          },
                          onSubmitImport: (path, pass) {
                            unawaited(backup.startImport(inputPath: path, passphrase: pass));
                          },
                        ),
                        const SizedBox(height: AppSpacing.md),
                        Card(
                          child: ListTile(
                            leading: const Icon(Icons.qr_code_2),
                            title: Text(lanTitle),
                            subtitle: Text(
                              L10nKeys.resolve(
                                L10nStorageMessages.lanTransferCardSubtitle,
                                locale: effectiveLocale,
                              ),
                            ),
                            trailing: const Icon(Icons.chevron_right),
                            onTap: () => _openPage(
                              context,
                              LanQrTransferPage(locale: effectiveLocale),
                            ),
                          ),
                        ),
                        const SizedBox(height: AppSpacing.sm),
                        Align(
                          alignment: Alignment.centerRight,
                          child: TextButton.icon(
                            onPressed: () => _openPage(
                              context,
                              EncryptedBackupWizardPage(locale: effectiveLocale),
                            ),
                            icon: const Icon(Icons.open_in_new, size: 16),
                            label: Text(
                              L10nKeys.resolve(L10nKeys.backupWizardTitle, locale: effectiveLocale),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            );
          },
        ),
      ),
    );
  }

  Future<void> _confirmEncrypt(
    BuildContext context,
    EncryptedDbController dbNotifier,
    String effectiveLocale,
  ) async {
    final confirmed = await showAdaptiveConfirmDialog(
      context: context,
      title: L10nKeys.resolve(L10nKeys.storageDbEncryptAction, locale: effectiveLocale),
      message: L10nKeys.resolve(L10nStorageMessages.dbEncryptConfirmBody, locale: effectiveLocale),
      confirmLabel: L10nKeys.resolve(L10nKeys.storageDbEncryptAction, locale: effectiveLocale),
    );
    if (confirmed == true) {
      await dbNotifier.startEncryptInPlace();
    }
  }

  Future<void> _openCleanupConsent(
    BuildContext context,
    StorageHealthState health,
    StoragePressureController storage,
    String effectiveLocale,
  ) async {
    final plan = await showStorageCleanupConsentDialog(
      context: context,
      health: health,
      locale: effectiveLocale,
      onOpenBackupBeforeCleanup: () => _openPage(
        context,
        EncryptedBackupWizardPage(locale: effectiveLocale),
      ),
    );
    if (plan == null) return;
    final result = await storage.executeCleanup(plan);
    if (!context.mounted || result == null) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(
          L10nKeys.resolveParams(
            L10nStorageMessages.cleanupDoneNotice,
            <String, String>{'size': formatFileSize(result.totalFreedBytes)},
            locale: effectiveLocale,
          ),
        ),
      ),
    );
  }

  void _openDashboard(BuildContext context, String effectiveLocale) {
    final router = GoRouter.maybeOf(context);
    if (router != null) {
      unawaited(router.push(AppRoutes.storageManagement));
      return;
    }
    _openPage(context, StorageManagementPage(locale: effectiveLocale));
  }

  void _openPage(BuildContext context, Widget page) {
    unawaited(
      Navigator.of(context).push(
        MaterialPageRoute<void>(builder: (_) => page),
      ),
    );
  }
}
