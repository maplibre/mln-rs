//! The host drains replies in publication order. A correlation stays reserved
//! until drain, and each submission has a private serial so that a cancelled
//! command finishing late cannot answer a new use of its correlation.

pub(crate) mod camera;
#[cfg(test)]
pub(crate) mod client;
mod commands;
pub(crate) mod images;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::{Arc, Weak};

use mln_rpc::api::events::{Notice, NoticeOverflow};
use mln_rpc::api::{self, Envelope};
use mln_rpc::{Call, encode_wire, encode_wire_into};
use mln_style::error::ErrorKind;
use mln_wire::Wire;
use parking_lot::Mutex;

use crate::host::callback::Wake;
use crate::host::completion::Generations;
use crate::host::error::Error;
use crate::host::handles::{self, HandleKind, HandleTable};
use crate::host::types::{mln_diagnostic, mln_reply, mln_status, mln_wake};

static MAILBOXES: HandleTable<Mailbox> = HandleTable::new(HandleKind::Mailbox);

#[derive(Default)]
struct Mailbox(Mutex<State>);

#[derive(Default)]
struct State {
    closed: bool,
    wake: Option<Arc<Wake>>,
    next: u64,
    slots: BTreeMap<u64, Slot>,
    ready: Vec<Envelope>,
    telemetry: Telemetry,
    requests: Vec<Undelivered>,
    payload: Vec<u8>,
}

/// Separate budgets keep a log storm from suppressing map events. A full
/// stream drops subsequent records until the next drain. Requests, releases,
/// cancellations and replies never compete with these streams.
const STREAM_BUDGET: usize = 512 * 1024;

#[derive(Default)]
struct Telemetry {
    logs: usize,
    events: usize,
    overflow: Option<(usize, NoticeOverflow)>,
}

impl Telemetry {
    fn admit(&mut self, notice: &Notice, size: usize, position: usize) -> bool {
        let used = match notice {
            Notice::Log(_) => &mut self.logs,
            Notice::RuntimeEvents(_) => &mut self.events,
            Notice::Overflow(lost) => {
                let (_, counts) = self.overflow.get_or_insert_with(|| (position, NoticeOverflow::default()));
                counts.logs = counts.logs.saturating_add(lost.logs);
                counts.events = counts.events.saturating_add(lost.events);
                return false;
            }
            _ => return true,
        };
        *used = used.saturating_add(size_of::<Envelope>()).saturating_add(size);
        if *used <= STREAM_BUDGET {
            return true;
        }
        let (_, counts) = self.overflow.get_or_insert_with(|| (position, NoticeOverflow::default()));
        if let Notice::RuntimeEvents(batch) = notice {
            counts.events = counts.events.saturating_add(batch.events.len() as u64);
        } else {
            counts.logs = counts.logs.saturating_add(1);
        }
        false
    }
}

/// A request stays owned by the mailbox until its batch reaches the host.
/// Dropping it may run engine code, so always do that outside the state lock.
struct Undelivered(u64);

impl Drop for Undelivered {
    fn drop(&mut self) {
        let _ = crate::host::base::dispose(self.0, false);
    }
}

struct Batch {
    messages: Vec<Envelope>,
    payload: Vec<u8>,
    requests: Vec<Undelivered>,
}

/// A registered service must not keep its own delivery channel alive.
#[derive(Clone)]
pub(crate) struct Host(Weak<Mailbox>);

impl Host {
    pub(crate) fn is_open(&self) -> bool {
        self.0.upgrade().is_some_and(|mailbox| !mailbox.0.lock().closed)
    }

    pub(crate) fn notify(&self, notice: &Notice) {
        if let Some(mailbox) = self.0.upgrade() {
            mailbox.notify(notice);
        }
    }

    pub(crate) fn cancelled(&self, handle: u64) {
        self.notify(&Notice::RequestCancelled(handle));
    }

    pub(crate) fn request(&self, handle: u64, notice: &Notice, payload: &[u8]) {
        let pending = Undelivered(handle);
        if let Some(mailbox) = self.0.upgrade() {
            mailbox.post(notice, Some(pending), payload);
        }
    }
}

struct Slot {
    opcode: u32,
    serial: u64,
    phase: Phase,
}

#[derive(PartialEq, Eq)]
enum Phase {
    Submitting,
    Pending,
    Ready,
}

