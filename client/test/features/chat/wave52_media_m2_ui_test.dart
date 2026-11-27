import 'dart:async';

import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/contacts/edit_profile_dialog.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/group_details_dialogs.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';

class _MockExtendedMediaSdk extends MockChatCoreSdk implements ChatMediaExtendedSdk {}

class _FakeM2MediaPickerBridge extends MediaPickerBridge {
  _FakeM2MediaPickerBridge({this.clipboardImage, this.visualMediaResult});

  final StreamController<DesktopDropEvent> _testDrops =
      StreamController<DesktopDropEvent>.broadcast();
  PickedMediaFile? clipboardImage;
  PickedMediaFile? visualMediaResult;
  bool? lastAllowVideo;
  int? lastMaxBytes;
  final List<String> cleanedPaths = <String>[];

  @override
  Stream<DesktopDropEvent> get dropEvents => _testDrops.stream;

  void emitDrop(DesktopDropEvent event) => _testDrops.add(event);

  @override
  Future<PickedMediaFile?> pickVisualMedia({
    int maxBytes = kMaxMediaAttachmentBytes,
    bool allowVideo = true,
  }) async {
    lastMaxBytes = maxBytes;
    lastAllowVideo = allowVideo;
    return visualMediaResult;
  }

  @override
  Future<PickedMediaFile?> readClipboardImage({
    int maxBytes = kMaxMediaAttachmentBytes,
  }) async =>
      clipboardImage;

  @override
  Future<bool> cleanupStagingFile(String path) async {
    cleanedPaths.add(path);
    return true;
  }

  @override
  void dispose() {
    unawaited(_testDrops.close());
    super.dispose();
  }
}

