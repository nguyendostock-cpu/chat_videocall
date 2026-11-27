import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/storage/encrypted_backup_wizard_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:chat_client/widgets/storage/storage_banner_host_scope.dart';
import 'package:chat_client/widgets/storage/storage_breakdown_card.dart';
import 'package:chat_client/widgets/storage/storage_cleanup_consent_dialog.dart';
import 'package:chat_client/widgets/storage/storage_conversation_usage_list.dart';
import 'package:chat_client/widgets/storage/storage_policy_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

const Key kStorageFreeSpaceButtonKey = Key('storage_dashboard_free_space_btn');
const Key kStorageOptimizeSqliteButtonKey = Key('storage_dashboard_optimize_sqlite_btn');

/// Comprehensive client storage dashboard (`S-Phase 2`, `AppRoutes.storageManagement`).
class StorageManagementPage extends ConsumerWidget {
  const StorageManagementPage({this.locale, super.key});

  final String? locale;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final loc = locale ?? resolveAppLocale(context);
    final health = ref.watch(storagePressureControllerProvider);
    final ctrl = ref.read(storagePressureControllerProvider.notifier);
    final policyState = ref.watch(storagePolicyStateProvider);
    final isSavingPolicy = policyState.isSaving;
    final policyOverride = policyState.policy;
    final breakdown = health.breakdown;
    final policy = breakdown != null
        ? StoragePolicy(
            cleanupMode: breakdown.cleanupMode,
            mediaCacheQuotaBytes: breakdown.mediaCacheQuotaBytes,
          )
        : (policyOverride ?? const StoragePolicy());
    final isHosted = StorageBannerHostScope.isHosted(context);
    final minTarget = AppBreakpoints.isDesktopContext(context)
        ? AppSpacing.minDesktopTarget
        : AppSpacing.minTouchTarget;

