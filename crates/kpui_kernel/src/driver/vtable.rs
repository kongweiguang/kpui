// @author kongweiguang

//! Type-erased lifecycle function table used by registered component IDs and candidate props.

use super::{ComponentDriver, ComponentPaintCtx, ImeCursorArea, ImeQueryCtx, PropsChangeOutcome};
use crate::context::{ComponentError, Effect, MountCtx, ReadCtx, Tx, UnmountCtx};
use crate::reconcile::SlotWriter;
use crate::slot::RegistryId;
use crate::store::StoreState;
use core::any::{Any, TypeId};
use core::fmt;
use kpui_types::ScopeId;
use std::sync::Arc;

type PropsEqualFn = fn(&dyn Any, &dyn Any) -> bool;
type MountFn = fn(&dyn Any, ScopeId) -> Result<(Box<dyn Any>, Vec<Effect>), ComponentError>;
type CheckpointFn = fn(&dyn Any) -> Result<Box<dyn Any>, ComponentError>;
type RollbackFn = fn(&mut dyn Any, Box<dyn Any>) -> Result<(), ComponentError>;
type PropsChangedFn =
    fn(&mut dyn Any, &dyn Any, &dyn Any, &mut Tx) -> Result<PropsChangeOutcome, ComponentError>;
type UpdateFn = fn(&mut dyn Any, &dyn Any, Box<dyn Any>, &mut Tx) -> Result<(), ComponentError>;
type EmitFn = fn(&dyn Any, &dyn Any, &ReadCtx, &mut SlotWriter) -> Result<(), ComponentError>;
type PaintFn = fn(&dyn Any, &dyn Any, &mut ComponentPaintCtx) -> Result<(), ComponentError>;
type ImeFn = fn(&dyn Any, &dyn Any, &ImeQueryCtx) -> Result<Option<ImeCursorArea>, ComponentError>;
type UnmountFn = fn(Box<dyn Any>, ScopeId) -> Result<Vec<Effect>, ComponentError>;

/// Erased lifecycle functions specialized once for one `ComponentDriver` type.
#[derive(Clone, Copy)]
pub(crate) struct ComponentVtable {
    pub(crate) driver_type: TypeId,
    pub(crate) props_type: TypeId,
    props_equal: PropsEqualFn,
    mount: MountFn,
    checkpoint: CheckpointFn,
    rollback: RollbackFn,
    props_changed: PropsChangedFn,
    update: UpdateFn,
    emit: EmitFn,
    paint: PaintFn,
    ime: ImeFn,
    unmount: UnmountFn,
}

impl fmt::Debug for ComponentVtable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentVtable")
            .field("driver_type", &self.driver_type)
            .field("props_type", &self.props_type)
            .finish_non_exhaustive()
    }
}

impl ComponentVtable {
    /// Builds the zero-sized dispatch table for one statically selected driver.
    pub(crate) fn for_driver<D: ComponentDriver>() -> Self {
        Self {
            driver_type: TypeId::of::<D>(),
            props_type: TypeId::of::<D::Props>(),
            props_equal: props_equal::<D>,
            mount: mount::<D>,
            checkpoint: checkpoint::<D>,
            rollback: rollback::<D>,
            props_changed: props_changed::<D>,
            update: update::<D>,
            emit: emit::<D>,
            paint: paint::<D>,
            ime: ime::<D>,
            unmount: unmount::<D>,
        }
    }

    pub(crate) fn props_equal(self, left: &dyn Any, right: &dyn Any) -> bool {
        (self.props_equal)(left, right)
    }

    pub(crate) fn mount(
        self,
        props: &dyn Any,
        scope: ScopeId,
    ) -> Result<(Box<dyn Any>, Vec<Effect>), ComponentError> {
        (self.mount)(props, scope)
    }

    pub(crate) fn checkpoint(self, state: &dyn Any) -> Result<Box<dyn Any>, ComponentError> {
        (self.checkpoint)(state)
    }

    pub(crate) fn rollback(
        self,
        state: &mut dyn Any,
        checkpoint: Box<dyn Any>,
    ) -> Result<(), ComponentError> {
        (self.rollback)(state, checkpoint)
    }

