import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/qr_matrix_painter.dart';
import 'package:chat_client/widgets/storage/lan_transfer_states.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Displays LAN QR pairing, 6-digit SAS verification, `64 KiB` chunk progress, and `60%`
/// interruption recovery (`Nối lại từ 60%` / `Hủy & Khôi phục sạch (Rollback)`).
class LanTransferProgressCard extends StatefulWidget {
  const LanTransferProgressCard({
    required this.session,
    required this.onStartSender,
    required this.onConnectReceiver,
    required this.onConfirmSas,
    required this.onResumeFromCheckpoint,
    required this.onCancelAndRollback,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final LanTransferSessionState session;
  final VoidCallback onStartSender;
  final ValueChanged<String> onConnectReceiver;
  final ValueChanged<bool> onConfirmSas;
  final VoidCallback onResumeFromCheckpoint;
  final VoidCallback onCancelAndRollback;
  final String locale;

  @override
  State<LanTransferProgressCard> createState() => _LanTransferProgressCardState();
}

class _LanTransferProgressCardState extends State<LanTransferProgressCard> {
  final _uriController = TextEditingController();

  @override
  void dispose() {
    _uriController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.session;
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final minTarget = isDesktop ? AppSpacing.minDesktopTarget : AppSpacing.minTouchTarget;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: switch (s.phase) {
          LanTransferPhase.idle => _buildIdle(minTarget),
          LanTransferPhase.preparing => _buildPreparing(),
          LanTransferPhase.awaitingSasConfirm => _buildSasConfirm(minTarget, s),
          LanTransferPhase.transferring => _buildTransferring(context, s),
          LanTransferPhase.interrupted => LanTransferInterruptedView(
              session: s,
              minTarget: minTarget,
              locale: widget.locale,
              onResumeFromCheckpoint: widget.onResumeFromCheckpoint,
              onCancelAndRollback: widget.onCancelAndRollback,
            ),
          LanTransferPhase.rollingBack => _buildPreparing(),
          LanTransferPhase.completed => LanTransferCompletedView(
              session: s,
              minTarget: minTarget,
              locale: widget.locale,
              onRestart: widget.onStartSender,
            ),
          LanTransferPhase.error => _buildError(context, minTarget, s),
        },
      ),
    );
  }

