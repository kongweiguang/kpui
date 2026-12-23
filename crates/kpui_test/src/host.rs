// @author kongweiguang

//! Public `TestHost` facade over deterministic dispatch, settling, and budgets.

use crate::budget::{Budget, BudgetViolation, FrameMetrics};
use crate::clock::TimerId;
use crate::config::{TestConfig, TestError};
use crate::effects::SettleReport;
use crate::events::{EventLog, TestEvent};
use crate::runtime::{TestApplication, TestRuntime};
use kpui_diagnostics::{Diagnostic, DiagnosticReport};

/// Immutable summary returned after one synthetic event commits a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameReport {
    frame_index: u64,
    metrics: FrameMetrics,
}

impl FrameReport {
    /// Returns the host frame number produced by this dispatch.
    #[must_use]
    pub const fn frame_index(self) -> u64 {
        self.frame_index
    }

    /// Returns counters recorded during the dispatch.
    #[must_use]
    pub const fn metrics(self) -> FrameMetrics {
        self.metrics
    }
}

/// Deterministic application host with an actual kernel and injectable runtime services.
pub struct TestHost<A: TestApplication> {
    config: TestConfig,
    runtime: TestRuntime<A>,
    event_log: EventLog,
}

impl<A: TestApplication> core::fmt::Debug for TestHost<A> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TestHost")
            .field("seed", &self.event_log.seed())
            .field("events", &self.event_log.events().len())
            .field("runtime", &self.runtime)
            .finish()
    }
}

impl<A: TestApplication> TestHost<A> {
    /// Validates configuration, creates a real headless runtime, and publishes its initial frame.
    pub fn new(config: TestConfig, app: A) -> Result<Self, TestError> {
        let runtime = TestRuntime::new(config.clone(), app)?;
        let event_log = EventLog::new(config.seed());
        Ok(Self {
            config,
            runtime,
            event_log,
        })
    }

    /// Injects an event, records its replay sequence, and returns committed-frame counters.
    pub fn dispatch(&mut self, event: TestEvent) -> Result<FrameReport, TestError> {
        self.event_log.record(event.clone());
        let metrics = self.runtime.dispatch_event(&event)?;
        Ok(FrameReport {
            frame_index: self.runtime.frame_index(),
            metrics,
        })
    }

    /// Drains ready FIFO effects under a strict step bound without advancing virtual time.
    pub fn settle(&mut self, max_steps: u32) -> Result<SettleReport, TestError> {
        self.runtime
            .effects_mut()
            .settle(max_steps)
            .map_err(TestError::EffectLoop)
    }

    /// Advances virtual time and dispatches timers through an explicitly recorded replay event.
    pub fn advance_clock_ms(&mut self, millis: u64) -> Result<(), TestError> {
        self.dispatch(TestEvent::ClockAdvanced { millis })?;
        Ok(())
    }

    /// Returns an error report when the runtime has captured lint diagnostics.
    pub fn assert_lints(&self) -> Result<(), DiagnosticReport> {
        let report = self.runtime.diagnostics().clone();
        if report.is_empty() {
            Ok(())
        } else {
            Err(report)
        }
    }

    /// Checks the latest frame against emitted-scope, measured-node, allocation, and stale-ID limits.
    pub fn assert_budget(&self, budget: Budget) -> Result<(), BudgetViolation> {
        let violation = budget.check(self.runtime.last_metrics());
        if violation.is_empty() {
            Ok(())
        } else {
            Err(violation)
        }
    }

    /// Returns the deterministic event log used for seed and replay output.
    #[must_use]
    pub const fn event_log(&self) -> &EventLog {
        &self.event_log
    }

    /// Returns the active shared style table.
    #[must_use]
    pub const fn styles(&self) -> &kpui_style::StyleTable {
        self.runtime.styles()
    }

    /// Returns the active semantic palette.
    #[must_use]
    pub const fn palette(&self) -> &kpui_style::Palette {
        self.runtime.palette()
    }

    /// Returns the latest presentation signal values.
    #[must_use]
    pub fn signals(&self) -> &[(kpui_types::SignalId, f32)] {
        self.runtime.signals()
    }

    /// Returns the live derived snapshot from the incremental frame pipeline.
    #[must_use]
    pub const fn derived_snapshot(&self) -> Option<&kpui::runtime::DerivedFrameSnapshot> {
        self.runtime.derived_snapshot()
    }

    /// Returns the current damage-applied software framebuffer.
    #[must_use]
    pub const fn incremental_framebuffer(&self) -> Option<&kpui_renderer_cpu::RgbaBuffer> {
        self.runtime.incremental_framebuffer()
    }

    /// Returns the host's immutable runtime view.
    #[must_use]
    pub const fn runtime(&self) -> &TestRuntime<A> {
        &self.runtime
    }

    /// Provides mutable access to the runtime for deterministic timer and effect setup.
    pub fn runtime_mut(&mut self) -> &mut TestRuntime<A> {
        &mut self.runtime
    }

    /// Returns the validated host configuration.
    #[must_use]
    pub const fn config(&self) -> &TestConfig {
        &self.config
    }

    /// Records a diagnostic from an application or an explicit test fault injector.
    pub fn record_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.runtime.record_diagnostic(diagnostic);
    }

    /// Schedules a timer and returns its stable id for assertions and cancellation.
    pub fn schedule_after_ms(&mut self, delay_ms: u64) -> Result<TimerId, TestError> {
        self.runtime
            .clock_mut()
            .schedule_after_ms(delay_ms)
            .map_err(|_| TestError::ClockOverflow)
    }
}
