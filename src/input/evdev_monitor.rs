use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use evdev::{Device, EventSummary, KeyCode, RelativeAxisCode};

use crate::input::is_modifier_key;
use crate::input::uinput_mouse::{
    VirtualMouse, VIRTUAL_MOUSE_NAME, VIRTUAL_PRODUCT_ID, VIRTUAL_REL_MOUSE_NAME,
    VIRTUAL_VENDOR_ID,
};
use crate::model::{HotkeyBinding, ModifierState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    ToggleHotkey,
    EmergencyStopHotkey,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StopReason {
    EmergencyHotkey,
    RealMouseMoved(f64),
}

#[derive(Debug, Clone)]
pub enum EvdevEvent {
    StartRequested,
    StopRequested,
    EmergencyStop(StopReason),
    HotkeyCaptured {
        target: CaptureTarget,
        binding: HotkeyBinding,
    },
}

#[derive(Debug, Clone)]
pub struct MonitorConfig {
    pub toggle_hotkey: HotkeyBinding,
    pub emergency_hotkey: HotkeyBinding,
    pub stop_on_real_mouse_move: bool,
    pub mouse_move_threshold: f64,
    pub capture_target: Option<CaptureTarget>,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            toggle_hotkey: HotkeyBinding::default_toggle(),
            emergency_hotkey: HotkeyBinding::default_emergency_stop(),
            stop_on_real_mouse_move: true,
            mouse_move_threshold: 120.0,
            capture_target: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProbeDeviceInfo {
    pub path: PathBuf,
    pub name: String,
    pub is_keyboard: bool,
    pub is_mouse: bool,
}

#[derive(Debug, Clone)]
pub struct EnvProbeResult {
    pub uinput_accessible: bool,
    pub uinput_error: Option<String>,
    pub virtual_mouse_created: bool,
    pub devices: Vec<ProbeDeviceInfo>,
    pub unreadable_count: usize,
}

impl EnvProbeResult {
    pub fn keyboard_count(&self) -> usize {
        self.devices.iter().filter(|d| d.is_keyboard).count()
    }

    pub fn mouse_count(&self) -> usize {
        self.devices.iter().filter(|d| d.is_mouse).count()
    }

    pub fn permission_warning(&self) -> Option<String> {
        if !self.uinput_accessible {
            return Some(format!(
                "Không thể mở /dev/uinput ({}). Cấp quyền bằng: sudo usermod -aG input $USER hoặc cài gói .deb kèm udev rule.",
                self.uinput_error
                    .as_deref()
                    .unwrap_or("Permission denied")
            ));
        }
        if self.devices.is_empty() {
            return Some(
                "Không đọc được thiết bị phím/chuột trong /dev/input/event*. Hãy thêm user vào nhóm 'input': sudo usermod -aG input $USER rồi đăng nhập lại."
                    .to_string(),
            );
        }
        None
    }
}

fn matches_our_virtual_identity(name: Option<&str>, vendor: u16, product: u16) -> bool {
    if matches!(name, Some(VIRTUAL_MOUSE_NAME | VIRTUAL_REL_MOUSE_NAME)) {
        return true;
    }
    vendor == VIRTUAL_VENDOR_ID && product == VIRTUAL_PRODUCT_ID
}

fn is_our_virtual_device(dev: &Device) -> bool {
    let id = dev.input_id();
    matches_our_virtual_identity(dev.name(), id.vendor(), id.product())
}

fn classify_device(dev: &Device) -> (bool, bool) {
    let has_keys = dev.supported_keys().is_some_and(|keys| {
        keys.contains(KeyCode::KEY_A)
            || keys.contains(KeyCode::KEY_ENTER)
            || keys.contains(KeyCode::KEY_F6)
            || keys.contains(KeyCode::KEY_ESC)
    });
    let has_rel_xy = dev.supported_relative_axes().is_some_and(|axes| {
        axes.contains(RelativeAxisCode::REL_X) && axes.contains(RelativeAxisCode::REL_Y)
    });
    let has_mouse_btn = dev
        .supported_keys()
        .is_some_and(|keys| keys.contains(KeyCode::BTN_LEFT));
    (has_keys, has_rel_xy && has_mouse_btn)
}

pub fn probe_environment(test_create_virtual_mouse: bool) -> EnvProbeResult {
    let mut uinput_accessible = false;
    let mut uinput_error = None;
    let mut virtual_mouse_created = false;

    if test_create_virtual_mouse {
        match VirtualMouse::new() {
            Ok(vm) => {
                drop(vm);
                uinput_accessible = true;
                virtual_mouse_created = true;
            }
            Err(e) => {
                uinput_error = Some(e.to_string());
            }
        }
    } else {
        match OpenOptions::new().read(true).write(true).open("/dev/uinput") {
            Ok(_) => uinput_accessible = true,
            Err(e) => uinput_error = Some(e.to_string()),
        }
    }

    let mut devices = Vec::new();
    for (path, dev) in evdev::enumerate() {
        if is_our_virtual_device(&dev) {
            continue;
        }
        let (is_keyboard, is_mouse) = classify_device(&dev);
        if is_keyboard || is_mouse {
            devices.push(ProbeDeviceInfo {
                path,
                name: dev.name().unwrap_or("Unknown").to_string(),
                is_keyboard,
                is_mouse,
            });
        }
    }

    let mut unreadable_count = 0usize;
    if let Ok(entries) = std::fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("event")
                && OpenOptions::new().read(true).open(entry.path()).is_err()
            {
                unreadable_count += 1;
            }
        }
    }

    EnvProbeResult {
        uinput_accessible,
        uinput_error,
        virtual_mouse_created,
        devices,
        unreadable_count,
    }
}

