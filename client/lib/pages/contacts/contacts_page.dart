import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/features/settings/permission_health_controller.dart';
import 'package:chat_client/pages/contacts/edit_profile_dialog.dart';
import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_section_header.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:chat_client/widgets/contacts/contact_search_card.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ContactsPage extends ConsumerStatefulWidget {
  const ContactsPage({this.embeddedMode = false, this.onOpenConversation, super.key});

  final bool embeddedMode;
  final ValueChanged<ConversationSummaryDto>? onOpenConversation;

  @override
  ConsumerState<ContactsPage> createState() => _ContactsPageState();
}

class _ContactsPageState extends ConsumerState<ContactsPage> {
  final _inviteCodeController = TextEditingController();

  @override
  void dispose() {
    _inviteCodeController.dispose();
    super.dispose();
  }

  void _openConversation(ConversationSummaryDto conv) {
    if (widget.onOpenConversation != null) {
      widget.onOpenConversation!(conv);
      return;
    }
    if (GoRouter.maybeOf(context) != null) {
      unawaited(context.push(AppRoutes.chatRoomPath(conv.id, isGroup: conv.isGroup)));
    }
  }

  Future<void> _showEditProfileDialog(UserProfileDto profile) async {
    final bridge = ref.read(mediaPickerBridgeProvider);
    final res = await showDialog<({String? displayName, String? avatarPath})>(
      context: context,
      builder: (_) => EditProfileDialog(initialDisplayName: profile.displayName),
    );
    if (res == null) return;
    final avatarPath = res.avatarPath;
    try {
      if (!mounted) return;
      final notifier = ref.read(myProfileProvider.notifier);
      await notifier.updateProfile(displayName: res.displayName, avatarFilePath: avatarPath);
    } finally {
      if (avatarPath != null && avatarPath.isNotEmpty) {
        unawaited(bridge.cleanupStagingFile(avatarPath));
      }
    }
  }

  void _pushCallIfNeeded(String targetPath) {
    final router = GoRouter.maybeOf(context);
    if (router != null && currentRouterUri(router).path != Uri.parse(targetPath).path) {
      unawaited(router.push(targetPath));
    }
  }

  bool _guardActiveCall({String? conversationId, String? peerUserId}) => handleActiveCallGuard(
        context,
        callState: ref.read(callControllerProvider),
        groupState: ref.read(groupCallControllerProvider),
        conversationId: conversationId,
        peerUserId: peerUserId,
        onNavigateCall: _pushCallIfNeeded,
      );

  Future<ConversationSummaryDto?> _createDirectConv(String userId) => ref
      .read(conversationListProvider.notifier)
      .createConversation(isGroup: false, memberUserIds: <String>[userId]);

  Future<void> _startDirectChat(UserProfileDto user) async {
    final conv = await _createDirectConv(user.id);
    if (mounted && conv != null) _openConversation(conv);
  }

  Future<void> _startDirectCall(UserProfileDto user, CallMediaKind kind) async {
    if (_guardActiveCall(peerUserId: user.id)) return;
    final conv = await _createDirectConv(user.id);
    if (!mounted || conv == null) return;
    if (_guardActiveCall(conversationId: conv.id, peerUserId: user.id)) return;
    final callId = await ref.read(callControllerProvider.notifier).startOutgoingCall(
          conversationId: conv.id,
          peerUserId: user.id,
          peerDisplayName: user.displayName,
          mediaKind: kind,
        );
    if (mounted && callId != null) _pushCallIfNeeded(AppRoutes.callPath(callId));
  }

  Future<void> _redeemInvite() async {
    final conv =
        await ref.read(inviteControllerProvider.notifier).redeemInvite(_inviteCodeController.text);
    if (!mounted || conv == null) return;
    _inviteCodeController.clear();
    _openConversation(conv);
  }

  Future<void> _copyInviteCode(String code) async {
    await Clipboard.setData(ClipboardData(text: code));
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Đã sao chép mã mời')));
  }