impl State {
    fn publish(&mut self, mut envelope: Envelope, serial: u64, payload: Cow<'_, [u8]>) -> Option<Arc<Wake>> {
        let slot = self.slots.get_mut(&envelope.correlation)?;
        if slot.serial != serial || slot.phase == Phase::Ready {
            return None;
        }
        slot.phase = Phase::Ready;
        envelope.opcode = slot.opcode;
        // A readback can transfer its entire allocation into the first bulk
        // slot. Subsequent payloads follow it in publication order.
        if self.payload.is_empty() && matches!(payload, Cow::Owned(_)) {
            envelope.payload_size = payload.len() as u64;
            self.payload = payload.into_owned();
        } else if self.payload.try_reserve(payload.len()).is_err() {
            let error = Error::failed("mailbox payload too large");
            envelope.status = error.status();
            envelope.diagnostic = error.message().into();
            envelope.message.clear();
        } else {
            envelope.payload_size = payload.len() as u64;
            self.payload.extend_from_slice(&payload);
        }
        self.enqueue(envelope)
    }

    fn enqueue(&mut self, envelope: Envelope) -> Option<Arc<Wake>> {
        self.ready.push(envelope);
        if self.ready.len() == 1 { self.wake.clone() } else { None }
    }
}

impl Mailbox {
    fn reserve(self: &Arc<Self>, correlation: u64, opcode: u32) -> Result<Submission, Error> {
        if correlation == 0 {
            return Err(Error::invalid_argument("zero correlation"));
        }
        let mut state = self.0.lock();
        if state.closed {
            return Err(Error::invalid_state("closed mailbox"));
        }
        if state.slots.contains_key(&correlation) {
            return Err(Error::new(ErrorKind::AlreadyExists, "correlation in use"));
        }
        let serial = state.next.checked_add(1).ok_or_else(|| Error::failed("mailbox exhausted"))?;
        state.next = serial;
        state.slots.insert(correlation, Slot { opcode, serial, phase: Phase::Submitting });
        Ok(Submission { mailbox: Arc::clone(self), correlation, serial, accepted: false })
    }

    fn notify(&self, notice: &Notice) {
        self.post(notice, None, &[]);
    }

    fn post(&self, notice: &Notice, request: Option<Undelivered>, payload: &[u8]) {
        let message = match encode_wire(notice) {
            Ok(message) => message,
            Err(error) => {
                tracing::error!(target: crate::log_target::GENERAL, %error, "could not encode mailbox notice");
                return;
            }
        };
        let wake = {
            let mut state = self.0.lock();
            if state.closed {
                return;
            }
            let position = state.ready.len();
            if state.telemetry.admit(notice, message.len(), position) {
                if state.payload.try_reserve(payload.len()).is_err() {
                    return;
                }
                state.payload.extend_from_slice(payload);
                if let Some(request) = request {
                    state.requests.push(request);
                }
                state.enqueue(Envelope { message, payload_size: payload.len() as u64, ..Envelope::default() })
            } else if state.telemetry.overflow.as_ref().is_some_and(|(index, _)| *index == position) {
                // Fill this slot once we know the total loss, even if no data fit.
                state.enqueue(Envelope::default())
            } else {
                None
            }
        };
        if let Some(wake) = wake {
            wake.notify();
        }
    }

    fn cancel(&self, correlation: u64) -> Result<(), Error> {
        let wake = {
            let mut state = self.0.lock();
            let Some(slot) = state.slots.get(&correlation) else {
                return Err(Error::new(ErrorKind::NotFound, "unknown correlation"));
            };
            match slot.phase {
                Phase::Submitting => return Err(Error::new(ErrorKind::Busy, "submission in progress")),
                Phase::Ready => return Ok(()),
                Phase::Pending => {}
            }
            let serial = slot.serial;
            let error = Error::new(ErrorKind::Cancelled, "reply cancelled");
            let envelope = Envelope {
                correlation,
                status: error.status(),
                diagnostic: error.message().into(),
                ..Envelope::default()
            };
            state.publish(envelope, serial, Cow::Borrowed(&[]))
        };
        if let Some(wake) = wake {
            wake.notify();
        }
        Ok(())
    }

