import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:flutter/material.dart';

/// Responsive width breakpoints aligned with `ui-ux-design-system.md` §3 (`UI-D1`).
const double kGroupCallDesktopBreakpoint = 720;
const double kGroupCallExpandedBreakpoint = 1100;

/// Semantic color adapter for `widgets/call/` backed by [AppSemanticColors] (`shared/ui/`).
class CallStagePalette {
  const CallStagePalette._({
    required this.stageSurface,
    required this.tileSurface,
    required this.tileScrim,
    required this.onScrim,
    required this.dockSurface,
    required this.sidebarSurface,
    required this.activeSpeakerRing,
    required this.activeSpeakerText,
    required this.warningContainer,
    required this.onWarningContainer,
    required this.screenShareAccent,
    required this.onScreenShareAccent,
    required this.focusRing,
  });

  factory CallStagePalette.of(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    return CallStagePalette._(
      stageSurface: semantic.callStageSurface,
      tileSurface: semantic.callTileSurface,
      tileScrim: semantic.callTileScrim,
      onScrim: semantic.onCallScrim,
      dockSurface: semantic.callDockSurface,
      sidebarSurface: semantic.callSidebarSurface,
      activeSpeakerRing: semantic.activeSpeakerRing,
      activeSpeakerText: semantic.activeSpeakerText,
      warningContainer: semantic.warningContainer,
      onWarningContainer: semantic.onWarningContainer,
      screenShareAccent: semantic.screenShareAccent,
      onScreenShareAccent: semantic.onScreenShareAccent,
      focusRing: semantic.focusRing,
    );
  }

  final Color stageSurface;
  final Color tileSurface;
  final Color tileScrim;
  final Color onScrim;
  final Color dockSurface;
  final Color sidebarSurface;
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
