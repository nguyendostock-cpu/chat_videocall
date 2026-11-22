import 'dart:async';

import 'package:chat_client/app/bootstrap.dart';
import 'package:chat_client/pages/auth/login_page.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/mobile_secret_token_vault.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/api/error.dart' as frb_err;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockRustLibApi extends Mock implements frb_gen.RustLibApi {}

class _FakeKeyValueSecretStorage implements KeyValueSecretStorage {
  _FakeKeyValueSecretStorage({String? initialToken}) {
    if (initialToken != null) {
      data[MobileSecretTokenVault.refreshTokenKey] = initialToken;
    }
  }

  final Map<String, String> data = <String, String>{};

  @override
  Future<String?> read({required String key}) async => data[key];

  @override
  Future<void> write({required String key, required String value}) async {
    data[key] = value;
  }

  @override
  Future<void> delete({required String key}) async {
    data.remove(key);
  }
}

const AppStoragePaths _testDesktopPaths = AppStoragePaths(
  platform: ClientPlatform.linux,
  deviceName: 'test-desktop',
  dbDirPath: '/tmp/chat_test/db',
  mediaCacheDirPath: '/tmp/chat_test/media_cache',
);

const AppStoragePaths _testAndroidPaths = AppStoragePaths(
  platform: ClientPlatform.android,
  deviceName: 'test-android',
  dbDirPath: '/tmp/chat_test_mobile/db',
  mediaCacheDirPath: '/tmp/chat_test_mobile/media_cache',
);

const frb_auth.AuthSessionDto _sampleFrbSession = frb_auth.AuthSessionDto(
  user: frb_auth.UserProfileDto(
    id: 'u-local-1',
    username: 'lan',
    displayName: 'Lan Offline',
  ),
  deviceId: 'dev-offline-1',
);

frb_chat.ConversationSummaryDto _sampleOfflineConversation() {
  return frb_chat.ConversationSummaryDto(
    id: 'conv-offline-1',
    isGroup: false,
    title: 'Hội thoại Ngoại tuyến',
    unreadCount: 0,
    lastMessagePreview: 'Đọc lịch sử SQLite không cần mạng',
    lastMessageAtMs: 1700000100,
    currentEpoch: 1,
    serverHeadSeq: BigInt.from(12),
    lastReadSeqId: BigInt.from(12),
  );
}

