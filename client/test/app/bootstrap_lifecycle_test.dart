import 'dart:async';

import 'package:chat_client/app/bootstrap.dart';
import 'package:chat_client/pages/auth/login_page.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/frb_sdk_fixtures.dart';

void main() {
  setUpAll(registerFrbFallbackValues);

  group('Production bootstrap lifecycle, connectivity & runner', () {
    testWidgets(
      'should forward deduplicated WidgetsBindingObserver & Connectivity transitions to core-sdk',
      (tester) async {
        // Arrange
        final mockApi = MockRustLibApi();
        final events = StreamController<frb_events.CoreEventEnvelope>.broadcast();
        final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
        addTearDown(events.close);
        addTearDown(connectivity.close);

        final lifecycleCalls = <frb_dto.AppLifecyclePhase>[];
        final networkCalls = <frb_dto.NetworkStatus>[];
        var shutdownCount = 0;

        when(() => mockApi.crateApiSystemInitCoreSdk(config: any(named: 'config')))
            .thenAnswer((_) async {});
        when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async => null);
        when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => events.stream);
        when(() => mockApi.crateApiSystemOnAppLifecycleChanged(state: any(named: 'state')))
            .thenAnswer((invocation) async {
          lifecycleCalls.add(invocation.namedArguments[#state] as frb_dto.AppLifecyclePhase);
        });
        when(() => mockApi.crateApiSystemOnNetworkChanged(status: any(named: 'status')))
            .thenAnswer((invocation) async {
          networkCalls.add(invocation.namedArguments[#status] as frb_dto.NetworkStatus);
        });
        when(mockApi.crateApiSystemShutdownCoreSdk).thenAnswer((_) async {
          shutdownCount++;
        });

        final app = await bootstrapWidget(
          options: BootstrapOptions(
            sdkFactory: createBootstrapSdkFactory(api: mockApi),
            storagePathsOverride: testDesktopPaths,
            connectivityStream: connectivity.stream,
          ),
        );
        await tester.pumpWidget(app);
        await tester.pumpAndSettle();

        // Act 1: lifecycle transitions (inactive ignored; hidden+paused deduplicated; detached shuts down)
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.detached);
        await tester.pump();

        // Act 2: connectivity transitions (none/empty -> offline; wifi/mobile -> online, deduplicated)
        connectivity.add(const <ConnectivityResult>[ConnectivityResult.none]);
        await tester.pump();
        connectivity.add(const <ConnectivityResult>[]);
        await tester.pump();
        connectivity.add(const <ConnectivityResult>[ConnectivityResult.wifi]);
        await tester.pump();
        connectivity.add(const <ConnectivityResult>[ConnectivityResult.mobile]);
        await tester.pump();
        connectivity.add(const <ConnectivityResult>[ConnectivityResult.none]);
        await tester.pump();

        // Assert
        expect(
          lifecycleCalls,
          <frb_dto.AppLifecyclePhase>[
            frb_dto.AppLifecyclePhase.foreground,
            frb_dto.AppLifecyclePhase.background,
            frb_dto.AppLifecyclePhase.detached,
          ],
        );
        expect(shutdownCount, 1);
        expect(
          networkCalls,
          <frb_dto.NetworkStatus>[
            frb_dto.NetworkStatus.offline,
            frb_dto.NetworkStatus.online,
            frb_dto.NetworkStatus.offline,
          ],
        );
      },
    );

    testWidgets('should execute bootstrapAndRunApp using RustLib.initMock path', (tester) async {
      // Arrange
      final mockApi = MockRustLibApi();
      final events = StreamController<frb_events.CoreEventEnvelope>.broadcast();
      final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
      addTearDown(events.close);
      addTearDown(connectivity.close);

      when(() => mockApi.crateApiSystemInitCoreSdk(config: any(named: 'config')))
          .thenAnswer((_) async {});
      when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async => null);
      when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => events.stream);

      var frbInitCalled = false;
      Widget? launchedApp;

      // Act
      await bootstrapAndRunApp(
        options: BootstrapOptions(
          ensureFrbInit: () async {
            frbInitCalled = true;
            frb_gen.RustLib.initMock(api: mockApi);
          },
          storagePathsOverride: testDesktopPaths,
          connectivityStream: connectivity.stream,
        ),
        runAppFn: (widget) => launchedApp = widget,
      );
      addTearDown(frb_gen.RustLib.dispose);

      // Assert
      expect(frbInitCalled, isTrue);
      expect(launchedApp, isNotNull);
      await tester.pumpWidget(launchedApp!);
      await tester.pumpAndSettle();
      expect(find.byType(LoginPage), findsOneWidget);
    });
  });
}
