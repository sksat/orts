//! Host-side state for the wasmtime `Store` and implementation of
//! the WIT `host-env` and `tick-io` import interfaces.
//!
//! Each satellite's `WasmController` spawns a dedicated worker thread
//! that owns the `Store<HostState>` and runs the guest's `run()` loop.
//! The worker thread and the outer controller communicate via blocking
//! mpsc channels:
//!
//! - **Inputs** (`update()` → guest's `wait_tick`): outer thread sends
//!   `TickInput`, guest's `wait_tick` blocks on `input_rx.recv()`.
//! - **Outputs** (guest's `send_command` → `update()` return): guest
//!   captures `Command` in `pending_cmd`; on the next `wait_tick` the
//!   pending command is forwarded through `output_tx` and the outer
//!   `update()` receives it.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use super::limits::{
    GuestLimiter, GuestLimits, LogAdmit, LogBudget, OutboxBudget, TurnClock, bounded_log_record,
    outbound_bytes,
};
use super::stream_state::{
    DEFAULT_STREAM_CAPACITY, ReadOutcome, StreamDelivery, Streams, WriteOutcome,
};
use super::sync_bindings::orts::plugin::host_env;
use super::sync_bindings::orts::plugin::msg_io;
use super::sync_bindings::orts::plugin::stream_io;
use super::sync_bindings::orts::plugin::tick_io;
use super::sync_bindings::orts::plugin::types as wit;

// The `types` interface has no host functions, but the bindgen-generated
// `add_to_linker` requires a blanket `types::Host` impl for the host state.
impl wit::Host for HostState {}

/// One tick's worth of host → guest input.
///
/// Carries the physical [`wit::TickInput`] snapshot **and** the frozen
/// inbox of msg-io messages the host has decided to deliver this tick.
/// Freezing happens at the tick boundary (when the outer `update()`
/// sends this packet), which keeps `recv-batch` deterministic regardless
/// of when the guest drains it.
pub(super) struct TickPacket {
    pub input: wit::TickInput,
    pub inbox: Vec<wit::Message>,
    /// stream-io inbound byte deliveries (and close signals) frozen into
    /// this tick. Applied before the guest runs, like `inbox`.
    pub stream_inbound: Vec<StreamDelivery>,
}

/// Guest response delivered to the outer `update()` via `output_tx`.
///
/// Sent by the worker thread at the start of each `wait_tick` call
/// (except the very first one, which primes the guest with an initial
/// input without producing a response).
pub(super) enum GuestResponse {
    /// The outcome of one tick: the actuator command (possibly `None`
    /// if the guest didn't call `send_command`) plus every message the
    /// guest emitted via `send-message` during the tick (append
    /// semantics — a `Vec`, possibly empty).
    Tick {
        command: Option<wit::Command>,
        outgoing: Vec<wit::Outbound>,
        /// Bytes the guest wrote to each named stream this tick, flushed
        /// to the outer controller for pickup by the host bridge.
        stream_outbound: Vec<(String, Vec<u8>)>,
        /// Host-authoritative fault latched up to this tick: a stream-io
        /// overrun / wiring inconsistency, or a msg-io flood past
        /// [`super::limits::MAX_MESSAGES`] / `MAX_MESSAGE_BYTES`. `Some(_)`
        /// tells `update()` to halt the simulation with a `PluginError`,
        /// independent of whether the guest observed an error of its own.
        host_fault: Option<String>,
    },
    /// The guest's `run()` function returned or errored. No more
    /// responses will be produced.
    Done(Result<(), String>),
}

