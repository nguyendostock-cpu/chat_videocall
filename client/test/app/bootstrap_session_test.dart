import 'dart:async';

import 'package:chat_client/app/bootstrap.dart';
import 'package:chat_client/pages/auth/login_page.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/mobile_secret_token_vault.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/api/error.dart' as frb_err;
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/frb_sdk_fixtures.dart';

void main() {
  setUpAll(registerFrbFallbackValues);

  group('Production bootstrap & Local-First cold-start sessions', () {
    testWidgets(
      'should boot with MockRustLibApi, keep offline session on ConversationListPage, '
      'and redirect to LoginPage on ForceLoggedOutEvent',
      (tester) async {
        // Arrange
        final mockApi = MockRustLibApi();
        final events = StreamController<frb_events.CoreEventEnvelope>.broadcast();
        final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
        addTearDown(events.close);
        addTearDown(connectivity.close);

        final callOrder = <String>[];
        when(() => mockApi.crateApiSystemInitCoreSdk(config: any(named: 'config')))
            .thenAnswer((_) async => callOrder.add('initCoreSdk'));
        when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async {
          callOrder.add('authRestoreSession');
          return sampleOfflineFrbSession;
        });
        when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => events.stream);
        when(
          () => mockApi.crateApiConversationsListConversations(
            limit: any(named: 'limit'),
            beforeMs: any(named: 'beforeMs'),
          ),
        ).thenAnswer(
          (_) async => <frb_chat.ConversationSummaryDto>[sampleOfflineFrbConversation()],
        );
        when(() => mockApi.crateApiSystemOnAppLifecycleChanged(state: any(named: 'state')))
            .thenAnswer((_) async {});
        when(() => mockApi.crateApiSystemOnNetworkChanged(status: any(named: 'status')))
            .thenAnswer((_) async {});
        when(mockApi.crateApiSystemShutdownCoreSdk).thenAnswer((_) async {});

        // Act
        final app = await bootstrapWidget(
          options: BootstrapOptions(
            sdkFactory: createBootstrapSdkFactory(api: mockApi),
            storagePathsOverride: testDesktopPaths,
            connectivityStream: connectivity.stream,
          ),
        );
        await tester.pumpWidget(app);
        await tester.pumpAndSettle();

        // Assert: strict order, stays on ConversationListPage offline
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
        final mockApi = MockRustLibApi();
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
            storagePathsOverride: testDesktopPaths,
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
        final mockApi = MockRustLibApi();
        final events = StreamController<frb_events.CoreEventEnvelope>.broadcast();
        final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
        addTearDown(events.close);
        addTearDown(connectivity.close);

        final fakeStorage = InMemoryKeyValueSecretStorage(initialToken: 'rt-stored-mobile-1');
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
          return sampleOfflineFrbSession;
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
            storagePathsOverride: testAndroidPaths,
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
  });
}
