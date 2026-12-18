use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::model::{ClickPoint, DragAction, MouseButton, Profile, RunMode, SafetyRect};
use crate::ui::point_popover::{
    show_click_point_popover, show_drag_action_popover, PopoverMutation,
};

const CLICK_RADIUS: f64 = 21.0;
const DRAG_RADIUS: f64 = 19.0;
const HIT_PADDING: f64 = 5.0;

#[derive(Debug, Clone, Copy)]
enum SafetyCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy)]
enum DragTarget {
    ClickCircle {
        id: u64,
        orig_x: f64,
        orig_y: f64,
    },
    DragStart {
        id: u64,
        orig_x: f64,
        orig_y: f64,
    },
    DragEnd {
        id: u64,
        orig_x: f64,
        orig_y: f64,
    },
    DragPair {
        id: u64,
        orig_sx: f64,
        orig_sy: f64,
        orig_ex: f64,
        orig_ey: f64,
    },
    SafetyCorner {
        corner: SafetyCorner,
        anchor_x: f64,
        anchor_y: f64,
    },
    SafetyMove {
        orig_x: f64,
        orig_y: f64,
    },
    SafetyNew {
        anchor_x: f64,
        anchor_y: f64,
    },
}

#[derive(Clone)]
pub struct OverlayEditorWindow {
    window: gtk4::Window,
    drawing_area: gtk4::DrawingArea,
    safety_toggle: gtk4::ToggleButton,
    counter_label: gtk4::Label,
    safety_edit_mode: Rc<Cell<bool>>,
    active_popover: Rc<RefCell<Option<gtk4::Popover>>>,
    profile: Rc<RefCell<Profile>>,
    on_profile_changed: Rc<dyn Fn()>,
}

impl OverlayEditorWindow {
    pub fn new(
        app: &impl IsA<gtk4::Application>,
        profile: Rc<RefCell<Profile>>,
        on_profile_changed: Rc<dyn Fn()>,
    ) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .title("AutoClickOnWayland — Chỉnh điểm")
            .decorated(false)
            .hide_on_close(true)
            .build();
        window.add_css_class("overlay-canvas-window");

        let root_overlay = gtk4::Overlay::new();
        let drawing_area = gtk4::DrawingArea::new();
        drawing_area.set_hexpand(true);
        drawing_area.set_vexpand(true);
        drawing_area.set_focusable(true);
        root_overlay.set_child(Some(&drawing_area));

        // Floating top-center HUD toolbar
        let hud_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        hud_box.add_css_class("overlay-hud");
        hud_box.set_halign(gtk4::Align::Center);
        hud_box.set_valign(gtk4::Align::Start);
        hud_box.set_margin_top(18);

        let add_click_btn = gtk4::Button::with_label("+ Điểm click");
        let add_drag_btn = gtk4::Button::with_label("+ Kéo thả");
        let safety_toggle = gtk4::ToggleButton::with_label("Khoanh vùng an toàn");
        let counter_label = gtk4::Label::new(Some("0 điểm"));
        counter_label.add_css_class("caption");
        counter_label.set_margin_start(4);
        counter_label.set_margin_end(4);
        let done_btn = gtk4::Button::with_label("Xong (Esc)");
        done_btn.add_css_class("suggested-action");

        hud_box.append(&add_click_btn);
        hud_box.append(&add_drag_btn);
        hud_box.append(&safety_toggle);
        hud_box.append(&counter_label);
        hud_box.append(&done_btn);
        root_overlay.add_overlay(&hud_box);

        window.set_child(Some(&root_overlay));

        let safety_edit_mode = Rc::new(Cell::new(false));
        let active_popover: Rc<RefCell<Option<gtk4::Popover>>> = Rc::new(RefCell::new(None));

        let editor = Self {
            window: window.clone(),
            drawing_area: drawing_area.clone(),
            safety_toggle: safety_toggle.clone(),
            counter_label: counter_label.clone(),
            safety_edit_mode: Rc::clone(&safety_edit_mode),
            active_popover: Rc::clone(&active_popover),
            profile: Rc::clone(&profile),
            on_profile_changed: Rc::clone(&on_profile_changed),
        };

        // Cairo render callback
        {
            let prof_rc = Rc::clone(&profile);
            let safety_mode_rc = Rc::clone(&safety_edit_mode);
            drawing_area.set_draw_func(move |_da, cr, w, h| {
                let prof = prof_rc.borrow().clone();
                draw_overlay(cr, w as f64, h as f64, &prof, safety_mode_rc.get());
            });
        }

