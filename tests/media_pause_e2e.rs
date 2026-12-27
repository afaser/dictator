use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::CString;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gtk4::gio::{
    self, Cancellable, DBusCallFlags, DBusConnection, DBusConnectionFlags, DBusMethodInvocation,
    RegistrationId, prelude::ToVariant,
};
use gtk4::glib::{self, Variant, VariantDict, VariantTy};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use xkbcommon::xkb;

const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

const PLAYER_XML: &str = r#"<node>
  <interface name="org.mpris.MediaPlayer2.Player">
    <method name="Pause"/>
    <method name="Play"/>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="CanPause" type="b" access="read"/>
    <property name="CanPlay" type="b" access="read"/>
    <property name="Metadata" type="a{sv}" access="read"/>
  </interface>
</node>"#;

const BUS_NAME: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const BUS_INTERFACE: &str = "org.freedesktop.DBus";
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";
const MPRIS_OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";

struct TestKeyboard {
    connection: Connection,
    _queue: EventQueue<KeyboardState>,
    keyboard: ZwpVirtualKeyboardV1,
    _seat: WlSeat,
    _manager: ZwpVirtualKeyboardManagerV1,
}

impl TestKeyboard {
    fn connect(path: &Path) -> Self {
        let stream = UnixStream::connect(path).unwrap();
        let connection = Connection::from_socket(stream).unwrap();
        let (globals, queue) = registry_queue_init::<KeyboardState>(&connection).unwrap();
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ()).unwrap();
        let manager: ZwpVirtualKeyboardManagerV1 = globals.bind(&qh, 1..=1, ()).unwrap();
        let keyboard = manager.create_virtual_keyboard(&seat, &qh, ());
        let (fd, size) = keymap_fd().unwrap();
        keyboard.keymap(1, fd.as_fd(), size);
        connection.roundtrip().unwrap();
        drop(fd);
        Self {
            connection,
            _queue: queue,
            keyboard,
            _seat: seat,
            _manager: manager,
        }
    }

    fn send_key(&self, keycode: u32) {
        self.keyboard.key(0, keycode, 1);
        self.connection.roundtrip().unwrap();
        self.keyboard.key(0, keycode, 0);
        self.connection.roundtrip().unwrap();
    }
}

impl Drop for TestKeyboard {
    fn drop(&mut self) {
        self.keyboard.destroy();
        let _ = self.connection.flush();
    }
}

