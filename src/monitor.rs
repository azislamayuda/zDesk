//! Find each physical display for the desktop widgets. XWayland's root screen
//! spans all monitors, so centering against it can put widgets between displays.

use crate::AppResult;
use x11rb::connection::Connection;
use x11rb::protocol::randr::{ConnectionExt as RandrConnectionExt, MonitorInfo};
use x11rb::protocol::xproto::ConnectionExt as XConnectionExt;
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}

/// RandR 1.5 support is checked once per connection, then every query is a
/// single GetMonitors request (plus the root geometry for the fallback).
pub struct MonitorSource {
    root: u32,
    screen_number: usize,
    randr: bool,
}

/// Monitor rectangles in root coordinates, in a stable order.
pub struct Layout {
    pub monitors: Vec<Rect>,
    /// True when RandR reported nothing usable and the root window is used.
    pub fallback: bool,
}

impl MonitorSource {
    pub fn new(conn: &RustConnection, screen_number: usize) -> AppResult<Self> {
        let root = conn
            .setup()
            .roots
            .get(screen_number)
            .ok_or("X11 screen number is not present in the server setup")?
            .root;
        let randr = conn
            .randr_query_version(1, 5)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| (reply.major_version, reply.minor_version) >= (1, 5));
        Ok(Self {
            root,
            screen_number,
            randr,
        })
    }

    pub fn randr(&self) -> bool {
        self.randr
    }

    pub fn query(&self, conn: &RustConnection) -> AppResult<Layout> {
        let monitors = if self.randr {
            conn.randr_get_monitors(self.root, true)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|reply| reply.monitors)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(select_all(&monitors, root_rect(conn, self.screen_number)?))
    }
}

fn root_rect(conn: &RustConnection, screen_number: usize) -> AppResult<Rect> {
    let screen = conn
        .setup()
        .roots
        .get(screen_number)
        .ok_or("X11 screen number is not present in the server setup")?;
    let mut root = Rect {
        x: 0,
        y: 0,
        width: screen.width_in_pixels,
        height: screen.height_in_pixels,
    };
    // `setup().roots` is a connection snapshot. The root window can grow or
    // shrink after hotplug, so query its current geometry each time.
    if let Ok(cookie) = conn.get_geometry(screen.root) {
        if let Ok(geometry) = cookie.reply() {
            root.width = geometry.width;
            root.height = geometry.height;
        }
    }
    Ok(root)
}

fn select_all(monitors: &[MonitorInfo], root: Rect) -> Layout {
    let mut rectangles: Vec<_> = monitors
        .iter()
        .filter(|monitor| monitor.width > 0 && monitor.height > 0)
        .map(|monitor| Rect {
            x: monitor.x,
            y: monitor.y,
            width: monitor.width,
            height: monitor.height,
        })
        .collect();
    rectangles.sort_unstable_by_key(|rect| (rect.x, rect.y, rect.width, rect.height));
    rectangles.dedup();
    let fallback = rectangles.is_empty();
    if fallback {
        rectangles.push(root);
    }
    Layout {
        monitors: rectangles,
        fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_disconnected_zero_sized_monitor() {
        let monitors = [
            MonitorInfo {
                primary: true,
                x: 0,
                y: 0,
                width: 0,
                height: 0,
                ..Default::default()
            },
            MonitorInfo {
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
                ..Default::default()
            },
        ];
        let root = Rect {
            x: 0,
            y: 0,
            width: 3840,
            height: 1080,
        };
        assert_eq!(
            select_all(&monitors, root).monitors,
            vec![Rect {
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080
            },]
        );
    }

    #[test]
    fn returns_both_monitors_in_stable_order_and_removes_duplicates() {
        let right = MonitorInfo {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
            ..Default::default()
        };
        let left = MonitorInfo {
            primary: true,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            ..Default::default()
        };
        let root = Rect {
            x: 0,
            y: 0,
            width: 3840,
            height: 1080,
        };
        assert_eq!(
            select_all(&[right.clone(), left, right], root).monitors,
            vec![
                Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080
                },
                Rect {
                    x: 1920,
                    y: 0,
                    width: 1920,
                    height: 1080
                },
            ],
        );
    }

    #[test]
    fn falls_back_to_root_when_no_active_monitor_is_reported() {
        let root = Rect {
            x: 0,
            y: 0,
            width: 3840,
            height: 1080,
        };
        let inactive = MonitorInfo {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            ..Default::default()
        };
        assert_eq!(select_all(&[], root).monitors, vec![root]);
        assert!(select_all(&[], root).fallback);
        let inactive = select_all(&[inactive], root);
        assert_eq!(inactive.monitors, vec![root]);
        assert!(inactive.fallback);
    }
}
