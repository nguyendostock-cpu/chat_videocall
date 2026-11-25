import 'dart:async';

import 'package:chat_client/app/bootstrap.dart';
import 'package:chat_client/app/router.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/features/call/frb_sfu_call_gateway.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/features/settings/telemetry_transport_controller.dart';
import 'package:chat_client/features/storage/backup_transfer_controller.dart';
import 'package:chat_client/features/storage/encrypted_db_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/pages/storage/lan_qr_transfer_page.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/src/rust/api/dto.dart' as d;
import 'package:chat_client/src/rust/api/dto_auth.dart' as a;
import 'package:chat_client/src/rust/api/dto_chat.dart' as ch;
import 'package:chat_client/src/rust/api/dto_events.dart' as ev;
import 'package:chat_client/src/rust/api/dto_phase4.dart' as p4;
import 'package:chat_client/src/rust/frb_generated.dart' as gen;
import 'package:chat_client/widgets/e2ee/safety_number_grid.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/frb_sdk_fixtures.dart';

typedef _Reg = p4.MediaRegionOptionDto;
typedef _Nse = p4.NseSpoolIngestReportDto;
typedef _Exp = p4.BackupExportReportDto;
typedef _Imp = p4.BackupImportReportDto;
typedef _LanS = p4.LanTransferSessionDto;
typedef _LanP = p4.LanTransferProgressDto;
typedef _DbSt = p4.DbEncryptionStatusDto;
typedef _Mig = p4.DbEncryptionMigrationReportDto;
typedef _StP = p4.StoragePressureReportDto;
typedef _E2eS = p4.ConversationE2eeStatusDto;
typedef _Saf = p4.SafetyNumberDto;
typedef _TelS = p4.TelemetryStatusDto;
typedef _TrD = p4.TransportDiagnosticsDto;
typedef _MedR = p4.MediaRegionStatusDto;

const _digits60 = '12345 67890 12345 67890 12345 67890 12345 67890 12345 67890 12345 67890';
const _regions = <_Reg>[
  _Reg(regionId: 'eu-west', displayName: 'EU', latencyMs: 145, isHealthy: true),
];

BigInt _b(int n) => BigInt.from(n);
BigInt _mb(int n) => BigInt.from(n * 1024 * 1024);

_LanP _lanProg(String id, int done, String st, int merged) => _LanP(
      sessionId: id,
      direction: 'LAN_RECV',
      sasCode: '482-915',
      completedChunks: done,
      totalChunks: 10,
      bytesTransferred: _b(done * 65536),
      totalBytes: _b(655360),
      state: st,
      mergedMessages: _b(merged),
      deduplicatedMessages: _b(merged > 0 ? 3 : 0),
      tombstonesApplied: _b(merged > 0 ? 1 : 0),
    );

class _Phase4FakeRustLibApi extends Fake implements gen.RustLibApi {
  _Phase4FakeRustLibApi(this.events);

  final StreamController<ev.CoreEventEnvelope> events;
  int nseIngestCalls = 0;
  bool dbEncrypted = false, lowStorage = true, telemetryOptIn = false;
  bool aliceVerified = false, keyChangeAcked = false, desyncRecovered = false;
  String activeRegion = 'ap-southeast', preferredRegion = 'auto';
  final List<String> sfuControls = <String>[], closedProducers = <String>[];

  _Saf _aliceSafety() => _Saf(
        peerUserId: 'u-alice',
        peerDisplayName: 'Alice Trần',
        peerUsername: 'alice',
        numeric60Digits: _digits60,
        fingerprintHex: 'aabbccdd11223344',
        trustStatus: aliceVerified ? 'VERIFIED' : 'UNVERIFIED',
        isVerified: aliceVerified,
        verifiedAtMs: aliceVerified ? 1760000200 : null,
      );