class _AnyLocaleMaterialLocalizationsDelegate extends LocalizationsDelegate<MaterialLocalizations> {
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

final RegExp _viDiacritics = RegExp(r'[\u00C0-\u024F\u1E00-\u1EFF]');

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() {
    registerFallbackValue(PageDirection.before);
  });

  group('Wave 5.2 MediaPickerBridge DnD Wire Contract & Avatar Validation', () {
    test('should parse onDragEntered, onDragExited, and onFilesDropped on media_picker channel',
        () async {
      // Arrange
      final bridge = MediaPickerBridge();
      addTearDown(bridge.dispose);
      final received = <DesktopDropEvent>[];
      final sub = bridge.dropEvents.listen(received.add);
      addTearDown(sub.cancel);
      const codec = StandardMethodCodec();
      final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

      // Act
      await messenger.handlePlatformMessage(
        kMediaPickerChannelName,
        codec.encodeMethodCall(const MethodCall('onDragEntered')),
        (_) {},
      );
      await messenger.handlePlatformMessage(
        kMediaPickerChannelName,
        codec.encodeMethodCall(
          const MethodCall('onFilesDropped', <Object?>[
            <String, Object?>{
              'path': '/tmp/photo.png',
              'fileName': 'photo.png',
              'mimeType': 'image/png',
              'sizeBytes': 2048,
              'isStaging': false,
            },
            <String, Object?>{'path': ''},
          ]),
        ),
        (_) {},
      );
      await messenger.handlePlatformMessage(
        kMediaPickerChannelName,
        codec.encodeMethodCall(const MethodCall('onDragExited')),
        (_) {},
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(received.length, 3);
      expect(received[0].type, DesktopDropEventType.dragEntered);
      expect(received[1].type, DesktopDropEventType.filesDropped);
      expect(received[1].files.length, 1);
      expect(received[1].files.first.cleanFileName, 'photo.png');
      expect(received[2].type, DesktopDropEventType.dragExited);
    });

    test('validateAvatarCandidate enforces <= 5 MiB JPEG/PNG/WebP and rejects GIF/video/exec', () {
      // Arrange
      const validJpg = PickedMediaFile(
        path: '/tmp/avatar.jpg',
        fileName: 'avatar.jpg',
        mimeType: 'image/jpeg',
        sizeBytes: 1024 * 1024,
      );
      const validWebp = PickedMediaFile(
        path: '/tmp/avatar.webp',
        fileName: 'avatar.webp',
        mimeType: 'image/webp',
        sizeBytes: 512 * 1024,
      );
      const tooLarge = PickedMediaFile(
        path: '/tmp/big.png',
        fileName: 'big.png',
        mimeType: 'image/png',
        sizeBytes: kMaxAvatarBytes + 1,
      );
      const gifFile = PickedMediaFile(
        path: '/tmp/anim.gif',
        fileName: 'anim.gif',
        mimeType: 'image/gif',
        sizeBytes: 1000,
      );
      const videoFile = PickedMediaFile(
        path: '/tmp/clip.mp4',
        fileName: 'clip.mp4',
        mimeType: 'video/mp4',
        sizeBytes: 1000,
      );
      const execFile = PickedMediaFile(
        path: '/tmp/malware.exe',
        fileName: 'malware.exe',
        mimeType: 'application/octet-stream',
        sizeBytes: 1000,
      );

      // Act & Assert
      expect(validateAvatarCandidate(validJpg).isValid, isTrue);
      expect(validateAvatarCandidate(validWebp).isValid, isTrue);
      expect(validateAvatarCandidate(tooLarge).messageKey, L10nMediaMessages.avatarErrorTooLarge);
      expect(validateAvatarCandidate(gifFile).messageKey, L10nMediaMessages.avatarErrorFormat);
      expect(validateAvatarCandidate(videoFile).messageKey, L10nMediaMessages.avatarErrorFormat);
      expect(
        validateAvatarCandidate(execFile).messageKey,
        L10nMediaMessages.errorForbiddenExtension,
      );
    });
  });

  group('Wave 5.2 ChatRoomPage DnD Overlay, Multi-5 Staging Tray & Clipboard Paste', () {
    late _MockExtendedMediaSdk sdk;
    late StreamController<CoreEvent> events;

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

    testWidgets(
      'shows tonal DnD overlay (0 BackdropFilter), caps drop at 5 files with SnackBar, removes item, and sends sequentially',
      (tester) async {
        // Arrange
        final bridge = _FakeM2MediaPickerBridge();
        final sentPaths = <String>[];
        final sentCaptions = <String?>[];
        final sentOriginalFlags = <bool>[];
        var nextRow = 1;
        when(
          () => sdk.sendMediaFileWithOptions(
            conversationId: 'c-dnd',
            localFilePath: any(named: 'localFilePath'),
            caption: any(named: 'caption'),
            preserveOriginalQuality: any(named: 'preserveOriginalQuality'),
          ),
        ).thenAnswer((invocation) async {
          final path = invocation.namedArguments[#localFilePath] as String;
          sentPaths.add(path);
          sentCaptions.add(invocation.namedArguments[#caption] as String?);
          sentOriginalFlags.add(invocation.namedArguments[#preserveOriginalQuality] as bool);
          return MessageDto(
            localRowId: nextRow++,
            conversationId: 'c-dnd',
            senderId: 'u1',
            msgType: MessageTypeDto.media,
            mediaId: 'm-$nextRow',
            sendStatus: 'SENDING',
            createdAtMs: 1000 + nextRow,
          );
        });

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[
              chatCoreSdkProvider.overrideWithValue(sdk),
              mediaPickerBridgeProvider.overrideWithValue(bridge),
            ],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: _withViLocale(const ChatRoomPage(conversationId: 'c-dnd')),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Act 1: drag enters -> tonal overlay visible with 0 BackdropFilter
        bridge.emitDrop(const DesktopDropEvent(type: DesktopDropEventType.dragEntered));
        await tester.pump();
        await tester.pump();
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.dndOverlayTitle)),
          findsOneWidget,
        );
        expect(find.byType(BackdropFilter), findsNothing);

        // Act 2: drop 6 files -> keep first 5, clean 6th staging, show bilingual warning SnackBar
        final sixFiles = List<PickedMediaFile>.generate(
          6,
          (i) => PickedMediaFile(
            path: '/staging/pic_$i.png',
            fileName: 'pic_$i.png',
            mimeType: 'image/png',
            sizeBytes: 1024 * (i + 1),
            isStaging: true,
          ),
        );
        bridge.emitDrop(DesktopDropEvent(type: DesktopDropEventType.filesDropped, files: sixFiles));
        await tester.pumpAndSettle();

        // Assert
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.dndOverlayTitle)),
          findsNothing,
        );
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.multiDropLimitNotice)),
          findsOneWidget,
        );
        expect(find.textContaining('5/5 tệp'), findsOneWidget);
        expect(find.text('pic_0.png'), findsOneWidget);
        expect(find.text('pic_4.png'), findsOneWidget);
        expect(find.text('pic_5.png'), findsNothing);
        expect(bridge.cleanedPaths, contains('/staging/pic_5.png'));

        // Act 3: remove first item (x) -> cleans staging & drops count to 4/5
        await tester.tap(find.byIcon(Icons.close).first);
        await tester.pumpAndSettle();
        expect(bridge.cleanedPaths, contains('/staging/pic_0.png'));
        expect(find.textContaining('4/5 tệp'), findsOneWidget);
        await tester.pump(const Duration(seconds: 5));
        await tester.pumpAndSettle();

        // Act 4: toggle original quality, type caption, send sequentially
        await tester.tap(find.byType(Switch));
        await tester.pump();
        await tester.enterText(find.byType(TextField), 'Album du lịch');
        await tester.pump();
        await tester.tap(find.byIcon(Icons.send));
        await tester.pumpAndSettle();

        // Assert sequential send (4 items), caption attached to first only, all staging cleaned
        expect(sentPaths, <String>[
          '/staging/pic_1.png',
          '/staging/pic_2.png',
          '/staging/pic_3.png',
          '/staging/pic_4.png',
        ]);
        expect(sentCaptions, <String?>['Album du lịch', null, null, null]);
        expect(sentOriginalFlags, <bool>[true, true, true, true]);
        expect(find.byType(ComposerAttachmentTray), findsNothing);
        expect(
          bridge.cleanedPaths,
          containsAll(<String>[
            '/staging/pic_1.png',
            '/staging/pic_2.png',
            '/staging/pic_3.png',
            '/staging/pic_4.png',
          ]),
        );
      },
    );

    testWidgets(
      'Ctrl+V stages clipboard image when present, and pastes plain text when clipboard has no image',
      (tester) async {
        // Arrange
        final bridge = _FakeM2MediaPickerBridge(
          clipboardImage: const PickedMediaFile(
            path: '/staging/clipboard_1.png',
            fileName: 'clipboard_1.png',
            mimeType: 'image/png',
            sizeBytes: 4096,
            isStaging: true,
          ),
        );
        final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
        messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
          if (call.method == 'Clipboard.getData') {
            return <String, Object?>{'text': 'hello pasted text'};
          }
          return null;
        });
        addTearDown(() => messenger.setMockMethodCallHandler(SystemChannels.platform, null));

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[
              chatCoreSdkProvider.overrideWithValue(sdk),
              mediaPickerBridgeProvider.overrideWithValue(bridge),
            ],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const ChatRoomPage(conversationId: 'c-paste'),
            ),
          ),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.byType(TextField));
        await tester.pump();

        // Act 1: Ctrl+V with clipboard image -> stages image, keeps text empty
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();

        expect(find.text('clipboard_1.png'), findsOneWidget);
        expect(tester.widget<TextField>(find.byType(TextField)).controller?.text, isEmpty);

        // Act 2: clipboard has no image -> Ctrl+V pastes plain text normally into TextField
        bridge.clipboardImage = null;
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();

        expect(
          tester.widget<TextField>(find.byType(TextField)).controller?.text,
          'hello pasted text',
        );
      },
    );
  });

  group('Wave 5.2 Avatar Picker in EditProfileDialog & UpdateGroupDialog', () {
    testWidgets(
      'EditProfileDialog replaces raw path TextField with AppAvatar(36), validates format/size, and preserves return record',
      (tester) async {
        // Arrange
        final bridge = _FakeM2MediaPickerBridge();
        PickedMediaFile? nextPicked = const PickedMediaFile(
          path: '/staging/bad.gif',
          fileName: 'bad.gif',
          mimeType: 'image/gif',
          sizeBytes: 2048,
          isStaging: true,
        );
        ({String? displayName, String? avatarPath})? dialogResult;

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[mediaPickerBridgeProvider.overrideWithValue(bridge)],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: _withViLocale(
                Builder(
                  builder: (context) => Scaffold(
                    body: FilledButton(
                      onPressed: () async {
                        dialogResult =
                            await showDialog<({String? displayName, String? avatarPath})>(
                          context: context,
                          builder: (_) => _withViLocale(
                            EditProfileDialog(
                              initialDisplayName: 'Alice',
                              pickAvatarOverride: () async => nextPicked,
                            ),
                          ),
                        );
                      },
                      child: const Text('Open'),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );

        await tester.tap(find.text('Open'));
        await tester.pumpAndSettle();

        // Assert: AppAvatar(radius: 36), single TextField (display name only), 0 raw path input
        final avatar = tester.widget<AppAvatar>(find.byType(AppAvatar));
        expect(avatar.radius, 36);
        expect(find.byType(TextField), findsOneWidget);

        // Act 1: pick rejected .gif -> shows error & cleans up staging
        await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.avatarChoosePhoto)));
        await tester.pumpAndSettle();
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.avatarErrorFormat)),
          findsOneWidget,
        );
        expect(bridge.cleanedPaths, contains('/staging/bad.gif'));

        // Act 2: pick valid PNG, then remove -> cleans up staging
        nextPicked = const PickedMediaFile(
          path: '/staging/ok_avatar.png',
          fileName: 'ok_avatar.png',
          mimeType: 'image/png',
          sizeBytes: 4096,
          isStaging: true,
        );
        await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.avatarChoosePhoto)));
        await tester.pumpAndSettle();
        await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.avatarRemovePhoto)));
        await tester.pumpAndSettle();
        expect(bridge.cleanedPaths, contains('/staging/ok_avatar.png'));

        // Act 3: pick valid WebP & save -> returns exact backward-compatible record
        nextPicked = const PickedMediaFile(
          path: '/staging/final_avatar.webp',
          fileName: 'final_avatar.webp',
          mimeType: 'image/webp',
          sizeBytes: 8192,
        );
        await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.avatarChoosePhoto)));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField), 'Alice Nguyen');
        await tester.tap(find.text(L10nMediaMessages.resolve(L10nMediaMessages.dialogSave)));
        await tester.pumpAndSettle();

        expect(dialogResult?.displayName, 'Alice Nguyen');
        expect(dialogResult?.avatarPath, '/staging/final_avatar.webp');
      },
    );

    testWidgets(
      'UpdateGroupDialog uses MediaPickerBridge(maxBytes: 5 MiB, allowVideo: false) and renders clean English under Locale("en")',
      (tester) async {
        // Arrange
        final bridge = _FakeM2MediaPickerBridge(
          visualMediaResult: const PickedMediaFile(
            path: '/tmp/group_logo.jpg',
            fileName: 'group_logo.jpg',
            mimeType: 'image/jpeg',
            sizeBytes: 12000,
          ),
        );
        ({String? title, String? avatarPath})? dialogResult;

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[mediaPickerBridgeProvider.overrideWithValue(bridge)],
            child: MaterialApp(
              locale: const Locale('en'),
              theme: AppTheme.light(),
              home: Builder(
                builder: (context) => Scaffold(
                  body: FilledButton(
                    onPressed: () async {
                      dialogResult = await showDialog<({String? title, String? avatarPath})>(
                        context: context,
                        builder: (_) => const UpdateGroupDialog(initialTitle: 'Core Team'),
                      );
                    },
                    child: const Text('Open Group'),
                  ),
                ),
              ),
            ),
          ),
        );

        await tester.tap(find.text('Open Group'));
        await tester.pumpAndSettle();

        // Assert bilingual EN with zero stuck Vietnamese
        for (final t in tester.widgetList<Text>(find.byType(Text))) {
          expect(_viDiacritics.hasMatch(t.data ?? ''), isFalse, reason: 'Unexpected VI: ${t.data}');
        }
        expect(find.byType(TextField), findsOneWidget);
        expect(tester.widget<AppAvatar>(find.byType(AppAvatar)).radius, 36);

        // Act
        await tester.tap(
          find.text(
            L10nMediaMessages.resolve(
              L10nMediaMessages.avatarChoosePhoto,
              locale: L10nKeys.localeEn,
            ),
          ),
        );
        await tester.pumpAndSettle();
        await tester.tap(
          find.text(
            L10nMediaMessages.resolve(L10nMediaMessages.dialogSave, locale: L10nKeys.localeEn),
          ),
        );
        await tester.pumpAndSettle();

        // Assert
        expect(bridge.lastMaxBytes, kMaxAvatarBytes);
        expect(bridge.lastAllowVideo, isFalse);
        expect(dialogResult?.title, 'Core Team');
        expect(dialogResult?.avatarPath, '/tmp/group_logo.jpg');
      },
    );
  });

  group('Wave 5.2 Round 1 Fixes: Cancel Ghost Bubble, FAILED_RETRYABLE, Room-Switch Batch', () {
    late _MockExtendedMediaSdk sdk;
    late StreamController<CoreEvent> events;

    setUp(() {
      sdk = _MockExtendedMediaSdk();
      events = StreamController<CoreEvent>.broadcast();
      when(() => sdk.events).thenAnswer((_) => events.stream);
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

    testWidgets(
      'cancels both inProgress and offline SENDING media bubbles with 0 ghost bubbles and 0 fake errors',
      (tester) async {
        const msgInProgress = MessageDto(
          localRowId: 1,
          clientMsgId: 'c-prog',
          conversationId: 'c-cancel',
          senderId: 'u-me',
          msgType: MessageTypeDto.media,
          mediaId: 'c-prog',
          media: MediaMetadataDto(
            mediaId: 'c-prog',
            fileName: 'prog.png',
            mimeType: 'image/png',
            sizeBytes: 2048,
          ),
          sendStatus: 'SENDING',
          createdAtMs: 1000,
        );
        const msgOffline = MessageDto(
          localRowId: 2,
          clientMsgId: 'c-off',
          conversationId: 'c-cancel',
          senderId: 'u-me',
          msgType: MessageTypeDto.media,
          mediaId: '',
          media: MediaMetadataDto(
            mediaId: '',
            fileName: 'offline.png',
            mimeType: 'image/png',
            sizeBytes: 4096,
          ),
          sendStatus: 'SENDING',
          createdAtMs: 2000,
        );

        when(
          () => sdk.getMessagesPage(
            conversationId: 'c-cancel',
            direction: any(named: 'direction'),
            limit: any(named: 'limit'),
            anchorRowId: any(named: 'anchorRowId'),
          ),
        ).thenAnswer((_) async => const <MessageDto>[msgInProgress, msgOffline]);
        when(() => sdk.cancelMediaTransfer('c-prog')).thenAnswer((_) async {
          events.add(
            const MediaTransferProgressEvent(
              mediaId: 'c-prog',
              transferredBytes: 0,
              totalBytes: 2048,
              state: MediaTransferStateDto.failed,
            ),
          );
          return true;
        });
        when(() => sdk.cancelMediaTransfer('c-off')).thenAnswer((_) async => true);

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[
              chatCoreSdkProvider.overrideWithValue(sdk),
              initialAuthSessionProvider.overrideWithValue(
                const AuthSessionDto(
                  user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Me'),
                  deviceId: 'd1',
                ),
              ),
            ],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: _withViLocale(const ChatRoomPage(conversationId: 'c-cancel')),
            ),
          ),
        );
        await tester.pumpAndSettle();

        events.add(
          const MediaTransferProgressEvent(
            mediaId: 'c-prog',
            transferredBytes: 1024,
            totalBytes: 2048,
            state: MediaTransferStateDto.inProgress,
          ),
        );
        await tester.pump();

        final cancelTooltip = L10nMediaMessages.resolve(L10nMediaMessages.bubbleCancelTransfer);
        expect(find.byTooltip(cancelTooltip), findsNWidgets(2));

        // Cancel inProgress bubble + emit late failed event -> 0 ghost bubble, 0 error
        await tester.tap(find.byTooltip(cancelTooltip).first);
        await tester.pumpAndSettle();
        events.add(
          const MediaTransferProgressEvent(
            mediaId: 'c-prog',
            transferredBytes: 0,
            totalBytes: 2048,
            state: MediaTransferStateDto.failed,
          ),
        );
        await tester.pumpAndSettle();

        verify(() => sdk.cancelMediaTransfer('c-prog')).called(1);
        expect(find.byTooltip(cancelTooltip), findsOneWidget);
        expect(find.text('Gửi thất bại'), findsNothing);
        expect(
          find.text(L10nMediaMessages.resolve(L10nMediaMessages.bubbleDownloadFailed)),
          findsNothing,
        );

        // Cancel offline SENDING bubble (no inProgress event) -> 0 ghost bubbles remain
        await tester.tap(find.byTooltip(cancelTooltip).first);
        await tester.pumpAndSettle();
        verify(() => sdk.cancelMediaTransfer('c-off')).called(1);
        expect(find.byTooltip(cancelTooltip), findsNothing);
        expect(find.text('Gửi thất bại'), findsNothing);
      },
    );

    testWidgets('shows Retry button ("Thử lại") when sendStatus is FAILED_RETRYABLE', (
      tester,
    ) async {
      const failedMsg = MessageDto(
        localRowId: 5,
        clientMsgId: 'c-retry-1',
        conversationId: 'c-retry',
        senderId: 'u-me',
        msgType: MessageTypeDto.media,
        mediaId: 'c-retry-1',
        media: MediaMetadataDto(
          mediaId: 'c-retry-1',
          fileName: 'pic.jpg',
          mimeType: 'image/jpeg',
          sizeBytes: 1024,
        ),
        sendStatus: 'FAILED_RETRYABLE',
        createdAtMs: 3000,
      );
      when(
        () => sdk.getMessagesPage(
          conversationId: 'c-retry',
          direction: any(named: 'direction'),
          limit: any(named: 'limit'),
          anchorRowId: any(named: 'anchorRowId'),
        ),
      ).thenAnswer((_) async => const <MessageDto>[failedMsg]);
      when(() => sdk.retryOutboxMessage('c-retry-1')).thenAnswer((_) async {});

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[
            chatCoreSdkProvider.overrideWithValue(sdk),
            initialAuthSessionProvider.overrideWithValue(
              const AuthSessionDto(
                user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Me'),
                deviceId: 'd1',
              ),
            ),
          ],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: _withViLocale(const ChatRoomPage(conversationId: 'c-retry')),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Gửi thất bại'), findsOneWidget);
      final retryBtn = find.widgetWithText(TextButton, 'Thử lại');
      expect(retryBtn, findsOneWidget);

      await tester.tap(retryBtn);
      await tester.pumpAndSettle();
      verify(() => sdk.retryOutboxMessage('c-retry-1')).called(1);
    });

    testWidgets(
      'switching rooms mid-batch of 5 images completes remaining sends to origin room without leaking staging or polluting new room',
      (tester) async {
        final bridge = _FakeM2MediaPickerBridge();
        final firstSendGate = Completer<MessageDto>();
        final sentByRoom = <String, List<(String, String?)>>{};
        var rowCounter = 100;

        when(
          () => sdk.getMessagesPage(
            conversationId: any(named: 'conversationId'),
            direction: any(named: 'direction'),
            limit: any(named: 'limit'),
            anchorRowId: any(named: 'anchorRowId'),
          ),
        ).thenAnswer((_) async => const <MessageDto>[]);
        when(
          () => sdk.sendMediaFileWithOptions(
            conversationId: any(named: 'conversationId'),
            localFilePath: any(named: 'localFilePath'),
            caption: any(named: 'caption'),
            preserveOriginalQuality: any(named: 'preserveOriginalQuality'),
          ),
        ).thenAnswer((invocation) async {
          final convId = invocation.namedArguments[#conversationId] as String;
          final path = invocation.namedArguments[#localFilePath] as String;
          final caption = invocation.namedArguments[#caption] as String?;
          sentByRoom.putIfAbsent(convId, () => <(String, String?)>[]).add((path, caption));
          if (path == '/staging/batch_0.png') {
            return firstSendGate.future;
          }
          return MessageDto(
            localRowId: rowCounter++,
            conversationId: convId,
            senderId: 'u-me',
            msgType: MessageTypeDto.media,
            mediaId: 'm-$rowCounter',
            sendStatus: 'SENDING',
            createdAtMs: 5000 + rowCounter,
          );
        });

        late StateSetter switchRoomState;
        var activeRoomId = 'room-a';

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[
              chatCoreSdkProvider.overrideWithValue(sdk),
              mediaPickerBridgeProvider.overrideWithValue(bridge),
            ],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: _withViLocale(
                StatefulBuilder(
                  builder: (context, setState) {
                    switchRoomState = setState;
                    return ChatRoomPage(conversationId: activeRoomId);
                  },
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final fiveFiles = List<PickedMediaFile>.generate(
          5,
          (i) => PickedMediaFile(
            path: '/staging/batch_$i.png',
            fileName: 'batch_$i.png',
            mimeType: 'image/png',
            sizeBytes: 1024 * (i + 1),
            isStaging: true,
          ),
        );
        bridge
            .emitDrop(DesktopDropEvent(type: DesktopDropEventType.filesDropped, files: fiveFiles));
        await tester.pumpAndSettle();

        await tester.enterText(find.byType(TextField), 'Caption A');
        await tester.pump();
        await tester.tap(find.byIcon(Icons.send));
        await tester.pump();

        // While batch_0 is in-flight, staging files for batch_1..4 must NOT be deleted
        expect(bridge.cleanedPaths, isEmpty);

        // Switch to room-b before batch_0 completes
        switchRoomState(() => activeRoomId = 'room-b');
        await tester.pump();
        await tester.pump();

        expect(find.byType(ComposerAttachmentTray), findsNothing);
        expect(tester.widget<TextField>(find.byType(TextField)).controller?.text, isEmpty);
        expect(bridge.cleanedPaths, isEmpty);

        // Complete batch_0 -> remaining batch_1..4 must still finish sending to room-a
        firstSendGate.complete(
          const MessageDto(
            localRowId: 99,
            conversationId: 'room-a',
            senderId: 'u-me',
            msgType: MessageTypeDto.media,
            mediaId: 'm-99',
            sendStatus: 'SENDING',
            createdAtMs: 4999,
          ),
        );
        await tester.pumpAndSettle();

        expect(sentByRoom['room-b'], isNull);
        expect(
          sentByRoom['room-a'],
          <(String, String?)>[
            ('/staging/batch_0.png', 'Caption A'),
            ('/staging/batch_1.png', null),
            ('/staging/batch_2.png', null),
            ('/staging/batch_3.png', null),
            ('/staging/batch_4.png', null),
          ],
        );
        expect(
          bridge.cleanedPaths,
          containsAll(<String>[
            '/staging/batch_0.png',
            '/staging/batch_1.png',
            '/staging/batch_2.png',
            '/staging/batch_3.png',
            '/staging/batch_4.png',
          ]),
        );
        expect(find.byType(ComposerAttachmentTray), findsNothing);
        expect(tester.widget<TextField>(find.byType(TextField)).controller?.text, isEmpty);
      },
    );
  });
}
