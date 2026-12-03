//! The screen-space half of Edge Slide and Vertex Slide, kept free of any UI so it can be tested:
//! which vertex (or edge) the mouse is reading, and what amount the mouse position means.
//!
//! The app projects mesh points to the screen and hands them in as a closure. Three things keep the
//! slide from popping or going somewhere odd:
//! * **Sticky choice:** the vertex / edge being read only changes when another one is clearly nearer
//!   to the mouse (`choose_active`), so the amount does not jump each time the mouse crosses a
//!   halfway line between two vertices.
//! * **No end-on segments:** a slide line shorter than `MIN_SEGMENT` on screen (an edge pointing at
//!   the camera) turns a tiny mouse move into the whole range, so it is only used when nothing longer
//!   exists.
//! * **No swapping neighbours:** Vertex Slide never slides a picked vertex toward another picked
//!   vertex while it has an unpicked neighbour to go to (two picked neighbours would swap places).

use crate::edit_ops::{EditMesh, SlideVert};

type V3 = [f32; 3];

/// Shortest slide line on screen (UI units) that is trusted to read the mouse.
pub const MIN_SEGMENT: f32 = 24.0;

/// Where `p` falls on the line a -> b (0 at a, 1 at b, not clamped); None for a degenerate line.
pub fn line_factor(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> Option<f32> {
    let (e, d) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let l2 = e[0] * e[0] + e[1] * e[1];
    (l2 > 1e-6).then(|| (d[0] * e[0] + d[1] * e[1]) / l2)
}

/// Distance from `p` to the segment a -> b.
pub fn seg_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let t = line_factor(p, a, b).unwrap_or(0.0).clamp(0.0, 1.0);
    let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    (p[0] - q[0]).hypot(p[1] - q[1])
}

