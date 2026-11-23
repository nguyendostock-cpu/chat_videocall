import 'package:flutter/material.dart';

/// Responsive width breakpoints aligned with `ui-ux-design-system.md` §3 (`UI-D1`).
const double kGroupCallDesktopBreakpoint = 720;
const double kGroupCallExpandedBreakpoint = 1100;

/// Semantic color tokens scoped strictly to `widgets/call/` so `WP-27b` compiles in isolation
/// from `WP-27a`'s parallel changes in `client/lib/shared/ui/**`.
class CallStagePalette {
  const CallStagePalette._({
    required this.stageSurface,
    required this.tileSurface,
    required this.tileScrim,
    required this.onScrim,
    required this.activeSpeakerRing,
    required this.activeSpeakerText,
    required this.warningContainer,
    required this.onWarningContainer,
    required this.screenShareAccent,
    required this.onScreenShareAccent,
    required this.focusRing,
  });

  factory CallStagePalette.of(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    if (isDark) {
      return const CallStagePalette._(
        stageSurface: Color(0xFF0B0E14),
        tileSurface: Color(0xFF171C24),
        tileScrim: Color(0xB80B0E14),
        onScrim: Color(0xFFFFFFFF),
        activeSpeakerRing: Color(0xFF4ADE80),
        activeSpeakerText: Color(0xFF4ADE80),
        warningContainer: Color(0xFF613900),
        onWarningContainer: Color(0xFFFFDEA6),
        screenShareAccent: Color(0xFF5B21B6),
        onScreenShareAccent: Color(0xFFEDE9FE),
        focusRing: Color(0xFF9ECAFF),
      );
    }
    return const CallStagePalette._(
      stageSurface: Color(0xFF0F1419),
      tileSurface: Color(0xFF1B222C),
      tileScrim: Color(0xB80B0E14),
      onScrim: Color(0xFFFFFFFF),
      activeSpeakerRing: Color(0xFF22C55E),
      activeSpeakerText: Color(0xFF15803D),
      warningContainer: Color(0xFFFFDEA6),
      onWarningContainer: Color(0xFF4A2800),
      screenShareAccent: Color(0xFF6D28D9),
      onScreenShareAccent: Color(0xFFFFFFFF),
      focusRing: Color(0xFF1A56C4),
    );
  }

  final Color stageSurface;
  final Color tileSurface;
  final Color tileScrim;
  final Color onScrim;
  final Color activeSpeakerRing;
  final Color activeSpeakerText;
  final Color warningContainer;
  final Color onWarningContainer;
  final Color screenShareAccent;
  final Color onScreenShareAccent;
  final Color focusRing;
}

/// Returns whether [width] satisfies Desktop layout density (`>= 720px`).
bool isGroupCallDesktopWidth(double width) => width >= kGroupCallDesktopBreakpoint;
