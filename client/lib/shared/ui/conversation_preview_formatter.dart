import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:flutter/material.dart';

/// Semantic visual tone for a conversation list preview line.
enum ConversationPreviewTone { normal, muted, alert, e2ee }

/// Decoded presentation model for `conversations.last_message_preview`.
class ConversationPreviewView {
  const ConversationPreviewView({
    required this.text,
    required this.searchableText,
    this.icon,
    this.tone = ConversationPreviewTone.normal,
    this.isItalic = false,
    this.useTabularFigures = false,
  });

  final String text;
  final IconData? icon;
  final ConversationPreviewTone tone;
  final bool isItalic;
  final bool useTabularFigures;
  final String searchableText;
}

const String _previewSentinel = '\u001F';
const String _envelopeV1Prefix = '\u001Fp1|';
final RegExp _unsafePreviewChars = RegExp(
  r'[\u0000-\u001F\u007F-\u009F\u061C\u200E\u200F\u2028\u2029\u202A-\u202E\u2066-\u2069]+',
);
final RegExp _multiWhitespace = RegExp(r'\s+');

/// Resolves active localization code (`'en'` when English, otherwise `'vi'`).
String resolveAppLocale(BuildContext context) {
  final lang = Localizations.maybeLocaleOf(context)?.languageCode.toLowerCase();
  return lang == L10nKeys.localeEn ? L10nKeys.localeEn : L10nKeys.localeVi;
}

/// Decodes raw `last_message_preview` into a localized, icon-rich [ConversationPreviewView].
///
/// Plain `TEXT` never begins with `\u{001F}` and is never JSON-parsed (0% false-positive).
/// Structured tokens use `\u{001F}p1|...` with fixed-arity headers + single trailing remainder.
ConversationPreviewView formatConversationPreview({
  required String? rawPreview,
  required bool isGroup,
  String locale = L10nKeys.localeVi,
}) {
  if (rawPreview == null || rawPreview.isEmpty) {
    return _emptyRoomPreview(isGroup: isGroup, locale: locale);
  }
  if (rawPreview.startsWith(_previewSentinel)) {
    return _parseStructured(rawPreview, locale: locale);
  }
  final collapsed = _collapseSingleLine(rawPreview);
  if (collapsed.isEmpty) {
    return _emptyRoomPreview(isGroup: isGroup, locale: locale);
  }
  return ConversationPreviewView(text: collapsed, searchableText: collapsed);
}

/// Filters conversations using safe title and decoded preview text (never raw JSON/tokens).
bool matchesConversationFilter(
  ConversationSummaryDto item,
  String normalizedQuery, {
  String locale = L10nKeys.localeVi,
}) {
  final query = normalizedQuery.trim().toLowerCase();
  if (query.isEmpty) return true;
  final safeTitle = safeConversationTitle(title: item.title, isGroup: item.isGroup).toLowerCase();
  if (safeTitle.contains(query)) return true;
  final preview = formatConversationPreview(
    rawPreview: item.lastMessagePreview,
    isGroup: item.isGroup,
    locale: locale,
  );
  return preview.searchableText.isNotEmpty && preview.searchableText.toLowerCase().contains(query);
}

ConversationPreviewView _emptyRoomPreview({required bool isGroup, required String locale}) {
  final key = isGroup ? L10nKeys.previewEmptyGroup : L10nKeys.previewEmptyDirect;
  return ConversationPreviewView(
    text: L10nKeys.resolve(key, locale: locale),
    searchableText: '',
    tone: ConversationPreviewTone.muted,
  );
}

ConversationPreviewView _unknownPreview(String locale) => _view(
      L10nKeys.resolve(L10nKeys.previewUnknown, locale: locale),
      tone: ConversationPreviewTone.muted,
    );

