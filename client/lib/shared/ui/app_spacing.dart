import 'package:flutter/material.dart';

/// 4dp/8dp spacing grid and canonical pane dimensions for `UI-D1`.
abstract final class AppSpacing {
  static const double xs = 4.0;
  static const double sm = 8.0;
  static const double md = 12.0;
  static const double lg = 16.0;
  static const double xl = 20.0;
  static const double xxl = 24.0;

  static const double navRailWidth = 72.0;
  static const double masterPaneWidth = 320.0;
  static const double inspectorPaneWidth = 300.0;
  static const double pageMaxWidth = 760.0;

  static const double minTouchTarget = 48.0;
  static const double minDesktopTarget = 32.0;
}

/// Corner radius tokens aligned with `ui-ux-design-system.md` §2.4.
abstract final class AppRadii {
  static const double xs = 4.0;
  static const double sm = 8.0;
  static const double md = 12.0;
  static const double lg = 16.0;
  static const double pill = 999.0;
}

/// Tonal-first elevation tokens (zero heavy BackdropFilter blurs).
abstract final class AppElevation {
  static const double flat = 0.0;
  static const double raised = 1.0;
  static const double overlay = 3.0;
}

/// Motion duration and curve tokens respecting reduced-motion accessibility settings.
abstract final class AppDurations {
  static const Duration instant = Duration(milliseconds: 100);
  static const Duration fast = Duration(milliseconds: 180);
  static const Duration standard = Duration(milliseconds: 260);
  static const Curve curve = Curves.easeOutCubic;

  /// Returns [Duration.zero] when `MediaQuery.disableAnimationsOf(context)` is enabled.
  static Duration resolve(BuildContext context, Duration duration) {
    return MediaQuery.disableAnimationsOf(context) ? Duration.zero : duration;
  }
}