/// Per-satellite host state stored inside each `wasmtime::Store`.
///
/// Holds the WASI context (required by Rust std-based guests), the
/// geomagnetic field model, and the channels used to communicate with
/// the outer `WasmController`.
pub struct HostState {
    /// Human-readable satellite / controller label for log messages.
    pub label: String,
    /// Magnetic field model used by the `magnetic-field-eci` host import.
    ///
    /// Chosen from the central body: `TiltedDipole::earth()` on Earth, and
    /// [`tobari::magnetic::NoField`] where this crate has no model
    /// ([`crate::magnetic::field_is_modelled`]). A guest asking for the field
    /// around Mars gets zero rather than Earth's field measured somewhere
    /// else.
    field: std::sync::Arc<dyn tobari::magnetic::MagneticFieldModel>,
    /// WASI context.
    wasi: wasmtime_wasi::WasiCtx,
    /// Resource table for WASI resources.
    table: wasmtime_wasi::ResourceTable,

    /// Receiver for tick packets (physical input + frozen inbox) from
    /// the outer `update()` call.
    input_rx: mpsc::Receiver<TickPacket>,
    /// Sender for guest responses (tick result / done signal).
    output_tx: mpsc::SyncSender<GuestResponse>,
    /// Command captured from the most recent `send_command` call,
    /// forwarded to the outer thread on the next `wait_tick`.
    pending_cmd: Option<wit::Command>,
    /// Frozen msg-io inbox for the current tick. On each `wait_tick`
    /// the incoming [`TickPacket`]'s deliveries are appended; drained by
    /// `recv-batch`. Messages left undrained carry over to the next tick
    /// (appended before the new deliveries) — backpressure per the
    /// msg-io contract.
    inbox: VecDeque<wit::Message>,
    /// Messages the guest emitted via `send-message` during the current
    /// tick (append). Forwarded to the outer thread on the next
    /// `wait_tick` and then cleared.
    outbox: Vec<wit::Outbound>,
    /// stream-io byte streams (declared at construction). Frozen inbound
    /// is applied each `wait_tick`; guest `read`/`write` operate here;
    /// outbound is drained into the next `GuestResponse`.
    streams: Streams,
    /// `true` until the first `wait_tick` call. The very first call
    /// must NOT send a response (there's nothing to report yet), it
    /// just blocks waiting for the first input.
    is_first_wait: bool,
    /// Set once the guest's `run` has started. `wait_tick` before then
    /// (from instantiation or `metadata`) has no tick to wait for; blocking
    /// there would hold the controller's constructor forever, since no
    /// `update()` comes before `new` returns.
    in_run: bool,
    /// Set once `wait_tick` saw the outer controller gone. Later calls
    /// return `None` at once, without sending a response nobody reads.
    shut_down: bool,
    /// A protocol violation the guest committed outside a tick, reported by
    /// the worker when the call it happened in returns.
    protocol_fault: Option<String>,
    /// Age of the turn the guest is in, read by the epoch-deadline callback.
    pub(super) turn: TurnClock,
    /// Memory / table / instance limits, installed as the store's limiter.
    pub(super) limiter: GuestLimiter,
    /// msg-io sends of the current turn, against the per-turn limits.
    outbox_budget: OutboxBudget,
    /// A fault from the turn before the first tick (the start of `run`),
    /// reported with the first tick's response.
    early_fault: Option<String>,
    /// `host-env.log` records of the current turn, against the per-turn limit.
    log_budget: LogBudget,

    /// Current mode name reported by the guest's `current_mode` export.
    /// Stored in an `Arc<Mutex>` so the outer `WasmController` can read
    /// it without owning the `Store`. Updated by the worker thread.
    #[allow(dead_code)] // TODO: wire up current-mode polling
    current_mode: Arc<Mutex<Option<String>>>,
}

