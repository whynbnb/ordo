import 'package:flutter_test/flutter_test.dart';
import 'package:ordo/src/core/format.dart';
import 'package:ordo/src/core/models.dart';
import 'package:ordo/src/i18n/i18n.dart';

void main() {
  group('i18n', () {
    test('english dictionary has common entries', () {
      expect(enTranslations['取消'], 'Cancel');
      expect(enTranslations['保存'], 'Save');
      expect(enTranslations['删除'], 'Delete');
      expect(
        enTranslations['启动失败：{error}'],
        'Start failed: {error}',
      );
    });

    test('rust error maps', () {
      expect(enErrorMessages['未找到'], 'Not found');
      expect(
        enErrorPrefixes.any((e) => e.$1 == '打开失败：'),
        isTrue,
      );
    });
  });

  group('formatBytes', () {
    test('formats common sizes', () {
      expect(formatBytes(0), '0 B');
      expect(formatBytes(512), '512 B');
      expect(formatBytes(1024), '1.0 KB');
      expect(formatBytes(1024 * 1024 * 3), '3.0 MB');
    });
  });

  group('paths', () {
    test('joinPath', () {
      expect(
        joinPath('/storage/emulated/0', 'Download'),
        '/storage/emulated/0/Download',
      );
      expect(joinPath('/storage/emulated/0/', 'a'), '/storage/emulated/0/a');
    });

    test('parentOf', () {
      expect(parentOf('/storage/emulated/0/a'), '/storage/emulated/0');
      expect(parentOf('/a'), '/');
      expect(parentOf('/'), '/');
    });

    test('parentOf remote URIs', () {
      expect(parentOf('webdav://abc/'), 'webdav://abc/');
      expect(parentOf('webdav://abc'), 'webdav://abc');
      expect(parentOf('webdav://abc/a'), 'webdav://abc/');
      expect(parentOf('webdav://abc/a/b'), 'webdav://abc/a');
      expect(parentOf('sftp://abc/a/b/'), 'sftp://abc/a');
    });

    test('baseName', () {
      expect(baseName('/storage/emulated/0/a.txt'), 'a.txt');
      expect(baseName('/storage/emulated/0/'), '0');
    });

    test('breadcrumbs', () {
      final crumbs = breadcrumbs('/storage/emulated/0/a');
      expect(crumbs.length, 4);
      expect(crumbs.last, ('a', '/storage/emulated/0/a'));
    });
  });

  group('transfer result', () {
    test('parses completed sources for retry', () {
      final result = TransferResult.fromJson({
        'done': 1,
        'errors': ['/b: failed'],
        'completed': ['/a'],
      });
      expect(result.done, 1);
      expect(result.completed, ['/a']);
      expect(result.errors, ['/b: failed']);
    });
  });

  group('remote paths', () {
    test('recognizes every supported remote scheme', () {
      expect(isRemotePath('webdav://id/a'), isTrue);
      expect(isRemotePath('ftp://id/a'), isTrue);
      expect(isRemotePath('sftp://id/a'), isTrue);
      expect(isRemotePath('smb://id/share/a'), isTrue);
      expect(isRemotePath('/storage/emulated/0/a'), isFalse);
      expect(isRemotePath('content://media/1'), isFalse);
    });
  });

  group('briefcase models', () {
    test('parses bindings, policies and plans', () {
      expect(
        parseBriefcaseConflictPolicy('preferBriefcase'),
        BriefcaseConflictPolicy.preferBriefcase,
      );
      expect(
        parseBriefcaseConflictPolicy('1'),
        BriefcaseConflictPolicy.preferLocal,
      );
      final plan = BriefcasePlan.fromJson({
        'planId': 7,
        'briefcaseId': 'id-1',
        'binding': {
          'briefcaseId': 'id-1',
          'name': 'USB',
          'briefcase': {'kind': 'local', 'path': '/usb'},
          'workspace': {'kind': 'local', 'path': '/work'},
          'lastSyncAt': '2026-12-14T12:34:56Z',
          'conflictPolicy': 'keepBoth',
        },
        'config': {
          'format': 'ordoa-briefcase',
          'version': 1,
          'id': 'id-1',
          'exclude': ['*.tmp'],
        },
        'changes': [
          {
            'relativePath': 'a.txt',
            'kind': 'conflictKeepBoth',
            'localHash': 'a',
            'briefcaseHash': 'b',
            'conflictPath': 'a (ordoa-conflict-1-20261214-123456).txt',
          },
        ],
        'uploadCount': 0,
        'downloadCount': 0,
        'deleteCount': 0,
        'conflictCount': 1,
        'hasChanges': true,
      });
      expect(plan.planId, 7);
      expect(plan.binding.conflictPolicy, BriefcaseConflictPolicy.keepBoth);
      expect(plan.config.exclude, ['*.tmp']);
      expect(plan.changes.single.isConflict, isTrue);
      expect(plan.conflictCount, 1);
    });
  });
}
