import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Displays the Audio-First Fallback notice when bandwidth degrades (`US-019`).
class CallAudioFirstBanner extends StatelessWidget {
  const CallAudioFirstBanner({
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return MaterialBanner(
      backgroundColor: colors.tertiaryContainer,
      leading: Icon(Icons.network_check, color: colors.onTertiaryContainer),
      content: Text(
        L10nKeys.resolve(L10nKeys.callAudioFirstBanner, locale: locale),
        style: TextStyle(color: colors.onTertiaryContainer),
      ),
      actions: const <Widget>[SizedBox.shrink()],
    );
  }
}

/// Displays the ICE Reconnecting banner during Wi-Fi <-> 4G/5G handover (`US-020`).
class CallReconnectingBanner extends StatelessWidget {
  const CallReconnectingBanner({
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return ColoredBox(
      color: colors.secondaryContainer,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: <Widget>[
            SizedBox(
              width: 16,
              height: 16,
              child: CircularProgressIndicator(
                strokeWidth: 2,
                color: colors.onSecondaryContainer,
              ),
            ),
            const SizedBox(width: 10),
            Text(
              L10nKeys.resolve(L10nKeys.callReconnectingBanner, locale: locale),
              style: TextStyle(
                color: colors.onSecondaryContainer,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