    pub(crate) fn props_changed(
        self,
        state: &mut dyn Any,
        old_props: &dyn Any,
        new_props: &dyn Any,
        tx: &mut Tx,
    ) -> Result<PropsChangeOutcome, ComponentError> {
        (self.props_changed)(state, old_props, new_props, tx)
    }

    pub(crate) fn update(
        self,
        state: &mut dyn Any,
        props: &dyn Any,
        msg: Box<dyn Any>,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        (self.update)(state, props, msg, tx)
    }

    pub(crate) fn emit(
        self,
        state: &dyn Any,
        props: &dyn Any,
        cx: &ReadCtx,
        ui: &mut SlotWriter,
    ) -> Result<(), ComponentError> {
        (self.emit)(state, props, cx, ui)
    }

    pub(crate) fn paint(
        self,
        state: &dyn Any,
        props: &dyn Any,
        cx: &mut ComponentPaintCtx,
    ) -> Result<(), ComponentError> {
        (self.paint)(state, props, cx)
    }

    pub(crate) fn ime(
        self,
        state: &dyn Any,
        props: &dyn Any,
        cx: &ImeQueryCtx,
    ) -> Result<Option<ImeCursorArea>, ComponentError> {
        (self.ime)(state, props, cx)
    }

    pub(crate) fn unmount(
        self,
        state: Box<dyn Any>,
        scope: ScopeId,
    ) -> Result<Vec<Effect>, ComponentError> {
        (self.unmount)(state, scope)
    }
}

/// Candidate-owned typed props stored through a private erased side table.
#[doc(hidden)]
pub struct ComponentProps {
    pub(crate) slot_index: u32,
    pub(crate) driver_raw: u32,
    pub(crate) registry_id: RegistryId,
    pub(crate) vtable: ComponentVtable,
    props: Arc<dyn Any>,
}

impl Clone for ComponentProps {
    fn clone(&self) -> Self {
        Self {
            slot_index: self.slot_index,
            driver_raw: self.driver_raw,
            registry_id: self.registry_id,
            vtable: self.vtable,
            props: Arc::clone(&self.props),
        }
    }
}

impl fmt::Debug for ComponentProps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentProps")
            .field("slot_index", &self.slot_index)
            .field("driver_raw", &self.driver_raw)
            .field("registry_id", &self.registry_id)
            .field("driver_type", &self.vtable.driver_type)
            .finish()
    }
}

impl ComponentProps {
    /// Erases one typed property value while preserving its driver equality and lifecycle table.
    pub(crate) fn new<D: ComponentDriver>(
        slot_index: u32,
        driver_raw: u32,
        registry_id: RegistryId,
        props: D::Props,
    ) -> Self {
        Self {
            slot_index,
            driver_raw,
            registry_id,
            vtable: ComponentVtable::for_driver::<D>(),
            props: Arc::new(props),
        }
    }

    pub(crate) fn props_any(&self) -> &dyn Any {
        self.props.as_ref()
    }

    pub(crate) fn props_arc(&self) -> Arc<dyn Any> {
        Arc::clone(&self.props)
    }

    pub(crate) fn equal_value(&self, other: &Self) -> bool {
        self.registry_id == other.registry_id
            && self.driver_raw == other.driver_raw
            && self.vtable.driver_type == other.vtable.driver_type
            && self.vtable.props_equal(self.props_any(), other.props_any())
    }
}

