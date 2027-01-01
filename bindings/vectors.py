"""Construct service examples independently of the generated codecs."""

import itertools
import json
import struct

import mln


def uint(wire, value):
    while value >= 128:
        wire.append(128 | value % 128)
        value //= 128
    wire.append(value)


def is_platform(method):
    return isinstance(method["parameters"], dict) and "platform" in method["parameters"]


def vectors(schema, platform, snake, *, browser=False, notices=False):
    client = mln.Client()
    client._mailbox = 42
    client._finalize = lambda handle: None
    serial = itertools.count(130)
    variants = {}

    def available(record, member):
        requirement = schema["memberPlatforms"].get(f"{record}.{member}")
        return requirement not in (("native", "apple") if browser else ("browser",))

    def sample(ty, defaults, wire):
        """Return Python and JSON representations of the same wire value."""
        kind, arg = next(iter(ty.items())) if isinstance(ty, dict) else (ty, None)
        n = next(serial)

        if kind == "unit":
            return None, None
        if kind == "optional":
            wire.append(int(not defaults))
            if defaults:
                return (mln.UNSET, {"$absent": True}) if arg in ("json", "jsonInput") else (None, None)
            return sample(arg, defaults, wire)
        if kind in ("sequence", "defaultEmpty"):
            if defaults and kind == "defaultEmpty":
                uint(wire, 0)
                return [], []
            uint(wire, 1)
            py, js = sample(arg, defaults, wire)
            return [py], [js]
        if kind == "named":
            shape = schema["types"][arg]
            if "variants" in shape:
                choices = [
                    index
                    for index, (tag, _) in enumerate(shape["variants"])
                    if available(arg, tag)
                ]
                index = variants.get(arg, choices[0 if defaults else -1])
                uint(wire, index)
                tag, child = shape["variants"][index]
                if child is None:
                    return tag, tag
                py, js = sample(child, defaults, wire)
                return mln.Variant(tag, py), {"kind": tag, "value": js}
            fields, record = {}, {}
            for name, child in shape["fields"]:
                if not available(arg, name):
                    assert "optional" in child
                    uint(wire, 0)
                    continue
                py, js = sample(child, defaults, wire)
                if child == "defaultText" or (
                    defaults
                    and isinstance(child, dict)
                    and ("optional" in child or "defaultEmpty" in child)
                ):
                    continue
                fields["from_" if name == "from" else snake(name)] = py
                record[name] = js
            return getattr(mln, arg)(**fields), record
        if kind in ("owned", "transfer"):
            uint(wire, n)
            return getattr(mln, arg + "Handle")(client, n), {"$owner": arg, "id": n}
        if kind == "platform":
            value = next(iter(platform[arg].values()))
            uint(wire, value)
            return value, value
        if kind == "bool":
            value = not defaults
            wire.append(int(value))
            return value, value
        if kind in ("f32", "f64"):
            value = n + 0.25
            wire.extend(struct.pack("<f" if kind == "f32" else "<d", value))
            return value, value
        if kind in ("u32", "i32", "u64", "i64", "handle"):
            if kind not in ("u32", "i32"):
                n += 2**60
            value = -n if kind.startswith("i") else n
            uint(wire, 2 * n - 1 if value < 0 else n)
            return value, {"$integer": str(value)} if n > 2**53 else value
        if kind == "jsonInput":
            value = {"k": n}
            if browser:
                # mln_wire::json encoding of {"k": n}: Object(7), 1 entry, key "k", Uint(2), varint(n).
                encoded = bytearray([7, 1, 1, ord("k"), 2])
                uint(encoded, n)
                wire.append(1)
                uint(wire, len(encoded))
                wire.extend(encoded)
            else:
                data = json.dumps(value, separators=(",", ":")).encode()
                wire.append(0)
                uint(wire, len(data))
                wire.extend(data)
            return value, value
        if kind == "json":
            value = {"k": n}
            data = json.dumps(value, separators=(",", ":")).encode()
        elif kind == "bytes":
            data = value = bytes([0, 255])
        elif kind in ("string", "defaultText"):
            value = "" if kind == "defaultText" else f"地図{n}"
            data = value.encode()
        else:
            raise ValueError(ty)
        uint(wire, len(data))
        wire.extend(data)
        return value, {"$bytes": list(data)} if kind == "bytes" else value

    if notices:
        for tag, (name, _) in enumerate(schema["types"]["Notice"]["variants"]):
            if not available("Notice", name):
                continue
            events = schema["types"]["EventKind"]["variants"] if name == "runtimeEvents" else [None]
            for event, _ in enumerate(events):
                variants = {"Notice": tag, "EventKind": event}
                message = bytearray()
                _, value = sample({"named": "Notice"}, False, message)
                # Unsolicited envelope with zero status, generations and diagnostic.
                envelope = bytearray(6)
                uint(envelope, len(message))
                yield envelope + message + bytes(1), value
        return

    for method in schema["methods"]:
        receiver = method["receiver"]
        owner = (
            client if receiver in ("Global", "Mailbox") else getattr(mln, receiver + "Handle")(client, 42)
        )
        for defaults in (False,) if method["input"] == "unit" else (False, True):
            request, reply = bytearray(), bytearray()
            value, js = sample(method["input"], defaults, request)
            output, result = sample(method["output"], False, reply)
            params = method["parameters"]
            args = [] if method["input"] == "unit" or defaults and params == "options" else [value]
            if isinstance(params, dict) and "positional" in params:
                args = list(vars(value).values())
                if defaults:
                    args = args[: params["positional"]["required"]]
            if method["payload"]:
                args.append(b"{}")
            if is_platform(method):
                args.append(mln.RenderInput(1))

            def capture(opcode, handle, value=None, payload=b"", graphics=None, *, parent=None):
                assert opcode == method["opcode"], method["name"]
                assert handle == {"Global": None, "Mailbox": 42}.get(receiver, owner)
                assert payload == (b"{}" if method["payload"] else b"")
                assert bool(graphics) == bool(is_platform(method))
                desc = mln._methods[opcode]
                data = bytearray()
                mln._write(data, desc["input"], value, [])
                if not browser:
                    assert data == request, method["name"]
                decoded = mln._Reader(client, reply, parent).finish(desc["output"])
                return decoded

            client._call = capture
            decoded = getattr(owner, snake(method["member"]))(*args)
            assert normalize(decoded) == normalize(output), method["name"]
            yield dict(
                method=method,
                defaults=defaults,
                input=js,
                request=list(request),
                reply=list(reply),
                result=result,
            )


