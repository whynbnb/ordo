import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../core/format.dart';
import '../core/models.dart';
import '../core/ordo_exception.dart';
import '../i18n/i18n.dart';
import '../services/ordo_service.dart';
import '../state/connections.dart';
import 'directory_picker.dart';
import 'responsive.dart';

const String _defaultExclusions = '.DS_Store\nThumbs.db\ndesktop.ini\n*.tmp';

/// 公文包：与桌面版 Ordoa 公文包 v1 互通的三方同步界面。
class BriefcaseScreen extends StatefulWidget {
  const BriefcaseScreen({super.key, this.launchPath, this.launchTitle});

  /// 从浏览页打开时传入的当前目录（可用于快速填充公文包或工作文件夹）。
  final String? launchPath;
  final String? launchTitle;

  @override
  State<BriefcaseScreen> createState() => _BriefcaseScreenState();
}

class _BriefcaseScreenState extends State<BriefcaseScreen> {
  final OrdoService _service = OrdoService.instance;
  final ConnectionStore _connections = ConnectionStore.instance;

  final TextEditingController _nameCtrl = TextEditingController();
  final TextEditingController _exclusionsCtrl = TextEditingController();

  List<BriefcaseBinding> _bindings = const [];
  BriefcaseBinding? _selected;
  BriefcasePlan? _plan;

  bool _initializing = true;
  bool _isCreating = false;
  bool _isScanning = false;
  bool _isSyncing = false;
  bool _disposed = false;
  bool _cancelRequested = false;

  String _statusText = '';
  String _planSummaryText = '';
  String _progressText = '';

  String? _createBriefcasePath;
  String? _createWorkspacePath;

  int _jobId = 0;
  Timer? _progressTimer;

  bool get _isBusy => _isScanning || _isSyncing;

  bool get _canSync =>
      !_isBusy &&
      !_isCreating &&
      _selected != null &&
      (_plan?.hasChanges ?? false);

  bool get _canCreate =>
      _isCreating &&
      !_isBusy &&
      (_createBriefcasePath?.isNotEmpty ?? false) &&
      (_createWorkspacePath?.isNotEmpty ?? false);

  bool get _hasLaunchContext =>
      widget.launchPath != null && widget.launchPath!.isNotEmpty;

  String get _localPickerInitial {
    final launch = widget.launchPath;
    if (launch != null && launch.isNotEmpty && !isRemotePath(launch)) {
      return launch;
    }
    return '/storage/emulated/0';
  }

  @override
  void initState() {
    super.initState();
    _statusText = tr('选择或新建一个公文包');
    _exclusionsCtrl.text = _defaultExclusions;
    if (_connections.profiles.isEmpty) {
      unawaited(_connections.load());
    }
    _loadInitial();
  }

  @override
  void dispose() {
    _disposed = true;
    _progressTimer?.cancel();
    if (_jobId != 0) {
      try {
        _service.jobCancel(_jobId);
      } catch (_) {
        // 忽略关闭页面时的取消失败。
      }
    }
    _nameCtrl.dispose();
    _exclusionsCtrl.dispose();
    super.dispose();
  }

  Future<void> _loadInitial() async {
    try {
      final local = await _service.briefcaseState();
      if (_disposed || !mounted) return;
      setState(() {
        _bindings = local.bindings;
        _initializing = false;
        if (_bindings.isEmpty) {
          _statusText = tr('还没有绑定的公文包；可以新建，或打开已有的公文包');
        }
      });
      if (_bindings.isNotEmpty) {
        await _selectBinding(_bindings.first);
      }
    } catch (error) {
      if (_disposed || !mounted) return;
      setState(() {
        _initializing = false;
        _statusText = _describeError(error);
      });
    }
  }

  String _describeError(Object error) {
    if (error is OrdoException) return trError(error.message);
    return '$error';
  }

  String _displayName(BriefcaseBinding binding) {
    return binding.name.trim().isEmpty ? tr('未命名公文包') : binding.name;
  }

  String _lastSyncText(DateTime? value) {
    if (value == null) return tr('尚未同步');
    final local = value.toLocal();
    String two(int n) => n.toString().padLeft(2, '0');
    final text =
        '${local.year}-${two(local.month)}-${two(local.day)} '
        '${two(local.hour)}:${two(local.minute)}';
    return tr('上次同步：{p0}', {'p0': text});
  }

  String _describeEndpoint(BriefcaseEndpoint endpoint) {
    if (endpoint.isConnection) {
      final id = endpoint.connectionId;
      if (id != null && id.isNotEmpty) {
        for (final profile in _connections.profiles) {
          if (profile.id == id) {
            return '${profile.name} · ${endpoint.path}';
          }
        }
        return tr('网络位置 · {p0}', {'p0': endpoint.path});
      }
    }
    return endpoint.path;
  }

