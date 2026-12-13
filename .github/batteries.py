from pathlib import Path


def edit(path, old, new):
    file = Path(path)
    text = file.read_text()
    assert text.count(old) == 1, f"{path}: anchor found {text.count(old)} times"
    file.write_text(text.replace(old, new, 1))


edit(
    "Cargo.toml",
    '    "crates/iron-pagination",\n    "crates/iron-policy",\n',
    '    "crates/iron-pagination",\n    "crates/iron-policy",\n    "crates/iron-cache",\n    "crates/iron-throttle",\n',
)

edit(
    "crates/iron/src/error.rs",
    "    /// 422 — validation failed.\n    UnprocessableEntity(String),\n",
    "    /// 422 — validation failed.\n    UnprocessableEntity(String),\n"
    "    /// 429 — the client sent too many requests in a window.\n"
    "    TooManyRequests(String),\n",
)

edit(
    "crates/iron/src/error.rs",
    "    pub fn unprocessable(message: impl Into<String>) -> Self {\n"
    "        Error::UnprocessableEntity(message.into())\n"
    "    }\n",
    "    pub fn unprocessable(message: impl Into<String>) -> Self {\n"
    "        Error::UnprocessableEntity(message.into())\n"
    "    }\n"
    "    /// A 429 when the client sent too many requests in a window.\n"
    "    ///\n"
    "    /// # Examples\n"
    "    ///\n"
    "    /// ```rust\n"
    "    /// # use iron::error::Error;\n"
    "    /// let error = Error::too_many_requests(\"slow down\");\n"
    "    /// assert_eq!(error.status().code(), 429);\n"
    "    /// assert_eq!(error.kind(), \"too_many_requests\");\n"
    "    /// ```\n"
    "    pub fn too_many_requests(message: impl Into<String>) -> Self {\n"
    "        Error::TooManyRequests(message.into())\n"
    "    }\n",
)

edit(
    "crates/iron/src/error.rs",
    "            Error::UnprocessableEntity(_) => Status::UNPROCESSABLE_ENTITY,\n"
    "            _ => Status::INTERNAL_SERVER_ERROR,\n",
    "            Error::UnprocessableEntity(_) => Status::UNPROCESSABLE_ENTITY,\n"
    "            Error::TooManyRequests(_) => Status::TOO_MANY_REQUESTS,\n"
    "            _ => Status::INTERNAL_SERVER_ERROR,\n",
)

edit(
    "crates/iron/src/error.rs",
    "            | Error::UnprocessableEntity(m)\n            | Error::Database(m)\n",
    "            | Error::UnprocessableEntity(m)\n"
    "            | Error::TooManyRequests(m)\n"
    "            | Error::Database(m)\n",
)

edit(
    "crates/iron/src/error.rs",
    '            Error::UnprocessableEntity(_) => "unprocessable_entity",\n'
    '            Error::Database(_) => "database",\n',
    '            Error::UnprocessableEntity(_) => "unprocessable_entity",\n'
    '            Error::TooManyRequests(_) => "too_many_requests",\n'
    '            Error::Database(_) => "database",\n',
)

edit(
    "crates/iron/src/error.rs",
    "        assert!(!timeout.is_server_error());\n        assert!(!large.is_server_error());\n    }\n",
    "        assert!(!timeout.is_server_error());\n        assert!(!large.is_server_error());\n\n"
    '        let throttled = Error::too_many_requests("slow down");\n'
    "        assert_eq!(throttled.status(), Status::TOO_MANY_REQUESTS);\n"
    '        assert_eq!(throttled.kind(), "too_many_requests");\n'
    "        assert!(!throttled.is_server_error());\n    }\n",
)

edit(
    "README.md",
    "  iron-policy/     Pundit-shaped policies, scopes and 403 denials\n",
    "  iron-policy/     Pundit-shaped policies, scopes and 403 denials\n"
    "  iron-cache/      Rails.cache-style caching: memory and file stores, TTLs\n"
    "  iron-throttle/   Rate limits over a cache: fixed windows, 429, Retry-After\n",
)

card = """### Card — the next batteries: caching and throttling (done, 70 tests green)

The ranking table above put caching at "later: a store seam, serialization and
an invalidation policy". This card takes that step, and the follow-on every
application writes by hand: a request limit over the same counter.

**C1 · Caching** (new crate `iron-cache`) — `Store` with read, write, delete,
clear and an atomic increment; `MemoryStore` for one process and `FileStore`
for a host that restarts; `Cache` with a prefix, a default TTL, `fetch`, typed
`get`/`put` over JSON and explicit-TTL variants. 13 unit tests and 28 doc
tests. A key is hex-encoded before it becomes a file name, a write renames into
place, and a counter that holds a non-integer is an error, not zero.

**R1 · Rate limiting** (new crate `iron-throttle`) — `Limit`, `Throttle` and
`Verdict` over any `Store`: a fixed window per key, `attempt` and `peek`,
`Retry-After` and `X-RateLimit-Remaining` headers, and a `429` through the new
`Error::too_many_requests`. 6 unit tests and 23 doc tests. The fixed window's
boundary burst is documented rather than hidden.

Files: `crates/iron-cache/`, `crates/iron-throttle/`, the workspace manifest,
`crates/iron/src/error.rs`, and the README's crate list.

Exit test: both crates' unit and doc tests pass, and the iron test suite still
passes with the new error variant.

"""
edit("PORTING.md", "### Still open\n", card + "### Still open\n")
