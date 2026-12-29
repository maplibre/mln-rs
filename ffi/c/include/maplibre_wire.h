// Wire primitives for the header-only C client. No domain types cross the ABI.
#ifndef MAPLIBRE_WIRE_H
#define MAPLIBRE_WIRE_H

#include <stdlib.h>
#include <string.h>

#include "maplibre_native_c/rpc.h"

/**
 * Zero-initialize one client per concurrent call. Never copy it. Strings and
 * sequences borrow the reply until the next call or mln_rpc_close(). Handles
 * belong to the caller and remain valid independently of the client.
 */
typedef struct mln_rpc_client {
  mln_reply reply;
  uint8_t* data;
  size_t length;
  size_t capacity;
} mln_rpc_client;

static inline void mln_rpc_close(mln_rpc_client* client) {
  mln_reply_free(&client->reply);
  free(client->data);
  client->data = NULL;
  client->length = client->capacity = 0;
}

static inline bool mln_wire_append(
  mln_rpc_client* c, const void* data, size_t size
) {
  if (!size) return true;
  if (!data || size > SIZE_MAX - c->length) return false;
  const size_t end = c->length + size;
  if (end > c->capacity) {
    size_t capacity = c->capacity ? c->capacity : 64;
    while (capacity < end && capacity <= SIZE_MAX / 2) capacity *= 2;
    if (capacity < end) capacity = end;
    uint8_t* next = (uint8_t*)realloc(c->data, capacity);
    if (!next) return false;
    c->data = next;
    c->capacity = capacity;
  }
  memcpy(c->data + c->length, data, size);
  c->length = end;
  return true;
}

/** Encode a single unsigned varint into caller storage of at least ten bytes.
 */
static inline size_t mln_wire_encode_u64(uint8_t data[10], uint64_t value) {
  size_t length = 0;
  do {
    const uint8_t byte = (uint8_t)(value & 127);
    value >>= 7;
    data[length++] = (uint8_t)(byte | (value ? 128 : 0));
  } while (value);
  return length;
}

static inline bool mln_wire_write_u64(mln_rpc_client* c, uint64_t value) {
  uint8_t data[10];
  const size_t length = mln_wire_encode_u64(data, value);
  return mln_wire_append(c, data, length);
}

static inline bool mln_wire_write_i64(mln_rpc_client* c, int64_t value) {
  return mln_wire_write_u64(c, ((uint64_t)value << 1) ^ (uint64_t)-(value < 0));
}

static inline bool mln_wire_write_f32(mln_rpc_client* c, float value) {
  uint32_t bits;
  memcpy(&bits, &value, sizeof(bits));
  uint8_t bytes[4];
  for (unsigned i = 0; i < 4; ++i) bytes[i] = (uint8_t)(bits >> (8 * i));
  return mln_wire_append(c, bytes, sizeof(bytes));
}

static inline bool mln_wire_write_f64(mln_rpc_client* c, double value) {
  uint64_t bits;
  memcpy(&bits, &value, sizeof(bits));
  uint8_t bytes[8];
  for (unsigned i = 0; i < 8; ++i) bytes[i] = (uint8_t)(bits >> (8 * i));
  return mln_wire_append(c, bytes, sizeof(bytes));
}

static inline bool mln_wire_write_string(
  mln_rpc_client* c, mln_buffer_view value
) {
  return mln_wire_write_u64(c, value.size) &&
         mln_wire_append(c, value.data, value.size);
}

/** Encoding of a JSON input carried in an RPC message. */
typedef enum mln_json_encoding {
  MLN_JSON_TEXT = 0,
  MLN_JSON_WIRE = 1,
} mln_json_encoding;

/** A JSON value or document: UTF-8 text (`MLN_JSON_TEXT`, default 0) or
 * `mln_wire::json` binary bytes (`MLN_JSON_WIRE`). */
typedef struct mln_json_value {
  uint8_t encoding;
  mln_buffer_view bytes;
} mln_json_value;

static inline mln_json_value mln_json_text(mln_buffer_view text) {
  return (mln_json_value){.encoding = MLN_JSON_TEXT, .bytes = text};
}

static inline mln_json_value mln_json_cstr(const char* text) {
  return (mln_json_value){
    .encoding = MLN_JSON_TEXT,
    .bytes = {.data = (const uint8_t*)text, .size = text ? strlen(text) : 0},
  };
}

