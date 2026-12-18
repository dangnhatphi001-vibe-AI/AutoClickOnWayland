use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::variant::{ObjectPath, ToVariant};

const SNI_OBJECT_PATH: &str = "/StatusNotifierItem";
const MENU_OBJECT_PATH: &str = "/MenuBar";
const WATCHER_BUS_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_OBJECT_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_INTERFACE: &str = "org.kde.StatusNotifierWatcher";

const MENU_ID_ROOT: i32 = 0;
const MENU_ID_STATUS: i32 = 1;
const MENU_ID_INFO: i32 = 2;
const MENU_ID_SEP_1: i32 = 3;
const MENU_ID_TOGGLE_RUN: i32 = 10;
const MENU_ID_TOGGLE_WINDOW: i32 = 11;
const MENU_ID_OVERLAY: i32 = 12;
const MENU_ID_SEP_2: i32 = 13;
const MENU_ID_QUIT: i32 = 20;

const SNI_INTROSPECTION_XML: &str = r#"
<node>
  <interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="i" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="OverlayIconName" type="s" access="read"/>
    <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionMovieName" type="s" access="read"/>

    <method name="ContextMenu">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="Activate">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="ProvideXdgActivationToken">
      <arg name="token" type="s" direction="in"/>
    </method>
    <method name="SecondaryActivate">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="XAyatanaSecondaryActivate">
      <arg name="timestamp" type="u" direction="in"/>
    </method>
    <method name="Scroll">
      <arg name="delta" type="i" direction="in"/>
      <arg name="orientation" type="s" direction="in"/>
    </method>

    <signal name="NewTitle"/>
    <signal name="NewIcon"/>
    <signal name="NewAttentionIcon"/>
    <signal name="NewOverlayIcon"/>
    <signal name="NewStatus">
      <arg name="status" type="s"/>
    </signal>
  </interface>
</node>
"#;

const DBUSMENU_INTROSPECTION_XML: &str = r#"
<node>
  <interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>

    <method name="GetLayout">
      <arg type="i" name="parentId" direction="in"/>
      <arg type="i" name="recursionDepth" direction="in"/>
      <arg type="as" name="propertyNames" direction="in"/>
      <arg type="u" name="revision" direction="out"/>
      <arg type="(ia{sv}av)" name="layout" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg type="ai" name="ids" direction="in"/>
      <arg type="as" name="propertyNames" direction="in"/>
      <arg type="a(ia{sv})" name="properties" direction="out"/>
    </method>
    <method name="GetProperty">
      <arg type="i" name="id" direction="in"/>
      <arg type="s" name="name" direction="in"/>
      <arg type="v" name="value" direction="out"/>
    </method>
    <method name="Event">
      <arg type="i" name="id" direction="in"/>
      <arg type="s" name="eventId" direction="in"/>
      <arg type="v" name="data" direction="in"/>
      <arg type="u" name="timestamp" direction="in"/>
    </method>
    <method name="EventGroup">
      <arg type="a(isvu)" name="events" direction="in"/>
      <arg type="ai" name="idErrors" direction="out"/>
    </method>
    <method name="AboutToShow">
      <arg type="i" name="id" direction="in"/>
      <arg type="b" name="needUpdate" direction="out"/>
    </method>
    <method name="AboutToShowGroup">
      <arg type="ai" name="ids" direction="in"/>
      <arg type="ai" name="updatesNeeded" direction="out"/>
      <arg type="ai" name="idErrors" direction="out"/>
    </method>

    <signal name="ItemsPropertiesUpdated">
      <arg type="a(ia{sv})" name="updatedProps"/>
      <arg type="a(ias)" name="removedProps"/>
    </signal>
    <signal name="LayoutUpdated">
      <arg type="u" name="revision"/>
      <arg type="i" name="parent"/>
    </signal>
    <signal name="ItemActivationRequested">
      <arg type="i" name="id"/>
      <arg type="u" name="timestamp"/>
    </signal>
  </interface>
