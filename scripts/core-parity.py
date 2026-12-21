# Core Ruby/Python behavior parity harness (Python side).
#
# Loads a printed Iron core view (classes, constants, validate and controller
# methods), serves the JSON core API on 127.0.0.1 and lets
# `iron core verify --base http://127.0.0.1:PORT` replay the behavior script.
#
# Usage: python scripts/core-parity.py <view.py> <port> <revision>

import copy
import functools
import json
import re
import runpy
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import unquote_plus

if len(sys.argv) < 3:
    raise SystemExit("usage: python core-parity.py <view.py> <port> <revision>")
VIEW_PATH = sys.argv[1]
PORT = int(sys.argv[2])
REVISION = sys.argv[3] if len(sys.argv) > 3 else "000000000000"


class QueryError(Exception):
    pass


def load_units():
    namespace = runpy.run_path(VIEW_PATH)
    units = {}
    for const_name, info in namespace.items():
        if not const_name.startswith("RESOURCE_"):
            continue
        controller_class = namespace[info["controller"]]
        model_class = controller_class.MODEL
        fields = [(name, annotation) for name, annotation in model_class.__annotations__.items()]
        filters = [str(item) for item in getattr(model_class, "FILTERS", [])]
        sorts = [str(item) for item in getattr(model_class, "SORTS", [])]
        has_many = [str(item) for item in getattr(model_class, "HAS_MANY", [])]
        belongs_to = getattr(model_class, "BELONGS_TO", None)
        units[info["segment"]] = {
            "segment": info["segment"],
            "controller": controller_class(),
            "model_name": model_class.__name__,
            "model_class": model_class,
            "fields": fields,
            "filters": filters,
            "sorts": sorts,
            "has_many": has_many,
            "belongs_to": belongs_to,
        }
    return units


UNITS = load_units()


def field_type(unit, name):
    for field, annotation in unit["fields"]:
        if field == name:
            if annotation is int:
                return "integer"
            if annotation is str:
                return "string"
            if annotation is bool:
                return "boolean"
    return None


def error(status, message):
    return {"status": status, "error": message}


def records_of(unit):
    return unit["controller"].records


def snapshot(unit):
    controller = unit["controller"]
    return ([copy.copy(item) for item in controller.records], controller.next_id)


def restore(unit, saved):
    controller = unit["controller"]
    controller.records = saved[0]
    controller.next_id = saved[1]


def record_json(unit, record):
    return {name: getattr(record, name) for name, _ in unit["fields"]}


def build_record(unit, body):
    if not isinstance(body, dict):
        return None, "body must be a JSON object"
    if "id" in body:
        return None, "do not supply `id`; the store assigns it"
    allowed = [name for name, _ in unit["fields"]]
    for key in body:
        if key not in allowed:
            return None, f"unknown field `{key}`"
    record = unit["model_class"]()
    for name, annotation in unit["fields"]:
        if name == "id":
            continue
        if name not in body:
            return None, f"missing field `{name}`"
        value = body[name]
        if annotation is int:
            if isinstance(value, bool) or not isinstance(value, int):
                return None, f"field `{name}` needs an integer value"
        elif annotation is str:
            if not isinstance(value, str):
                return None, f"field `{name}` needs a string value"
        elif annotation is bool:
            if not isinstance(value, bool):
                return None, f"field `{name}` needs a boolean value"
        setattr(record, name, value)
    return record, None


def parent_unit(unit):
    relation = unit["belongs_to"]
    if relation is None:
        return None
    for candidate in UNITS.values():
        if candidate["model_name"] == relation["model"]:
            return candidate
    return None


def parent_exists(unit, record):
    relation = unit["belongs_to"]
    if relation is None:
        return True
    parent = parent_unit(unit)
    if parent is None:
        return False
    fk = getattr(record, relation["field"])
    return any(item.id == fk for item in records_of(parent))


def create_record(unit, body, override_field, override_value):
    record, problem = build_record(unit, body)
    if problem is not None:
        return error(400, f"invalid body: {problem}")
    if override_field is not None:
        setattr(record, override_field, override_value)
    saved = snapshot(unit)
    response = unit["controller"].create(record)
    if response["status"] == 201 and not parent_exists(unit, response["body"]):
        restore(unit, saved)
        return error(422, f"{unit['belongs_to']['model']} must exist")
    if response["status"] != 201:
        restore(unit, saved)
    return response


