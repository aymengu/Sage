use crate::attribute::{AttrData, AttributeSet};
use crate::mesh::POSITION;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// A set of polylines/splines: hair strands, ropes, guides, scatter paths.
/// Same attribute model as `Mesh`, so grooming brushes and nodes reuse the
/// same machinery (`length`, `radius`, `root_uv`, ... are just attributes).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Curves {
    offsets: Vec<u32>, // len = curves + 1
    points: AttributeSet,
    curves: AttributeSet,
}

impl Curves {
    pub fn from_polylines(lines: &[Vec<Vec3>]) -> Self {
        let mut offsets = vec![0u32];
        let mut positions = Vec::new();
        for line in lines {
            positions.extend_from_slice(line);
            offsets.push(positions.len() as u32);
        }
        let mut points = AttributeSet::new(positions.len());
        points.insert(POSITION, AttrData::Vec3(positions)).expect("length matches");
        Self { offsets, points, curves: AttributeSet::new(lines.len()) }
    }

    pub fn curve_count(&self) -> usize {
        self.curves.len()
    }
    pub fn point_count(&self) -> usize {
        self.points.len()
    }
    pub fn curve_range(&self, i: usize) -> Range<usize> {
        self.offsets[i] as usize..self.offsets[i + 1] as usize
    }
    pub fn points(&self) -> &AttributeSet {
        &self.points
    }
    pub fn points_mut(&mut self) -> &mut AttributeSet {
        &mut self.points
    }
    pub fn curves(&self) -> &AttributeSet {
        &self.curves
    }
    pub fn curves_mut(&mut self) -> &mut AttributeSet {
        &mut self.curves
    }
    pub fn positions(&self) -> &[Vec3] {
        self.points.vec3s(POSITION).unwrap_or(&[])
    }
}
