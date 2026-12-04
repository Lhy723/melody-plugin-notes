//! 事件处理：把宿主回传的 `UiEvent` 翻译成插件状态变更。

use melody_plugin_sdk::{Context, UiEvent};

use crate::ids::lookup;
use crate::model::Status;
use crate::plugin::NotesPlugin;
use crate::text::{truncate_chars, MAX_DRAFT_CHARS, MAX_EDITOR_CHARS, MAX_QUERY_CHARS};
use crate::view::modal::dest_from_value;

impl NotesPlugin {
    pub(crate) fn handle_event(&mut self, context: &Context, event: &UiEvent) {
        match event {
            UiEvent::InputChanged { id, value } if id == "notes.query" => {
                // 输入框的 value 会回到视图里，超过协议上限会让整棵树校验失败。
                self.query = truncate_chars(value, MAX_QUERY_CHARS);
            }
            UiEvent::InputChanged { id, value } if id == "notes.draft" => {
                self.draft = truncate_chars(value, MAX_DRAFT_CHARS);
            }
            UiEvent::TextareaChanged { id, value } if id == "notes.content.editor" => {
                let clipped = truncate_chars(value, MAX_EDITOR_CHARS);
                if clipped.chars().count() < value.chars().count() {
                    self.set_status(Status::error(format!(
                        "编辑器最多 {MAX_EDITOR_CHARS} 字符，超出部分已截断；更长请用外部编辑器"
                    )));
                }
                self.editor = clipped;
            }
            UiEvent::ButtonClick { id } if id == "notes.create-toggle" => self.open_create(),
            UiEvent::ButtonClick { id } if id == "notes.content.create" => self.open_create(),
            UiEvent::ButtonClick { id } if id == "notes.create-cancel" => self.close_create(),
            UiEvent::ButtonClick { id } if id == "notes.create" => self.create(context),
            UiEvent::ButtonClick { id } if id == "notes.content.edit" => self.start_edit(context),
            UiEvent::ButtonClick { id } if id == "notes.content.save" => self.save_edit(context),
            UiEvent::ButtonClick { id } if id == "notes.content.cancel" => {
                self.editing = false;
                self.editor.clear();
                self.status = None;
            }
            UiEvent::ButtonClick { id } if id == "notes.content.refresh" => {
                self.invalidate_scan();
                self.set_status(Status::ok("已重新扫描目录"));
            }
            UiEvent::ModalClosed { id } if id == "notes.create-modal" => self.close_create(),
            UiEvent::CheckboxChanged { id, checked } if id == "notes.create.edit" => {
                self.create_edit = *checked;
            }
            UiEvent::SelectChanged { id, value } if id == "notes.create.dest" => {
                self.modal_dest = dest_from_value(value);
            }
            UiEvent::BreadcrumbClick { id, item_id } if id == "notes.crumbs" => {
                self.focus_from_crumb(item_id);
            }
            UiEvent::AccordionToggled {
                id,
                item_id,
                expanded,
            } if id == "notes.content.faq" => {
                if *expanded {
                    self.faq.insert(item_id.clone());
                } else {
                    self.faq.remove(item_id);
                }
            }
            UiEvent::BoxClick { id } => {
                if let Some(path) = lookup(&self.recent_cards, id) {
                    self.open_note(path);
                }
            }
            UiEvent::ListItemSelected { id, item_id } if id == "notes.list" => {
                if let Some(path) = lookup(&self.hits, item_id) {
                    self.open_note(path);
                }
            }
            UiEvent::TreeNodeSelected { id, node_id } if id == "notes.tree" => {
                if let Some(path) = lookup(&self.tree, node_id) {
                    self.open_note(path);
                }
            }
            UiEvent::TreeNodeToggled {
                id,
                node_id,
                expanded,
            } if id == "notes.tree" => {
                if let Some(path) = lookup(&self.tree, node_id) {
                    if *expanded {
                        self.expanded.insert(path);
                    } else {
                        self.expanded.remove(&path);
                    }
                }
            }
            UiEvent::CanvasClick {
                id,
                hit_id: Some(hit_id),
            } if id == "notes.content.graph" => {
                if let Some(path) = lookup(&self.graph, hit_id) {
                    self.open_note(path);
                }
            }
            _ => {}
        }
    }
}
