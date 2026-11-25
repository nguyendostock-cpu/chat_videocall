import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Builds a Material 3 [ThemeData] configured with all 18 Wave 5 component sub-themes.
ThemeData buildAppComponentThemes(
  ColorScheme colorScheme,
  AppSemanticColors semanticColors,
  TextTheme textTheme,
) {
  final mdRadius = BorderRadius.circular(AppRadii.md);
  final smRadius = BorderRadius.circular(AppRadii.sm);
  final outlineSide = BorderSide(color: colorScheme.outlineVariant);
  final (navBar, navRail) = _buildNavigationThemes(colorScheme, textTheme);
  final (filled, outlined, textBtn, iconBtn) =
      _buildButtonThemes(textTheme, semanticColors, mdRadius, smRadius, outlineSide);
  final (dialog, bottomSheet, snackBar, popupMenu, tooltip) =
      _buildOverlayThemes(colorScheme, textTheme, mdRadius, smRadius, outlineSide);

  return ThemeData(
    useMaterial3: true,
    colorScheme: colorScheme,
    focusColor: semanticColors.focusRing.withValues(alpha: 0.24),
    hoverColor: semanticColors.hoverSurface,
    textTheme: textTheme,
    extensions: <ThemeExtension<dynamic>>[semanticColors],
    appBarTheme: AppBarTheme(
      elevation: AppElevation.flat,
      scrolledUnderElevation: AppElevation.flat,
      surfaceTintColor: Colors.transparent,
      backgroundColor: colorScheme.surface,
      foregroundColor: colorScheme.onSurface,
      titleTextStyle: textTheme.titleMedium,
    ),
    navigationBarTheme: navBar,
    navigationRailTheme: navRail,
    cardTheme: CardThemeData(
      elevation: AppElevation.flat,
      surfaceTintColor: Colors.transparent,
      color: colorScheme.surfaceContainerLowest,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(borderRadius: mdRadius, side: outlineSide),
    ),
    inputDecorationTheme: _buildInputDecorationTheme(colorScheme, mdRadius, outlineSide),
    filledButtonTheme: filled,
    outlinedButtonTheme: outlined,
    textButtonTheme: textBtn,
    iconButtonTheme: iconBtn,
    dialogTheme: dialog,
    bottomSheetTheme: bottomSheet,
    snackBarTheme: snackBar,
    chipTheme: ChipThemeData(
      backgroundColor: colorScheme.surfaceContainerHigh,
      selectedColor: colorScheme.secondaryContainer,
      side: outlineSide,
      shape: const StadiumBorder(),
      labelStyle: textTheme.labelMedium?.copyWith(color: colorScheme.onSurface),
      secondaryLabelStyle: textTheme.labelMedium?.copyWith(color: colorScheme.onSecondaryContainer),
      padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: AppSpacing.xs),
      labelPadding: const EdgeInsets.symmetric(horizontal: AppSpacing.xs),
    ),
    listTileTheme: ListTileThemeData(
      shape: RoundedRectangleBorder(borderRadius: smRadius),
      iconColor: colorScheme.onSurfaceVariant,
      subtitleTextStyle: textTheme.bodySmall,
      minVerticalPadding: AppSpacing.sm,
    ),
    dividerTheme: DividerThemeData(thickness: 1, space: 1, color: colorScheme.outlineVariant),
    popupMenuTheme: popupMenu,
    tooltipTheme: tooltip,
    scrollbarTheme: _buildScrollbarTheme(colorScheme),
  );
}

(NavigationBarThemeData, NavigationRailThemeData) _buildNavigationThemes(
  ColorScheme colors,
  TextTheme textTheme,
) {
  return (
    NavigationBarThemeData(
      elevation: AppElevation.flat,
      height: 68,
      surfaceTintColor: Colors.transparent,
      backgroundColor: colors.surfaceContainerLow,
      indicatorColor: colors.secondaryContainer,
      labelTextStyle: WidgetStateProperty.resolveWith<TextStyle?>((states) {
        final selected = states.contains(WidgetState.selected);
        return textTheme.labelMedium?.copyWith(
          color: selected ? colors.onSurface : colors.onSurfaceVariant,
        );
      }),
      iconTheme: WidgetStateProperty.resolveWith<IconThemeData?>((states) {
        final selected = states.contains(WidgetState.selected);
        final color = selected ? colors.onSecondaryContainer : colors.onSurfaceVariant;
        return IconThemeData(color: color);
      }),
    ),
    NavigationRailThemeData(
      backgroundColor: colors.surfaceContainerLow,
      useIndicator: true,
      indicatorColor: colors.secondaryContainer,
      indicatorShape: const StadiumBorder(),
      selectedIconTheme: IconThemeData(color: colors.onSecondaryContainer),
      unselectedIconTheme: IconThemeData(color: colors.onSurfaceVariant),
      selectedLabelTextStyle: textTheme.labelMedium?.copyWith(color: colors.onSecondaryContainer),
      unselectedLabelTextStyle: textTheme.labelMedium?.copyWith(color: colors.onSurfaceVariant),
      minWidth: AppSpacing.navRailWidth,
    ),
  );
}