def update_record(unit, record_id, body, override_field, override_value):
    record, problem = build_record(unit, body)
    if problem is not None:
        return error(400, f"invalid body: {problem}")
    if override_field is not None:
        setattr(record, override_field, override_value)
    saved = snapshot(unit)
    response = unit["controller"].update(record_id, record)
    if response["status"] == 200 and not parent_exists(unit, response["body"]):
        restore(unit, saved)
        return error(422, f"{unit['belongs_to']['model']} must exist")
    return response


def destroy_record(unit, record_id):
    saved = snapshot(unit)
    response = unit["controller"].destroy(record_id)
    if response["status"] != 204:
        restore(unit, saved)
        return response
    restore(unit, saved)
    for child_name in unit["has_many"]:
        child = next((item for item in UNITS.values() if item["model_name"] == child_name), None)
        if child is None or child["belongs_to"] is None:
            continue
        relation = child["belongs_to"]
        if relation["on_delete"] != "restrict":
            continue
        if any(getattr(item, relation["field"]) == record_id for item in records_of(child)):
            return error(
                409,
                f"Cannot delete {unit['model_name']} while {child_name} records reference it",
            )
    for child_name in unit["has_many"]:
        child = next((item for item in UNITS.values() if item["model_name"] == child_name), None)
        if child is None or child["belongs_to"] is None:
            continue
        relation = child["belongs_to"]
        if relation["on_delete"] != "cascade":
            continue
        child["controller"].records = [
            item
            for item in records_of(child)
            if getattr(item, relation["field"]) != record_id
        ]
    unit["controller"].records = [item for item in records_of(unit) if item.id != record_id]
    return {"status": 204}


def parse_query(unit, query):
    limit = 100
    offset = 0
    filters = []
    sort_field = None
    descending = False
    seen_order = False
    seen = []
    if query:
        for part in query.split("&"):
            if "=" not in part:
                raise QueryError(f"`{part}` is not a key=value pair")
            key, raw = part.split("=", 1)
            key = unquote_plus(key, encoding="utf-8", errors="replace")
            raw = unquote_plus(raw, encoding="utf-8", errors="replace")
            if key in seen:
                raise QueryError(f"duplicate `{key}` parameter")
            seen.append(key)
            if key == "limit":
                if not re.fullmatch(r"\d+", raw) or not (1 <= int(raw) <= 100):
                    raise QueryError("`limit` must be an integer from 1 to 100")
                limit = int(raw)
            elif key == "offset":
                if not re.fullmatch(r"\d+", raw):
                    raise QueryError("`offset` must be a non-negative integer")
                offset = int(raw)
            elif key == "sort":
                if raw not in unit["sorts"]:
                    if not unit["sorts"]:
                        allowed = "sort is not supported"
                    else:
                        allowed = "`sort` must be one of: " + ", ".join(unit["sorts"])
                    raise QueryError(allowed)
                sort_field = raw
            elif key == "order":
                seen_order = True
                if raw == "asc":
                    descending = False
                elif raw == "desc":
                    descending = True
                else:
                    raise QueryError("`order` must be asc or desc")
            else:
                if key not in unit["filters"]:
                    raise QueryError(f"unknown filter `{key}`")
                kind = field_type(unit, key)
                if kind == "string":
                    filters.append((key, raw))
                elif kind == "integer":
                    if not re.fullmatch(r"-?\d+", raw):
                        raise QueryError(f"filter `{key}` needs a integer value")
                    filters.append((key, int(raw)))
                elif kind == "boolean":
                    if raw == "true":
                        filters.append((key, True))
                    elif raw == "false":
                        filters.append((key, False))
                    else:
                        raise QueryError(f"filter `{key}` needs a boolean value")
                else:
                    raise QueryError(f"unknown filter `{key}`")
    if seen_order and sort_field is None:
        raise QueryError("`order` needs `sort`")
    return limit, offset, filters, sort_field, descending


def compare_values(left, right):
    left = int(left) if isinstance(left, bool) else left
    right = int(right) if isinstance(right, bool) else right
    return (left > right) - (left < right)


