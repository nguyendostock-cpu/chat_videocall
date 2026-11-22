import 'dart:async';

import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/pages/auth/device_management_page.dart';
import 'package:chat_client/pages/auth/register_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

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

  group('AuthController', () {
    test('should update authConfig when getAuthConfig returns invite-only mode', () async {
      // Arrange
      when(() => sdk.getAuthConfig()).thenAnswer(
        (_) async => const AuthConfigDto(
          allowPublicSignup: false,
          maxAttachmentBytes: 26214400,
          maxTextBytes: 16384,
        ),
      );
      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      // Act
      await container.read(authControllerProvider.notifier).loadAuthConfig();

      // Assert
      final state = container.read(authControllerProvider);
      expect(state.authConfig?.allowPublicSignup, isFalse);
      verify(() => sdk.getAuthConfig()).called(1);
    });

    test('should clear session and expose hint key when ForceLoggedOutEvent arrives', () async {
      // Arrange
      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u1', username: 'alice', displayName: 'Alice'),
        deviceId: 'd1',
      );
      when(() => sdk.authLogin(identifier: 'alice', password: 'password123'))
          .thenAnswer((_) async => session);
      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      container.listen(coreEventsProvider, (_, __) {});
      await container
          .read(authControllerProvider.notifier)
          .login(identifier: 'alice', password: 'password123');
      expect(container.read(authSessionProvider), isNotNull);

      // Act
      eventsController.add(
        const ForceLoggedOutEvent(
          code: CoreErrorCode.sessionRevoked,
          userHintKey: L10nKeys.errorSessionRevoked,
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      final state = container.read(authControllerProvider);
      expect(state.session, isNull);
      expect(state.forceLogoutBannerKey, L10nKeys.errorSessionRevoked);
    });

    test('should clear session when revoking current device', () async {
      // Arrange
      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u1', username: 'alice', displayName: 'Alice'),
        deviceId: 'dev-current',
      );
      const currentDevice = DeviceDto(
        deviceId: 'dev-current',
        deviceName: 'Windows Desktop',
        platform: ClientPlatform.windows,
        appVersion: '0.1.0',
        lastSeenAtMs: 1000,
        isCurrent: true,
      );
      when(() => sdk.authLogin(identifier: 'alice', password: 'password123'))
          .thenAnswer((_) async => session);
      when(() => sdk.listDevices()).thenAnswer((_) async => <DeviceDto>[currentDevice]);
      when(() => sdk.revokeDevice('dev-current')).thenAnswer((_) async {});

      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      await container
          .read(authControllerProvider.notifier)
          .login(identifier: 'alice', password: 'password123');
      await container.read(deviceManagementProvider.future);

      // Act
      final ok =
          await container.read(deviceManagementProvider.notifier).revokeDevice(currentDevice);

      // Assert
      expect(ok, isTrue);
      expect(container.read(authSessionProvider), isNull);
      verify(() => sdk.revokeDevice('dev-current')).called(1);
    });
  });

  group('Auth Widgets', () {
    testWidgets('should require invite code when allowPublicSignup is false', (tester) async {
      // Arrange
      when(() => sdk.getAuthConfig()).thenAnswer(
        (_) async => const AuthConfigDto(
          allowPublicSignup: false,
          maxAttachmentBytes: 26214400,
          maxTextBytes: 16384,
        ),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: const MaterialApp(home: RegisterPage()),
        ),
      );
      await tester.pumpAndSettle();

      // Act
      await tester.enterText(find.byType(TextFormField).at(0), 'alice');
      await tester.enterText(find.byType(TextFormField).at(1), 'alice@example.com');
      await tester.enterText(find.byType(TextFormField).at(2), 'Alice');
      await tester.enterText(find.byType(TextFormField).at(3), 'strongpassword123');
      await tester.tap(find.text('Tạo tài khoản'));
      await tester.pump();

      // Assert
      expect(find.text(L10nKeys.resolve(L10nKeys.errorSignupDisabled)), findsOneWidget);
      expect(find.text('Máy chủ yêu cầu mã mời hợp lệ để đăng ký.'), findsOneWidget);
      verifyNever(
        () => sdk.authRegister(
          username: any(named: 'username'),
          email: any(named: 'email'),
          password: any(named: 'password'),
          displayName: any(named: 'displayName'),
          inviteCode: any(named: 'inviteCode'),
        ),
      );
    });

    testWidgets('should show self-revoke warning dialog for current device', (tester) async {
      // Arrange
      const currentDevice = DeviceDto(
        deviceId: 'dev-1',
        deviceName: 'My Linux Laptop',
        platform: ClientPlatform.linux,
        appVersion: '0.1.0',
        lastSeenAtMs: 1000,
        isCurrent: true,
      );
      when(() => sdk.listDevices()).thenAnswer((_) async => <DeviceDto>[currentDevice]);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: const MaterialApp(home: DeviceManagementPage()),
        ),
      );
      await tester.pumpAndSettle();

      // Act
      await tester.tap(find.text('Thu hồi'));
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('Cảnh báo tự thu hồi thiết bị'), findsOneWidget);
      expect(find.text('Thu hồi & Đăng xuất'), findsOneWidget);
    });
  });
}
