import 'package:chat_client/shared/l10n/l10n_keys.dart';

/// Mirrors the 17 canonical error codes from `api-design.md` §5.
enum CoreErrorCode {
  invalidInput,
  unauthenticated,
  sessionRevoked,
  sessionCompromised,
  forbidden,
  notFound,
  conflict,
  rateLimited,
  payloadTooLarge,
  quotaExceeded,
  mediaExpired,
  syncGapExpired,
  timelineEpochReset,
  upgradeRequired,
  roomCapacityReached,
  serviceUnavailable,
  internal,
}

/// Structured error crossing the `core-sdk` FFI boundary.
class CoreError implements Exception {
  const CoreError({
    required this.code,
    required this.isRetryable,
    required this.userHintKey,
    this.retryAfterMs,
  });

  final CoreErrorCode code;
  final bool isRetryable;
  final int? retryAfterMs;
  final String userHintKey;
}

/// Resolves any error thrown by `core-sdk` into a localized UI message via [L10nKeys].
String resolveCoreErrorMessage(Object error) {
  if (error is CoreError) {
    return L10nKeys.resolve(error.userHintKey);
  }
  return L10nKeys.resolve(L10nKeys.errorInternal);
}
