// @author kongweiguang

//! Runtime semantic projection and opt-in loopback inspection host.

use crate::application::Application;
use crate::host::RuntimeHost;
use crate::runtime::AppRuntime;
use kpui_types::ScopeId;

/// Reports whether this KPUI build includes the optional local inspection transport.
#[cfg(feature = "inspect")]
#[must_use]
pub const fn inspect_enabled() -> bool {
    true
}

/// Reports that inspection is absent from a build without the optional feature.
#[cfg(not(feature = "inspect"))]
#[must_use]
pub const fn inspect_enabled() -> bool {
    false
}

/// Starts an authenticated inspect server and waits for stdin EOF or a shutdown command.
#[cfg(feature = "inspect")]
pub fn serve_from_runtime<A, H, F>(runtime: AppRuntime<A, H>, action: F) -> Result<(), String>
where
    A: Application,
    H: RuntimeHost,
    F: Fn(&mut AppRuntime<A, H>, ScopeId, usize, &str) -> Result<(), String> + 'static,
{
    enabled::serve(runtime, action)
}

/// Keeps feature-independent examples source-compatible when inspection is disabled.
#[cfg(not(feature = "inspect"))]
pub fn serve_from_runtime<A, H, F>(_runtime: AppRuntime<A, H>, _action: F) -> Result<(), String>
where
    A: Application,
    H: RuntimeHost,
    F: Fn(&mut AppRuntime<A, H>, ScopeId, usize, &str) -> Result<(), String> + 'static,
{
    Err("KPUI inspection is disabled in this build".to_owned())
}

#[cfg(feature = "inspect")]
mod enabled {
    use super::{Application, RuntimeHost};
    use crate::runtime::AppRuntime;
    use kpui_diagnostics::DiagnosticReport;
    use kpui_diagnostics::semantic_dump::{
        SemanticFlags, SemanticNode, SemanticRole, SemanticSnapshot,
    };
    use kpui_inspect::{
        ActionOutcome, InspectDiscovery, InspectError, InspectServer, InspectState, PerfSnapshot,
        SessionToken,
    };
    use kpui_kernel::{Slot, SlotKind};
    use kpui_types::{NodeId, Rect, Revision, ScopeId};
    use std::io::{BufRead, Write};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    enum HostMessage {
        Action {
            node_id: u64,
            command: String,
            reply: SyncSender<Result<ActionOutcome, InspectError>>,
        },
        Stdin(String),
        StdinClosed,
    }

    /// Keeps the live runtime on its creating thread and services actions through a reply channel.
    pub(super) fn serve<A, H, F>(runtime: AppRuntime<A, H>, action: F) -> Result<(), String>
    where
        A: Application,
        H: RuntimeHost,
        F: Fn(&mut AppRuntime<A, H>, ScopeId, usize, &str) -> Result<(), String> + 'static,
    {
        let (sender, receiver) = mpsc::channel();
        let initial = make_snapshot(&runtime, Revision::INITIAL);
        let state = Arc::new(Mutex::new(InspectState::new(
            initial.0,
            DiagnosticReport::new(),
            initial.1,
        )));
        let handler = action_handler(sender.clone());
        let token = SessionToken::generate();
        let mut server =
            InspectServer::bind_loopback(token.clone(), Arc::clone(&state), Some(handler))
                .map_err(|error| error.to_string())?;
        write_discovery(server.addr(), token)?;
        spawn_stdin_reader(sender.clone())?;
        drop(sender);
        let exit_after = inspect_exit_deadline();
        event_loop(runtime, action, state, receiver, &mut server, exit_after);
        server.shutdown();
        Ok(())
    }

    fn action_handler(sender: Sender<HostMessage>) -> Arc<kpui_inspect::InspectActionHandler> {
        Arc::new(move |node_id, command| {
            let (reply, result) = mpsc::sync_channel(1);
            sender
                .send(HostMessage::Action {
                    node_id,
                    command: command.to_owned(),
                    reply,
                })
                .map_err(|_| InspectError::Io("runtime action loop has stopped".to_owned()))?;
            result
                .recv_timeout(Duration::from_secs(5))
                .map_err(|error| match error {
                    RecvTimeoutError::Timeout => InspectError::Timeout,
                    RecvTimeoutError::Disconnected => {
                        InspectError::Io("runtime action reply was disconnected".to_owned())
                    }
                })?
        })
    }

