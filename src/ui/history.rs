use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType, SelectionMode, WrapMode};

use crate::app::HistoryState;
use crate::ui::application::{AppState, HistoryAction};
use crate::ui::icons::{self, Icon, IconColor};

pub struct HistoryWindow {
    window: gtk4::ApplicationWindow,
    list: gtk4::ListBox,
    list_scroll: gtk4::ScrolledWindow,
    detail_title: gtk4::Label,
    detail_date: gtk4::Label,
    detail_buffer: gtk4::TextBuffer,
    copy_button: gtk4::Button,
    delete_button: gtk4::Button,
    feedback: gtk4::Label,
    syncing: Rc<Cell<bool>>,
    rendered_revision: Option<u64>,
}

impl HistoryWindow {
    pub fn new(app: &gtk4::Application, weak: Weak<RefCell<AppState>>) -> Self {
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Dictation history")
            .decorated(false)
            .resizable(false)
            .default_width(484)
            .default_height(320)
            .build();
        window.add_css_class("dictator-history");
        let root = gtk4::Box::new(Orientation::Vertical, 8);
        root.add_css_class("history-root");
        let header = gtk4::Box::new(Orientation::Horizontal, 8);
        let title = gtk4::Label::new(Some("Dictation history"));
        title.add_css_class("history-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        let close = gtk4::Button::new();
        close.add_css_class("icon-button");
        close.add_css_class("flat");
        close.set_child(Some(&icons::icon(Icon::Close, IconColor::Muted)));
        close.set_tooltip_text(Some("Close history (Q / Esc / Shift+H)"));
        let close_weak = weak.clone();
        close.connect_clicked(move |_| {
            if let Some(state) = close_weak.upgrade() {
                state
                    .borrow_mut()
                    .handle_history_action(HistoryAction::Close);
            }
        });
        header.append(&title);
        header.append(&close);
        let body = gtk4::Box::new(Orientation::Horizontal, 8);
        body.set_hexpand(true);
        body.set_vexpand(true);
        let list_scroll = gtk4::ScrolledWindow::new();
        list_scroll.add_css_class("history-list");
        list_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
        list_scroll.set_overlay_scrolling(false);
        list_scroll.set_size_request(170, -1);
        list_scroll.set_vexpand(true);
        list_scroll.set_hexpand(false);
        let list = gtk4::ListBox::new();
        list.set_selection_mode(SelectionMode::Single);
        list.set_activate_on_single_click(true);
        list.set_can_focus(true);
        list.set_vexpand(true);
        list.set_hexpand(true);
        list_scroll.set_child(Some(&list));
        let detail = gtk4::Box::new(Orientation::Vertical, 4);
        detail.set_hexpand(true);
        detail.set_vexpand(true);
        let detail_title = gtk4::Label::new(Some("Transcript"));
        detail_title.add_css_class("detail-title");
        detail_title.set_xalign(0.0);
        let detail_date = gtk4::Label::new(None);
        detail_date.add_css_class("detail-date");
        detail_date.set_xalign(0.0);
        let detail_buffer = gtk4::TextBuffer::new(None);
        let detail_text = gtk4::TextView::with_buffer(&detail_buffer);
        detail_text.add_css_class("transcript");
        detail_text.set_wrap_mode(WrapMode::WordChar);
        detail_text.set_editable(false);
        detail_text.set_cursor_visible(false);
        detail_text.set_monospace(false);
        detail_text.set_can_focus(true);
        detail_text.set_left_margin(10);
        detail_text.set_right_margin(10);
        detail_text.set_top_margin(9);
        detail_text.set_bottom_margin(9);
        let detail_scroll = gtk4::ScrolledWindow::new();
        detail_scroll.add_css_class("transcript");
        detail_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
        detail_scroll.set_overlay_scrolling(false);
        detail_scroll.set_vexpand(true);
        detail_scroll.set_hexpand(true);
        detail_scroll.set_child(Some(&detail_text));
        let actions = gtk4::Box::new(Orientation::Horizontal, 5);
        actions.set_halign(Align::End);
        let delete_button = gtk4::Button::with_label("Delete");
        delete_button.add_css_class("flat");
        delete_button.add_css_class("danger");
        delete_button.set_tooltip_text(Some("Delete (D)"));
        let delete_weak = weak.clone();
        delete_button.connect_clicked(move |_| {
            if let Some(state) = delete_weak.upgrade() {
                state
                    .borrow_mut()
                    .handle_history_action(HistoryAction::Delete);
            }
        });
        let copy_button = gtk4::Button::with_label("Copy");
        copy_button.add_css_class("flat");
        copy_button.set_tooltip_text(Some("Copy (Y)"));
        let copy_weak = weak.clone();
        copy_button.connect_clicked(move |_| {
            if let Some(state) = copy_weak.upgrade() {
                state
                    .borrow_mut()
                    .handle_history_action(HistoryAction::Copy);
            }
        });
        actions.append(&delete_button);
        actions.append(&copy_button);
        let feedback = gtk4::Label::new(None);
        feedback.add_css_class("feedback");
        feedback.set_xalign(0.0);
        feedback.set_wrap(true);
        feedback.set_visible(false);
        detail.append(&detail_title);
        detail.append(&detail_date);
        detail.append(&detail_scroll);
        detail.append(&actions);
        detail.append(&feedback);
        body.append(&list_scroll);
        body.append(&detail);
        root.append(&header);
        root.append(&body);
        window.set_child(Some(&root));
        let syncing = Rc::new(Cell::new(false));
        let signal_syncing = Rc::clone(&syncing);
        let signal_weak = weak.clone();
        list.connect_row_selected(move |_, row| {
            if signal_syncing.get() {
                return;
            }
            let Some(row) = row else {
                return;
            };
            let Ok(index) = usize::try_from(row.index()) else {
                return;
            };
            if let Some(state) = signal_weak.upgrade() {
                state.borrow_mut().select_history(index);
            }
        });
        let close_weak = weak;
        window.connect_close_request(move |_| {
            if let Some(state) = close_weak.upgrade() {
                if let Ok(mut state) = state.try_borrow_mut() {
                    return state.handle_history_close_request();
                }
            }
            gtk4::glib::Propagation::Proceed
        });
        let focus_list = list.clone();
        window.connect_map(move |_| {
            focus_list.grab_focus();
        });
        Self {
            window,
            list,
            list_scroll,
            detail_title,
            detail_date,
            detail_buffer,
            copy_button,
            delete_button,
            feedback,
            syncing,
            rendered_revision: None,
        }
    }

    pub fn window(&self) -> &gtk4::ApplicationWindow {
        &self.window
    }

    pub fn focus(&self) {
        self.list.grab_focus();
    }

    pub fn render(&mut self, state: &HistoryState) {
        if self.rendered_revision != Some(state.revision()) {
            while let Some(child) = self.list.first_child() {
                self.list.remove(&child);
            }
            for entry in state.entries() {
                let row = gtk4::ListBoxRow::new();
                row.add_css_class("entry-row");
                let content = gtk4::Box::new(Orientation::Vertical, 1);
                content.add_css_class("entry");
                let title = gtk4::Label::new(Some(entry.first_line()));
                title.add_css_class("entry-title");
                title.set_xalign(0.0);
                title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                title.set_max_width_chars(24);
                let time = gtk4::Label::new(Some(&entry.formatted_time()));
                time.add_css_class("entry-time");
                time.set_xalign(0.0);
                content.append(&title);
                content.append(&time);
                row.set_child(Some(&content));
                self.list.append(&row);
            }
            self.rendered_revision = Some(state.revision());
        }
        self.syncing.set(true);
        let selected_row = i32::try_from(state.selected_index())
            .ok()
            .and_then(|index| self.list.row_at_index(index));
        self.list.select_row(selected_row.as_ref());
        self.syncing.set(false);
        let selected = state.selected();
        self.detail_title.set_text(if selected.is_some() {
            "Transcript"
        } else {
            "No transcripts"
        });
        self.detail_date.set_visible(selected.is_some());
        if let Some(entry) = selected {
            self.detail_date.set_text(&entry.formatted_time());
            self.detail_buffer.set_text(&entry.text);
        } else {
            self.detail_buffer.set_text("");
        }
        self.copy_button.set_sensitive(selected.is_some());
        self.delete_button.set_sensitive(selected.is_some());
        self.feedback.set_text(state.feedback().unwrap_or(""));
        self.feedback.set_visible(state.feedback().is_some());
        self.ensure_selected_visible();
    }

    fn ensure_selected_visible(&self) {
        let Some(row) = self.list.selected_row() else {
            return;
        };
        let Some(bounds) = row.compute_bounds(&self.list) else {
            return;
        };
        let adjustment = self.list_scroll.vadjustment();
        let value = adjustment.value();
        let page = adjustment.page_size();
        let top = f64::from(bounds.y());
        let bottom = top + f64::from(bounds.height());
        if top < value {
            adjustment.set_value(top);
        } else if bottom > value + page {
            adjustment.set_value(bottom - page);
        }
    }
}
