use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gdk, glib};

use crate::app::{Controller, CopyOutcome, InsertOutcome, SessionView, StartOutcome, TickOutcome};
use crate::ui::history::HistoryWindow;
use crate::ui::keys::{EscapeThrottle, KeyEvent, KeyTracker, PhysicalKey, physical_key};
use crate::ui::panel::Panel;
use crate::ui::placement::{Outcome as PlacementOutcome, PlacementState};
use crate::ui::style;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowKind {
    Panel,
    History,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelAction {
    Cancel,
    Stop,
    Insert,
    Copy,
    Retry,
    RetrySave,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryAction {
    Copy,
    Delete,
    Close,
}

enum AdvanceAction {
    Stop,
    Retry,
    Insert,
    RetrySave,
    Copy,
    Close,
    None,
}

pub(crate) struct AppState {
    app: gtk4::Application,
    controller: Controller,
    panel: Option<Panel>,
    history: Option<HistoryWindow>,
    keys: KeyTracker,
    escape: EscapeThrottle,
    last_g: Option<Instant>,
    hold_guard: Option<gtk4::gio::ApplicationHoldGuard>,
    placement: PlacementState,
    placement_generation: u64,
    self_weak: Weak<RefCell<AppState>>,
}

impl AppState {
    fn new(app: gtk4::Application, controller: Controller) -> Rc<RefCell<Self>> {
        let state = Rc::new(RefCell::new(Self {
            app,
            controller,
            panel: None,
            history: None,
            keys: KeyTracker::new(),
            escape: EscapeThrottle::new(),
            last_g: None,
            hold_guard: None,
            placement: PlacementState::default(),
            placement_generation: 0,
            self_weak: Weak::new(),
        }));
        let weak = Rc::downgrade(&state);
        state.borrow_mut().self_weak = weak;
        state
    }

    pub(crate) fn start_dictation(&mut self) {
        match self.controller.start_dictation() {
            StartOutcome::PresentPanel => {
                if self.panel.is_none() {
                    self.create_panel();
                }
                if let Some(panel) = &self.panel {
                    panel.window().set_visible(true);
                    panel.window().present();
                    panel.focus();
                }
            }
            StartOutcome::Started => {
                if self.panel.is_none() {
                    self.create_panel();
                }
                if let Some(panel) = &self.panel {
                    panel.window().set_visible(true);
                    panel.window().present();
                    panel.focus();
                }
                self.render_panel();
                self.render_history();
            }
        }
        self.schedule_placement();
    }

    pub(crate) fn open_history(&mut self) {
        self.controller.open_history();
        self.last_g = None;
        if self.history.is_none() {
            self.create_history();
        }
        if let Some(history) = &self.history {
            history.window().present();
            history.focus();
        }
        self.render_history();
        self.schedule_placement();
    }

    pub(crate) fn close_history(&mut self) {
        self.last_g = None;
        if let Some(history) = self.history.take() {
            history.window().close();
        }
        if let Some(panel) = &self.panel {
            if panel.window().is_visible() {
                panel.window().present();
                panel.focus();
            }
        }
        self.schedule_placement();
    }

    pub(crate) fn close_panel(&mut self) {
        self.controller.cancel();
        if let Some(panel) = self.panel.take() {
            self.placement.reset();
            panel.window().close();
        }
        if let Some(history) = &self.history {
            history.window().present();
            history.focus();
        }
        self.schedule_placement();
    }

    pub(crate) fn handle_panel_action(&mut self, action: PanelAction) {
        match action {
            PanelAction::Cancel => self.close_panel(),
            PanelAction::Stop => {
                self.controller.stop_recording();
                self.render_panel();
            }
            PanelAction::Insert => self.confirm_insert(),
            PanelAction::Copy => self.copy_draft(),
            PanelAction::Retry => {
                self.controller.retry_transcription();
                self.render_panel();
            }
            PanelAction::RetrySave => {
                self.controller.retry_save();
                self.render_panel();
                self.render_history();
            }
        }
    }

    pub(crate) fn handle_history_action(&mut self, action: HistoryAction) {
        match action {
            HistoryAction::Copy => {
                self.controller.copy_history_selected();
                self.hold_clipboard();
                self.render_history();
            }
            HistoryAction::Delete => {
                self.controller.delete_history_selected();
                self.render_history();
            }
            HistoryAction::Close => self.close_history(),
        }
    }

    pub(crate) fn select_history(&mut self, index: usize) {
        if self.controller.select_history(index) {
            self.render_history();
        }
    }

    pub(crate) fn handle_draft_changed(&mut self, text: String) {
        if self.controller.edit_draft(text.clone()) {
            if let Some(panel) = self.panel.as_mut() {
                panel.update_draft_sensitivity(&text);
            }
        }
    }

    pub(crate) fn enter_editing(&mut self) {
        if let Some(panel) = self.panel.as_mut() {
            panel.enter_editing();
        }
    }

    pub(crate) fn handle_panel_close_request(&mut self) -> glib::Propagation {
        self.controller.cancel();
        if let Some(mut panel) = self.panel.take() {
            self.placement.reset();
            panel.stop_waveform();
            glib::idle_add_local_once(move || drop(panel));
        }
        if let Some(history) = &self.history {
            history.window().present();
            history.focus();
        }
        self.schedule_placement();
        glib::Propagation::Proceed
    }

    pub(crate) fn handle_history_close_request(&mut self) -> glib::Propagation {
        if let Some(history) = self.history.take() {
            glib::idle_add_local_once(move || drop(history));
        }
        self.schedule_placement();
        if let Some(panel) = &self.panel {
            if panel.window().is_visible() {
                panel.window().present();
                panel.focus();
            }
        }
        glib::Propagation::Proceed
    }

    pub(crate) fn handle_key_pressed(
        &mut self,
        kind: WindowKind,
        event: KeyEvent,
    ) -> glib::Propagation {
        let editing = self
            .panel
            .as_ref()
            .map(|panel| panel.is_editing())
            .unwrap_or(false);
        if kind == WindowKind::Panel && editing {
            if event.key == PhysicalKey::Escape && event.plain() {
                self.handle_escape(kind, event.repeat);
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        if event.key == PhysicalKey::Escape && event.plain() {
            self.handle_escape(kind, event.repeat);
            return glib::Propagation::Stop;
        }
        if event.plain() && event.shift && event.key == PhysicalKey::L {
            self.open_history();
            return glib::Propagation::Stop;
        }
        if event.plain() && event.shift && event.key == PhysicalKey::H && self.history.is_some() {
            self.close_history();
            return glib::Propagation::Stop;
        }
        if !event.plain() {
            return glib::Propagation::Proceed;
        }
        match kind {
            WindowKind::History => self.handle_history_key(event),
            WindowKind::Panel => self.handle_panel_key(event),
        }
    }

    fn handle_escape(&mut self, kind: WindowKind, repeat: bool) {
        if !self.escape.accept(Instant::now(), repeat) {
            return;
        }
        match kind {
            WindowKind::History => self.close_history(),
            WindowKind::Panel => {
                let editing = self
                    .panel
                    .as_ref()
                    .map(|panel| panel.is_editing())
                    .unwrap_or(false);
                if editing {
                    if let Some(panel) = self.panel.as_mut() {
                        panel.leave_editing();
                    }
                } else {
                    self.close_panel();
                }
            }
        }
    }

    fn handle_history_key(&mut self, event: KeyEvent) -> glib::Propagation {
        if event.shift {
            if event.key == PhysicalKey::G {
                self.controller.select_history_last();
                self.render_history();
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        match event.key {
            PhysicalKey::Q => {
                if !event.repeat {
                    self.close_history();
                }
                glib::Propagation::Stop
            }
            PhysicalKey::J => {
                self.controller.select_history_next();
                self.render_history();
                glib::Propagation::Stop
            }
            PhysicalKey::K => {
                self.controller.select_history_previous();
                self.render_history();
                glib::Propagation::Stop
            }
            PhysicalKey::Y => {
                if !event.repeat {
                    self.handle_history_action(HistoryAction::Copy);
                }
                glib::Propagation::Stop
            }
            PhysicalKey::D => {
                if !event.repeat {
                    self.handle_history_action(HistoryAction::Delete);
                }
                glib::Propagation::Stop
            }
            PhysicalKey::G => {
                if !event.repeat {
                    let now = Instant::now();
                    let double = self.last_g.is_some_and(|last| {
                        now.saturating_duration_since(last) < Duration::from_millis(600)
                    });
                    if double {
                        self.last_g = None;
                        self.controller.select_history_first();
                        self.render_history();
                    } else {
                        self.last_g = Some(now);
                    }
                }
                glib::Propagation::Stop
            }
            PhysicalKey::H | PhysicalKey::L => glib::Propagation::Stop,
            _ => {
                self.last_g = None;
                glib::Propagation::Proceed
            }
        }
    }

    fn handle_panel_key(&mut self, event: KeyEvent) -> glib::Propagation {
        if event.shift {
            return glib::Propagation::Proceed;
        }
        match event.key {
            PhysicalKey::Q | PhysicalKey::H => {
                if !event.repeat {
                    self.close_panel();
                }
                glib::Propagation::Stop
            }
            PhysicalKey::E => {
                if !event.repeat {
                    self.enter_editing();
                }
                glib::Propagation::Stop
            }
            PhysicalKey::P => {
                if !event.repeat && self.is_review() {
                    self.confirm_insert();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
            PhysicalKey::Y => {
                if !event.repeat && self.can_copy_draft() {
                    self.copy_draft();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
            PhysicalKey::L => {
                if !event.repeat {
                    self.advance();
                }
                glib::Propagation::Stop
            }
            PhysicalKey::Enter => {
                if !event.repeat {
                    self.advance();
                }
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    }

    fn is_review(&self) -> bool {
        matches!(
            self.controller.session_view(),
            Some(SessionView::Review { .. })
        )
    }

    fn can_copy_draft(&self) -> bool {
        matches!(
            self.controller.session_view(),
            Some(
                SessionView::Review { .. }
                    | SessionView::SaveFailed { .. }
                    | SessionView::TargetUnavailable { .. }
            )
        )
    }

    fn advance(&mut self) {
        let action = match self.controller.session_view() {
            Some(SessionView::Recording { .. }) => AdvanceAction::Stop,
            Some(SessionView::TransientFailure { .. }) => AdvanceAction::Retry,
            Some(SessionView::Review { .. }) => AdvanceAction::Insert,
            Some(SessionView::SaveFailed { .. }) => AdvanceAction::RetrySave,
            Some(SessionView::TargetUnavailable { .. }) => AdvanceAction::Copy,
            Some(
                SessionView::MicUnavailable
                | SessionView::Empty
                | SessionView::ConfigError(_)
                | SessionView::KeyError(_),
            ) => AdvanceAction::Close,
            _ => AdvanceAction::None,
        };
        match action {
            AdvanceAction::Stop => {
                self.controller.stop_recording();
                self.render_panel();
            }
            AdvanceAction::Retry => {
                self.controller.retry_transcription();
                self.render_panel();
            }
            AdvanceAction::Insert => self.confirm_insert(),
            AdvanceAction::RetrySave => {
                self.controller.retry_save();
                self.render_panel();
                self.render_history();
            }
            AdvanceAction::Copy => self.copy_draft(),
            AdvanceAction::Close => self.close_panel(),
            AdvanceAction::None => {}
        }
    }

    fn confirm_insert(&mut self) {
        match self.controller.confirm_insert() {
            InsertOutcome::Pasting => {
                self.hide_panel_for_insert();
                self.render_history();
            }
            InsertOutcome::ClipboardFailed => self.show_panel_feedback(
                "Couldn't access the clipboard. Select the transcript and copy it manually.",
            ),
            InsertOutcome::Ignored => {}
            _ => {
                self.render_panel();
                self.render_history();
            }
        }
    }

    fn copy_draft(&mut self) {
        match self.controller.copy_draft() {
            CopyOutcome::Copied => {
                self.hold_clipboard();
                self.show_panel_feedback("Copied to clipboard. No paste shortcut was sent.")
            }
            CopyOutcome::Failed => self.show_panel_feedback(
                "Couldn't access the clipboard. Select the transcript and copy it manually.",
            ),
            CopyOutcome::Ignored => {}
        }
    }

    fn hold_clipboard(&mut self) {
        if self.hold_guard.is_some() {
            return;
        }
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let clipboard = display.clipboard();
        if !clipboard.is_local() {
            return;
        }
        self.hold_guard = Some(self.app.hold());
        let weak = self.self_weak.clone();
        clipboard.connect_changed(move |clipboard| {
            if clipboard.is_local() {
                return;
            }
            if let Some(state) = weak.upgrade() {
                state.borrow_mut().hold_guard = None;
            }
        });
    }

    fn hide_panel_for_insert(&mut self) {
        if let Some(panel) = &self.panel {
            panel.window().set_visible(false);
        }
    }

    fn hide_panel_for_clipboard(&mut self) {
        self.hold_clipboard();
        let Some(mut panel) = self.panel.take() else {
            return;
        };
        panel.disconnect_close_handler();
        panel.window().close();
    }

    fn show_panel_feedback(&mut self, text: &str) {
        if let Some(panel) = self.panel.as_mut() {
            panel.set_feedback(Some(text));
        }
    }

    fn render_panel(&mut self) {
        let view = self.controller.session_view();
        let inserting = matches!(&view, Some(SessionView::Inserting { .. }));
        if let Some(panel) = self.panel.as_mut() {
            panel.render(view);
            if !inserting && !panel.window().is_visible() {
                panel.window().set_visible(true);
                panel.window().present();
                panel.focus();
            }
        }
        self.schedule_placement();
    }

    fn schedule_placement(&mut self) {
        self.placement_generation = self.placement_generation.wrapping_add(1);
        let generation = self.placement_generation;
        let weak = self.self_weak.clone();
        glib::timeout_add_local_once(Duration::from_millis(45), move || {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let Ok(mut state) = state.try_borrow_mut() else {
                return;
            };
            if state.placement_generation == generation {
                state.apply_placement(generation, 0);
            }
        });
    }

    fn apply_placement(&mut self, generation: u64, attempt: u32) {
        let panel_visible = self
            .panel
            .as_ref()
            .is_some_and(|panel| panel.window().is_visible());
        let history_visible = self
            .history
            .as_ref()
            .is_some_and(|history| history.window().is_visible());
        if !panel_visible && !history_visible {
            self.placement.reset();
            return;
        }
        if matches!(
            self.placement.arrange(panel_visible, history_visible),
            PlacementOutcome::Pending
        ) && attempt < 12
        {
            let weak = self.self_weak.clone();
            glib::timeout_add_local_once(Duration::from_millis(25), move || {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                let Ok(mut state) = state.try_borrow_mut() else {
                    return;
                };
                if state.placement_generation == generation {
                    state.apply_placement(generation, attempt + 1);
                }
            });
        }
    }

    fn render_history(&mut self) {
        let state = self.controller.history_state();
        if let Some(history) = self.history.as_mut() {
            history.render(state);
        }
    }

    fn tick(&mut self) {
        let outcome: TickOutcome = self.controller.tick();
        if !outcome.waveform.is_empty() {
            if let Some(panel) = self.panel.as_mut() {
                for slice in outcome.waveform {
                    panel.push_waveform(slice);
                }
            }
        }
        if outcome.changed {
            if self.controller.session_view().is_none() && self.panel.is_some() {
                self.hide_panel_for_clipboard();
            } else {
                self.render_panel();
            }
            self.render_history();
        } else if let Some(panel) = self.panel.as_mut() {
            if let Some(view) = self.controller.session_view() {
                panel.update_timer(&view);
            }
        }
    }

    fn create_panel(&mut self) {
        let panel = Panel::new(&self.app, self.self_weak.clone());
        attach_keys(
            panel.window().upcast_ref::<gtk4::Window>(),
            WindowKind::Panel,
            self.self_weak.clone(),
        );
        self.panel = Some(panel);
    }

    fn create_history(&mut self) {
        let history = HistoryWindow::new(&self.app, self.self_weak.clone());
        attach_keys(
            history.window().upcast_ref::<gtk4::Window>(),
            WindowKind::History,
            self.self_weak.clone(),
        );
        self.history = Some(history);
    }
}

fn attach_keys(window: &gtk4::Window, kind: WindowKind, weak: Weak<RefCell<AppState>>) {
    let controller = gtk4::EventControllerKey::new();
    let press_weak = weak.clone();
    controller.connect_key_pressed(move |_controller, keyval, keycode, state| {
        let Some(state_ref) = press_weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let Some(key) = physical_key(keycode, keyval) else {
            return glib::Propagation::Proceed;
        };
        let mut state_ref = state_ref.borrow_mut();
        let repeat = state_ref.keys.press(key);
        let event = KeyEvent {
            key,
            shift: state.contains(gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gdk::ModifierType::ALT_MASK),
            super_key: state.contains(gdk::ModifierType::SUPER_MASK)
                || state.contains(gdk::ModifierType::META_MASK),
            repeat,
        };
        state_ref.handle_key_pressed(kind, event)
    });
    let release_weak = weak;
    controller.connect_key_released(move |_controller, keyval, keycode, _state| {
        let Some(state_ref) = release_weak.upgrade() else {
            return;
        };
        let Some(key) = physical_key(keycode, keyval) else {
            return;
        };
        state_ref.borrow_mut().keys.release(key);
    });
    window.add_controller(controller);
}

pub fn run(controller: Controller) {
    glib::set_prgname(Some("space.afaser.Dictator"));
    let app = gtk4::Application::builder()
        .application_id("space.afaser.Dictator")
        .flags(gtk4::gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let state = AppState::new(app.clone(), controller);
    let weak = Rc::downgrade(&state);
    app.connect_activate(|_| {});
    app.connect_command_line(move |app, cmdline| {
        app.activate();
        let args = cmdline.arguments();
        let command = args
            .get(1)
            .and_then(|arg| arg.to_str())
            .unwrap_or("dictate");
        let Some(state) = weak.upgrade() else {
            return glib::ExitCode::FAILURE;
        };
        match command {
            "dictate" => state.borrow_mut().start_dictation(),
            "history" => state.borrow_mut().open_history(),
            _ => return glib::ExitCode::FAILURE,
        }
        glib::ExitCode::SUCCESS
    });
    app.connect_startup(|_| {
        if let Some(display) = gdk::Display::default() {
            style::install(&display);
        }
    });
    let tick_state = Rc::downgrade(&state);
    glib::timeout_add_local(Duration::from_millis(16), move || {
        if let Some(state) = tick_state.upgrade() {
            state.borrow_mut().tick();
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
    let _ = app.run();
}