impl HostState {
    pub(super) fn new(
        label: impl Into<String>,
        input_rx: mpsc::Receiver<TickPacket>,
        output_tx: mpsc::SyncSender<GuestResponse>,
        current_mode: Arc<Mutex<Option<String>>>,
        stream_names: Vec<String>,
        body: arika::body::KnownBody,
        limits: GuestLimits,
    ) -> Self {
        Self {
            label: label.into(),
            field: crate::magnetic::field_for_body(body),
            wasi: wasmtime_wasi::WasiCtxBuilder::new().build(),
            table: {
                let mut table = wasmtime_wasi::ResourceTable::new();
                table.set_max_capacity(limits.resources);
                table
            },
            input_rx,
            output_tx,
            pending_cmd: None,
            inbox: VecDeque::new(),
            outbox: Vec::new(),
            streams: Streams::new(stream_names, DEFAULT_STREAM_CAPACITY),
            is_first_wait: true,
            in_run: false,
            shut_down: false,
            protocol_fault: None,
            turn: TurnClock::new(limits.turn_deadline),
            limiter: GuestLimiter::new(limits),
            outbox_budget: OutboxBudget::default(),
            early_fault: None,
            log_budget: LogBudget::default(),
            current_mode,
        }
    }

    /// End a turn outside `run` (instantiation, `metadata`): the protocol or
    /// msg-io fault the guest committed in it, and a fresh message count.
    ///
    /// Messages sent in such a turn are dropped. Nothing can take them before
    /// the first tick, and a guest built with the SDK runs its `init` again at
    /// the start of `run`, so what `init` sends there would arrive twice.
    pub(super) fn take_turn_fault(&mut self) -> Option<String> {
        self.outbox.clear();
        self.log_budget.reset();
        let outbox = self.outbox_budget.take_fault();
        self.protocol_fault.take().or(outbox)
    }

    /// The guest's `run` is about to start; `wait_tick` may block from now on.
    pub(super) fn begin_run(&mut self) {
        self.in_run = true;
    }
}

impl wasmtime_wasi::WasiView for HostState {
    fn ctx(&mut self) -> wasmtime_wasi::WasiCtxView<'_> {
        wasmtime_wasi::WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl wasmtime::component::HasData for HostState {
    type Data<'a> = &'a mut HostState;
}

// host-env interface

impl host_env::Host for HostState {
    fn log(&mut self, level: host_env::LogLevel, message: String) {
        // Bounded per turn and per record, so a guest cannot flood the host's
        // log (or the disk it goes to) inside a turn the epoch can reach.
        match self.log_budget.admit() {
            LogAdmit::Write => {}
            LogAdmit::DropAndNote => {
                log::warn!(
                    "[wasm:{}] more than {} log records in one tick; the rest of this \
                     tick's are dropped",
                    self.label,
                    super::limits::MAX_LOG_RECORDS
                );
                return;
            }
            LogAdmit::Drop => return,
        }
        let message = bounded_log_record(&message);
        match level {
            host_env::LogLevel::Trace => log::trace!("[wasm:{}] {}", self.label, message),
            host_env::LogLevel::Debug => log::debug!("[wasm:{}] {}", self.label, message),
            host_env::LogLevel::Info => log::info!("[wasm:{}] {}", self.label, message),
            host_env::LogLevel::Warn => log::warn!("[wasm:{}] {}", self.label, message),
            host_env::LogLevel::Error => log::error!("[wasm:{}] {}", self.label, message),
        }
    }

