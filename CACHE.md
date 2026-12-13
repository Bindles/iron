# Caching

`iron-cache` is a small, framework-neutral cache: one asynchronous `Store`
seam, a `Cache` handle, a memory store and a file store. It is the
`Rails.cache` shape without a global. A cache is a key, a byte value and an
optional time to live; a miss is normal.

| Rails | iron |
|---|---|
| `Rails.cache.read("k")` | `cache.read("k").await?` |
| `Rails.cache.write("k", v, expires_in: 5.minutes)` | `cache.write_with_ttl("k", v, ttl).await?` |
| `Rails.cache.fetch("k") { ... }` | `cache.fetch("k", || async { ... }).await?` |
| `Rails.cache.delete("k")` | `cache.delete("k").await?` |
| `Rails.cache.clear` | `cache.clear().await?` |
| `Rails.cache.increment("k")` | `cache.increment("k", 1).await?` |

## One handle, one store

```rust
use std::time::Duration;
use iron_cache::{Cache, MemoryStore};

#[tokio::main]
async fn main() -> iron_cache::Result<()> {
    let cache = Cache::new(MemoryStore::new())
        .with_prefix("blog")
        .with_ttl(Duration::from_secs(30));

    cache.write("posts:1", b"[]".to_vec()).await?;
    assert_eq!(cache.read("posts:1").await?, Some(b"[]".to_vec()));

    let html = cache
        .fetch("posts:index", || async { Ok(b"<h1>Posts</h1>".to_vec()) })
        .await?;
    Ok(())
}
```

`Cache::new` takes any `Store`. `Cache::with_store` takes an
`Arc<dyn Store>` that is already shared. `with_prefix` puts a literal prefix
in front of every key (`blog:posts:1`), and `with_ttl` sets the default TTL
for writes. A clone shares the store, so a controller and a job see the same
entries; the prefix and default TTL are per handle.

## Stores

| Store | Lives in | Survives a restart | Coordination |
|---|---|---|---|
| `MemoryStore` | one process | no | one lock inside the store |
| `FileStore` | one host | yes | no lock across processes or hosts |

`FileStore::new(root)` creates the root and writes one file per entry. It
encodes the key before it becomes a file name, stores the TTL with the value,
and treats a corrupt file as an error rather than a hit. It does not lock
across two processes, so do not point two writers at one root and expect
`increment` to stay serialized.

The `Store` trait has five operations: `read`, `write`, `delete`, `clear` and
`increment`. A Redis, NATS or database adapter is not shipped; implement
`Store` for the backend the application already runs. A backend that cannot
count atomically must reject `increment`; it must not return a number a second
caller can also receive.

## TTLs and misses

`write` uses the handle's default TTL. `write_with_ttl` overrides it for one
value. `None` means "keep it until it is overwritten or the store drops it" —
the trait does not promise durability.

An expired entry is a miss: `read` returns `Ok(None)`, not an error. The store
checks the deadline when it reads. A `read` error means the store could not
answer; the caller decides whether the request can go on without the cache.

`clear` removes every entry in the store, including entries under other
prefixes. The trait cannot enumerate one prefix, so a partial clear would be a
promise the seam cannot keep.

## `fetch` computes once per miss

`fetch` returns a hit without calling the closure. On a miss it awaits the
closure and writes the bytes it returns. It does not hold a lock across the
computation, so two callers that miss at the same time both compute; the
second write wins. This keeps one slow query from stalling the whole cache.

## Typed values and counters

`put` and `get` add a JSON layer for a value that already implements
`Serialize` / `Deserialize`, without teaching the store about the type:

```rust
#[derive(serde::Serialize, serde::Deserialize)]
struct Page {
    title: String,
}

#[tokio::main]
async fn main() -> iron_cache::Result<()> {
    let cache = iron_cache::Cache::new(iron_cache::MemoryStore::new());
    cache.put("page:1", &Page { title: "Hello".into() }).await?;
    let page: Option<Page> = cache.get("page:1").await?;
    Ok(())
}
```

`increment` adds to an integer and returns the new total. A missing key starts
at zero, so `increment("visits", 1)` returns 1. A key that holds a non-integer
is an error, not a parse guess. `increment_with_ttl` gives a new counter its
TTL; an existing counter keeps the deadline it was written with.

## Limits

- **Bytes, not objects.** The store sees `Vec<u8>`; JSON is the typed layer.
- **No broker or database adapter.** There is no Redis, NATS, Memcached or
  PostgreSQL store. Implement `Store` when the application needs one.
- **No tag or namespace invalidation.** `clear` is the only bulk operation.
- **No cross-host file lock.** `FileStore` is for one host. Two writers can
  race on the same key.
- **`fetch` does not deduplicate.** Simultaneous misses both compute.
- **The memory store is process-local.** A restart loses every entry.
- **A TTL is best effort.** A store may drop an entry early; a cache is not a
  database.

## Evidence

The crate has unit tests for the memory store, the file store, TTL expiry,
counters, prefixes, `fetch` and the JSON layer. Run `cargo test -p iron-cache`
for the current result. iron's cache-and-throttle example uses the crate, and
the throttle crate builds fixed-window rate limits on the same store seam.