        // HUD button handlers
        {
            let ed = editor.clone();
            add_click_btn.connect_clicked(move |_| {
                ed.spawn_click_point_near_center();
            });
        }
        {
            let ed = editor.clone();
            add_drag_btn.connect_clicked(move |_| {
                ed.spawn_drag_action_near_center();
            });
        }
        {
            let ed = editor.clone();
            safety_toggle.connect_toggled(move |btn| {
                let active = btn.is_active();
                ed.safety_edit_mode.set(active);
                if active {
                    let mut p = ed.profile.borrow_mut();
                    if !p.safety.clamp_enabled {
                        let (w, h) = ed.canvas_size();
                        if p.safety.clamp_rect.width < 20.0 || p.safety.clamp_rect.height < 20.0 {
                            p.safety.clamp_rect = SafetyRect {
                                x: (w * 0.2).round(),
                                y: (h * 0.2).round(),
                                width: (w * 0.6).round(),
                                height: (h * 0.6).round(),
                            };
                        }
                        p.safety.clamp_enabled = true;
                        drop(p);
                        (ed.on_profile_changed)();
                    }
                }
                ed.drawing_area.queue_draw();
            });
        }
        {
            let ed = editor.clone();
            done_btn.connect_clicked(move |_| {
                ed.close();
            });
        }

