import 'dart:async';

import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:flutter/foundation.dart';

/// Encapsulates reconnect (`<= 5s`), empty-room (`60s`), and Make-Before-Break invite (`45s`)
/// timers for [GroupCallController] so timer cancellation and disposal are centralized.
class GroupCallTimers {
  Timer? _reconnectTimer;
  Timer? _reconnectDeadlineTimer;
  Timer? _emptyRoomTimer;
  Timer? _upgradeTimeoutTimer;

  void startUpgradeTimeout(VoidCallback onTimeout) {
    _upgradeTimeoutTimer?.cancel();
    _upgradeTimeoutTimer = Timer(
      const Duration(seconds: kInviteUpgradeTimeoutSecs),
      onTimeout,
    );
  }

  void cancelUpgradeTimeout() {
    _upgradeTimeoutTimer?.cancel();
    _upgradeTimeoutTimer = null;
  }

  void scheduleReconnect({
    required int jitterMs,
    required VoidCallback onNegotiate,
    required VoidCallback onDeadlineExceeded,
  }) {
    cancelReconnect();
    _reconnectTimer = Timer(Duration(milliseconds: jitterMs), onNegotiate);
    _reconnectDeadlineTimer = Timer(
      const Duration(milliseconds: kReconnectMediaDeadlineMs),
      onDeadlineExceeded,
    );
  }

  void cancelReconnect() {
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    _reconnectDeadlineTimer?.cancel();
    _reconnectDeadlineTimer = null;
  }

  void syncEmptyRoomCountdown({
    required bool shouldRun,
    required VoidCallback onTick,
  }) {
    if (!shouldRun) {
      _emptyRoomTimer?.cancel();
      _emptyRoomTimer = null;
      return;
    }
    if (_emptyRoomTimer != null && _emptyRoomTimer!.isActive) {
      return;
    }
    _emptyRoomTimer = Timer.periodic(const Duration(seconds: 1), (_) => onTick());
  }

  void cancelEmptyRoom() {
    _emptyRoomTimer?.cancel();
    _emptyRoomTimer = null;
  }

  void cancelAll() {
    cancelReconnect();
    cancelEmptyRoom();
    cancelUpgradeTimeout();
  }
}