    fn magnetic_field_eci(&mut self, position_eci_km: wit::Vec3, epoch: wit::Epoch) -> wit::Vec3 {
        let pos = arika::frame::Vec3::<arika::frame::SimpleEci>::new(
            position_eci_km.x,
            position_eci_km.y,
            position_eci_km.z,
        );
        let epoch = arika::epoch::Epoch::from_jd(epoch.julian_date);
        let b = crate::magnetic::field_eci(self.field.as_ref(), &pos, &epoch);
        wit::Vec3 {
            x: b.x(),
            y: b.y(),
            z: b.z(),
        }
    }
}

// tick-io interface

impl tick_io::Host for HostState {
    /// Called by the guest at the start of each control loop iteration.
    ///
    /// Blocks the worker thread on `input_rx.recv()` until the outer
    /// `update()` sends the next `TickInput`. On subsequent calls (not
    /// the first), forwards the pending command from the previous tick
    /// through `output_tx` before blocking.
    ///
    /// Returns `None` if the outer `WasmController` has been dropped,
    /// signaling the guest to exit its main loop cleanly.
    fn wait_tick(&mut self) -> Option<wit::TickInput> {
        if !self.in_run {
            // No tick comes before the constructor returns, so a block here
            // would never end. `None` hands control back; the worker then
            // fails the call.
            self.protocol_fault
                .get_or_insert_with(|| "the guest called wait-tick before run".to_string());
            return None;
        }
        if self.shut_down {
            return None;
        }
        // The guest hands control back: its turn ends, and so does the count
        // of the messages and log records it sent in it.
        let turn_fault = self.outbox_budget.take_fault();
        self.log_budget.reset();
        if !self.is_first_wait {
            let command = self.pending_cmd.take();
            let outgoing = std::mem::take(&mut self.outbox);
            let stream_outbound = self.streams.drain_outbound();
            let host_fault = self
                .streams
                .fault()
                .map(str::to_string)
                .or(self.early_fault.take())
                .or(turn_fault);
            // If the outer side has dropped the receiver (Controller
            // was dropped), this send fails — that's fine, we'll
            // return None below and the guest will exit cleanly.
            let _ = self.output_tx.send(GuestResponse::Tick {
                command,
                outgoing,
                stream_outbound,
                host_fault,
            });
        } else {
            // No response goes out before the first tick; the start of
            // `run`'s fault waits for the first one.
            self.is_first_wait = false;
            self.early_fault = turn_fault;
        }

        // `recv()` returns Err only when the sender half (input_tx in
        // the outer WasmController) has been dropped. We translate this
        // into `None` so the guest can exit its main loop without the
        // host function panicking.
        match self.input_rx.recv() {
            Ok(packet) => {
                // Freeze this tick's inbox: append the newly delivered
                // messages after any left undrained from the previous tick
                // (carry-over / backpressure per the msg-io contract).
                self.inbox.extend(packet.inbox);
                // Freeze this tick's stream-io byte deliveries the same way.
                for d in packet.stream_inbound {
                    // Skip `deliver` only for a *pure close* event (closed +
                    // no bytes) so a duplicate / teardown close stays
                    // idempotent. Any other delivery — including an empty
                    // non-close chunk — still goes through `deliver` to
                    // validate the stream name/state (latching a host fault
                    // on a wiring bug: undeclared / already-closed stream).
                    if !(d.closed && d.bytes.is_empty()) {
                        self.streams.deliver(&d.name, &d.bytes);
                    }
                    if d.closed {
                        self.streams.close(&d.name);
                    }
                }
                // Control goes back to the guest: its turn starts now, not
                // when it started waiting.
                self.turn.start();
                Some(packet.input)
            }
            Err(_) => {
                self.shut_down = true;
                None
            }
        }
    }

    fn send_command(&mut self, cmd: wit::Command) {
        // Last-write-wins semantics: if the guest calls send_command
        // multiple times in one tick, the last value is kept.
        self.pending_cmd = Some(cmd);
    }
}

// ─── msg-io interface ───────────────────────────────────────────

impl msg_io::Host for HostState {
    /// Drain up to `max` messages from this tick's frozen inbox, in
    /// host-assigned order. Returns an empty list once the inbox is
    /// exhausted for the tick.
    fn recv_batch(&mut self, max: u32) -> Vec<wit::Message> {
        let n = (max as usize).min(self.inbox.len());
        self.inbox.drain(..n).collect()
    }

