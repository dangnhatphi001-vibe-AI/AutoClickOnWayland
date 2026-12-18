use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rand::Rng;

use crate::display::{DesktopLayout, MonitorInfo};
use crate::input::uinput_mouse::VirtualMouse;
use crate::model::{
    compute_jittered_ms, ActionItem, ClickPoint, ClickTarget, DragAction, HybridRole, MouseButton,
    Profile, RunMode,
};

pub trait PointerOutput {
    fn move_abs(&mut self, abs_x: i32, abs_y: i32) -> io::Result<()>;
    fn button_down_abs(&mut self, button: MouseButton) -> io::Result<()>;
    fn button_up_abs(&mut self, button: MouseButton) -> io::Result<()>;
    fn button_down_cursor(&mut self, button: MouseButton) -> io::Result<()>;
    fn button_up_cursor(&mut self, button: MouseButton) -> io::Result<()>;
    fn release_all_buttons(&mut self);
}

impl PointerOutput for VirtualMouse {
    fn move_abs(&mut self, abs_x: i32, abs_y: i32) -> io::Result<()> {
        VirtualMouse::move_abs(self, abs_x, abs_y)
    }

    fn button_down_abs(&mut self, button: MouseButton) -> io::Result<()> {
        VirtualMouse::button_down(self, button)
    }

    fn button_up_abs(&mut self, button: MouseButton) -> io::Result<()> {
        VirtualMouse::button_up(self, button)
    }

    fn button_down_cursor(&mut self, button: MouseButton) -> io::Result<()> {
        VirtualMouse::button_down_in_place(self, button)
    }

    fn button_up_cursor(&mut self, button: MouseButton) -> io::Result<()> {
        VirtualMouse::button_up_in_place(self, button)
    }

    fn release_all_buttons(&mut self) {
        VirtualMouse::release_all_buttons(self)
    }
}

#[derive(Debug)]
pub enum EngineCommand {
    Start {
        profile: Profile,
        layout: DesktopLayout,
        monitor_idx: usize,
        start_delay_ms: u64,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    Started,
    Stats {
        clicks: u64,
        drags: u64,
        cycles: u64,
    },
    Stopped {
        completed_naturally: bool,
    },
    Error(String),
}

pub struct EngineHandle {
    cmd_tx: mpsc::Sender<EngineCommand>,
    join_handle: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn spawn(
        is_running: Arc<AtomicBool>,
        mouse_stop_armed: Arc<AtomicBool>,
        stop_flag: Arc<AtomicBool>,
        stop_wake: Arc<(Mutex<bool>, Condvar)>,
        event_tx: async_channel::Sender<EngineEvent>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCommand>();
        let join_handle = thread::Builder::new()
            .name("autoclick-engine".to_string())
            .spawn(move || {
                engine_worker(
                    cmd_rx,
                    is_running,
                    mouse_stop_armed,
                    stop_flag,
                    stop_wake,
                    event_tx,
                );
            })
            .expect("spawn autoclick-engine thread");

        Self {
            cmd_tx,
            join_handle: Some(join_handle),
        }
    }

    pub fn start(
        &self,
        profile: Profile,
        layout: DesktopLayout,
        monitor_idx: usize,
        start_delay_ms: u64,
    ) {
        let _ = self.cmd_tx.send(EngineCommand::Start {
            profile,
            layout,
            monitor_idx,
            start_delay_ms,
        });
    }

    pub fn shutdown(&mut self) {
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
        if let Some(h) = self.join_handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Default)]
struct RunStats {
    clicks: u64,
    drags: u64,
    cycles: u64,
    last_emit: Option<Instant>,
}

impl RunStats {
    fn maybe_emit(&mut self, event_tx: &async_channel::Sender<EngineEvent>, force: bool) {
        let should_emit = force
            || self
                .last_emit
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(100));
        if should_emit {
            self.last_emit = Some(Instant::now());
            let _ = event_tx.send_blocking(EngineEvent::Stats {
                clicks: self.clicks,
                drags: self.drags,
                cycles: self.cycles,
            });
        }
    }
}

fn interruptible_sleep(
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
    duration: Duration,
) -> bool {
    if duration.is_zero() {
        return !stop_flag.load(Ordering::Acquire);
    }
    let deadline = Instant::now() + duration;
    let (lock, cv) = stop_wake;
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if stop_flag.load(Ordering::Acquire) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        let remaining = deadline - now;
        let (next_guard, _) = cv
            .wait_timeout(guard, remaining)
            .unwrap_or_else(|e| e.into_inner());
        guard = next_guard;
    }
}