  Widget _buildIdle(double minTarget) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
          child: FilledButton.icon(
            onPressed: widget.onStartSender,
            icon: const Icon(Icons.qr_code_2),
            label: Text(L10nKeys.resolve(L10nKeys.lanTransferSendRole, locale: widget.locale)),
          ),
        ),
        const Divider(height: AppSpacing.xxl),
        TextField(
          controller: _uriController,
          decoration: InputDecoration(
            labelText: L10nKeys.resolve(L10nKeys.lanTransferReceiveRole, locale: widget.locale),
            hintText: 'lan://192.168.1.10:9444?k=...',
            border: const OutlineInputBorder(),
            isDense: true,
          ),
        ),
        const SizedBox(height: AppSpacing.sm),
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
          child: OutlinedButton.icon(
            onPressed: () {
              final uri = _uriController.text.trim();
              if (uri.isNotEmpty) widget.onConnectReceiver(uri);
            },
            icon: const Icon(Icons.qr_code_scanner),
            label: Text(L10nKeys.resolve(L10nKeys.lanTransferReceiveRole, locale: widget.locale)),
          ),
        ),
      ],
    );
  }

  Widget _buildPreparing() {
    return const Padding(
      padding: EdgeInsets.all(AppSpacing.xl),
      child: Center(child: AdaptiveLoadingIndicator()),
    );
  }

  Widget _buildSasConfirm(double minTarget, LanTransferSessionState s) {
    return Column(
      children: <Widget>[
        if (s.qrMatrixSize > 0 && s.qrModules.isNotEmpty) ...<Widget>[
          QrMatrixSurface(
            matrixSize: s.qrMatrixSize,
            modules: s.qrModules,
            semanticLabel: s.sasCode.isNotEmpty ? 'LAN QR ${s.sasCode}' : 'LAN QR',
          ),
          const SizedBox(height: AppSpacing.md),
        ],
        LanSasDisplayBox(sasCode: s.sasCode, locale: widget.locale),
        const SizedBox(height: AppSpacing.md),
        if (s.pairingUri.isNotEmpty)
          TextButton.icon(
            onPressed: () => Clipboard.setData(ClipboardData(text: s.pairingUri)),
            icon: const Icon(Icons.copy, size: 16),
            label: const Text('Sao chép mã ghép đôi'),
          ),
        if (s.role == LanTransferRole.receiver) ...<Widget>[
          const SizedBox(height: AppSpacing.sm),
          Wrap(
            spacing: AppSpacing.sm,
            runSpacing: AppSpacing.sm,
            alignment: WrapAlignment.center,
            children: <Widget>[
              ConstrainedBox(
                constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                child: FilledButton.icon(
                  onPressed: () => widget.onConfirmSas(true),
                  icon: const Icon(Icons.check),
                  label: Text(
                    L10nKeys.resolve(L10nKeys.lanTransferSasConfirm, locale: widget.locale),
                  ),
                ),
              ),
              ConstrainedBox(
                constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                child: OutlinedButton.icon(
                  onPressed: () => widget.onConfirmSas(false),
                  icon: const Icon(Icons.close),
                  label: Text(
                    L10nKeys.resolve(L10nKeys.lanTransferSasReject, locale: widget.locale),
                  ),
                ),
              ),
            ],
          ),
        ],
      ],
    );
  }

  Widget _buildTransferring(BuildContext context, LanTransferSessionState s) {
    final semantic = AppSemanticColors.of(context);
    final pct = s.percent.clamp(0, 100);
    final label = L10nKeys.resolveParams(
      L10nKeys.lanTransferChunkProgress,
      <String, String>{
        'percent': '$pct',
        'done': '${s.doneChunks}',
        'total': '${s.totalChunks}',
      },
      locale: widget.locale,
    );
    final speedMb = (s.bytesPerSec / (1024 * 1024)).toStringAsFixed(1);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        if (s.qrMatrixSize > 0 && s.qrModules.isNotEmpty) ...<Widget>[
          Center(
            child: QrMatrixSurface(
              matrixSize: s.qrMatrixSize,
              modules: s.qrModules,
              semanticLabel: 'LAN QR ${s.sasCode}',
              dimension: 140,
            ),
          ),
          const SizedBox(height: AppSpacing.sm),
        ],
        if (s.sasCode.isNotEmpty) ...<Widget>[
          Center(child: LanSasDisplayBox(sasCode: s.sasCode, locale: widget.locale)),
          const SizedBox(height: AppSpacing.md),
        ],
        Semantics(
          liveRegion: true,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              LinearProgressIndicator(value: pct / 100.0, color: semantic.transferAccent),
              const SizedBox(height: AppSpacing.sm),
              Text(
                '$label • $speedMb MB/s',
                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildError(BuildContext context, double minTarget, LanTransferSessionState s) {
    final colors = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        DecoratedBox(
          decoration: BoxDecoration(
            color: colors.errorContainer,
            borderRadius: BorderRadius.circular(AppRadii.sm),
          ),
          child: Padding(
            padding: const EdgeInsets.all(AppSpacing.md),
            child: Text(
              s.errorMessage ?? L10nKeys.resolve(L10nKeys.errorInternal, locale: widget.locale),
              style: TextStyle(color: colors.onErrorContainer),
            ),
          ),
        ),
        const SizedBox(height: AppSpacing.md),
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
          child: OutlinedButton(
            onPressed: widget.onStartSender,
            child: const Text('Thử lại'),
          ),
        ),
      ],
    );
  }
}
