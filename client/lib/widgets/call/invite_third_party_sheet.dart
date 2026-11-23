import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

export 'package:chat_client/entities/call/sfu_call_entities.dart' show InviteCandidateItem;

/// Sheet for inviting 3rd+ members into an active 1-1 P2P or SFU group call (`US-026`).
class InviteThirdPartySheet extends StatefulWidget {
  const InviteThirdPartySheet({
    required this.candidates,
    required this.onConfirmInvite,
    this.currentParticipantCount = 2,
    this.isActiveGroupCall = false,
    this.isSubmitting = false,
    this.errorMessage,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final List<InviteCandidateItem> candidates;
  final ValueChanged<List<String>> onConfirmInvite;
  final int currentParticipantCount;
  final bool isActiveGroupCall;
  final bool isSubmitting;
  final String? errorMessage;
  final String locale;

  @override
  State<InviteThirdPartySheet> createState() => _InviteThirdPartySheetState();
}

class _InviteThirdPartySheetState extends State<InviteThirdPartySheet> {
  final TextEditingController _searchController = TextEditingController();
  final Set<String> _selectedIds = <String>{};
  String _query = '';

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final maxInvitable = (kMaxSfuParticipants - widget.currentParticipantCount).clamp(0, 14);
    final filtered = widget.candidates.where((c) {
      if (_query.isEmpty) return true;
      final q = _query.toLowerCase();
      return c.displayName.toLowerCase().contains(q) || c.username.toLowerCase().contains(q);
    }).toList();
    final projectedTotal = widget.currentParticipantCount + _selectedIds.length;

    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                Expanded(
                  child: Text(
                    L10nKeys.resolve(
                      widget.isActiveGroupCall
                          ? L10nKeys.callGroupInviteMore
                          : L10nKeys.callGroupInviteSheetTitle,
                      locale: widget.locale,
                    ),
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                ),
                IconButton(
                  onPressed: () => Navigator.of(context).pop(),
                  icon: const Icon(Icons.close),
                ),
              ],
            ),
            if (!widget.isActiveGroupCall) ...<Widget>[
              const SizedBox(height: 6),
              DecoratedBox(
                decoration: BoxDecoration(
                  color: colors.secondaryContainer,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Padding(
                  padding: const EdgeInsets.all(10),
                  child: Text(
                    L10nKeys.resolve(L10nKeys.callGroupInviteKeepP2pNote, locale: widget.locale),
                    style: Theme.of(context)
                        .textTheme
                        .bodySmall
                        ?.copyWith(color: colors.onSecondaryContainer),
                  ),
                ),
              ),
            ],
            const SizedBox(height: 10),
            TextField(
              controller: _searchController,
              decoration: InputDecoration(
                prefixIcon: const Icon(Icons.search),
                hintText: L10nKeys.resolve(
                  L10nKeys.callGroupInviteSearchHint,
                  locale: widget.locale,
                ),
                border: const OutlineInputBorder(),
                isDense: true,
              ),
              onChanged: (value) => setState(() => _query = value.trim()),
            ),
            const SizedBox(height: 8),
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 240),
              child: ListView.builder(
                shrinkWrap: true,
                itemCount: filtered.length,
                itemBuilder: (_, index) {
                  final item = filtered[index];
                  final checked = _selectedIds.contains(item.userId);
                  final canSelect = checked || _selectedIds.length < maxInvitable;
                  return CheckboxListTile(
                    value: checked,
                    enabled: !widget.isSubmitting && canSelect,
                    title: Text(item.displayName),
                    subtitle: Text('@${item.username}'),
                    onChanged: (val) {
                      setState(() {
                        if (val == true && _selectedIds.length < maxInvitable) {
                          _selectedIds.add(item.userId);
                        } else {
                          _selectedIds.remove(item.userId);
                        }
                      });
                    },
                  );
                },
              ),
            ),
            if (widget.errorMessage != null) ...<Widget>[
              const SizedBox(height: 6),
              Text(
                widget.errorMessage!,
                style: Theme.of(context).textTheme.bodySmall?.copyWith(color: colors.error),
              ),
            ],
            const SizedBox(height: 8),
            Text(
              '${_selectedIds.length} / $maxInvitable  •  $projectedTotal/$kMaxSfuParticipants',
              style: Theme.of(context).textTheme.labelMedium?.copyWith(
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(height: 10),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: <Widget>[
                TextButton(
                  onPressed: widget.isSubmitting ? null : () => Navigator.of(context).pop(),
                  child: Text(L10nKeys.resolve(L10nKeys.callActionCancel, locale: widget.locale)),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: widget.isSubmitting || _selectedIds.isEmpty
                      ? null
                      : () => widget.onConfirmInvite(_selectedIds.toList()),
                  child: widget.isSubmitting
                      ? const SizedBox(
                          width: 16,
                          height: 16,
                          child: CircularProgressIndicator.adaptive(strokeWidth: 2),
                        )
                      : Text(
                          L10nKeys.resolve(
                            widget.isActiveGroupCall
                                ? L10nKeys.callGroupInviteMore
                                : L10nKeys.callGroupInviteSendAndUpgrade,
                            locale: widget.locale,
                          ),
                        ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
