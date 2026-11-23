import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/pages/chat/adaptive_shell_panes.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/chat/fts_search_page.dart';
import 'package:chat_client/pages/contacts/contacts_page.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:chat_client/widgets/chat/conversation_master_pane.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Platform-adaptive 1/2/3-pane workspace shell (`UI-D1`):
/// - `< 720px` (`Compact`): 1-column stack navigation
/// - `720..1099px` (`Medium`): `[72dp NavRail | 320dp Master | Detail]` + overlay Inspector sheet
/// - `>= 1100px` (`Expanded`): 3-pane with inline `[300dp GroupInspectorPanel]`
class AdaptiveWorkspaceShell extends ConsumerStatefulWidget {
  const AdaptiveWorkspaceShell({
    this.initialConversationId,
    this.initialIsGroup = false,
    this.initialNavIndex = 0,
    this.onStartGroupSfuCall,
    super.key,
  });

  final String? initialConversationId;
  final bool initialIsGroup;
  final int initialNavIndex;
  final VoidCallback? onStartGroupSfuCall;

  @override
  ConsumerState<AdaptiveWorkspaceShell> createState() => _AdaptiveWorkspaceShellState();
}

class _AdaptiveWorkspaceShellState extends ConsumerState<AdaptiveWorkspaceShell> {
  final _shellFocusNode = FocusNode();
  final _searchFocusNode = FocusNode();
  final _searchController = TextEditingController();

  late int _navIndex;
  String? _selectedConversationId;
  bool _selectedIsGroup = false;
  int? _selectedAnchorRowId;
  bool _inspectorOpen = false;
  bool _quickSearchOpen = false;
  String? _searchInitialQuery;

  @override
  void initState() {
    super.initState();
    _navIndex = widget.initialNavIndex;
    _selectedConversationId = widget.initialConversationId;
    _selectedIsGroup = widget.initialIsGroup;
    _inspectorOpen = widget.initialConversationId != null && widget.initialIsGroup;
  }

  @override
  void dispose() {
    _shellFocusNode.dispose();
    _searchFocusNode.dispose();
    _searchController.dispose();
    super.dispose();
  }

  void _selectConversation(ConversationSummaryDto conv, {int? anchorRowId}) {
    setState(() {
      _navIndex = 0;
      _selectedConversationId = conv.id;
      _selectedIsGroup = conv.isGroup;
      _selectedAnchorRowId = anchorRowId;
      _quickSearchOpen = false;
      final width = MediaQuery.sizeOf(context).width;
      if (AppBreakpoints.fromWidth(width) == WindowSizeClass.expanded && conv.isGroup) {
        _inspectorOpen = true;
      }
    });
  }