struct KeyboardState;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for KeyboardState {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(KeyboardState: ignore WlSeat);
delegate_noop!(KeyboardState: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(KeyboardState: ignore ZwpVirtualKeyboardV1);

fn keymap_fd() -> Result<(OwnedFd, u32), ()> {
    let context = xkb::Context::new(0);
    let keymap =
        xkb::Keymap::new_from_names(&context, "evdev", "pc105", "us", "", None, 0).ok_or(())?;
    let text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
    let bytes = text.as_bytes();
    let name = CString::new("dictator-keymap").map_err(|_| ())?;
    let raw_fd = unsafe { libc::memfd_create(name.as_ptr(), 0) };
    if raw_fd < 0 {
        return Err(());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes).map_err(|_| ())?;
    file.seek(SeekFrom::Start(0)).map_err(|_| ())?;
    let fd = OwnedFd::from(file);
    let size = u32::try_from(bytes.len()).map_err(|_| ())?;
    Ok((fd, size))
}

struct Process {
    child: Option<Child>,
    status: Option<ExitStatus>,
}

impl Process {
    fn spawn(command: &mut Command) -> Self {
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child: Some(child),
            status: None,
        }
    }

    fn spawn_app(command: &mut Command) -> Self {
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        Self {
            child: Some(child),
            status: None,
        }
    }

    fn running(&mut self) -> bool {
        if self.status.is_some() {
            return false;
        }
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait().unwrap() {
            Some(status) => {
                self.status = Some(status);
                false
            }
            None => true,
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.status.is_none() {
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
            }
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.wait();
        }
    }
}

struct PrivateBus {
    _process: Process,
    address: String,
    _dir: PathBuf,
}

impl PrivateBus {
    fn new(base: &Path) -> Self {
        let dir = base.join("bus");
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("bus.conf");
        std::fs::write(&config, BUS_CONFIG).unwrap();
        let mut command = Command::new("dbus-daemon");
        command
            .arg(format!("--config-file={}", config.display()))
            .arg("--nofork")
            .arg("--print-address=1")
            .stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut address = String::new();
        reader.read_line(&mut address).unwrap();
        let address = address.trim().to_string();
        assert!(!address.is_empty());
        Self {
            _process: Process {
                child: Some(child),
                status: None,
            },
            address,
            _dir: dir,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Behavior {
    Immediate,
    Hold,
    Ignore,
}

struct PlayerState {
    status: &'static str,
    can_pause: bool,
    can_play: bool,
    track: &'static str,
    pause_behavior: Behavior,
    play_behavior: Behavior,
    pause_calls: usize,
    play_calls: usize,
    events: Vec<String>,
    pending_pause: VecDeque<DBusMethodInvocation>,
    pending_play: VecDeque<DBusMethodInvocation>,
}

struct FakePlayer {
    connection: DBusConnection,
    registration: Option<RegistrationId>,
    state: Rc<RefCell<PlayerState>>,
}

impl FakePlayer {
    fn new(address: &str) -> Self {
        let connection = DBusConnection::for_address_sync(
            address,
            DBusConnectionFlags::AUTHENTICATION_CLIENT
                | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None::<&gio::DBusAuthObserver>,
            Cancellable::NONE,
        )
        .unwrap();
        request_name(&connection, "org.mpris.MediaPlayer2.music");
        let state = Rc::new(RefCell::new(PlayerState {
            status: "Playing",
            can_pause: true,
            can_play: true,
            track: "test-track",
            pause_behavior: Behavior::Immediate,
            play_behavior: Behavior::Immediate,
            pause_calls: 0,
            play_calls: 0,
            events: Vec::new(),
            pending_pause: VecDeque::new(),
            pending_play: VecDeque::new(),
        }));
        let node = gio::DBusNodeInfo::for_xml(PLAYER_XML).unwrap();
        let interface = node.lookup_interface(PLAYER_INTERFACE).unwrap();
        let property_state = Rc::clone(&state);
        let method_state = Rc::clone(&state);
        let registration = connection
            .register_object(MPRIS_OBJECT_PATH, &interface)
            .method_call(
                move |connection, _sender, _path, _iface, method, _params, invocation| {
                    let (behavior, target) = {
                        let mut state = method_state.borrow_mut();
                        match method {
                            "Pause" => {
                                state.pause_calls += 1;
                                state.events.push("Pause".to_string());
                                (state.pause_behavior, "Paused")
                            }
                            "Play" => {
                                state.play_calls += 1;
                                state.events.push("Play".to_string());
                                (state.play_behavior, "Playing")
                            }
                            _ => {
                                invocation.return_error(gio::DBusError::Failed, "unknown method");
                                return;
                            }
                        }
                    };
                    match behavior {
                        Behavior::Immediate => {
                            method_state.borrow_mut().status = target;
                            emit_status(&connection, target);
                            invocation.return_value(None);
                        }
                        Behavior::Hold | Behavior::Ignore => {
                            let mut state = method_state.borrow_mut();
                            if method == "Pause" {
                                state.pending_pause.push_back(invocation);
                            } else {
                                state.pending_play.push_back(invocation);
                            }
                        }
                    }
                },
            )
            .property(move |_connection, _sender, _path, _iface, property| {
                let state = property_state.borrow();
                match property {
                    "PlaybackStatus" => state.status.to_variant(),
                    "CanPause" => state.can_pause.to_variant(),
                    "CanPlay" => state.can_play.to_variant(),
                    "Metadata" => {
                        let dict = VariantDict::new(None);
                        dict.insert_value("mpris:trackid", &state.track.to_variant());
                        dict.end()
                    }
                    _ => "".to_variant(),
                }
            })
            .build()
            .unwrap();
        Self {
            connection,
            registration: Some(registration),
            state,
        }
    }

    fn set_pause_behavior(&self, behavior: Behavior) {
        self.state.borrow_mut().pause_behavior = behavior;
    }

    fn set_play_behavior(&self, behavior: Behavior) {
        self.state.borrow_mut().play_behavior = behavior;
    }

    fn set_status(&self, status: &'static str) {
        self.state.borrow_mut().status = status;
        emit_status(&self.connection, status);
    }

    fn reply_pause_ok(&self) {
        let invocation = self.state.borrow_mut().pending_pause.pop_front();
        if let Some(invocation) = invocation {
            invocation.return_value(None);
        }
    }

    fn reply_play_ok(&self) {
        let invocation = self.state.borrow_mut().pending_play.pop_front();
        if let Some(invocation) = invocation {
            invocation.return_value(None);
        }
    }

    fn pause_calls(&self) -> usize {
        self.state.borrow().pause_calls
    }

    fn play_calls(&self) -> usize {
        self.state.borrow().play_calls
    }

    fn pending_play(&self) -> usize {
        self.state.borrow().pending_play.len()
    }

    fn events(&self) -> Vec<String> {
        self.state.borrow().events.clone()
    }
}

impl Drop for FakePlayer {
    fn drop(&mut self) {
        {
            let mut state = self.state.borrow_mut();
            state.pending_pause.clear();
            state.pending_play.clear();
        }
        if let Some(registration) = self.registration.take() {
            let _ = self.connection.unregister_object(registration);
        }
        let _ = self.connection.close_sync(Cancellable::NONE);
    }
}

fn request_name(connection: &DBusConnection, name: &str) {
    let parameters = (name, 0u32).to_variant();
    let reply_type = VariantTy::new("(u)").ok();
    let _ = connection
        .call_sync(
            Some(BUS_NAME),
            BUS_PATH,
            BUS_INTERFACE,
            "RequestName",
            Some(&parameters),
            reply_type,
            DBusCallFlags::NO_AUTO_START,
            1000,
            Cancellable::NONE,
        )
        .unwrap();
}

fn emit_status(connection: &DBusConnection, status: &str) {
    let dict = VariantDict::new(None);
    dict.insert_value("PlaybackStatus", &status.to_variant());
    let params = Variant::tuple_from_iter([
        PLAYER_INTERFACE.to_variant(),
        dict.end(),
        Vec::<String>::new().to_variant(),
    ]);
    let _ = connection.emit_signal(
        None,
        MPRIS_OBJECT_PATH,
        PROPERTIES_INTERFACE,
        "PropertiesChanged",
        Some(&params),
    );
}

struct ZenRequest {
    body: Vec<u8>,
}

struct ZenState {
    requests: Vec<ZenRequest>,
    stop: bool,
}

struct FakeZen {
    port: u16,
    state: Arc<Mutex<ZenState>>,
    thread: Option<JoinHandle<()>>,
}

impl FakeZen {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(ZenState {
            requests: Vec::new(),
            stop: false,
        }));
        let thread_state = Arc::clone(&state);
        let thread = thread::spawn(move || {
            while !thread_state.lock().unwrap().stop {
                match listener.accept() {
                    Ok((stream, _)) => serve_zen(stream, &thread_state),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            state,
            thread: Some(thread),
        }
    }

    fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}/v1/audio/transcriptions", self.port)
    }

    fn request_count(&self) -> usize {
        self.state.lock().unwrap().requests.len()
    }

    fn first_request_body(&self) -> Option<Vec<u8>> {
        self.state
            .lock()
            .unwrap()
            .requests
            .first()
            .map(|request| request.body.clone())
    }
}

impl Drop for FakeZen {
    fn drop(&mut self) {
        self.state.lock().unwrap().stop = true;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve_zen(stream: TcpStream, state: &Arc<Mutex<ZenState>>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut content_length = 0usize;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        let _ = reader.read_exact(&mut body);
    }
    {
        let mut state = state.lock().unwrap();
        state.requests.push(ZenRequest { body });
    }
    let response_body = b"{\"text\":\"ok\"}";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response_body.len()
    );
    let mut stream = stream;
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(response_body);
    let _ = stream.flush();
}

struct E2eEnv {
    base: PathBuf,
    runtime_dir: PathBuf,
    config_home: PathBuf,
    state_home: PathBuf,
    home: PathBuf,
    bus_address: String,
    app_bin: PathBuf,
    display: String,
    wayland_display: String,
    niri_socket: String,
}

impl E2eEnv {
    fn base_command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.runtime_dir)
            .env("XDG_CONFIG_HOME", &self.config_home)
            .env("XDG_STATE_HOME", &self.state_home)
            .env("XDG_CACHE_HOME", self.base.join("cache"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus_address)
            .env("TERM", "xterm-256color")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("NIRI_SOCKET");
        command
    }

    fn wayland_command(&self, program: &str) -> Command {
        let mut command = self.base_command(program);
        command.env("WAYLAND_DISPLAY", &self.wayland_display);
        command.env("NIRI_SOCKET", &self.niri_socket);
        command
    }

    fn app_command(&self, zen: &FakeZen) -> Command {
        let mut command = self.wayland_command(&self.app_bin.to_string_lossy());
        command.env("DICTATOR_ZEN_ENDPOINT", zen.endpoint());
        command.arg("dictate");
        command
    }

    fn runtime_command(&self, program: &str) -> Command {
        let mut command = self.base_command(program);
        command.env("XDG_RUNTIME_DIR", &self.runtime_dir);
        command
    }

    fn pipewire_command(&self, program: &str) -> Command {
        let mut command = self.runtime_command(program);
        command.env("XDG_CONFIG_HOME", &self.config_home);
        command
    }

    fn windows(&self) -> Vec<WindowInfo> {
        let mut command = self.base_command("niri");
        command.env("NIRI_SOCKET", &self.niri_socket);
        let output = command.args(["msg", "--json", "windows"]).output().unwrap();
        if !output.status.success() {
            return Vec::new();
        }
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|window| WindowInfo {
                id: window["id"].as_u64().unwrap(),
                title: window["title"].as_str().unwrap_or("").to_string(),
                app_id: window["app_id"].as_str().unwrap_or("").to_string(),
            })
            .collect()
    }

