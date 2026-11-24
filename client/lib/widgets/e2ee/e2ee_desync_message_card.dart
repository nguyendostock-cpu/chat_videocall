import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Placeholder card for messages undergoing E2EE Decryption Desync recovery (`US-033`).
/// Never renders raw ciphertext or garbled characters.
class E2eeDesyncMessageCard extends StatelessWidget {
  const E2eeDesyncMessageCard({
    required this.isMine,
    required this.isRetrying,
    required this.onRetrySync,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final bool isMine;
  final bool isRetrying;
  final VoidCallback onRetrySync;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final colors = Theme.of(context).colorScheme;
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final minTarget = isDesktop ? AppSpacing.minDesktopTarget : AppSpacing.minTouchTarget;
    final title = L10nKeys.resolve(L10nKeys.e2eeDesyncPlaceholder, locale: locale);
    final hint = L10nKeys.resolve(L10nKeys.e2eeDesyncHint, locale: locale);
    final actionLabel = L10nKeys.resolve(
      isRetrying ? L10nKeys.e2eeDesyncRetrying : L10nKeys.e2eeDesyncRetryAction,
      locale: locale,
    );

    return Align(
      alignment: isMine ? Alignment.centerRight : Alignment.centerLeft,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 380),
        child: Semantics(
          container: true,
          label: '$title $hint',
          child: Card(
            color: semantic.desyncSurface,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(AppRadii.lg),
              side: BorderSide(color: colors.outlineVariant),
            ),
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.md),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Icon(Icons.sync_lock, size: 18, color: semantic.onDesyncSurface),
                      const SizedBox(width: AppSpacing.sm),
                      Flexible(
                        child: Text(
                          title,
                          style: Theme.of(context).textTheme.titleSmall?.copyWith(
                                color: semantic.onDesyncSurface,
                              ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: AppSpacing.xs),
                  Text(
                    hint,
                    style: Theme.of(context).textTheme.bodySmall?.copyWith(
                          color: semantic.onDesyncSurface,
                        ),
                  ),
                  const SizedBox(height: AppSpacing.sm),
                  Semantics(
                    button: true,
                    label: actionLabel,
                    child: ConstrainedBox(
                      constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                      child: OutlinedButton.icon(
                        onPressed: isRetrying ? null : onRetrySync,
                        icon: isRetrying
                            ? const AdaptiveLoadingIndicator(size: 16)
                            : const Icon(Icons.refresh, size: 16),
                        label: Text(actionLabel),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
