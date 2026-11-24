import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Compact `<= 22dp` transport & geo-region status pill (`QUIC • ap-southeast` / `WSS • region`).
/// Designed to sit inline without expanding headers or `SfuVideoGrid`.
class TransportRegionChip extends StatelessWidget {
  const TransportRegionChip({
    required this.status,
    this.locale = L10nKeys.localeVi,
    this.showProtocol = true,
    super.key,
  });

  final TransportRegionStatus status;
  final String locale;
  final bool showProtocol;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final isQuic = status.transportMode == TransportModeKind.quic;
    final protoText = L10nKeys.resolve(
      isQuic ? L10nKeys.transportBadgeQuic : L10nKeys.transportBadgeWss,
      locale: locale,
    );
    final region = status.activeRegionId.trim().isEmpty ? 'auto' : status.activeRegionId.trim();
    final chipText = showProtocol ? '$protoText • $region' : region;
    final spoken = locale == L10nKeys.localeEn
        ? 'Connected over $protoText transport, media region $region'
        : 'Kết nối giao thức $protoText, vùng media $region';

    return Tooltip(
      message: spoken,
      child: Semantics(
        label: spoken,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxHeight: 22),
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: semantic.transportBadgeContainer,
              borderRadius: BorderRadius.circular(AppRadii.pill),
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Icon(
                    isQuic ? Icons.bolt : Icons.shield_outlined,
                    size: 12,
                    color: semantic.onTransportBadgeContainer,
                  ),
                  const SizedBox(width: 3),
                  Flexible(
                    child: Text(
                      chipText,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.labelSmall?.copyWith(
                            color: semantic.onTransportBadgeContainer,
                            fontWeight: FontWeight.w600,
                          ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
