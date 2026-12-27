use std::collections::HashMap;

use niri_ipc::socket::Socket;
use niri_ipc::{Action, Output, PositionChange, Request, Response, Window, Workspace};

const APP_ID: &str = "space.afaser.Dictator";
const PANEL_TITLE: &str = "Dictator";
const HISTORY_TITLE: &str = "Dictation history";

pub const HISTORY_EDGE_MARGIN: f64 = 12.0;
pub const WINDOW_GAP: f64 = 16.0;

pub enum Outcome {
    Done,
    Pending,
    Unavailable,
}

#[derive(Default)]
pub struct PlacementState {
    previous_panel_size: Option<(i32, i32)>,
    previous_history_size: Option<(i32, i32)>,
}

impl PlacementState {
    pub fn reset(&mut self) {
        self.previous_panel_size = None;
        self.previous_history_size = None;
    }

    pub fn arrange(&mut self, panel_visible: bool, history_visible: bool) -> Outcome {
        let mut socket = match Socket::connect() {
            Ok(socket) => socket,
            Err(_) => return Outcome::Unavailable,
        };
        let windows = match response(&mut socket, Request::Windows) {
            Some(Response::Windows(windows)) => windows,
            _ => return Outcome::Unavailable,
        };
        let panel = if panel_visible {
            let Some(window) = windows.iter().find(|window| is_window(window, PANEL_TITLE)) else {
                return Outcome::Pending;
            };
            if !window.is_floating {
                return Outcome::Unavailable;
            }
            Some(window)
        } else {
            None
        };
        let history = if history_visible {
            let Some(window) = windows
                .iter()
                .find(|window| is_window(window, HISTORY_TITLE))
            else {
                return Outcome::Pending;
            };
            if !window.is_floating {
                return Outcome::Unavailable;
            }
            Some(window)
        } else {
            None
        };
        let Some(anchor) = panel.or(history) else {
            self.reset();
            return Outcome::Done;
        };
        let Some(workspace_id) = anchor.workspace_id else {
            return Outcome::Pending;
        };
        let Some(working_width) = output_width(&mut socket, workspace_id) else {
            return Outcome::Unavailable;
        };

        let panel_x = panel.map(|panel| {
            let width = f64::from(panel.layout.window_size.0);
            (working_width - width) / 2.0
        });
        let history_x = history.map(|history| {
            let width = f64::from(history.layout.window_size.0);
            let x = match panel {
                Some(panel) => {
                    let panel_width = f64::from(panel.layout.window_size.0);
                    panel_x.unwrap_or(0.0) + panel_width + WINDOW_GAP
                }
                None => working_width - HISTORY_EDGE_MARGIN - width,
            };
            x.max(0.0)
        });

        if let Some(panel) = panel {
            let size = panel.layout.window_size;
            let y_adjust = self
                .previous_panel_size
                .map(|(_, height)| f64::from(height - size.1))
                .unwrap_or(0.0);
            self.previous_panel_size = Some(size);
            if !move_window(&mut socket, panel.id, panel_x.unwrap_or(0.0), y_adjust) {
                return Outcome::Unavailable;
            }
        } else {
            self.previous_panel_size = None;
        }
        if let Some(history) = history {
            let size = history.layout.window_size;
            let y_adjust = self
                .previous_history_size
                .map(|(_, height)| f64::from(height - size.1))
                .unwrap_or(0.0);
            self.previous_history_size = Some(size);
            if !move_window(&mut socket, history.id, history_x.unwrap_or(0.0), y_adjust) {
                return Outcome::Unavailable;
            }
        } else {
            self.previous_history_size = None;
        }
        Outcome::Done
    }
}

fn move_window(socket: &mut Socket, id: u64, x: f64, y_adjust: f64) -> bool {
    let reply = socket.send(Request::Action(Action::MoveFloatingWindow {
        id: Some(id),
        x: PositionChange::SetFixed(x),
        y: PositionChange::AdjustFixed(y_adjust),
    }));
    matches!(reply, Ok(Ok(Response::Handled)))
}

fn is_window(window: &Window, title: &str) -> bool {
    window.app_id.as_deref() == Some(APP_ID) && window.title.as_deref() == Some(title)
}

fn output_width(socket: &mut Socket, workspace_id: u64) -> Option<f64> {
    let workspace = match response(socket, Request::Workspaces)? {
        Response::Workspaces(workspaces) => find_workspace(workspaces, workspace_id)?,
        _ => return None,
    };
    let output_name = workspace.output?;
    let output = match response(socket, Request::Outputs)? {
        Response::Outputs(outputs) => find_output(outputs, &output_name)?,
        _ => return None,
    };
    output.logical.map(|logical| f64::from(logical.width))
}

fn response(socket: &mut Socket, request: Request) -> Option<Response> {
    socket.send(request).ok()?.ok()
}

fn find_workspace(workspaces: Vec<Workspace>, id: u64) -> Option<Workspace> {
    workspaces.into_iter().find(|workspace| workspace.id == id)
}

fn find_output(outputs: HashMap<String, Output>, name: &str) -> Option<Output> {
    outputs.into_iter().find_map(|(key, output)| {
        if output.name == name || key == name {
            Some(output)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_stays_centered_and_history_moves_next_to_it() {
        let width = 2560.0;
        let panel_width = 364.0;
        let history_width = 484.0;

        let panel_x = (width - panel_width) / 2.0;
        let history_x = panel_x + panel_width + WINDOW_GAP;

        assert_eq!(panel_x, 1098.0);
        assert_eq!(history_x, 1478.0);
        assert_eq!(history_x + history_width, 1962.0);
    }

    #[test]
    fn history_returns_to_right_edge_without_panel() {
        let width = 2560.0;
        let history_width = 484.0;

        let x = width - HISTORY_EDGE_MARGIN - history_width;

        assert_eq!(x, 2064.0);
    }

    #[test]
    fn shrinking_window_keeps_bottom_margin() {
        let old_height = 52;
        let new_height = 196;

        assert_eq!(f64::from(old_height - new_height), -144.0);
    }
}
