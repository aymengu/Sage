use serde::{Deserialize, Serialize};

/// Ids are monotonically increasing and **never reused**. That makes undo of a
/// delete trivial (re-insert under the same id, every reference still valid)
/// and makes ids stable across save/load. (Slot-map keys cannot be restored
/// like this, which is why they are not used for document objects.)
macro_rules! id_type {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub struct $name(pub u64);
    };
}

id_type!(ObjectId);
id_type!(MeshId);
