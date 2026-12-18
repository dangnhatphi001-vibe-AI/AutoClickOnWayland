use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use adw::prelude::*;
use gtk4::graphene::Point;
use gtk4::{gdk, gio, glib};

use crate::display::DesktopLayout;
use crate::engine::{EngineEvent, EngineHandle};
use crate::input::evdev_monitor::{
    probe_environment, CaptureTarget, EvdevEvent, EvdevMonitorHandle, MonitorConfig, StopReason,
};
use crate::model::{
    ClickPoint, ClickTarget, DragAction, HybridRole, MouseButton, Profile, RunMode,
};
use crate::storage::{
    delete_profile_file, list_saved_profiles, load_app_state, load_profile_from_path,
    profiles_dir, save_app_state, save_profile_to_dir, save_profile_to_path, SavedProfileEntry,
};
use crate::tray::{TrayCommand, TrayController, TraySnapshot, TrayStatus};
use crate::ui::overlay_editor::OverlayEditorWindow;
use crate::ui::point_popover::{
    show_click_point_popover, show_drag_action_popover, PopoverMutation,
};

const SPEED_PRESETS_MS: &[(&str, u64)] = &[
    ("10ms", 10),
    ("50ms", 50),
    ("100ms", 100),
    ("250ms", 250),
    ("500ms", 500),
    ("1s", 1000),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunVisualState {
    Idle,
    Running,
    EmergencyStopped,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartTrigger {
    Hotkey,
    UiButton,
    TrayMenu,
}

fn format_interval_subtitle(interval_ms: u64) -> String {
    format!(
        "Tốc độ: {} • số càng nhỏ click càng nhanh (tối thiểu 1ms)",
        format_cps_badge(interval_ms)
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActionRowTag {
    Click(u64),
    Drag(u64),
}

#[derive(Clone)]
struct ActionRowEntry {
    tag: ActionRowTag,
    row: adw::ActionRow,
}

fn format_cps_badge(interval_ms: u64) -> String {
    let cps = 1000.0 / (interval_ms.max(1) as f64);
    if cps >= 100.0 {
        format!("{cps:.0} CPS")
    } else if cps >= 10.0 {
        format!("{cps:.1} CPS")
    } else {
        format!("{cps:.2} CPS")
    }
}

#[derive(Clone)]
pub struct MainWindowController {
    app: adw::Application,
    window: adw::ApplicationWindow,
    hold_guard: Rc<RefCell<Option<gio::ApplicationHoldGuard>>>,
    toast_overlay: adw::ToastOverlay,
    banner: adw::Banner,

    // Sticky bottom action dock
    action_dock: gtk4::Box,
    status_pill: gtk4::Label,
    mode_meta_pill: gtk4::Label,
    stats_label: gtk4::Label,
    toggle_btn: gtk4::Button,

    // Tab 1: Main controls
    mode_btn_continuous: gtk4::ToggleButton,
    mode_btn_macro: gtk4::ToggleButton,
    mode_btn_hybrid: gtk4::ToggleButton,
    mode_desc_label: gtk4::Label,

    target_row: adw::ActionRow,
    target_btn_cursor: gtk4::ToggleButton,
    target_btn_points: gtk4::ToggleButton,

    quick_button_row: adw::ActionRow,
    mouse_btn_left: gtk4::ToggleButton,
    mouse_btn_right: gtk4::ToggleButton,
    mouse_btn_middle: gtk4::ToggleButton,

    quick_interval_row: adw::SpinRow,
    presets_row: adw::PreferencesRow,
    preset_buttons: Vec<(u64, gtk4::Button)>,

    infinite_switch: adw::SwitchRow,
    repeat_count_row: adw::SpinRow,

    macro_delay_row: adw::SpinRow,
    hybrid_interval_row: adw::SpinRow,
    hybrid_jitter_row: adw::SpinRow,

    jitter_pct_row: adw::SpinRow,
    hold_ms_row: adw::SpinRow,

    actions_group: adw::PreferencesGroup,
    edit_overlay_btn: gtk4::Button,
    action_rows: Rc<RefCell<Vec<ActionRowEntry>>>,
    inline_popover: Rc<RefCell<Option<gtk4::Popover>>>,

    // Tab 2: Hotkeys, Background & Safety
    toggle_key_badge: gtk4::Label,
    toggle_bind_btn: gtk4::Button,
    emergency_key_badge: gtk4::Label,
    emergency_bind_btn: gtk4::Button,

    bg_close_switch: adw::SwitchRow,
    auto_hide_switch: adw::SwitchRow,
    monitor_row: adw::ComboRow,

    mouse_stop_switch: adw::SwitchRow,
    mouse_threshold_row: adw::SpinRow,
    clamp_switch: adw::SwitchRow,
    clamp_region_row: adw::ActionRow,

    // Tab 3: Profiles
    profile_dropdown: gtk4::DropDown,
    name_row: adw::EntryRow,
    save_btn: gtk4::Button,
    delete_profile_btn: gtk4::Button,
    ephemeral_switch: adw::SwitchRow,

    overlay_editor: OverlayEditorWindow,
    tray: Rc<RefCell<Option<TrayController>>>,

    profile: Rc<RefCell<Profile>>,
    current_profile_path: Rc<RefCell<Option<PathBuf>>>,
    saved_entries: Rc<RefCell<Vec<SavedProfileEntry>>>,
    ephemeral_mode: Rc<Cell<bool>>,
    run_in_background: Rc<Cell<bool>>,
    auto_hide_on_start: Rc<Cell<bool>>,
    notified_background_once: Rc<Cell<bool>>,
    quitting: Rc<Cell<bool>>,
    last_stats_text: Rc<RefCell<String>>,

    layout: Rc<RefCell<DesktopLayout>>,
    selected_monitor_idx: Rc<Cell<usize>>,
    overlay_open_point_count: Rc<Cell<usize>>,
    syncing_ui: Rc<Cell<bool>>,
    capture_target: Rc<Cell<Option<CaptureTarget>>>,
    visual_state: Rc<Cell<RunVisualState>>,

    is_running: Arc<AtomicBool>,
    mouse_stop_armed: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    stop_wake: Arc<(Mutex<bool>, Condvar)>,
    monitor_config: Arc<Mutex<MonitorConfig>>,
    engine: Rc<RefCell<Option<EngineHandle>>>,
    evdev_monitor: Rc<RefCell<Option<EvdevMonitorHandle>>>,
}

impl MainWindowController {
    pub fn build(app: &adw::Application) -> Self {
        let mut app_state = load_app_state();
        let saved_list = list_saved_profiles();

        let mut initial_profile = Profile::default();
        let mut initial_path: Option<PathBuf> = None;

        if !app_state.ephemeral_mode {
            if let Some(ref last_file) = app_state.last_profile_file {
                if let Some(entry) = saved_list.iter().find(|e| &e.file_name == last_file) {
                    if let Ok(loaded) = load_profile_from_path(&entry.path) {
                        initial_profile = loaded;
                        initial_path = Some(entry.path.clone());
                    }
                }
            }
        }
        initial_profile.sanitize();

        let initial_layout = gdk::Display::default()
            .map(|d| DesktopLayout::from_gdk_display(&d))
            .unwrap_or_else(|| DesktopLayout::from_monitors(Vec::new()));
        let initial_mon_idx =
            initial_layout.find_monitor_index(initial_profile.target_monitor.as_deref());

        let is_running = Arc::new(AtomicBool::new(false));
        let mouse_stop_armed = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_wake = Arc::new((Mutex::new(false), Condvar::new()));
        let monitor_config = Arc::new(Mutex::new(MonitorConfig {
            toggle_hotkey: initial_profile.toggle_hotkey.clone(),
            emergency_hotkey: initial_profile.safety.emergency_stop_hotkey.clone(),
            stop_on_real_mouse_move: initial_profile.safety.stop_on_real_mouse_move,
            mouse_move_threshold: initial_profile.safety.mouse_move_threshold,
            capture_target: None,
        }));

        let (evdev_tx, evdev_rx) = async_channel::unbounded::<EvdevEvent>();
        let (engine_tx, engine_rx) = async_channel::unbounded::<EngineEvent>();

        let evdev_handle = EvdevMonitorHandle::spawn(
            Arc::clone(&monitor_config),
            Arc::clone(&is_running),
            Arc::clone(&mouse_stop_armed),
            Arc::clone(&stop_flag),
            Arc::clone(&stop_wake),
            evdev_tx,
        );
        let engine_handle = EngineHandle::spawn(
            Arc::clone(&is_running),
            Arc::clone(&mouse_stop_armed),
            Arc::clone(&stop_flag),
            Arc::clone(&stop_wake),
            engine_tx,
        );

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("AutoClickOnWayland")
            .default_width(560)
            .default_height(720)
            .width_request(420)
            .build();

        let hold_guard = Rc::new(RefCell::new(Some(app.hold())));

        let toast_overlay = adw::ToastOverlay::new();
        let toolbar_view = adw::ToolbarView::new();

        // ViewStack + HeaderBar with responsive 3-tab ViewSwitcher (Wide -> Narrow below 520px)
        let view_stack = adw::ViewStack::new();
        let view_switcher = adw::ViewSwitcher::new();
        view_switcher.set_stack(Some(&view_stack));
        view_switcher.set_policy(adw::ViewSwitcherPolicy::Wide);

        let narrow_bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            540.0,
            adw::LengthUnit::Px,
        ));
        narrow_bp.add_setter(
            &view_switcher,
            "policy",
            Some(&adw::ViewSwitcherPolicy::Narrow.to_value()),
        );
        window.add_breakpoint(narrow_bp);

        let header_bar = adw::HeaderBar::new();
        header_bar.set_title_widget(Some(&view_switcher));

        let hide_header_btn = gtk4::Button::from_icon_name("go-bottom-symbolic");
        hide_header_btn.set_tooltip_text(Some("Ẩn xuống khay nền (phím tắt vẫn hoạt động)"));
        header_bar.pack_start(&hide_header_btn);

        let menu = gio::Menu::new();
        menu.append(Some("Lưu cấu hình hiện tại"), Some("win.save-profile"));
        menu.append(Some("Mở màn hình chỉnh điểm"), Some("win.open-overlay"));
        menu.append(Some("Ẩn xuống khay nền"), Some("win.hide-background"));
        let quit_section = gio::Menu::new();
        quit_section.append(Some("Thoát hoàn toàn"), Some("app.quit"));
        menu.append_section(None, &quit_section);

        let menu_btn = gtk4::MenuButton::new();
        menu_btn.set_icon_name("open-menu-symbolic");
        menu_btn.set_tooltip_text(Some("Tùy chọn ứng dụng"));
        menu_btn.set_menu_model(Some(&menu));
        header_bar.pack_end(&menu_btn);

        toolbar_view.add_top_bar(&header_bar);

        // Banner
        let banner = adw::Banner::new("");
        banner.set_button_label(Some("Đóng"));
        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        content_box.append(&banner);

        let probe = probe_environment(false);
        if let Some(warn) = probe.permission_warning() {
            banner.set_title(&warn);
            banner.set_revealed(true);
        }

        // ============================================================
        // TAB 1: CHÍNH (Mode + Quick Auto Click + Optional Points)
        // ============================================================
        let main_page = adw::PreferencesPage::new();

        // 1A. Mode selector group (segmented bar — never truncated)
        let mode_group = adw::PreferencesGroup::new();
        mode_group.set_title("Chế độ hoạt động");

        let mode_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        mode_card.set_margin_top(6);
        mode_card.set_margin_bottom(6);
        mode_card.set_margin_start(6);
        mode_card.set_margin_end(6);

        let mode_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        mode_bar.add_css_class("mode-bar");
        mode_bar.set_homogeneous(true);

        let mode_btn_continuous = gtk4::ToggleButton::with_label(RunMode::Continuous.display_name());
        let mode_btn_macro = gtk4::ToggleButton::with_label(RunMode::Macro.display_name());
        mode_btn_macro.set_group(Some(&mode_btn_continuous));
        let mode_btn_hybrid = gtk4::ToggleButton::with_label(RunMode::Hybrid.display_name());
        mode_btn_hybrid.set_group(Some(&mode_btn_continuous));

        mode_bar.append(&mode_btn_continuous);
        mode_bar.append(&mode_btn_macro);
        mode_bar.append(&mode_btn_hybrid);
        mode_card.append(&mode_bar);

        let mode_desc_label = gtk4::Label::new(Some(RunMode::Continuous.description()));
        mode_desc_label.set_xalign(0.0);
        mode_desc_label.set_wrap(true);
        mode_desc_label.add_css_class("dim-label");
        mode_desc_label.add_css_class("caption");
        mode_desc_label.set_margin_start(6);
        mode_desc_label.set_margin_end(6);
        mode_card.append(&mode_desc_label);

        let mode_card_row = adw::PreferencesRow::new();
        mode_card_row.set_activatable(false);
        mode_card_row.set_child(Some(&mode_card));
        mode_group.add(&mode_card_row);
        main_page.add(&mode_group);

        // 1B. Quick Click & Repeat Group (works immediately without adding points!)
        let quick_group = adw::PreferencesGroup::new();
        quick_group.set_title("Thiết lập chạy nhanh");

        // Target selector (Mode 1: Cursor vs Placed Points)
        let target_row = adw::ActionRow::new();
        target_row.set_title("Vị trí click");
        target_row.set_subtitle("Không cần thêm điểm khi chọn tại con trỏ");
        let target_seg = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        target_seg.add_css_class("linked");
        target_seg.add_css_class("seg-inline");
        target_seg.set_valign(gtk4::Align::Center);
        let target_btn_cursor = gtk4::ToggleButton::with_label("Tại con trỏ");
        let target_btn_points = gtk4::ToggleButton::with_label("Theo điểm đặt");
        target_btn_points.set_group(Some(&target_btn_cursor));
        target_seg.append(&target_btn_cursor);
        target_seg.append(&target_btn_points);
        target_row.add_suffix(&target_seg);
        quick_group.add(&target_row);

        // Mouse button selector
        let quick_button_row = adw::ActionRow::new();
        quick_button_row.set_title("Nút chuột");
        let btn_seg = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        btn_seg.add_css_class("linked");
        btn_seg.add_css_class("seg-inline");
        btn_seg.set_valign(gtk4::Align::Center);
        let mouse_btn_left = gtk4::ToggleButton::with_label("Trái");
        let mouse_btn_right = gtk4::ToggleButton::with_label("Phải");
        mouse_btn_right.set_group(Some(&mouse_btn_left));
        let mouse_btn_middle = gtk4::ToggleButton::with_label("Giữa");
        mouse_btn_middle.set_group(Some(&mouse_btn_left));
        btn_seg.append(&mouse_btn_left);
        btn_seg.append(&mouse_btn_right);
        btn_seg.append(&mouse_btn_middle);
        quick_button_row.add_suffix(&btn_seg);
        quick_group.add(&quick_button_row);

        // Speed (ms) with live CPS readout in subtitle (avoids squeezing SpinRow suffix)
        let quick_interval_row = adw::SpinRow::with_range(1.0, 60_000.0, 5.0);
        quick_interval_row.set_title("Khoảng cách click (ms)");
        quick_interval_row.set_subtitle(&format_interval_subtitle(100));
        quick_group.add(&quick_interval_row);

        // Quick speed preset chips (wrapping FlowBox fits narrow half-screen widths cleanly)
        let presets_flow = gtk4::FlowBox::new();
        presets_flow.add_css_class("preset-flow");
        presets_flow.set_selection_mode(gtk4::SelectionMode::None);
        presets_flow.set_activate_on_single_click(false);
        presets_flow.set_homogeneous(true);
        presets_flow.set_min_children_per_line(3);
        presets_flow.set_max_children_per_line(6);
        presets_flow.set_column_spacing(6);
        presets_flow.set_row_spacing(6);
        presets_flow.set_margin_top(8);
        presets_flow.set_margin_bottom(8);
        presets_flow.set_margin_start(10);
        presets_flow.set_margin_end(10);
        let mut preset_buttons = Vec::with_capacity(SPEED_PRESETS_MS.len());
        for &(label, ms) in SPEED_PRESETS_MS {
            let chip = gtk4::Button::with_label(label);
            chip.add_css_class("preset-chip");
            chip.add_css_class("flat");
            chip.set_tooltip_text(Some(&format!("Đặt tốc độ {ms}ms ({})", format_cps_badge(ms))));
            let fb_child = gtk4::FlowBoxChild::new();
            fb_child.set_focusable(false);
            fb_child.set_child(Some(&chip));
            presets_flow.insert(&fb_child, -1);
            preset_buttons.push((ms, chip));
        }
        let presets_row = adw::PreferencesRow::new();
        presets_row.set_activatable(false);
        presets_row.set_child(Some(&presets_flow));
        quick_group.add(&presets_row);

        // Infinite run switch (first-class, default ON!)
        let infinite_switch = adw::SwitchRow::new();
        infinite_switch.set_title("Chạy vô hạn");
        infinite_switch.set_subtitle("Chạy liên tục cho đến khi nhấn phím dừng");
        quick_group.add(&infinite_switch);

        // Finite count / cycles (shown only when infinite is OFF)
        let repeat_count_row = adw::SpinRow::with_range(1.0, 1_000_000.0, 10.0);
        repeat_count_row.set_title("Số lần click");
        quick_group.add(&repeat_count_row);

        // Mode-specific timing rows
        let macro_delay_row = adw::SpinRow::with_range(0.0, 60_000.0, 25.0);
        macro_delay_row.set_title("Nghỉ giữa các vòng Macro (ms)");
        quick_group.add(&macro_delay_row);

        let hybrid_interval_row = adw::SpinRow::with_range(0.5, 3_600.0, 1.0);
        hybrid_interval_row.set_digits(1);
        hybrid_interval_row.set_title("Chu kỳ kéo định kỳ (giây)");
        quick_group.add(&hybrid_interval_row);

        let hybrid_jitter_row = adw::SpinRow::with_range(0.0, 300.0, 0.5);
        hybrid_jitter_row.set_digits(1);
        hybrid_jitter_row.set_title("Độ lệch ngẫu nhiên chu kỳ (giây)");
        quick_group.add(&hybrid_jitter_row);

        // Collapsible advanced timing
        let advanced_expander = adw::ExpanderRow::new();
        advanced_expander.set_use_markup(false);
        advanced_expander.set_title("Tinh chỉnh nhịp click nâng cao");
        advanced_expander.set_subtitle("Độ ngẫu nhiên chống nhịp máy móc & thời gian giữ nút");

        let jitter_pct_row = adw::SpinRow::with_range(0.0, 50.0, 1.0);
        jitter_pct_row.set_title("Ngẫu nhiên khoảng cách (%)");
        jitter_pct_row.set_subtitle("0% = đều tuyệt đối, 10–15% = tự nhiên");
        advanced_expander.add_row(&jitter_pct_row);

        let hold_ms_row = adw::SpinRow::with_range(1.0, 2_000.0, 1.0);
        hold_ms_row.set_title("Thời gian giữ nút chuột (ms)");
        hold_ms_row.set_subtitle("Thời gian giữ nút trước khi nhả (mặc định 12ms)");
        advanced_expander.add_row(&hold_ms_row);

        quick_group.add(&advanced_expander);
        main_page.add(&quick_group);

        // 1C. Points & Drags group (hidden when Auto Click is on Cursor target!)
        let actions_group = adw::PreferencesGroup::new();
        actions_group.set_title("Điểm click &amp; Kéo thả (tùy chọn)");
        actions_group.set_description(Some(
            "Chạy theo thứ tự số # nhỏ đến lớn. Đóng trình chỉnh điểm trước khi chạy thật.",
        ));

        let actions_toolbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        actions_toolbar.set_margin_top(8);
        actions_toolbar.set_margin_bottom(8);
        actions_toolbar.set_margin_start(10);
        actions_toolbar.set_margin_end(10);

        let edit_overlay_btn = gtk4::Button::with_label("Chỉnh điểm màn hình");
        edit_overlay_btn.add_css_class("suggested-action");
        edit_overlay_btn.set_hexpand(true);
        edit_overlay_btn.set_tooltip_text(Some("Mở cửa sổ trong suốt toàn màn hình để kéo thả điểm"));

        let add_click_inline_btn = gtk4::Button::with_label("+ Click");
        let add_drag_inline_btn = gtk4::Button::with_label("+ Kéo");
        let clear_actions_btn = gtk4::Button::from_icon_name("user-trash-symbolic");
        clear_actions_btn.add_css_class("flat");
        clear_actions_btn.set_tooltip_text(Some("Xóa hết điểm click và kéo thả"));

        actions_toolbar.append(&edit_overlay_btn);
        actions_toolbar.append(&add_click_inline_btn);
        actions_toolbar.append(&add_drag_inline_btn);
        actions_toolbar.append(&clear_actions_btn);

        let actions_toolbar_row = adw::PreferencesRow::new();
        actions_toolbar_row.set_activatable(false);
        actions_toolbar_row.set_child(Some(&actions_toolbar));
        actions_group.add(&actions_toolbar_row);

        main_page.add(&actions_group);

        // adw::PreferencesPage already owns its internal GtkScrolledWindow — add directly!
        let main_stack_page = view_stack.add_titled(&main_page, Some("main"), "Chính");
        main_stack_page.set_icon_name(Some("input-mouse-symbolic"));

        // ============================================================
        // TAB 2: PHÍM & NỀN (Hotkeys + Background Behavior + Safety)
        // ============================================================
        let settings_page = adw::PreferencesPage::new();

        // 2A. Global Hotkeys
        let hotkey_group = adw::PreferencesGroup::new();
        hotkey_group.set_title("Phím tắt toàn cục (evdev — không grab)");
        hotkey_group.set_description(Some(
            "Hoạt động ngay cả khi ứng dụng đang ẩn nền hoặc bạn đang ở trong game / trình duyệt",
        ));

        let toggle_hotkey_row = adw::ActionRow::new();
        toggle_hotkey_row.set_title("Phím bật / tắt ngay");
        toggle_hotkey_row.set_subtitle("Nhấn một lần để chạy ngay, nhấn lại để dừng");
        let toggle_key_badge = gtk4::Label::new(Some("F6"));
        toggle_key_badge.add_css_class("keycap-badge");
        toggle_key_badge.set_valign(gtk4::Align::Center);
        let toggle_bind_btn = gtk4::Button::with_label("Đổi phím");
        toggle_bind_btn.set_valign(gtk4::Align::Center);
        let toggle_suffix = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        toggle_suffix.set_valign(gtk4::Align::Center);
        toggle_suffix.append(&toggle_key_badge);
        toggle_suffix.append(&toggle_bind_btn);
        toggle_hotkey_row.add_suffix(&toggle_suffix);
        hotkey_group.add(&toggle_hotkey_row);

        let emergency_row = adw::ActionRow::new();
        emergency_row.set_title("Phím dừng khẩn cấp");
        emergency_row.set_subtitle("Ngắt lập tức và nhả toàn bộ nút chuột");
        let emergency_key_badge = gtk4::Label::new(Some("F8"));
        emergency_key_badge.add_css_class("keycap-badge");
        emergency_key_badge.set_valign(gtk4::Align::Center);
        let emergency_bind_btn = gtk4::Button::with_label("Đổi phím");
        emergency_bind_btn.set_valign(gtk4::Align::Center);
        let emergency_suffix = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        emergency_suffix.set_valign(gtk4::Align::Center);
        emergency_suffix.append(&emergency_key_badge);
        emergency_suffix.append(&emergency_bind_btn);
        emergency_row.add_suffix(&emergency_suffix);
        hotkey_group.add(&emergency_row);

        settings_page.add(&hotkey_group);

        // 2B. Background Mode & Monitor
        let bg_group = adw::PreferencesGroup::new();
        bg_group.set_title("Chạy nền &amp; Màn hình");

        let bg_close_switch = adw::SwitchRow::new();
        bg_close_switch.set_title("Chạy nền khi đóng cửa sổ (X)");
        bg_close_switch.set_subtitle(
            "Ẩn xuống khay hệ thống thay vì tắt hẳn; chọn 'Thoát hoàn toàn' trong khay để dừng",
        );
        bg_close_switch.set_active(app_state.run_in_background);
        bg_group.add(&bg_close_switch);

        let auto_hide_switch = adw::SwitchRow::new();
        auto_hide_switch.set_title("Tự ẩn cửa sổ khi bấm Bắt đầu");
        auto_hide_switch.set_subtitle(
            "Ẩn cửa sổ trước khi chạy theo điểm đặt (ở chế độ Tại con trỏ luôn tự ẩn khi bấm nút để không click nhầm nút Dừng)",
        );
        auto_hide_switch.set_active(app_state.auto_hide_on_start);
        bg_group.add(&auto_hide_switch);

        let monitor_row = adw::ComboRow::new();
        monitor_row.set_title("Màn hình mục tiêu (cho điểm tọa độ)");
        bg_group.add(&monitor_row);

        settings_page.add(&bg_group);

        // 2C. Safety
        let safety_group = adw::PreferencesGroup::new();
        safety_group.set_title("An toàn");

        let mouse_stop_switch = adw::SwitchRow::new();
        mouse_stop_switch.set_title("Tự dừng khi chuột thật di chuyển mạnh");
        mouse_stop_switch.set_subtitle("Quẫy mạnh chuột vật lý để ngắt tự động tức thì");
        safety_group.add(&mouse_stop_switch);

        let mouse_threshold_row = adw::SpinRow::with_range(30.0, 600.0, 10.0);
        mouse_threshold_row.set_title("Độ nhạy dừng chuột (px/150ms)");
        mouse_threshold_row.set_subtitle("Số nhỏ = nhạy hơn");
        safety_group.add(&mouse_threshold_row);

        let clamp_switch = adw::SwitchRow::new();
        clamp_switch.set_title("Kẹp click/kéo trong vùng an toàn");
        clamp_switch.set_subtitle("Áp dụng cho điểm click và cặp kéo thả đặt theo tọa độ");
        safety_group.add(&clamp_switch);

        let clamp_region_row = adw::ActionRow::new();
        clamp_region_row.set_title("Vùng an toàn hiện tại");
        let pick_region_btn = gtk4::Button::with_label("Khoanh vùng");
        pick_region_btn.set_valign(gtk4::Align::Center);
        clamp_region_row.add_suffix(&pick_region_btn);
        safety_group.add(&clamp_region_row);

        settings_page.add(&safety_group);

        let settings_stack_page =
            view_stack.add_titled(&settings_page, Some("hotkeys"), "Cài đặt");
        settings_stack_page.set_icon_name(Some("emblem-system-symbolic"));

        // ============================================================
        // TAB 3: HỒ SƠ (Profiles JSON & Ephemeral Mode)
        // ============================================================
        let profiles_page = adw::PreferencesPage::new();

        let profile_group = adw::PreferencesGroup::new();
        profile_group.set_title("Quản lý cấu hình JSON");
        profile_group.set_description(Some(
            "Lưu nhiều bộ thiết lập khác nhau cho từng game / tác vụ hoặc dùng tạm không lưu",
        ));

        let profile_select_row = adw::ActionRow::new();
        profile_select_row.set_title("Cấu hình đang dùng");
        let profile_dropdown = gtk4::DropDown::from_strings(&["Phiên tạm (không lưu)"]);
        profile_dropdown.set_valign(gtk4::Align::Center);
        profile_select_row.add_suffix(&profile_dropdown);
        profile_group.add(&profile_select_row);

        let name_row = adw::EntryRow::new();
        name_row.set_title("Tên cấu hình");
        profile_group.add(&name_row);

        let profile_actions_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        profile_actions_box.set_margin_top(8);
        profile_actions_box.set_margin_bottom(8);
        profile_actions_box.set_margin_start(10);
        profile_actions_box.set_margin_end(10);

        let save_btn = gtk4::Button::with_label("Lưu hồ sơ");
        save_btn.add_css_class("suggested-action");
        save_btn.set_hexpand(true);
        let export_btn = gtk4::Button::with_label("Xuất JSON");
        let import_btn = gtk4::Button::with_label("Nhập JSON");
        let delete_profile_btn = gtk4::Button::from_icon_name("user-trash-symbolic");
        delete_profile_btn.add_css_class("destructive-action");
        delete_profile_btn.set_tooltip_text(Some("Xóa cấu hình đang chọn"));

        profile_actions_box.append(&save_btn);
        profile_actions_box.append(&export_btn);
        profile_actions_box.append(&import_btn);
        profile_actions_box.append(&delete_profile_btn);

        let profile_actions_row = adw::PreferencesRow::new();
        profile_actions_row.set_activatable(false);
        profile_actions_row.set_child(Some(&profile_actions_box));
        profile_group.add(&profile_actions_row);

        let ephemeral_switch = adw::SwitchRow::new();
        ephemeral_switch.set_title("Không lưu tự động (phiên tạm)");
        ephemeral_switch
            .set_subtitle("Bật để dùng một lần rồi bỏ; tắt để tự lưu JSON cho lần mở sau");
        ephemeral_switch.set_active(app_state.ephemeral_mode);
        profile_group.add(&ephemeral_switch);

        profiles_page.add(&profile_group);

        let profiles_stack_page =
            view_stack.add_titled(&profiles_page, Some("profiles"), "Hồ sơ");
        profiles_stack_page.set_icon_name(Some("folder-documents-symbolic"));

        view_stack.set_vexpand(true);
        content_box.append(&view_stack);
        toolbar_view.set_content(Some(&content_box));

        // ============================================================
        // STICKY BOTTOM ACTION DOCK (ALWAYS VISIBLE!)
        // ============================================================
        let action_dock = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        action_dock.add_css_class("action-dock");

        let telemetry_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let status_pill = gtk4::Label::new(Some("● Đang chờ"));
        status_pill.add_css_class("status-pill");
        status_pill.add_css_class("status-pill-idle");
        status_pill.set_valign(gtk4::Align::Center);

        let mode_meta_pill = gtk4::Label::new(Some("Con trỏ • ∞"));
        mode_meta_pill.add_css_class("meta-pill");
        mode_meta_pill.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        mode_meta_pill.set_valign(gtk4::Align::Center);

        let stats_label = gtk4::Label::new(Some("0 click • 0 kéo • 0 vòng"));
        stats_label.add_css_class("dim-label");
        stats_label.add_css_class("stats-mono");
        stats_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        stats_label.set_hexpand(true);
        stats_label.set_halign(gtk4::Align::End);
        stats_label.set_valign(gtk4::Align::Center);

        telemetry_row.append(&status_pill);
        telemetry_row.append(&mode_meta_pill);
        telemetry_row.append(&stats_label);
        action_dock.append(&telemetry_row);

        let cta_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let toggle_btn = gtk4::Button::with_label("Bắt đầu ngay (F6)");
        toggle_btn.add_css_class("suggested-action");
        toggle_btn.add_css_class("pill");
        toggle_btn.add_css_class("primary-cta");
        toggle_btn.set_hexpand(true);

        let bg_btn = gtk4::Button::with_label("Chạy nền");
        bg_btn.add_css_class("pill");
        bg_btn.add_css_class("secondary-cta");
        bg_btn.set_tooltip_text(Some("Ẩn cửa sổ xuống khay hệ thống — nhấn phím tắt để bật/tắt"));

        cta_row.append(&toggle_btn);
        cta_row.append(&bg_btn);
        action_dock.append(&cta_row);

        toolbar_view.add_bottom_bar(&action_dock);

        toast_overlay.set_child(Some(&toolbar_view));
        window.set_content(Some(&toast_overlay));

        // Overlay Editor
        let profile_rc = Rc::new(RefCell::new(initial_profile));
        let overlay_changed_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let overlay_cb: Rc<dyn Fn()> = {
            let slot = Rc::clone(&overlay_changed_slot);
            Rc::new(move || {
                if let Some(cb) = slot.borrow().as_ref() {
                    cb();
                }
            })
        };
        let overlay_editor = OverlayEditorWindow::new(app, Rc::clone(&profile_rc), overlay_cb);

        let ctrl = Self {
            app: app.clone(),
            window,
            hold_guard,
            toast_overlay,
            banner,
            action_dock,
            status_pill,
            mode_meta_pill,
            stats_label,
            toggle_btn,
            mode_btn_continuous,
            mode_btn_macro,
            mode_btn_hybrid,
            mode_desc_label,
            target_row,
            target_btn_cursor,
            target_btn_points,
            quick_button_row,
            mouse_btn_left,
            mouse_btn_right,
            mouse_btn_middle,
            quick_interval_row,
            presets_row,
            preset_buttons,
            infinite_switch,
            repeat_count_row,
            macro_delay_row,
            hybrid_interval_row,
            hybrid_jitter_row,
            jitter_pct_row,
            hold_ms_row,
            actions_group,
            edit_overlay_btn,
            action_rows: Rc::new(RefCell::new(Vec::new())),
            inline_popover: Rc::new(RefCell::new(None)),
            toggle_key_badge,
            toggle_bind_btn,
            emergency_key_badge,
            emergency_bind_btn,
            bg_close_switch,
            auto_hide_switch,
            monitor_row,
            mouse_stop_switch,
            mouse_threshold_row,
            clamp_switch,
            clamp_region_row,
            profile_dropdown,
            name_row,
            save_btn,
            delete_profile_btn,
            ephemeral_switch,
            overlay_editor,
            tray: Rc::new(RefCell::new(None)),
            profile: profile_rc,
            current_profile_path: Rc::new(RefCell::new(initial_path)),
            saved_entries: Rc::new(RefCell::new(saved_list)),
            ephemeral_mode: Rc::new(Cell::new(app_state.ephemeral_mode)),
            run_in_background: Rc::new(Cell::new(app_state.run_in_background)),
            auto_hide_on_start: Rc::new(Cell::new(app_state.auto_hide_on_start)),
            notified_background_once: Rc::new(Cell::new(false)),
            quitting: Rc::new(Cell::new(false)),
            last_stats_text: Rc::new(RefCell::new("0 click • 0 kéo • 0 vòng".to_string())),
            layout: Rc::new(RefCell::new(initial_layout)),
            selected_monitor_idx: Rc::new(Cell::new(initial_mon_idx)),
            overlay_open_point_count: Rc::new(Cell::new(0)),
            syncing_ui: Rc::new(Cell::new(false)),
            capture_target: Rc::new(Cell::new(None)),
            visual_state: Rc::new(Cell::new(RunVisualState::Idle)),
            is_running,
            mouse_stop_armed,
            stop_flag,
            stop_wake,
            monitor_config,
            engine: Rc::new(RefCell::new(Some(engine_handle))),
            evdev_monitor: Rc::new(RefCell::new(Some(evdev_handle))),
        };

        {
            let c = ctrl.clone();
            *overlay_changed_slot.borrow_mut() = Some(Rc::new(move || {
                let switched_to_points = {
                    let mut p = c.profile.borrow_mut();
                    let cur_len = p.click_points.len();
                    let opened_len = c.overlay_open_point_count.get();
                    if p.mode == RunMode::Continuous
                        && p.click_target == ClickTarget::Cursor
                        && cur_len > opened_len
                    {
                        p.click_target = ClickTarget::Points;
                        c.overlay_open_point_count.set(cur_len);
                        true
                    } else {
                        false
                    }
                };
                if switched_to_points {
                    c.syncing_ui.set(true);
                    c.target_btn_points.set_active(true);
                    c.syncing_ui.set(false);
                }
                c.sync_mode_visibility();
                c.sync_actions_list();
                c.sync_safety_region_label();
                c.sync_monitor_config();
                c.sync_run_controls();
                c.persist_if_enabled();
            }));
        }

        // Persist initial app_state if config dir did not exist yet
        if app_state.last_profile_file.is_none() && !app_state.ephemeral_mode {
            if let Some(p) = ctrl.current_profile_path.borrow().as_ref() {
                app_state.last_profile_file = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string());
                let _ = save_app_state(&app_state);
            }
        }

        ctrl.install_window_actions();
        ctrl.refresh_monitor_dropdown();
        ctrl.refresh_profile_dropdown();
        ctrl.sync_ui_from_profile();
        ctrl.start_tray_controller();
        ctrl.connect_signals(
            &hide_header_btn,
            &bg_btn,
            &export_btn,
            &import_btn,
            &add_click_inline_btn,
            &add_drag_inline_btn,
            &clear_actions_btn,
            &pick_region_btn,
        );
        ctrl.spawn_event_loops(evdev_rx, engine_rx);

        ctrl
    }

    pub fn show_window(&self) {
        self.show_window_with_token(None);
    }

    pub fn show_window_with_token(&self, activation_token: Option<&str>) {
        if let Some(tok) = activation_token {
            self.window.set_startup_id(tok);
        }
        self.window.set_visible(true);
        self.window.present();
        self.sync_tray_state();
    }

    pub fn hide_to_background(&self, send_first_time_notice: bool) {
        self.overlay_editor.hide();
        self.window.set_visible(false);
        self.sync_tray_state();

        if send_first_time_notice && !self.notified_background_once.replace(true) {
            let key = self.profile.borrow().toggle_hotkey.display_name();
            self.send_desktop_notification(
                "background-running",
                "AutoClickOnWayland đang chạy nền",
                &format!(
                    "Nhấn {key} để bật/tắt ngay lập tức. Bấm biểu tượng khay phía trên để mở lại hoặc thoát."
                ),
            );
        }
    }

    pub fn quit_application(&self) {
        if self.quitting.replace(true) {
            return;
        }
        self.shutdown_all();
        self.window.destroy();
        self.app.quit();
    }

    fn shutdown_all(&self) {
        self.mouse_stop_armed.store(false, Ordering::Release);
        self.stop_flag.store(true, Ordering::SeqCst);
        {
            let (lock, cv) = &*self.stop_wake;
            let mut woken = lock.lock().unwrap_or_else(|e| e.into_inner());
            *woken = true;
            cv.notify_all();
        }
        // Destroy (not just hide) the secondary overlay window so GtkApplication does not stay alive
        // as a headless zombie when quitting via window close.
        self.overlay_editor.destroy();
        if let Some(tray) = self.tray.borrow_mut().take() {
            tray.shutdown();
        }
        if let Some(mut mon) = self.evdev_monitor.borrow_mut().take() {
            mon.shutdown();
        }
        if let Some(mut eng) = self.engine.borrow_mut().take() {
            eng.shutdown();
        }
        let _ = self.hold_guard.borrow_mut().take();
    }

    fn send_desktop_notification(&self, id: &str, title: &str, body: &str) {
        let notif = gio::Notification::new(title);
        notif.set_body(Some(body));
        notif.set_default_action("app.show-window");
        self.app.send_notification(Some(id), &notif);
    }

    fn install_window_actions(&self) {
        {
            let c = self.clone();
            let act = gio::SimpleAction::new("save-profile", None);
            act.connect_activate(move |_, _| {
                c.save_current_profile();
            });
            self.window.add_action(&act);
        }
        {
            let c = self.clone();
            let act = gio::SimpleAction::new("open-overlay", None);
            act.connect_activate(move |_, _| {
                c.open_overlay(false, None);
            });
            self.window.add_action(&act);
        }
        {
            let c = self.clone();
            let act = gio::SimpleAction::new("hide-background", None);
            act.connect_activate(move |_, _| {
                c.hide_to_background(true);
            });
            self.window.add_action(&act);
        }
    }

    fn start_tray_controller(&self) {
        let initial = self.build_tray_snapshot();
        let c = self.clone();
        let tray = TrayController::start(
            initial,
            Rc::new(move |cmd| match cmd {
                TrayCommand::ToggleWindow { activation_token } => {
                    if c.window.is_visible() {
                        c.hide_to_background(false);
                    } else {
                        c.show_window_with_token(activation_token.as_deref());
                    }
                }
                TrayCommand::ToggleAutomation => {
                    if c.is_running.load(Ordering::Acquire) {
                        c.stop_automation();
                    } else {
                        c.start_automation(StartTrigger::TrayMenu);
                    }
                }
                TrayCommand::OpenOverlay { activation_token } => {
                    c.open_overlay(false, activation_token.as_deref());
                }
                TrayCommand::Quit => {
                    c.quit_application();
                }
            }),
        );
        *self.tray.borrow_mut() = tray;
    }

    fn build_tray_snapshot(&self) -> TraySnapshot {
        let p = self.profile.borrow();
        let status = match self.visual_state.get() {
            RunVisualState::Idle => TrayStatus::Idle,
            RunVisualState::Running => TrayStatus::Running,
            RunVisualState::EmergencyStopped => TrayStatus::EmergencyStopped,
        };
        let target_label = if self.profile_uses_cursor_click(&p) {
            "Con trỏ"
        } else {
            "Tọa độ"
        };
        let repeat_label = if p.infinite_run {
            "∞".to_string()
        } else {
            format!("×{}", p.repeat_count)
        };
        TraySnapshot {
            status,
            window_visible: self.window.is_visible(),
            toggle_hotkey: p.toggle_hotkey.display_name(),
            mode_summary: format!("{} ({target_label}) • {repeat_label}", p.mode.display_name()),
            stats_summary: self.last_stats_text.borrow().clone(),
        }
    }

    fn sync_tray_state(&self) {
        if let Some(tray) = self.tray.borrow().as_ref() {
            tray.update(self.build_tray_snapshot());
        }
    }

    fn profile_uses_cursor_click(&self, p: &Profile) -> bool {
        profile_uses_cursor_click_for(p)
    }

    fn show_toast(&self, msg: &str) {
        let toast = adw::Toast::new(msg);
        toast.set_timeout(3);
        self.toast_overlay.add_toast(toast);
    }

    fn persist_app_state(&self) {
        let mut st = load_app_state();
        st.ephemeral_mode = self.ephemeral_mode.get();
        st.run_in_background = self.run_in_background.get();
        st.auto_hide_on_start = self.auto_hide_on_start.get();
        let _ = save_app_state(&st);
    }

    fn refresh_monitor_dropdown(&self) {
        self.syncing_ui.set(true);
        let layout = gdk::Display::default()
            .map(|d| DesktopLayout::from_gdk_display(&d))
            .unwrap_or_else(|| DesktopLayout::from_monitors(Vec::new()));
        let target_conn = self.profile.borrow().target_monitor.clone();
        let idx = layout.find_monitor_index(target_conn.as_deref());
        let labels: Vec<String> = layout.monitors.iter().map(|m| m.short_label()).collect();
        let str_refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
        let model = gtk4::StringList::new(&str_refs);

        *self.layout.borrow_mut() = layout;
        self.selected_monitor_idx.set(idx);
        self.monitor_row.set_model(Some(&model));
        self.monitor_row.set_selected(idx as u32);
        self.syncing_ui.set(false);
    }

    fn refresh_profile_dropdown(&self) {
        self.syncing_ui.set(true);
        let entries = list_saved_profiles();
        let mut names = vec!["Phiên tạm (không lưu)".to_string()];
        let cur_path = self.current_profile_path.borrow().clone();
        let mut selected_idx = 0u32;

        for (i, e) in entries.iter().enumerate() {
            names.push(e.profile_name.clone());
            if cur_path.as_ref().is_some_and(|p| p == &e.path) {
                selected_idx = (i + 1) as u32;
            }
        }

        let str_refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let model = gtk4::StringList::new(&str_refs);
        *self.saved_entries.borrow_mut() = entries;
        self.profile_dropdown.set_model(Some(&model));
        self.profile_dropdown.set_selected(selected_idx);
        self.delete_profile_btn.set_sensitive(selected_idx > 0);
        self.syncing_ui.set(false);
    }

    fn highlight_speed_presets(&self, current_ms: u64) {
        for (ms, btn) in &self.preset_buttons {
            if *ms == current_ms {
                btn.add_css_class("preset-chip-active");
            } else {
                btn.remove_css_class("preset-chip-active");
            }
        }
    }

    fn sync_mode_visibility(&self) {
        let p = self.profile.borrow();
        let is_continuous = p.mode == RunMode::Continuous;
        let is_macro = p.mode == RunMode::Macro;
        let is_hybrid = p.mode == RunMode::Hybrid;
        let uses_cursor = self.profile_uses_cursor_click(&p);
        let has_actions = !p.click_points.is_empty() || !p.drag_actions.is_empty();

        self.mode_desc_label.set_text(p.mode.description());

        // Target toggle only relevant in Mode 1 (Continuous)
        self.target_row.set_visible(is_continuous);

        // Quick mouse button & speed controls visible whenever clicking at cursor (including Hybrid background or empty Macro!)
        self.quick_button_row.set_visible(uses_cursor);
        self.quick_interval_row.set_visible(uses_cursor);
        self.presets_row.set_visible(uses_cursor);

        // Infinite run switch visible in ALL 3 modes!
        self.infinite_switch.set_subtitle(match p.mode {
            RunMode::Continuous if uses_cursor => "Click liên tục tại con trỏ cho đến khi nhấn phím dừng",
            RunMode::Continuous => "Lặp lại các điểm click liên tục không giới hạn",
            RunMode::Macro => "Chạy lặp lại kịch bản liên tục không giới hạn",
            RunMode::Hybrid => "Click nền và kéo định kỳ liên tục đến khi dừng",
        });

        self.repeat_count_row.set_visible(!p.infinite_run);
        let has_enabled_periodic = p.drag_actions.iter().any(|d| d.enabled)
            || p.click_points
                .iter()
                .any(|c| c.enabled && c.hybrid_role == HybridRole::PeriodicMacro);
        if uses_cursor && !is_hybrid {
            self.repeat_count_row.set_title("Số lần click");
        } else if is_hybrid && !has_enabled_periodic {
            self.repeat_count_row.set_title("Số lần click nền");
        } else {
            self.repeat_count_row.set_title("Số vòng lặp");
        }

        // Mode-specific extra timing
        self.macro_delay_row.set_visible(is_macro && has_actions);
        self.hybrid_interval_row.set_visible(is_hybrid);
        self.hybrid_jitter_row.set_visible(is_hybrid);

        // Hide Points & Drags group completely when Mode 1 is on Cursor target!
        let show_points_section = !(is_continuous && p.click_target == ClickTarget::Cursor);
        self.actions_group.set_visible(show_points_section);
    }

    fn sync_ui_from_profile(&self) {
        self.syncing_ui.set(true);
        let p = self.profile.borrow().clone();

        self.name_row.set_text(&p.name);
        match p.mode {
            RunMode::Continuous => self.mode_btn_continuous.set_active(true),
            RunMode::Macro => self.mode_btn_macro.set_active(true),
            RunMode::Hybrid => self.mode_btn_hybrid.set_active(true),
        }

        match p.click_target {
            ClickTarget::Cursor => self.target_btn_cursor.set_active(true),
            ClickTarget::Points => self.target_btn_points.set_active(true),
        }

        match p.quick_button {
            MouseButton::Left => self.mouse_btn_left.set_active(true),
            MouseButton::Right => self.mouse_btn_right.set_active(true),
            MouseButton::Middle => self.mouse_btn_middle.set_active(true),
        }

        self.quick_interval_row
            .set_value(p.quick_interval_ms as f64);
        self.quick_interval_row
            .set_subtitle(&format_interval_subtitle(p.quick_interval_ms));
        self.highlight_speed_presets(p.quick_interval_ms);

        self.infinite_switch.set_active(p.infinite_run);
        self.repeat_count_row.set_value(p.repeat_count as f64);

        let mon_idx = self
            .layout
            .borrow()
            .find_monitor_index(p.target_monitor.as_deref());
        self.selected_monitor_idx.set(mon_idx);
        self.monitor_row.set_selected(mon_idx as u32);

        self.jitter_pct_row.set_value(p.global_jitter_percent as f64);
        self.hold_ms_row.set_value(p.click_hold_ms as f64);
        self.macro_delay_row.set_value(p.macro_loop_delay_ms as f64);
        self.hybrid_interval_row
            .set_value(p.hybrid_macro_interval_secs);
        self.hybrid_jitter_row.set_value(p.hybrid_macro_jitter_secs);

        self.toggle_key_badge
            .set_text(&p.toggle_hotkey.display_name());
        self.emergency_key_badge
            .set_text(&p.safety.emergency_stop_hotkey.display_name());

        self.mouse_stop_switch
            .set_active(p.safety.stop_on_real_mouse_move);
        self.mouse_threshold_row
            .set_value(p.safety.mouse_move_threshold);
        self.mouse_threshold_row
            .set_sensitive(p.safety.stop_on_real_mouse_move);
        self.clamp_switch.set_active(p.safety.clamp_enabled);
        self.ephemeral_switch.set_active(self.ephemeral_mode.get());
        self.bg_close_switch
            .set_active(self.run_in_background.get());
        self.auto_hide_switch
            .set_active(self.auto_hide_on_start.get());

        self.syncing_ui.set(false);
        self.sync_mode_visibility();
        self.sync_safety_region_label();
        self.sync_actions_list();
        self.sync_run_controls();
        self.sync_monitor_config();
        self.overlay_editor.queue_draw();
    }

    fn sync_safety_region_label(&self) {
        let p = self.profile.borrow();
        let r = p.safety.clamp_rect.normalized();
        if p.safety.clamp_enabled {
            self.clamp_region_row.set_subtitle(&format!(
                "Đang bật: góc ({:.0}, {:.0}) • kích thước {:.0}×{:.0}",
                r.x, r.y, r.width, r.height
            ));
        } else {
            self.clamp_region_row.set_subtitle(&format!(
                "Chưa bật (khung dự kiến: {:.0}, {:.0} • {:.0}×{:.0})",
                r.x, r.y, r.width, r.height
            ));
        }
    }

    fn sync_actions_list(&self) {
        {
            let mut old_rows = self.action_rows.borrow_mut();
            for entry in old_rows.drain(..) {
                self.actions_group.remove(&entry.row);
            }
        }

        let (actions, safety, mon, mode) = {
            let p = self.profile.borrow();
            let layout = self.layout.borrow();
            let mon = layout.monitor_at(self.selected_monitor_idx.get()).clone();
            (p.ordered_actions(), p.safety.clone(), mon, p.mode)
        };

        if actions.is_empty() {
            let empty_row = adw::ActionRow::new();
            match mode {
                RunMode::Continuous => {
                    empty_row.set_title("Chưa có điểm click nào");
                    empty_row.set_subtitle(
                        "Bấm 'Mở chỉnh điểm toàn màn hình' để đặt điểm, hoặc chạy ngay tại con trỏ",
                    );
                }
                RunMode::Macro => {
                    empty_row.set_title("Chưa thêm điểm — vẫn nhấn Bắt đầu / phím tắt để click tại con trỏ");
                    empty_row.set_subtitle(
                        "Thêm điểm click hoặc cặp kéo thả bên trên nếu muốn chạy kịch bản theo tọa độ",
                    );
                }
                RunMode::Hybrid => {
                    empty_row.set_title("Click nền tự động chạy tại con trỏ chuột");
                    empty_row.set_subtitle(
                        "Thêm cặp '+ Kéo' nếu muốn lâu lâu tự kéo màn hình xen kẽ với click nền",
                    );
                }
            }
            self.actions_group.add(&empty_row);
            self.action_rows.borrow_mut().push(ActionRowEntry {
                tag: ActionRowTag::Click(0),
                row: empty_row,
            });
            return;
        }

        let mut new_rows = Vec::with_capacity(actions.len());
        for action in actions {
            let row = adw::ActionRow::new();
            row.set_use_markup(false);
            let tag = match action {
                crate::model::ActionItem::Click(cp) => {
                    Self::format_click_row(&row, &cp, &mon, &safety, mode);

                    let toggle = gtk4::Switch::new();
                    toggle.set_active(cp.enabled);
                    toggle.set_valign(gtk4::Align::Center);
                    let edit_btn = gtk4::Button::from_icon_name("document-edit-symbolic");
                    edit_btn.add_css_class("flat");
                    edit_btn.set_valign(gtk4::Align::Center);
                    edit_btn.set_tooltip_text(Some("Sửa thông số điểm click"));
                    let del_btn = gtk4::Button::from_icon_name("user-trash-symbolic");
                    del_btn.add_css_class("flat");
                    del_btn.set_valign(gtk4::Align::Center);
                    del_btn.set_tooltip_text(Some("Xóa điểm click"));

                    row.add_suffix(&toggle);
                    row.add_suffix(&edit_btn);
                    row.add_suffix(&del_btn);

                    let cid = cp.id;
                    {
                        let c = self.clone();
                        toggle.connect_state_set(move |_, active| {
                            {
                                let mut p = c.profile.borrow_mut();
                                if let Some(item) =
                                    p.click_points.iter_mut().find(|x| x.id == cid)
                                {
                                    item.enabled = active;
                                }
                            }
                            c.sync_mode_visibility();
                            c.sync_run_controls();
                            c.overlay_editor.queue_draw();
                            c.persist_if_enabled();
                            glib::Propagation::Proceed
                        });
                    }
                    {
                        let c = self.clone();
                        edit_btn.connect_clicked(move |btn| {
                            let latest = c
                                .profile
                                .borrow()
                                .click_points
                                .iter()
                                .find(|x| x.id == cid)
                                .cloned();
                            if let Some(pt) = latest {
                                let c2 = c.clone();
                                let cb: Rc<dyn Fn(PopoverMutation)> = Rc::new(move |m| {
                                    c2.apply_popover_mutation(m);
                                });
                                let local_pt = Point::new(
                                    btn.width() as f32 * 0.5,
                                    btn.height() as f32 * 0.5,
                                );
                                let (ax, ay) = btn
                                    .compute_point(&c.toast_overlay, &local_pt)
                                    .map(|p| (p.x() as f64, p.y() as f64))
                                    .unwrap_or((100.0, 100.0));
                                show_click_point_popover(
                                    &c.toast_overlay,
                                    &c.inline_popover,
                                    pt,
                                    ax,
                                    ay,
                                    cb,
                                );
                            }
                        });
                    }
                    {
                        let c = self.clone();
                        del_btn.connect_clicked(move |_| {
                            c.apply_popover_mutation(PopoverMutation::DeleteClick(cid));
                        });
                    }
                    ActionRowTag::Click(cid)
                }
                crate::model::ActionItem::Drag(da) => {
                    Self::format_drag_row(&row, &da, &mon, &safety, mode);

                    let toggle = gtk4::Switch::new();
                    toggle.set_active(da.enabled);
                    toggle.set_valign(gtk4::Align::Center);
                    let edit_btn = gtk4::Button::from_icon_name("document-edit-symbolic");
                    edit_btn.add_css_class("flat");
                    edit_btn.set_valign(gtk4::Align::Center);
                    edit_btn.set_tooltip_text(Some("Sửa thông số kéo thả"));
                    let del_btn = gtk4::Button::from_icon_name("user-trash-symbolic");
                    del_btn.add_css_class("flat");
                    del_btn.set_valign(gtk4::Align::Center);
                    del_btn.set_tooltip_text(Some("Xóa cặp kéo thả"));

                    row.add_suffix(&toggle);
                    row.add_suffix(&edit_btn);
                    row.add_suffix(&del_btn);

                    let did = da.id;
                    {
                        let c = self.clone();
                        toggle.connect_state_set(move |_, active| {
                            {
                                let mut p = c.profile.borrow_mut();
                                if let Some(item) =
                                    p.drag_actions.iter_mut().find(|x| x.id == did)
                                {
                                    item.enabled = active;
                                }
                            }
                            c.sync_mode_visibility();
                            c.sync_run_controls();
                            c.overlay_editor.queue_draw();
                            c.persist_if_enabled();
                            glib::Propagation::Proceed
                        });
                    }
                    {
                        let c = self.clone();
                        edit_btn.connect_clicked(move |btn| {
                            let latest = c
                                .profile
                                .borrow()
                                .drag_actions
                                .iter()
                                .find(|x| x.id == did)
                                .cloned();
                            if let Some(drag) = latest {
                                let c2 = c.clone();
                                let cb: Rc<dyn Fn(PopoverMutation)> = Rc::new(move |m| {
                                    c2.apply_popover_mutation(m);
                                });
                                let local_pt = Point::new(
                                    btn.width() as f32 * 0.5,
                                    btn.height() as f32 * 0.5,
                                );
                                let (ax, ay) = btn
                                    .compute_point(&c.toast_overlay, &local_pt)
                                    .map(|p| (p.x() as f64, p.y() as f64))
                                    .unwrap_or((100.0, 100.0));
                                show_drag_action_popover(
                                    &c.toast_overlay,
                                    &c.inline_popover,
                                    drag,
                                    ax,
                                    ay,
                                    cb,
                                );
                            }
                        });
                    }
                    {
                        let c = self.clone();
                        del_btn.connect_clicked(move |_| {
                            c.apply_popover_mutation(PopoverMutation::DeleteDrag(did));
                        });
                    }
                    ActionRowTag::Drag(did)
                }
            };
            self.actions_group.add(&row);
            new_rows.push(ActionRowEntry { tag, row });
        }
        *self.action_rows.borrow_mut() = new_rows;
    }

    fn format_click_row(
        row: &adw::ActionRow,
        cp: &ClickPoint,
        mon: &crate::display::MonitorInfo,
        safety: &crate::model::SafetyConfig,
        mode: RunMode,
    ) {
        let count_txt = if cp.click_count == 0 {
            "∞".to_string()
        } else {
            format!("×{}", cp.click_count)
        };
        let hybrid_tag = if mode == RunMode::Hybrid {
            format!(" • {}", cp.hybrid_role.display_name())
        } else {
            String::new()
        };
        let oob_tag = if !crate::display::is_local_point_inside_safety(mon, safety, cp.x, cp.y) {
            " • [Ngoài vùng an toàn]"
        } else {
            ""
        };
        row.set_title(&format!("#{} — {}", cp.order, cp.label));
        row.set_subtitle(&format!(
            "Click {} ({:.0}, {:.0}) • {}ms (±{}ms) • {}{}{}",
            cp.button.display_name(),
            cp.x,
            cp.y,
            cp.interval_ms,
            cp.jitter_ms,
            count_txt,
            hybrid_tag,
            oob_tag
        ));
    }

    fn format_drag_row(
        row: &adw::ActionRow,
        da: &DragAction,
        mon: &crate::display::MonitorInfo,
        safety: &crate::model::SafetyConfig,
        mode: RunMode,
    ) {
        let hybrid_tag = if mode == RunMode::Hybrid && da.hybrid_every_secs > 0.0 {
            format!(" • mỗi {:.0}s", da.hybrid_every_secs)
        } else {
            String::new()
        };
        let oob_tag =
            if !crate::display::is_local_point_inside_safety(mon, safety, da.start_x, da.start_y)
                || !crate::display::is_local_point_inside_safety(mon, safety, da.end_x, da.end_y)
            {
                " • [Ngoài vùng an toàn]"
            } else {
                ""
            };
        row.set_title(&format!("#{} — {}", da.order, da.label));
        row.set_subtitle(&format!(
            "Kéo {} ({:.0},{:.0}) → ({:.0},{:.0}) • {}ms{}{}",
            da.button.display_name(),
            da.start_x,
            da.start_y,
            da.end_x,
            da.end_y,
            da.duration_ms,
            hybrid_tag,
            oob_tag
        ));
    }

    fn apply_popover_mutation(&self, mutation: PopoverMutation) {
        enum RefreshKind {
            FullRebuild,
            UpdateRow(ActionRowTag),
        }

        let kind = {
            let mut p = self.profile.borrow_mut();
            match mutation {
                PopoverMutation::UpdateClick(updated) => {
                    let id = updated.id;
                    let mut order_changed = false;
                    if let Some(cp) = p.click_points.iter_mut().find(|c| c.id == id) {
                        order_changed = cp.order != updated.order;
                        *cp = updated;
                        cp.sanitize();
                    }
                    if order_changed {
                        RefreshKind::FullRebuild
                    } else {
                        RefreshKind::UpdateRow(ActionRowTag::Click(id))
                    }
                }
                PopoverMutation::DeleteClick(id) => {
                    p.click_points.retain(|c| c.id != id);
                    RefreshKind::FullRebuild
                }
                PopoverMutation::UpdateDrag(updated) => {
                    let id = updated.id;
                    let mut order_changed = false;
                    if let Some(da) = p.drag_actions.iter_mut().find(|d| d.id == id) {
                        order_changed = da.order != updated.order;
                        *da = updated;
                        da.sanitize();
                    }
                    if order_changed {
                        RefreshKind::FullRebuild
                    } else {
                        RefreshKind::UpdateRow(ActionRowTag::Drag(id))
                    }
                }
                PopoverMutation::SwapDrag(id) => {
                    if let Some(da) = p.drag_actions.iter_mut().find(|d| d.id == id) {
                        std::mem::swap(&mut da.start_x, &mut da.end_x);
                        std::mem::swap(&mut da.start_y, &mut da.end_y);
                    }
                    RefreshKind::FullRebuild
                }
                PopoverMutation::DeleteDrag(id) => {
                    p.drag_actions.retain(|d| d.id != id);
                    RefreshKind::FullRebuild
                }
            }
        };

        match kind {
            RefreshKind::FullRebuild => self.sync_actions_list(),
            RefreshKind::UpdateRow(tag) => {
                let rows = self.action_rows.borrow();
                if let Some(entry) = rows.iter().find(|r| r.tag == tag) {
                    let p = self.profile.borrow();
                    let layout = self.layout.borrow();
                    let mon = layout.monitor_at(self.selected_monitor_idx.get());
                    match tag {
                        ActionRowTag::Click(id) => {
                            if let Some(cp) = p.click_points.iter().find(|c| c.id == id) {
                                Self::format_click_row(&entry.row, cp, mon, &p.safety, p.mode);
                            }
                        }
                        ActionRowTag::Drag(id) => {
                            if let Some(da) = p.drag_actions.iter().find(|d| d.id == id) {
                                Self::format_drag_row(&entry.row, da, mon, &p.safety, p.mode);
                            }
                        }
                    }
                }
            }
        }
        self.sync_mode_visibility();
        self.sync_run_controls();
        self.overlay_editor.queue_draw();
        self.persist_if_enabled();
    }

    fn sync_run_controls(&self) {
        let (toggle_name, meta_text) = {
            let p = self.profile.borrow();
            let target = if self.profile_uses_cursor_click(&p) {
                "Con trỏ"
            } else {
                "Tọa độ"
            };
            let rep = if p.infinite_run {
                "∞".to_string()
            } else {
                format!("×{}", p.repeat_count)
            };
            (
                p.toggle_hotkey.display_name(),
                format!("{} • {target} • {rep}", p.mode.display_name()),
            )
        };
        let state = self.visual_state.get();

        self.mode_meta_pill.set_text(&meta_text);

        self.status_pill.remove_css_class("status-pill-idle");
        self.status_pill.remove_css_class("status-pill-running");
        self.status_pill.remove_css_class("status-pill-emergency");

        self.action_dock.remove_css_class("action-dock-running");
        self.action_dock.remove_css_class("action-dock-emergency");

        match state {
            RunVisualState::Idle => {
                self.status_pill.set_text("● Đang chờ");
                self.status_pill.add_css_class("status-pill-idle");
                self.toggle_btn
                    .set_label(&format!("Bắt đầu ngay ({toggle_name})"));
                self.toggle_btn.remove_css_class("destructive-action");
                self.toggle_btn.add_css_class("suggested-action");
                self.edit_overlay_btn.set_sensitive(true);
            }
            RunVisualState::Running => {
                self.status_pill.set_text("● Đang chạy");
                self.status_pill.add_css_class("status-pill-running");
                self.action_dock.add_css_class("action-dock-running");
                self.toggle_btn
                    .set_label(&format!("Dừng lại ({toggle_name})"));
                self.toggle_btn.remove_css_class("suggested-action");
                self.toggle_btn.add_css_class("destructive-action");
                self.edit_overlay_btn.set_sensitive(false);
            }
            RunVisualState::EmergencyStopped => {
                self.status_pill.set_text("● Dừng khẩn cấp");
                self.status_pill.add_css_class("status-pill-emergency");
                self.action_dock.add_css_class("action-dock-emergency");
                self.toggle_btn
                    .set_label(&format!("Bắt đầu ngay ({toggle_name})"));
                self.toggle_btn.remove_css_class("destructive-action");
                self.toggle_btn.add_css_class("suggested-action");
                self.edit_overlay_btn.set_sensitive(true);
            }
        }

        self.sync_tray_state();
    }

    fn sync_monitor_config(&self) {
        let p = self.profile.borrow().clone();
        let mut cfg = self.monitor_config.lock().unwrap_or_else(|e| e.into_inner());
        cfg.toggle_hotkey = p.toggle_hotkey;
        cfg.emergency_hotkey = p.safety.emergency_stop_hotkey;
        cfg.stop_on_real_mouse_move = p.safety.stop_on_real_mouse_move;
        cfg.mouse_move_threshold = p.safety.mouse_move_threshold;
    }

    fn save_current_profile(&self) {
        let prof = self.profile.borrow().clone();
        match save_profile_to_dir(&prof) {
            Ok(path) => {
                *self.current_profile_path.borrow_mut() = Some(path.clone());
                let mut st = load_app_state();
                st.last_profile_file = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string());
                st.ephemeral_mode = self.ephemeral_mode.get();
                st.run_in_background = self.run_in_background.get();
                st.auto_hide_on_start = self.auto_hide_on_start.get();
                let _ = save_app_state(&st);
                self.refresh_profile_dropdown();
                self.show_toast(&format!("Đã lưu cấu hình '{}'.", prof.name));
            }
            Err(e) => self.show_toast(&format!("Lỗi lưu cấu hình: {e}")),
        }
    }

    fn persist_if_enabled(&self) {
        if self.ephemeral_mode.get() {
            return;
        }
        let prof = self.profile.borrow().clone();
        let existing_path = self.current_profile_path.borrow().clone();
        let created_new = existing_path.is_none();
        let saved_res = if let Some(path) = existing_path {
            save_profile_to_path(&prof, &path).map(|_| path)
        } else {
            save_profile_to_dir(&prof).map_err(|e| e.to_string())
        };

        if let Ok(path) = saved_res {
            *self.current_profile_path.borrow_mut() = Some(path.clone());
            if created_new {
                let mut app_state = load_app_state();
                app_state.ephemeral_mode = false;
                app_state.run_in_background = self.run_in_background.get();
                app_state.auto_hide_on_start = self.auto_hide_on_start.get();
                app_state.last_profile_file = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string());
                let _ = save_app_state(&app_state);
                self.refresh_profile_dropdown();
            }
        }
    }

    fn stop_automation(&self) {
        self.mouse_stop_armed.store(false, Ordering::Release);
        self.stop_flag.store(true, Ordering::SeqCst);
        let (lock, cv) = &*self.stop_wake;
        let mut woken = lock.lock().unwrap_or_else(|e| e.into_inner());
        *woken = true;
        cv.notify_all();
    }

    fn start_automation(&self, trigger: StartTrigger) {
        if self.is_running.load(Ordering::Acquire) {
            return;
        }
        // Clear stop_flag BEFORE publishing is_running=true so any immediate F6/F8 press
        // right after Start is never lost or overwritten by engine_worker.
        self.stop_flag.store(false, Ordering::SeqCst);
        self.mouse_stop_armed.store(false, Ordering::Release);
        if self
            .is_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let overlay_was_open = self.overlay_editor.is_visible();
        self.overlay_editor.hide();

        let prof = self.profile.borrow().clone();
        let uses_cursor = self.profile_uses_cursor_click(&prof);

        let mut window_hidden_now = false;
        if trigger == StartTrigger::UiButton && (self.auto_hide_on_start.get() || uses_cursor) {
            self.hide_to_background(false);
            window_hidden_now = true;
        }

        let start_delay_ms = match trigger {
            StartTrigger::Hotkey => {
                if overlay_was_open {
                    180
                } else {
                    25
                }
            }
            StartTrigger::UiButton => {
                if window_hidden_now || overlay_was_open {
                    180
                } else {
                    40
                }
            }
            StartTrigger::TrayMenu => {
                if uses_cursor || overlay_was_open {
                    260
                } else {
                    60
                }
            }
        };

        let layout = self.layout.borrow().clone();
        let mon_idx = self.selected_monitor_idx.get();

        if let Some(engine) = self.engine.borrow().as_ref() {
            engine.start(prof, layout, mon_idx, start_delay_ms);
        } else {
            self.is_running.store(false, Ordering::Release);
        }
    }

    fn open_overlay(&self, safety_mode: bool, activation_token: Option<&str>) {
        if self.is_running.load(Ordering::Acquire) {
            self.show_toast("Hãy dừng chạy trước khi chỉnh điểm.");
            return;
        }
        self.overlay_open_point_count
            .set(self.profile.borrow().click_points.len());
        let mon_idx = self.selected_monitor_idx.get() as u32;
        let gdk_mon = gdk::Display::default()
            .and_then(|d| d.monitors().item(mon_idx))
            .and_then(|obj| obj.downcast::<gdk::Monitor>().ok());
        self.overlay_editor
            .open_on_monitor(gdk_mon.as_ref(), safety_mode, activation_token);
    }

    fn begin_hotkey_capture(&self, target: CaptureTarget) {
        let already = self.capture_target.get();
        if already == Some(target) {
            self.capture_target.set(None);
            {
                let mut cfg = self.monitor_config.lock().unwrap_or_else(|e| e.into_inner());
                cfg.capture_target = None;
            }
            self.toggle_bind_btn.set_label("Đổi phím");
            self.emergency_bind_btn.set_label("Đổi phím");
            return;
        }

        self.capture_target.set(Some(target));
        {
            let mut cfg = self.monitor_config.lock().unwrap_or_else(|e| e.into_inner());
            cfg.capture_target = Some(target);
        }
        match target {
            CaptureTarget::ToggleHotkey => {
                self.toggle_bind_btn.set_label("Nhấn phím... (Hủy)");
                self.emergency_bind_btn.set_label("Đổi phím");
            }
            CaptureTarget::EmergencyStopHotkey => {
                self.emergency_bind_btn.set_label("Nhấn phím... (Hủy)");
                self.toggle_bind_btn.set_label("Đổi phím");
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn connect_signals(
        &self,
        hide_header_btn: &gtk4::Button,
        bg_btn: &gtk4::Button,
        export_btn: &gtk4::Button,
        import_btn: &gtk4::Button,
        add_click_inline_btn: &gtk4::Button,
        add_drag_inline_btn: &gtk4::Button,
        clear_actions_btn: &gtk4::Button,
        pick_region_btn: &gtk4::Button,
    ) {
        // Watch display monitor changes
        if let Some(display) = gdk::Display::default() {
            let c = self.clone();
            display.monitors().connect_items_changed(move |_, _, _, _| {
                c.refresh_monitor_dropdown();
            });
        }

        // Banner dismiss
        {
            let b = self.banner.clone();
            b.connect_button_clicked(move |banner| {
                banner.set_revealed(false);
            });
        }

        // Hide to background buttons
        {
            let c = self.clone();
            hide_header_btn.connect_clicked(move |_| {
                c.hide_to_background(true);
            });
        }
        {
            let c = self.clone();
            bg_btn.connect_clicked(move |_| {
                c.hide_to_background(true);
            });
        }

        // Start/Stop CTA & Overlay buttons
        {
            let c = self.clone();
            self.toggle_btn.connect_clicked(move |_| {
                if c.is_running.load(Ordering::Acquire) {
                    c.stop_automation();
                } else {
                    c.start_automation(StartTrigger::UiButton);
                }
            });
        }
        {
            let c = self.clone();
            self.edit_overlay_btn.connect_clicked(move |_| {
                c.open_overlay(false, None);
            });
        }
        {
            let c = self.clone();
            pick_region_btn.connect_clicked(move |_| {
                c.open_overlay(true, None);
            });
        }

        // Mode segmented buttons
        let bind_mode_btn = |btn: &gtk4::ToggleButton, mode: RunMode| {
            let c = self.clone();
            btn.connect_toggled(move |b| {
                if c.syncing_ui.get() || !b.is_active() {
                    return;
                }
                c.profile.borrow_mut().mode = mode;
                c.sync_mode_visibility();
                c.sync_actions_list();
                c.sync_run_controls();
                c.overlay_editor.queue_draw();
                c.persist_if_enabled();
            });
        };
        bind_mode_btn(&self.mode_btn_continuous, RunMode::Continuous);
        bind_mode_btn(&self.mode_btn_macro, RunMode::Macro);
        bind_mode_btn(&self.mode_btn_hybrid, RunMode::Hybrid);

        // Target segmented buttons (Cursor vs Points)
        let bind_target_btn = |btn: &gtk4::ToggleButton, target: ClickTarget| {
            let c = self.clone();
            btn.connect_toggled(move |b| {
                if c.syncing_ui.get() || !b.is_active() {
                    return;
                }
                c.profile.borrow_mut().click_target = target;
                c.sync_mode_visibility();
                c.sync_actions_list();
                c.sync_run_controls();
                c.persist_if_enabled();
            });
        };
        bind_target_btn(&self.target_btn_cursor, ClickTarget::Cursor);
        bind_target_btn(&self.target_btn_points, ClickTarget::Points);

        // Quick mouse button selector
        let bind_mouse_btn = |btn: &gtk4::ToggleButton, mouse_button: MouseButton| {
            let c = self.clone();
            btn.connect_toggled(move |b| {
                if c.syncing_ui.get() || !b.is_active() {
                    return;
                }
                c.profile.borrow_mut().quick_button = mouse_button;
                c.persist_if_enabled();
            });
        };
        bind_mouse_btn(&self.mouse_btn_left, MouseButton::Left);
        bind_mouse_btn(&self.mouse_btn_right, MouseButton::Right);
        bind_mouse_btn(&self.mouse_btn_middle, MouseButton::Middle);

        // Quick interval spin + live CPS subtitle + presets
        {
            let c = self.clone();
            self.quick_interval_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                let ms = row.value().round().clamp(1.0, 60_000.0) as u64;
                c.profile.borrow_mut().quick_interval_ms = ms;
                c.quick_interval_row
                    .set_subtitle(&format_interval_subtitle(ms));
                c.highlight_speed_presets(ms);
                c.persist_if_enabled();
            });
        }
        for (ms, chip) in &self.preset_buttons {
            let c = self.clone();
            let preset_ms = *ms;
            chip.connect_clicked(move |_| {
                c.quick_interval_row.set_value(preset_ms as f64);
            });
        }

        // Infinite run switch + finite repeat count
        {
            let c = self.clone();
            self.infinite_switch.connect_active_notify(move |sw| {
                if c.syncing_ui.get() {
                    return;
                }
                let inf = sw.is_active();
                {
                    let mut p = c.profile.borrow_mut();
                    p.infinite_run = inf;
                    p.macro_repeat_count = if inf { 0 } else { p.repeat_count.max(1) };
                }
                c.sync_mode_visibility();
                c.sync_run_controls();
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.repeat_count_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                let val = row.value().round().clamp(1.0, 1_000_000.0) as u32;
                {
                    let mut p = c.profile.borrow_mut();
                    p.repeat_count = val;
                    if !p.infinite_run {
                        p.macro_repeat_count = val;
                    }
                }
                c.sync_run_controls();
                c.persist_if_enabled();
            });
        }

        // Background switches
        {
            let c = self.clone();
            self.bg_close_switch.connect_active_notify(move |sw| {
                if c.syncing_ui.get() {
                    return;
                }
                c.run_in_background.set(sw.is_active());
                c.persist_app_state();
            });
        }
        {
            let c = self.clone();
            self.auto_hide_switch.connect_active_notify(move |sw| {
                if c.syncing_ui.get() {
                    return;
                }
                c.auto_hide_on_start.set(sw.is_active());
                c.persist_app_state();
            });
        }

        // Profile dropdown selection
        {
            let c = self.clone();
            self.profile_dropdown.connect_selected_notify(move |dd| {
                if c.syncing_ui.get() {
                    return;
                }
                let sel = dd.selected() as usize;
                if sel == 0 {
                    *c.current_profile_path.borrow_mut() = None;
                    c.delete_profile_btn.set_sensitive(false);
                    let mut st = load_app_state();
                    st.last_profile_file = None;
                    let _ = save_app_state(&st);
                    return;
                }
                let entry_opt = c.saved_entries.borrow().get(sel - 1).cloned();
                if let Some(entry) = entry_opt {
                    match load_profile_from_path(&entry.path) {
                        Ok(loaded) => {
                            *c.profile.borrow_mut() = loaded;
                            *c.current_profile_path.borrow_mut() = Some(entry.path.clone());
                            c.delete_profile_btn.set_sensitive(true);
                            let mut st = load_app_state();
                            st.last_profile_file = Some(entry.file_name);
                            let _ = save_app_state(&st);
                            c.sync_ui_from_profile();
                            c.show_toast("Đã tải cấu hình.");
                        }
                        Err(err) => {
                            c.show_toast(&err);
                        }
                    }
                }
            });
        }

        // Save / Delete / Export / Import profile
        {
            let c = self.clone();
            self.save_btn.connect_clicked(move |_| {
                c.save_current_profile();
            });
        }
        {
            let c = self.clone();
            self.delete_profile_btn.connect_clicked(move |_| {
                let path_opt = c.current_profile_path.borrow_mut().take();
                if let Some(path) = path_opt {
                    if let Err(e) = delete_profile_file(&path) {
                        c.show_toast(&format!("Không xóa được: {e}"));
                        return;
                    }
                    let mut st = load_app_state();
                    st.last_profile_file = None;
                    let _ = save_app_state(&st);
                    c.refresh_profile_dropdown();
                    c.show_toast("Đã xóa cấu hình.");
                }
            });
        }
        {
            let c = self.clone();
            export_btn.connect_clicked(move |_| {
                let dialog = gtk4::FileDialog::new();
                dialog.set_title("Xuất cấu hình JSON");
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("JSON (*.json)"));
                filter.add_pattern("*.json");
                let filters = gio::ListStore::new::<gtk4::FileFilter>();
                filters.append(&filter);
                dialog.set_filters(Some(&filters));
                let slug = crate::storage::sanitize_slug(&c.profile.borrow().name);
                dialog.set_initial_name(Some(&format!("{slug}.json")));
                if let Ok(dir) = std::fs::canonicalize(profiles_dir()) {
                    dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
                }

                let c2 = c.clone();
                dialog.save(Some(&c.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            let prof = c2.profile.borrow().clone();
                            match save_profile_to_path(&prof, &path) {
                                Ok(()) => c2.show_toast(&format!(
                                    "Đã xuất JSON: {}",
                                    path.file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("profile.json")
                                )),
                                Err(err) => c2.show_toast(&err),
                            }
                        }
                    }
                });
            });
        }
        {
            let c = self.clone();
            import_btn.connect_clicked(move |_| {
                let dialog = gtk4::FileDialog::new();
                dialog.set_title("Nhập cấu hình JSON");
                let filter = gtk4::FileFilter::new();
                filter.set_name(Some("JSON (*.json)"));
                filter.add_pattern("*.json");
                let filters = gio::ListStore::new::<gtk4::FileFilter>();
                filters.append(&filter);
                dialog.set_filters(Some(&filters));

                let c2 = c.clone();
                dialog.open(Some(&c.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            match load_profile_from_path(&path) {
                                Ok(loaded) => {
                                    *c2.profile.borrow_mut() = loaded;
                                    *c2.current_profile_path.borrow_mut() = None;
                                    c2.refresh_profile_dropdown();
                                    c2.sync_ui_from_profile();
                                    c2.persist_if_enabled();
                                    c2.show_toast("Đã nhập cấu hình từ tệp JSON.");
                                }
                                Err(err) => c2.show_toast(&err),
                            }
                        }
                    }
                });
            });
        }

        // Profile fields
        {
            let c = self.clone();
            self.name_row.connect_changed(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                let text = row.text().to_string();
                c.profile.borrow_mut().name = text;
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.monitor_row.connect_selected_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                let idx = row.selected() as usize;
                c.selected_monitor_idx.set(idx);
                let conn = c.layout.borrow().monitor_at(idx).connector.clone();
                c.profile.borrow_mut().target_monitor = Some(conn);
                c.sync_actions_list();
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.jitter_pct_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                c.profile.borrow_mut().global_jitter_percent =
                    row.value().round().clamp(0.0, 50.0) as u8;
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.hold_ms_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                c.profile.borrow_mut().click_hold_ms =
                    row.value().round().clamp(1.0, 2_000.0) as u64;
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.macro_delay_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                c.profile.borrow_mut().macro_loop_delay_ms = row.value().round().max(0.0) as u64;
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.hybrid_interval_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                c.profile.borrow_mut().hybrid_macro_interval_secs = row.value().max(0.5);
                c.overlay_editor.queue_draw();
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.hybrid_jitter_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                c.profile.borrow_mut().hybrid_macro_jitter_secs = row.value().max(0.0);
                c.persist_if_enabled();
            });
        }

        // Inline action additions
        {
            let c = self.clone();
            add_click_inline_btn.connect_clicked(move |_| {
                let mon = c
                    .layout
                    .borrow()
                    .monitor_at(c.selected_monitor_idx.get())
                    .clone();
                {
                    let mut p = c.profile.borrow_mut();
                    let id = p.next_id();
                    let order = p.next_order();
                    let is_first = p.click_points.is_empty();
                    let offset = ((p.click_points.len() as f64) * 28.0) % 160.0;
                    let x = (mon.width as f64 * 0.5 + offset).clamp(20.0, mon.width as f64 - 20.0);
                    let y = (mon.height as f64 * 0.5).clamp(20.0, mon.height as f64 - 20.0);
                    let mut cp = ClickPoint::new(id, order, x.round(), y.round(), is_first);
                    cp.button = p.quick_button;
                    cp.interval_ms = p.quick_interval_ms.clamp(1, 60_000);
                    p.click_points.push(cp);
                }
                c.sync_mode_visibility();
                c.sync_actions_list();
                c.sync_run_controls();
                c.overlay_editor.queue_draw();
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            add_drag_inline_btn.connect_clicked(move |_| {
                let mon = c
                    .layout
                    .borrow()
                    .monitor_at(c.selected_monitor_idx.get())
                    .clone();
                {
                    let mut p = c.profile.borrow_mut();
                    let id = p.next_id();
                    let order = p.next_order();
                    let sx = (mon.width as f64 * 0.5 - 140.0).max(20.0).round();
                    let ex = (mon.width as f64 * 0.5 + 140.0)
                        .min(mon.width as f64 - 20.0)
                        .round();
                    let y = (mon.height as f64 * 0.5).round();
                    p.drag_actions
                        .push(DragAction::new(id, order, sx, y, ex, y));
                }
                c.sync_mode_visibility();
                c.sync_actions_list();
                c.sync_run_controls();
                c.overlay_editor.queue_draw();
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            clear_actions_btn.connect_clicked(move |_| {
                {
                    let mut p = c.profile.borrow_mut();
                    p.click_points.clear();
                    p.drag_actions.clear();
                }
                c.sync_mode_visibility();
                c.sync_actions_list();
                c.sync_run_controls();
                c.overlay_editor.queue_draw();
                c.persist_if_enabled();
            });
        }

        // Hotkey capture & Ephemeral switch
        {
            let c = self.clone();
            self.toggle_bind_btn.connect_clicked(move |_| {
                c.begin_hotkey_capture(CaptureTarget::ToggleHotkey);
            });
        }
        {
            let c = self.clone();
            self.emergency_bind_btn.connect_clicked(move |_| {
                c.begin_hotkey_capture(CaptureTarget::EmergencyStopHotkey);
            });
        }
        {
            let c = self.clone();
            self.ephemeral_switch.connect_active_notify(move |sw| {
                if c.syncing_ui.get() {
                    return;
                }
                let eph = sw.is_active();
                c.ephemeral_mode.set(eph);
                c.persist_app_state();
                if !eph {
                    c.persist_if_enabled();
                }
            });
        }

        // Safety controls
        {
            let c = self.clone();
            self.mouse_stop_switch.connect_active_notify(move |sw| {
                if c.syncing_ui.get() {
                    return;
                }
                let active = sw.is_active();
                c.profile.borrow_mut().safety.stop_on_real_mouse_move = active;
                c.mouse_threshold_row.set_sensitive(active);
                c.sync_monitor_config();
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.mouse_threshold_row.connect_value_notify(move |row| {
                if c.syncing_ui.get() {
                    return;
                }
                c.profile.borrow_mut().safety.mouse_move_threshold =
                    row.value().clamp(30.0, 600.0);
                c.sync_monitor_config();
                c.persist_if_enabled();
            });
        }
        {
            let c = self.clone();
            self.clamp_switch.connect_active_notify(move |sw| {
                if c.syncing_ui.get() {
                    return;
                }
                let active = sw.is_active();
                c.profile.borrow_mut().safety.clamp_enabled = active;
                c.sync_safety_region_label();
                c.sync_actions_list();
                c.overlay_editor.queue_draw();
                c.persist_if_enabled();
            });
        }

        // Close request: hide to background by default, or quit cleanly when requested
        {
            let c = self.clone();
            self.window.connect_close_request(move |_| {
                if c.quitting.get() || !c.run_in_background.get() {
                    c.quitting.set(true);
                    c.shutdown_all();
                    c.app.quit();
                    glib::Propagation::Proceed
                } else {
                    c.hide_to_background(true);
                    glib::Propagation::Stop
                }
            });
        }
    }

    fn spawn_event_loops(
        &self,
        evdev_rx: async_channel::Receiver<EvdevEvent>,
        engine_rx: async_channel::Receiver<EngineEvent>,
    ) {
        let c1 = self.clone();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(ev) = evdev_rx.recv().await {
                match ev {
                    EvdevEvent::StartRequested => {
                        if !c1.is_running.load(Ordering::Acquire) {
                            c1.start_automation(StartTrigger::Hotkey);
                        }
                    }
                    EvdevEvent::StopRequested => {
                        c1.stop_automation();
                    }
                    EvdevEvent::EmergencyStop(reason) => {
                        c1.visual_state.set(RunVisualState::EmergencyStopped);
                        c1.sync_run_controls();
                        let msg = match reason {
                            StopReason::EmergencyHotkey => {
                                "Đã DỪNG KHẨN CẤP bằng phím tắt!".to_string()
                            }
                            StopReason::RealMouseMoved(dist) => format!(
                                "Đã TỰ DỪNG: chuột thật di chuyển mạnh ({dist:.0} px)."
                            ),
                        };
                        c1.banner.set_title(&msg);
                        c1.banner.set_revealed(true);
                        c1.show_toast(&msg);
                        if !c1.window.is_visible() {
                            c1.send_desktop_notification(
                                "emergency-stop",
                                "AutoClickOnWayland — Đã dừng khẩn cấp",
                                &msg,
                            );
                        }
                    }
                    EvdevEvent::HotkeyCaptured { target, binding } => {
                        c1.capture_target.set(None);
                        c1.toggle_bind_btn.set_label("Đổi phím");
                        c1.emergency_bind_btn.set_label("Đổi phím");

                        let duplicate = {
                            let p = c1.profile.borrow();
                            match target {
                                CaptureTarget::ToggleHotkey => {
                                    binding == p.safety.emergency_stop_hotkey
                                }
                                CaptureTarget::EmergencyStopHotkey => binding == p.toggle_hotkey,
                            }
                        };

                        if duplicate {
                            c1.show_toast("Phím tắt trùng với phím dừng/bật còn lại!");
                            continue;
                        }

                        {
                            let mut p = c1.profile.borrow_mut();
                            match target {
                                CaptureTarget::ToggleHotkey => {
                                    p.toggle_hotkey = binding.clone();
                                }
                                CaptureTarget::EmergencyStopHotkey => {
                                    p.safety.emergency_stop_hotkey = binding.clone();
                                }
                            }
                        }

                        c1.toggle_key_badge
                            .set_text(&c1.profile.borrow().toggle_hotkey.display_name());
                        c1.emergency_key_badge.set_text(
                            &c1.profile
                                .borrow()
                                .safety
                                .emergency_stop_hotkey
                                .display_name(),
                        );
                        c1.sync_run_controls();
                        c1.sync_monitor_config();
                        c1.persist_if_enabled();
                        c1.show_toast(&format!("Đã gán phím: {}", binding.display_name()));
                    }
                }
            }
        });

        let c2 = self.clone();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(ev) = engine_rx.recv().await {
                match ev {
                    EngineEvent::Started => {
                        c2.visual_state.set(RunVisualState::Running);
                        c2.banner.set_revealed(false);
                        let zero_stats = "0 click • 0 kéo • 0 vòng".to_string();
                        *c2.last_stats_text.borrow_mut() = zero_stats.clone();
                        c2.stats_label.set_text(&zero_stats);
                        c2.sync_run_controls();
                    }
                    EngineEvent::Stats {
                        clicks,
                        drags,
                        cycles,
                    } => {
                        let text = format!("{clicks} click • {drags} kéo • {cycles} vòng");
                        *c2.last_stats_text.borrow_mut() = text.clone();
                        c2.stats_label.set_text(&text);
                        c2.sync_tray_state();
                    }
                    EngineEvent::Stopped {
                        completed_naturally,
                    } => {
                        if c2.visual_state.get() != RunVisualState::EmergencyStopped {
                            c2.visual_state.set(RunVisualState::Idle);
                        }
                        c2.sync_run_controls();
                        if completed_naturally {
                            c2.show_toast("Đã hoàn thành số lần chạy.");
                        }
                    }
                    EngineEvent::Error(err) => {
                        c2.visual_state.set(RunVisualState::Idle);
                        c2.sync_run_controls();
                        c2.banner.set_title(&err);
                        c2.banner.set_revealed(true);
                        c2.show_toast(&err);
                        if !c2.window.is_visible() {
                            c2.send_desktop_notification(
                                "engine-error",
                                "AutoClickOnWayland — Không thể chạy",
                                &err,
                            );
                        }
                    }
                }
            }
        });
    }
    #[cfg(test)]
    pub(crate) fn verify_narrow_layout_and_clean_close_exit() {
        use std::time::Duration;

        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();

        let exited_via_close = Rc::new(Cell::new(false));
        let exited_flag = Rc::clone(&exited_via_close);
        let measured_widths = Rc::new(RefCell::new(None::<(i32, i32, i32)>));
        let widths_out = Rc::clone(&measured_widths);

        app.connect_startup(|_| {
            crate::ui::install_app_css();
        });

        app.connect_activate(move |app| {
            let ctrl = MainWindowController::build(app);
            // Prevent any config mutation in test
            ctrl.ephemeral_mode.set(true);
            ctrl.run_in_background.set(false);

            let (win_min, _, _, _) = ctrl.window.measure(gtk4::Orientation::Horizontal, -1);
            let (dock_min, _, _, _) = ctrl.action_dock.measure(gtk4::Orientation::Horizontal, -1);
            let (presets_min, _, _, _) =
                ctrl.presets_row.measure(gtk4::Orientation::Horizontal, -1);
            *widths_out.borrow_mut() = Some((win_min, dock_min, presets_min));

            ctrl.show_window();

            let win_c = ctrl.window.clone();
            glib::timeout_add_local_once(Duration::from_millis(120), move || {
                win_c.close();
            });

            // Failsafe timeout: if overlay window kept app alive as zombie, fail the test.
            let app_c = app.clone();
            let ex_c = Rc::clone(&exited_flag);
            glib::timeout_add_local_once(Duration::from_millis(1_500), move || {
                ex_c.set(false);
                app_c.quit();
            });

            exited_flag.set(true);
        });

        app.run_with_args::<&str>(&[]);

        let (win_min, dock_min, presets_min) = measured_widths
            .borrow()
            .expect("main window must be measured");
        assert!(
            win_min <= 440,
            "window min width {win_min} exceeds 440px narrow budget"
        );
        assert!(
            dock_min <= 420,
            "action_dock min width {dock_min} exceeds 420px narrow budget"
        );
        assert!(
            presets_min <= 400,
            "presets_row min width {presets_min} exceeds 400px narrow budget"
        );
        assert!(
            exited_via_close.get(),
            "closing main window with run_in_background=false must exit app cleanly without zombie"
        );
    }
}

