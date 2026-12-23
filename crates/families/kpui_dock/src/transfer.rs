// @author kongweiguang

//! Atomic dock tab transfer and mount identity coordination.

use kpui_kernel::{Kernel, TransferRequest};
use kpui_types::{LocalNodeKey, NodeId};

use crate::{DockError, DockNode, DockNodeId, DockTree};

impl DockTree {
    /// Moves a tab after staging the tree update and committing its explicit mount transfer.
    pub fn move_tab_to_pane(
        &mut self,
        kernel: &mut Kernel,
        from_pane: DockNodeId,
        tab_index: usize,
        to_pane: DockNodeId,
        target_parent_node: NodeId,
        local_key: LocalNodeKey,
    ) -> Result<(), DockError> {
        let tab = self.tab_for_transfer(from_pane, tab_index)?;
        self.validate_transfer_destination(from_pane, to_pane)?;
        let mut candidate = self.clone();
        if from_pane == to_pane {
            candidate.reorder_within_pane(from_pane, tab_index, tab);
            if let Some(requests) =
                self.same_pane_reorder_requests(kernel, from_pane, &candidate)?
            {
                kernel
                    .transfer_mounted_scopes(&requests)
                    .map_err(DockError::Transfer)?;
            } else {
                kernel
                    .transfer_scope(tab.panel_scope(), target_parent_node, local_key)
                    .map_err(DockError::Transfer)?;
            }
        } else {
            candidate.move_between_panes(from_pane, tab_index, to_pane, tab);
            if let Some(source) = explicit_mount_node(kernel, tab.panel_scope()) {
                let request = TransferRequest::new(
                    tab.panel_scope(),
                    source,
                    target_parent_node,
                    kernel.mount_revision(),
                );
                kernel
                    .transfer_mounted_scope(request)
                    .map_err(DockError::Transfer)?;
            } else {
                kernel
                    .transfer_scope(tab.panel_scope(), target_parent_node, local_key)
                    .map_err(DockError::Transfer)?;
            }
        }
        *self = candidate;
        Ok(())
    }

    /// Swaps two tabs and both explicit mount declarations in one kernel batch.
    pub fn swap_tabs(
        &mut self,
        kernel: &mut Kernel,
        first_pane: DockNodeId,
        first_index: usize,
        second_pane: DockNodeId,
        second_index: usize,
    ) -> Result<(), DockError> {
        let first = self.tab_for_transfer(first_pane, first_index)?;
        let second = self.tab_for_transfer(second_pane, second_index)?;
        let first_source = explicit_mount_node(kernel, first.panel_scope()).ok_or(
            DockError::Transfer(kpui_kernel::ReconcileError::InvalidTransfer),
        )?;
        let second_source = explicit_mount_node(kernel, second.panel_scope()).ok_or(
            DockError::Transfer(kpui_kernel::ReconcileError::InvalidTransfer),
        )?;
        let mut candidate = self.clone();
        candidate.swap_tab_entries(first_pane, first_index, second_pane, second_index)?;
        let revision = kernel.mount_revision();
        let requests = [
            TransferRequest::new(first.panel_scope(), first_source, second_source, revision),
            TransferRequest::new(second.panel_scope(), second_source, first_source, revision),
        ];
        kernel
            .transfer_mounted_scopes(&requests)
            .map_err(DockError::Transfer)?;
        *self = candidate;
        Ok(())
    }

    /// Validates the source pane and copies its selected transfer tab.
    fn tab_for_transfer(
        &self,
        pane: DockNodeId,
        index: usize,
    ) -> Result<crate::DockTab, DockError> {
        let node = self.node(pane).ok_or(DockError::InvalidNode(pane))?;
        let DockNode::Tabs { tabs, .. } = node else {
            return Err(DockError::InvalidNodeKind(pane));
        };
        tabs.get(index).copied().ok_or(DockError::InvalidTabIndex {
            index,
            len: tabs.len(),
        })
    }

    /// Rejects an invalid destination before any kernel or tree mutation.
    fn validate_transfer_destination(
        &self,
        from: DockNodeId,
        to: DockNodeId,
    ) -> Result<(), DockError> {
        let destination = self.node(to).ok_or(DockError::InvalidNode(to))?;
        if !matches!(destination, DockNode::Empty | DockNode::Tabs { .. }) {
            return Err(DockError::InvalidNodeKind(to));
        }
        if from != to && self.node(from).is_none() {
            return Err(DockError::InvalidNode(from));
        }
        Ok(())
    }

    /// Builds a slot rotation that mirrors the candidate same-pane tab ordering.
    fn same_pane_reorder_requests(
        &self,
        kernel: &Kernel,
        pane: DockNodeId,
        candidate: &Self,
    ) -> Result<Option<Vec<TransferRequest>>, DockError> {
        let Some(DockNode::Tabs { tabs: old_tabs, .. }) = self.node(pane) else {
            return Err(DockError::InvalidNodeKind(pane));
        };
        let Some(DockNode::Tabs { tabs: new_tabs, .. }) = candidate.node(pane) else {
            return Err(DockError::InvalidNodeKind(pane));
        };
        let Some(targets) = old_tabs
            .iter()
            .map(|tab| explicit_mount_node(kernel, tab.panel_scope()))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let revision = kernel.mount_revision();
        let mut requests = Vec::with_capacity(new_tabs.len());
        for (position, tab) in new_tabs.iter().enumerate() {
            let Some(source) = explicit_mount_node(kernel, tab.panel_scope()) else {
                return Ok(None);
            };
            let Some(destination) = targets.get(position).copied() else {
                return Err(DockError::InvalidSnapshot);
            };
            requests.push(TransferRequest::new(
                tab.panel_scope(),
                source,
                destination,
                revision,
            ));
        }
        Ok(Some(requests))
    }

