mod adapters;
mod app;
mod cli;
mod config;
mod ui;

use std::rc::Rc;
use std::time::Duration;

use app::{Controller, HistoryStore, Placement, Ports};

fn main() {
    if let Some(info) = cli::InfoRequest::from_args() {
        info.print();
        return;
    }
    let config_path = config::config_path();
    let (config, config_error) = match config::Config::load(&config_path) {
        Ok(config) => (config, None),
        Err(error) => (config::Config::default(), Some(error)),
    };
    let key_path = config::key_path();
    let (key, key_error) = match config::Key::load(&key_path) {
        Ok(key) => (Some(key), None),
        Err(error) => (None, Some(error)),
    };
    let history_store: Box<dyn HistoryStore> =
        match adapters::SqliteHistory::open(&adapters::history_path()) {
            Ok(history) => Box::new(history),
            Err(_) => Box::new(adapters::UnavailableHistory),
        };
    let ports = Ports {
        capture: Box::new(adapters::PipeWireCapture::new()),
        transcriber: Box::new(adapters::ZenTranscriber::new()),
        paster: Box::new(adapters::NiriPaster::new()),
        niri: Box::new(adapters::NiriIpc::new()),
        clipboard: Box::new(adapters::GdkClipboard::new()),
        history_store,
        media: Box::new(adapters::MprisMedia::new()),
    };
    let controller = Controller::new(
        config,
        config_error,
        key,
        key_error,
        ports,
        Duration::from_secs(300),
        Duration::from_secs(2),
        Duration::from_secs(3),
    );
    let placement: Rc<dyn Placement> = Rc::new(adapters::NiriPlacement::new());
    ui::run(controller, placement);
}