    fn take_batch(&self) -> Result<Batch, Error> {
        let mut state = self.0.lock();
        if state.closed {
            return Err(Error::invalid_state("closed mailbox"));
        }
        if let Some((index, counts)) = &state.telemetry.overflow {
            let index = *index;
            let message = encode_wire(&Notice::Overflow(counts.clone()))?;
            state.ready[index].message = message;
        }
        state.telemetry = Telemetry::default();
        let batch = core::mem::take(&mut state.ready);
        for envelope in &batch {
            state.slots.remove(&envelope.correlation);
        }
        Ok(Batch {
            messages: batch,
            payload: core::mem::take(&mut state.payload),
            requests: core::mem::take(&mut state.requests),
        })
    }

    #[cfg(test)]
    fn drain(&self) -> Result<(Vec<Envelope>, Vec<u8>), Error> {
        let batch = self.take_batch()?;
        assert!(batch.requests.is_empty());
        Ok((batch.messages, batch.payload))
    }

    fn close(&self) {
        // Dropping the last wake may call the host. Do so outside the lock.
        let old = core::mem::replace(&mut *self.0.lock(), State { closed: true, ..State::default() });
        if let Some(wake) = old.wake {
            wake.close();
        }
    }
}

/// An unsuccessful submission relinquishes the correlation, even on unwind.
struct Submission {
    mailbox: Arc<Mailbox>,
    correlation: u64,
    serial: u64,
    accepted: bool,
}

impl Submission {
    fn accept(&mut self) {
        self.accepted = true;
        let mut state = self.mailbox.0.lock();
        if let Some(slot) = state.slots.get_mut(&self.correlation)
            && slot.serial == self.serial
            && slot.phase == Phase::Submitting
        {
            slot.phase = Phase::Pending;
        }
    }
}

impl Drop for Submission {
    fn drop(&mut self) {
        if self.accepted {
            return;
        }
        let mut state = self.mailbox.0.lock();
        if let Some(slot) = state.slots.get(&self.correlation)
            && slot.serial == self.serial
            && slot.phase == Phase::Submitting
        {
            state.slots.remove(&self.correlation);
        }
    }
}

struct Request<'a>(Option<&'a Submission>);

pub(crate) struct Reply<T> {
    mailbox: Arc<Mailbox>,
    correlation: u64,
    serial: u64,
    value: PhantomData<fn(T)>,
}

impl<T: Wire> Reply<T> {
    pub(crate) fn finish(self, result: Result<T, Error>, generations: Generations) {
        self.finish_with_payload(result, generations, Cow::Borrowed(&[]));
    }

    fn finish_with_payload(self, result: Result<T, Error>, generations: Generations, payload: Cow<'_, [u8]>) {
        let mut envelope = Envelope {
            correlation: self.correlation,
            generation: generations.snapshot,
            render_update_generation: generations.render_update,
            ..Envelope::default()
        };
        match result.and_then(|value| encode_wire(&value).map_err(|err| Error::failed(err.to_string()))) {
            Ok(bytes) => envelope.message = bytes,
            Err(error) => {
                envelope.status = error.status();
                envelope.diagnostic = error.message().into();
            }
        }
        let payload = if envelope.status == 0 { payload } else { Cow::Borrowed(&[][..]) };
        let wake = self.mailbox.0.lock().publish(envelope, self.serial, payload);
        if let Some(wake) = wake {
            wake.notify();
        }
    }
}

pub(crate) fn cancel(handle: u64, correlation: u64) -> Result<(), Error> {
    MAILBOXES.get(handle)?.cancel(correlation)
}

pub(crate) fn dispose(handle: u64) -> Result<(), Error> {
    if let Some(mailbox) = MAILBOXES.retire(handle)? {
        mailbox.close();
    }
    Ok(())
}

pub(crate) fn create(wake: Option<&mln_wake>) -> Result<u64, Error> {
    if wake.is_some_and(|value| value.queue != handles::NULL) {
        return Err(Error::invalid_argument("a mailbox wake must not name a queue"));
    }
    let wake = wake.map(Wake::new).transpose()?.map(Arc::new);
    let state = State { wake: wake.clone(), ..State::default() };
    let handle = MAILBOXES.insert(Arc::new(Mailbox(Mutex::new(state))))?;
    if let Some(wake) = wake {
        wake.accept();
    }
    Ok(handle)
}