fn profile_uses_cursor_click_for(p: &Profile) -> bool {
    match p.mode {
        RunMode::Continuous => p.click_target == ClickTarget::Cursor || p.click_points.is_empty(),
        RunMode::Macro => p.click_points.is_empty() && p.drag_actions.is_empty(),
        RunMode::Hybrid => {
            let has_any = !p.click_points.is_empty() || !p.drag_actions.is_empty();
            let has_bg = p
                .click_points
                .iter()
                .any(|c| c.enabled && c.hybrid_role == HybridRole::Background);
            let has_periodic = p.drag_actions.iter().any(|d| d.enabled)
                || p.click_points
                    .iter()
                    .any(|c| c.enabled && c.hybrid_role == HybridRole::PeriodicMacro);
            !has_any || (!has_bg && has_periodic)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_uses_cursor_click_matches_engine_rules() {
        // Default Mode 1 (Continuous, Cursor, 0 points) -> true
        let mut p = Profile::default();
        assert!(profile_uses_cursor_click_for(&p));

        // Mode 1 Points with 0 points -> falls back to cursor (true)
        p.click_target = ClickTarget::Points;
        assert!(profile_uses_cursor_click_for(&p));

        // Mode 1 Points with 1 point -> false
        p.click_points.push(ClickPoint::new(1, 1, 100.0, 100.0, true));
        assert!(!profile_uses_cursor_click_for(&p));

        // Mode 1 Cursor with 1 point -> true (Cursor overrides points)
        p.click_target = ClickTarget::Cursor;
        assert!(profile_uses_cursor_click_for(&p));

        // Mode 2 Macro: empty -> cursor, with action -> false
        p.mode = RunMode::Macro;
        assert!(!profile_uses_cursor_click_for(&p));
        p.click_points.clear();
        assert!(profile_uses_cursor_click_for(&p));

        // Mode 3 Hybrid: empty -> cursor
        p.mode = RunMode::Hybrid;
        assert!(profile_uses_cursor_click_for(&p));

        // Mode 3 Hybrid: only enabled drag -> cursor clicks in background
        p.drag_actions
            .push(DragAction::new(1, 1, 100.0, 100.0, 300.0, 100.0));
        assert!(profile_uses_cursor_click_for(&p));

        // Mode 3 Hybrid: all items disabled -> NOT cursor (engine reports explicit error)
        p.drag_actions[0].enabled = false;
        assert!(!profile_uses_cursor_click_for(&p));

        // Mode 3 Hybrid: enabled background click point -> coordinates (not cursor)
        p.click_points.push(ClickPoint::new(2, 2, 100.0, 100.0, true));
        assert!(!profile_uses_cursor_click_for(&p));
    }
}
