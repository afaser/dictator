use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{Align, Orientation, PolicyType, WrapMode};

use crate::app::{SessionView, Target, WaveformSlice};
use crate::ui::application::{AppState, PanelAction};
use crate::ui::icons::{self, Icon, IconColor};
use crate::ui::waveform::Waveform;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelPhase {
    Recording,
    Stopping,
    Processing,
    TransientFailure,
    Review,
    SaveFailed,
    Inserting,
    TargetUnavailable,
    MicUnavailable,
    Empty,
    ConfigError,
    KeyError,
}

impl PanelPhase {
    fn from_view(view: &SessionView<'_>) -> Self {
        match view {
            SessionView::Recording { .. } => Self::Recording,
            SessionView::Stopping => Self::Stopping,
            SessionView::Processing => Self::Processing,
            SessionView::TransientFailure { .. } => Self::TransientFailure,
            SessionView::Review { .. } => Self::Review,
            SessionView::SaveFailed { .. } => Self::SaveFailed,
            SessionView::Inserting { .. } => Self::Inserting,
            SessionView::TargetUnavailable { .. } => Self::TargetUnavailable,
            SessionView::MicUnavailable => Self::MicUnavailable,
            SessionView::Empty => Self::Empty,
            SessionView::ConfigError(_) => Self::ConfigError,
            SessionView::KeyError(_) => Self::KeyError,
        }
    }

    fn is_capsule(self) -> bool {
        matches!(self, Self::Recording | Self::Stopping | Self::Processing)
    }
}

struct Transcript {
    view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    editable_allowed: bool,
}

pub struct Panel {
    window: gtk4::ApplicationWindow,
    root: gtk4::Box,
    content: gtk4::Box,
    body: gtk4::Box,
    actions: gtk4::Box,
    feedback: gtk4::Label,
    weak: Weak<RefCell<AppState>>,
    phase: Option<PanelPhase>,
    waveform: Option<Waveform>,
    spinner: Option<gtk4::Spinner>,
    timer_label: Option<gtk4::Label>,
    target_label: Option<gtk4::Label>,
    transcript: Option<Transcript>,
    editing: bool,
    updating_text: Rc<Cell<bool>>,
    insert_button: Option<gtk4::Button>,
    copy_button: Option<gtk4::Button>,
    retry_button: Option<gtk4::Button>,
    close_button: Option<gtk4::Button>,
    close_handler: Option<gtk4::glib::SignalHandlerId>,
}

impl Panel {
    pub fn new(app: &gtk4::Application, weak: Weak<RefCell<AppState>>) -> Self {
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Dictator")
            .decorated(false)
            .resizable(false)
            .default_width(248)
            .default_height(52)
            .build();
        window.add_css_class("dictator-panel");
        let root = gtk4::Box::new(Orientation::Vertical, 8);
        root.add_css_class("panel-root");
        root.add_css_class("capsule");
        root.set_can_focus(true);
        let content = gtk4::Box::new(Orientation::Horizontal, 8);
        let body = gtk4::Box::new(Orientation::Horizontal, 8);
        body.set_hexpand(true);
        body.set_valign(Align::Center);
        let actions = gtk4::Box::new(Orientation::Horizontal, 4);
        actions.set_valign(Align::Center);
        let feedback = gtk4::Label::new(None);
        feedback.add_css_class("feedback");
        feedback.set_halign(Align::Start);
        feedback.set_wrap(true);
        feedback.set_visible(false);
        content.append(&body);
        content.append(&actions);
        root.append(&content);
        root.append(&feedback);
        window.set_child(Some(&root));
        let close_weak = weak.clone();
        let close_handler = window.connect_close_request(move |_| {
            if let Some(state) = close_weak.upgrade() {
                if let Ok(mut state) = state.try_borrow_mut() {
                    return state.handle_panel_close_request();
                }
            }
            gtk4::glib::Propagation::Proceed
        });
        let focus_root = root.clone();
        window.connect_map(move |_| {
            focus_root.grab_focus();
        });
        Self {
            window,
            root,
            content,
            body,
            actions,
            feedback,
            weak,
            phase: None,
            waveform: None,
            spinner: None,
            timer_label: None,
            target_label: None,
            transcript: None,
            editing: false,
            updating_text: Rc::new(Cell::new(false)),
            insert_button: None,
            copy_button: None,
            retry_button: None,
            close_button: None,
            close_handler: Some(close_handler),
        }
    }

