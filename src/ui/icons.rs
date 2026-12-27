use gtk4::prelude::*;
use gtk4::{Align, cairo};

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Close,
    Stop,
    Check,
}

#[derive(Clone, Copy)]
pub(crate) enum IconColor {
    Ink,
    Muted,
}

impl IconColor {
    fn rgb(self) -> (f64, f64, f64) {
        match self {
            Self::Ink => (17.0 / 255.0, 17.0 / 255.0, 27.0 / 255.0),
            Self::Muted => (166.0 / 255.0, 173.0 / 255.0, 200.0 / 255.0),
        }
    }
}

pub(crate) fn icon(kind: Icon, color: IconColor) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::new();
    area.set_content_width(15);
    area.set_content_height(15);
    area.set_hexpand(false);
    area.set_vexpand(false);
    area.set_halign(Align::Center);
    area.set_valign(Align::Center);
    area.set_can_target(false);
    let (red, green, blue) = color.rgb();
    area.set_draw_func(move |_area, cr, width, height| {
        let side = width.min(height) as f64;
        if side <= 0.0 {
            return;
        }
        let scale = side / 16.0;
        let _ = cr.save();
        cr.scale(scale, scale);
        cr.set_source_rgb(red, green, blue);
        match kind {
            Icon::Close => {
                cr.set_line_width(1.5);
                cr.set_line_cap(cairo::LineCap::Round);
                cr.move_to(4.0, 4.0);
                cr.line_to(12.0, 12.0);
                cr.move_to(12.0, 4.0);
                cr.line_to(4.0, 12.0);
                let _ = cr.stroke();
            }
            Icon::Stop => {
                rounded_rect(cr, 3.0, 3.0, 10.0, 10.0, 2.0);
                let _ = cr.fill();
            }
            Icon::Check => {
                cr.set_line_width(1.5);
                cr.set_line_cap(cairo::LineCap::Round);
                cr.set_line_join(cairo::LineJoin::Round);
                cr.move_to(3.0, 8.0);
                cr.line_to(6.0, 11.0);
                cr.line_to(13.0, 4.0);
                let _ = cr.stroke();
            }
        }
        let _ = cr.restore();
    });
    area
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + width - radius, y + radius, radius, -PI / 2.0, 0.0);
    cr.arc(
        x + width - radius,
        y + height - radius,
        radius,
        0.0,
        PI / 2.0,
    );
    cr.arc(x + radius, y + height - radius, radius, PI / 2.0, PI);
    cr.arc(x + radius, y + radius, radius, PI, 3.0 * PI / 2.0);
    cr.close_path();
}
