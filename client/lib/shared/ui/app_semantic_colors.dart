import 'package:flutter/material.dart';

/// Extended semantic color tokens for SFU video stage, status badges, hover, and focus rings.
class AppSemanticColors extends ThemeExtension<AppSemanticColors> {
  const AppSemanticColors({
    required this.callStageSurface,
    required this.callTileSurface,
    required this.callTileScrim,
    required this.onCallScrim,
    required this.activeSpeakerRing,
    required this.activeSpeakerText,
    required this.successContainer,
    required this.onSuccessContainer,
    required this.warningContainer,
    required this.onWarningContainer,
    required this.screenShareAccent,
    required this.onScreenShareAccent,
    required this.hoverSurface,
    required this.focusRing,
    required this.e2eeVerifiedContainer,
    required this.onE2eeVerifiedContainer,
    required this.e2eeStageAccent,
    required this.e2eeWarningContainer,
    required this.onE2eeWarningContainer,
    required this.desyncSurface,
    required this.onDesyncSurface,
    required this.storageCriticalContainer,
    required this.onStorageCriticalContainer,
    required this.transferAccent,
    required this.onTransferAccent,
    required this.transportBadgeContainer,
    required this.onTransportBadgeContainer,
  });

  final Color callStageSurface;
  final Color callTileSurface;
  final Color callTileScrim;
  final Color onCallScrim;
  final Color activeSpeakerRing;
  final Color activeSpeakerText;
  final Color successContainer;
  final Color onSuccessContainer;
  final Color warningContainer;
  final Color onWarningContainer;
  final Color screenShareAccent;
  final Color onScreenShareAccent;
  final Color hoverSurface;
  final Color focusRing;
  final Color e2eeVerifiedContainer;
  final Color onE2eeVerifiedContainer;
  final Color e2eeStageAccent;
  final Color e2eeWarningContainer;
  final Color onE2eeWarningContainer;
  final Color desyncSurface;
  final Color onDesyncSurface;
  final Color storageCriticalContainer;
  final Color onStorageCriticalContainer;
  final Color transferAccent;
  final Color onTransferAccent;
  final Color transportBadgeContainer;
  final Color onTransportBadgeContainer;

  static const AppSemanticColors light = AppSemanticColors(
    callStageSurface: Color(0xFF0F1419),
    callTileSurface: Color(0xFF1B222C),
    callTileScrim: Color(0xB80B0E14),
    onCallScrim: Color(0xFFFFFFFF),
    activeSpeakerRing: Color(0xFF22C55E),
    activeSpeakerText: Color(0xFF15803D),
    successContainer: Color(0xFFDCFCE7),
    onSuccessContainer: Color(0xFF14532D),
    warningContainer: Color(0xFFFFDEA6),
    onWarningContainer: Color(0xFF4A2800),
    screenShareAccent: Color(0xFF6D28D9),
    onScreenShareAccent: Color(0xFFFFFFFF),
    hoverSurface: Color(0x0F1A1C1E),
    focusRing: Color(0xFF1A56C4),
    e2eeVerifiedContainer: Color(0xFFD8F5EA),
    onE2eeVerifiedContainer: Color(0xFF0D6E52),
    e2eeStageAccent: Color(0xFF6EE7B7),
    e2eeWarningContainer: Color(0xFFFFE4B5),
    onE2eeWarningContainer: Color(0xFF5C3000),
    desyncSurface: Color(0xFFE8EEF9),
    onDesyncSurface: Color(0xFF2B3548),
    storageCriticalContainer: Color(0xFFFFDAD6),
    onStorageCriticalContainer: Color(0xFF680008),
    transferAccent: Color(0xFF0369A1),
    onTransferAccent: Color(0xFFFFFFFF),
    transportBadgeContainer: Color(0xFFE0ECFF),
    onTransportBadgeContainer: Color(0xFF1E3A5F),
  );

