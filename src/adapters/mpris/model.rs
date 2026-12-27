use gtk4::glib::Variant;

pub const PLAYER_PREFIX: &str = "org.mpris.MediaPlayer2.";
pub const PLAYERCTLD: &str = "org.mpris.MediaPlayer2.playerctld";
pub const MPRIS_OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
pub const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
pub const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";
pub const BUS_NAME: &str = "org.freedesktop.DBus";
pub const BUS_PATH: &str = "/org/freedesktop/DBus";
pub const BUS_INTERFACE: &str = "org.freedesktop.DBus";
pub const METHOD_TIMEOUT_MS: i32 = 1000;

const TRACK_KEY: &str = "mpris:trackid";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
    Unknown,
}

impl PlaybackStatus {
    fn parse(value: &str) -> Self {
        match value {
            "Playing" => Self::Playing,
            "Paused" => Self::Paused,
            "Stopped" => Self::Stopped,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerSnapshot {
    pub status: PlaybackStatus,
    pub can_pause: bool,
    pub can_play: bool,
    pub track: Option<String>,
}

impl PlayerSnapshot {
    fn from_update(update: PropertyUpdate) -> Self {
        Self {
            status: update.status.unwrap_or(PlaybackStatus::Unknown),
            can_pause: update.can_pause.unwrap_or(false),
            can_play: update.can_play.unwrap_or(false),
            track: update.track,
        }
    }

    pub fn is_pausable(&self) -> bool {
        self.status == PlaybackStatus::Playing && self.can_pause && self.can_play
    }
}

#[derive(Default)]
pub struct PropertyUpdate {
    pub status: Option<PlaybackStatus>,
    pub can_pause: Option<bool>,
    pub can_play: Option<bool>,
    pub metadata_present: bool,
    pub track: Option<String>,
}

pub fn parse_player_properties(reply: &Variant) -> Option<PlayerSnapshot> {
    let dict = reply.try_child_value(0)?;
    let mut update = PropertyUpdate::default();
    parse_property_dict(&dict, &mut update);
    Some(PlayerSnapshot::from_update(update))
}

pub fn parse_properties_changed(parameters: &Variant) -> Option<PropertyUpdate> {
    let interface = parameters.try_child_value(0)?;
    if interface.str()? != PLAYER_INTERFACE {
        return None;
    }
    let dict = parameters.try_child_value(1)?;
    let mut update = PropertyUpdate::default();
    parse_property_dict(&dict, &mut update);
    Some(update)
}

pub fn parse_bus_names(reply: &Variant) -> Option<Vec<String>> {
    let list = reply.try_child_value(0)?;
    Some(
        list.iter()
            .filter_map(|item| item.str().map(str::to_string))
            .collect(),
    )
}

pub fn parse_name_owner(reply: &Variant) -> Option<String> {
    let value = reply.try_child_value(0)?;
    let owner = value.str()?;
    if owner.is_empty() {
        return None;
    }
    Some(owner.to_string())
}

pub fn parse_name_owner_changed(parameters: &Variant) -> Option<(String, String, String)> {
    let name = parameters.try_child_value(0)?.str()?.to_string();
    let old_owner = parameters.try_child_value(1)?.str()?.to_string();
    let new_owner = parameters.try_child_value(2)?.str()?.to_string();
    Some((name, old_owner, new_owner))
}

pub fn is_player_name(name: &str) -> bool {
    name.starts_with(PLAYER_PREFIX) && name != PLAYERCTLD
}

fn parse_property_dict(dict: &Variant, update: &mut PropertyUpdate) {
    for entry in dict.iter() {
        let Some(key) = entry
            .try_child_value(0)
            .and_then(|value| value.str().map(str::to_string))
        else {
            continue;
        };
        let Some(raw) = entry.try_child_value(1) else {
            continue;
        };
        let value = raw.as_variant().unwrap_or(raw);
        match key.as_str() {
            "PlaybackStatus" => {
                if let Some(status) = value.str() {
                    update.status = Some(PlaybackStatus::parse(status));
                }
            }
            "CanPause" => {
                if let Some(value) = value.get::<bool>() {
                    update.can_pause = Some(value);
                }
            }
            "CanPlay" => {
                if let Some(value) = value.get::<bool>() {
                    update.can_play = Some(value);
                }
            }
            "Metadata" => {
                update.metadata_present = true;
                update.track = parse_track(&value);
            }
            _ => {}
        }
    }
}

fn parse_track(metadata: &Variant) -> Option<String> {
    for entry in metadata.iter() {
        let Some(key) = entry
            .try_child_value(0)
            .and_then(|value| value.str().map(str::to_string))
        else {
            continue;
        };
        if key != TRACK_KEY {
            continue;
        }
        let raw = entry.try_child_value(1)?;
        let value = raw.as_variant().unwrap_or(raw);
        return value.str().map(str::to_string);
    }
    None
}
