//! The `u64` handles that name the library's objects, each kind in a table of
//! its own.
//!
//! A handle is laid out most significant bit first as
//!
//! ```text
//! bits 63..56  kind        1..255, so 0 is the null handle of every kind
//! bits 55..36  index       slot in the kind's table
//! bits 35..0   generation  how often the slot was filled, from 1
//! ```
//!
//! Releasing a handle advances its slot's generation, and a slot whose
//! generation runs out is never filled again, so no handle value ever names a
//! second object.
//!
//! A slot also keeps the memory that a function's result lends its caller
//! ([`resolve_lending`]) until the next call of that function on the handle,
//! from any thread, or until the handle is retired; the thread that its object's
//! thread-bound functions belong to; and whether its object's release is
//! pending, while the handle names it only for the functions that take it
//! after a release ([`Access`]).

use core::marker::PhantomData;
use std::fmt::Write as _;
use std::sync::Arc;
use std::thread::ThreadId;

use mln_style::error::ErrorKind;
use parking_lot::Mutex;

use crate::error::Error;
use crate::lend::Memory;

/// `MLN_HANDLE_NULL`: the handle that names no object.
pub(crate) const NULL: u64 = 0;

const GENERATION_BITS: u32 = 36;
const INDEX_BITS: u32 = 20;
const MAX_GENERATION: u64 = (1 << GENERATION_BITS) - 1;
const MAX_INDEX: u64 = (1 << INDEX_BITS) - 1;

/// The kind of object a handle names, as its top byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum HandleKind {
    Runtime = 1,
    Map = 2,
    MapProjection = 3,
    RenderSession = 4,
    ResourceRequest = 12,
    AcquiredFrame = 20,
    DeliveryQueue = 23,
    StyleExpression = 25,
    GpuDevice = 26,
    GestureRecognizer = 27,
    RegistryBuilder = 28,
    Registry = 29,
    PluginProgram = 30,
    TileRequest = 31,
    AcquiredFrameView = 32,
}

impl HandleKind {
    const ALL: [Self; 15] = [
        Self::Runtime,
        Self::Map,
        Self::MapProjection,
        Self::RenderSession,
        Self::ResourceRequest,
        Self::AcquiredFrame,
        Self::DeliveryQueue,
        Self::StyleExpression,
        Self::GpuDevice,
        Self::GestureRecognizer,
        Self::RegistryBuilder,
        Self::Registry,
        Self::PluginProgram,
        Self::TileRequest,
        Self::AcquiredFrameView,
    ];

    pub(crate) fn of(handle: u64) -> Option<Self> {
        let byte = (handle >> (INDEX_BITS + GENERATION_BITS)) as u8;
        Self::ALL.into_iter().find(|kind| *kind as u8 == byte)
    }

    /// The C type's name, such as `mln_map`.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Runtime => "mln_runtime",
            Self::Map => "mln_map",
            Self::MapProjection => "mln_map_projection",
            Self::RenderSession => "mln_render_session",
            Self::ResourceRequest => "mln_resource_request",
            Self::AcquiredFrame => "mln_acquired_frame",
            Self::DeliveryQueue => "mln_delivery_queue",
            Self::StyleExpression => "mln_style_expression",
            Self::GpuDevice => "mln_gpu_device",
            Self::GestureRecognizer => "mln_gesture_recognizer",
            Self::RegistryBuilder => "mln_registry_builder",
            Self::Registry => "mln_registry",
            Self::PluginProgram => "mln_plugin_program",
            Self::TileRequest => "mln_tile_request",
            Self::AcquiredFrameView => "mln_acquired_frame_view",
        }
    }
}

const fn encode(kind: HandleKind, index: u64, generation: u64) -> u64 {
    ((kind as u64) << (INDEX_BITS + GENERATION_BITS)) | (index << GENERATION_BITS) | generation
}

const fn index_of(handle: u64) -> usize {
    ((handle >> GENERATION_BITS) & MAX_INDEX) as usize
}

const fn generation_of(handle: u64) -> u64 {
    handle & MAX_GENERATION
}