    /// Capture an outbound message (append). Forwarded to the outer
    /// `update()` on the next `wait_tick`; `src` is stamped by the host there.
    fn send_message(&mut self, msg: wit::Outbound) {
        // Past the per-turn limits the message is dropped and the tick fails;
        // keeping it would let a guest fill host memory, which no
        // linear-memory limit covers.
        if self.outbox_budget.admit(outbound_bytes!(wit, &msg)) {
            self.outbox.push(msg);
        }
    }
}

// ─── stream-io interface ────────────────────────────────────────

impl stream_io::Host for HostState {
    /// Drain up to `max` bytes from a named stream's frozen inbound
    /// buffer. `Err(overrun)` here is the guest-visible signal; the host
    /// also halts the simulation via the latched fault.
    fn read(&mut self, name: String, max: u32) -> Result<wit::StreamRead, wit::StreamError> {
        match self.streams.read(&name, max as usize) {
            ReadOutcome::Data(bytes) => Ok(wit::StreamRead::Data(bytes)),
            ReadOutcome::NoData => Ok(wit::StreamRead::NoData),
            ReadOutcome::Closed => Ok(wit::StreamRead::Closed),
            ReadOutcome::Overrun => Err(wit::StreamError::Overrun),
            ReadOutcome::Unknown => Err(wit::StreamError::UnknownStream),
        }
    }

