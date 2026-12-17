boltffi::scaffolding!();
boltffi::custom_type! { pub Label, remote = String, repr = String, into_ffi = |s: &String| s.clone(), try_from_ffi = |s: String| Ok(s), }
fn main() {}
