use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::input::keycode_to_label;

pub const SCHEMA_VERSION: u32 = 1;

pub const DEFAULT_TOGGLE_KEY_CODE: u16 = evdev::KeyCode::KEY_F6.code();
pub const DEFAULT_EMERGENCY_KEY_CODE: u16 = evdev::KeyCode::KEY_F8.code();

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    #[default]
    Continuous,
    Macro,
    Hybrid,
}

impl RunMode {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Continuous => "Auto Click",
            Self::Macro => "Macro",
            Self::Hybrid => "Kết hợp",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Continuous => "Click liên tục tại con trỏ hiện tại (hoặc theo điểm đã đặt), không cần thêm điểm.",
            Self::Macro => "Chạy tuần tự điểm click & kéo thả; nếu chưa thêm điểm sẽ tự động click tại con trỏ.",
            Self::Hybrid => "Click nền liên tục (tại con trỏ hoặc điểm nền), xen kẽ kéo màn hình định kỳ.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClickTarget {
    #[default]
    Cursor,
    Points,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

impl MouseButton {
    pub fn from_index(idx: u32) -> Self {
        match idx {
            0 => Self::Left,
            1 => Self::Right,
            2 => Self::Middle,
            _ => Self::Left,
        }
    }

    pub fn to_index(self) -> u32 {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Middle => 2,
        }
    }