    /// Swaps tab entries while keeping active and maximized indices valid.
    fn swap_tab_entries(
        &mut self,
        first_pane: DockNodeId,
        first_index: usize,
        second_pane: DockNodeId,
        second_index: usize,
    ) -> Result<(), DockError> {
        if first_pane == second_pane {
            let node = self
                .nodes
                .get_mut(first_pane.index() as usize)
                .ok_or(DockError::InvalidNode(first_pane))?;
            let DockNode::Tabs { tabs, active } = node else {
                return Err(DockError::InvalidNodeKind(first_pane));
            };
            if first_index >= tabs.len() || second_index >= tabs.len() {
                return Err(DockError::InvalidTabIndex {
                    index: first_index.max(second_index),
                    len: tabs.len(),
                });
            }
            tabs.swap(first_index, second_index);
            if *active == first_index {
                *active = second_index;
            } else if *active == second_index {
                *active = first_index;
            }
            if let Some((pane, index)) = self.maximized
                && pane == first_pane
            {
                self.maximized = Some((
                    pane,
                    if index == first_index {
                        second_index
                    } else if index == second_index {
                        first_index
                    } else {
                        index
                    },
                ));
            }
            return Ok(());
        }

        let left = self.tab_for_transfer(first_pane, first_index)?;
        let right = self.tab_for_transfer(second_pane, second_index)?;
        let left_active = self.active_tab(first_pane) == Some(first_index);
        let right_active = self.active_tab(second_pane) == Some(second_index);
        for (pane, index, tab) in [
            (first_pane, first_index, right),
            (second_pane, second_index, left),
        ] {
            let Some(DockNode::Tabs { tabs, .. }) = self.nodes.get_mut(pane.index() as usize)
            else {
                return Err(DockError::InvalidNodeKind(pane));
            };
            let Some(slot) = tabs.get_mut(index) else {
                return Err(DockError::InvalidTabIndex {
                    index,
                    len: tabs.len(),
                });
            };
            *slot = tab;
        }
        if left_active
            && let Some(DockNode::Tabs { active, .. }) =
                self.nodes.get_mut(second_pane.index() as usize)
        {
            *active = second_index;
        }
        if right_active
            && let Some(DockNode::Tabs { active, .. }) =
                self.nodes.get_mut(first_pane.index() as usize)
        {
            *active = first_index;
        }
        if let Some((pane, index)) = self.maximized {
            self.maximized = Some(if pane == first_pane && index == first_index {
                (second_pane, second_index)
            } else if pane == second_pane && index == second_index {
                (first_pane, first_index)
            } else {
                (pane, index)
            });
        }
        Ok(())
    }

    /// Moves a same-pane tab to the end and preserves the active tab's identity.
    fn reorder_within_pane(&mut self, pane: DockNodeId, index: usize, tab: crate::DockTab) {
        let Some(DockNode::Tabs { tabs, active }) = self.nodes.get_mut(pane.index() as usize)
        else {
            return;
        };
        let selected = *active;
        let _ = tabs.remove(index);
        tabs.push(tab);
        *active = if selected == index {
            tabs.len().saturating_sub(1)
        } else if selected > index {
            selected - 1
        } else {
            selected
        };
        if let Some((_, max_index)) = self.maximized.filter(|(max_node, _)| *max_node == pane) {
            self.maximized = Some((
                pane,
                if max_index == index {
                    tabs.len().saturating_sub(1)
                } else if max_index > index {
                    max_index - 1
                } else {
                    max_index
                },
            ));
        }
    }

    /// Appends a tab to its destination and shifts source and maximize indices safely.
    fn move_between_panes(
        &mut self,
        from: DockNodeId,
        index: usize,
        to: DockNodeId,
        tab: crate::DockTab,
    ) {
        let mut moved_maximize = false;
        if let Some(DockNode::Tabs { tabs, active }) = self.nodes.get_mut(from.index() as usize) {
            let source_active = *active;
            let _ = tabs.remove(index);
            if tabs.is_empty() {
                *active = 0;
            } else if source_active == index {
                *active = index.min(tabs.len() - 1);
            } else if source_active > index {
                *active = source_active - 1;
            }
        }
        if let Some((_, max_index)) = self.maximized.filter(|(max_node, _)| *max_node == from) {
            if max_index == index {
                moved_maximize = true;
            } else if max_index > index {
                self.maximized = Some((from, max_index - 1));
            }
        }
        let mut destination_index = 0;
        if let Some(destination) = self.nodes.get_mut(to.index() as usize) {
            match destination {
                DockNode::Empty => {
                    *destination = DockNode::Tabs {
                        tabs: vec![tab],
                        active: 0,
                    };
                }
                DockNode::Tabs { tabs, active } => {
                    destination_index = tabs.len();
                    tabs.push(tab);
                    *active = destination_index;
                }
                DockNode::Split { .. } => {}
            }
        }
        if moved_maximize {
            self.maximized = Some((to, destination_index));
        }
    }
}

/// Resolves a scope's explicit committed mount node and ignores legacy metadata-only parents.
fn explicit_mount_node(kernel: &Kernel, child: kpui_types::ScopeId) -> Option<NodeId> {
    let node = kernel.parent_mount(child)?;
    (kernel.node(node)?.mounted_scope() == Some(child)).then_some(node)
}

#[cfg(test)]
mod tests;
