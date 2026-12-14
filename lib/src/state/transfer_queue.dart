import 'dart:async';

import 'package:flutter/foundation.dart';

import '../services/ordo_service.dart';
import '../services/platform_service.dart';
import '../i18n/i18n.dart';

enum TransferState { queued, running, done, failed, cancelled }

/// 一个后台传输任务。
class TransferTask {
  TransferTask({
    required this.id,
    required this.sources,
    required this.dest,
    required this.isMove,
  });

  final int id;
  List<String> sources;
  final String dest;
  final bool isMove;

  TransferState state = TransferState.queued;
  int jobId = 0;
  int done = 0;
  int total = 0;
  String? error;
  Future<void>? activeRun;

  String get label => isMove ? tr('移动') : tr('复制');
  String get activeLabel => isMove ? tr('正在移动') : tr('正在复制');
  double? get fraction => total > 0 ? (done / total).clamp(0.0, 1.0) : null;
}

/// 后台传输队列：串行执行复制 / 移动，离开页面后继续运行。
///
/// 任务失败或取消后保留在列表里，可重试（只重跑未完成的源）。
class TransferQueue extends ChangeNotifier {
  TransferQueue._();

  static final TransferQueue instance = TransferQueue._();

  final List<TransferTask> _tasks = <TransferTask>[];
  bool _running = false;
  int _nextId = 1;

  /// 每次有任务完成时自增，供界面刷新目标目录。
  final ValueNotifier<int> completed = ValueNotifier<int>(0);

  List<TransferTask> get tasks => List.unmodifiable(_tasks);

  int get activeCount => _tasks
      .where(
        (t) =>
            t.state == TransferState.queued ||
            t.state == TransferState.running,
      )
      .length;

  int enqueue(List<String> sources, String dest, {required bool isMove}) {
    final task = TransferTask(
      id: _nextId++,
      sources: List.of(sources),
      dest: dest,
      isMove: isMove,
    );
    _tasks.insert(0, task);
    notifyListeners();
    _pump();
    return task.id;
  }

  Future<void> _pump() async {
    if (_running) return;
    _running = true;
    try {
      while (true) {
        TransferTask? next;
        for (final task in _tasks) {
          if (task.state == TransferState.queued) {
            next = task;
            break;
          }
        }
        if (next == null) break;
        final run = _run(next);
        next.activeRun = run;
        await run;
        next.activeRun = null;
      }
    } finally {
      _running = false;
      notifyListeners();
      PlatformService.transferDone();
    }
  }

  Future<void> _run(TransferTask task) async {
    final service = OrdoService.instance;
    task.state = TransferState.running;
    task.error = null;
    Timer? timer;
    var jobId = 0;
    try {
      jobId = service.jobCreate();
      task.jobId = jobId;
      notifyListeners();
      PlatformService.transferNotify(
        task.activeLabel,
        tr('{p0} 项 → {p1}', {'p0': task.sources.length, 'p1': task.dest}),
        -1,
      );

      timer = Timer.periodic(const Duration(milliseconds: 300), (_) {
        try {
          final progress = service.jobStatus(task.jobId);
          task.done = progress.progress;
          task.total = progress.total;
          if (task.state == TransferState.running) {
            notifyListeners();
            PlatformService.transferNotify(
              task.activeLabel,
              task.dest,
              task.total > 0 ? (task.done * 100 ~/ task.total) : -1,
            );
          }
        } catch (_) {
          // 忽略轮询异常。
        }
      });

      final result = task.isMove
          ? await service.move(task.sources, task.dest, jobId: jobId)
          : await service.copy(task.sources, task.dest, jobId: jobId);
      _removeCompleted(task, result.completed);
      if (task.state == TransferState.cancelled) {
        return;
      }
      if (result.errors.isNotEmpty || task.sources.isNotEmpty) {
        task.state = TransferState.failed;
        task.error = result.errors.isNotEmpty
            ? trError(result.errors.first)
            : tr('操作失败');
      } else {
        task.state = TransferState.done;
        task.done = task.total > 0 ? task.total : task.done;
        completed.value++;
      }
    } catch (error) {
      if (task.state != TransferState.cancelled) {
        task.state = TransferState.failed;
        task.error = trError('$error');
      }
    } finally {
      timer?.cancel();
      if (jobId != 0) service.jobCleanup(jobId);
      notifyListeners();
    }
  }

  void _removeCompleted(TransferTask task, List<String> completed) {
    if (completed.isEmpty) return;
    final done = completed.toSet();
    task.sources = task.sources.where((source) => !done.contains(source)).toList();
  }

  void cancel(TransferTask task) {
    if (task.state == TransferState.running) {
      OrdoService.instance.jobCancel(task.jobId);
    }
    if (task.state == TransferState.queued ||
        task.state == TransferState.running) {
      task.state = TransferState.cancelled;
      notifyListeners();
    }
  }

  /// 重试：等待上一轮彻底结束后，只重跑尚未成功的源。
  Future<void> retry(TransferTask task) async {
    final active = task.activeRun;
    if (active != null) await active;
    if (task.state != TransferState.failed &&
        task.state != TransferState.cancelled) {
      return;
    }
    if (task.sources.isEmpty) {
      task.state = TransferState.done;
      task.error = null;
      notifyListeners();
      return;
    }
    task.state = TransferState.queued;
    task.error = null;
    notifyListeners();
    _pump();
  }

  void remove(TransferTask task) {
    _tasks.remove(task);
    notifyListeners();
  }

  void clearFinished() {
    _tasks.removeWhere(
      (t) =>
          t.state == TransferState.done ||
          t.state == TransferState.cancelled ||
          t.state == TransferState.failed,
    );
    notifyListeners();
  }
}
