use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;

use crate::app::Placement;

pub fn watch(display: &gdk::Display, placement: Rc<dyn Placement>) {
    let monitors = display.monitors();
    let connected = Rc::new(RefCell::new(Vec::<gdk::Monitor>::new()));
    attach(&monitors, &connected, &placement);
    let items_placement = placement.clone();
    let items_connected = Rc::clone(&connected);
    monitors.connect_items_changed(move |model, _, _, _| {
        items_placement.refresh_outputs();
        attach(model, &items_connected, &items_placement);
    });
}

fn attach(
    model: &gio::ListModel,
    connected: &Rc<RefCell<Vec<gdk::Monitor>>>,
    placement: &Rc<dyn Placement>,
) {
    let count = model.n_items();
    for index in 0..count {
        let Some(object) = model.item(index) else {
            continue;
        };
        let Ok(monitor) = object.downcast::<gdk::Monitor>() else {
            continue;
        };
        if connected.borrow().iter().any(|known| known == &monitor) {
            continue;
        }
        connected.borrow_mut().push(monitor.clone());
        let geometry = placement.clone();
        monitor.connect_geometry_notify(move |_| geometry.refresh_outputs());
        let scale = placement.clone();
        monitor.connect_scale_factor_notify(move |_| scale.refresh_outputs());
        let valid = placement.clone();
        monitor.connect_valid_notify(move |_| valid.refresh_outputs());
        let invalid = placement.clone();
        monitor.connect_invalidate(move |_| invalid.refresh_outputs());
    }
}
