//! 新建文档 Modal 及其目标目录选项编解码。

use melody_plugin_sdk::{ui, ViewNode, ViewSelectOption};

use crate::model::NoteMeta;
use crate::plugin::NotesPlugin;
use crate::text::{dir_label, file_name_for, join_relative};
use crate::tree::all_dirs;
use crate::view::widgets::labeled_select;

/// 新建目录下拉框里「根目录」的选项值。
pub(crate) const ROOT_DEST_VALUE: &str = "root";

/// 新建目录下拉框里普通目录的选项值前缀。
const DIR_DEST_PREFIX: &str = "dir:";

/// 新建文档「目标目录」下拉框最多多少个选项（协议上限 64，根目录占 1 个）。
const MAX_MODAL_DIR_OPTIONS: usize = 64;

/// 目录下拉框的选项值：根目录是 `root`，其余是 `dir:<相对路径>`。
pub(crate) fn dest_value(dest: Option<&str>) -> String {
    match dest {
        None => ROOT_DEST_VALUE.to_string(),
        Some(dir) => format!("{DIR_DEST_PREFIX}{dir}"),
    }
}

/// 从下拉框的选项值还原目标目录（`None` = 根目录）。
pub(crate) fn dest_from_value(value: &str) -> Option<String> {
    value
        .strip_prefix(DIR_DEST_PREFIX)
        .map(str::to_string)
        .filter(|dir| !dir.is_empty())
}

/// 新建下拉框的选项：根目录 + 全部子目录（最多 [`MAX_MODAL_DIR_OPTIONS`] 个）。
pub(crate) fn dest_options(dirs: &[String]) -> Vec<ViewSelectOption> {
    let mut options = vec![ui::select_option(ROOT_DEST_VALUE, dir_label(""))];
    for dir in dirs.iter().take(MAX_MODAL_DIR_OPTIONS.saturating_sub(1)) {
        options.push(ui::select_option(
            format!("{DIR_DEST_PREFIX}{dir}"),
            dir.clone(),
        ));
    }
    options
}

/// 新建文档的预测路径说明（不落盘，只做提示）。
pub(crate) fn predicted_path(dest: Option<&str>, draft: &str) -> String {
    if draft.trim().is_empty() {
        return "填写标题后这里会显示将要创建的路径".to_string();
    }
    match file_name_for(draft) {
        Ok(name) => {
            let path = match dest {
                Some(dir) => join_relative(dir, &name),
                None => name,
            };
            format!("将创建：{path}")
        }
        Err(error) => error.message().to_string(),
    }
}

impl NotesPlugin {
    /// 新建文档 Modal：标题 + 目标目录 + 「创建后立即编辑」+ 预测路径 + 取消 / 创建。
    ///
    /// 宿主渲染层没有 `Esc`，所以必须给出显式「取消」；关闭按钮与遮罩点击
    /// 都会回传 `ModalClosed`，两条路径都清状态。
    pub(crate) fn render_create_modal(&mut self, notes: &[NoteMeta]) -> ViewNode {
        let options = dest_options(&all_dirs(notes));
        let values: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let selected = self.resolve_dest(&values);
        let predicted = predicted_path(self.modal_dest.as_deref(), &self.draft);
        let body = ui::vstack_tight(vec![
            ui::input(
                "notes.draft",
                self.draft.clone(),
                Some("标题"),
                Some("例如：周报 2026-W12"),
            ),
            labeled_select(
                "notes.create.dest",
                "目标目录",
                "根目录",
                options,
                &selected,
            ),
            ui::checkbox("notes.create.edit", "创建后立即进入编辑", self.create_edit),
            ui::muted(predicted),
            ui::hstack(vec![
                ui::spacer(),
                ui::ghost_button("notes.create-cancel", "取消"),
                ui::primary_button("notes.create", "创建"),
            ]),
        ]);
        ui::modal("notes.create-modal", self.creating, "新建文档", body)
    }

    // 状态与缓存
}