  BriefcaseBinding? _matchBinding(List<BriefcaseBinding> bindings, String? id) {
    if (id == null) return null;
    for (final binding in bindings) {
      if (binding.briefcaseId.toLowerCase() == id.toLowerCase()) {
        return binding;
      }
    }
    return null;
  }

  void _replaceBinding(BriefcaseBinding updated) {
    _bindings = [
      for (final binding in _bindings)
        if (binding.briefcaseId == updated.briefcaseId) updated else binding,
    ];
    if (_selected?.briefcaseId == updated.briefcaseId) {
      _selected = updated;
    }
  }

  Future<void> _selectBinding(BriefcaseBinding binding) async {
    if (_disposed) return;
    setState(() {
      _selected = binding;
      _plan = null;
      _planSummaryText = tr('正在准备…');
      _progressText = tr('正在连接并读取公文包…');
      _exclusionsCtrl.text = '';
      _statusText = tr('正在连接并读取公文包…');
    });
    await _scan(binding);
  }

  Future<void> _scan(BriefcaseBinding binding, {String? finalStatus}) async {
    if (_disposed) return;
    final jobId = _service.jobCreate();
    if (!mounted) {
      _service.jobCleanup(jobId);
      return;
    }
    setState(() {
      _isScanning = true;
      _jobId = jobId;
      _cancelRequested = false;
      _plan = null;
      _planSummaryText = tr('正在扫描…');
      _progressText = tr('正在扫描工作文件夹和公文包…');
    });
    _startProgressTimer();
    try {
      final plan = await _service.briefcasePlan(
        binding.briefcaseId,
        jobId: jobId,
      );
      if (_disposed || !mounted) return;
      setState(() {
        _plan = plan;
        _replaceBinding(plan.binding);
        _exclusionsCtrl.text = plan.config.exclude.join('\n');
        _planSummaryText = _describePlan(plan);
        _progressText = '';
        _statusText =
            finalStatus ??
            (plan.hasChanges ? tr('扫描完成，确认后点击「开始同步」') : tr('没有需要同步的变化'));
      });
    } catch (error) {
      if (_disposed || !mounted) return;
      if (_cancelRequested) {
        setState(() {
          _plan = null;
          _planSummaryText = finalStatus ?? '';
          _statusText = finalStatus ?? tr('已取消扫描');
        });
      } else {
        setState(() {
          _plan = null;
          _planSummaryText = tr('无法读取公文包');
          _statusText = finalStatus ?? _describeError(error);
        });
      }
    } finally {
      _stopProgressTimer();
      _service.jobCleanup(jobId);
      if (!_disposed && mounted) {
        setState(() {
          _isScanning = false;
          if (_jobId == jobId) _jobId = 0;
          _progressText = '';
        });
      }
    }
  }

  Future<void> _rescan() async {
    if (_isBusy || _selected == null) return;
    await _scan(_selected!);
  }

  void _startCreate() {
    if (_isBusy) return;
    _nameCtrl.clear();
    _exclusionsCtrl.text = _defaultExclusions;
    String? briefcasePath;
    String? workspacePath;
    final launch = widget.launchPath;
    if (launch != null && launch.isNotEmpty) {
      if (isRemotePath(launch)) {
        briefcasePath = launch;
      } else {
        workspacePath = launch;
      }
    }
    setState(() {
      _isCreating = true;
      _createBriefcasePath = briefcasePath;
      _createWorkspacePath = workspacePath;
      _plan = null;
      _planSummaryText = '';
      _progressText = '';
      _statusText = tr('选择公文包位置和工作文件夹，然后创建或打开公文包');
    });
  }

  Future<void> _cancelCreate() async {
    if (!_isCreating) return;
    final selected = _selected;
    setState(() {
      _isCreating = false;
      _statusText = selected == null
          ? tr('还没有绑定的公文包；可以新建，或打开已有的公文包')
          : tr('已取消新建');
    });
    if (selected != null) {
      await _selectBinding(selected);
    }
  }

  Future<void> _browseBriefcase() async {
    final existing = _createBriefcasePath;
    final initial =
        existing != null && existing.isNotEmpty && !isRemotePath(existing)
        ? existing
        : _localPickerInitial;
    final picked = await pickDirectory(context, initial: initial);
    if (picked == null || _disposed || !mounted) return;
    setState(() => _createBriefcasePath = picked);
  }

  Future<void> _browseWorkspace() async {
    final existing = _createWorkspacePath;
    final initial =
        existing != null && existing.isNotEmpty && !isRemotePath(existing)
        ? existing
        : _localPickerInitial;
    final picked = await pickDirectory(context, initial: initial);
    if (picked == null || _disposed || !mounted) return;
    setState(() => _createWorkspacePath = picked);
  }

  void _useLaunchForBriefcase() {
    final launch = widget.launchPath;
    if (launch == null || launch.isEmpty) return;
    setState(() => _createBriefcasePath = launch);
  }

