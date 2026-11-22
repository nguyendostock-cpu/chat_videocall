import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Indicates whether the Linux Secret Service / GNOME Keyring daemon is unavailable.
final linuxKeyringMissingProvider = Provider<bool>((ref) => false);

/// Local theme preference toggled from Settings.
final themeModeProvider = NotifierProvider<ThemeModeController, ThemeMode>(
  ThemeModeController.new,
);

final settingsControllerProvider = NotifierProvider.autoDispose<SettingsController, SettingsState>(
  SettingsController.new,
);

class ThemeModeController extends Notifier<ThemeMode> {
  @override
  ThemeMode build() => ThemeMode.system;

  void setThemeMode(ThemeMode mode) {
    state = mode;
  }
}

class SettingsState {
  const SettingsState({
    this.isRunningMaintenance = false,
    this.isExportingLogs = false,
    this.maintenanceReport,
    this.exportedLogPath,
    this.errorMessage,
  });

  final bool isRunningMaintenance;
  final bool isExportingLogs;
  final MaintenanceReportDto? maintenanceReport;
  final String? exportedLogPath;
  final String? errorMessage;

  SettingsState copyWith({
    bool? isRunningMaintenance,
    bool? isExportingLogs,
    MaintenanceReportDto? maintenanceReport,
    String? exportedLogPath,
    String? errorMessage,
    bool clearError = false,
  }) {
    return SettingsState(
      isRunningMaintenance: isRunningMaintenance ?? this.isRunningMaintenance,
      isExportingLogs: isExportingLogs ?? this.isExportingLogs,
      maintenanceReport: maintenanceReport ?? this.maintenanceReport,
      exportedLogPath: exportedLogPath ?? this.exportedLogPath,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}

class SettingsController extends Notifier<SettingsState> {
  @override
  SettingsState build() => const SettingsState();

  Future<void> runIdleMaintenance() async {
    state = state.copyWith(isRunningMaintenance: true, clearError: true);
    try {
      final report = await ref.read(chatCoreSdkProvider).runIdleMaintenance();
      if (!ref.mounted) return;
      state = state.copyWith(
        isRunningMaintenance: false,
        maintenanceReport: report,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        isRunningMaintenance: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }

  Future<void> exportDiagnosticLogs(String destPath) async {
    final trimmed = destPath.trim();
    if (trimmed.isEmpty) return;
    state = state.copyWith(isExportingLogs: true, clearError: true);
    try {
      final path = await ref.read(chatCoreSdkProvider).exportDiagnosticLogs(trimmed);
      if (!ref.mounted) return;
      state = state.copyWith(
        isExportingLogs: false,
        exportedLogPath: path,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        isExportingLogs: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }
}
