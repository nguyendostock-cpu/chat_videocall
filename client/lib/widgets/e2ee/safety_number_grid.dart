import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Displays the 60-digit Safety Number as 12 groups of 5 tabular monospace digits (`US-033`).
class SafetyNumberGrid extends StatelessWidget {
  const SafetyNumberGrid({
    required this.groups,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final List<String> groups;
  final String locale;

  static const List<String> _monoFallback = <String>[
    'SF Mono',
    'Consolas',
    'Roboto Mono',
    'monospace',
  ];

  @override
  Widget build(BuildContext context) {
    if (groups.length != 12) {
      return const SizedBox.shrink();
    }
    final width = MediaQuery.sizeOf(context).width;
    final columns = width >= AppBreakpoints.mediumMinWidth ? 4 : 3;
    final rows = 12 ~/ columns;
    final colors = Theme.of(context).colorScheme;
    final groupStyle = Theme.of(context).textTheme.titleMedium?.copyWith(
      fontFamilyFallback: _monoFallback,
      fontWeight: FontWeight.w600,
      letterSpacing: 1.5,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    );

    return Semantics(
      container: true,
      readOnly: true,
      label: _buildSpokenLabel(),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: colors.surfaceContainerLow,
          borderRadius: BorderRadius.circular(AppRadii.md),
          border: Border.all(color: colors.outlineVariant),
        ),
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.md),
          child: SelectionArea(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                for (var r = 0; r < rows; r++)
                  Padding(
                    padding: EdgeInsets.only(bottom: r == rows - 1 ? 0 : AppSpacing.sm),
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                      children: <Widget>[
                        for (var c = 0; c < columns; c++)
                          Expanded(
                            child: Text(
                              groups[r * columns + c],
                              textAlign: TextAlign.center,
                              style: groupStyle,
                            ),
                          ),
                      ],
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  String _buildSpokenLabel() {
    final prefix = locale == L10nKeys.localeEn
        ? '60-digit Safety Number in 12 groups:'
        : 'Mã an toàn 60 chữ số gồm 12 nhóm:';
    final groupWord = locale == L10nKeys.localeEn ? 'Group' : 'Nhóm';
    final spokenGroups = <String>[
      for (var i = 0; i < groups.length; i++)
        '$groupWord ${i + 1}: ${groups[i].split('').join(' ')}',
    ];
    return '$prefix ${spokenGroups.join(', ')}';
  }
}
