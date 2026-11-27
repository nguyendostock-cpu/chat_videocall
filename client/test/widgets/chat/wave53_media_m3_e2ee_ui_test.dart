import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/chat/composer_attachment_tray.dart';
import 'package:chat_client/widgets/chat/message_bubble_list.dart';
import 'package:chat_client/widgets/chat/message_media_attachment_card.dart';
import 'package:chat_client/widgets/e2ee/e2ee_desync_message_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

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
  });
}