ConversationPreviewView _parseStructured(String raw, {required String locale}) {
  if (!raw.startsWith(_envelopeV1Prefix)) return _unknownPreview(locale);
  final (kind, rest) = _splitHead(raw.substring(_envelopeV1Prefix.length));
  String t(String key) => L10nKeys.resolve(key, locale: locale);
  return switch (kind) {
    'revoked' => _view(
        t(L10nKeys.previewRevoked),
        icon: Icons.block,
        tone: ConversationPreviewTone.muted,
        isItalic: true,
      ),
    'call' => _parseCall(rest, locale: locale),
    'media' => _parseMedia(rest, locale: locale),
    'sys' => _parseSys(rest, locale: locale),
    'e2ee' => switch (rest) {
        'desync' => _view(
            t(L10nKeys.e2eeDesyncPlaceholder),
            icon: Icons.sync_lock,
            tone: ConversationPreviewTone.muted,
            isItalic: true,
          ),
        'encrypted' => _view(
            t(L10nKeys.previewE2eeEncrypted),
            icon: Icons.lock_outline,
            tone: ConversationPreviewTone.e2ee,
          ),
        _ => _unknownPreview(locale),
      },
    'marker' => switch (rest) {
        'sync_gap' => _view(
            t(L10nKeys.previewMarkerSyncGap),
            icon: Icons.history,
            tone: ConversationPreviewTone.muted,
            isItalic: true,
          ),
        'epoch_reset' => _view(
            t(L10nKeys.previewMarkerEpochReset),
            icon: Icons.sync,
            tone: ConversationPreviewTone.muted,
            isItalic: true,
          ),
        _ => _unknownPreview(locale),
      },
    _ => _unknownPreview(locale),
  };
}

ConversationPreviewView _parseCall(String rest, {required String locale}) {
  final parts = rest.split('|');
  if (parts.length != 4) return _unknownPreview(locale);
  final media = parts[0];
  final outcome = parts[1];
  final dir = parts[2];
  final durationSecs = int.tryParse(parts[3]);
  const validMedia = <String>{'audio', 'video', 'unk'};
  const validOutcome = <String>{'completed', 'missed', 'canceled', 'rejected', 'unk'};
  const validDir = <String>{'in', 'out', 'unk'};
  if (durationSecs == null ||
      durationSecs < 0 ||
      !validMedia.contains(media) ||
      !validOutcome.contains(outcome) ||
      !validDir.contains(dir)) {
    return _unknownPreview(locale);
  }
  final isVideo = media == 'video';
  final isOut = dir == 'out';
  final icon = switch (outcome) {
    'missed' => isOut
        ? (isVideo ? Icons.videocam_off_outlined : Icons.call_missed_outgoing)
        : (isVideo ? Icons.missed_video_call : Icons.call_missed),
    'canceled' => isVideo ? Icons.videocam_off_outlined : Icons.call_end,
    'rejected' => isVideo ? Icons.videocam_off_outlined : Icons.call_missed_outgoing,
    _ => isVideo ? Icons.videocam : Icons.call,
  };
  final tone = switch (outcome) {
    'missed' => isOut ? ConversationPreviewTone.muted : ConversationPreviewTone.alert,
    'canceled' => ConversationPreviewTone.muted,
    'rejected' => dir == 'in' ? ConversationPreviewTone.alert : ConversationPreviewTone.muted,
    _ => ConversationPreviewTone.normal,
  };
  final key = _callLabelKey(media: media, outcome: outcome, isOut: isOut);
  final base = L10nKeys.resolve(key, locale: locale);
  final hasDuration = outcome == 'completed' && durationSecs > 0;
  final text = hasDuration ? '$base · ${formatPreviewDurationSecs(durationSecs)}' : base;
  return _view(text, icon: icon, tone: tone, useTabularFigures: hasDuration);
}

String _callLabelKey({required String media, required String outcome, required bool isOut}) =>
    switch ((media, outcome)) {
      ('audio', 'missed') =>
        isOut ? L10nKeys.previewCallAudioUnanswered : L10nKeys.previewCallAudioMissed,
      ('audio', 'canceled') => L10nKeys.previewCallAudioCanceled,
      ('audio', 'rejected') => L10nKeys.previewCallAudioRejected,
      ('audio', _) => L10nKeys.previewCallAudioCompleted,
      ('video', 'missed') =>
        isOut ? L10nKeys.previewCallVideoUnanswered : L10nKeys.previewCallVideoMissed,
      ('video', 'canceled') => L10nKeys.previewCallVideoCanceled,
      ('video', 'rejected') => L10nKeys.previewCallVideoRejected,
      ('video', _) => L10nKeys.previewCallVideoCompleted,
      (_, 'missed') => isOut ? L10nKeys.previewCallGenericUnanswered : L10nKeys.callEventMissed,
      (_, 'canceled') => L10nKeys.callEventCanceled,
      (_, 'rejected') => L10nKeys.callEventRejected,
      _ => L10nKeys.callEventCompleted,
    };

