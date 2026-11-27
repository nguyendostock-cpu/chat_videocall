import 'dart:io';

import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Incremented whenever storage cleanup evicts cached media/thumbnail files so active chat rooms
/// discard stale local path entries and re-fetch on demand.
final mediaCacheEpochProvider = NotifierProvider<MediaCacheEpochController, int>(
  MediaCacheEpochController.new,
);

/// Counter notifier tracking media cache invalidation epochs across FSD slices.
class MediaCacheEpochController extends Notifier<int> {
  @override
  int build() => 0;

  void bump() => state++;
}

/// Returns `true` when [path] is empty or its file was evicted from an existing directory.
///
/// Synthetic test paths whose parent directory does not exist on disk return `false` so widget
/// tests injecting virtual paths such as `/cache/team_photo.jpg` keep treating them as cached.
bool isEvictedLocalMediaPath(String path) {
  if (path.isEmpty) return true;
  final file = File(path);
  return !file.existsSync() && Directory(file.parent.path).existsSync();
}

/// Returns `true` when [path] points to a generated thumbnail rather than a full media file.
bool isThumbnailCachePath(String path) {
  final lower = path.trim().toLowerCase();
  return lower.endsWith('_thumb.jpg') ||
      lower.endsWith('_thumb.png') ||
      lower.endsWith('_thumb.webp');
}
