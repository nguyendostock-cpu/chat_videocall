import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/call_history_event.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Renders a `MESSAGE_TYPE_CALL_EVENT` card inside the chat message timeline (`US-017`).
class CallEventBubble extends StatelessWidget {
  const CallEventBubble({
    required this.rawBody,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final String? rawBody;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final meta = CallHistoryEventMeta.parse(rawBody);
    final colors = Theme.of(context).colorScheme;
    final isMissedOrRejected =
        meta.outcome == CallHistoryOutcome.missed || meta.outcome == CallHistoryOutcome.rejected;

    final iconData = switch (meta.outcome) {
      CallHistoryOutcome.missed => Icons.call_missed,
      CallHistoryOutcome.rejected => Icons.call_missed_outgoing,
      CallHistoryOutcome.canceled => Icons.call_end,
      CallHistoryOutcome.completed =>
        meta.mediaKind == CallMediaKind.video ? Icons.videocam : Icons.call,
    };

    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Center(
        child: Card(
          color: isMissedOrRejected ? colors.errorContainer : colors.surfaceContainerHigh,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Icon(
                  iconData,
                  size: 18,
                  color: isMissedOrRejected ? colors.onErrorContainer : colors.primary,
                ),
                const SizedBox(width: 8),
                Text(
                  meta.formatSummary(locale: locale),
                  style: TextStyle(
                    color: isMissedOrRejected ? colors.onErrorContainer : colors.onSurface,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
