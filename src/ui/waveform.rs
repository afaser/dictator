use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;

use gtk4::prelude::*;
use gtk4::{cairo, glib};

use crate::app::WaveformSlice;

const BARS: usize = 26;
const SLICES_PER_BAR: usize = 3;
const BAR_PERIOD_SECONDS: f64 = 0.060;
const REFERENCE_FLOOR: f64 = 300.0;
const REFERENCE_DECAY_SECONDS: f64 = 1.5;
const VISUAL_CURVE: f64 = 0.6;
const MIN_HALF: f64 = 0.9;

struct WaveformState {
    bars: VecDeque<f64>,
    pending_peak: f64,
    pending_slices: usize,
    reference: f64,
    last_reference_update: Instant,
    last_bar_time: Instant,
}

impl WaveformState {
    fn new(now: Instant) -> Self {
        Self {
            bars: (0..BARS).map(|_| 0.0).collect(),
            pending_peak: 0.0,
            pending_slices: 0,
            reference: REFERENCE_FLOOR,
            last_reference_update: now,
            last_bar_time: now,
        }
    }

    fn push(&mut self, slice: WaveformSlice, now: Instant) {
        let peak = f64::from(slice.min.unsigned_abs()).max(f64::from(slice.max.unsigned_abs()));
        let elapsed = now
            .saturating_duration_since(self.last_reference_update)
            .as_secs_f64();
        self.reference = (self.reference * (-elapsed / REFERENCE_DECAY_SECONDS).exp())
            .max(REFERENCE_FLOOR)
            .max(peak);
        self.last_reference_update = now;

        self.pending_peak = self.pending_peak.max(peak);
        self.pending_slices += 1;
        if self.pending_slices >= SLICES_PER_BAR {
            if self.bars.len() == BARS {
                self.bars.pop_front();
            }
            self.bars.push_back(self.pending_peak);
            self.pending_peak = 0.0;
            self.pending_slices = 0;
            self.last_bar_time = now;
        }
    }
}

pub struct Waveform {
    area: gtk4::DrawingArea,
    state: Rc<RefCell<WaveformState>>,
    tick: Option<gtk4::TickCallbackId>,
}

impl Waveform {
    pub fn new() -> Self {
        let state = Rc::new(RefCell::new(WaveformState::new(Instant::now())));
        let area = gtk4::DrawingArea::new();
        area.set_content_width(94);
        area.set_content_height(29);
        area.set_hexpand(true);
        area.set_valign(gtk4::Align::Center);
        let draw_state = Rc::clone(&state);
        area.set_draw_func(move |_area, cr, width, height| {
            draw(cr, width, height, &draw_state.borrow());
        });
        Self {
            area,
            state,
            tick: None,
        }
    }

    pub fn widget(&self) -> &gtk4::DrawingArea {
        &self.area
    }

    pub fn push(&mut self, slice: WaveformSlice) {
        self.state.borrow_mut().push(slice, Instant::now());
        self.area.queue_draw();
    }

    pub fn start(&mut self) {
        if self.tick.is_some() {
            return;
        }
        self.tick = Some(self.area.add_tick_callback(|widget, _clock| {
            widget.queue_draw();
            glib::ControlFlow::Continue
        }));
    }

    pub fn stop(&mut self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }
}

impl Drop for Waveform {
    fn drop(&mut self) {
        self.stop();
    }
}

fn draw(cr: &cairo::Context, width: i32, height: i32, state: &WaveformState) {
    let width = width.max(1) as f64;
    let height = height.max(1) as f64;
    let center = height / 2.0;
    let max_half = (height / 2.0 - 1.5).max(MIN_HALF);
    let reference = state.reference.max(REFERENCE_FLOOR);
    let elapsed = Instant::now()
        .saturating_duration_since(state.last_bar_time)
        .as_secs_f64();
    let fraction = (elapsed / BAR_PERIOD_SECONDS).clamp(0.0, 1.0);
    let spacing = (width - 3.0).max(0.0) / (BARS - 1) as f64;

    cr.set_source_rgb(0.65, 0.89, 0.63);
    cr.set_line_width(1.7);
    cr.set_line_cap(cairo::LineCap::Round);
    for (index, peak) in state.bars.iter().enumerate() {
        let x = 1.5 + (index as f64 - fraction) * spacing;
        if x < -1.0 || x > width + 1.0 {
            continue;
        }
        let half = bar_half(*peak, reference, max_half);
        cr.move_to(x, center - half);
        cr.line_to(x, center + half);
        let _ = cr.stroke();
    }
}

fn bar_half(peak: f64, reference: f64, max_half: f64) -> f64 {
    let max_half = max_half.max(MIN_HALF);
    let reference = reference.max(REFERENCE_FLOOR);
    let normalized = (peak / reference).clamp(0.0, 1.0);
    MIN_HALF + normalized.powf(VISUAL_CURVE) * (max_half - MIN_HALF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_noise_still_makes_visible_bars() {
        let half = bar_half(53.0, REFERENCE_FLOOR, 13.0);

        assert!(half > 3.0, "half-height was {half}");
    }

    #[test]
    fn loud_peak_reaches_max_without_exceeding_it() {
        let half = bar_half(32767.0, REFERENCE_FLOOR, 13.0);

        assert!(half <= 13.0);
        assert!(half > 12.0);
    }
}
