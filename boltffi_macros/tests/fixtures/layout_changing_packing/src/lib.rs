boltffi::scaffolding!();

#[boltffi::data]
#[derive(Clone, Copy)]
#[repr(C, packed)]
pub struct Packet {
    pub tag: u8,
    pub count: u32,
}

#[boltffi::export]
pub fn count(packet: Packet) -> u32 {
    packet.count
}
