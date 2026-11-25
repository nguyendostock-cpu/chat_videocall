import 'package:flutter/material.dart';

/// Extended semantic color tokens for chat canvas, SFU video stage, call dock, E2EE, and status.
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
    required this.chatCanvasSurface,
    required this.outgoingBubbleSurface,
    required this.onOutgoingBubble,
    required this.incomingBubbleSurface,
    required this.onIncomingBubble,
    required this.incomingBubbleBorder,
    required this.callDockSurface,
    required this.callControlSurface,
    required this.callControlActiveSurface,
    required this.onCallControlActive,
    required this.callDangerSurface,
    required this.onCallDanger,
    required this.callSidebarSurface,
    required this.callReturnBarSurface,
    required this.onCallReturnBar,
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
  final Color chatCanvasSurface;
  final Color outgoingBubbleSurface;
  final Color onOutgoingBubble;
  final Color incomingBubbleSurface;
  final Color onIncomingBubble;
  final Color incomingBubbleBorder;
  final Color callDockSurface;
  final Color callControlSurface;
  final Color callControlActiveSurface;
  final Color onCallControlActive;
  final Color callDangerSurface;
  final Color onCallDanger;
  final Color callSidebarSurface;
  final Color callReturnBarSurface;
  final Color onCallReturnBar;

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
    chatCanvasSurface: Color(0xFFEDF2F8),
    outgoingBubbleSurface: Color(0xFFD4E7FF),
    onOutgoingBubble: Color(0xFF0B2545),
    incomingBubbleSurface: Color(0xFFFFFFFF),
    onIncomingBubble: Color(0xFF141923),
    incomingBubbleBorder: Color(0xFFD5DEE9),
    callDockSurface: Color(0xFF18202A),
    callControlSurface: Color(0xFF263140),
    callControlActiveSurface: Color(0xFFF1F5F9),
    onCallControlActive: Color(0xFF0F1419),
    callDangerSurface: Color(0xFFDC2626),
    onCallDanger: Color(0xFFFFFFFF),
    callSidebarSurface: Color(0xFF151B23),
    callReturnBarSurface: Color(0xFF166534),
    onCallReturnBar: Color(0xFFFFFFFF),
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
    chatCanvasSurface: Color(0xFF0D1117),
    outgoingBubbleSurface: Color(0xFF1A457A),
    onOutgoingBubble: Color(0xFFEAF2FF),
    incomingBubbleSurface: Color(0xFF1E2532),
    onIncomingBubble: Color(0xFFE6ECF5),
    incomingBubbleBorder: Color(0xFF2B3445),
    callDockSurface: Color(0xFF141A22),
    callControlSurface: Color(0xFF242E3D),
    callControlActiveSurface: Color(0xFFF1F5F9),
    onCallControlActive: Color(0xFF0F1419),
    callDangerSurface: Color(0xFFDC2626),
    onCallDanger: Color(0xFFFFFFFF),
    callSidebarSurface: Color(0xFF12171F),
    callReturnBarSurface: Color(0xFF14532D),
    onCallReturnBar: Color(0xFFDCFCE7),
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
    Color? chatCanvasSurface,
    Color? outgoingBubbleSurface,
    Color? onOutgoingBubble,
    Color? incomingBubbleSurface,
    Color? onIncomingBubble,
    Color? incomingBubbleBorder,
    Color? callDockSurface,
    Color? callControlSurface,
    Color? callControlActiveSurface,
    Color? onCallControlActive,
    Color? callDangerSurface,
    Color? onCallDanger,
    Color? callSidebarSurface,
    Color? callReturnBarSurface,
    Color? onCallReturnBar,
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
      chatCanvasSurface: chatCanvasSurface ?? this.chatCanvasSurface,
      outgoingBubbleSurface: outgoingBubbleSurface ?? this.outgoingBubbleSurface,
      onOutgoingBubble: onOutgoingBubble ?? this.onOutgoingBubble,
      incomingBubbleSurface: incomingBubbleSurface ?? this.incomingBubbleSurface,
      onIncomingBubble: onIncomingBubble ?? this.onIncomingBubble,
      incomingBubbleBorder: incomingBubbleBorder ?? this.incomingBubbleBorder,
      callDockSurface: callDockSurface ?? this.callDockSurface,
      callControlSurface: callControlSurface ?? this.callControlSurface,
      callControlActiveSurface: callControlActiveSurface ?? this.callControlActiveSurface,
      onCallControlActive: onCallControlActive ?? this.onCallControlActive,
      callDangerSurface: callDangerSurface ?? this.callDangerSurface,
      onCallDanger: onCallDanger ?? this.onCallDanger,
      callSidebarSurface: callSidebarSurface ?? this.callSidebarSurface,
      callReturnBarSurface: callReturnBarSurface ?? this.callReturnBarSurface,
      onCallReturnBar: onCallReturnBar ?? this.onCallReturnBar,
    );
  }

  @override
  AppSemanticColors lerp(covariant ThemeExtension<AppSemanticColors>? other, double t) {
    if (other is! AppSemanticColors) return this;
    return AppSemanticColors(
      callStageSurface: _lerpColor(callStageSurface, other.callStageSurface, t),
      callTileSurface: _lerpColor(callTileSurface, other.callTileSurface, t),
      callTileScrim: _lerpColor(callTileScrim, other.callTileScrim, t),
      onCallScrim: _lerpColor(onCallScrim, other.onCallScrim, t),
      activeSpeakerRing: _lerpColor(activeSpeakerRing, other.activeSpeakerRing, t),
      activeSpeakerText: _lerpColor(activeSpeakerText, other.activeSpeakerText, t),
      successContainer: _lerpColor(successContainer, other.successContainer, t),
      onSuccessContainer: _lerpColor(onSuccessContainer, other.onSuccessContainer, t),
      warningContainer: _lerpColor(warningContainer, other.warningContainer, t),
      onWarningContainer: _lerpColor(onWarningContainer, other.onWarningContainer, t),
      screenShareAccent: _lerpColor(screenShareAccent, other.screenShareAccent, t),
      onScreenShareAccent: _lerpColor(onScreenShareAccent, other.onScreenShareAccent, t),
      hoverSurface: _lerpColor(hoverSurface, other.hoverSurface, t),
      focusRing: _lerpColor(focusRing, other.focusRing, t),
      e2eeVerifiedContainer: _lerpColor(e2eeVerifiedContainer, other.e2eeVerifiedContainer, t),
      onE2eeVerifiedContainer:
          _lerpColor(onE2eeVerifiedContainer, other.onE2eeVerifiedContainer, t),
      e2eeStageAccent: _lerpColor(e2eeStageAccent, other.e2eeStageAccent, t),
      e2eeWarningContainer: _lerpColor(e2eeWarningContainer, other.e2eeWarningContainer, t),
      onE2eeWarningContainer: _lerpColor(onE2eeWarningContainer, other.onE2eeWarningContainer, t),
      desyncSurface: _lerpColor(desyncSurface, other.desyncSurface, t),
      onDesyncSurface: _lerpColor(onDesyncSurface, other.onDesyncSurface, t),
      storageCriticalContainer:
          _lerpColor(storageCriticalContainer, other.storageCriticalContainer, t),
      onStorageCriticalContainer:
          _lerpColor(onStorageCriticalContainer, other.onStorageCriticalContainer, t),
      transferAccent: _lerpColor(transferAccent, other.transferAccent, t),
      onTransferAccent: _lerpColor(onTransferAccent, other.onTransferAccent, t),
      transportBadgeContainer:
          _lerpColor(transportBadgeContainer, other.transportBadgeContainer, t),
      onTransportBadgeContainer:
          _lerpColor(onTransportBadgeContainer, other.onTransportBadgeContainer, t),
      chatCanvasSurface: _lerpColor(chatCanvasSurface, other.chatCanvasSurface, t),
      outgoingBubbleSurface: _lerpColor(outgoingBubbleSurface, other.outgoingBubbleSurface, t),
      onOutgoingBubble: _lerpColor(onOutgoingBubble, other.onOutgoingBubble, t),
      incomingBubbleSurface: _lerpColor(incomingBubbleSurface, other.incomingBubbleSurface, t),
      onIncomingBubble: _lerpColor(onIncomingBubble, other.onIncomingBubble, t),
      incomingBubbleBorder: _lerpColor(incomingBubbleBorder, other.incomingBubbleBorder, t),
      callDockSurface: _lerpColor(callDockSurface, other.callDockSurface, t),
      callControlSurface: _lerpColor(callControlSurface, other.callControlSurface, t),
      callControlActiveSurface:
          _lerpColor(callControlActiveSurface, other.callControlActiveSurface, t),
      onCallControlActive: _lerpColor(onCallControlActive, other.onCallControlActive, t),
      callDangerSurface: _lerpColor(callDangerSurface, other.callDangerSurface, t),
      onCallDanger: _lerpColor(onCallDanger, other.onCallDanger, t),
      callSidebarSurface: _lerpColor(callSidebarSurface, other.callSidebarSurface, t),
      callReturnBarSurface: _lerpColor(callReturnBarSurface, other.callReturnBarSurface, t),
      onCallReturnBar: _lerpColor(onCallReturnBar, other.onCallReturnBar, t),
    );
  }

  static Color _lerpColor(Color a, Color b, double t) => Color.lerp(a, b, t)!;
}