  @override
  Future<void> crateApiSystemInitCoreSdk({required d.CoreInitConfig config}) async {}
  @override
  Future<a.AuthSessionDto?> crateApiAuthAuthRestoreSession() async => sampleOfflineFrbSession;
  @override
  Stream<ev.CoreEventEnvelope> crateApiSystemSubscribeEvents() => events.stream;
  @override
  Future<void> crateApiSystemOnAppLifecycleChanged({required d.AppLifecyclePhase state}) async {}
  @override
  Future<void> crateApiSystemOnNetworkChanged({required d.NetworkStatus status}) async {}
  @override
  Future<List<ch.ConversationSummaryDto>> crateApiConversationsListConversations({
    required int limit,
    Object? beforeMs,
  }) async =>
      <ch.ConversationSummaryDto>[sampleOfflineFrbConversation()];
  @override
  Future<_Nse> crateApiPhase4E2EeIngestIosNseSpool({String? spoolDirPath}) async {
    nseIngestCalls++;
    return const _Nse(filesScanned: 2, messagesIngested: 2, duplicatesSkipped: 0, filesDeleted: 2);
  }

  @override
  Future<_E2eS> crateApiPhase4E2EeE2EeGetConversationStatus({required String convId}) async =>
      _E2eS(
        conversationId: convId,
        e2EeEnabled: true,
        sframeEnabled: true,
        currentSframeEpoch: 1,
        hasUnackedKeyChange: !keyChangeAcked,
        hasDesyncedSessions: !desyncRecovered,
        safetyNumbers: <_Saf>[_aliceSafety()],
        activeKeyChanges: const <p4.E2eeKeyChangeNoticeDto>[],
        desyncMessageIds: desyncRecovered ? const <String>[] : const <String>['msg-desync-1'],
      );
  @override
  Future<_Saf> crateApiPhase4E2EeE2EeMarkIdentityVerified({
    required String convId,
    required String peerUserId,
    String? fingerprintHex,
  }) async {
    aliceVerified = keyChangeAcked = true;
    return _aliceSafety();
  }

  @override
  Future<void> crateApiPhase4E2EeE2EeAcknowledgeKeyChange({
    required String convId,
    required String peerUserId,
    String? peerDeviceId,
  }) async =>
      keyChangeAcked = true;
  @override
  Future<bool> crateApiPhase4E2EeE2EeRecoverDesyncSession({
    required String convId,
    required String messageOrPeerId,
  }) async =>
      desyncRecovered = true;
  @override
  Future<_DbSt> crateApiPhase4StorageGetLocalDbEncryptionStatus() async => _DbSt(
        isEncrypted: dbEncrypted,
        vfsScheme: dbEncrypted ? 'CHACHA20_HKDF_VFS_V1' : 'PLAINTEXT',
        schemaVersion: 2,
        keymetaVerified: dbEncrypted,
        isLocked: false,
        messageCount: _b(42),
      );
  @override
  Future<_Mig> crateApiPhase4StorageEnableEncryptedDb({String? keyHex}) async {
    dbEncrypted = true;
    return _Mig(
      migratedFromPlaintext: true,
      pagesEncrypted: _b(128),
      totalPages: _b(128),
      integrityOk: true,
      durationMs: _b(45),
    );
  }

  @override
  Future<_StP> crateApiPhase4StorageGetStorageHealth() async => _StP(
        availableBytes: _mb(lowStorage ? 24 : 180),
        thresholdBytes: _mb(50),
        lowStorageActive: lowStorage,
        freedBytes: _mb(lowStorage ? 0 : 96),
        remainingCacheBytes: _mb(lowStorage ? 96 : 0),
        textMessagesPreserved: true,
      );
  @override
  Future<_StP> crateApiPhase4StorageEvictMediaCacheForLowStorage() async {
    lowStorage = false;
    return crateApiPhase4StorageGetStorageHealth();
  }