/// The objects of one handle kind. Its lock is never held while code outside
/// the table runs, so an object's `Drop` and host callbacks are free to use
/// any table.
pub(crate) struct HandleTable<T> {
    kind: HandleKind,
    slots: Mutex<Slots<T>>,
}

struct Slots<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
}

/// `generation` is the one the slot issued last while `object` is set, and
/// the one it issues next while it is empty. A retired slot's exceeds
/// [`MAX_GENERATION`].
struct Slot<T> {
    generation: u64,
    object: Option<Arc<T>>,
    /// The memory that each function's latest result lends, by the
    /// function's C name.
    lent: Vec<(&'static str, Memory)>,
    /// The thread that the first thread-bound call came from.
    thread: Option<ThreadId>,
    /// Whether the object's release is pending.
    releasing: bool,
}

/// What a call needs of the handle that it resolves.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Access {
    /// The call belongs to the thread that made the first such call on the
    /// handle, and fails on any other with `MLN_STATUS_WRONG_THREAD`.
    pub(crate) thread_bound: bool,
    /// The call takes a handle whose release is pending.
    pub(crate) after_release: bool,
}

impl<T> HandleTable<T> {
    pub(crate) const fn new(kind: HandleKind) -> Self {
        Self { kind, slots: Mutex::new(Slots { slots: Vec::new(), free: Vec::new() }) }
    }