/// # Safety
/// The host lends valid pointers and keeps the wake alive until released.
pub unsafe fn mln_mailbox_create(
    wake: *const mln_wake,
    out_mailbox: *mut u64,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        // SAFETY: the pointers obey the contract in rpc.h.
        let output = unsafe { handles::out_handle(out_mailbox, "out_mailbox") }?;
        *output = create(unsafe { wake.as_ref() })?;
        Ok(())
    })
}

/// Reserves the correlation until the host drains the terminal reply.
///
/// # Safety
/// Graphics descriptors and their contents are live through submission. The output
/// is null or writable for one handle. The host keeps accepted registrations alive.
pub unsafe fn submit(
    call: Call<'_>,
    graphics: *const crate::host::types::mln_render_input,
    mailbox: u64,
    correlation: u64,
    out_handle: *mut u64,
) -> Result<(), Error> {
    // SAFETY: the caller lends the descriptors and their contents until submission returns.
    let graphics = unsafe { graphics.as_ref().map(|input| crate::host::render_target::Graphics::borrow(input)) };
    if mailbox == 0 && correlation == 0 {
        return api::submit(call, Request(None), graphics, None);
    }
    let mut submission = MAILBOXES.get(mailbox)?.reserve(correlation, call.opcode)?;
    let mut created = 0;
    api::submit(call, Request(Some(&submission)), graphics, (!out_handle.is_null()).then_some(&mut created))?;
    if created != 0 {
        // SAFETY: a creator requires a non-null writable output before it can run.
        unsafe { out_handle.write_unaligned(created) };
    }
    submission.accept();
    Ok(())
}

/// Encode one ordered batch, transferring its request handles to the recipient.
pub fn drain_mailbox(mailbox: u64, mut bytes: Vec<u8>) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let batch = MAILBOXES.get(mailbox)?.take_batch()?;
    encode_wire_into(&batch.messages, &mut bytes)?;
    for request in batch.requests {
        core::mem::forget(request);
    }
    Ok((bytes, batch.payload))
}

