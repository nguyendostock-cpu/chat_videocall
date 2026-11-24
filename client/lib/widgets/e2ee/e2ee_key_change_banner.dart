import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Transparent security banner shown when a peer rotates or reinstalls its E2EE key (`US-033`).
class E2eeKeyChangeBanner extends StatelessWidget {
  const E2eeKeyChangeBanner({
    required this.notice,
    required this.onVerifySafetyNumber,
    required this.onAcceptNewKey,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final E2eeKeyChangeNotice notice;
  final VoidCallback onVerifySafetyNumber;
  final VoidCallback onAcceptNewKey;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final minTarget = isDesktop ? AppSpacing.minDesktopTarget : AppSpacing.minTouchTarget;
    final peerLabel = notice.peerUsername.isNotEmpty
        ? '${notice.peerDisplayName} (@${notice.peerUsername})'
        : notice.peerDisplayName;
    final message = L10nKeys.resolveParams(
      L10nKeys.e2eeKeyChangeBanner,
      <String, String>{'name': peerLabel},
      locale: locale,
    );

    return Semantics(
      liveRegion: true,
      container: true,
      label: message,
      child: ColoredBox(
        color: semantic.e2eeWarningContainer,
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: AppSpacing.lg,
            vertical: AppSpacing.sm,
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Icon(Icons.gpp_maybe, color: semantic.onE2eeWarningContainer, size: 20),
                  const SizedBox(width: AppSpacing.sm),
                  Expanded(
                    child: Text(
                      message,
                      style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                            color: semantic.onE2eeWarningContainer,
                            fontWeight: FontWeight.w600,
                          ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: AppSpacing.sm),
              Wrap(
                spacing: AppSpacing.sm,
                runSpacing: AppSpacing.sm,
                children: <Widget>[
                  ConstrainedBox(
                    constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                    child: FilledButton.tonalIcon(
                      onPressed: onVerifySafetyNumber,
                      icon: const Icon(Icons.qr_code_2, size: 18),
                      label: Text(
                        L10nKeys.resolve(L10nKeys.e2eeKeyChangeVerifyAction, locale: locale),
                      ),
                    ),
                  ),
                  ConstrainedBox(
                    constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                    child: OutlinedButton.icon(
                      onPressed: onAcceptNewKey,
                      icon: const Icon(Icons.check, size: 18),
                      label: Text(
                        L10nKeys.resolve(L10nKeys.e2eeKeyChangeAcceptAction, locale: locale),
                      ),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
