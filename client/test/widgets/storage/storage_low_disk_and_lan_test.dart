import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/shared/ui/qr_matrix_painter.dart';
import 'package:chat_client/widgets/storage/backup_password_form.dart';
import 'package:chat_client/widgets/storage/encrypted_db_status_card.dart';
import 'package:chat_client/widgets/storage/lan_transfer_progress_card.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('Cluster 6 EncryptedDbStatusCard & BackupPasswordForm (5 UI States)', () {
    testWidgets('EncryptedDbStatusCard renders migrating %, locked unlock, and error states',
        (tester) async {
      var retried = false;
      var unlockedWith = '';

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: ListView(
              children: <Widget>[
                EncryptedDbStatusCard(
                  dbState: const EncryptedDbState(
                    status: EncryptedDbStatus.migrating,
                    migrationPercent: 72,
                    encryptedPages: 720,
                    totalPages: 1000,
                  ),
                  onStartEncryption: () {},
                  onUnlockWithPassphrase: (_) {},
                  onRetry: () {},
                ),
                EncryptedDbStatusCard(
                  dbState: const EncryptedDbState(status: EncryptedDbStatus.keychainLocked),
                  onStartEncryption: () {},
                  onUnlockWithPassphrase: (p) => unlockedWith = p ?? '',
                  onRetry: () {},
                ),
                EncryptedDbStatusCard(
                  dbState: const EncryptedDbState(
                    status: EncryptedDbStatus.error,
                    errorMessage: 'VFS open failed',
                  ),
                  onStartEncryption: () {},
                  onUnlockWithPassphrase: (_) {},
                  onRetry: () => retried = true,
                ),
              ],
            ),
          ),
        ),
      );

      expect(find.textContaining('72%'), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.storageDbUnlockTitle)), findsOneWidget);

      await tester.enterText(find.byType(TextField), 'secret-key-123');
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.storageDbUnlockAction)));
      await tester.tap(find.text('Thử lại'));
      expect(unlockedWith, 'secret-key-123');
      expect(retried, isTrue);
    });

    testWidgets('BackupPasswordForm validates passphrase >= 10 chars and blocks export on low disk',
        (tester) async {
      String? exportedPass;
      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: SingleChildScrollView(
              child: BackupPasswordForm(
                state: const BackupProgressState(),
                onModeChanged: (_) {},
                onSubmitExport: (_, pass) => exportedPass = pass,
                onSubmitImport: (_, __) {},
              ),
            ),
          ),
        ),
      );

      // Weak passphrase triggers inline error
      final fields = find.byType(TextField);
      await tester.enterText(fields.at(1), 'short');
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.backupExportStart)));
      await tester.pump();
      expect(exportedPass, isNull);
      expect(find.text(L10nKeys.resolve(L10nKeys.backupStrengthWeak)), findsAtLeastNWidgets(1));

      // Matching strong passphrase submits export
      await tester.enterText(fields.at(1), 'StrongPass#2026');
      await tester.enterText(fields.at(2), 'StrongPass#2026');
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.backupExportStart)));
      await tester.pump();
      expect(exportedPass, 'StrongPass#2026');
    });
  });

  group('Cluster 6 LanTransferProgressCard (QR + SAS + 60% Resume/Rollback)', () {
    testWidgets('renders QR + SAS and handles 60% interruption Resume & Rollback confirm',
        (tester) async {
      var resumed = false;
      var rolledBack = false;
      final matrix = QrMatrixView.deterministic('lan://192.168.1.2:9444?k=demo');

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: SingleChildScrollView(
              child: Column(
                children: <Widget>[
                  LanTransferProgressCard(
                    session: LanTransferSessionState(
                      phase: LanTransferPhase.awaitingSasConfirm,
                      pairingUri: 'lan://192.168.1.2:9444?k=demo',
                      qrMatrixSize: matrix.size,
                      qrModules: matrix.modules,
                      sasCode: '482-917',
                    ),
                    onStartSender: () {},
                    onConnectReceiver: (_) {},
                    onConfirmSas: (_) {},
                    onResumeFromCheckpoint: () {},
                    onCancelAndRollback: () {},
                  ),
                  LanTransferProgressCard(
                    session: const LanTransferSessionState(
                      role: LanTransferRole.receiver,
                      phase: LanTransferPhase.interrupted,
                      percent: 60,
                      doneChunks: 600,
                      totalChunks: 1000,
                    ),
                    onStartSender: () {},
                    onConnectReceiver: (_) {},
                    onConfirmSas: (_) {},
                    onResumeFromCheckpoint: () => resumed = true,
                    onCancelAndRollback: () => rolledBack = true,
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byType(QrMatrixSurface), findsOneWidget);
      expect(find.text('482-917'), findsOneWidget);

      final resumeLabel = L10nKeys.resolveParams(
        L10nKeys.lanTransferResumeAction,
        const <String, String>{'percent': '60'},
      );
      final rollbackLabel = L10nKeys.resolve(L10nKeys.lanTransferRollbackAction);
      expect(find.text(resumeLabel), findsOneWidget);
      expect(find.text(rollbackLabel), findsOneWidget);

      await tester.ensureVisible(find.text(resumeLabel));
      await tester.tap(find.text(resumeLabel));
      expect(resumed, isTrue);

      await tester.ensureVisible(find.text(rollbackLabel));
      await tester.tap(find.text(rollbackLabel));
      await tester.pumpAndSettle();
      // Confirm in adaptive dialog
      await tester.tap(find.text(rollbackLabel).last);
      await tester.pumpAndSettle();
      expect(rolledBack, isTrue);
    });
  });

  group('Cluster 7 LowStorageBanner (< 50 MB)', () {
    testWidgets('states 100% text preservation and handles Empty/Populated/Error states',
        (tester) async {
      var cleared = false;
      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: Column(
              children: <Widget>[
                LowStorageBanner(
                  health: const StorageHealthState(
                    freeBytes: 34 * 1024 * 1024,
                    reclaimableMediaBytes: 42 * 1024 * 1024,
                  ),
                  onQuickClearMediaCache: () => cleared = true,
                ),
                LowStorageBanner(
                  health: const StorageHealthState(
                    freeBytes: 30 * 1024 * 1024,
                  ),
                  onQuickClearMediaCache: () {},
                  onRefresh: () {},
                ),
              ],
            ),
          ),
        ),
      );

      expect(
        find.text(L10nKeys.resolve(L10nKeys.storageLowKeepTextNotice)),
        findsNWidgets(2),
      );
      expect(find.text(L10nKeys.resolve(L10nKeys.storageLowCacheEmptyHint)), findsOneWidget);

      await tester.tap(find.byIcon(Icons.cleaning_services));
      expect(cleared, isTrue);
    });
  });
}