        // Escape closes overlay
        let key_ctrl = gtk4::EventControllerKey::new();
        {
            let ed = editor.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    ed.close();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        // Close request hides cleanly
        {
            let ed = editor.clone();
            window.connect_close_request(move |w| {
                if let Some(pop) = ed.active_popover.borrow_mut().take() {
                    pop.popdown();
                }
                w.set_visible(false);
                (ed.on_profile_changed)();
                glib::Propagation::Stop
            });
        }

        // Drag / Click / Resize gestures
        let drag_state: Rc<RefCell<Option<(DragTarget, f64, f64, f64)>>> =
            Rc::new(RefCell::new(None));

        let drag_gesture = gtk4::GestureDrag::new();
        drag_gesture.set_button(1);

        {
            let ed = editor.clone();
            let ds = Rc::clone(&drag_state);
            drag_gesture.connect_drag_begin(move |_, sx, sy| {
                if let Some(pop) = ed.active_popover.borrow_mut().take() {
                    pop.popdown();
                    *ds.borrow_mut() = None;
                    return;
                }
                let p = ed.profile.borrow();
                let hit = hit_test(&p, sx, sy, ed.safety_edit_mode.get());
                drop(p);
                *ds.borrow_mut() = hit.map(|t| (t, sx, sy, 0.0));
            });
        }

        {
            let ed = editor.clone();
            let ds = Rc::clone(&drag_state);
            drag_gesture.connect_drag_update(move |_, dx, dy| {
                let mut guard = ds.borrow_mut();
                let Some((target, start_x, start_y, ref mut max_dist)) = *guard else {
                    return;
                };
                *max_dist = (*max_dist).max(dx.hypot(dy));
                let cur_x = start_x + dx;
                let cur_y = start_y + dy;
                let (w, h) = ed.canvas_size();
                let max_x = (w - 1.0).max(1.0);
                let max_y = (h - 1.0).max(1.0);

                let mut p = ed.profile.borrow_mut();
                match target {
                    DragTarget::ClickCircle { id, orig_x, orig_y } => {
                        if let Some(cp) = p.click_points.iter_mut().find(|c| c.id == id) {
                            cp.x = (orig_x + dx).clamp(0.0, max_x);
                            cp.y = (orig_y + dy).clamp(0.0, max_y);
                        }
                    }
                    DragTarget::DragStart { id, orig_x, orig_y } => {
                        if let Some(da) = p.drag_actions.iter_mut().find(|d| d.id == id) {
                            da.start_x = (orig_x + dx).clamp(0.0, max_x);
                            da.start_y = (orig_y + dy).clamp(0.0, max_y);
                        }
                    }
                    DragTarget::DragEnd { id, orig_x, orig_y } => {
                        if let Some(da) = p.drag_actions.iter_mut().find(|d| d.id == id) {
                            da.end_x = (orig_x + dx).clamp(0.0, max_x);
                            da.end_y = (orig_y + dy).clamp(0.0, max_y);
                        }
                    }
                    DragTarget::DragPair {
                        id,
                        orig_sx,
                        orig_sy,
                        orig_ex,
                        orig_ey,
                    } => {
                        if let Some(da) = p.drag_actions.iter_mut().find(|d| d.id == id) {
                            da.start_x = (orig_sx + dx).clamp(0.0, max_x);
                            da.start_y = (orig_sy + dy).clamp(0.0, max_y);
                            da.end_x = (orig_ex + dx).clamp(0.0, max_x);
                            da.end_y = (orig_ey + dy).clamp(0.0, max_y);
                        }
                    }
                    DragTarget::SafetyCorner {
                        corner: _,
                        anchor_x,
                        anchor_y,
                    }
                    | DragTarget::SafetyNew { anchor_x, anchor_y } => {
                        let cx = cur_x.clamp(0.0, max_x);
                        let cy = cur_y.clamp(0.0, max_y);
                        p.safety.clamp_enabled = true;
                        p.safety.clamp_rect = SafetyRect {
                            x: anchor_x,
                            y: anchor_y,
                            width: cx - anchor_x,
                            height: cy - anchor_y,
                        }
                        .normalized();
                    }
                    DragTarget::SafetyMove { orig_x, orig_y } => {
                        let rw = p.safety.clamp_rect.width;
                        let rh = p.safety.clamp_rect.height;
                        p.safety.clamp_rect.x = (orig_x + dx).clamp(0.0, (max_x - rw).max(0.0));
                        p.safety.clamp_rect.y = (orig_y + dy).clamp(0.0, (max_y - rh).max(0.0));
                    }
                }
                drop(p);
                ed.drawing_area.queue_draw();
            });
        }

        {
            let ed = editor.clone();
            let ds = Rc::clone(&drag_state);
            drag_gesture.connect_drag_end(move |_, dx, dy| {
                let Some((target, _, _, max_dist)) = ds.borrow_mut().take() else {
                    return;
                };
                let moved = max_dist >= 6.0 || dx.hypot(dy) >= 6.0;
                if !moved {
                    match target {
                        DragTarget::ClickCircle { id, .. } => {
                            let pt = ed
                                .profile
                                .borrow()
                                .click_points
                                .iter()
                                .find(|c| c.id == id)
                                .cloned();
                            if let Some(point) = pt {
                                ed.open_click_popover(point);
                            }
                        }
                        DragTarget::DragStart { id, .. } => {
                            let dr = ed
                                .profile
                                .borrow()
                                .drag_actions
                                .iter()
                                .find(|d| d.id == id)
                                .cloned();
                            if let Some(drag) = dr {
                                let ax = drag.start_x;
                                let ay = drag.start_y;
                                ed.open_drag_popover(drag, ax, ay);
                            }
                        }
                        DragTarget::DragEnd { id, .. } => {
                            let dr = ed
                                .profile
                                .borrow()
                                .drag_actions
                                .iter()
                                .find(|d| d.id == id)
                                .cloned();
                            if let Some(drag) = dr {
                                let ax = drag.end_x;
                                let ay = drag.end_y;
                                ed.open_drag_popover(drag, ax, ay);
                            }
                        }
                        DragTarget::DragPair { id, .. } => {
                            let dr = ed
                                .profile
                                .borrow()
                                .drag_actions
                                .iter()
                                .find(|d| d.id == id)
                                .cloned();
                            if let Some(drag) = dr {
                                let ax = (drag.start_x + drag.end_x) * 0.5;
                                let ay = (drag.start_y + drag.end_y) * 0.5;
                                ed.open_drag_popover(drag, ax, ay);
                            }
                        }
                        DragTarget::SafetyCorner { .. }
                        | DragTarget::SafetyMove { .. }
                        | DragTarget::SafetyNew { .. } => {}
                    }
                } else {
                    {
                        let mut p = ed.profile.borrow_mut();
                        p.safety.clamp_rect = p.safety.clamp_rect.normalized();
                    }
                    ed.refresh_hud();
                    (ed.on_profile_changed)();
                }
            });
        }

        drawing_area.add_controller(drag_gesture);

        // Hover cursor feedback
        let motion_ctrl = gtk4::EventControllerMotion::new();
        {
            let ed = editor.clone();
            motion_ctrl.connect_motion(move |_, x, y| {
                let p = ed.profile.borrow();
                let hit = hit_test(&p, x, y, ed.safety_edit_mode.get());
                drop(p);
                let cursor_name = match hit {
                    Some(DragTarget::SafetyCorner {
                        corner: SafetyCorner::TopLeft | SafetyCorner::BottomRight,
                        ..
                    }) => "nwse-resize",
                    Some(DragTarget::SafetyCorner {
                        corner: SafetyCorner::TopRight | SafetyCorner::BottomLeft,
                        ..
                    }) => "nesw-resize",
                    Some(
                        DragTarget::ClickCircle { .. }
                        | DragTarget::DragStart { .. }
                        | DragTarget::DragEnd { .. }
                        | DragTarget::DragPair { .. }
                        | DragTarget::SafetyMove { .. },
                    ) => "grab",
                    _ if ed.safety_edit_mode.get() => "crosshair",
                    _ => "default",
                };
                ed.drawing_area.set_cursor_from_name(Some(cursor_name));
            });
        }
        drawing_area.add_controller(motion_ctrl);

        editor.refresh_hud();
        editor
    }

