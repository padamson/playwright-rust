# ADR 0008: One signature for the `evaluate` family

**Status:** Accepted

**Date:** 2026-12-05

**Related Documents:**
- [ADR 0004: Argument serialization and typed results for evaluate()](0004-generic-evaluate.md), whose signature this supersedes
- [Implementation plan: v0.22 evaluate signatures](../implementation-plans/v0.22-evaluate-signatures.md)

---

## Context and Problem Statement

ADR 0004 gave `Page::evaluate` an optional argument and a typed result:
`evaluate<T: Serialize, U: DeserializeOwned>(&self, expression, arg:
Option<&T>) -> Result<U>`. The receivers added after it each made their own
choice, and by 0.21 there were two argument shapes (`Option<&T>` and
`Option<T>`), two generic orders (`<T, U>` on `Page`, `<R, T>` on `Worker`,
`JSHandle` and `Locator`), and an untyped `Frame::evaluate` that returned
`serde_json::Value`.

The `Option` is what hurt. Rust cannot infer the `T` inside a bare `None`, so
a typed call with no argument had to name it: `None::<&()>` on `Page`,
`Frame` and `JSHandle`, `None::<()>` on `Worker` and `Locator`. The crate's
own tests, examples and skill wrote that 61 times, downstream use ran into
it twice in July 2026, and ADR 0004's own no-argument example,
`page.evaluate("() => 42", None)`, does not compile. The shipped skill told
readers `page.evaluate::<R, T>`, which is the wrong order for `Page`.

The roadmap's second gate is a release cycle with no public API change, so
a breaking fix has to land before that cycle starts.

### Requirements Summary

- **Functional:** one way to pass no argument, one argument, or several, on
  every receiver; the return type is the only generic a caller names.
- **Compatibility:** Playwright's method name and semantics (one
  expression, one serializable argument), and the same wire form, so no
  driver behavior changes.
- **API ergonomics:** no turbofish for the common no-argument call.

---

## Decision Drivers

1. The no-argument call, the most common one, needed a turbofish.
2. Five receivers that should read the same and did not.
3. Playwright's single `evaluate` name, which every official client keeps.
4. The quiet cycle the 1.0 gate asks for, after which this cannot change.

---

## Options Considered

### Option 1: `arg: impl Serialize`, with `()` for no argument

```rust
pub async fn evaluate<R: DeserializeOwned>(&self, expression: &str, arg: impl Serialize) -> Result<R>;
```

`()` serializes to `null`, which is what `None` sent and what Python's
`arg=None` sends. A tuple serializes as a JSON array, so several values
travel the way Playwright users pass them in other languages. Rust bindings
to other runtimes already use `()` for "no arguments": rusqlite documents
`conn.execute(sql, ())`, and mlua's `Function::call<R>(&self, args: impl
IntoLuaMulti)` takes `()`. mlua made this same move in 0.10, from
`call::<_, R>` to one nameable generic.

### Option 2: Two names

`evaluate` with no argument and `evaluate_with_arg` with one. This turns
Playwright's three methods (`evaluate`, `evaluate_all`, `evaluate_handle`)
into six, on every receiver, and leaves the name a Playwright user looks for
as the less capable one.

### Option 3: An additive no-argument sibling

Keep the current signatures and add `evaluate_no_arg`. Nothing breaks, but
the turbofish form keeps compiling next to the new one, the two generic
orders stay, and the API has two ways to do the same thing.

### Option 4: An `IntoFuture` builder

`page.evaluate(expr).arg(x).await`. The crate uses this pattern nowhere, it
needs a builder type per method, and what it saves is writing `, ()`.

---

## Decision Outcome

Option 1, on `Page`, `Frame`, `Worker`, `JSHandle` and `Locator`, and on
`Locator::evaluate_all`. `Frame::evaluate` becomes typed.

```rust
let m: Metrics = page.evaluate("() => ({ w: innerWidth })", ()).await?;
let n = page.evaluate::<i32>("x => x + 1", 5).await?;
let s = page.evaluate::<i32>("([a, b]) => a + b", (2, 3)).await?;
```

The method keeps Playwright's name. The official bindings each use their
own language's mechanism for an optional trailing argument (default
parameters in JavaScript, Python and .NET; overloads in Java), and Rust has
neither, so the mechanism differs while the name, the semantics and the
wire form stay the same.

An argument that serde refuses (a map with non-string keys, say) returns
`Error::InvalidArgument`. Before, the serializer turned the refusal into
`null`, and the function ran with no argument and no error. For the same
reason the public `serialize_argument` now takes a `serde_json::Value`,
which always serializes, instead of any `Serialize` type. A result that
does not deserialize into `R` is `Error::Json` on every receiver, through
one `parse_evaluate_result`; before, `Worker`, `JSHandle` and `Locator`
each wrapped it in `Error::ProtocolError`.

`evaluate_handle` on `Frame`, `Worker` and `JSHandle` takes the same `arg`
and returns `Arc<JSHandle>`, as `wait_for_function` already did;
`JSHandle::get_property` and `get_properties` follow, so every public method
that returns a handle returns `Arc<JSHandle>`. Python has
one `evaluate_handle` that returns a `JSHandle` and `JSHandle.as_element()`
to reach the element, and the crate now matches it: `Frame::evaluate_handle`
used to return `Arc<ElementHandle>`, with a second `evaluate_handle_js` for
other values. `as_element` is synchronous and cannot fail, as Python's is:
it views the handle's own channel-owner state as an `ElementHandle` rather
than looking the guid up in the connection's registry, which the handle's
disposal empties.

The serialization module ADR 0004 describes is otherwise unchanged.

---

## Consequences

### Positive

- The no-argument call needs no turbofish, and a call that names a type
  names only the return type.
- Every receiver reads the same, so one paragraph in the skill covers them.
- A bad argument is an error instead of a silent `null`.

### Negative

- Breaking for every caller. The migration is mechanical: `None::<&()>`,
  `None::<()>` and `None` become `()`; `Some(&x)` becomes `&x`; a turbofish
  keeps only the return type; `evaluate::<serde_json::Value>` keeps
  `Frame::evaluate`'s old result.
- `Option<T>` is itself `Serialize`, so an old `None::<&()>` still compiles
  and still sends `null`. The compiler does not find those call sites; the
  CHANGELOG's migration list does.
- `Frame::evaluate`'s old turbofish named the argument type, and the new one
  names the return type, so `frame.evaluate::<String>(expr, Some(&msg))`
  compiles under both and fails at runtime under the new one when the
  function does not return a string.

### Risks and Mitigations

- **A caller passes `None` meaning "no argument" through a generic
  wrapper.** It still sends `null`, which is what the driver received
  before, so behavior is unchanged.

---

## Validation

- Unit tests in `evaluate_conversion.rs`: `()` goes out as `null`, a tuple
  as an array, a struct as an object, and a map with tuple keys as
  `InvalidArgument`.
- Integration tests in `tests/integration/evaluate_arguments.rs`: no
  argument, a struct, and a tuple on each receiver, on Chromium, with a
  Firefox and WebKit smoke test in the ignored lane.

---

## References

- Playwright `evaluate`: <https://playwright.dev/docs/api/class-page#page-evaluate>
- rusqlite `Connection::execute`: <https://docs.rs/rusqlite/latest/rusqlite/struct.Connection.html#method.execute>
- mlua 0.10 changelog: <https://github.com/mlua-rs/mlua/blob/main/CHANGELOG.md>
