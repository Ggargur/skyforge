use crate::GlobalFormId;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("plugin parse error: {0}")]
    Esp(#[from] sky_esp::EspError),
    #[error("no plugin at load-order position {0}")]
    NoSuchPlugin(usize),
    #[error("{plugin}: master index {index} out of range (plugin has {masters} masters)")]
    BadModIndex {
        plugin: String,
        index: u8,
        masters: usize,
    },
    #[error("{plugin}: master {master} is not in the load order")]
    MissingMaster { plugin: String, master: String },
    #[error("light plugin {plugin}: object id {id:#x} exceeds 0xFFF")]
    LightIdOutOfRange { plugin: String, id: u32 },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<GlobalFormId> for u64 {
    fn from(g: GlobalFormId) -> u64 {
        g.0
    }
}
