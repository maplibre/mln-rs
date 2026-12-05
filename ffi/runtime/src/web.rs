//! The JavaScript objects that a browser host lends the library, by the IDs
//! that [`WebObject`]s carry: a table of the instance's, which the adapter
//! fills as the host hands it objects.

use mln_style::error::Error;
use wasm_bindgen::JsValue;

use crate::vocab::WebObject;

/// The objects, by ID; ID `index + 1` is at `index`.
struct Table {
    objects: Vec<Option<JsValue>>,
    free: Vec<u32>,
}

thread_local! {
    #[expect(clippy::disallowed_types, reason = "thread-local !Send JS object table on single-threaded wasm32")]
    static TABLE: std::cell::RefCell<Table> =
        const { std::cell::RefCell::new(Table { objects: Vec::new(), free: Vec::new() }) };
}

/// Puts `value` in the table, and returns its ID, which [`release`] frees.
#[must_use]
pub fn insert(value: JsValue) -> u32 {
    TABLE.with(|table| {
        let mut table = table.borrow_mut();
        if let Some(id) = table.free.pop() {
            table.objects[id as usize - 1] = Some(value);
            id
        } else {
            table.objects.push(Some(value));
            table.objects.len() as u32
        }
    })
}

/// The object of `id`, if it names one.
#[must_use]
pub fn get(id: u32) -> Option<JsValue> {
    let index = (id as usize).checked_sub(1)?;
    TABLE.with(|table| table.borrow().objects.get(index).cloned().flatten())
}

/// Frees `id`, if it names an object.
pub fn release(id: u32) {
    let Some(index) = (id as usize).checked_sub(1) else { return };
    TABLE.with(|table| {
        let mut table = table.borrow_mut();
        if table.objects.get_mut(index).and_then(Option::take).is_some() {
            table.free.push(id);
        }
    });
}

/// The object that `object` names.
///
/// # Errors
///
/// Fails with `ErrorKind::InvalidArgument` when the table holds no object of
/// its ID.
pub fn object(object: WebObject) -> Result<JsValue, Error> {
    get(object.get()).ok_or_else(|| Error::invalid_argument(format!("web object {} names no object", object.get())))
}