fn seg_len(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// Picks the candidate the mouse reads. `cands` are `(key, distance from the mouse, length on screen)`.
/// The nearest candidate of at least `MIN_SEGMENT` wins; when none is that long the longest does. The
/// `sticky` key (the one used last time) is kept unless another is clearly nearer: closer by 12 units
/// AND by a quarter of the sticky one's distance.
pub fn choose_active<K: Copy + PartialEq>(cands: &[(K, f32, f32)], sticky: Option<K>) -> Option<K> {
    let usable: Vec<&(K, f32, f32)> = cands.iter().filter(|c| c.2 >= MIN_SEGMENT).collect();
    if usable.is_empty() {
        return cands.iter().max_by(|a, b| a.2.total_cmp(&b.2)).map(|c| c.0);
    }
    let best = usable.iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
    if let Some(s) = sticky {
        if let Some(cur) = usable.iter().find(|c| c.0 == s) {
            if !(best.1 + 12.0 < cur.1 * 0.75) {
                return Some(s);
            }
        }
    }
    Some(best.0)
}

/// The vertex of an Edge Slide plan whose slide line (from where it ends at -1 to where it ends at +1)
/// the mouse reads, see `choose_active`.
pub fn pick_slide_vertex(mesh: &EditMesh, plan: &[SlideVert], mouse: [f32; 2], sticky: Option<usize>, project: impl Fn(V3) -> Option<[f32; 2]>) -> Option<usize> {
    let mut cands = vec![];
    for sv in plan {
        let Some(&o) = mesh.pos.get(sv.v) else { continue };
        let (Some(a), Some(b)) = (project([o[0] + sv.neg[0], o[1] + sv.neg[1], o[2] + sv.neg[2]]), project([o[0] + sv.pos[0], o[1] + sv.pos[1], o[2] + sv.pos[2]])) else { continue };
        cands.push((sv.v, seg_dist(mouse, a, b), seg_len(a, b)));
    }
    choose_active(&cands, sticky)
}

/// Blender's edge slide amount (-1..=1): the mouse is projected on the active vertex's slide line
/// `a` (end at -1) -> `b` (end at +1); the vertex itself `o` is 0 on it, the ends are -1 / +1, piecewise linear.
pub fn slide_amount(mouse: [f32; 2], o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let Some(t) = line_factor(mouse, a, b) else { return 0.0 };
    let t_mid = line_factor(o, a, b).unwrap_or(0.5).clamp(0.0, 1.0);
    let f = if t < t_mid {
        if t_mid > 1e-4 { (t - t_mid) / t_mid } else { 0.0 }
    } else if t_mid < 1.0 - 1e-4 {
        (t - t_mid) / (1.0 - t_mid)
    } else {
        0.0
    };
    f.clamp(-1.0, 1.0)
}

/// What a Vertex Slide reads from the mouse.
#[derive(Clone, Debug, PartialEq)]
pub struct VertexSlidePick {
    /// `(vertex, toward, amount)` for `EditMesh::vertex_slide`.
    pub moves: Vec<(usize, usize, f32)>,
    /// The edge the mouse is reading (vertex, far end).
    pub active: (usize, usize),
    /// The amount, 0 at the vertex and 1 at the far end.
    pub amount: f32,
}

/// Blender's vertex slide: among the edges of the picked vertices the one nearest the mouse is the
/// active one (kept while it stays reasonable, see `choose_active`) and the mouse's place along it is
/// the amount; every other picked vertex slides along its edge that points most the same way on screen.
/// Unpicked neighbours are preferred as targets, so two picked neighbours never swap places.
pub fn vertex_slide_pick(mesh: &EditMesh, verts: &[usize], mouse: [f32; 2], sticky: Option<(usize, usize)>, project: impl Fn(V3) -> Option<[f32; 2]>) -> Option<VertexSlidePick> {
    let picked: std::collections::BTreeSet<usize> = verts.iter().copied().collect();
    let targets = |v: usize| -> Vec<usize> {
        let all = mesh.neighbors(v);
        let free: Vec<usize> = all.iter().copied().filter(|n| !picked.contains(n)).collect();
        if free.is_empty() { all } else { free }
    };
    let mut cands = vec![];
    for &v in verts {
        let Some(sv) = mesh.pos.get(v).and_then(|p| project(*p)) else { continue };
        for nb in targets(v) {
            let Some(sn) = mesh.pos.get(nb).and_then(|p| project(*p)) else { continue };
            cands.push(((v, nb), seg_dist(mouse, sv, sn), seg_len(sv, sn)));
        }
    }
    let (av, anb) = choose_active(&cands, sticky)?;
    let asv = project(*mesh.pos.get(av)?)?;
    let asn = project(*mesh.pos.get(anb)?)?;
    let amount = line_factor(mouse, asv, asn)?.clamp(0.0, 1.0);
    let adir = [asn[0] - asv[0], asn[1] - asv[1]];
    let al = adir[0].hypot(adir[1]).max(1e-6);
    let mut moves = vec![(av, anb, amount)];
    for &v in verts {
        if v == av {
            continue;
        }
        let Some(sv) = mesh.pos.get(v).and_then(|p| project(*p)) else { continue };
        let mut pick: Option<(usize, f32)> = None;
        for nb in targets(v) {
            let Some(sn) = mesh.pos.get(nb).and_then(|p| project(*p)) else { continue };
            let e = [sn[0] - sv[0], sn[1] - sv[1]];
            let el = e[0].hypot(e[1]);
            if el < 1.0 {
                continue;
            }
            let cos = (e[0] * adir[0] + e[1] * adir[1]) / (el * al);
            if pick.is_none_or(|p| cos > p.1) {
                pick = Some((nb, cos));
            }
        }
        if let Some((nb, _)) = pick {
            moves.push((v, nb, amount));
        }
    }
    Some(VertexSlidePick { moves, active: (av, anb), amount })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> EditMesh {
        let pos = (0..16).map(|i| [(i % 4) as f32 * 100.0, (i / 4) as f32 * 100.0, 0.0]).collect();
        let mut faces = vec![];
        for y in 0..3 {
            for x in 0..3 {
                let i = y * 4 + x;
                faces.push(vec![i, i + 1, i + 5, i + 4]);
            }
        }
        EditMesh::new(pos, faces)
    }
    fn screen(p: V3) -> Option<[f32; 2]> {
        Some([p[0], p[1]])
    }

    #[test]
    fn the_amount_follows_the_mouse_along_the_line_and_is_clamped() {
        let (a, o, b) = ([0.0, 0.0], [0.0, 50.0], [0.0, 100.0]);
        assert!(slide_amount([300.0, 50.0], o, a, b).abs() < 1e-6, "sideways does not matter: the line is what counts");
        assert!((slide_amount([0.0, 75.0], o, a, b) - 0.5).abs() < 1e-6);
        assert!((slide_amount([0.0, 25.0], o, a, b) + 0.5).abs() < 1e-6);
        assert_eq!(slide_amount([0.0, 900.0], o, a, b), 1.0);
        assert_eq!(slide_amount([0.0, -900.0], o, a, b), -1.0);
        assert_eq!(slide_amount([1.0, 1.0], o, a, a), 0.0, "a degenerate line reads as zero");
        // The vertex at the end of a one-sided range (a border): the empty side reads as 0.
        assert_eq!(slide_amount([0.0, -5.0], [0.0, 0.0], [0.0, 0.0], [0.0, 100.0]), 0.0);
    }

    #[test]
    fn the_active_choice_is_sticky_until_something_is_clearly_nearer() {
        let c = [(1, 40.0, 100.0), (2, 38.0, 100.0)];
        assert_eq!(choose_active(&c, None), Some(2), "no history: the nearest");
        assert_eq!(choose_active(&c, Some(1)), Some(1), "barely nearer does not take over");
        let c = [(1, 80.0, 100.0), (2, 10.0, 100.0)];
        assert_eq!(choose_active(&c, Some(1)), Some(2), "clearly nearer does");
        let c = [(1, 0.0, 100.0), (2, 0.0, 100.0)];
        assert_eq!(choose_active(&c, Some(2)), Some(2));
        assert_eq!(choose_active::<u8>(&[], None), None);
    }

    #[test]
    fn a_segment_seen_end_on_is_only_used_when_nothing_longer_exists() {
        let c = [(1, 2.0, 3.0), (2, 90.0, 120.0)];
        assert_eq!(choose_active(&c, None), Some(2), "the near but tiny one is passed over");
        assert_eq!(choose_active(&c, Some(1)), Some(2), "even when it was the sticky one");
        let c = [(1, 2.0, 3.0), (2, 90.0, 10.0)];
        assert_eq!(choose_active(&c, None), Some(2), "all short: the longest");
    }

    #[test]
    fn edge_slide_reads_the_vertex_whose_line_is_nearest_and_keeps_it() {
        let m = grid();
        let plan = m.edge_slide_plan(&[(4, 5), (5, 6), (6, 7)]).unwrap();
        // Lines run along y through x = 0, 100, 200, 300. Mouse near x = 200.
        assert_eq!(pick_slide_vertex(&m, &plan, [190.0, 120.0], None, screen), Some(6));
        assert_eq!(pick_slide_vertex(&m, &plan, [160.0, 120.0], Some(5), screen), Some(5), "halfway between: stays on 5");
        assert_eq!(pick_slide_vertex(&m, &plan, [230.0, 120.0], Some(5), screen), Some(6), "clearly nearer 6: switches");
        assert_eq!(pick_slide_vertex(&m, &plan, [0.0, 0.0], None, |_| None), None);
    }

    #[test]
    fn vertex_slide_reads_the_nearest_edge_of_the_picked_vertices() {
        let m = grid();
        // Vertices 5 and 10 (not neighbours). Mouse beside the edge 5 -> 6, a third of the way along.
        let r = vertex_slide_pick(&m, &[5, 10], [133.0, 100.0], None, screen).unwrap();
        assert_eq!(r.active, (5, 6));
        assert!((r.amount - 0.33).abs() < 0.01);
        assert_eq!(r.moves.len(), 2);
        let other = r.moves.iter().find(|x| x.0 == 10).unwrap();
        assert_eq!(other.1, 11, "the edge of 10 that points the same way (+x) as 5 -> 6");
        assert_eq!(other.2, r.amount, "both slide by the same amount");
        // The mouse past the far end clamps at 1; behind the vertex at 0.
        assert_eq!(vertex_slide_pick(&m, &[5], [900.0, 100.0], None, screen).unwrap().amount, 1.0);
        assert_eq!(vertex_slide_pick(&m, &[5], [-900.0, 100.0], Some((5, 6)), screen).unwrap().amount, 0.0);
        assert_eq!(vertex_slide_pick(&m, &[], [0.0, 0.0], None, screen), None);
    }

    #[test]
    fn two_picked_neighbours_never_slide_into_each_other() {
        let m = grid();
        for mouse in [[150.0, 100.0], [100.0, 150.0], [250.0, 100.0], [50.0, 100.0]] {
            let r = vertex_slide_pick(&m, &[5, 6], mouse, None, screen).unwrap();
            for (v, to, _) in &r.moves {
                assert!(!(*v == 5 && *to == 6) && !(*v == 6 && *to == 5), "5 and 6 must not slide toward each other: {r:?}");
            }
            let mut slid = m.clone();
            slid.vertex_slide(&r.moves).unwrap();
            assert!((slid.pos[5][0] - slid.pos[6][0]).abs() > 1.0 || (slid.pos[5][1] - slid.pos[6][1]).abs() > 1.0, "they did not land on each other");
        }
        // A picked vertex whose neighbours are all picked still has somewhere to go.
        let all: Vec<usize> = m.neighbors(5).into_iter().chain([5]).collect();
        assert!(vertex_slide_pick(&m, &all, [100.0, 100.0], None, screen).is_some());
    }

    #[test]
    fn vertex_slide_keeps_the_edge_it_was_reading() {
        let m = grid();
        let near_both = [120.0, 120.0]; // equally close to 5 -> 6 and 5 -> 9
        let first = vertex_slide_pick(&m, &[5], near_both, Some((5, 9)), screen).unwrap();
        assert_eq!(first.active, (5, 9), "the sticky edge stays while the other is not clearly nearer");
        let moved = vertex_slide_pick(&m, &[5], [190.0, 100.0], Some((5, 9)), screen).unwrap();
        assert_eq!(moved.active, (5, 6), "clearly nearer 5 -> 6: switches");
    }
}
