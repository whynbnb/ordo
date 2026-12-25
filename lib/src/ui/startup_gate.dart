import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';

import '../i18n/locale_store.dart';
import '../services/ordo_service.dart';
import '../services/platform_service.dart';
import '../state/app_lock.dart';
import '../state/prefs_store.dart';
import '../state/privilege_store.dart';
import '../state/recent_store.dart';
import '../state/session_store.dart';
import '../state/settings.dart';
import '../state/theme_store.dart';
import '../state/view_store.dart';
import 'home_screen.dart';
import '../i18n/i18n.dart';

/// 启动检查：确认 Rust 核心可用、存储权限已授予。
class StartupGate extends StatefulWidget {
  const StartupGate({super.key});

  @override
  State<StartupGate> createState() => _StartupGateState();
}

class _StartupGateState extends State<StartupGate> with WidgetsBindingObserver {
  bool _checking = true;
  bool _permissionGranted = false;
  String? _coreError;
  String? _version;

  bool _bootstrapped = false;
  bool _afterPermissionStarted = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _bootstrap();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed &&
        !_permissionGranted &&
        _coreError == null) {
      unawaited(_refreshPermission());
    }
  }

  Future<void> _bootstrap() async {
    setState(() {
      _checking = true;
      _coreError = null;
      _afterPermissionStarted = false;
    });

    try {
      final info = await OrdoService.instance.ping();
      _version = info['version']?.toString();

      final paths = await PlatformService.appPaths();
      if (paths == null) {
        throw StateError('无法获取应用目录');
      }
      OrdoService.instance.configInit(
        configDir: paths.filesDir,
        cacheDir: paths.cacheDir,
      );
      // 配置目录就绪后再载入持久化偏好（主题 / 语言 / 应用锁）。
      await ThemeStore.instance.load();
      await LocaleStore.instance.load();
      await PrivilegeStore.instance.load();
      await SessionStore.instance.load();
      await AppSettings.instance.load();
      await ViewStore.instance.loadIfNeeded();
      await PrefsStore.instance.loadIfNeeded();
      await RecentStore.instance.loadIfNeeded();
      AppLockController.instance.load();
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _checking = false;
        _coreError = trError('$error');
      });
      return;
    }

    final granted = await _hasPermission();
    if (!mounted) return;
    setState(() {
      _checking = false;
      _permissionGranted = granted;
      _bootstrapped = true;
    });
    // 恢复上次启用的高权限模式（辅助进程可能已随系统重启消失）。
    unawaited(PrivilegeStore.instance.restore());
    if (AppLockController.instance.enabled) {
      unawaited(AppLockController.instance.authenticate());
    }
    if (granted) {
      unawaited(_afterPermissionGranted());
    }
  }

  /// 权限就绪后处理快捷方式冷启动路径（锁定时由 AppLockController 排队）。
  Future<void> _afterPermissionGranted() async {
    if (_afterPermissionStarted) return;
    _afterPermissionStarted = true;
    final path = await PlatformService.consumeStartupPath();
    if (path == null || path.isEmpty) return;
    AppLockController.instance.handleExternalPath(path);
  }

  Future<void> _refreshPermission() async {
    final granted = await _hasPermission();
    if (!mounted) return;
    final wasGranted = _permissionGranted;
    setState(() => _permissionGranted = granted);
    if (granted && !wasGranted && _bootstrapped) {
      _afterPermissionStarted = false;
      await _afterPermissionGranted();
    }
  }

  Future<bool> _hasPermission() async {
    if (!Platform.isAndroid) return true;
    return PlatformService.hasStoragePermission();
  }

  Future<void> _request() async {
    await PlatformService.requestStoragePermission();
    await _refreshPermission();
  }

  Future<void> _retryBootstrap() => _bootstrap();

  @override
  Widget build(BuildContext context) {
    if (_checking) {
      return const Scaffold(body: Center(child: CircularProgressIndicator()));
    }
    if (_coreError != null) {
      return _CoreErrorScreen(message: _coreError!, onRetry: _retryBootstrap);
    }
    if (!_permissionGranted) {
      return _PermissionScreen(onRequest: _request);
    }
    return HomeScreen(version: _version);
  }
}

class _CoreErrorScreen extends StatelessWidget {
  const _CoreErrorScreen({required this.message, required this.onRetry});

  final String message;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 480),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.memory_rounded, size: 56),
                const SizedBox(height: 16),
                Text(
                  tr('无法加载 Rust 核心'),
                  style: Theme.of(context).textTheme.titleLarge,
                ),
                const SizedBox(height: 12),
                Text(
                  message,
                  textAlign: TextAlign.center,
                  style: TextStyle(
                    color: Theme.of(context).colorScheme.onSurfaceVariant,
                  ),
                ),
                const SizedBox(height: 24),
                FilledButton.tonal(onPressed: onRetry, child: Text(tr('重试'))),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _PermissionScreen extends StatelessWidget {
  const _PermissionScreen({required this.onRequest});

  final VoidCallback onRequest;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 480),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Container(
                  padding: const EdgeInsets.all(20),
                  decoration: BoxDecoration(
                    color: scheme.primaryContainer,
                    shape: BoxShape.circle,
                  ),
                  child: Icon(
                    Icons.folder_shared_rounded,
                    size: 48,
                    color: scheme.onPrimaryContainer,
                  ),
                ),
                const SizedBox(height: 24),
                Text(
                  tr('需要存储权限'),
                  style: Theme.of(context).textTheme.headlineSmall,
                ),
                const SizedBox(height: 12),
                Text(
                  tr(
                    '安序需要「所有文件访问权限」来浏览和管理设备上的文件。所有读取与修改都由本地 Rust 核心完成，不会上传任何数据。',
                  ),
                  textAlign: TextAlign.center,
                  style: TextStyle(color: scheme.onSurfaceVariant),
                ),
                const SizedBox(height: 28),
                SizedBox(
                  width: double.infinity,
                  child: FilledButton(
                    onPressed: onRequest,
                    child: Text(tr('前往授权')),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