    pub fn open_on_monitor(
        &self,
        monitor: Option<&gdk::Monitor>,
        safety_mode: bool,
        activation_token: Option<&str>,
    ) {
        self.safety_edit_mode.set(safety_mode);
        self.safety_toggle.set_active(safety_mode);
        self.refresh_hud();
        self.drawing_area.queue_draw();
        if let Some(tok) = activation_token {
            self.window.set_startup_id(tok);
        }
        if let Some(mon) = monitor {
            self.window.fullscreen_on_monitor(mon);
        } else {
            self.window.fullscreen();
        }
        self.window.present();
    }

    pub fn close(&self) {
        if let Some(pop) = self.active_popover.borrow_mut().take() {
            pop.popdown();
        }
        self.window.set_visible(false);
        (self.on_profile_changed)();
    }

    pub fn hide(&self) {
        if let Some(pop) = self.active_popover.borrow_mut().take() {
            pop.popdown();
        }
        self.window.set_visible(false);
    }

    pub fn destroy(&self) {
        self.hide();
        self.window.destroy();
    }

    pub fn is_visible(&self) -> bool {
        self.window.is_visible()
    }

    pub fn queue_draw(&self) {
        self.refresh_hud();
        self.drawing_area.queue_draw();
    }

    fn canvas_size(&self) -> (f64, f64) {
        let w = self.drawing_area.width();
        let h = self.drawing_area.height();
        (
            if w > 0 { w as f64 } else { 1600.0 },
            if h > 0 { h as f64 } else { 900.0 },
        )
    }

    fn refresh_hud(&self) {
        let p = self.profile.borrow();
        self.counter_label.set_text(&format!(
            "{} điểm • {} kéo thả",
            p.click_points.len(),
            p.drag_actions.len()
        ));
    }

    fn spawn_click_point_near_center(&self) {
        let (w, h) = self.canvas_size();
        {
            let mut p = self.profile.borrow_mut();
            let idx = p.click_points.len();
            let angle = (idx as f64) * 0.9;
            let radius = 36.0 * ((idx % 5) as f64);
            let cx = (w * 0.5 + angle.cos() * radius).clamp(40.0, (w - 40.0).max(40.0));
            let cy = (h * 0.5 + angle.sin() * radius).clamp(80.0, (h - 40.0).max(80.0));
            let id = p.next_id();
            let order = p.next_order();
            let is_first = p.click_points.is_empty();
            let mut cp = ClickPoint::new(id, order, cx.round(), cy.round(), is_first);
            cp.button = p.quick_button;
            cp.interval_ms = p.quick_interval_ms.clamp(1, 60_000);
            p.click_points.push(cp);
        }
        self.refresh_hud();
        self.drawing_area.queue_draw();
        (self.on_profile_changed)();
    }

    fn spawn_drag_action_near_center(&self) {
        let (w, h) = self.canvas_size();
        {
            let mut p = self.profile.borrow_mut();
            let idx = p.drag_actions.len() as f64;
            let offset_y = (idx * 48.0) % 240.0 - 80.0;
            let sx = (w * 0.5 - 150.0).clamp(40.0, (w - 40.0).max(40.0));
            let ex = (w * 0.5 + 150.0).clamp(40.0, (w - 40.0).max(40.0));
            let y = (h * 0.5 + offset_y).clamp(90.0, (h - 40.0).max(90.0));
            let id = p.next_id();
            let order = p.next_order();
            p.drag_actions.push(DragAction::new(
                id,
                order,
                sx.round(),
                y.round(),
                ex.round(),
                y.round(),
            ));
        }
        self.refresh_hud();
        self.drawing_area.queue_draw();
        (self.on_profile_changed)();
    }