    /// Takes a slot for an object that the caller is about to store, which
    /// fails only when the table is full. The slot names no object, and no
    /// handle names it, until the reservation is filled.
    pub(crate) fn reserve(&self) -> Result<Reservation<'_, T>, Error> {
        let mut table = self.slots.lock();
        let index = if let Some(index) = table.free.pop() {
            index
        } else {
            let index = table.slots.len() as u64;
            if index > MAX_INDEX {
                drop(table);
                return Err(Error::failed(format!("the {} handle table is full", self.kind.name())));
            }
            // The slot issues generation 1 when it is filled; until then no
            // handle names it, not even a stale one.
            table.slots.push(Slot { generation: 1, object: None, lent: Vec::new(), thread: None, releasing: false });
            index as u32
        };
        Ok(Reservation { table: self, index })
    }

    /// Stores `object` and returns its new handle.
    pub(crate) fn insert(&self, object: Arc<T>) -> Result<u64, Error> {
        Ok(self.reserve()?.fill(object))
    }

    /// The object that `handle` names.
    pub(crate) fn get(&self, handle: u64) -> Result<Arc<T>, Error> {
        self.get_as(handle, Access::default())
    }

    /// The object that `handle` names, for a call that needs `access`.
    pub(crate) fn get_as(&self, handle: u64, access: Access) -> Result<Arc<T>, Error> {
        let mut table = self.slots.lock();
        let slot = self.checked(&mut table, handle, access)?;
        slot.object.as_ref().map(Arc::clone).ok_or_else(|| Error::failed("a live slot holds an object"))
    }

    /// The object that `handle` names, for a call that needs `access` and
    /// whose result lends memory, with the lease that keeps that memory in
    /// place of what the last result of `function` on `handle` lent.
    pub(crate) fn get_lending(
        &self,
        handle: u64,
        access: Access,
        function: &'static str,
    ) -> Result<(Arc<T>, Lease<'_, T>), Error> {
        let mut table = self.slots.lock();
        let slot = self.checked(&mut table, handle, access)?;
        let object =
            slot.object.as_ref().map(Arc::clone).ok_or_else(|| Error::failed("a live slot holds an object"))?;
        // The function's place among the slot's lent memory exists from here
        // on, so that the lease fills it without allocating.
        if !slot.lent.iter().any(|(known, _)| *known == function) {
            slot.lent.push((function, Memory::default()));
        }
        Ok((object, Lease { table: self, handle, function }))
    }

    /// The live slot that `handle` names, for a call that needs `access`.
    fn checked<'s>(&self, table: &'s mut Slots<T>, handle: u64, access: Access) -> Result<&'s mut Slot<T>, Error> {
        if table.live_mut(self.kind, handle).is_none() {
            return Err(self.fault(table, handle));
        }
        let slot = &mut table.slots[index_of(handle)];
        if slot.releasing && !access.after_release {
            return Err(Error::invalid_state(format!(
                "{} handle {} was released, and its release is pending",
                self.kind.name(),
                hex(handle)
            )));
        }
        if access.thread_bound {
            let current = std::thread::current().id();
            if *slot.thread.get_or_insert(current) != current {
                return Err(Error::wrong_thread(format!(
                    "{} handle {} belongs to the thread that first called one of its thread-bound functions",
                    self.kind.name(),
                    hex(handle)
                )));
            }
        }
        Ok(slot)
    }

    /// Marks `handle`'s release as pending: from here on, it names its object
    /// only for the calls that take it after a release, until a
    /// [`remove`](Self::remove) retires it. A handle that a teardown retired
    /// already is left as it is, since the release that the caller started
    /// took effect before that teardown ended.
    pub(crate) fn begin_release(&self, handle: u64) -> Result<(), Error> {
        let mut table = self.slots.lock();
        if let Some(slot) = table.live_mut(self.kind, handle) {
            slot.releasing = true;
            return Ok(());
        }
        if table.issued(self.kind, handle) { Ok(()) } else { Err(self.fault(&table, handle)) }
    }

    /// Starts a dispose of `handle`'s object, whose teardown ends later:
    /// marks its release as pending, as [`begin_release`](Self::begin_release)
    /// does, and returns the object. Returns `None` when a release or dispose
    /// of the object is pending already, or retired the handle, which leaves
    /// the handle to that teardown.
    pub(crate) fn begin_dispose(&self, handle: u64) -> Result<Option<Arc<T>>, Error> {
        let mut table = self.slots.lock();
        if let Some(slot) = table.live_mut(self.kind, handle) {
            if slot.releasing {
                return Ok(None);
            }
            slot.releasing = true;
            return Ok(slot.object.clone());
        }
        if table.issued(self.kind, handle) { Ok(None) } else { Err(self.fault(&table, handle)) }
    }

    /// Retires `handle` and returns the object it named. Every copy of the
    /// handle is stale from here on.
    pub(crate) fn remove(&self, handle: u64) -> Result<Arc<T>, Error> {
        let mut table = self.slots.lock();
        let index = index_of(handle);
        let (object, lent) = match table.live_mut(self.kind, handle) {
            Some(slot) => {
                slot.generation += 1;
                slot.thread = None;
                slot.releasing = false;
                (slot.object.take(), core::mem::take(&mut slot.lent))
            }
            None => (None, Vec::new()),
        };
        let Some(object) = object else {
            return Err(self.fault(&table, handle));
        };
        if table.slots[index].generation <= MAX_GENERATION {
            table.free.push(index as u32);
        }
        drop(table);
        drop(lent);
        Ok(object)
    }

    /// Retires `handle` as [`remove`](Self::remove) does, or returns `None`
    /// when the handle was retired before.
    pub(crate) fn retire(&self, handle: u64) -> Result<Option<Arc<T>>, Error> {
        match self.remove(handle) {
            Ok(object) => Ok(Some(object)),
            Err(_) if self.slots.lock().issued(self.kind, handle) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The handle of the first object that `matches`, if any.
    pub(crate) fn find(&self, matches: impl Fn(&T) -> bool) -> Option<u64> {
        let table = self.slots.lock();
        table.slots.iter().enumerate().find_map(|(index, slot)| {
            let object = slot.object.as_ref()?;
            matches(object).then(|| encode(self.kind, index as u64, slot.generation))
        })
    }

    fn fault(&self, table: &Slots<T>, handle: u64) -> Error {
        if handle == NULL {
            return Error::invalid_argument(format!("{} handle must not be null", self.kind.name()));
        }
        let expected = self.kind.name();
        let Some(kind) = HandleKind::of(handle) else {
            return Error::invalid_argument(format!("{} is not a valid {expected} handle", hex(handle)));
        };
        if kind != self.kind {
            return Error::invalid_argument(format!(
                "handle {} is an {} handle, not an {expected} handle",
                hex(handle),
                kind.name(),
            ));
        }
        if table.issued(self.kind, handle) {
            // The handle once named a live object, so the call is out of order
            // with that object's life rather than a bad argument.
            Error::new(
                ErrorKind::InvalidState,
                format!("{expected} handle {} is stale; the object it named has been released", hex(handle)),
            )
        } else {
            Error::invalid_argument(format!("{expected} handle {} was never created by this process", hex(handle)))
        }
    }
}

/// A slot of a [`HandleTable`] taken for an object that a call is about to
/// return, from [`HandleTable::reserve`]. Filling it can't fail, and dropping
/// it unfilled frees the slot again.
pub(crate) struct Reservation<'a, T> {
    table: &'a HandleTable<T>,
    index: u32,
}

