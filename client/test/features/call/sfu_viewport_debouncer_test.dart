import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/features/call/sfu_viewport_debouncer.dart';
import 'package:flutter_test/flutter_test.dart';

List<SfuParticipantView> _buildParticipants(int count) {
  return <SfuParticipantView>[
    for (var i = 0; i < count; i++)
      SfuParticipantView(
        userId: 'u-$i',
        displayName: 'User $i',
        producerId: 'prod-$i',
        audioConsumerId: 'aud-$i',
        videoConsumerId: 'vid-$i',
        cameraEnabled: true,
      ),
  ];
}

void main() {
  group('SfuViewportDebouncer (250 ms debounce, pagination & minimize pause)', () {
    testWidgets('should coalesce rapid page swipes and fire once after 250 ms', (tester) async {
      // Arrange
      final flushed = <SfuViewportPlan>[];
      final debouncer = SfuViewportDebouncer(onFlush: flushed.add);
      final participants = _buildParticipants(12);

      // Act: rapid swipe 0 -> 1 -> 2 within 180 ms
      debouncer.schedule(
        roomId: 'room-1',
        profile: SfuViewportProfile.mobile,
        requestedPage: 0,
        orderedParticipants: participants,
        isAppMinimized: false,
      );
      await tester.pump(const Duration(milliseconds: 80));
      debouncer.schedule(
        roomId: 'room-1',
        profile: SfuViewportProfile.mobile,
        requestedPage: 1,
        orderedParticipants: participants,
        isAppMinimized: false,
      );
      await tester.pump(const Duration(milliseconds: 100));
      debouncer.schedule(
        roomId: 'room-1',
        profile: SfuViewportProfile.mobile,
        requestedPage: 2,
        orderedParticipants: participants,
        isAppMinimized: false,
      );

      // Assert not yet flushed before 250 ms quiet window
      await tester.pump(const Duration(milliseconds: 249));
      expect(flushed, isEmpty);

      // Assert single coalesced flush on page 2 after 250 ms
      await tester.pump(const Duration(milliseconds: 1));
      expect(flushed, hasLength(1));
      expect(flushed.single.currentPage, 2);
      expect(flushed.single.totalPages, 3);
      expect(
        flushed.single.visibleProducerIds,
        <String>['prod-8', 'prod-9', 'prod-10', 'prod-11'],
      );
      expect(flushed.single.pausedProducerIds, hasLength(8));
      expect(flushed.single.preservedAudioConsumerIds, hasLength(12));
      debouncer.dispose();
    });

    testWidgets(
      'should pause all remote video producers on minimize while preserving all audio',
      (tester) async {
        // Arrange
        final flushed = <SfuViewportPlan>[];
        final debouncer = SfuViewportDebouncer(onFlush: flushed.add);
        final participants = _buildParticipants(10);

        // Act: minimize app
        debouncer.schedule(
          roomId: 'room-min',
          profile: SfuViewportProfile.desktop,
          requestedPage: 0,
          orderedParticipants: participants,
          isAppMinimized: true,
        );
        await tester.pump(const Duration(milliseconds: 250));

        // Assert: 0 visible video producers, 10 paused video, 10 active audio preserved
        expect(flushed, hasLength(1));
        expect(flushed.single.isAppMinimized, isTrue);
        expect(flushed.single.visibleProducerIds, isEmpty);
        expect(flushed.single.pausedProducerIds, hasLength(10));
        expect(flushed.single.preservedAudioConsumerIds, hasLength(10));

        // Act: restore foreground
        debouncer.schedule(
          roomId: 'room-min',
          profile: SfuViewportProfile.desktop,
          requestedPage: 0,
          orderedParticipants: participants,
          isAppMinimized: false,
        );
        await tester.pump(const Duration(milliseconds: 250));

        // Assert: desktop restores 9 visible video producers, pauses 1 off-page
        expect(flushed, hasLength(2));
        expect(flushed.last.visibleProducerIds, hasLength(9));
        expect(flushed.last.pausedProducerIds, <String>['prod-9']);
        debouncer.dispose();
      },
    );

    test('should enforce 200..=300 ms debounce invariant', () {
      // Arrange & Act & Assert
      expect(
        () => SfuViewportDebouncer(onFlush: (_) {}, debounceMs: 150),
        throwsAssertionError,
      );
      expect(
        () => SfuViewportDebouncer(onFlush: (_) {}, debounceMs: 350),
        throwsAssertionError,
      );
      final valid = SfuViewportDebouncer(onFlush: (_) {});
      expect(valid.debounceDuration, const Duration(milliseconds: 250));
      valid.dispose();
    });
  });
}