    fn event_loop<A, H, F>(
        mut runtime: AppRuntime<A, H>,
        action: F,
        state: Arc<Mutex<InspectState>>,
        receiver: Receiver<HostMessage>,
        server: &mut InspectServer,
        exit_after: Option<Instant>,
    ) where
        A: Application,
        H: RuntimeHost,
        F: Fn(&mut AppRuntime<A, H>, ScopeId, usize, &str) -> Result<(), String>,
    {
        loop {
            let message = match exit_after {
                Some(deadline) => match receiver
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                {
                    Ok(message) => message,
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
                },
                None => match receiver.recv() {
                    Ok(message) => message,
                    Err(_) => break,
                },
            };
            match message {
                HostMessage::Action {
                    node_id,
                    command,
                    reply,
                } => {
                    let result = perform_action(&mut runtime, &action, &state, node_id, &command);
                    let _ = reply.send(result);
                }
                HostMessage::Stdin(line) if is_shutdown_line(&line) => break,
                HostMessage::Stdin(_) => {}
                HostMessage::StdinClosed => break,
            }
        }
        server.shutdown();
    }

    fn inspect_exit_deadline() -> Option<Instant> {
        let mut arguments = std::env::args().skip(1);
        while let Some(argument) = arguments.next() {
            let seconds = if argument == "--inspect-exit-after" {
                arguments.next()?.parse::<u64>().ok()?
            } else if let Some(value) = argument.strip_prefix("--inspect-exit-after=") {
                value.parse::<u64>().ok()?
            } else {
                continue;
            };
            return Instant::now().checked_add(Duration::from_secs(seconds));
        }
        None
    }

    fn perform_action<A, H, F>(
        runtime: &mut AppRuntime<A, H>,
        action: &F,
        state: &Mutex<InspectState>,
        raw_id: u64,
        command: &str,
    ) -> Result<ActionOutcome, InspectError>
    where
        A: Application,
        H: RuntimeHost,
        F: Fn(&mut AppRuntime<A, H>, ScopeId, usize, &str) -> Result<(), String>,
    {
        let node_id = NodeId::from_raw(raw_id);
        let (scope, slot) =
            locate_node(runtime, node_id).ok_or(InspectError::UnknownNode(raw_id))?;
        action(runtime, scope, slot, command).map_err(InspectError::Unsupported)?;
        let current = state
            .lock()
            .map_err(|_| InspectError::Io("inspect state mutex was poisoned".to_owned()))?
            .revision();
        let (snapshot, perf) = make_snapshot(runtime, Revision(current.saturating_add(1)));
        let revision = snapshot.revision().get();
        let mut state = state
            .lock()
            .map_err(|_| InspectError::Io("inspect state mutex was poisoned".to_owned()))?;
        state.push_snapshot(snapshot);
        state.set_perf(perf);
        Ok(ActionOutcome::accepted("action dispatched").with_revision(revision))
    }

    fn write_discovery(addr: std::net::SocketAddr, token: SessionToken) -> Result<(), String> {
        let discovery = InspectDiscovery { addr, token };
        let stdout = std::io::stdout();
        let mut output = stdout.lock();
        writeln!(output, "{}", discovery.to_json_line()).map_err(|error| error.to_string())?;
        output.flush().map_err(|error| error.to_string())
    }