impl<T> Reservation<'_, T> {
    /// Stores `object` in the slot and returns its new handle.
    pub(crate) fn fill(self, object: Arc<T>) -> u64 {
        let reservation = core::mem::ManuallyDrop::new(self);
        let (table, index) = (reservation.table, reservation.index);
        let mut slots = table.slots.lock();
        let slot = &mut slots.slots[index as usize];
        slot.object = Some(object);
        slot.thread = None;
        slot.releasing = false;
        encode(table.kind, u64::from(index), slot.generation)
    }
}

impl<T> Drop for Reservation<'_, T> {
    fn drop(&mut self) {
        self.table.slots.lock().free.push(self.index);
    }
}

/// Where a handle keeps the memory that one call's result lends, from
/// [`HandleTable::get_lending`]: the call checks its receiver and takes the
/// lease before it acts, so storing what its result lends can't fail
/// afterwards.
pub(crate) struct Lease<'a, T> {
    table: &'a HandleTable<T>,
    handle: u64,
    function: &'static str,
}

impl<T> Lease<'_, T> {
    /// Keeps `memory` in place of what the last result of the function lent,
    /// which it frees, until the next call of the function on the handle or
    /// the handle's retirement. A handle that another thread retired since
    /// the call began frees `memory` at once, as its retirement would have.
    pub(crate) fn lend(self, memory: Memory) {
        let mut table = self.table.slots.lock();
        let place = table
            .live_mut(self.table.kind, self.handle)
            .and_then(|slot| slot.lent.iter_mut().find(|(known, _)| *known == self.function));
        let freed = match place {
            Some((_, lent)) => core::mem::replace(lent, memory),
            None => memory,
        };
        drop(table);
        drop(freed);
    }
}

impl<T> Slots<T> {
    /// Whether `handle` once named an object of the table, which it has
    /// retired since.
    fn issued(&self, kind: HandleKind, handle: u64) -> bool {
        let generation = generation_of(handle);
        HandleKind::of(handle) == Some(kind)
            && self.slots.get(index_of(handle)).is_some_and(|slot| generation != 0 && generation < slot.generation)
    }

    fn live_mut(&mut self, kind: HandleKind, handle: u64) -> Option<&mut Slot<T>> {
        if HandleKind::of(handle) != Some(kind) {
            return None;
        }
        self.slots
            .get_mut(index_of(handle))
            .filter(|slot| slot.object.is_some() && slot.generation == generation_of(handle))
    }
}

/// An object of the binding surface that the C API names by handle. Its
/// table holds an entry for each handle, which can keep state of the C API's
/// own beside the object.
pub(crate) trait CObject: Clone + Send + Sync + 'static {
    /// What the table holds for each handle.
    type Entry: Send + Sync + 'static;

    /// The table of the object's handles.
    fn table() -> &'static HandleTable<Self::Entry>;

    /// The object that `entry` holds.
    fn object(entry: &Self::Entry) -> Self;

    /// The entry that holds `object` for a new handle.
    fn adopt(object: Self) -> Self::Entry;
}

/// The object that `handle` names.
pub(crate) fn resolve<T: CObject>(handle: u64) -> Result<T, Error> {
    T::table().get(handle).map(|entry| T::object(&entry))
}

