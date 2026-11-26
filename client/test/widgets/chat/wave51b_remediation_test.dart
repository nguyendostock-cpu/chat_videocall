import 'dart:async';

import 'package:chat_client/app/bootstrap.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/entities/storage/storage_management_gateway.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/chat/group_details_page.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/group_inspector_media_section.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:chat_client/widgets/chat/media_image_bubble.dart';
import 'package:chat_client/widgets/chat/media_lightbox_page.dart';
import 'package:chat_client/widgets/chat/message_composer_bar.dart';
import 'package:chat_client/widgets/chat/message_media_attachment_card.dart';
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';
import '../../support/frb_sdk_fixtures.dart';

final RegExp _vietnameseDiacriticsPattern = RegExp(r'[\u00C0-\u024F\u1E00-\u1EFF]');

class _MockExtendedMediaSdk extends MockChatCoreSdk implements ChatMediaExtendedSdk {}

class _MockStorageBackupGateway extends Mock implements StorageBackupGateway {}

class _MockStorageManagementGateway extends Mock implements StorageManagementGateway {}

class _RecordingMediaBridge extends MediaPickerBridge {
  _RecordingMediaBridge({this.visualResult});

  final PickedMediaFile? visualResult;
  final List<String> cleanedPaths = <String>[];
  String? lastSavedSource;
  String? lastSharedPath;
  String? lastOpenedPath;

  @override
  Future<PickedMediaFile?> pickVisualMedia({
    int maxBytes = kMaxMediaAttachmentBytes,
    bool allowVideo = true,
  }) async =>
      visualResult;

  @override
  Future<bool> cleanupStagingFile(String path) async {
    cleanedPaths.add(path);
    return true;
  }

  @override
  Future<String?> saveAsFile({
    required String sourcePath,
    required String suggestedFileName,
    String? mimeType,
  }) async {
    lastSavedSource = sourcePath;
    return suggestedFileName;
  }

  @override
  Future<bool> shareFile({required String path, String? mimeType, String? title}) async {
    lastSharedPath = path;
    return true;
  }

  @override
  Future<bool> openWithSystemApp({required String path, String? mimeType}) async {
    lastOpenedPath = path;
    return true;
  }
}

