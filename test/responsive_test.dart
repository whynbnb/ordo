import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ordo/src/core/models.dart';
import 'package:ordo/src/ui/browser_sidebar.dart';
import 'package:ordo/src/ui/responsive.dart';

void main() {
  test('window classes follow Material breakpoints', () {
    expect(ordoWindowClassOf(360), OrdoWindowClass.compact);
    expect(ordoWindowClassOf(599), OrdoWindowClass.compact);
    expect(ordoWindowClassOf(600), OrdoWindowClass.medium);
    expect(ordoWindowClassOf(839), OrdoWindowClass.medium);
    expect(ordoWindowClassOf(840), OrdoWindowClass.expanded);
    expect(ordoWindowClassOf(1199), OrdoWindowClass.expanded);
    expect(ordoWindowClassOf(1200), OrdoWindowClass.large);
  });

  testWidgets('content insets keep wide tablets centered', (tester) async {
    tester.view.physicalSize = const Size(1200, 800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    late EdgeInsets insets;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) {
            insets = ordoContentInsets(
              context,
              maxWidth: 900,
              top: 8,
              bottom: 32,
            );
            return const SizedBox.shrink();
          },
        ),
      ),
    );
    expect(insets.left, 150);
    expect(insets.right, 150);
    expect(insets.top, 8);
    expect(insets.bottom, 32);
  });

  testWidgets('dialog theme caps dialog width on tablets', (tester) async {
    tester.view.physicalSize = const Size(1200, 800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    await tester.pumpWidget(
      MaterialApp(
        builder: (context, child) => Theme(
          data: ordoThemeForWindow(context, Theme.of(context)),
          child: child ?? const SizedBox.shrink(),
        ),
        home: Builder(
          builder: (context) => Scaffold(
            body: Center(
              child: ElevatedButton(
                onPressed: () {
                  showDialog<void>(
                    context: context,
                    builder: (_) => const AlertDialog(
                      title: Text('dialog title'),
                      content: SizedBox(
                        width: 1000,
                        child: Text('dialog body'),
                      ),
                    ),
                  );
                },
                child: const Text('open dialog'),
              ),
            ),
          ),
        ),
      ),
    );

    await tester.tap(find.text('open dialog'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsOneWidget);
    final surface = find
        .descendant(of: find.byType(Dialog), matching: find.byType(Material))
        .first;
    expect(tester.getSize(surface).width, lessThanOrEqualTo(560));
  });

  testWidgets('browser sidebar lists storage roots and navigates', (
    tester,
  ) async {
    String? navigatedPath;
    String? navigatedTitle;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Row(
            children: [
              BrowserSidebar(
                currentPath: '/storage/emulated/0/Download',
                roots: const [
                  StorageRoot(
                    name: 'TestRoot',
                    path: '/storage/emulated/0',
                    kind: 'internal',
                    total: 100,
                    free: 50,
                    removable: false,
                    readable: true,
                  ),
                ],
                rootsLoading: false,
                onNavigate: (path, title) {
                  navigatedPath = path;
                  navigatedTitle = title;
                },
              ),
              const Expanded(child: SizedBox.shrink()),
            ],
          ),
        ),
      ),
    );

    expect(find.text('TestRoot'), findsOneWidget);
    final tile = tester.widget<ListTile>(
      find.ancestor(of: find.text('TestRoot'), matching: find.byType(ListTile)),
    );
    expect(tile.selected, isTrue);
    await tester.tap(find.text('TestRoot'));
    await tester.pump();
    expect(navigatedPath, '/storage/emulated/0');
    expect(navigatedTitle, 'TestRoot');
  });

  testWidgets(
    'adaptive sheet is a bottom sheet on phones and a dialog on tablets',
    (tester) async {
      tester.view.physicalSize = const Size(400, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      String? picked;
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (context) => Scaffold(
              body: Center(
                child: ElevatedButton(
                  onPressed: () async {
                    picked = await showAdaptiveSheet<String>(
                      context: context,
                      builder: (sheetContext) => ListTile(
                        title: const Text('sheet item'),
                        onTap: () => Navigator.pop(sheetContext, 'picked'),
                      ),
                    );
                  },
                  child: const Text('open sheet'),
                ),
              ),
            ),
          ),
        ),
      );

      await tester.tap(find.text('open sheet'));
      await tester.pumpAndSettle();
      expect(find.byType(BottomSheet), findsOneWidget);
      expect(find.byType(Dialog), findsNothing);
      await tester.tap(find.text('sheet item'));
      await tester.pumpAndSettle();
      expect(picked, 'picked');

      tester.view.physicalSize = const Size(1000, 800);
      await tester.pumpAndSettle();
      await tester.tap(find.text('open sheet'));
      await tester.pumpAndSettle();
      expect(find.byType(Dialog), findsOneWidget);
      expect(find.byType(BottomSheet), findsNothing);
      await tester.tap(find.text('sheet item'));
      await tester.pumpAndSettle();
      expect(picked, 'picked');
    },
  );
}
