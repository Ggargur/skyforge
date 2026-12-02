/// Limit-free FormID: `(load-order position as u32) << 32 | local object id`.
/// Local ids use 24 bits for full plugins and 12 bits for light plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalFormId(pub u64);

impl GlobalFormId {
    /// The null reference (raw FormID 0).
    pub const NULL: GlobalFormId = GlobalFormId(0);

    pub fn new(plugin_index: u32, local_id: u32) -> Self {
        GlobalFormId(u64::from(plugin_index) << 32 | u64::from(local_id))
    }

    pub fn plugin_index(self) -> u32 {
        (self.0 >> 32) as u32
    }

    pub fn local_id(self) -> u32 {
        self.0 as u32
    }
}
