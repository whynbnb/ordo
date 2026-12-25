import 'package:flutter/material.dart';

import '../core/file_types.dart';
import '../core/format.dart';
import '../core/models.dart';
import '../services/ordo_service.dart';
import '../services/platform_service.dart';
import '../state/prefs_store.dart';
import '../state/recent_store.dart';
import 'archive_viewer.dart';
import 'browser_screen.dart';
import 'job_progress.dart';
import 'viewer_screen.dart';
import '../i18n/i18n.dart';
import 'snack.dart';

/// 打开一个条目：文件夹进入浏览；图片 / 音频 / 文本在应用内预览；其余交给系统。
///
/// 远程文件会先由 Rust 核心下载到本地缓存，再交给系统应用打开。
Future<void> openEntry(
  BuildContext context,
  FileEntry entry, {
  VoidCallback? onReturn,
}) async {
  if (entry.isDir) {
    RecentStore.instance.record(entry.path, entry.name, true);
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => BrowserScreen(path: entry.path, title: entry.name),
      ),
    );
    onReturn?.call();
    return;
  }

  RecentStore.instance.record(entry.path, entry.name, false);
  if (!isRemotePath(entry.path) && isSupportedArchive(entry.name)) {
    await Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) =>
            ArchiveViewerScreen(entry: entry, parentDir: parentOf(entry.path)),
      ),
    );
    onReturn?.call();
    return;
  }
  if (isPreviewableExtension(entry.extension)) {
    await Navigator.of(
      context,
    ).push(MaterialPageRoute<void>(builder: (_) => ViewerScreen(entry: entry)));
    onReturn?.call();
    return;
  }

  await openWithDefault(context, entry);
}

/// 交给外部应用打开：若该类型设置了默认应用则直接跳转，否则弹出选择器。
Future<void> openWithDefault(BuildContext context, FileEntry entry) async {
  var path = entry.path;
  if (isRemotePath(path)) {
    try {
      final cached = await runWithJobProgress(
        context,
        tr('正在下载「{name}」', {'name': entry.name}),
        (jobId) => OrdoService.instance.downloadToCache(path, jobId: jobId),
      );
      path = cached.path;
    } catch (error) {
      if (!_isCancelled(error) && context.mounted) {
        _snack(context, tr('打开失败：{error}', {'error': error}));
      }
      return;
    }
  }

  await PrefsStore.instance.loadIfNeeded();
  final target = PrefsStore.instance.targetFor(entry.extension);
  final ok = await PlatformService.openFile(
    path,
    mime: mimeOfExtension(entry.extension),
    package: target?.package,
    activity: target?.activity,
  );
  if (!ok && context.mounted) {
    _snack(context, tr('没有找到可以打开此文件的应用'));
  }
}

/// 分享文件；远程文件先下载到缓存再交给系统分享。
Future<void> shareEntry(BuildContext context, FileEntry entry) async {
  if (entry.isDir) {
    if (context.mounted) _snack(context, tr('暂不支持分享文件夹'));
    return;
  }
  var path = entry.path;
  if (isRemotePath(path)) {
    try {
      final cached = await runWithJobProgress(
        context,
        tr('正在下载「{name}」', {'name': entry.name}),
        (jobId) => OrdoService.instance.downloadToCache(path, jobId: jobId),
      );
      path = cached.path;
    } catch (error) {
      if (!_isCancelled(error) && context.mounted) {
        _snack(context, tr('分享失败：{error}', {'error': error}));
      }
      return;
    }
  }
  final ok = await PlatformService.shareFile(
    path,
    mime: mimeOfExtension(entry.extension),
  );
  if (!ok && context.mounted) _snack(context, tr('分享失败'));
}

void _snack(BuildContext context, String message) {
  showOrdoSnack(context, message);
}

/// 用户主动取消下载时不再提示「打开失败」。
bool _isCancelled(Object error) => '$error'.contains(tr('已取消'));