static inline mln_json_value mln_json_wire(mln_buffer_view wire) {
  return (mln_json_value){.encoding = MLN_JSON_WIRE, .bytes = wire};
}

#define MLN_JSON_LITERAL(lit)                                          \
  ((mln_json_value){                                                   \
    .encoding = MLN_JSON_TEXT,                                         \
    .bytes = {.data = (const uint8_t*)(lit), .size = sizeof(lit) - 1}, \
  })

static inline bool mln_wire_write_json_input(
  mln_rpc_client* c, mln_json_value value
) {
  return mln_wire_write_u64(c, value.encoding) &&
         mln_wire_write_string(c, value.bytes);
}

typedef struct mln_wire_reader {
  const uint8_t* data;
  size_t length;
} mln_wire_reader;

/** The validated wire bytes of count items. Read each item from items
 * with its generated reader before reusing or freeing the reply. */
typedef struct mln_wire_sequence {
  mln_wire_reader items;
  size_t count;
} mln_wire_sequence;

/** Consume one envelope's bulk bytes from a reader over reply.payload. */
static inline bool mln_wire_take_payload(
  mln_wire_reader* payload, uint64_t length, mln_buffer_view* out
) {
  if (length > payload->length) return false;
  out->data = length ? payload->data : NULL;
  out->size = (size_t)length;
  if (length) payload->data += length;
  payload->length -= (size_t)length;
  return true;
}

static inline bool mln_wire_read_f32(mln_wire_reader* r, float* value) {
  if (r->length < 4) return false;
  uint32_t bits = 0;
  for (unsigned i = 0; i < 4; ++i) bits |= (uint32_t)r->data[i] << (8 * i);
  memcpy(value, &bits, sizeof(bits));
  r->data += 4;
  r->length -= 4;
  return true;
}

static inline bool mln_wire_read_f64(mln_wire_reader* r, double* value) {
  if (r->length < 8) return false;
  uint64_t bits = 0;
  for (unsigned i = 0; i < 8; ++i) bits |= (uint64_t)r->data[i] << (8 * i);
  memcpy(value, &bits, sizeof(bits));
  r->data += 8;
  r->length -= 8;
  return true;
}

static inline bool mln_wire_read_u64(mln_wire_reader* r, uint64_t* value) {
  uint64_t bits = 0;
  for (unsigned shift = 0; shift <= 63 && r->length; shift += 7) {
    --r->length;
    const uint8_t byte = *r->data++;
    if (shift == 63 && byte > 1) return false;
    bits |= (uint64_t)(byte & 127) << shift;
    if (byte < 128) {
      *value = bits;
      return true;
    }
  }
  return false;
}

static inline bool mln_wire_discard_owned(
  mln_wire_reader* r, uint64_t* handle
) {
  if (!mln_wire_read_u64(r, handle)) return false;
  if (*handle) mln_handle_dispose(*handle, NULL);
  return true;
}

static inline bool mln_wire_read_u32(mln_wire_reader* r, uint32_t* value) {
  uint64_t bits;
  if (!mln_wire_read_u64(r, &bits) || bits > UINT32_MAX) return false;
  *value = (uint32_t)bits;
  return true;
}

static inline bool mln_wire_read_i64(mln_wire_reader* r, int64_t* value) {
  uint64_t n;
  if (!mln_wire_read_u64(r, &n)) return false;
  *value = (int64_t)(n >> 1) ^ -(int64_t)(n & 1);
  return true;
}

static inline bool mln_wire_read_i32(mln_wire_reader* r, int32_t* value) {
  uint32_t n;
  if (!mln_wire_read_u32(r, &n)) return false;
  *value = (int32_t)(n >> 1) ^ -(int32_t)(n & 1);
  return true;
}

static inline bool mln_wire_read_bool(mln_wire_reader* r, bool* value) {
  if (!r->length || *r->data > 1) return false;
  --r->length;
  *value = *r->data++ != 0;
  return true;
}

static inline bool mln_wire_read_string(
  mln_wire_reader* r, mln_buffer_view* value
) {
  uint64_t size;
  if (!mln_wire_read_u64(r, &size) || size > r->length) return false;
  value->data = r->data;
  value->size = (size_t)size;
  r->data += size;
  r->length -= (size_t)size;
  return true;
}

#endif  // MAPLIBRE_WIRE_H
