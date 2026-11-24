import 'dart:async';

import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/qr_matrix_painter.dart';
import 'package:chat_client/widgets/e2ee/safety_number_grid.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Opens the 60-digit Safety Number & QR verification dialog (`US-033`).
Future<void> showSafetyNumberDialog({
  required BuildContext context,
  required String conversationId,
  String? peerUserId,
  String locale = L10nKeys.localeVi,
}) {
  return showDialog<void>(
    context: context,
    builder: (_) => Dialog(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520, maxHeight: 720),
        child: SafetyNumberViewPage(
          conversationId: conversationId,
          initialPeerUserId: peerUserId,
          locale: locale,
          isDialogMode: true,
        ),
      ),
    ),
  );
}

/// Full-page or dialog view for 60-digit Safety Number + QR comparison (`US-033`).
class SafetyNumberViewPage extends ConsumerStatefulWidget {
  const SafetyNumberViewPage({
    required this.conversationId,
    this.initialPeerUserId,
    this.locale = L10nKeys.localeVi,
    this.isDialogMode = false,
    super.key,
  });

  final String conversationId;
  final String? initialPeerUserId;
  final String locale;
  final bool isDialogMode;

  @override
  ConsumerState<SafetyNumberViewPage> createState() => _SafetyNumberViewPageState();
}

class _SafetyNumberViewPageState extends ConsumerState<SafetyNumberViewPage> {
  final _compareController = TextEditingController();
  String? _selectedPeerId;
  bool _showCompareInput = false;

  @override
  void initState() {
    super.initState();
    _selectedPeerId = widget.initialPeerUserId;
  }

