import 'dart:typed_data';

import 'package:flutter/material.dart';

import '../core/file_types.dart';
import '../core/models.dart';
import '../services/ordo_service.dart';
import '../services/platform_service.dart';
import 'entry_visuals.dart';

/// 缩略图缓存与加载（图片走 Rust，视频走系统媒体框架）。
class ThumbnailProvider {
  ThumbnailProvider._();

  static final ThumbnailProvider instance = ThumbnailProvider._();

  final Map<String, Uint8List> _cache = {};
  final Map<String, Future<Uint8List?>> _pending = {};
  static const int _maxEntries = 400;

  Future<Uint8List?> get(
    String path,
    int maxPx, {
    int modified = 0,
    int size = 0,
  }) {
    final key = '$path|$maxPx|$modified|$size';
    final cached = _cache[key];
    if (cached != null) return Future.value(cached);
    final pending = _pending[key];
    if (pending != null) return pending;

    final future = _load(path, maxPx).then((bytes) {
      _pending.remove(key);
      if (bytes != null) _store(key, bytes);
      return bytes;
    });
    _pending[key] = future;
    return future;
  }

  void _store(String key, Uint8List bytes) {
    if (_cache.length >= _maxEntries) {
      _cache.remove(_cache.keys.first);
    }
    _cache[key] = bytes;
  }

  Future<Uint8List?> _load(String path, int maxPx) async {
    try {
      final base = path.split('/').last;
      final dot = base.lastIndexOf('.');
      final ext = dot >= 0 ? base.substring(dot + 1) : '';
      if (isVideoExtension(ext)) {
        return await PlatformService.videoThumbnail(path);
      }
      return await OrdoService.instance.thumbnail(path, maxPx);
    } catch (_) {
      return null;
    }
  }
}

/// 列表中的缩略图；加载失败或非图片/视频时回退为类型图标。
class ThumbnailImage extends StatefulWidget {
  const ThumbnailImage({
    super.key,
    required this.entry,
    required this.size,
    this.radius = 12,
  });

  final FileEntry entry;
  final double size;
  final double radius;

  @override
  State<ThumbnailImage> createState() => _ThumbnailImageState();
}

class _ThumbnailImageState extends State<ThumbnailImage> {
  Uint8List? _bytes;
  bool _requested = false;
  int _requestToken = 0;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_requested) return;
    _requested = true;
    _request();
  }

  @override
  void didUpdateWidget(covariant ThumbnailImage oldWidget) {
    super.didUpdateWidget(oldWidget);
    final old = oldWidget.entry;
    final next = widget.entry;
    if (old.path != next.path ||
        old.size != next.size ||
        old.modified != next.modified ||
        oldWidget.size != widget.size) {
      _requested = true;
      _bytes = null;
      _request();
    }
  }

  void _request() {
    final token = ++_requestToken;
    final maxPx = (widget.size * MediaQuery.of(context).devicePixelRatio)
        .round()
        .clamp(64, 512);
    final entry = widget.entry;
    ThumbnailProvider.instance
        .get(
          entry.path,
          maxPx,
          modified: entry.modified,
          size: entry.size,
        )
        .then((bytes) {
          if (!mounted || token != _requestToken) return;
          setState(() => _bytes = bytes);
        });
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final accent = colorForEntry(widget.entry, scheme);
    return Container(
      width: widget.size,
      height: widget.size,
      clipBehavior: Clip.antiAlias,
      decoration: BoxDecoration(
        color: accent.withValues(alpha: 0.15),
        borderRadius: BorderRadius.circular(widget.radius),
      ),
      child: _bytes != null
          ? Image.memory(
              _bytes!,
              fit: BoxFit.cover,
              gaplessPlayback: true,
              errorBuilder: (_, _, _) => Center(
                child: Icon(iconForEntry(widget.entry), color: accent),
              ),
            )
          : Center(child: Icon(iconForEntry(widget.entry), color: accent)),
    );
  }
}
