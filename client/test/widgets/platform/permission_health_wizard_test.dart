import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('PermissionHealthWizardCard', () {
    testWidgets(
      'should highlight missing Android 14+ permissions and invoke settings callbacks',
      (tester) async {
        // Arrange
        var openedNotif = false;
        var openedFsi = false;
        var openedBattery = false;
        var refreshed = false;

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PermissionHealthWizardCard(
                health: const AndroidCallPermissionHealth(
                  isAndroid: true,
                  hasPostNotifications: false,
                  canUseFullScreenIntent: false,
                  isIgnoringBatteryOptimizations: false,
                ),
                onOpenNotificationSettings: () => openedNotif = true,
                onOpenFullScreenIntentSettings: () => openedFsi = true,
                onOpenBatterySettings: () => openedBattery = true,
                onRefresh: () => refreshed = true,
              ),
            ),
          ),
        );

        // Assert 3 missing items
        expect(
          find.text(L10nKeys.resolve(L10nKeys.permissionWizardStatusMissing)),
          findsNWidgets(3),
        );
        final openButtons = find.text(L10nKeys.resolve(L10nKeys.permissionWizardOpenSettings));
        expect(openButtons, findsNWidgets(3));

        // Act
        await tester.tap(openButtons.at(0));
        await tester.tap(openButtons.at(1));
        await tester.tap(openButtons.at(2));
        await tester.tap(find.byIcon(Icons.refresh));

        // Assert
        expect(openedNotif, isTrue);
        expect(openedFsi, isTrue);
        expect(openedBattery, isTrue);
        expect(refreshed, isTrue);
      },
    );

    testWidgets(
      'should show granted status and hide settings buttons when healthy',
      (tester) async {
      // Arrange
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: PermissionHealthWizardCard(
              health: const AndroidCallPermissionHealth(
                isAndroid: true,
                hasPostNotifications: true,
                canUseFullScreenIntent: true,
                isIgnoringBatteryOptimizations: true,
              ),
              onOpenNotificationSettings: () {},
              onOpenFullScreenIntentSettings: () {},
              onOpenBatterySettings: () {},
              onRefresh: () {},
            ),
          ),
        ),
      );

      // Assert
      expect(find.text(L10nKeys.resolve(L10nKeys.permissionWizardStatusOk)), findsNWidgets(3));
      expect(
        find.text(L10nKeys.resolve(L10nKeys.permissionWizardOpenSettings)),
        findsNothing,
      );
    });
  });
}
