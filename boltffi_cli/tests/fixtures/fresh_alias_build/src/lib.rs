//! Exports that name their types through aliases. Each alias crosses through the
//! crossing of the type it names, so a fresh checkout builds before any bindings exist.

boltffi::scaffolding!();

use boltffi::{data, export};

#[data]
#[derive(Clone, Copy)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

type Coordinate = Point;
type Meters = f64;
type Route = Vec<Point>;

#[data]
#[derive(Clone)]
pub struct Leg {
    pub length: Meters,
    pub route: Route,
}

#[export]
pub fn walk(start: Coordinate, route: Route) -> Leg {
    let length = route.iter().map(|point| point.x - start.x).sum();
    Leg { length, route }
}
