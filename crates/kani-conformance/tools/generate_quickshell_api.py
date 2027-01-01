#!/usr/bin/env python3
"""Generate the checked-in Quickshell 0.3.2 API conformance fixture.

Reads the installed Quickshell 0.3.2 QML tree (read-only), parses every
`.qmltypes` Component export plus QML files exported from `qmldir`, and emits a
self-contained deterministic JSON matrix (schema_version 2).  The generated
fixture is the source of truth consumed by `tests/api_parity.rs` and by the
runtime metadata contract in `kani-runtime/src/parity_meta.rs`.

Usage:
    generate_quickshell_api.py [--root PATH] [--out FILE] [--rust FILE]

The external path is only read while regenerating; conformance tests never
touch it.  No third-party Python packages are required.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
from pathlib import Path

DEFAULT_ROOT = "/home/deck/.local/opt/kabuto-steamos/qml/Quickshell"
DEFAULT_FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/quickshell-0.3.2-api.json"
DEFAULT_RUST = Path(__file__).resolve().parents[2] / "kani-runtime/src/parity_meta.rs"

SCHEMA_DOC = {
    "schema_version": 2,
    "purpose": "Self-contained Quickshell 0.3.2 API matrix parsed from .qmltypes and qmldir-exported QML files.",
    "provenance": "source_paths are relative to the installed Quickshell 0.3.2 QML tree; tests only read this fixture.",
    "module_map": "modules[module][exported_type] = type object. Types are keyed by their QML export name; internal_name is the C++ class/helper name for qmltypes types or the QML file stem for QML types.",
    "module_imports": "qmldir module dependencies (import/default import/optional import) used to resolve types visible through an imported Quickshell module.",
    "type_fields": {
        "kind": "'cpp' for .qmltypes Component exports, 'qml' for qmldir QML file exports.",
        "source": "Relative .qmltypes or .qml file path inside the Quickshell QML tree.",
        "exports": "List of '<module>/<type> <version>' export strings from qmltypes exports or qmldir type lines.",
        "export_revisions": "exportMetaObjectRevisions from qmltypes; empty for QML/qmldir exports.",
        "prototype": "Raw qmltypes prototype string, or the QML root object base type for kind=qml; null when absent.",
        "access_semantics": "qmltypes accessSemantics value or null.",
        "creatable": "qmltypes isCreatable (defaults true when omitted); QML types are creatable.",
        "singleton": "qmltypes isSingleton boolean; QML types default false.",
        "attached_type": "qmltypes attachedType or null.",
        "parent_property": "qmltypes parentProperty or null.",
        "default_property": "qmltypes defaultProperty or QML 'default property' name; null when absent.",
        "interfaces": "qmltypes interfaces array (empty when absent).",
        "properties": "Array of property objects ordered by name.",
        "signals": "Array of signal objects ordered by name; each carries ordered params.",
        "methods": "Array of method objects ordered by (name, signature); overloads are preserved.",
        "enums": "Array of enum declarations: {name, type, values}. values preserves declaration order; no numeric values are present in qmltypes.",
    },
    "property_fields": {
        "name": "QML property name.",
        "type": "Raw C++/QML declared type, or comment type hint before alias; 'alias' when a QML alias has no hint.",
        "is_list": "qmltypes isList flag, or inferred list<...> type for QML exports.",
        "is_readonly": "qmltypes isReadonly or QML readonly modifier.",
        "is_pointer": "qmltypes isPointer flag (C++ pointer type).",
        "is_constant": "qmltypes isPropertyConstant flag.",
        "is_alias": "True for QML alias properties; false for qmltypes properties.",
        "is_default": "True when this property is the component's default property.",
        "notify": "Notify signal name from qmltypes, or null.",
        "read": "qmltypes read token, or null.",
        "write": "qmltypes write token, or null.",
        "reset": "qmltypes reset token, or null.",
        "bindable": "qmltypes bindable token, or null.",
        "default": "Declared QML initializer/binding expression text when present, else null (qmltypes carries no default expressions).",
    },
    "param_fields": {
        "name": "Parameter name.",
        "type": "Raw declared parameter type, or null when QML omitted it.",
        "is_list": "qmltypes isList flag on the parameter.",
        "is_pointer": "qmltypes isPointer flag on the parameter.",
    },
    "method_fields": {
        "name": "Method/constructor name.",
        "return_type": "Raw qmltypes return type or QML return annotation; null when absent/void.",
        "return_is_list": "qmltypes isList flag on the method return.",
        "return_is_pointer": "qmltypes isPointer flag on the method return.",
        "is_constructor": "qmltypes isConstructor flag.",
        "is_constant": "qmltypes isMethodConstant flag.",
        "params": "Ordered parameter objects.",
    },
    "enum_fields": {
        "name": "qmltypes Enum/Flag block name.",
        "type": "qmltypes Enum type (e.g. quint8/qint8) or null.",
        "values": "Ordered enum member names exactly as registered by qmltypes.",
    },
}


def lex_qmltypes(text: str) -> list[str]:
    lines = []
    for line in text.splitlines():
        out = []
        in_str = False
        esc = False
        i = 0
        while i < len(line):
            c = line[i]
            if in_str:
                out.append(c)
                if esc:
                    esc = False
                elif c == "\\":
                    esc = True
                elif c == '"':
                    in_str = False
            else:
                if c == '"':
                    in_str = True
                    out.append(c)
                elif c == "/" and i + 1 < len(line) and line[i + 1] == "/":
                    break
                else:
                    out.append(c)
            i += 1
        lines.append("".join(out))
    text = "\n".join(lines)
    return re.findall(r'"(?:\\.|[^"\\])*"|[A-Za-z_][A-Za-z0-9_]*|[\[\]\{\}:,;]|-?\d+(?:\.\d+)?', text)


class QmlTypesParser:
    def __init__(self, tokens: list[str]):
        self.t = tokens
        self.i = 0

    def peek(self):
        return self.t[self.i] if self.i < len(self.t) else None

    def pop(self):
        tok = self.peek()
        self.i += 1
        return tok

    def value(self):
        tok = self.pop()
        if tok == "[":
            values = []
            while self.peek() != "]":
                values.append(self.value())
                if self.peek() == ",":
                    self.pop()
            self.pop()
            return values
        if tok and tok.startswith('"'):
            return json.loads(tok)
        if tok == "true":
            return True
        if tok == "false":
            return False
        if tok == "null":
            return None
        try:
            return float(tok) if "." in tok else int(tok)
        except (TypeError, ValueError):
            return tok

    def block(self):
        assert self.pop() == "{"
        out: dict = {}
        while self.peek() != "}":
            key = self.pop()
            if key is None:
                break
            if self.peek() == ":":
                self.pop()
                value = self.value()
                if key in out:
                    if not isinstance(out[key], list):
                        out[key] = [out[key]]
                    out[key].append(value)
                else:
                    out[key] = value
            elif self.peek() == "{":
                out.setdefault(key, []).append(self.block())
            if self.peek() == ";":
                self.pop()
        self.pop()
        return out

    def parse_file(self):
        blocks = []
        while self.peek() is not None:
            tok = self.pop()
            if tok in ("import", "pragma"):
                while self.peek() is not None and self.peek() != "Module":
                    if self.peek() == "{":
                        self.block()
                        break
                    self.pop()
            elif self.peek() == "{":
                blocks.append((tok, self.block()))
            elif self.peek() == ":":
                self.pop()
                self.value()
        modules = [block for name, block in blocks if name == "Module"]
        components = []
        for module in modules:
            components.extend(module.get("Component", []))
        return components


def parse_qmltypes_file(path: Path):
    return QmlTypesParser(lex_qmltypes(path.read_text())).parse_file()


def prop_from_qmltypes(raw: dict, default_property: str | None) -> dict:
    name = raw.get("name", "")
    return {
        "name": name,
        "type": raw.get("type"),
        "is_list": bool(raw.get("isList", False)),
        "is_readonly": bool(raw.get("isReadonly", False)),
        "is_pointer": bool(raw.get("isPointer", False)),
        "is_constant": bool(raw.get("isPropertyConstant", False)),
        "is_alias": False,
        "is_default": name == default_property,
        "notify": raw.get("notify"),
        "read": raw.get("read"),
        "write": raw.get("write"),
        "reset": raw.get("reset"),
        "bindable": raw.get("bindable"),
        "default": None,
    }


def param_from_qmltypes(raw: dict) -> dict:
    return {
        "name": raw.get("name", ""),
        "type": raw.get("type"),
        "is_list": bool(raw.get("isList", False)),
        "is_pointer": bool(raw.get("isPointer", False)),
    }


def type_from_qmltypes(component: dict, module: str, source: str, export: str, version: str) -> dict:
    default_property = component.get("defaultProperty")
    props = sorted(
        [prop_from_qmltypes(p, default_property) for p in component.get("Property", [])],
        key=lambda p: p["name"],
    )
    signals = []
    for sig in component.get("Signal", []):
        signals.append(
            {
                "name": sig.get("name", ""),
                "params": [param_from_qmltypes(p) for p in sig.get("Parameter", [])],
            }
        )
    signals.sort(key=lambda s: s["name"])
    methods = []
    for method in component.get("Method", []):
        methods.append(
            {
                "name": method.get("name", ""),
                "return_type": method.get("type"),
                "return_is_list": bool(method.get("isList", False)),
                "return_is_pointer": bool(method.get("isPointer", False)),
                "is_constructor": bool(method.get("isConstructor", False)),
                "is_constant": bool(method.get("isMethodConstant", False)),
                "params": [param_from_qmltypes(p) for p in method.get("Parameter", [])],
            }
        )

    def method_key(m):
        return (
            m["name"],
            m["return_type"] or "",
            m["return_is_list"],
            m["return_is_pointer"],
            m["is_constructor"],
            tuple((p["name"], p["type"] or "", p["is_list"], p["is_pointer"]) for p in m["params"]),
        )

    methods.sort(key=method_key)
    enums = []
    for enum in component.get("Enum", []):
        enums.append(
            {
                "name": enum.get("name", ""),
                "type": enum.get("type"),
                "values": list(enum.get("values", [])),
            }
        )
    return {
        "internal_name": component.get("name", export),
        "kind": "cpp",
        "source": source,
        "exports": [export],
        "export_revisions": list(component.get("exportMetaObjectRevisions", [])),
        "prototype": component.get("prototype"),
        "access_semantics": component.get("accessSemantics"),
        "creatable": bool(component.get("isCreatable", True)),
        "singleton": bool(component.get("isSingleton", False)),
        "attached_type": component.get("attachedType"),
        "parent_property": component.get("parentProperty"),
        "default_property": default_property,
        "interfaces": list(component.get("interfaces", [])),
        "properties": props,
        "signals": signals,
        "methods": methods,
        "enums": enums,
    }


# ---------------------------------------------------------------------------
# QML file parsing (root-level declarations of qmldir-exported QML types)
# ---------------------------------------------------------------------------

def strip_qml_line_comment(line: str) -> str:
    out = []
    in_s = None
    esc = False
    i = 0
    while i < len(line):
        c = line[i]
        if in_s:
            out.append(c)
            if esc:
                esc = False
            elif c == "\\":
                esc = True
            elif c == in_s:
                in_s = None
        else:
            if c in ('"', "'", "`"):
                in_s = c
                out.append(c)
            elif c == "/" and i + 1 < len(line) and line[i + 1] == "/":
                break
            else:
                out.append(c)
        i += 1
    return "".join(out)


def brace_delta(line: str) -> int:
    delta = 0
    in_s = None
    esc = False
    i = 0
    while i < len(line):
        c = line[i]
        if in_s:
            if esc:
                esc = False
            elif c == "\\":
                esc = True
            elif c == in_s:
                in_s = None
        else:
            if c in ('"', "'", "`"):
                in_s = c
            elif c == "{":
                delta += 1
            elif c == "}":
                delta -= 1
        i += 1
    return delta


def parse_qml_type(path: Path, module: str, type_name: str, version: str) -> dict:
    lines = path.read_text().splitlines()
    root_base = None
    depth = 0
    props = []
    signals = []
    methods = []
    enums = []
    default_property = None
    i = 0
    while i < len(lines):
        raw_line = lines[i]
        line = strip_qml_line_comment(raw_line).strip()
        if not line:
            i += 1
            continue
        if depth == 0:
            if line.startswith("pragma ") or line.startswith("import "):
                i += 1
                continue
            m = re.match(r"^([A-Za-z_][A-Za-z0-9_.]*)\s*(?::.*)?\{", line)
            if m and root_base is None:
                root_base = m.group(1)
                depth += brace_delta(line)
                i += 1
                continue
        else:
            if depth == 1:
                # default property alias data: ...
                m = re.match(
                    r"^(?P<default>default\s+)?(?P<readonly>readonly\s+)?property\s+"
                    r"(?:/\*\s*(?P<hint>[^*]+?)\s*\*/\s*)?"
                    r"(?P<alias>alias\s+)?(?P<rest>.*)$",
                    line,
                )
                if m:
                    is_default = bool(m.group("default"))
                    is_readonly = bool(m.group("readonly"))
                    is_alias = bool(m.group("alias"))
                    hint = (m.group("hint") or "").strip() or None
                    rest = m.group("rest").strip().rstrip(";").strip()
                    if is_alias:
                        # rest is: name [: expr]
                        head, _, expr = rest.partition(":")
                        name = head.strip()
                        raw_type = hint or "alias"
                        is_alias_flag = True
                    else:
                        # rest is: type name [: expr]
                        mm = re.match(r"^([A-Za-z_][\w.<>]*)\s+([A-Za-z_]\w*)\s*(?::\s*(.*))?$", rest)
                        if not mm:
                            i += 1
                            continue
                        raw_type, name, expr = mm.group(1), mm.group(2), mm.group(3)
                        is_alias_flag = False
                        if hint:
                            raw_type = hint
                    expr = (expr or "").strip().rstrip(";").strip() or None
                    is_list = raw_type.startswith("list<")
                    if is_alias_flag and raw_type == "alias":
                        # QML aliases without a type hint: infer list aliases used
                        # for default/child storage; otherwise keep raw "alias".
                        if name in ("data", "children"):
                            raw_type = "list<QtObject>" if name == "data" else "list<Item>"
                            is_list = True
                    if is_default and default_property is None:
                        default_property = name
                    props.append(
                        {
                            "name": name,
                            "type": raw_type,
                            "is_list": is_list,
                            "is_readonly": is_readonly,
                            "is_pointer": False,
                            "is_constant": False,
                            "is_alias": is_alias_flag,
                            "is_default": is_default,
                            "notify": None,
                            "read": None,
                            "write": None,
                            "reset": None,
                            "bindable": None,
                            "default": expr,
                        }
                    )
                    i += 1
                    continue
                m = re.match(r"^signal\s+([A-Za-z_]\w*)\s*\((.*)\)\s*;?$", line)
                if m:
                    name = m.group(1)
                    params = []
                    for chunk in m.group(2).split(","):
                        chunk = chunk.strip()
                        if not chunk:
                            continue
                        pm = re.match(r"^([A-Za-z_]\w*)(?:\s*:\s*([A-Za-z_][\w.<>]*))?$", chunk)
                        if pm:
                            params.append(
                                {
                                    "name": pm.group(1),
                                    "type": pm.group(2),
                                    "is_list": False,
                                    "is_pointer": False,
                                }
                            )
                    signals.append({"name": name, "params": params})
                    i += 1
                    continue
                m = re.match(
                    r"^function\s+([A-Za-z_]\w*)\s*\(([^)]*)\)\s*(?::\s*([A-Za-z_][\w.<>]*))?\s*\{",
                    line,
                )
                if m:
                    name = m.group(1)
                    return_type = m.group(3)
                    params = []
                    for chunk in m.group(2).split(","):
                        chunk = chunk.strip()
                        if not chunk:
                            continue
                        pm = re.match(r"^([A-Za-z_]\w*)(?:\s*:\s*([A-Za-z_][\w.<>]*))?$", chunk)
                        if pm:
                            params.append(
                                {
                                    "name": pm.group(1),
                                    "type": pm.group(2),
                                    "is_list": False,
                                    "is_pointer": False,
                                }
                            )
                    methods.append(
                        {
                            "name": name,
                            "return_type": return_type,
                            "return_is_list": False,
                            "return_is_pointer": False,
                            "is_constructor": False,
                            "is_constant": False,
                            "params": params,
                        }
                    )
                    # Consume the function body including its opening brace.
                    depth += brace_delta(line)
                    i += 1
                    while i < len(lines) and depth > 1:
                        depth += brace_delta(strip_qml_line_comment(lines[i]))
                        i += 1
                    continue
                m = re.match(r"^enum\s+([A-Za-z_]\w*)\s*\{(.*)\}\s*;?$", line)
                if m:
                    values = [v.strip() for v in m.group(2).split(",") if v.strip()]
                    enums.append({"name": m.group(1), "type": None, "values": values})
                    i += 1
                    continue
            depth += brace_delta(line)
        i += 1
    props.sort(key=lambda p: p["name"])
    signals.sort(key=lambda s: s["name"])
    methods.sort(key=lambda m: (m["name"], tuple(p["name"] for p in m["params"])))
    enums.sort(key=lambda e: e["name"])
    return {
        "internal_name": path.stem,
        "kind": "qml",
        "source": str(path).replace("\\", "/"),
        "exports": [f"{module}/{type_name} {version}"],
        "export_revisions": [],
        "prototype": root_base,
        "access_semantics": None,
        "creatable": True,
        "singleton": False,
        "attached_type": None,
        "parent_property": None,
        "default_property": default_property,
        "interfaces": [],
        "properties": props,
        "signals": signals,
        "methods": methods,
        "enums": enums,
    }


def parse_qmldir(path: Path):
    module = None
    qml_exports = []
    imports = []
    for raw in path.read_text().splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split()
        if not parts:
            continue
        if parts[0] == "module" and len(parts) >= 2:
            module = parts[1]
        elif "import" in parts:
            idx = parts.index("import")
            if idx + 1 < len(parts):
                imports.append(parts[idx + 1])
        elif parts[0] in ("optional", "default"):
            continue
        # QML export line: TypeName Version File.qml
        if len(parts) >= 3 and parts[0][0].isupper() and re.match(r"^\d+(\.\d+)*$", parts[1]) and parts[2].endswith(".qml"):
            qml_exports.append((parts[0], parts[1], parts[2]))
    return module, qml_exports, imports


def build(root: Path) -> dict:
    modules: dict[str, dict[str, dict]] = {}
    module_imports: dict[str, set[str]] = {}
    types_by_name: dict[str, dict] = {}
    sources = {}
    for qmltypes_path in sorted(root.rglob("*.qmltypes")):
        rel_source = qmltypes_path.relative_to(root).as_posix()
        for component in parse_qmltypes_file(qmltypes_path):
            for export in component.get("exports", []):
                mod_type, version = export.rsplit(" ", 1)
                module, exported = mod_type.split("/", 1)
                info = type_from_qmltypes(component, module, rel_source, export, version)
                info["exports"] = [export]
                modules.setdefault(module, {})[exported] = info
                types_by_name[exported] = info
                sources[exported] = rel_source
    for qmldir_path in sorted(root.rglob("qmldir")):
        module, qml_exports, imports = parse_qmldir(qmldir_path)
        if not module:
            continue
        if imports:
            module_imports.setdefault(module, set()).update(imports)
        for type_name, version, filename in qml_exports:
            qml_path = qmldir_path.parent / filename
            rel_source = qml_path.relative_to(root).as_posix()
            info = parse_qml_type(qml_path, module, type_name, version)
            info["source"] = rel_source
            info["exports"] = [f"{module}/{type_name} {version}"]
            modules.setdefault(module, {})[type_name] = info
            types_by_name[type_name] = info
            sources[type_name] = rel_source
    # Resolve QML base type names that are aliases/relative helpers? Raw names
    # are kept.  Build deterministic sorted output.
    ordered_modules = {}
    for module in sorted(modules):
        ordered_modules[module] = {name: modules[module][name] for name in sorted(modules[module])}
    type_count = sum(len(m) for m in ordered_modules.values())
    cpp_count = sum(1 for m in ordered_modules.values() for t in m.values() if t["kind"] == "cpp")
    qml_count = sum(1 for m in ordered_modules.values() for t in m.values() if t["kind"] == "qml")
    prop_count = sum(len(t["properties"]) for m in ordered_modules.values() for t in m.values())
    signal_count = sum(len(t["signals"]) for m in ordered_modules.values() for t in m.values())
    method_count = sum(len(t["methods"]) for m in ordered_modules.values() for t in m.values())
    enum_count = sum(len(t["enums"]) for m in ordered_modules.values() for t in m.values())
    return {
        "schema_version": 2,
        "quickshell_version": "0.3.2",
        "source": "Quickshell 0.3.2 qmltypes + qmldir QML exports",
        "schema_doc": SCHEMA_DOC,
        "counts": {
            "modules": len(ordered_modules),
            "types": type_count,
            "cpp_types": cpp_count,
            "qml_types": qml_count,
            "properties": prop_count,
            "signals": signal_count,
            "methods": method_count,
            "enums": enum_count,
        },
        "module_count": len(ordered_modules),
        "type_count": type_count,
        "module_imports": {
            module: sorted(module_imports[module])
            for module in sorted(module_imports)
        },
        "modules": ordered_modules,
    }


# ---------------------------------------------------------------------------
# Rust metadata contract generator (parity_meta.rs generated block)
# ---------------------------------------------------------------------------

def rust_str(value):
    if value is None:
        return "None"
    escaped = value.replace("\\", "\\\\").replace('"', '\\"')
    return f'Some("{escaped}")'


def rust_bool(value):
    return "true" if value else "false"


def emit_rust_contract(fixture: dict) -> str:
    lines = []
    lines.append("// BEGIN GENERATED API CONTRACT (generate_quickshell_api.py)")
    lines.append("// Regenerate from tests/fixtures/quickshell-0.3.2-api.json; do not hand edit.")
    lines.append("pub static API_TYPES: &[ApiTypeContract] = &[")
    for module, types in fixture["modules"].items():
        for type_name, info in types.items():
            lines.append("    ApiTypeContract {")
            lines.append(f'        module: "{module}",')
            lines.append(f'        name: "{type_name}",')
            lines.append(f'        internal_name: "{info["internal_name"]}",')
            lines.append(f'        kind: "{info["kind"]}",')
            lines.append(f'        source: "{info["source"]}",')
            lines.append(f'        prototype: {rust_str(info["prototype"])},')
            lines.append(f'        access_semantics: {rust_str(info["access_semantics"])},')
            lines.append(f'        creatable: {rust_bool(info["creatable"])},')
            lines.append(f'        singleton: {rust_bool(info["singleton"])},')
            lines.append(f'        attached_type: {rust_str(info["attached_type"])},')
            lines.append(f'        parent_property: {rust_str(info["parent_property"])},')
            lines.append(f'        default_property: {rust_str(info["default_property"])},')
            exports = ", ".join(f'"{e}"' for e in info["exports"])
            lines.append(f"        exports: &[{exports}],")
            revs = ", ".join(str(r) for r in info["export_revisions"])
            lines.append(f"        export_revisions: &[{revs}],")
            interfaces = ", ".join(f'"{e}"' for e in info["interfaces"])
            lines.append(f"        interfaces: &[{interfaces}],")
            # properties
            lines.append("        properties: &[")
            for p in info["properties"]:
                lines.append(
                    "            ApiPropertyContract { "
                    f'name: "{p["name"]}", ty: {rust_str(p["type"])}, '
                    f'is_list: {rust_bool(p["is_list"])}, is_readonly: {rust_bool(p["is_readonly"])}, '
                    f'is_pointer: {rust_bool(p["is_pointer"])}, is_constant: {rust_bool(p["is_constant"])}, '
                    f'is_alias: {rust_bool(p["is_alias"])}, is_default: {rust_bool(p["is_default"])}, '
                    f'notify: {rust_str(p["notify"])}, read: {rust_str(p["read"])}, '
                    f'write: {rust_str(p["write"])}, reset: {rust_str(p["reset"])}, '
                    f'bindable: {rust_str(p["bindable"])}, default: {rust_str(p["default"])} '
                    "},"
                )
            lines.append("        ],")
            # signals
            lines.append("        signals: &[")
            for s in info["signals"]:
                lines.append("            ApiSignalContract {")
                lines.append(f'                name: "{s["name"]}",')
                lines.append("                params: &[")
                for p in s["params"]:
                    lines.append(
                        "                    ApiParamContract { "
                        f'name: "{p["name"]}", ty: {rust_str(p["type"])}, '
                        f'is_list: {rust_bool(p["is_list"])}, is_pointer: {rust_bool(p["is_pointer"])} ' + "},"
                    )
                lines.append("                ],")
                lines.append("            },")
            lines.append("        ],")
            # methods
            lines.append("        methods: &[")
            for m in info["methods"]:
                lines.append("            ApiMethodContract {")
                lines.append(f'                name: "{m["name"]}",')
                lines.append(f'                return_type: {rust_str(m["return_type"])},')
                lines.append(f'                return_is_list: {rust_bool(m["return_is_list"])},')
                lines.append(f'                return_is_pointer: {rust_bool(m["return_is_pointer"])},')
                lines.append(f'                is_constructor: {rust_bool(m["is_constructor"])},')
                lines.append(f'                is_constant: {rust_bool(m["is_constant"])},')
                lines.append("                params: &[")
                for p in m["params"]:
                    lines.append(
                        "                    ApiParamContract { "
                        f'name: "{p["name"]}", ty: {rust_str(p["type"])}, '
                        f'is_list: {rust_bool(p["is_list"])}, is_pointer: {rust_bool(p["is_pointer"])} ' + "},"
                    )
                lines.append("                ],")
                lines.append("            },")
            lines.append("        ],")
            # enums
            lines.append("        enums: &[")
            for e in info["enums"]:
                vals = ", ".join(f'"{v}"' for v in e["values"])
                lines.append(
                    "            ApiEnumContract { "
                    f'name: "{e["name"]}", ty: {rust_str(e["type"])}, values: &[{vals}] ' + "},"
                )
            lines.append("        ],")
            lines.append("    },")
    lines.append("];")
    lines.append("// END GENERATED API CONTRACT")
    return "\n".join(lines)


def write_rust_block(rust_path: Path, block: str):
    if not rust_path.exists():
        return
    text = rust_path.read_text()
    start = text.find("// BEGIN GENERATED API CONTRACT")
    end = text.find("// END GENERATED API CONTRACT")
    if start == -1 or end == -1:
        return
    end += len("// END GENERATED API CONTRACT")
    rust_path.write_text(text[:start] + block + text[end:])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=DEFAULT_ROOT)
    ap.add_argument("--out", default=str(DEFAULT_FIXTURE))
    ap.add_argument("--rust", default=str(DEFAULT_RUST))
    ap.add_argument("--no-rust", action="store_true")
    args = ap.parse_args()
    root = Path(args.root)
    if not root.is_dir():
        print(f"Quickshell QML root not found: {root}", file=sys.stderr)
        return 2
    fixture = build(root)
    out = Path(args.out)
    out.write_text(json.dumps(fixture, indent=2) + "\n")
    print(
        f"wrote {out}: {fixture['module_count']} modules, {fixture['type_count']} types "
        f"({fixture['counts']['cpp_types']} cpp, {fixture['counts']['qml_types']} qml), "
        f"{fixture['counts']['properties']} properties, {fixture['counts']['signals']} signals, "
        f"{fixture['counts']['methods']} methods, {fixture['counts']['enums']} enums"
    )
    if not args.no_rust:
        write_rust_block(Path(args.rust), emit_rust_contract(fixture))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