/// # Safety
/// The caller lends an exclusive zeroed or previously returned reply.
pub unsafe fn mln_mailbox_drain(
    mailbox: u64,
    reply: *mut mln_reply,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    // A crash may terminate the process immediately after its wake returns.
    // Draining only needs the mailbox, whose lock was released before waking.
    let _drain = crate::host::export::ForbidReentry::allow_log_drain();
    export!(out_diagnostic, non_null(reply), {
        // SAFETY: the caller owns the non-null reply and its allocations.
        let reply = unsafe { &mut *reply };
        let bytes = unsafe { reply.message.take() };
        drop(unsafe { reply.payload.take() });
        let (messages, payload) = drain_mailbox(mailbox, bytes)?;
        reply.message.put(messages);
        reply.payload.put(payload);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use mln_rpc::api::AsyncService as _;

    use super::*;
    use crate::host::types::{MLN_STATUS_CANCELLED, MLN_STATUS_OK};

    #[cfg(not(feature = "video"))]
    #[test]
    fn video_updates_require_video_support() {
        let input =
            api::VideoSourceUpdate { source_id: "movie".into(), coordinates: None, playback: None, position_ms: None };
        let error = Request::update_video_source(1, input, None).unwrap_err();
        assert_eq!(error.status(), crate::host::types::MLN_STATUS_UNSUPPORTED);
    }

    #[test]
    fn closing_a_mailbox_fails_unread_and_future_transform_requests() {
        use mln_engine::storage::resource::Kind;

        let mailbox = Arc::new(Mailbox::default());
        let transform = crate::host::transforms::transform(Host(Arc::downgrade(&mailbox)), 9);
        let (tx, rx) = std::sync::mpsc::channel();
        let send = || {
            let tx = tx.clone();
            transform(Kind::Style, "style", Box::new(move |result| tx.send(result.is_err()).unwrap()));
        };
        send();
        assert!(rx.try_recv().is_err());
        mailbox.close();
        assert!(rx.try_recv().unwrap());
        send();
        assert!(rx.try_recv().unwrap());
        drop(mailbox);
        send();
        assert!(rx.try_recv().unwrap());
    }

    #[test]
    fn notices_share_order_with_replies_without_reserving_correlations() {
        use mln_rpc::api::events::{Notice, RuntimeEvents};

        let mailbox = Arc::new(Mailbox::default());
        let notice = Notice::RuntimeEvents(RuntimeEvents { runtime: api::RuntimeHandle(9), events: vec![] });
        let mut request = mailbox.reserve(1, 7).unwrap();
        request.accept();
        mailbox.notify(&notice);
        mailbox.cancel(1).unwrap();
        mailbox.notify(&notice);
        let (batch, _) = mailbox.drain().unwrap();
        assert_eq!(batch.iter().map(|e| e.correlation).collect::<Vec<_>>(), [0, 1, 0]);
        assert_eq!(mln_rpc::decode_wire::<Notice>(&batch[0].message).unwrap(), notice);
        assert_eq!(batch[1].status, MLN_STATUS_CANCELLED);
        assert!(mailbox.reserve(1, 7).is_ok());
        mailbox.close();
        mailbox.notify(&notice);
        assert_eq!(mailbox.0.lock().ready.len(), 0);
    }

    #[test]
    fn overflow_reports_lost_records_without_losing_replies_or_resource_releases() {
        use mln_rpc::api::events::{EventKind, LogEvent, LogRecord, LogSeverity, RuntimeEvent, RuntimeEvents};

        let mailbox = Arc::new(Mailbox::default());
        let log = |message| {
            Notice::Log(LogRecord {
                subscription: 1,
                severity: LogSeverity::Info,
                event: LogEvent::General,
                message,
                code: None,
            })
        };
        let event = |message| {
            Notice::RuntimeEvents(RuntimeEvents {
                runtime: api::RuntimeHandle(9),
                events: vec![RuntimeEvent { source: 11, generation: 2, message, payload: EventKind::MapIdle }],
            })
        };
        let mut request = mailbox.reserve(1, 7).unwrap();
        request.accept();
        mailbox.notify(&log("x".repeat(STREAM_BUDGET)));
        mailbox.notify(&log("y".into()));
        mailbox.notify(&event("kept".into()));
        mailbox.cancel(1).unwrap();
        mailbox.notify(&event("z".repeat(STREAM_BUDGET)));
        mailbox.notify(&Notice::GpuImageReleased(12));
        let (batch, _) = mailbox.drain().unwrap();
        let notice = |i: usize| mln_rpc::decode_wire::<Notice>(&batch[i].message).unwrap();
        assert_eq!(batch.len(), 4);
        assert_eq!(notice(0), Notice::Overflow(NoticeOverflow { logs: 2, events: 1 }));
        assert_eq!(notice(1), event("kept".into()));
        assert_eq!(batch[2].status, MLN_STATUS_CANCELLED);
        assert_eq!(notice(3), Notice::GpuImageReleased(12));

        mailbox.notify(&log("after".into()));
        let (batch, _) = mailbox.drain().unwrap();
        assert_eq!(mln_rpc::decode_wire::<Notice>(&batch[0].message).unwrap(), log("after".into()));
    }

    #[test]
    fn late_completion_cannot_answer_a_reused_correlation() {
        let mailbox = Arc::new(Mailbox::default());
        let mut first = mailbox.reserve(7, 1).unwrap();
        first.accept();
        mailbox.cancel(7).unwrap();
        mailbox.cancel(7).unwrap();
        assert!(mailbox.reserve(7, 1).is_err());
        let (batch, _) = mailbox.drain().unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].status, MLN_STATUS_CANCELLED);

        let mut next = mailbox.reserve(7, 2).unwrap();
        next.accept();
        Request(Some(&first)).bind().unwrap().finish(Ok(1_u32), Generations::default());
        Request(Some(&next)).bind().unwrap().finish(Ok(2_u32), Generations::default());
        mailbox.cancel(7).unwrap();
        let (batch, _) = mailbox.drain().unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].opcode, 2);
        assert_eq!(batch[0].status, MLN_STATUS_OK);
        assert_eq!(batch[0].message, [2]);
        assert_eq!(mailbox.drain().unwrap(), (Vec::new(), Vec::new()));
    }

    #[test]
    fn payloads_follow_publication_order_and_exclude_stale_or_failed_replies() {
        let mailbox = Arc::new(Mailbox::default());
        let mut stale = mailbox.reserve(1, 7).unwrap();
        stale.accept();
        mailbox.cancel(1).unwrap();
        let second = mailbox.reserve(2, 7).unwrap();
        let third = mailbox.reserve(3, 7).unwrap();
        let fourth = mailbox.reserve(4, 7).unwrap();
        let finish = |submission: &Submission, result: Result<(), Error>, bytes: &[u8]| {
            Request(Some(submission)).bind().unwrap().finish_with_payload(result, Generations::default(), bytes.into());
        };
        finish(&fourth, Ok(()), b"ab");
        mailbox.post(
            &Notice::RuntimeEvents(api::events::RuntimeEvents { runtime: api::RuntimeHandle(9), events: vec![] }),
            None,
            b"cached",
        );
        finish(&stale, Ok(()), b"late");
        finish(&third, Err(Error::failed("missing image")), b"failed");
        finish(&second, Ok(()), b"c");
        let (batch, payload) = mailbox.drain().unwrap();
        let sizes: Vec<_> = batch.iter().map(|item| (item.correlation, item.payload_size)).collect();
        assert_eq!(sizes, [(1, 0), (4, 2), (0, 6), (3, 0), (2, 1)]);
        assert_eq!(payload, b"abcachedc");
        assert_eq!(mailbox.drain().unwrap(), (Vec::new(), Vec::new()));
    }

    #[test]
    fn rejected_submissions_leave_no_reservation_or_reply() {
        let mailbox = Arc::new(Mailbox::default());
        let call = Call { opcode: api::ASYNC_METHODS[0].opcode, handle: 1, request: &[1], payload: &[] };
        let submission = mailbox.reserve(1, call.opcode).unwrap();
        assert!(api::submit(call, Request(Some(&submission)), None, None).is_err());
        drop(submission);
        assert!(mailbox.reserve(1, call.opcode).is_ok());
        assert_eq!(mailbox.drain().unwrap(), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_wake_can_drain_and_close_the_mailbox_before_submit_returns() {
        use core::ffi::c_void;
        use std::sync::atomic::{AtomicBool, Ordering};

        #[derive(Default)]
        struct Probe {
            handle: u64,
            received: AtomicBool,
            released: AtomicBool,
        }

        unsafe extern "C" fn wake(data: *mut c_void) {
            crate::host::export::catch_and_log(|| {
                // SAFETY: the registration borrows the probe for this test.
                let probe = unsafe { &*data.cast::<Probe>() };
                if let Ok(mailbox) = MAILBOXES.get(probe.handle)
                    && let Ok((batch, _)) = mailbox.drain()
                    && batch.len() == 1
                    && batch[0].correlation == 7
                    && dispose(probe.handle).is_ok()
                {
                    probe.received.store(true, Ordering::Release);
                }
            });
        }

        unsafe extern "C" fn release(data: *mut c_void) {
            // SAFETY: the probe is alive until registration release.
            unsafe { &*data.cast::<Probe>() }.released.store(true, Ordering::Release);
        }

        let mut probe = Probe::default();
        let registration = mln_wake {
            callback: Some(wake),
            user_data: (&raw mut probe).cast(),
            release_user_data: Some(release),
            queue: 0,
        };
        probe.handle = create(Some(&registration)).unwrap();
        let mailbox = MAILBOXES.get(probe.handle).unwrap();
        let mut submission = mailbox.reserve(7, 42).unwrap();
        Request(Some(&submission)).bind().unwrap().finish(Ok(()), Generations::default());
        submission.accept();
        assert!(probe.received.load(Ordering::Acquire));
        assert!(probe.released.load(Ordering::Acquire));
        assert!(MAILBOXES.get(probe.handle).is_err());
    }

    #[test]
    fn closing_abandons_queued_and_pending_replies() {
        let mailbox = Arc::new(Mailbox::default());
        let mut first = mailbox.reserve(1, 1).unwrap();
        first.accept();
        let mut second = mailbox.reserve(2, 1).unwrap();
        second.accept();
        Request(Some(&first)).bind().unwrap().finish(Ok(()), Generations::default());
        mailbox.close();
        Request(Some(&second)).bind().unwrap().finish(Ok(()), Generations::default());
        assert!(mailbox.drain().is_err());
        assert!(mailbox.reserve(1, 1).is_err());
        assert!(mailbox.cancel(2).is_err());
    }
}
