import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Displays Pure-Rust Encrypting SQLite VFS status, in-place migration progress, and unlock UI.
class EncryptedDbStatusCard extends StatefulWidget {
  const EncryptedDbStatusCard({
    required this.dbState,
    required this.onStartEncryption,
    required this.onUnlockWithPassphrase,
    required this.onRetry,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final EncryptedDbState dbState;
  final VoidCallback onStartEncryption;
  final ValueChanged<String?> onUnlockWithPassphrase;
  final VoidCallback onRetry;
  final String locale;

  @override
  State<EncryptedDbStatusCard> createState() => _EncryptedDbStatusCardState();
}

class _EncryptedDbStatusCardState extends State<EncryptedDbStatusCard> {
  final _unlockController = TextEditingController();
  bool _obscure = true;

  @override
  void dispose() {
    _unlockController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final colors = Theme.of(context).colorScheme;
    final state = widget.dbState;
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final minTarget = isDesktop ? AppSpacing.minDesktopTarget : AppSpacing.minTouchTarget;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            _buildHeader(context, semantic, colors, state),
            const SizedBox(height: AppSpacing.md),
            if (state.status == EncryptedDbStatus.loading)
              const Center(
                child: Padding(
                  padding: EdgeInsets.symmetric(vertical: AppSpacing.md),
                  child: AdaptiveLoadingIndicator(),
                ),
              )
            else if (state.status == EncryptedDbStatus.migrating)
              _buildMigratingBody(context, semantic, state)
            else if (state.status == EncryptedDbStatus.keychainLocked)
              _buildLockedBody(context, minTarget, state)
            else if (state.status == EncryptedDbStatus.error)
              _buildErrorBody(minTarget, state)
            else
              _buildReadyOrUnencryptedBody(context, semantic, minTarget, state),
          ],
        ),
      ),
    );
  }

  Widget _buildHeader(
    BuildContext context,
    AppSemanticColors semantic,
    ColorScheme colors,
    EncryptedDbState state,
  ) {
    final isEncrypted = state.status == EncryptedDbStatus.encrypted;
    final badgeBg = isEncrypted ? semantic.e2eeVerifiedContainer : colors.surfaceContainerHigh;
    final badgeFg = isEncrypted ? semantic.onE2eeVerifiedContainer : colors.onSurfaceVariant;
    final badgeLabel = L10nKeys.resolve(
      isEncrypted ? L10nKeys.storageDbEncryptedLabel : L10nKeys.storageDbUnencryptedLabel,
      locale: widget.locale,
    );

    return Wrap(
      spacing: AppSpacing.sm,
      runSpacing: AppSpacing.xs,
      crossAxisAlignment: WrapCrossAlignment.center,
      alignment: WrapAlignment.spaceBetween,
      children: <Widget>[
        Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(
              isEncrypted ? Icons.verified_user : Icons.enhanced_encryption_outlined,
              color: badgeFg,
            ),
            const SizedBox(width: AppSpacing.sm),
            Flexible(
              child: Text(
                'SQLite Encrypted VFS (ChaCha20 + HKDF)',
                style: Theme.of(context).textTheme.titleSmall,
              ),
            ),
          ],
        ),
        DecoratedBox(
          decoration: BoxDecoration(
            color: badgeBg,
            borderRadius: BorderRadius.circular(AppRadii.pill),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: 4),
            child: Text(
              badgeLabel,
              style: Theme.of(context).textTheme.labelSmall?.copyWith(
                    color: badgeFg,
                    fontWeight: FontWeight.w600,
                  ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildMigratingBody(
    BuildContext context,
    AppSemanticColors semantic,
    EncryptedDbState state,
  ) {
    final pct = state.migrationPercent.clamp(0, 100);
    final label = L10nKeys.resolveParams(
      L10nKeys.storageDbMigratingProgress,
      <String, String>{'percent': '$pct'},
      locale: widget.locale,
    );
    return Semantics(
      liveRegion: true,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          LinearProgressIndicator(
            value: pct / 100.0,
            color: semantic.transferAccent,
          ),
          const SizedBox(height: AppSpacing.sm),
          Text(
            '$label (${state.encryptedPages}/${state.totalPages} pages)',
            style: Theme.of(context).textTheme.bodySmall?.copyWith(
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildLockedBody(
    BuildContext context,
    double minTarget,
    EncryptedDbState state,
  ) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Text(
          L10nKeys.resolve(L10nKeys.storageDbUnlockTitle, locale: widget.locale),
          style: Theme.of(context).textTheme.titleSmall,
        ),
        const SizedBox(height: AppSpacing.sm),
        TextField(
          controller: _unlockController,
          obscureText: _obscure,
          decoration: InputDecoration(
            labelText: L10nKeys.resolve(L10nKeys.backupPassphraseLabel, locale: widget.locale),
            suffixIcon: IconButton(
              constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
              onPressed: () => setState(() => _obscure = !_obscure),
              icon: Icon(_obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined),
            ),
          ),
        ),
        if (state.errorMessage != null) ...<Widget>[
          const SizedBox(height: AppSpacing.xs),
          AppNoticeBanner(
            message: state.errorMessage!,
            tone: AppNoticeTone.error,
            liveRegion: true,
          ),
        ],
        const SizedBox(height: AppSpacing.sm),
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
          child: FilledButton.icon(
            onPressed: state.isUnlocking
                ? null
                : () => widget.onUnlockWithPassphrase(_unlockController.text),
            icon: state.isUnlocking
                ? const AdaptiveLoadingIndicator(size: 16)
                : const Icon(Icons.lock_open),
            label: Text(L10nKeys.resolve(L10nKeys.storageDbUnlockAction, locale: widget.locale)),
          ),
        ),
      ],
    );
  }

  Widget _buildErrorBody(double minTarget, EncryptedDbState state) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        AppNoticeBanner(
          message:
              state.errorMessage ?? L10nKeys.resolve(L10nKeys.errorInternal, locale: widget.locale),
          tone: AppNoticeTone.error,
          liveRegion: true,
        ),
        const SizedBox(height: AppSpacing.sm),
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
          child: OutlinedButton(
            onPressed: widget.onRetry,
            child: Text(L10nKeys.resolve(L10nStorageMessages.actionRetry, locale: widget.locale)),
          ),
        ),
      ],
    );
  }

  Widget _buildReadyOrUnencryptedBody(
    BuildContext context,
    AppSemanticColors semantic,
    double minTarget,
    EncryptedDbState state,
  ) {
    final isEncrypted = state.status == EncryptedDbStatus.encrypted;
    final summaryText = isEncrypted
        ? L10nKeys.resolveParams(
            L10nStorageMessages.dbEncryptedSummary,
            <String, String>{'count': '${state.messageCount}'},
            locale: widget.locale,
          )
        : L10nKeys.resolve(L10nStorageMessages.dbUnencryptedSummary, locale: widget.locale);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Text(
          summaryText,
          style: Theme.of(context).textTheme.bodySmall?.copyWith(
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
        if (!isEncrypted) ...<Widget>[
          const SizedBox(height: AppSpacing.md),
          ConstrainedBox(
            constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
            child: FilledButton.icon(
              onPressed: widget.onStartEncryption,
              icon: const Icon(Icons.lock),
              label: Text(L10nKeys.resolve(L10nKeys.storageDbEncryptAction, locale: widget.locale)),
            ),
          ),
        ],
      ],
    );
  }
}