  void _useLaunchForWorkspace() {
    final launch = widget.launchPath;
    if (launch == null || launch.isEmpty) return;
    setState(() => _createWorkspacePath = launch);
  }

  List<String> _parseExclusions(String text) {
    final seen = <String>{};
    final out = <String>[];
    for (final line in text.split(RegExp(r'\r?\n'))) {
      final trimmed = line.trim();
      if (trimmed.isEmpty) continue;
      if (seen.add(trimmed)) out.add(trimmed);
    }
    return out;
  }

  Future<void> _createOrBind(bool bindExisting) async {
    if (_isBusy) return;
    final briefcasePath = _createBriefcasePath;
    final workspacePath = _createWorkspacePath;
    if (briefcasePath == null ||
        briefcasePath.isEmpty ||
        workspacePath == null ||
        workspacePath.isEmpty) {
      setState(() => _statusText = tr('请先选择公文包位置和工作文件夹'));
      return;
    }
    setState(() {
      _isScanning = true;
      _progressText = tr('正在读取公文包…');
    });
    BriefcaseBinding? binding;
    Object? failure;
    try {
      binding = await _service.briefcaseBind(
        briefcasePath: briefcasePath,
        workspacePath: workspacePath,
        name: _nameCtrl.text.trim(),
        exclusions: _parseExclusions(_exclusionsCtrl.text),
        bindExisting: bindExisting,
      );
    } catch (error) {
      failure = error;
    }
    if (_disposed || !mounted) return;
    if (failure != null) {
      setState(() {
        _isScanning = false;
        _progressText = '';
        _statusText = _describeError(failure!);
      });
      return;
    }
    final created = binding;
    if (created == null) return;
    setState(() {
      _isCreating = false;
      _isScanning = false;
      _progressText = '';
      _statusText = bindExisting ? tr('已打开已有公文包，正在扫描…') : tr('公文包已创建，正在扫描…');
    });
    final local = await _service.briefcaseState();
    if (_disposed || !mounted) return;
    final match = _matchBinding(local.bindings, created.briefcaseId);
    setState(() {
      _bindings = local.bindings;
      if (match != null) _selected = match;
    });
    if (match != null) {
      await _selectBinding(match);
    }
  }

  Future<void> _saveExclusions() async {
    if (_isBusy || _selected == null) return;
    final binding = _selected!;
    final patterns = _parseExclusions(_exclusionsCtrl.text);
    setState(() {
      _isScanning = true;
      _progressText = tr('正在保存排除规则…');
    });
    try {
      await _service.briefcaseSetExclusions(binding.briefcaseId, patterns);
      if (_disposed || !mounted) return;
      setState(() {
        _isScanning = false;
        _progressText = '';
        _exclusionsCtrl.text = patterns.join('\n');
      });
      await _scan(
        binding,
        finalStatus: tr('排除规则已保存到公文包的隐藏文件 .ordoa-briefcase.json'),
      );
    } catch (error) {
      if (_disposed || !mounted) return;
      setState(() {
        _isScanning = false;
        _progressText = '';
        _statusText = _describeError(error);
      });
    }
  }

  Future<void> _changePolicy(BriefcaseConflictPolicy policy) async {
    final binding = _selected;
    if (_isBusy || binding == null) return;
    if (binding.conflictPolicy == policy) return;
    try {
      final updated = await _service.briefcaseSetPolicy(
        binding.briefcaseId,
        policy,
      );
      if (_disposed || !mounted) return;
      setState(() => _replaceBinding(updated));
      await _scan(updated);
    } catch (error) {
      if (_disposed || !mounted) return;
      setState(() => _statusText = _describeError(error));
    }
  }

