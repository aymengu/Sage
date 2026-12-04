//! Shared imports for every module (keeps the mechanical split simple;
//! individual modules can narrow their imports later).
#![allow(unused_imports)]

pub(crate) use gpui::{
    canvas, div, fill, hsla, point, prelude::*, px, rgb, size, App, Application, Bounds, Context,
    Corners, Edges, FocusHandle, Hsla, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, NavigationDirection,
    MouseUpEvent, PathBuilder, Pixels, Point, Render, ScrollWheelEvent, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};
pub(crate) use std::collections::{BTreeMap, BTreeSet, HashSet};
pub(crate) use forge_core::ops::{AddMesh, AddObject, Batch, RemoveObject, SetAnimation, SetKey, SetRole, SetTransform, SetVisible};
pub(crate) use forge_core::{Animation, EditSession, Object, ObjectId, ObjectKind, ObjectRole, Op, Project, RecentFiles, Timeline, Transform};
pub(crate) use std::sync::Arc;
pub(crate) use forge_geometry::glam::{Mat4, Vec3};
pub(crate) use forge_geometry::{EditMesh, MergeAt, Pick, SelectMode, Selection};
pub(crate) use std::f32::consts::{PI, TAU};
pub(crate) use std::time::Instant;

pub(crate) use crate::{
    actions::*,
    app::{brush_icon, icon_eye, icon_gizmo, icon_material, icon_overlays, icon_render, icon_snap, icon_solid, icon_wire, icon_xray, menu_items, tool_icon, Blender, SelOp, MERGE_ITEMS, MERGE_MENU, Drag, GAx, Modal, Snap},
    clip::*,
    consts::*,
    display_list::*,
    math::*,
    theme::*,
    view::*,
};
