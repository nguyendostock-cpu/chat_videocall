import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// macOS TCC Screen Recording preflight guidance dialog (`CGPreflightScreenCaptureAccess`, `US-028`).
class MacosTccPreflightDialog extends StatelessWidget {
  const MacosTccPreflightDialog({
    required this.onOpenSystemSettings,
    required this.onRestartApp,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final VoidCallback onOpenSystemSettings;
  final VoidCallback onRestartApp;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return AlertDialog.adaptive(
      icon: Icon(Icons.privacy_tip_outlined, color: colors.primary),
      title: Text(L10nKeys.resolve(L10nKeys.screenShareMacosTccTitle, locale: locale)),
      content: SingleChildScrollView(
        child: Text(
          L10nKeys.resolve(L10nKeys.screenShareMacosTccBody, locale: locale),
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(L10nKeys.resolve(L10nKeys.callActionClose, locale: locale)),
        ),
        TextButton(
          onPressed: onOpenSystemSettings,
          child: Text(
            L10nKeys.resolve(L10nKeys.screenShareMacosTccOpenSettings, locale: locale),
          ),
        ),
        FilledButton(
          onPressed: onRestartApp,
          child: Text(
            L10nKeys.resolve(L10nKeys.screenShareMacosTccRestartApp, locale: locale),
          ),
        ),
      ],
    );
  }
}
