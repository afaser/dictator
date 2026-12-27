const PANEL_BOTTOM_GAP: f64 = 32.0;
const HISTORY_EDGE_MARGIN: f64 = 12.0;
const WINDOW_GAP: f64 = 16.0;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct OutputGeometry {
    width: f64,
    height: f64,
    scale: f64,
}

impl OutputGeometry {
    pub(super) fn new(width: u32, height: u32, scale: f64) -> Option<Self> {
        let geometry = Self {
            width: f64::from(width),
            height: f64::from(height),
            scale,
        };
        let valid = geometry.width.is_finite()
            && geometry.height.is_finite()
            && geometry.width > 0.0
            && geometry.height > 0.0
            && geometry.scale.is_finite()
            && geometry.scale > 0.0;
        valid.then_some(geometry)
    }

    fn centered_x(self, width: f64) -> f64 {
        if width >= self.width {
            0.0
        } else {
            (self.width - width) / 2.0
        }
    }

    fn bottom_y(self, height: f64, gap: f64) -> f64 {
        (self.height - height - gap).max(0.0)
    }

    fn rounds_to(self, current: f64, target: f64) -> bool {
        (current * self.scale).round() == (target * self.scale).round()
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct WindowGeometry {
    id: u64,
    workspace_id: u64,
    output_name: String,
    output: OutputGeometry,
    position: (f64, f64),
    size: (f64, f64),
}

impl WindowGeometry {
    pub(super) fn new(
        id: u64,
        workspace_id: u64,
        output_name: String,
        output: OutputGeometry,
        position: (f64, f64),
        size: (f64, f64),
    ) -> Option<Self> {
        let position_valid = position.0.is_finite() && position.1.is_finite();
        let size_valid = size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0;
        (position_valid && size_valid).then_some(Self {
            id,
            workspace_id,
            output_name,
            output,
            position,
            size,
        })
    }

    pub(super) fn id(&self) -> u64 {
        self.id
    }

    pub(super) fn panel_target(&self) -> (f64, f64) {
        (
            self.output.centered_x(self.size.0),
            self.output.bottom_y(self.size.1, PANEL_BOTTOM_GAP),
        )
    }

    pub(super) fn history_target(&self, panel: Option<&Self>) -> (f64, f64) {
        let x = match panel {
            Some(panel) if panel.output_name == self.output_name => {
                let (panel_x, _) = panel.panel_target();
                (panel_x + panel.size.0 + WINDOW_GAP).max(0.0)
            }
            _ => (self.output.width - HISTORY_EDGE_MARGIN - self.size.0).max(0.0),
        };
        let y = self.output.bottom_y(self.size.1, HISTORY_EDGE_MARGIN);
        (x, y)
    }

    pub(super) fn movement_to(&self, target: (f64, f64)) -> Option<(f64, f64)> {
        let dx = self.axis_delta(self.position.0, target.0);
        let dy = self.axis_delta(self.position.1, target.1);
        (dx != 0.0 || dy != 0.0).then_some((dx, dy))
    }

    pub(super) fn attempt_key(&self, target: (f64, f64)) -> AttemptKey {
        AttemptKey {
            window: self.clone(),
            target,
        }
    }

    fn axis_delta(&self, current: f64, target: f64) -> f64 {
        if self.output.rounds_to(current, target) {
            0.0
        } else {
            target - current
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct AttemptKey {
    window: WindowGeometry,
    target: (f64, f64),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(width: u32, height: u32, scale: f64) -> OutputGeometry {
        OutputGeometry::new(width, height, scale).unwrap()
    }

    fn window(
        id: u64,
        output_name: &str,
        output: OutputGeometry,
        position: (f64, f64),
        size: (f64, f64),
    ) -> WindowGeometry {
        WindowGeometry::new(id, 1, output_name.to_string(), output, position, size).unwrap()
    }

    #[test]
    fn panel_is_centered_and_keeps_bottom_gap() {
        let panel = window(
            1,
            "DP-1",
            output(2560, 1440, 1.0),
            (0.0, 0.0),
            (364.0, 196.0),
        );

        assert_eq!(panel.panel_target(), (1098.0, 1212.0));
    }

    #[test]
    fn panel_uses_its_output_height_after_monitor_change() {
        let panel = window(
            1,
            "HDMI-A-1",
            output(1920, 1080, 1.0),
            (100.0, 500.0),
            (248.0, 52.0),
        );

        assert_eq!(panel.panel_target(), (836.0, 996.0));
    }

    #[test]
    fn short_output_prefers_visibility_over_bottom_gap() {
        let panel = window(
            1,
            "DP-1",
            output(1280, 200, 1.0),
            (0.0, 500.0),
            (248.0, 190.0),
        );

        assert_eq!(panel.panel_target(), (516.0, 0.0));
    }

    #[test]
    fn panel_taller_than_output_keeps_top_edge_reachable() {
        let panel = window(1, "DP-1", output(800, 40, 1.0), (0.0, 200.0), (248.0, 52.0));

        assert_eq!(panel.panel_target(), (276.0, 0.0));
    }

    #[test]
    fn movement_skips_position_that_already_rounds_to_target() {
        let panel = window(
            1,
            "DP-1",
            output(2560, 1440, 1.5),
            (1156.2, 1212.2),
            (248.0, 196.0),
        );

        assert_eq!(panel.movement_to((1156.0, 1212.0)), None);
    }

    #[test]
    fn movement_uses_measured_delta_at_fractional_scale() {
        let panel = window(
            1,
            "DP-1",
            output(2560, 1440, 1.25),
            (600.0, 1000.0),
            (248.0, 187.0),
        );

        let movement = panel.movement_to((1156.0, 1221.0));

        assert_eq!(movement, Some((556.0, 221.0)));
    }

    #[test]
    fn history_moves_next_to_panel_on_same_output() {
        let output = output(2560, 1440, 1.0);
        let panel = window(1, "DP-1", output, (0.0, 0.0), (364.0, 196.0));
        let history = window(2, "DP-1", output, (0.0, 0.0), (484.0, 320.0));

        assert_eq!(history.history_target(Some(&panel)), (1478.0, 1108.0));
    }

    #[test]
    fn history_stays_at_right_edge_on_other_output() {
        let panel = window(
            1,
            "DP-1",
            output(2560, 1440, 1.0),
            (0.0, 0.0),
            (364.0, 196.0),
        );
        let history = window(
            2,
            "HDMI-A-1",
            output(1920, 1080, 1.0),
            (0.0, 0.0),
            (484.0, 320.0),
        );

        assert_eq!(history.history_target(Some(&panel)), (1424.0, 748.0));
    }

    #[test]
    fn attempt_key_changes_when_measured_geometry_changes() {
        let output = output(2560, 1440, 1.0);
        let first = window(1, "DP-1", output, (0.0, 0.0), (248.0, 52.0));
        let second = window(1, "DP-1", output, (0.0, 0.0), (248.0, 196.0));

        assert!(
            first.attempt_key(first.panel_target()) != second.attempt_key(second.panel_target())
        );
    }
}