    fn mutation_callback(&self) -> Rc<dyn Fn(PopoverMutation)> {
        let ed = self.clone();
        Rc::new(move |mutation| {
            {
                let mut p = ed.profile.borrow_mut();
                match mutation {
                    PopoverMutation::UpdateClick(updated) => {
                        if let Some(cp) = p.click_points.iter_mut().find(|c| c.id == updated.id) {
                            *cp = updated;
                            cp.sanitize();
                        }
                    }
                    PopoverMutation::DeleteClick(id) => {
                        p.click_points.retain(|c| c.id != id);
                    }
                    PopoverMutation::UpdateDrag(updated) => {
                        if let Some(da) = p.drag_actions.iter_mut().find(|d| d.id == updated.id) {
                            *da = updated;
                            da.sanitize();
                        }
                    }
                    PopoverMutation::SwapDrag(id) => {
                        if let Some(da) = p.drag_actions.iter_mut().find(|d| d.id == id) {
                            std::mem::swap(&mut da.start_x, &mut da.end_x);
                            std::mem::swap(&mut da.start_y, &mut da.end_y);
                        }
                    }
                    PopoverMutation::DeleteDrag(id) => {
                        p.drag_actions.retain(|d| d.id != id);
                    }
                }
            }
            ed.refresh_hud();
            ed.drawing_area.queue_draw();
            (ed.on_profile_changed)();
        })
    }

    fn open_click_popover(&self, point: ClickPoint) {
        let ax = point.x;
        let ay = point.y;
        show_click_point_popover(
            &self.drawing_area,
            &self.active_popover,
            point,
            ax,
            ay,
            self.mutation_callback(),
        );
    }

    fn open_drag_popover(&self, drag: DragAction, anchor_x: f64, anchor_y: f64) {
        show_drag_action_popover(
            &self.drawing_area,
            &self.active_popover,
            drag,
            anchor_x,
            anchor_y,
            self.mutation_callback(),
        );
    }
}

fn dist_to_segment(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return (px - x1).hypot(py - y1);
    }
    let t = (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = x1 + t * dx;
    let proj_y = y1 + t * dy;
    (px - proj_x).hypot(py - proj_y)
}

fn hit_test(profile: &Profile, x: f64, y: f64, safety_mode: bool) -> Option<DragTarget> {
    if safety_mode && profile.safety.clamp_enabled {
        let r = profile.safety.clamp_rect.normalized();
        let corners = [
            (SafetyCorner::TopLeft, r.x, r.y, r.x + r.width, r.y + r.height),
            (SafetyCorner::TopRight, r.x + r.width, r.y, r.x, r.y + r.height),
            (SafetyCorner::BottomLeft, r.x, r.y + r.height, r.x + r.width, r.y),
            (SafetyCorner::BottomRight, r.x + r.width, r.y + r.height, r.x, r.y),
        ];
        for (corner, cx, cy, ax, ay) in corners {
            if (x - cx).hypot(y - cy) <= 16.0 {
                return Some(DragTarget::SafetyCorner {
                    corner,
                    anchor_x: ax,
                    anchor_y: ay,
                });
            }
        }
    }

    for cp in profile.click_points.iter().rev() {
        if (x - cp.x).hypot(y - cp.y) <= CLICK_RADIUS + HIT_PADDING {
            return Some(DragTarget::ClickCircle {
                id: cp.id,
                orig_x: cp.x,
                orig_y: cp.y,
            });
        }
    }

    for da in profile.drag_actions.iter().rev() {
        if (x - da.start_x).hypot(y - da.start_y) <= DRAG_RADIUS + HIT_PADDING {
            return Some(DragTarget::DragStart {
                id: da.id,
                orig_x: da.start_x,
                orig_y: da.start_y,
            });
        }
        if (x - da.end_x).hypot(y - da.end_y) <= DRAG_RADIUS + HIT_PADDING {
            return Some(DragTarget::DragEnd {
                id: da.id,
                orig_x: da.end_x,
                orig_y: da.end_y,
            });
        }
        let seg_dist = dist_to_segment(x, y, da.start_x, da.start_y, da.end_x, da.end_y);
        if seg_dist <= 16.0 {
            return Some(DragTarget::DragPair {
                id: da.id,
                orig_sx: da.start_x,
                orig_sy: da.start_y,
                orig_ex: da.end_x,
                orig_ey: da.end_y,
            });
        }
    }

    if safety_mode {
        let r = profile.safety.clamp_rect.normalized();
        if profile.safety.clamp_enabled && r.contains_point(x, y) {
            return Some(DragTarget::SafetyMove {
                orig_x: r.x,
                orig_y: r.y,
            });
        }
        return Some(DragTarget::SafetyNew {
            anchor_x: x,
            anchor_y: y,
        });
    }

    None
}