    /// Append bytes to a named stream's outbound buffer (flushed at the
    /// next tick boundary).
    fn write(&mut self, name: String, bytes: Vec<u8>) -> Result<(), wit::StreamError> {
        match self.streams.write(&name, &bytes) {
            WriteOutcome::Ok => Ok(()),
            WriteOutcome::Overrun => Err(wit::StreamError::Overrun),
            WriteOutcome::Closed => Err(wit::StreamError::Closed),
            WriteOutcome::Unknown => Err(wit::StreamError::UnknownStream),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::host_env::Host as _;
    use super::msg_io::Host as _;
    use super::tick_io::Host as _;
    use super::*;

    fn make_state() -> HostState {
        make_state_for(arika::body::KnownBody::Earth)
    }

    fn make_state_for(body: arika::body::KnownBody) -> HostState {
        let (_, input_rx) = mpsc::channel();
        let (output_tx, _) = mpsc::sync_channel(1);
        let current_mode = Arc::new(Mutex::new(None));
        let mut state = HostState::new(
            "test",
            input_rx,
            output_tx,
            current_mode,
            Vec::new(),
            body,
            GuestLimits::default(),
        );
        state.begin_run();
        state
    }

    /// `seq` is encoded into `kind` so tests can assert delivery order /
    /// carry-over by message identity.
    fn test_message(seq: u64) -> wit::Message {
        wit::Message {
            src: wit::NodeId::Ground,
            dst: wit::NodeId::Satellite(0),
            kind: format!("test.cmd.{seq}"),
            payload: wit::Payload::KeyValue(vec![]),
        }
    }

    fn dummy_tick_input() -> wit::TickInput {
        wit::TickInput {
            t: 0.0,
            spacecraft: wit::SpacecraftState {
                orbit: wit::OrbitalState {
                    position: wit::PositionEciKm {
                        x: 7000.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    velocity: wit::VelocityEciKms {
                        x: 0.0,
                        y: 7.5,
                        z: 0.0,
                    },
                },
                attitude: wit::AttitudeState {
                    orientation: wit::Quat {
                        w: 1.0,
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    angular_velocity: wit::Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                    },
                },
                mass: 50.0,
            },
            epoch: None,
            sensors: wit::Sensors {
                magnetometers: vec![],
                gyroscopes: vec![],
                star_trackers: vec![],
                sun_sensors: vec![],
            },
            actuators: wit::ActuatorTelemetry { rw: None },
            discrete_inputs: vec![],
        }
    }

    #[test]
    fn wait_tick_carries_over_undrained_inbox() {
        let (input_tx, input_rx) = mpsc::channel::<TickPacket>();
        let (output_tx, _output_rx) = mpsc::sync_channel::<GuestResponse>(4);
        let current_mode = Arc::new(Mutex::new(None));
        let mut state = HostState::new(
            "test",
            input_rx,
            output_tx,
            current_mode,
            Vec::new(),
            arika::body::KnownBody::Earth,
            GuestLimits::default(),
        );
        state.begin_run();

        // Tick 0 delivers two messages; the guest drains only one.
        input_tx
            .send(TickPacket {
                input: dummy_tick_input(),
                inbox: vec![test_message(0), test_message(1)],
                stream_inbound: vec![],
            })
            .unwrap();
        state.wait_tick();
        assert_eq!(state.recv_batch(1).len(), 1); // test.cmd.0 drained

        // Tick 1 delivers one more; the undrained test.cmd.1 must carry over,
        // with the newly frozen delivery appended after it.
        input_tx
            .send(TickPacket {
                input: dummy_tick_input(),
                inbox: vec![test_message(2)],
                stream_inbound: vec![],
            })
            .unwrap();
        state.wait_tick();

        let kinds: Vec<String> = state
            .recv_batch(10)
            .iter()
            .map(|m| m.kind.clone())
            .collect();
        assert_eq!(kinds, vec!["test.cmd.1", "test.cmd.2"]); // leftover first, then newly delivered
    }

    #[test]
    fn recv_batch_drains_frozen_inbox_in_order() {
        let mut state = make_state();
        for seq in 0..5u64 {
            state.inbox.push_back(test_message(seq));
        }
        // First batch: 2 of 5, in order.
        let b1 = state.recv_batch(2);
        assert_eq!(b1.len(), 2);
        assert_eq!(b1[0].kind, "test.cmd.0");
        assert_eq!(b1[1].kind, "test.cmd.1");
        // max larger than remaining → take the rest.
        let b2 = state.recv_batch(10);
        assert_eq!(b2.len(), 3);
        assert_eq!(b2[0].kind, "test.cmd.2");
        // Exhausted.
        assert!(state.recv_batch(1).is_empty());
    }

    #[test]
    fn recv_batch_zero_takes_nothing() {
        let mut state = make_state();
        state.inbox.push_back(test_message(0));
        assert!(state.recv_batch(0).is_empty());
        assert_eq!(state.inbox.len(), 1);
    }

    #[test]
    fn send_message_appends_to_outbox() {
        let mut state = make_state();
        assert!(state.outbox.is_empty());
        state.send_message(wit::Outbound {
            dst: wit::NodeId::Ground,
            kind: "test.tlm.v1".to_string(),
            payload: wit::Payload::Json("{}".to_string()),
        });
        state.send_message(wit::Outbound {
            dst: wit::NodeId::Ground,
            kind: "test.tlm.v2".to_string(),
            payload: wit::Payload::Binary(vec![1]),
        });
        // Append (not last-write-wins).
        assert_eq!(state.outbox.len(), 2);
        assert_eq!(state.outbox[0].kind, "test.tlm.v1");
        assert_eq!(state.outbox[1].kind, "test.tlm.v2");
    }

    /// `wait_tick` before `run` returns at once and records the violation:
    /// blocking there would never end, since no tick is sent before the
    /// controller's constructor returns.
    #[test]
    fn wait_tick_before_run_returns_at_once() {
        let (_input_tx, input_rx) = mpsc::channel::<TickPacket>();
        let (output_tx, _output_rx) = mpsc::sync_channel::<GuestResponse>(1);
        let mut state = HostState::new(
            "test",
            input_rx,
            output_tx,
            Arc::new(Mutex::new(None)),
            Vec::new(),
            arika::body::KnownBody::Earth,
            GuestLimits::default(),
        );
        assert!(state.wait_tick().is_none(), "no tick outside run");
        assert_eq!(
            state.protocol_fault.as_deref(),
            Some("the guest called wait-tick before run")
        );
    }

    /// A guest sending past the per-turn message limit has the rest of its
    /// messages dropped, and the tick carries the fault.
    #[test]
    fn a_message_flood_is_dropped_and_faults_the_tick() {
        let (input_tx, input_rx) = mpsc::channel::<TickPacket>();
        let (output_tx, output_rx) = mpsc::sync_channel::<GuestResponse>(4);
        let mut state = HostState::new(
            "test",
            input_rx,
            output_tx,
            Arc::new(Mutex::new(None)),
            Vec::new(),
            arika::body::KnownBody::Earth,
            GuestLimits::default(),
        );
        state.begin_run();
        for _ in 0..2 {
            input_tx
                .send(TickPacket {
                    input: dummy_tick_input(),
                    inbox: vec![],
                    stream_inbound: vec![],
                })
                .unwrap();
        }
        state.wait_tick();
        for _ in 0..super::super::limits::MAX_MESSAGES + 10 {
            state.send_message(wit::Outbound {
                dst: wit::NodeId::Ground,
                kind: "test.tlm.v1".to_string(),
                payload: wit::Payload::Binary(vec![0; 8]),
            });
        }
        assert_eq!(state.outbox.len(), super::super::limits::MAX_MESSAGES);
        state.wait_tick();
        match output_rx.try_recv() {
            Ok(GuestResponse::Tick {
                outgoing,
                host_fault,
                ..
            }) => {
                assert_eq!(outgoing.len(), super::super::limits::MAX_MESSAGES);
                let fault = host_fault.expect("the flood faults the tick");
                assert!(fault.contains("msg-io"), "{fault}");
            }
            _ => panic!("the tick's response was sent"),
        }
        // The next turn starts with a fresh count.
        state.send_message(wit::Outbound {
            dst: wit::NodeId::Ground,
            kind: "test.tlm.v1".to_string(),
            payload: wit::Payload::Json("{}".to_string()),
        });
        assert_eq!(state.outbox.len(), 1);
    }

    /// A message of many empty key-value fields counts for the fields'
    /// storage: enough of them in one turn pass the byte limit and fault the
    /// tick, where counting only names and text let them through.
    #[test]
    fn empty_key_value_fields_count_against_the_turn() {
        let mut state = make_state();
        let field = wit::NamedValue {
            name: String::new(),
            value: wit::Value::Boolean(true),
        };
        let per_message = 10_000;
        let messages = super::super::limits::MAX_MESSAGE_BYTES
            / (per_message * std::mem::size_of_val(&field))
            + 1;
        for _ in 0..messages {
            state.send_message(wit::Outbound {
                dst: wit::NodeId::Ground,
                kind: String::new(),
                payload: wit::Payload::KeyValue(vec![field.clone(); per_message]),
            });
        }
        assert!(
            state.outbox.len() < messages,
            "the last message is past the byte limit and dropped"
        );
    }

    /// Messages sent before `run` (in `metadata`) are dropped with that turn,
    /// so they do not add to what the first tick's response carries.
    #[test]
    fn messages_sent_before_run_are_dropped() {
        let mut state = make_state_for(arika::body::KnownBody::Earth);
        state.in_run = false;
        state.send_message(wit::Outbound {
            dst: wit::NodeId::Ground,
            kind: "t".to_string(),
            payload: wit::Payload::Json(String::new()),
        });
        assert_eq!(state.outbox.len(), 1);
        assert_eq!(state.take_turn_fault(), None);
        assert!(
            state.outbox.is_empty(),
            "the metadata turn's message is gone"
        );
    }

    /// Messages sent before the first tick are a turn of their own: they do
    /// not share a count with the first tick, and a flood there is reported
    /// with the first tick's response.
    #[test]
    fn the_turn_before_the_first_tick_has_its_own_message_count() {
        let (input_tx, input_rx) = mpsc::channel::<TickPacket>();
        let (output_tx, output_rx) = mpsc::sync_channel::<GuestResponse>(4);
        let mut state = HostState::new(
            "test",
            input_rx,
            output_tx,
            Arc::new(Mutex::new(None)),
            Vec::new(),
            arika::body::KnownBody::Earth,
            GuestLimits::default(),
        );
        state.begin_run();
        let send = |state: &mut HostState, n: usize| {
            for _ in 0..n {
                state.send_message(wit::Outbound {
                    dst: wit::NodeId::Ground,
                    kind: "t".to_string(),
                    payload: wit::Payload::Json(String::new()),
                });
            }
        };
        let limit = super::super::limits::MAX_MESSAGES;
        for _ in 0..2 {
            input_tx
                .send(TickPacket {
                    input: dummy_tick_input(),
                    inbox: vec![],
                    stream_inbound: vec![],
                })
                .unwrap();
        }
        // The start of `run`: most of a turn's worth.
        send(&mut state, limit - 1);
        state.wait_tick();
        // The first tick: most of a turn's worth again, which fits.
        send(&mut state, limit - 1);
        state.wait_tick();
        match output_rx.try_recv() {
            Ok(GuestResponse::Tick { host_fault, .. }) => {
                assert_eq!(host_fault, None, "each turn stayed under the limit")
            }
            _ => panic!("the first tick's response was sent"),
        }

        // A flood before the first tick is reported with the first response.
        let (input_tx, input_rx) = mpsc::channel::<TickPacket>();
        let (output_tx, output_rx) = mpsc::sync_channel::<GuestResponse>(4);
        let mut state = HostState::new(
            "test",
            input_rx,
            output_tx,
            Arc::new(Mutex::new(None)),
            Vec::new(),
            arika::body::KnownBody::Earth,
            GuestLimits::default(),
        );
        state.begin_run();
        for _ in 0..2 {
            input_tx
                .send(TickPacket {
                    input: dummy_tick_input(),
                    inbox: vec![],
                    stream_inbound: vec![],
                })
                .unwrap();
        }
        send(&mut state, limit + 1);
        state.wait_tick();
        state.wait_tick();
        match output_rx.try_recv() {
            Ok(GuestResponse::Tick { host_fault, .. }) => {
                assert!(host_fault.is_some_and(|f| f.contains("msg-io")))
            }
            _ => panic!("the first tick's response was sent"),
        }
    }

    /// The host answers zero where this crate has no field model.
    ///
    /// A guest can call `magnetic-field-eci` whether or not its config
    /// declares a magnetic device, so the host is a third consumer of the
    /// field alongside the magnetometer and the magnetorquer. On a Mars run it
    /// used to read the position as if it were geocentric — 7000 km from Mars
    /// answered with Earth's field 7000 km from Earth.
    #[test]
    fn magnetic_field_is_zero_where_no_model_exists() {
        let pos = wit::Vec3 {
            x: 7000.0,
            y: 0.0,
            z: 0.0,
        };
        let epoch = wit::Epoch {
            julian_date: 2451545.0,
        };
        for body in [
            arika::body::KnownBody::Mars,
            arika::body::KnownBody::Moon,
            arika::body::KnownBody::Sun,
        ] {
            let mut state = make_state_for(body);
            let b = state.magnetic_field_eci(pos, epoch);
            assert_eq!(
                (b.x, b.y, b.z),
                (0.0, 0.0, 0.0),
                "{body:?} has no field model, so the host reports zero"
            );
        }
    }

    #[test]
    fn magnetic_field_returns_finite_nonzero_for_leo() {
        let mut state = make_state();
        let pos = wit::Vec3 {
            x: 7000.0,
            y: 0.0,
            z: 0.0,
        };
        let epoch = wit::Epoch {
            julian_date: 2451545.0,
        };
        let b = state.magnetic_field_eci(pos, epoch);
        assert!(b.x.is_finite());
        assert!(b.y.is_finite());
        assert!(b.z.is_finite());
        let magnitude = (b.x * b.x + b.y * b.y + b.z * b.z).sqrt();
        assert!(
            magnitude > 1e-5 && magnitude < 1e-4,
            "expected LEO-range magnetic field (~20-60 µT), got {magnitude:.3e} T"
        );
    }
}
