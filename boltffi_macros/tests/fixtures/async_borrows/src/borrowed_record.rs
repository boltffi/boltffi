use boltffi::{data, export};

#[data]
#[derive(Clone)]
pub struct Label {
    pub text: String,
}

#[export]
pub async fn label_length(label: &Label) -> u32 {
    label.text.len() as u32
}
