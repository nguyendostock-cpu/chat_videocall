import 'dart:async';

import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Resolves user IDs from picked chips, falling back to comma-separated raw text when none picked.
List<String> resolvePickedUserIds({
  required List<UserProfileDto> selectedUsers,
  required String fallbackRawInput,
}) {
  if (selectedUsers.isNotEmpty) {
    return selectedUsers.map((u) => u.id).toList();
  }
  return fallbackRawInput
      .split(',')
      .map((entry) => entry.trim())
      .where((entry) => entry.isNotEmpty)
      .toList();
}

/// Interactive `@username` / display-name search picker with multi/single selection chips.
class UserSearchPickerPanel extends ConsumerStatefulWidget {
  const UserSearchPickerPanel({
    required this.selectedUsers,
    required this.onSelectionChanged,
    this.multiSelect = true,
    this.searchController,
    this.excludedUserIds = const <String>{},
    this.hintText = 'Tìm theo @username hoặc tên...',
    this.resultsMaxHeight = 200,
    super.key,
  });

  final List<UserProfileDto> selectedUsers;
  final ValueChanged<List<UserProfileDto>> onSelectionChanged;
  final bool multiSelect;
  final TextEditingController? searchController;
  final Set<String> excludedUserIds;
  final String hintText;
  final double resultsMaxHeight;

  @override
  ConsumerState<UserSearchPickerPanel> createState() => _UserSearchPickerPanelState();
}

class _UserSearchPickerPanelState extends ConsumerState<UserSearchPickerPanel> {
  static const Duration _debounceDuration = Duration(milliseconds: 250);

  TextEditingController? _ownedController;
  Timer? _debounceTimer;
  List<UserProfileDto> _results = const <UserProfileDto>[];
  bool _isLoading = false;
  bool _hasSearched = false;
  String? _errorMessage;
  int _searchToken = 0;

  TextEditingController get _controller =>
      widget.searchController ?? (_ownedController ??= TextEditingController());

  @override
  void dispose() {
    _debounceTimer?.cancel();
    _ownedController?.dispose();
    super.dispose();
  }

  void _onQueryChanged(String value) {
    _debounceTimer?.cancel();
    final trimmed = value.trim();
    if (trimmed.isEmpty) {
      setState(() {
        _searchToken++;
        _results = const <UserProfileDto>[];
        _isLoading = false;
        _hasSearched = false;
        _errorMessage = null;
      });
      return;
    }
    _debounceTimer = Timer(_debounceDuration, () {
      if (mounted) unawaited(_executeSearch(trimmed));
    });
  }

  Future<void> _executeSearch(String rawQuery) async {
    _debounceTimer?.cancel();
    final trimmed = rawQuery.trim();
    if (trimmed.isEmpty) return;
    final normalized =
        trimmed.startsWith('@') && trimmed.length > 1 ? trimmed.substring(1) : trimmed;
    final token = ++_searchToken;
    setState(() {
      _isLoading = true;
      _errorMessage = null;
    });
    try {
      final users = await ref.read(chatCoreSdkProvider).searchUsers(normalized);
      if (!mounted || token != _searchToken) return;
      final visible = users.where((u) => !widget.excludedUserIds.contains(u.id)).toList();
      setState(() {
        _results = visible;
        _hasSearched = true;
        _isLoading = false;
      });
    } on Object catch (error) {
      if (!mounted || token != _searchToken) return;
      setState(() {
        _errorMessage = resolveCoreErrorMessage(error);
        _hasSearched = true;
        _isLoading = false;
      });
    }
  }

  void _toggleUser(UserProfileDto user) {
    final alreadySelected = widget.selectedUsers.any((u) => u.id == user.id);
    if (alreadySelected) {
      widget.onSelectionChanged(
        widget.selectedUsers.where((u) => u.id != user.id).toList(),
      );
      return;
    }
    if (!widget.multiSelect) {
      widget.onSelectionChanged(<UserProfileDto>[user]);
      return;
    }
    widget.onSelectionChanged(<UserProfileDto>[...widget.selectedUsers, user]);
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        TextField(
          controller: _controller,
          textInputAction: TextInputAction.search,
          decoration: InputDecoration(
            hintText: widget.hintText,
            prefixIcon: const Icon(Icons.search, size: 20),
            suffixIcon: IconButton(
              tooltip: 'Tìm người dùng',
              onPressed: () => unawaited(_executeSearch(_controller.text)),
              icon: const Icon(Icons.arrow_forward, size: 18),
            ),
            isDense: true,
          ),
          onChanged: _onQueryChanged,
          onSubmitted: (value) => unawaited(_executeSearch(value)),
        ),
        if (widget.selectedUsers.isNotEmpty) ...<Widget>[
          const SizedBox(height: AppSpacing.sm),
          Wrap(
            spacing: AppSpacing.xs,
            runSpacing: AppSpacing.xs,
            children: <Widget>[
              for (final user in widget.selectedUsers)
                InputChip(
                  avatar: AppAvatar(
                    displayName: user.displayName,
                    seedId: user.id,
                    radius: 10,
                  ),
                  label: Text(
                    user.displayName.trim().isNotEmpty ? user.displayName : '@${user.username}',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                  onDeleted: () => _toggleUser(user),
                ),
            ],
          ),
        ],
        if (_isLoading) ...<Widget>[
          const SizedBox(height: AppSpacing.sm),
          const LinearProgressIndicator(minHeight: 2),
        ],
        const SizedBox(height: AppSpacing.sm),
        ConstrainedBox(
          constraints: BoxConstraints(maxHeight: widget.resultsMaxHeight),
          child: _buildResultsBody(colors, textTheme),
        ),
      ],
    );
  }

  Widget _buildResultsBody(ColorScheme colors, TextTheme textTheme) {
    if (_errorMessage != null) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: AppSpacing.sm),
        child: Text(
          _errorMessage!,
          style: textTheme.bodySmall?.copyWith(color: colors.error),
        ),
      );
    }
    if (!_hasSearched) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: AppSpacing.sm),
        child: Text(
          'Nhập @username hoặc tên để tìm và chọn người dùng.',
          style: textTheme.bodySmall,
        ),
      );
    }
    if (_results.isEmpty) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: AppSpacing.sm),
        child: Text(
          'Không tìm thấy người dùng phù hợp.',
          style: textTheme.bodySmall,
        ),
      );
    }
    return ListView.builder(
      shrinkWrap: true,
      itemCount: _results.length,
      itemBuilder: (context, index) {
        final user = _results[index];
        final selected = widget.selectedUsers.any((u) => u.id == user.id);
        return ListTile(
          dense: true,
          contentPadding: const EdgeInsets.symmetric(horizontal: AppSpacing.xs),
          leading: AppAvatar(
            displayName: user.displayName,
            seedId: user.id,
            radius: 18,
          ),
          title: Text(
            user.displayName,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          subtitle: Text(
            '@${user.username}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          trailing: Icon(
            selected ? Icons.check_circle : Icons.add_circle_outline,
            color: selected ? colors.primary : colors.onSurfaceVariant,
            size: 20,
          ),
          onTap: () => _toggleUser(user),
        );
      },
    );
  }
}