  @override
  Future<_Exp> crateApiPhase4BackupExportEncryptedBackup({
    required String destPath,
    required String passphrase,
  }) async =>
      _Exp(archivePath: destPath, archiveSizeBytes: _b(8192), messageCount: _b(42), sha256Hex: 'a');
  @override
  Future<_Imp> crateApiPhase4BackupImportEncryptedBackup({
    required String srcPath,
    required String passphrase,
  }) async =>
      _Imp(
        importedMessages: _b(40),
        deduplicatedMessages: _b(2),
        tombstonesApplied: _b(1),
        ftsReindexed: true,
      );
  @override
  Future<_LanS> crateApiPhase4BackupLanTransferPrepareReceiver({required String qrPayload}) async =>
      _LanS(
        sessionId: 'lan-60pct',
        qrPayload: qrPayload,
        sasCode: '482-915',
        listenAddr: '127.0.0.1:41000',
        totalChunks: 10,
        totalBytes: _b(655360),
      );
  @override
  Future<_LanP> crateApiPhase4BackupLanTransferStartReceiver({required String qrPayload}) async =>
      _lanProg('lan-60pct', 6, 'PAUSED', 0);
  @override
  Future<_LanP> crateApiPhase4BackupLanTransferResume({
    required String sessionId,
    required String qrPayload,
  }) async =>
      _lanProg(sessionId, 10, 'COMPLETED', 42);
  @override
  Future<void> crateApiPhase4BackupLanTransferCancel({required String sessionId}) async {}
  @override
  Future<_TelS> crateApiPhase4TelemetryGetTelemetryStatus() async =>
      _TelS(optInEnabled: telemetryOptIn, sampleRateBps: 1000, queuedEvents: 0);
  @override
  Future<void> crateApiPhase4TelemetrySetTelemetryOptIn({required bool enabled}) async =>
      telemetryOptIn = enabled;
  @override
  Future<String> crateApiPhase4TelemetryGetTelemetrySamplePreview() async =>
      '{"schema_version":1,"platform":"WINDOWS","transport_mode":"QUIC","events":[{"event_kind":"SQLITE_HEALTH"}]}';
  @override
  Future<_TrD> crateApiPhase4TelemetryGetTransportDiagnostics() async => _TrD(
        activeTransport: 'QUIC',
        isUdpBlocked: false,
        smartHeartbeatSecs: 45,
        isRelearningHeartbeat: false,
        activeMediaRegion: activeRegion,
        preferredMediaRegion: preferredRegion,
        availableRegions: _regions,
      );
  @override
  Future<_MedR> crateApiPhase4TelemetrySetPreferredMediaRegion({String? region}) async {
    preferredRegion = region ?? 'auto';
    activeRegion = region ?? 'ap-southeast';
    return _MedR(
      preferredRegion: region,
      activeRegion: activeRegion,
      failoverApplied: false,
      fallbackRegions: const <String>['ap-southeast'],
      availableRegions: _regions,
    );
  }

  @override
  Future<String> crateApiCallsSfuSendControl({
    required String roomId,
    required String action,
    required String jsonParams,
  }) async {
    sfuControls.add('$roomId:$action:$jsonParams');
    return '{"closed":true}';
  }

  @override
  Future<void> crateApiCallsSfuCloseProducer({
    required String roomId,
    required String producerId,
  }) async =>
      closedProducers.add('$roomId:$producerId');
}