  Future<void> _removeBinding() async {
    final selected = _selected;
    if (_isBusy || selected == null) return;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: Text(tr('移除公文包绑定？')),
        content: Text(
          tr('将移除本机对「{p0}」的同步记录，不会删除公文包或工作文件夹中的任何文件。', {
            'p0': _displayName(selected),
          }),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialogContext, false),
            child: Text(tr('取消')),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: Theme.of(dialogContext).colorScheme.error,
            ),
            onPressed: () => Navigator.pop(dialogContext, true),
            child: Text(tr('移除')),
          ),
        ],
      ),
    );
    if (confirmed != true || _disposed || !mounted) return;
    try {
      await _service.briefcaseRemove(selected.briefcaseId);
      if (_disposed || !mounted) return;
      final local = await _service.briefcaseState();
      if (_disposed || !mounted) return;
      setState(() {
        _bindings = local.bindings;
        _selected = null;
        _plan = null;
        _planSummaryText = '';
        _progressText = '';
        _exclusionsCtrl.text = '';
        _statusText = tr('已移除绑定；文件未被修改');
      });
    } catch (error) {
      if (_disposed || !mounted) return;
      setState(() => _statusText = _describeError(error));
    }
  }

  Future<void> _sync() async {
    final binding = _selected;
    final plan = _plan;
    if (!_canSync || binding == null || plan == null) return;
    if (plan.deleteCount > 0 || plan.conflictCount > 0) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (dialogContext) => AlertDialog(
          title: Text(tr('开始同步公文包？')),
          content: Text(
            tr('本次同步包含删除 {p0} 项、冲突 {p1} 项。同步会修改本地和公文包中的文件，但不会动被排除的文件。', {
              'p0': plan.deleteCount,
              'p1': plan.conflictCount,
            }),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(dialogContext, false),
              child: Text(tr('取消')),
            ),
            FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: Theme.of(dialogContext).colorScheme.error,
              ),
              onPressed: () => Navigator.pop(dialogContext, true),
              child: Text(tr('同步')),
            ),
          ],
        ),
      );
      if (confirmed != true || _disposed || !mounted) return;
    }

    final jobId = _service.jobCreate();
    if (!mounted) {
      _service.jobCleanup(jobId);
      return;
    }
    setState(() {
      _isSyncing = true;
      _jobId = jobId;
      _cancelRequested = false;
      _statusText = tr('正在同步…');
      _progressText = tr('正在同步…');
    });
    _startProgressTimer();
    BriefcaseApplyResult? result;
    Object? failure;
    try {
      result = await _service.briefcaseApply(
        binding.briefcaseId,
        plan.planId,
        jobId: jobId,
      );
    } catch (error) {
      failure = error;
    } finally {
      _stopProgressTimer();
      _service.jobCleanup(jobId);
      if (!_disposed && mounted) {
        setState(() {
          _isSyncing = false;
          if (_jobId == jobId) _jobId = 0;
          _progressText = '';
        });
      }
    }
    if (_disposed || !mounted) return;
    if (failure != null) {
      setState(() => _statusText = _describeError(failure!));
      return;
    }
    final applied = result!;
    if (applied.binding != null) {
      setState(() => _replaceBinding(applied.binding!));
    }
    final updatedBinding = applied.binding ?? _selected ?? binding;
    final message = applied.failed == 0
        ? tr('同步完成：成功 {p0} 项', {'p0': applied.succeeded})
        : tr('同步完成：成功 {p0} 项，失败 {p1} 项', {
            'p0': applied.succeeded,
            'p1': applied.failed,
          });
    var text = message;
    if (applied.errors.isNotEmpty) {
      final lines = applied.errors.take(3).map((error) {
        final translated = trError(error.message);
        return error.relativePath.isEmpty
            ? translated
            : '${error.relativePath}: $translated';
      });
      text = '$text\n${lines.join('\n')}';
    }

    if (_cancelRequested) {
      setState(() {
        _statusText = tr('已取消同步');
        _plan = null;
        _planSummaryText = '';
      });
      await _scan(updatedBinding, finalStatus: tr('已取消同步'));
    } else if (applied.failed == 0) {
      setState(() {
        _plan = null;
        _planSummaryText = tr('没有需要同步的变化');
        _statusText = text;
      });
    } else {
      setState(() => _statusText = text);
      await _scan(updatedBinding, finalStatus: text);
    }
  }

  void _cancelOperation() {
    if (!_isBusy) return;
    setState(() {
      _cancelRequested = true;
      _statusText = _isSyncing ? tr('正在取消同步…') : tr('正在取消扫描…');
    });
    if (_jobId != 0) {
      try {
        _service.jobCancel(_jobId);
      } catch (_) {
        // 忽略取消失败。
      }
    }
  }

  void _startProgressTimer() {
    _progressTimer?.cancel();
    _progressTimer = Timer.periodic(const Duration(milliseconds: 250), (_) {
      if (_disposed || !mounted) return;
      try {
        final progress = _service.briefcaseProgress();
        if (!progress.active || progress.stage.isEmpty) return;
        final text = _formatProgress(progress);
        if (text.isNotEmpty && text != _progressText) {
          setState(() => _progressText = text);
        }
      } catch (_) {
        // 忽略进度轮询异常。
      }
    });
  }

  void _stopProgressTimer() {
    _progressTimer?.cancel();
    _progressTimer = null;
  }

  String _stageLabel(String stage) {
    switch (stage) {
      case 'scanningWorkspace':
        return tr('扫描工作文件夹');
      case 'scanningBriefcase':
        return tr('扫描公文包');
      case 'applying':
        return tr('正在同步');
      default:
        return '';
    }
  }

  String _formatProgress(BriefcaseProgress progress) {
    if (progress.stage == 'applying' && progress.currentPath.isNotEmpty) {
      return tr('正在同步：{p0}', {'p0': progress.currentPath});
    }
    final stage = _stageLabel(progress.stage);
    if (progress.currentPath.isNotEmpty) {
      return '$stage · ${tr('{p0} 个文件', {'p0': progress.files})} · ${progress.currentPath}';
    }
    return '$stage · ${tr('{p0} 个文件', {'p0': progress.files})}';
  }

  String _describePlan(BriefcasePlan plan) {
    if (!plan.hasChanges) return tr('没有需要同步的变化');
    return tr('发现 {p0} 项变化：上传 {p1} · 下载 {p2} · 删除 {p3} · 冲突 {p4}', {
      'p0': plan.changes.length,
      'p1': plan.uploadCount,
      'p2': plan.downloadCount,
      'p3': plan.deleteCount,
      'p4': plan.conflictCount,
    });
  }

  String _actionText(BriefcaseChangeKind kind) {
    return switch (kind) {
      BriefcaseChangeKind.uploadLocal => tr('上传到公文包'),
      BriefcaseChangeKind.downloadBriefcase => tr('下载到本地'),
      BriefcaseChangeKind.deleteLocal => tr('删除本地文件'),
      BriefcaseChangeKind.deleteBriefcase => tr('从公文包删除'),
      BriefcaseChangeKind.conflictKeepBoth => tr('冲突：保留两者'),
      BriefcaseChangeKind.conflictUseLocal => tr('冲突：本地优先'),
      BriefcaseChangeKind.conflictUseBriefcase => tr('冲突：公文包优先'),
    };
  }

  String _detailText(BriefcaseChange change) {
    return switch (change.kind) {
      BriefcaseChangeKind.uploadLocal => tr('工作文件夹 → 公文包'),
      BriefcaseChangeKind.downloadBriefcase => tr('公文包 → 工作文件夹'),
      BriefcaseChangeKind.deleteLocal => tr('公文包中已无此文件，同步删除本地副本'),
      BriefcaseChangeKind.deleteBriefcase => tr('本地已无此文件，同步删除公文包中的副本'),
      BriefcaseChangeKind.conflictKeepBoth => tr('本地版本另存为 {p0}', {
        'p0': change.conflictPath ?? '',
      }),
      BriefcaseChangeKind.conflictUseLocal => tr('用本地版本覆盖公文包中的版本'),
      BriefcaseChangeKind.conflictUseBriefcase => tr('用公文包版本覆盖本地版本'),
    };
  }

  Color _actionColor(BuildContext context, BriefcaseChangeKind kind) {
    return switch (kind) {
      BriefcaseChangeKind.uploadLocal => const Color(0xFF3B7EDB),
      BriefcaseChangeKind.downloadBriefcase => const Color(0xFF2E9D75),
      BriefcaseChangeKind.deleteLocal || BriefcaseChangeKind.deleteBriefcase =>
        Theme.of(context).colorScheme.error,
      _ => const Color(0xFFC9862B),
    };
  }

  Future<void> _showBindingPicker() async {
    if (_isBusy || _isCreating || _bindings.isEmpty) return;
    final selected = await showAdaptiveSheet<BriefcaseBinding>(
      context: context,
      showDragHandle: true,
      builder: (sheetContext) => SafeArea(
        child: ListView(
          shrinkWrap: true,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
              child: Text(
                tr('本机绑定的公文包'),
                style: Theme.of(sheetContext).textTheme.titleMedium
                    ?.copyWith(fontWeight: FontWeight.w600),
              ),
            ),
            for (final binding in _bindings)
              ListTile(
                leading: const Icon(Icons.work_outline_rounded),
                title: Text(_displayName(binding)),
                subtitle: Text(_lastSyncText(binding.lastSyncAt)),
                selected: binding.briefcaseId == _selected?.briefcaseId,
                onTap: () => Navigator.pop(sheetContext, binding),
              ),
          ],
        ),
      ),
    );
    if (selected == null || _disposed || !mounted) return;
    if (selected.briefcaseId == _selected?.briefcaseId) return;
    await _selectBinding(selected);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(tr('公文包')),
        actions: [
          if (!_isCreating)
            IconButton(
              tooltip: tr('新建公文包…'),
              icon: const Icon(Icons.add_rounded),
              onPressed: _isBusy ? null : _startCreate,
            ),
        ],
      ),
      body: _initializing
          ? const Center(child: CircularProgressIndicator())
          : _isCreating
          ? _buildCreate(context)
          : _bindings.isEmpty
          ? _buildEmpty(context)
          : _buildBinding(context),
      bottomNavigationBar: _initializing ? null : _buildFooter(context),
    );
  }

  Widget _buildFooter(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return SafeArea(
      top: false,
      child: Container(
        width: double.infinity,
        decoration: BoxDecoration(
          color: scheme.surfaceContainer,
          border: Border(top: BorderSide(color: scheme.outlineVariant)),
        ),
        child: Center(
          // bottomNavigationBar 的高度约束是整屏，必须收缩到内容高度，
          // 否则状态栏会盖住整个公文包页面。
          heightFactor: 1,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 1000),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          _statusText,
                          style: Theme.of(context).textTheme.bodySmall,
                          maxLines: 3,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      if (_isBusy)
                        TextButton(
                          onPressed: _cancelOperation,
                          child: Text(tr('取消操作')),
                        ),
                    ],
                  ),
                  if (_isBusy)
                    Padding(
                      padding: const EdgeInsets.only(
                        top: 6,
                        right: 8,
                        bottom: 2,
                      ),
                      child: Row(
                        children: [
                          const SizedBox(
                            width: 80,
                            child: LinearProgressIndicator(),
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            child: Text(
                              _progressText,
                              style: Theme.of(context).textTheme.bodySmall
                                  ?.copyWith(color: scheme.onSurfaceVariant),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                        ],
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

  Widget _buildEmpty(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 430),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(Icons.work_outline_rounded, size: 56, color: scheme.outline),
              const SizedBox(height: 16),
              Text(
                tr('还没有绑定的公文包'),
                style: Theme.of(context).textTheme.titleLarge,
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 10),
              Text(
                tr('选择 U 盘、NAS 或磁盘上的文件夹作为公文包，再绑定一个工作文件夹，即可预览并同步两侧的变化。'),
                style: Theme.of(context).textTheme.bodyMedium
                    ?.copyWith(color: scheme.onSurfaceVariant),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 20),
              FilledButton.icon(
                onPressed: _isBusy ? null : _startCreate,
                icon: const Icon(Icons.add_rounded),
                label: Text(tr('新建或打开公文包…')),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildCreate(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return LayoutBuilder(
      builder: (context, constraints) {
        final wide = constraints.maxWidth >= 900;
        final horizontal = math.max(
          16.0,
          (constraints.maxWidth - (wide ? 1120 : 760)) / 2,
        );
        final left = <Widget>[
          Text(
            tr('新建或打开公文包'),
            style: Theme.of(context).textTheme.titleLarge
                ?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: 4),
          Text(
            tr(
              '公文包可以放在 U 盘、NAS 或任意磁盘文件夹中；配置保存在根目录的隐藏文件 .ordoa-briefcase.json 内。',
            ),
            style: Theme.of(context).textTheme.bodySmall
                ?.copyWith(color: scheme.onSurfaceVariant),
          ),
          const SizedBox(height: 16),
          TextField(
            controller: _nameCtrl,
            enabled: !_isBusy,
            decoration: InputDecoration(
              labelText: tr('名称（可选）'),
              border: const OutlineInputBorder(),
              isDense: true,
            ),
          ),
          const SizedBox(height: 14),
          _locationField(
            context,
            label: tr('公文包位置'),
            path: _createBriefcasePath,
            onBrowse: _isBusy ? null : _browseBriefcase,
            onUseLaunch: _hasLaunchContext && !_isBusy
                ? _useLaunchForBriefcase
                : null,
          ),
          const SizedBox(height: 14),
          _locationField(
            context,
            label: tr('工作文件夹'),
            path: _createWorkspacePath,
            onBrowse: _isBusy ? null : _browseWorkspace,
            onUseLaunch: _hasLaunchContext && !_isBusy
                ? _useLaunchForWorkspace
                : null,
          ),
        ];
        final right = <Widget>[
          TextField(
            controller: _exclusionsCtrl,
            enabled: !_isBusy,
            maxLines: 4,
            minLines: 3,
            decoration: InputDecoration(
              labelText: tr('排除规则（每行一条）'),
              border: const OutlineInputBorder(),
              alignLabelWithHint: true,
            ),
          ),
          const SizedBox(height: 6),
          Text(
            tr(
              '排除规则保存在公文包的隐藏文件 .ordoa-briefcase.json；支持 *、?、**，目录可用结尾 /，根路径可用开头 /，匹配不区分大小写。',
            ),
            style: Theme.of(context).textTheme.bodySmall
                ?.copyWith(color: scheme.onSurfaceVariant),
          ),
          const SizedBox(height: 14),
          Card(
            elevation: 0,
            margin: EdgeInsets.zero,
            color: scheme.surfaceContainerHighest.withValues(alpha: 0.55),
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Text(
                tr('公文包只同步当前状态，不保留历史版本；删除会同步到另一侧。它不是备份，重要文件请另行保留副本。'),
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          ),
          const SizedBox(height: 16),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              FilledButton(
                onPressed: _canCreate ? () => _createOrBind(false) : null,
                child: Text(tr('创建并绑定')),
              ),
              OutlinedButton(
                onPressed: _canCreate ? () => _createOrBind(true) : null,
                child: Text(tr('打开已有公文包')),
              ),
              TextButton(
                onPressed: _isBusy ? null : _cancelCreate,
                child: Text(tr('取消')),
              ),
            ],
          ),
        ];
        if (!wide) {
          return ListView(
            padding: EdgeInsets.fromLTRB(horizontal, 12, horizontal, 32),
            children: [...left, const SizedBox(height: 14), ...right],
          );
        }
        return ListView(
          padding: EdgeInsets.fromLTRB(horizontal, 16, horizontal, 32),
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: left,
                  ),
                ),
                const SizedBox(width: 24),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: right,
                  ),
                ),
              ],
            ),
          ],
        );
      },
    );
  }

  Widget _locationField(
    BuildContext context, {
    required String label,
    required String? path,
    required VoidCallback? onBrowse,
    required VoidCallback? onUseLaunch,
  }) {
    final scheme = Theme.of(context).colorScheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(label, style: Theme.of(context).textTheme.labelMedium),
        const SizedBox(height: 5),
        Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
          decoration: BoxDecoration(
            color: scheme.surfaceContainerHighest.withValues(alpha: 0.45),
            borderRadius: BorderRadius.circular(8),
            border: Border.all(color: scheme.outlineVariant),
          ),
          child: Text(
            path == null || path.isEmpty ? tr('未选择') : path,
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ),
        const SizedBox(height: 6),
        Wrap(
          spacing: 8,
          children: [
            OutlinedButton.icon(
              onPressed: onBrowse,
              icon: const Icon(Icons.folder_open_rounded, size: 18),
              label: Text(tr('选择文件夹…')),
            ),
            if (onUseLaunch != null)
              TextButton(
                onPressed: onUseLaunch,
                child: Text(
                  widget.launchTitle == null || widget.launchTitle!.isEmpty
                      ? tr('使用当前位置')
                      : tr('使用当前位置（{p0}）', {'p0': widget.launchTitle!}),
                ),
              ),
          ],
        ),
      ],
    );
  }

  Widget _bindingHeaderCard(BuildContext context, BriefcaseBinding selected) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      elevation: 0,
      margin: EdgeInsets.zero,
      color: scheme.surfaceContainerHighest.withValues(alpha: 0.45),
      child: ListTile(
        leading: const Icon(Icons.work_outline_rounded),
        title: Text(
          _displayName(selected),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        subtitle: Text(
          tr('本机绑定的公文包 · {p0}', {'p0': _lastSyncText(selected.lastSyncAt)}),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        trailing: Icon(
          _bindings.length > 1
              ? Icons.expand_more_rounded
              : Icons.work_outline_rounded,
        ),
        onTap: _isBusy || _isCreating ? null : _showBindingPicker,
      ),
    );
  }

  Widget _bindingInfoCard(
    BuildContext context,
    BriefcaseBinding selected,
    String configPath,
  ) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      elevation: 0,
      margin: EdgeInsets.zero,
      color: scheme.surfaceContainerHighest.withValues(alpha: 0.35),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          children: [
            _infoRow(context, tr('名称'), _displayName(selected)),
            _infoRow(
              context,
              tr('公文包位置'),
              _describeEndpoint(selected.briefcase),
            ),
            _infoRow(
              context,
              tr('工作文件夹'),
              _describeEndpoint(selected.workspace),
            ),
            _infoRow(context, tr('配置文件'), configPath),
            _infoRow(context, tr('同步状态'), _lastSyncText(selected.lastSyncAt)),
          ],
        ),
      ),
    );
  }

  Widget _bindingRulesCard(BuildContext context, BriefcaseBinding selected) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      elevation: 0,
      margin: EdgeInsets.zero,
      color: scheme.surfaceContainerHighest.withValues(alpha: 0.35),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              tr('排除规则（保存在公文包隐藏文件中）'),
              style: Theme.of(context).textTheme.labelMedium,
            ),
            const SizedBox(height: 6),
            TextField(
              controller: _exclusionsCtrl,
              enabled: !_isBusy,
              maxLines: 4,
              minLines: 3,
              decoration: const InputDecoration(
                border: OutlineInputBorder(),
                isDense: true,
              ),
            ),
            const SizedBox(height: 6),
            Align(
              alignment: Alignment.centerLeft,
              child: OutlinedButton(
                onPressed: _isBusy ? null : _saveExclusions,
                child: Text(tr('保存规则并重新扫描')),
              ),
            ),
            const Divider(height: 20),
            DropdownButtonFormField<BriefcaseConflictPolicy>(
              key: ValueKey(
                '${selected.briefcaseId}-${selected.conflictPolicy.wire}',
              ),
              initialValue: selected.conflictPolicy,
              decoration: InputDecoration(
                labelText: tr('冲突时'),
                border: const OutlineInputBorder(),
                isDense: true,
              ),
              items: [
                for (final policy in BriefcaseConflictPolicy.values)
                  DropdownMenuItem(
                    value: policy,
                    child: Text(tr(policy.labelKey)),
                  ),
              ],
              onChanged: _isBusy
                  ? null
                  : (value) {
                      if (value != null) _changePolicy(value);
                    },
            ),
            const SizedBox(height: 6),
            Text(
              tr('仅当本地和公文包同时修改同一文件时生效；默认保留两者并生成冲突副本。'),
              style: Theme.of(context).textTheme.bodySmall
                  ?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ],
        ),
      ),
    );
  }

  Widget _planSummaryRow(BuildContext context) {
    return Row(
      children: [
        Expanded(
          child: Text(
            _planSummaryText.isEmpty ? tr('选择或新建一个公文包') : _planSummaryText,
            style: Theme.of(context).textTheme.bodyMedium,
          ),
        ),
        TextButton.icon(
          onPressed: _isBusy ? null : _rescan,
          icon: const Icon(Icons.refresh_rounded, size: 18),
          label: Text(tr('重新扫描')),
        ),
      ],
    );
  }

  Widget _planCard(BuildContext context) {
    final plan = _plan;
    if (plan == null || plan.changes.isEmpty) return const SizedBox.shrink();
    final scheme = Theme.of(context).colorScheme;
    return Card(
      elevation: 0,
      margin: const EdgeInsets.only(top: 4),
      color: scheme.surfaceContainerLow,
      child: Column(
        children: [
          for (var i = 0; i < plan.changes.length; i++) ...[
            if (i > 0) Divider(height: 1, color: scheme.outlineVariant),
            _planRow(context, plan.changes[i]),
          ],
        ],
      ),
    );
  }

  Widget _bindingActions(BuildContext context) {
    return Row(
      children: [
        OutlinedButton(
          onPressed: _isBusy ? null : _removeBinding,
          child: Text(tr('移除绑定')),
        ),
        const Spacer(),
        FilledButton.icon(
          onPressed: _canSync ? _sync : null,
          icon: const Icon(Icons.sync_rounded, size: 18),
          label: Text(tr('开始同步')),
        ),
      ],
    );
  }

  Widget _buildBinding(BuildContext context) {
    final selected = _selected;
    if (selected == null) {
      return _buildEmpty(context);
    }
    final configPath = joinPath(
      selected.briefcase.path,
      '.ordoa-briefcase.json',
    );
    return LayoutBuilder(
      builder: (context, constraints) {
        final wide = constraints.maxWidth >= 900;
        if (!wide) {
          return ListView(
            padding: ordoContentInsets(
              context,
              maxWidth: 760,
              top: 12,
              bottom: 32,
            ),
            children: [
              _bindingHeaderCard(context, selected),
              const SizedBox(height: 12),
              _bindingInfoCard(context, selected, configPath),
              const SizedBox(height: 12),
              _bindingRulesCard(context, selected),
              const SizedBox(height: 12),
              _planSummaryRow(context),
              _planCard(context),
              const SizedBox(height: 16),
              _bindingActions(context),
            ],
          );
        }
        final horizontal = math.max(24.0, (constraints.maxWidth - 1280) / 2);
        return SizedBox(
          height: constraints.maxHeight,
          child: Padding(
            padding: EdgeInsets.symmetric(horizontal: horizontal),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  flex: 5,
                  child: ListView(
                    padding: const EdgeInsets.fromLTRB(0, 16, 16, 32),
                    children: [
                      _bindingHeaderCard(context, selected),
                      const SizedBox(height: 12),
                      _bindingInfoCard(context, selected, configPath),
                      const SizedBox(height: 12),
                      _bindingRulesCard(context, selected),
                    ],
                  ),
                ),
                const VerticalDivider(width: 1),
                Expanded(
                  flex: 6,
                  child: ListView(
                    padding: const EdgeInsets.fromLTRB(20, 16, 0, 32),
                    children: [
                      _planSummaryRow(context),
                      _planCard(context),
                      const SizedBox(height: 16),
                      _bindingActions(context),
                    ],
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _infoRow(BuildContext context, String label, String value) {
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 84,
            child: Text(
              label,
              style: Theme.of(context).textTheme.bodySmall
                  ?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ),
          Expanded(
            child: Text(value, style: Theme.of(context).textTheme.bodySmall),
          ),
        ],
      ),
    );
  }

  Widget _planRow(BuildContext context, BriefcaseChange change) {
    final scheme = Theme.of(context).colorScheme;
    final color = _actionColor(context, change.kind);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                child: Text(
                  change.relativePath,
                  style: Theme.of(context).textTheme.bodyMedium,
                  softWrap: true,
                ),
              ),
              const SizedBox(width: 10),
              Text(
                _actionText(change.kind),
                style: Theme.of(context).textTheme.bodySmall
                    ?.copyWith(color: color, fontWeight: FontWeight.w600),
              ),
            ],
          ),
          const SizedBox(height: 4),
          Text(
            _detailText(change),
            style: Theme.of(context).textTheme.bodySmall
                ?.copyWith(color: scheme.onSurfaceVariant),
          ),
        ],
      ),
    );
  }
}
