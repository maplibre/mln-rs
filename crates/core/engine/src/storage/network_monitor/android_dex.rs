//! Minimal DEX v035 builder for Android's `ConnectivityManager.NetworkCallback`
//! bridge class.
//!
//! Android's `ConnectivityManager.registerDefaultNetworkCallback` requires a
//! concrete subclass of `android.net.ConnectivityManager$NetworkCallback` (not
//! an interface, so `java.lang.reflect.Proxy` cannot implement it). Emitting
//! the ~650-byte DEX in Rust lets `InMemoryDexClassLoader` (API 26+) load the
//! class without shipping an external AAR or checking a binary `.dex` blob into
//! the repository.
//!
//! The emitted class is equivalent to:
//! ```java
//! package org.maplibre.mln;
//!
//! import android.net.ConnectivityManager;
//! import android.net.Network;
//!
//! public final class NetworkCallbackBridge extends ConnectivityManager.NetworkCallback {
//!     private final long id;
//!
//!     public NetworkCallbackBridge(long id) {
//!         super();
//!         this.id = id;
//!     }
//!
//!     @Override public native void onAvailable(Network network);
//!     @Override public native void onLost(Network network);
//! }
//! ```

#[cfg(target_os = "android")]
pub(crate) const BRIDGE_CLASS_NAME: &str = "org.maplibre.mln.NetworkCallbackBridge";

const DEX_MAGIC: &[u8; 8] = b"dex\n035\0";
const HEADER_SIZE: u32 = 0x70;
const ENDIAN_CONSTANT: u32 = 0x1234_5678;
const NO_INDEX: u32 = 0xFFFF_FFFF;

// DEX access flags.
const ACC_PUBLIC: u32 = 0x0001;
const ACC_PRIVATE: u32 = 0x0002;
const ACC_FINAL: u32 = 0x0010;
const ACC_NATIVE: u32 = 0x0100;
const ACC_CONSTRUCTOR: u32 = 0x0001_0000;

// DEX map_item type codes.
const TYPE_HEADER_ITEM: u16 = 0x0000;
const TYPE_STRING_ID_ITEM: u16 = 0x0001;
const TYPE_TYPE_ID_ITEM: u16 = 0x0002;
const TYPE_PROTO_ID_ITEM: u16 = 0x0003;
const TYPE_FIELD_ID_ITEM: u16 = 0x0004;
const TYPE_METHOD_ID_ITEM: u16 = 0x0005;
const TYPE_CLASS_DEF_ITEM: u16 = 0x0006;
const TYPE_MAP_LIST: u16 = 0x1000;
const TYPE_TYPE_LIST: u16 = 0x1001;
const TYPE_CLASS_DATA_ITEM: u16 = 0x2000;
const TYPE_CODE_ITEM: u16 = 0x2001;
const TYPE_STRING_DATA_ITEM: u16 = 0x2002;