/// The object that `handle` names, for a call that needs `access`.
pub(crate) fn resolve_as<T: CObject>(handle: u64, access: Access) -> Result<T, Error> {
    T::table().get_as(handle, access).map(|entry| T::object(&entry))
}

/// Marks `handle`'s release as pending, as [`HandleTable::begin_release`]
/// does.
pub(crate) fn begin_release<T: CObject>(handle: u64) -> Result<(), Error> {
    T::table().begin_release(handle)
}

/// Starts a dispose of `handle`'s object, as [`HandleTable::begin_dispose`]
/// does.
pub(crate) fn begin_dispose<T: CObject>(handle: u64) -> Result<Option<T>, Error> {
    Ok(T::table().begin_dispose(handle)?.map(|entry| T::object(&entry)))
}

/// The object that `handle` names, or `None` for the null handle.
pub(crate) fn resolve_nullable<T: CObject>(handle: u64) -> Result<Option<T>, Error> {
    if handle == NULL {
        return Ok(None);
    }
    resolve(handle).map(Some)
}

/// Stores `object` and returns its new handle.
pub(crate) fn insert<T: CObject>(object: T) -> Result<u64, Error> {
    Ok(reserve::<T>()?.fill(object))
}

/// Takes a slot for a new handle of a `T`, as [`HandleTable::reserve`] does.
/// An export that returns a new object reserves its handle before the
/// library takes the caller's user data or the call acts, so that a full
/// table fails the call while it has done nothing.
pub(crate) fn reserve<T: CObject>() -> Result<ReservedHandle<T>, Error> {
    Ok(ReservedHandle { reservation: T::table().reserve()?, object: PhantomData })
}

/// A slot for a new handle of a `T`, from [`reserve`].
pub(crate) struct ReservedHandle<T: CObject> {
    reservation: Reservation<'static, T::Entry>,
    object: PhantomData<fn() -> T>,
}

impl<T: CObject> ReservedHandle<T> {
    /// Stores `object` and returns its new handle.
    pub(crate) fn fill(self, object: T) -> u64 {
        self.reservation.fill(Arc::new(T::adopt(object)))
    }
}

/// Retires `handle` and returns the entry it named.
pub(crate) fn remove<T: CObject>(handle: u64) -> Result<Arc<T::Entry>, Error> {
    T::table().remove(handle)
}

/// The handle that names `object` already, if the host has one.
pub(crate) fn find<T: CObject + PartialEq>(object: &T) -> Option<u64> {
    T::table().find(|entry| T::object(entry) == *object)
}

/// The handle of `object` for a call that lends it to the host, which the
/// host can't release: the handle that names the object already, or a new
/// one that this value retires as it drops, once the call returns.
pub(crate) fn lend<T: CObject + PartialEq>(object: &T) -> LentHandle<T> {
    if let Some(handle) = find(object) {
        return LentHandle { handle, temporary: false, object: PhantomData };
    }
    // A full table lends the null handle, as the host can't hold another.
    let handle = insert(object.clone()).unwrap_or(NULL);
    LentHandle { handle, temporary: handle != NULL, object: PhantomData }
}

/// A handle that a call lends the host, from [`lend`].
pub(crate) struct LentHandle<T: CObject> {
    handle: u64,
    /// Whether the handle is the call's own, which it retires.
    temporary: bool,
    object: PhantomData<fn() -> T>,
}

impl<T: CObject> LentHandle<T> {
    /// The handle.
    pub(crate) fn get(&self) -> u64 {
        self.handle
    }
}

impl<T: CObject> Drop for LentHandle<T> {
    fn drop(&mut self) {
        if self.temporary {
            drop(remove::<T>(self.handle));
        }
    }
}

/// A new handle of an object that a callback gives the host, which the
/// host owns once the call runs and hands it over ([`Given::give`]). A call
/// that never runs, such as one in a delivery queue that is released first,
/// drops the value, which retires the handle, so the object drops and gives
/// its default answer.
pub(crate) struct Given<T: CObject> {
    handle: u64,
    object: PhantomData<fn() -> T>,
}

