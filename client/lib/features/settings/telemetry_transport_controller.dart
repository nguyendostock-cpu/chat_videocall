import 'dart:async';

import 'package:chat_client/entities/transport/telemetry_transport_gateway.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Controller for Zero-PII Opt-in Telemetry (`false` by default) and QUIC / Geo-Region diagnostics.
final telemetryTransportControllerProvider =
    NotifierProvider<TelemetryTransportController, TelemetryTransportState>(
  TelemetryTransportController.new,
);

class TelemetryTransportController extends Notifier<TelemetryTransportState> {
  @override
  TelemetryTransportState build() {
    unawaited(Future<void>.microtask(refresh));
    return const TelemetryTransportState();
  }

  Future<void> refresh() async {
    final gateway = ref.read(telemetryTransportGatewayProvider);
    state = state.copyWith(
      telemetry: state.telemetry.copyWith(isLoading: true, clearError: true),
      transport: state.transport.copyWith(isLoadingRegions: true, clearError: true),
    );
    try {
      final enabled = await gateway.getTelemetryOptIn();
      final transport = await gateway.getTransportStatus();
      if (!ref.mounted) return;
      state = TelemetryTransportState(
        telemetry: state.telemetry.copyWith(
          telemetryEnabled: enabled,
          isLoading: false,
          clearError: true,
        ),
        transport: transport.copyWith(isLoadingRegions: false, clearError: true),
      );
    } on UnimplementedError {
      if (!ref.mounted) return;
      state = state.copyWith(
        telemetry: state.telemetry.copyWith(isLoading: false, clearError: true),
        transport: state.transport.copyWith(isLoadingRegions: false, clearError: true),
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        telemetry: state.telemetry.copyWith(
          isLoading: false,
          hasUploadWarning: true,
          errorMessage: resolveCoreErrorMessage(error),
        ),
        transport: state.transport.copyWith(
          isLoadingRegions: false,
          errorMessage: resolveCoreErrorMessage(error),
        ),
      );
    }
  }

  Future<void> setTelemetryOptIn(bool enabled) async {
    if (state.telemetry.isSaving) return;
    final previous = state.telemetry.telemetryEnabled;
    state = state.copyWith(
      telemetry: state.telemetry.copyWith(
        telemetryEnabled: enabled,
        isSaving: true,
        clearError: true,
      ),
    );
    try {
      await ref.read(telemetryTransportGatewayProvider).setTelemetryOptIn(enabled);
      if (!ref.mounted) return;
      state = state.copyWith(
        telemetry: state.telemetry.copyWith(
          telemetryEnabled: enabled,
          isSaving: false,
          hasUploadWarning: false,
          clearError: true,
        ),
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        telemetry: state.telemetry.copyWith(
          telemetryEnabled: previous,
          isSaving: false,
          errorMessage: resolveCoreErrorMessage(error),
        ),
      );
    }
  }

  Future<String?> loadSamplePreview() async {
    state = state.copyWith(
      telemetry: state.telemetry.copyWith(isLoadingPreview: true, clearError: true),
    );
    try {
      final sample = await ref.read(telemetryTransportGatewayProvider).getTelemetrySamplePreview();
      if (!ref.mounted) return null;
      state = state.copyWith(
        telemetry: state.telemetry.copyWith(
          isLoadingPreview: false,
          samplePayloadJson: sample,
          clearError: true,
        ),
      );
      return sample;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      state = state.copyWith(
        telemetry: state.telemetry.copyWith(
          isLoadingPreview: false,
          errorMessage: resolveCoreErrorMessage(error),
        ),
      );
      return null;
    }
  }

  Future<void> setPreferredMediaRegion(String regionId) async {
    state = state.copyWith(
      transport: state.transport.copyWith(isLoadingRegions: true, clearError: true),
    );
    try {
      final updated =
          await ref.read(telemetryTransportGatewayProvider).setPreferredMediaRegion(regionId);
      if (!ref.mounted) return;
      state = state.copyWith(
        transport: updated.copyWith(isLoadingRegions: false, clearError: true),
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        transport: state.transport.copyWith(
          isLoadingRegions: false,
          errorMessage: resolveCoreErrorMessage(error),
        ),
      );
    }
  }

  void applyTransportChanged({
    required TransportModeKind mode,
    bool isUdpBlocked = false,
    int? smartHeartbeatSecs,
    bool isRelearningHeartbeat = false,
  }) {
    state = state.copyWith(
      transport: state.transport.copyWith(
        transportMode: mode,
        isNegotiating: false,
        isUdpBlocked: isUdpBlocked,
        smartHeartbeatSecs: smartHeartbeatSecs,
        isRelearningHeartbeat: isRelearningHeartbeat,
      ),
    );
  }

  void applyRegionFailover(String newRegionId) {
    state = state.copyWith(
      transport: state.transport.copyWith(
        activeRegionId: newRegionId,
        failoverNoticeRegion: newRegionId,
      ),
    );
  }

  void clearFailoverNotice() {
    state = state.copyWith(
      transport: state.transport.copyWith(clearFailoverNotice: true),
    );
  }
}
