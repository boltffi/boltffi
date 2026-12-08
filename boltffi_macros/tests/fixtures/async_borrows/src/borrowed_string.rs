use boltffi::export;

#[export]
pub async fn name_length(name: &str) -> u32 {
    name.len() as u32
}
