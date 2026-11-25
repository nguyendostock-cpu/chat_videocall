import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:flutter/material.dart';

/// Deterministic tonal avatar with Vietnamese initials and optional online dot.
class AppAvatar extends StatelessWidget {
  const AppAvatar({
    required this.displayName,
    this.seedId,
    this.radius = 20.0,
    this.isGroup = false,
    this.showOnlineDot = false,
    this.isOnline = false,
    super.key,
  });

  final String displayName;
  final String? seedId;
  final double radius;
  final bool isGroup;
  final bool showOnlineDot;
  final bool isOnline;

  static const List<(Color, Color)> _lightPalette = <(Color, Color)>[
    (Color(0xFFD3E4FF), Color(0xFF0B469C)),
    (Color(0xFFCCF2EC), Color(0xFF0A5C4D)),
    (Color(0xFFE0E4FF), Color(0xFF283593)),
    (Color(0xFFFFE4C4), Color(0xFF7C3A00)),
    (Color(0xFFFFDCE2), Color(0xFF8C1D35)),
    (Color(0xFFEDE0FF), Color(0xFF4F2682)),
    (Color(0xFFD8F5DD), Color(0xFF145A28)),
    (Color(0xFFD2F0FA), Color(0xFF0B4F6C)),
  ];

  static const List<(Color, Color)> _darkPalette = <(Color, Color)>[
    (Color(0xFF1A3A68), Color(0xFFD3E4FF)),
    (Color(0xFF12463D), Color(0xFFBDF2E8)),
    (Color(0xFF262E66), Color(0xFFDCE0FF)),
    (Color(0xFF5A3008), Color(0xFFFFDFBA)),
    (Color(0xFF63192B), Color(0xFFFFD9E0)),
    (Color(0xFF3E2266), Color(0xFFE8D8FF)),
    (Color(0xFF174926), Color(0xFFCFF5D6)),
    (Color(0xFF114157), Color(0xFFCBEFFF)),
  ];

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final palette = theme.brightness == Brightness.dark ? _darkPalette : _lightPalette;
    final rawSeed = seedId?.trim() ?? '';
    final seedSource = rawSeed.isNotEmpty ? rawSeed : displayName.trim();
    final (bg, fg) = palette[_stableHash(seedSource) % palette.length];
    final diameter = radius * 2;

    final avatar = SizedBox(
      width: diameter,
      height: diameter,
      child: DecoratedBox(
        decoration: BoxDecoration(color: bg, shape: BoxShape.circle),
        child: Center(
          child: isGroup
              ? Icon(Icons.group_rounded, size: radius * 1.05, color: fg)
              : Text(
                  _extractInitials(displayName),
                  style: TextStyle(
                    color: fg,
                    fontSize: radius * 0.78,
                    fontWeight: FontWeight.w600,
                    height: 1.1,
                  ),
                ),
        ),
      ),
    );

    if (!showOnlineDot || !isOnline) return avatar;

    final semantic = AppSemanticColors.of(context);
    final dotSize = (radius * 0.56).clamp(8.0, 14.0);
    return Stack(
      clipBehavior: Clip.none,
      children: <Widget>[
        avatar,
        Positioned(
          right: 0,
          bottom: 0,
          child: SizedBox(
            width: dotSize,
            height: dotSize,
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: semantic.activeSpeakerRing,
                shape: BoxShape.circle,
                border: Border.all(color: theme.colorScheme.surface, width: 1.5),
              ),
            ),
          ),
        ),
      ],
    );
  }

  static int _stableHash(String input) {
    var hash = 2166136261;
    for (final unit in input.codeUnits) {
      hash ^= unit;
      hash = (hash * 16777619) & 0x7FFFFFFF;
    }
    return hash;
  }

  static String _extractInitials(String name) {
    final trimmed = name.trim();
    if (trimmed.isEmpty) return '?';
    final words = trimmed.split(RegExp(r'\s+')).where((w) => w.isNotEmpty).toList();
    if (words.isEmpty) return '?';
    if (words.length == 1) return _firstRuneUpper(words.first);
    return '${_firstRuneUpper(words.first)}${_firstRuneUpper(words.last)}';
  }

  static String _firstRuneUpper(String word) {
    return String.fromCharCode(word.runes.first).toUpperCase();
  }
}
