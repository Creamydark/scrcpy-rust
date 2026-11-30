//! Windowing, video rendering, audio output, and input capture abstractions.

use scrcpy_protocol::{ControlMsg, Point, Position, Size};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum UiError {
    #[error("UI initialization failed: {0}")]
    Init(String),

    #[error("render error: {0}")]
    Render(String),
}

/// Normalized window configuration.
#[derive(Debug, Clone)]
pub struct WindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub always_on_top: bool,
    pub borderless: bool,
}

/// High-level events produced by the UI backend.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    Quit,
    Control(ControlMsg),
    WindowResized { width: u32, height: u32 },
}

/// Map window pixel coordinates `(win_x, win_y)` in a window of size `(win_w, win_h)`
/// to Android device coordinates for a video stream of size `device_size`.
pub fn map_window_to_device(
    win_x: i32,
    win_y: i32,
    win_w: u32,
    win_h: u32,
    device_size: Size,
) -> Position {
    let x = if win_w > 0 {
        ((win_x.max(0) as u64 * device_size.width as u64) / win_w as u64) as i32
    } else {
        0
    };
    let y = if win_h > 0 {
        ((win_y.max(0) as u64 * device_size.height as u64) / win_h as u64) as i32
    } else {
        0
    };

    Position {
        screen_size: device_size,
        point: Point { x, y },
    }
}

#[cfg(feature = "minifb")]
pub mod window {
    use super::*;
    use minifb::{Key, ScaleMode, Window, WindowOptions};

    /// Software-blitted desktop window backed by `minifb`.
    pub struct ScreenWindow {
        window: Window,
        fb_width: usize,
        fb_height: usize,
    }

    impl ScreenWindow {
        pub fn open(cfg: &WindowConfig) -> Result<Self, UiError> {
            let mut opts = WindowOptions {
                resize: true,
                scale_mode: ScaleMode::AspectRatioStretch,
                topmost: cfg.always_on_top,
                borderless: cfg.borderless,
                ..WindowOptions::default()
            };
            if cfg.fullscreen {
                opts.borderless = true;
            }

            let w = cfg.width.max(1) as usize;
            let h = cfg.height.max(1) as usize;
            let mut window = Window::new(&cfg.title, w, h, opts)
                .map_err(|e| UiError::Init(e.to_string()))?;
            window.set_target_fps(60);

            Ok(Self {
                window,
                fb_width: w,
                fb_height: h,
            })
        }

        pub fn is_open(&self) -> bool {
            self.window.is_open() && !self.window.is_key_down(Key::Escape)
        }

        pub fn size(&self) -> (usize, usize) {
            self.window.get_size()
        }

        /// Present an `0x00RRGGBB` frame buffer of size `width x height`.
        pub fn present(&mut self, buf: &[u32], width: usize, height: usize) -> Result<(), UiError> {
            self.fb_width = width;
            self.fb_height = height;
            self.window
                .update_with_buffer(buf, width, height)
                .map_err(|e| UiError::Render(e.to_string()))
        }

        /// Pump window events without updating the framebuffer.
        pub fn poll(&mut self) {
            self.window.update();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinate_mapping_scales_linearly() {
        let pos = map_window_to_device(
            270,
            600,
            540,
            1200,
            Size {
                width: 1080,
                height: 2400,
            },
        );
        assert_eq!(pos.point, Point { x: 540, y: 1200 });
    }
}
