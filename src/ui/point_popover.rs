use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::model::{ClickPoint, DragAction, HybridRole, MouseButton};

#[derive(Debug, Clone)]
pub enum PopoverMutation {
    UpdateClick(ClickPoint),
    DeleteClick(u64),
    UpdateDrag(DragAction),
    SwapDrag(u64),
    DeleteDrag(u64),
}

fn format_cps(interval_ms: u64) -> String {
    let cps = 1000.0 / (interval_ms.max(1) as f64);
    if cps >= 10.0 {
        format!("{cps:.1} CPS")
    } else {
        format!("{cps:.2} CPS")
    }
}

fn add_form_row(grid: &gtk4::Grid, row: i32, title: &str, widget: &impl IsA<gtk4::Widget>) {
    let lbl = gtk4::Label::new(Some(title));
    lbl.set_xalign(0.0);
    lbl.add_css_class("dim-label");
    grid.attach(&lbl, 0, row, 1, 1);
    grid.attach(widget, 1, row, 1, 1);
}

fn prepare_popover(
    parent: &impl IsA<gtk4::Widget>,
    active_slot: &Rc<RefCell<Option<gtk4::Popover>>>,
    anchor_x: f64,
    anchor_y: f64,
) -> gtk4::Popover {
    if let Some(prev) = active_slot.borrow_mut().take() {
        prev.popdown();
    }

    let popover = gtk4::Popover::new();
    popover.set_parent(parent);
    popover.set_has_arrow(true);
    popover.set_autohide(true);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(
        anchor_x.round() as i32,
        anchor_y.round() as i32,
        2,
        2,
    )));

    let slot_weak = Rc::downgrade(active_slot);
    popover.connect_closed(move |p| {
        if let Some(slot) = slot_weak.upgrade() {
            let mut guard = slot.borrow_mut();
            if guard.as_ref().is_some_and(|cur| cur == p) {
                *guard = None;
            }
        }
        let p_clone = p.clone();
        glib::idle_add_local_once(move || {
            p_clone.unparent();
        });
    });

    *active_slot.borrow_mut() = Some(popover.clone());
    popover
}

