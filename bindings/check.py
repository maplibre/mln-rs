"""Check public methods and wire fields independently against the whole service."""

import dataclasses
import json
import pathlib
import re
import sys
from typing import get_type_hints

import mln
from c_vectors import c_cases
from vectors import vectors, zig_cases

root = pathlib.Path(__file__).parent
schema = json.loads((root / "api.json").read_text())
generated = pathlib.Path(sys.argv[1])
ts = (generated / "api.d.ts").read_text()
header = (root.parent / "ffi/c/include/maplibre_rpc.h").read_text()
abi = (generated / "c.zig").read_text()
assert "mln_rpc_client" not in abi and "mln_wire_reader" not in abi


def snake(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name).lower()


def require(source, token):
    if token not in source:
        raise AssertionError(f"Missing {token}")


def members(source, start):
    return source.split(start, 1)[1].split("\n}", 1)[0]


# A new operation needs no fixture edit. Removing, renaming or renumbering
# an existing public operation requires an explicit compatibility decision.
operations = {m["opcode"]: (m["receiver"] + "." + m["member"], m["name"]) for m in schema["methods"]}
for line in (root / "operations.txt").read_text().splitlines():
    opcode, member, name = line.split()
    assert operations.get(int(opcode, 0)) == (member, name), line

for method in schema["methods"]:
    name = method["name"]
    receiver = method["receiver"]
    client = receiver in ("Global", "Mailbox")
    owner = "Client" if client else receiver + "Handle"
    member = method["member"]
    fn = getattr(getattr(mln, owner), snake(member))
    assert "return" in get_type_hints(fn), name
    native = f"mln_rpc_{snake(name)}("
    require(header, native)
    if receiver == "Mailbox":
        continue
    interface = members(ts, f"export interface {owner} extends ")
    if method["requires"]:
        assert method["requires"] in ("ambientCache", "cacheDatabase", "displayPacing")
        assert f"\n  {member}(" not in interface
        continue
    require(interface, f"\n  {member}(")
    if method["execution"] == "command":
        require(interface, f"\n    {member}(")


for kind, owner in schema["owners"].items():
    platform = owner["platform"]
    browser = platform in (None, "all", "browser")
    assert (f"export interface {kind}Handle extends" in ts) == browser, kind
    assert (f"adopt{kind}(id:" in ts) == (browser and platform is not None), kind
    assert hasattr(mln, kind + "Handle") == (platform != "browser"), kind

for name, shape in schema["types"].items():
    if "fields" in shape:
        fields = [key for key, _ in shape["fields"]]
        py = getattr(mln, name)
        get_type_hints(py)
        assert [f.name for f in dataclasses.fields(py)] == [
            "from_" if key == "from" else snake(key) for key in fields
        ], name
        record = members(ts, f"export interface {name} {{")
        visible = [k for k in fields if schema["memberPlatforms"].get(f"{name}.{k}") in (None, "all", "browser")]
        assert re.findall(r"^  (\w+)\??:", record, re.M) == visible, name
        c_types = [f"mln_{prefix}_{snake(name)}" for prefix in ("view", "msg")]
        records = [t for t in c_types if f"}} {t};" in header]
        assert records, name
        for native in records:
            c_body = header.split(f"}} {native};")[0].rsplit("typedef struct {", 1)[1]
            assert re.findall(r" (\w+);", c_body) == [snake(k) for k in fields], name
    else:
        tags = [key for key, _ in shape["variants"]]
        assert list(mln._types[name]["variants"]) == tags, name
        variants = ts.split(f"export type {name} = ")[1].split("\n")[0]
        for index, tag in enumerate(tags):
            availability = schema["memberPlatforms"].get(f"{name}.{tag}")
            assert (f'"{tag}"' in variants) == (availability in (None, "all", "browser")), (name, tag)
            constant = f"MLN_{snake(name).upper()}_{snake(tag).upper()}"
            require(header, f"#define {constant} {index}u")


platform = json.loads((root / "platform.json").read_text())
cases = list(vectors(schema, platform, snake))
notices = list(vectors(schema, platform, snake, notices=True))
browser_cases = list(vectors(schema, platform, snake, browser=True))
(generated / "vectors.json").write_text(json.dumps(browser_cases))
(generated / "conformance.zig").write_text(
    (root / "zig/conformance.zig").read_text() + "\n".join(zig_cases(schema, cases, snake, notices))
)
(generated / "cases.inc").write_text("\n".join(c_cases(schema, cases, snake, header, notices)))
