import 'dart:async';

import 'package:chat_client/features/settings/settings_controller.dart';
import 'package:chat_client/pages/auth/device_management_page.dart';
import 'package:chat_client/pages/auth/login_page.dart';
import 'package:chat_client/pages/auth/password_pages.dart';
import 'package:chat_client/pages/auth/register_page.dart';
import 'package:chat_client/pages/chat/fts_search_page.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/settings/settings_section_card.dart';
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
    when(() => sdk.getAuthConfig()).thenAnswer(
      (_) async => const AuthConfigDto(
        allowPublicSignup: true,
        maxAttachmentBytes: 26214400,
        maxTextBytes: 16384,
      ),
    );
  });

  tearDown(() async {
    await eventsController.close();
  });

  group('Auth UX & Password Visibility', () {
    testWidgets('should keep LoginPage labels and toggle password visibility', (tester) async {
      // Arrange
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(theme: AppTheme.light(), home: const LoginPage()),
        ),
      );
      await tester.pumpAndSettle();

      // Assert preserved labels
      expect(find.text('Đăng nhập'), findsWidgets);
      expect(find.widgetWithText(FilledButton, 'Đăng nhập'), findsOneWidget);
      expect(find.text('Quên mật khẩu?'), findsOneWidget);
      expect(find.text('Đăng ký tài khoản'), findsOneWidget);
      expect(find.byIcon(Icons.visibility), findsOneWidget);

      // Act
      await tester.tap(find.byIcon(Icons.visibility));
      await tester.pump();

      // Assert
      expect(find.byIcon(Icons.visibility_off), findsOneWidget);
    });

    testWidgets('should toggle password visibility on RegisterPage', (tester) async {
      // Arrange
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(theme: AppTheme.light(), home: const RegisterPage()),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byIcon(Icons.visibility), findsOneWidget);

      // Act
      await tester.ensureVisible(find.byIcon(Icons.visibility));
      await tester.tap(find.byIcon(Icons.visibility));
      await tester.pump();

      // Assert
      expect(find.byIcon(Icons.visibility_off), findsOneWidget);
      expect(find.text('Tạo tài khoản'), findsOneWidget);
    });

    testWidgets('should toggle password visibility on ResetPasswordPage', (tester) async {
      // Arrange
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(theme: AppTheme.light(), home: const ResetPasswordPage()),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byIcon(Icons.visibility), findsOneWidget);

      // Act
      await tester.tap(find.byIcon(Icons.visibility));
      await tester.pump();

      // Assert
      expect(find.byIcon(Icons.visibility_off), findsOneWidget);
    });

    testWidgets('should toggle both password fields on ChangePasswordPage', (tester) async {
      // Arrange
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(theme: AppTheme.light(), home: const ChangePasswordPage()),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byIcon(Icons.visibility), findsNWidgets(2));

      // Act
      await tester.tap(find.byIcon(Icons.visibility).first);
      await tester.pump();

      // Assert
      expect(find.byIcon(Icons.visibility_off), findsOneWidget);
      expect(find.byIcon(Icons.visibility), findsOneWidget);

      // Act
      await tester.tap(find.byIcon(Icons.visibility).first);
      await tester.pump();

      // Assert
      expect(find.byIcon(Icons.visibility_off), findsNWidgets(2));
    });
  });

  group('DeviceManagementPage Refresh UX', () {
    testWidgets('should preserve existing devices and show LinearProgressIndicator during refresh',
        (tester) async {
      // Arrange
      const initialDevices = <DeviceDto>[
        DeviceDto(
          deviceId: 'dev-1',
          deviceName: 'Windows Workstation',
          platform: ClientPlatform.windows,
          appVersion: '0.4.0',
          lastSeenAtMs: 1000,
          isCurrent: true,
        ),
        DeviceDto(
          deviceId: 'dev-2',
          deviceName: 'Pixel 9 Pro',
          platform: ClientPlatform.android,
          appVersion: '0.4.0',
          lastSeenAtMs: 900,
          isCurrent: false,
        ),
      ];
      final refreshCompleter = Completer<List<DeviceDto>>();
      var calls = 0;
      when(() => sdk.listDevices()).thenAnswer((_) {
        calls += 1;
        if (calls == 1) return Future<List<DeviceDto>>.value(initialDevices);
        return refreshCompleter.future;
      });

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(theme: AppTheme.light(), home: const DeviceManagementPage()),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Windows Workstation'), findsOneWidget);
      expect(find.text('Pixel 9 Pro'), findsOneWidget);
      expect(find.byType(LinearProgressIndicator), findsNothing);

      // Act: trigger refresh while keeping response pending
      await tester.tap(find.byIcon(Icons.refresh));
      await tester.pump();

      // Assert: existing list stays visible with top progress bar (no blank flash)
      expect(find.byType(LinearProgressIndicator), findsOneWidget);
      expect(find.text('Windows Workstation'), findsOneWidget);
      expect(find.text('Pixel 9 Pro'), findsOneWidget);

      // Act: complete refresh
      refreshCompleter.complete(initialDevices);
      await tester.pumpAndSettle();

      // Assert: progress indicator disappears cleanly
      expect(find.byType(LinearProgressIndicator), findsNothing);
      expect(find.text('Windows Workstation'), findsOneWidget);
    });
  });

  group('SettingsPage Sections & Embedded Mode', () {
    testWidgets('should group into SettingsSectionCard and hide contacts entry when embedded',
        (tester) async {
      // Arrange & Act: embeddedMode = true
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: const SettingsPage(embeddedMode: true),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert
      expect(find.byType(SettingsSectionCard), findsNWidgets(4));
      expect(find.text('Giao diện & Thông báo'), findsOneWidget);
      expect(find.text('Tài khoản & Bảo mật'), findsOneWidget);
      expect(find.text('Mạng & Chẩn đoán'), findsOneWidget);
      expect(find.text('Phiên & Tài khoản'), findsOneWidget);
      expect(find.text('Hồ sơ, Danh bạ & Chặn'), findsNothing);

      // Arrange & Act: embeddedMode = false
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: const SettingsPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert
      expect(find.byType(SettingsSectionCard), findsNWidgets(4));
      expect(find.text('Hồ sơ, Danh bạ & Chặn'), findsOneWidget);
    });
  });

  group('FtsSearchPage UX', () {
    testWidgets('should show unified title and clear query button when text is non-empty',
        (tester) async {
      // Arrange
      when(
        () => sdk.searchMessagesFts(
          query: any(named: 'query'),
          conversationId: any(named: 'conversationId'),
          limit: any(named: 'limit'),
          offset: any(named: 'offset'),
        ),
      ).thenAnswer((_) async => const <FtsSearchHitDto>[]);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(theme: AppTheme.light(), home: const FtsSearchPage()),
        ),
      );
      await tester.pumpAndSettle();

      // Assert initial state
      expect(find.text('Tìm kiếm tin nhắn'), findsOneWidget);
      expect(find.byIcon(Icons.close), findsNothing);

      // Act: enter query text
      await tester.enterText(find.byType(TextField), 'xin chao');
      await tester.pump();

      // Assert clear button appears
      final clearButton = find.descendant(
        of: find.byType(TextField),
        matching: find.byIcon(Icons.close),
      );
      expect(clearButton, findsOneWidget);

      // Act: tap clear button
      await tester.tap(clearButton);
      await tester.pumpAndSettle();

      // Assert query cleared and clear button hidden again
      final field = tester.widget<TextField>(find.byType(TextField));
      expect(field.controller?.text, isEmpty);
      expect(clearButton, findsNothing);
    });
  });

  group('Wave 5 Notice Banners on Auth & Settings', () {
    testWidgets('should render AppNoticeBanner for login error and invite-only signup',
        (tester) async {
      // Arrange
      when(
        () => sdk.authLogin(
          identifier: any(named: 'identifier'),
          password: any(named: 'password'),
        ),
      ).thenThrow(
        const CoreError(
          code: CoreErrorCode.unauthenticated,
          isRetryable: false,
          userHintKey: L10nKeys.errorUnauthenticated,
        ),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(theme: AppTheme.light(), home: const LoginPage()),
        ),
      );
      await tester.pumpAndSettle();

      // Act: submit invalid login credentials
      await tester.enterText(find.byType(TextFormField).at(0), 'alice');
      await tester.enterText(find.byType(TextFormField).at(1), 'wrong-password');
      await tester.tap(find.widgetWithText(FilledButton, 'Đăng nhập'));
      await tester.pumpAndSettle();

      // Assert
      expect(find.byType(AppNoticeBanner), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.errorUnauthenticated)), findsOneWidget);

      // Arrange: invite-only signup banner on RegisterPage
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
          child: MaterialApp(theme: AppTheme.light(), home: const RegisterPage()),
        ),
      );
      await tester.pumpAndSettle();

      // Assert
      expect(find.byType(AppNoticeBanner), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.errorSignupDisabled)), findsOneWidget);
    });

    testWidgets('should render AppNoticeBanner on SettingsPage when Linux keyring is missing',
        (tester) async {
      // Arrange & Act
      await tester.pumpWidget(
        ProviderScope(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(sdk),
            linuxKeyringMissingProvider.overrideWithValue(true),
          ],
          child: MaterialApp(theme: AppTheme.light(), home: const SettingsPage()),
        ),
      );
      await tester.pumpAndSettle();

      // Assert
      expect(find.byType(AppNoticeBanner), findsOneWidget);
      expect(
        find.textContaining('Không phát hiện Linux Keyring / Secret Service daemon'),
        findsOneWidget,
      );
    });
  });
}
