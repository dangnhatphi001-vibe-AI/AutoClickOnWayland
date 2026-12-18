use std::io;
use std::thread;
use std::time::Duration;

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventType, InputEvent, InputId, KeyCode,
    PropType, RelativeAxisCode, UinputAbsSetup,
};

use crate::display::ABS_AXIS_MAX;
use crate::model::MouseButton;

pub const VIRTUAL_MOUSE_NAME: &str = "AutoClickOnWayland Virtual Mouse";
pub const VIRTUAL_REL_MOUSE_NAME: &str = "AutoClickOnWayland Virtual Cursor Mouse";
pub const VIRTUAL_VENDOR_ID: u16 = 0x1234;
pub const VIRTUAL_PRODUCT_ID: u16 = 0xAC01;

pub struct VirtualMouse {
    abs_device: VirtualDevice,
    rel_device: VirtualDevice,
    last_abs: Option<(i32, i32)>,
    pressed_abs: [bool; 3],
    pressed_rel: [bool; 3],
}

impl VirtualMouse {
    pub fn new() -> io::Result<Self> {
        let mut props = AttributeSet::<PropType>::new();
        props.insert(PropType::POINTER);

        let mut keys = AttributeSet::<KeyCode>::new();
        keys.insert(KeyCode::BTN_LEFT);
        keys.insert(KeyCode::BTN_RIGHT);
        keys.insert(KeyCode::BTN_MIDDLE);

        let abs_x = UinputAbsSetup::new(
            AbsoluteAxisCode::ABS_X,
            AbsInfo::new(0, 0, ABS_AXIS_MAX, 0, 0, 0),
        );
        let abs_y = UinputAbsSetup::new(
            AbsoluteAxisCode::ABS_Y,
            AbsInfo::new(0, 0, ABS_AXIS_MAX, 0, 0, 0),
        );

        let abs_device = VirtualDevice::builder()?
            .name(VIRTUAL_MOUSE_NAME)
            .input_id(InputId::new(
                BusType::BUS_USB,
                VIRTUAL_VENDOR_ID,
                VIRTUAL_PRODUCT_ID,
                1,
            ))
            .with_properties(&props)?
            .with_keys(&keys)?
            .with_absolute_axis(&abs_x)?
            .with_absolute_axis(&abs_y)?
            .build()?;

        let mut rel_axes = AttributeSet::<RelativeAxisCode>::new();
        rel_axes.insert(RelativeAxisCode::REL_X);
        rel_axes.insert(RelativeAxisCode::REL_Y);

        let rel_device = VirtualDevice::builder()?
            .name(VIRTUAL_REL_MOUSE_NAME)
            .input_id(InputId::new(
                BusType::BUS_USB,
                VIRTUAL_VENDOR_ID,
                VIRTUAL_PRODUCT_ID,
                2,
            ))
            .with_properties(&props)?
            .with_keys(&keys)?
            .with_relative_axes(&rel_axes)?
            .build()?;

        // Allow udev, libinput, and Mutter to register both virtual pointers cleanly.
        thread::sleep(Duration::from_millis(250));

        Ok(Self {
            abs_device,
            rel_device,
            last_abs: None,
            pressed_abs: [false; 3],
            pressed_rel: [false; 3],
        })
    }

    pub fn move_abs(&mut self, abs_x: i32, abs_y: i32) -> io::Result<()> {
        let tx = abs_x.clamp(0, ABS_AXIS_MAX);
        let ty = abs_y.clamp(0, ABS_AXIS_MAX);

        // Nudge by 1 unit if repeating or first move after user moved real mouse,
        // preventing Linux input core from filtering duplicate ABS_X/ABS_Y values.
        if self.last_abs.is_none() || self.last_abs == Some((tx, ty)) {
            let nudge_x = (tx ^ 1).clamp(0, ABS_AXIS_MAX);
            let nudge = [
                InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_X.0, nudge_x),
                InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_Y.0, ty),
            ];
            self.abs_device.emit(&nudge)?;
        }

        let events = [
            InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_X.0, tx),
            InputEvent::new(EventType::ABSOLUTE.0, AbsoluteAxisCode::ABS_Y.0, ty),
        ];
        self.abs_device.emit(&events)?;
        self.last_abs = Some((tx, ty));
        Ok(())
    }

    pub fn button_down(&mut self, button: MouseButton) -> io::Result<()> {
        let idx = button.to_index() as usize;
        if self.pressed_abs[idx] {
            return Ok(());
        }
        let code = button.to_evdev_key_code();
        let ev = [InputEvent::new(EventType::KEY.0, code.code(), 1)];
        self.abs_device.emit(&ev)?;
        self.pressed_abs[idx] = true;
        Ok(())
    }

    pub fn button_up(&mut self, button: MouseButton) -> io::Result<()> {
        let idx = button.to_index() as usize;
        if !self.pressed_abs[idx] {
            return Ok(());
        }
        let code = button.to_evdev_key_code();
        let ev = [InputEvent::new(EventType::KEY.0, code.code(), 0)];
        self.abs_device.emit(&ev)?;
        self.pressed_abs[idx] = false;
        Ok(())
    }

    /// Click button directly at the current cursor position via the relative virtual mouse,
    /// without emitting any movement or warping the pointer.
    pub fn button_down_in_place(&mut self, button: MouseButton) -> io::Result<()> {
        let idx = button.to_index() as usize;
        if self.pressed_rel[idx] {
            return Ok(());
        }
        let code = button.to_evdev_key_code();
        let ev = [InputEvent::new(EventType::KEY.0, code.code(), 1)];
        self.rel_device.emit(&ev)?;
        self.pressed_rel[idx] = true;
        Ok(())
    }

    pub fn button_up_in_place(&mut self, button: MouseButton) -> io::Result<()> {
        let idx = button.to_index() as usize;
        if !self.pressed_rel[idx] {
            return Ok(());
        }
        let code = button.to_evdev_key_code();
        let ev = [InputEvent::new(EventType::KEY.0, code.code(), 0)];
        self.rel_device.emit(&ev)?;
        self.pressed_rel[idx] = false;
        Ok(())
    }

    pub fn release_all_buttons(&mut self) {
        let buttons = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
        for b in buttons {
            let _ = self.button_up(b);
            let _ = self.button_up_in_place(b);
        }
    }
}

impl Drop for VirtualMouse {
    fn drop(&mut self) {
        self.release_all_buttons();
    }
}
