import 'dart:async';

import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/group_inspector_media_section.dart';
import 'package:chat_client/widgets/chat/media_image_bubble.dart';
import 'package:chat_client/widgets/chat/media_lightbox_page.dart';
import 'package:chat_client/widgets/chat/message_composer_bar.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';

class _MockExtendedMediaSdk extends MockChatCoreSdk implements ChatMediaExtendedSdk {}

class _AnyLocaleMaterialLocalizationsDelegate
    extends LocalizationsDelegate<MaterialLocalizations> {
  const _AnyLocaleMaterialLocalizationsDelegate();

  @override
  bool isSupported(Locale locale) => true;

  @override
  Future<MaterialLocalizations> load(Locale locale) =>
      DefaultMaterialLocalizations.load(const Locale('en', 'US'));

  @override
  bool shouldReload(_AnyLocaleMaterialLocalizationsDelegate old) => false;
}

Widget _withViLocale(Widget child) => Builder(
      builder: (context) => Localizations.override(
        context: context,
        locale: const Locale('vi'),
        delegates: const <LocalizationsDelegate<dynamic>>[
          _AnyLocaleMaterialLocalizationsDelegate(),
        ],
        child: child,
      ),
    );

class _RecordingMediaPickerBridge extends MediaPickerBridge {
  _RecordingMediaPickerBridge({this.visualResult});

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

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  group('Media Validation & L10nMediaMessages (Functional Core)', () {
    test('should reject > 25 MiB files and dangerous executable/web extensions', () {
      // Arrange
      const validImage = PickedMediaFile(
        path: '/cache/media_staging/holiday.jpg',
        fileName: 'holiday.jpg',
        mimeType: 'image/jpeg',
        sizeBytes: 1024 * 1024,
        isStaging: true,
      );
      const oversized = PickedMediaFile(
        path: '/cache/media_staging/video.mp4',
        fileName: 'video.mp4',
        mimeType: 'video/mp4',
        sizeBytes: kMaxMediaAttachmentBytes + 1,
      );

      // Act & Assert
      expect(validateAttachmentCandidate(validImage).isValid, isTrue);
      expect(validateAttachmentCandidate(oversized).issue, AttachmentValidationIssue.tooLarge);
      for (final ext in kForbiddenAttachmentExtensions) {
        final candidate = PickedMediaFile(
          path: '/tmp/payload$ext',
          fileName: 'payload$ext',
          mimeType: 'application/octet-stream',
          sizeBytes: 512,
        );
        expect(
          validateAttachmentCandidate(candidate).issue,
          AttachmentValidationIssue.forbiddenExtension,
          reason: 'Expected $ext to be blocked',
        );
      }
      expect(extractCleanFileName(r'C:\Users\Alice\Private\secret_doc.pdf'), 'secret_doc.pdf');
      expect(
        L10nMediaMessages.resolve(L10nMediaMessages.stagingOriginalQuality),
        'Gửi ảnh gốc (không nén)',
      );
      expect(
        L10nMediaMessages.resolve(
          L10nMediaMessages.stagingOriginalQuality,
          locale: L10nKeys.localeEn,
        ),
        'Send original quality (uncompressed)',
      );
    });
  });

  group('MediaPickerBridge MethodChannel Wire Contract', () {
    const pickerChannel = MethodChannel(kMediaPickerChannelName);
    const actionsChannel = MethodChannel(kMediaActionsChannelName);
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

    tearDown(() {
      messenger.setMockMethodCallHandler(pickerChannel, null);
      messenger.setMockMethodCallHandler(actionsChannel, null);
    });

    test('should speak frozen wire contract and map platform errors', () async {
      // Arrange
      final calls = <MethodCall>[];
      messenger.setMockMethodCallHandler(pickerChannel, (call) async {
        calls.add(call);
        if (call.method == 'pickVisualMedia') {
          return <String, Object?>{
            'path': '/cache/media_staging/pic.jpg',
            'fileName': 'pic.jpg',
            'mimeType': 'image/jpeg',
            'sizeBytes': 4096,
            'isStaging': true,
          };
        }
        if (call.method == 'capturePhoto') {
          throw PlatformException(code: 'UNAVAILABLE', message: 'No camera on desktop');
        }
        if (call.method == 'pickDocument') {
          throw PlatformException(code: 'PAYLOAD_TOO_LARGE', message: 'Exceeds 25MB');
        }
        if (call.method == 'cleanupStagingFile') {
          return true;
        }
        return null;
      });
      messenger.setMockMethodCallHandler(actionsChannel, (call) async {
        calls.add(call);
        if (call.method == 'saveAsFile') return 'Downloads/pic.jpg';
        return true;
      });
      final bridge = MediaPickerBridge();

      // Act
      final picked = await bridge.pickVisualMedia();
      final cleaned = await bridge.cleanupStagingFile('/cache/media_staging/pic.jpg');
      final saved = await bridge.saveAsFile(
        sourcePath: '/cache/pic.jpg',
        suggestedFileName: '/nested/pic.jpg',
        mimeType: 'image/jpeg',
      );
      final shared = await bridge.shareFile(path: '/cache/pic.jpg', mimeType: 'image/jpeg');
      final opened = await bridge.openWithSystemApp(path: '/cache/pic.jpg', mimeType: 'image/jpeg');

      // Assert
      expect(picked?.cleanFileName, 'pic.jpg');
      expect(picked?.isStaging, isTrue);
      expect(cleaned, isTrue);
      expect(saved, 'Downloads/pic.jpg');
      expect(shared, isTrue);
      expect(opened, isTrue);
      expect(
        bridge.capturePhoto,
        throwsA(
          isA<MediaPickerException>().having(
            (e) => e.code,
            'code',
            MediaPickerErrorCode.unavailable,
          ),
        ),
      );
      expect(
        bridge.pickDocument,
        throwsA(
          isA<MediaPickerException>().having(
            (e) => e.code,
            'code',
            MediaPickerErrorCode.payloadTooLarge,
          ),
        ),
      );
      expect(calls.any((c) => c.method == 'saveAsFile'), isTrue);
    });
  });

