import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Responsive window width classes defined by `UI-D1`.
enum WindowSizeClass {
  /// `< 720px`: single-column mobile/narrow navigation stack.
  compact,

  /// `720..1099px`: 2-pane master-detail with overlay inspector side sheet.
  medium,

  /// `>= 1100px`: 3-pane master-detail-inspector desktop workspace.
  expanded,
}

/// Breakpoint and platform capability helpers for adaptive desktop/mobile layouts.
abstract final class AppBreakpoints {
  static const double mediumMinWidth = 720.0;
  static const double expandedMinWidth = 1100.0;

  /// Resolves [WindowSizeClass] from an explicit logical pixel [width].
  static WindowSizeClass fromWidth(double width) {
    if (width >= expandedMinWidth) return WindowSizeClass.expanded;
    if (width >= mediumMinWidth) return WindowSizeClass.medium;
    return WindowSizeClass.compact;
  }

  /// Resolves [WindowSizeClass] from `MediaQuery.sizeOf(context).width`.
  static WindowSizeClass sizeClassOf(BuildContext context) {
    return fromWidth(MediaQuery.sizeOf(context).width);
  }

  /// Returns `true` on Apple platforms (`iOS` and `macOS`).
  static bool isApplePlatform(TargetPlatform platform) {
    return platform == TargetPlatform.iOS || platform == TargetPlatform.macOS;
  }

  /// Returns `true` on desktop pointer platforms (`windows`, `macOS`, `linux`).
  static bool isDesktopPlatform(TargetPlatform platform) {
    return platform == TargetPlatform.windows ||
        platform == TargetPlatform.macOS ||
        platform == TargetPlatform.linux;
  }

  /// Returns `true` when the active theme target platform is a desktop OS.
  static bool isDesktopContext(BuildContext context) {
    return isDesktopPlatform(Theme.of(context).platform);
  }

  /// Returns platform-idiomatic scroll physics (`Bouncing` on Apple, `Clamping` elsewhere).
  static ScrollPhysics scrollPhysicsFor(BuildContext context) {
    return isApplePlatform(Theme.of(context).platform)
        ? const BouncingScrollPhysics()
        : const ClampingScrollPhysics();
  }

  /// Returns responsive horizontal page padding for the given viewport [width].
  static double horizontalPaddingFor(double width) {
    return switch (fromWidth(width)) {
      WindowSizeClass.compact => AppSpacing.lg,
      WindowSizeClass.medium => AppSpacing.xxl,
      WindowSizeClass.expanded => AppSpacing.xxl,
    };
  }

  /// Returns an OS-idiomatic keyboard shortcut label (`⌘K` on macOS, `Ctrl+K` elsewhere).
  static String shortcutLabel(BuildContext context, String key) {
    return Theme.of(context).platform == TargetPlatform.macOS ? '⌘$key' : 'Ctrl+$key';
  }
}
