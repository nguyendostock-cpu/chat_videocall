import 'dart:async';

import 'package:chat_client/app/phase4_storage_gateway.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/features/storage/backup_transfer_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/storage/lan_transfer_progress_card.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';

class _MockChatPhase4Sdk extends Mock implements ChatPhase4Sdk {}

class _MockStorageBackupGateway extends Mock implements StorageBackupGateway {}

LanTransferProgressDto _senderDto({
  required String state,
  String sasCode = '',
  int completedChunks = 0,
  int totalChunks = 10,
}) {
  return LanTransferProgressDto(
    sessionId: 'lan-s1',
    direction: 'LAN_SEND',
    sasCode: sasCode,
    completedChunks: completedChunks,
    totalChunks: totalChunks,
    bytesTransferred: completedChunks * 65536,
    totalBytes: totalChunks * 65536,
    state: state,
    mergedMessages: 0,
    deduplicatedMessages: 0,
    tombstonesApplied: 0,
  );
}

void main() {
  group('LAN QR Sender vs Receiver separation & Live SAS polling (BLK-G3-P4-02)', () {
    test('FrbStorageBackupGateway keeps sender isolated from receiver and maps live status',
        () async {
      final sdk = _MockChatPhase4Sdk();
      const qrUri = 'chat-lan://v1/192.168.1.10:9444?s=lan-s1&k=abc';
      when(sdk.lanTransferStartSender).thenAnswer(
        (_) async => const LanTransferSessionDto(
          sessionId: 'lan-s1',
          qrPayload: qrUri,
          sasCode: '',
          listenAddr: '192.168.1.10:9444',
          totalChunks: 10,
          totalBytes: 655360,
        ),
      );
      final statuses = <LanTransferProgressDto>[
        _senderDto(state: 'WAITING_FOR_PEER'),
        _senderDto(state: 'PAIRED', sasCode: '482-915'),
        _senderDto(state: 'IN_PROGRESS', sasCode: '482-915', completedChunks: 4),
        _senderDto(state: 'COMPLETED', sasCode: '482-915', completedChunks: 10),
      ];
      var callIdx = 0;
      when(sdk.lanTransferGetSenderStatus).thenAnswer((_) async => statuses[callIdx++]);

      final gateway = FrbStorageBackupGateway(sdk);

      // Sender starts with empty SAS waiting for Device B
      final started = await gateway.startLanTransferSender();
      expect(started.role, LanTransferRole.sender);
      expect(started.phase, LanTransferPhase.awaitingSasConfirm);
      expect(started.sasCode, isEmpty);
      expect(started.qrModules, isNotEmpty);

      // Polling transitions: WAITING_FOR_PEER -> PAIRED -> IN_PROGRESS -> COMPLETED
      final waiting = await gateway.getLanTransferSenderStatus();
      expect(waiting.phase, LanTransferPhase.awaitingSasConfirm);
      expect(waiting.sasCode, isEmpty);
      expect(waiting.pairingUri, qrUri);
      expect(waiting.qrModules, isNotEmpty);

      final paired = await gateway.getLanTransferSenderStatus();
      expect(paired.phase, LanTransferPhase.awaitingSasConfirm);
      expect(paired.sasCode, '482-915');

      // Sender confirmLanSasAndTransfer(accepted: true) NEVER calls lanTransferStartReceiver
      final confirmed = await gateway.confirmLanSasAndTransfer(accepted: true).toList();
      expect(confirmed.single.role, LanTransferRole.sender);
      expect(confirmed.single.phase, LanTransferPhase.transferring);
      expect(confirmed.single.percent, 40);
      verifyNever(() => sdk.lanTransferStartReceiver(qrPayload: any(named: 'qrPayload')));

      final completed = await gateway.getLanTransferSenderStatus();
      expect(completed.phase, LanTransferPhase.completed);
      expect(completed.percent, 100);
    });

    test('FrbStorageBackupGateway receiver confirm calls lanTransferStartReceiver', () async {
      final sdk = _MockChatPhase4Sdk();
      const qrUri = 'chat-lan://v1/192.168.1.10:9444?s=lan-r1&k=xyz';
      when(() => sdk.lanTransferPrepareReceiver(qrPayload: qrUri)).thenAnswer(
        (_) async => const LanTransferSessionDto(
          sessionId: 'lan-r1',
          qrPayload: qrUri,
          sasCode: '482-915',
          listenAddr: '192.168.1.10:9444',
          totalChunks: 10,
          totalBytes: 655360,
        ),
      );
      when(() => sdk.lanTransferStartReceiver(qrPayload: qrUri)).thenAnswer(
        (_) async => const LanTransferProgressDto(
          sessionId: 'lan-r1',
          direction: 'LAN_RECV',
          sasCode: '482-915',
          completedChunks: 10,
          totalChunks: 10,
          bytesTransferred: 655360,
          totalBytes: 655360,
          state: 'COMPLETED',
          mergedMessages: 25,
          deduplicatedMessages: 2,
          tombstonesApplied: 1,
        ),
      );

      final gateway = FrbStorageBackupGateway(sdk);
      final prepared = await gateway.connectLanTransferReceiver(pairingUri: qrUri);
      expect(prepared.role, LanTransferRole.receiver);
      expect(prepared.sasCode, '482-915');

      final events = await gateway.confirmLanSasAndTransfer(accepted: true).toList();
      expect(events.last.role, LanTransferRole.receiver);
      expect(events.last.phase, LanTransferPhase.completed);
      expect(events.last.mergedMessages, 25);
      verify(() => sdk.lanTransferStartReceiver(qrPayload: qrUri)).called(1);
    });

    test('LanTransferController polls live sender SAS and stops cleanly on completion', () async {
      final gateway = _MockStorageBackupGateway();
      when(gateway.startLanTransferSender).thenAnswer(
        (_) async => const LanTransferSessionState(
          phase: LanTransferPhase.awaitingSasConfirm,
          pairingUri: 'chat-lan://v1/demo',
          qrMatrixSize: 2,
          qrModules: <bool>[true, false, false, true],
        ),
      );
      final pollResults = <LanTransferSessionState>[
        const LanTransferSessionState(
          phase: LanTransferPhase.awaitingSasConfirm,
          pairingUri: 'chat-lan://v1/demo',
          sasCode: '731-204',
        ),
        const LanTransferSessionState(
          phase: LanTransferPhase.completed,
          pairingUri: 'chat-lan://v1/demo',
          sasCode: '731-204',
          percent: 100,
          doneChunks: 10,
          totalChunks: 10,
        ),
      ];
      var idx = 0;
      when(gateway.getLanTransferSenderStatus).thenAnswer((_) async => pollResults[idx++]);

      final container = ProviderContainer(
        overrides: <Override>[storageBackupGatewayProvider.overrideWithValue(gateway)],
      );
      addTearDown(container.dispose);

      final notifier = container.read(lanTransferControllerProvider.notifier);
      await notifier.startSender();
      expect(container.read(lanTransferControllerProvider).sasCode, isEmpty);

      await notifier.refreshSenderStatus();
      final paired = container.read(lanTransferControllerProvider);
      expect(paired.sasCode, '731-204');
      expect(paired.qrModules, hasLength(4));

      await notifier.refreshSenderStatus();
      final done = container.read(lanTransferControllerProvider);
      expect(done.phase, LanTransferPhase.completed);
      expect(done.percent, 100);
    });

    testWidgets('LanTransferProgressCard displays waiting status when sender SAS is empty',
        (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: LanTransferProgressCard(
              session: const LanTransferSessionState(
                phase: LanTransferPhase.awaitingSasConfirm,
                pairingUri: 'chat-lan://v1/demo',
              ),
              onStartSender: () {},
              onConnectReceiver: (_) {},
              onConfirmSas: (_) {},
              onResumeFromCheckpoint: () {},
              onCancelAndRollback: () {},
            ),
          ),
        ),
      );

      expect(find.text(L10nKeys.resolve(L10nKeys.lanTransferWaitingPeer)), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.lanTransferSasLabel)), findsNothing);
    });
  });

  group('Low-storage LRU hook on media download (HRK-G3-P4-02)', () {
    test('ChatRoomController.downloadMedia triggers best-effort storage health check', () async {
      final sdk = MockChatCoreSdk();
      final storageGateway = _MockStorageBackupGateway();
      final events = StreamController<CoreEvent>.broadcast();
      addTearDown(events.close);
      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(
        () => sdk.getMessagesPage(
          conversationId: 'c-media',
          direction: PageDirection.before,
          limit: 50,
        ),
      ).thenAnswer((_) async => const <MessageDto>[]);
      when(() => sdk.downloadMediaFile('m-1')).thenAnswer((_) async => '/tmp/m-1.jpg');
      when(storageGateway.getStorageHealth)
          .thenAnswer((_) async => const StorageHealthState(freeBytes: 28 * 1024 * 1024));

      final container = ProviderContainer(
        overrides: <Override>[
          chatCoreSdkProvider.overrideWithValue(sdk),
          storageBackupGatewayProvider.overrideWithValue(storageGateway),
        ],
      );
      addTearDown(container.dispose);
      const args = ChatRoomArgs(conversationId: 'c-media');
      await Future<void>.delayed(Duration.zero);

      final path = await container.read(chatRoomProvider(args).notifier).downloadMedia('m-1');
      await Future<void>.delayed(Duration.zero);

      expect(path, '/tmp/m-1.jpg');
      verify(storageGateway.getStorageHealth).called(1);
    });

    testWidgets('ChatRoomPage refreshes StoragePressureController and shows LowStorageBanner',
        (tester) async {
      final sdk = MockChatCoreSdk();
      final storageGateway = _MockStorageBackupGateway();
      final events = StreamController<CoreEvent>.broadcast();
      addTearDown(events.close);
      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(
        () => sdk.markConversationRead(
          conversationId: any(named: 'conversationId'),
          seqId: any(named: 'seqId'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => sdk.getMessagesPage(
          conversationId: 'c-low',
          direction: PageDirection.before,
          limit: 50,
        ),
      ).thenAnswer(
        (_) async => const <MessageDto>[
          MessageDto(
            localRowId: 1,
            conversationId: 'c-low',
            senderId: 'u2',
            msgType: MessageTypeDto.media,
            seqId: 1,
            mediaId: 'm-big',
            media: MediaMetadataDto(
              mediaId: 'm-big',
              fileName: 'video.mp4',
              mimeType: 'video/mp4',
              sizeBytes: 1024000,
            ),
            sendStatus: 'SENT',
            createdAtMs: 1000,
          ),
        ],
      );
      when(() => sdk.downloadMediaFile('m-big')).thenAnswer((_) async => '/tmp/video.mp4');
      var lowDisk = false;
      when(storageGateway.getStorageHealth).thenAnswer(
        (_) async => StorageHealthState(
          freeBytes: (lowDisk ? 22 : 200) * 1024 * 1024,
          reclaimableMediaBytes: 64 * 1024 * 1024,
        ),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[
            chatCoreSdkProvider.overrideWithValue(sdk),
            storageBackupGatewayProvider.overrideWithValue(storageGateway),
          ],
          child: const MaterialApp(home: ChatRoomPage(conversationId: 'c-low')),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(LowStorageBanner), findsNothing);

      lowDisk = true;
      await tester.tap(find.text('video.mp4'));
      await tester.pumpAndSettle();

      expect(find.byType(LowStorageBanner), findsOneWidget);
      final container = ProviderScope.containerOf(tester.element(find.byType(ChatRoomPage)));
      expect(container.read(storagePressureControllerProvider).isLowStorage, isTrue);
    });
  });
}