  static const AppSemanticColors dark = AppSemanticColors(
    callStageSurface: Color(0xFF0B0E14),
    callTileSurface: Color(0xFF171C24),
    callTileScrim: Color(0xB80B0E14),
    onCallScrim: Color(0xFFFFFFFF),
    activeSpeakerRing: Color(0xFF4ADE80),
    activeSpeakerText: Color(0xFF4ADE80),
    successContainer: Color(0xFF14532D),
    onSuccessContainer: Color(0xFFDCFCE7),
    warningContainer: Color(0xFF613900),
    onWarningContainer: Color(0xFFFFDEA6),
    screenShareAccent: Color(0xFF5B21B6),
    onScreenShareAccent: Color(0xFFEDE9FE),
    hoverSurface: Color(0x14E2E2E9),
    focusRing: Color(0xFF9ECAFF),
    e2eeVerifiedContainer: Color(0xFF0D4A38),
    onE2eeVerifiedContainer: Color(0xFFB7F4DD),
    e2eeStageAccent: Color(0xFF6EE7B7),
    e2eeWarningContainer: Color(0xFF5C3400),
    onE2eeWarningContainer: Color(0xFFFFE4B5),
    desyncSurface: Color(0xFF232D3F),
    onDesyncSurface: Color(0xFFDCE6FA),
    storageCriticalContainer: Color(0xFF7A000C),
    onStorageCriticalContainer: Color(0xFFFFDAD6),
    transferAccent: Color(0xFF075985),
    onTransferAccent: Color(0xFFE0F2FE),
    transportBadgeContainer: Color(0xFF1C3554),
    onTransportBadgeContainer: Color(0xFFCFE2FF),
  );

  /// Resolves [AppSemanticColors] from [Theme], falling back cleanly by brightness.
  static AppSemanticColors of(BuildContext context) {
    final ext = Theme.of(context).extension<AppSemanticColors>();
    if (ext != null) return ext;
    return Theme.of(context).brightness == Brightness.dark ? dark : light;
  }

  @override
  AppSemanticColors copyWith({
    Color? callStageSurface,
    Color? callTileSurface,
    Color? callTileScrim,
    Color? onCallScrim,
    Color? activeSpeakerRing,
    Color? activeSpeakerText,
    Color? successContainer,
    Color? onSuccessContainer,
    Color? warningContainer,
    Color? onWarningContainer,
    Color? screenShareAccent,
    Color? onScreenShareAccent,
    Color? hoverSurface,
    Color? focusRing,
    Color? e2eeVerifiedContainer,
    Color? onE2eeVerifiedContainer,
    Color? e2eeStageAccent,
    Color? e2eeWarningContainer,
    Color? onE2eeWarningContainer,
    Color? desyncSurface,
    Color? onDesyncSurface,
    Color? storageCriticalContainer,
    Color? onStorageCriticalContainer,
    Color? transferAccent,
    Color? onTransferAccent,
    Color? transportBadgeContainer,
    Color? onTransportBadgeContainer,
  }) {
    return AppSemanticColors(
      callStageSurface: callStageSurface ?? this.callStageSurface,
      callTileSurface: callTileSurface ?? this.callTileSurface,
      callTileScrim: callTileScrim ?? this.callTileScrim,
      onCallScrim: onCallScrim ?? this.onCallScrim,
      activeSpeakerRing: activeSpeakerRing ?? this.activeSpeakerRing,
      activeSpeakerText: activeSpeakerText ?? this.activeSpeakerText,
      successContainer: successContainer ?? this.successContainer,
      onSuccessContainer: onSuccessContainer ?? this.onSuccessContainer,
      warningContainer: warningContainer ?? this.warningContainer,
      onWarningContainer: onWarningContainer ?? this.onWarningContainer,
      screenShareAccent: screenShareAccent ?? this.screenShareAccent,
      onScreenShareAccent: onScreenShareAccent ?? this.onScreenShareAccent,
      hoverSurface: hoverSurface ?? this.hoverSurface,
      focusRing: focusRing ?? this.focusRing,
      e2eeVerifiedContainer: e2eeVerifiedContainer ?? this.e2eeVerifiedContainer,
      onE2eeVerifiedContainer: onE2eeVerifiedContainer ?? this.onE2eeVerifiedContainer,
      e2eeStageAccent: e2eeStageAccent ?? this.e2eeStageAccent,
      e2eeWarningContainer: e2eeWarningContainer ?? this.e2eeWarningContainer,
      onE2eeWarningContainer: onE2eeWarningContainer ?? this.onE2eeWarningContainer,
      desyncSurface: desyncSurface ?? this.desyncSurface,
      onDesyncSurface: onDesyncSurface ?? this.onDesyncSurface,
      storageCriticalContainer: storageCriticalContainer ?? this.storageCriticalContainer,
      onStorageCriticalContainer: onStorageCriticalContainer ?? this.onStorageCriticalContainer,
      transferAccent: transferAccent ?? this.transferAccent,
      onTransferAccent: onTransferAccent ?? this.onTransferAccent,
      transportBadgeContainer: transportBadgeContainer ?? this.transportBadgeContainer,
      onTransportBadgeContainer: onTransportBadgeContainer ?? this.onTransportBadgeContainer,
    );
  }

