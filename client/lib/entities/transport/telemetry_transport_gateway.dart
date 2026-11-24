import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Default Zero-PII telemetry JSON sample matching `core-sdk/src/telemetry/schema.rs`.
const String kDefaultZeroPiiTelemetrySampleJson = '''
{
  "schema_version": 1,
  "sample_rate_bps": 1000,
  "platform": "WINDOWS",
  "app_version": "0.1.0",
  "region_hint": "ap-southeast",
  "transport_mode": "QUIC",
  "events": [
    {
      "event_kind": "SQLITE_HEALTH",
      "recorded_at_ms": 1763956800000,
      "sqlite_busy_count": 0,
      "wal_size_bytes": 65536,
      "fts_p95_ms": 4
    }
  ]
}''';

/// Abstract Telemetry Opt-in & QUIC/Geo-Region gateway (`WP-39` / `WP-40`).
abstract interface class TelemetryTransportGateway {
  Future<bool> getTelemetryOptIn();

  Future<void> setTelemetryOptIn(bool enabled);

  Future<String> getTelemetrySamplePreview();

  Future<int> flushTelemetryIfOptedIn();

  Future<TransportRegionStatus> getTransportStatus();

  Future<TransportRegionStatus> setPreferredMediaRegion(String regionId);
}

/// Default Wave 2 fallback until Wave 3 (`WP-40`) wires FRB v2 telemetry & transport APIs.
class FallbackTelemetryTransportGateway implements TelemetryTransportGateway {
  const FallbackTelemetryTransportGateway();

  @override
  Future<bool> getTelemetryOptIn() async => false;

  @override
  Future<void> setTelemetryOptIn(bool enabled) {
    return Future<void>.error(
      UnimplementedError('setTelemetryOptIn requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<String> getTelemetrySamplePreview() async => kDefaultZeroPiiTelemetrySampleJson;

  @override
  Future<int> flushTelemetryIfOptedIn() async => 0;

  @override
  Future<TransportRegionStatus> getTransportStatus() async => const TransportRegionStatus();

  @override
  Future<TransportRegionStatus> setPreferredMediaRegion(String regionId) {
    return Future<TransportRegionStatus>.error(
      UnimplementedError('setPreferredMediaRegion requires Wave 3 WP-40 FRB wiring.'),
    );
  }
}

/// Riverpod provider exposing [TelemetryTransportGateway]; overridden by `WP-40` and tests.
final telemetryTransportGatewayProvider = Provider<TelemetryTransportGateway>(
  (ref) => const FallbackTelemetryTransportGateway(),
);
