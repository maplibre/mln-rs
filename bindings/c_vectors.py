"""Call the C client with typed arguments and check its borrowed replies."""

import itertools
import json

from vectors import is_platform


def c_cases(schema, cases, snake, header, notices):
    def symbol(ty):
        if isinstance(ty, str):
            return {"bytes": "vec_u8", "json": "string", "jsonInput": "json_input", "defaultText": "string"}.get(ty, ty)
        kind, item = next(iter(ty.items()))
        if kind == "named":
            return snake(item)
        if kind in ("handle", "owned", "transfer", "platform"):
            return "u32" if kind == "platform" else "u64"
        return ("option_" if kind == "optional" else "vec_") + symbol(item)

    def codec(ty):
        return "string" if ty == "bytes" else symbol(ty)

    def c_type(ty, read=False):
        name = codec(ty)
        if read and name.startswith("vec_"):
            return "mln_wire_sequence"
        if read and f"}} mln_view_{name};" in header:
            return f"mln_view_{name}"
        return {
            "string": "mln_buffer_view", "json_input": "mln_json_value", "bool": "bool", "u32": "uint32_t", "u64": "uint64_t",
            "i32": "int32_t", "i64": "int64_t", "f32": "float", "f64": "double",
        }.get(name, "mln_msg_" + name)

    def blob(data):
        return 'BYTES("' + "".join(f"\\x{b:02x}" for b in data) + '")'

    def literal(ty, value):
        if ty == "jsonInput":
            return f"mln_json_text({blob(json.dumps(value, separators=(',', ':')).encode())})"
        if ty == "json":
            value = json.dumps(value, separators=(",", ":"))
        if ty in ("string", "json", "defaultText", "bytes"):
            return blob(value["$bytes"] if ty == "bytes" else value.encode())
        if isinstance(value, dict):
            value = value.get("$integer", value.get("id"))
        return str(value).lower()

    # Use the same walk to initialize input fields and assert output fields.
    def visit(ty, value, expr, read):
        kind, arg = next(iter(ty.items())) if isinstance(ty, dict) else (ty, None)

        def assign(rhs):
            return f"assert({expr} == {rhs});" if read else f"{expr} = {rhs};"

        if kind == "named":
            shape = schema["types"][arg]
            if "fields" in shape:
                for key, child in shape["fields"]:
                    if key in value or read:
                        yield from visit(child, value.get(key, "" if child == "defaultText" else None), f"{expr}.{snake(key)}", read)
            else:
                key = value if isinstance(value, str) else value["kind"]
                tags = dict(shape["variants"])
                field = ".kind" if any(tags.values()) else ""
                yield from visit("u32", list(tags).index(key), expr + field, read)
                if tags[key]:
                    yield from visit(tags[key], value["value"], f"{expr}.data.{snake(key)}_value", read)
        elif kind == "optional":
            present = value is not None and value != {"$absent": True}
            yield from visit("bool", present, expr + ".present", read)
            if present:
                yield from visit(arg, value, expr + ".value", read)
        elif kind in ("sequence", "defaultEmpty"):
            yield from visit("u64", len(value), expr + ".count", read)
            if read:
                for item in value:
                    name = f"item{next(serial)}"
                    yield f"{c_type(arg, True)} {name};"
                    yield f"assert(mln_wire_read_{codec(arg)}(&{expr}.items, &{name}));"
                    yield from visit(arg, item, name, True)
                yield f"assert(!{expr}.items.length);"
            elif value:
                name = f"items{next(serial)}"
                yield f"{c_type(arg)} {name}[{len(value)}] = {{0}};"
                for i, item in enumerate(value):
                    yield from visit(arg, item, f"{name}[{i}]", False)
                yield f"{expr}.data = {name};"
        elif read and kind in ("string", "json", "defaultText", "bytes"):
            yield f"assert(equal({expr}, {literal(ty, value)}));"
        else:
            yield assign(literal(ty, value))

    serial = itertools.count()
    for envelope, notice in notices:
        yield f"{{ mln_buffer_view bytes = {blob(envelope)};"
        yield "mln_wire_reader r = {bytes.data, bytes.size}; mln_msg_envelope env;"
        yield "assert(mln_wire_read_envelope(&r, &env) && !r.length && !env.opcode && !env.correlation);"
        yield "mln_wire_reader msg = {env.message.data, env.message.size}; mln_view_notice value;"
        yield "assert(mln_wire_read_notice(&msg, &value) && !msg.length);"
        yield from visit({"named": "Notice"}, notice, "value", True)
        yield "}"

    for case in cases:
        m = case["method"]
        future = m["execution"] != "sync"
        args = ["&client"]
        if m["receiver"] != "Global":
            args.append("42")
        yield "{"
        payload = blob(b"{}" if m["payload"] else b"")
        yield f"""expected = (typeof(expected)){{
            {m['opcode']}, {42 if len(args) == 2 else 0}, {blob(case['request'])}, {payload},
            {blob(case['reply'])}, {int(future)}, {int(is_platform(m))}, {int(bool(m['immediate']))}
        }};"""
        if m["input"] != "unit":
            yield f"{c_type(m['input'])} input = {{0}};"
            yield from visit(m["input"], case["input"], "input", False)
            args.append("input")
        if m["payload"]:
            args.append(payload)
        if is_platform(m):
            args.append("&(mln_render_input){0}")
        if future:
            args.extend(["42", "1"])
            if m["immediate"]:
                yield "uint64_t created = 0;"
                args.append("&created")
        if m["output"] != "unit":
            yield f"{c_type(m['output'], True)} result;"
            if not future:
                args.append("&result")
        args.append("NULL")
        yield f"assert(mln_rpc_{snake(m['name'])}({', '.join(args)}) == MLN_STATUS_OK && expected.called);"
        if m["immediate"]:
            yield "assert(created == 43);"
        if m["output"] != "unit":
            if future:
                yield "mln_wire_reader r = {expected.reply.data, expected.reply.size};"
                yield f"assert(mln_wire_read_{codec(m['output'])}(&r, &result) && !r.length);"
            yield from visit(m["output"], case["result"], "result", True)
        yield "}"
