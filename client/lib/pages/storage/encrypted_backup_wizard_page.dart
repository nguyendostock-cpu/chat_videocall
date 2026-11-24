import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/features/storage/backup_transfer_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/storage/backup_password_form.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Dedicated wizard page for encrypted local AEAD backup export and idempotent restore (`US-032`).
class EncryptedBackupWizardPage extends ConsumerWidget {
  const EncryptedBackupWizardPage({
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String locale;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final backupState = ref.watch(backupTransferControllerProvider);
    final isLowStorage = ref.watch(storagePressureControllerProvider.select((s) => s.isLowStorage));
    final notifier = ref.read(backupTransferControllerProvider.notifier);
    final isRunning = backupState.phase == BackupTransferPhase.running;

    return PopScope(
      canPop: !isRunning,
      child: Scaffold(
        appBar: AppBar(
          title: Text(L10nKeys.resolve(L10nKeys.backupWizardTitle, locale: locale)),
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
                    child: BackupPasswordForm(
                      state: backupState,
                      isLowStorage: isLowStorage,
                      locale: locale,
                      onModeChanged: notifier.setMode,
                      onSubmitExport: (path, pass) => unawaited(
                        notifier.startExport(outputPath: path, passphrase: pass),
                      ),
                      onSubmitImport: (path, pass) => unawaited(
                        notifier.startImport(inputPath: path, passphrase: pass),
                      ),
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
}
