import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

const String _kDefaultPortalInstallCommand =
    'sudo apt install pipewire xdg-desktop-portal xdg-desktop-portal-gtk\n'
    'systemctl --user enable --now pipewire';

/// Linux Wayland missing `xdg-desktop-portal` / PipeWire diagnostic dialog (`US-029`).
class LinuxPortalErrorDialog extends StatelessWidget {
  const LinuxPortalErrorDialog({
    this.missingPackages = const <String>[],
    this.installCommand,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final List<String> missingPackages;
  final String? installCommand;
  final String locale;

  String get _effectiveCommand {
    if (installCommand != null && installCommand!.trim().isNotEmpty) {
      return installCommand!.trim();
    }
    if (missingPackages.isNotEmpty) {
      return 'sudo apt install ${missingPackages.join(' ')}\n'
          'systemctl --user enable --now pipewire';
    }
    return _kDefaultPortalInstallCommand;
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final command = _effectiveCommand;
    return AlertDialog.adaptive(
      icon: Icon(Icons.warning_amber_rounded, color: colors.error),
      title: Text(
        L10nKeys.resolve(L10nKeys.screenShareLinuxPortalMissingTitle, locale: locale),
      ),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Text(
              L10nKeys.resolve(L10nKeys.screenShareLinuxPortalMissingBody, locale: locale),
            ),
            const SizedBox(height: 12),
            DecoratedBox(
              decoration: BoxDecoration(
                color: colors.surfaceContainerHighest,
                borderRadius: BorderRadius.circular(8),
              ),
              child: Padding(
                padding: const EdgeInsets.all(10),
                child: SelectableText(
                  command,
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton.icon(
          onPressed: () {
            unawaited(Clipboard.setData(ClipboardData(text: command)));
          },
          icon: const Icon(Icons.copy_outlined, size: 18),
          label: Text(L10nKeys.resolve(L10nKeys.screenShareLinuxCopyCommand, locale: locale)),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(L10nKeys.resolve(L10nKeys.callActionClose, locale: locale)),
        ),
      ],
    );
  }
}
