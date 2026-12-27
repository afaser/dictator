use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use niri_ipc::socket::Socket;
use niri_ipc::{Action, Event, Output, PositionChange, Request, Response, Window, Workspace};

use crate::adapters::placement::{AttemptKey, OutputGeometry, WindowGeometry};
use crate::app::{Placement, PlacementWindow};

const APP_ID: &str = "space.afaser.Dictator";
const PANEL_TITLE: &str = "Dictator";
const HISTORY_TITLE: &str = "Dictation history";

pub struct NiriPlacement {
    input: Sender<Input>,
}

impl NiriPlacement {
    pub fn new() -> Self {
        let (input, receiver) = mpsc::channel();
        let event_input = input.clone();
        let _ = thread::Builder::new()
            .name("dictator-placement-events".to_string())
            .spawn(move || listen(event_input));
        let _ = thread::Builder::new()
            .name("dictator-placement".to_string())
            .spawn(move || run(receiver));
        Self { input }
    }
}

impl Placement for NiriPlacement {
    fn window_visible(&self, window: PlacementWindow, visible: bool) {
        let _ = self.input.send(Input::WindowVisible { window, visible });
    }

    fn refresh_outputs(&self) {
        let _ = self.input.send(Input::RefreshOutputs);
    }
}

enum Input {
    WindowVisible {
        window: PlacementWindow,
        visible: bool,
    },
    RefreshOutputs,
    Event(Event),
    Disconnected,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Panel,
    History,
}

struct Snapshot {
    windows: Vec<Window>,
    workspaces: Vec<Workspace>,
    outputs: HashMap<String, Output>,
}

impl Snapshot {
    fn window(&self, title: &str, tracked_id: Option<u64>) -> Option<&Window> {
        match tracked_id {
            Some(id) => self
                .windows
                .iter()
                .find(|window| window.id == id && is_window(window, title)),
            None => self.windows.iter().find(|window| is_window(window, title)),
        }
    }

    fn geometry(&self, window: &Window) -> Option<WindowGeometry> {
        let workspace_id = window.workspace_id?;
        let workspace = self
            .workspaces
            .iter()
            .find(|workspace| workspace.id == workspace_id)?;
        let output_name = workspace.output.as_deref()?;
        let output = self.outputs.get(output_name).or_else(|| {
            self.outputs
                .values()
                .find(|output| output.name == output_name)
        })?;
        let logical = output.logical?;
        let output = OutputGeometry::new(logical.width, logical.height, logical.scale)?;
        let (x, y) = window.layout.tile_pos_in_workspace_view?;
        let (width, height) = window.layout.tile_size;
        WindowGeometry::new(
            window.id,
            workspace_id,
            output_name.to_string(),
            output,
            (x, y),
            (width, height),
        )
    }
}

struct PlanItem {
    role: Role,
    id: u64,
    movement: Option<(f64, f64)>,
    key: AttemptKey,
}

struct Plan {
    items: Vec<PlanItem>,
}

struct Worker {
    socket: Option<Socket>,
    panel_visible: bool,
    history_visible: bool,
    panel_id: Option<u64>,
    history_id: Option<u64>,
    panel_attempt: Option<AttemptKey>,
    history_attempt: Option<AttemptKey>,
}

impl Worker {
    fn new() -> Self {
        Self {
            socket: None,
            panel_visible: false,
            history_visible: false,
            panel_id: None,
            history_id: None,
            panel_attempt: None,
            history_attempt: None,
        }
    }

    fn any_visible(&self) -> bool {
        self.panel_visible || self.history_visible
    }

    fn role_visible(&self, role: Role) -> bool {
        match role {
            Role::Panel => self.panel_visible,
            Role::History => self.history_visible,
        }
    }

    fn role_id(&self, role: Role) -> Option<u64> {
        match role {
            Role::Panel => self.panel_id,
            Role::History => self.history_id,
        }
    }

