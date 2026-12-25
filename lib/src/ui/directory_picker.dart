import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'responsive.dart';

import '../core/models.dart';
import '../core/ordo_exception.dart';
import '../services/ordo_service.dart';
import '../i18n/i18n.dart';

/// 打开目录选择器，返回所选目录的绝对路径（取消返回 null）。
Future<String?> pickDirectory(BuildContext context, {String? initial}) {
  return Navigator.of(context).push<String>(
    MaterialPageRoute<String>(
      builder: (_) => _DirectoryPicker(initial: initial),
    ),
  );
}

class _DirectoryPicker extends StatefulWidget {
  const _DirectoryPicker({this.initial});

  final String? initial;

  @override
  State<_DirectoryPicker> createState() => _DirectoryPickerState();
}

class _DirectoryPickerState extends State<_DirectoryPicker> {
  final OrdoService _service = OrdoService.instance;

  late String _path;
  List<FileEntry> _dirs = const [];
  bool _loading = true;
  String? _error;
  int _requestId = 0;

  @override
  void initState() {
    super.initState();
    _path = widget.initial?.isNotEmpty == true ? widget.initial! : '/';
    _load();
  }

  Future<void> _load() async {
    final requestId = ++_requestId;
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final entries = await _service.listDir(_path);
      if (!mounted || requestId != _requestId) return;
      setState(() {
        _dirs = entries.where((e) => e.isDir).toList();
        _loading = false;
      });
    } on OrdoException catch (error) {
      if (!mounted || requestId != _requestId) return;
      setState(() {
        _loading = false;
        _error = '$error';
      });
    } catch (error) {
      if (!mounted || requestId != _requestId) return;
      setState(() {
        _loading = false;
        _error = tr('加载失败：{e}', {'e': error});
      });
    }
  }

  void _enter(String path) {
    setState(() => _path = path);
    _load();
  }

  void _goUp() {
    final trimmed = _path.replaceAll(RegExp(r'/+$'), '');
    final index = trimmed.lastIndexOf('/');
    if (index <= 0) {
      _enter('/');
    } else {
      _enter(trimmed.substring(0, index));
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(tr('选择目录')),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(_path),
            child: Text(tr('选择')),
          ),
        ],
      ),
      body: Column(
        children: [
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
            color: Theme.of(context).colorScheme.surfaceContainerHighest,
            child: Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 1120),
                child: Text(
                  _path,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            ),
          ),
          Expanded(child: _buildList()),
        ],
      ),
    );
  }

  Widget _buildList() {
    if (_loading) {
      return const Center(child: CircularProgressIndicator());
    }
    if (_error != null) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Text(_error!, textAlign: TextAlign.center),
        ),
      );
    }
    final tiles = <Widget>[
      if (_path != '/')
        ListTile(
          leading: const Icon(Icons.arrow_upward_rounded),
          title: Text(tr('上级目录')),
          onTap: _goUp,
        ),
      for (final dir in _dirs)
        ListTile(
          leading: Icon(
            Icons.folder_rounded,
            color: Theme.of(context).colorScheme.primary,
          ),
          title: Text(dir.name, maxLines: 1, overflow: TextOverflow.ellipsis),
          trailing: const Icon(Icons.chevron_right_rounded),
          onTap: () => _enter(dir.path),
        ),
      if (_dirs.isEmpty && _path == '/') ListTile(title: Text(tr('没有可进入的子目录'))),
    ];
    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        final columns = width >= ordoLargeBreakpoint
            ? 3
            : (width >= 720 ? 2 : 1);
        final horizontal = width >= ordoMediumBreakpoint
            ? math.max(16.0, (width - 1120) / 2)
            : 0.0;
        if (columns == 1) {
          return ListView(
            padding: EdgeInsets.symmetric(horizontal: horizontal),
            children: tiles,
          );
        }
        final textScale = MediaQuery.textScalerOf(context).scale(1.0);
        final rowExtent = 64 + (textScale.clamp(1.0, 2.0) - 1.0) * 32;
        return GridView.builder(
          padding: EdgeInsets.fromLTRB(horizontal, 4, horizontal, 24),
          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: columns,
            mainAxisExtent: rowExtent,
            crossAxisSpacing: 12,
          ),
          itemCount: tiles.length,
          itemBuilder: (context, index) => tiles[index],
        );
      },
    );
  }
}