def index_records(unit, query, extra_filters):
    try:
        limit, offset, filters, sort_field, descending = parse_query(unit, query)
    except QueryError as problem:
        return error(400, f"invalid query: {problem}")
    filters.extend(extra_filters)
    records = unit["controller"].index(1_000_000, 0)["body"]
    records = [
        record
        for record in records
        if all(getattr(record, name) == value for name, value in filters)
    ]

    def compare_records(left, right):
        order = compare_values(
            getattr(left, sort_field), getattr(right, sort_field)
        )
        if descending:
            order = -order
        if order == 0:
            order = (left.id > right.id) - (left.id < right.id)
        return order

    if sort_field is not None:
        records.sort(key=functools.cmp_to_key(compare_records))
    else:
        records.sort(key=lambda item: item.id)
    return {"status": 200, "body": records[offset : offset + limit]}


def parse_id(raw):
    if raw is None or not re.fullmatch(r"-?\d+", raw):
        return None
    return int(raw)


def route(method, path, body):
    if "?" in path:
        raw_path, query = path.split("?", 1)
    else:
        raw_path, query = path, ""
    parts = [unquote_plus(part, encoding="utf-8", errors="replace") for part in raw_path.split("/") if part]
    if not parts:
        return error(404, "not found")
    nested = 3 <= len(parts) <= 4 and parts[0] in UNITS and parts[2] in UNITS
    if nested:
        unit = UNITS[parts[2]]
        member_id_raw = parts[3] if len(parts) == 4 else None
    else:
        unit = UNITS.get(parts[0])
        member_id_raw = parts[1] if len(parts) >= 2 else None
    if unit is None:
        return error(404, "resource not found")
    override_field = None
    override_value = None
    extra_filters = []
    if nested and unit["belongs_to"] is not None:
        relation = unit["belongs_to"]
        parent_id = parse_id(parts[1])
        if parent_id is None:
            return error(400, f"invalid query: `{relation['field']}` must be an integer")
        override_field = relation["field"]
        override_value = parent_id
        extra_filters.append((relation["field"], parent_id))
    if member_id_raw is None or member_id_raw == "new":
        if method == "GET":
            return index_records(unit, query, extra_filters)
        if method == "POST":
            parsed = json.loads(body) if body else {}
            return create_record(unit, parsed, override_field, override_value)
        return error(404, "not found")
    if parts[-1] == "edit":
        return error(404, "not found")
    record_id = parse_id(member_id_raw)
    if record_id is None:
        return error(400, "invalid id")
    if method == "GET":
        return unit["controller"].show(record_id)
    if method in ("PATCH", "PUT"):
        parsed = json.loads(body) if body else {}
        return update_record(unit, record_id, parsed, override_field, override_value)
    if method == "DELETE":
        return destroy_record(unit, record_id)
    return error(404, "not found")


def route_and_serialize(method, target, body):
    result = route(method, target, body)
    if "error" in result:
        return result["status"], {"error": result["error"]}
    if result["status"] == 204:
        return 204, None
    payload = result["body"]
    raw_path = target.split("?", 1)[0]
    parts = [part for part in raw_path.split("/") if part]
    if isinstance(payload, list):
        segment = parts[2] if len(parts) >= 3 and parts[2] in UNITS else parts[0]
        unit = UNITS[segment]
        return 200, [record_json(unit, item) for item in payload]
    unit = next(item for item in UNITS.values() if item["model_class"] is payload.__class__)
    return result["status"], record_json(unit, payload)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):
        return

    def respond(self, method):
        length = int(self.headers.get("Content-Length", "0") or "0")
        body = self.rfile.read(length).decode("utf-8") if length else ""
        try:
            status, payload = route_and_serialize(method, self.path, body)
        except Exception as problem:  # noqa: BLE001 - report harness faults as 500
            status, payload = 500, {"error": f"parity harness: {problem}"}
        data = b"" if payload is None else json.dumps(payload, separators=(",", ":")).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("x-iron-core-revision", REVISION)
        self.send_header("Connection", "close")
        self.end_headers()
        if data and method != "HEAD":
            self.wfile.write(data)
        self.close_connection = True

    def do_GET(self):
        self.respond("GET")

    def do_POST(self):
        self.respond("POST")

    def do_PATCH(self):
        self.respond("PATCH")

    def do_PUT(self):
        self.respond("PUT")

    def do_DELETE(self):
        self.respond("DELETE")


server = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
server.serve_forever()