struct OpenInputDevice {
    device: Device,
    is_mouse: bool,
}

fn set_nonblocking(dev: &Device) -> std::io::Result<()> {
    let fd = dev.as_raw_fd();
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

fn list_event_node_names() -> Vec<OsString> {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("event") {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

fn scan_real_devices() -> Vec<OpenInputDevice> {
    let mut list = Vec::new();
    for (_path, dev) in evdev::enumerate() {
        if is_our_virtual_device(&dev) {
            continue;
        }
        let (is_keyboard, is_mouse) = classify_device(&dev);
        if !is_keyboard && !is_mouse {
            continue;
        }
        // Strictly passive: never call dev.grab().
        if set_nonblocking(&dev).is_ok() {
            list.push(OpenInputDevice {
                device: dev,
                is_mouse,
            });
        }
    }
    list
}

fn modifier_state_from_held(held: &HashSet<u16>) -> ModifierState {
    ModifierState {
        ctrl: held.contains(&KeyCode::KEY_LEFTCTRL.code())
            || held.contains(&KeyCode::KEY_RIGHTCTRL.code()),
        alt: held.contains(&KeyCode::KEY_LEFTALT.code())
            || held.contains(&KeyCode::KEY_RIGHTALT.code()),
        shift: held.contains(&KeyCode::KEY_LEFTSHIFT.code())
            || held.contains(&KeyCode::KEY_RIGHTSHIFT.code()),
        super_key: held.contains(&KeyCode::KEY_LEFTMETA.code())
            || held.contains(&KeyCode::KEY_RIGHTMETA.code()),
    }
}

pub struct EvdevMonitorHandle {
    shutdown: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl EvdevMonitorHandle {
    pub fn spawn(
        config: Arc<Mutex<MonitorConfig>>,
        is_running: Arc<AtomicBool>,
        mouse_stop_armed: Arc<AtomicBool>,
        stop_flag: Arc<AtomicBool>,
        stop_wake: Arc<(Mutex<bool>, Condvar)>,
        event_tx: async_channel::Sender<EvdevEvent>,
    ) -> Self {
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_thread = Arc::clone(&shutdown);

        let join_handle = thread::Builder::new()
            .name("evdev-monitor".to_string())
            .spawn(move || {
                monitor_loop(
                    shutdown_thread,
                    config,
                    is_running,
                    mouse_stop_armed,
                    stop_flag,
                    stop_wake,
                    event_tx,
                );
            })
            .expect("spawn evdev-monitor thread");

        Self {
            shutdown,
            join_handle: Some(join_handle),
        }
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for EvdevMonitorHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn trigger_emergency_stop(
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
    event_tx: &async_channel::Sender<EvdevEvent>,
    reason: StopReason,
) {
    stop_flag.store(true, Ordering::SeqCst);
    {
        let (lock, cv) = stop_wake;
        let mut woken = lock.lock().unwrap_or_else(|e| e.into_inner());
        *woken = true;
        cv.notify_all();
    }
    let _ = event_tx.send_blocking(EvdevEvent::EmergencyStop(reason));
}

fn monitor_loop(
    shutdown: Arc<AtomicBool>,
    config: Arc<Mutex<MonitorConfig>>,
    is_running: Arc<AtomicBool>,
    mouse_stop_armed: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    stop_wake: Arc<(Mutex<bool>, Condvar)>,
    event_tx: async_channel::Sender<EvdevEvent>,
) {
    let mut last_node_names = list_event_node_names();
    let mut devices = scan_real_devices();
    let mut last_rescan = Instant::now();
    let mut held_modifiers: HashSet<u16> = HashSet::new();
    let mut mouse_window: VecDeque<(Instant, f64, f64)> = VecDeque::new();
    let mut was_armed = false;
    let mut last_toggle_time = Instant::now() - Duration::from_secs(5);

    while !shutdown.load(Ordering::Relaxed) {
        let now_armed = mouse_stop_armed.load(Ordering::Acquire);
        if now_armed != was_armed {
            mouse_window.clear();
            was_armed = now_armed;
        }

        if last_rescan.elapsed() >= Duration::from_secs(2) {
            let current_nodes = list_event_node_names();
            if devices.is_empty() || current_nodes != last_node_names {
                devices = scan_real_devices();
                held_modifiers.clear();
                last_node_names = current_nodes;
            }
            last_rescan = Instant::now();
        }

        if devices.is_empty() {
            thread::sleep(Duration::from_millis(200));
            continue;
        }

        let mut poll_fds: Vec<libc::pollfd> = devices
            .iter()
            .map(|d| libc::pollfd {
                fd: d.device.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();

        let rc = unsafe { libc::poll(poll_fds.as_mut_ptr(), poll_fds.len() as libc::nfds_t, 150) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            thread::sleep(Duration::from_millis(100));
            continue;
        }

        if rc == 0 {
            continue;
        }

        let mut need_rescan = false;
        let mut rel_dx_batch = 0.0_f64;
        let mut rel_dy_batch = 0.0_f64;

        for (idx, pfd) in poll_fds.iter().enumerate() {
            if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                need_rescan = true;
                continue;
            }
            if (pfd.revents & libc::POLLIN) == 0 {
                continue;
            }

            let entry = &mut devices[idx];
            let is_mouse = entry.is_mouse;
            match entry.device.fetch_events() {
                Ok(iter) => {
                    for ev in iter {
                        match ev.destructure() {
                            EventSummary::Key(_key_ev, key_code, value) => {
                                let code = key_code.code();
                                if is_modifier_key(code) {
                                    if value == 0 {
                                        held_modifiers.remove(&code);
                                    } else {
                                        held_modifiers.insert(code);
                                    }
                                    continue;
                                }

                                // Ignore key-up and key-repeat
                                if value != 1 {
                                    continue;
                                }

                                let mods = modifier_state_from_held(&held_modifiers);
                                let mut cfg = config.lock().unwrap_or_else(|e| e.into_inner());

                                if let Some(target) = cfg.capture_target {
                                    if key_code == KeyCode::BTN_LEFT || key_code == KeyCode::BTN_RIGHT
                                    {
                                        continue;
                                    }
                                    let binding = HotkeyBinding {
                                        key_code: code,
                                        ctrl: mods.ctrl,
                                        alt: mods.alt,
                                        shift: mods.shift,
                                        super_key: mods.super_key,
                                    };
                                    cfg.capture_target = None;
                                    drop(cfg);
                                    let _ = event_tx.send_blocking(EvdevEvent::HotkeyCaptured {
                                        target,
                                        binding,
                                    });
                                    continue;
                                }

                                if cfg.emergency_hotkey.matches(code, mods) {
                                    let currently_running = is_running.load(Ordering::Acquire);
                                    drop(cfg);
                                    if currently_running {
                                        trigger_emergency_stop(
                                            &stop_flag,
                                            &stop_wake,
                                            &event_tx,
                                            StopReason::EmergencyHotkey,
                                        );
                                    }
                                } else if cfg.toggle_hotkey.matches(code, mods) {
                                    drop(cfg);
                                    if last_toggle_time.elapsed() >= Duration::from_millis(220) {
                                        last_toggle_time = Instant::now();
                                        if is_running.load(Ordering::Acquire) {
                                            // Stop immediately in evdev thread (< 1ms latency)
                                            // and send StopRequested so UI never accidentally restarts.
                                            stop_flag.store(true, Ordering::SeqCst);
                                            {
                                                let (lock, cv) = &*stop_wake;
                                                let mut woken =
                                                    lock.lock().unwrap_or_else(|e| e.into_inner());
                                                *woken = true;
                                                cv.notify_all();
                                            }
                                            let _ = event_tx.send_blocking(EvdevEvent::StopRequested);
                                        } else {
                                            let _ =
                                                event_tx.send_blocking(EvdevEvent::StartRequested);
                                        }
                                    }
                                }
                            }
                            EventSummary::RelativeAxis(_rel_ev, axis, val) if is_mouse => {
                                if axis == RelativeAxisCode::REL_X {
                                    rel_dx_batch += val as f64;
                                } else if axis == RelativeAxisCode::REL_Y {
                                    rel_dy_batch += val as f64;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => {
                    need_rescan = true;
                }
            }
        }

        if (rel_dx_batch != 0.0 || rel_dy_batch != 0.0)
            && mouse_stop_armed.load(Ordering::Acquire)
        {
            let (stop_on_move, threshold) = {
                let cfg = config.lock().unwrap_or_else(|e| e.into_inner());
                (cfg.stop_on_real_mouse_move, cfg.mouse_move_threshold)
            };

            if stop_on_move {
                let now = Instant::now();
                mouse_window.push_back((now, rel_dx_batch, rel_dy_batch));
                let cutoff = now - Duration::from_millis(150);
                while let Some(&(t, _, _)) = mouse_window.front() {
                    if t < cutoff {
                        mouse_window.pop_front();
                    } else {
                        break;
                    }
                }

                let mut sum_x = 0.0_f64;
                let mut sum_y = 0.0_f64;
                for &(_, dx, dy) in &mouse_window {
                    sum_x += dx;
                    sum_y += dy;
                }
                let dist = sum_x.hypot(sum_y);
                if dist >= threshold {
                    mouse_window.clear();
                    trigger_emergency_stop(
                        &stop_flag,
                        &stop_wake,
                        &event_tx,
                        StopReason::RealMouseMoved(dist),
                    );
                }
            }
        }

        if need_rescan {
            devices = scan_real_devices();
            held_modifiers.clear();
            last_node_names = list_event_node_names();
            last_rescan = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_both_abs_and_rel_virtual_mouse_devices() {
        assert!(matches_our_virtual_identity(
            Some(VIRTUAL_MOUSE_NAME),
            0,
            0
        ));
        assert!(matches_our_virtual_identity(
            Some(VIRTUAL_REL_MOUSE_NAME),
            0,
            0
        ));
        assert!(matches_our_virtual_identity(
            Some("Other"),
            VIRTUAL_VENDOR_ID,
            VIRTUAL_PRODUCT_ID
        ));
        assert!(!matches_our_virtual_identity(
            Some("Logitech USB Optical Mouse"),
            0x046d,
            0xc077
        ));
    }
}
