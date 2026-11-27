import 'dart:async';
import 'dart:io';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/media_cache_state.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/chat/chat_room_attachment_coordinator.dart';
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/group_inspector_media_section.dart';
import 'package:chat_client/widgets/chat/media_lightbox_page.dart';
import 'package:chat_client/widgets/chat/message_bubble_list.dart';
import 'package:chat_client/widgets/chat/message_media_attachment_card.dart';
import 'package:chat_client/widgets/e2ee/e2ee_desync_message_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';

class _MockExtendedMediaSdk extends MockChatCoreSdk implements ChatMediaExtendedSdk {}

class _MockStorageBackupGateway extends Mock implements StorageBackupGateway {}

const List<int> _kTinyPngBytes = <int>[
  0x89,
  0x50,
  0x4E,
  0x47,
  0x0D,
  0x0A,
  0x1A,
  0x0A,
  0x00,
  0x00,
  0x00,
  0x0D,
  0x49,
  0x48,
  0x44,
  0x52,
  0x00,
  0x00,
  0x00,
  0x01,
  0x00,
  0x00,
  0x00,
  0x01,
  0x08,
  0x06,
  0x00,
  0x00,
  0x00,
  0x1F,
  0x15,
  0xC4,
  0x89,
  0x00,
  0x00,
  0x00,
  0x0A,
  0x49,
  0x44,
  0x41,
  0x54,
  0x78,
  0x9C,
  0x63,
  0x00,
  0x01,
  0x00,
  0x00,
  0x05,
  0x00,
  0x01,
  0x0D,
  0x0A,
  0x2D,
  0xB4,
  0x00,
  0x00,
  0x00,
  0x00,
  0x49,
  0x45,
  0x4E,
  0x44,
  0xAE,
  0x42,
  0x60,
  0x82,
];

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

