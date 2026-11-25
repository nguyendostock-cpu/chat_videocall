import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Opt-in Zero-PII Remote Client Telemetry card (`US-043`); Switch defaults strictly to `false`.
class TelemetryOptInCard extends StatelessWidget {
  const TelemetryOptInCard({
    required this.telemetry,
    required this.onToggleOptIn,
    required this.onPreviewSample,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final TelemetryPreferenceState telemetry;
  final ValueChanged<bool> onToggleOptIn;
  final VoidCallback onPreviewSample;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final title = L10nKeys.resolve(L10nKeys.telemetryOptInTitle, locale: locale);
    final subtitle = L10nKeys.resolve(L10nKeys.telemetryOptInSubtitle, locale: locale);
    final offLabel = L10nKeys.resolve(L10nKeys.telemetryOptInOffLabel, locale: locale);
    final previewLabel = L10nKeys.resolve(L10nKeys.telemetryPreviewAction, locale: locale);

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.md),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Semantics(
              toggled: telemetry.telemetryEnabled,
              label: title,
              child: SwitchListTile.adaptive(
                contentPadding: EdgeInsets.zero,
                title: Text(title),
                subtitle: Text(
                  telemetry.telemetryEnabled ? subtitle : '$offLabel\n$subtitle',
                ),
                value: telemetry.telemetryEnabled,
                onChanged: telemetry.isSaving ? null : onToggleOptIn,
              ),
            ),
            if (telemetry.hasUploadWarning && telemetry.errorMessage != null)
              Padding(
                padding: const EdgeInsets.only(bottom: AppSpacing.sm),
                child: AppNoticeBanner(
                  message: telemetry.errorMessage!,
                  tone: AppNoticeTone.error,
                  liveRegion: true,
                ),
              ),
            Wrap(
              alignment: WrapAlignment.end,
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: AppSpacing.sm,
              runSpacing: AppSpacing.xs,
              children: <Widget>[
                if (telemetry.isSaving || telemetry.isLoadingPreview)
                  const AdaptiveLoadingIndicator(size: 16),
                OutlinedButton.icon(
                  onPressed: telemetry.isLoadingPreview ? null : onPreviewSample,
                  icon: const Icon(Icons.data_object, size: 18),
                  label: Text(previewLabel),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

/// Shows the live Zero-PII JSON sample payload inside an adaptive dialog (`Escape` dismisses).
Future<void> showTelemetrySamplePreviewDialog({
  required BuildContext context,
  required String jsonSample,
  String locale = L10nKeys.localeVi,
}) {
  return showAdaptiveDialog<void>(
    context: context,
    builder: (dialogContext) => AlertDialog.adaptive(
      title: Text(L10nKeys.resolve(L10nKeys.telemetryPreviewAction, locale: locale)),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 460),
        child: SingleChildScrollView(
          child: SelectableText(
            jsonSample,
            style: Theme.of(dialogContext).textTheme.bodySmall?.copyWith(
              fontFamilyFallback: const <String>['SF Mono', 'Consolas', 'Roboto Mono', 'monospace'],
            ),
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(dialogContext).pop(),
          child: Text(L10nKeys.resolve(L10nKeys.callActionClose, locale: locale)),
        ),
      ],
    ),
  );
}