fn props_equal<D: ComponentDriver>(left: &dyn Any, right: &dyn Any) -> bool {
    match (
        left.downcast_ref::<D::Props>(),
        right.downcast_ref::<D::Props>(),
    ) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn mount<D: ComponentDriver>(
    raw_props: &dyn Any,
    scope: ScopeId,
) -> Result<(Box<dyn Any>, Vec<Effect>), ComponentError> {
    let props = raw_props
        .downcast_ref::<D::Props>()
        .ok_or(ComponentError::TypeMismatch)?;
    let mut cx = MountCtx::new(scope);
    let state = D::mount(props, &mut cx)?;
    Ok((Box::new(state), cx.take_effects()))
}

fn checkpoint<D: ComponentDriver>(state: &dyn Any) -> Result<Box<dyn Any>, ComponentError> {
    let state = state
        .downcast_ref::<D::State>()
        .ok_or(ComponentError::TypeMismatch)?;
    Ok(Box::new(state.checkpoint()))
}

fn rollback<D: ComponentDriver>(
    state: &mut dyn Any,
    checkpoint: Box<dyn Any>,
) -> Result<(), ComponentError> {
    let state = state
        .downcast_mut::<D::State>()
        .ok_or(ComponentError::TypeMismatch)?;
    let checkpoint = checkpoint
        .downcast::<<D::State as StoreState>::Checkpoint>()
        .map_err(|_| ComponentError::TypeMismatch)?;
    state.rollback(*checkpoint);
    Ok(())
}

fn props_changed<D: ComponentDriver>(
    state: &mut dyn Any,
    old_raw: &dyn Any,
    new_raw: &dyn Any,
    tx: &mut Tx,
) -> Result<PropsChangeOutcome, ComponentError> {
    let state = state
        .downcast_mut::<D::State>()
        .ok_or(ComponentError::TypeMismatch)?;
    let old_props = old_raw
        .downcast_ref::<D::Props>()
        .ok_or(ComponentError::TypeMismatch)?;
    let new_props = new_raw
        .downcast_ref::<D::Props>()
        .ok_or(ComponentError::TypeMismatch)?;
    D::on_props_changed(state, old_props, new_props, tx)
}

fn update<D: ComponentDriver>(
    state: &mut dyn Any,
    raw_props: &dyn Any,
    raw_msg: Box<dyn Any>,
    tx: &mut Tx,
) -> Result<(), ComponentError> {
    let state = state
        .downcast_mut::<D::State>()
        .ok_or(ComponentError::TypeMismatch)?;
    let props = raw_props
        .downcast_ref::<D::Props>()
        .ok_or(ComponentError::TypeMismatch)?;
    let msg = raw_msg
        .downcast::<D::Msg>()
        .map_err(|_| ComponentError::TypeMismatch)?;
    D::update(state, props, *msg, tx)
}

fn emit<D: ComponentDriver>(
    state: &dyn Any,
    raw_props: &dyn Any,
    cx: &ReadCtx,
    ui: &mut SlotWriter,
) -> Result<(), ComponentError> {
    let state = state
        .downcast_ref::<D::State>()
        .ok_or(ComponentError::TypeMismatch)?;
    let props = raw_props
        .downcast_ref::<D::Props>()
        .ok_or(ComponentError::TypeMismatch)?;
    D::emit(state, props, cx, ui);
    Ok(())
}

fn paint<D: ComponentDriver>(
    state: &dyn Any,
    raw_props: &dyn Any,
    cx: &mut ComponentPaintCtx,
) -> Result<(), ComponentError> {
    let state = state
        .downcast_ref::<D::State>()
        .ok_or(ComponentError::TypeMismatch)?;
    let props = raw_props
        .downcast_ref::<D::Props>()
        .ok_or(ComponentError::TypeMismatch)?;
    D::paint_scene(state, props, cx);
    Ok(())
}

fn ime<D: ComponentDriver>(
    state: &dyn Any,
    raw_props: &dyn Any,
    cx: &ImeQueryCtx,
) -> Result<Option<ImeCursorArea>, ComponentError> {
    let state = state
        .downcast_ref::<D::State>()
        .ok_or(ComponentError::TypeMismatch)?;
    let props = raw_props
        .downcast_ref::<D::Props>()
        .ok_or(ComponentError::TypeMismatch)?;
    Ok(D::ime_cursor_area(state, props, cx))
}

fn unmount<D: ComponentDriver>(
    raw_state: Box<dyn Any>,
    scope: ScopeId,
) -> Result<Vec<Effect>, ComponentError> {
    let state = raw_state
        .downcast::<D::State>()
        .map_err(|_| ComponentError::TypeMismatch)?;
    let mut cx = UnmountCtx::new(scope);
    D::unmount(*state, &mut cx);
    Ok(cx.take_effects())
}
