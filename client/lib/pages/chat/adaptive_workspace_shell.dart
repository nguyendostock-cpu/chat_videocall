import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/call_invite_candidates_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/settings/telemetry_transport_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/chat/adaptive_workspace_layouts.dart';
import 'package:chat_client/pages/chat/fts_search_page.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:chat_client/widgets/chat/conversation_master_pane.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:chat_client/widgets/storage/storage_banner_host_scope.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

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

  void _pushCallPathIfNeeded(String targetPath) {
    final router = GoRouter.maybeOf(context);
    if (router != null && currentRouterUri(router).path != Uri.parse(targetPath).path) {
      unawaited(router.push(targetPath));
    }
  }

  bool _guardExistingCall(String conversationId) => handleActiveCallGuard(
        context,
        callState: ref.read(callControllerProvider),
        groupState: ref.read(groupCallControllerProvider),
        conversationId: conversationId,
        onNavigateCall: _pushCallPathIfNeeded,
      );

  Future<void> _startGroupSfuFromMenu(ConversationSummaryDto conv) async {
    if (_guardExistingCall(conv.id)) return;
    final safeTitle = safeConversationTitle(title: conv.title, isGroup: true);
    final joined = await ref
        .read(groupCallControllerProvider.notifier)
        .joinOrStartGroupCall(conversationId: conv.id, roomTitle: safeTitle);
    if (!mounted) return;
    final gs = ref.read(groupCallControllerProvider);
    if (!joined && gs.errorMessage != null && gs.errorMessage!.isNotEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(gs.errorMessage!)));
    }
  }

  Future<void> _startDirectCallFromMenu(ConversationSummaryDto conv) async {
    if (_guardExistingCall(conv.id)) return;
    var peerUserId = '';
    try {
      final detail = await ref.read(chatCoreSdkProvider).getConversationDetails(conv.id);
      final localUserId = ref.read(authSessionProvider)?.user.id ?? '';
      peerUserId = findDirectPeerUserId(detail: detail, localUserId: localUserId) ?? '';
    } on Object {
      // Keep empty peerUserId rather than misusing conversationId as userId.
    }
    if (!mounted) return;
    final callId = await ref.read(callControllerProvider.notifier).startOutgoingCall(
          conversationId: conv.id,
          peerUserId: peerUserId,
          peerDisplayName: safeConversationTitle(title: conv.title, isGroup: false),
          mediaKind: CallMediaKind.video,
        );
    if (!mounted || callId == null) return;
    _pushCallPathIfNeeded(AppRoutes.callPath(callId));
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
    final storageHealth = ref.watch(storagePressureControllerProvider);
    final transportStatus = ref.watch(
      telemetryTransportControllerProvider.select((s) => s.transport),
    );
    final totalUnreadCount = conversationsAsync.asData?.value.fold<int>(
          0,
          (sum, item) => sum + (item.unreadCount > 0 ? item.unreadCount : 0),
        ) ??
        0;
    final selectedId = _selectedConversationId;
    final recentMedia = selectedId == null
        ? const <MessageDto>[]
        : ref.watch(
            chatRoomProvider(
              ChatRoomArgs(conversationId: selectedId, anchorRowId: _selectedAnchorRowId),
            ).select((s) => s.messages),
          );

    return LayoutBuilder(
      builder: (context, constraints) {
        final sizeClass = AppBreakpoints.fromWidth(constraints.maxWidth);
        final masterPane = _buildMasterPane(conversationsAsync, connectionState, transportStatus);
        final searchPane = _buildSearchPane();
        final quickSearchPane = _buildSearchPane(quickSearch: true);

        final shellLayout = sizeClass == WindowSizeClass.compact
            ? AdaptiveCompactWorkspaceLayout(
                navIndex: _navIndex,
                quickSearchOpen: _quickSearchOpen,
                selectedConversationId: _selectedConversationId,
                selectedAnchorRowId: _selectedAnchorRowId,
                selectedIsGroup: _selectedIsGroup,
                totalUnreadCount: totalUnreadCount,
                masterPane: masterPane,
                searchPane: searchPane,
                quickSearchPane: quickSearchPane,
                onOpenConversation: _selectConversation,
                onStartGroupSfuCall: widget.onStartGroupSfuCall,
                onSelectNavIndex: (idx) => setState(() => _navIndex = idx),
                onBackFromRoom: () => setState(() => _selectedConversationId = null),
                onOpenQuickSearch: () => setState(() => _quickSearchOpen = true),
              )
            : AdaptiveMultiPaneWorkspaceLayout(
                sizeClass: sizeClass,
                navIndex: _navIndex,
                quickSearchOpen: _quickSearchOpen,
                inspectorOpen: _inspectorOpen,
                selectedConversationId: _selectedConversationId,
                selectedAnchorRowId: _selectedAnchorRowId,
                selectedIsGroup: _selectedIsGroup,
                totalUnreadCount: totalUnreadCount,
                recentMediaMessages: recentMedia,
                masterPane: masterPane,
                searchPane: searchPane,
                quickSearchPane: quickSearchPane,
                onOpenConversation: _selectConversation,
                onCreateConversation: () => unawaited(_showCreateConversationDialog()),
                onStartGroupSfuCall: widget.onStartGroupSfuCall,
                onSelectNavIndex: (idx) => setState(() {
                  _navIndex = idx;
                  _quickSearchOpen = false;
                }),
                onToggleInspector: () => setState(() => _inspectorOpen = !_inspectorOpen),
                onCloseInspector: () => setState(() => _inspectorOpen = false),
                onLeaveGroupCompleted: () => setState(() {
                  _inspectorOpen = false;
                  _selectedConversationId = null;
                }),
                onOpenQuickSearch: () => setState(() => _quickSearchOpen = true),
              );

        final showFallbackLowStorage =
            storageHealth.isLowStorage && !StorageBannerHostScope.isHosted(context);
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
            child: showFallbackLowStorage
                ? Column(
                    children: <Widget>[
                      LowStorageBanner(
                        health: storageHealth,
                        locale: resolveAppLocale(context),
                        onQuickClearMediaCache: () => unawaited(
                          ref
                              .read(storagePressureControllerProvider.notifier)
                              .quickClearMediaCache(),
                        ),
                        onRefresh: () => unawaited(
                          ref.read(storagePressureControllerProvider.notifier).refresh(),
                        ),
                        onOpenStorageDetails: () => unawaited(
                          Navigator.of(context).push(
                            MaterialPageRoute<void>(builder: (_) => const StorageSecurityPage()),
                          ),
                        ),
                      ),
                      Expanded(child: shellLayout),
                    ],
                  )
                : shellLayout,
          ),
        );
      },
    );
  }

  Widget _buildMasterPane(
    AsyncValue<List<ConversationSummaryDto>> conversationsAsync,
    ConnectionStateDto connectionState,
    TransportRegionStatus transportStatus,
  ) {
    return ConversationMasterPane(
      conversationsAsync: conversationsAsync,
      connectionState: connectionState,
      transportStatus: transportStatus,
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
      onStartCallFromMenu: _handleStartCallFromMenu,
      onOpenRoomDetails: (conv) {
        _selectConversation(conv);
        setState(() => _inspectorOpen = true);
      },
    );
  }

  void _handleStartCallFromMenu(ConversationSummaryDto conv) {
    if (conv.isGroup && widget.onStartGroupSfuCall != null) {
      widget.onStartGroupSfuCall!();
    } else if (conv.isGroup) {
      unawaited(_startGroupSfuFromMenu(conv));
    } else {
      unawaited(_startDirectCallFromMenu(conv));
    }
  }

  Widget _buildSearchPane({bool quickSearch = false}) => FtsSearchPage(
        conversationId: quickSearch ? _selectedConversationId : null,
        initialQuery: _searchInitialQuery,
        embeddedMode: true,
        onClose: quickSearch ? () => setState(() => _quickSearchOpen = false) : null,
        onSelectHit: (hit) => setState(() {
          _navIndex = 0;
          _selectedConversationId = hit.conversationId;
          _selectedAnchorRowId = hit.localRowId;
          _quickSearchOpen = false;
        }),
      );
}
