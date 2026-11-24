import 'dart:async';

import 'package:chat_client/features/storage/backup_transfer_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/storage/lan_transfer_progress_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Page for LAN QR + 6-digit SAS pairing, `64 KiB` chunk streaming, and `60%` resume/rollback.
class LanQrTransferPage extends ConsumerWidget {
  const LanQrTransferPage({
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String locale;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final session = ref.watch(lanTransferControllerProvider);
    final notifier = ref.read(lanTransferControllerProvider.notifier);

    return Scaffold(
      appBar: AppBar(
        title: Text(L10nKeys.resolve(L10nKeys.lanTransferTitle, locale: locale)),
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
                  child: LanTransferProgressCard(
                    session: session,
                    locale: locale,
                    onStartSender: () => unawaited(notifier.startSender()),
                    onConnectReceiver: (uri) => unawaited(notifier.connectReceiver(uri)),
                    onConfirmSas: (accepted) => unawaited(notifier.confirmSas(accepted: accepted)),
                    onResumeFromCheckpoint: () => unawaited(notifier.resumeFromCheckpoint()),
                    onCancelAndRollback: () => unawaited(notifier.cancelAndRollback()),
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