    fn spawn_stdin_reader(sender: Sender<HostMessage>) -> Result<(), String> {
        std::thread::Builder::new()
            .name("kpui-inspect-stdin".to_owned())
            .spawn(move || {
                for line in std::io::stdin().lock().lines() {
                    match line {
                        Ok(line) => {
                            if sender.send(HostMessage::Stdin(line)).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let _ = sender.send(HostMessage::StdinClosed);
            })
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    fn is_shutdown_line(line: &str) -> bool {
        let command = line.trim();
        command == "quit" || command == "shutdown" || kpui_inspect::is_shutdown_command(command)
    }

    fn make_snapshot<A, H>(
        runtime: &AppRuntime<A, H>,
        revision: Revision,
    ) -> (SemanticSnapshot, PerfSnapshot)
    where
        A: Application,
        H: RuntimeHost,
    {
        let started = Instant::now();
        let scale = runtime.host().scale_factor().value() as f32;
        let projection = SnapshotProjection { runtime, scale };
        let mut nodes = Vec::with_capacity(runtime.frame_metrics().slots);
        let mut quad_index = 0_usize;
        for scope in runtime.kernel().committed_scopes() {
            let Some(slots) = runtime.kernel().committed_scope_slots(scope) else {
                continue;
            };
            for (slot_index, slot) in slots.iter().enumerate() {
                let Some(node_id) = runtime.kernel().committed_scope_node_id(scope, slot_index)
                else {
                    continue;
                };
                projection.append(scope, slot_index, slot, node_id, quad_index, &mut nodes);
                quad_index = quad_index.saturating_add(1);
            }
        }
        let metrics = runtime.frame_metrics();
        let perf = PerfSnapshot::new(
            metrics.slots,
            metrics.scopes,
            metrics.frame_index,
            u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
            runtime.frame_plan().quads().len(),
            scale,
        );
        (SemanticSnapshot::new(revision, nodes), perf)
    }

    struct SnapshotProjection<'a, A: Application, H: RuntimeHost> {
        runtime: &'a AppRuntime<A, H>,
        scale: f32,
    }

    impl<A, H> SnapshotProjection<'_, A, H>
    where
        A: Application,
        H: RuntimeHost,
    {
        fn append(
            &self,
            scope: ScopeId,
            slot_index: usize,
            slot: &Slot,
            node_id: NodeId,
            quad_index: usize,
            nodes: &mut Vec<SemanticNode>,
        ) {
            let runtime = self.runtime;
            let parent = runtime
                .kernel()
                .node(node_id)
                .map_or(NodeId::INVALID, |meta| meta.parent());
            let text = runtime
                .kernel()
                .committed_text(scope, slot)
                .map(str::to_owned);
            let is_secret_demo = text.as_deref() == Some("secret_demo_token");
            let role = semantic_role(slot, is_secret_demo);
            let bounds = runtime
                .frame_plan()
                .quads()
                .get(quad_index)
                .map_or([0.0; 4], |quad| quad.bounds);
            let rect = Rect::from_xywh(
                bounds[0] / self.scale,
                bounds[1] / self.scale,
                bounds[2] / self.scale,
                bounds[3] / self.scale,
            );
            let path = if is_secret_demo {
                "root/secret_demo_token".to_owned()
            } else {
                format!("root/scope_{}/key_{:016x}", scope.index(), slot.key.0)
            };
            let mut node = SemanticNode::new(node_id, parent, slot_index as u32, role, path, rect);
            if let Some(value) = text {
                node = node.with_text(value.clone());
                if slot.binding != Slot::NONE_INDEX {
                    node = node.with_label(value);
                }
            }
            if is_secret_demo {
                node = node.with_flags(SemanticFlags::SENSITIVE);
            }
            nodes.push(node.enabled(true));
        }
    }

    fn semantic_role(slot: &Slot, is_secret_demo: bool) -> SemanticRole {
        if is_secret_demo {
            SemanticRole::Password
        } else if slot.binding != Slot::NONE_INDEX {
            SemanticRole::Button
        } else if SlotKind::from_raw(slot.kind) == Some(SlotKind::Text) {
            SemanticRole::Text
        } else {
            SemanticRole::Region
        }
    }

    fn locate_node<A, H>(runtime: &AppRuntime<A, H>, wanted: NodeId) -> Option<(ScopeId, usize)>
    where
        A: Application,
        H: RuntimeHost,
    {
        for scope in runtime.kernel().committed_scopes() {
            let Some(slots) = runtime.kernel().committed_scope_slots(scope) else {
                continue;
            };
            for slot_index in 0..slots.len() {
                if runtime.kernel().committed_scope_node_id(scope, slot_index) == Some(wanted) {
                    return Some((scope, slot_index));
                }
            }
        }
        None
    }
}