pub fn show_click_point_popover(
    parent: &impl IsA<gtk4::Widget>,
    active_slot: &Rc<RefCell<Option<gtk4::Popover>>>,
    point: ClickPoint,
    anchor_x: f64,
    anchor_y: f64,
    on_mutate: Rc<dyn Fn(PopoverMutation)>,
) {
    let popover = prepare_popover(parent, active_slot, anchor_x, anchor_y);
    let state = Rc::new(RefCell::new(point.clone()));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.set_margin_top(10);
    root.set_margin_bottom(10);
    root.set_margin_start(12);
    root.set_margin_end(12);
    root.set_width_request(310);

    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let title = gtk4::Label::new(Some(&format!(
        "Điểm click ({:.0}, {:.0})",
        point.x, point.y
    )));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.add_css_class("heading");
    header.append(&title);

    let enable_switch = gtk4::Switch::new();
    enable_switch.set_active(point.enabled);
    enable_switch.set_valign(gtk4::Align::Center);
    enable_switch.set_tooltip_text(Some("Bật / tắt điểm này"));
    header.append(&enable_switch);
    root.append(&header);

    let grid = gtk4::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(12);

    // 0: Label
    let label_entry = gtk4::Entry::new();
    label_entry.set_text(&point.label);
    label_entry.set_hexpand(true);
    add_form_row(&grid, 0, "Nhãn", &label_entry);

    // 1: Order
    let order_spin = gtk4::SpinButton::with_range(1.0, 999.0, 1.0);
    order_spin.set_value(point.order as f64);
    add_form_row(&grid, 1, "Thứ tự chạy", &order_spin);

    // 2: Mouse button
    let btn_model = gtk4::StringList::new(&["Chuột trái", "Chuột phải", "Chuột giữa"]);
    let btn_dd = gtk4::DropDown::new(Some(btn_model), gtk4::Expression::NONE);
    btn_dd.set_selected(point.button.to_index());
    add_form_row(&grid, 2, "Nút chuột", &btn_dd);

    // 3: Interval ms + live CPS
    let interval_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let interval_spin = gtk4::SpinButton::with_range(1.0, 60_000.0, 5.0);
    interval_spin.set_value(point.interval_ms as f64);
    interval_spin.set_hexpand(true);
    let cps_label = gtk4::Label::new(Some(&format_cps(point.interval_ms)));
    cps_label.add_css_class("dim-label");
    cps_label.add_css_class("caption");
    interval_box.append(&interval_spin);
    interval_box.append(&cps_label);
    add_form_row(&grid, 3, "Tốc độ (ms)", &interval_box);

    // 4: Jitter ms
    let jitter_spin = gtk4::SpinButton::with_range(0.0, 5_000.0, 5.0);
    jitter_spin.set_value(point.jitter_ms as f64);
    add_form_row(&grid, 4, "Ngẫu nhiên (±ms)", &jitter_spin);

    // 5: Click count
    let count_spin = gtk4::SpinButton::with_range(0.0, 100_000.0, 1.0);
    count_spin.set_value(point.click_count as f64);
    count_spin.set_tooltip_text(Some("0 = Vô hạn trong Auto Click, hoặc 1 lần trong Macro"));
    add_form_row(&grid, 5, "Số lần (0=∞)", &count_spin);

    // 6: Delay after ms
    let delay_spin = gtk4::SpinButton::with_range(0.0, 60_000.0, 10.0);
    delay_spin.set_value(point.delay_after_ms as f64);
    add_form_row(&grid, 6, "Trễ sau bước (ms)", &delay_spin);

    // 7: Hybrid role
    let role_model = gtk4::StringList::new(&[
        HybridRole::Background.display_name(),
        HybridRole::PeriodicMacro.display_name(),
    ]);
    let role_dd = gtk4::DropDown::new(Some(role_model), gtk4::Expression::NONE);
    role_dd.set_selected(point.hybrid_role.to_index());
    add_form_row(&grid, 7, "Trong Kết hợp", &role_dd);

    root.append(&grid);

    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    footer.set_margin_top(4);
    let delete_btn = gtk4::Button::with_label("Xóa điểm");
    delete_btn.add_css_class("destructive-action");
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let close_btn = gtk4::Button::with_label("Đóng");
    close_btn.add_css_class("suggested-action");
    footer.append(&delete_btn);
    footer.append(&spacer);
    footer.append(&close_btn);
    root.append(&footer);

    // Bind live updates
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        enable_switch.connect_state_set(move |_, active| {
            let mut pt = st.borrow_mut();
            pt.enabled = active;
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
            glib::Propagation::Proceed
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        label_entry.connect_changed(move |e| {
            let mut pt = st.borrow_mut();
            pt.label = e.text().to_string();
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        order_spin.connect_value_changed(move |s| {
            let mut pt = st.borrow_mut();
            pt.order = s.value().round().max(1.0) as u32;
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        btn_dd.connect_selected_notify(move |dd| {
            let mut pt = st.borrow_mut();
            pt.button = MouseButton::from_index(dd.selected());
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        let cps = cps_label.clone();
        interval_spin.connect_value_changed(move |s| {
            let val = s.value().round().clamp(1.0, 60_000.0) as u64;
            cps.set_text(&format_cps(val));
            let mut pt = st.borrow_mut();
            pt.interval_ms = val;
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        jitter_spin.connect_value_changed(move |s| {
            let mut pt = st.borrow_mut();
            pt.jitter_ms = s.value().round().max(0.0) as u64;
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        count_spin.connect_value_changed(move |s| {
            let mut pt = st.borrow_mut();
            pt.click_count = s.value().round().max(0.0) as u32;
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        delay_spin.connect_value_changed(move |s| {
            let mut pt = st.borrow_mut();
            pt.delay_after_ms = s.value().round().max(0.0) as u64;
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        role_dd.connect_selected_notify(move |dd| {
            let mut pt = st.borrow_mut();
            pt.hybrid_role = HybridRole::from_index(dd.selected());
            let cloned = pt.clone();
            drop(pt);
            cb(PopoverMutation::UpdateClick(cloned));
        });
    }
    {
        let cb = Rc::clone(&on_mutate);
        let pop = popover.clone();
        let point_id = point.id;
        delete_btn.connect_clicked(move |_| {
            cb(PopoverMutation::DeleteClick(point_id));
            pop.popdown();
        });
    }
    {
        let pop = popover.clone();
        close_btn.connect_clicked(move |_| {
            pop.popdown();
        });
    }

    popover.set_child(Some(&root));
    popover.popup();
}

pub fn show_drag_action_popover(
    parent: &impl IsA<gtk4::Widget>,
    active_slot: &Rc<RefCell<Option<gtk4::Popover>>>,
    drag: DragAction,
    anchor_x: f64,
    anchor_y: f64,
    on_mutate: Rc<dyn Fn(PopoverMutation)>,
) {
    let popover = prepare_popover(parent, active_slot, anchor_x, anchor_y);
    let state = Rc::new(RefCell::new(drag.clone()));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.set_margin_top(10);
    root.set_margin_bottom(10);
    root.set_margin_start(12);
    root.set_margin_end(12);
    root.set_width_request(320);

    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let title = gtk4::Label::new(Some(&format!(
        "Kéo thả ({:.0},{:.0}) → ({:.0},{:.0})",
        drag.start_x, drag.start_y, drag.end_x, drag.end_y
    )));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.add_css_class("heading");
    header.append(&title);

    let enable_switch = gtk4::Switch::new();
    enable_switch.set_active(drag.enabled);
    enable_switch.set_valign(gtk4::Align::Center);
    header.append(&enable_switch);
    root.append(&header);

    let grid = gtk4::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(12);

    // 0: Label
    let label_entry = gtk4::Entry::new();
    label_entry.set_text(&drag.label);
    label_entry.set_hexpand(true);
    add_form_row(&grid, 0, "Nhãn", &label_entry);

    // 1: Order
    let order_spin = gtk4::SpinButton::with_range(1.0, 999.0, 1.0);
    order_spin.set_value(drag.order as f64);
    add_form_row(&grid, 1, "Thứ tự chạy", &order_spin);

    // 2: Button
    let btn_model = gtk4::StringList::new(&["Chuột trái", "Chuột phải", "Chuột giữa"]);
    let btn_dd = gtk4::DropDown::new(Some(btn_model), gtk4::Expression::NONE);
    btn_dd.set_selected(drag.button.to_index());
    add_form_row(&grid, 2, "Nút giữ", &btn_dd);

    // 3: Duration ms
    let dur_spin = gtk4::SpinButton::with_range(30.0, 10_000.0, 20.0);
    dur_spin.set_value(drag.duration_ms as f64);
    add_form_row(&grid, 3, "Thời gian kéo (ms)", &dur_spin);

    // 4: Steps
    let steps_spin = gtk4::SpinButton::with_range(4.0, 200.0, 2.0);
    steps_spin.set_value(drag.steps as f64);
    add_form_row(&grid, 4, "Số bước mượt", &steps_spin);

    // 5: Hybrid every secs
    let every_spin = gtk4::SpinButton::with_range(0.0, 3600.0, 0.5);
    every_spin.set_digits(1);
    every_spin.set_value(drag.hybrid_every_secs);
    every_spin.set_tooltip_text(Some("0 = dùng chu kỳ mặc định của profile"));
    add_form_row(&grid, 5, "Chu kỳ Kết hợp (giây)", &every_spin);

    // 6: Delay after ms
    let delay_spin = gtk4::SpinButton::with_range(0.0, 60_000.0, 10.0);
    delay_spin.set_value(drag.delay_after_ms as f64);
    add_form_row(&grid, 6, "Trễ sau kéo (ms)", &delay_spin);

    root.append(&grid);

    let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    footer.set_margin_top(4);
    let swap_btn = gtk4::Button::with_label("Đảo A↔B");
    let delete_btn = gtk4::Button::with_label("Xóa");
    delete_btn.add_css_class("destructive-action");
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let close_btn = gtk4::Button::with_label("Đóng");
    close_btn.add_css_class("suggested-action");

    footer.append(&swap_btn);
    footer.append(&delete_btn);
    footer.append(&spacer);
    footer.append(&close_btn);
    root.append(&footer);

    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        enable_switch.connect_state_set(move |_, active| {
            let mut d = st.borrow_mut();
            d.enabled = active;
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
            glib::Propagation::Proceed
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        label_entry.connect_changed(move |e| {
            let mut d = st.borrow_mut();
            d.label = e.text().to_string();
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        order_spin.connect_value_changed(move |s| {
            let mut d = st.borrow_mut();
            d.order = s.value().round().max(1.0) as u32;
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        btn_dd.connect_selected_notify(move |dd| {
            let mut d = st.borrow_mut();
            d.button = MouseButton::from_index(dd.selected());
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        dur_spin.connect_value_changed(move |s| {
            let mut d = st.borrow_mut();
            d.duration_ms = s.value().round().clamp(30.0, 10_000.0) as u64;
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        steps_spin.connect_value_changed(move |s| {
            let mut d = st.borrow_mut();
            d.steps = s.value().round().clamp(4.0, 200.0) as u32;
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        every_spin.connect_value_changed(move |s| {
            let mut d = st.borrow_mut();
            d.hybrid_every_secs = s.value().max(0.0);
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
        });
    }
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_mutate);
        delay_spin.connect_value_changed(move |s| {
            let mut d = st.borrow_mut();
            d.delay_after_ms = s.value().round().max(0.0) as u64;
            let cloned = d.clone();
            drop(d);
            cb(PopoverMutation::UpdateDrag(cloned));
        });
    }
    {
        let cb = Rc::clone(&on_mutate);
        let pop = popover.clone();
        let drag_id = drag.id;
        swap_btn.connect_clicked(move |_| {
            cb(PopoverMutation::SwapDrag(drag_id));
            pop.popdown();
        });
    }
    {
        let cb = Rc::clone(&on_mutate);
        let pop = popover.clone();
        let drag_id = drag.id;
        delete_btn.connect_clicked(move |_| {
            cb(PopoverMutation::DeleteDrag(drag_id));
            pop.popdown();
        });
    }
    {
        let pop = popover.clone();
        close_btn.connect_clicked(move |_| {
            pop.popdown();
        });
    }

    popover.set_child(Some(&root));
    popover.popup();
}
