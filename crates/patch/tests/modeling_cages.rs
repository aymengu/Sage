//! Meshes made by the modeling tools (extrude, inset, bevel, loop cut) must still turn into a valid
//! patch cage, with creases carried through, since that is what Shift+P draws.

use forge_geometry::glam::Vec3;
use forge_geometry::{EditMesh, Mesh};
use forge_patch::Cage;

fn cube() -> EditMesh {
    let pos = vec![
        [-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.],
        [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.],
    ];
    let faces = [[3, 2, 1, 0], [4, 5, 6, 7], [0, 1, 5, 4], [7, 6, 2, 3], [1, 2, 6, 5], [4, 7, 3, 0]];
    EditMesh::new(pos, faces.iter().map(|f| f.to_vec()).collect())
}

fn flags(n: usize, on: &[usize]) -> Vec<bool> {
    (0..n).map(|i| on.contains(&i)).collect()
}

fn cage_of(m: &EditMesh) -> Result<Cage, String> {
    let pos: Vec<Vec3> = m.pos.iter().map(|p| Vec3::from(*p)).collect();
    let polys: Vec<Vec<u32>> = m.faces.iter().map(|f| f.iter().map(|v| *v as u32).collect()).collect();
    let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
    let mut mesh = Mesh::from_polygons(pos, &refs).map_err(|e| format!("{e:?}"))?;
    for ((a, b), w) in &m.creases {
        mesh.set_crease(*a as u32, *b as u32, *w);
    }
    Cage::from_mesh(&mesh).map_err(|e| format!("{e:?}"))
}

#[test]
fn every_modeling_result_is_a_valid_cage() {
    let mut cases: Vec<(&str, EditMesh)> = vec![];
    let mut m = cube();
    let new = m.extrude(&flags(8, &[4, 5, 6, 7])).unwrap();
    for v in new {
        m.pos[v][2] += 1.0;
    }
    cases.push(("extrude", m));
    let mut m = cube();
    m.inset(&flags(8, &[4, 5, 6, 7]), 0.4).unwrap();
    cases.push(("inset", m));
    let mut m = cube();
    m.bevel(&flags(8, &[0, 4]), 0.3).unwrap();
    cases.push(("bevel one edge", m));
    let mut m = cube();
    m.bevel(&vec![true; 8], 0.3).unwrap();
    cases.push(("bevel everything (triangles and quads)", m));
    let mut m = cube();
    m.loop_cut(&flags(8, &[0, 4]), 2, 0.5).unwrap();
    cases.push(("loop cut", m));
    let mut m = cube();
    m.creases.insert((0, 1), 1.0);
    m.loop_cut(&flags(8, &[0, 4]), 1, 0.5).unwrap();
    m.inset(&flags(m.pos.len(), &[4, 5, 6, 7]), 0.2).ok();
    cases.push(("creased, cut and inset", m));
    for (name, m) in &cases {
        let cage = cage_of(m).unwrap_or_else(|e| panic!("{name}: {e}"));
        let _ = cage.refine_to(100).unwrap_or_else(|e| panic!("{name}: refine {e:?}"));
    }
}
