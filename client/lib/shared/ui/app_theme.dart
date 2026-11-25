import 'package:chat_client/shared/ui/app_component_themes.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:flutter/material.dart';

/// Application Material 3 light and dark theme definitions with Curated 5-Level Surface Ladder.
abstract final class AppTheme {
  static const Color _seedColor = Color(0xFF1A73E8);

  static ThemeData light() {
    final colorScheme = ColorScheme.fromSeed(seedColor: _seedColor).copyWith(
      surface: const Color(0xFFF8FAFC),
      surfaceContainerLowest: const Color(0xFFFFFFFF),
      surfaceContainerLow: const Color(0xFFEEF2F7),
      surfaceContainerHigh: const Color(0xFFE4EAF2),
      surfaceContainerHighest: const Color(0xFFD8E1EC),
      onSurface: const Color(0xFF141923),
      onSurfaceVariant: const Color(0xFF4B5565),
      secondaryContainer: const Color(0xFFDBE7FB),
      onSecondaryContainer: const Color(0xFF132645),
      outline: const Color(0xFF6E7A8D),
      outlineVariant: const Color(0xFFD5DEE9),
    );
    return _buildTheme(colorScheme, AppSemanticColors.light);
  }

  static ThemeData dark() {
    final colorScheme = ColorScheme.fromSeed(
      seedColor: _seedColor,
      brightness: Brightness.dark,
    ).copyWith(
      surface: const Color(0xFF151A23),
      surfaceContainerLowest: const Color(0xFF1B222E),
      surfaceContainerLow: const Color(0xFF10141C),
      surfaceContainerHigh: const Color(0xFF222A38),
      surfaceContainerHighest: const Color(0xFF2B3445),
      onSurface: const Color(0xFFE6ECF5),
      onSurfaceVariant: const Color(0xFFA6B1C2),
      secondaryContainer: const Color(0xFF223552),
      onSecondaryContainer: const Color(0xFFD8E6FF),
      outline: const Color(0xFF8492A6),
      outlineVariant: const Color(0xFF2B3445),
    );
    return _buildTheme(colorScheme, AppSemanticColors.dark);
  }

  static ThemeData _buildTheme(
    ColorScheme colorScheme,
    AppSemanticColors semanticColors,
  ) {
    final base = ThemeData(
      useMaterial3: true,
      colorScheme: colorScheme,
    );
    final textTheme = _buildVietnameseTextTheme(base.textTheme, colorScheme);
    return buildAppComponentThemes(colorScheme, semanticColors, textTheme);
  }

  /// Ensures `line-height >= 1.35x` so stacked Vietnamese diacritics never clip.
  static TextTheme _buildVietnameseTextTheme(TextTheme base, ColorScheme colors) {
    return base.copyWith(
      headlineSmall: base.headlineSmall?.copyWith(
        fontSize: 22,
        height: 1.36,
        fontWeight: FontWeight.w600,
        letterSpacing: 0.0,
        color: colors.onSurface,
      ),
      titleMedium: base.titleMedium?.copyWith(
        fontSize: 16,
        height: 1.38,
        fontWeight: FontWeight.w600,
        letterSpacing: 0.1,
        color: colors.onSurface,
      ),
      titleSmall: base.titleSmall?.copyWith(
        fontSize: 14,
        height: 1.43,
        fontWeight: FontWeight.w600,
        letterSpacing: 0.1,
        color: colors.onSurface,
      ),
      bodyLarge: base.bodyLarge?.copyWith(
        fontSize: 15,
        height: 1.47,
        fontWeight: FontWeight.w400,
        letterSpacing: 0.15,
        color: colors.onSurface,
      ),
      bodyMedium: base.bodyMedium?.copyWith(
        fontSize: 14,
        height: 1.43,
        fontWeight: FontWeight.w400,
        letterSpacing: 0.2,
        color: colors.onSurface,
      ),
      bodySmall: base.bodySmall?.copyWith(
        fontSize: 12,
        height: 1.42,
        fontWeight: FontWeight.w400,
        letterSpacing: 0.25,
        color: colors.onSurfaceVariant,
      ),
      labelMedium: base.labelMedium?.copyWith(
        fontSize: 12,
        height: 1.33,
        fontWeight: FontWeight.w600,
        letterSpacing: 0.3,
      ),
      labelSmall: base.labelSmall?.copyWith(
        fontSize: 11,
        height: 1.36,
        fontWeight: FontWeight.w500,
        letterSpacing: 0.3,
      ),
    );
  }
}
