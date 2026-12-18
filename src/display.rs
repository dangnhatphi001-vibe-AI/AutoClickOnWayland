use gtk4::gdk;
use gtk4::prelude::*;

use crate::model::SafetyConfig;

pub const ABS_AXIS_MAX: i32 = 65_535;

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub connector: String,
    pub description: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
}

impl MonitorInfo {
    pub fn short_label(&self) -> String {
        format!("{} ({}×{})", self.connector, self.width, self.height)
    }

    #[allow(dead_code)]
    pub fn display_label(&self) -> String {
        if self.description.is_empty() || self.description == self.connector {
            format!("{} ({}×{})", self.connector, self.width, self.height)
        } else {
            format!(
                "{} — {} ({}×{})",
                self.connector, self.description, self.width, self.height
            )
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesktopLayout {
    pub monitors: Vec<MonitorInfo>,
    pub min_x: i32,
    pub min_y: i32,
    pub total_width: i32,
    pub total_height: i32,
}

impl DesktopLayout {
    pub fn from_monitors(monitors: Vec<MonitorInfo>) -> Self {
        if monitors.is_empty() {
            return Self {
                monitors: vec![MonitorInfo {
                    connector: "DEFAULT".to_string(),
                    description: "Màn hình mặc định".to_string(),
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    scale: 1.0,
                }],
                min_x: 0,
                min_y: 0,
                total_width: 1920,
                total_height: 1080,
            };
        }

        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;

        for m in &monitors {
            min_x = min_x.min(m.x);
            min_y = min_y.min(m.y);
            max_x = max_x.max(m.x + m.width.max(1));
            max_y = max_y.max(m.y + m.height.max(1));
        }

        Self {
            monitors,
            min_x,
            min_y,
            total_width: (max_x - min_x).max(1),
            total_height: (max_y - min_y).max(1),
        }
    }

    pub fn from_gdk_display(display: &gdk::Display) -> Self {
        let model = display.monitors();
        let n = model.n_items();
        let mut monitors = Vec::with_capacity(n as usize);
        for i in 0..n {
            if let Some(obj) = model.item(i) {
                if let Ok(mon) = obj.downcast::<gdk::Monitor>() {
                    let geo = mon.geometry();
                    let connector = mon
                        .connector()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("OUT-{}", i + 1));
                    let description = mon
                        .description()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| connector.clone());
                    let scale = mon.scale();
                    monitors.push(MonitorInfo {
                        connector,
                        description,
                        x: geo.x(),
                        y: geo.y(),
                        width: geo.width().max(1),
                        height: geo.height().max(1),
                        scale: if scale > 0.0 { scale } else { 1.0 },
                    });
                }
            }
        }
        Self::from_monitors(monitors)
    }

    pub fn find_monitor_index(&self, target_connector: Option<&str>) -> usize {
        if let Some(target) = target_connector {
            if let Some(pos) = self.monitors.iter().position(|m| m.connector == target) {
                return pos;
            }
        }
        0
    }

    pub fn monitor_at(&self, index: usize) -> &MonitorInfo {
        self.monitors
            .get(index)
            .unwrap_or_else(|| &self.monitors[0])
    }

    pub fn map_local_to_abs(
        &self,
        mon: &MonitorInfo,
        safety: &SafetyConfig,
        local_x: f64,
        local_y: f64,
    ) -> (i32, i32) {
        let (cx, cy) = clamp_local_point(mon, safety, local_x, local_y);
        let gx = (mon.x - self.min_x) as f64 + cx;
        let gy = (mon.y - self.min_y) as f64 + cy;

        let ax = ((gx + 0.5) / (self.total_width.max(1) as f64) * (ABS_AXIS_MAX as f64))
            .round()
            .clamp(0.0, ABS_AXIS_MAX as f64) as i32;
        let ay = ((gy + 0.5) / (self.total_height.max(1) as f64) * (ABS_AXIS_MAX as f64))
            .round()
            .clamp(0.0, ABS_AXIS_MAX as f64) as i32;
        (ax, ay)
    }
}

pub fn clamp_local_point(
    mon: &MonitorInfo,
    safety: &SafetyConfig,
    x: f64,
    y: f64,
) -> (f64, f64) {
    let mw = mon.width.max(1) as f64;
    let mh = mon.height.max(1) as f64;
    let max_mon_x = (mw - 1.0).max(0.0);
    let max_mon_y = (mh - 1.0).max(0.0);

    let safe_x = if x.is_finite() { x } else { 0.0 };
    let safe_y = if y.is_finite() { y } else { 0.0 };

    if !safety.clamp_enabled {
        return (safe_x.clamp(0.0, max_mon_x), safe_y.clamp(0.0, max_mon_y));
    }

    let rect = safety.clamp_rect.normalized();
    let ix0 = rect.x.clamp(0.0, mw);
    let iy0 = rect.y.clamp(0.0, mh);
    let ix1 = (rect.x + rect.width).clamp(0.0, mw);
    let iy1 = (rect.y + rect.height).clamp(0.0, mh);

    if ix1 > ix0 && iy1 > iy0 {
        let max_rx = (ix1 - 1.0).max(ix0).min(max_mon_x);
        let max_ry = (iy1 - 1.0).max(iy0).min(max_mon_y);
        (safe_x.clamp(ix0, max_rx), safe_y.clamp(iy0, max_ry))
    } else {
        (safe_x.clamp(0.0, max_mon_x), safe_y.clamp(0.0, max_mon_y))
    }
}

pub fn is_local_point_inside_safety(
    mon: &MonitorInfo,
    safety: &SafetyConfig,
    x: f64,
    y: f64,
) -> bool {
    if !safety.clamp_enabled {
        return true;
    }
    let mw = mon.width.max(1) as f64;
    let mh = mon.height.max(1) as f64;
    let rect = safety.clamp_rect.normalized();
    let ix0 = rect.x.clamp(0.0, mw);
    let iy0 = rect.y.clamp(0.0, mh);
    let ix1 = (rect.x + rect.width).clamp(0.0, mw);
    let iy1 = (rect.y + rect.height).clamp(0.0, mh);
    x >= ix0 && x <= ix1 && y >= iy0 && y <= iy1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SafetyRect;

    fn sample_dual_layout() -> DesktopLayout {
        // Matches user machine: DP-2 at (0, 0) 1920x1080 and DP-1 at (1920, 493) 1600x900
        DesktopLayout::from_monitors(vec![
            MonitorInfo {
                connector: "DP-2".into(),
                description: "PHI 19\"".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale: 1.0,
            },
            MonitorInfo {
                connector: "DP-1".into(),
                description: "PHI 23\"".into(),
                x: 1920,
                y: 493,
                width: 1600,
                height: 900,
                scale: 1.0,
            },
        ])
    }

    #[test]
    fn single_monitor_mapping_bounds() {
        let layout = DesktopLayout::from_monitors(vec![MonitorInfo {
            connector: "DP-1".into(),
            description: "Main".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
        }]);
        let safety = SafetyConfig::default();
        let mon = &layout.monitors[0];

        let (ax0, ay0) = layout.map_local_to_abs(mon, &safety, 0.0, 0.0);
        assert!(ax0 >= 0 && ax0 < 50);
        assert!(ay0 >= 0 && ay0 < 70);

        let (ax1, ay1) = layout.map_local_to_abs(mon, &safety, 1919.0, 1079.0);
        assert!(ax1 > 65_450 && ax1 <= ABS_AXIS_MAX);
        assert!(ay1 > 65_450 && ay1 <= ABS_AXIS_MAX);
    }

    #[test]
    fn dual_monitor_offset_layout_maps_accurately() {
        let layout = sample_dual_layout();
        assert_eq!(layout.min_x, 0);
        assert_eq!(layout.min_y, 0);
        assert_eq!(layout.total_width, 3520);
        assert_eq!(layout.total_height, 1393);

        let safety = SafetyConfig::default();
        let dp1 = &layout.monitors[1];
        let (ax, ay) = layout.map_local_to_abs(dp1, &safety, 0.0, 0.0);

        let expected_x = ((1920.5_f64 / 3520.0_f64) * 65535.0_f64).round() as i32;
        let expected_y = ((493.5_f64 / 1393.0_f64) * 65535.0_f64).round() as i32;
        assert_eq!(ax, expected_x);
        assert_eq!(ay, expected_y);
    }

    #[test]
    fn negative_origin_monitor_layout_normalizes_to_non_negative() {
        let layout = DesktopLayout::from_monitors(vec![
            MonitorInfo {
                connector: "LEFT".into(),
                description: "Left".into(),
                x: -1920,
                y: -200,
                width: 1920,
                height: 1080,
                scale: 1.0,
            },
            MonitorInfo {
                connector: "MAIN".into(),
                description: "Main".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                scale: 1.0,
            },
        ]);
        assert_eq!(layout.min_x, -1920);
        assert_eq!(layout.min_y, -200);
        assert_eq!(layout.total_width, 3840);
        assert_eq!(layout.total_height, 1280);

        let safety = SafetyConfig::default();
        let (lx, ly) = layout.map_local_to_abs(&layout.monitors[0], &safety, 0.0, 0.0);
        assert!(lx >= 0 && lx < 30);
        assert!(ly >= 0 && ly < 60);

        let (mx, my) = layout.map_local_to_abs(&layout.monitors[1], &safety, 0.0, 0.0);
        let expected_mx = ((1920.5_f64 / 3840.0_f64) * 65535.0_f64).round() as i32;
        let expected_my = ((200.5_f64 / 1280.0_f64) * 65535.0_f64).round() as i32;
        assert_eq!(mx, expected_mx);
        assert_eq!(my, expected_my);
    }

    #[test]
    fn safety_rect_clamps_points_within_intersection() {
        let mon = MonitorInfo {
            connector: "DP-1".into(),
            description: "Main".into(),
            x: 0,
            y: 0,
            width: 1600,
            height: 900,
            scale: 1.0,
        };
        let safety = SafetyConfig {
            clamp_enabled: true,
            clamp_rect: SafetyRect {
                x: 300.0,
                y: 200.0,
                width: 400.0,
                height: 250.0,
            },
            ..SafetyConfig::default()
        };

        assert_eq!(clamp_local_point(&mon, &safety, 50.0, 50.0), (300.0, 200.0));
        assert_eq!(
            clamp_local_point(&mon, &safety, 1500.0, 800.0),
            (699.0, 449.0)
        );
        assert_eq!(
            clamp_local_point(&mon, &safety, 450.0, 320.0),
            (450.0, 320.0)
        );
    }
}