void main() {
  setUpAll(() {
    registerFallbackValue(
      const frb_dto.CoreInitConfig(
        dbDirPath: '/tmp/db',
        mediaCacheDirPath: '/tmp/media',
        serverBaseUrl: 'https://127.0.0.1:8443',
        wsUrl: 'wss://127.0.0.1:8443/v1/ws',
        platform: frb_dto.ClientPlatform.linux,
        appVersion: '0.1.0',
        deviceName: 'test-host',
      ),
    );
    registerFallbackValue(frb_dto.AppLifecyclePhase.foreground);
    registerFallbackValue(frb_dto.NetworkStatus.online);
  });

  group('Production bootstrap & Local-First cold-start (BLK-G3-01 & BLK-G3-02)', () {
    testWidgets(
      'should boot with MockRustLibApi, keep offline session on ConversationListPage, '
      'and redirect to LoginPage on ForceLoggedOutEvent',
      (tester) async {
        // Arrange
        final mockApi = _MockRustLibApi();
        final events = StreamController<frb_events.CoreEventEnvelope>.broadcast();
        final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
        addTearDown(events.close);
        addTearDown(connectivity.close);

        final callOrder = <String>[];
        when(() => mockApi.crateApiSystemInitCoreSdk(config: any(named: 'config')))
            .thenAnswer((_) async => callOrder.add('initCoreSdk'));
        when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async {
          callOrder.add('authRestoreSession');
          return _sampleFrbSession;
        });
        when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => events.stream);
        when(
          () => mockApi.crateApiConversationsListConversations(
            limit: any(named: 'limit'),
            beforeMs: any(named: 'beforeMs'),
          ),
        ).thenAnswer((_) async => <frb_chat.ConversationSummaryDto>[_sampleOfflineConversation()]);
        when(() => mockApi.crateApiSystemOnAppLifecycleChanged(state: any(named: 'state')))
            .thenAnswer((_) async {});
        when(() => mockApi.crateApiSystemOnNetworkChanged(status: any(named: 'status')))
            .thenAnswer((_) async {});
        when(mockApi.crateApiSystemShutdownCoreSdk).thenAnswer((_) async {});

        // Act
        final app = await bootstrapWidget(
          options: BootstrapOptions(
            sdkFactory: createBootstrapSdkFactory(api: mockApi),
            storagePathsOverride: _testDesktopPaths,
            connectivityStream: connectivity.stream,
          ),
        );
        await tester.pumpWidget(app);
        await tester.pumpAndSettle();

        // Assert: strict order, no UnimplementedError, stays on ConversationListPage offline
        expect(callOrder, <String>['initCoreSdk', 'authRestoreSession']);
        verifyNever(
          () => mockApi.crateApiSystemSetMobileSecretTokens(
            refreshToken: any(named: 'refreshToken'),
          ),
        );
        expect(find.byType(ConversationListPage), findsOneWidget);
        expect(find.text('Hội thoại Ngoại tuyến'), findsOneWidget);
        expect(find.byType(LoginPage), findsNothing);

        // Act: push ForceLoggedOutEvent -> must redirect to LoginPage with banner
        events.add(
          const frb_events.CoreEventEnvelope(
            kind: frb_events.CoreEventKind.forceLoggedOut,
            errorCode: frb_err.CoreErrorCode.sessionRevoked,
            userHintKey: L10nKeys.errorSessionRevoked,
          ),
        );
        await tester.pumpAndSettle();

        // Assert
        expect(find.byType(LoginPage), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.errorSessionRevoked)), findsOneWidget);
      },
    );

    testWidgets(
      'should redirect to LoginPage when authRestoreSession returns null',
      (tester) async {
        // Arrange
        final mockApi = _MockRustLibApi();
        final events = StreamController<frb_events.CoreEventEnvelope>.broadcast();
        final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
        addTearDown(events.close);
        addTearDown(connectivity.close);

        when(() => mockApi.crateApiSystemInitCoreSdk(config: any(named: 'config')))
            .thenAnswer((_) async {});
        when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async => null);
        when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => events.stream);

        // Act
        final app = await bootstrapWidget(
          options: BootstrapOptions(
            sdkFactory: createBootstrapSdkFactory(api: mockApi),
            storagePathsOverride: _testDesktopPaths,
            connectivityStream: connectivity.stream,
          ),
        );
        await tester.pumpWidget(app);
        await tester.pumpAndSettle();

        // Assert
        expect(find.byType(LoginPage), findsOneWidget);
        expect(find.byType(ConversationListPage), findsNothing);
      },
    );

    testWidgets(
      'should hydrate and persist mobile refresh tokens in strict init order',
      (tester) async {
        // Arrange
        final mockApi = _MockRustLibApi();
        final events = StreamController<frb_events.CoreEventEnvelope>.broadcast();
        final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
        addTearDown(events.close);
        addTearDown(connectivity.close);

        final fakeStorage = _FakeKeyValueSecretStorage(initialToken: 'rt-stored-mobile-1');
        final vault = MobileSecretTokenVault(storage: fakeStorage);
        final callOrder = <String>[];

        when(() => mockApi.crateApiSystemInitCoreSdk(config: any(named: 'config')))
            .thenAnswer((_) async => callOrder.add('initCoreSdk'));
        when(
          () => mockApi.crateApiSystemSetMobileSecretTokens(
            refreshToken: any(named: 'refreshToken'),
          ),
        ).thenAnswer((invocation) async {
          final token = invocation.namedArguments[#refreshToken] as String?;
          callOrder.add('setMobileSecretTokens:$token');
        });
        when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async {
          callOrder.add('authRestoreSession');
          return _sampleFrbSession;
        });
        when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => events.stream);
        when(
          () => mockApi.crateApiConversationsListConversations(
            limit: any(named: 'limit'),
            beforeMs: any(named: 'beforeMs'),
          ),
        ).thenAnswer((_) async => <frb_chat.ConversationSummaryDto>[]);

        // Act
        final app = await bootstrapWidget(
          options: BootstrapOptions(
            sdkFactory: createBootstrapSdkFactory(api: mockApi),
            secretVault: vault,
            storagePathsOverride: _testAndroidPaths,
            connectivityStream: connectivity.stream,
          ),
        );
        await tester.pumpWidget(app);
        await tester.pumpAndSettle();

        // Assert strict bootstrap order: initCoreSdk -> setMobileSecretTokens -> authRestoreSession
        expect(
          callOrder,
          <String>[
            'initCoreSdk',
            'setMobileSecretTokens:rt-stored-mobile-1',
            'authRestoreSession',
          ],
        );

        // Act: core-sdk requests saving a rotated refresh token
        events.add(
          const frb_events.CoreEventEnvelope(
            kind: frb_events.CoreEventKind.secretStoreSaveRequested,
            refreshToken: 'rt-rotated-mobile-2',
          ),
        );
        await tester.pump();

        // Assert saved
        expect(await vault.readRefreshToken(), 'rt-rotated-mobile-2');

        // Act: core-sdk requests deleting the refresh token on logout/revocation
        events.add(
          const frb_events.CoreEventEnvelope(
            kind: frb_events.CoreEventKind.secretStoreSaveRequested,
          ),
        );
        await tester.pump();

        // Assert deleted
        expect(await vault.readRefreshToken(), isNull);
      },
    );

    testWidgets(
      'should forward deduplicated WidgetsBindingObserver & Connectivity transitions to core-sdk',
      (tester) async {
        // Arrange
        final mockApi = _MockRustLibApi();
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
            storagePathsOverride: _testDesktopPaths,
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
      final mockApi = _MockRustLibApi();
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
          storagePathsOverride: _testDesktopPaths,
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
