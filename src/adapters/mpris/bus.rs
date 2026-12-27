use gtk4::gio::{
    self, Cancellable, DBusCallFlags, DBusConnection, DBusSignalFlags, SignalSubscription,
    prelude::ToVariant,
};
use gtk4::glib::{self, Variant, VariantTy};

use crate::adapters::mpris::model::{
    BUS_INTERFACE, BUS_NAME, BUS_PATH, METHOD_TIMEOUT_MS, MPRIS_OBJECT_PATH, PLAYER_INTERFACE,
    PROPERTIES_INTERFACE,
};

pub fn connect(callback: impl FnOnce(Result<DBusConnection, glib::Error>) + 'static) {
    gio::bus_get(gio::BusType::Session, Cancellable::NONE, callback);
}

pub fn list_names(
    connection: &DBusConnection,
    callback: impl FnOnce(Result<Variant, glib::Error>) + 'static,
) {
    let reply_type = VariantTy::new("(as)").ok();
    connection.call(
        Some(BUS_NAME),
        BUS_PATH,
        BUS_INTERFACE,
        "ListNames",
        None::<&Variant>,
        reply_type,
        DBusCallFlags::NO_AUTO_START,
        METHOD_TIMEOUT_MS,
        Cancellable::NONE,
        callback,
    );
}

pub fn get_name_owner(
    connection: &DBusConnection,
    name: String,
    callback: impl FnOnce(Result<Variant, glib::Error>) + 'static,
) {
    let parameters = (name,).to_variant();
    let reply_type = VariantTy::new("(s)").ok();
    connection.call(
        Some(BUS_NAME),
        BUS_PATH,
        BUS_INTERFACE,
        "GetNameOwner",
        Some(&parameters),
        reply_type,
        DBusCallFlags::NO_AUTO_START,
        METHOD_TIMEOUT_MS,
        Cancellable::NONE,
        callback,
    );
}

pub fn get_player_properties(
    connection: &DBusConnection,
    owner: String,
    callback: impl FnOnce(Result<Variant, glib::Error>) + 'static,
) {
    let parameters = (PLAYER_INTERFACE,).to_variant();
    let reply_type = VariantTy::new("(a{sv})").ok();
    connection.call(
        Some(&owner),
        MPRIS_OBJECT_PATH,
        PROPERTIES_INTERFACE,
        "GetAll",
        Some(&parameters),
        reply_type,
        DBusCallFlags::NO_AUTO_START,
        METHOD_TIMEOUT_MS,
        Cancellable::NONE,
        callback,
    );
}

pub fn pause_player(
    connection: &DBusConnection,
    owner: String,
    callback: impl FnOnce(Result<Variant, glib::Error>) + 'static,
) {
    player_call(connection, owner, "Pause", callback);
}

pub fn play_player(
    connection: &DBusConnection,
    owner: String,
    callback: impl FnOnce(Result<Variant, glib::Error>) + 'static,
) {
    player_call(connection, owner, "Play", callback);
}

fn player_call(
    connection: &DBusConnection,
    owner: String,
    method: &str,
    callback: impl FnOnce(Result<Variant, glib::Error>) + 'static,
) {
    connection.call(
        Some(&owner),
        MPRIS_OBJECT_PATH,
        PLAYER_INTERFACE,
        method,
        None::<&Variant>,
        None,
        DBusCallFlags::NO_AUTO_START,
        METHOD_TIMEOUT_MS,
        Cancellable::NONE,
        callback,
    );
}

pub fn subscribe_properties(
    connection: &DBusConnection,
    callback: impl Fn(&str, &Variant) + 'static,
) -> SignalSubscription {
    connection.subscribe_to_signal(
        None,
        Some(PROPERTIES_INTERFACE),
        Some("PropertiesChanged"),
        Some(MPRIS_OBJECT_PATH),
        Some(PLAYER_INTERFACE),
        DBusSignalFlags::NONE,
        move |signal| callback(signal.sender_name, signal.parameters),
    )
}

pub fn subscribe_name_owner_changed(
    connection: &DBusConnection,
    callback: impl Fn(&Variant) + 'static,
) -> SignalSubscription {
    connection.subscribe_to_signal(
        None,
        Some(BUS_INTERFACE),
        Some("NameOwnerChanged"),
        Some(BUS_PATH),
        None,
        DBusSignalFlags::NONE,
        move |signal| callback(signal.parameters),
    )
}
