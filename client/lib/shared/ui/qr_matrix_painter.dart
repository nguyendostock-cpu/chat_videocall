import 'package:flutter/material.dart';

/// Zero-dependency QR matrix painter (`#0B0E14` modules on `#FFFFFF` with `>= 16dp` quiet zone)
/// ensuring 19.32:1 contrast across both Light and Dark themes (`ui-ux-design-system.md` §8.1).
class QrMatrixPainter extends CustomPainter {
  const QrMatrixPainter({
    required this.size,
    required this.modules,
  });

  final int size;
  final List<bool> modules;

  static const Color foregroundColor = Color(0xFF0B0E14);
  static const Color backgroundColor = Color(0xFFFFFFFF);
  static const double quietZoneDp = 16.0;

  @override
  void paint(Canvas canvas, Size canvasSize) {
    canvas.drawRect(Offset.zero & canvasSize, Paint()..color = backgroundColor);
    if (size <= 0 || modules.length < size * size) return;
    final cell = canvasSize.shortestSide / size;
    final paint = Paint()
      ..color = foregroundColor
      ..isAntiAlias = false;
    for (var row = 0; row < size; row++) {
      for (var col = 0; col < size; col++) {
        if (modules[row * size + col]) {
          canvas.drawRect(Rect.fromLTWH(col * cell, row * cell, cell, cell), paint);
        }
      }
    }
  }

  @override
  bool shouldRepaint(covariant QrMatrixPainter oldDelegate) {
    return oldDelegate.size != size || !identical(oldDelegate.modules, modules);
  }
}

/// Framed QR code surface enforcing a fixed `#FFFFFF` background and `>= 16dp` quiet zone.
class QrMatrixSurface extends StatelessWidget {
  const QrMatrixSurface({
    required this.matrixSize,
    required this.modules,
    required this.semanticLabel,
    this.dimension = 184.0,
    super.key,
  });

  final int matrixSize;
  final List<bool> modules;
  final String semanticLabel;
  final double dimension;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      image: true,
      label: semanticLabel,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: QrMatrixPainter.backgroundColor,
          borderRadius: BorderRadius.circular(8),
          border: Border.all(color: Theme.of(context).colorScheme.outlineVariant),
        ),
        child: Padding(
          padding: const EdgeInsets.all(QrMatrixPainter.quietZoneDp),
          child: SizedBox(
            width: dimension,
            height: dimension,
            child: CustomPaint(
              painter: QrMatrixPainter(size: matrixSize, modules: modules),
            ),
          ),
        ),
      ),
    );
  }
}
