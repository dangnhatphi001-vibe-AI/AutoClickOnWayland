pub mod main_window;
pub mod overlay_editor;
pub mod point_popover;

use gtk4::gdk;

const APP_CSS: &str = r#"
window.overlay-canvas-window,
window.overlay-canvas-window.background {
    background-color: transparent;
    background-image: none;
    box-shadow: none;
}

.overlay-hud {
    background-color: rgba(20, 24, 34, 0.90);
    border-radius: 999px;
    border: 1px solid rgba(255, 255, 255, 0.18);
    padding: 6px 12px;
    color: #ffffff;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.48);
}

.overlay-hud label {
    color: #ffffff;
}

.overlay-hud button {
    border-radius: 999px;
}

.keycap-badge {
    font-family: monospace;
    font-weight: 700;
    font-size: 0.92em;
    padding: 4px 10px;
    border-radius: 7px;
    border: 1px solid alpha(currentColor, 0.26);
    background-color: alpha(currentColor, 0.08);
}

.mode-bar {
    padding: 4px;
    border-radius: 11px;
    background-color: alpha(@window_fg_color, 0.06);
}

.mode-bar > button.toggle {
    min-height: 34px;
    font-weight: 600;
    border-radius: 8px;
    border: none;
    box-shadow: none;
    background-image: none;
    background-color: transparent;
    transition: background-color 140ms ease, color 140ms ease;
}

.mode-bar > button.toggle:hover {
    background-color: alpha(@window_fg_color, 0.08);
}

.mode-bar > button.toggle:checked {
    background-image: none;
    background-color: @accent_bg_color;
    color: @accent_fg_color;
}

.seg-inline > button.toggle {
    min-height: 30px;
    padding: 2px 10px;
    font-weight: 600;
}

.seg-inline > button.toggle:checked {
    background-image: none;
    background-color: @accent_bg_color;
    color: @accent_fg_color;
}

.preset-flow flowboxchild {
    padding: 0;
}

.preset-chip {
    font-variant-numeric: tabular-nums;
    font-size: 0.85em;
    font-weight: 600;
    min-width: 0;
    min-height: 28px;
    padding: 2px 6px;
    border-radius: 999px;
}

.preset-chip-active {
    background-color: alpha(@accent_bg_color, 0.22);
    color: @accent_color;
    border: 1px solid alpha(@accent_bg_color, 0.45);
}

.status-pill {
    font-weight: 700;
    font-size: 0.82em;
    padding: 3px 10px;
    border-radius: 999px;
}

.status-pill-idle {
    background-color: alpha(@window_fg_color, 0.10);
    color: @window_fg_color;
}

.status-pill-running {
    background-color: rgba(46, 194, 126, 0.24);
    color: #2ec27e;
}

.status-pill-emergency {
    background-color: rgba(224, 27, 36, 0.24);
    color: #e01b24;
}

.meta-pill {
    font-size: 0.82em;
    font-weight: 600;
    padding: 3px 9px;
    border-radius: 999px;
    background-color: alpha(@window_fg_color, 0.08);
    color: alpha(@window_fg_color, 0.78);
}

.stats-mono {
    font-variant-numeric: tabular-nums;
    font-size: 0.86em;
}

.action-dock {
    padding: 10px 14px 12px 14px;
    border-top: 1px solid alpha(@window_fg_color, 0.12);
    background-color: @headerbar_bg_color;
    transition: background-color 180ms ease;
}

.action-dock-running {
    border-top: 1px solid rgba(46, 194, 126, 0.48);
    background-image: linear-gradient(rgba(46, 194, 126, 0.12), rgba(46, 194, 126, 0.12));
}

.action-dock-emergency {
    border-top: 1px solid rgba(224, 27, 36, 0.48);
    background-image: linear-gradient(rgba(224, 27, 36, 0.12), rgba(224, 27, 36, 0.12));
}

.primary-cta {
    min-height: 40px;
    padding: 6px 18px;
    font-weight: 700;
    font-size: 0.98em;
}

.secondary-cta {
    min-height: 40px;
    padding: 6px 16px;
    font-weight: 600;
}
"#;

pub fn install_app_css() {
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(APP_CSS);
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn app_css_parses_without_errors_in_gtk4() {
        let initialized = gtk4::init().is_ok();
        if !initialized {
            eprintln!("gtk4::init() skipped (no display)");
            return;
        }
        let errors: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let provider = gtk4::CssProvider::new();
        {
            let errs = Rc::clone(&errors);
            provider.connect_parsing_error(move |_p, section, err| {
                errs.borrow_mut().push(format!(
                    "{}: {}",
                    section.to_str(),
                    err.message()
                ));
            });
        }
        provider.load_from_string(APP_CSS);
        let found = errors.borrow();
        assert!(
            found.is_empty(),
            "GTK4 CSS parsing errors/warnings found: {:?}",
            *found
        );

        // Run the live GTK4 MainWindowController layout + non-zombie close verification
        // on the same GTK thread (gtk4-rs forbids initializing GTK from two threads).
        main_window::MainWindowController::verify_narrow_layout_and_clean_close_exit();
    }
}
