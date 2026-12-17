#[data]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[data]
#[repr(i32)]
pub enum Mode {
    Idle = 0,
    Busy = 1,
}

#[export]
pub fn shift(point: &mut Point, by: f64) {
    point.x += by;
}

#[export]
pub fn bump(value: &mut i32) {
    *value += 1;
}

#[export]
pub fn toggle(mode: &mut Mode) {
    *mode = Mode::Busy;
}

#[export]
pub fn read_only(point: &Point) -> f64 {
    point.x
}
