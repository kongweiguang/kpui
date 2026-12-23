// @author kongweiguang

//! Atomic dock-tab movement backed by the kernel's live scope transfer.

use kpui_kernel::Kernel;
use kpui_types::{LocalNodeKey, NodeId};

use crate::{DockError, DockNode, DockNodeId, DockTree};

impl DockTree {
    /// Transfers a tab's live scope before changing pane vectors or active selection.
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
        kernel
            .transfer_scope(tab.panel_scope(), target_parent_node, local_key)
            .map_err(DockError::Transfer)?;
        if from_pane == to_pane {
            self.reorder_within_pane(from_pane, tab_index, tab);
        } else {
            self.move_between_panes(from_pane, tab_index, to_pane, tab);
        }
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