fn engine_worker(
    cmd_rx: mpsc::Receiver<EngineCommand>,
    is_running: Arc<AtomicBool>,
    mouse_stop_armed: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    stop_wake: Arc<(Mutex<bool>, Condvar)>,
    event_tx: async_channel::Sender<EngineEvent>,
) {
    // Lazily pre-create virtual mouse so Mutter registers it before first run.
    let mut virtual_mouse: Option<VirtualMouse> = VirtualMouse::new().ok();

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            EngineCommand::Shutdown => break,
            EngineCommand::Start {
                profile,
                layout,
                monitor_idx,
                start_delay_ms,
            } => {
                // If user pressed Stop / Emergency Stop while Start was queued or uinput was warming up,
                // respect cancellation immediately instead of wiping stop_flag.
                if stop_flag.load(Ordering::Acquire) {
                    mouse_stop_armed.store(false, Ordering::Release);
                    is_running.store(false, Ordering::Release);
                    let _ = event_tx.send_blocking(EngineEvent::Stopped {
                        completed_naturally: false,
                    });
                    continue;
                }

                if virtual_mouse.is_none() {
                    match VirtualMouse::new() {
                        Ok(vm) => virtual_mouse = Some(vm),
                        Err(e) => {
                            mouse_stop_armed.store(false, Ordering::Release);
                            is_running.store(false, Ordering::Release);
                            let _ = event_tx.send_blocking(EngineEvent::Error(format!(
                                "Không khởi tạo được /dev/uinput: {e}"
                            )));
                            let _ = event_tx.send_blocking(EngineEvent::Stopped {
                                completed_naturally: false,
                            });
                            continue;
                        }
                    }
                }

                if stop_flag.load(Ordering::Acquire) {
                    mouse_stop_armed.store(false, Ordering::Release);
                    is_running.store(false, Ordering::Release);
                    let _ = event_tx.send_blocking(EngineEvent::Stopped {
                        completed_naturally: false,
                    });
                    continue;
                }

                let Some(mouse) = virtual_mouse.as_mut() else {
                    mouse_stop_armed.store(false, Ordering::Release);
                    is_running.store(false, Ordering::Release);
                    continue;
                };

                is_running.store(true, Ordering::Release);
                let _ = event_tx.send_blocking(EngineEvent::Started);

                let mon = layout.monitor_at(monitor_idx).clone();
                let mut stats = RunStats::default();
                let mut rng = rand::rng();

                let result = execute_profile(
                    mouse,
                    &profile,
                    &layout,
                    &mon,
                    start_delay_ms,
                    &mouse_stop_armed,
                    &stop_flag,
                    &stop_wake,
                    &event_tx,
                    &mut stats,
                    &mut rng,
                );

                mouse_stop_armed.store(false, Ordering::Release);
                mouse.release_all_buttons();
                is_running.store(false, Ordering::Release);
                stats.maybe_emit(&event_tx, true);

                match result {
                    Ok(completed_naturally) => {
                        let _ = event_tx.send_blocking(EngineEvent::Stopped {
                            completed_naturally,
                        });
                    }
                    Err(err_msg) => {
                        let _ = event_tx.send_blocking(EngineEvent::Error(err_msg));
                        let _ = event_tx.send_blocking(EngineEvent::Stopped {
                            completed_naturally: false,
                        });
                    }
                }

                // Drain any queued Start commands from rapid double-taps.
                let mut shutdown_requested = false;
                while let Ok(queued) = cmd_rx.try_recv() {
                    if matches!(queued, EngineCommand::Shutdown) {
                        shutdown_requested = true;
                        break;
                    }
                }
                if shutdown_requested {
                    break;
                }
            }
        }
    }

    mouse_stop_armed.store(false, Ordering::Release);
    is_running.store(false, Ordering::Release);
    drop(virtual_mouse);
}