Widget _wrapWithLocale(String languageCode, Widget child) => MaterialApp(
      theme: AppTheme.light(),
      home: Builder(
        builder: (context) => Localizations.override(
          context: context,
          locale: Locale(languageCode),
          delegates: const <LocalizationsDelegate<dynamic>>[
            _AnyLocaleMaterialLocalizationsDelegate(),
          ],
          child: Scaffold(body: child),
        ),
      ),
    );

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() {
    registerFallbackValue(PageDirection.before);
  });

  group('Wave 5.3 M3 E2EE media UI', () {
    const secretDirPath = '/var/mobile/Containers/Data/Application/secret-uuid';
    const sampleAttachment = PickedMediaFile(
      path: '$secretDirPath/vacation_photo.png',
      fileName: 'vacation_photo.png',
      mimeType: 'image/png',
      sizeBytes: 4096,
      isStaging: true,
    );
    final validSample = validateAttachmentCandidate(sampleAttachment);

    testWidgets(
      'ComposerAttachmentTray renders ChaCha20-Poly1305 lock badge in VI and EN when e2eeEnabled',
      (tester) async {
        for (final locale in <String>[L10nKeys.localeVi, L10nKeys.localeEn]) {
          await tester.pumpWidget(
            _wrapWithLocale(
              locale,
              ComposerAttachmentTray(
                attachment: sampleAttachment,
                validation: validSample,
                preserveOriginalQuality: false,
                e2eeEnabled: true,
                onPreserveOriginalChanged: (_) {},
                onRemove: () {},
              ),
            ),
          );

          final expectedNote = L10nMediaMessages.resolve(
            L10nMediaMessages.stagingE2eeActiveNote,
            locale: locale,
          );
          expect(expectedNote, contains('ChaCha20-Poly1305'));
          expect(find.text(expectedNote), findsOneWidget);
          expect(find.textContaining('ChaCha20-Poly1305'), findsOneWidget);
          expect(
            find.text(
              L10nMediaMessages.resolve(L10nMediaMessages.stagingE2eeM1Note, locale: locale),
            ),
            findsOneWidget,
          );

          expect(find.byIcon(Icons.lock), findsOneWidget);
          expect(find.byIcon(Icons.lock_outline), findsNothing);

          final lockIcon = tester.widget<Icon>(find.byIcon(Icons.lock));
          expect(lockIcon.color, AppSemanticColors.light.onE2eeVerifiedContainer);

          final chipBoxFinder = find.ancestor(
            of: find.byIcon(Icons.lock),
            matching: find.byWidgetPredicate(
              (widget) =>
                  widget is DecoratedBox &&
                  widget.decoration is BoxDecoration &&
                  (widget.decoration as BoxDecoration).color ==
                      AppSemanticColors.light.e2eeVerifiedContainer,
            ),
          );
          expect(chipBoxFinder, findsOneWidget);

          final noteText = tester.widget<Text>(find.text(expectedNote));
          expect(noteText.style?.color, AppSemanticColors.light.onE2eeVerifiedContainer);

          expect(find.text('vacation_photo.png'), findsOneWidget);
          expect(find.textContaining(secretDirPath), findsNothing);
          expect(find.textContaining('/var/mobile'), findsNothing);
        }
      },
    );

    testWidgets(
      'ComposerAttachmentTray hides E2EE chip in VI and EN when e2eeEnabled is false',
      (tester) async {
        for (final locale in <String>[L10nKeys.localeVi, L10nKeys.localeEn]) {
          await tester.pumpWidget(
            _wrapWithLocale(
              locale,
              ComposerAttachmentTray(
                attachment: sampleAttachment,
                validation: validSample,
                preserveOriginalQuality: false,
                e2eeEnabled: false,
                onPreserveOriginalChanged: (_) {},
                onRemove: () {},
              ),
            ),
          );

          expect(find.byIcon(Icons.lock), findsNothing);
          expect(find.byIcon(Icons.lock_outline), findsNothing);
          expect(find.textContaining('ChaCha20-Poly1305'), findsNothing);
          expect(
            find.text(
              L10nMediaMessages.resolve(L10nMediaMessages.stagingE2eeActiveNote, locale: locale),
            ),
            findsNothing,
          );
          expect(find.text('vacation_photo.png'), findsOneWidget);
          expect(find.textContaining(secretDirPath), findsNothing);
        }
      },
    );

    testWidgets(
      'MessageBubbleList renders E2eeDesyncMessageCard for MEDIA in E2EE_DESYNC & desyncMessageIds',
      (tester) async {
        const secretPayloadLeak = 'RAW_CIPHERTEXT_PAYLOAD_SHOULD_NEVER_APPEAR';
        final retriedIds = <String>[];

        await tester.pumpWidget(
          _wrapWithLocale(
            L10nKeys.localeVi,
            MessageBubbleList(
              messages: const <MessageDto>[
                MessageDto(
                  localRowId: 101,
                  serverMsgId: 'srv-media-desync-1',
                  conversationId: 'conv-e2ee-1',
                  senderId: 'peer-1',
                  msgType: MessageTypeDto.media,
                  bodyText: secretPayloadLeak,
                  mediaId: 'media-desync-1',
                  media: MediaMetadataDto(
                    mediaId: 'media-desync-1',
                    fileName: 'confidential_scan.pdf',
                    mimeType: 'application/pdf',
                    sizeBytes: 8192,
                  ),
                  sendStatus: 'E2EE_DESYNC',
                  createdAtMs: 1700000100000,
                ),
                MessageDto(
                  localRowId: 102,
                  serverMsgId: 'srv-media-desync-2',
                  conversationId: 'conv-e2ee-1',
                  senderId: 'u-me',
                  msgType: MessageTypeDto.media,
                  bodyText: 'HIDDEN_CAPTION_ON_DESYNC',
                  mediaId: 'media-desync-2',
                  media: MediaMetadataDto(
                    mediaId: 'media-desync-2',
                    fileName: 'private_photo.png',
                    mimeType: 'image/png',
                    sizeBytes: 12345,
                  ),
                  sendStatus: 'SENT',
                  createdAtMs: 1700000200000,
                ),
              ],
              currentUserId: 'u-me',
              highlightedRowId: null,
              mediaExpiredIds: const <String>{},
              hasMoreOlder: false,
              isLoadingMore: false,
              onLoadOlder: () {},
              onRetryOutbox: (_) {},
              onEditMessage: (_) {},
              onRevokeMessage: (_) {},
              onOpenMedia: (_) {},
              desyncMessageIds: const <String>{'srv-media-desync-2'},
              resyncingMessageIds: const <String>{'srv-media-desync-2'},
              onRetryDesync: retriedIds.add,
            ),
          ),
        );
        await tester.pump();

        expect(find.byType(E2eeDesyncMessageCard), findsNWidgets(2));
        expect(find.byType(MessageMediaAttachmentCard), findsNothing);
        expect(find.textContaining('confidential_scan.pdf'), findsNothing);
        expect(find.textContaining('private_photo.png'), findsNothing);
        expect(find.textContaining(secretPayloadLeak), findsNothing);
        expect(find.textContaining('HIDDEN_CAPTION_ON_DESYNC'), findsNothing);

        expect(
          find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncPlaceholder)),
          findsNWidgets(2),
        );
        expect(
          find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncRetryAction)),
          findsOneWidget,
        );
        expect(
          find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncRetrying)),
          findsOneWidget,
        );

        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncRetryAction)));
        expect(retriedIds, <String>['srv-media-desync-1']);
      },
    );

    testWidgets('E2eeDesyncMessageCard supports EN locale and semantic desyncSurface token',
        (tester) async {
      var retried = false;
      await tester.pumpWidget(
        _wrapWithLocale(
          L10nKeys.localeEn,
          E2eeDesyncMessageCard(
            isMine: false,
            isRetrying: false,
            locale: L10nKeys.localeEn,
            onRetrySync: () => retried = true,
          ),
        ),
      );

      expect(
        find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncPlaceholder, locale: L10nKeys.localeEn)),
        findsOneWidget,
      );
      expect(
        find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncHint, locale: L10nKeys.localeEn)),
        findsOneWidget,
      );
      final card = tester.widget<Card>(find.byType(Card));
      expect(card.color, AppSemanticColors.light.desyncSurface);
      expect(find.byIcon(Icons.sync_lock), findsOneWidget);

      await tester.tap(
        find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncRetryAction, locale: L10nKeys.localeEn)),
      );
      expect(retried, isTrue);
    });

    testWidgets(
      'BUG-W53-001: filterActiveMediaMessages & GroupInspectorMediaSection exclude E2EE_DESYNC',
      (tester) async {
        const desyncWithNullMedia = MessageDto(
          localRowId: 201,
          serverMsgId: 'srv-desync-null',
          conversationId: 'conv-e2ee-1',
          senderId: 'peer-1',
          msgType: MessageTypeDto.media,
          mediaId: 'm-desync-null',
          sendStatus: 'E2EE_DESYNC',
          createdAtMs: 1700000100000,
        );
        const desyncWithMeta = MessageDto(
          localRowId: 202,
          serverMsgId: 'srv-desync-meta',
          conversationId: 'conv-e2ee-1',
          senderId: 'peer-1',
          msgType: MessageTypeDto.media,
          mediaId: 'm-desync-meta',
          media: MediaMetadataDto(
            mediaId: 'm-desync-meta',
            fileName: 'secret_contract.pdf',
            mimeType: 'application/pdf',
            sizeBytes: 4096,
          ),
          sendStatus: 'E2EE_DESYNC',
          createdAtMs: 1700000200000,
        );
        const runtimeDesyncMedia = MessageDto(
          localRowId: 203,
          serverMsgId: 'srv-runtime-desync',
          conversationId: 'conv-e2ee-1',
          senderId: 'peer-1',
          msgType: MessageTypeDto.media,
          mediaId: 'm-runtime-desync',
          media: MediaMetadataDto(
            mediaId: 'm-runtime-desync',
            fileName: 'hidden_runtime.png',
            mimeType: 'image/png',
            sizeBytes: 2048,
          ),
          sendStatus: 'SENT',
          createdAtMs: 1700000250000,
        );
        const activeNullMediaSent = MessageDto(
          localRowId: 204,
          serverMsgId: 'srv-sent-null-meta',
          conversationId: 'conv-e2ee-1',
          senderId: 'u-me',
          msgType: MessageTypeDto.media,
          mediaId: 'm-sent-null-meta',
          sendStatus: 'SENT',
          createdAtMs: 1700000300000,
        );
        const activePhoto = MessageDto(
          localRowId: 205,
          serverMsgId: 'srv-active-photo',
          conversationId: 'conv-e2ee-1',
          senderId: 'u-me',
          msgType: MessageTypeDto.media,
          mediaId: 'm-active-photo',
          media: MediaMetadataDto(
            mediaId: 'm-active-photo',
            fileName: 'team_lunch.jpg',
            mimeType: 'image/jpeg',
            sizeBytes: 10240,
          ),
          sendStatus: 'SENT',
          createdAtMs: 1700000400000,
        );
        const revokedPhoto = MessageDto(
          localRowId: 206,
          serverMsgId: 'srv-revoked-photo',
          conversationId: 'conv-e2ee-1',
          senderId: 'u-me',
          msgType: MessageTypeDto.media,
          mediaId: 'm-revoked-photo',
          media: MediaMetadataDto(
            mediaId: 'm-revoked-photo',
            fileName: 'revoked_pic.jpg',
            mimeType: 'image/jpeg',
            sizeBytes: 5120,
          ),
          sendStatus: 'SENT',
          createdAtMs: 1700000500000,
          revokedAtMs: 1700000600000,
        );

        const allMsgs = <MessageDto>[
          desyncWithNullMedia,
          desyncWithMeta,
          runtimeDesyncMedia,
          activeNullMediaSent,
          activePhoto,
          revokedPhoto,
        ];
        final filtered = filterActiveMediaMessages(
          allMsgs,
          desyncMessageIds: const <String>{'srv-runtime-desync'},
        );
        expect(filtered.map((m) => m.mediaId).toList(), <String>[
          'm-sent-null-meta',
          'm-active-photo',
        ]);

        await tester.pumpWidget(
          _wrapWithLocale(
            L10nKeys.localeEn,
            const GroupInspectorMediaSection(
              mediaItems: allMsgs,
              desyncMessageIds: <String>{'srv-runtime-desync'},
            ),
          ),
        );
        await tester.pump();

        expect(find.text('team_lunch.jpg'), findsOneWidget);
        expect(find.text('secret_contract.pdf'), findsNothing);
        expect(find.text('hidden_runtime.png'), findsNothing);
        expect(find.text('revoked_pic.jpg'), findsNothing);
      },
    );

    test('BUG-W53-002: isEvictedLocalMediaPath guards virtual paths & detects deleted temp files',
        () {
      expect(isEvictedLocalMediaPath(''), isTrue);
      expect(isEvictedLocalMediaPath('/cache/team_photo.jpg'), isFalse);

      final tempDir = Directory.systemTemp.createTempSync('w53_cache_guard_');
      addTearDown(() {
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });
      final cachedFile = File('${tempDir.path}${Platform.pathSeparator}photo.jpg')
        ..writeAsBytesSync(_kTinyPngBytes);
      expect(isEvictedLocalMediaPath(cachedFile.path), isFalse);

      cachedFile.deleteSync();
      expect(isEvictedLocalMediaPath(cachedFile.path), isTrue);
    });

    testWidgets(
      'BUG-W53-002/003: deleted cache re-triggers openConversationMediaItem & loadMediaThumbnail',
      (tester) async {
        final tempDir = Directory.systemTemp.createTempSync('w53_evict_recovery_');
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });
        final sep = Platform.pathSeparator;
        final initialFull = File('${tempDir.path}${sep}m_evict_full.png')
          ..writeAsBytesSync(_kTinyPngBytes);
        final refreshedFull = File('${tempDir.path}${sep}m_evict_full_v2.png')
          ..writeAsBytesSync(_kTinyPngBytes);
        final initialThumb = File('${tempDir.path}${sep}m_thumb_thumb.jpg')
          ..writeAsBytesSync(_kTinyPngBytes);
        final refreshedThumb = File('${tempDir.path}${sep}m_thumb_v2_thumb.jpg')
          ..writeAsBytesSync(_kTinyPngBytes);

        final sdk = _MockExtendedMediaSdk();
        final events = StreamController<CoreEvent>.broadcast();
        addTearDown(events.close);
        when(() => sdk.events).thenAnswer((_) => events.stream);
        when(
          () => sdk.getMessagesPage(
            conversationId: 'c-evict',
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

        var thumbCalls = 0;
        when(() => sdk.downloadMediaThumbnail('m-thumb')).thenAnswer((_) async {
          thumbCalls++;
          return thumbCalls == 1 ? initialThumb.path : refreshedThumb.path;
        });
        when(() => sdk.downloadMediaFile('m-evict')).thenAnswer((_) async => refreshedFull.path);

        final container = ProviderContainer(
          overrides: <Override>[
            chatCoreSdkProvider.overrideWithValue(sdk),
            mediaPickerBridgeProvider.overrideWithValue(MediaPickerBridge()),
          ],
        );
        addTearDown(container.dispose);

        const roomArgs = ChatRoomArgs(conversationId: 'c-evict');
        final sub = container.listen(chatRoomProvider(roomArgs), (_, __) {});
        addTearDown(sub.close);
        final notifier = container.read(chatRoomProvider(roomArgs).notifier);
        await tester.pump();

        // Seed full-media cache via completed progress event and thumbnail via loadMediaThumbnail.
        events.add(
          MediaTransferProgressEvent(
            mediaId: 'm-evict',
            transferredBytes: _kTinyPngBytes.length,
            totalBytes: _kTinyPngBytes.length,
            state: MediaTransferStateDto.completed,
            localPath: initialFull.path,
          ),
        );
        await tester.pump();
        expect(await notifier.loadMediaThumbnail('m-thumb'), initialThumb.path);
        expect(
          container.read(chatRoomProvider(roomArgs)).downloadedMediaPaths['m-evict'],
          initialFull.path,
        );

        // Delete both cached files inside existing tempDir to simulate storage cleanup eviction.
        initialFull.deleteSync();
        initialThumb.deleteSync();

        // Thumbnail fetch detects deleted file and re-downloads.
        expect(await notifier.loadMediaThumbnail('m-thumb'), refreshedThumb.path);
        verify(() => sdk.downloadMediaThumbnail('m-thumb')).called(2);
        expect(
          container.read(chatRoomProvider(roomArgs)).thumbnailPaths['m-thumb'],
          refreshedThumb.path,
        );

        // Tapping item via openConversationMediaItem ignores stale path and re-downloads full file.
        const mediaMsg = MessageDto(
          localRowId: 301,
          conversationId: 'c-evict',
          senderId: 'u-me',
          msgType: MessageTypeDto.media,
          mediaId: 'm-evict',
          media: MediaMetadataDto(
            mediaId: 'm-evict',
            fileName: 'evicted_photo.png',
            mimeType: 'image/png',
            sizeBytes: 67,
          ),
          sendStatus: 'SENT',
          createdAtMs: 1700000700000,
        );

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              locale: const Locale('en'),
              theme: AppTheme.light(),
              home: Scaffold(
                body: Consumer(
                  builder: (context, ref, _) => ElevatedButton(
                    onPressed: () => unawaited(
                      openConversationMediaItem(
                        context: context,
                        ref: ref,
                        roomArgs: roomArgs,
                        message: mediaMsg,
                      ),
                    ),
                    child: const Text('Open Media'),
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.tap(find.text('Open Media'));
        await tester.pumpAndSettle();

        verify(() => sdk.downloadMediaFile('m-evict')).called(1);
        expect(
          container.read(chatRoomProvider(roomArgs)).downloadedMediaPaths['m-evict'],
          refreshedFull.path,
        );
        expect(find.byType(MediaLightboxPage), findsOneWidget);
      },
    );

    test(
        'BUG-W53-002: _thumb.* progress never pollutes downloadedMediaPaths & cleanup clears cache',
        () async {
      final sdk = _MockExtendedMediaSdk();
      final storageGateway = _MockStorageBackupGateway();
      final events = StreamController<CoreEvent>.broadcast();
      addTearDown(events.close);
      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(
        () => sdk.getMessagesPage(
          conversationId: 'c-thumb-guard',
          direction: PageDirection.before,
          limit: 50,
        ),
      ).thenAnswer((_) async => const <MessageDto>[]);
      when(storageGateway.getStorageHealth).thenAnswer((_) async => const StorageHealthState());
      when(storageGateway.evictMediaCacheLru).thenAnswer((_) async => const StorageHealthState());

      final container = ProviderContainer(
        overrides: <Override>[
          chatCoreSdkProvider.overrideWithValue(sdk),
          storageBackupGatewayProvider.overrideWithValue(storageGateway),
        ],
      );
      addTearDown(container.dispose);

      const roomArgs = ChatRoomArgs(conversationId: 'c-thumb-guard');
      final sub = container.listen(chatRoomProvider(roomArgs), (_, __) {});
      addTearDown(sub.close);
      await Future<void>.delayed(Duration.zero);

      for (final suffix in <String>['_thumb.jpg', '_thumb.png', '_thumb.webp', '_THUMB.JPG']) {
        events.add(
          MediaTransferProgressEvent(
            mediaId: 'm-img-$suffix',
            transferredBytes: 512,
            totalBytes: 512,
            state: MediaTransferStateDto.completed,
            localPath: '/cache/preview$suffix',
          ),
        );
      }
      events.add(
        const MediaTransferProgressEvent(
          mediaId: 'm-full',
          transferredBytes: 2048,
          totalBytes: 2048,
          state: MediaTransferStateDto.completed,
          localPath: '/cache/full_photo.jpg',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      final beforeCleanup = container.read(chatRoomProvider(roomArgs));
      expect(beforeCleanup.downloadedMediaPaths.keys, <String>['m-full']);

      final cleared =
          await container.read(storagePressureControllerProvider.notifier).quickClearMediaCache();
      expect(cleared, isTrue);

      final afterCleanup = container.read(chatRoomProvider(roomArgs));
      expect(afterCleanup.downloadedMediaPaths, isEmpty);
      expect(afterCleanup.thumbnailPaths, isEmpty);
    });
  });
}