    pub fn to_evdev_key_code(self) -> evdev::KeyCode {
        match self {
            Self::Left => evdev::KeyCode::BTN_LEFT,
            Self::Right => evdev::KeyCode::BTN_RIGHT,
            Self::Middle => evdev::KeyCode::BTN_MIDDLE,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Left => "Chuột trái",
            Self::Right => "Chuột phải",
            Self::Middle => "Chuột giữa",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Left => "L",
            Self::Right => "R",
            Self::Middle => "M",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HybridRole {
    #[default]
    Background,
    PeriodicMacro,
}

impl HybridRole {
    pub fn from_index(idx: u32) -> Self {
        match idx {
            0 => Self::Background,
            1 => Self::PeriodicMacro,
            _ => Self::Background,
        }
    }

    pub fn to_index(self) -> u32 {
        match self {
            Self::Background => 0,
            Self::PeriodicMacro => 1,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Background => "Click nền liên tục",
            Self::PeriodicMacro => "Bước định kỳ",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClickPoint {
    pub id: u64,
    pub order: u32,
    pub label: String,
    pub x: f64,
    pub y: f64,
    pub button: MouseButton,
    pub interval_ms: u64,
    pub jitter_ms: u64,
    pub click_count: u32,
    pub delay_after_ms: u64,
    pub enabled: bool,
    pub hybrid_role: HybridRole,
}

impl Default for ClickPoint {
    fn default() -> Self {
        Self {
            id: 1,
            order: 1,
            label: "Điểm #1".to_string(),
            x: 500.0,
            y: 400.0,
            button: MouseButton::Left,
            interval_ms: 100,
            jitter_ms: 15,
            click_count: 1,
            delay_after_ms: 50,
            enabled: true,
            hybrid_role: HybridRole::Background,
        }
    }
}

impl ClickPoint {
    pub fn new(id: u64, order: u32, x: f64, y: f64, is_first: bool) -> Self {
        Self {
            id,
            order,
            label: format!("Điểm #{order}"),
            x,
            y,
            button: MouseButton::Left,
            interval_ms: 100,
            jitter_ms: 15,
            click_count: if is_first { 0 } else { 1 },
            delay_after_ms: 50,
            enabled: true,
            hybrid_role: HybridRole::Background,
        }
    }

    pub fn sanitize(&mut self) {
        self.interval_ms = self.interval_ms.clamp(1, 60_000);
        self.jitter_ms = self.jitter_ms.min(5_000);
        self.delay_after_ms = self.delay_after_ms.min(60_000);
        if self.order == 0 {
            self.order = 1;
        }
        if !self.x.is_finite() {
            self.x = 0.0;
        }
        if !self.y.is_finite() {
            self.y = 0.0;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DragAction {
    pub id: u64,
    pub order: u32,
    pub label: String,
    pub start_x: f64,
    pub start_y: f64,
    pub end_x: f64,
    pub end_y: f64,
    pub button: MouseButton,
    pub duration_ms: u64,
    pub steps: u32,
    pub delay_after_ms: u64,
    pub hybrid_every_secs: f64,
    pub enabled: bool,
}

impl Default for DragAction {
    fn default() -> Self {
        Self {
            id: 2,
            order: 2,
            label: "Kéo #2".to_string(),
            start_x: 420.0,
            start_y: 400.0,
            end_x: 720.0,
            end_y: 400.0,
            button: MouseButton::Left,
            duration_ms: 300,
            steps: 24,
            delay_after_ms: 120,
            hybrid_every_secs: 15.0,
            enabled: true,
        }
    }
}

impl DragAction {
    pub fn new(id: u64, order: u32, start_x: f64, start_y: f64, end_x: f64, end_y: f64) -> Self {
        Self {
            id,
            order,
            label: format!("Kéo #{order}"),
            start_x,
            start_y,
            end_x,
            end_y,
            button: MouseButton::Left,
            duration_ms: 300,
            steps: 24,
            delay_after_ms: 120,
            hybrid_every_secs: 15.0,
            enabled: true,
        }
    }

    pub fn sanitize(&mut self) {
        self.duration_ms = self.duration_ms.clamp(30, 10_000);
        self.steps = self.steps.clamp(4, 200);
        self.delay_after_ms = self.delay_after_ms.min(60_000);
        if !self.hybrid_every_secs.is_finite() || self.hybrid_every_secs < 0.0 {
            self.hybrid_every_secs = 0.0;
        } else {
            self.hybrid_every_secs = self.hybrid_every_secs.min(86_400.0);
        }
        if self.order == 0 {
            self.order = 1;
        }
        if !self.start_x.is_finite() {
            self.start_x = 0.0;
        }
        if !self.start_y.is_finite() {
            self.start_y = 0.0;
        }
        if !self.end_x.is_finite() {
            self.end_x = 0.0;
        }
        if !self.end_y.is_finite() {
            self.end_y = 0.0;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModifierState {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyBinding {
    pub key_code: u16,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

impl Default for HotkeyBinding {
    fn default() -> Self {
        Self {
            key_code: DEFAULT_TOGGLE_KEY_CODE,
            ctrl: false,
            alt: false,
            shift: false,
            super_key: false,
        }
    }
}

impl HotkeyBinding {
    pub fn default_toggle() -> Self {
        Self {
            key_code: DEFAULT_TOGGLE_KEY_CODE,
            ..Self::default()
        }
    }

    pub fn default_emergency_stop() -> Self {
        Self {
            key_code: DEFAULT_EMERGENCY_KEY_CODE,
            ctrl: false,
            alt: false,
            shift: false,
            super_key: false,
        }
    }

    pub fn display_name(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.super_key {
            parts.push("Super".to_string());
        }
        parts.push(keycode_to_label(self.key_code));
        parts.join("+")
    }

    pub fn matches(&self, code: u16, mods: ModifierState) -> bool {
        self.key_code == code
            && self.ctrl == mods.ctrl
            && self.alt == mods.alt
            && self.shift == mods.shift
            && self.super_key == mods.super_key
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for SafetyRect {
    fn default() -> Self {
        Self {
            x: 120.0,
            y: 120.0,
            width: 800.0,
            height: 600.0,
        }
    }
}

impl SafetyRect {
    pub fn normalized(&self) -> Self {
        let x = if self.x.is_finite() { self.x } else { 0.0 };
        let y = if self.y.is_finite() { self.y } else { 0.0 };
        let w = if self.width.is_finite() { self.width } else { 0.0 };
        let h = if self.height.is_finite() { self.height } else { 0.0 };

        let (nx, nw) = if w < 0.0 { (x + w, -w) } else { (x, w) };
        let (ny, nh) = if h < 0.0 { (y + h, -h) } else { (y, h) };
        Self {
            x: nx,
            y: ny,
            width: nw.max(1.0),
            height: nh.max(1.0),
        }
    }

    #[cfg(test)]
    pub fn clamp_point(&self, px: f64, py: f64) -> (f64, f64) {
        let norm = self.normalized();
        let max_x = norm.x + (norm.width - 1.0).max(0.0);
        let max_y = norm.y + (norm.height - 1.0).max(0.0);
        (px.clamp(norm.x, max_x), py.clamp(norm.y, max_y))
    }

    pub fn contains_point(&self, px: f64, py: f64) -> bool {
        let norm = self.normalized();
        px >= norm.x
            && px <= norm.x + norm.width
            && py >= norm.y
            && py <= norm.y + norm.height
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyConfig {
    pub clamp_enabled: bool,
    pub clamp_rect: SafetyRect,
    pub emergency_stop_hotkey: HotkeyBinding,
    pub stop_on_real_mouse_move: bool,
    pub mouse_move_threshold: f64,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            clamp_enabled: false,
            clamp_rect: SafetyRect::default(),
            emergency_stop_hotkey: HotkeyBinding::default_emergency_stop(),
            stop_on_real_mouse_move: true,
            mouse_move_threshold: 120.0,
        }
    }
}

impl SafetyConfig {
    pub fn sanitize(&mut self) {
        self.clamp_rect = self.clamp_rect.normalized();
        if !self.mouse_move_threshold.is_finite() {
            self.mouse_move_threshold = 120.0;
        }
        self.mouse_move_threshold = self.mouse_move_threshold.clamp(30.0, 600.0);
    }
}

#[derive(Debug, Clone)]
pub enum ActionItem {
    Click(ClickPoint),
    Drag(DragAction),
}

impl ActionItem {
    pub fn order(&self) -> u32 {
        match self {
            Self::Click(c) => c.order,
            Self::Drag(d) => d.order,
        }
    }

    pub fn id(&self) -> u64 {
        match self {
            Self::Click(c) => c.id,
            Self::Drag(d) => d.id,
        }
    }

    pub fn enabled(&self) -> bool {
        match self {
            Self::Click(c) => c.enabled,
            Self::Drag(d) => d.enabled,
        }
    }

    #[cfg(test)]
    pub fn label(&self) -> &str {
        match self {
            Self::Click(c) => &c.label,
            Self::Drag(d) => &d.label,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub schema_version: u32,
    pub name: String,
    pub mode: RunMode,
    pub click_target: ClickTarget,
    pub quick_button: MouseButton,
    pub quick_interval_ms: u64,
    pub infinite_run: bool,
    pub repeat_count: u32,
    pub target_monitor: Option<String>,
    pub toggle_hotkey: HotkeyBinding,
    pub global_jitter_percent: u8,
    pub click_hold_ms: u64,
    pub macro_repeat_count: u32,
    pub macro_loop_delay_ms: u64,
    pub hybrid_macro_interval_secs: f64,
    pub hybrid_macro_jitter_secs: f64,
    pub click_points: Vec<ClickPoint>,
    pub drag_actions: Vec<DragAction>,
    pub safety: SafetyConfig,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name: "Mặc định".to_string(),
            mode: RunMode::Continuous,
            click_target: ClickTarget::Cursor,
            quick_button: MouseButton::Left,
            quick_interval_ms: 100,
            infinite_run: true,
            repeat_count: 100,
            target_monitor: None,
            toggle_hotkey: HotkeyBinding::default_toggle(),
            global_jitter_percent: 12,
            click_hold_ms: 12,
            macro_repeat_count: 0,
            macro_loop_delay_ms: 250,
            hybrid_macro_interval_secs: 15.0,
            hybrid_macro_jitter_secs: 2.0,
            click_points: Vec::new(),
            drag_actions: Vec::new(),
            safety: SafetyConfig::default(),
        }
    }
}

impl Profile {
    pub fn sanitize(&mut self) {
        if self.schema_version == 0 {
            self.schema_version = SCHEMA_VERSION;
        }
        if self.name.trim().is_empty() {
            self.name = "Không tên".to_string();
        }
        self.quick_interval_ms = self.quick_interval_ms.clamp(1, 60_000);
        self.repeat_count = self.repeat_count.clamp(1, 1_000_000);
        self.global_jitter_percent = self.global_jitter_percent.min(50);
        self.click_hold_ms = self.click_hold_ms.clamp(1, 2_000);
        self.macro_loop_delay_ms = self.macro_loop_delay_ms.min(60_000);
        self.macro_repeat_count = if self.infinite_run {
            0
        } else {
            self.repeat_count
        };
        if !self.hybrid_macro_interval_secs.is_finite() || self.hybrid_macro_interval_secs < 0.5 {
            self.hybrid_macro_interval_secs = 0.5;
        } else {
            self.hybrid_macro_interval_secs = self.hybrid_macro_interval_secs.min(86_400.0);
        }
        if !self.hybrid_macro_jitter_secs.is_finite() || self.hybrid_macro_jitter_secs < 0.0 {
            self.hybrid_macro_jitter_secs = 0.0;
        } else {
            self.hybrid_macro_jitter_secs = self.hybrid_macro_jitter_secs.min(3_600.0);
        }
        for cp in &mut self.click_points {
            cp.sanitize();
        }
        for da in &mut self.drag_actions {
            da.sanitize();
        }
        self.safety.sanitize();
    }

    pub fn next_id(&self) -> u64 {
        let max_click = self.click_points.iter().map(|c| c.id).max().unwrap_or(0);
        let max_drag = self.drag_actions.iter().map(|d| d.id).max().unwrap_or(0);
        max_click.max(max_drag) + 1
    }

    pub fn next_order(&self) -> u32 {
        let max_click = self.click_points.iter().map(|c| c.order).max().unwrap_or(0);
        let max_drag = self.drag_actions.iter().map(|d| d.order).max().unwrap_or(0);
        max_click.max(max_drag) + 1
    }

    pub fn ordered_actions(&self) -> Vec<ActionItem> {
        let mut items: Vec<ActionItem> =
            Vec::with_capacity(self.click_points.len() + self.drag_actions.len());
        for c in &self.click_points {
            items.push(ActionItem::Click(c.clone()));
        }
        for d in &self.drag_actions {
            items.push(ActionItem::Drag(d.clone()));
        }
        items.sort_by_key(|a| (a.order(), a.id()));
        items
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json_str(s: &str) -> Result<Self, String> {
        let raw_val: serde_json::Value =
            serde_json::from_str(s).map_err(|e| format!("JSON không hợp lệ: {e}"))?;
        let has_infinite_key = raw_val
            .as_object()
            .is_some_and(|obj| obj.contains_key("infinite_run"));

        let mut profile: Profile =
            serde_json::from_value(raw_val).map_err(|e| format!("JSON không hợp lệ: {e}"))?;
        if profile.schema_version > SCHEMA_VERSION {
            return Err(format!(
                "Phiên bản cấu hình {} không được hỗ trợ (tối đa {})",
                profile.schema_version, SCHEMA_VERSION
            ));
        }
        if !has_infinite_key && profile.mode == RunMode::Macro && profile.macro_repeat_count > 0 {
            profile.infinite_run = false;
            profile.repeat_count = profile.macro_repeat_count;
        }
        profile.sanitize();
        Ok(profile)
    }
}

pub fn compute_jittered_ms(
    base_ms: u64,
    point_jitter_ms: u64,
    global_jitter_pct: u8,
    rng: &mut impl Rng,
) -> u64 {
    let min_floor = base_ms.clamp(1, 5) as i64;
    let base = base_ms.max(1) as i64;
    let pct_delta = ((base as f64) * (global_jitter_pct.min(50) as f64) / 100.0).round() as i64;
    let max_delta = (point_jitter_ms as i64).max(pct_delta);
    if max_delta <= 0 {
        return base.max(min_floor) as u64;
    }
    let offset = rng.random_range(-max_delta..=max_delta);
    (base + offset).max(min_floor) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;

    #[test]
    fn profile_roundtrip_json_preserves_fields() {
        let mut p = Profile::default();
        p.name = "Farm Quái".to_string();
        p.mode = RunMode::Hybrid;
        p.target_monitor = Some("DP-2".to_string());
        p.click_points.push(ClickPoint::new(1, 1, 320.5, 480.25, true));
        p.drag_actions
            .push(DragAction::new(2, 2, 100.0, 200.0, 500.0, 220.0));
        p.safety.clamp_enabled = true;
        p.safety.clamp_rect = SafetyRect {
            x: 200.0,
            y: 200.0,
            width: -100.0,
            height: 300.0,
        };

        let json = p.to_json_pretty().expect("serialize");
        let loaded = Profile::from_json_str(&json).expect("deserialize");

        assert_eq!(loaded.name, "Farm Quái");
        assert_eq!(loaded.mode, RunMode::Hybrid);
        assert_eq!(loaded.target_monitor.as_deref(), Some("DP-2"));
        assert_eq!(loaded.click_points.len(), 1);
        assert_eq!(loaded.drag_actions.len(), 1);
        assert_eq!(loaded.safety.clamp_rect.x, 100.0);
        assert_eq!(loaded.safety.clamp_rect.width, 100.0);
    }

    #[test]
    fn ordered_actions_sorts_by_order_then_id() {
        let mut p = Profile::default();
        let mut c1 = ClickPoint::new(5, 3, 10.0, 10.0, false);
        c1.label = "Third".into();
        let mut c2 = ClickPoint::new(2, 1, 20.0, 20.0, true);
        c2.label = "First".into();
        let mut d1 = DragAction::new(4, 2, 0.0, 0.0, 50.0, 50.0);
        d1.label = "Second".into();
        let mut c3 = ClickPoint::new(1, 2, 30.0, 30.0, false);
        c3.label = "TieOrderSmallerId".into();

        p.click_points = vec![c1, c2, c3];
        p.drag_actions = vec![d1];

        let ordered = p.ordered_actions();
        let labels: Vec<&str> = ordered.iter().map(|a| a.label()).collect();
        assert_eq!(labels, vec!["First", "TieOrderSmallerId", "Second", "Third"]);
    }

    #[test]
    fn safety_rect_normalizes_and_clamps() {
        let rect = SafetyRect {
            x: 500.0,
            y: 400.0,
            width: -200.0,
            height: -100.0,
        };
        let norm = rect.normalized();
        assert_eq!(norm.x, 300.0);
        assert_eq!(norm.y, 300.0);
        assert_eq!(norm.width, 200.0);
        assert_eq!(norm.height, 100.0);

        assert_eq!(norm.clamp_point(100.0, 350.0), (300.0, 350.0));
        assert_eq!(norm.clamp_point(600.0, 500.0), (499.0, 399.0));
        assert!(norm.contains_point(350.0, 350.0));
        assert!(!norm.contains_point(299.0, 350.0));
    }

    #[test]
    fn jitter_calculation_stays_within_bounds() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        for _ in 0..200 {
            let v = compute_jittered_ms(100, 15, 20, &mut rng);
            assert!((80..=120).contains(&v), "got {v}");
            let floor_v = compute_jittered_ms(8, 20, 0, &mut rng);
            assert!(floor_v >= 5);
        }
    }

    #[test]
    fn hotkey_matching_and_display_works() {
        let binding = HotkeyBinding {
            key_code: evdev::KeyCode::KEY_F6.code(),
            ctrl: true,
            alt: false,
            shift: true,
            super_key: false,
        };
        assert_eq!(binding.display_name(), "Ctrl+Shift+F6");
        assert!(binding.matches(
            evdev::KeyCode::KEY_F6.code(),
            ModifierState {
                ctrl: true,
                alt: false,
                shift: true,
                super_key: false,
            }
        ));
        assert!(!binding.matches(
            evdev::KeyCode::KEY_F6.code(),
            ModifierState::default()
        ));
    }

    #[test]
    fn default_profile_uses_cursor_target_and_infinite_run() {
        let p = Profile::default();
        assert_eq!(p.click_target, ClickTarget::Cursor);
        assert_eq!(p.quick_button, MouseButton::Left);
        assert_eq!(p.quick_interval_ms, 100);
        assert!(p.infinite_run);
        assert_eq!(p.repeat_count, 100);
    }

    #[test]
    fn legacy_json_without_new_fields_defaults_to_cursor_and_infinite() {
        let legacy = r#"{
            "schema_version": 1,
            "name": "Mặc định",
            "mode": "continuous",
            "global_jitter_percent": 0,
            "click_hold_ms": 2,
            "macro_repeat_count": 0,
            "click_points": [],
            "drag_actions": []
        }"#;
        let loaded = Profile::from_json_str(legacy).expect("load legacy continuous json");
        assert_eq!(loaded.click_target, ClickTarget::Cursor);
        assert!(loaded.infinite_run);
        assert_eq!(loaded.quick_button, MouseButton::Left);
        assert_eq!(loaded.quick_interval_ms, 100);
        assert_eq!(loaded.click_hold_ms, 2);
    }

    #[test]
    fn legacy_macro_json_with_finite_repeat_preserves_finite_mode() {
        let legacy = r#"{
            "schema_version": 1,
            "name": "Legacy Macro",
            "mode": "macro",
            "macro_repeat_count": 7,
            "click_points": [],
            "drag_actions": []
        }"#;
        let loaded = Profile::from_json_str(legacy).expect("load legacy macro json");
        assert!(!loaded.infinite_run);
        assert_eq!(loaded.repeat_count, 7);
        assert_eq!(loaded.macro_repeat_count, 7);
    }

    #[test]
    fn fast_interval_down_to_1ms_is_preserved_by_jitter_and_sanitize() {
        let mut p = Profile::default();
        p.quick_interval_ms = 0;
        p.click_hold_ms = 0;
        p.repeat_count = 0;
        p.sanitize();
        assert_eq!(p.quick_interval_ms, 1);
        assert_eq!(p.click_hold_ms, 1);
        assert_eq!(p.repeat_count, 1);

        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        assert_eq!(compute_jittered_ms(1, 0, 0, &mut rng), 1);
        assert_eq!(compute_jittered_ms(2, 0, 0, &mut rng), 2);
    }
}