  group('ChatRoomController Media Extensions', () {
    late _MockExtendedMediaSdk sdk;
    late StreamController<CoreEvent> events;

    setUpAll(() {
      registerFallbackValue(PageDirection.before);
    });

    setUp(() {
      sdk = _MockExtendedMediaSdk();
      events = StreamController<CoreEvent>.broadcast();
      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(
        () => sdk.getMessagesPage(
          conversationId: any(named: 'conversationId'),
          direction: any(named: 'direction'),
          limit: any(named: 'limit'),
          anchorRowId: any(named: 'anchorRowId'),
        ),
      ).thenAnswer((_) async => const <MessageDto>[]);
      when(
        () => sdk.markConversationRead(
          conversationId: any(named: 'conversationId'),
          seqId: any(named: 'seqId'),
        ),
      ).thenAnswer((_) async {});
    });

    tearDown(() async {
      await events.close();
    });

    test(
      'should use sendMediaFileWithOptions, deduplicate thumbnail load, and cancel transfer',
      () async {
        // Arrange
        const args = ChatRoomArgs(conversationId: 'c1');
        final thumbCompleter = Completer<String>();
        when(
          () => sdk.sendMediaFileWithOptions(
            conversationId: 'c1',
            localFilePath: '/staging/a.jpg',
            caption: 'Ảnh biển',
            preserveOriginalQuality: true,
          ),
        ).thenAnswer(
          (_) async => const MessageDto(
            localRowId: 10,
            conversationId: 'c1',
            senderId: 'u1',
            msgType: MessageTypeDto.media,
            mediaId: 'm-1',
            bodyText: 'Ảnh biển',
            sendStatus: 'SENDING',
            createdAtMs: 1000,
          ),
        );
        when(() => sdk.downloadMediaThumbnail('m-1')).thenAnswer((_) => thumbCompleter.future);
        when(() => sdk.cancelMediaTransfer('m-1')).thenAnswer((_) async => true);

        final container = ProviderContainer(
          overrides: <Override>[chatCoreSdkProvider.overrideWithValue(sdk)],
        );
        addTearDown(container.dispose);
        final sub = container.listen(chatRoomProvider(args), (_, __) {});
        addTearDown(sub.close);
        final notifier = container.read(chatRoomProvider(args).notifier);
        await Future<void>.delayed(Duration.zero);

        // Act
        await notifier.sendMediaFile(
          '/staging/a.jpg',
          caption: 'Ảnh biển',
          preserveOriginalQuality: true,
        );
        final f1 = notifier.loadMediaThumbnail('m-1');
        final f2 = notifier.loadMediaThumbnail('m-1');
        thumbCompleter.complete('/cache/thumb_m1.jpg');
        await Future.wait(<Future<String?>>[f1, f2]);

        events.add(
          const MediaTransferProgressEvent(
            mediaId: 'm-1',
            transferredBytes: 50,
            totalBytes: 100,
            state: MediaTransferStateDto.inProgress,
          ),
        );
        await Future<void>.delayed(Duration.zero);
        final canceled = await notifier.cancelMediaTransfer('m-1');

        // Assert
        verify(() => sdk.downloadMediaThumbnail('m-1')).called(1);
        expect(canceled, isTrue);
        final state = container.read(chatRoomProvider(args));
        expect(state.thumbnailPaths['m-1'], '/cache/thumb_m1.jpg');
        expect(state.mediaProgress.containsKey('m-1'), isFalse);
        expect(state.messages.length, 1);
      },
    );
  });

