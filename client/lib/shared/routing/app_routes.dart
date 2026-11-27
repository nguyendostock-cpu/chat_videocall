import 'package:go_router/go_router.dart';

/// Canonical route path constants shared across `app/router.dart` and `pages/`.
abstract final class AppRoutes {
  static const String home = '/';
  static const String login = '/login';
  static const String register = '/register';
  static const String forgotPassword = '/forgot-password';
  static const String resetPassword = '/reset-password';
  static const String chatRoom = '/conversations/:conversationId';
  static const String groupDetails = '/conversations/:conversationId/details';
  static const String conversationSecurity = '/conversations/:conversationId/security';
  static const String search = '/search';
  static const String contacts = '/contacts';
  static const String settings = '/settings';
  static const String changePassword = '/settings/change-password';
  static const String devices = '/settings/devices';
  static const String storageSecurity = '/settings/storage-security';
  static const String storageManagement = '/settings/storage-management';
  static const String lanTransfer = '/settings/lan-transfer';
  static const String call = '/calls/:callId';

  static String callPath(String callId, {bool isGroup = false}) {
    final encodedId = Uri.encodeComponent(callId);
    return isGroup ? '/calls/$encodedId?group=1' : '/calls/$encodedId';
  }

  static String chatRoomPath(
    String conversationId, {
    int? anchorRowId,
    bool isGroup = false,
  }) {
    final encodedId = Uri.encodeComponent(conversationId);
    final query = <String>[
      if (anchorRowId != null) 'anchorRowId=$anchorRowId',
      if (isGroup) 'isGroup=true',
    ];
    if (query.isEmpty) {
      return '/conversations/$encodedId';
    }
    return '/conversations/$encodedId?${query.join('&')}';
  }

  static String groupDetailsPath(String conversationId) {
    return '/conversations/${Uri.encodeComponent(conversationId)}/details';
  }

  static String conversationSecurityPath(String conversationId) {
    return '/conversations/${Uri.encodeComponent(conversationId)}/security';
  }

  static String searchPath({String? conversationId}) {
    if (conversationId == null || conversationId.isEmpty) {
      return search;
    }
    return '$search?conversationId=${Uri.encodeComponent(conversationId)}';
  }
}

/// Resolves the active URI including imperative `router.push(...)` routes in `go_router`.
Uri currentRouterUri(GoRouter router) {
  final config = router.routerDelegate.currentConfiguration;
  if (config.isEmpty) return config.uri;
  final last = config.last;
  return last is ImperativeRouteMatch ? last.matches.uri : config.uri;
}