impl<T: CObject> Given<T> {
    /// A new handle of `object`.
    pub(crate) fn new(object: T) -> Result<Self, Error> {
        Ok(Self { handle: insert(object)?, object: PhantomData })
    }

    /// The handle, which the host owns from here on.
    pub(crate) fn give(mut self) -> u64 {
        core::mem::replace(&mut self.handle, NULL)
    }
}

impl<T: CObject> Drop for Given<T> {
    fn drop(&mut self) {
        if self.handle != NULL {
            drop(remove::<T>(self.handle));
        }
    }
}

/// Retires `handle` and returns the object it named, or `None` when the
/// handle was retired before, as a dispose that may follow a release or
/// another dispose wants. A null handle, or one that names no object of the
/// kind and never did, is still an error.
pub(crate) fn retire<T: CObject>(handle: u64) -> Result<Option<T>, Error> {
    Ok(T::table().retire(handle)?.map(|entry| T::object(&entry)))
}

/// The object that `handle` names, for a call of `function` that needs
/// `access` and whose result lends memory, with the lease that keeps that
/// memory until the next call of `function` on `handle`, from any thread,
/// or until `handle` is retired, as the header promises. The call takes the
/// lease before it acts, so that what it takes from the object, such as
/// queued results, can't be lost to a stale handle afterwards.
pub(crate) fn resolve_lending<T: CObject>(
    handle: u64,
    access: Access,
    function: &'static str,
) -> Result<(T, Lease<'static, T::Entry>), Error> {
    let (entry, lease) = T::table().get_lending(handle, access, function)?;
    Ok((T::object(&entry), lease))
}

/// Retires `handle` and returns the object it named.
pub(crate) fn take<T: CObject>(handle: u64) -> Result<T, Error> {
    remove::<T>(handle).map(|entry| T::object(&entry))
}

fn hex(handle: u64) -> String {
    let mut text = String::new();
    let _ = write!(text, "{handle:#x}");
    text
}