  group('M1 Widgets: Staging Tray, Image Bubble, Lightbox & Inspector', () {
    testWidgets(
      'ComposerAttachmentTray + MessageComposerBar blocks >25 MiB, shows E2EE M1 note, and enables Send on valid file',
      (tester) async {
        // Arrange
        final textController = TextEditingController();
        addTearDown(textController.dispose);
        var removed = false;
        var sentCount = 0;

        const invalidFile = PickedMediaFile(
          path: '/var/mobile/secret/huge.exe',
          fileName: 'huge.exe',
          mimeType: 'application/octet-stream',
          sizeBytes: kMaxMediaAttachmentBytes + 100,
          isStaging: true,
        );
        final invalidValidation = validateAttachmentCandidate(invalidFile);

        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: _withViLocale(
              Scaffold(
                body: MessageComposerBar(
                  controller: textController,
                  enabled: true,
                  hasPendingAttachment: true,
                  canSendPendingAttachment: invalidValidation.isValid,
                  onAttachMedia: () {},
                  onSendText: () => sentCount++,
                  attachmentTray: ComposerAttachmentTray(
                    attachment: invalidFile,
                    validation: invalidValidation,
                    preserveOriginalQuality: false,
                    e2eeEnabled: true,
                    onPreserveOriginalChanged: (_) {},
                    onRemove: () => removed = true,
                  ),
                ),
              ),
            ),
          ),
        );

        // Assert invalid state blocks send & never leaks system path
        expect(find.text('huge.exe'), findsOneWidget);
        expect(find.textContaining('/var/mobile/secret'), findsNothing);
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.errorTooLarge)),
          findsOneWidget,
        );
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.stagingE2eeM1Note)),
          findsOneWidget,
        );
        final disabledSendBtn = tester.widget<IconButton>(
          find.ancestor(of: find.byIcon(Icons.send), matching: find.byType(IconButton)),
        );
        expect(disabledSendBtn.onPressed, isNull);

        await tester.tap(find.byIcon(Icons.close));
        expect(removed, isTrue);

        // Act: valid image enables send even with empty caption
        const validImg = PickedMediaFile(
          path: '/staging/pic.png',
          fileName: 'pic.png',
          mimeType: 'image/png',
          sizeBytes: 2048,
          isStaging: true,
        );
        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: _withViLocale(
              Scaffold(
                body: MessageComposerBar(
                  controller: textController,
                  enabled: true,
                  hasPendingAttachment: true,
                  canSendPendingAttachment: true,
                  onAttachMedia: () {},
                  onSendText: () => sentCount++,
                  attachmentTray: ComposerAttachmentTray(
                    attachment: validImg,
                    validation: AttachmentValidationResult.valid,
                    preserveOriginalQuality: false,
                    e2eeEnabled: false,
                    onPreserveOriginalChanged: (_) {},
                    onRemove: () {},
                  ),
                ),
              ),
            ),
          ),
        );
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.stagingOriginalQuality)),
          findsOneWidget,
        );
        await tester.tap(find.byIcon(Icons.send));
        expect(sentCount, 1);
      },
    );

    testWidgets(
      'MediaImageBubble preserves 0-CLS AspectRatio, renders transfer % + cancel, and errorMediaExpired',
      (tester) async {
        // Arrange
        var thumbRequests = 0;
        var canceled = false;
        const meta = MediaMetadataDto(
          mediaId: 'img-1',
          fileName: 'photo.jpg',
          mimeType: 'image/jpeg',
          sizeBytes: 12000,
          width: 4000,
          height: 1000,
          hasThumbnail: true,
        );

        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: Scaffold(
              body: MediaImageBubble(
                media: meta,
                isExpired: false,
                isFailed: false,
                onTap: () {},
                onRequestThumbnail: () => thumbRequests++,
              ),
            ),
          ),
        );
        await tester.pump();

        // Assert clamped aspectRatio (4.0 -> 2.0) & single thumbnail request
        final aspect = tester.widget<AspectRatio>(find.byType(AspectRatio));
        expect(aspect.aspectRatio, 2.0);
        expect(thumbRequests, 1);

        // Act: transferring state with 50% + cancel button
        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: Scaffold(
              body: MediaImageBubble(
                media: meta,
                isExpired: false,
                isFailed: false,
                transferProgress: const MediaTransferProgressEvent(
                  mediaId: 'img-1',
                  transferredBytes: 500,
                  totalBytes: 1000,
                  state: MediaTransferStateDto.inProgress,
                ),
                onTap: () {},
                onCancelTransfer: () => canceled = true,
              ),
            ),
          ),
        );
        expect(find.text('50%'), findsOneWidget);
        await tester.tap(find.byIcon(Icons.close));
        expect(canceled, isTrue);

        // Act: expired state
        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: _withViLocale(
              Scaffold(
                body: MediaImageBubble(
                  media: meta,
                  isExpired: true,
                  isFailed: false,
                  onTap: () {},
                ),
              ),
            ),
          ),
        );
        expect(find.text(L10nKeys.resolve(L10nKeys.errorMediaExpired)), findsOneWidget);
      },
    );

    testWidgets('MediaLightboxPage never leaks filesystem path and wires Save/Share/Open actions', (
      tester,
    ) async {
      // Arrange
      final bridge = _RecordingMediaPickerBridge();
      const secretPath = '/var/mobile/Containers/Data/Application/UUID/cache/sunset.jpg';

      await tester.pumpWidget(
        ProviderScope(
          child: MaterialApp(
            theme: AppTheme.light(),
            home: _withViLocale(
              MediaLightboxPage(
                localFilePath: secretPath,
                fileName: secretPath,
                mimeType: 'image/jpeg',
                bridge: bridge,
              ),
            ),
          ),
        ),
      );

      // Assert zero system path disclosure
      expect(find.text('sunset.jpg'), findsOneWidget);
      expect(find.textContaining('/var/mobile'), findsNothing);
      expect(find.byType(InteractiveViewer), findsOneWidget);

      // Act
      await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.actionSave)));
      await tester.pumpAndSettle();
      await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.actionShare)));
      await tester.pumpAndSettle();
      await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.actionOpenExternal)));
      await tester.pumpAndSettle();

      // Assert
      expect(bridge.lastSavedSource, secretPath);
      expect(bridge.lastSharedPath, secretPath);
      expect(bridge.lastOpenedPath, secretPath);
    });

    testWidgets(
      'GroupInspectorMediaSection renders 5 MIME icons and triggers onTapMedia + ChatRoomPage staging cleanup',
      (tester) async {
        // Arrange
        MessageDto? tapped;
        const pdfMsg = MessageDto(
          localRowId: 1,
          conversationId: 'c1',
          senderId: 'u1',
          msgType: MessageTypeDto.media,
          mediaId: 'm-pdf',
          media: MediaMetadataDto(
            mediaId: 'm-pdf',
            fileName: 'contract.pdf',
            mimeType: 'application/pdf',
            sizeBytes: 10240,
          ),
          sendStatus: 'SENT',
          createdAtMs: 1000,
        );
        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: Scaffold(
              body: GroupInspectorMediaSection(
                mediaItems: const <MessageDto>[pdfMsg],
                onTapMedia: (m) => tapped = m,
              ),
            ),
          ),
        );

        expect(find.byIcon(Icons.picture_as_pdf_outlined), findsOneWidget);
        await tester.tap(find.text('contract.pdf'));
        expect(tapped?.mediaId, 'm-pdf');

        // Verify ChatRoomPage stages attachment, sends caption, and cleans staging file
        final sdk = _MockExtendedMediaSdk();
        final events = StreamController<CoreEvent>.broadcast();
        addTearDown(events.close);
        when(() => sdk.events).thenAnswer((_) => events.stream);
        when(
          () =>
              sdk.getMessagesPage(conversationId: 'c1', direction: PageDirection.before, limit: 50),
        ).thenAnswer((_) async => const <MessageDto>[]);
        when(
          () => sdk.sendMediaFileWithOptions(
            conversationId: 'c1',
            localFilePath: '/cache/media_staging/beach.jpg',
            caption: 'Biển xanh',
            preserveOriginalQuality: false,
          ),
        ).thenAnswer(
          (_) async => const MessageDto(
            localRowId: 99,
            conversationId: 'c1',
            senderId: 'u1',
            msgType: MessageTypeDto.media,
            mediaId: 'm-beach',
            bodyText: 'Biển xanh',
            sendStatus: 'SENT',
            createdAtMs: 2000,
          ),
        );
        final bridge = _RecordingMediaPickerBridge(
          visualResult: const PickedMediaFile(
            path: '/cache/media_staging/beach.jpg',
            fileName: 'beach.jpg',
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
            child: MaterialApp(home: _withViLocale(const ChatRoomPage(conversationId: 'c1'))),
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byIcon(Icons.attach_file));
        await tester.pumpAndSettle();
        await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.pickerVisualMedia)));
        await tester.pumpAndSettle();

        expect(find.text('beach.jpg'), findsOneWidget);
        await tester.enterText(find.byType(TextField), 'Biển xanh');
        await tester.pump();
        await tester.tap(find.byIcon(Icons.send));
        await tester.pumpAndSettle();

        expect(bridge.cleanedPaths, contains('/cache/media_staging/beach.jpg'));
        verify(
          () => sdk.sendMediaFileWithOptions(
            conversationId: 'c1',
            localFilePath: '/cache/media_staging/beach.jpg',
            caption: 'Biển xanh',
            preserveOriginalQuality: false,
          ),
        ).called(1);
      },
    );
  });
}
