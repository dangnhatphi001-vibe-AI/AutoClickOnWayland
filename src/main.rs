mod display;
mod engine;
mod input;
mod model;
mod storage;
mod tray;
mod ui;

use std::cell::{Cell, RefCell};
use std::env;
use std::process::ExitCode;
use std::rc::Rc;

use adw::prelude::*;
use gtk4::{gio, glib};

use crate::input::evdev_monitor::probe_environment;
use crate::ui::main_window::MainWindowController;

const APP_ID: &str = "io.github.phishadow.AutoClickOnWayland";

fn print_help() {
    println!(
        "AutoClickOnWayland v{}\n\
         \n\
         Cách dùng:\n\
         \tautoclick-on-wayland                Khởi động giao diện GTK4/libadwaita\n\
         \tautoclick-on-wayland --background   Chạy thẳng xuống khay nền (phím tắt hoạt động ngay)\n\
         \tautoclick-on-wayland --check-env    Kiểm tra /dev/uinput và các thiết bị evdev (không grab)\n\
         \tautoclick-on-wayland --version      Hiển thị phiên bản\n\
         \tautoclick-on-wayland --help         Hiển thị hướng dẫn",
        env!("CARGO_PKG_VERSION")
    );
}

fn run_check_env() -> ExitCode {
    println!("=== AutoClickOnWayland — Kiểm tra môi trường ===");
    println!(
        "Session: XDG_SESSION_TYPE={}, XDG_CURRENT_DESKTOP={}",
        env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into()),
        env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".into())
    );

    let probe = probe_environment(true);
    if probe.virtual_mouse_created {
        println!(
            "[OK] /dev/uinput: Tạo & hủy VirtualMouse (ABS_X/ABS_Y + REL cursor + BTN_LEFT/RIGHT/MIDDLE) thành công."
        );
    } else {
        println!(
            "[LỖI] /dev/uinput: {}",
            probe
                .uinput_error
                .as_deref()
                .unwrap_or("Không mở được /dev/uinput")
        );
    }

    println!(
        "Thiết bị evdev đọc được (chế độ passive, grab=false): {} bàn phím, {} chuột (không đọc được: {})",
        probe.keyboard_count(),
        probe.mouse_count(),
        probe.unreadable_count
    );
    for dev in &probe.devices {
        println!(
            "  - {} [{}]: kbd={}, mouse={}",
            dev.name,
            dev.path.display(),
            dev.is_keyboard,
            dev.is_mouse
        );
    }

    if let Some(warn) = probe.permission_warning() {
        eprintln!("[CẢNH BÁO] {warn}");
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("autoclick-on-wayland {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--check-env") {
        return run_check_env();
    }

    let start_background = args.iter().any(|a| a == "--background" || a == "-b");

    glib::set_prgname(Some("autoclick-on-wayland"));
    glib::set_application_name("AutoClickOnWayland");

    let app = adw::Application::builder().application_id(APP_ID).build();
    let controller_slot: Rc<RefCell<Option<MainWindowController>>> = Rc::new(RefCell::new(None));
    let launch_hidden = Rc::new(Cell::new(start_background));

    {
        let slot = Rc::clone(&controller_slot);
        let quit_action = gio::SimpleAction::new("quit", None);
        quit_action.connect_activate(move |_, _| {
            if let Some(ctrl) = slot.borrow().as_ref() {
                ctrl.quit_application();
            }
        });
        app.add_action(&quit_action);
        app.set_accels_for_action("app.quit", &["<Primary>q"]);
    }
    {
        let slot = Rc::clone(&controller_slot);
        let show_action = gio::SimpleAction::new("show-window", None);
        show_action.connect_activate(move |_, _| {
            if let Some(ctrl) = slot.borrow().as_ref() {
                ctrl.show_window();
            }
        });
        app.add_action(&show_action);
    }

    app.connect_startup(|_| {
        ui::install_app_css();
    });

    {
        let slot = Rc::clone(&controller_slot);
        let hidden_flag = Rc::clone(&launch_hidden);
        app.connect_activate(move |app| {
            if let Some(ctrl) = slot.borrow().as_ref() {
                ctrl.show_window();
                return;
            }
            let controller = MainWindowController::build(app);
            if hidden_flag.replace(false) {
                controller.hide_to_background(true);
            } else {
                controller.show_window();
            }
            *slot.borrow_mut() = Some(controller);
        });
    }

    let gtk_args: Vec<&str> = args
        .iter()
        .filter(|a| a.as_str() != "--background" && a.as_str() != "-b")
        .map(|s| s.as_str())
        .collect();
    let exit_code = app.run_with_args(&gtk_args);
    if exit_code == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
