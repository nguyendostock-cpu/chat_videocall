import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:flutter/material.dart';

/// Android 14+ call permission & OEM battery optimization health wizard card (`US-022`).
class PermissionHealthWizardCard extends StatelessWidget {
  const PermissionHealthWizardCard({
    required this.health,
    required this.onOpenNotificationSettings,
    required this.onOpenFullScreenIntentSettings,
    required this.onOpenBatterySettings,
    required this.onRefresh,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final AndroidCallPermissionHealth health;
  final VoidCallback onOpenNotificationSettings;
  final VoidCallback onOpenFullScreenIntentSettings;
  final VoidCallback onOpenBatterySettings;
  final VoidCallback onRefresh;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Card(
      color: health.allGranted ? colors.surfaceContainerLow : colors.secondaryContainer,
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                Icon(
                  health.allGranted ? Icons.verified_user : Icons.health_and_safety,
                  color: health.allGranted ? colors.primary : colors.onSecondaryContainer,
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    L10nKeys.resolve(L10nKeys.permissionWizardTitle, locale: locale),
                    style: Theme.of(context).textTheme.titleSmall,
                  ),
                ),
                IconButton(
                  tooltip: L10nKeys.resolve(L10nKeys.permissionWizardRefresh, locale: locale),
                  onPressed: onRefresh,
                  icon: const Icon(Icons.refresh),
                ),
              ],
            ),
            const SizedBox(height: 8),
            _PermissionStatusRow(
              label: L10nKeys.resolve(L10nKeys.permissionWizardNotifications, locale: locale),
              granted: health.hasPostNotifications,
              onOpenSettings: onOpenNotificationSettings,
              locale: locale,
            ),
            _PermissionStatusRow(
              label: L10nKeys.resolve(L10nKeys.permissionWizardFullScreenIntent, locale: locale),
              granted: health.canUseFullScreenIntent,
              onOpenSettings: onOpenFullScreenIntentSettings,
              locale: locale,
            ),
            _PermissionStatusRow(
              label: L10nKeys.resolve(L10nKeys.permissionWizardBatteryOpt, locale: locale),
              granted: health.isIgnoringBatteryOptimizations,
              onOpenSettings: onOpenBatterySettings,
              locale: locale,
            ),
          ],
        ),
      ),
    );
  }
}

class _PermissionStatusRow extends StatelessWidget {
  const _PermissionStatusRow({
    required this.label,
    required this.granted,
    required this.onOpenSettings,
    required this.locale,
  });

  final String label;
  final bool granted;
  final VoidCallback onOpenSettings;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        children: <Widget>[
          Icon(
            granted ? Icons.check_circle : Icons.warning_amber,
            size: 18,
            color: granted ? colors.primary : colors.error,
          ),
          const SizedBox(width: 8),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(label),
                Text(
                  L10nKeys.resolve(
                    granted
                        ? L10nKeys.permissionWizardStatusOk
                        : L10nKeys.permissionWizardStatusMissing,
                    locale: locale,
                  ),
                  style: Theme.of(context).textTheme.labelSmall?.copyWith(
                        color: granted ? colors.primary : colors.error,
                      ),
                ),
              ],
            ),
          ),
          if (!granted)
            TextButton(
              onPressed: onOpenSettings,
              child: Text(L10nKeys.resolve(L10nKeys.permissionWizardOpenSettings, locale: locale)),
            ),
        ],
      ),
    );
  }
}
