use super::{GuestOp, HostOp};

/// Every host opcode reads back from its number, a number reads as the
/// opcode it is the number of, and 0 is none.
#[kani::proof]
fn a_host_opcode_is_the_one_its_number_names() {
    let op: HostOp = kani::any();
    assert!(HostOp::from_u32(op.as_u32()) == Some(op));
    let raw: u32 = kani::any();
    if let Some(op) = HostOp::from_u32(raw) {
        assert!(op.as_u32() == raw && raw != 0);
    }
}

/// Every guest opcode reads back from its number, a number reads as the
/// opcode it is the number of, and 0 is none.
#[kani::proof]
fn a_guest_opcode_is_the_one_its_number_names() {
    let op: GuestOp = kani::any();
    assert!(GuestOp::from_u32(op.as_u32()) == Some(op));
    let raw: u32 = kani::any();
    if let Some(op) = GuestOp::from_u32(raw) {
        assert!(op.as_u32() == raw && raw != 0);
    }
}
