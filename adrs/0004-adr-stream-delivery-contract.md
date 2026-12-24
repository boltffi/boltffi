# ADR: Stream Delivery Contract. One Buffer, Declared in Rust

## Status
Proposed

## Authors
- [Henrik](https://github.com/akesson)

## Date
2026-11-27

---

## 1. Background and Problem

### 1.1 One declaration, a different stream per target

```rust
#[ffi_stream(item = Chunk)]
pub fn chunks(&self) -> Arc<EventSubscription<Chunk>> {
    self.producer.subscribe()          // StreamProducer::new(256)
}
```

The Rust code sizes the ring at 256 items. What a consumer gets from `chunks()`
in async mode depends on the target:

| target | host type | a slow consumer | subscribes |
|---|---|---|---|
| Swift | `AsyncStream`, `.unbounded` | host buffer grows without limit | at the call |
| Dart | `StreamController`, no `onPause` | host buffer grows without limit | at the call |
| Kotlin | `callbackFlow`, 64-slot channel | channel fills, then the ring, new items dropped | some time after `collect` |
| C# | `IAsyncEnumerable` pull loop | ring fills, new items dropped | in the first `MoveNextAsync` |
| TypeScript | `AsyncIterable` pull loop | ring fills, new items dropped | at the call |

Swift and Dart drain the ring into a second, unbounded buffer, so the declared
256 never applies. Before #703 Kotlin did the opposite: a hidden 64-slot channel
dropped items while the ring still had room, and a 200-item burst delivered 65.
Since #703 `send` suspends instead, but the channel's 64 slots still add to the
ring's 256.

The ring itself rounds the capacity up to a power of two, so
`StreamProducer::new(100)` buffers 128.

No document says which of these a stream promises. A consumer cannot write
correct code against it, and a new backend has nothing to implement against, so
it adds one more row.

### 1.2 Places where items or subscriptions are lost today

Found by reading main at `2f93f706`. The Kotlin cases were also reproduced in
July on 0.27.5.

- **Before registration.** `callbackFlow` runs its block in a coroutine of its
  own, so a Kotlin consumer cannot tell when the subscription exists. An item
  pushed after `collect` is called can still be lost. The Kotlin demo tests
  work around it with `delay(100)`.
- **Ring full.** `push_event` returns `false` and `StreamProducer::push` drops
  that result. Neither the producer nor the consumer can see the loss.
- **Subscriber slots full.** The 33rd `subscribe()` on a `StreamProducer`
  returns a subscription that never receives an item. The only signal is an
  `eprintln!`.
- **Subscribing while another thread pushes.** `subscribe()` frees the slot of
  a dropped subscriber while a `push` on another thread may be reading it, so
  that push can read freed memory.
- **Producer dropped.** `StreamProducer` holds weak references and has no
  `Drop`. Its subscribers are never told the stream ended and wait forever.
- **Closed with items buffered.** `wait_for_events` and `poll` report the close
  before they look at the ring, so each host has to read the ring once more
  after the close. The C# pull loop and the Java publisher do not: they end as
  soon as `wait` reports the close, and items pushed just before the close are
  freed undelivered.
- **Freed while a call is in flight.** Java, Kotlin and Swift free the
  subscription on the cancelling thread while another thread is inside `wait`,
  `pop_batch` or `poll` on it, and a C# batch subscription does the same in
  `Dispose()`. That call then reads freed memory. A Kotlin batch subscription
  also accepts calls after `close()`.
- **Owner freed before registration, in C#.** A method stream passes only
  `self.Handle` to the enumerable and subscribes in the first `MoveNextAsync`.
  If the owner is finalized in between, subscribe reads a freed handle.
- **Consumer abandoned.** A collection that is never cancelled keeps its
  subscription registered, and every later push clones into its ring. A Kotlin
  `Flow` whose scope is leaked never reaches `awaitClose`, and while it waits
  for items its continuation sits in a global map, so the garbage collector
  cannot release it either.
- **No current value.** A stream delivers only what is pushed after
  registration. A consumer that shows state reads a getter and then subscribes,
  and a change between the two is lost.
- **Two threads on one ring.** `SpscRingBuffer` is `pub` and `Sync`, with
  `push` and `pop` on `&self`, but it is built for one producer and one
  consumer and takes no lock. Two concurrent pushes can write the same slot.
  Two consumers on one `Arc<EventSubscription>` can read the same slot and
  free its item twice, which is undefined behavior from safe code.

## 2. Decision

The subscription ring is the only buffer. Its size and overflow policy are
declared in Rust, where the ring is built. Every target delivers from that ring
at the consumer's pace and follows one lifecycle.

### 2.1 The ring is the only buffer

A host must not put a lossy or unbounded buffer of its own between the ring and
the consumer. Delivery is a pull loop or a suspending push.

C#, TypeScript and Java's callback mode already deliver this way. Kotlin
replaces `callbackFlow` with a `flow { }` pull loop, which has no channel:

```kotlin
fun EventBus.events(): Flow<Event> = flow {
    val subscription = Native.subscribe(boltffiHandle())
    try {
        while (true) {
            val items = popBatch(subscription, 16)
            items.forEach { emit(it) }
            if (items.isNotEmpty()) continue
            if (awaitPoll(subscription) == CLOSED) break
        }
    } finally {
        unsubscribe(subscription)
        free(subscription)
    }
}
```

The loop does not drain after the close. The runtime reports the close only
when the ring is empty (rule 4), so no host has to order the two. This holds
once step 1 of the rollout has closed the race between a push and the close.

Swift keeps `AsyncStream` and builds it with `init(unfolding:onCancel:)`, which
runs a closure once per `next()` and holds no buffer:

```swift
func events() -> AsyncStream<Event> {
    let subscription = Subscription(subscribe(handle))  // deinit releases it
    return AsyncStream(
        unfolding: { await subscription.next() },  // pop, or await the poll
        onCancel: { subscription.cancel() }
    )
}
```

`onCancel` unsubscribes, which wakes a waiting poll. Without it a consumer
cancelled while it waits stays suspended. It runs only when the consumer's task
is cancelled: a consumer that leaves the loop another way releases the
subscription when the stream value is dropped (rule 5). Two tasks that iterate
one stream run the closure at the same time, so the closure lets one pull
through at a time. A fallible stream uses `AsyncThrowingStream(unfolding:)`,
which has no `onCancel`, so its closure wraps the wait in
`withTaskCancellationHandler`.

Dart stops draining while its listener is paused.

### 2.2 Capacity and overflow are declared in Rust

The function body builds the subscription, so the attribute cannot size it. The
policy goes where the capacity already is, on `EventSubscription`.
`StreamProducer` takes the same calls and applies them to each subscription it
creates.

```rust
EventSubscription::new(256)                                 // DropNewest, as today
EventSubscription::new(4096).overflow(Overflow::DropOldest)
EventSubscription::unbounded()
```

| policy | a push into a full ring | consumer observes |
|---|---|---|
| `DropNewest`, the default | the new item is discarded | a gap |
| `DropOldest` | the oldest unread item is discarded | a gap |

`unbounded()` is a capacity, not a policy, and takes no `overflow`. Kotlin's
`Channel.UNLIMITED` and Swift's `.unbounded` are spelled the same way.

A stream that must not have gaps fails instead. Only a fallible stream (#933)
can do that, and the Rust code supplies the error:

```rust
EventSubscription::<Chunk, BodyError>::fallible(256)
    .fail_on_overflow(|| BodyError::ConsumerTooSlow)
```

The consumer receives every item pushed before the overflow and then
`BodyError::ConsumerTooSlow`, through the `fail` that #933 adds. A stream
without `error = E` has no `fail_on_overflow`, so it cannot be configured to
fail in a way the host would show as a normal end.

The ring holds exactly the declared number of items. It may still allocate a
power of two, but a push into a ring holding `capacity` items overflows.

`push` returns how many subscribers took the item and how many dropped it. Each
`EventSubscription` counts `delivered` and `dropped` on the Rust side, and
`StreamProducer` keeps the totals over all its subscriptions. Async host types
(`Flow`, `IAsyncEnumerable`, `Stream`, `AsyncIterable`) have no place to show a
count, and a cold type makes a new subscription per collection, which the crate
cannot tell apart. To show consumers loss, a crate exports the producer's total
as a method or uses `fail_on_overflow`.

`push` is safe to call from several threads and never waits for room in the
ring. It may take a short lock, held only while an item is moved in or out and
never while a consumer runs.

`StreamProducer` keeps its subscribers in a list behind a lock of its own. The
lock is held only to read or change the list, never while an item is cloned or
pushed or a consumer is woken, so a consumer woken by a push can subscribe or
cancel. The number of subscribers has no limit, and `subscribe()` always
returns a live subscription. A subscription that was dropped or has ended
leaves the list at the next `push` or `subscribe()`. The `MAX_SUBSCRIBERS`
parameter goes away.

A stream that carries state, where only the current value matters, uses:

```rust
StreamProducer::latest(initial)    // one slot, replayed to each new subscription
```

The producer keeps the last pushed value, starting with `initial`, and each
subscription holds one slot. A new subscription starts with the current value,
and no later push is delivered before it. A push replaces an unread value
without counting it as dropped. Only the producer holds the value to replay, so
this is declared there and not on `EventSubscription`. Kotlin's `StateFlow` and
`tokio::sync::watch` deliver the same way. The host type does not change: a
Kotlin consumer turns its `Flow` into a `StateFlow` with `stateIn`.

### 2.3 Lifecycle

These rules go into `streaming.mdx` as the contract.

1. **Registration.** A subscription has one consumer. On a hot host type
   (Swift, Dart, TypeScript, Java, and batch mode everywhere) it is registered
   when the generated stream function is called. On a cold host type (Kotlin
   `Flow`, C# `IAsyncEnumerable`) each collection is its own subscription,
   registered inside the call that starts it (`collect`, the first
   `MoveNextAsync`) before that call first suspends. A cold stream keeps its
   owning object alive until it has registered. An item pushed after
   registration is delivered or counted as dropped. A `latest` subscription
   also starts with the value current at registration.
2. **Order.** Items arrive in push order, per subscription.
3. **Completeness.** An unbounded stream and a stream with `fail_on_overflow`
   have no gaps. `DropNewest` and `DropOldest` streams may have gaps, and
   `dropped` counts them. A `latest` stream skips replaced values without
   counting them, and its consumer always reaches the last value pushed.
4. **Termination.** A subscription ends exactly once: *ended* (the producer
   closed it or was dropped), *failed*, or *cancelled* by the consumer. Buffered
   items are delivered before *ended* and *failed*. The runtime orders this:
   `wait` and `poll` report buffered items before they report the close. After
   *cancelled* nothing more is delivered: the host stops pulling when its
   consumer cancels.
5. **Abandonment.** A stream object that becomes unreachable, whether it was
   never iterated or was dropped between pulls, still releases its
   subscription: by `deinit` in Swift, a `Cleaner` on the JVM, a finalizer in
   C#, a `NativeFinalizer` in Dart, a `FinalizationRegistry` in TypeScript,
   `__del__` in Python. A collection suspended while
   it waits for items is reachable through its pending poll. It is live, and
   only cancellation ends it.
6. **Freeing.** A subscription is freed once, after it has ended, been
   cancelled or been abandoned, and only when no call on it is in flight. No
   call starts after the free. Cancelling unsubscribes first, which wakes a
   waiting `wait` or `poll`, so the free does not wait for a timeout. A host
   gets this by making every call from one task, as the `flow { }` loop does,
   or by counting the calls in flight and letting the last one free.

Rule 1 keeps a Kotlin `Flow` cold, so `repeatOnLifecycle`, `retry` and
`shareIn` keep working. A consumer that needs "collect, then emit" without a
race starts the collector with `CoroutineStart.UNDISPATCHED`.

Returning the same `Arc<EventSubscription>` from two calls gives two consumers
one subscription. Each item reaches one of them, and the first to cancel ends
it for both. The `Sensor` example in `streaming.mdx` does this today and
changes to a `StreamProducer`.

### 2.4 Conformance

Each rule becomes a `demo_case` on the demo `EventBus`. The `demo-tests audit`
job already makes every target either pass each case or record an
`ImplementationGap`. A target calls streams stable when these cases pass.

Rule 6 is the exception. A demo case cannot make a cancel land while a call is
inside the library, so each backend checks it with a fake native call that
stays open until the cancel has returned.

## 3. Rollout

1. Loss that is already a bug: a ring that is safe for several producers and
   consumers, buffered items reported before the close, subscriptions freed
   only after in-flight calls return (rule 6), the counters and the `push`
   result, exact ring capacity, ending subscribers when the producer drops,
   the subscriber list without a limit, which also removes the freed-memory
   read in `push`, a push that races the close on another thread, and keeping
   the owner alive until registration in C#. The contract text lands here with
   a table of which targets meet which rule, and each later step updates the
   table.
2. Kotlin moves to the `flow { }` pull loop of 2.1, and the demo tests drop
   `delay(100)`.
3. Swift and Dart deliver at the consumer's pace, and `unbounded()` lands in the
   same PR.
4. `DropOldest`, and `StreamProducer::latest` built on it. `fail_on_overflow`
   follows #933.
5. Release of abandoned subscriptions, per target. A `Cleaner` or finalizer
   follows rule 6 too: it does not free a subscription that a call is still
   using.

Step 1 is several PRs and each later step is one. Each PR carries the
conformance cases for its rules.

## 4. Alternatives considered

### 4.1 Declare the policy on `#[ffi_stream]` or in `boltffi.toml`

```rust
#[ffi_stream(item = Chunk, capacity = 4096, overflow = "drop_oldest")]
pub fn chunks(&self) -> Arc<EventSubscription<Chunk>> { self.producer.subscribe() }
```

The body has already built the ring with its own capacity, so the two
declarations can disagree. Hosts do not need the values either, because under
2.1 they hold no buffer.

### 4.2 Register at the call on every target

One rule for every target is simpler to state. But a Kotlin `Flow` and a C#
`IAsyncEnumerable` would then be collectable once, and this fails on the first
background and foreground cycle:

```kotlin
val events = bus.events()
repeatOnLifecycle(STARTED) { events.collect { } }
```

A flow that is created and never collected would also stay subscribed until it
is garbage collected.

### 4.3 A built-in overflow error on every stream

`Overflow::Fail` could carry an error type that BoltFFI defines. Every stream
would then need a failing host type, such as a throwing sequence in Swift, even
if the crate never chooses to fail. With `fail_on_overflow` the consumer sees
one error type, the one the crate declared.

### 4.4 Let each host choose its buffering

This is the current approach. The declared capacity means something different
on each target, and a library built on streams, such as an HTTP body stream,
cannot promise more than the weakest target does.

### 4.5 Block the producer when the ring is full

`push` is called from synchronous Rust, often from a callback that cannot wait
for a consumer. Node's `write()`, Kotlin's `tryEmit` and Swift's `yield` all
return a result and do not suspend the caller. A hook that wakes the producer
when space is free can follow if a use case needs it.

### 4.6 Leave replaying the current value to the crate

```rust
pub fn state(&self) -> Arc<EventSubscription<State>> {
    let subscription = self.producer.subscribe();
    subscription.push_event(self.current());
    subscription
}
```

A push that lands after `current()` is read and before `push_event` is
delivered first, and the older value arrives after it. The consumer stays on
the old value until the next change. Seeding before `subscribe` misses that
push instead. Only the producer can order the first value against its own
pushes.

### 4.7 Keep a fixed number of subscriber slots

A fixed array of slots lets `push` walk the subscribers without a lock. It also
needs a rule for the subscriber that finds no free slot, and a `try_subscribe`
so the crate can report it. A list has no limit, so neither is needed. Its
lock is held only to read or change the list, so a push still does not wait
while another push delivers.

### 4.8 A generated `AsyncSequence` in Swift

A generated sequence type delivers the same way, but it changes the return type
and breaks code that names `AsyncStream<T>`. `AsyncStream(unfolding:)` is
already pull based.

## 5. Consequences

- A stream delivers the same items on every target, and the Rust code that
  builds it says which items can be lost.
- Loss is counted on the Rust side, in the `push` result and the producer's
  totals. A consumer sees it only if the crate exports the total or uses
  `fail_on_overflow`.
- A new backend implements six rules and passes the conformance cases.
- A crate can publish state as a stream, and a new consumer cannot miss a
  change made while it subscribes.
- Swift and Dart consumers that fall behind now lose items under the default
  policy, where before they used more memory. The crate declares
  `unbounded()` to keep the old behavior.
- `StreamProducer` loses its `MAX_SUBSCRIBERS` parameter, which breaks Rust
  code that names it, as in `StreamProducer<Event, 64>`.
- `StreamProducer::push` returns counts instead of `()`, which breaks Rust code
  that uses it as the tail expression of a function returning `()`.
- The ring is no longer lock-free. Each push and each read takes an
  uncontended lock, which adds about 14 ns to a push and read pair on one
  thread, and nothing measurable when the producer and the consumer run on
  separate threads.
- Cancelling or closing a subscription can return before it is freed. A call
  still in flight frees it when that call returns.
- The ring needs more work. It is fixed-size, and only a consumer moves the
  read index. `DropOldest` needs the producer to evict, `unbounded()` needs a
  queue that grows, and `latest` needs the producer to order a subscription's
  first value against concurrent pushes.
