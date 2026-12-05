//! The outliner as a tree (README What next 0, step iii): rows from `forge_core::outliner_order`
//! (parent before children, folded children hidden), a wheel scroll, and drag-to-reparent through
//! `Project::reparent_ops` (the object keeps its place in the world). One undo step.

use crate::app::OutKey;
use crate::prelude::*;

/// Rows start this far below the panel top, and are this tall (UI units).
pub(crate) const ROW0: f32 = 52.0;
pub(crate) const ROW_H: f32 = 18.0;

impl Blender {
    /// Every row the outliner lists: (slot, depth), folded children left out. Kept until the project, the slot list or
    /// the folded rows change (it was rebuilt from every object on every frame and every mouse event over the panel).
    pub(crate) fn outliner_rows(&self) -> std::rc::Rc<Vec<(usize, usize)>> {
        let key = OutKey { uid: self.proj.uid(), revision: self.proj.revision(), slots: self.objs.clone(), collapsed: self.collapsed.clone() };
        if let Some((k, rows)) = self.out_rows.borrow().as_ref() {
            if *k == key {
                return rows.clone();
            }
        }
        // One id -> slot table instead of a linear `slot_of` search per row (K^2 per frame for K objects).
        let slots: std::collections::HashMap<ObjectId, usize> = self.objs.iter().enumerate().rev().map(|(s, id)| (*id, s)).collect(); // reversed: the first slot of an id wins, as `position` did
        let rows: Vec<(usize, usize)> = forge_core::outliner_order(self.proj.doc(), &self.collapsed)
            .into_iter()
            .filter_map(|(id, depth)| slots.get(&id).map(|s| (*s, depth)))
            .collect();
        let rows = std::rc::Rc::new(rows);
        *self.out_rows.borrow_mut() = Some((key, rows.clone()));
        rows
    }

    pub(crate) fn has_children(&self, i: usize) -> bool {
        self.proj.doc().has_children(self.objs[i])
    }

    /// How many rows fit in the panel.
    pub(crate) fn out_capacity(&self) -> usize {
        self.out_rect.map_or(0, |r| ((r[3] - ROW0 + ROW_H / 2.0) / ROW_H).floor().max(0.0) as usize)
    }

    pub(crate) fn outliner_scroll(&mut self, down: bool) {
        let max = self.outliner_rows().len().saturating_sub(self.out_capacity().max(1));
        self.out_scroll = if down { (self.out_scroll + 1).min(max) } else { self.out_scroll.saturating_sub(1) };
    }

    /// What dropping at `p` would do: `Some(Some(slot))` = become its child, `Some(None)` = top level,
    /// `None` = nothing (outside the panel, onto itself or one of its own descendants).
    pub(crate) fn drop_target(&self, dragged: usize, p: [f32; 2]) -> Option<Option<usize>> {
        let r = self.out_rect.filter(|r| inr(*r, p))?;
        let k = ((p[1] - r[1] - (ROW0 - ROW_H / 2.0)) / ROW_H).floor();
        let rows = self.outliner_rows();
        let parent = if k < 0.0 {
            None // the header and the "Collection" line: back to the top level
        } else {
            match rows.get(self.out_scroll + k as usize) {
                Some((s, _)) => Some(*s),
                None => None, // empty space under the rows
            }
        };
        let doc = self.proj.doc();
        forge_core::can_parent(doc, self.objs[dragged], parent.map(|s| self.objs[s])).then_some(parent)
    }

    /// Mouse released after dragging row `i`: reparent it where the mouse is, as ONE undo step.
    pub(crate) fn outliner_drop(&mut self, i: usize, p: [f32; 2]) {
        let Some(parent) = self.drop_target(i, p) else { return };
        let pid = parent.map(|s| self.objs[s]);
        if self.proj.doc().object(self.objs[i]).is_some_and(|o| o.parent == pid) {
            return;
        }
        match self.proj.reparent_ops(self.objs[i], pid) {
            Ok(ops) => {
                let name = self.obj_name(i);
                self.exec_step("Reparent", Box::new(Batch::new(ops)));
                if let Some(pid) = pid {
                    self.collapsed.retain(|c| *c != pid);
                }
                self.say(match parent {
                    Some(s) => format!("{name} is now a child of {}", self.obj_name(s)),
                    None => format!("{name} moved to the top level"),
                });
            }
            Err(e) => self.say(format!("Reparent: {e}")),
        }
    }
}