  void _handleQuickSearchShortcut(WindowSizeClass sizeClass) {
    if (sizeClass == WindowSizeClass.compact) {
      setState(() => _quickSearchOpen = true);
      return;
    }
    setState(() => _navIndex = 0);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _searchFocusNode.requestFocus();
    });
  }

  /// LIFO `Escape` priority: (1) Popup/Dialog via Navigator -> (2) Search -> (3) Inspector.
  void _handleEscapeShortcut() {
    final route = ModalRoute.of(context);
    if (route != null && !route.isCurrent) {
      Navigator.of(context).maybePop();
      return;
    }
    if (_quickSearchOpen || _searchFocusNode.hasFocus || _searchController.text.isNotEmpty) {
      _searchController.clear();
      _searchFocusNode.unfocus();
      _shellFocusNode.requestFocus();
      setState(() {
        _quickSearchOpen = false;
        _searchInitialQuery = null;
      });
      return;
    }
    if (_inspectorOpen) {
      setState(() => _inspectorOpen = false);
    }
  }

  Future<void> _showCreateConversationDialog() async {
    final result = await showDialog<({bool isGroup, String? title, List<String> memberIds})>(
      context: context,
      builder: (_) => const CreateConversationDialog(),
    );
    if (result == null || !mounted) return;
    final created = await ref.read(conversationListProvider.notifier).createConversation(
          isGroup: result.isGroup,
          memberUserIds: result.memberIds,
          title: result.title,
        );
    if (created != null && mounted) {
      _selectConversation(created);
    }
  }

  @override
  Widget build(BuildContext context) {
    final conversationsAsync = ref.watch(conversationListProvider);
    final connectionState = ref.watch(connectionStateProvider);

    return LayoutBuilder(
      builder: (context, constraints) {
        final sizeClass = AppBreakpoints.fromWidth(constraints.maxWidth);
        return CallbackShortcuts(
          bindings: <ShortcutActivator, VoidCallback>{
            const SingleActivator(LogicalKeyboardKey.keyK, control: true): () =>
                _handleQuickSearchShortcut(sizeClass),
            const SingleActivator(LogicalKeyboardKey.keyK, meta: true): () =>
                _handleQuickSearchShortcut(sizeClass),
            const SingleActivator(LogicalKeyboardKey.escape): _handleEscapeShortcut,
          },
          child: Focus(
            focusNode: _shellFocusNode,
            autofocus: true,
            child: sizeClass == WindowSizeClass.compact
                ? _buildCompactLayout(context, conversationsAsync, connectionState)
                : _buildMultiPaneLayout(
                    context,
                    sizeClass,
                    conversationsAsync,
                    connectionState,
                  ),
          ),
        );
      },
    );
  }

  Widget _buildMasterPane(
    BuildContext context,
    AsyncValue<List<ConversationSummaryDto>> conversationsAsync,
    ConnectionStateDto connectionState,
  ) {
    return ConversationMasterPane(
      conversationsAsync: conversationsAsync,
      connectionState: connectionState,
      selectedConversationId: _selectedConversationId,
      searchFocusNode: _searchFocusNode,
      searchController: _searchController,
      onSelectConversation: _selectConversation,
      onCreateConversation: () => unawaited(_showCreateConversationDialog()),
      onRefresh: () => ref.read(conversationListProvider.notifier).refresh(),
      onOpenFtsSearch: (q) => setState(() {
        _searchInitialQuery = q;
        _quickSearchOpen = true;
      }),
      onOpenInviteRedeem: () => setState(() => _navIndex = 1),
      onStartCallFromMenu: (conv) {
        if (conv.isGroup && widget.onStartGroupSfuCall != null) {
          widget.onStartGroupSfuCall!();
        } else {
          unawaited(
            ref.read(callControllerProvider.notifier).startOutgoingCall(
                  conversationId: conv.id,
                  peerUserId: conv.id,
                  peerDisplayName: conv.title,
                  mediaKind: CallMediaKind.video,
                ),
          );
        }
      },
      onOpenRoomDetails: (conv) {
        _selectConversation(conv);
        setState(() => _inspectorOpen = true);
      },
    );
  }

  Widget _buildCompactLayout(
    BuildContext context,
    AsyncValue<List<ConversationSummaryDto>> conversationsAsync,
    ConnectionStateDto connectionState,
  ) {
    if (_quickSearchOpen) {
      return FtsSearchPage(
        conversationId: _selectedConversationId,
        initialQuery: _searchInitialQuery,
        embeddedMode: true,
        onClose: () => setState(() => _quickSearchOpen = false),
        onSelectHit: (hit) => setState(() {
          _selectedConversationId = hit.conversationId;
          _selectedAnchorRowId = hit.localRowId;
          _quickSearchOpen = false;
        }),
      );
    }

    if (_navIndex == 0 && _selectedConversationId != null) {
      return ChatRoomPage(
        key: ValueKey<String>(_selectedConversationId!),
        conversationId: _selectedConversationId!,
        anchorRowId: _selectedAnchorRowId,
        isGroup: _selectedIsGroup,
        onStartGroupSfuCall: widget.onStartGroupSfuCall,
        onBackPressed: () => setState(() => _selectedConversationId = null),
        onOpenSearch: () => setState(() => _quickSearchOpen = true),
      );
    }

    final body = switch (_navIndex) {
      1 => const ContactsPage(embeddedMode: true),
      2 => FtsSearchPage(
          embeddedMode: true,
          onSelectHit: (hit) => setState(() {
            _navIndex = 0;
            _selectedConversationId = hit.conversationId;
            _selectedAnchorRowId = hit.localRowId;
          }),
        ),
      3 => const SettingsPage(embeddedMode: true),
      _ => _buildMasterPane(context, conversationsAsync, connectionState),
    };

    return Scaffold(
      body: SafeArea(child: body),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _navIndex,
        onDestinationSelected: (idx) => setState(() => _navIndex = idx),
        destinations: const <NavigationDestination>[
          NavigationDestination(icon: Icon(Icons.chat_bubble_outline), label: 'Chat'),
          NavigationDestination(icon: Icon(Icons.contacts_outlined), label: 'Danh bạ'),
          NavigationDestination(icon: Icon(Icons.search), label: 'Tìm FTS5'),
          NavigationDestination(icon: Icon(Icons.settings_outlined), label: 'Cài đặt'),
        ],
      ),
    );
  }

  Widget _buildMultiPaneLayout(
    BuildContext context,
    WindowSizeClass sizeClass,
    AsyncValue<List<ConversationSummaryDto>> conversationsAsync,
    ConnectionStateDto connectionState,
  ) {
    final showChatView = _navIndex == 0 && !_quickSearchOpen;

    final detailPane = switch (_navIndex) {
      1 => const ContactsPage(embeddedMode: true),
      2 => FtsSearchPage(
          embeddedMode: true,
          initialQuery: _searchInitialQuery,
          onSelectHit: (hit) => setState(() {
            _navIndex = 0;
            _selectedConversationId = hit.conversationId;
            _selectedAnchorRowId = hit.localRowId;
          }),
        ),
      3 => const SettingsPage(embeddedMode: true),
      _ when _quickSearchOpen => FtsSearchPage(
          conversationId: _selectedConversationId,
          initialQuery: _searchInitialQuery,
          embeddedMode: true,
          onClose: () => setState(() => _quickSearchOpen = false),
          onSelectHit: (hit) => setState(() {
            _selectedConversationId = hit.conversationId;
            _selectedAnchorRowId = hit.localRowId;
            _quickSearchOpen = false;
          }),
        ),
      _ when _selectedConversationId != null => ChatRoomPage(
          key: ValueKey<String>('${_selectedConversationId!}_${_selectedAnchorRowId ?? 0}'),
          conversationId: _selectedConversationId!,
          anchorRowId: _selectedAnchorRowId,
          isGroup: _selectedIsGroup,
          embeddedMode: true,
          onStartGroupSfuCall: widget.onStartGroupSfuCall,
          onToggleInspector: () => setState(() => _inspectorOpen = !_inspectorOpen),
          onOpenSearch: () => setState(() => _quickSearchOpen = true),
        ),
      _ => const EmptyWorkspaceDetail(),
    };

    final hasRoom = showChatView && _inspectorOpen && _selectedConversationId != null;
    final showInlineInspector = sizeClass == WindowSizeClass.expanded && hasRoom;
    final showOverlayInspector = sizeClass == WindowSizeClass.medium && hasRoom;

    final recentMedia = _selectedConversationId != null
        ? ref.watch(
            chatRoomProvider(
              ChatRoomArgs(
                conversationId: _selectedConversationId!,
                anchorRowId: _selectedAnchorRowId,
              ),
            ).select((s) => s.messages),
          )
        : const <MessageDto>[];

    return Scaffold(
      body: Stack(
        children: <Widget>[
          Row(
            children: <Widget>[
              AdaptiveWorkspaceNavRail(
                selectedIndex: _navIndex,
                onDestinationSelected: (idx) => setState(() {
                  _navIndex = idx;
                  _quickSearchOpen = false;
                }),
              ),
              const VerticalDivider(width: 1),
              if (_navIndex == 0) ...<Widget>[
                SizedBox(
                  width: AppSpacing.masterPaneWidth,
                  child: _buildMasterPane(context, conversationsAsync, connectionState),
                ),
                const VerticalDivider(width: 1),
              ],
              Expanded(child: detailPane),
              if (showInlineInspector) ...<Widget>[
                const VerticalDivider(width: 1),
                GroupInspectorPanel(
                  conversationId: _selectedConversationId!,
                  recentMediaMessages: recentMedia,
                  onClose: () => setState(() => _inspectorOpen = false),
                  onLeaveGroupCompleted: () => setState(() {
                    _inspectorOpen = false;
                    _selectedConversationId = null;
                  }),
                ),
              ],
            ],
          ),
          if (showOverlayInspector)
            MediumOverlayInspector(
              conversationId: _selectedConversationId!,
              recentMediaMessages: recentMedia,
              onClose: () => setState(() => _inspectorOpen = false),
              onLeaveGroupCompleted: () => setState(() {
                _inspectorOpen = false;
                _selectedConversationId = null;
              }),
            ),
        ],
      ),
    );
  }
}
