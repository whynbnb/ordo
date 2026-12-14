import 'package:flutter/widgets.dart';

import '../services/platform_service.dart';
import 'navigation.dart';
import 'prefs_store.dart';

/// 应用锁的全局状态：设置变更即时生效，并作为外部路径跳转的统一门禁。
class AppLockController extends ChangeNotifier {
  AppLockController._();

  static final AppLockController instance = AppLockController._();

  static const String _key = 'app_lock';

  bool _ready = false;
  bool _enabled = false;
  bool _unlocked = true;
  bool _authInFlight = false;
  final List<String> _pendingPaths = [];
  bool _listening = false;

  bool get ready => _ready;
  bool get enabled => _enabled;
  bool get unlocked => _unlocked;
  bool get locked => _enabled && !_unlocked;

  /// 在偏好载入后初始化并监听设置变化。
  void load() {
    if (!_listening) {
      _listening = true;
      PrefsStore.instance.addListener(_onPrefsChanged);
    }
    final enabled = PrefsStore.instance.value(_key) == '1';
    _enabled = enabled;
    _unlocked = !enabled;
    _ready = true;
    notifyListeners();
  }

  void _onPrefsChanged() {
    final enabled = PrefsStore.instance.value(_key) == '1';
    if (enabled == _enabled) return;
    _enabled = enabled;
    if (!enabled) {
      _unlocked = true;
      _flushPending();
    }
    notifyListeners();
  }

  /// 切到后台时立即上锁。
  void onPaused() {
    if (!_ready || !_enabled || !_unlocked) return;
    _unlocked = false;
    notifyListeners();
  }

  /// 回到前台时按需重新发起解锁。
  void onResumed() {
    if (!_ready || !locked) return;
    authenticate();
  }

  Future<bool> authenticate() async {
    if (!locked) return true;
    if (_authInFlight) return false;
    _authInFlight = true;
    try {
      final available = await PlatformService.lockAvailable();
      var ok = true;
      if (available) {
        ok = await PlatformService.authenticate();
      }
      _unlocked = ok;
      notifyListeners();
      if (ok) _flushPending();
      return ok;
    } finally {
      _authInFlight = false;
    }
  }

  /// 外部入口（快捷方式 / 热启动 Intent）打开路径；锁屏期间先排队。
  void handleExternalPath(String path) {
    if (path.isEmpty) return;
    if (!_ready || locked) {
      _pendingPaths.add(path);
      return;
    }
    _scheduleOpen(path);
  }

  void _scheduleOpen(String path) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      openPathFromShortcut(path);
    });
  }

  void _flushPending() {
    if (_pendingPaths.isEmpty) return;
    final paths = List<String>.of(_pendingPaths);
    _pendingPaths.clear();
    for (final path in paths) {
      _scheduleOpen(path);
    }
  }
}
