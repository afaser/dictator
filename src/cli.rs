const HELP: &str = "\
Usage: dictator [dictate|history]

Commands:
  dictate   Start a dictation session (default)
  history   Open the dictation history

Options:
  -h, --help     Print this help
  -V, --version  Print version";

pub enum InfoRequest {
    Help,
    Version,
}

impl InfoRequest {
    pub fn from_args() -> Option<Self> {
        match std::env::args().nth(1).as_deref() {
            Some("-h" | "--help") => Some(Self::Help),
            Some("-V" | "--version") => Some(Self::Version),
            _ => None,
        }
    }

    pub fn print(self) {
        match self {
            Self::Help => println!("{HELP}"),
            Self::Version => println!("dictator {}", env!("CARGO_PKG_VERSION")),
        }
    }
}