/// Checks a handle out-parameter, which must point to the null handle so that
/// a caller can't leak the handle it already holds there.
///
/// # Safety
///
/// `out` is null or points to a writable, initialized `u64`.
pub(crate) unsafe fn out_handle<'a>(out: *mut u64, name: &'static str) -> Result<&'a mut u64, Error> {
    // SAFETY: the caller's contract.
    match unsafe { out.as_mut() } {
        Some(out) if *out == NULL => Ok(out),
        _ => Err(Error::invalid_argument(format!("{name} must point to the null handle"))),
    }
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::generated::types::{MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, MLN_STATUS_WRONG_THREAD};

    #[test]
    fn handles_carry_their_kind_and_never_repeat() {
        let table = HandleTable::new(HandleKind::Map);
        let first = table.insert(Arc::new(1)).unwrap();
        assert_eq!(first >> 56, 2);
        assert_eq!(*table.get(first).unwrap(), 1);
        assert_eq!(*table.remove(first).unwrap(), 1);

        // The freed slot comes back with the next generation.
        let second = table.insert(Arc::new(2)).unwrap();
        assert_ne!(first, second);
        assert_eq!(index_of(first), index_of(second));
        assert_eq!(*table.get(second).unwrap(), 2);

        let stale = table.get(first).unwrap_err();
        assert_eq!(stale.status(), MLN_STATUS_INVALID_STATE);
        assert!(stale.message().contains("stale"), "{stale}");
        assert_eq!(table.remove(first).unwrap_err().status(), MLN_STATUS_INVALID_STATE);

        let ahead = table.get(second + 1).unwrap_err();
        assert_eq!(ahead.status(), MLN_STATUS_INVALID_ARGUMENT);
        assert!(ahead.message().contains("never created"), "{ahead}");
    }

    #[test]
    fn a_reservation_names_nothing_until_filled_and_frees_its_slot_unfilled() {
        let table = HandleTable::new(HandleKind::Map);
        let reserved = table.reserve().unwrap();
        // Nothing names the reserved slot, not even as a stale handle.
        let unfilled = encode(HandleKind::Map, 0, 1);
        assert_eq!(table.get(unfilled).unwrap_err().status(), MLN_STATUS_INVALID_ARGUMENT);
        assert!(table.find(|_| true).is_none());
        // Another object takes another slot meanwhile.
        let other = table.insert(Arc::new(2)).unwrap();
        assert_eq!(index_of(other), 1);
        let handle = reserved.fill(Arc::new(1));
        assert_eq!(handle, unfilled);
        assert_eq!(*table.get(handle).unwrap(), 1);

        // A reservation that drops unfilled leaves its slot to the next
        // object, at the generation it would have issued.
        table.remove(handle).unwrap();
        drop(table.reserve().unwrap());
        let next = table.insert(Arc::new(3)).unwrap();
        assert_eq!((index_of(next), generation_of(next)), (0, 2));
        assert_eq!(table.get(handle).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
    }

    #[test]
    fn retiring_a_retired_handle_finds_nothing_and_a_bad_one_fails() {
        let table = HandleTable::new(HandleKind::Map);
        let handle = table.insert(Arc::new(1)).unwrap();
        assert_eq!(table.retire(handle).unwrap().as_deref(), Some(&1));
        assert!(table.retire(handle).unwrap().is_none());
        for bad in [NULL, handle + 1, encode(HandleKind::Runtime, 0, 1)] {
            assert_eq!(table.retire(bad).unwrap_err().status(), MLN_STATUS_INVALID_ARGUMENT, "{bad:#x}");
        }
    }

    #[test]
    fn find_names_a_live_object_by_what_matches() {
        let table = HandleTable::new(HandleKind::Map);
        let first = table.insert(Arc::new(1)).unwrap();
        let second = table.insert(Arc::new(2)).unwrap();
        assert_eq!(table.find(|object| *object == 2), Some(second));
        table.remove(first).unwrap();
        assert_eq!(table.find(|object| *object == 1), None);
    }

    #[test]
    fn a_handle_keeps_lent_memory_until_the_next_call_or_its_retirement() {
        struct Freed(Arc<AtomicUsize>);
        impl Drop for Freed {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let freed = Arc::new(AtomicUsize::new(0));
        let lent = || {
            let mut memory = Memory::default();
            let _ = memory.items(vec![Freed(Arc::clone(&freed))]);
            memory
        };
        let table = HandleTable::new(HandleKind::Map);
        let handle = table.insert(Arc::new(())).unwrap();
        let call = |function| table.get_lending(handle, Access::default(), function).map(|(_, lease)| lease);
        call("a").unwrap().lend(lent());
        call("b").unwrap().lend(lent());
        assert_eq!(freed.load(Ordering::Relaxed), 0);
        // The next call of `a` frees what its last call lent, not what `b`'s
        // did.
        call("a").unwrap().lend(lent());
        assert_eq!(freed.load(Ordering::Relaxed), 1);
        // A call of `a` on another thread frees it too, as a host's task
        // that moved between threads makes its calls on either.
        std::thread::scope(|scope| {
            scope.spawn(|| call("a").unwrap().lend(lent()));
        });
        assert_eq!(freed.load(Ordering::Relaxed), 2);
        // A call that began before another thread retired the handle frees
        // what it lends, as the retirement freed what was lent before.
        let lease = call("a").unwrap();
        table.remove(handle).unwrap();
        assert_eq!(freed.load(Ordering::Relaxed), 4);
        lease.lend(lent());
        assert_eq!(freed.load(Ordering::Relaxed), 5);
        assert_eq!(call("a").err().unwrap().status(), MLN_STATUS_INVALID_STATE);
    }

    #[test]
    fn a_pending_release_and_another_thread_refuse_the_calls_that_dont_take_them() {
        let table = HandleTable::<()>::new(HandleKind::Map);
        let handle = table.insert(Arc::new(())).unwrap();
        let bound = Access { thread_bound: true, after_release: false };
        let after_release = Access { thread_bound: true, after_release: true };
        assert!(table.get_as(handle, bound).is_ok());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert_eq!(table.get_as(handle, bound).unwrap_err().status(), MLN_STATUS_WRONG_THREAD);
                assert!(table.get(handle).is_ok());
            });
        });
        table.begin_release(handle).unwrap();
        assert_eq!(table.get(handle).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
        assert!(table.get_as(handle, after_release).is_ok());
        table.remove(handle).unwrap();
        assert_eq!(table.get_as(handle, after_release).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
        // A new object in the slot belongs to no thread yet.
        let next = table.insert(Arc::new(())).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| assert!(table.get_as(next, bound).is_ok()));
        });
    }

    #[test]
    fn a_dispose_takes_the_object_once_and_leaves_a_pending_teardown_alone() {
        let table = HandleTable::<()>::new(HandleKind::Map);
        let after_release = Access { thread_bound: false, after_release: true };
        let handle = table.insert(Arc::new(())).unwrap();
        assert!(table.begin_dispose(handle).unwrap().is_some());
        // The handle names the object only for the calls that take it after a
        // release, and a second dispose leaves it to the first.
        assert_eq!(table.get(handle).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
        assert!(table.get_as(handle, after_release).is_ok());
        assert!(table.begin_dispose(handle).unwrap().is_none());
        table.remove(handle).unwrap();
        assert!(table.begin_dispose(handle).unwrap().is_none());

        let released = table.insert(Arc::new(())).unwrap();
        table.begin_release(released).unwrap();
        assert!(table.begin_dispose(released).unwrap().is_none());
        // A release whose handle a dispose's teardown retired first still
        // took effect.
        table.remove(released).unwrap();
        assert!(table.begin_release(released).is_ok());
        assert_eq!(table.begin_release(0).unwrap_err().status(), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(table.begin_dispose(0).unwrap_err().status(), MLN_STATUS_INVALID_ARGUMENT);
    }

    #[test]
    fn faults_name_what_is_wrong() {
        let table = HandleTable::<()>::new(HandleKind::Map);
        let null = table.get(0).unwrap_err();
        assert_eq!(null.status(), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(null.message(), "mln_map handle must not be null");

        let runtime = encode(HandleKind::Runtime, 0, 1);
        let wrong = table.get(runtime).unwrap_err();
        assert_eq!(wrong.status(), MLN_STATUS_INVALID_ARGUMENT);
        assert!(wrong.message().contains("mln_runtime") && wrong.message().contains("mln_map"), "{wrong}");

        let unissued = table.get(0x0200_000F_FFFF_FFFF).unwrap_err();
        assert_eq!(unissued.status(), MLN_STATUS_INVALID_ARGUMENT);
        assert!(unissued.message().contains("never created"), "{unissued}");

        let malformed = table.get(0xDEAD_BEEF_DEAD_BEEF).unwrap_err();
        assert_eq!(malformed.status(), MLN_STATUS_INVALID_ARGUMENT);
        assert_eq!(malformed.message(), "0xdeadbeefdeadbeef is not a valid mln_map handle");
    }

    #[test]
    fn an_exhausted_slot_is_retired() {
        let table = HandleTable::new(HandleKind::Map);
        let handle = table.insert(Arc::new(())).unwrap();
        table.slots.lock().slots[0].generation = MAX_GENERATION;
        let last = encode(HandleKind::Map, 0, MAX_GENERATION);
        table.remove(last).unwrap();
        assert_eq!(table.slots.lock().free, Vec::<u32>::new());
        let next = table.insert(Arc::new(())).unwrap();
        assert_eq!(index_of(next), 1);
        assert_eq!(table.get(last).unwrap_err().status(), MLN_STATUS_INVALID_STATE);
        assert_ne!(handle, next);
    }

    #[test]
    fn an_out_handle_must_start_null() {
        let mut empty = 0;
        // SAFETY: each pointer is null or to a local.
        unsafe {
            assert!(out_handle(&raw mut empty, "out_map").is_ok());
            let mut occupied = 5;
            let error = out_handle(&raw mut occupied, "out_map").unwrap_err();
            assert_eq!(error.message(), "out_map must point to the null handle");
            assert!(out_handle(core::ptr::null_mut(), "out_map").is_err());
        }
    }
}
