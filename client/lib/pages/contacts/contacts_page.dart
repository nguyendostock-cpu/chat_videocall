import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/features/settings/permission_health_controller.dart';
import 'package:chat_client/pages/contacts/edit_profile_dialog.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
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
  final _userSearchController = TextEditingController();
  final _inviteCodeController = TextEditingController();

  @override
  void dispose() {
    _userSearchController.dispose();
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
    final res = await showDialog<({String? displayName, String? avatarPath})>(
      context: context,
      builder: (_) => EditProfileDialog(initialDisplayName: profile.displayName),
    );
    if (res == null || !mounted) return;
    await ref
        .read(myProfileProvider.notifier)
        .updateProfile(displayName: res.displayName, avatarFilePath: res.avatarPath);
  }

  void _pushCallIfNeeded(String targetPath) {
    final router = GoRouter.maybeOf(context);
    if (router != null &&
        router.routerDelegate.currentConfiguration.uri.path != Uri.parse(targetPath).path) {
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
          return id != null
              ? null
              : (ref.read(safetyControllerProvider).errorMessage ?? 'Không thể gửi báo cáo.');
        },
        onBlockUser: () async {
          final ok = await safety.blockReportedUser(user.id);
          if (ok && mounted) await ref.read(blockedUsersProvider.notifier).refresh();
          return ok;
        },
      ),
    );
  }

  void _createDirectInvite() => unawaited(
        ref.read(inviteControllerProvider.notifier).createInvite(
              inviteType: InviteTypeDto.directContact,
              expiresInHours: 24,
              maxUses: 1,
            ),
      );

  @override
  Widget build(BuildContext context) {
    final health = ref.watch(permissionHealthProvider).value;
    final perm = ref.read(permissionHealthProvider.notifier);
    final sections = <(String, Widget)>[
      ('Hồ sơ cá nhân', _buildProfileCard(ref.watch(myProfileProvider))),
      ('Tìm người dùng', _buildSearchCard(context, ref.watch(userSearchProvider))),
      ('Mã mời kết nối', _buildInviteCard(context, ref.watch(inviteControllerProvider))),
      ('Người dùng đã chặn', _buildBlockedCard(ref.watch(blockedUsersProvider))),
    ];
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
                  vertical: AppSpacing.lg,
                ),
                children: <Widget>[
                  for (var i = 0; i < sections.length; i++) ...<Widget>[
                    if (i > 0) const SizedBox(height: AppSpacing.xl),
                    Padding(
                      padding: const EdgeInsets.only(bottom: AppSpacing.sm),
                      child: Text(sections[i].$1, style: Theme.of(context).textTheme.titleMedium),
                    ),
                    sections[i].$2,
                  ],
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

  Widget _paddedCard(Widget child, {double pad = AppSpacing.md}) => Card(
        margin: EdgeInsets.zero,
        child: Padding(padding: EdgeInsets.all(pad), child: child),
      );

  Widget _asyncAction(IconData icon, String tooltip, Future<void> Function() action) => IconButton(
        tooltip: tooltip,
        visualDensity: VisualDensity.compact,
        constraints: const BoxConstraints(minWidth: 34, minHeight: 34),
        padding: const EdgeInsets.all(6),
        onPressed: () => unawaited(action()),
        icon: Icon(icon, size: 20),
      );

  Widget _errorText(BuildContext context, String text) => Padding(
        padding: const EdgeInsets.only(top: AppSpacing.sm),
        child: Text(text, style: TextStyle(color: Theme.of(context).colorScheme.error)),
      );

  Widget _personTile(
    String name,
    String username,
    String seedId,
    Widget trailing, {
    double radius = 18,
    bool dense = true,
  }) =>
      ListTile(
        dense: dense,
        contentPadding: dense ? EdgeInsets.zero : null,
        leading: AppAvatar(displayName: name, seedId: seedId, radius: radius),
        title: Text(name, maxLines: 1, overflow: TextOverflow.ellipsis),
        subtitle: Text('@$username'),
        trailing: trailing,
      );

  Widget _buildProfileCard(AsyncValue<UserProfileDto> profileAsync) {
    final edit = _showEditProfileDialog;
    const pad = AppSpacing.lg;
    return switch (profileAsync) {
      AsyncLoading() => _paddedCard(const Center(child: AdaptiveLoadingIndicator()), pad: pad),
      AsyncError(:final error) => _paddedCard(Text(resolveCoreErrorMessage(error)), pad: pad),
      AsyncData(value: final p) => Card(
          margin: EdgeInsets.zero,
          child: _personTile(
            p.displayName,
            p.username,
            p.id,
            _asyncAction(Icons.edit_outlined, 'Chỉnh sửa hồ sơ', () => edit(p)),
            radius: 22,
            dense: false,
          ),
        ),
    };
  }

  Widget _buildSearchCard(BuildContext context, UserSearchState state) {
    final search = ref.read(userSearchProvider.notifier);
    final blocked = ref.read(blockedUsersProvider.notifier);
    final audioTip = L10nKeys.resolve(L10nKeys.callTitleAudio);
    final videoTip = L10nKeys.resolve(L10nKeys.callTitleVideo);
    final call = _startDirectCall;
    final chat = _startDirectChat;
    final report = _showReportUserDialog;
    return _paddedCard(
      Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          TextField(
            controller: _userSearchController,
            decoration: InputDecoration(
              hintText: 'Nhập @username hoặc tên...',
              prefixIcon: const Icon(Icons.search, size: 20),
              suffixIcon: IconButton(
                tooltip: 'Tìm người dùng',
                onPressed: () => unawaited(search.search(_userSearchController.text)),
                icon: const Icon(Icons.arrow_forward),
              ),
              isDense: true,
            ),
            onSubmitted: search.search,
          ),
          if (state.isLoading)
            const Padding(
              padding: EdgeInsets.only(top: AppSpacing.sm),
              child: LinearProgressIndicator(minHeight: 2),
            ),
          if (state.errorMessage != null) _errorText(context, state.errorMessage!),
          for (final u in state.results) ...<Widget>[
            const Divider(height: AppSpacing.md),
            _personTile(
              u.displayName,
              u.username,
              u.id,
              Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  _asyncAction(Icons.call_outlined, audioTip, () => call(u, CallMediaKind.audio)),
                  _asyncAction(
                    Icons.videocam_outlined,
                    videoTip,
                    () => call(u, CallMediaKind.video),
                  ),
                  _asyncAction(Icons.chat_bubble_outline, 'Nhắn tin 1-1', () => chat(u)),
                  _asyncAction(Icons.block, 'Chặn người dùng', () => blocked.blockUser(u.id)),
                  _asyncAction(Icons.flag_outlined, 'Báo cáo vi phạm', () => report(u)),
                ],
              ),
            ),
          ],
        ],
      ),
    );
  }

  Widget _buildInviteCard(BuildContext context, InviteState state) {
    final code = state.createdInvite?.code;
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
              Expanded(
                child: TextField(
                  controller: _inviteCodeController,
                  decoration: const InputDecoration(
                    labelText: 'Nhập mã mời để tham gia',
                    isDense: true,
                  ),
                ),
              ),
              const SizedBox(width: AppSpacing.sm),
              FilledButton(
                onPressed: state.isLoading ? null : _redeemInvite,
                child: const Text('Đổi mã'),
              ),
            ],
          ),
          if (state.errorMessage != null) _errorText(context, state.errorMessage!),
        ],
      ),
    );
  }

  Widget _buildBlockedCard(AsyncValue<List<BlockedUserDto>> blockedAsync) {
    final unblock = ref.read(blockedUsersProvider.notifier).unblockUser;
    return _paddedCard(
      switch (blockedAsync) {
        AsyncLoading() => const Center(child: AdaptiveLoadingIndicator()),
        AsyncError(:final error) => Text(resolveCoreErrorMessage(error)),
        AsyncData(:final value) when value.isEmpty => const Text('Danh sách chặn đang trống.'),
        AsyncData(:final value) => Column(
            children: <Widget>[
              for (var i = 0; i < value.length; i++) ...<Widget>[
                if (i > 0) const Divider(height: 1),
                _personTile(
                  value[i].displayName,
                  value[i].username,
                  value[i].userId,
                  TextButton(
                    onPressed: () => unawaited(unblock(value[i].userId)),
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