    return Scaffold(
      appBar: AppBar(
        title: Text(L10nKeys.resolve(L10nStorageMessages.dashboardTitle, locale: loc)),
        actions: <Widget>[
          IconButton(
            tooltip: L10nKeys.resolve(L10nKeys.callActionRefresh, locale: loc),
            onPressed: health.isLoading ? null : () => unawaited(ctrl.refresh()),
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      body: LayoutBuilder(
        builder: (context, constraints) => AdaptiveScrollbar(
          builder: (context, scrollController) => SingleChildScrollView(
            controller: scrollController,
            physics: AppBreakpoints.scrollPhysicsFor(context),
            padding: EdgeInsets.symmetric(
              horizontal: AppBreakpoints.horizontalPaddingFor(constraints.maxWidth),
              vertical: AppSpacing.lg,
            ),
            child: Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    if (!isHosted) ...<Widget>[
                      LowStorageBanner(
                        health: health,
                        locale: loc,
                        showWarningTier: true,
                        onQuickClearMediaCache: () => unawaited(ctrl.quickClearMediaCache()),
                        onOpenCleanupConsent: () =>
                            unawaited(_openConsent(context, health, ctrl, loc)),
                        onRefresh: () => unawaited(ctrl.refresh()),
                      ),
                      if (health.isLowStorage) const SizedBox(height: AppSpacing.md),
                    ],
                    if (health.errorMessage != null) ...<Widget>[
                      AppNoticeBanner(
                        message: health.errorMessage!,
                        tone: AppNoticeTone.error,
                        liveRegion: true,
                      ),
                      const SizedBox(height: AppSpacing.md),
                    ],
                    StorageBreakdownCard(
                      breakdown: breakdown,
                      isLoading: health.isLoading,
                      errorMessage: health.errorMessage,
                      onRetry: () => unawaited(ctrl.refresh()),
                      locale: loc,
                    ),
                    const SizedBox(height: AppSpacing.md),
                    _buildQuickActions(context, health, ctrl, loc, minTarget),
                    const SizedBox(height: AppSpacing.md),
                    StoragePolicyCard(
                      policy: policy,
                      isSaving: isSavingPolicy,
                      locale: loc,
                      onPolicyChanged: (next) => unawaited(ctrl.updateStoragePolicy(next)),
                    ),
                    const SizedBox(height: AppSpacing.md),
                    StorageConversationUsageList(
                      conversations:
                          breakdown?.perConversation ?? const <ConversationStorageUsage>[],
                      isBusy: health.isClearing,
                      locale: loc,
                      onCleanRoom: (room) => unawaited(
                        _openConsent(context, health, ctrl, loc, roomId: room.conversationId),
                      ),
                    ),
                    const SizedBox(height: AppSpacing.sm),
                    Align(
                      alignment: Alignment.centerRight,
                      child: TextButton.icon(
                        onPressed: () => _openSecurityOrBackup(context, loc),
                        icon: const Icon(Icons.enhanced_encryption, size: 16),
                        label: Text(L10nKeys.resolve(L10nKeys.storageSecurityTitle, locale: loc)),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildQuickActions(
    BuildContext context,
    StorageHealthState health,
    StoragePressureController ctrl,
    String loc,
    double minTarget,
  ) {
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: Wrap(
          spacing: AppSpacing.sm,
          runSpacing: AppSpacing.sm,
          children: <Widget>[
            ConstrainedBox(
              constraints: BoxConstraints(minHeight: minTarget),
              child: FilledButton.icon(
                key: kStorageFreeSpaceButtonKey,
                onPressed: health.isClearing
                    ? null
                    : () => unawaited(_openConsent(context, health, ctrl, loc)),
                icon: const Icon(Icons.cleaning_services_outlined, size: 18),
                label: Text(L10nKeys.resolve(L10nStorageMessages.actionFreeSpace, locale: loc)),
              ),
            ),
            ConstrainedBox(
              constraints: BoxConstraints(minHeight: minTarget),
              child: OutlinedButton.icon(
                key: kStorageOptimizeSqliteButtonKey,
                onPressed:
                    health.isClearing ? null : () => unawaited(_optimizeSqlite(context, ctrl, loc)),
                icon: health.isClearing
                    ? const AdaptiveLoadingIndicator(size: 16)
                    : const Icon(Icons.storage_outlined, size: 18),
                label: Text(
                  L10nKeys.resolve(
                    health.isClearing
                        ? L10nStorageMessages.actionOptimizingSqlite
                        : L10nStorageMessages.actionOptimizeSqlite,
                    locale: loc,
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _optimizeSqlite(
    BuildContext context,
    StoragePressureController ctrl,
    String loc,
  ) async {
    final result = await ctrl.optimizeSqliteInPlace();
    if (context.mounted && result != null) _showDoneSnackBar(context, result.totalFreedBytes, loc);
  }

  Future<void> _openConsent(
    BuildContext context,
    StorageHealthState health,
    StoragePressureController ctrl,
    String loc, {
    String? roomId,
  }) async {
    final plan = await showStorageCleanupConsentDialog(
      context: context,
      health: health,
      conversationIdFilter: roomId,
      locale: loc,
      onOpenBackupBeforeCleanup: () => _pushBackup(context, loc),
    );
    if (plan == null) return;
    final result = await ctrl.executeCleanup(plan);
    if (context.mounted && result != null) _showDoneSnackBar(context, result.totalFreedBytes, loc);
  }

  void _showDoneSnackBar(BuildContext context, int freedBytes, String loc) {
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(
          L10nKeys.resolveParams(
            L10nStorageMessages.cleanupDoneNotice,
            <String, String>{'size': formatFileSize(freedBytes)},
            locale: loc,
          ),
        ),
      ),
    );
  }

  void _pushBackup(BuildContext context, String loc) {
    unawaited(
      Navigator.of(context).push(
        MaterialPageRoute<void>(builder: (_) => EncryptedBackupWizardPage(locale: loc)),
      ),
    );
  }

  void _openSecurityOrBackup(BuildContext context, String loc) {
    final router = GoRouter.maybeOf(context);
    if (router != null) {
      unawaited(router.push(AppRoutes.storageSecurity));
      return;
    }
    _pushBackup(context, loc);
  }
}
