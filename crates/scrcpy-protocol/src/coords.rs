/// 2D unsigned dimensions (video/screen size).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    pub width: u16,
    pub height: u16,
}

/// 2D signed coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// A point paired with the reference screen size used for scaling on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Position {
    pub screen_size: Size,
    pub point: Point,
}

impl Position {
    pub fn write_be(&self, buf: &mut Vec<u8>) {
        buf.extend_from_slice(&self.point.x.to_be_bytes());
        buf.extend_from_slice(&self.point.y.to_be_bytes());
        buf.extend_from_slice(&self.screen_size.width.to_be_bytes());
        buf.extend_from_slice(&self.screen_size.height.to_be_bytes());
    }
}