void _expectNoVietnameseText(WidgetTester tester) {
  for (final widget in tester.widgetList<Text>(find.byType(Text))) {
    final value = widget.data ?? '';
    expect(
      _vietnameseDiacriticsPattern.hasMatch(value),
      isFalse,
      reason: 'Unexpected Vietnamese text rendered under Locale("en"): "$value"',
    );
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() {
    registerFallbackValue(PageDirection.before);
    registerFrbFallbackValues();
  });

  group('Cluster 1 (HRK-W51B-04): Bilingual Locale("en") M1 Widgets & StorageSecurityPage', () {
    test('L10nKeys.resolve delegates M1 keys to L10nMediaMessages for VI and EN', () {
      expect(
        L10nKeys.resolve(L10nMediaMessages.pickerTitle, locale: L10nKeys.localeEn),
        'Attach media',
      );
      expect(
        L10nKeys.resolve(L10nMediaMessages.errorBlockedExecutable, locale: L10nKeys.localeEn),
        'Executable file format is blocked for security reasons.',
      );
      expect(
        L10nKeys.resolve(L10nMediaMessages.errorPickerAlreadyActive, locale: L10nKeys.localeVi),
        contains('đang mở'),
      );
      expect(
        L10nKeys.resolve(L10nMediaMessages.inspectorSectionTitle, locale: L10nKeys.localeEn),
        'Recent media & files',
      );
    });

    testWidgets('renders M1 widgets in English with zero stuck Vietnamese under Locale("en")', (
      tester,
    ) async {
      // Arrange
      final textCtrl = TextEditingController();
      addTearDown(textCtrl.dispose);
      final bridge = _RecordingMediaBridge();

      const validImage = PickedMediaFile(
        path: '/staging/holiday.jpg',
        fileName: 'holiday.jpg',
        mimeType: 'image/jpeg',
        sizeBytes: 2048,
        isStaging: true,
      );
      const imgMeta = MediaMetadataDto(
        mediaId: 'img-en',
        fileName: 'holiday.jpg',
        mimeType: 'image/jpeg',
        sizeBytes: 4096,
        width: 800,
        height: 600,
      );
      const pdfMsg = MessageDto(
        localRowId: 1,
        conversationId: 'c-en',
        senderId: 'u1',
        msgType: MessageTypeDto.media,
        mediaId: 'doc-en',
        media: MediaMetadataDto(
          mediaId: 'doc-en',
          fileName: '550e8400-e29b-41d4-a716-446655440000',
          mimeType: 'application/pdf',
          sizeBytes: 10240,
        ),
        sendStatus: 'SENT',
        createdAtMs: 1700000100000,
      );

      // Act: ComposerAttachmentTray + MessageComposerBar + MediaImageBubble + Card + Inspector
      await tester.pumpWidget(
        ProviderScope(
          child: MaterialApp(
            locale: const Locale('en'),
            theme: AppTheme.light(),
            home: Scaffold(
              body: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    MessageComposerBar(
                      controller: textCtrl,
                      enabled: true,
                      hasPendingAttachment: true,
                      canSendPendingAttachment: true,
                      onAttachMedia: () {},
                      onSendText: () {},
                      attachmentTray: ComposerAttachmentTray(
                        attachment: validImage,
                        validation: AttachmentValidationResult.valid,
                        preserveOriginalQuality: false,
                        e2eeEnabled: true,
                        onPreserveOriginalChanged: (_) {},
                        onRemove: () {},
                      ),
                    ),
                    MediaImageBubble(
                      media: imgMeta,
                      isExpired: false,
                      isFailed: true,
                      onTap: () {},
                    ),
                    MediaImageBubble(
                      media: imgMeta,
                      isExpired: true,
                      isFailed: false,
                      onTap: () {},
                    ),
                    MessageMediaAttachmentCard(
                      message: pdfMsg,
                      isMine: false,
                      isMediaExpired: false,
                      textColor: Colors.black,
                      localFilePath: '/cache/doc.pdf',
                      onTap: () {},
                    ),
                    const GroupInspectorMediaSection(mediaItems: <MessageDto>[]),
                    GroupInspectorMediaSection(
                      mediaItems: const <MessageDto>[pdfMsg],
                      onTapMedia: (_) {},
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('Send original quality (uncompressed)'), findsOneWidget);
      expect(
        find.text('E2EE room: binary files will be end-to-end encrypted in M3'),
        findsOneWidget,
      );
      expect(find.text('Could not load image'), findsOneWidget);
      expect(find.text('Retry'), findsOneWidget);
      expect(find.text('Media file has expired on the server.'), findsOneWidget);
      expect(find.text('Attachment'), findsNWidgets(2));
      expect(find.textContaining('Downloaded'), findsOneWidget);
      expect(find.text('Recent media & files'), findsNWidgets(2));
      expect(find.text('No photos or files yet.'), findsOneWidget);
      expect(find.textContaining('Document'), findsOneWidget);
      expect(find.byTooltip('Attach media'), findsOneWidget);
      expect(find.byTooltip('Remove attachment'), findsOneWidget);
      _expectNoVietnameseText(tester);

      // Act: MediaLightboxPage under Locale('en')
      await tester.pumpWidget(
        ProviderScope(
          child: MaterialApp(
            locale: const Locale('en'),
            theme: AppTheme.light(),
            home: MediaLightboxPage(
              localFilePath: '/cache/sunset.jpg',
              fileName: '',
              mimeType: 'image/jpeg',
              bridge: bridge,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('Attachment'), findsOneWidget);
      expect(find.text('Save'), findsOneWidget);
      expect(find.text('Share'), findsOneWidget);
      expect(find.text('Open externally'), findsOneWidget);
      _expectNoVietnameseText(tester);
    });

    testWidgets('StorageSecurityPage follows Locale("en") automatically with zero Vietnamese', (
      tester,
    ) async {
      // Arrange
      final backupGateway = _MockStorageBackupGateway();
      when(backupGateway.getEncryptedDbStatus).thenAnswer((_) async => const EncryptedDbState());
      when(backupGateway.getStorageHealth)
          .thenAnswer((_) async => const StorageHealthState(freeBytes: 500 * 1024 * 1024));

      // Act: mount StorageSecurityPage() without explicit locale argument
      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[storageBackupGatewayProvider.overrideWithValue(backupGateway)],
          child: MaterialApp(
            locale: const Locale('en'),
            theme: AppTheme.light(),
            home: const StorageSecurityPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert
      expect(
        find.text(L10nKeys.resolve(L10nKeys.storageSecurityTitle, locale: L10nKeys.localeEn)),
        findsOneWidget,
      );
      expect(
        find.text(
          L10nKeys.resolve(L10nStorageMessages.cleanupSecurityCardTitle, locale: L10nKeys.localeEn),
        ),
        findsOneWidget,
      );
      expect(
        find.text(L10nKeys.resolve(L10nKeys.storageDbEncryptAction, locale: L10nKeys.localeEn)),
        findsOneWidget,
      );
      expect(
        find.text(L10nKeys.resolve(L10nKeys.lanTransferTitle, locale: L10nKeys.localeEn)),
        findsOneWidget,
      );
      expect(
        find.text(
          L10nKeys.resolve(L10nStorageMessages.lanTransferCardSubtitle, locale: L10nKeys.localeEn),
        ),
        findsOneWidget,
      );
      _expectNoVietnameseText(tester);
    });
  });

  group('Cluster 2 (HRK-W51B-04): Desktop Inspector & Mobile GroupDetailsPage onTapMedia', () {
    late MockChatCoreSdk sdk;
    late StreamController<CoreEvent> events;

    setUp(() {
      sdk = MockChatCoreSdk();
      events = StreamController<CoreEvent>.broadcast();
      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(
        () => sdk.markConversationRead(
          conversationId: any(named: 'conversationId'),
          seqId: any(named: 'seqId'),
        ),
      ).thenAnswer((_) async {});
      when(() => sdk.getConversationDetails('g-media')).thenAnswer(
        (_) async => const ConversationDetailDto(
          summary: ConversationSummaryDto(
            id: 'g-media',
            isGroup: true,
            title: 'Media Team',
            unreadCount: 0,
            myRole: MemberRoleDto.owner,
          ),
          members: <ConversationMemberDto>[
            ConversationMemberDto(
              userId: 'u-me',
              username: 'me',
              displayName: 'Me',
              role: MemberRoleDto.owner,
            ),
          ],
        ),
      );
    });

    tearDown(() async {
      await events.close();
    });

    testWidgets('GroupInspectorPanel opens MediaLightboxPage for cached image and downloads file', (
      tester,
    ) async {
      // Arrange
      tester.view.physicalSize = const Size(1280, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      const cachedImgMsg = MessageDto(
        localRowId: 1,
        conversationId: 'g-media',
        senderId: 'u-me',
        msgType: MessageTypeDto.media,
        mediaId: 'm-img',
        media: MediaMetadataDto(
          mediaId: 'm-img',
          fileName: 'team_photo.jpg',
          mimeType: 'image/jpeg',
          sizeBytes: 8192,
        ),
        sendStatus: 'SENT',
        createdAtMs: 1700000100000,
      );
      const pdfMsg = MessageDto(
        localRowId: 2,
        conversationId: 'g-media',
        senderId: 'u-me',
        msgType: MessageTypeDto.media,
        mediaId: 'm-pdf',
        media: MediaMetadataDto(
          mediaId: 'm-pdf',
          fileName: 'spec.pdf',
          mimeType: 'application/pdf',
          sizeBytes: 16384,
        ),
        sendStatus: 'SENT',
        createdAtMs: 1700000200000,
      );
      when(
        () => sdk.getMessagesPage(
          conversationId: 'g-media',
          direction: any(named: 'direction'),
          limit: any(named: 'limit'),
          anchorRowId: any(named: 'anchorRowId'),
        ),
      ).thenAnswer((_) async => const <MessageDto>[cachedImgMsg, pdfMsg]);
      when(() => sdk.downloadMediaFile('m-pdf')).thenAnswer((_) async => '/cache/spec.pdf');

      final bridge = _RecordingMediaBridge();
      final container = ProviderContainer(
        overrides: <Override>[
          chatCoreSdkProvider.overrideWithValue(sdk),
          mediaPickerBridgeProvider.overrideWithValue(bridge),
          initialAuthSessionProvider.overrideWithValue(
            const AuthSessionDto(
              user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Me'),
              deviceId: 'dev-1',
            ),
          ),
        ],
      );
      addTearDown(container.dispose);

      const roomArgs = ChatRoomArgs(conversationId: 'g-media');
      final sub = container.listen(chatRoomProvider(roomArgs), (_, __) {});
      addTearDown(sub.close);

      await tester.pumpWidget(
        UncontrolledProviderScope(
          container: container,
          child: MaterialApp(
            locale: const Locale('en'),
            theme: AppTheme.light(),
            home: Scaffold(
              body: GroupInspectorPanel(
                conversationId: 'g-media',
                recentMediaMessages: const <MessageDto>[cachedImgMsg, pdfMsg],
                onClose: () {},
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Populate downloadedMediaPaths for m-img via core event stream
      events.add(
        const MediaTransferProgressEvent(
          mediaId: 'm-img',
          transferredBytes: 8192,
          totalBytes: 8192,
          state: MediaTransferStateDto.completed,
          localPath: '/cache/team_photo.jpg',
        ),
      );
      await tester.pump();

      // Act 1: tap cached image -> opens MediaLightboxPage without re-downloading
      await tester.ensureVisible(find.text('team_photo.jpg'));
      await tester.tap(find.text('team_photo.jpg'));
      await tester.pumpAndSettle();

      expect(find.byType(MediaLightboxPage), findsOneWidget);
      verifyNever(() => sdk.downloadMediaFile('m-img'));
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(bridge.lastSavedSource, '/cache/team_photo.jpg');

      // Pop back to inspector
      Navigator.of(tester.element(find.byType(MediaLightboxPage))).pop();
      await tester.pumpAndSettle();

      // Act 2: tap uncached PDF -> downloads via SDK & shows file actions
      await tester.ensureVisible(find.text('spec.pdf'));
      await tester.tap(find.text('spec.pdf'));
      await tester.pumpAndSettle();

      verify(() => sdk.downloadMediaFile('m-pdf')).called(1);
      expect(find.text('Open externally'), findsOneWidget);
    });

    testWidgets('GroupDetailsPage at Mobile < 720px shows & taps GroupInspectorMediaSection', (
      tester,
    ) async {
      // Arrange
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      const activeImg = MessageDto(
        localRowId: 10,
        conversationId: 'g-media',
        senderId: 'u-me',
        msgType: MessageTypeDto.media,
        mediaId: 'm-mobile',
        media: MediaMetadataDto(
          mediaId: 'm-mobile',
          fileName: 'mobile_trip.jpg',
          mimeType: 'image/jpeg',
          sizeBytes: 12000,
        ),
        sendStatus: 'SENT',
        createdAtMs: 1700000100000,
      );
      const revokedImg = MessageDto(
        localRowId: 11,
        conversationId: 'g-media',
        senderId: 'u-me',
        msgType: MessageTypeDto.media,
        mediaId: 'm-revoked',
        media: MediaMetadataDto(
          mediaId: 'm-revoked',
          fileName: 'deleted_pic.jpg',
          mimeType: 'image/jpeg',
          sizeBytes: 5000,
        ),
        sendStatus: 'SENT',
        createdAtMs: 1700000200000,
        revokedAtMs: 1700000300000,
      );
      when(
        () => sdk.getMessagesPage(
          conversationId: 'g-media',
          direction: any(named: 'direction'),
          limit: any(named: 'limit'),
          anchorRowId: any(named: 'anchorRowId'),
        ),
      ).thenAnswer((_) async => const <MessageDto>[activeImg, revokedImg]);
      when(() => sdk.downloadMediaFile('m-mobile')).thenAnswer((_) async => '/cache/trip.jpg');

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[
            chatCoreSdkProvider.overrideWithValue(sdk),
            mediaPickerBridgeProvider.overrideWithValue(_RecordingMediaBridge()),
          ],
          child: MaterialApp(
            locale: const Locale('en'),
            theme: AppTheme.light(),
            home: const GroupDetailsPage(conversationId: 'g-media'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert active media shown, revoked excluded
      expect(find.byType(GroupInspectorMediaSection), findsOneWidget);
      expect(find.text('mobile_trip.jpg'), findsOneWidget);
      expect(find.text('deleted_pic.jpg'), findsNothing);

      // Act: tap media item -> downloads & opens MediaLightboxPage
      await tester.ensureVisible(find.text('mobile_trip.jpg'));
      await tester.tap(find.text('mobile_trip.jpg'));
      await tester.pumpAndSettle();

      verify(() => sdk.downloadMediaFile('m-mobile')).called(1);
      expect(find.byType(MediaLightboxPage), findsOneWidget);
    });
  });

  group('Cluster 3 (MED-W51B-02): Upload failure preserves caption/tray & locks attach/remove', () {
    testWidgets(
      'locks attach/+ and tray while uploading, preserves caption on failure, clears on retry',
      (tester) async {
        // Arrange
        final sdk = _MockExtendedMediaSdk();
        final events = StreamController<CoreEvent>.broadcast();
        addTearDown(events.close);
        when(() => sdk.events).thenAnswer((_) => events.stream);
        when(
          () => sdk.getMessagesPage(
            conversationId: 'c-retry',
            direction: PageDirection.before,
            limit: 50,
          ),
        ).thenAnswer((_) async => const <MessageDto>[]);
        when(
          () => sdk.markConversationRead(
            conversationId: any(named: 'conversationId'),
            seqId: any(named: 'seqId'),
          ),
        ).thenAnswer((_) async {});

        final firstAttempt = Completer<MessageDto>();
        var attempt = 0;
        when(
          () => sdk.sendMediaFileWithOptions(
            conversationId: 'c-retry',
            localFilePath: '/cache/media_staging/retry_pic.jpg',
            caption: 'Important caption',
            preserveOriginalQuality: false,
          ),
        ).thenAnswer((_) {
          attempt++;
          if (attempt == 1) return firstAttempt.future;
          return Future<MessageDto>.value(
            const MessageDto(
              localRowId: 55,
              conversationId: 'c-retry',
              senderId: 'u-me',
              msgType: MessageTypeDto.media,
              mediaId: 'm-ok',
              bodyText: 'Important caption',
              sendStatus: 'SENT',
              createdAtMs: 5000,
            ),
          );
        });

        final bridge = _RecordingMediaBridge(
          visualResult: const PickedMediaFile(
            path: '/cache/media_staging/retry_pic.jpg',
            fileName: 'retry_pic.jpg',
            mimeType: 'image/jpeg',
            sizeBytes: 4096,
            isStaging: true,
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[
              chatCoreSdkProvider.overrideWithValue(sdk),
              mediaPickerBridgeProvider.overrideWithValue(bridge),
            ],
            child: MaterialApp(
              locale: const Locale('en'),
              theme: AppTheme.light(),
              home: const ChatRoomPage(conversationId: 'c-retry'),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Stage attachment & type caption
        await tester.tap(find.byIcon(Icons.attach_file));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Photos & Videos'));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField), 'Important caption');
        await tester.pump();

        // Act 1: Tap Send -> in-flight upload locks attach (+), tray remove, quality switch & send
        await tester.tap(find.byIcon(Icons.send));
        await tester.pump();

        final attachBtnInFlight = tester.widget<IconButton>(
          find.ancestor(of: find.byIcon(Icons.attach_file), matching: find.byType(IconButton)),
        );
        final removeBtnInFlight = tester.widget<IconButton>(
          find.ancestor(of: find.byIcon(Icons.close), matching: find.byType(IconButton)),
        );
        final sendBtnInFlight = tester.widget<IconButton>(
          find.ancestor(of: find.byIcon(Icons.send), matching: find.byType(IconButton)),
        );
        expect(attachBtnInFlight.onPressed, isNull);
        expect(removeBtnInFlight.onPressed, isNull);
        expect(sendBtnInFlight.onPressed, isNull);
        expect(find.byType(ComposerAttachmentTray), findsOneWidget);
        expect(
          tester.widget<TextField>(find.byType(TextField)).controller?.text,
          'Important caption',
        );

        // Act 2: Upload fails -> caption + tray preserved, cleanupStagingFile NOT called
        firstAttempt.completeError(
          const CoreError(
            code: CoreErrorCode.serviceUnavailable,
            isRetryable: true,
            userHintKey: L10nKeys.errorServiceUnavailable,
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(ComposerAttachmentTray), findsOneWidget);
        expect(find.text('retry_pic.jpg'), findsOneWidget);
        expect(
          tester.widget<TextField>(find.byType(TextField)).controller?.text,
          'Important caption',
        );
        expect(bridge.cleanedPaths, isEmpty);

        // Controls unlocked for 1-tap retry
        final attachBtnAfterFail = tester.widget<IconButton>(
          find.ancestor(of: find.byIcon(Icons.attach_file), matching: find.byType(IconButton)),
        );
        expect(attachBtnAfterFail.onPressed, isNotNull);

        // Act 3: 1-tap retry succeeds -> clears caption, removes tray, cleans staging file
        await tester.tap(find.byIcon(Icons.send));
        await tester.pumpAndSettle();

        expect(find.byType(ComposerAttachmentTray), findsNothing);
        expect(tester.widget<TextField>(find.byType(TextField)).controller?.text, isEmpty);
        expect(bridge.cleanedPaths, contains('/cache/media_staging/retry_pic.jpg'));
      },
    );
  });

  group('Cluster 4 (BLK-W51B-03, MED-W51B-03, HRK-W51B-03): Paths, Blocklist & Staging Init', () {
    test('resolveAppStoragePaths keeps chat_videocall suffix idempotent across Android/Windows',
        () async {
      // Arrange & Act
      final androidAlreadySuffixed = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.android,
        environmentOverride: const <String, String>{},
        tempDirPathOverride: '/tmp',
        androidFilesDirResolver: () async => '/data/user/0/com.chat/files/chat_videocall/',
        ensureDirectoriesExist: false,
      );
      final androidPlain = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.android,
        environmentOverride: const <String, String>{},
        tempDirPathOverride: '/tmp',
        androidFilesDirResolver: () async => '/data/user/0/com.chat/files',
        ensureDirectoriesExist: false,
      );
      final windowsAlreadySuffixed = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.windows,
        environmentOverride: const <String, String>{
          'LOCALAPPDATA': r'C:\Users\Dev\AppData\Local\chat_videocall\',
        },
        tempDirPathOverride: r'C:\Temp',
        ensureDirectoriesExist: false,
      );

      // Assert
      expect(androidAlreadySuffixed.dbDirPath, '/data/user/0/com.chat/files/chat_videocall/db');
      expect(
        androidAlreadySuffixed.mediaCacheDirPath,
        '/data/user/0/com.chat/files/chat_videocall/media_cache',
      );
      expect(androidPlain.dbDirPath, '/data/user/0/com.chat/files/chat_videocall/db');
      expect(windowsAlreadySuffixed.dbDirPath, r'C:\Users\Dev\AppData\Local\chat_videocall\db');
    });

    test('kForbiddenAttachmentExtensions blocks full Desktop executable blocklist & maps codes',
        () async {
      // Arrange
      const requiredBlocked = <String>[
        '.bat',
        '.ps1',
        '.vbs',
        '.lnk',
        '.desktop',
        '.command',
        '.com',
        '.psm1',
        '.vbe',
        '.jse',
        '.wsf',
        '.wsh',
        '.hta',
        '.msp',
        '.scr',
        '.pif',
        '.url',
        '.scf',
        '.reg',
        '.cpl',
        '.msc',
        '.jar',
        '.py',
        '.terminal',
        '.pkg',
        '.dmg',
        '.app',
        '.appimage',
        '.run',
        '.bin',
      ];
      for (final ext in requiredBlocked) {
        final result = validateAttachmentCandidate(
          PickedMediaFile(
            path: '/tmp/drop$ext',
            fileName: 'drop$ext',
            mimeType: 'application/octet-stream',
            sizeBytes: 256,
          ),
        );
        expect(
          result.issue,
          AttachmentValidationIssue.forbiddenExtension,
          reason: 'Expected $ext to be blocked by kForbiddenAttachmentExtensions',
        );
      }

      // Wire mapping for BLOCKED_EXECUTABLE_TYPE and ALREADY_ACTIVE
      const channel = MethodChannel(kMediaPickerChannelName);
      final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
      messenger.setMockMethodCallHandler(channel, (call) async {
        if (call.method == 'pickDocument') {
          throw PlatformException(code: 'BLOCKED_EXECUTABLE_TYPE', message: 'Blocked');
        }
        if (call.method == 'pickVisualMedia') {
          throw PlatformException(code: 'ALREADY_ACTIVE', message: 'Picker busy');
        }
        return null;
      });
      final bridge = MediaPickerBridge();

      await expectLater(
        bridge.pickDocument(),
        throwsA(
          isA<MediaPickerException>()
              .having((e) => e.code, 'code', MediaPickerErrorCode.blockedExecutableType)
              .having((e) => e.messageKey, 'messageKey', L10nMediaMessages.errorBlockedExecutable),
        ),
      );
      await expectLater(
        bridge.pickVisualMedia(),
        throwsA(
          isA<MediaPickerException>()
              .having((e) => e.code, 'code', MediaPickerErrorCode.alreadyActive)
              .having(
                (e) => e.messageKey,
                'messageKey',
                L10nMediaMessages.errorPickerAlreadyActive,
              ),
        ),
      );
    });

    testWidgets(
      'bootstrapWidget registers media_staging on real gateway and skips Fallback',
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

        final realGateway = _MockStorageManagementGateway();
        when(
          () => realGateway.inspectStorageBreakdown(
            hostAvailableBytes: any(named: 'hostAvailableBytes'),
            stagingDirPath: '/cache/media_staging',
          ),
        ).thenAnswer(
          (_) async => const StorageBreakdown(
            availableBytes: 500 * 1024 * 1024,
            probeSource: 'HOST_NATIVE',
            alertLevel: StorageAlertLevel.none,
            sqliteDbBytes: 1024,
            sqliteWalBytes: 0,
            sqliteShmBytes: 0,
            sqliteKeymetaBytes: 0,
            sqliteReclaimableBytes: 0,
            imagesBytes: 0,
            videosBytes: 0,
            audioBytes: 0,
            documentsBytes: 0,
            thumbnailsBytes: 0,
            orphansAndTempBytes: 0,
            recoverableUnder14dBytes: 0,
            localOnlyOver14dBytes: 0,
            totalAppBytes: 1024,
            mediaCacheQuotaBytes: 500 * 1024 * 1024,
            cleanupMode: StorageCleanupMode.askBeforeFree,
            perConversation: <ConversationStorageUsage>[],
          ),
        );

        // Act 1: Real gateway receives stagingDirPath during bootstrap
        final app = await bootstrapWidget(
          options: BootstrapOptions(
            sdkFactory: createBootstrapSdkFactory(api: mockApi),
            storagePathsOverride: testDesktopPaths,
            connectivityStream: connectivity.stream,
            storageManagementGatewayOverride: realGateway,
            mediaStagingDirResolver: () async => '/cache/media_staging',
          ),
        );
        await tester.pumpWidget(app);
        await tester.pumpAndSettle();

        verify(
          () => realGateway.inspectStorageBreakdown(stagingDirPath: '/cache/media_staging'),
        ).called(1);

        // Act 2: FallbackStorageManagementGateway early-returns cleanly without throwing
        await tester.pumpWidget(const SizedBox.shrink());
        final fallbackApp = await bootstrapWidget(
          options: BootstrapOptions(
            sdkFactory: createBootstrapSdkFactory(api: mockApi),
            storagePathsOverride: testDesktopPaths,
            connectivityStream: connectivity.stream,
            storageManagementGatewayOverride: const FallbackStorageManagementGateway(),
            mediaStagingDirResolver: () async => '/cache/media_staging',
          ),
        );
        await tester.pumpWidget(fallbackApp);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      },
    );
  });
}