fn split_click_timing(target_ms: u64, configured_hold_ms: u64) -> (Duration, Duration) {
    let target_us = target_ms.max(1).saturating_mul(1_000);
    let hold_us = configured_hold_ms.clamp(1, 2_000).saturating_mul(1_000);
    if target_us > hold_us + 500 {
        (
            Duration::from_micros(hold_us),
            Duration::from_micros(target_us - hold_us),
        )
    } else {
        // When target interval is faster than or equal to configured hold time (e.g. 10ms preset
        // with default 12ms hold, or 1ms turbo), split evenly so actual CPS matches target speed
        // while keeping non-zero button down/up duration for Wayland clients.
        let eff_hold = (target_us / 2).clamp(300, hold_us);
        let eff_gap = target_us.saturating_sub(eff_hold).max(300);
        (
            Duration::from_micros(eff_hold),
            Duration::from_micros(eff_gap),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_profile<P: PointerOutput>(
    mouse: &mut P,
    profile: &Profile,
    layout: &DesktopLayout,
    mon: &MonitorInfo,
    start_delay_ms: u64,
    mouse_stop_armed: &AtomicBool,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
    event_tx: &async_channel::Sender<EngineEvent>,
    stats: &mut RunStats,
    rng: &mut impl Rng,
) -> Result<bool, String> {
    mouse_stop_armed.store(false, Ordering::Release);

    if start_delay_ms > 0
        && !interruptible_sleep(stop_flag, stop_wake, Duration::from_millis(start_delay_ms))
    {
        mouse.release_all_buttons();
        return Ok(false);
    }

    if stop_flag.load(Ordering::Acquire) {
        mouse.release_all_buttons();
        return Ok(false);
    }

    mouse_stop_armed.store(true, Ordering::Release);

    let res = match profile.mode {
        RunMode::Continuous => run_continuous(
            mouse, profile, layout, mon, stop_flag, stop_wake, event_tx, stats, rng,
        ),
        RunMode::Macro => run_macro(
            mouse, profile, layout, mon, stop_flag, stop_wake, event_tx, stats, rng,
        ),
        RunMode::Hybrid => run_hybrid(
            mouse, profile, layout, mon, stop_flag, stop_wake, event_tx, stats, rng,
        ),
    };
    mouse_stop_armed.store(false, Ordering::Release);
    mouse.release_all_buttons();
    res
}

fn perform_cursor_click<P: PointerOutput>(
    mouse: &mut P,
    button: MouseButton,
    hold_dur: Duration,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
) -> Result<bool, String> {
    if stop_flag.load(Ordering::Acquire) {
        return Ok(false);
    }

    mouse
        .button_down_cursor(button)
        .map_err(|e| format!("Lỗi nhấn chuột uinput: {e}"))?;

    let hold_ok = interruptible_sleep(stop_flag, stop_wake, hold_dur);

    mouse
        .button_up_cursor(button)
        .map_err(|e| format!("Lỗi thả chuột uinput: {e}"))?;

    Ok(hold_ok)
}

fn perform_single_click<P: PointerOutput>(
    mouse: &mut P,
    profile: &Profile,
    layout: &DesktopLayout,
    mon: &MonitorInfo,
    pt: &ClickPoint,
    hold_dur: Duration,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
) -> Result<bool, String> {
    if stop_flag.load(Ordering::Acquire) {
        return Ok(false);
    }

    let (ax, ay) = layout.map_local_to_abs(mon, &profile.safety, pt.x, pt.y);
    mouse
        .move_abs(ax, ay)
        .map_err(|e| format!("Lỗi di chuyển uinput: {e}"))?;
    if !interruptible_sleep(stop_flag, stop_wake, Duration::from_millis(3)) {
        return Ok(false);
    }
    mouse
        .button_down_abs(pt.button)
        .map_err(|e| format!("Lỗi nhấn chuột uinput: {e}"))?;

    let hold_ok = interruptible_sleep(stop_flag, stop_wake, hold_dur);

    mouse
        .button_up_abs(pt.button)
        .map_err(|e| format!("Lỗi thả chuột uinput: {e}"))?;

    Ok(hold_ok)
}

fn perform_drag<P: PointerOutput>(
    mouse: &mut P,
    profile: &Profile,
    layout: &DesktopLayout,
    mon: &MonitorInfo,
    drag: &DragAction,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
) -> Result<bool, String> {
    if stop_flag.load(Ordering::Acquire) {
        return Ok(false);
    }

    let (sx, sy) = layout.map_local_to_abs(mon, &profile.safety, drag.start_x, drag.start_y);
    mouse
        .move_abs(sx, sy)
        .map_err(|e| format!("Lỗi di chuyển điểm đầu kéo: {e}"))?;

    if !interruptible_sleep(stop_flag, stop_wake, Duration::from_millis(12)) {
        return Ok(false);
    }

    mouse
        .button_down_abs(drag.button)
        .map_err(|e| format!("Lỗi giữ nút kéo: {e}"))?;

    let steps = drag.steps.clamp(4, 200);
    let total_ms = drag.duration_ms.clamp(30, 10_000);
    let step_us = ((total_ms as f64) * 1000.0 / (steps as f64))
        .round()
        .max(1000.0) as u64;

    let mut aborted = false;
    for step in 1..=steps {
        if stop_flag.load(Ordering::Acquire) {
            aborted = true;
            break;
        }
        let t = (step as f64) / (steps as f64);
        // Smooth cubic ease-in-out
        let eased = 3.0 * t * t - 2.0 * t * t * t;
        let lx = drag.start_x + (drag.end_x - drag.start_x) * eased;
        let ly = drag.start_y + (drag.end_y - drag.start_y) * eased;
        let (ax, ay) = layout.map_local_to_abs(mon, &profile.safety, lx, ly);
        if let Err(e) = mouse.move_abs(ax, ay) {
            let _ = mouse.button_up_abs(drag.button);
            return Err(format!("Lỗi kéo uinput: {e}"));
        }
        if !interruptible_sleep(stop_flag, stop_wake, Duration::from_micros(step_us)) {
            aborted = true;
            break;
        }
    }

    mouse
        .button_up_abs(drag.button)
        .map_err(|e| format!("Lỗi thả nút kéo: {e}"))?;

    Ok(!aborted)
}

fn run_cursor_auto_click<P: PointerOutput>(
    mouse: &mut P,
    profile: &Profile,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
    event_tx: &async_channel::Sender<EngineEvent>,
    stats: &mut RunStats,
    rng: &mut impl Rng,
) -> Result<bool, String> {
    let infinite = profile.infinite_run;
    let mut remaining = profile.repeat_count.max(1);
    let hold_ms = profile.click_hold_ms.clamp(1, 2_000);

    loop {
        if stop_flag.load(Ordering::Acquire) {
            return Ok(false);
        }
        let target_ms = compute_jittered_ms(
            profile.quick_interval_ms,
            0,
            profile.global_jitter_percent,
            rng,
        );
        let (hold_dur, gap_dur) = split_click_timing(target_ms, hold_ms);

        if !perform_cursor_click(mouse, profile.quick_button, hold_dur, stop_flag, stop_wake)? {
            return Ok(false);
        }
        stats.clicks += 1;
        stats.cycles = stats.clicks;
        stats.maybe_emit(event_tx, false);

        if !infinite {
            remaining = remaining.saturating_sub(1);
            if remaining == 0 {
                return Ok(true);
            }
        }

        if !interruptible_sleep(stop_flag, stop_wake, gap_dur) {
            return Ok(false);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_continuous<P: PointerOutput>(
    mouse: &mut P,
    profile: &Profile,
    layout: &DesktopLayout,
    mon: &MonitorInfo,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
    event_tx: &async_channel::Sender<EngineEvent>,
    stats: &mut RunStats,
    rng: &mut impl Rng,
) -> Result<bool, String> {
    // Cursor target OR zero placed points => run immediately at live cursor position!
    if profile.click_target == ClickTarget::Cursor || profile.click_points.is_empty() {
        return run_cursor_auto_click(mouse, profile, stop_flag, stop_wake, event_tx, stats, rng);
    }

    let mut points: Vec<ClickPoint> = profile
        .click_points
        .iter()
        .filter(|p| p.enabled)
        .cloned()
        .collect();
    points.sort_by_key(|p| (p.order, p.id));

    if points.is_empty() {
        return Err(
            "Tất cả điểm click đang bị tắt. Hãy bật lại ít nhất 1 điểm hoặc chuyển sang 'Tại con trỏ'."
                .to_string(),
        );
    }

    let hold_ms = profile.click_hold_ms.clamp(1, 2_000);
    let infinite = profile.infinite_run;
    let mut remaining_cycles = profile.repeat_count.max(1);

    if points.len() == 1 && points[0].click_count <= 1 {
        let pt = &points[0];
        loop {
            if stop_flag.load(Ordering::Acquire) {
                return Ok(false);
            }
            let target_ms = compute_jittered_ms(
                pt.interval_ms,
                pt.jitter_ms,
                profile.global_jitter_percent,
                rng,
            );
            let (hold_dur, gap_dur) = split_click_timing(target_ms, hold_ms);

            if !perform_single_click(
                mouse, profile, layout, mon, pt, hold_dur, stop_flag, stop_wake,
            )? {
                return Ok(false);
            }
            stats.clicks += 1;
            stats.cycles += 1;
            stats.maybe_emit(event_tx, false);

            if !infinite {
                remaining_cycles = remaining_cycles.saturating_sub(1);
                if remaining_cycles == 0 {
                    return Ok(true);
                }
            }

            if !interruptible_sleep(stop_flag, stop_wake, gap_dur) {
                return Ok(false);
            }
        }
    } else {
        loop {
            for pt in &points {
                let count = pt.click_count.max(1);
                for idx in 0..count {
                    if stop_flag.load(Ordering::Acquire) {
                        return Ok(false);
                    }
                    let target_ms = compute_jittered_ms(
                        pt.interval_ms,
                        pt.jitter_ms,
                        profile.global_jitter_percent,
                        rng,
                    );
                    let (hold_dur, gap_dur) = split_click_timing(target_ms, hold_ms);

                    if !perform_single_click(
                        mouse, profile, layout, mon, pt, hold_dur, stop_flag, stop_wake,
                    )? {
                        return Ok(false);
                    }
                    stats.clicks += 1;
                    stats.maybe_emit(event_tx, false);

                    if idx + 1 < count && !interruptible_sleep(stop_flag, stop_wake, gap_dur) {
                        return Ok(false);
                    }
                }

                let after_ms = pt.delay_after_ms.max(pt.interval_ms.min(50));
                if !interruptible_sleep(stop_flag, stop_wake, Duration::from_millis(after_ms)) {
                    return Ok(false);
                }
            }
            stats.cycles += 1;
            stats.maybe_emit(event_tx, false);

            if !infinite {
                remaining_cycles = remaining_cycles.saturating_sub(1);
                if remaining_cycles == 0 {
                    return Ok(true);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_macro<P: PointerOutput>(
    mouse: &mut P,
    profile: &Profile,
    layout: &DesktopLayout,
    mon: &MonitorInfo,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
    event_tx: &async_channel::Sender<EngineEvent>,
    stats: &mut RunStats,
    rng: &mut impl Rng,
) -> Result<bool, String> {
    if profile.click_points.is_empty() && profile.drag_actions.is_empty() {
        return run_cursor_auto_click(mouse, profile, stop_flag, stop_wake, event_tx, stats, rng);
    }

    let actions: Vec<ActionItem> = profile
        .ordered_actions()
        .into_iter()
        .filter(|a| a.enabled())
        .collect();

    if actions.is_empty() {
        return Err("Tất cả các bước Macro đang bị tắt. Hãy bật lại ít nhất 1 bước.".to_string());
    }

    let hold_ms = profile.click_hold_ms.clamp(1, 2_000);
    let infinite = profile.infinite_run;
    let mut remaining_cycles = profile.repeat_count.max(1);

    loop {
        for action in &actions {
            if stop_flag.load(Ordering::Acquire) {
                return Ok(false);
            }
            match action {
                ActionItem::Click(pt) => {
                    let count = pt.click_count.max(1);
                    for i in 0..count {
                        let target_ms = compute_jittered_ms(
                            pt.interval_ms,
                            pt.jitter_ms,
                            profile.global_jitter_percent,
                            rng,
                        );
                        let (hold_dur, gap_dur) = split_click_timing(target_ms, hold_ms);

                        if !perform_single_click(
                            mouse, profile, layout, mon, pt, hold_dur, stop_flag, stop_wake,
                        )? {
                            return Ok(false);
                        }
                        stats.clicks += 1;
                        stats.maybe_emit(event_tx, false);

                        if i + 1 < count && !interruptible_sleep(stop_flag, stop_wake, gap_dur) {
                            return Ok(false);
                        }
                    }
                    if !interruptible_sleep(
                        stop_flag,
                        stop_wake,
                        Duration::from_millis(pt.delay_after_ms),
                    ) {
                        return Ok(false);
                    }
                }
                ActionItem::Drag(drag) => {
                    if !perform_drag(mouse, profile, layout, mon, drag, stop_flag, stop_wake)? {
                        return Ok(false);
                    }
                    stats.drags += 1;
                    stats.maybe_emit(event_tx, false);

                    if !interruptible_sleep(
                        stop_flag,
                        stop_wake,
                        Duration::from_millis(drag.delay_after_ms),
                    ) {
                        return Ok(false);
                    }
                }
            }
        }

        stats.cycles += 1;
        stats.maybe_emit(event_tx, false);

        if !infinite {
            remaining_cycles = remaining_cycles.saturating_sub(1);
            if remaining_cycles == 0 {
                return Ok(true);
            }
        }

        if !interruptible_sleep(
            stop_flag,
            stop_wake,
            Duration::from_millis(profile.macro_loop_delay_ms),
        ) {
            return Ok(false);
        }
    }
}

struct PeriodicEntry {
    action: ActionItem,
    next_due: Instant,
}

fn next_periodic_delay(base_secs: f64, jitter_secs: f64, rng: &mut impl Rng) -> Duration {
    let safe_base = base_secs.max(0.5);
    let safe_jitter = jitter_secs.max(0.0);
    let delta = if safe_jitter > 0.0 {
        rng.random_range(-safe_jitter..=safe_jitter)
    } else {
        0.0
    };
    let final_secs = (safe_base + delta).max(0.2);
    Duration::from_secs_f64(final_secs)
}

fn cap_sleep_to_schedule(wait_dur: Duration, schedule: &[PeriodicEntry]) -> Duration {
    let now = Instant::now();
    let Some(earliest) = schedule.iter().map(|e| e.next_due).min() else {
        return wait_dur;
    };
    wait_dur.min(earliest.saturating_duration_since(now))
}

#[allow(clippy::too_many_arguments)]
fn run_hybrid<P: PointerOutput>(
    mouse: &mut P,
    profile: &Profile,
    layout: &DesktopLayout,
    mon: &MonitorInfo,
    stop_flag: &AtomicBool,
    stop_wake: &(Mutex<bool>, Condvar),
    event_tx: &async_channel::Sender<EngineEvent>,
    stats: &mut RunStats,
    rng: &mut impl Rng,
) -> Result<bool, String> {
    let mut background_clicks: Vec<ClickPoint> = profile
        .click_points
        .iter()
        .filter(|p| p.enabled && p.hybrid_role == HybridRole::Background)
        .cloned()
        .collect();
    background_clicks.sort_by_key(|p| (p.order, p.id));

    let mut periodic_items: Vec<ActionItem> = Vec::new();
    for cp in &profile.click_points {
        if cp.enabled && cp.hybrid_role == HybridRole::PeriodicMacro {
            periodic_items.push(ActionItem::Click(cp.clone()));
        }
    }
    for drag in &profile.drag_actions {
        if drag.enabled {
            periodic_items.push(ActionItem::Drag(drag.clone()));
        }
    }
    periodic_items.sort_by_key(|a| (a.order(), a.id()));

    let has_any_configured_items =
        !profile.click_points.is_empty() || !profile.drag_actions.is_empty();
    if has_any_configured_items && background_clicks.is_empty() && periodic_items.is_empty() {
        return Err(
            "Tất cả điểm click nền và bước kéo thả hiện đang bị tắt. Hãy bật lại ít nhất 1 mục."
                .to_string(),
        );
    }

    if background_clicks.is_empty() && periodic_items.is_empty() {
        return run_cursor_auto_click(mouse, profile, stop_flag, stop_wake, event_tx, stats, rng);
    }

    let now = Instant::now();
    let mut schedule: Vec<PeriodicEntry> = periodic_items
        .into_iter()
        .map(|action| {
            let base = match &action {
                ActionItem::Drag(d) if d.hybrid_every_secs > 0.0 => d.hybrid_every_secs,
                _ => profile.hybrid_macro_interval_secs,
            };
            let delay = next_periodic_delay(base, profile.hybrid_macro_jitter_secs, rng);
            PeriodicEntry {
                action,
                next_due: now + delay,
            }
        })
        .collect();

    let hold_ms = profile.click_hold_ms.clamp(1, 2_000);
    let infinite = profile.infinite_run;
    let target_limit = profile.repeat_count.max(1) as u64;
    let mut bg_idx = 0usize;

    loop {
        if stop_flag.load(Ordering::Acquire) {
            return Ok(false);
        }

        // Check and run any periodic actions that are due
        let check_now = Instant::now();
        for entry in &mut schedule {
            if stop_flag.load(Ordering::Acquire) {
                return Ok(false);
            }
            if check_now >= entry.next_due {
                match &entry.action {
                    ActionItem::Click(pt) => {
                        let count = pt.click_count.max(1);
                        for i in 0..count {
                            let target_ms = compute_jittered_ms(
                                pt.interval_ms,
                                pt.jitter_ms,
                                profile.global_jitter_percent,
                                rng,
                            );
                            let (hold_dur, gap_dur) = split_click_timing(target_ms, hold_ms);

                            if !perform_single_click(
                                mouse, profile, layout, mon, pt, hold_dur, stop_flag, stop_wake,
                            )? {
                                return Ok(false);
                            }
                            stats.clicks += 1;
                            stats.maybe_emit(event_tx, false);
                            if i + 1 < count
                                && !interruptible_sleep(stop_flag, stop_wake, gap_dur)
                            {
                                return Ok(false);
                            }
                        }
                        stats.cycles += 1;
                        stats.maybe_emit(event_tx, false);
                        if !interruptible_sleep(
                            stop_flag,
                            stop_wake,
                            Duration::from_millis(pt.delay_after_ms),
                        ) {
                            return Ok(false);
                        }
                    }
                    ActionItem::Drag(drag) => {
                        if !perform_drag(mouse, profile, layout, mon, drag, stop_flag, stop_wake)? {
                            return Ok(false);
                        }
                        stats.drags += 1;
                        stats.cycles += 1;
                        stats.maybe_emit(event_tx, false);
                        if !interruptible_sleep(
                            stop_flag,
                            stop_wake,
                            Duration::from_millis(drag.delay_after_ms),
                        ) {
                            return Ok(false);
                        }
                    }
                }

                if !infinite && stats.cycles >= target_limit {
                    return Ok(true);
                }

                let base = match &entry.action {
                    ActionItem::Drag(d) if d.hybrid_every_secs > 0.0 => d.hybrid_every_secs,
                    _ => profile.hybrid_macro_interval_secs,
                };
                entry.next_due =
                    Instant::now() + next_periodic_delay(base, profile.hybrid_macro_jitter_secs, rng);
            }
        }

        if background_clicks.is_empty() {
            // No background points configured -> click at live cursor position between periodic drags!
            let target_ms = compute_jittered_ms(
                profile.quick_interval_ms,
                0,
                profile.global_jitter_percent,
                rng,
            );
            let (hold_dur, gap_dur) = split_click_timing(target_ms, hold_ms);

            if !perform_cursor_click(mouse, profile.quick_button, hold_dur, stop_flag, stop_wake)? {
                return Ok(false);
            }
            stats.clicks += 1;
            stats.maybe_emit(event_tx, false);

            let sleep_dur = cap_sleep_to_schedule(gap_dur, &schedule);
            if !interruptible_sleep(stop_flag, stop_wake, sleep_dur) {
                return Ok(false);
            }
            continue;
        }

        let pt = &background_clicks[bg_idx];
        bg_idx = (bg_idx + 1) % background_clicks.len();

        let target_ms = compute_jittered_ms(
            pt.interval_ms,
            pt.jitter_ms,
            profile.global_jitter_percent,
            rng,
        );
        let (hold_dur, gap_dur) = split_click_timing(target_ms, hold_ms);

        if !perform_single_click(
            mouse, profile, layout, mon, pt, hold_dur, stop_flag, stop_wake,
        )? {
            return Ok(false);
        }
        stats.clicks += 1;
        stats.maybe_emit(event_tx, false);

        if !infinite && schedule.is_empty() && stats.clicks >= target_limit {
            return Ok(true);
        }

        let sleep_dur = cap_sleep_to_schedule(gap_dur, &schedule);
        if !interruptible_sleep(stop_flag, stop_wake, sleep_dur) {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::MonitorInfo;
    use crate::model::{ClickTarget, MouseButton};
    use rand::SeedableRng;

    #[derive(Debug, Default)]
    struct MockPointer {
        abs_moves: Vec<(i32, i32)>,
        abs_clicks: Vec<MouseButton>,
        cursor_clicks: Vec<MouseButton>,
        abs_down: [bool; 3],
        cursor_down: [bool; 3],
        released_all_calls: usize,
        stop_after_cursor_clicks: Option<(usize, Arc<AtomicBool>, Arc<(Mutex<bool>, Condvar)>)>,
    }

    impl PointerOutput for MockPointer {
        fn move_abs(&mut self, abs_x: i32, abs_y: i32) -> std::io::Result<()> {
            self.abs_moves.push((abs_x, abs_y));
            Ok(())
        }

        fn button_down_abs(&mut self, button: MouseButton) -> std::io::Result<()> {
            self.abs_down[button.to_index() as usize] = true;
            Ok(())
        }

        fn button_up_abs(&mut self, button: MouseButton) -> std::io::Result<()> {
            let idx = button.to_index() as usize;
            if self.abs_down[idx] {
                self.abs_down[idx] = false;
                self.abs_clicks.push(button);
            }
            Ok(())
        }

        fn button_down_cursor(&mut self, button: MouseButton) -> std::io::Result<()> {
            self.cursor_down[button.to_index() as usize] = true;
            Ok(())
        }

        fn button_up_cursor(&mut self, button: MouseButton) -> std::io::Result<()> {
            let idx = button.to_index() as usize;
            if self.cursor_down[idx] {
                self.cursor_down[idx] = false;
                self.cursor_clicks.push(button);
                if let Some((limit, ref flag, ref wake)) = self.stop_after_cursor_clicks {
                    if self.cursor_clicks.len() >= limit {
                        flag.store(true, Ordering::SeqCst);
                        let (lock, cv) = &**wake;
                        *lock.lock().unwrap() = true;
                        cv.notify_all();
                    }
                }
            }
            Ok(())
        }

        fn release_all_buttons(&mut self) {
            self.abs_down = [false; 3];
            self.cursor_down = [false; 3];
            self.released_all_calls += 1;
        }
    }

    fn test_layout() -> DesktopLayout {
        DesktopLayout::from_monitors(vec![MonitorInfo {
            connector: "DP-2".into(),
            description: "Main".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
        }])
    }

    #[test]
    fn continuous_cursor_mode_runs_without_points_for_finite_count() {
        let mut p = Profile::default();
        p.mode = RunMode::Continuous;
        p.click_target = ClickTarget::Cursor;
        p.quick_button = MouseButton::Right;
        p.quick_interval_ms = 2;
        p.click_hold_ms = 1;
        p.global_jitter_percent = 0;
        p.infinite_run = false;
        p.repeat_count = 5;

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(1);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );

        assert_eq!(res, Ok(true));
        assert!(!armed.load(Ordering::Acquire));
        assert!(mouse.abs_moves.is_empty());
        assert!(mouse.abs_clicks.is_empty());
        assert_eq!(mouse.cursor_clicks, vec![MouseButton::Right; 5]);
        assert_eq!(stats.clicks, 5);
    }

    #[test]
    fn continuous_cursor_mode_runs_infinitely_until_stopped() {
        let mut p = Profile::default();
        p.mode = RunMode::Continuous;
        p.click_target = ClickTarget::Cursor;
        p.quick_interval_ms = 1;
        p.click_hold_ms = 1;
        p.global_jitter_percent = 0;
        p.infinite_run = true;

        let armed = AtomicBool::new(false);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_wake = Arc::new((Mutex::new(false), Condvar::new()));
        let mut mouse = MockPointer {
            stop_after_cursor_clicks: Some((6, Arc::clone(&stop_flag), Arc::clone(&stop_wake))),
            ..MockPointer::default()
        };
        let layout = test_layout();
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(2);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );

        assert_eq!(res, Ok(false));
        assert!(!armed.load(Ordering::Acquire));
        assert_eq!(mouse.cursor_clicks.len(), 6);
        assert!(mouse.abs_moves.is_empty());
    }

    #[test]
    fn continuous_points_mode_respects_finite_cycles_and_zero_point_cursor_fallback() {
        // Case A: Points mode with 0 points falls back cleanly to cursor clicking
        let mut empty_p = Profile::default();
        empty_p.mode = RunMode::Continuous;
        empty_p.click_target = ClickTarget::Points;
        empty_p.quick_interval_ms = 1;
        empty_p.click_hold_ms = 1;
        empty_p.global_jitter_percent = 0;
        empty_p.infinite_run = false;
        empty_p.repeat_count = 3;

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(3);

        let res = execute_profile(
            &mut mouse,
            &empty_p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );
        assert_eq!(res, Ok(true));
        assert_eq!(mouse.cursor_clicks.len(), 3);

        // Case B: Points mode with 2 enabled points runs exact finite cycles
        let mut multi_p = Profile::default();
        multi_p.mode = RunMode::Continuous;
        multi_p.click_target = ClickTarget::Points;
        multi_p.click_hold_ms = 1;
        multi_p.global_jitter_percent = 0;
        multi_p.infinite_run = false;
        multi_p.repeat_count = 2;

        let mut pt1 = ClickPoint::new(1, 1, 100.0, 100.0, false);
        pt1.interval_ms = 1;
        pt1.delay_after_ms = 0;
        pt1.click_count = 1;
        let mut pt2 = ClickPoint::new(2, 2, 200.0, 200.0, false);
        pt2.interval_ms = 1;
        pt2.delay_after_ms = 0;
        pt2.click_count = 1;
        multi_p.click_points = vec![pt1, pt2];

        let mut mouse2 = MockPointer::default();
        let mut stats2 = RunStats::default();
        let res2 = execute_profile(
            &mut mouse2,
            &multi_p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats2,
            &mut rng,
        );
        assert_eq!(res2, Ok(true));
        assert_eq!(mouse2.abs_clicks.len(), 4);
        assert_eq!(stats2.cycles, 2);

        // Case C: Points exist, but all are disabled -> explicit error
        multi_p.click_points.iter_mut().for_each(|c| c.enabled = false);
        let mut mouse3 = MockPointer::default();
        let mut stats3 = RunStats::default();
        let res3 = execute_profile(
            &mut mouse3,
            &multi_p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats3,
            &mut rng,
        );
        assert!(res3.is_err());
    }

    #[test]
    fn continuous_single_point_respects_profile_repeat_count_consistently() {
        let mut p = Profile::default();
        p.mode = RunMode::Continuous;
        p.click_target = ClickTarget::Points;
        p.click_hold_ms = 1;
        p.global_jitter_percent = 0;
        p.infinite_run = false;
        p.repeat_count = 4;

        // Even when the single point has click_count = 1, repeat_count = 4 must run 4 cycles (4 clicks).
        let mut pt = ClickPoint::new(1, 1, 250.0, 300.0, false);
        pt.interval_ms = 1;
        pt.delay_after_ms = 0;
        pt.click_count = 1;
        p.click_points = vec![pt];

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(31);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );
        assert_eq!(res, Ok(true));
        assert_eq!(mouse.abs_clicks.len(), 4);
        assert_eq!(stats.cycles, 4);
    }

    #[test]
    fn macro_mode_runs_at_cursor_when_no_actions_placed() {
        let mut p = Profile::default();
        p.mode = RunMode::Macro;
        p.quick_interval_ms = 1;
        p.click_hold_ms = 1;
        p.global_jitter_percent = 0;
        p.infinite_run = false;
        p.repeat_count = 4;

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(4);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );
        assert_eq!(res, Ok(true));
        assert_eq!(mouse.cursor_clicks.len(), 4);
        assert!(mouse.abs_moves.is_empty());
    }

    #[test]
    fn hybrid_mode_clicks_at_cursor_when_no_background_points_and_runs_finite() {
        let mut p = Profile::default();
        p.mode = RunMode::Hybrid;
        p.quick_interval_ms = 1;
        p.click_hold_ms = 1;
        p.global_jitter_percent = 0;
        p.infinite_run = false;
        p.repeat_count = 3;

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(5);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );
        assert_eq!(res, Ok(true));
        assert_eq!(mouse.cursor_clicks.len(), 3);
        assert!(mouse.abs_moves.is_empty());
    }

    #[test]
    fn split_click_timing_matches_fast_presets_and_never_underflows() {
        // Normal interval (100ms) with 12ms hold -> 12ms hold + 88ms gap = 100ms
        let (h1, g1) = split_click_timing(100, 12);
        assert_eq!(h1, Duration::from_millis(12));
        assert_eq!(g1, Duration::from_millis(88));

        // 10ms preset with default 12ms hold -> splits evenly to 5ms + 5ms = 10ms (100 CPS!)
        let (h2, g2) = split_click_timing(10, 12);
        assert_eq!(h2, Duration::from_millis(5));
        assert_eq!(g2, Duration::from_millis(5));

        // 1ms turbo with default 12ms hold -> 500us + 500us = 1ms (1000 CPS!)
        let (h3, g3) = split_click_timing(1, 12);
        assert_eq!(h3, Duration::from_micros(500));
        assert_eq!(g3, Duration::from_micros(500));

        // Zero interval never panics or produces zero hold/gap
        let (h4, g4) = split_click_timing(0, 50);
        assert!(h4 >= Duration::from_micros(300));
        assert!(g4 >= Duration::from_micros(300));
    }

    #[test]
    fn precancelled_run_does_not_click_and_never_arms_mouse_stop() {
        let mut p = Profile::default();
        p.mode = RunMode::Continuous;
        p.click_target = ClickTarget::Cursor;
        p.infinite_run = true;

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(true); // already cancelled before execute_profile starts
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(9);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            50,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );
        assert_eq!(res, Ok(false));
        assert!(mouse.cursor_clicks.is_empty());
        assert!(!armed.load(Ordering::Acquire));
    }

    #[test]
    fn macro_with_click_and_drag_executes_exact_cycles_and_releases_buttons() {
        let mut p = Profile::default();
        p.mode = RunMode::Macro;
        p.click_hold_ms = 1;
        p.macro_loop_delay_ms = 0;
        p.global_jitter_percent = 0;
        p.infinite_run = false;
        p.repeat_count = 2;

        let mut cp = ClickPoint::new(1, 1, 100.0, 200.0, false);
        cp.click_count = 1;
        cp.delay_after_ms = 0;
        let mut da = DragAction::new(2, 2, 150.0, 200.0, 350.0, 200.0);
        da.duration_ms = 30;
        da.steps = 4;
        da.delay_after_ms = 0;
        p.click_points.push(cp);
        p.drag_actions.push(da);

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(6);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );

        assert_eq!(res, Ok(true));
        assert_eq!(stats.clicks, 2);
        assert_eq!(stats.drags, 2);
        assert_eq!(stats.cycles, 2);
        assert_eq!(mouse.released_all_calls, 1);
        assert!(mouse.cursor_clicks.is_empty());
        assert_eq!(mouse.abs_clicks.len(), 4); // 2 clicks + 2 drag button down/up pairs
    }

    #[test]
    fn hybrid_with_only_drag_clicks_cursor_in_background_and_runs_periodic_drag() {
        let mut p = Profile::default();
        p.mode = RunMode::Hybrid;
        p.quick_interval_ms = 20;
        p.click_hold_ms = 1;
        p.global_jitter_percent = 0;
        p.hybrid_macro_interval_secs = 0.5;
        p.hybrid_macro_jitter_secs = 0.0;
        p.infinite_run = false;
        p.repeat_count = 1;

        let mut da = DragAction::new(1, 1, 100.0, 100.0, 300.0, 100.0);
        da.duration_ms = 30;
        da.steps = 4;
        da.delay_after_ms = 0;
        da.hybrid_every_secs = 0.2; // clamped to 0.5s in next_periodic_delay
        p.drag_actions.push(da);

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);

        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );

        assert_eq!(res, Ok(true));
        assert!(
            mouse.cursor_clicks.len() >= 5,
            "expected background cursor clicks while waiting for drag, got {}",
            mouse.cursor_clicks.len()
        );
        assert_eq!(stats.drags, 1);
        assert_eq!(stats.cycles, 1);
        assert_eq!(mouse.released_all_calls, 1);
    }

    #[test]
    fn hybrid_periodic_drag_is_not_delayed_by_slow_background_interval() {
        let mut p = Profile::default();
        p.mode = RunMode::Hybrid;
        p.quick_interval_ms = 5_000; // 5 seconds between background clicks!
        p.click_hold_ms = 1;
        p.global_jitter_percent = 0;
        p.hybrid_macro_interval_secs = 0.5;
        p.hybrid_macro_jitter_secs = 0.0;
        p.infinite_run = false;
        p.repeat_count = 1;

        let mut da = DragAction::new(1, 1, 100.0, 100.0, 300.0, 100.0);
        da.duration_ms = 30;
        da.steps = 4;
        da.delay_after_ms = 0;
        da.hybrid_every_secs = 0.5;
        p.drag_actions.push(da);

        let mut mouse = MockPointer::default();
        let layout = test_layout();
        let armed = AtomicBool::new(false);
        let stop_flag = AtomicBool::new(false);
        let stop_wake = (Mutex::new(false), Condvar::new());
        let (tx, _rx) = async_channel::unbounded();
        let mut stats = RunStats::default();
        let mut rng = rand::rngs::StdRng::seed_from_u64(8);

        let started = Instant::now();
        let res = execute_profile(
            &mut mouse,
            &p,
            &layout,
            layout.monitor_at(0),
            0,
            &armed,
            &stop_flag,
            &stop_wake,
            &tx,
            &mut stats,
            &mut rng,
        );
        let elapsed = started.elapsed();

        assert_eq!(res, Ok(true));
        assert_eq!(stats.drags, 1);
        assert_eq!(mouse.cursor_clicks.len(), 1);
        assert!(
            elapsed < Duration::from_millis(1_500),
            "periodic drag should fire at ~0.5s, not wait for 5s background click (took {elapsed:?})"
        );
    }
}