  @override
  AppSemanticColors lerp(covariant ThemeExtension<AppSemanticColors>? other, double t) {
    if (other is! AppSemanticColors) return this;
    return AppSemanticColors(
      callStageSurface: Color.lerp(callStageSurface, other.callStageSurface, t)!,
      callTileSurface: Color.lerp(callTileSurface, other.callTileSurface, t)!,
      callTileScrim: Color.lerp(callTileScrim, other.callTileScrim, t)!,
      onCallScrim: Color.lerp(onCallScrim, other.onCallScrim, t)!,
      activeSpeakerRing: Color.lerp(activeSpeakerRing, other.activeSpeakerRing, t)!,
      activeSpeakerText: Color.lerp(activeSpeakerText, other.activeSpeakerText, t)!,
      successContainer: Color.lerp(successContainer, other.successContainer, t)!,
      onSuccessContainer: Color.lerp(onSuccessContainer, other.onSuccessContainer, t)!,
      warningContainer: Color.lerp(warningContainer, other.warningContainer, t)!,
      onWarningContainer: Color.lerp(onWarningContainer, other.onWarningContainer, t)!,
      screenShareAccent: Color.lerp(screenShareAccent, other.screenShareAccent, t)!,
      onScreenShareAccent: Color.lerp(onScreenShareAccent, other.onScreenShareAccent, t)!,
      hoverSurface: Color.lerp(hoverSurface, other.hoverSurface, t)!,
      focusRing: Color.lerp(focusRing, other.focusRing, t)!,
      e2eeVerifiedContainer: Color.lerp(e2eeVerifiedContainer, other.e2eeVerifiedContainer, t)!,
      onE2eeVerifiedContainer:
          Color.lerp(onE2eeVerifiedContainer, other.onE2eeVerifiedContainer, t)!,
      e2eeStageAccent: Color.lerp(e2eeStageAccent, other.e2eeStageAccent, t)!,
      e2eeWarningContainer: Color.lerp(e2eeWarningContainer, other.e2eeWarningContainer, t)!,
      onE2eeWarningContainer: Color.lerp(onE2eeWarningContainer, other.onE2eeWarningContainer, t)!,
      desyncSurface: Color.lerp(desyncSurface, other.desyncSurface, t)!,
      onDesyncSurface: Color.lerp(onDesyncSurface, other.onDesyncSurface, t)!,
      storageCriticalContainer:
          Color.lerp(storageCriticalContainer, other.storageCriticalContainer, t)!,
      onStorageCriticalContainer:
          Color.lerp(onStorageCriticalContainer, other.onStorageCriticalContainer, t)!,
      transferAccent: Color.lerp(transferAccent, other.transferAccent, t)!,
      onTransferAccent: Color.lerp(onTransferAccent, other.onTransferAccent, t)!,
      transportBadgeContainer:
          Color.lerp(transportBadgeContainer, other.transportBadgeContainer, t)!,
      onTransportBadgeContainer:
          Color.lerp(onTransportBadgeContainer, other.onTransportBadgeContainer, t)!,
    );
  }
}