(
  FilledButtonThemeData,
  OutlinedButtonThemeData,
  TextButtonThemeData,
  IconButtonThemeData,
) _buildButtonThemes(
  TextTheme textTheme,
  AppSemanticColors semantic,
  BorderRadius mdRadius,
  BorderRadius smRadius,
  BorderSide outlineSide,
) {
  return (
    FilledButtonThemeData(
      style: FilledButton.styleFrom(
        minimumSize: const Size(48, 44),
        textStyle: textTheme.labelLarge?.copyWith(fontWeight: FontWeight.w600),
        shape: RoundedRectangleBorder(borderRadius: mdRadius),
      ),
    ),
    OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        minimumSize: const Size(48, 44),
        side: outlineSide,
        shape: RoundedRectangleBorder(borderRadius: mdRadius),
      ).copyWith(
        overlayColor: WidgetStateProperty.resolveWith<Color?>((states) {
          return states.contains(WidgetState.hovered) ? semantic.hoverSurface : null;
        }),
      ),
    ),
    TextButtonThemeData(
      style: TextButton.styleFrom(
        minimumSize: const Size(44, 40),
        padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: AppSpacing.sm),
        shape: RoundedRectangleBorder(borderRadius: smRadius),
      ),
    ),
    IconButtonThemeData(
      style: IconButton.styleFrom(
        hoverColor: semantic.hoverSurface,
        focusColor: semantic.focusRing.withValues(alpha: 0.24),
      ),
    ),
  );
}

(
  DialogThemeData,
  BottomSheetThemeData,
  SnackBarThemeData,
  PopupMenuThemeData,
  TooltipThemeData,
) _buildOverlayThemes(
  ColorScheme colors,
  TextTheme textTheme,
  BorderRadius mdRadius,
  BorderRadius smRadius,
  BorderSide outlineSide,
) {
  return (
    DialogThemeData(
      elevation: AppElevation.overlay,
      surfaceTintColor: Colors.transparent,
      backgroundColor: colors.surface,
      titleTextStyle: textTheme.titleMedium,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadii.lg),
        side: outlineSide,
      ),
    ),
    BottomSheetThemeData(
      elevation: AppElevation.overlay,
      modalElevation: AppElevation.overlay,
      surfaceTintColor: Colors.transparent,
      backgroundColor: colors.surface,
      modalBackgroundColor: colors.surface,
      showDragHandle: true,
      dragHandleColor: colors.outlineVariant,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(AppSpacing.xl)),
      ),
    ),
    SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      elevation: AppElevation.overlay,
      backgroundColor: colors.inverseSurface,
      contentTextStyle: textTheme.bodyMedium?.copyWith(color: colors.onInverseSurface),
      actionTextColor: colors.inversePrimary,
      shape: RoundedRectangleBorder(borderRadius: mdRadius),
    ),
    PopupMenuThemeData(
      elevation: AppElevation.overlay,
      surfaceTintColor: Colors.transparent,
      color: colors.surface,
      shape: RoundedRectangleBorder(borderRadius: mdRadius, side: outlineSide),
    ),
    TooltipThemeData(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
      waitDuration: const Duration(milliseconds: 450),
      textStyle: textTheme.labelSmall?.copyWith(color: colors.onInverseSurface),
      decoration: BoxDecoration(color: colors.inverseSurface, borderRadius: smRadius),
    ),
  );
}

InputDecorationTheme _buildInputDecorationTheme(
  ColorScheme colors,
  BorderRadius mdRadius,
  BorderSide outlineSide,
) {
  final outlineBorder = OutlineInputBorder(borderRadius: mdRadius, borderSide: outlineSide);
  final errorBorder = OutlineInputBorder(
    borderRadius: mdRadius,
    borderSide: BorderSide(color: colors.error, width: 1.5),
  );
  return InputDecorationTheme(
    filled: true,
    fillColor: colors.surfaceContainerHigh.withValues(alpha: 0.6),
    contentPadding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: AppSpacing.md),
    border: outlineBorder,
    enabledBorder: outlineBorder,
    focusedBorder: OutlineInputBorder(
      borderRadius: mdRadius,
      borderSide: BorderSide(color: colors.primary, width: 1.5),
    ),
    errorBorder: errorBorder,
    focusedErrorBorder: errorBorder,
  );
}

ScrollbarThemeData _buildScrollbarTheme(ColorScheme colors) {
  return ScrollbarThemeData(
    thickness: const WidgetStatePropertyAll<double>(AppSpacing.sm),
    radius: const Radius.circular(AppRadii.xs),
    thumbColor: WidgetStateProperty.resolveWith<Color?>((states) {
      final active = states.contains(WidgetState.hovered) || states.contains(WidgetState.dragged);
      return colors.onSurfaceVariant.withValues(alpha: active ? 0.65 : 0.35);
    }),
  );
}