    fn action(&self, args: &[&str]) {
        let mut command = self.base_command("niri");
        command.env("NIRI_SOCKET", &self.niri_socket);
        command.arg("msg").arg("action").args(args);
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "niri action failed: {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

struct WindowInfo {
    id: u64,
    title: String,
    app_id: String,
}

fn pump(context: &glib::MainContext, duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        while context.iteration(false) {}
        thread::sleep(Duration::from_millis(5));
    }
}

fn wait_until(
    context: &glib::MainContext,
    timeout: Duration,
    mut condition: impl FnMut() -> bool,
) -> bool {
    let start = Instant::now();
    loop {
        while context.iteration(false) {}
        if condition() {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_process_exit(
    context: &glib::MainContext,
    process: &mut Process,
    timeout: Duration,
) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        while context.iteration(false) {}
        if !process.running() {
            return process.status;
        }
        if start.elapsed() >= timeout {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn find_window(env: &E2eEnv, title: &str, app_id: &str) -> Option<u64> {
    env.windows()
        .into_iter()
        .find(|window| window.title == title && window.app_id == app_id)
        .map(|window| window.id)
}

fn wait_window(
    context: &glib::MainContext,
    env: &E2eEnv,
    title: &str,
    app_id: &str,
    timeout: Duration,
) -> u64 {
    let mut found = None;
    let appeared = wait_until(context, timeout, || {
        found = find_window(env, title, app_id);
        found.is_some()
    });
    assert!(appeared, "window {title:?} ({app_id}) did not appear");
    found.unwrap()
}

fn wait_window_gone(
    context: &glib::MainContext,
    env: &E2eEnv,
    title: &str,
    app_id: &str,
    timeout: Duration,
) {
    assert!(
        wait_until(context, timeout, || {
            find_window(env, title, app_id).is_none()
        }),
        "window {title:?} ({app_id}) did not disappear"
    );
}

fn create_virtual_source(env: &E2eEnv) {
    let props = "{ factory.name=support.null-audio-sink node.name=test-source media.class=Audio/Source/Virtual audio.rate=16000 audio.channels=1 audio.position=MONO object.linger=true }";
    let output = env
        .pipewire_command("pw-cli")
        .args(["create-node", "adapter", props])
        .output()
        .unwrap();
    assert!(output.status.success(), "failed to create virtual source");
}

fn setup() -> (E2eEnv, PrivateBus, Process, Process, Process, Process) {
    let unique = std::process::id();
    let base = std::env::temp_dir().join(format!("dictator-e2e-{unique}"));
    let _ = std::fs::remove_dir_all(&base);
    let runtime_dir = base.join("run");
    let config_home = base.join("config");
    let state_home = base.join("state");
    let home = base.join("home");
    for dir in [&runtime_dir, &config_home, &state_home, &home] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir_all(config_home.join("niri")).unwrap();
    std::fs::write(config_home.join("niri/config.kdl"), "\n").unwrap();
    std::fs::create_dir_all(config_home.join("dictator")).unwrap();
    std::fs::write(
        config_home.join("dictator/config.kdl"),
        "source \"test-source\"\n",
    )
    .unwrap();
    let key_path = config_home.join("dictator/zen.key");
    std::fs::write(&key_path, "test-key\n").unwrap();
    std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600)).unwrap();

    let bus = PrivateBus::new(&base);
    let display = format!(":{}", 50 + (unique % 40));
    let mut env = E2eEnv {
        base,
        runtime_dir,
        config_home,
        state_home,
        home,
        bus_address: bus.address.clone(),
        app_bin: PathBuf::from(env!("CARGO_BIN_EXE_dictator")),
        display,
        wayland_display: String::new(),
        niri_socket: String::new(),
    };

    let mut xvfb = env.base_command("Xvfb");
    xvfb.arg(&env.display)
        .args(["-screen", "0", "1280x720x24", "-nolisten", "tcp"]);
    let xvfb_process = Process::spawn(&mut xvfb);
    thread::sleep(Duration::from_millis(300));

    let mut niri = env.base_command("niri");
    niri.env("DISPLAY", &env.display)
        .env("LIBGL_ALWAYS_SOFTWARE", "1")
        .arg("-c")
        .arg(env.config_home.join("niri/config.kdl"));
    let niri_process = Process::spawn(&mut niri);
    let sockets = wait_runtime(&env.runtime_dir, Duration::from_secs(5), |dir| {
        let niri_socket = std::fs::read_dir(dir).ok().and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .find(|name| name.starts_with("niri.") && name.ends_with(".sock"))
        });
        let wayland = std::fs::read_dir(dir).ok().and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .find(|name| name.starts_with("wayland-") && !name.ends_with(".lock"))
        });
        niri_socket.zip(wayland)
    })
    .expect("niri sockets did not appear");
    env.niri_socket = env
        .runtime_dir
        .join(sockets.0)
        .to_string_lossy()
        .to_string();
    env.wayland_display = sockets.1;