/// Builds a valid DEX v035 byte vector defining
/// `org.maplibre.mln.NetworkCallbackBridge`.
pub(crate) fn build_network_callback_dex() -> Vec<u8> {
    // Strings in strict UTF-16 lexicographical order.
    const STRINGS: [&str; 11] = [
        "<init>",
        "J",
        "Landroid/net/ConnectivityManager$NetworkCallback;",
        "Landroid/net/Network;",
        "Lorg/maplibre/mln/NetworkCallbackBridge;",
        "V",
        "VJ",
        "VL",
        "id",
        "onAvailable",
        "onLost",
    ];
    const STR_INIT: u32 = 0;
    const STR_J: u32 = 1;
    const STR_SUPER: u32 = 2;
    const STR_NETWORK: u32 = 3;
    const STR_BRIDGE: u32 = 4;
    const STR_V: u32 = 5;
    const STR_VJ: u32 = 6;
    const STR_VL: u32 = 7;
    const STR_ID: u32 = 8;
    const STR_ON_AVAILABLE: u32 = 9;
    const STR_ON_LOST: u32 = 10;

    // Types in strict string_idx order.
    const TYPES: [u32; 5] = [STR_J, STR_SUPER, STR_NETWORK, STR_BRIDGE, STR_V];
    const TYPE_J: u16 = 0;
    const TYPE_SUPER: u16 = 1;
    const TYPE_NETWORK: u16 = 2;
    const TYPE_BRIDGE: u16 = 3;
    const TYPE_V: u32 = 4;

    // Fixed section offsets.
    let string_ids_off = HEADER_SIZE;
    let type_ids_off = string_ids_off + (STRINGS.len() as u32) * 4;
    let proto_ids_off = type_ids_off + (TYPES.len() as u32) * 4;
    let field_ids_off = proto_ids_off + 3 * 12;
    let method_ids_off = field_ids_off + 8;
    let class_defs_off = method_ids_off + 4 * 8;
    let data_off = class_defs_off + 32;

    // Start writing the data section into `data`, tracking offsets relative to
    // the file start (`data_off + data.len()`).
    let mut data = Vec::new();
    let mut map_items: Vec<(u16, u32, u32)> = vec![
        (TYPE_HEADER_ITEM, 1, 0),
        (TYPE_STRING_ID_ITEM, STRINGS.len() as u32, string_ids_off),
        (TYPE_TYPE_ID_ITEM, TYPES.len() as u32, type_ids_off),
        (TYPE_PROTO_ID_ITEM, 3, proto_ids_off),
        (TYPE_FIELD_ID_ITEM, 1, field_ids_off),
        (TYPE_METHOD_ID_ITEM, 4, method_ids_off),
        (TYPE_CLASS_DEF_ITEM, 1, class_defs_off),
    ];

    // 1. code_item for NetworkCallbackBridge.<init>(J)V (4-byte aligned).
    let code_off = data_off + data.len() as u32;
    map_items.push((TYPE_CODE_ITEM, 1, code_off));
    push_u16(&mut data, 3); // registers_size: v0 = this, v1..v2 = long id
    push_u16(&mut data, 3); // ins_size
    push_u16(&mut data, 1); // outs_size
    push_u16(&mut data, 0); // tries_size
    push_u32(&mut data, 0); // debug_info_off
    push_u32(&mut data, 6); // insns_size (6 x 16-bit code units)
    // invoke-direct {v0}, Landroid/net/ConnectivityManager$NetworkCallback;-><init>()V (method@0)
    push_u16(&mut data, 0x1070);
    push_u16(&mut data, 0);
    push_u16(&mut data, 0x0000);
    // iput-wide v1, v0, Lorg/maplibre/mln/NetworkCallbackBridge;->id:J (field@0)
    push_u16(&mut data, 0x015a);
    push_u16(&mut data, 0);
    // return-void
    push_u16(&mut data, 0x000e);

    // 2. type_list items for (J)V and (Landroid/net/Network;)V (4-byte aligned).
    pad4(&mut data);
    let type_list_j_off = data_off + data.len() as u32;
    map_items.push((TYPE_TYPE_LIST, 2, type_list_j_off));
    push_u32(&mut data, 1);
    push_u16(&mut data, TYPE_J);
    pad4(&mut data);
    let type_list_network_off = data_off + data.len() as u32;
    push_u32(&mut data, 1);
    push_u16(&mut data, TYPE_NETWORK);
    pad4(&mut data);

    // 3. string_data_item entries (1-byte aligned).
    let string_data_section_off = data_off + data.len() as u32;
    map_items.push((TYPE_STRING_DATA_ITEM, STRINGS.len() as u32, string_data_section_off));
    let mut string_data_offs = [0u32; STRINGS.len()];
    for (i, s) in STRINGS.iter().enumerate() {
        string_data_offs[i] = data_off + data.len() as u32;
        push_uleb128(&mut data, s.len() as u32);
        data.extend_from_slice(s.as_bytes());
        data.push(0);
    }

    // 4. class_data_item (1-byte aligned).
    let class_data_off = data_off + data.len() as u32;
    map_items.push((TYPE_CLASS_DATA_ITEM, 1, class_data_off));
    push_uleb128(&mut data, 0); // static_fields_size
    push_uleb128(&mut data, 1); // instance_fields_size
    push_uleb128(&mut data, 1); // direct_methods_size
    push_uleb128(&mut data, 2); // virtual_methods_size
    // instance_field[0]: field@0 (id: J), private final
    push_uleb128(&mut data, 0);
    push_uleb128(&mut data, ACC_PRIVATE | ACC_FINAL);
    // direct_method[0]: method@1 (<init>(J)V), public constructor
    push_uleb128(&mut data, 1);
    push_uleb128(&mut data, ACC_PUBLIC | ACC_CONSTRUCTOR);
    push_uleb128(&mut data, code_off);
    // virtual_method[0]: method@2 (onAvailable), public native
    push_uleb128(&mut data, 2);
    push_uleb128(&mut data, ACC_PUBLIC | ACC_NATIVE);
    push_uleb128(&mut data, 0);
    // virtual_method[1]: method@3 (onLost, diff = 1), public native
    push_uleb128(&mut data, 1);
    push_uleb128(&mut data, ACC_PUBLIC | ACC_NATIVE);
    push_uleb128(&mut data, 0);

    // 5. map_list (4-byte aligned).
    pad4(&mut data);
    let map_off = data_off + data.len() as u32;
    map_items.push((TYPE_MAP_LIST, 1, map_off));
    push_u32(&mut data, map_items.len() as u32);
    for &(kind, size, offset) in &map_items {
        push_u16(&mut data, kind);
        push_u16(&mut data, 0);
        push_u32(&mut data, size);
        push_u32(&mut data, offset);
    }

    let data_size = data.len() as u32;
    let file_size = data_off + data_size;

    let mut dex = Vec::with_capacity(file_size as usize);
    // Header (112 bytes; checksum and signature are filled in last).
    dex.extend_from_slice(DEX_MAGIC);
    push_u32(&mut dex, 0); // checksum placeholder [8..12]
    dex.extend_from_slice(&[0u8; 20]); // SHA-1 placeholder [12..32]
    push_u32(&mut dex, file_size);
    push_u32(&mut dex, HEADER_SIZE);
    push_u32(&mut dex, ENDIAN_CONSTANT);
    push_u32(&mut dex, 0); // link_size
    push_u32(&mut dex, 0); // link_off
    push_u32(&mut dex, map_off);
    push_u32(&mut dex, STRINGS.len() as u32);
    push_u32(&mut dex, string_ids_off);
    push_u32(&mut dex, TYPES.len() as u32);
    push_u32(&mut dex, type_ids_off);
    push_u32(&mut dex, 3);
    push_u32(&mut dex, proto_ids_off);
    push_u32(&mut dex, 1);
    push_u32(&mut dex, field_ids_off);
    push_u32(&mut dex, 4);
    push_u32(&mut dex, method_ids_off);
    push_u32(&mut dex, 1);
    push_u32(&mut dex, class_defs_off);
    push_u32(&mut dex, data_size);
    push_u32(&mut dex, data_off);

    // string_ids
    for off in string_data_offs {
        push_u32(&mut dex, off);
    }
    // type_ids
    for str_idx in TYPES {
        push_u32(&mut dex, str_idx);
    }
    // proto_ids: ()V, (J)V, (Landroid/net/Network;)V
    for (shorty, ret, params_off) in
        [(STR_V, TYPE_V, 0), (STR_VJ, TYPE_V, type_list_j_off), (STR_VL, TYPE_V, type_list_network_off)]
    {
        push_u32(&mut dex, shorty);
        push_u32(&mut dex, ret);
        push_u32(&mut dex, params_off);
    }
    // field_ids: Bridge.id: J
    push_u16(&mut dex, TYPE_BRIDGE);
    push_u16(&mut dex, TYPE_J);
    push_u32(&mut dex, STR_ID);
    // method_ids (sorted by class_idx, name_idx, proto_idx):
    // 0: NetworkCallback.<init>()V
    // 1: Bridge.<init>(J)V
    // 2: Bridge.onAvailable(Network)V
    // 3: Bridge.onLost(Network)V
    for (class_idx, proto_idx, name_idx) in [
        (TYPE_SUPER, 0u16, STR_INIT),
        (TYPE_BRIDGE, 1, STR_INIT),
        (TYPE_BRIDGE, 2, STR_ON_AVAILABLE),
        (TYPE_BRIDGE, 2, STR_ON_LOST),
    ] {
        push_u16(&mut dex, class_idx);
        push_u16(&mut dex, proto_idx);
        push_u32(&mut dex, name_idx);
    }
    // class_defs: public final class NetworkCallbackBridge extends NetworkCallback
    push_u32(&mut dex, u32::from(TYPE_BRIDGE));
    push_u32(&mut dex, ACC_PUBLIC | ACC_FINAL);
    push_u32(&mut dex, u32::from(TYPE_SUPER));
    push_u32(&mut dex, 0); // interfaces_off
    push_u32(&mut dex, NO_INDEX); // source_file_idx
    push_u32(&mut dex, 0); // annotations_off
    push_u32(&mut dex, class_data_off);
    push_u32(&mut dex, 0); // static_values_off

    // Data section
    dex.extend_from_slice(&data);

    // Fill SHA-1 signature over [32..] and Adler-32 checksum over [12..].
    let digest = sha1(&dex[32..]);
    dex[12..32].copy_from_slice(&digest);
    let checksum = adler32(&dex[12..]);
    dex[8..12].copy_from_slice(&checksum.to_le_bytes());

    dex
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_uleb128(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn pad4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

/// FIPS 180-4 SHA-1 for the DEX header signature.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdcu32),
                _ => (b ^ c ^ d, 0xca62_c1d6u32),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dex_header_sizes_and_checksums_are_consistent() {
        let dex = build_network_callback_dex();
        assert_eq!(&dex[0..8], DEX_MAGIC);
        let file_size = u32::from_le_bytes(dex[32..36].try_into().unwrap());
        assert_eq!(file_size as usize, dex.len());
        assert_eq!(file_size % 4, 0);
        let header_size = u32::from_le_bytes(dex[36..40].try_into().unwrap());
        assert_eq!(header_size, HEADER_SIZE);
        let checksum = u32::from_le_bytes(dex[8..12].try_into().unwrap());
        assert_eq!(checksum, adler32(&dex[12..]));
        assert_eq!(&dex[12..32], &sha1(&dex[32..]));
    }

    #[test]
    fn sha1_matches_rfc_test_vector() {
        assert_eq!(
            sha1(b"abc"),
            [
                0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50, 0xc2, 0x6c, 0x9c,
                0xd0, 0xd8, 0x9d,
            ]
        );
    }
}