fn button_rgb(btn: MouseButton, enabled: bool) -> (f64, f64, f64) {
    if !enabled {
        return (0.55, 0.56, 0.59);
    }
    match btn {
        MouseButton::Left => (0.208, 0.518, 0.894),   // #3584e4
        MouseButton::Right => (0.902, 0.380, 0.000),  // #e66100
        MouseButton::Middle => (0.569, 0.255, 0.675), // #9141ac
    }
}

fn draw_pill(
    cr: &gtk4::cairo::Context,
    cx: f64,
    cy: f64,
    text: &str,
    bg_rgba: (f64, f64, f64, f64),
    fg_rgb: (f64, f64, f64),
    font_size: f64,
) {
    cr.save().ok();
    cr.set_font_size(font_size);
    if let Ok(ext) = cr.text_extents(text) {
        let pad_x = 7.0;
        let pad_y = 3.5;
        let w = ext.width() + pad_x * 2.0;
        let h = ext.height() + pad_y * 2.0;
        let x0 = cx - w * 0.5;
        let y0 = cy - h * 0.5;
        let r = (h * 0.5).min(8.0);

        cr.new_sub_path();
        cr.arc(x0 + w - r, y0 + r, r, -PI / 2.0, 0.0);
        cr.arc(x0 + w - r, y0 + h - r, r, 0.0, PI / 2.0);
        cr.arc(x0 + r, y0 + h - r, r, PI / 2.0, PI);
        cr.arc(x0 + r, y0 + r, r, PI, 1.5 * PI);
        cr.close_path();

        cr.set_source_rgba(bg_rgba.0, bg_rgba.1, bg_rgba.2, bg_rgba.3);
        let _ = cr.fill();

        cr.set_source_rgb(fg_rgb.0, fg_rgb.1, fg_rgb.2);
        cr.move_to(cx - ext.width() * 0.5 - ext.x_bearing(), cy + ext.height() * 0.5);
        let _ = cr.show_text(text);
    }
    cr.restore().ok();
}

