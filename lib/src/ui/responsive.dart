import 'dart:math' as math;

import 'package:flutter/material.dart';

/// Ordo 的窗口宽度分级（参照 Material 3 window size classes）。
enum OrdoWindowClass { compact, medium, expanded, large }

const double ordoMediumBreakpoint = 600;
const double ordoExpandedBreakpoint = 840;
const double ordoLargeBreakpoint = 1200;

/// 平板上普通对话框的最大宽度。
const double ordoDialogMaxWidth = 560;

/// 平板上由底部面板转换而来的居中面板最大宽度。
const double ordoAdaptiveSheetMaxWidth = 520;

OrdoWindowClass ordoWindowClassOf(double width) {
  if (width >= ordoLargeBreakpoint) return OrdoWindowClass.large;
  if (width >= ordoExpandedBreakpoint) return OrdoWindowClass.expanded;
  if (width >= ordoMediumBreakpoint) return OrdoWindowClass.medium;
  return OrdoWindowClass.compact;
}

OrdoWindowClass ordoWindowClass(BuildContext context) =>
    ordoWindowClassOf(MediaQuery.sizeOf(context).width);

/// 是否为平板 / 折叠屏展开态 / 分屏宽屏（宽度 >= 600dp）。
bool ordoIsTablet(BuildContext context) =>
    MediaQuery.sizeOf(context).width >= ordoMediumBreakpoint;

/// 是否适合使用两栏布局（宽度 >= 840dp）。
bool ordoIsExpanded(BuildContext context) =>
    MediaQuery.sizeOf(context).width >= ordoExpandedBreakpoint;

/// 返回居中且限制最大可读宽度的列表内边距。
///
/// 手机上保持 [compactHorizontal]；平板上左右留白随内容宽度增加而增大，
/// 避免表单、列表和文字在横屏大屏上被拉成长条。
EdgeInsets ordoContentInsets(
  BuildContext context, {
  double maxWidth = 900,
  double compactHorizontal = 16,
  double wideHorizontal = 24,
  double top = 8,
  double bottom = 32,
}) {
  final width = MediaQuery.sizeOf(context).width;
  final horizontal = math.max(
    width >= ordoMediumBreakpoint ? wideHorizontal : compactHorizontal,
    (width - maxWidth) / 2,
  );
  return EdgeInsets.fromLTRB(horizontal, top, horizontal, bottom);
}

/// 让普通对话框在平板上保持可读宽度，而不是几乎占满整个横屏。
EdgeInsets ordoDialogInsetPadding(BuildContext context) {
  final size = MediaQuery.sizeOf(context);
  if (size.width < ordoMediumBreakpoint) {
    return const EdgeInsets.symmetric(horizontal: 40, vertical: 24);
  }
  final horizontal = math.max(24.0, (size.width - ordoDialogMaxWidth) / 2);
  return EdgeInsets.symmetric(horizontal: horizontal, vertical: 24);
}

/// 在平板 / 宽屏上把对话框边距限制为可读宽度（由 MaterialApp.builder 注入）。
ThemeData ordoThemeForWindow(BuildContext context, ThemeData theme) {
  return theme.copyWith(
    dialogTheme: theme.dialogTheme.copyWith(
      insetPadding: ordoDialogInsetPadding(context),
    ),
  );
}

/// 自适应底部面板：手机从底部弹出，平板改为居中且限制宽高的对话框。
///
/// 这样操作菜单、详情、筛选和选择器不会在平板横屏上铺满整个屏幕宽度。
Future<T?> showAdaptiveSheet<T>({
  required BuildContext context,
  required WidgetBuilder builder,
  bool isScrollControlled = false,
  bool showDragHandle = true,
  bool isDismissible = true,
  bool enableDrag = true,
  bool useSafeArea = false,
  Color? backgroundColor,
  ShapeBorder? shape,
  Clip? clipBehavior,
}) {
  if (!ordoIsTablet(context)) {
    return showModalBottomSheet<T>(
      context: context,
      builder: builder,
      isScrollControlled: isScrollControlled,
      showDragHandle: showDragHandle,
      isDismissible: isDismissible,
      enableDrag: enableDrag,
      useSafeArea: useSafeArea,
      backgroundColor: backgroundColor,
      shape: shape,
      clipBehavior: clipBehavior,
    );
  }

  final media = MediaQuery.of(context);
  final availableHeight =
      media.size.height - media.viewInsets.bottom - media.padding.vertical;
  final maxHeight = math.max(200.0, math.min(680.0, availableHeight - 64));

  return showDialog<T>(
    context: context,
    barrierDismissible: isDismissible,
    builder: (dialogContext) {
      return Dialog(
        clipBehavior: clipBehavior ?? Clip.antiAlias,
        backgroundColor: backgroundColor,
        shape: shape,
        child: MediaQuery.removeViewInsets(
          context: dialogContext,
          removeBottom: true,
          child: ConstrainedBox(
            constraints: BoxConstraints(
              minWidth: 360,
              maxWidth: ordoAdaptiveSheetMaxWidth,
              maxHeight: maxHeight,
            ),
            child: builder(dialogContext),
          ),
        ),
      );
    },
  );
}