void main() {
  testWidgets(
    'Phase 4 E2E: E2EE, VFS/Backup/LAN 60%, LowStorage, Telemetry & CLOSE_PRODUCER',
    (tester) async {
      final events = StreamController<ev.CoreEventEnvelope>.broadcast();
      final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
      addTearDown(events.close);
      addTearDown(connectivity.close);
      final api = _Phase4FakeRustLibApi(events);
      final app = await bootstrapWidget(
        options: BootstrapOptions(
          sdkFactory: createBootstrapSdkFactory(api: api),
          storagePathsOverride: testDesktopPaths,
          connectivityStream: connectivity.stream,
        ),
      );
      await tester.pumpWidget(app);
      await tester.pumpAndSettle();
      expect(api.nseIngestCalls, 1);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pumpAndSettle();
      expect(api.nseIngestCalls, 2);
      final c = ProviderScope.containerOf(tester.element(find.byType(MaterialApp)));
      Future<void> go(String path) async {
        c.read(appRouterProvider).go(path);
        await tester.pumpAndSettle();
      }

      await go(AppRoutes.conversationSecurityPath('conv-e2ee'));
      expect(find.byType(SafetyNumberViewPage), findsOneWidget);
      expect(find.byType(SafetyNumberGrid), findsOneWidget);
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberMarkVerified)));
      await tester.pumpAndSettle();
      final e2ee = c.read(e2eeControllerProvider('conv-e2ee').notifier);
      expect(await e2ee.acceptKeyChange('u-alice'), isTrue);
      expect(await e2ee.requestResync('msg-desync-1', nowMs: 10000), isTrue);
      expect(api.aliceVerified && api.keyChangeAcked && api.desyncRecovered, isTrue);
      await go(AppRoutes.storageSecurity);
      expect(find.byType(StorageSecurityPage), findsOneWidget);
      expect(find.byType(LowStorageBanner), findsOneWidget);
      final sp = storagePressureControllerProvider;
      await c.read(sp.notifier).quickClearMediaCache();
      await tester.pumpAndSettle();
      expect(c.read(sp).isLowStorage, isFalse);
      expect(c.read(sp).textMessagesPreserved, isTrue);
      final edb = encryptedDbControllerProvider;
      await c.read(edb.notifier).startEncryptInPlace();
      expect(c.read(edb).status, EncryptedDbStatus.encrypted);
      final bt = backupTransferControllerProvider;
      await c.read(bt.notifier).startExport(outputPath: '/tmp/c.bak', passphrase: 'StrongPass!26');
      expect(c.read(bt).phase, BackupTransferPhase.completed);
      await c.read(bt.notifier).startImport(inputPath: '/tmp/c.bak', passphrase: 'StrongPass!26');
      expect(c.read(bt).mergedCount, 40);
      await go(AppRoutes.lanTransfer);
      expect(find.byType(LanQrTransferPage), findsOneWidget);
      final lt = lanTransferControllerProvider;
      await c.read(lt.notifier).connectReceiver('chat-lan://v1/demo');
      await c.read(lt.notifier).confirmSas(accepted: true);
      expect(c.read(lt).phase, LanTransferPhase.interrupted);
      expect(c.read(lt).percent, 60);
      await c.read(lt.notifier).resumeFromCheckpoint();
      expect(c.read(lt).phase, LanTransferPhase.completed);
      await c.read(lt.notifier).cancelAndRollback();
      expect(c.read(lt).existingDbIntact, isTrue);
      final tt = telemetryTransportControllerProvider;
      await c.read(tt.notifier).refresh();
      expect(c.read(tt).telemetry.telemetryEnabled, isFalse);
      await c.read(tt.notifier).setTelemetryOptIn(true);
      expect(c.read(tt).telemetry.telemetryEnabled, isTrue);
      final preview = await c.read(tt.notifier).loadSamplePreview();
      expect(preview, contains('SQLITE_HEALTH'));
      expect(preview, isNot(contains('u-alice')));
      await c.read(tt.notifier).setPreferredMediaRegion('eu-west');
      expect(c.read(tt).transport.transportMode, TransportModeKind.quic);
      expect(c.read(tt).transport.activeRegionId, 'eu-west');
      final frbSdk = c.read(chatCoreSdkProvider) as FrbChatCoreSdk;
      await FrbSfuCallGateway(frbSdk).closeProducer(roomId: 'sfu-r1', producerId: 'prod-scr-1');
      await frbSdk.sfuCloseProducer(roomId: 'sfu-r1', producerId: 'prod-cam-2');
      expect(api.sfuControls, contains('sfu-r1:CLOSE_PRODUCER:{"producer_id":"prod-scr-1"}'));
      expect(api.closedProducers, contains('sfu-r1:prod-cam-2'));
    },
  );
}