fn draw_overlay(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    profile: &Profile,
    safety_mode: bool,
) {
    // Clear to transparent first
    cr.set_operator(gtk4::cairo::Operator::Source);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
    let _ = cr.paint();
    cr.set_operator(gtk4::cairo::Operator::Over);

    let safety_rect = profile.safety.clamp_rect.normalized();

    if profile.safety.clamp_enabled {
        // Dim outside safety box using even-odd cutout
        cr.save().ok();
        cr.set_fill_rule(gtk4::cairo::FillRule::EvenOdd);
        cr.rectangle(0.0, 0.0, w, h);
        cr.rectangle(
            safety_rect.x,
            safety_rect.y,
            safety_rect.width,
            safety_rect.height,
        );
        cr.set_source_rgba(0.02, 0.03, 0.06, 0.48);
        let _ = cr.fill();
        cr.restore().ok();

        // Lighter tint inside safety box
        cr.set_source_rgba(0.04, 0.06, 0.10, 0.10);
        cr.rectangle(
            safety_rect.x,
            safety_rect.y,
            safety_rect.width,
            safety_rect.height,
        );
        let _ = cr.fill();
    } else {
        cr.set_source_rgba(0.03, 0.05, 0.08, 0.24);
        let _ = cr.paint();
    }

    // Draw safety clamp rect border & handles
    if profile.safety.clamp_enabled || safety_mode {
        cr.save().ok();
        if safety_mode {
            cr.set_source_rgba(0.18, 0.76, 0.49, 0.95);
            cr.set_line_width(2.5);
        } else {
            cr.set_source_rgba(0.18, 0.76, 0.49, 0.75);
            cr.set_line_width(2.0);
        }
        cr.set_dash(&[9.0, 6.0], 0.0);
        cr.rectangle(
            safety_rect.x,
            safety_rect.y,
            safety_rect.width,
            safety_rect.height,
        );
        let _ = cr.stroke();
        cr.restore().ok();

        if safety_mode {
            let corners = [
                (safety_rect.x, safety_rect.y),
                (safety_rect.x + safety_rect.width, safety_rect.y),
                (safety_rect.x, safety_rect.y + safety_rect.height),
                (
                    safety_rect.x + safety_rect.width,
                    safety_rect.y + safety_rect.height,
                ),
            ];
            for (cx, cy) in corners {
                cr.set_source_rgb(0.18, 0.76, 0.49);
                cr.rectangle(cx - 5.5, cy - 5.5, 11.0, 11.0);
                let _ = cr.fill_preserve();
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.set_line_width(1.5);
                let _ = cr.stroke();
            }
        }

        let badge = format!(
            "Vùng an toàn: {:.0}×{:.0}",
            safety_rect.width, safety_rect.height
        );
        draw_pill(
            cr,
            (safety_rect.x + 88.0).min(w - 90.0).max(90.0),
            (safety_rect.y - 14.0).max(16.0),
            &badge,
            (0.09, 0.16, 0.13, 0.90),
            (0.56, 0.94, 0.64),
            12.0,
        );
    }

    // Draw Drag pairs
    for drag in &profile.drag_actions {
        let alpha = if drag.enabled { 1.0 } else { 0.45 };
        let dx = drag.end_x - drag.start_x;
        let dy = drag.end_y - drag.start_y;
        let dist = dx.hypot(dy);

        if dist > DRAG_RADIUS * 2.1 {
            let ux = dx / dist;
            let uy = dy / dist;
            let line_sx = drag.start_x + ux * (DRAG_RADIUS + 2.0);
            let line_sy = drag.start_y + uy * (DRAG_RADIUS + 2.0);
            let tip_x = drag.end_x - ux * (DRAG_RADIUS + 3.0);
            let tip_y = drag.end_y - uy * (DRAG_RADIUS + 3.0);
            let arrow_len = 13.0;
            let arrow_w = 6.5;
            let base_x = tip_x - ux * arrow_len;
            let base_y = tip_y - uy * arrow_len;

            // Shadow
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.45 * alpha);
            cr.set_line_width(5.0);
            cr.move_to(line_sx, line_sy);
            cr.line_to(base_x, base_y);
            let _ = cr.stroke();

            // Main shaft
            cr.set_source_rgba(0.96, 0.76, 0.07, 0.92 * alpha);
            cr.set_line_width(3.0);
            cr.move_to(line_sx, line_sy);
            cr.line_to(base_x, base_y);
            let _ = cr.stroke();

            // Arrowhead
            let px = -uy;
            let py = ux;
            cr.new_path();
            cr.move_to(tip_x, tip_y);
            cr.line_to(base_x + px * arrow_w, base_y + py * arrow_w);
            cr.line_to(base_x - px * arrow_w, base_y - py * arrow_w);
            cr.close_path();
            cr.set_source_rgba(0.96, 0.76, 0.07, 0.95 * alpha);
            let _ = cr.fill();
        }

        // Start circle A (emerald) & End circle B (amber)
        draw_drag_endpoint(
            cr,
            drag.start_x,
            drag.start_y,
            (0.18, 0.76, 0.49),
            &format!("#{}A", drag.order),
            alpha,
            profile.safety.clamp_enabled
                && !safety_rect.contains_point(drag.start_x, drag.start_y),
        );
        draw_drag_endpoint(
            cr,
            drag.end_x,
            drag.end_y,
            (0.96, 0.76, 0.07),
            &format!("#{}B", drag.order),
            alpha,
            profile.safety.clamp_enabled && !safety_rect.contains_point(drag.end_x, drag.end_y),
        );

        let mid_x = (drag.start_x + drag.end_x) * 0.5;
        let mid_y = (drag.start_y + drag.end_y) * 0.5;
        let mid_text = if profile.mode == RunMode::Hybrid {
            let secs = if drag.hybrid_every_secs > 0.0 {
                drag.hybrid_every_secs
            } else {
                profile.hybrid_macro_interval_secs
            };
            format!("{}ms • {:.0}s", drag.duration_ms, secs)
        } else {
            format!("{}ms", drag.duration_ms)
        };
        draw_pill(
            cr,
            mid_x,
            mid_y - 16.0,
            &mid_text,
            (0.08, 0.10, 0.14, 0.88),
            (1.0, 0.94, 0.75),
            11.0,
        );
    }

    // Draw Click circles
    for cp in &profile.click_points {
        let (r, g, b) = button_rgb(cp.button, cp.enabled);
        let alpha = if cp.enabled { 1.0 } else { 0.5 };
        let out_of_bounds =
            profile.safety.clamp_enabled && !safety_rect.contains_point(cp.x, cp.y);

        if out_of_bounds {
            cr.save().ok();
            cr.set_source_rgba(0.96, 0.50, 0.05, 0.95);
            cr.set_line_width(2.2);
            cr.set_dash(&[4.0, 4.0], 0.0);
            cr.arc(cp.x, cp.y, CLICK_RADIUS + 6.0, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.restore().ok();
        }

        // Translucent fill + crisp border
        cr.set_source_rgba(r, g, b, 0.22 * alpha);
        cr.arc(cp.x, cp.y, CLICK_RADIUS, 0.0, 2.0 * PI);
        let _ = cr.fill();

        cr.set_source_rgba(0.0, 0.0, 0.0, 0.50 * alpha);
        cr.set_line_width(4.5);
        cr.arc(cp.x, cp.y, CLICK_RADIUS, 0.0, 2.0 * PI);
        let _ = cr.stroke();

        cr.set_source_rgba(r, g, b, 0.96 * alpha);
        cr.set_line_width(2.5);
        cr.arc(cp.x, cp.y, CLICK_RADIUS, 0.0, 2.0 * PI);
        let _ = cr.stroke();

        // Center aim crosshair + 2.5px dot
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.85 * alpha);
        cr.set_line_width(1.2);
        cr.move_to(cp.x - 7.0, cp.y);
        cr.line_to(cp.x + 7.0, cp.y);
        cr.move_to(cp.x, cp.y - 7.0);
        cr.line_to(cp.x, cp.y + 7.0);
        let _ = cr.stroke();

        cr.set_source_rgba(1.0, 1.0, 1.0, 0.98 * alpha);
        cr.arc(cp.x, cp.y, 2.5, 0.0, 2.0 * PI);
        let _ = cr.fill();

        // Order badge top-right
        draw_pill(
            cr,
            cp.x + CLICK_RADIUS - 2.0,
            cp.y - CLICK_RADIUS + 2.0,
            &format!("#{}", cp.order),
            (0.08, 0.10, 0.14, 0.92),
            (1.0, 1.0, 1.0),
            11.0,
        );

        // Speed/count pill underneath
        let count_str = if cp.click_count == 0 {
            "∞".to_string()
        } else {
            format!("×{}", cp.click_count)
        };
        let sub = format!(
            "{} • {}ms {}",
            cp.button.short_label(),
            cp.interval_ms,
            count_str
        );
        draw_pill(
            cr,
            cp.x,
            cp.y + CLICK_RADIUS + 14.0,
            &sub,
            (0.08, 0.10, 0.14, 0.86),
            (0.92, 0.95, 1.0),
            11.0,
        );
    }
}