  @override
  void dispose() {
    _compareController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final e2ee = ref.watch(e2eeControllerProvider(widget.conversationId));
    final notifier = ref.read(e2eeControllerProvider(widget.conversationId).notifier);
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final minTarget = isDesktop ? AppSpacing.minDesktopTarget : AppSpacing.minTouchTarget;

    final current = _resolveActiveSafetyNumber(e2ee.safetyNumbers);

    final body = CallbackShortcuts(
      bindings: <ShortcutActivator, VoidCallback>{
        const SingleActivator(LogicalKeyboardKey.escape): () => Navigator.of(context).maybePop(),
      },
      child: Focus(
        autofocus: true,
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(AppSpacing.lg),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              _buildTopHeader(context),
              const SizedBox(height: AppSpacing.md),
              if (e2ee.isLoading || e2ee.isLoadingSafetyNumber)
                _buildSkeleton(context)
              else if (current == null)
                _buildEmpty(context, e2ee)
              else
                _buildPopulated(context, e2ee, current, notifier, minTarget),
            ],
          ),
        ),
      ),
    );

    if (widget.isDialogMode) return body;
    return Scaffold(
      appBar: AppBar(
        title: Text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberTitle, locale: widget.locale)),
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
          child: body,
        ),
      ),
    );
  }

  SafetyNumberView? _resolveActiveSafetyNumber(List<SafetyNumberView> items) {
    if (items.isEmpty) return null;
    if (_selectedPeerId != null) {
      final matched = items.where((s) => s.peerUserId == _selectedPeerId).firstOrNull;
      if (matched != null) return matched;
    }
    return items.first;
  }

  Widget _buildTopHeader(BuildContext context) {
    if (!widget.isDialogMode) return const SizedBox.shrink();
    return Row(
      children: <Widget>[
        Expanded(
          child: Text(
            L10nKeys.resolve(L10nKeys.e2eeSafetyNumberTitle, locale: widget.locale),
            style: Theme.of(context).textTheme.titleMedium,
          ),
        ),
        IconButton(
          tooltip: L10nKeys.resolve(L10nKeys.callActionClose, locale: widget.locale),
          onPressed: () => Navigator.of(context).pop(),
          icon: const Icon(Icons.close),
        ),
      ],
    );
  }

  Widget _buildSkeleton(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Column(
      children: <Widget>[
        Container(
          width: 216,
          height: 216,
          decoration: BoxDecoration(
            color: colors.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(AppRadii.sm),
          ),
          child: const Center(child: AdaptiveLoadingIndicator()),
        ),
        const SizedBox(height: AppSpacing.md),
        Container(
          height: 112,
          decoration: BoxDecoration(
            color: colors.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(AppRadii.md),
          ),
        ),
      ],
    );
  }

  Widget _buildEmpty(BuildContext context, ConversationE2eeState e2ee) {
    final key =
        e2ee.enabled ? L10nKeys.e2eeSafetyNumberWaitingMembers : L10nKeys.e2eeSafetyNumberEmpty;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: AppSpacing.xl),
      child: Text(
        L10nKeys.resolve(key, locale: widget.locale),
        textAlign: TextAlign.center,
      ),
    );
  }

  Widget _buildPopulated(
    BuildContext context,
    ConversationE2eeState e2ee,
    SafetyNumberView item,
    E2eeController notifier,
    double minTarget,
  ) {
    final semantic = AppSemanticColors.of(context);
    final colors = Theme.of(context).colorScheme;
    final statusBg =
        item.isVerified ? semantic.e2eeVerifiedContainer : semantic.e2eeWarningContainer;
    final statusFg =
        item.isVerified ? semantic.onE2eeVerifiedContainer : semantic.onE2eeWarningContainer;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        if (e2ee.safetyNumbers.length > 1)
          DropdownButtonFormField<String>(
            initialValue: item.peerUserId,
            items: <DropdownMenuItem<String>>[
              for (final s in e2ee.safetyNumbers)
                DropdownMenuItem<String>(
                  value: s.peerUserId,
                  child: Text('${s.peerDisplayName} (@${s.peerUsername})'),
                ),
            ],
            onChanged: (value) {
              if (value == null) return;
              setState(() => _selectedPeerId = value);
              notifier.clearMatchFeedback();
            },
          )
        else
          Text(
            '${item.peerDisplayName} (@${item.peerUsername})',
            style: Theme.of(context).textTheme.titleSmall,
          ),
        const SizedBox(height: AppSpacing.sm),
        Align(
          alignment: Alignment.centerLeft,
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: statusBg,
              borderRadius: BorderRadius.circular(AppRadii.pill),
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: 4),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Icon(
                    item.isVerified ? Icons.verified_user : Icons.gpp_maybe,
                    size: 16,
                    color: statusFg,
                  ),
                  const SizedBox(width: AppSpacing.xs),
                  Text(
                    L10nKeys.resolve(
                      item.isVerified
                          ? L10nKeys.e2eeSafetyNumberVerified
                          : L10nKeys.e2eeSafetyNumberUnverified,
                      locale: widget.locale,
                    ),
                    style: Theme.of(context).textTheme.labelMedium?.copyWith(color: statusFg),
                  ),
                ],
              ),
            ),
          ),
        ),
        const SizedBox(height: AppSpacing.md),
        Center(
          child: QrMatrixSurface(
            matrixSize: item.qrMatrix.size,
            modules: item.qrMatrix.modules,
            semanticLabel: L10nKeys.resolve(L10nKeys.e2eeSafetyNumberTitle, locale: widget.locale),
          ),
        ),
        const SizedBox(height: AppSpacing.md),
        SafetyNumberGrid(groups: item.groups, locale: widget.locale),
        if (e2ee.matchStatus == SafetyNumberMatchStatus.mismatched ||
            e2ee.errorMessage != null) ...<Widget>[
          const SizedBox(height: AppSpacing.sm),
          DecoratedBox(
            decoration: BoxDecoration(
              color: colors.errorContainer,
              borderRadius: BorderRadius.circular(AppRadii.sm),
            ),
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.sm),
              child: Text(
                e2ee.errorMessage ??
                    L10nKeys.resolve(L10nKeys.e2eeSafetyNumberMismatch, locale: widget.locale),
                style: TextStyle(color: colors.onErrorContainer),
              ),
            ),
          ),
        ] else if (e2ee.matchStatus == SafetyNumberMatchStatus.matched) ...<Widget>[
          const SizedBox(height: AppSpacing.sm),
          DecoratedBox(
            decoration: BoxDecoration(
              color: semantic.e2eeVerifiedContainer,
              borderRadius: BorderRadius.circular(AppRadii.sm),
            ),
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.sm),
              child: Text(
                L10nKeys.resolve(L10nKeys.e2eeSafetyNumberMatched, locale: widget.locale),
                style: TextStyle(color: semantic.onE2eeVerifiedContainer),
              ),
            ),
          ),
        ],
        if (_showCompareInput) ...<Widget>[
          const SizedBox(height: AppSpacing.md),
          TextField(
            controller: _compareController,
            decoration: InputDecoration(
              labelText: L10nKeys.resolve(
                L10nKeys.e2eeSafetyNumberCompareHint,
                locale: widget.locale,
              ),
              border: const OutlineInputBorder(),
              isDense: true,
            ),
          ),
          const SizedBox(height: AppSpacing.sm),
          ConstrainedBox(
            constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
            child: FilledButton(
              onPressed: () => unawaited(
                notifier.verifySafetyNumberDigits(
                  peerUserId: item.peerUserId,
                  rawInput: _compareController.text,
                ),
              ),
              child: Text(
                L10nKeys.resolve(L10nKeys.e2eeSafetyNumberCompareAction, locale: widget.locale),
              ),
            ),
          ),
        ],
        const SizedBox(height: AppSpacing.md),
        Wrap(
          spacing: AppSpacing.sm,
          runSpacing: AppSpacing.sm,
          children: <Widget>[
            ConstrainedBox(
              constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
              child: OutlinedButton.icon(
                onPressed: () => setState(() => _showCompareInput = !_showCompareInput),
                icon: const Icon(Icons.qr_code_scanner, size: 18),
                label: Text(
                  L10nKeys.resolve(L10nKeys.e2eeSafetyNumberScanCompare, locale: widget.locale),
                ),
              ),
            ),
            ConstrainedBox(
              constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
              child: OutlinedButton.icon(
                onPressed: () => Clipboard.setData(ClipboardData(text: item.groups.join(' '))),
                icon: const Icon(Icons.copy, size: 18),
                label: const Text('Sao chép mã'),
              ),
            ),
            if (!item.isVerified)
              ConstrainedBox(
                constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                child: FilledButton.icon(
                  onPressed: () => unawaited(notifier.markSafetyNumberVerified(item.peerUserId)),
                  icon: const Icon(Icons.verified_user, size: 18),
                  label: Text(
                    L10nKeys.resolve(L10nKeys.e2eeSafetyNumberMarkVerified, locale: widget.locale),
                  ),
                ),
              ),
          ],
        ),
      ],
    );
  }
}
