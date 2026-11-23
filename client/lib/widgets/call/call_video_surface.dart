import 'package:flutter/material.dart';

/// Zero-copy native WebRTC video surface using Flutter [Texture] widgets (`US-019`).
///
/// Never copies raw bitmap frames across the Dart heap; renders GPU textures directly by ID.
class CallVideoSurface extends StatelessWidget {
  const CallVideoSurface({
    required this.peerDisplayName,
    required this.cameraEnabled,
    required this.audioFirstFallbackActive,
    this.remoteTextureId,
    this.localTextureId,
    super.key,
  });

  final String peerDisplayName;
  final bool cameraEnabled;
  final bool audioFirstFallbackActive;
  final int? remoteTextureId;
  final int? localTextureId;

  @override
  Widget build(BuildContext context) {
    final showRemoteTexture = !audioFirstFallbackActive && remoteTextureId != null;
    final showLocalPip = !audioFirstFallbackActive && cameraEnabled && localTextureId != null;
    final colors = Theme.of(context).colorScheme;

    return ColoredBox(
      color: colors.surfaceContainerHighest,
      child: Stack(
        fit: StackFit.expand,
        children: <Widget>[
          if (showRemoteTexture)
            Texture(textureId: remoteTextureId!)
          else
            Center(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  CircleAvatar(
                    radius: 44,
                    backgroundColor: colors.primaryContainer,
                    child: Icon(
                      Icons.person,
                      size: 44,
                      color: colors.onPrimaryContainer,
                    ),
                  ),
                  const SizedBox(height: 16),
                  Text(
                    peerDisplayName,
                    style: Theme.of(context).textTheme.headlineSmall,
                  ),
                ],
              ),
            ),
          if (showLocalPip)
            Positioned(
              top: 16,
              right: 16,
              width: 112,
              height: 156,
              child: ClipRRect(
                borderRadius: BorderRadius.circular(12),
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    border: Border.all(color: colors.outlineVariant, width: 2),
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: Texture(textureId: localTextureId!),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
