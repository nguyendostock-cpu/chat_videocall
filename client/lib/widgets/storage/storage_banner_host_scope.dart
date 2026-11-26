import 'package:flutter/widgets.dart';

/// Inherited scope indicating whether an ancestor (such as `AppThemeShell`) already hosts
/// the single global storage banner, preventing stacked duplicates across subpages (`HRK-W51-05`).
class StorageBannerHostScope extends InheritedWidget {
  const StorageBannerHostScope({
    required this.hosted,
    required super.child,
    super.key,
  });

  final bool hosted;

  /// Returns `true` when an ancestor already hosts the global storage banner.
  static bool isHosted(BuildContext context) {
    final scope = context.dependOnInheritedWidgetOfExactType<StorageBannerHostScope>();
    return scope?.hosted ?? false;
  }

  @override
  bool updateShouldNotify(StorageBannerHostScope oldWidget) => hosted != oldWidget.hosted;
}