    fn set_role_id(&mut self, role: Role, id: Option<u64>) {
        match role {
            Role::Panel => self.panel_id = id,
            Role::History => self.history_id = id,
        }
    }

    fn role_attempt(&self, role: Role) -> Option<&AttemptKey> {
        match role {
            Role::Panel => self.panel_attempt.as_ref(),
            Role::History => self.history_attempt.as_ref(),
        }
    }

    fn set_role_attempt(&mut self, role: Role, attempt: Option<AttemptKey>) {
        match role {
            Role::Panel => self.panel_attempt = attempt,
            Role::History => self.history_attempt = attempt,
        }
    }

    fn handle(&mut self, input: Input) -> bool {
        match input {
            Input::WindowVisible { window, visible } => self.set_visible(window, visible),
            Input::RefreshOutputs => self.any_visible(),
            Input::Event(event) => self.handle_event(event),
            Input::Disconnected => {
                self.socket = None;
                false
            }
        }
    }

    fn set_visible(&mut self, window: PlacementWindow, visible: bool) -> bool {
        let role = match window {
            PlacementWindow::Panel => Role::Panel,
            PlacementWindow::History => Role::History,
        };
        match (role, visible) {
            (Role::Panel, true) => self.panel_visible = true,
            (Role::Panel, false) => {
                self.panel_visible = false;
                self.panel_id = None;
                self.panel_attempt = None;
            }
            (Role::History, true) => self.history_visible = true,
            (Role::History, false) => {
                self.history_visible = false;
                self.history_id = None;
                self.history_attempt = None;
            }
        }
        visible || self.any_visible()
    }

    fn handle_event(&mut self, event: Event) -> bool {
        match event {
            Event::WindowOpenedOrChanged { window } => self.window_changed(window),
            Event::WindowClosed { id } => self.window_closed(id),
            Event::WindowLayoutsChanged { changes } => {
                let tracked = changes
                    .iter()
                    .any(|(id, _)| self.panel_id == Some(*id) || self.history_id == Some(*id));
                tracked && self.any_visible()
            }
            Event::WindowsChanged { .. }
            | Event::WorkspacesChanged { .. }
            | Event::WorkspaceActivated { .. } => self.any_visible(),
            _ => false,
        }
    }

    fn window_changed(&mut self, window: Window) -> bool {
        let Some(role) = role_for_window(&window) else {
            return false;
        };
        if !self.role_visible(role) {
            return false;
        }
        if self.role_id(role) != Some(window.id) {
            self.set_role_id(role, Some(window.id));
            self.set_role_attempt(role, None);
        }
        true
    }

    fn window_closed(&mut self, id: u64) -> bool {
        let mut changed = false;
        if self.panel_id == Some(id) {
            self.panel_id = None;
            self.panel_attempt = None;
            changed |= self.panel_visible;
        }
        if self.history_id == Some(id) {
            self.history_id = None;
            self.history_attempt = None;
            changed |= self.history_visible;
        }
        changed
    }

    fn reconcile(&mut self, input: &Receiver<Input>) {
        loop {
            if !self.any_visible() {
                return;
            }
            if self.drain(input) {
                continue;
            }
            let Some(snapshot) = self.snapshot() else {
                return;
            };
            if self.drain(input) {
                continue;
            }
            let Some(plan) = self.plan(&snapshot) else {
                return;
            };
            if self.drain(input) {
                continue;
            }
            self.execute(plan);
            return;
        }
    }

    fn drain(&mut self, input: &Receiver<Input>) -> bool {
        let mut changed = false;
        while let Ok(item) = input.try_recv() {
            changed |= self.handle(item);
        }
        changed
    }

    fn snapshot(&mut self) -> Option<Snapshot> {
        let Response::Windows(windows) = self.request(Request::Windows)? else {
            return None;
        };
        let Response::Workspaces(workspaces) = self.request(Request::Workspaces)? else {
            return None;
        };
        let Response::Outputs(outputs) = self.request(Request::Outputs)? else {
            return None;
        };
        Some(Snapshot {
            windows,
            workspaces,
            outputs,
        })
    }