def normalize(value):
    if isinstance(value, mln._Owner):
        return type(value), value.id
    if isinstance(value, list):
        return [normalize(x) for x in value]
    if hasattr(value, "__dataclass_fields__"):
        return type(value), {k: normalize(v) for k, v in vars(value).items()}
    return value


def zig_cases(schema, cases, snake, notices):
    def string(data):
        return '"' + "".join(f"\\x{byte:02x}" for byte in data) + '"'

    def literal(ty, value):
        kind, arg = next(iter(ty.items())) if isinstance(ty, dict) else (ty, None)
        if kind == "named":
            shape = schema["types"][arg]
            if "fields" in shape:
                return (
                    ".{"
                    + ",".join(
                        f'.@"{snake(k)}"={literal(t, value[k])}' for k, t in shape["fields"] if k in value
                    )
                    + "}"
                )
            tag = value if isinstance(value, str) else value["kind"]
            tags = dict(shape["variants"])
            if not any(tags.values()):
                return f'.@"{snake(tag)}"'
            data = literal(tags[tag], value["value"]) if tags[tag] else "{}"
            return '.{.@"' + snake(tag) + '"=' + data + "}"
        if kind == "optional":
            if value is None or value == {"$absent": True}:
                return "null"
            return literal(arg, value)
        if kind in ("sequence", "defaultEmpty"):
            return "&.{" + ",".join(literal(arg, item) for item in value) + "}"
        if kind == "jsonInput":
            return ".{.text=" + string(json.dumps(value, separators=(",", ":")).encode()) + "}"
        if kind == "json":
            value = json.dumps(value, separators=(",", ":"))
        if kind == "bytes":
            return ".{.data=" + string(value["$bytes"]) + "}"
        if kind in ("string", "json", "defaultText"):
            return string(value.encode())
        if kind == "transfer":
            moves.append(value)
            return f"&moved{len(moves)}"
        if isinstance(value, dict):
            return value["$integer"]
        return str(value).lower()

    def verify(ty, value, expr):
        kind, arg = next(iter(ty.items())) if isinstance(ty, dict) else (ty, None)
        if kind == "unit":
            yield f"_ = {expr};"
        elif kind == "named":
            shape = schema["types"][arg]
            if "fields" in shape:
                for key, child in shape["fields"]:
                    if schema["memberPlatforms"].get(f"{arg}.{key}") != "browser":
                        yield from verify(child, value.get(key, ""), f'{expr}.@"{snake(key)}"')
            else:
                tag = value if isinstance(value, str) else value["kind"]
                yield f'try std.testing.expect({expr} == .@"{snake(tag)}");'
                child = dict(shape["variants"])[tag]
                if child:
                    yield from verify(child, value["value"], f'{expr}.@"{snake(tag)}"')
        elif kind == "optional":
            if value is None or value == {"$absent": True}:
                yield f"try std.testing.expect({expr} == null);"
            else:
                yield from verify(arg, value, expr + ".?")
        elif kind in ("sequence", "defaultEmpty"):
            seq = f"items{next(serial)}"
            yield f"var {seq}={expr};"
            for item in value:
                child = f"item{next(serial)}"
                yield f"const {child}=(try {seq}.next()).?;"
                yield from verify(arg, item, child)
            yield f"try std.testing.expect(try {seq}.next()==null);"
        elif kind == "owned":
            yield f"try std.testing.expect({expr}.id=={value['id']} and {expr}.client==&client);"
        elif kind == "bytes":
            yield f'try std.testing.expectEqualSlices(u8,{string(value["$bytes"])},{expr}.data);'
        elif kind in ("json", "string", "defaultText"):
            yield f"try std.testing.expectEqualSlices(u8,{literal(ty, value)},{expr});"
        else:
            yield f"try std.testing.expect({expr}=={literal(ty, value)});"

    yield 'test "wire field order and native variant tags" {'
    yield "inline for (.{mln.Input, mln.View}) |types| {"
    for name, shape in schema["types"].items():
        yield f'if (@hasDecl(types, "{name}")) {{'
        if "fields" in shape:
            for index, (key, _) in enumerate(shape["fields"]):
                if schema["memberPlatforms"].get(f"{name}.{key}") == "browser":
                    yield f'try std.testing.expect(!@hasField(types.{name}, "{snake(key)}"));'
                else:
                    yield f'try std.testing.expectEqualStrings("{snake(key)}", std.meta.fieldNames(types.{name})[{index}]);'
        else:
            tag_type = f"types.{name}"
            if any(t for _, t in shape["variants"]):
                tag_type = f"std.meta.Tag({tag_type})"
            for index, (key, _) in enumerate(shape["variants"]):
                if schema["memberPlatforms"].get(f"{name}.{key}") != "browser":
                    yield f'try std.testing.expectEqual({index}, @backingInt(@as({tag_type}, .@"{snake(key)}")));'
        yield "}"
    yield "} }"

    serial = itertools.count()
    batch = bytearray()
    uint(batch, len(notices))
    for envelope, _ in notices:
        batch.extend(envelope)
    yield 'test "drain all notice and event variants in order" {'
    yield f'var client = mln.Client{{.mailbox=42}}; mailbox = {string(batch)};'
    yield 'var batch = try client.drain();'
    for _, notice in notices:
        yield '{ const value = try (try batch.next()).?.notice();'
        yield from verify({"named": "Notice"}, notice, "value")
        yield '}'
    yield 'try std.testing.expect(try batch.next() == null); }'

    for case in cases:
        m = case["method"]
        receiver = m["receiver"]
        target = "client" if receiver in ("Global", "Mailbox") else "owner"
        ready = ",.ready=undefined" if schema["owners"].get(receiver, {}).get("ready") else ""
        moves = []
        args = [] if m["input"] == "unit" else [literal(m["input"], case["input"])]
        if m["payload"]:
            args.append('"{}"')
        if is_platform(m):
            args.append("&.{}")
        future = m["execution"] != "sync"
        payload = "{}" if m["payload"] else ""
        yield f'''test "{m["name"]} defaults={case["defaults"]}" {{
    var client = mln.Client{{.mailbox=42}};
    defer client.deinit();
    called = false;
    expected = .{{.opcode={m["opcode"]},.handle={0 if receiver == "Global" else 42},
        .request={string(case["request"])},.reply={string(case["reply"])},.payload="{payload}",
        .async_call={str(future).lower()},.graphics={str(bool(is_platform(m))).lower()},.creates={str(bool(m["immediate"])).lower()}}};'''
        if target == "owner":
            yield f"var owner = mln.{receiver}{{.client=&client,.id=42{ready}}};"
        for i, item in enumerate(moves, 1):
            yield f"var moved{i} = mln.{item['$owner']}{{.client=&client,.id={item['id']}}};"
        call = f"try {target}.{m['member']}({','.join(args)})"
        if future:
            yield f"const result = {call};"
            if m["immediate"]:
                yield "try std.testing.expect(result.id == 43);"
            ticket = "result.ready" if m["immediate"] else "result"
            yield f"""const decoded = try {ticket}.result(.{{.client=&client,.envelope=.{{.opcode=expected.opcode,.correlation=1,
                .generation=17,.render_update_generation=19,.message=.{{.data=expected.reply}},.status=0,.diagnostic="",.payload_size=0}},.payload=""}});"""
        elif m["output"] == "unit":
            yield f"{call};"
        else:
            yield f"const decoded = {call};"
        if m["result"] in ("completion", "ready"):
            yield "try std.testing.expect(decoded.generation==17 and decoded.render_update_generation==19);"
            if m["output"] != "unit":
                yield from verify(m["output"], case["result"], "decoded.value")
        elif m["result"] == "optionalBulk":
            yield from verify(m["output"]["optional"], case["result"], "decoded.?.value")
        elif m["output"] != "unit":
            yield from verify(
                m["output"], case["result"], "decoded.value" if m["result"] == "bulk" else "decoded"
            )
        if m["consumes"]:
            yield "try std.testing.expect(owner.id == 0);"
        for i in range(1, len(moves) + 1):
            yield f"try std.testing.expect(moved{i}.id == 0);"
        yield "try std.testing.expect(called); }"