  Future<void> _showReportUserDialog(UserProfileDto user) async {
    final safety = ref.read(safetyControllerProvider.notifier);
    await showDialog<void>(
      context: context,
      builder: (_) => ReportAbuseDialog(
        targetDisplayName: '${user.displayName} (@${user.username})',
        onSubmitReport: (r, d) async {
          final id = await safety.submitReport(reason: r, targetUserId: user.id, details: d);
          if (id != null) return null;
          return ref.read(safetyControllerProvider).errorMessage ?? 'Không thể gửi báo cáo.';
        },
        onBlockUser: () async {
          final ok = await safety.blockReportedUser(user.id);
          if (ok && mounted) await ref.read(blockedUsersProvider.notifier).refresh();
          return ok;
        },
      ),
    );
  }

  void _createDirectInvite() {
    unawaited(
      ref
          .read(inviteControllerProvider.notifier)
          .createInvite(inviteType: InviteTypeDto.directContact, expiresInHours: 24, maxUses: 1),
    );
  }

  @override
  Widget build(BuildContext context) {
    final health = ref.watch(permissionHealthProvider).value;
    final perm = ref.read(permissionHealthProvider.notifier);
    return Scaffold(
      appBar: AppBar(
        automaticallyImplyLeading: !widget.embeddedMode,
        title: const Text('Hồ sơ, Danh bạ & Chặn'),
      ),
      body: LayoutBuilder(
        builder: (context, constraints) => AdaptiveScrollbar(
          builder: (context, controller) => Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
              child: ListView(
                controller: controller,
                physics: AppBreakpoints.scrollPhysicsFor(context),
                padding: EdgeInsets.symmetric(
                  horizontal: AppBreakpoints.horizontalPaddingFor(constraints.maxWidth),
                  vertical: AppSpacing.sm,
                ),
                children: <Widget>[
                  ..._section(
                    'Hồ sơ cá nhân',
                    Icons.person_outline,
                    _buildProfileCard(context),
                    gap: false,
                  ),
                  ..._section(
                    'Tìm người dùng',
                    Icons.search,
                    ContactSearchCard(
                      onAudioCall: (u) => unawaited(_startDirectCall(u, CallMediaKind.audio)),
                      onVideoCall: (u) => unawaited(_startDirectCall(u, CallMediaKind.video)),
                      onChat: (u) => unawaited(_startDirectChat(u)),
                      onReport: (u) => unawaited(_showReportUserDialog(u)),
                    ),
                  ),
                  ..._section('Mã mời kết nối', Icons.link, _buildInviteCard(context)),
                  ..._section('Người dùng đã chặn', Icons.block, _buildBlockedCard()),
                  if (health != null && health.isAndroid && !health.allGranted) ...<Widget>[
                    const SizedBox(height: AppSpacing.xl),
                    PermissionHealthWizardCard(
                      health: health,
                      onOpenNotificationSettings: () => unawaited(perm.openNotificationSettings()),
                      onOpenFullScreenIntentSettings: () =>
                          unawaited(perm.openFullScreenIntentSettings()),
                      onOpenBatterySettings: () => unawaited(perm.openBatterySettings()),
                      onRefresh: () => unawaited(perm.refresh()),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _section(String title, IconData icon, Widget card, {bool gap = true}) => <Widget>[
        if (gap) const SizedBox(height: AppSpacing.md),
        AppSectionHeader(title: title, icon: icon),
        card,
      ];

  Widget _paddedCard(Widget child) => Card(
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: AppSpacing.md,
            vertical: AppSpacing.sm,
          ),
          child: child,
        ),
      );

  Widget _errorBanner(String msg) =>
      AppNoticeBanner(message: msg, tone: AppNoticeTone.error, liveRegion: true);

  Widget _personTile(
    String name,
    String username,
    String seedId,
    Widget trailing, {
    bool isProfile = false,
  }) =>
      ListTile(
        dense: !isProfile,
        contentPadding: isProfile ? null : EdgeInsets.zero,
        leading: AppAvatar(displayName: name, seedId: seedId, radius: isProfile ? 22 : 18),
        title: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis),
        subtitle: Text('@$username'),
        trailing: trailing,
      );

  Widget _buildProfileCard(BuildContext context) {
    final isCompact = AppBreakpoints.sizeClassOf(context) == WindowSizeClass.compact;
    final minTarget = isCompact ? AppSpacing.minTouchTarget : 34.0;
    return switch (ref.watch(myProfileProvider)) {
      AsyncLoading() => _paddedCard(const Center(child: AdaptiveLoadingIndicator())),
      AsyncError(:final error) => _paddedCard(_errorBanner(resolveCoreErrorMessage(error))),
      AsyncData(value: final p) => Card(
          child: _personTile(
            p.displayName,
            p.username,
            p.id,
            IconButton(
              tooltip: 'Chỉnh sửa hồ sơ',
              constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
              padding: isCompact ? EdgeInsets.zero : const EdgeInsets.all(6),
              onPressed: () => unawaited(_showEditProfileDialog(p)),
              icon: const Icon(Icons.edit_outlined, size: 20),
            ),
            isProfile: true,
          ),
        ),
    };
  }

  Widget _buildInviteCard(BuildContext context) {
    final state = ref.watch(inviteControllerProvider);
    final code = state.createdInvite?.code;
    const inputDeco = InputDecoration(labelText: 'Nhập mã mời để tham gia', isDense: true);
    return _paddedCard(
      Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Wrap(
            spacing: AppSpacing.md,
            runSpacing: AppSpacing.sm,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              FilledButton.icon(
                onPressed: state.isLoading ? null : _createDirectInvite,
                icon: const Icon(Icons.qr_code, size: 18),
                label: const Text('Tạo mã mời 1-1'),
              ),
              if (code != null)
                Chip(
                  backgroundColor: Theme.of(context).colorScheme.secondaryContainer,
                  label: SelectableText('Mã: $code'),
                  deleteIcon: const Icon(Icons.copy, size: 16),
                  deleteButtonTooltipMessage: 'Sao chép mã mời',
                  onDeleted: () => unawaited(_copyInviteCode(code)),
                ),
            ],
          ),
          const SizedBox(height: AppSpacing.md),
          Row(
            children: <Widget>[
              Expanded(child: TextField(controller: _inviteCodeController, decoration: inputDeco)),
              const SizedBox(width: AppSpacing.sm),
              FilledButton(
                onPressed: state.isLoading ? null : _redeemInvite,
                child: const Text('Đổi mã'),
              ),
            ],
          ),
          if (state.errorMessage != null) ...<Widget>[
            const SizedBox(height: AppSpacing.sm),
            _errorBanner(state.errorMessage!),
          ],
        ],
      ),
    );
  }

  Widget _buildBlockedCard() {
    final unblock = ref.read(blockedUsersProvider.notifier).unblockUser;
    return _paddedCard(
      switch (ref.watch(blockedUsersProvider)) {
        AsyncLoading() => const Center(child: AdaptiveLoadingIndicator()),
        AsyncError(:final error) => _errorBanner(resolveCoreErrorMessage(error)),
        AsyncData(:final value) when value.isEmpty => const AppEmptyState(
            icon: Icons.shield_outlined,
            title: 'Danh sách chặn đang trống.',
            compact: true,
          ),
        AsyncData(:final value) => Column(
            children: <Widget>[
              for (final u in value) ...<Widget>[
                if (u != value.first) const Divider(height: 1),
                _personTile(
                  u.displayName,
                  u.username,
                  u.userId,
                  TextButton(
                    onPressed: () => unawaited(unblock(u.userId)),
                    child: const Text('Bỏ chặn'),
                  ),
                ),
              ],
            ],
          ),
      },
    );
  }
}
