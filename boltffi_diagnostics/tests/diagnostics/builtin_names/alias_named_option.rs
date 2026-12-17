boltffi::scaffolding!();

pub type Option<T> = Vec<T>;

#[boltffi::export]
pub fn count(values: Option<i32>) -> u32 {
    values.len() as u32
}

fn main() {}