fn draw_drag_endpoint(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    rgb: (f64, f64, f64),
    badge: &str,
    alpha: f64,
    out_of_bounds: bool,
) {
    if out_of_bounds {
        cr.save().ok();
        cr.set_source_rgba(0.96, 0.45, 0.05, 0.95);
        cr.set_line_width(2.2);
        cr.set_dash(&[4.0, 4.0], 0.0);
        cr.arc(x, y, DRAG_RADIUS + 6.0, 0.0, 2.0 * PI);
        let _ = cr.stroke();
        cr.restore().ok();
    }

    cr.set_source_rgba(rgb.0, rgb.1, rgb.2, 0.24 * alpha);
    cr.arc(x, y, DRAG_RADIUS, 0.0, 2.0 * PI);
    let _ = cr.fill();

    cr.set_source_rgba(0.0, 0.0, 0.0, 0.50 * alpha);
    cr.set_line_width(4.2);
    cr.arc(x, y, DRAG_RADIUS, 0.0, 2.0 * PI);
    let _ = cr.stroke();

    cr.set_source_rgba(rgb.0, rgb.1, rgb.2, 0.96 * alpha);
    cr.set_line_width(2.5);
    cr.arc(x, y, DRAG_RADIUS, 0.0, 2.0 * PI);
    let _ = cr.stroke();

    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95 * alpha);
    cr.arc(x, y, 2.3, 0.0, 2.0 * PI);
    let _ = cr.fill();

    draw_pill(
        cr,
        x + DRAG_RADIUS - 2.0,
        y - DRAG_RADIUS + 2.0,
        badge,
        (0.08, 0.10, 0.14, 0.92),
        (1.0, 1.0, 1.0),
        10.5,
    );
}
