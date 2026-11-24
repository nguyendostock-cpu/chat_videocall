import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/settings/transport_region_chip.dart';
import 'package:flutter/material.dart';

/// Settings card displaying QUIC/WSS transport, Mars Smart Heartbeat (`45s..300s`), and Geo-Region.
class TransportDiagnosticsCard extends StatelessWidget {
  const TransportDiagnosticsCard({
    required this.status,
    required this.onSelectRegion,
    required this.onRefresh,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final TransportRegionStatus status;
  final ValueChanged<String> onSelectRegion;
  final VoidCallback onRefresh;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final hbText = L10nKeys.resolveParams(
      L10nKeys.transportSmartHeartbeatLabel,
      <String, String>{'seconds': '${status.smartHeartbeatSecs}'},
      locale: locale,
    );
    final regionItems = <DropdownMenuItem<String>>[
      DropdownMenuItem<String>(
        value: 'auto',
        child: Text(
          L10nKeys.resolveParams(
            L10nKeys.mediaRegionAutoLabel,
            <String, String>{'region': status.activeRegionId},
            locale: locale,
          ),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
      ),
      for (final r in status.availableRegions)
        DropdownMenuItem<String>(
          value: r.regionId,
          child: Text(
            '${r.displayName} (${r.latencyMs} ms)',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontFeatures: <FontFeature>[FontFeature.tabularFigures()]),
          ),
        ),
    ];

    final currentValue = regionItems.any((e) => e.value == status.preferredRegionId)
        ? status.preferredRegionId
        : 'auto';

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.md),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                Expanded(
                  child: Text(
                    'Truyền tải QUIC & Vùng Media',
                    style: Theme.of(context).textTheme.titleSmall,
                  ),
                ),
                TransportRegionChip(status: status, locale: locale),
              ],
            ),
            const SizedBox(height: AppSpacing.sm),
            Text(
              hbText,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            if (status.isRelearningHeartbeat)
              Padding(
                padding: const EdgeInsets.only(top: 2),
                child: Text(
                  'Đang học lại chu kỳ NAT mạng hiện tại...',
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            const SizedBox(height: AppSpacing.md),
            Row(
              children: <Widget>[
                Expanded(
                  child: DropdownButtonFormField<String>(
                    key: ValueKey<String>(currentValue),
                    initialValue: currentValue,
                    isExpanded: true,
                    decoration: const InputDecoration(
                      labelText: 'Vùng Media SFU/TURN',
                      border: OutlineInputBorder(),
                      isDense: true,
                    ),
                    items: regionItems,
                    onChanged: status.isLoadingRegions
                        ? null
                        : (val) {
                            if (val != null) onSelectRegion(val);
                          },
                  ),
                ),
                const SizedBox(width: AppSpacing.sm),
                if (status.isLoadingRegions)
                  const AdaptiveLoadingIndicator(size: 20)
                else
                  IconButton(
                    tooltip: L10nKeys.resolve(L10nKeys.callActionRefresh, locale: locale),
                    onPressed: onRefresh,
                    icon: const Icon(Icons.refresh),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
