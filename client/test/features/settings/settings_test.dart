import 'dart:async';

import 'package:chat_client/features/settings/settings_controller.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

class _TestViMaterialLocalizationsDelegate extends LocalizationsDelegate<MaterialLocalizations> {
  const _TestViMaterialLocalizationsDelegate();

  @override
  bool isSupported(Locale locale) => true;

  @override
  Future<MaterialLocalizations> load(Locale locale) =>
      DefaultMaterialLocalizations.load(const Locale('en', 'US'));

  @override
  bool shouldReload(_TestViMaterialLocalizationsDelegate old) => false;
}

void main() {
  late _MockChatCoreSdk sdk;
  late StreamController<CoreEvent> eventsController;

  setUp(() {
    sdk = _MockChatCoreSdk();
    eventsController = StreamController<CoreEvent>.broadcast();
    when(() => sdk.events).thenAnswer((_) => eventsController.stream);
  });

  tearDown(() async {
    await eventsController.close();
  });

  group('SettingsController & ThemeModeController', () {
    test('should toggle local ThemeMode state', () {
      // Arrange
      final container = ProviderContainer();
      addTearDown(container.dispose);
      expect(container.read(themeModeProvider), ThemeMode.system);

      // Act
      container.read(themeModeProvider.notifier).setThemeMode(ThemeMode.dark);

      // Assert
      expect(container.read(themeModeProvider), ThemeMode.dark);
    });

    test('should run idle maintenance and export diagnostic logs', () async {
      // Arrange
      when(() => sdk.runIdleMaintenance()).thenAnswer(
        (_) async => const MaintenanceReportDto(
          reclaimedBytes: 4096,
          walCheckpointed: true,
        ),
      );
      when(() => sdk.exportDiagnosticLogs('diag.jsonl')).thenAnswer((_) async => '/tmp/diag.jsonl');

      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      // Act
      await container.read(settingsControllerProvider.notifier).runIdleMaintenance();
      await container.read(settingsControllerProvider.notifier).exportDiagnosticLogs('diag.jsonl');

      // Assert
      final state = container.read(settingsControllerProvider);
      expect(state.maintenanceReport?.reclaimedBytes, 4096);
      expect(state.maintenanceReport?.walCheckpointed, isTrue);
      expect(state.exportedLogPath, '/tmp/diag.jsonl');
    });
  });

  group('SettingsPage Widget', () {
    testWidgets(
      'should show Linux keyring warning banner and execute maintenance & log export',
      (tester) async {
        // Arrange
        when(() => sdk.runIdleMaintenance()).thenAnswer(
          (_) async => const MaintenanceReportDto(
            reclaimedBytes: 8192,
            walCheckpointed: true,
          ),
        );
        when(() => sdk.exportDiagnosticLogs('diagnostic_logs.jsonl'))
            .thenAnswer((_) async => '/var/tmp/diagnostic_logs.jsonl');

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              chatCoreSdkProvider.overrideWithValue(sdk),
              linuxKeyringMissingProvider.overrideWithValue(true),
            ],
            child: MaterialApp(
              home: Builder(
                builder: (context) => Localizations.override(
                  context: context,
                  locale: const Locale('vi'),
                  delegates: const <LocalizationsDelegate<dynamic>>[
                    _TestViMaterialLocalizationsDelegate(),
                  ],
                  child: const SettingsPage(),
                ),
              ),
            ),
          ),
        );

        // Assert banner visible
        expect(
          find.textContaining('Không phát hiện Linux Keyring / Secret Service daemon'),
          findsOneWidget,
        );

        // Act: trigger maintenance, log export, and theme toggle
        final optimizeLabel = L10nKeys.resolve(L10nStorageMessages.actionOptimizeSqlite);
        await tester.ensureVisible(find.text(optimizeLabel));
        await tester.tap(find.text(optimizeLabel));
        await tester.pumpAndSettle();
        await tester.ensureVisible(find.text('Xuất log'));
        await tester.tap(find.text('Xuất log'));
        await tester.pumpAndSettle();
        await tester.ensureVisible(find.text('Tối'));
        await tester.tap(find.text('Tối'));
        await tester.pumpAndSettle();

        // Assert
        expect(find.textContaining(formatFileSize(8192)), findsOneWidget);
        expect(find.text('Đã xuất nhật ký tại: /var/tmp/diagnostic_logs.jsonl'), findsOneWidget);
      },
    );

    testWidgets('should localize SQLite optimize label in EN locale', (tester) async {
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: const MaterialApp(
            locale: Locale('en'),
            home: SettingsPage(),
          ),
        ),
      );

      expect(
        find.text(
          L10nKeys.resolve(
            L10nStorageMessages.actionOptimizeSqlite,
            locale: L10nKeys.localeEn,
          ),
        ),
        findsOneWidget,
      );
    });
  });
}
