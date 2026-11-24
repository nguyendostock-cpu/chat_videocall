import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/transport/telemetry_transport_gateway.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/pages/call/group_call_page.dart';
import 'package:chat_client/pages/chat/adaptive_workspace_shell.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/pages/storage/lan_qr_transfer_page.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/settings/telemetry_opt_in_card.dart';
import 'package:chat_client/widgets/settings/transport_region_chip.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockCoreSdk extends Mock implements ChatCoreSdk {}

class _MockE2eeGateway extends Mock implements E2eeGateway {}

class _MockStorageGateway extends Mock implements StorageBackupGateway {}

class _MockTelemetryGateway extends Mock implements TelemetryTransportGateway {}

class _FakeGroupCallCtrl extends GroupCallController {
  _FakeGroupCallCtrl(this._initial);
  final GroupCallSessionState _initial;

  @override
  GroupCallSessionState build() => _initial;

  @override
  void setPage(int page) {
    state = state.copyWith(currentPage: page);
  }

  @override
  void setViewportProfile(SfuViewportProfile profile) {
    state = state.copyWith(viewportProfile: profile);
  }
}

void main() {
  setUpAll(() {
    registerFallbackValue(PageDirection.before);
  });

  group('Phase 4 Breakpoints (390x844, 900x700, 1280x800) & Settings Telemetry Opt-In', () {
    late _MockCoreSdk sdk;
    late _MockE2eeGateway e2ee;
    late _MockStorageGateway storage;
    late _MockTelemetryGateway telemetry;
    late StreamController<CoreEvent> events;

    setUp(() {
      sdk = _MockCoreSdk();
      e2ee = _MockE2eeGateway();
      storage = _MockStorageGateway();
      telemetry = _MockTelemetryGateway();
      events = StreamController<CoreEvent>.broadcast();

      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(() => sdk.listConversations(limit: 50)).thenAnswer(
        (_) async => const <ConversationSummaryDto>[
          ConversationSummaryDto(
            id: 'g-sec',
            isGroup: true,
            title: 'Nhóm Bảo Mật GĐ4',
            unreadCount: 1,
            myRole: MemberRoleDto.owner,
          ),
        ],
      );
      when(
        () => sdk.getMessagesPage(
          conversationId: any(named: 'conversationId'),
          direction: any(named: 'direction'),
          limit: any(named: 'limit'),
          anchorRowId: any(named: 'anchorRowId'),
        ),
      ).thenAnswer((_) async => const <MessageDto>[]);
      when(() => sdk.getConversationDetails('g-sec')).thenAnswer(
        (_) async => const ConversationDetailDto(
          summary: ConversationSummaryDto(
            id: 'g-sec',
            isGroup: true,
            title: 'Nhóm Bảo Mật GĐ4',
            unreadCount: 1,
            myRole: MemberRoleDto.owner,
          ),
          members: <ConversationMemberDto>[
            ConversationMemberDto(
              userId: 'u-me',
              username: 'me',
              displayName: 'Lan Owner',
              role: MemberRoleDto.owner,
            ),
          ],
        ),
      );

      when(() => e2ee.getConversationSecurity(any())).thenAnswer(
        (_) async => const ConversationE2eeState(
          conversationId: 'g-sec',
          enabled: true,
          sframeEnabled: true,
        ),
      );
      const dbEncrypted = EncryptedDbState(status: EncryptedDbStatus.encrypted);
      when(() => storage.getEncryptedDbStatus()).thenAnswer((_) async => dbEncrypted);
      when(() => storage.getStorageHealth()).thenAnswer(
        (_) async => const StorageHealthState(
          freeBytes: 35 * 1024 * 1024,
          reclaimableMediaBytes: 40 * 1024 * 1024,
        ),
      );
      when(() => telemetry.getTelemetryOptIn()).thenAnswer((_) async => false);
      const sampleJson = kDefaultZeroPiiTelemetrySampleJson;
      when(() => telemetry.getTelemetrySamplePreview()).thenAnswer((_) async => sampleJson);
      when(() => telemetry.getTransportStatus()).thenAnswer(
        (_) async => const TransportRegionStatus(
          smartHeartbeatSecs: 180,
          availableRegions: <MediaRegionOption>[
            MediaRegionOption(
              regionId: 'ap-southeast',
              displayName: 'Singapore Edge',
              latencyMs: 24,
            ),
          ],
        ),
      );
    });

    tearDown(() async {
      await events.close();
    });

    for (final size in const <Size>[Size(390, 844), Size(900, 700), Size(1280, 800)]) {
      testWidgets('Layout ${size.width.toInt()}x${size.height.toInt()} fits', (tester) async {
        // Arrange
        tester.view.physicalSize = size;
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.reset);

        const session = AuthSessionDto(
          user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Lan Owner'),
          deviceId: 'dev-1',
        );

        await tester.pumpWidget(
          ProviderScope(
            key: ValueKey<String>('shell-${size.width}'),
            overrides: [
              chatCoreSdkProvider.overrideWithValue(sdk),
              initialAuthSessionProvider.overrideWithValue(session),
              e2eeGatewayProvider.overrideWithValue(e2ee),
              storageBackupGatewayProvider.overrideWithValue(storage),
              telemetryTransportGatewayProvider.overrideWithValue(telemetry),
            ],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const AdaptiveWorkspaceShell(
                initialConversationId: 'g-sec',
                initialIsGroup: true,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(LowStorageBanner), findsOneWidget);
        if (size.width >= 600) {
          expect(find.byType(TransportRegionChip), findsAtLeastNWidgets(1));
        }
        expect(tester.takeException(), isNull);

        if (size.width < 600) {
          await tester.pumpWidget(
            ProviderScope(
              key: ValueKey<String>('master-${size.width}'),
              overrides: [
                chatCoreSdkProvider.overrideWithValue(sdk),
                initialAuthSessionProvider.overrideWithValue(session),
                e2eeGatewayProvider.overrideWithValue(e2ee),
                storageBackupGatewayProvider.overrideWithValue(storage),
                telemetryTransportGatewayProvider.overrideWithValue(telemetry),
              ],
              child: MaterialApp(
                theme: AppTheme.light(),
                home: const AdaptiveWorkspaceShell(),
              ),
            ),
          );
          await tester.pumpAndSettle();
          expect(find.byType(TransportRegionChip), findsAtLeastNWidgets(1));
          expect(tester.takeException(), isNull);
        }

        // Also mount GroupCallPage with SFrame & TransportRegionChip at same breakpoint
        final fakeCall = _FakeGroupCallCtrl(
          const GroupCallSessionState(
            callId: 'c-sf',
            roomId: 'r-sf',
            conversationId: 'g-sec',
            roomTitle: 'Họp Nhóm Bảo Mật GĐ4 Rất Dài',
            phase: GroupCallPhase.active,
            localControls: CallMediaControlsState(),
            participants: <SfuParticipantView>[
              SfuParticipantView(userId: 'u-me', displayName: 'Lan'),
              SfuParticipantView(userId: 'u-2', displayName: 'Minh'),
            ],
          ),
        );
        await tester.pumpWidget(const SizedBox.shrink());
        await tester.pumpWidget(
          ProviderScope(
            key: ValueKey<String>('call-${size.width}'),
            overrides: [
              groupCallControllerProvider.overrideWith(() => fakeCall),
              e2eeGatewayProvider.overrideWithValue(e2ee),
              telemetryTransportGatewayProvider.overrideWithValue(telemetry),
            ],
            child: MaterialApp(
              theme: AppTheme.dark(),
              home: const GroupCallPage(conversationId: 'g-sec'),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.text(L10nKeys.resolve(L10nKeys.e2eeSframeBadgeLabel)), findsOneWidget);
        expect(find.byType(TransportRegionChip), findsOneWidget);
        expect(tester.takeException(), isNull);
      });
    }

    testWidgets('SettingsPage Telemetry Switch is OFF & previews Zero-PII JSON', (tester) async {
      // Arrange
      await tester.pumpWidget(
        ProviderScope(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(sdk),
            storageBackupGatewayProvider.overrideWithValue(storage),
            telemetryTransportGatewayProvider.overrideWithValue(telemetry),
          ],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: const SettingsPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert: Telemetry Switch defaults to false
      final switchTile = tester.widget<SwitchListTile>(
        find.descendant(
          of: find.byType(TelemetryOptInCard),
          matching: find.byType(SwitchListTile),
        ),
      );
      expect(switchTile.value, isFalse);

      // Act: Open Zero-PII JSON sample preview
      final previewBtn = find.text(L10nKeys.resolve(L10nKeys.telemetryPreviewAction));
      await tester.ensureVisible(previewBtn);
      await tester.tap(previewBtn);
      await tester.pumpAndSettle();

      expect(find.textContaining('"schema_version": 1'), findsOneWidget);
      expect(tester.takeException(), isNull);
    });

    testWidgets('StorageSecurityPage & LanQrTransferPage mount at 390x844', (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [storageBackupGatewayProvider.overrideWithValue(storage)],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: const StorageSecurityPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [storageBackupGatewayProvider.overrideWithValue(storage)],
          child: MaterialApp(
            theme: AppTheme.dark(),
            home: const LanQrTransferPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });
  });
}