    fn request(&mut self, request: Request) -> Option<Response> {
        if self.socket.is_none() {
            self.socket = Socket::connect().ok();
        }
        let socket = self.socket.as_mut()?;
        match socket.send(request) {
            Ok(Ok(response)) => Some(response),
            _ => {
                self.socket = None;
                None
            }
        }
    }

    fn plan(&mut self, snapshot: &Snapshot) -> Option<Plan> {
        let panel = if self.panel_visible {
            let window = snapshot.window(PANEL_TITLE, self.panel_id)?;
            self.panel_id = Some(window.id);
            if !window.is_floating {
                return None;
            }
            Some(snapshot.geometry(window)?)
        } else {
            None
        };
        let history = if self.history_visible {
            let window = snapshot.window(HISTORY_TITLE, self.history_id)?;
            self.history_id = Some(window.id);
            if !window.is_floating {
                return None;
            }
            Some(snapshot.geometry(window)?)
        } else {
            None
        };

        let mut items = Vec::new();
        if let Some(panel) = &panel {
            let target = panel.panel_target();
            items.push(PlanItem {
                role: Role::Panel,
                id: panel.id(),
                movement: panel.movement_to(target),
                key: panel.attempt_key(target),
            });
        }
        if let Some(history) = &history {
            let target = history.history_target(panel.as_ref());
            items.push(PlanItem {
                role: Role::History,
                id: history.id(),
                movement: history.movement_to(target),
                key: history.attempt_key(target),
            });
        }
        Some(Plan { items })
    }

    fn execute(&mut self, plan: Plan) {
        for item in plan.items {
            let suppressed = match self.role_attempt(item.role) {
                Some(attempt) => attempt == &item.key,
                None => false,
            };
            if suppressed {
                continue;
            }
            let Some((dx, dy)) = item.movement else {
                self.set_role_attempt(item.role, None);
                continue;
            };
            if !self.move_window(item.id, dx, dy) {
                return;
            }
            self.set_role_attempt(item.role, Some(item.key));
        }
    }

    fn move_window(&mut self, id: u64, dx: f64, dy: f64) -> bool {
        let response = self.request(Request::Action(Action::MoveFloatingWindow {
            id: Some(id),
            x: PositionChange::AdjustFixed(dx),
            y: PositionChange::AdjustFixed(dy),
        }));
        matches!(response, Some(Response::Handled))
    }
}

fn run(input: Receiver<Input>) {
    let mut worker = Worker::new();
    while let Ok(first) = input.recv() {
        let mut due = worker.handle(first);
        while let Ok(item) = input.try_recv() {
            due |= worker.handle(item);
        }
        if due {
            worker.reconcile(&input);
        }
    }
}

fn listen(input: Sender<Input>) {
    let Ok(mut socket) = Socket::connect() else {
        let _ = input.send(Input::Disconnected);
        return;
    };
    let started = matches!(socket.send(Request::EventStream), Ok(Ok(Response::Handled)));
    if !started {
        let _ = input.send(Input::Disconnected);
        return;
    }
    let mut read = socket.read_events();
    loop {
        match read() {
            Ok(event) => {
                if input.send(Input::Event(event)).is_err() {
                    return;
                }
            }
            Err(_) => {
                let _ = input.send(Input::Disconnected);
                return;
            }
        }
    }
}

fn role_for_window(window: &Window) -> Option<Role> {
    if window.app_id.as_deref() != Some(APP_ID) {
        return None;
    }
    match window.title.as_deref() {
        Some(PANEL_TITLE) => Some(Role::Panel),
        Some(HISTORY_TITLE) => Some(Role::History),
        _ => None,
    }
}

fn is_window(window: &Window, title: &str) -> bool {
    window.app_id.as_deref() == Some(APP_ID) && window.title.as_deref() == Some(title)
}
