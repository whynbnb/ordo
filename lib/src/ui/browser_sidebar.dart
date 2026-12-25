import 'package:flutter/material.dart';

import '../core/format.dart';
import '../core/models.dart';
import '../i18n/i18n.dart';
import '../state/favorites.dart';

/// 平板 / 宽屏浏览页左侧的位置导航栏宽度断点。
const double ordoBrowserSidebarBreakpoint = 1000;

/// 宽屏浏览页的左侧位置导航：存储卷与收藏，便于不离开当前标签快速跳转。
class BrowserSidebar extends StatelessWidget {
  const BrowserSidebar({
    super.key,
    required this.currentPath,
    required this.roots,
    required this.rootsLoading,
    required this.onNavigate,
  });

  static const double width = 260;

  final String currentPath;
  final List<StorageRoot> roots;
  final bool rootsLoading;
  final void Function(String path, String title) onNavigate;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final favorites = FavoritesStore.instance.items;
    return Material(
      color: scheme.surfaceContainerLow,
      child: SafeArea(
        top: false,
        bottom: false,
        right: false,
        child: SizedBox(
          width: width,
          child: ListView(
            padding: const EdgeInsets.fromLTRB(10, 12, 10, 24),
            children: [
              _sectionLabel(context, tr('位置')),
              if (rootsLoading)
                const Padding(
                  padding: EdgeInsets.symmetric(vertical: 12),
                  child: Center(
                    child: SizedBox(
                      width: 18,
                      height: 18,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    ),
                  ),
                )
              else if (roots.isEmpty)
                Padding(
                  padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
                  child: Text(
                    tr('未发现可用的存储卷'),
                    style: Theme.of(context).textTheme.bodySmall
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                )
              else
                for (final root in roots)
                  _SidebarTile(
                    icon: _rootIcon(root),
                    label: tr(root.name),
                    tooltip: root.path,
                    selected: _isWithin(currentPath, root.path),
                    onTap: root.readable
                        ? () => onNavigate(root.path, tr(root.name))
                        : null,
                  ),
              if (favorites.isNotEmpty) ...[
                const SizedBox(height: 10),
                Divider(height: 1, color: scheme.outlineVariant),
                const SizedBox(height: 10),
                _sectionLabel(context, tr('收藏')),
                for (final favorite in favorites)
                  _SidebarTile(
                    icon: isRemotePath(favorite.path)
                        ? Icons.cloud_rounded
                        : Icons.star_rounded,
                    label: favorite.name,
                    tooltip: favorite.path,
                    selected: currentPath == favorite.path,
                    onTap: () => onNavigate(favorite.path, favorite.name),
                  ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  Widget _sectionLabel(BuildContext context, String text) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 6),
      child: Text(
        text,
        style: Theme.of(context).textTheme.labelLarge?.copyWith(
          color: Theme.of(context).colorScheme.primary,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }

  IconData _rootIcon(StorageRoot root) {
    return switch (root.kind) {
      'usb' => Icons.usb_rounded,
      'external' => Icons.sd_card_rounded,
      _ => root.removable ? Icons.sd_card_rounded : Icons.smartphone_rounded,
    };
  }

  bool _isWithin(String path, String root) {
    if (path == root) return true;
    if (root.endsWith('/')) return path.startsWith(root);
    return path.startsWith('$root/');
  }
}

class _SidebarTile extends StatelessWidget {
  const _SidebarTile({
    required this.icon,
    required this.label,
    required this.tooltip,
    required this.selected,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final String tooltip;
  final bool selected;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final tile = Padding(
      padding: const EdgeInsets.only(bottom: 2),
      child: ListTile(
        dense: true,
        visualDensity: VisualDensity.compact,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(10)),
        leading: Icon(
          icon,
          size: 20,
          color: selected ? scheme.primary : scheme.onSurfaceVariant,
        ),
        title: Text(
          label,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontWeight: selected ? FontWeight.w600 : FontWeight.normal,
          ),
        ),
        selected: selected,
        selectedTileColor: scheme.secondaryContainer.withValues(alpha: 0.75),
        selectedColor: scheme.onSecondaryContainer,
        onTap: onTap,
      ),
    );
    return tooltip.isEmpty ? tile : Tooltip(message: tooltip, child: tile);
  }
}
