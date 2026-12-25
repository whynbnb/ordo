import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:ordo/src/core/models.dart';
import 'package:ordo/src/services/ordo_service.dart';

/// 端到端验证 Dart <-> Rust 的 C ABI。
///
/// 需要先构建本机动态库并指定路径：
///   cargo build --manifest-path rust/Cargo.toml
///   ORDO_CORE_LIB=rust/target/debug/libordo_core.dylib flutter test test/ffi_integration_test.dart
void main() {
  final lib = Platform.environment['ORDO_CORE_LIB'];
  if (lib == null || lib.isEmpty) {
    test('跳过 FFI 集成测试', () {}, skip: '未设置 ORDO_CORE_LIB');
    return;
  }

  final service = OrdoService.instance;

  test('ping 返回核心信息', () async {
    final info = await service.ping();
    expect(info['name'], 'Ordo');
    expect(info['core'], 'ordo_core');
  });

  test('目录 / 文件 / 复制 / 重命名 / 删除 全流程', () async {
    final root = Directory.systemTemp.createTempSync('ordo_ffi_');
    addTearDown(() => root.deleteSync(recursive: true));

    final folder = await service.createDir('${root.path}/demo');
    expect(folder.isDir, isTrue);

    final file = await service.createFile('${root.path}/demo/note.txt');
    expect(file.isDir, isFalse);

    await service.writeText('${root.path}/demo/note.txt', '你好, Ordo');
    final content = await service.readText('${root.path}/demo/note.txt');
    expect(content.content, '你好, Ordo');

    final listing = await service.listDir('${root.path}/demo');
    expect(listing.map((e) => e.name), contains('note.txt'));

    final renamed = await service.rename(
      '${root.path}/demo/note.txt',
      'renamed.txt',
    );
    expect(renamed.name, 'renamed.txt');

    final dest = await service.createDir('${root.path}/dest');
    expect(dest.isDir, isTrue);

    final copy = await service.copy(['${root.path}/demo'], dest.path);
    expect(copy.done, 1);

    final results = await service.search(root.path, 'renamed');
    expect(results.entries.length, 2);

    final roots = await service.storageRoots();
    expect(roots, isA<List>());

    final deleted = await service.delete([
      '${root.path}/demo',
      '${root.path}/dest',
    ], toTrash: false);
    expect(deleted.deleted, 2);
    expect(deleted.errors, isEmpty);
  });

  test('读取原始字节', () async {
    final root = Directory.systemTemp.createTempSync('ordo_bytes_');
    addTearDown(() => root.deleteSync(recursive: true));

    final file = '${root.path}/bin.dat';
    final bytes = await service.writeBytes(
      file,
      Uint8List.fromList([1, 2, 3, 4, 5]),
    );
    expect(bytes.size, 5);

    final read = await service.readBytes(file);
    expect(read, [1, 2, 3, 4, 5]);
  });

  // 远程连接配置的增删查（不需要真实服务器）。
  test('连接配置可保存、读取、删除并持久化', () async {
    final dir = Directory.systemTemp.createTempSync('ordo_cfg_');
    addTearDown(() => dir.deleteSync(recursive: true));
    service.configInit(
      configDir: '${dir.path}/config',
      cacheDir: '${dir.path}/cache',
    );

    final initial = await service.profiles();
    expect(initial, isEmpty);

    final saved = await service.saveProfile(
      const ConnectionProfile(
        id: '',
        name: '测试 FTP',
        kind: 'ftp',
        host: '127.0.0.1',
        port: 21,
        username: 'user',
        password: 'pass',
        basePath: '/pub',
        share: '',
        domain: '',
        secure: false,
        insecureTls: false,
      ),
    );
    expect(saved.id, isNotEmpty);
    expect(saved.name, '测试 FTP');

    final listed = await service.profiles();
    expect(listed.length, 1);
    expect(listed.first.host, '127.0.0.1');

    await service.removeProfile(saved.id);
    expect(await service.profiles(), isEmpty);
  });

  test('文件服务器可保存配置、启动与停止', () async {
    final share = Directory.systemTemp.createTempSync('ordo_share_');
    final cfgDir = Directory.systemTemp.createTempSync('ordo_srvcfg_');
    addTearDown(() {
      share.deleteSync(recursive: true);
      cfgDir.deleteSync(recursive: true);
    });
    service.configInit(
      configDir: cfgDir.path,
      cacheDir: '${cfgDir.path}/cache',
    );

    const config = ServerConfig(
      root: '',
      http: true,
      httpPort: 18080,
      ftp: true,
      ftpPort: 12121,
      auth: false,
      username: '',
      password: '',
      readOnly: false,
    );
    final withRoot = config.copyWith(root: share.path);
    final saved = await service.serverSaveConfig(withRoot);
    expect(saved.root, share.path);
    expect((await service.serverLoadConfig()).httpPort, 18080);

    final status = await service.serverStart(withRoot);
    expect(status.running, isTrue);
    expect(status.httpPort, 18080);
    expect(status.ftpPort, 12121);
    expect(status.httpUrl, contains('http://'));

    final stopped = await service.serverStop();
    expect(stopped.running, isFalse);
    expect(stopped.httpPort, isNull);
  });

  test('任务进度可查询与取消', () async {
    final id = service.jobCreate();
    expect(service.jobStatus(id).progress, 0);
    service.jobCancel(id);
    expect(service.jobStatus(id).cancelled, isTrue);
    service.jobCleanup(id);
    expect(service.jobStatus(id).total, 0);
  });

  test('归档压缩与解压（zip / tar.gz / 加密）', () async {
    final root = Directory.systemTemp.createTempSync('ordo_arc_');
    addTearDown(() => root.deleteSync(recursive: true));
    final file = '${root.path}/a.txt';
    await service.writeText(file, 'hello archive');

    final zip = '${root.path}/out.zip';
    await service.archiveCreate([file], zip);
    final entries = await service.archiveList(zip);
    expect(entries.any((e) => e.name.contains('a.txt')), isTrue);

    final outDir = '${root.path}/out';
    await service.archiveExtract(zip, outDir);
    expect((await service.readText('$outDir/a.txt')).content, 'hello archive');

    // tar.gz
    final targz = '${root.path}/out.tar.gz';
    await service.archiveCreate([file], targz);
    expect(
      (await service.archiveList(targz)).any((e) => e.name.contains('a.txt')),
      isTrue,
    );
    final targzOut = '${root.path}/targz';
    await service.archiveExtract(targz, targzOut);
    expect(
      (await service.readText('$targzOut/a.txt')).content,
      'hello archive',
    );

    // 加密 zip：空密码应提示需要密码，正确密码可解压
    final enc = '${root.path}/enc.zip';
    await service.archiveCreate([file], enc, password: 'pw');
    expect((await service.archiveList(enc)).any((e) => e.encrypted), isTrue);
    await expectLater(
      service.archiveExtract(enc, '${root.path}/encbad'),
      throwsA(isA<Exception>()),
    );
    final encOut = '${root.path}/encok';
    await service.archiveExtract(enc, encOut, password: 'pw');
    expect((await service.readText('$encOut/a.txt')).content, 'hello archive');
  });

  test('存储分析', () async {
    final root = Directory.systemTemp.createTempSync('ordo_an_');
    addTearDown(() => root.deleteSync(recursive: true));

    await service.writeText('${root.path}/a.txt', 'hello');
    await service.writeBytes(
      '${root.path}/big.bin',
      Uint8List.fromList(List.filled(9000, 1)),
    );
    final duplicate = Uint8List.fromList(List.filled(5000, 2));
    await service.writeBytes('${root.path}/dup1.bin', duplicate);
    await service.writeBytes('${root.path}/dup2.bin', duplicate);

    final result = await service.analyze(root.path);
    expect(result.fileCount, 4);
    expect(result.largest.first.name, 'big.bin');
    expect(result.duplicates.length, 1);
    expect(result.duplicates.first.files.length, 2);
  });

  test('公文包创建 / 扫描 / 同步 / 冲突 / 移除绑定', () async {
    final root = Directory.systemTemp.createTempSync('ordo_briefcase_');
    addTearDown(() => root.deleteSync(recursive: true));
    final configDir = '${root.path}/config';
    final briefcase = '${root.path}/usb';
    final workspace = '${root.path}/workspace';
    await service.createDir(briefcase);
    await service.createDir(workspace);
    await service.createDir('$briefcase/from-usb');
    await service.writeText('$briefcase/from-usb/file.txt', 'briefcase data');
    await service.writeText('$workspace/keep.txt', 'keep');
    await service.writeText('$workspace/.env', 'secret');
    await service.writeText('$workspace/skip.tmp', 'tmp');
    service.configInit(configDir: configDir, cacheDir: '${root.path}/cache');

    final binding = await service.briefcaseBind(
      briefcasePath: briefcase,
      workspacePath: workspace,
      name: 'Test',
      exclusions: ['*.tmp', 'cache/'],
    );
    expect(binding.briefcaseId, isNotEmpty);
    expect(binding.name, 'Test');
    expect(binding.briefcase.path, briefcase);
    final state = await service.briefcaseState();
    expect(state.deviceId, isNotEmpty);
    expect(state.deviceShortId.length, 8);
    expect(state.bindings.length, 1);

    final configText = (await service.readText(
      '$briefcase/.ordoa-briefcase.json',
    )).content;
    expect(configText, contains('"format": "ordoa-briefcase"'));
    expect(configText.contains('node_modules/'), isFalse);

    var plan = await service.briefcasePlan(binding.briefcaseId);
    expect(plan.hasChanges, isTrue);
    expect(plan.uploadCount, 2);
    expect(plan.downloadCount, 1);
    var result = await service.briefcaseApply(binding.briefcaseId, plan.planId);
    expect(result.failed, 0);
    expect(result.succeeded, 3);
    expect((await service.readText('$briefcase/keep.txt')).content, 'keep');
    expect((await service.readText('$briefcase/.env')).content, 'secret');
    expect(
      (await service.readText('$workspace/from-usb/file.txt')).content,
      'briefcase data',
    );
    await expectLater(
      service.stat('$briefcase/skip.tmp'),
      throwsA(isA<Exception>()),
    );

    plan = await service.briefcasePlan(binding.briefcaseId);
    expect(plan.hasChanges, isFalse);

    // 两侧同时修改同一文件 → 默认保留两者并生成冲突副本。
    await service.writeText('$workspace/keep.txt', 'local edit');
    await service.writeText('$briefcase/keep.txt', 'briefcase edit');
    plan = await service.briefcasePlan(binding.briefcaseId);
    expect(plan.conflictCount, 1);
    final conflict = plan.changes.single;
    expect(conflict.conflictPath, isNotNull);
    expect(conflict.conflictPath, startsWith('keep (ordoa-conflict-'));
    result = await service.briefcaseApply(binding.briefcaseId, plan.planId);
    expect(result.failed, 0);
    expect(
      (await service.readText('$workspace/keep.txt')).content,
      'briefcase edit',
    );
    expect(
      (await service.readText('$briefcase/keep.txt')).content,
      'briefcase edit',
    );
    expect(
      (await service.readText('$workspace/${conflict.conflictPath}')).content,
      'local edit',
    );
    expect(
      (await service.readText('$briefcase/${conflict.conflictPath}')).content,
      'local edit',
    );
    plan = await service.briefcasePlan(binding.briefcaseId);
    expect(plan.hasChanges, isFalse);

    // 保存排除规则与修改策略（不会立即生效到当前计划，但会写入配置）。
    await service.briefcaseSetExclusions(binding.briefcaseId, [
      '*.tmp',
      '*.log',
    ]);
    final configAfter = await service.briefcasePlan(binding.briefcaseId);
    expect(configAfter.config.exclude, ['*.tmp', '*.log']);
    final updatedPolicy = await service.briefcaseSetPolicy(
      binding.briefcaseId,
      BriefcaseConflictPolicy.preferBriefcase,
    );
    expect(
      updatedPolicy.conflictPolicy,
      BriefcaseConflictPolicy.preferBriefcase,
    );

    await service.briefcaseRemove(binding.briefcaseId);
    expect((await service.briefcaseState()).bindings, isEmpty);
    // 移除绑定不删除任何一侧文件。
    expect((await service.stat('$briefcase/keep.txt')).isDir, isFalse);
    expect((await service.stat('$workspace/keep.txt')).isDir, isFalse);
  });

  test('WebDAV 连续下载两个文件（安装第一个 APK 后可继续下载）', () async {
    final share = Directory.systemTemp.createTempSync('ordo_dav_share_');
    final cfg = Directory.systemTemp.createTempSync('ordo_dav_cfg_');
    addTearDown(() async {
      await service.serverStop();
      share.deleteSync(recursive: true);
      cfg.deleteSync(recursive: true);
    });
    File('${share.path}/first.apk').writeAsBytesSync([1, 2, 3]);
    File('${share.path}/second.apk').writeAsBytesSync([4, 5, 6, 7]);
    service.configInit(configDir: cfg.path, cacheDir: '${cfg.path}/cache');

    final status = await service.serverStart(
      ServerConfig(
        root: share.path,
        http: true,
        httpPort: 0,
        ftp: false,
        ftpPort: 0,
        auth: false,
        username: '',
        password: '',
        readOnly: false,
      ),
    );
    expect(status.httpPort, isNotNull);

    final profile = await service.saveProfile(
      ConnectionProfile(
        id: 'dav-test',
        name: 'DAV Test',
        kind: 'webdav',
        host: '127.0.0.1',
        port: status.httpPort!,
        username: '',
        password: '',
        basePath: '',
        share: '',
        domain: '',
        secure: false,
        insecureTls: false,
      ),
    );

    final first = await service.downloadToCache(
      'webdav://${profile.id}/first.apk',
    );
    expect(File(first.path).readAsBytesSync(), [1, 2, 3]);

    final second = await service.downloadToCache(
      'webdav://${profile.id}/second.apk',
    );
    expect(File(second.path).readAsBytesSync(), [4, 5, 6, 7]);

    final listing = await service.listDir('webdav://${profile.id}/');
    expect(
      listing.map((entry) => entry.name),
      containsAll(['first.apk', 'second.apk']),
    );
    await service.removeProfile(profile.id);
    // 安装 / 打开第一个文件后缓存仍保留，不会影响后续下载。
    expect(File(first.path).existsSync(), isTrue);
    expect(File(second.path).existsSync(), isTrue);
  });
}
