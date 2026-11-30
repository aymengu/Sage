use glam::{Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttrKind {
    Bool,
    I32,
    F32,
    Vec2,
    Vec3,
    Vec4,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AttrData {
    Bool(Vec<bool>),
    I32(Vec<i32>),
    F32(Vec<f32>),
    Vec2(Vec<Vec2>),
    Vec3(Vec<Vec3>),
    Vec4(Vec<Vec4>),
}

impl AttrData {
    pub fn zeros(kind: AttrKind, n: usize) -> Self {
        match kind {
            AttrKind::Bool => Self::Bool(vec![false; n]),
            AttrKind::I32 => Self::I32(vec![0; n]),
            AttrKind::F32 => Self::F32(vec![0.0; n]),
            AttrKind::Vec2 => Self::Vec2(vec![Vec2::ZERO; n]),
            AttrKind::Vec3 => Self::Vec3(vec![Vec3::ZERO; n]),
            AttrKind::Vec4 => Self::Vec4(vec![Vec4::ZERO; n]),
        }
    }

    pub fn kind(&self) -> AttrKind {
        match self {
            Self::Bool(_) => AttrKind::Bool,
            Self::I32(_) => AttrKind::I32,
            Self::F32(_) => AttrKind::F32,
            Self::Vec2(_) => AttrKind::Vec2,
            Self::Vec3(_) => AttrKind::Vec3,
            Self::Vec4(_) => AttrKind::Vec4,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Bool(v) => v.len(),
            Self::I32(v) => v.len(),
            Self::F32(v) => v.len(),
            Self::Vec2(v) => v.len(),
            Self::Vec3(v) => v.len(),
            Self::Vec4(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn resize(&mut self, n: usize) {
        match self {
            Self::Bool(v) => v.resize(n, false),
            Self::I32(v) => v.resize(n, 0),
            Self::F32(v) => v.resize(n, 0.0),
            Self::Vec2(v) => v.resize(n, Vec2::ZERO),
            Self::Vec3(v) => v.resize(n, Vec3::ZERO),
            Self::Vec4(v) => v.resize(n, Vec4::ZERO),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrError {
    LenMismatch { name: String, expected: usize, got: usize },
    KindMismatch { name: String, existing: String, requested: String },
}

impl fmt::Display for AttrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LenMismatch { name, expected, got } => {
                write!(f, "attribute '{name}' has {got} elements, domain has {expected}")
            }
            Self::KindMismatch { name, existing, requested } => {
                write!(f, "attribute '{name}' is {existing}, not {requested}")
            }
        }
    }
}
impl std::error::Error for AttrError {}

/// Named attribute columns that all share one length (one element per
/// point / face / curve ...). The length invariant is enforced here, once.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AttributeSet {
    len: usize,
    map: BTreeMap<String, AttrData>,
}

macro_rules! typed_access {
    ($get:ident, $get_mut:ident, $variant:ident, $ty:ty) => {
        pub fn $get(&self, name: &str) -> Option<&[$ty]> {
            match self.map.get(name)? {
                AttrData::$variant(v) => Some(v),
                _ => None,
            }
        }
        pub fn $get_mut(&mut self, name: &str) -> Option<&mut [$ty]> {
            match self.map.get_mut(name)? {
                AttrData::$variant(v) => Some(v),
                _ => None,
            }
        }
    };
}

impl AttributeSet {
    pub fn new(len: usize) -> Self {
        Self { len, map: BTreeMap::new() }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn insert(&mut self, name: impl Into<String>, data: AttrData) -> Result<(), AttrError> {
        let name = name.into();
        if data.len() != self.len {
            return Err(AttrError::LenMismatch { name, expected: self.len, got: data.len() });
        }
        self.map.insert(name, data);
        Ok(())
    }

    /// Get the attribute, creating a zero-filled one if it does not exist yet
    /// (e.g. the first time a mask brush touches a mesh).
    pub fn ensure(&mut self, name: &str, kind: AttrKind) -> Result<&mut AttrData, AttrError> {
        if let Some(existing) = self.map.get(name) {
            if existing.kind() != kind {
                return Err(AttrError::KindMismatch {
                    name: name.to_string(),
                    existing: format!("{:?}", existing.kind()),
                    requested: format!("{kind:?}"),
                });
            }
        }
        let len = self.len;
        Ok(self.map.entry(name.to_string()).or_insert_with(|| AttrData::zeros(kind, len)))
    }

    pub fn get(&self, name: &str) -> Option<&AttrData> {
        self.map.get(name)
    }
    pub fn get_mut(&mut self, name: &str) -> Option<&mut AttrData> {
        self.map.get_mut(name)
    }
    pub fn remove(&mut self, name: &str) -> Option<AttrData> {
        self.map.remove(name)
    }
    pub fn contains(&self, name: &str) -> bool {
        self.map.contains_key(name)
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.map.keys().map(String::as_str)
    }

    /// Grow/shrink every column (new elements are zero-filled).
    pub fn resize(&mut self, n: usize) {
        self.len = n;
        for data in self.map.values_mut() {
            data.resize(n);
        }
    }

    typed_access!(f32s, f32s_mut, F32, f32);
    typed_access!(i32s, i32s_mut, I32, i32);
    typed_access!(bools, bools_mut, Bool, bool);
    typed_access!(vec2s, vec2s_mut, Vec2, Vec2);
    typed_access!(vec3s, vec3s_mut, Vec3, Vec3);
    typed_access!(vec4s, vec4s_mut, Vec4, Vec4);
}