</node>
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatus {
    Idle,
    Running,
    EmergencyStopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCommand {
    ToggleWindow { activation_token: Option<String> },
    ToggleAutomation,
    OpenOverlay { activation_token: Option<String> },
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraySnapshot {
    pub status: TrayStatus,
    pub window_visible: bool,
    pub toggle_hotkey: String,
    pub mode_summary: String,
    pub stats_summary: String,
}

impl Default for TraySnapshot {
    fn default() -> Self {
        Self {
            status: TrayStatus::Idle,
            window_visible: true,
            toggle_hotkey: "F6".to_string(),
            mode_summary: "Auto Click (Con trỏ) • Vô hạn".to_string(),
            stats_summary: "0 click • 0 kéo • 0 vòng".to_string(),
        }
    }
}

struct TraySharedState {
    snapshot: TraySnapshot,
    revision: u32,
    stats_dirty: bool,
    pending_activation_token: Option<String>,
}

impl TraySharedState {
    fn new(snapshot: TraySnapshot) -> Self {
        Self {
            snapshot,
            revision: 1,
            stats_dirty: false,
            pending_activation_token: None,
        }
    }

    fn set_activation_token(&mut self, token: String) {
        if !token.is_empty() {
            self.pending_activation_token = Some(token);
        }
    }

    fn take_activation_token(&mut self) -> Option<String> {
        self.pending_activation_token.take()
    }

    /// Returns `(status_changed, structural_changed)` so high-frequency stats ticks
    /// do not spam DBus `LayoutUpdated` signals while the menu is open.
    fn apply_update(&mut self, next: TraySnapshot) -> (bool, bool) {
        if self.snapshot == next {
            return (false, false);
        }
        let status_changed = self.snapshot.status != next.status;
        let structural_changed = status_changed
            || self.snapshot.window_visible != next.window_visible
            || self.snapshot.toggle_hotkey != next.toggle_hotkey
            || self.snapshot.mode_summary != next.mode_summary;
        let stats_changed = self.snapshot.stats_summary != next.stats_summary;

        self.snapshot = next;
        if structural_changed {
            self.revision = self.revision.wrapping_add(1).max(1);
            self.stats_dirty = false;
        } else if stats_changed {
            self.stats_dirty = true;
        }
        (status_changed, structural_changed)
    }
}

struct TrayHandles {
    connection: gio::DBusConnection,
    sni_reg: Option<gio::RegistrationId>,
    menu_reg: Option<gio::RegistrationId>,
    watcher_id: Option<gio::WatcherId>,
}

#[derive(Clone)]
pub struct TrayController {
    shared: Rc<RefCell<TraySharedState>>,
    handles: Rc<RefCell<Option<TrayHandles>>>,
}

impl TrayController {
    pub fn start(
        initial: TraySnapshot,
        on_command: Rc<dyn Fn(TrayCommand)>,
    ) -> Option<Self> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;

        let sni_node = gio::DBusNodeInfo::for_xml(SNI_INTROSPECTION_XML).ok()?;
        let sni_iface = sni_node.lookup_interface("org.kde.StatusNotifierItem")?;

        let menu_node = gio::DBusNodeInfo::for_xml(DBUSMENU_INTROSPECTION_XML).ok()?;
        let menu_iface = menu_node.lookup_interface("com.canonical.dbusmenu")?;

        let shared = Rc::new(RefCell::new(TraySharedState::new(initial)));

        let sni_reg = {
            let shared_method = Rc::clone(&shared);
            let shared_prop = Rc::clone(&shared);
            let cmd_cb = Rc::clone(&on_command);
            connection
                .register_object(SNI_OBJECT_PATH, &sni_iface)
                .method_call(move |_conn, _sender, _path, _iface, method, params, inv| {
                    let pending_cmd = match method {
                        "ProvideXdgActivationToken" => {
                            if let Some(tok) = params.child_value(0).get::<String>() {
                                shared_method.borrow_mut().set_activation_token(tok);
                            }
                            None
                        }
                        "Activate" => {
                            let activation_token =
                                shared_method.borrow_mut().take_activation_token();
                            Some(TrayCommand::ToggleWindow { activation_token })
                        }
                        "SecondaryActivate" | "XAyatanaSecondaryActivate" => {
                            let _ = shared_method.borrow_mut().take_activation_token();
                            Some(TrayCommand::ToggleAutomation)
                        }
                        "ContextMenu" | "Scroll" => None,
                        _ => None,
                    };
                    // Reply to D-Bus BEFORE invoking UI/quit callbacks so GNOME Shell never blocks
                    // or sees a dropped reply on Quit.
                    inv.return_value(None);
                    if let Some(cmd) = pending_cmd {
                        let cb = Rc::clone(&cmd_cb);
                        glib::idle_add_local_once(move || {
                            cb(cmd);
                        });
                    }
                })
                .property(move |_conn, _sender, _path, _iface, prop_name| {
                    let st = shared_prop.borrow();
                    sni_property_variant(&st.snapshot, prop_name)
                })
                .build()
                .ok()?
        };

        let menu_reg = {
            let shared_method = Rc::clone(&shared);
            let cmd_cb = Rc::clone(&on_command);
            connection
                .register_object(MENU_OBJECT_PATH, &menu_iface)
                .method_call(move |_conn, _sender, _path, _iface, method, params, inv| {
                    handle_dbusmenu_call(&shared_method, &cmd_cb, method, &params, inv);
                })
                .property(move |_conn, _sender, _path, _iface, prop_name| {
                    match prop_name {
                        "Version" => 3u32.to_variant(),
                        "TextDirection" => "ltr".to_variant(),
                        "Status" => "normal".to_variant(),
                        "IconThemePath" => Vec::<String>::new().to_variant(),
                        _ => "".to_variant(),
                    }
                })
                .build()
                .ok()?
        };

        // bus_watch_name_on_connection fires name_appeared immediately if StatusNotifierWatcher
        // is already running AND re-registers automatically if GNOME Shell reloads.
        let watcher_id = gio::bus_watch_name_on_connection(
            &connection,
            WATCHER_BUS_NAME,
            gio::BusNameWatcherFlags::NONE,
            |conn, _name, _owner| {
                register_with_watcher(&conn);
            },
            |_conn, _name| {},
        );

        Some(Self {
            shared,
            handles: Rc::new(RefCell::new(Some(TrayHandles {
                connection,
                sni_reg: Some(sni_reg),
                menu_reg: Some(menu_reg),
                watcher_id: Some(watcher_id),
            }))),
        })
    }

    pub fn update(&self, snapshot: TraySnapshot) {
        let (status_changed, structural_changed, revision, status_str) = {
            let mut st = self.shared.borrow_mut();
            let (status_changed, structural_changed) = st.apply_update(snapshot);
            let s = sni_status_string(st.snapshot.status);
            (status_changed, structural_changed, st.revision, s)
        };

        if !status_changed && !structural_changed {
            return;
        }

        let handles_guard = self.handles.borrow();
        let Some(handles) = handles_guard.as_ref() else {
            return;
        };

        if status_changed {
            let _ = handles.connection.emit_signal(
                None,
                SNI_OBJECT_PATH,
                "org.kde.StatusNotifierItem",
                "NewTitle",
                None,
            );
            let _ = handles.connection.emit_signal(
                None,
                SNI_OBJECT_PATH,
                "org.kde.StatusNotifierItem",
                "NewIcon",
                None,
            );
            let _ = handles.connection.emit_signal(
                None,
                SNI_OBJECT_PATH,
                "org.kde.StatusNotifierItem",
                "NewStatus",
                Some(&(status_str,).to_variant()),
            );
        }

        if structural_changed {
            let _ = handles.connection.emit_signal(
                None,
                MENU_OBJECT_PATH,
                "com.canonical.dbusmenu",
                "LayoutUpdated",
                Some(&(revision, MENU_ID_ROOT).to_variant()),
            );
        }
    }

    pub fn shutdown(&self) {
        if let Some(mut handles) = self.handles.borrow_mut().take() {
            if let Some(watcher) = handles.watcher_id.take() {
                gio::bus_unwatch_name(watcher);
            }
            if let Some(id) = handles.sni_reg.take() {
                let _ = handles.connection.unregister_object(id);
            }
            if let Some(id) = handles.menu_reg.take() {
                let _ = handles.connection.unregister_object(id);
            }
        }
    }
}

fn register_with_watcher(conn: &gio::DBusConnection) {
    conn.call(
        Some(WATCHER_BUS_NAME),
        WATCHER_OBJECT_PATH,
        WATCHER_INTERFACE,
        "RegisterStatusNotifierItem",
        Some(&(SNI_OBJECT_PATH,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        3_000,
        gio::Cancellable::NONE,
        |_res| {},
    );
}

fn sni_status_string(status: TrayStatus) -> &'static str {
    match status {
        TrayStatus::Idle => "Active",
        TrayStatus::Running => "Active",
        TrayStatus::EmergencyStopped => "NeedsAttention",
    }
}

fn pixmap_array_variant(status: TrayStatus) -> glib::Variant {
    let (w, h, bytes) = render_tray_icon_argb32(status);
    let item = (w, h, bytes).to_variant();
    let ty = glib::VariantTy::new("(iiay)").expect("valid pixmap tuple signature");
    glib::Variant::array_from_iter_with_type(ty, [item])
}

fn empty_pixmap_array_variant() -> glib::Variant {
    let ty = glib::VariantTy::new("(iiay)").expect("valid pixmap tuple signature");
    glib::Variant::array_from_iter_with_type(ty, std::iter::empty::<glib::Variant>())
}

fn sni_property_variant(snapshot: &TraySnapshot, prop_name: &str) -> glib::Variant {
    match prop_name {
        "Category" => "ApplicationStatus".to_variant(),
        "Id" => "io.github.phishadow.AutoClickOnWayland".to_variant(),
        "Title" => match snapshot.status {
            TrayStatus::Idle => "AutoClickOnWayland (Đang chờ)".to_variant(),
            TrayStatus::Running => "AutoClickOnWayland (Đang chạy)".to_variant(),
            TrayStatus::EmergencyStopped => "AutoClickOnWayland (Dừng khẩn cấp)".to_variant(),
        },
        "Status" => sni_status_string(snapshot.status).to_variant(),
        "WindowId" => 0i32.to_variant(),
        "IconThemePath" => "".to_variant(),
        "Menu" => ObjectPath::try_from(MENU_OBJECT_PATH)
            .expect("valid menu object path")
            .to_variant(),
        "ItemIsMenu" => false.to_variant(),
        // Empty IconName makes ubuntu-appindicators use our live status IconPixmap.
        "IconName" => "".to_variant(),
        "IconPixmap" => pixmap_array_variant(snapshot.status),
        "OverlayIconName" => "".to_variant(),
        "OverlayIconPixmap" => empty_pixmap_array_variant(),
        "AttentionIconName" => "".to_variant(),
        "AttentionIconPixmap" => pixmap_array_variant(TrayStatus::EmergencyStopped),
        "AttentionMovieName" => "".to_variant(),
        _ => "".to_variant(),
    }
}

fn map_menu_id_to_command(id: i32, activation_token: Option<String>) -> Option<TrayCommand> {
    match id {
        MENU_ID_TOGGLE_RUN => Some(TrayCommand::ToggleAutomation),
        MENU_ID_TOGGLE_WINDOW => Some(TrayCommand::ToggleWindow { activation_token }),
        MENU_ID_OVERLAY => Some(TrayCommand::OpenOverlay { activation_token }),
        MENU_ID_QUIT => Some(TrayCommand::Quit),
        _ => None,
    }
}

fn menu_item_props(snapshot: &TraySnapshot, id: i32) -> glib::Variant {
    let dict = glib::VariantDict::new(None);
    match id {
        MENU_ID_ROOT => {
            dict.insert("children-display", "submenu");
        }
        MENU_ID_STATUS => {
            let label = match snapshot.status {
                TrayStatus::Idle => format!("● Đang chờ  •  {}", snapshot.stats_summary),
                TrayStatus::Running => format!("● Đang chạy  •  {}", snapshot.stats_summary),
                TrayStatus::EmergencyStopped => {
                    format!("● Dừng khẩn cấp  •  {}", snapshot.stats_summary)
                }
            };
            dict.insert("label", label);
            dict.insert("enabled", false);
            dict.insert("visible", true);
        }
        MENU_ID_INFO => {
            let label = format!(
                "{}  •  Phím: {}",
                snapshot.mode_summary, snapshot.toggle_hotkey
            );
            dict.insert("label", label);
            dict.insert("enabled", false);
            dict.insert("visible", true);
        }
        MENU_ID_SEP_1 | MENU_ID_SEP_2 => {
            dict.insert("type", "separator");
            dict.insert("visible", true);
        }
        MENU_ID_TOGGLE_RUN => {
            let label = if snapshot.status == TrayStatus::Running {
                format!("■ Dừng lại ({})", snapshot.toggle_hotkey)
            } else {
                format!("▶ Bắt đầu ngay ({})", snapshot.toggle_hotkey)
            };
            dict.insert("label", label);
            dict.insert("enabled", true);
            dict.insert("visible", true);
        }
        MENU_ID_TOGGLE_WINDOW => {
            let label = if snapshot.window_visible {
                "Ẩn cửa sổ xuống khay nền"
            } else {
                "Mở bảng điều khiển"
            };
            dict.insert("label", label);
            dict.insert("enabled", true);
            dict.insert("visible", true);
        }
        MENU_ID_OVERLAY => {
            dict.insert("label", "Mở màn hình chỉnh điểm");
            dict.insert("enabled", snapshot.status != TrayStatus::Running);
            dict.insert("visible", true);
        }
        MENU_ID_QUIT => {
            dict.insert("label", "Thoát hoàn toàn");
            dict.insert("enabled", true);
            dict.insert("visible", true);
        }
        _ => {}
    }
    dict.end()
}

fn build_menu_node(snapshot: &TraySnapshot, id: i32, depth: i32) -> glib::Variant {
    let props = menu_item_props(snapshot, id);
    let children_variants: Vec<glib::Variant> = if id == MENU_ID_ROOT && depth != 0 {
        let child_ids = [
            MENU_ID_STATUS,
            MENU_ID_INFO,
            MENU_ID_SEP_1,
            MENU_ID_TOGGLE_RUN,
            MENU_ID_TOGGLE_WINDOW,
            MENU_ID_OVERLAY,
            MENU_ID_SEP_2,
            MENU_ID_QUIT,
        ];
        child_ids
            .into_iter()
            .map(|cid| {
                let child_node = build_menu_node(snapshot, cid, if depth > 0 { depth - 1 } else { -1 });
                glib::Variant::from_variant(&child_node)
            })
            .collect()
    } else {
        Vec::new()
    };

    let children_arr = glib::Variant::array_from_iter_with_type(
        glib::VariantTy::VARIANT,
        children_variants,
    );
    glib::Variant::tuple_from_iter([id.to_variant(), props, children_arr])
}

fn handle_dbusmenu_call(
    shared: &Rc<RefCell<TraySharedState>>,
    on_command: &Rc<dyn Fn(TrayCommand)>,
    method: &str,
    params: &glib::Variant,
    invocation: gio::DBusMethodInvocation,
) {
    match method {
        "GetLayout" => {
            let parent_id = params.child_value(0).get::<i32>().unwrap_or(MENU_ID_ROOT);
            let depth = params.child_value(1).get::<i32>().unwrap_or(-1);
            let mut st = shared.borrow_mut();
            st.stats_dirty = false;
            let layout = build_menu_node(&st.snapshot, parent_id, depth);
            let reply = glib::Variant::tuple_from_iter([st.revision.to_variant(), layout]);
            invocation.return_value(Some(&reply));
        }
        "GetGroupProperties" => {
            let ids = params
                .child_value(0)
                .get::<Vec<i32>>()
                .unwrap_or_default();
            let st = shared.borrow();
            let entries: Vec<glib::Variant> = ids
                .into_iter()
                .map(|id| {
                    let props = menu_item_props(&st.snapshot, id);
                    glib::Variant::tuple_from_iter([id.to_variant(), props])
                })
                .collect();
            let elem_ty = glib::VariantTy::new("(ia{sv})").expect("valid group prop signature");
            let arr = glib::Variant::array_from_iter_with_type(elem_ty, entries);
            let reply = glib::Variant::tuple_from_iter([arr]);
            invocation.return_value(Some(&reply));
        }
        "GetProperty" => {
            let id = params.child_value(0).get::<i32>().unwrap_or(0);
            let name = params.child_value(1).get::<String>().unwrap_or_default();
            let st = shared.borrow();
            let props = menu_item_props(&st.snapshot, id);
            let dict = glib::VariantDict::new(Some(&props));
            let val = dict
                .lookup_value(&name, None)
                .unwrap_or_else(|| "".to_variant());
            let reply = glib::Variant::tuple_from_iter([glib::Variant::from_variant(&val)]);
            invocation.return_value(Some(&reply));
        }
        "Event" => {
            let id = params.child_value(0).get::<i32>().unwrap_or(0);
            let event_id = params.child_value(1).get::<String>().unwrap_or_default();
            let pending_cmd = if event_id == "clicked" {
                let token = shared.borrow_mut().take_activation_token();
                map_menu_id_to_command(id, token)
            } else {
                None
            };
            invocation.return_value(None);
            if let Some(cmd) = pending_cmd {
                let cb = Rc::clone(on_command);
                glib::idle_add_local_once(move || {
                    cb(cmd);
                });
            }
        }
        "EventGroup" => {
            let list = params.child_value(0);
            let n = list.n_children();
            let mut pending_cmds = Vec::new();
            for i in 0..n {
                let ev = list.child_value(i);
                let id = ev.child_value(0).get::<i32>().unwrap_or(0);
                let event_id = ev.child_value(1).get::<String>().unwrap_or_default();
                if event_id == "clicked" {
                    let token = shared.borrow_mut().take_activation_token();
                    if let Some(cmd) = map_menu_id_to_command(id, token) {
                        pending_cmds.push(cmd);
                    }
                }
            }
            let empty_errors = Vec::<i32>::new().to_variant();
            let reply = glib::Variant::tuple_from_iter([empty_errors]);
            invocation.return_value(Some(&reply));
            if !pending_cmds.is_empty() {
                let cb = Rc::clone(on_command);
                glib::idle_add_local_once(move || {
                    for cmd in pending_cmds {
                        cb(cmd);
                    }
                });
            }
        }
        "AboutToShow" => {
            let id = params.child_value(0).get::<i32>().unwrap_or(MENU_ID_ROOT);
            let need_update = {
                let mut st = shared.borrow_mut();
                if id == MENU_ID_ROOT && st.stats_dirty {
                    st.stats_dirty = false;
                    st.revision = st.revision.wrapping_add(1).max(1);
                    true
                } else {
                    false
                }
            };
            let reply = (need_update,).to_variant();
            invocation.return_value(Some(&reply));
        }
        "AboutToShowGroup" => {
            let ids = params
                .child_value(0)
                .get::<Vec<i32>>()
                .unwrap_or_default();
            let mut updates_needed = Vec::new();
            {
                let mut st = shared.borrow_mut();
                if ids.contains(&MENU_ID_ROOT) && st.stats_dirty {
                    st.stats_dirty = false;
                    st.revision = st.revision.wrapping_add(1).max(1);
                    updates_needed.push(MENU_ID_ROOT);
                }
            }
            let empty_errors = Vec::<i32>::new();
            let reply = (updates_needed, empty_errors).to_variant();
            invocation.return_value(Some(&reply));
        }
        _ => {
            invocation.return_value(None);
        }
    }
}

/// Renders a crisp 32x32 ARGB32 (big-endian [A, R, G, B]) tray icon matching StatusNotifierItem spec.
pub fn render_tray_icon_argb32(status: TrayStatus) -> (i32, i32, Vec<u8>) {
    const SIZE: i32 = 32;
    let mut buf = vec![0u8; (SIZE * SIZE * 4) as usize];

    let (ring_r, ring_g, ring_b, dot_r, dot_g, dot_b, fill_alpha) = match status {
        TrayStatus::Idle => (0x35u8, 0x84u8, 0xe4u8, 0xf6u8, 0xf8u8, 0xfcu8, 0.22_f64),
        TrayStatus::Running => (0x2eu8, 0xc2u8, 0x7eu8, 0x8fu8, 0xf0u8, 0xa4u8, 0.42_f64),
        TrayStatus::EmergencyStopped => (0xe0u8, 0x1bu8, 0x24u8, 0xffu8, 0xbeu8, 0x6fu8, 0.36_f64),
    };

    let center = (SIZE as f64 - 1.0) * 0.5;
    let outer_r = 13.0_f64;
    let ring_thickness = 2.8_f64;
    let inner_r = outer_r - ring_thickness;
    let dot_r_px = if status == TrayStatus::Running { 4.8 } else { 3.3 };

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f64 - center;
            let dy = y as f64 - center;
            let dist = dx.hypot(dy);

            let mut out_a = 0.0_f64;
            let mut out_r = 0.0_f64;
            let mut out_g = 0.0_f64;
            let mut out_b = 0.0_f64;

            let blend = |oa: &mut f64,
                         or: &mut f64,
                         og: &mut f64,
                         ob: &mut f64,
                         sr: u8,
                         sg: u8,
                         sb: u8,
                         sa: f64| {
                if sa <= 0.0 {
                    return;
                }
                let sa = sa.clamp(0.0, 1.0);
                let inv = 1.0 - sa;
                let na = sa + (*oa) * inv;
                if na > 1e-6 {
                    *or = ((sr as f64) * sa + (*or) * (*oa) * inv) / na;
                    *og = ((sg as f64) * sa + (*og) * (*oa) * inv) / na;
                    *ob = ((sb as f64) * sa + (*ob) * (*oa) * inv) / na;
                    *oa = na;
                }
            };

            // Subtle dark backdrop disk inside outer radius for contrast on both light/dark panels
            let disk_cov = (outer_r + 0.6 - dist).clamp(0.0, 1.0);
            if disk_cov > 0.0 {
                blend(
                    &mut out_a,
                    &mut out_r,
                    &mut out_g,
                    &mut out_b,
                    0x14,
                    0x18,
                    0x22,
                    0.78 * disk_cov,
                );
                blend(
                    &mut out_a,
                    &mut out_r,
                    &mut out_g,
                    &mut out_b,
                    ring_r,
                    ring_g,
                    ring_b,
                    fill_alpha * disk_cov,
                );
            }

            // Crisp outer status ring
            let ring_outer = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            let ring_inner = (dist - (inner_r - 0.5)).clamp(0.0, 1.0);
            let ring_cov = (ring_outer * ring_inner).clamp(0.0, 1.0);
            if ring_cov > 0.0 {
                blend(
                    &mut out_a,
                    &mut out_r,
                    &mut out_g,
                    &mut out_b,
                    ring_r,
                    ring_g,
                    ring_b,
                    ring_cov,
                );
            }

            // Crosshair ticks (N/S/E/W)
            let on_horiz = dy.abs() <= 1.1 && dx.abs() >= 6.0 && dx.abs() <= 10.2;
            let on_vert = dx.abs() <= 1.1 && dy.abs() >= 6.0 && dy.abs() <= 10.2;
            if on_horiz || on_vert {
                blend(
                    &mut out_a,
                    &mut out_r,
                    &mut out_g,
                    &mut out_b,
                    0xff,
                    0xff,
                    0xff,
                    0.85,
                );
            }

            // Center indicator dot
            let dot_cov = (dot_r_px + 0.6 - dist).clamp(0.0, 1.0);
            if dot_cov > 0.0 {
                blend(
                    &mut out_a,
                    &mut out_r,
                    &mut out_g,
                    &mut out_b,
                    dot_r,
                    dot_g,
                    dot_b,
                    dot_cov,
                );
            }

            let idx = ((y * SIZE + x) * 4) as usize;
            buf[idx] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            buf[idx + 1] = out_r.round().clamp(0.0, 255.0) as u8;
            buf[idx + 2] = out_g.round().clamp(0.0, 255.0) as u8;
            buf[idx + 3] = out_b.round().clamp(0.0, 255.0) as u8;
        }
    }

    (SIZE, SIZE, buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_argb32_renders_valid_distinct_states() {
        let (w1, h1, idle) = render_tray_icon_argb32(TrayStatus::Idle);
        let (w2, h2, running) = render_tray_icon_argb32(TrayStatus::Running);
        let (w3, h3, emerg) = render_tray_icon_argb32(TrayStatus::EmergencyStopped);

        assert_eq!((w1, h1), (32, 32));
        assert_eq!((w2, h2), (32, 32));
        assert_eq!((w3, h3), (32, 32));
        assert_eq!(idle.len(), 32 * 32 * 4);
        assert_eq!(running.len(), 32 * 32 * 4);
        assert_eq!(emerg.len(), 32 * 32 * 4);

        // Center pixel must be opaque
        let center_idx = (16 * 32 + 16) * 4;
        assert!(idle[center_idx] > 200);
        assert!(running[center_idx] > 200);
        assert!(emerg[center_idx] > 200);

        // Corners must be fully transparent
        assert_eq!(idle[0], 0);

        // Distinct colors for each visual state
        assert_ne!(idle, running);
        assert_ne!(running, emerg);
        assert_ne!(idle, emerg);
    }

    #[test]
    fn dbusmenu_layout_has_valid_signature_and_items() {
        let snap = TraySnapshot {
            status: TrayStatus::Running,
            window_visible: false,
            toggle_hotkey: "F6".to_string(),
            mode_summary: "Auto Click (Con trỏ) • Vô hạn".to_string(),
            stats_summary: "42 click • 0 kéo • 42 vòng".to_string(),
        };
        let layout = build_menu_node(&snap, MENU_ID_ROOT, -1);
        assert_eq!(layout.type_().as_str(), "(ia{sv}av)");
        assert_eq!(layout.child_value(0).get::<i32>(), Some(MENU_ID_ROOT));
        let children = layout.child_value(2);
        assert_eq!(children.n_children(), 8);

        assert_eq!(
            map_menu_id_to_command(MENU_ID_TOGGLE_RUN, None),
            Some(TrayCommand::ToggleAutomation)
        );
        assert_eq!(
            map_menu_id_to_command(MENU_ID_TOGGLE_WINDOW, Some("tok-123".to_string())),
            Some(TrayCommand::ToggleWindow {
                activation_token: Some("tok-123".to_string())
            })
        );
        assert_eq!(
            map_menu_id_to_command(MENU_ID_OVERLAY, Some("tok-456".to_string())),
            Some(TrayCommand::OpenOverlay {
                activation_token: Some("tok-456".to_string())
            })
        );
        assert_eq!(
            map_menu_id_to_command(MENU_ID_QUIT, None),
            Some(TrayCommand::Quit)
        );
        assert_eq!(map_menu_id_to_command(MENU_ID_STATUS, None), None);
        assert_eq!(map_menu_id_to_command(MENU_ID_SEP_1, None), None);
    }

    #[test]
    fn activation_token_is_captured_and_consumed_once() {
        let mut st = TraySharedState::new(TraySnapshot::default());
        assert_eq!(st.take_activation_token(), None);
        st.set_activation_token(String::new());
        assert_eq!(st.take_activation_token(), None);
        st.set_activation_token("xdg-token-abc".to_string());
        assert_eq!(st.take_activation_token().as_deref(), Some("xdg-token-abc"));
        assert_eq!(st.take_activation_token(), None);
    }

    #[test]
    fn sni_introspection_and_dbusmenu_xml_parse_cleanly() {
        let sni = gio::DBusNodeInfo::for_xml(SNI_INTROSPECTION_XML).expect("parse SNI XML");
        assert!(sni.lookup_interface("org.kde.StatusNotifierItem").is_some());

        let menu =
            gio::DBusNodeInfo::for_xml(DBUSMENU_INTROSPECTION_XML).expect("parse DBusMenu XML");
        assert!(menu.lookup_interface("com.canonical.dbusmenu").is_some());
    }

    #[test]
    fn stats_only_updates_avoid_structural_dbus_spam_and_mark_dirty() {
        let mut st = TraySharedState::new(TraySnapshot::default());
        let initial_rev = st.revision;

        // Stats-only tick should NOT trigger structural layout update
        let mut s1 = st.snapshot.clone();
        s1.stats_summary = "15 click • 0 kéo • 15 vòng".to_string();
        assert_eq!(st.apply_update(s1), (false, false));
        assert_eq!(st.revision, initial_rev);
        assert!(st.stats_dirty);

        // Status change SHOULD trigger both status and structural layout updates
        let mut s2 = st.snapshot.clone();
        s2.status = TrayStatus::Running;
        assert_eq!(st.apply_update(s2), (true, true));
        assert!(st.revision > initial_rev);
        assert!(!st.stats_dirty);
    }

    #[test]
    fn tray_controller_registers_updates_and_shuts_down_on_session_bus() {
        // Use a dedicated thread-default MainContext so parallel `cargo test` runs never touch
        // GTK4's global default MainContext or trip glib::ThreadGuard.
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            let tray = TrayController::start(TraySnapshot::default(), Rc::new(|_| {}));
            if let Some(ctrl) = tray {
                let start = std::time::Instant::now();
                let mut updated = false;
                while start.elapsed() < std::time::Duration::from_millis(260) {
                    while ctx.iteration(false) {}
                    if !updated && start.elapsed() >= std::time::Duration::from_millis(120) {
                        let mut running = TraySnapshot::default();
                        running.status = TrayStatus::Running;
                        running.window_visible = false;
                        ctrl.update(running);
                        updated = true;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                ctrl.shutdown();
                let drain_start = std::time::Instant::now();
                while drain_start.elapsed() < std::time::Duration::from_millis(40) {
                    while ctx.iteration(false) {}
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        })
        .expect("thread-default MainContext");
    }
}