    let mut pipewire = env.pipewire_command("pipewire");
    let pipewire_process = Process::spawn(&mut pipewire);
    wait_runtime(&env.runtime_dir, Duration::from_secs(5), |dir| {
        dir.join("pipewire-0").exists().then_some(())
    })
    .expect("pipewire socket did not appear");
    let mut wireplumber = env.pipewire_command("wireplumber");
    let wireplumber_process = Process::spawn(&mut wireplumber);
    thread::sleep(Duration::from_millis(1200));
    create_virtual_source(&env);
    thread::sleep(Duration::from_millis(500));

    (
        env,
        bus,
        xvfb_process,
        niri_process,
        pipewire_process,
        wireplumber_process,
    )
}

fn wait_runtime<T>(
    dir: &Path,
    timeout: Duration,
    mut find: impl FnMut(&Path) -> Option<T>,
) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(value) = find(dir) {
            return Some(value);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "requires isolated Xvfb, Niri, PipeWire, WirePlumber and DBus"]
fn pauses_and_restores_media_across_stop_close_and_restart() {
    let context = glib::MainContext::new();
    let _ = context.with_thread_default(|| {
        let (env, _bus_guard, _xvfb, _niri, _pipewire, _wireplumber) = setup();
        let player = FakePlayer::new(&env.bus_address);
        let zen = FakeZen::new();
        let mut foot = Process::spawn(
            env.wayland_command("foot")
                .args(["-e", "sleep", "120"]),
        );
        let _foot_window = wait_window(&context, &env, "foot", "foot", Duration::from_secs(5));
        assert!(foot.running());
        let keyboard = TestKeyboard::connect(&env.runtime_dir.join(&env.wayland_display));

        let mut first_app = Process::spawn_app(&mut env.app_command(&zen));
        let first_panel = wait_window(&context, &env, "Dictator", "space.afaser.Dictator", Duration::from_secs(5));
        assert!(wait_until(&context, Duration::from_secs(3), || {
            player.pause_calls() == 1
        }));
        assert_eq!(player.play_calls(), 0);
        assert_eq!(player.events(), vec!["Pause"]);

        env.action(&["focus-window", "--id", &_foot_window.to_string()]);
        pump(&context, Duration::from_millis(150));
        assert_eq!(player.pause_calls(), 1);
        assert_eq!(player.play_calls(), 0);

        let second_invocation = env
            .app_command(&zen)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(second_invocation.success());
        pump(&context, Duration::from_millis(200));
        assert_eq!(player.pause_calls(), 1);
        assert_eq!(player.play_calls(), 0);
        assert_eq!(player.events(), vec!["Pause"]);

        player.set_play_behavior(Behavior::Hold);
        env.action(&["focus-window", "--id", &first_panel.to_string()]);
        pump(&context, Duration::from_millis(50));
        keyboard.send_key(38);
        let stop_start = Instant::now();
        let stopped = wait_until(&context, Duration::from_secs(3), || {
            player.play_calls() == 1 && zen.request_count() == 1
        });
        assert!(
            stopped,
            "stop did not restore and transcribe: pause={} play={} events={:?} zen={} app_running={} windows={:?}",
            player.pause_calls(),
            player.play_calls(),
            player.events(),
            zen.request_count(),
            first_app.running(),
            env.windows()
                .into_iter()
                .map(|window| (window.id, window.title, window.app_id))
                .collect::<Vec<_>>()
        );
        assert!(player.pending_play() >= 1);
        assert!(stop_start.elapsed() < Duration::from_secs(2));
        assert_eq!(player.events(), vec!["Pause", "Play"]);
        let body = zen.first_request_body().unwrap();
        assert!(body.windows(4).any(|window| window == b"RIFF"));

        player.reply_play_ok();
        pump(&context, Duration::from_millis(300));
        env.action(&["focus-window", "--id", &first_panel.to_string()]);
        keyboard.send_key(16);
        let first_status = wait_process_exit(&context, &mut first_app, Duration::from_secs(3))
            .expect("first app did not exit after closing the review panel");
        assert!(first_status.success());

        player.set_status("Playing");
        player.set_pause_behavior(Behavior::Hold);
        player.set_play_behavior(Behavior::Immediate);
        let mut second_app = Process::spawn_app(&mut env.app_command(&zen));
        let second_panel = wait_window(&context, &env, "Dictator", "space.afaser.Dictator", Duration::from_secs(5));
        assert!(wait_until(&context, Duration::from_secs(3), || {
            player.pause_calls() == 2
        }));
        env.action(&["close-window", "--id", &second_panel.to_string()]);
        wait_window_gone(&context, &env, "Dictator", "space.afaser.Dictator", Duration::from_secs(3));
        pump(&context, Duration::from_millis(200));
        assert!(
            second_app.running(),
            "app exited before pending media cleanup"
        );
        assert_eq!(player.play_calls(), 1);

        player.set_status("Paused");
        player.reply_pause_ok();
        assert!(wait_until(&context, Duration::from_secs(3), || {
            player.play_calls() == 2
        }));
        let second_status = wait_process_exit(&context, &mut second_app, Duration::from_secs(3))
            .expect("app did not exit after media cleanup settled");
        assert!(second_status.success());
        assert_eq!(zen.request_count(), 1);
        assert_eq!(
            player.events(),
            vec!["Pause", "Play", "Pause", "Play"]
        );

        player.set_status("Playing");
        player.set_pause_behavior(Behavior::Ignore);
        let mut third_app = Process::spawn_app(&mut env.app_command(&zen));
        let third_panel = wait_window(&context, &env, "Dictator", "space.afaser.Dictator", Duration::from_secs(5));
        assert!(wait_until(&context, Duration::from_secs(3), || {
            player.pause_calls() == 3
        }));
        env.action(&["close-window", "--id", &third_panel.to_string()]);
        wait_window_gone(&context, &env, "Dictator", "space.afaser.Dictator", Duration::from_secs(3));
        let third_status = wait_process_exit(&context, &mut third_app, Duration::from_secs(4))
            .expect("app did not exit after unresponsive media cleanup deadline");
        assert!(third_status.success());
        assert_eq!(player.play_calls(), 2);
        assert_eq!(zen.request_count(), 1);
        assert_eq!(
            player.events(),
            vec!["Pause", "Play", "Pause", "Play", "Pause"]
        );
        assert!(foot.running());
        let _ = std::fs::remove_dir_all(&env.base);
    });
}