    pub fn window(&self) -> &gtk4::ApplicationWindow {
        &self.window
    }

    pub fn disconnect_close_handler(&mut self) {
        if let Some(handler) = self.close_handler.take() {
            self.window.disconnect(handler);
        }
    }

    pub fn focus(&self) {
        if !self.editing {
            self.root.grab_focus();
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing
    }

    pub fn enter_editing(&mut self) {
        let Some(transcript) = &self.transcript else {
            return;
        };
        if !transcript.editable_allowed || self.editing {
            return;
        }
        self.editing = true;
        transcript.view.set_editable(true);
        transcript.view.set_cursor_visible(true);
        transcript.view.grab_focus();
    }

    pub fn leave_editing(&mut self) -> bool {
        if !self.editing {
            return false;
        }
        self.editing = false;
        if let Some(transcript) = &self.transcript {
            transcript.view.set_editable(false);
            transcript.view.set_cursor_visible(false);
        }
        self.root.grab_focus();
        true
    }

    pub fn set_feedback(&mut self, text: Option<&str>) {
        match text {
            Some(text) => {
                self.feedback.set_text(text);
                self.feedback.set_visible(true);
            }
            None => {
                self.feedback.set_text("");
                self.feedback.set_visible(false);
            }
        }
    }

    pub fn push_waveform(&mut self, slice: WaveformSlice) {
        if let Some(waveform) = &mut self.waveform {
            waveform.push(slice);
        }
    }

    pub fn stop_waveform(&mut self) {
        if let Some(waveform) = &mut self.waveform {
            waveform.stop();
        }
    }

    pub fn update_timer(&mut self, view: &SessionView<'_>) {
        let SessionView::Recording { started, .. } = view else {
            return;
        };
        let Some(label) = &self.timer_label else {
            return;
        };
        let seconds = started.elapsed().as_secs();
        label.set_text(&format!("{}:{:02}", seconds / 60, seconds % 60));
    }

    pub fn update_draft_sensitivity(&mut self, draft: &str) {
        let enabled = !draft.trim().is_empty();
        if let Some(button) = &self.insert_button {
            button.set_sensitive(enabled);
        }
        if let Some(button) = &self.copy_button {
            button.set_sensitive(enabled);
        }
        if let Some(button) = &self.retry_button {
            button.set_sensitive(enabled);
        }
    }

    pub fn render(&mut self, view: Option<SessionView<'_>>) {
        let Some(view) = view else {
            self.set_feedback(None);
            return;
        };
        let phase = PanelPhase::from_view(&view);
        if self.phase != Some(phase) {
            self.rebuild(&view, phase);
            self.phase = Some(phase);
        } else {
            self.update(&view);
        }
        self.resize(phase);
    }

    fn rebuild(&mut self, view: &SessionView<'_>, phase: PanelPhase) {
        self.set_feedback(None);
        self.stop_waveform();
        self.waveform = None;
        self.spinner = None;
        self.timer_label = None;
        self.target_label = None;
        self.transcript = None;
        self.editing = false;
        self.insert_button = None;
        self.copy_button = None;
        self.retry_button = None;
        self.close_button = None;
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child);
        }
        while let Some(child) = self.actions.first_child() {
            self.actions.remove(&child);
        }
        if phase.is_capsule() {
            self.content.set_orientation(Orientation::Horizontal);
            self.body.set_orientation(Orientation::Horizontal);
            self.actions.set_orientation(Orientation::Horizontal);
            self.root.add_css_class("capsule");
        } else {
            self.content.set_orientation(Orientation::Vertical);
            self.body.set_orientation(Orientation::Vertical);
            self.actions.set_orientation(Orientation::Horizontal);
            self.root.remove_css_class("capsule");
        }
        self.actions.set_halign(Align::End);
        self.actions.set_valign(Align::Center);
        match phase {
            PanelPhase::Recording => self.build_recording(),
            PanelPhase::Stopping | PanelPhase::Processing => self.build_processing(),
            PanelPhase::TransientFailure => self.build_transient_failure(view),
            PanelPhase::Review => self.build_review(view),
            PanelPhase::SaveFailed => self.build_save_failed(view),
            PanelPhase::Inserting => self.build_inserting(view),
            PanelPhase::TargetUnavailable => self.build_target_unavailable(view),
            PanelPhase::MicUnavailable => self.build_message(
                "Microphone unavailable",
                "Check your microphone and try again.",
            ),
            PanelPhase::Empty => self.build_message(
                "No text recognized",
                "Nothing was saved. Try another recording.",
            ),
            PanelPhase::ConfigError => {
                let SessionView::ConfigError(error) = view else {
                    return;
                };
                self.build_message("Configuration error", &error.message());
            }
            PanelPhase::KeyError => {
                let SessionView::KeyError(error) = view else {
                    return;
                };
                self.build_message("OpenCode Zen key required", &error.message());
            }
        }
        self.update(view);
    }

    fn build_recording(&mut self) {
        let live_dot = gtk4::Box::new(Orientation::Horizontal, 0);
        live_dot.add_css_class("live-dot");
        live_dot.set_halign(Align::Center);
        live_dot.set_valign(Align::Center);
        live_dot.set_size_request(6, 6);
        self.body.append(&live_dot);
        let mut waveform = Waveform::new();
        waveform.start();
        self.body.append(waveform.widget());
        let timer = gtk4::Label::new(Some("0:00"));
        timer.add_css_class("timer");
        self.body.append(&timer);
        self.timer_label = Some(timer);
        self.waveform = Some(waveform);
        let cancel = self.icon_button(
            PanelAction::Cancel,
            "flat",
            "Cancel (Q / H / Esc)",
            Icon::Close,
            IconColor::Muted,
        );
        let stop = self.icon_button(
            PanelAction::Stop,
            "stop",
            "Stop (L / Enter)",
            Icon::Stop,
            IconColor::Ink,
        );
        self.actions.append(&cancel);
        self.actions.append(&stop);
        self.close_button = Some(cancel);
    }

    fn build_processing(&mut self) {
        let spinner = gtk4::Spinner::new();
        spinner.start();
        self.body.append(&spinner);
        let label = gtk4::Label::new(Some("Transcribing…"));
        label.add_css_class("processing-label");
        self.body.append(&label);
        self.spinner = Some(spinner);
        let cancel = self.icon_button(
            PanelAction::Cancel,
            "flat",
            "Cancel (Q / H / Esc)",
            Icon::Close,
            IconColor::Muted,
        );
        self.actions.append(&cancel);
        self.close_button = Some(cancel);
    }

    fn build_transient_failure(&mut self, view: &SessionView<'_>) {
        let SessionView::TransientFailure { error } = view else {
            return;
        };
        let header = self.header("Transcription failed");
        self.body.append(&header);
        self.add_notice(error.message());
        let cancel = self.action_button("Cancel", PanelAction::Cancel, "flat", "Cancel (Esc)");
        let retry = self.action_button("Retry", PanelAction::Retry, "primary", "Retry (L / Enter)");
        self.actions.append(&cancel);
        self.actions.append(&retry);
        self.close_button = Some(cancel);
        self.retry_button = Some(retry);
    }

    fn build_review(&mut self, view: &SessionView<'_>) {
        let SessionView::Review { draft, target, .. } = view else {
            return;
        };
        let header = self.header("Review transcript");
        let close = self.icon_button(
            PanelAction::Cancel,
            "flat",
            "Close (Q / Esc)",
            Icon::Close,
            IconColor::Muted,
        );
        let insert = self.icon_button(
            PanelAction::Insert,
            "primary",
            "Insert (P / L / Enter)",
            Icon::Check,
            IconColor::Ink,
        );
        header.append(&close);
        header.append(&insert);
        self.body.append(&header);
        self.add_target(*target);
        self.add_transcript(draft, true);
        self.close_button = Some(close);
        self.insert_button = Some(insert);
    }

    fn build_save_failed(&mut self, view: &SessionView<'_>) {
        let SessionView::SaveFailed { draft, target, .. } = view else {
            return;
        };
        self.body.append(&self.header("Review transcript"));
        self.add_target(*target);
        self.add_notice("Couldn't save to history. Retry or copy the draft.");
        self.add_transcript(draft, true);
        let copy = self.action_button("Copy", PanelAction::Copy, "", "Copy (Y)");
        let retry = self.action_button(
            "Retry save",
            PanelAction::RetrySave,
            "primary",
            "Retry save",
        );
        self.actions.append(&copy);
        self.actions.append(&retry);
        self.copy_button = Some(copy);
        self.retry_button = Some(retry);
    }

    fn build_inserting(&mut self, view: &SessionView<'_>) {
        let SessionView::Inserting { draft, target } = view else {
            return;
        };
        self.body.append(&self.header("Review transcript"));
        self.add_target(*target);
        self.add_notice("Inserting…");
        self.add_transcript(draft, false);
    }

    fn build_target_unavailable(&mut self, view: &SessionView<'_>) {
        let SessionView::TargetUnavailable {
            draft,
            target,
            error,
        } = view
        else {
            return;
        };
        self.body.append(&self.header(error.heading()));
        self.add_target(*target);
        self.add_notice(error.message());
        self.add_transcript(draft, false);
        let copy = self.action_button("Copy", PanelAction::Copy, "primary", "Copy (Y)");
        self.actions.append(&copy);
        self.copy_button = Some(copy);
    }

    fn build_message(&mut self, title: &str, message: &str) {
        self.body.append(&self.header(title));
        self.add_notice(message);
        let close = self.action_button("Close", PanelAction::Cancel, "flat", "Close (Q / Esc)");
        self.actions.append(&close);
        self.close_button = Some(close);
    }

    fn header(&self, title: &str) -> gtk4::Box {
        let header = gtk4::Box::new(Orientation::Horizontal, 5);
        let label = gtk4::Label::new(Some(title));
        label.add_css_class("panel-title");
        label.set_hexpand(true);
        label.set_xalign(0.0);
        header.append(&label);
        header
    }

    fn add_target(&mut self, target: Option<&Target>) {
        let label = gtk4::Label::new(None);
        label.add_css_class("target");
        label.set_xalign(0.0);
        label.set_wrap(true);
        self.body.append(&label);
        self.target_label = Some(label);
        self.set_target_label(target);
    }

    fn add_notice(&mut self, message: &str) {
        let label = gtk4::Label::new(Some(message));
        label.add_css_class("notice");
        label.set_xalign(0.0);
        label.set_wrap(true);
        self.body.append(&label);
    }

    fn add_transcript(&mut self, draft: &str, editable_allowed: bool) {
        let buffer = gtk4::TextBuffer::new(None);
        buffer.set_text(draft);
        let view = gtk4::TextView::with_buffer(&buffer);
        view.add_css_class("transcript");
        view.set_wrap_mode(WrapMode::WordChar);
        view.set_editable(false);
        view.set_cursor_visible(false);
        view.set_monospace(false);
        view.set_can_focus(true);
        view.set_left_margin(10);
        view.set_right_margin(10);
        view.set_top_margin(9);
        view.set_bottom_margin(9);
        let weak = self.weak.clone();
        let updating = Rc::clone(&self.updating_text);
        buffer.connect_changed(move |buffer| {
            if updating.get() {
                return;
            }
            let text = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string();
            if let Some(state) = weak.upgrade() {
                state.borrow_mut().handle_draft_changed(text);
            }
        });
        let weak = self.weak.clone();
        let click = gtk4::GestureClick::new();
        click.connect_pressed(move |_, _, _, _| {
            if let Some(state) = weak.upgrade() {
                state.borrow_mut().enter_editing();
            }
        });
        view.add_controller(click);
        let scrolled = gtk4::ScrolledWindow::new();
        scrolled.add_css_class("transcript");
        scrolled.set_policy(PolicyType::Never, PolicyType::Automatic);
        scrolled.set_min_content_height(84);
        scrolled.set_max_content_height(200);
        scrolled.set_propagate_natural_height(true);
        scrolled.set_child(Some(&view));
        self.body.append(&scrolled);
        self.transcript = Some(Transcript {
            view,
            buffer,
            editable_allowed,
        });
    }

    fn update(&mut self, view: &SessionView<'_>) {
        match view {
            SessionView::Recording { .. } => self.update_timer(view),
            SessionView::Review { draft, target, .. }
            | SessionView::SaveFailed { draft, target, .. } => {
                self.set_target_label(*target);
                if !self.editing {
                    self.set_transcript_text(draft);
                }
                self.update_draft_sensitivity(draft);
            }
            SessionView::Inserting { draft, target } => {
                self.set_target_label(*target);
                self.set_transcript_text(draft);
            }
            SessionView::TargetUnavailable { draft, target, .. } => {
                self.set_target_label(*target);
                self.set_transcript_text(draft);
                self.update_draft_sensitivity(draft);
            }
            _ => {}
        }
    }

    fn set_target_label(&self, target: Option<&Target>) {
        let Some(label) = &self.target_label else {
            return;
        };
        let markup = match target {
            Some(target) => format!(
                "Original window: <b>{}</b>",
                gtk4::glib::markup_escape_text(&target.label())
            ),
            None => "Original window: <b>unavailable</b>".to_string(),
        };
        label.set_markup(&markup);
    }

    fn set_transcript_text(&self, text: &str) {
        let Some(transcript) = &self.transcript else {
            return;
        };
        let current = transcript.buffer.text(
            &transcript.buffer.start_iter(),
            &transcript.buffer.end_iter(),
            false,
        );
        if current.as_str() == text {
            return;
        }
        self.updating_text.set(true);
        transcript.buffer.set_text(text);
        self.updating_text.set(false);
    }

    fn resize(&self, phase: PanelPhase) {
        let (width, height) = if phase.is_capsule() {
            (248, 52)
        } else {
            (364, -1)
        };
        self.window.set_default_size(width, height);
        self.window.set_size_request(width, height);
        self.window.queue_resize();
    }

    fn action_button(
        &self,
        label: &str,
        action: PanelAction,
        class: &str,
        tooltip: &str,
    ) -> gtk4::Button {
        let button = gtk4::Button::with_label(label);
        if !class.is_empty() {
            button.add_css_class(class);
        }
        button.set_tooltip_text(Some(tooltip));
        let weak = self.weak.clone();
        button.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.borrow_mut().handle_panel_action(action);
            }
        });
        button
    }

    fn icon_button(
        &self,
        action: PanelAction,
        class: &str,
        tooltip: &str,
        icon: Icon,
        color: IconColor,
    ) -> gtk4::Button {
        let button = gtk4::Button::new();
        button.add_css_class("icon-button");
        if !class.is_empty() {
            button.add_css_class(class);
        }
        button.set_child(Some(&icons::icon(icon, color)));
        button.set_tooltip_text(Some(tooltip));
        let weak = self.weak.clone();
        button.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.borrow_mut().handle_panel_action(action);
            }
        });
        button
    }
}
