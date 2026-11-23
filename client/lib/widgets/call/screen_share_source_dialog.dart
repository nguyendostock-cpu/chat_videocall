import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Source picker dialog for Windows (WGC + Per-Monitor DPI %), macOS, and Linux X11 (`US-028`).
class ScreenShareSourceDialog extends StatefulWidget {
  const ScreenShareSourceDialog({
    required this.sources,
    required this.onRefresh,
    required this.onStartShare,
    this.isLoading = false,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final List<ScreenShareSourceInfo> sources;
  final VoidCallback onRefresh;
  final ValueChanged<ScreenShareSourceInfo> onStartShare;
  final bool isLoading;
  final String locale;

  @override
  State<ScreenShareSourceDialog> createState() => _ScreenShareSourceDialogState();
}

class _ScreenShareSourceDialogState extends State<ScreenShareSourceDialog> {
  bool _showWindowsTab = false;
  String? _selectedId;

  @override
  void initState() {
    super.initState();
    if (widget.sources.isNotEmpty) {
      _selectedId = widget.sources.first.sourceId;
    }
  }

  @override
  void didUpdateWidget(covariant ScreenShareSourceDialog oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_selectedId == null && widget.sources.isNotEmpty) {
      _selectedId = widget.sources.first.sourceId;
    }
  }

  @override
  Widget build(BuildContext context) {
    final displays = widget.sources.where((s) => !s.isWindow).toList();
    final windows = widget.sources.where((s) => s.isWindow).toList();
    final currentList = _showWindowsTab ? windows : displays;
    final selected = widget.sources.where((s) => s.sourceId == _selectedId).firstOrNull ??
        currentList.firstOrNull;
    final colors = Theme.of(context).colorScheme;

    return AlertDialog(
      title: Text(L10nKeys.resolve(L10nKeys.screenShareSourceTitle, locale: widget.locale)),
      content: SizedBox(
        width: 520,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              DecoratedBox(
                decoration: BoxDecoration(
                  color: colors.secondaryContainer,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Padding(
                  padding: const EdgeInsets.all(10),
                  child: Text(
                    L10nKeys.resolve(L10nKeys.screenShareCrispTextHint, locale: widget.locale),
                    style: Theme.of(context)
                        .textTheme
                        .labelMedium
                        ?.copyWith(color: colors.onSecondaryContainer),
                  ),
                ),
              ),
              const SizedBox(height: 12),
              SegmentedButton<bool>(
                segments: <ButtonSegment<bool>>[
                  ButtonSegment<bool>(
                    value: false,
                    icon: const Icon(Icons.desktop_windows),
                    label: Text(
                      '${L10nKeys.resolve(L10nKeys.screenShareDisplaysTab, locale: widget.locale)} '
                      '(${displays.length})',
                    ),
                  ),
                  ButtonSegment<bool>(
                    value: true,
                    icon: const Icon(Icons.web_asset),
                    label: Text(
                      '${L10nKeys.resolve(L10nKeys.screenShareWindowsTab, locale: widget.locale)} '
                      '(${windows.length})',
                    ),
                  ),
                ],
                selected: <bool>{_showWindowsTab},
                onSelectionChanged: (values) {
                  setState(() {
                    _showWindowsTab = values.first;
                    final tabSources = _showWindowsTab ? windows : displays;
                    if (tabSources.isNotEmpty) {
                      _selectedId = tabSources.first.sourceId;
                    }
                  });
                },
              ),
              const SizedBox(height: 12),
              if (widget.isLoading)
                const Padding(
                  padding: EdgeInsets.symmetric(vertical: 28),
                  child: Center(child: CircularProgressIndicator.adaptive()),
                )
              else if (currentList.isEmpty)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 24),
                  child: Column(
                    children: <Widget>[
                      Text(
                        L10nKeys.resolve(L10nKeys.screenShareNoWindowsOpen, locale: widget.locale),
                        textAlign: TextAlign.center,
                      ),
                      const SizedBox(height: 8),
                      OutlinedButton.icon(
                        onPressed: widget.onRefresh,
                        icon: const Icon(Icons.refresh),
                        label: Text(
                          L10nKeys.resolve(L10nKeys.callActionRefresh, locale: widget.locale),
                        ),
                      ),
                    ],
                  ),
                )
              else
                Wrap(
                  spacing: 10,
                  runSpacing: 10,
                  children: <Widget>[
                    for (final source in currentList)
                      _SourceCard(
                        source: source,
                        selected: selected?.sourceId == source.sourceId,
                        onTap: () => setState(() => _selectedId = source.sourceId),
                      ),
                  ],
                ),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: widget.onRefresh,
          child: Text(L10nKeys.resolve(L10nKeys.callActionRefresh, locale: widget.locale)),
        ),
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(L10nKeys.resolve(L10nKeys.callActionCancel, locale: widget.locale)),
        ),
        FilledButton(
          onPressed: selected == null
              ? null
              : () {
                  Navigator.of(context).pop();
                  widget.onStartShare(selected);
                },
          child: Text(L10nKeys.resolve(L10nKeys.screenShareActionStart, locale: widget.locale)),
        ),
      ],
    );
  }
}

class _SourceCard extends StatelessWidget {
  const _SourceCard({
    required this.source,
    required this.selected,
    required this.onTap,
  });

  final ScreenShareSourceInfo source;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Semantics(
      button: true,
      selected: selected,
      label: '${source.title}, ${source.formattedResolution}, ${source.formattedDpiBadge}',
      child: InkWell(
        borderRadius: BorderRadius.circular(12),
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 220, maxWidth: 245, minHeight: 88),
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: selected ? colors.primaryContainer : colors.surfaceContainerLow,
              borderRadius: BorderRadius.circular(12),
              border: Border.all(
                color: selected ? colors.primary : colors.outlineVariant,
                width: selected ? 2 : 1,
              ),
            ),
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      Icon(
                        source.isWindow ? Icons.web_asset : Icons.desktop_windows,
                        size: 18,
                        color: colors.primary,
                      ),
                      const SizedBox(width: 6),
                      Expanded(
                        child: Tooltip(
                          message: source.title,
                          child: Text(
                            source.title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: Theme.of(context).textTheme.titleSmall,
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  Row(
                    children: <Widget>[
                      Expanded(
                        child: Text(
                          source.formattedResolution,
                          style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                          ),
                        ),
                      ),
                      DecoratedBox(
                        decoration: BoxDecoration(
                          color: colors.tertiaryContainer,
                          borderRadius: BorderRadius.circular(4),
                        ),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                          child: Text(
                            source.formattedDpiBadge,
                            style: Theme.of(context).textTheme.labelMedium?.copyWith(
                              color: colors.onTertiaryContainer,
                              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