ConversationPreviewView _parseMedia(String rest, {required String locale}) {
  final (mediaKind, rawTail) = _splitHead(rest);
  final tail = _sanitizeSafeTail(rawTail);
  String t(String k) => L10nKeys.resolve(k, locale: locale);
  String withTail(String k) => tail.isEmpty ? t(k) : '${t(k)}: $tail';
  return switch (mediaKind) {
    'image' => _view(withTail(L10nKeys.previewMediaImage), icon: Icons.image_outlined),
    'video' => _view(withTail(L10nKeys.previewMediaVideo), icon: Icons.videocam_outlined),
    'audio' => _view(withTail(L10nKeys.previewMediaAudio), icon: Icons.mic_none),
    'file' => _view(
        tail.isNotEmpty
            ? '${t(L10nKeys.previewMediaFilePrefix)}: $tail'
            : t(L10nKeys.previewMediaFileFallback),
        icon: Icons.attach_file,
      ),
    _ => _unknownPreview(locale),
  };
}

ConversationPreviewView _parseSys(String rest, {required String locale}) {
  final (eventKind, rawArg) = _splitHead(rest);
  final arg = _sanitizeSafeTail(rawArg);
  String t(String k) => L10nKeys.resolve(k, locale: locale);
  String argOr(String templ, String p, String fb) => arg.isNotEmpty
      ? L10nKeys.resolveParams(templ, <String, String>{p: arg}, locale: locale)
      : t(fb);

  final entry = switch (eventKind) {
    'created' => (Icons.group_outlined, t(L10nKeys.previewSysCreated)),
    'updated' => (
        Icons.group_outlined,
        argOr(L10nKeys.previewSysUpdatedTitle, 'title', L10nKeys.previewSysUpdatedFallback),
      ),
    'member_added' => (
        Icons.person_add_alt_1_outlined,
        argOr(L10nKeys.previewSysMemberAdded, 'name', L10nKeys.previewSysMemberAddedFallback),
      ),
    'member_removed' => (
        Icons.person_remove_outlined,
        argOr(L10nKeys.previewSysMemberRemoved, 'name', L10nKeys.previewSysMemberRemovedFallback),
      ),
    'role_changed' => (Icons.admin_panel_settings_outlined, t(L10nKeys.previewSysRoleChanged)),
    'other' => (Icons.group_outlined, t(L10nKeys.previewSysOther)),
    _ => null,
  };
  return entry == null
      ? _unknownPreview(locale)
      : _view(entry.$2, icon: entry.$1, tone: ConversationPreviewTone.muted);
}

ConversationPreviewView _view(
  String text, {
  IconData? icon,
  ConversationPreviewTone tone = ConversationPreviewTone.normal,
  bool isItalic = false,
  bool useTabularFigures = false,
}) =>
    ConversationPreviewView(
      text: text,
      searchableText: text,
      icon: icon,
      tone: tone,
      isItalic: isItalic,
      useTabularFigures: useTabularFigures,
    );

(String, String) _splitHead(String input) {
  final sep = input.indexOf('|');
  return sep < 0 ? (input, '') : (input.substring(0, sep), input.substring(sep + 1));
}

String _collapseSingleLine(String raw) =>
    raw.replaceAll(_unsafePreviewChars, ' ').replaceAll(_multiWhitespace, ' ').trim();

String _sanitizeSafeTail(String raw) {
  final cleaned = _collapseSingleLine(raw);
  return (cleaned.isEmpty || cleaned.startsWith('{') || looksLikeRawUuid(cleaned)) ? '' : cleaned;
}
