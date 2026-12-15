"""Rust schema_validate agrees with jsonschema on valid documents."""

from __future__ import annotations

import hirarautil.schema as schema

SCHEMA = {
    "type": "object",
    "required": ["name", "tags"],
    "properties": {
        "name": {"type": "string", "minLength": 1},
        "email": {"type": "string", "format": "email"},
        "tags": {"type": "array", "items": {"type": "string"}},
    },
    "additionalProperties": False,
}


def _python(fn):
    real = schema._native_valid
    schema._native_valid = lambda *args, **kwargs: None
    try:
        return fn()
    finally:
        schema._native_valid = real


def test_valid_document_matches_and_invalid_stays_python():
    good = {"name": "a", "tags": [], "email": "a@b.co"}
    bad = {"name": "", "tags": ["a", 2], "x": 1, "email": "nope"}

    def both():
        return (
            schema.schema_validate(good, SCHEMA),
            schema.schema_validate(bad, SCHEMA),
            schema.schema_validate('{"name": "a", "tags": []}', SCHEMA),
            schema.schema_validate({}, {"$schema": "http://json-schema.org/draft-07/schema#", "type": "object"}),
        )

    rust, py = both(), _python(both)
    assert rust[0] == py[0]
    assert rust[0]["valid"] is True and rust[0]["draft"] == "Draft202012"
    assert rust[1] == py[1] and rust[1]["valid"] is False
    assert {e["path"] for e in rust[1]["errors"]} >= {"/name", "/tags/1", "/email", ""}
    assert rust[2] == py[2] and rust[2]["valid"] is True
    assert rust[3] == py[3] and rust[3]["draft"] == "Draft7"
    ref = {
        "type": "object",
        "properties": {"name": {"$ref": "#/$defs/name"}},
        "$defs": {"name": {"type": "string", "minLength": 1}},
    }
    assert schema.schema_validate({"name": "a"}, ref)["valid"] is True
    assert schema.schema_validate({"name": ""}, ref)["valid"] is False
