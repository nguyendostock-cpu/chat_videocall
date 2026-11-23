import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:chat_client/widgets/safety/delete_account_dialog.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

class _MockChatCallSdk extends Mock implements ChatCallSdk {}

class _MockCallKitBridge extends Mock implements CallKitBridge {}

class _MockAndroidCallBridge extends Mock implements AndroidCallBridge {}

class _MockDesktopNotificationBridge extends Mock implements DesktopNotificationBridge {}

class _MockWebRtcMediaBridge extends Mock implements WebRtcMediaBridge {}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() {
    registerFallbackValue(CallMediaKindDto.audio);
    registerFallbackValue(
      const CallMediaStateDto(
        micMuted: false,
        cameraEnabled: false,
        screenShareActive: false,
        audioFirstFallbackActive: false,
      ),
    );
    registerFallbackValue(const AbuseReportInputDto(reasonCode: 'SPAM'));
  });

  group('Phase 2 E2E: 1-1 P2P Call (Invite -> Answer -> Audio-First -> ICE Restart -> Hangup)', () {
    testWidgets(
      'should execute full 1-1 video call lifecycle with Texture rendering and banners',
      (tester) async {
        // Arrange
        final callSdk = _MockChatCallSdk();
        final callKit = _MockCallKitBridge();
        final androidCall = _MockAndroidCallBridge();
        final desktopNotify = _MockDesktopNotificationBridge();
        final webRtc = _MockWebRtcMediaBridge();
        final callEvents = StreamController<CallSignalEventDto>.broadcast();
        final callKitActions = StreamController<CallKitActionEvent>.broadcast();
        final androidEvents = StreamController<AndroidCallEvent>.broadcast();
        final desktopEvents = StreamController<DesktopNotificationEvent>.broadcast();
        addTearDown(() async {
          await callEvents.close();
          await callKitActions.close();
          await androidEvents.close();
          await desktopEvents.close();
        });

        when(callSdk.watchCallEvents).thenAnswer((_) => callEvents.stream);
        when(
          () => callSdk.updatePushTokens(
            pushToken: any(named: 'pushToken'),
            voipPushToken: any(named: 'voipPushToken'),
          ),
        ).thenAnswer((_) async {});
        when(() => callKit.actions).thenAnswer((_) => callKitActions.stream);
        when(() => androidCall.events).thenAnswer((_) => androidEvents.stream);
        when(() => desktopNotify.events).thenAnswer((_) => desktopEvents.stream);
        when(callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(
            ttlSecs: 43200,
            iceServers: <IceServerDto>[
              IceServerDto(urls: <String>['stun:turn.example:3478']),
              IceServerDto(
                urls: <String>['turns:turn.example:443?transport=tcp'],
                username: '1700000:u-alice',
                credential: 'ephemeral-hmac',
              ),
            ],
          ),
        );
        when(
          () => webRtc.createOffer(
            callId: any(named: 'callId'),
            videoEnabled: true,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer(
          (_) async => const WebRtcSessionResult(
            sdp: 'v=0-offer-e2e',
            localTextureId: 101,
            remoteTextureId: 202,
          ),
        );
        when(
          () => webRtc.rebindSession(
            fromCallId: any(named: 'fromCallId'),
            toCallId: 'call-e2e-1',
          ),
        ).thenAnswer((_) async => true);
        when(
          () => callSdk.callStart1to1(
            conversationId: 'conv-e2e-call',
            mediaKind: CallMediaKindDto.video,
            sdpOffer: 'v=0-offer-e2e',
          ),
        ).thenAnswer((_) async => 'call-e2e-1');
        when(
          () => callKit.reportOutgoingCall(
            callId: 'call-e2e-1',
            calleeName: 'Bob Nguyễn',
            hasVideo: true,
          ),
        ).thenAnswer((_) async {});
        when(
          () => callKit.setMuted(
            callId: 'call-e2e-1',
            muted: any(named: 'muted'),
          ),
        ).thenAnswer((_) async {});
        when(
          () => androidCall.registerTelecomConnection(
            callId: 'call-e2e-1',
            callerName: 'Bob Nguyễn',
            isOutgoing: true,
          ),
        ).thenAnswer((_) async => true);
        when(
          () => androidCall.startCallForegroundService(
            callId: 'call-e2e-1',
            hasVideo: true,
          ),
        ).thenAnswer((_) async {});
        when(
          () => webRtc.setRemoteDescription(
            callId: 'call-e2e-1',
            sdp: any(named: 'sdp'),
            isOffer: any(named: 'isOffer'),
          ),
        ).thenAnswer((_) async {});
        when(() => callKit.reportCallConnected(callId: 'call-e2e-1')).thenAnswer((_) async {});
        when(() => webRtc.createIceRestartOffer(callId: 'call-e2e-1'))
            .thenAnswer((_) async => 'v=0-restart-e2e');
        when(
          () => callSdk.callSendIceRestart(
            callId: 'call-e2e-1',
            sdp: 'v=0-restart-e2e',
            isAnswer: false,
          ),
        ).thenAnswer((_) async {});
        when(() => callSdk.callHangup(callId: 'call-e2e-1', reason: 'NORMAL'))
            .thenAnswer((_) async {});
        when(() => webRtc.disposeSession(callId: 'call-e2e-1')).thenAnswer((_) async {});
        when(() => callKit.endCall(callId: 'call-e2e-1', reason: any(named: 'reason')))
            .thenAnswer((_) async {});
        when(() => androidCall.dismissIncomingCallNotification(callId: 'call-e2e-1'))
            .thenAnswer((_) async => true);
        when(
          () => androidCall.endTelecomConnection(
            callId: 'call-e2e-1',
            reason: any(named: 'reason'),
          ),
        ).thenAnswer((_) async => true);
        when(() => androidCall.stopCallForegroundService(callId: 'call-e2e-1'))
            .thenAnswer((_) async {});

        final container = ProviderContainer(
          overrides: [
            chatCallSdkProvider.overrideWithValue(callSdk),
            callKitBridgeProvider.overrideWithValue(callKit),
            androidCallBridgeProvider.overrideWithValue(androidCall),
            desktopNotificationBridgeProvider.overrideWithValue(desktopNotify),
            webRtcMediaBridgeProvider.overrideWithValue(webRtc),
          ],
        );
        addTearDown(container.dispose);

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: const MaterialApp(home: CallPage(callId: 'call-e2e-1')),
          ),
        );

        // Act 1: Invite
        final callNotifier = container.read(callControllerProvider.notifier);
        final startedId = await callNotifier.startOutgoingCall(
          conversationId: 'conv-e2e-call',
          peerUserId: 'u-bob',
          peerDisplayName: 'Bob Nguyễn',
          mediaKind: CallMediaKind.video,
        );
        await tester.pumpAndSettle();

        expect(startedId, 'call-e2e-1');
        expect(find.byType(Texture), findsNWidgets(2));
        verify(
          () => webRtc.rebindSession(
            fromCallId: any(named: 'fromCallId'),
            toCallId: 'call-e2e-1',
          ),
        ).called(1);
        verify(
          () => androidCall.registerTelecomConnection(
            callId: 'call-e2e-1',
            callerName: 'Bob Nguyễn',
            isOutgoing: true,
          ),
        ).called(1);

        // Act 2: Remote Answer + Media Connected
        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-e2e-1',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-answer-e2e"}',
          ),
        );
        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-e2e-1',
            eventType: 'CONNECTED',
            payloadJson: '{}',
          ),
        );
        await tester.pumpAndSettle();
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);

        // Act 3: Audio-First Fallback -> shows banner and pauses Texture rendering
        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-e2e-1',
            eventType: 'AUDIO_FIRST_FALLBACK',
            payloadJson: '{"audio_first_fallback_active":true}',
          ),
        );
        await tester.pumpAndSettle();
        expect(find.text(L10nKeys.resolve(L10nKeys.callAudioFirstBanner)), findsOneWidget);
        expect(find.byType(Texture), findsNothing);

        // Act 4: ICE Restart on Wi-Fi <-> Cellular handover
        await container.read(callControllerProvider.notifier).triggerIceRestart();
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));
        expect(find.text(L10nKeys.resolve(L10nKeys.callReconnectingBanner)), findsWidgets);
        verify(
          () => callSdk.callSendIceRestart(
            callId: 'call-e2e-1',
            sdp: 'v=0-restart-e2e',
            isAnswer: false,
          ),
        ).called(1);

        // Act 5: Hangup via UI button -> ends call and disposes WebRTC + CallKit + Telecom + FGS
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        expect(container.read(callControllerProvider).phase, CallUiPhase.ended);
        verify(() => callSdk.callHangup(callId: 'call-e2e-1', reason: 'NORMAL')).called(1);
        verify(() => webRtc.disposeSession(callId: 'call-e2e-1')).called(1);
        verify(() => androidCall.dismissIncomingCallNotification(callId: 'call-e2e-1')).called(1);
        verify(() => androidCall.endTelecomConnection(callId: 'call-e2e-1', reason: 'NORMAL'))
            .called(1);
        verify(() => androidCall.stopCallForegroundService(callId: 'call-e2e-1')).called(1);
      },
    );
  });

  group('Phase 2 E2E: Store Safety (ReportAbuse + DeleteAccount)', () {
    testWidgets(
      'should report abuse, immediately block user, and enforce server-confirmed account deletion',
      (tester) async {
        // Arrange
        final coreSdk = _MockChatCoreSdk();
        final callSdk = _MockChatCallSdk();
        final events = StreamController<CoreEvent>.broadcast();
        addTearDown(events.close);
        when(() => coreSdk.events).thenAnswer((_) => events.stream);
        when(() => callSdk.reportAbuse(any())).thenAnswer((_) async => 'rep-e2e-42');
        when(() => coreSdk.blockUser('u-harasser')).thenAnswer((_) async {});
        when(() => callSdk.deleteAccount(currentPassword: 'bad-pw')).thenThrow(
          const CoreError(
            code: CoreErrorCode.forbidden,
            isRetryable: false,
            userHintKey: L10nKeys.errorForbidden,
          ),
        );
        when(() => callSdk.deleteAccount(currentPassword: 'correct-pw')).thenAnswer((_) async {});

        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-me', username: 'alice', displayName: 'Alice'),
          deviceId: 'dev-1',
        );
        final container = ProviderContainer(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            chatCallSdkProvider.overrideWithValue(callSdk),
            initialAuthSessionProvider.overrideWithValue(initialSession),
          ],
        );
        addTearDown(container.dispose);
        final sub = container.listen(sessionProvider, (_, __) {});
        addTearDown(sub.close);

        // Act 1: ReportAbuseDialog -> Submit -> Block User
        final safetyNotifier = container.read(safetyControllerProvider.notifier);
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: ReportAbuseDialog(
                  targetDisplayName: 'Harasser',
                  onSubmitReport: (reason, details) async {
                    final id = await safetyNotifier.submitReport(
                      reason: reason,
                      targetUserId: 'u-harasser',
                      details: details,
                    );
                    return id != null ? null : 'err';
                  },
                  onBlockUser: () => safetyNotifier.blockReportedUser('u-harasser'),
                ),
              ),
            ),
          ),
        );
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportSubmit)));
        await tester.pumpAndSettle();
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportBlockUser)));
        await tester.pumpAndSettle();

        verify(() => callSdk.reportAbuse(any())).called(1);
        verify(() => coreSdk.blockUser('u-harasser')).called(1);

        // Act 2: DeleteAccountDialog -> wrong password preserves session -> right password clears
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: DeleteAccountDialog(
                  onConfirmDelete: (password) async {
                    final ok = await safetyNotifier.deleteAccount(password);
                    return ok ? null : container.read(safetyControllerProvider).errorMessage;
                  },
                ),
              ),
            ),
          ),
        );
        await tester.enterText(find.byType(TextField), 'bad-pw');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();
        expect(container.read(authSessionProvider), isNotNull);

        await tester.enterText(find.byType(TextField), 'correct-pw');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();
        expect(container.read(authSessionProvider), isNull);
      },
    );
  });

  group('Phase 2 E2E: PermissionHealthWizardCard, platform_storage & Desktop Notifications', () {
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

    testWidgets(
      'should wire Android 14+ PermissionHealthWizardCard, filesDir MethodChannel & Desktop notify',
      (tester) async {
        // Arrange platform channels
        const storageChannel = MethodChannel('chat.videocall/platform_storage');
        const androidChannel = MethodChannel('chat.videocall/android_call');
        const desktopChannel = MethodChannel('chat.videocall/desktop_notify');
        final androidInvoked = <String>[];
        final desktopInvoked = <String>[];

        messenger.setMockMethodCallHandler(storageChannel, (call) async {
          if (call.method == 'getAppFilesDir') {
            return '/data/user/0/com.example.chat/files';
          }
          return null;
        });
        messenger.setMockMethodCallHandler(androidChannel, (call) async {
          androidInvoked.add(call.method);
          return switch (call.method) {
            'hasNotificationPermission' => true,
            'canUseFullScreenIntent' => false,
            'isIgnoringBatteryOptimizations' => false,
            _ => null,
          };
        });
        messenger.setMockMethodCallHandler(desktopChannel, (call) async {
          desktopInvoked.add(call.method);
          return null;
        });
        addTearDown(() {
          messenger.setMockMethodCallHandler(storageChannel, null);
          messenger.setMockMethodCallHandler(androidChannel, null);
          messenger.setMockMethodCallHandler(desktopChannel, null);
        });

        // Act 1: Resolve Android private filesDir (LOW-G3-R2-01)
        final paths = await resolveAppStoragePaths(
          platformOverride: ClientPlatform.android,
          ensureDirectoriesExist: false,
        );
        expect(paths.dbDirPath, '/data/user/0/com.example.chat/files/chat_videocall/db');

        // Act 2: Query Android 14+ permission health & drive PermissionHealthWizardCard
        final androidBridge = AndroidCallBridge(isAndroidOverride: true);
        addTearDown(androidBridge.dispose);
        final health = await androidBridge.checkPermissionHealth();
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PermissionHealthWizardCard(
                health: health,
                onOpenNotificationSettings: () {
                  unawaited(androidBridge.openNotificationSettings());
                },
                onOpenFullScreenIntentSettings: () {
                  unawaited(androidBridge.openFullScreenIntentSettings());
                },
                onOpenBatterySettings: () {
                  unawaited(androidBridge.openBatterySettings());
                },
                onRefresh: () {},
              ),
            ),
          ),
        );
        final openBtns = find.text(L10nKeys.resolve(L10nKeys.permissionWizardOpenSettings));
        expect(openBtns, findsNWidgets(2));
        await tester.tap(openBtns.at(0));
        await tester.tap(openBtns.at(1));
        await tester.pumpAndSettle();
        expect(
          androidInvoked,
          containsAll(<String>[
            'hasNotificationPermission',
            'openFullScreenIntentSettings',
            'openBatterySettings',
          ]),
        );

        // Act 3: Desktop incoming call notification respects DND & fires when allowed
        final desktopBridge = DesktopNotificationBridge();
        addTearDown(desktopBridge.dispose);
        final suppressed = await desktopBridge.notifyIncomingCall(
          callId: 'call-desk-1',
          conversationId: 'conv-1',
          callerName: 'Alice',
          hasVideo: true,
          activeConversationId: 'conv-1',
          isAppForeground: true,
          isDndEnabled: true,
        );
        final shown = await desktopBridge.notifyIncomingCall(
          callId: 'call-desk-2',
          conversationId: 'conv-2',
          callerName: 'Alice',
          hasVideo: false,
          activeConversationId: 'conv-1',
          isAppForeground: true,
          isDndEnabled: false,
        );
        expect(suppressed, isFalse);
        expect(shown, isTrue);
        expect(desktopInvoked, <String>['showIncomingCallNotification']);
      },
    );
  });
}
