import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('formatPreviewDurationSecs', () {
    test('formats MM:SS and H:MM:SS cleanly for zero, negative, and positive durations', () {
      expect(formatPreviewDurationSecs(-5), '00:00');
      expect(formatPreviewDurationSecs(0), '00:00');
      expect(formatPreviewDurationSecs(5), '00:05');
      expect(formatPreviewDurationSecs(125), '02:05');
      expect(formatPreviewDurationSecs(3665), '1:01:05');
    });
  });

  group('formatConversationPreview — CALL_EVENT matrix (VI & EN)', () {
    test('audio & video completed calls with and without duration use tabular figures when timed',
        () {
      final audioTimedVi = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|completed|in|125',
        isGroup: false,
      );
      expect(audioTimedVi.text, 'Cuộc gọi thoại · 02:05');
      expect(audioTimedVi.icon, Icons.call);
      expect(audioTimedVi.tone, ConversationPreviewTone.normal);
      expect(audioTimedVi.useTabularFigures, isTrue);
      expect(audioTimedVi.isItalic, isFalse);

      final audioTimedEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|completed|out|3665',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(audioTimedEn.text, 'Voice call · 1:01:05');
      expect(audioTimedEn.icon, Icons.call);
      expect(audioTimedEn.useTabularFigures, isTrue);

      final audioZeroVi = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|completed|out|0',
        isGroup: false,
      );
      expect(audioZeroVi.text, 'Cuộc gọi thoại');
      expect(audioZeroVi.useTabularFigures, isFalse);

      final videoTimedVi = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|completed|in|125',
        isGroup: false,
      );
      expect(videoTimedVi.text, 'Cuộc gọi video · 02:05');
      expect(videoTimedVi.icon, Icons.videocam);
      expect(videoTimedVi.tone, ConversationPreviewTone.normal);
      expect(videoTimedVi.useTabularFigures, isTrue);

      final videoZeroEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|completed|unk|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(videoZeroEn.text, 'Video call');
      expect(videoZeroEn.icon, Icons.videocam);
    });

    test('missed calls distinguish incoming/unknown (alert) vs outgoing (muted)', () {
      final audioMissedIn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|missed|in|0',
        isGroup: false,
      );
      expect(audioMissedIn.text, 'Cuộc gọi thoại nhỡ');
      expect(audioMissedIn.icon, Icons.call_missed);
      expect(audioMissedIn.tone, ConversationPreviewTone.alert);

      final audioMissedUnkEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|missed|unk|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(audioMissedUnkEn.text, 'Missed voice call');
      expect(audioMissedUnkEn.icon, Icons.call_missed);
      expect(audioMissedUnkEn.tone, ConversationPreviewTone.alert);

      final videoMissedIn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|missed|in|0',
        isGroup: false,
      );
      expect(videoMissedIn.text, 'Cuộc gọi video nhỡ');
      expect(videoMissedIn.icon, Icons.missed_video_call);
      expect(videoMissedIn.tone, ConversationPreviewTone.alert);

      final videoMissedEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|missed|unk|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(videoMissedEn.text, 'Missed video call');
      expect(videoMissedEn.tone, ConversationPreviewTone.alert);

      final audioMissedOut = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|missed|out|0',
        isGroup: false,
      );
      expect(audioMissedOut.text, 'Cuộc gọi thoại không trả lời');
      expect(audioMissedOut.icon, Icons.call_missed_outgoing);
      expect(audioMissedOut.tone, ConversationPreviewTone.muted);

      final audioMissedOutEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|missed|out|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(audioMissedOutEn.text, 'Unanswered voice call');
      expect(audioMissedOutEn.tone, ConversationPreviewTone.muted);

      final videoMissedOut = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|missed|out|0',
        isGroup: false,
      );
      expect(videoMissedOut.text, 'Cuộc gọi video không trả lời');
      expect(videoMissedOut.icon, Icons.videocam_off_outlined);
      expect(videoMissedOut.tone, ConversationPreviewTone.muted);

      final videoMissedOutEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|missed|out|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(videoMissedOutEn.text, 'Unanswered video call');
    });

    test('canceled, rejected, and orphan unknown media calls map icons, labels, and tones', () {
      final audioCanceled = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|canceled|out|0',
        isGroup: false,
      );
      expect(audioCanceled.text, 'Cuộc gọi thoại đã hủy');
      expect(audioCanceled.icon, Icons.call_end);
      expect(audioCanceled.tone, ConversationPreviewTone.muted);

      final videoCanceledEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|canceled|in|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(videoCanceledEn.text, 'Canceled video call');
      expect(videoCanceledEn.icon, Icons.videocam_off_outlined);
      expect(videoCanceledEn.tone, ConversationPreviewTone.muted);

      final audioRejectedIn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|audio|rejected|in|0',
        isGroup: false,
      );
      expect(audioRejectedIn.text, 'Cuộc gọi thoại bị từ chối');
      expect(audioRejectedIn.icon, Icons.call_missed_outgoing);
      expect(audioRejectedIn.tone, ConversationPreviewTone.alert);

      final videoRejectedOutEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|video|rejected|out|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(videoRejectedOutEn.text, 'Declined video call');
      expect(videoRejectedOutEn.icon, Icons.videocam_off_outlined);
      expect(videoRejectedOutEn.tone, ConversationPreviewTone.muted);

      final unkCompleted = formatConversationPreview(
        rawPreview: '\u001Fp1|call|unk|completed|unk|45',
        isGroup: false,
      );
      expect(unkCompleted.text, 'Cuộc gọi · 00:45');
      expect(unkCompleted.icon, Icons.call);
      expect(unkCompleted.useTabularFigures, isTrue);

      final unkMissedOutEn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|unk|missed|out|0',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(unkMissedOutEn.text, 'Unanswered call');
      expect(unkMissedOutEn.icon, Icons.call_missed_outgoing);
      expect(unkMissedOutEn.tone, ConversationPreviewTone.muted);

      final unkMissedIn = formatConversationPreview(
        rawPreview: '\u001Fp1|call|unk|missed|in|0',
        isGroup: false,
      );
      expect(unkMissedIn.text, 'Cuộc gọi nhỡ');
      expect(unkMissedIn.tone, ConversationPreviewTone.alert);
    });
  });

  group('formatConversationPreview — MEDIA, SYSTEM_GROUP, REVOKED, E2EE, MARKER', () {
    test('media variants preserve pipe characters in caption/filename and block UUID/JSON', () {
      final imagePlain = formatConversationPreview(
        rawPreview: '\u001Fp1|media|image|',
        isGroup: false,
      );
      expect(imagePlain.text, 'Ảnh');
      expect(imagePlain.icon, Icons.image_outlined);

      final imageCaptionEn = formatConversationPreview(
        rawPreview: '\u001Fp1|media|image|Sunset | Da Nang | 2026',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(imageCaptionEn.text, 'Photo: Sunset | Da Nang | 2026');

      final videoCap = formatConversationPreview(
        rawPreview: '\u001Fp1|media|video|Demo clip',
        isGroup: true,
      );
      expect(videoCap.text, 'Video: Demo clip');
      expect(videoCap.icon, Icons.videocam_outlined);

      final audioPlainEn = formatConversationPreview(
        rawPreview: '\u001Fp1|media|audio|',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(audioPlainEn.text, 'Voice message');
      expect(audioPlainEn.icon, Icons.mic_none);

      final fileWithPipes = formatConversationPreview(
        rawPreview: '\u001Fp1|media|file|Q4 | Final | Spec.pdf',
        isGroup: true,
      );
      expect(fileWithPipes.text, 'Tệp: Q4 | Final | Spec.pdf');
      expect(fileWithPipes.icon, Icons.attach_file);

      final fileUuidFallbackVi = formatConversationPreview(
        rawPreview: '\u001Fp1|media|file|01a21557-d7ec-7481-9b69-afb907b25a94',
        isGroup: false,
      );
      expect(fileUuidFallbackVi.text, 'Tệp đính kèm');

      final fileJsonFallbackEn = formatConversationPreview(
        rawPreview: '\u001Fp1|media|file|{"media_id":"abc"}',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(fileJsonFallbackEn.text, 'Attachment');
    });

    test('system group variants support pipes, VI/EN templates, and UUID/JSON defense-in-depth',
        () {
      final created = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|created|',
        isGroup: true,
      );
      expect(created.text, 'Nhóm đã được tạo');
      expect(created.icon, Icons.group_outlined);
      expect(created.tone, ConversationPreviewTone.muted);

      final renamedWithPipe = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|updated|Core | Mobile | 5.1',
        isGroup: true,
      );
      expect(renamedWithPipe.text, 'Tên nhóm đổi thành "Core | Mobile | 5.1"');

      final renamedFallbackEn = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|updated|{"bad":true}',
        isGroup: true,
        locale: L10nKeys.localeEn,
      );
      expect(renamedFallbackEn.text, 'Group info updated');

      final memberAdded = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|member_added|Minh',
        isGroup: true,
      );
      expect(memberAdded.text, 'Minh đã vào nhóm');
      expect(memberAdded.icon, Icons.person_add_alt_1_outlined);

      final memberAddedUuid = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|member_added|01a21557-d7ec-7481-9b69-afb907b25a94',
        isGroup: true,
        locale: L10nKeys.localeEn,
      );
      expect(memberAddedUuid.text, 'Member added');

      final memberRemoved = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|member_removed|Lan',
        isGroup: true,
        locale: L10nKeys.localeEn,
      );
      expect(memberRemoved.text, 'Lan left the group');
      expect(memberRemoved.icon, Icons.person_remove_outlined);

      final memberRemovedFallback = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|member_removed|',
        isGroup: true,
      );
      expect(memberRemovedFallback.text, 'Một thành viên đã rời nhóm');

      final roleChanged = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|role_changed|',
        isGroup: true,
      );
      expect(roleChanged.text, 'Đã cập nhật vai trò thành viên');
      expect(roleChanged.icon, Icons.admin_panel_settings_outlined);

      final otherEn = formatConversationPreview(
        rawPreview: '\u001Fp1|sys|other|',
        isGroup: true,
        locale: L10nKeys.localeEn,
      );
      expect(otherEn.text, 'Group update');
    });

    test('revoked, E2EE desync/encrypted, and sync markers map icons, tones, and italics', () {
      final revokedVi = formatConversationPreview(
        rawPreview: '\u001Fp1|revoked',
        isGroup: false,
      );
      expect(revokedVi.text, 'Tin nhắn đã được thu hồi');
      expect(revokedVi.icon, Icons.block);
      expect(revokedVi.tone, ConversationPreviewTone.muted);
      expect(revokedVi.isItalic, isTrue);

      final revokedEn = formatConversationPreview(
        rawPreview: '\u001Fp1|revoked',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(revokedEn.text, 'Message unsent');

      final desyncVi = formatConversationPreview(
        rawPreview: '\u001Fp1|e2ee|desync',
        isGroup: false,
      );
      expect(desyncVi.text, L10nKeys.resolve(L10nKeys.e2eeDesyncPlaceholder));
      expect(desyncVi.icon, Icons.sync_lock);
      expect(desyncVi.tone, ConversationPreviewTone.muted);
      expect(desyncVi.isItalic, isTrue);

      final encryptedEn = formatConversationPreview(
        rawPreview: '\u001Fp1|e2ee|encrypted',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(encryptedEn.text, 'Encrypted message');
      expect(encryptedEn.icon, Icons.lock_outline);
      expect(encryptedEn.tone, ConversationPreviewTone.e2ee);
      expect(encryptedEn.isItalic, isFalse);

      final syncGap = formatConversationPreview(
        rawPreview: '\u001Fp1|marker|sync_gap',
        isGroup: true,
      );
      expect(syncGap.text, 'Đã đồng bộ lịch sử mới nhất');
      expect(syncGap.icon, Icons.history);
      expect(syncGap.isItalic, isTrue);

      final epochResetEn = formatConversationPreview(
        rawPreview: '\u001Fp1|marker|epoch_reset',
        isGroup: true,
        locale: L10nKeys.localeEn,
      );
      expect(epochResetEn.text, 'Sync history refreshed');
      expect(epochResetEn.icon, Icons.sync);
      expect(epochResetEn.isItalic, isTrue);
    });
  });

  group('Anti-spoofing, empty rooms, forward-compat & matchesConversationFilter', () {
    test('0% false-positive on plain TEXT containing JSON call_id payload', () {
      const userJson = '{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","outcome":"missed"}';
      final view = formatConversationPreview(rawPreview: userJson, isGroup: false);
      expect(view.text, userJson);
      expect(view.searchableText, userJson);
      expect(view.icon, isNull);
      expect(view.tone, ConversationPreviewTone.normal);
    });

    test('collapses newlines and strips Bidi control characters in plain TEXT', () {
      final view = formatConversationPreview(
        rawPreview: '  Xin chào\n\u202Efdp.exe\u2028\u061Calm\u200Elrm\u200Frlm thế giới  ',
        isGroup: false,
      );
      expect(view.text, 'Xin chào fdp.exe alm lrm rlm thế giới');
    });

    test('empty rooms return empty searchableText and forward-compat tokens fall back cleanly', () {
      final emptyGroupVi = formatConversationPreview(rawPreview: null, isGroup: true);
      expect(emptyGroupVi.text, 'Nhóm chat');
      expect(emptyGroupVi.searchableText, '');
      expect(emptyGroupVi.tone, ConversationPreviewTone.muted);

      final emptyDirectEn = formatConversationPreview(
        rawPreview: '   ',
        isGroup: false,
        locale: L10nKeys.localeEn,
      );
      expect(emptyDirectEn.text, 'Start a conversation');
      expect(emptyDirectEn.searchableText, '');

      for (final token in const <String>[
        '\u001Fp2|poll|favorite_lang',
        '\u001Fp1|future_kind|abc',
        '\u001Fp1|call|bad|missed|in|0',
        '\u001Fp1|call|audio|missed|in|-5',
        '\u001F',
      ]) {
        final fallbackVi = formatConversationPreview(rawPreview: token, isGroup: false);
        expect(fallbackVi.text, 'Tin nhắn mới');
        expect(fallbackVi.icon, isNull);
        expect(fallbackVi.tone, ConversationPreviewTone.muted);

        final fallbackEn = formatConversationPreview(
          rawPreview: token,
          isGroup: false,
          locale: L10nKeys.localeEn,
        );
        expect(fallbackEn.text, 'New message');
      }
    });

    test('matchesConversationFilter matches decoded preview and never raw tokens/UUID/empty room',
        () {
      const callRoom = ConversationSummaryDto(
        id: 'c-1',
        isGroup: false,
        title: 'dove02',
        unreadCount: 1,
        lastMessagePreview: '\u001Fp1|call|video|missed|in|0',
      );
      const emptyGroup = ConversationSummaryDto(
        id: 'c-2',
        isGroup: true,
        title: 'Backend Team',
        unreadCount: 0,
      );
      const uuidTitleRoom = ConversationSummaryDto(
        id: 'c-3',
        isGroup: false,
        title: '01a21557-d7ec-7481-9b69-afb907b25a94',
        unreadCount: 0,
        lastMessagePreview: '\u001Fp1|media|file|01a21557-d7ec-7481-9b69-afb907b25a94',
      );

      expect(matchesConversationFilter(callRoom, 'video'), isTrue);
      expect(matchesConversationFilter(callRoom, 'nhỡ'), isTrue);
      expect(matchesConversationFilter(callRoom, 'missed', locale: L10nKeys.localeEn), isTrue);
      expect(matchesConversationFilter(callRoom, 'call_id'), isFalse);
      expect(matchesConversationFilter(callRoom, '{'), isFalse);
      expect(matchesConversationFilter(callRoom, '\u001Fp1'), isFalse);
      expect(matchesConversationFilter(callRoom, 'missed'), isFalse);

      expect(matchesConversationFilter(emptyGroup, 'backend'), isTrue);
      expect(matchesConversationFilter(emptyGroup, 'nhóm chat'), isFalse);
      expect(
        matchesConversationFilter(emptyGroup, 'group chat', locale: L10nKeys.localeEn),
        isFalse,
      );

      expect(matchesConversationFilter(uuidTitleRoom, '01a21557'), isFalse);
      expect(matchesConversationFilter(uuidTitleRoom, 'tệp đính kèm'), isTrue);
    });
  });
}
