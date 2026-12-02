use std::f32::consts::PI;

pub(crate) type V3 = [f32; 3];
pub(crate) type R4 = [f32; 4];

pub(crate) const NR: f32 = 0.05;
pub(crate) const D2R: f32 = PI / 180.0;
pub(crate) const TABS: [&str; 5] = ["Layout", "Modeling", "Sculpting", "Shading", "Rendering"];
/// Which slot is which (README step 6: these three names are the only place that says so; the code
/// asks `SLOT_CUBE` for "the editable / Test world object" instead of writing 1).
pub(crate) const SLOT_CAMERA: usize = 0;
pub(crate) const SLOT_CUBE: usize = 1;
pub(crate) const SLOT_LIGHT: usize = 2;
pub(crate) const NAMES: [&str; 3] = ["Camera", "Cube", "Light"];
pub(crate) const CAMP: V3 = [7.36, -6.93, 4.96];
pub(crate) const LITP: V3 = [4.08, 1.0, 5.9];
pub(crate) const LV: V3 = [-0.3, 0.6, 0.74];
pub(crate) const BRUSHES: [&str; 11] = ["Draw", "Clay Strips", "Grab", "Smooth", "Mask", "Box Select", "Move", "Rotate", "Scale", "Transform", "Annotate"];
pub(crate) const BAB: [&str; 11] = ["Dr", "Cl", "Gr", "Sm", "Mk", "Bx", "Mv", "Ro", "Sc", "Tf", "An"];
pub(crate) const ENGINES: &[&str] = &["EEVEE", "CYCLES", "WORKBENCH"];
pub(crate) const DENOISERS: &[&str] = &["OpenImageDenoise", "OptiX", "None"];
pub(crate) const VTRANS: &[&str] = &["AgX", "Filmic", "Standard"];
pub(crate) const FORMATS: &[&str] = &["PNG", "JPEG", "OpenEXR"];
pub(crate) const FILTERS: &[&str] = &["Blackman-Harris", "Box", "Gaussian"];
pub(crate) const LOOKS: &[&str] = &["None", "High Contrast"];
pub(crate) const METHODS: &[&str] = &["Probe", "Screen-Trace"];

/// Most steps the undo timeline keeps.
pub(crate) const UNDO_LIMIT: usize = 64;
pub(crate) const CV0: [V3; 8] = [
    [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
    [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
];
// All six faces wound counter-clockwise seen from outside (consistent outward normals); the patch
// cull's normal cone and the cage corner normals depend on it.
pub(crate) const CF: [[usize; 4]; 6] = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
