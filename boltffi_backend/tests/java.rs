use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use boltffi_backend::{
    CoverageMode, DeclarationLabel, Error, GeneratedOutput,
    target::java::{JavaDesktopLoader, JavaHost, JavaVersion},
};
use boltffi_binding::DeclarationRef;

mod java_toolchain;
mod support;

use java_toolchain::{JavaCompiler, JavaEightCompilation};
use support::bindings;

const PRIMITIVE_FUNCTIONS: &str = r#"
    #[export]
    pub fn carriers(
        flag: bool,
        signed_byte: i8,
        unsigned_byte: u8,
        signed_short: i16,
        unsigned_short: u16,
        signed_word: i32,
        unsigned_word: u32,
        signed_wide: i64,
        unsigned_wide: u64,
        signed_size: isize,
        unsigned_size: usize,
        single: f32,
        double: f64,
    ) -> u64 {
        unsigned_wide
    }

    #[export]
    pub fn enabled(flag: bool) -> bool {
        flag
    }

    #[export]
    pub fn refresh() {}
"#;

const MUTABLE_PARAMETERS: &str = r#"
    #[export]
    pub fn increment(values: &mut [u64]) {
        values.iter_mut().for_each(|value| *value += 1);
    }
"#;

const MAP_FUNCTIONS: &str = r#"
    use std::collections::HashMap;

    #[export]
    pub fn echo_scores(scores: HashMap<String, u32>) -> HashMap<String, u32> { scores }
"#;

const DIRECT_RECORD_FUNCTIONS: &str = r#"
    #[repr(C)]
    #[data]
    pub struct Point {
        pub x: f64,
        pub y: f64,
        pub visible: bool,
        pub color: u32,
    }

    #[export]
    pub fn echo_point(point: Point) -> Point { point }
"#;

const DIRECT_RECORD_CALLS: &str = r#"
    #[repr(C)]
    #[data]
    pub struct Counter {
        pub value: i32,
    }

    #[data(impl)]
    impl Counter {
        pub fn new(value: i32) -> Self { Self { value } }
        pub fn zero() -> Self { Self { value: 0 } }
        pub fn current(&self) -> i32 { self.value }
        pub fn increment(&mut self, amount: i32) { self.value += amount; }
        pub fn added(&self, other: Counter) -> Counter {
            Counter { value: self.value + other.value }
        }
    }
"#;

const ASSOCIATED_CONSTANTS: &str = include_str!("fixtures/source/constant/associated.rs");

const ENUM_ALIAS_COLLISION: &str = include_str!("fixtures/source/constant/enum_alias_collision.rs");

const TOP_LEVEL_CONSTANTS: &str =
    include_str!("fixtures/source/constant/literals_and_accessors.rs");

const DATA_ENUM_CONSTANT: &str = include_str!("fixtures/source/constant/data_enum.rs");
const DATA_ENUM_ACCESSOR_CONSTANT: &str =
    include_str!("fixtures/source/constant/data_enum_accessor.rs");

const ENCODED_RECORD: &str = r#"
    #[data]
    pub struct Profile {
        pub name: String,
        pub samples: Vec<i32>,
        pub marker: Option<i32>,
    }
"#;

const RESULT_RECORD: &str = r#"
    #[data]
    pub struct ResultHolder {
        pub outcome: Result<Vec<i32>, Option<String>>,
    }
"#;

const CUSTOM_TYPES: &str = r#"
    pub struct Email(String);

    #[custom_ffi]
    impl CustomFfiConvertible for Email {
        type FfiRepr = String;
        type Error = String;

        fn into_ffi(&self) -> String { self.0.clone() }
        fn try_from_ffi(value: String) -> Result<Self, String> { Ok(Self(value)) }
    }

    custom_type!(
        pub TimestampValue,
        remote = TimestampRust,
        repr = i64,
        into_ffi = timestamp_into_ffi,
        try_from_ffi = timestamp_from_ffi,
    );

    #[data]
    pub struct Event {
        pub email: Email,
        pub timestamp: TimestampRust,
        pub attendees: Vec<Email>,
    }

    #[export]
    pub fn echo_email(email: Email) -> Email { email }

    #[export]
    pub fn echo_timestamp(timestamp: TimestampRust) -> TimestampRust { timestamp }

    #[export]
    pub fn echo_event(event: Event) -> Event { event }

    #[export]
    pub fn echo_emails(emails: Vec<Email>) -> Vec<Email> { emails }

    #[export]
    pub fn echo_timestamps(timestamps: Vec<TimestampRust>) -> Vec<TimestampRust> { timestamps }

    #[export]
    pub fn maybe_timestamp(timestamp: Option<TimestampRust>) -> Option<TimestampRust> { timestamp }
"#;

const IMPLICIT_DIRECT_RECORD_CALLS: &str = r#"
    #[data]
    pub struct Point {
        pub x: f64,
        pub y: f64,
    }

    #[data(impl)]
    impl Point {
        pub fn new(x: f64, y: f64) -> Self { Self { x, y } }
        pub fn origin() -> Self { Self { x: 0.0, y: 0.0 } }
        pub fn try_unit(x: f64, y: f64) -> Result<Self, String> {
            let length = (x * x + y * y).sqrt();
            if length == 0.0 {
                Err("cannot normalize zero vector".to_owned())
            } else {
                Ok(Self { x: x / length, y: y / length })
            }
        }
        pub fn checked_unit(x: f64, y: f64) -> Option<Self> {
            let length = (x * x + y * y).sqrt();
            (length != 0.0).then(|| Self { x: x / length, y: y / length })
        }
        pub fn distance(&self) -> f64 { (self.x * self.x + self.y * self.y).sqrt() }
        pub fn scale(&mut self, factor: f64) {
            self.x *= factor;
            self.y *= factor;
        }
        pub fn add(&self, other: Point) -> Point {
            Point { x: self.x + other.x, y: self.y + other.y }
        }
        pub fn path_length(points: Vec<Point>) -> f64 {
            points.windows(2).map(|pair| {
                let dx = pair[1].x - pair[0].x;
                let dy = pair[1].y - pair[0].y;
                (dx * dx + dy * dy).sqrt()
            }).sum()
        }
    }

    #[export]
    pub fn echo_point(point: Point) -> Point { point }
"#;

const RECORD_DEFAULTS: &str = r#"
    #[data]
    pub struct ServiceConfig {
        pub name: String,
        #[boltffi::default(3)]
        pub retries: i32,
        #[boltffi::default("standard")]
        pub region: String,
        /// Optional endpoint.
        #[boltffi::default(None)]
        pub endpoint: Option<String>,
        #[boltffi::default("https://default")]
        pub backup_endpoint: Option<String>,
    }
"#;

const CUSTOM_TYPE_DEFAULT: &str = include_str!("fixtures/source/records/custom_type_default.rs");
const PARAMETER_DEFAULTS: &str = include_str!("fixtures/source/exports/parameter_defaults.rs");

const ENUM_RECORD_DEFAULTS: &str = r#"
    #[repr(u8)]
    #[data]
    pub enum Mode {
        Fast = 1,
        Slow = 2,
    }

    #[data]
    pub enum State {
        Idle,
        Busy { progress: u32 },
    }

    #[data]
    pub struct EnumDefaults {
        #[boltffi::default(Mode::Fast)]
        pub mode: Mode,
        #[boltffi::default(State::Idle)]
        pub state: State,
    }

    #[data(impl)]
    impl EnumDefaults {
        pub fn selected(&self, #[boltffi::default(Mode::Fast)] mode: Mode) -> Mode {
            mode
        }
    }
"#;

const ERROR_RECORD: &str = r#"
    #[error]
    pub struct AppError {
        pub code: i32,
        pub message: String,
    }

    #[export]
    pub fn may_fail(valid: bool) -> Result<String, AppError> {
        match valid {
            true => Ok("ok".to_owned()),
            false => Err(AppError { code: 400, message: "invalid".to_owned() }),
        }
    }
"#;

const ENUMS: &str = r#"
    #[repr(u8)]
    #[data]
    pub enum Mode {
        Fast = 1,
        Slow = 7,
    }

    #[repr(u64)]
    #[data]
    pub enum WideMode {
        Zero = 0,
        Maximum = 18446744073709551615,
    }

    #[data(impl)]
    impl Mode {
        pub fn fast() -> Self { Self::Fast }
        pub fn is_fast(&self) -> bool { matches!(self, Self::Fast) }
    }

    #[data]
    pub enum Shape {
        Empty,
        Circle { radius: f64 },
        Label(String),
    }

    #[data(impl)]
    impl Shape {
        pub fn empty() -> Self { Self::Empty }
        pub fn is_empty(&self) -> bool { matches!(self, Self::Empty) }
    }

    #[export]
    pub fn echo_mode(value: Mode) -> Mode { value }

    #[export]
    pub fn echo_modes(values: Vec<Mode>) -> Vec<Mode> { values }

    #[export]
    pub fn echo_wide_mode(value: WideMode) -> WideMode { value }

    #[export]
    pub fn echo_shape(value: Shape) -> Shape { value }
"#;

const ERROR_ENUMS: &str = r#"
    #[error]
    pub enum ParseError {
        Missing,
        Invalid,
    }

    #[error]
    pub enum ApiError {
        Message { message: String },
        Code(i32),
    }

    #[export]
    pub fn parse(valid: bool) -> Result<i32, ParseError> {
        if valid { Ok(1) } else { Err(ParseError::Invalid) }
    }

    #[export]
    pub fn request(valid: bool) -> Result<String, ApiError> {
        if valid {
            Ok("ok".to_owned())
        } else {
            Err(ApiError::Message { message: "failed".to_owned() })
        }
    }
"#;

const CLASSES: &str = r#"
    #[export(single_threaded)]
    pub struct Counter {
        value: i32,
    }

    #[export]
    impl Counter {
        pub fn new(value: i32) -> Self { Self { value } }

        pub fn try_new(value: i32) -> Result<Self, String> {
            if value < 0 {
                Err("negative counter".to_owned())
            } else {
                Ok(Self { value })
            }
        }

        pub fn get(&self) -> i32 { self.value }

        pub fn set(&mut self, value: i32) { self.value = value; }
    }

    #[export]
    pub struct FallibleOnly {
        name: String,
    }

    #[export]
    impl FallibleOnly {
        pub fn open(name: String) -> Result<Self, String> {
            if name.is_empty() {
                Err("empty name".to_owned())
            } else {
                Ok(Self { name })
            }
        }

        pub fn name(&self) -> String { self.name.clone() }
    }

    #[export]
    pub struct Factory;

    #[export]
    impl Factory {
        pub fn new() -> Self { Self }

        pub fn make(value: i32) -> Counter { Counter { value } }

        pub fn maybe(&self, value: i32) -> Option<Counter> {
            (value >= 0).then_some(Counter { value })
        }

        pub fn read(&self, counter: &Counter) -> i32 { counter.value }
    }

    #[export]
    pub fn describe(counter: &Counter) -> String { counter.value.to_string() }

    #[export]
    pub fn make_counter(value: i32) -> Counter { Counter { value } }

    #[export]
    pub fn maybe_counter(value: i32) -> Option<Counter> {
        (value >= 0).then_some(Counter { value })
    }
"#;

const CALLBACKS: &str = r#"
    #[repr(C)]
    #[data]
    pub struct DataPoint {
        pub x: f64,
        pub y: f64,
    }

    #[export]
    pub trait DataProvider: Send + Sync {
        fn get_count(&self) -> u32;
        fn get_item(&self, index: u32) -> DataPoint;
    }

    #[export]
    pub fn consume(provider: Box<dyn DataProvider>) -> u32 {
        provider.get_count()
    }

    #[export]
    pub trait ValueCallback {
        fn apply(&self, value: i32) -> i32;
    }

    struct Increment {
        delta: i32,
    }

    impl ValueCallback for Increment {
        fn apply(&self, value: i32) -> i32 { value + self.delta }
    }

    #[export]
    pub fn make_callback(delta: i32) -> Box<dyn ValueCallback> {
        Box::new(Increment { delta })
    }

    #[export]
    pub fn invoke_callback(callback: Box<dyn ValueCallback>, value: i32) -> i32 {
        callback.apply(value)
    }

    #[export]
    pub fn invoke_optional_callback(
        callback: Option<Box<dyn ValueCallback>>,
        value: i32,
    ) -> i32 {
        callback.map(|callback| callback.apply(value)).unwrap_or(value)
    }
"#;

const ENCODED_CALLBACKS: &str = r#"
    #[error]
    pub enum MathError {
        Invalid,
    }

    #[export]
    pub trait MessageFormatter {
        fn format(&self, value: String) -> String;
    }

    #[export]
    pub trait OptionCallback {
        fn find(&self, key: i32) -> Option<i32>;
    }

    #[export]
    pub trait ResultCallback {
        fn compute(&self, value: i32) -> Result<i32, MathError>;
    }

    #[export]
    pub fn format_value(callback: impl MessageFormatter, value: String) -> String {
        callback.format(value)
    }

    #[export]
    pub fn find_value(callback: impl OptionCallback, key: i32) -> Option<i32> {
        callback.find(key)
    }

    #[export]
    pub fn compute_value(callback: impl ResultCallback, value: i32) -> Result<i32, MathError> {
        callback.compute(value)
    }
"#;

const CLOSURES: &str = r#"
    #[repr(C)]
    #[data]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }

    #[error]
    pub enum MathError {
        Invalid,
    }

    #[export]
    pub fn apply(callback: impl Fn(i32) -> i32, value: i32) -> i32 {
        callback(value)
    }

    #[export]
    pub fn apply_point(callback: impl Fn(Point) -> Point, value: Point) -> Point {
        callback(value)
    }

    #[export]
    pub fn apply_text(callback: impl Fn(String) -> String, value: String) -> String {
        callback(value)
    }

    #[export]
    pub fn apply_fallible(
        callback: impl Fn(i32) -> Result<i32, MathError>,
        value: i32,
    ) -> Result<i32, MathError> {
        callback(value)
    }
"#;

const ASYNC_FUNCTIONS: &str = r#"
    #[data]
    pub struct AsyncPoint {
        pub x: f64,
        pub y: f64,
    }

    #[error]
    pub enum AsyncError {
        Unavailable,
    }

    #[export]
    pub async fn refresh() {}

    #[export]
    pub async fn load_count(value: u32) -> u32 { value }

    #[export]
    pub async fn load_name() -> String { "ready".to_owned() }

    #[export]
    pub async fn load_point() -> AsyncPoint { AsyncPoint { x: 1.0, y: 2.0 } }

    #[export]
    pub async fn check(available: bool) -> Result<bool, AsyncError> {
        if available { Ok(true) } else { Err(AsyncError::Unavailable) }
    }

    #[export]
    pub struct Worker;

    #[export]
    impl Worker {
        pub fn new() -> Self { Self }
        pub async fn run(&self, value: i32) -> i32 { value }
    }
"#;

const STREAMS: &str = r#"
    use std::sync::Arc;
    use boltffi::EventSubscription;

    #[repr(C)]
    #[data]
    pub struct StreamPoint {
        pub x: f64,
        pub y: f64,
    }

    #[data]
    pub struct StreamMessage {
        pub text: String,
        pub values: Vec<i32>,
    }

    #[repr(u32)]
    #[data]
    pub enum StreamMode {
        Fast = 1,
        Slow = 2,
    }

    #[export(single_threaded)]
    pub struct EventBus;

    #[export]
    impl EventBus {
        pub fn new() -> Self { Self }

        #[ffi_stream(item = i32)]
        pub fn values(&self) -> Arc<EventSubscription<i32>> { todo!() }

        #[ffi_stream(item = StreamPoint)]
        pub fn points(&self) -> Arc<EventSubscription<StreamPoint>> { todo!() }

        #[ffi_stream(item = StreamMode)]
        pub fn modes(&self) -> Arc<EventSubscription<StreamMode>> { todo!() }

        #[ffi_stream(item = StreamMessage)]
        pub fn messages(&self) -> Arc<EventSubscription<StreamMessage>> { todo!() }

        #[ffi_stream(item = Result<i32, String>)]
        pub fn results(&self) -> Arc<EventSubscription<Result<i32, String>>> { todo!() }

        #[ffi_stream(item = i32, mode = "batch")]
        pub fn value_batches(&self) -> Arc<EventSubscription<i32>> { todo!() }

        #[ffi_stream(item = i32, mode = "callback")]
        pub fn value_callbacks(&self) -> Arc<EventSubscription<i32>> { todo!() }
    }
"#;

const STREAM_RUNTIME_PROBE: &str = r#"
    package com.boltffi.demo;

    import java.util.Arrays;
    import java.util.Collections;
    import java.util.List;
    import java.util.concurrent.atomic.AtomicInteger;
    import java.util.concurrent.atomic.AtomicReference;
    import java.util.concurrent.atomic.AtomicLong;

    public final class StreamRuntimeProbe {
        private StreamRuntimeProbe() {}

        public static void main(String[] arguments) throws Exception {
            callbackDelivery();
            closeWithoutWake();
            callbackFailure();
            callbackCloseDuringPoll();
            batchLifecycle();
            batchCloseDuringWait();
            directBatches();
        }

        private static void closeWithoutWake() throws Exception {
            AtomicLong handle = new AtomicLong();
            AtomicInteger frees = new AtomicInteger();
            AtomicInteger reads = new AtomicInteger();
            StreamSubscription<Integer> subscription = BoltFfiStream.callback(
                7L, 16L, (stream, size) -> {
                    reads.incrementAndGet();
                    return Collections.emptyList();
                },
                (stream, continuation) -> handle.set(continuation),
                stream -> {}, stream -> frees.incrementAndGet(), value -> {}
            );
            subscription.close();
            java.lang.reflect.Method take = BoltFfiAsync.class.getDeclaredMethod("take", long.class);
            take.setAccessible(true);
            require(take.invoke(null, handle.get()) == null, "closed stream retained poll");
            BoltFfiAsync.resume(handle.get(), (byte) 0);
            require(frees.get() == 1 && reads.get() == 0, "late stream wake");
        }

        private static void callbackDelivery() {
            AtomicInteger polls = new AtomicInteger();
            AtomicInteger reads = new AtomicInteger();
            AtomicInteger unsubscribed = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicLong pending = new AtomicLong();
            java.util.concurrent.CopyOnWriteArrayList<Integer> received =
                new java.util.concurrent.CopyOnWriteArrayList<>();
            StreamSubscription<Integer> subscription = BoltFfiStream.callback(
                7L,
                16L,
                (stream, maxCount) -> reads.getAndIncrement() == 0
                    ? Arrays.asList(11, 13)
                    : Collections.emptyList(),
                (stream, continuation) -> {
                    if (polls.getAndIncrement() == 0) {
                        BoltFfiAsync.resume(continuation, (byte) 0);
                    } else {
                        pending.set(continuation);
                    }
                },
                stream -> {
                    unsubscribed.incrementAndGet();
                    BoltFfiAsync.resume(pending.get(), (byte) 1);
                },
                stream -> freed.incrementAndGet(),
                received::add
            );
            require(received.equals(Arrays.asList(11, 13)), "callback values");
            require(polls.get() == 2, "callback repoll");
            subscription.close();
            subscription.close();
            require(unsubscribed.get() == 1, "callback unsubscribe");
            require(freed.get() == 1, "callback free");
        }

        private static void callbackFailure() {
            AtomicInteger unsubscribed = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            try {
                BoltFfiStream.callback(
                    8L,
                    16L,
                    (stream, maxCount) -> { throw new IllegalStateException("decode"); },
                    (stream, continuation) -> BoltFfiAsync.resume(continuation, (byte) 0),
                    stream -> unsubscribed.incrementAndGet(),
                    stream -> freed.incrementAndGet(),
                    item -> {}
                );
                fail("callback decode failure");
            } catch (IllegalStateException failure) {
                require(failure.getMessage().equals("decode"), "callback failure value");
            }
            require(unsubscribed.get() == 1, "failure unsubscribe");
            require(freed.get() == 1, "failure free");
        }

        private static void batchLifecycle() {
            AtomicInteger unsubscribed = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            StreamSubscription<Integer> subscription = StreamSubscription.batch(
                9L,
                (stream, maxCount) -> Arrays.asList(3, 5),
                (stream, timeout) -> 2,
                stream -> unsubscribed.incrementAndGet(),
                stream -> freed.incrementAndGet()
            );
            require(subscription.popBatch(2).equals(Arrays.asList(3, 5)), "batch values");
            require(subscription.waitForItems(10) == 2, "batch wait");
            subscription.cancel();
            subscription.unsubscribe();
            require(unsubscribed.get() == 1, "batch unsubscribe");
            require(freed.get() == 1, "batch free");
            require(subscription.popBatch(2).isEmpty(), "closed batch values");
            require(subscription.waitForItems(10) == -1, "closed batch wait");

            AtomicInteger failureFree = new AtomicInteger();
            StreamSubscription<Integer> failing = StreamSubscription.batch(
                10L,
                (stream, maxCount) -> Collections.emptyList(),
                (stream, timeout) -> 0,
                stream -> { throw new IllegalStateException("unsubscribe"); },
                stream -> {
                    failureFree.incrementAndGet();
                    throw new IllegalStateException("free");
                }
            );
            try {
                failing.close();
                fail("batch lifecycle failure");
            } catch (IllegalStateException failure) {
                require(failure.getMessage().equals("unsubscribe"), "batch failure value");
                require(failure.getSuppressed().length == 1, "batch suppressed free");
            }
            require(failureFree.get() == 1, "batch failure free");
        }

        private static void callbackCloseDuringPoll() throws Exception {
            StreamNativeCall call = new StreamNativeCall();
            AtomicInteger polls = new AtomicInteger();
            AtomicLong pending = new AtomicLong();
            StreamSubscription<Integer> subscription = BoltFfiStream.callback(
                12L,
                16L,
                (stream, maxCount) -> Collections.emptyList(),
                (stream, continuation) -> {
                    int poll = polls.getAndIncrement();
                    if (poll == 0) {
                        BoltFfiAsync.resume(continuation, (byte) 0);
                    } else if (poll == 1) {
                        pending.set(continuation);
                    } else {
                        call.holdUntilClosed();
                        BoltFfiAsync.resume(continuation, (byte) 1);
                    }
                },
                stream -> {},
                stream -> call.free(),
                item -> {}
            );
            new Thread(() -> BoltFfiAsync.resume(pending.get(), (byte) 0)).start();
            call.close(subscription::close);
            call.requireFreedAfterCall("callback poll");
        }

        private static void batchCloseDuringWait() throws Exception {
            StreamNativeCall call = new StreamNativeCall();
            StreamSubscription<Integer> subscription = StreamSubscription.batch(
                11L,
                (stream, maxCount) -> Collections.emptyList(),
                (stream, timeout) -> {
                    call.holdUntilClosed();
                    return -1;
                },
                stream -> {},
                stream -> call.free()
            );
            java.util.concurrent.CompletableFuture<Integer> waited =
                java.util.concurrent.CompletableFuture.supplyAsync(
                    () -> subscription.waitForItems(100)
                );
            call.close(subscription::close);
            call.requireFreedAfterCall("batch wait");
            require(
                waited.get(5, java.util.concurrent.TimeUnit.SECONDS) == -1,
                "batch wait result"
            );
        }

        private static void directBatches() {
            require(BoltFfiStreamBatches.booleans(new byte[] { 0, 1 }).equals(
                Arrays.asList(false, true)
            ), "boolean batch");
            require(BoltFfiStreamBatches.bytes(new byte[] { 2, 4 }).equals(
                Arrays.asList((byte) 2, (byte) 4)
            ), "byte batch");
            require(BoltFfiStreamBatches.ints(
                DirectVectorCodec.writeIntArray(new int[] { 1, 2 })
            ).equals(Arrays.asList(1, 2)), "integer batch");
            List<String> mapped = BoltFfiStreamBatches.map(
                Arrays.asList(1, 2),
                value -> "value-" + value
            );
            require(mapped.equals(Arrays.asList("value-1", "value-2")), "mapped batch");
        }

        private static void require(boolean condition, String message) {
            if (!condition) fail(message);
        }

        private static void fail(String message) {
            throw new AssertionError(message);
        }
    }
"#;

const STREAM_FLOW_RUNTIME_PROBE: &str = r#"
    package com.boltffi.demo;

    import java.util.Arrays;
    import java.util.Collections;
    import java.util.concurrent.CountDownLatch;
    import java.util.concurrent.Flow;
    import java.util.concurrent.TimeUnit;
    import java.util.concurrent.atomic.AtomicInteger;
    import java.util.concurrent.atomic.AtomicReference;

    public final class StreamFlowRuntimeProbe {
        private StreamFlowRuntimeProbe() {}

        public static void main(String[] arguments) throws Exception {
            deliversDemandAndCompletes();
            externalCloseWakesPublisher();
            cancelDuringWaitKeepsHandleUntilWaitReturns();
        }

        private static void cancelDuringWaitKeepsHandleUntilWaitReturns() throws Exception {
            StreamNativeCall call = new StreamNativeCall();
            AtomicReference<Flow.Subscription> flow = new AtomicReference<>();
            StreamSubscription<Integer> stream = StreamSubscription.batch(
                23L,
                (handle, maxCount) -> Collections.emptyList(),
                (handle, timeout) -> {
                    call.holdUntilClosed();
                    return -1;
                },
                handle -> {},
                handle -> call.free()
            );
            stream.toPublisher().subscribe(new Flow.Subscriber<Integer>() {
                public void onSubscribe(Flow.Subscription subscription) {
                    flow.set(subscription);
                    subscription.request(1);
                }

                public void onNext(Integer item) {
                    throw new AssertionError("unexpected item");
                }

                public void onError(Throwable failure) {
                    throw new AssertionError(failure);
                }

                public void onComplete() {}
            });
            call.close(() -> flow.get().cancel());
            call.requireFreedAfterCall("publisher wait");
        }

        private static void deliversDemandAndCompletes() throws Exception {
            AtomicInteger reads = new AtomicInteger();
            AtomicInteger unsubscribed = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CountDownLatch completed = new CountDownLatch(1);
            CountDownLatch released = new CountDownLatch(1);
            java.util.concurrent.CopyOnWriteArrayList<Integer> received =
                new java.util.concurrent.CopyOnWriteArrayList<>();
            StreamSubscription<Integer> stream = StreamSubscription.batch(
                21L,
                (handle, maxCount) -> reads.getAndIncrement() == 0
                    ? Arrays.asList(17, 19)
                    : Collections.emptyList(),
                (handle, timeout) -> -1,
                handle -> unsubscribed.incrementAndGet(),
                handle -> {
                    freed.incrementAndGet();
                    released.countDown();
                }
            );
            stream.toPublisher().subscribe(new Flow.Subscriber<Integer>() {
                public void onSubscribe(Flow.Subscription subscription) {
                    subscription.request(3);
                }

                public void onNext(Integer item) {
                    received.add(item);
                }

                public void onError(Throwable failure) {
                    throw new AssertionError(failure);
                }

                public void onComplete() {
                    completed.countDown();
                }
            });
            require(completed.await(5, TimeUnit.SECONDS), "publisher completion");
            require(released.await(5, TimeUnit.SECONDS), "publisher release");
            require(received.equals(Arrays.asList(17, 19)), "publisher values");
            require(unsubscribed.get() == 1, "publisher unsubscribe");
            require(freed.get() == 1, "publisher free");
        }

        private static void externalCloseWakesPublisher() throws Exception {
            AtomicInteger unsubscribed = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CountDownLatch subscribed = new CountDownLatch(1);
            CountDownLatch completed = new CountDownLatch(1);
            StreamSubscription<Integer> stream = StreamSubscription.batch(
                22L,
                (handle, maxCount) -> Collections.emptyList(),
                (handle, timeout) -> 0,
                handle -> unsubscribed.incrementAndGet(),
                handle -> freed.incrementAndGet()
            );
            stream.toPublisher().subscribe(new Flow.Subscriber<Integer>() {
                public void onSubscribe(Flow.Subscription subscription) {
                    subscribed.countDown();
                }

                public void onNext(Integer item) {
                    throw new AssertionError("unexpected item");
                }

                public void onError(Throwable failure) {
                    throw new AssertionError(failure);
                }

                public void onComplete() {
                    completed.countDown();
                }
            });
            require(subscribed.await(5, TimeUnit.SECONDS), "publisher subscription");
            stream.close();
            require(completed.await(5, TimeUnit.SECONDS), "external close completion");
            require(unsubscribed.get() == 1, "external close unsubscribe");
            require(freed.get() == 1, "external close free");
        }

        private static void require(boolean condition, String message) {
            if (!condition) throw new AssertionError(message);
        }
    }
"#;

const STREAM_NATIVE_CALL: &str = r#"
    package com.boltffi.demo;

    import java.util.concurrent.CountDownLatch;
    import java.util.concurrent.TimeUnit;
    import java.util.concurrent.atomic.AtomicInteger;

    final class StreamNativeCall {
        private final CountDownLatch entered = new CountDownLatch(1);
        private final CountDownLatch closeReturned = new CountDownLatch(1);
        private final CountDownLatch returned = new CountDownLatch(1);
        private final CountDownLatch released = new CountDownLatch(1);
        private final AtomicInteger freed = new AtomicInteger();
        private volatile boolean freedDuringCall;

        void holdUntilClosed() {
            entered.countDown();
            try {
                closeReturned.await(5, TimeUnit.SECONDS);
            } catch (InterruptedException interrupted) {
                Thread.currentThread().interrupt();
            }
            freedDuringCall = freed.get() != 0;
            returned.countDown();
        }

        void free() {
            freed.incrementAndGet();
            released.countDown();
        }

        void close(Runnable close) throws InterruptedException {
            require(entered.await(5, TimeUnit.SECONDS), "native call entered");
            close.run();
            closeReturned.countDown();
        }

        void requireFreedAfterCall(String call) throws InterruptedException {
            require(returned.await(5, TimeUnit.SECONDS), call + " returned");
            require(released.await(5, TimeUnit.SECONDS), call + " released");
            require(!freedDuringCall, call + " freed the handle while in flight");
            require(freed.get() == 1, call + " freed once");
        }

        private static void require(boolean condition, String message) {
            if (!condition) throw new AssertionError(message);
        }
    }
"#;

const ASYNC_RUNTIME_PROBE: &str = r#"
    package com.boltffi.demo;

    import java.util.concurrent.CompletableFuture;
    import java.util.concurrent.CompletionException;
    import java.util.concurrent.CountDownLatch;
    import java.util.concurrent.atomic.AtomicInteger;
    import java.util.concurrent.atomic.AtomicLong;
    import java.util.concurrent.atomic.AtomicReference;

    public final class AsyncRuntimeProbe {
        private AsyncRuntimeProbe() {}

        public static void main(String[] arguments) {
            immediateReady();
            synchronousPending();
            asynchronousPending();
            duplicateWakeAndStaleHandle();
            barrierWakeBurst();
            startFailure();
            pollFailure();
            completionFailure();
            panicTranslation();
            cancellation();
            lifecycleFailure();
            readyCancellationRace();
            cancellationDuringReadyRepoll();
        }

        private static void immediateReady() {
            AtomicInteger completed = new AtomicInteger();
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 11L,
                (future, continuation) -> BoltFfiAsync.resume(continuation, (byte) 0),
                future -> {
                    completed.incrementAndGet();
                    return 42;
                },
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            require(result.join() == 42, "immediate value");
            require(completed.get() == 1, "immediate completion");
            require(cancelled.get() == 0, "immediate cancellation");
            require(freed.get() == 1, "immediate free");
        }

        private static void asynchronousPending() {
            AtomicInteger polls = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicLong continuation = new AtomicLong();
            AtomicReference<Thread> repollThread = new AtomicReference<>();
            Thread wakingThread = Thread.currentThread();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 12L,
                (future, handle) -> {
                    continuation.set(handle);
                    repollThread.set(Thread.currentThread());
                    polls.incrementAndGet();
                },
                future -> 73,
                future -> fail("pending cancellation"),
                future -> freed.incrementAndGet()
            );
            require(!result.isDone(), "pending result");
            BoltFfiAsync.resume(continuation.get(), (byte) 1);
            eventually(() -> polls.get() == 2, "pending repoll");
            require(
                repollThread.get() != wakingThread,
                "repoll runs off waking thread identity"
            );
            require(
                repollThread.get().getName().equals("boltffi-async-resume"),
                "repoll off the resuming thread"
            );
            require(!result.isDone(), "repoll result");
            BoltFfiAsync.resume(continuation.get(), (byte) 0);
            require(result.join() == 73, "pending value");
            eventually(() -> freed.get() == 1, "pending free");
        }

        private static void synchronousPending() {
            AtomicInteger polls = new AtomicInteger();
            AtomicInteger completed = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            Thread callingThread = Thread.currentThread();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 20L,
                (future, continuation) -> {
                    int attempt = polls.incrementAndGet();
                    require(Thread.currentThread() == callingThread, "sync pending stays inline");
                    BoltFfiAsync.resume(continuation, (byte) (attempt == 1 ? 1 : 0));
                },
                future -> {
                    completed.incrementAndGet();
                    return 55;
                },
                future -> fail("sync pending cancellation"),
                future -> freed.incrementAndGet()
            );
            require(result.join() == 55, "sync pending value");
            require(polls.get() == 2, "sync pending polls");
            require(completed.get() == 1, "sync pending completed");
            require(freed.get() == 1, "sync pending freed");
        }

        private static void duplicateWakeAndStaleHandle() {
            AtomicInteger polls = new AtomicInteger();
            AtomicInteger completed = new AtomicInteger();
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicLong continuation = new AtomicLong();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 21L,
                (future, handle) -> {
                    continuation.set(handle);
                    polls.incrementAndGet();
                },
                future -> {
                    completed.incrementAndGet();
                    return 66;
                },
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            long handle = continuation.get();
            BoltFfiAsync.resume(handle, (byte) 0);
            BoltFfiAsync.resume(handle, (byte) 0);
            BoltFfiAsync.resume(handle, (byte) 1);
            BoltFfiAsync.resume(999999L, (byte) 0);
            require(result.join() == 66, "duplicate wake value");
            eventually(() -> freed.get() == 1, "duplicate wake free");
            require(polls.get() == 1, "duplicate wake poll count");
            require(completed.get() == 1, "duplicate wake complete count");
            require(cancelled.get() == 0, "duplicate wake cancel count");
            require(freed.get() == 1, "duplicate wake single free");
        }

        private static void barrierWakeBurst() {
            int count = 16;
            AtomicInteger[] polls = new AtomicInteger[count];
            AtomicInteger[] completed = new AtomicInteger[count];
            AtomicInteger[] cancelled = new AtomicInteger[count];
            AtomicInteger[] freed = new AtomicInteger[count];
            AtomicLong[] handles = new AtomicLong[count];
            @SuppressWarnings("unchecked")
            CompletableFuture<Integer>[] results = new CompletableFuture[count];
            CountDownLatch releaseRepolls = new CountDownLatch(1);
            for (int i = 0; i < count; i++) {
                final int index = i;
                polls[i] = new AtomicInteger();
                completed[i] = new AtomicInteger();
                cancelled[i] = new AtomicInteger();
                freed[i] = new AtomicInteger();
                handles[i] = new AtomicLong();
                results[i] = BoltFfiAsync.call(-1,
                    () -> 100L + index,
                    (future, handle) -> {
                        handles[index].set(handle);
                        int attempt = polls[index].incrementAndGet();
                        if (attempt == 2) {
                            await(releaseRepolls);
                            BoltFfiAsync.resume(handle, (byte) 0);
                        }
                    },
                    future -> {
                        completed[index].incrementAndGet();
                        return index;
                    },
                    future -> cancelled[index].incrementAndGet(),
                    future -> freed[index].incrementAndGet()
                );
            }
            java.util.concurrent.CyclicBarrier barrier = new java.util.concurrent.CyclicBarrier(count);
            Thread[] wakers = new Thread[count];
            for (int i = 0; i < count; i++) {
                final int index = i;
                wakers[i] = new Thread(() -> {
                    try {
                        barrier.await();
                    } catch (Exception error) {
                        throw new RuntimeException(error);
                    }
                    BoltFfiAsync.resume(handles[index].get(), (byte) 1);
                });
                wakers[i].start();
            }
            for (Thread waker : wakers) join(waker);
            releaseRepolls.countDown();
            for (int i = 0; i < count; i++) {
                require(results[i].join() == i, "burst value " + i);
                final int index = i;
                eventually(() -> freed[index].get() == 1, "burst free " + i);
                require(polls[i].get() == 2, "burst polls " + i);
                require(completed[i].get() == 1, "burst completed " + i);
                require(cancelled[i].get() == 0, "burst cancelled " + i);
            }
        }

        private static void startFailure() {
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> { throw new IllegalStateException("start"); },
                (future, continuation) -> fail("start poll"),
                future -> failValue("start complete"),
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            requireFailure(result, "start");
            require(cancelled.get() == 0, "start cancellation");
            require(freed.get() == 0, "start free");
        }

        private static void pollFailure() {
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 13L,
                (future, continuation) -> { throw new IllegalStateException("poll"); },
                future -> failValue("poll complete"),
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            requireFailure(result, "poll");
            require(cancelled.get() == 1, "poll cancellation");
            require(freed.get() == 1, "poll free");
        }

        private static void completionFailure() {
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 14L,
                (future, continuation) -> BoltFfiAsync.resume(continuation, (byte) 0),
                future -> { throw new IllegalStateException("complete"); },
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            requireFailure(result, "complete");
            require(cancelled.get() == 0, "completion cancellation");
            require(freed.get() == 1, "completion free");
        }

        private static void panicTranslation() {
            IllegalStateException original = new IllegalStateException("complete");
            RuntimeException translated = BoltFfiAsync.failure(
                original,
                () -> "native panic".getBytes(java.nio.charset.StandardCharsets.UTF_8)
            );
            require("native panic".equals(translated.getMessage()), "panic message");
            require(translated.getCause() == original, "panic cause");
            require(
                BoltFfiAsync.failure(original, () -> new byte[0]) == original,
                "empty panic message"
            );
            require(
                BoltFfiAsync.failure(
                    original,
                    () -> { throw new IllegalStateException("panic lookup"); }
                ) == original,
                "panic lookup failure"
            );
        }

        private static void cancellation() {
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicLong continuation = new AtomicLong();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 15L,
                (future, handle) -> continuation.set(handle),
                future -> failValue("cancel complete"),
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            require(result.cancel(false), "cancel accepted");
            require(result.isCancelled(), "cancel state");
            require(cancelled.get() == 1, "cancel callback");
            require(freed.get() == 1, "cancel free");
            BoltFfiAsync.resume(continuation.get(), (byte) 0);
            require(cancelled.get() == 1, "late cancel callback");
            require(freed.get() == 1, "late cancel free");
        }

        private static void lifecycleFailure() {
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 16L,
                (future, continuation) -> {},
                future -> failValue("lifecycle complete"),
                future -> { throw new IllegalStateException("cancel lifecycle"); },
                future -> { throw new IllegalStateException("free lifecycle"); }
            );
            require(result.cancel(false), "lifecycle cancel accepted");
            require(result.isCancelled(), "lifecycle cancel state");
        }

        private static void cancellationDuringReadyRepoll() {
            // A racing cancellation can restore READY during a synchronous repoll.
            for (int i = 0; i < 500; i++) {
                AtomicLong first = new AtomicLong();
                AtomicInteger cancelled = new AtomicInteger();
                AtomicInteger freed = new AtomicInteger();
                CountDownLatch repoll = new CountDownLatch(1);
                CountDownLatch release = new CountDownLatch(1);
                CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                    () -> 18L,
                    (future, handle) -> {
                        if (first.compareAndSet(0L, handle)) return;
                        repoll.countDown();
                        await(release);
                        BoltFfiAsync.resume(handle, (byte) 0);
                    },
                    future -> 42,
                    future -> cancelled.incrementAndGet(),
                    future -> freed.incrementAndGet()
                );
                BoltFfiAsync.resume(first.get(), (byte) 1);
                eventually(() -> repoll.getCount() == 0, "repoll entered");
                release.countDown();
                result.cancel(false);
                eventually(() -> result.isDone() && freed.get() == 1, "repoll cleanup " + i);
                require(cancelled.get() == (result.isCancelled() ? 1 : 0), "repoll cancellation");
                if (!result.isCancelled()) require(result.join() == 42, "repoll value");
            }
        }

        private static void readyCancellationRace() {
            java.util.stream.IntStream.range(0, 500).forEach(iteration -> {
                AtomicInteger completed = new AtomicInteger();
                AtomicInteger cancelled = new AtomicInteger();
                AtomicInteger freed = new AtomicInteger();
                AtomicLong continuation = new AtomicLong();
                CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                    () -> 17L,
                    (future, handle) -> continuation.set(handle),
                    future -> {
                        completed.incrementAndGet();
                        return 99;
                    },
                    future -> cancelled.incrementAndGet(),
                    future -> freed.incrementAndGet()
                );
                CountDownLatch start = new CountDownLatch(1);
                Thread cancellation = new Thread(() -> {
                    await(start);
                    result.cancel(false);
                });
                Thread readiness = new Thread(() -> {
                    await(start);
                    BoltFfiAsync.resume(continuation.get(), (byte) 0);
                });
                cancellation.start();
                readiness.start();
                start.countDown();
                join(cancellation);
                join(readiness);
                eventually(() -> freed.get() == 1, "race free " + iteration);
                require(completed.get() + cancelled.get() == 1, "race owner " + iteration);
                if (result.isCancelled()) {
                    require(cancelled.get() == 1, "race cancellation " + iteration);
                } else {
                    require(result.join() == 99, "race value " + iteration);
                    require(completed.get() == 1, "race completion " + iteration);
                }
            });
        }

        private static void eventually(java.util.function.BooleanSupplier condition, String message) {
            long deadline = System.nanoTime() + java.util.concurrent.TimeUnit.SECONDS.toNanos(10);
            while (!condition.getAsBoolean()) {
                if (System.nanoTime() > deadline) fail(message);
                Thread.yield();
            }
        }

        private static void await(CountDownLatch latch) {
            try {
                latch.await();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                throw new RuntimeException(error);
            }
        }

        private static void join(Thread thread) {
            try {
                thread.join();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                throw new RuntimeException(error);
            }
        }

        private static void requireFailure(CompletableFuture<?> result, String message) {
            try {
                result.join();
                fail("missing " + message + " failure");
            } catch (CompletionException error) {
                require(error.getCause().getMessage().equals(message), message + " failure");
            }
        }

        private static Integer failValue(String message) {
            fail(message);
            return 0;
        }

        private static void require(boolean condition, String message) {
            if (!condition) fail(message);
        }

        private static void fail(String message) {
            throw new AssertionError(message);
        }
    }
"#;

const ASYNC_EXECUTOR_PROBE: &str = r#"
    package com.boltffi.demo;

    import java.util.concurrent.ArrayBlockingQueue;
    import java.util.concurrent.BlockingQueue;
    import java.util.concurrent.CompletableFuture;
    import java.util.concurrent.CompletionException;
    import java.util.concurrent.CountDownLatch;
    import java.util.concurrent.Executor;
    import java.util.concurrent.RejectedExecutionException;
    import java.util.concurrent.ThreadPoolExecutor;
    import java.util.concurrent.TimeUnit;
    import java.util.concurrent.atomic.AtomicInteger;
    import java.util.concurrent.atomic.AtomicLong;
    import java.util.concurrent.atomic.AtomicReference;

    public final class AsyncExecutorProbe {
        private AsyncExecutorProbe() {}

        public static void main(String[] arguments) {
            nullExecutorRejected();
            configureIdempotentAndRejectsCompeting();
            immediateReadyUsesZeroSubmissions();
            asyncWorkUsesConfiguredExecutor();
            cancellationWithQueuedWork();
            reentrantCompletionStartsAnotherCall();
            concurrentInitializationIsDeterministic();
        }

        private static final class InstrumentedExecutor implements Executor {
            final ThreadPoolExecutor delegate;
            final AtomicInteger submitted = new AtomicInteger();
            final AtomicInteger running = new AtomicInteger();
            final AtomicInteger peak = new AtomicInteger();
            final AtomicInteger completed = new AtomicInteger();
            final AtomicInteger rejected = new AtomicInteger();

            InstrumentedExecutor(int threads, int queueCapacity) {
                BlockingQueue<Runnable> queue = new ArrayBlockingQueue<Runnable>(queueCapacity);
                this.delegate = new ThreadPoolExecutor(
                    threads,
                    threads,
                    30L,
                    TimeUnit.SECONDS,
                    queue,
                    task -> {
                        Thread thread = new Thread(task, "custom-async-worker");
                        thread.setDaemon(true);
                        return thread;
                    },
                    new ThreadPoolExecutor.AbortPolicy()
                );
            }

            @Override
            public void execute(Runnable command) {
                submitted.incrementAndGet();
                try {
                    delegate.execute(() -> {
                        int active = running.incrementAndGet();
                        peak.accumulateAndGet(active, Math::max);
                        try {
                            command.run();
                        } finally {
                            running.decrementAndGet();
                            completed.incrementAndGet();
                        }
                    });
                } catch (RejectedExecutionException error) {
                    rejected.incrementAndGet();
                    throw error;
                }
            }

            void shutdown() {
                delegate.shutdownNow();
            }
        }

        private static final InstrumentedExecutor SHARED = new InstrumentedExecutor(2, 64);

        private static void nullExecutorRejected() {
            try {
                Demo.configureAsyncExecutor(null);
                fail("expected NullPointerException");
            } catch (NullPointerException expected) {
            }
        }

        private static void configureIdempotentAndRejectsCompeting() {
            Demo.configureAsyncExecutor(SHARED);
            Demo.configureAsyncExecutor(SHARED);
            try {
                Demo.configureAsyncExecutor(Runnable::run);
                fail("expected IllegalStateException for competing executor");
            } catch (IllegalStateException expected) {
            }
        }

        private static void immediateReadyUsesZeroSubmissions() {
            int before = SHARED.submitted.get();
            AtomicInteger completed = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 1L,
                (future, continuation) -> BoltFfiAsync.resume(continuation, (byte) 0),
                future -> {
                    completed.incrementAndGet();
                    return 7;
                },
                future -> fail("immediate cancel"),
                future -> freed.incrementAndGet()
            );
            require(result.join() == 7, "immediate value");
            require(completed.get() == 1, "immediate completed");
            require(freed.get() == 1, "immediate freed");
            require(SHARED.submitted.get() == before, "zero executor submissions");
        }

        private static void asyncWorkUsesConfiguredExecutor() {
            int before = SHARED.submitted.get();
            AtomicLong handleRef = new AtomicLong();
            AtomicInteger polls = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicReference<String> repollThread = new AtomicReference<>();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 2L,
                (future, handle) -> {
                    handleRef.set(handle);
                    repollThread.set(Thread.currentThread().getName());
                    polls.incrementAndGet();
                },
                future -> 88,
                future -> fail("async cancel"),
                future -> freed.incrementAndGet()
            );
            BoltFfiAsync.resume(handleRef.get(), (byte) 1);
            eventually(() -> polls.get() == 2, "custom executor repoll");
            require("custom-async-worker".equals(repollThread.get()), "custom thread name");
            BoltFfiAsync.resume(handleRef.get(), (byte) 0);
            require(result.join() == 88, "custom executor value");
            eventually(() -> freed.get() == 1, "custom executor free");
            require(SHARED.submitted.get() == before + 2, "two executor submissions");
        }

        private static void cancellationWithQueuedWork() {
            CountDownLatch occupied = new CountDownLatch(2);
            CountDownLatch release = new CountDownLatch(1);
            CountDownLatch drained = new CountDownLatch(1);
            for (int i = 0; i < 2; i++) {
                SHARED.execute(() -> {
                    occupied.countDown();
                    await(release);
                });
            }
            await(occupied);
            AtomicLong handleRef = new AtomicLong();
            AtomicInteger polls = new AtomicInteger();
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 3L,
                (future, handle) -> {
                    handleRef.set(handle);
                    polls.incrementAndGet();
                },
                future -> failValue("cancelled queued must not complete"),
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            BoltFfiAsync.resume(handleRef.get(), (byte) 1);
            require(result.cancel(false), "queued cancellation accepted");
            SHARED.execute(drained::countDown);
            release.countDown();
            await(drained);
            eventually(() -> freed.get() == 1, "cancelled queued free");
            require(polls.get() == 1, "cancelled queued must not repoll");
            require(cancelled.get() == 1, "cancelled queued single cancel");
            require(freed.get() == 1, "cancelled queued single free");
        }

        private static void reentrantCompletionStartsAnotherCall() {
            AtomicInteger freedA = new AtomicInteger();
            AtomicInteger freedB = new AtomicInteger();
            AtomicLong handleA = new AtomicLong();
            CompletableFuture<Integer> second = new CompletableFuture<>();
            CompletableFuture<Integer> first = BoltFfiAsync.call(-1,
                () -> 4L,
                (future, handle) -> handleA.set(handle),
                future -> {
                    CompletableFuture<Integer> nested = BoltFfiAsync.call(-1,
                        () -> 5L,
                        (f, h) -> BoltFfiAsync.resume(h, (byte) 0),
                        f -> 99,
                        f -> fail("nested cancel"),
                        f -> freedB.incrementAndGet()
                    );
                    second.complete(nested.join());
                    return 44;
                },
                future -> fail("reentrant cancel"),
                future -> freedA.incrementAndGet()
            );
            BoltFfiAsync.resume(handleA.get(), (byte) 0);
            require(first.join() == 44, "reentrant first value");
            require(second.join() == 99, "reentrant second value");
            eventually(() -> freedA.get() == 1 && freedB.get() == 1, "reentrant frees");
        }

        private static void concurrentInitializationIsDeterministic() {
            // SHARED is already installed; concurrent callers with SHARED succeed and
            // concurrent callers with another executor all fail with IllegalStateException.
            CountDownLatch start = new CountDownLatch(1);
            AtomicInteger successes = new AtomicInteger();
            AtomicInteger rejections = new AtomicInteger();
            Thread[] threads = new Thread[8];
            for (int i = 0; i < threads.length; i++) {
                final boolean same = (i % 2 == 0);
                threads[i] = new Thread(() -> {
                    await(start);
                    try {
                        Demo.configureAsyncExecutor(same ? SHARED : Runnable::run);
                        successes.incrementAndGet();
                    } catch (IllegalStateException expected) {
                        rejections.incrementAndGet();
                    }
                });
                threads[i].start();
            }
            start.countDown();
            for (Thread thread : threads) join(thread);
            require(successes.get() == 4, "concurrent same succeeds");
            require(rejections.get() == 4, "concurrent competing rejected");
            SHARED.shutdown();
        }

        private static void eventually(java.util.function.BooleanSupplier condition, String message) {
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
            while (!condition.getAsBoolean()) {
                if (System.nanoTime() > deadline) fail(message);
                Thread.yield();
            }
        }

        private static void await(CountDownLatch latch) {
            try {
                latch.await();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                throw new RuntimeException(error);
            }
        }

        private static void join(Thread thread) {
            try {
                thread.join();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                throw new RuntimeException(error);
            }
        }

        private static Integer failValue(String message) {
            fail(message);
            return 0;
        }

        private static void require(boolean condition, String message) {
            if (!condition) fail(message);
        }

        private static void fail(String message) {
            throw new AssertionError(message);
        }
    }
"#;

const ASYNC_EXECUTOR_REJECTION_PROBE: &str = r#"
    package com.boltffi.demo;

    import java.util.concurrent.CompletableFuture;
    import java.util.concurrent.CountDownLatch;
    import java.util.concurrent.TimeUnit;
    import java.util.concurrent.CompletionException;
    import java.util.concurrent.RejectedExecutionException;
    import java.util.concurrent.atomic.AtomicInteger;
    import java.util.concurrent.atomic.AtomicLong;

    public final class AsyncExecutorRejectionProbe {
        private AsyncExecutorRejectionProbe() {}

        public static void main(String[] arguments) {
            Demo.configureAsyncExecutor(task -> {
                throw new RejectedExecutionException("full");
            });
            pendingRejectedCancelsAndFrees();
            readyRejectedFreesWithoutCancel();
            rejectionDoesNotBlockWaker();
        }

        private static void rejectionDoesNotBlockWaker() {
            CountDownLatch entered = new CountDownLatch(1);
            CountDownLatch release = new CountDownLatch(1);
            AtomicLong handle = new AtomicLong();
            AtomicInteger freed = new AtomicInteger();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 3L, (f, h) -> handle.set(h),
                f -> failValue("must not complete"),
                f -> {
                    entered.countDown();
                    try {
                        if (!release.await(10, TimeUnit.SECONDS)) throw new AssertionError("release timeout");
                    } catch (InterruptedException error) {
                        throw new AssertionError(error);
                    }
                },
                f -> freed.incrementAndGet()
            );
            Thread waker = new Thread(() -> BoltFfiAsync.resume(handle.get(), (byte) 1));
            waker.start();
            try {
                if (!entered.await(5, TimeUnit.SECONDS)) throw new AssertionError("recovery did not start");
                waker.join(1000);
                require(!waker.isAlive(), "native waker must return while recovery is blocked");
            } catch (InterruptedException error) {
                throw new AssertionError(error);
            } finally {
                release.countDown();
            }
            requireRejected(result, "blocked recovery");
            require(freed.get() == 1, "blocked recovery frees once");
        }

        private static void pendingRejectedCancelsAndFrees() {
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicLong handleRef = new AtomicLong();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 1L,
                (future, handle) -> handleRef.set(handle),
                future -> failValue("pending rejected must not complete"),
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            BoltFfiAsync.resume(handleRef.get(), (byte) 1);
            requireRejected(result, "pending rejection");
            require(cancelled.get() == 1, "pending rejection cancels once");
            require(freed.get() == 1, "pending rejection frees once");
        }

        private static void readyRejectedFreesWithoutCancel() {
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicLong handleRef = new AtomicLong();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 2L,
                (future, handle) -> handleRef.set(handle),
                future -> failValue("ready rejected must not complete"),
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            BoltFfiAsync.resume(handleRef.get(), (byte) 0);
            requireRejected(result, "ready rejection");
            require(cancelled.get() == 0, "ready rejection must NOT cancel");
            require(freed.get() == 1, "ready rejection frees once");
        }

        private static void requireRejected(CompletableFuture<?> result, String label) {
            try {
                result.join();
                fail(label + " should have failed");
            } catch (CompletionException error) {
                require(
                    error.getCause() instanceof RejectedExecutionException,
                    label + " preserves RejectedExecutionException"
                );
            }
        }

        private static Integer failValue(String message) {
            fail(message);
            return 0;
        }

        private static void require(boolean condition, String message) {
            if (!condition) fail(message);
        }

        private static void fail(String message) {
            throw new AssertionError(message);
        }
    }
"#;

const ASYNC_EXECUTOR_THROW_AFTER_RUN_PROBE: &str = r#"
    package com.boltffi.demo;

    import java.util.concurrent.CompletableFuture;
    import java.util.concurrent.atomic.AtomicInteger;
    import java.util.concurrent.atomic.AtomicLong;

    public final class AsyncExecutorThrowAfterRunProbe {
        private AsyncExecutorThrowAfterRunProbe() {}

        public static void main(String[] arguments) {
            Demo.configureAsyncExecutor(task -> {
                task.run();
                throw new RuntimeException("post-run failure");
            });
            AtomicInteger completed = new AtomicInteger();
            AtomicInteger cancelled = new AtomicInteger();
            AtomicInteger freed = new AtomicInteger();
            AtomicLong handleRef = new AtomicLong();
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 1L,
                (future, handle) -> handleRef.set(handle),
                future -> {
                    completed.incrementAndGet();
                    return 123;
                },
                future -> cancelled.incrementAndGet(),
                future -> freed.incrementAndGet()
            );
            BoltFfiAsync.resume(handleRef.get(), (byte) 0);
            require(result.join() == 123, "post-run throw keeps completed value");
            require(completed.get() == 1, "continuation ran exactly once");
            require(cancelled.get() == 0, "no cancel after run");
            require(freed.get() == 1, "single free after run");
        }

        private static void require(boolean condition, String message) {
            if (!condition) fail(message);
        }

        private static void fail(String message) {
            throw new AssertionError(message);
        }
    }
"#;

const ASYNC_LATE_CONFIG_PROBE: &str = r#"
    package com.boltffi.demo;

    import java.util.concurrent.CompletableFuture;
    import java.util.concurrent.CountDownLatch;
    import java.util.concurrent.Executor;
    import java.util.concurrent.atomic.AtomicInteger;
    import java.util.concurrent.atomic.AtomicReference;

    public final class AsyncLateConfigProbe {
        private AsyncLateConfigProbe() {}

        public static void main(String[] arguments) throws Exception {
            if (arguments.length == 0) {
                for (String mode : new String[] {"install", "call"}) {
                    Process process = new ProcessBuilder(
                        System.getProperty("java.home") + java.io.File.separator + "bin"
                            + java.io.File.separator + "java",
                        "-cp", System.getProperty("java.class.path"),
                        AsyncLateConfigProbe.class.getName(), mode
                    ).inheritIO().start();
                    if (!process.waitFor(30, java.util.concurrent.TimeUnit.SECONDS)) {
                        process.destroyForcibly();
                        throw new AssertionError("race timed out " + mode);
                    }
                    if (process.exitValue() != 0) throw new AssertionError("race " + mode);
                }
            } else {
                race(arguments[0].equals("call"));
                return;
            }
            CompletableFuture<Integer> result = BoltFfiAsync.call(-1,
                () -> 1L,
                (future, continuation) -> BoltFfiAsync.resume(continuation, (byte) 0),
                future -> 42,
                future -> {},
                future -> {}
            );
            if (result.join() != 42) throw new AssertionError("expected 42");
            try {
                Demo.configureAsyncExecutor(Runnable::run);
                throw new AssertionError("expected IllegalStateException after first call");
            } catch (IllegalStateException expected) {
            }
        }

        private static void race(boolean withCall) throws Exception {
            Executor first = task -> task.run();
            Executor second = task -> task.run();
            CountDownLatch start = new CountDownLatch(1);
            AtomicInteger installed = new AtomicInteger();
            AtomicInteger rejected = new AtomicInteger();
            AtomicReference<Throwable> failure = new AtomicReference<>();
            Thread[] threads = new Thread[2];
            for (int i = 0; i < 2; i++) {
                final boolean other = i == 1;
                threads[i] = new Thread(() -> {
                    try {
                        start.await();
                        if (other && withCall) {
                            int value = BoltFfiAsync.call(-1,
                                () -> 1L, (f, h) -> BoltFfiAsync.resume(h, (byte) 0),
                                f -> 42, f -> {}, f -> {}
                            ).join();
                            if (value != 42) throw new AssertionError();
                        } else {
                            try {
                                Demo.configureAsyncExecutor(other ? second : first);
                                installed.incrementAndGet();
                            } catch (IllegalStateException expected) {
                                rejected.incrementAndGet();
                            }
                        }
                    } catch (Throwable error) {
                        failure.compareAndSet(null, error);
                    }
                });
                threads[i].start();
            }
            start.countDown();
            for (Thread thread : threads) {
                thread.join(10000);
                if (thread.isAlive()) throw new AssertionError("race timed out");
            }
            if (failure.get() != null) throw new AssertionError(failure.get());
            if (withCall ? installed.get() + rejected.get() != 1
                : installed.get() != 1 || rejected.get() != 1) {
                throw new AssertionError("unexpected race outcome");
            }
            boolean firstWon;
            try {
                Demo.configureAsyncExecutor(first);
                firstWon = true;
            } catch (IllegalStateException expected) {
                firstWon = false;
            }
            if (withCall && firstWon != (installed.get() == 1)) {
                throw new AssertionError("installed executor lost");
            }
            if (!withCall) {
                try {
                    Demo.configureAsyncExecutor(second);
                    if (firstWon) throw new AssertionError("both executors installed");
                } catch (IllegalStateException expected) {
                    if (!firstWon) throw new AssertionError("neither executor installed");
                }
            }
        }
    }
"#;

const ASYNC_CALLBACKS: &str = r#"
    #[repr(C)]
    #[data]
    pub struct AsyncCallbackPoint {
        pub x: i32,
        pub y: i32,
    }

    #[repr(i32)]
    #[data]
    pub enum AsyncCallbackError {
        Unavailable = 1,
    }

    #[export]
    pub trait AsyncListener {
        async fn refresh(&self);
        async fn value(&self, key: u32) -> u32;
        async fn point(&self, point: AsyncCallbackPoint) -> AsyncCallbackPoint;
        async fn values(&self, count: u32) -> Vec<u32>;
        async fn try_load(&self, key: u32) -> Result<String, AsyncCallbackError>;
        async fn check_enabled(&self, key: u32) -> Result<bool, AsyncCallbackError>;
    }
"#;

const ASYNC_RETURNED_CALLBACKS: &str = r#"
    #[repr(C)]
    #[data]
    pub struct ReturnedPoint {
        pub x: i32,
        pub y: i32,
    }

    #[export]
    pub trait ReturnedChild {
        fn on_value(&self, value: u32) -> u32;
    }

    #[export]
    pub trait ReturnedListener {
        async fn name(&self) -> String;
        async fn point(&self) -> ReturnedPoint;
        async fn child(&self) -> Box<dyn ReturnedChild>;
    }

    #[export]
    pub fn make_returned_listener() -> Box<dyn ReturnedListener> { loop {} }
"#;

const LONG_CONSTRUCTOR_DEFAULTS: &str = r#"
        #[export]
        pub struct SignedCounter {
            value: i64,
        }

        #[export]
        impl SignedCounter {
            pub fn new(#[boltffi::default(10)] value: i64) -> Self {
                Self { value }
            }
        }

        #[export]
        pub struct UnsignedCounter {
            value: u64,
        }

        #[export]
        impl UnsignedCounter {
            pub fn new(#[boltffi::default(18446744073709551615)] value: u64) -> Self {
                Self { value }
            }
        }

        #[export]
        pub struct SteppedCounter {
            value: i64,
        }

        #[export]
        impl SteppedCounter {
            pub fn new(value: i64, #[boltffi::default(1)] step: i32) -> Self {
                Self { value: value + i64::from(step) }
            }
        }

        #[export]
        pub struct ExplicitCounter {
            value: i64,
        }

        #[export]
        impl ExplicitCounter {
            pub fn new(value: i64) -> Self {
                Self { value }
            }
        }
    "#;

const LONG_CONSTRUCTOR_CALLER: &str = r#"package com.boltffi.demo;
                        final class LongConstructorCaller {
                            static void call() {
                                new SignedCounter();
                                new SignedCounter(0L);
                                new SignedCounter(Long.MIN_VALUE);
                                new UnsignedCounter();
                                new UnsignedCounter(-1L);
                                new SteppedCounter(10L);
                                new SteppedCounter(10L, 2);
                                ExplicitCounter._new(10L);
                            }
                        }"#;

const CLASS_HANDLE_PROBE: &str = r#"package com.boltffi.demo;
            final class ClassHandleProbe {
                public static void main(String[] arguments) {
                    Counter counter = Counter.__boltffiFromHandle(42L);
                    if (counter.rawHandle() != 42L) throw new AssertionError("handle changed");
                    if (counter.__boltffiTakeHandle() != 42L) throw new AssertionError("handle was not transferred");
                    counter.close();
                    counter.close();
                    try {
                        counter.rawHandle();
                        throw new AssertionError("transferred handle remained readable");
                    } catch (IllegalStateException expected) {
                        if (!expected.getMessage().equals("Counter is closed")) throw expected;
                    }
                    try {
                        counter.__boltffiTakeHandle();
                        throw new AssertionError("handle was transferred twice");
                    } catch (IllegalStateException expected) {
                        if (!expected.getMessage().equals("Counter is closed")) throw expected;
                    }
                    try {
                        Counter.__boltffiFromHandle(0L);
                        throw new AssertionError("null native handle was accepted");
                    } catch (IllegalArgumentException expected) {
                        if (!expected.getMessage().contains("must not be zero")) throw expected;
                    }
                    Counter concurrent = Counter.__boltffiFromHandle(-1L);
                    long owners = java.util.Collections.nCopies(32, concurrent).parallelStream().filter(candidate -> {
                        try {
                            if (candidate.__boltffiTakeHandle() != -1L) throw new AssertionError("handle bits changed");
                            return true;
                        } catch (IllegalStateException expected) {
                            if (!expected.getMessage().equals("Counter is closed")) throw expected;
                            return false;
                        }
                    }).count();
                    if (owners != 1) throw new AssertionError("handle had multiple owners");
                    concurrent.close();
                }
            }"#;

const PARAMETER_DEFAULTS_CALLER: &str = r#"package com.boltffi.demo;
                    final class DefaultsCaller {
                        static void call() {
                            Demo.greet("ada");
                            Demo.greet("ada", "hi", 2);
                            Demo.applyOptionalClosure(5);
                            Demo.applyOptionalClosure(5, null);
                            Demo.applyOptionalClosure(5, value -> value * 2);
                            Demo.formatDefaults("ada");
                            Demo.defaultOptionalEmail(java.util.Optional.empty());
                            Demo.defaultAmount();
                            DefaultAmount amount = new DefaultAmount();
                            amount.offset();
                            DefaultAmount.withScaledValue();
                            DefaultAmount.tryScaledValue();
                            NamedAmount.withValue();
                            NamedAmount.load().join();
                            DefaultMode.load().join();
                            try (DefaultCounter counter = new DefaultCounter()) {
                                counter.offset();
                                counter.asyncOffset().join();
                                DefaultCounter.sum();
                                DefaultCounter.sum(3);
                            }
                            try (DefaultCounter counter = DefaultCounter.fromText()) {
                                counter.offset();
                            }
                            try (DefaultCounter counter = DefaultCounter.withOffset(3)) {
                                counter.offset();
                            }
                            try (Server server = Server.start((short) 8080).join()) {
                                server.port();
                            }
                        }
                    }"#;

const DATA_ENUM_DEFAULTS_CALLER: &str = r#"package com.boltffi.demo;
                    final class DefaultsCaller {
                        static boolean call() {
                            Shape shape = Shape.empty();
                            return shape.isEmpty() && shape.isEmpty(false)
                                && shape.asyncIsEmpty().join() && shape.asyncIsEmpty(true).join();
                        }
                    }"#;

const BUILTIN_DEFAULTS: &str = r#"
        #[export]
        pub fn default_uuid(
            #[boltffi::default("FEDCBA9876543210FFFFFFFFFFFFFFFF")] value: uuid::Uuid,
        ) -> uuid::Uuid { value }

        #[export]
        pub fn default_optional_uuid(
            #[boltffi::default("01234567-89ab-cdef-0123-456789abcdef")] value: Option<uuid::Uuid>,
        ) -> Option<uuid::Uuid> { value }

        #[export]
        pub fn default_url(
            #[boltffi::default("https://example.com/?name=ada&greeting=hello%20ada")] value: url::Url,
        ) -> url::Url { value }

        #[export]
        pub fn apply(#[boltffi::default(None)] callback: Option<Box<dyn Fn(i32) -> i32>>) -> i32 { 0 }
        #[export]
        pub fn Apply(callback: Option<Box<dyn Fn(i64) -> i64>>) -> i64 { 0 }
    "#;

const CLASS_CONSUMER: &str = r#"
                package consumer;

                import com.boltffi.demo.Counter;
                import com.boltffi.demo.Demo;
                import com.boltffi.demo.Factory;
                import com.boltffi.demo.FallibleOnly;

                public final class ClassConsumer {
                    private ClassConsumer() {}

                    public static int exercise() {
                        try (
                            Counter counter = new Counter(3);
                            Factory factory = new Factory();
                            FallibleOnly opened = new FallibleOnly("ready");
                            Counter made = factory.make(4)
                        ) {
                            counter.set(factory.read(made));
                            return counter.get()
                                + Demo.describe(counter).length()
                                + opened.name().length();
                        }
                    }
                }
            "#;

const RESULT_CONSUMER: &str = r#"
                package consumer;

                import com.boltffi.demo.BoltFFIResult;
                import com.boltffi.demo.ResultHolder;

                public final class ResultConsumer {
                    private ResultConsumer() {}

                    public static ResultHolder create() {
                        return new ResultHolder(
                            BoltFFIResult.<int[], java.util.Optional<String>>ok(
                                new int[] {1, 2, 3}
                            )
                        );
                    }

                    public static boolean inspect(
                        BoltFFIResult<int[], java.util.Optional<String>> result
                    ) {
                        return result.isOk()
                            && result.okValue().length == 3
                            && result.errValue() == null;
                    }
                }
            "#;

fn versioned_host(version: JavaVersion) -> JavaHost {
    JavaHost::for_version("com.boltffi.demo", "Demo", version).expect("Java host")
}

fn host() -> JavaHost {
    versioned_host(JavaVersion::JAVA_8).desktop_loader(JavaDesktopLoader::None)
}

fn render(source: &str) -> GeneratedOutput {
    render_with_host(source, host())
}

fn render_with_host(source: &str, host: JavaHost) -> GeneratedOutput {
    host.render_with_coverage(&bindings(source), CoverageMode::Complete)
        .expect("Java target should render")
}

fn validate_host(host: JavaHost) -> Result<GeneratedOutput, Error> {
    host.render_with_coverage(&bindings(""), CoverageMode::Complete)
}

fn java_source<'output>(
    output: &'output GeneratedOutput,
    package: &str,
    file: &str,
) -> &'output str {
    let path = PathBuf::from(package.replace('.', "/")).join(format!("{file}.java"));
    output
        .files()
        .iter()
        .find(|generated| generated.path().as_path() == path)
        .unwrap_or_else(|| {
            panic!(
                "Java target should emit {path:?}; emitted {:?}",
                output
                    .files()
                    .iter()
                    .map(|file| file.path().as_path())
                    .collect::<Vec<_>>()
            )
        })
        .contents()
}

fn demo_source<'output>(output: &'output GeneratedOutput, file: &str) -> &'output str {
    java_source(output, "com.boltffi.demo", file)
}

#[test]
fn java_target_renders_primitive_function_stack() {
    insta::assert_snapshot!(java_source(
        &render(PRIMITIVE_FUNCTIONS),
        "com.boltffi.demo",
        "Demo"
    ));
}

#[test]
fn java_target_carries_mutable_primitive_slices_as_direct_vectors() {
    let output = render(MUTABLE_PARAMETERS);
    let module = demo_source(&output, "Demo");

    assert!(module.contains("public static void increment(long[] values)"));
    assert!(module.contains("static native void boltffi_function_4demo9increment(long[] values)"));
    assert!(!module.contains("java.nio.ByteBuffer values"));
    assert!(!module.contains("System.arraycopy"));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_target_renders_direct_record_stack() {
    let output = render(DIRECT_RECORD_FUNCTIONS);
    insta::assert_snapshot!(
        "java_direct_record_stack",
        format!(
            "===== Demo.java =====\n{}\n===== Point.java =====\n{}",
            demo_source(&output, "Demo"),
            demo_source(&output, "Point"),
        )
    );
}

#[test]
fn java_target_renders_direct_record_associated_calls() {
    let output = render(DIRECT_RECORD_CALLS);
    let counter = demo_source(&output, "Counter");
    let module = demo_source(&output, "Demo");

    assert!(counter.contains("public static Counter _new(int value)"));
    assert!(counter.contains("public static Counter zero()"));
    assert!(counter.contains("public int current()"));
    assert!(counter.contains("public Counter increment(int amount)"));
    assert!(counter.contains("return Counter.fromDirectBuffer(__boltffi_receiver);"));
    assert!(counter.contains("public Counter added(Counter other)"));
    assert!(counter.contains("other.toDirectBuffer()"));
    assert!(module.contains("static native byte[]"));
    assert!(module.contains("static native int"));
    assert!(module.contains("static native void"));
}

#[test]
fn java_target_renders_encoded_record_fields_through_codec_plans() {
    let output = render(ENCODED_RECORD);
    let profile = demo_source(&output, "Profile");

    assert!(profile.contains("public final class Profile"));
    assert!(profile.contains("String name"));
    assert!(profile.contains("int[] samples"));
    assert!(profile.contains("java.util.Optional<Integer> marker"));
    assert!(profile.contains("reader.readString()"));
    assert!(profile.contains("reader.readIntArray()"));
    assert!(profile.contains("reader.readOptional"));
    assert!(profile.contains("writer.writeString"));
    assert!(profile.contains("writer.writeIntArray"));
    assert!(profile.contains("writer.writeOptional"));
}

#[test]
fn java_target_emits_one_public_result_type_for_result_records() {
    let output = render(RESULT_RECORD);
    let holder = demo_source(&output, "ResultHolder");
    let result = demo_source(&output, "BoltFFIResult");
    let module = demo_source(&output, "Demo");

    assert!(holder.contains("BoltFFIResult<int[], java.util.Optional<String>> outcome"));
    assert!(result.contains("public final class BoltFFIResult<Ok, Err>"));
    assert!(result.contains("public static <Ok, Err> BoltFFIResult<Ok, Err> ok"));
    assert!(result.contains("public boolean isOk()"));
    assert!(result.contains("public String toString()"));
    assert!(!module.contains("class BoltFfiResult"));
    assert_eq!(
        output
            .files()
            .iter()
            .filter(|file| {
                file.path().as_path() == Path::new("com/boltffi/demo/BoltFFIResult.java")
            })
            .count(),
        1
    );
}

#[test]
fn java_target_renders_custom_types_through_their_shared_representations() {
    let output = render(CUSTOM_TYPES);
    let event = demo_source(&output, "Event");
    let module = demo_source(&output, "Demo");

    assert!(event.contains("String email"));
    assert!(event.contains("long timestamp"));
    assert!(event.contains("java.util.List<String> attendees"));
    assert!(event.contains("reader.readString()"));
    assert!(event.contains("reader.readLong()"));
    assert!(event.contains("reader.readStringSequence()"));
    assert!(event.contains("writer.writeString(this.email)"));
    assert!(event.contains("writer.writeLong(this.timestamp)"));
    assert!(module.contains("public static String echoEmail(String email)"));
    assert!(module.contains("public static long echoTimestamp(long timestamp)"));
    assert!(module.contains("public static Event echoEvent(Event event)"));
    assert!(module.contains(
        "public static java.util.List<String> echoEmails(java.util.List<String> emails)"
    ));
    assert!(module.contains("public static long[] echoTimestamps(long[] timestamps)"));
    assert!(module.contains(
        "public static java.util.Optional<Long> maybeTimestamp(java.util.Optional<Long> timestamp)"
    ));
    assert!(module.contains("reader.readLongArray()"));
    assert!(module.contains("writer.writeLongArray"));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_target_rejects_public_result_file_collisions() {
    let bindings = bindings(RESULT_RECORD);
    let error = JavaHost::new("com.boltffi.demo", "BoltFFIResult")
        .expect("Java result collision host")
        .desktop_loader(JavaDesktopLoader::None)
        .render_with_coverage(&bindings, CoverageMode::Complete)
        .expect_err("public result file should not replace the module file");

    assert_eq!(
        error,
        Error::JavaNameCollision {
            scope: "com.boltffi.demo".to_owned(),
            name: "BoltFFIResult".to_owned(),
        }
    );
}

#[test]
fn java_target_renders_trailing_record_default_constructors() {
    let output = render(RECORD_DEFAULTS);
    let config = demo_source(&output, "ServiceConfig");

    assert!(config.contains("public ServiceConfig(String name)"));
    assert!(config.contains(
        "this(name, 3, \"standard\", java.util.Optional.empty(), java.util.Optional.of(\"https://default\"));"
    ));
    assert!(config.contains("public ServiceConfig(String name, int retries)"));
    assert!(config.contains("* Optional endpoint."));
}

#[test]
fn java_target_renders_custom_type_defaults_through_representations() {
    let output = render(CUSTOM_TYPE_DEFAULT);
    let config = demo_source(&output, "DeviationConfig");

    assert!(config.contains("public DeviationConfig()"));
    assert!(config.contains("this(new LengthFFI(1500.0));"));
}

#[test]
fn java_target_renders_parameter_defaults_as_forwarding_overloads() {
    let output = render(PARAMETER_DEFAULTS);
    let module = demo_source(&output, "Demo");
    let counter = demo_source(&output, "DefaultCounter");
    let amount = demo_source(&output, "DefaultAmount");
    let named_amount = demo_source(&output, "NamedAmount");

    assert_eq!(module.matches("public static String greet(").count(), 9);
    assert!(module.contains("public static String greet(String name)"));
    assert!(module.contains("return greet(name, \"world\", 3, -1L, true, 0.5f, Mode.SLOW, java.util.Optional.empty(), java.util.Optional.of((short) (7)));"));
    assert!(module.contains("return defaultAmount(new DefaultAmount(5));"));
    assert!(module.contains(
        "return defaultOptionalEmail(java.util.Optional.of(\"mailto:ada@example.com\"));"
    ));
    assert!(module.contains("return applyOptionalClosure(value, (ClosureI32ToI32) (null));"));
    assert!(
        module.contains(
            "public static java.util.concurrent.CompletableFuture<Integer> asyncDefault()"
        )
    );
    assert!(module.contains("return asyncDefault(9);"));
    assert!(counter.contains("public DefaultCounter() {\n        this(10);"));
    assert!(counter.contains("public static DefaultCounter fromText()"));
    assert!(counter.contains("return fromText(\"40\");"));
    assert!(counter.contains("public static DefaultCounter withOffset(int offset)"));
    assert!(counter.contains("return withOffset(20, offset);"));
    assert!(!counter.contains("public static DefaultCounter withOffset()"));
    assert!(counter.contains("return offset(1);"));
    assert!(counter.contains("return sum(1, 2);"));
    assert!(counter.contains("return sum(left, 2);"));
    assert!(!counter.contains("return sum(1, right);"));
    assert!(amount.contains("public DefaultAmount() {\n        this(3);"));
    assert!(amount.contains("return withScaledValue(2);"));
    assert!(named_amount.contains("return withValue(5);"));
    assert!(
        named_amount
            .contains("public static java.util.concurrent.CompletableFuture<NamedAmount> load()")
    );
    assert!(named_amount.contains("return load(6);"));
}

#[test]
fn java_target_rejects_overloads_that_collide_with_generated_or_existing_methods() {
    [
        (
            r#"
        #[export]
        pub fn format_value(#[boltffi::default(1)] value: i32) -> i32 { value }
        #[export]
        pub fn formatValue() -> i32 { 2 }
        "#,
            "formatValue()",
        ),
        (
            r#"
        #[export]
        pub fn select_value(value: Option<String>) -> Option<String> { value }
        #[export]
        pub fn selectValue(value: Option<i32>) -> Option<i32> { value }
        "#,
            "selectValue(java.util.Optional)",
        ),
        (
            r#"
        #[data]
        pub struct Amount { pub value: i32 }
        #[data(impl)]
        impl Amount {
            pub fn value(&self, #[boltffi::default(1)] scale: i32) -> i32 {
                self.value * scale
            }
        }
        "#,
            "value()",
        ),
        (
            r#"
        #[repr(u8)]
        #[data]
        pub enum Mode { Quiet = 1, Loud = 2 }
        #[data(impl)]
        impl Mode {
            pub fn values(#[boltffi::default(Mode::Quiet)] mode: Self) -> Self { mode }
        }
        "#,
            "values()",
        ),
        (
            r#"
        #[data]
        pub enum Choice { Empty, Value(i32) }
        #[data(impl)]
        impl Choice {
            pub fn from_byte_array(
                bytes: Vec<u8>,
                #[boltffi::default(false)] fallback: bool,
            ) -> Self { Self::Empty }
        }
        "#,
            "fromByteArray(byte[])",
        ),
    ]
    .into_iter()
    .for_each(|(source, collision)| {
        assert!(
            matches!(
                host().render_with_coverage(&bindings(source), CoverageMode::Complete),
                Err(Error::JavaNameCollision { name, .. }) if name == collision
            ),
            "{collision} must be reported"
        );
    });
}

#[test]
fn java_target_rejects_invalid_uuid_defaults_before_emitting_bindings() {
    [
        "invalid-uuid",
        "+0000000000000000000000000000000",
        "0000000000000000+000000000000000",
        "+0000000-0000-0000-0000-000000000000",
        "00000000-0000-0000-+000-000000000000",
    ]
    .into_iter()
    .for_each(|value| {
        let source = format!(
            "#[export] pub fn identifier(#[boltffi::default(\"{value}\")] value: uuid::Uuid) -> uuid::Uuid {{ value }}"
        );
        assert_eq!(
            host().render_with_coverage(&bindings(&source), CoverageMode::Complete).unwrap_err(),
            Error::UnsupportedTarget { target: "java", shape: "invalid UUID default" },
        );
    });
}

#[test]
fn java_target_renders_enum_record_defaults_and_accepts_parameter_defaults() {
    let java_eight = render(ENUM_RECORD_DEFAULTS);
    let java_eight_defaults = demo_source(&java_eight, "EnumDefaults");
    let java_seventeen = render_with_host(
        ENUM_RECORD_DEFAULTS,
        versioned_host(JavaVersion::JAVA_17).desktop_loader(JavaDesktopLoader::None),
    );
    let java_seventeen_defaults = demo_source(&java_seventeen, "EnumDefaults");

    assert!(java_eight_defaults.contains("this(Mode.FAST, State.Idle.INSTANCE);"));
    assert!(java_eight_defaults.contains("public Mode selected(Mode mode)"));
    assert!(java_seventeen_defaults.contains("this(Mode.FAST, new State.Idle());"));
}

#[test]
fn java_target_uses_class_semantics_for_primitive_array_fields() {
    let output = render_with_host(
        ENCODED_RECORD,
        versioned_host(JavaVersion::JAVA_17).desktop_loader(JavaDesktopLoader::None),
    );
    let profile = demo_source(&output, "Profile");

    assert!(profile.contains("public final class Profile"));
    assert!(!profile.contains("public record Profile"));
    assert!(profile.contains("java.util.Arrays.equals(this.samples, other.samples)"));
    assert!(profile.contains("java.util.Arrays.hashCode(this.samples)"));
}

#[test]
fn java_target_renders_associated_constants_on_the_owner() {
    let output = render(ASSOCIATED_CONSTANTS);
    let color = demo_source(&output, "Color");
    let mode = demo_source(&output, "Mode");
    let state = demo_source(&output, "State");
    let palette = demo_source(&output, "Palette");

    assert!(color.contains("public static Color BLACK() {"));
    assert!(color.contains("return __boltffiReadConstant"));
    assert!(color.contains("public static final byte CHANNEL_COUNT = (byte) (4);"));
    assert!(color.contains("private static Color __boltffiReadConstant"));
    assert!(mode.contains("public static final Mode DEFAULT = Mode.FAST;"));
    assert!(mode.contains("public static Mode FALLBACK() {"));
    assert!(mode.contains("public static final byte VARIANT_COUNT = (byte) (2);"));
    assert!(state.contains("public static final State INITIAL = new State.Idle();"));
    assert!(palette.contains("public static final byte MAX_COLORS = (byte) (16);"));
    assert!(!palette.contains("UNEXPORTED_ASSOCIATED"));
    assert!(!demo_source(&output, "Demo").contains(" BLACK "));
}

#[test]
fn java_target_omits_redundant_enum_aliases_after_name_normalization() {
    let output = render(ENUM_ALIAS_COLLISION);
    let mode = demo_source(&output, "Mode");

    assert!(mode.contains("DEFAULT((byte) (1))"));
    assert!(!mode.contains("public static final Mode DEFAULT"));
}

#[test]
fn java_target_renders_top_level_constants_in_the_module() {
    let output = render(TOP_LEVEL_CONSTANTS);
    let module = demo_source(&output, "Demo");

    assert!(module.contains("public static final boolean ENABLED = true;"));
    assert!(module.contains("public static final int LIMIT = 1024;"));
    assert!(module.contains("public static final double HALF = 0.5;"));
    assert!(module.contains("public static final String GREETING = \"hello\";"));
    assert!(module.contains("public static final Mode DEFAULT_MODE = Mode.FAST;"));
    assert!(module.contains("public static byte[] MAGIC() {"));
    assert!(module.contains("return __boltffiReadConstant"));
}

#[test]
fn java_target_renders_data_enum_constants_for_the_selected_enum_form() {
    let output = render(DATA_ENUM_CONSTANT);
    let module = demo_source(&output, "Demo");

    assert!(module.contains("public static final State IDLE = State.Idle.INSTANCE;"));
}

#[test]
fn java_target_renders_accessor_constants_inside_sealed_interfaces() {
    let output = render_with_host(
        DATA_ENUM_ACCESSOR_CONSTANT,
        versioned_host(JavaVersion::JAVA_17).desktop_loader(JavaDesktopLoader::None),
    );
    let state = demo_source(&output, "State");

    assert!(state.contains("public sealed interface State"));
    assert!(state.contains("public static State INITIAL_BUSY() {"));
    assert!(state.contains("private static State __boltffiReadConstant"));
    assert!(!state.contains("class __BoltffiConstantHolder"));
}

#[test]
fn java_target_uses_error_record_messages_for_exceptions() {
    let output = render(ERROR_RECORD);
    let error = demo_source(&output, "AppError");

    assert!(error.contains("public final class AppError extends RuntimeException"));
    assert!(error.contains("super(message);"));
    assert!(error.contains("public AppError getError()"));
}

#[test]
fn java_target_renders_c_style_and_data_enums_from_binding_ir() {
    let output = render(ENUMS);
    let mode = demo_source(&output, "Mode");
    let shape = demo_source(&output, "Shape");
    let module = demo_source(&output, "Demo");

    assert!(mode.contains("public enum Mode"));
    assert!(mode.contains("FAST((byte) (1))"));
    assert!(mode.contains("case (byte) (7): return SLOW;"));
    assert!(module.contains("writeByte"));
    assert!(module.contains("readByte()"));
    assert!(mode.contains("public boolean isFast()"));
    let wide = demo_source(&output, "WideMode");
    assert!(wide.contains("MAXIMUM(0xFFFFFFFFFFFFFFFFL)"));
    assert!(wide.contains("if (value == 0xFFFFFFFFFFFFFFFFL) return MAXIMUM;"));
    assert!(shape.contains("public abstract class Shape"));
    assert!(shape.contains("public static final class Empty extends Shape"));
    assert!(shape.contains("public static final class Circle extends Shape"));
    assert!(shape.contains("public final String value0;"));
    assert!(shape.contains("writer.writeString(this.value0);"));
    assert!(shape.contains("writer.writeDouble(this.radius);"));
    assert!(shape.contains("reader.readString()"));
    assert!(shape.contains("public boolean isEmpty()"));
    assert!(module.contains("static native byte"));
    assert!(module.contains("static native byte[]"));
}

#[test]
fn java_target_preserves_typed_enum_errors() {
    let output = render(ERROR_ENUMS);
    let parse_error = demo_source(&output, "ParseError");
    let api_error = demo_source(&output, "ApiError");
    let module = demo_source(&output, "Demo");

    assert!(parse_error.contains("public enum ParseError"));
    assert!(parse_error.contains("public static final class Exception extends RuntimeException"));
    assert!(api_error.contains("public abstract class ApiError extends RuntimeException"));
    assert!(api_error.contains("super(message);"));
    assert!(module.contains("throw new ParseError.Exception"));
    assert!(module.contains("throw ApiError.fromReader"));
}

#[test]
fn java_seventeen_uses_sealed_data_enums_when_value_semantics_are_safe() {
    let output = render_with_host(ENUMS, versioned_host(JavaVersion::JAVA_17));
    let shape = demo_source(&output, "Shape");

    assert!(shape.contains("public sealed interface Shape permits"));
    assert!(shape.contains("record Circle(double radius) implements Shape"));
    assert!(shape.contains("default boolean isEmpty()"));
}

#[test]
fn java_target_renders_class_ownership_and_handle_calls_from_binding_ir() {
    let output = render(CLASSES);
    let counter = demo_source(&output, "Counter");
    let fallible = demo_source(&output, "FallibleOnly");
    let factory = demo_source(&output, "Factory");
    let module = demo_source(&output, "Demo");

    assert!(counter.contains("public final class Counter implements AutoCloseable"));
    assert!(counter.contains("private final java.util.concurrent.atomic.AtomicLong handle;"));
    assert!(counter.contains("public Counter(int value)"));
    assert!(counter.contains("private static long __boltffiCreateHandle0(int value)"));
    assert!(counter.contains("return Native.boltffi_init_class_4demo7Counter3new(value);"));
    assert!(counter.contains("public static Counter tryNew(int value)"));
    assert!(counter.contains(
        "return Counter.__boltffiFromHandle(Native.boltffi_init_class_4demo7Counter7try_new(value));"
    ));
    assert!(counter.contains("throw new RuntimeException(\"Factory constructor failed\")"));
    assert!(counter.contains("if (__boltffi_handle == 0) return;"));
    assert!(counter.contains("Native.boltffi_release_class_4demo7Counter(__boltffi_handle);"));
    assert!(
        counter.contains("if (value == 0) throw new IllegalStateException(\"Counter is closed\");")
    );
    assert!(counter.contains("public int get()"));
    assert!(counter.contains("public void set(int value)"));
    assert!(
        counter.contains("Native.boltffi_method_class_4demo7Counter3set(this.rawHandle(), value);")
    );

    assert!(fallible.contains("public FallibleOnly(String name)"));
    assert!(fallible.contains("private static long __boltffiCreateHandle0(String name)"));
    assert!(fallible.contains("catch (BoltFfiErrorBufferException __boltffi_error)"));
    assert!(fallible.contains("throw new RuntimeException(\"Constructor failed\")"));
    assert!(!fallible.contains("this(new FallibleOnly"));

    assert!(factory.contains("public static Counter make(int value)"));
    assert!(factory.contains(
        "return Counter.__boltffiFromHandle(Native.boltffi_method_class_4demo7Factory4make(value));"
    ));
    assert!(factory.contains("public Counter maybe(int value)"));
    assert!(factory.contains(
        "long __boltffi_handle = Native.boltffi_method_class_4demo7Factory5maybe(this.rawHandle(), value);"
    ));
    assert!(factory.contains(
        "return (__boltffi_handle == 0L ? null : Counter.__boltffiFromHandle(__boltffi_handle));"
    ));
    assert!(factory.contains("public int read(Counter counter)"));
    assert!(factory.contains("counter.rawHandle()"));

    assert!(module.contains("public static String describe(Counter counter)"));
    assert!(module.contains("counter.rawHandle()"));
    assert!(module.contains("public static Counter makeCounter(int value)"));
    assert!(module.contains("public static Counter maybeCounter(int value)"));
    assert!(module.contains("static native long"));
}

#[test]
fn java_target_renders_jvm_owned_callbacks_from_binding_ir() {
    let output = render(CALLBACKS);
    let callback = demo_source(&output, "DataProvider");
    let returned = demo_source(&output, "ValueCallback");
    let module = demo_source(&output, "Demo");

    assert!(callback.contains("public interface DataProvider"));
    assert!(callback.contains("int getCount()"));
    assert!(callback.contains("DataPoint getItem(int index)"));
    assert!(callback.contains("static int get_count(long handle)"));
    assert!(callback.contains("static byte[] get_item(long handle, int index)"));
    assert!(callback.contains("implementation.getItem(index).toByteArray()"));
    assert!(module.contains("public static int consume(DataProvider provider)"));
    assert!(module.contains("DataProviderBridge.create(provider)"));
    assert!(module.contains(
        "public static int invokeOptionalCallback(java.util.Optional<ValueCallback> callback, int value)"
    ));
    assert!(
        module.contains("callback.isPresent() ? ValueCallbackBridge.create(callback.get()) : 0L")
    );
    assert!(module.contains("static native int"));
    assert!(
        returned
            .contains("final class ValueCallbackHandle implements ValueCallback, AutoCloseable")
    );
    assert!(returned.contains("return ((ValueCallbackHandle) value).rawHandle();"));
    assert!(returned.contains("Native.boltffi_callback_handle_release(handle)"));
    assert!(returned.contains(
        "return Native.boltffi_callback_handle_4demo13ValueCallback_apply(this.rawHandle(), value)"
    ));
    assert!(returned.contains(
        "if (closed.get()) throw new IllegalStateException(\"callback handle is closed\");"
    ));
    assert!(module.contains("public static ValueCallback makeCallback(int delta)"));
    assert!(module.contains("return ValueCallbackBridge.wrap"));
}

#[test]
fn java_target_rejects_callback_methods_shadowing_handle_members() {
    let render =
        |source: &str| host().render_with_coverage(&bindings(source), CoverageMode::Complete);

    let error = render(
        r#"
        #[export]
        pub trait Listener {
            fn raw_handle(&self) -> u32;
        }

        #[export]
        pub fn make_listener() -> Box<dyn Listener> {
            loop {}
        }
        "#,
    )
    .expect_err("a callback method shadowing the generated handle members must not render");
    assert!(
        matches!(
            &error,
            Error::JavaNameCollision { scope, name }
                if scope.contains("Listener") && name == "rawHandle()"
        ),
        "{error:?}"
    );

    let error = render(
        r#"
        #[export]
        pub trait Listener {
            fn close(&self);
        }

        #[export]
        pub fn make_listener() -> Box<dyn Listener> {
            loop {}
        }
        "#,
    )
    .expect_err("a callback method shadowing the generated close() must not render");
    assert!(
        matches!(
            &error,
            Error::JavaNameCollision { scope, name }
                if scope.contains("Listener") && name == "close()"
        ),
        "{error:?}"
    );

    render(
        r#"
        #[export]
        pub trait Listener {
            fn raw_handle(&self) -> u32;
        }

        #[export]
        pub fn set_listener(listener: Box<dyn Listener>) {
            let _ = listener;
        }
        "#,
    )
    .expect("callbacks without a handle class keep the reserved names available");
}

#[test]
fn java_target_renders_encoded_and_fallible_callbacks_through_codec_plans() {
    let output = render(ENCODED_CALLBACKS);
    let formatter = demo_source(&output, "MessageFormatter");
    let option = demo_source(&output, "OptionCallback");
    let result = demo_source(&output, "ResultCallback");
    let module = demo_source(&output, "Demo");

    assert!(formatter.contains("String format(String value)"));
    assert!(formatter.contains("WireReader __boltffi_value_reader"));
    assert!(formatter.contains("writer.writeString(__boltffi_result)"));
    assert!(option.contains("java.util.Optional<Integer> find(int key)"));
    assert!(option.contains("? new int[] { __boltffi_result.get() } : null"));
    assert!(result.contains("static int compute(long handle, int value)"));
    assert!(result.contains("return implementation.compute(value);"));
    assert!(result.contains("catch (MathError.Exception __boltffi_error)"));
    assert!(result.contains("__boltffi_error.getError()"));
    assert!(
        result.contains("throw new BoltFfiErrorBufferException(__boltffi_compute_wire.bytes());")
    );
    assert!(!module.contains("boltffi_success_"));
}

#[test]
fn java_target_renders_closures_from_shared_signatures_and_jni_registrations() {
    let output = render(CLOSURES);
    let module = demo_source(&output, "Demo");
    let scalar = demo_source(&output, "ClosureI32ToI32");
    let record = demo_source(&output, "ClosureDemoPointToDemoPoint");
    let text = demo_source(&output, "ClosureStringToString");
    let fallible = demo_source(&output, "ClosureI32ToResultI32ErrDemoMathError");

    assert!(scalar.contains("public interface ClosureI32ToI32"));
    assert!(scalar.contains("int invoke(int arg0)"));
    assert!(scalar.contains("static int call(long handle, int arg0)"));
    assert!(module.contains("public static int apply(ClosureI32ToI32 callback, int value)"));
    assert!(module.contains("ClosureI32ToI32Callbacks.insert(callback)"));
    assert!(
        record.contains("return implementation.invoke(Point.fromByteArray(arg0)).toByteArray()")
    );
    assert!(text.contains("WireReader __boltffi_arg0_reader"));
    assert!(text.contains("writer.writeString(__boltffi_result)"));
    assert!(fallible.contains("static int call(long handle, int arg0)"));
    assert!(fallible.contains("catch (MathError.Exception __boltffi_error)"));
    assert!(
        fallible.contains("throw new BoltFfiErrorBufferException(__boltffi_closure_wire.bytes());")
    );
}

#[test]
fn java_target_renders_streams_from_shared_protocols_and_item_plans() {
    let output = render(STREAMS);
    let event_bus = demo_source(&output, "EventBus");
    let module = demo_source(&output, "Demo");

    assert!(event_bus.contains(
        "public StreamSubscription<Integer> values(java.util.function.Consumer<Integer> callback)"
    ));
    assert!(event_bus.contains("public StreamSubscription<StreamPoint> points("));
    assert!(event_bus.contains("public StreamSubscription<StreamMode> modes("));
    assert!(event_bus.contains("public StreamSubscription<StreamMessage> messages("));
    assert!(
        event_bus.contains("public StreamSubscription<BoltFFIResult<Integer, String>> results(")
    );
    assert!(event_bus.contains("public StreamSubscription<Integer> valueBatches()"));
    assert!(
        event_bus
            .contains("Native.boltffi_stream_4demo8EventBus6values_subscribe(this.rawHandle())")
    );
    assert!(!event_bus.contains("subscribe(this.handle)"));
    assert!(event_bus.contains("BoltFfiStreamBatches.ints(bytes)"));
    assert!(event_bus.contains("DirectVectorCodec.readRecords(bytes, 16"));
    assert!(event_bus.contains("BoltFfiStreamBatches.map("));
    assert!(event_bus.contains("reader.readSequence(() -> StreamMessage.fromReader(reader))"));
    assert!(module.contains(
        "static native byte[] boltffi_stream_4demo8EventBus6values_pop_batch(long subscription, long maxCount)"
    ));
    assert!(module.contains(
        "static native void boltffi_stream_4demo8EventBus6values_poll(long subscription, long callback_data)"
    ));
    assert!(module.contains("final class BoltFfiStream"));
    assert!(module.contains("final class StreamSubscription<T> implements AutoCloseable"));
    assert!(!module.contains("synchronized"));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_target_renders_async_callbacks_from_completion_protocols() {
    let output = render(ASYNC_CALLBACKS);
    let callback = demo_source(&output, "AsyncListener");
    let module = demo_source(&output, "Demo");

    assert!(callback.contains("java.util.concurrent.CompletableFuture<Void> refresh()"));
    assert!(callback.contains("java.util.concurrent.CompletableFuture<Integer> value(int key)"));
    assert!(callback.contains(
        "static void value(long handle, int key, long callbackToken, long callbackContext)"
    ));
    assert!(callback.contains("__boltffi_future.handle"));
    assert!(callback.contains("BoltFfiCallbackFailure.unwrap"));
    assert!(callback.contains("instanceof AsyncCallbackError.Exception"));
    assert!(module.contains("boltffi_async_callback_complete_U32"));
    assert!(module.contains("boltffi_async_callback_complete_Fallible_Bytes"));
    assert!(callback.contains(
        "Native.boltffi_async_callback_complete_Fallible_Bytes_failure(callbackToken, callbackContext, new BoltFfiErrorBufferException("
    ));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_target_renders_async_rust_owned_callback_handles() {
    let output = render(ASYNC_RETURNED_CALLBACKS);
    let callback = demo_source(&output, "ReturnedListener");

    assert!(callback.contains("final class ReturnedListenerHandle"));
    assert!(callback.contains("public java.util.concurrent.CompletableFuture<String> name()"));
    assert!(callback.contains("long callback_data = BoltFfiCallbackFutures.insert"));
    assert!(callback.contains("Native.boltffi_callback_handle_4demo16ReturnedListener_name"));
    assert!(callback.contains("static void complete_name(long callbackData, byte[] result)"));
    assert!(callback.contains("static void fail_name(long callbackData)"));
    assert!(callback.contains("BoltFfiCallbackFutures.success"));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_target_renders_async_functions_and_methods_from_poll_handle_protocols() {
    let output = render(ASYNC_FUNCTIONS);
    let module = demo_source(&output, "Demo");
    let worker = demo_source(&output, "Worker");

    assert!(
        module.contains("public static java.util.concurrent.CompletableFuture<Void> refresh()")
    );
    assert!(module.contains(
        "public static java.util.concurrent.CompletableFuture<Integer> loadCount(int value)"
    ));
    assert!(
        module.contains("public static java.util.concurrent.CompletableFuture<String> loadName()")
    );
    assert!(module.contains("return BoltFfiAsync.call("));
    assert!(module.contains("boltffi_async_function_4demo7refresh_panic_message(future)"));
    assert!(module.contains("BoltFfiAsync.failure(__boltffi_failure, () -> Native."));
    assert!(module.contains("(future, continuation) -> Native."));
    assert!(module.contains("operation.executor.execute(this)"));
    assert!(!module.contains("CompletableFuture<Byte>"));
    assert!(!module.contains("ConcurrentHashMap<Long,"));
    assert!(!module.contains("class PollSignal"));
    assert!(module.contains("BoltFfiAsync.configureExecutor(executor);"));
    assert!(module.contains("new Thread(task, \"boltffi-async-resume\")"));
    assert!(
        module.contains(
            "static void boltffiFutureContinuationCallback(long handle, byte pollResult)"
        )
    );
    assert!(
        worker.contains("public java.util.concurrent.CompletableFuture<Integer> run(int value)")
    );
    assert!(worker.contains("this.rawHandle()"));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_target_rejects_class_lifecycle_signature_collisions() {
    let source = r#"
        #[export]
        pub struct Resource;

        #[export]
        impl Resource {
            pub fn new() -> Self { Self }
            pub fn close(&self) {}
        }
    "#;
    let error = host()
        .render_with_coverage(&bindings(source), CoverageMode::Complete)
        .expect_err("class lifecycle methods must retain their generated signatures");

    assert_eq!(
        error,
        Error::JavaNameCollision {
            scope: "Resource".to_owned(),
            name: "close()".to_owned(),
        }
    );
}

#[test]
fn java_target_renders_implicit_direct_record_calls_through_shared_jni_carriers() {
    let output = render(IMPLICIT_DIRECT_RECORD_CALLS);
    let point = demo_source(&output, "Point");
    let module = demo_source(&output, "Demo");

    assert!(point.contains("public static Point _new(double x, double y)"));
    assert!(point.contains("public static Point origin()"));
    assert!(point.contains("public static Point tryUnit(double x, double y)"));
    assert!(point.contains("catch (BoltFfiErrorBufferException __boltffi_error)"));
    assert!(point.contains("public static java.util.Optional<Point> checkedUnit"));
    assert!(point.contains("public double distance()"));
    assert!(point.contains("public Point scale(double factor)"));
    assert!(point.contains("public Point add(Point other)"));
    assert!(point.contains("public static double pathLength(java.util.List<Point> points)"));
    assert!(module.contains("public static Point echoPoint(Point point)"));
    assert!(module.contains("point.toDirectBuffer()"));
    assert!(module.contains("Point.fromByteArray"));
}

#[test]
fn java_target_renders_maps_through_shared_codec() {
    let output = render(MAP_FUNCTIONS);
    let module = demo_source(&output, "Demo");

    assert!(module.contains(
        "public static java.util.Map<String, Integer> echoScores(java.util.Map<String, Integer> scores)"
    ));
    assert!(module.contains("WireSizes.map(scores,"));
    assert!(module.contains("__boltffi_scores_writer.writeMap(scores,"));
    assert!(module.contains("__boltffi_reader.readMap("));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_partial_target_reports_backend_coverage() {
    let source = r#"
        #[export]
        pub fn add(left: i32, right: i32) -> i32 { left + right }

        #[export]
        pub fn increment(values: &mut [u64]) {
            values.iter_mut().for_each(|value| *value += 1);
        }
    "#;
    let bindings = bindings(source);
    let symbol = |name| {
        bindings
            .decls()
            .iter()
            .find_map(|declaration| match DeclarationRef::from(declaration) {
                DeclarationRef::Function(function)
                    if function.name().source_spelling() == Some(name) =>
                {
                    Some(function.symbol().name().as_str())
                }
                _ => None,
            })
            .expect("function source symbol")
    };
    let add_symbol = symbol("add");
    let increment_symbol = symbol("increment");
    let output = host()
        .render_with_coverage(&bindings, CoverageMode::Partial)
        .expect("partial Java target should retain supported bindings");
    let unsupported = output.coverage().unsupported();
    let java = demo_source(&output, "Demo");

    assert!(java.contains("public static int add(int left, int right)"));
    assert!(java.contains(&format!(
        "static native int {add_symbol}(int left, int right)"
    )));
    assert!(java.contains("public static void increment(long[] values)"));
    assert!(java.contains(&format!(
        "static native void {increment_symbol}(long[] values)"
    )));
    assert!(unsupported.is_empty());
    assert!(
        output
            .files()
            .iter()
            .any(|file| file.contents().contains(add_symbol))
    );
    assert!(
        output
            .files()
            .iter()
            .any(|file| file.contents().contains(increment_symbol))
    );
}

#[test]
fn java_partial_target_retains_dependency_closed_direct_records() {
    let source = r#"
        #[repr(C)]
        #[data]
        pub struct Point {
            pub x: i32,
        }

        #[export]
        pub fn keep_point(point: Point) -> Point { point }

        #[export]
        pub fn add(left: i32, right: i32) -> i32 { left + right }
    "#;
    let bindings = bindings(source);
    let symbol = |name| {
        bindings
            .decls()
            .iter()
            .find_map(|declaration| match DeclarationRef::from(declaration) {
                DeclarationRef::Function(function)
                    if function.name().source_spelling() == Some(name) =>
                {
                    Some(function.symbol().name().as_str())
                }
                _ => None,
            })
            .expect("function source symbol")
    };
    let keep_point_symbol = symbol("keep_point");
    let add_symbol = symbol("add");
    let output = host()
        .render_with_coverage(&bindings, CoverageMode::Partial)
        .expect("dependency-closed Java target");
    let coverage = output.coverage().unsupported();
    let java = demo_source(&output, "Demo");
    let point = demo_source(&output, "Point");

    assert!(java.contains("public static int add(int left, int right)"));
    assert!(java.contains("public static Point keepPoint(Point point)"));
    assert!(java.contains("point.toDirectBuffer()"));
    assert!(java.contains("Point.fromByteArray"));
    assert!(point.contains("public final class Point"));
    assert!(point.contains("static final int STRUCT_SIZE = 4;"));
    assert!(
        output
            .files()
            .iter()
            .any(|file| file.contents().contains(add_symbol))
    );
    assert!(
        output
            .files()
            .iter()
            .any(|file| file.contents().contains(keep_point_symbol))
    );
    assert!(coverage.is_empty());
}

#[test]
fn java_partial_target_prunes_direct_and_transitive_interned_strings_before_preflight() {
    let source = r#"
        use boltffi::InternedString;

        boltffi::interned_string_pool! {
            pub BrowserName {
                Chrome = "Chrome",
            }
        }

        #[data]
        pub struct Browser {
            pub name: InternedString<BrowserName>,
        }

        #[data]
        pub enum BrowserKind {
            Named { name: InternedString<BrowserName> },
        }

        #[export]
        pub fn blocked_direct(name: InternedString<BrowserName>) -> InternedString<BrowserName> {
            name
        }

        #[export]
        pub fn blocked_record(browser: Browser) -> Browser { browser }

        #[export]
        pub fn blocked_enum(kind: BrowserKind) -> BrowserKind { kind }

        #[export]
        pub fn add(left: i32, right: i32) -> i32 { left + right }
    "#;
    let bindings = bindings(source);
    let blocked_symbols = bindings
        .decls()
        .iter()
        .filter_map(|declaration| match DeclarationRef::from(declaration) {
            DeclarationRef::Function(function)
                if function.name().source_spelling() != Some("add") =>
            {
                Some(function.symbol().name().as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let output = host()
        .render_with_coverage(&bindings, CoverageMode::Partial)
        .expect("partial Java target prunes InternedString before preflight");
    let java = demo_source(&output, "Demo");
    let all_output = output
        .files()
        .iter()
        .map(|file| file.contents())
        .collect::<String>();

    assert!(java.contains("public static int add(int left, int right)"));
    assert!(!all_output.contains("BrowserName"));
    assert!(!all_output.contains("BrowserKind"));
    assert!(!all_output.contains("blockedDirect"));
    assert!(!all_output.contains("blockedRecord"));
    assert!(!all_output.contains("blockedEnum"));
    for symbol in blocked_symbols {
        assert!(!all_output.contains(symbol));
    }

    let expected_unsupported = bindings
        .decls()
        .iter()
        .filter(|declaration| {
            !matches!(
                DeclarationRef::from(*declaration),
                DeclarationRef::Function(function)
                    if function.name().source_spelling() == Some("add")
            )
        })
        .map(|declaration| {
            let label = DeclarationLabel::from_ref(DeclarationRef::from(declaration));
            (
                label.kind(),
                label.name().to_owned(),
                "capability was not advertised",
            )
        })
        .collect::<Vec<_>>();
    let unsupported = output
        .coverage()
        .unsupported()
        .iter()
        .map(|unsupported| {
            (
                unsupported.declaration().kind(),
                unsupported.declaration().name().to_owned(),
                unsupported.reason(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(unsupported, expected_unsupported);
}

#[test]
fn java_partial_target_rejects_async_closure_returns_before_building_the_bridge() {
    let source = r#"
        #[export]
        pub fn add(left: i32, right: i32) -> i32 { left + right }

        #[export]
        pub async fn make_counter() -> impl Fn(u32) -> u32 {
            |value| value + 1
        }
    "#;
    let bindings = bindings(source);
    let symbols = bindings
        .decls()
        .iter()
        .filter_map(|declaration| match DeclarationRef::from(declaration) {
            DeclarationRef::Function(function) => Some((
                function
                    .name()
                    .source_spelling()
                    .expect("function source spelling"),
                function.symbol().name().as_str(),
            )),
            _ => None,
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let add_symbol = symbols["add"];
    let rejected_symbol = symbols["make_counter"];

    let error = host()
        .render_with_coverage(&bindings, CoverageMode::Complete)
        .expect_err("complete Java target should preserve the JNI rejection");
    assert_eq!(
        error,
        Error::UnsupportedBridge {
            bridge: "jni",
            shape: "closure return on a native method",
        }
    );

    let output = host()
        .render_with_coverage(&bindings, CoverageMode::Partial)
        .expect("partial Java target should remove the JNI rejection");
    let coverage = output.coverage().unsupported();
    let java = demo_source(&output, "Demo");

    assert!(java.contains("public static int add(int left, int right)"));
    assert!(
        output
            .files()
            .iter()
            .any(|file| file.contents().contains(add_symbol))
    );
    assert!(
        output
            .files()
            .iter()
            .all(|file| !file.contents().contains(rejected_symbol))
    );
    assert_eq!(coverage.len(), 1);
    assert_eq!(coverage[0].declaration().kind(), "function");
    assert_eq!(coverage[0].declaration().name(), "make::counter");
    assert_eq!(coverage[0].reason(), "closure function return");
}

#[test]
fn java_target_renders_encoded_byte_functions_in_complete_coverage() {
    let output = render(
        r#"
        #[export]
        pub fn echo_bytes(value: Vec<u8>) -> Vec<u8> { value }
        "#,
    );
    let java = demo_source(&output, "Demo");

    assert!(java.contains("public static byte[] echoBytes(byte[] value)"));
    assert!(java.contains("WireWriterPool.acquire((4 + value.length))"));
    assert!(java.contains("reader.readBytes()"));
    assert!(output.coverage().unsupported().is_empty());
}

#[test]
fn java_target_specializes_string_sequences_without_codec_callbacks() {
    let output = render(
        r#"
        #[export]
        pub fn echo_strings(value: Vec<String>) -> Vec<String> { value }
        "#,
    );
    let java = demo_source(&output, "Demo");

    assert!(java.contains("WireSizes.stringSequence(value)"));
    assert!(java.contains("writer.writeStringSequence(value)"));
    assert!(java.contains("reader.readStringSequence()"));
    assert!(!java.contains("writer.writeSequence(value"));
}

#[test]
fn java_target_rejects_generated_name_collisions() {
    assert!(matches!(
        JavaHost::new("com.boltffi.demo", "Native"),
        Err(Error::JavaNameCollision { scope, name })
            if scope == "com.boltffi.demo" && name == "Native"
    ));
    assert!(matches!(
        JavaHost::new("com.boltffi.demo", "BoltFFINativeRuntime"),
        Err(Error::JavaNameCollision { scope, name })
            if scope == "com.boltffi.demo" && name == "BoltFFINativeRuntime"
    ));
    assert!(JavaHost::new("com.boltffi.demo", "boltffinativeruntime").is_err());
    assert!(JavaHost::new("com.boltffi.demo", "BoltffiNativeRuntime").is_err());
    let collision = validate_host(
        JavaHost::new("com.boltffi.demo", "Demo")
            .unwrap()
            .desktop_jni_library("NativeCore")
            .unwrap()
            .desktop_fallback_library("nativecore")
            .unwrap(),
    )
    .expect_err("case-insensitive native library paths must not collide");
    assert_eq!(
        collision,
        Error::JavaNameCollision {
            scope: "desktop native libraries".to_owned(),
            name: "nativecore".to_owned(),
        }
    );
    assert!(
        validate_host(
            JavaHost::new("com.boltffi.demo", "Demo")
                .unwrap()
                .desktop_fallback_library("NativeCore")
                .unwrap()
                .desktop_jni_library("nativecore")
                .unwrap(),
        )
        .is_err()
    );
    validate_host(
        JavaHost::new("com.boltffi.demo", "Demo")
            .unwrap()
            .desktop_jni_library("NativeCore")
            .unwrap()
            .desktop_fallback_library("NativeCore")
            .unwrap(),
    )
    .expect("one shared native library should remain valid");
    validate_host(
        JavaHost::new("com.boltffi.demo", "Demo")
            .unwrap()
            .desktop_jni_library("BOLTFFI")
            .unwrap()
            .desktop_fallback_library("BOLTFFI_JNI")
            .unwrap(),
    )
    .expect("final native library pair should validate after both setters");
    validate_host(
        JavaHost::new("com.boltffi.demo", "Demo")
            .unwrap()
            .desktop_fallback_library("BOLTFFI_JNI")
            .unwrap()
            .desktop_jni_library("BOLTFFI")
            .unwrap(),
    )
    .expect("final native library pair should be independent of setter order");

    let bindings = bindings(
        r#"
        #[export]
        pub fn collision(class: i32, class_: i32) -> i32 { class + class_ }
        "#,
    );
    let error = host()
        .render_with_coverage(&bindings, CoverageMode::Complete)
        .expect_err("escaped Java parameter names must remain unique");

    assert!(
        matches!(
            &error,
            Error::JavaNameCollision { scope, name }
            if scope == "boltffi_function_4demo9collision" && name == "class_"
        ),
        "{error:?}"
    );
}

#[test]
fn java_target_rejects_static_signatures_inherited_from_object() {
    let bindings = bindings(
        r#"
        #[export]
        pub fn wait() {}
        "#,
    );
    let error = host()
        .render_with_coverage(&bindings, CoverageMode::Complete)
        .expect_err("static Java methods cannot replace Object instance methods");

    assert!(matches!(
        error,
        Error::JavaNameCollision { scope, name }
            if scope.contains("java.lang.Object") && name == "wait()"
    ));
}

#[test]
fn java_target_enforces_jvm_method_parameter_slots() {
    let overflow_parameters = std::iter::repeat_n("i64", 128)
        .enumerate()
        .map(|(index, ty)| format!("value_{index}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let overflow = bindings(&format!(
        "#[export] pub fn overflow({overflow_parameters}) {{}}"
    ));
    let error = host()
        .render_with_coverage(&overflow, CoverageMode::Complete)
        .expect_err("128 wide parameters must exceed the JVM method limit");

    assert_eq!(
        error,
        Error::UnsupportedTarget {
            target: "jvm",
            shape: "method parameter slots exceed 255 units",
        }
    );

    let overflow_symbol = overflow
        .decls()
        .iter()
        .find_map(|declaration| match DeclarationRef::from(declaration) {
            DeclarationRef::Function(function) => Some(function.symbol().name().as_str()),
            _ => None,
        })
        .expect("overflow function symbol");
    let partial = host()
        .render_with_coverage(&overflow, CoverageMode::Partial)
        .expect("partial Java coverage must remove an invalid JVM descriptor");
    let unsupported = partial.coverage().unsupported();

    assert_eq!(unsupported.len(), 1);
    assert_eq!(
        unsupported[0].reason(),
        "method parameter slots exceed 255 units"
    );
    assert!(
        partial
            .files()
            .iter()
            .all(|file| !file.contents().contains(overflow_symbol))
    );

    let boundary_parameters = std::iter::repeat_n("i64", 127)
        .chain(std::iter::once("i32"))
        .enumerate()
        .map(|(index, ty)| format!("value_{index}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let boundary = render(&format!(
        "#[export] pub fn boundary({boundary_parameters}) {{}}"
    ));

    assert!(demo_source(&boundary, "Demo").contains("public static void boundary("));
}

#[test]
fn java_target_preserves_contextual_method_and_parameter_names() {
    let source = r#"
        #[export]
        pub fn record(sealed: i32, module: i32) -> i32 { sealed + module }
    "#;
    let output = render_with_host(
        source,
        JavaHost::new("com.module.demo", "Demo")
            .expect("contextual Java identifiers")
            .version(JavaVersion::JAVA_17)
            .expect("Java 17 host")
            .desktop_loader(JavaDesktopLoader::None),
    );

    assert!(
        java_source(&output, "com.module.demo", "Demo")
            .contains("public static int record(int sealed, int module)")
    );
}

#[test]
fn java_target_derives_names_from_binding_ir_parts() {
    let source = r#"
        #[export]
        pub fn HTTPRequest(r#type: i32) -> i32 { r#type }
    "#;
    let output = render(source);
    let java = demo_source(&output, "Demo");

    assert!(java.contains("public static int httpRequest(int type)"));
}

#[test]
fn java_target_renders_safe_function_javadoc() {
    let source = r#"
        #[doc = "Ends */ safely."]
        #[doc = "Unicode escape \\u002a\\u002f stays text."]
        #[export]
        pub fn documented(value: i32) -> i32 { value }
    "#;
    let output = render(source);
    let java = demo_source(&output, "Demo");

    assert!(java.contains("Ends *&#47; safely."));
    assert!(java.contains("Unicode escape &#92;u002a&#92;u002f stays text."));
    assert!(java.contains("public static int documented(int value)"));
}

#[test]
fn java_host_validates_versioned_unicode_names() {
    let host = JavaHost::new("com.δοκιμή.module", "東京")
        .expect("Unicode Java names")
        .version(JavaVersion::JAVA_17)
        .expect("supported Java version");
    assert_eq!(host.java_version().release(), 17);
    assert_eq!(host.package().to_string(), "com.δοκιμή.module");
    assert_eq!(host.file().as_str(), "東京");

    let modern = JavaHost::for_version("com.𞤀.demo", "𞤀Bindings", JavaVersion::JAVA_17)
        .expect("Java 17 Unicode names");
    assert_eq!(modern.package().to_string(), "com.𞤀.demo");
    assert_eq!(modern.file().as_str(), "𞤀Bindings");

    assert!(
        JavaHost::new("com.\u{1885}.demo", "Demo")
            .unwrap()
            .version(JavaVersion::JAVA_17)
            .is_err()
    );

    assert!(JavaVersion::new(7).is_none());
    assert!(JavaVersion::new(27).is_none());
    assert!(
        JavaHost::new("com.boltffi.demo", "record")
            .unwrap()
            .version(JavaVersion::JAVA_16)
            .is_err()
    );
    assert!(
        JavaHost::new("com._.demo", "Demo")
            .unwrap()
            .version(JavaVersion::JAVA_9)
            .is_err()
    );
}

#[test]
fn selects_java_eight_compiler_flags_from_javac_versions() {
    assert_eq!(
        JavaEightCompilation::from_version_output("javac 1.8.0_402"),
        Some(JavaEightCompilation::SourceAndTarget)
    );
    assert_eq!(
        JavaEightCompilation::from_version_output("javac 17.0.12"),
        Some(JavaEightCompilation::Release)
    );
    assert_eq!(
        JavaEightCompilation::from_version_output("javac 26-ea"),
        Some(JavaEightCompilation::Release)
    );
}

#[test]
fn java_target_renders_defaulted_long_class_constructors() {
    [JavaVersion::JAVA_8, JavaVersion::JAVA_16]
        .into_iter()
        .for_each(|version| {
            let output = render_with_host(LONG_CONSTRUCTOR_DEFAULTS, versioned_host(version));
            let signed = demo_source(&output, "SignedCounter");
            let unsigned = demo_source(&output, "UnsignedCounter");
            let stepped = demo_source(&output, "SteppedCounter");
            assert!(signed.contains("public SignedCounter(long value)"));
            assert!(signed.contains("public SignedCounter()"));
            assert!(unsigned.contains("public UnsignedCounter(long value)"));
            assert!(unsigned.contains("public UnsignedCounter()"));
            assert!(stepped.contains("public SteppedCounter(long value, int step)"));
            assert!(stepped.contains("public SteppedCounter(long value)"));
        });
}

#[test]
fn java_target_renders_data_enum_defaults_for_each_enum_form() {
    let source = data_enum_defaults_source();
    [JavaVersion::JAVA_8, JavaVersion::JAVA_17]
        .into_iter()
        .for_each(|version| {
            let output = render_with_host(&source, versioned_host(version));
            let shape = demo_source(&output, "Shape");
            if version == JavaVersion::JAVA_17 {
                assert!(shape.contains("public sealed interface Shape"));
                assert!(shape.contains("default boolean isEmpty()"));
            } else {
                assert!(shape.contains("public abstract class Shape"));
                assert!(shape.contains("public boolean isEmpty()"));
            }
            assert!(shape.contains("return isEmpty(true);"));
            assert!(shape.contains("return asyncIsEmpty(false);"));
        });
}

#[test]
fn java_target_renders_defaults_for_direct_custom_records() {
    [JavaVersion::JAVA_8, JavaVersion::JAVA_16]
        .into_iter()
        .for_each(|version| {
            let output =
                render_with_host(&direct_custom_defaults_source(), versioned_host(version));
            assert!(
                demo_source(&output, "Demo")
                    .contains("return defaultAmount(new DefaultAmount(5));")
            );
        });
}

#[test]
fn java_target_renders_builtin_defaults_and_overloaded_nullable_closures() {
    let output = render_with_host(BUILTIN_DEFAULTS, versioned_host(JavaVersion::JAVA_8));
    let module = demo_source(&output, "Demo");
    assert!(module.contains(
        "return defaultUuid(new java.util.UUID(0xFEDCBA9876543210L, 0xFFFFFFFFFFFFFFFFL));"
    ));
    assert!(module.contains("return defaultOptionalUuid(java.util.Optional.of(new java.util.UUID(0x0123456789ABCDEFL, 0x0123456789ABCDEFL)));"));
    assert!(module.contains(
        "return defaultUrl(java.net.URI.create(\"https://example.com/?name=ada&greeting=hello%20ada\"));"
    ));
    assert!(module.contains("return apply((ClosureI32ToI32) (null));"));
}

#[test]
fn java_nine_stream_publisher_is_lock_free() {
    let output = render_with_host(STREAMS, versioned_host(JavaVersion::JAVA_9));
    let module = demo_source(&output, "Demo");

    assert!(module.contains("public java.util.concurrent.Flow.Publisher<T> toPublisher()"));
    assert!(module.contains("java.util.concurrent.locks.LockSupport.park(this)"));
    assert!(!module.contains("synchronized"));
}

fn data_enum_defaults_source() -> String {
    let source = ENUMS.replace(
        "pub fn is_empty(&self) -> bool { matches!(self, Self::Empty) }",
        r#"
        pub fn is_empty(&self, #[boltffi::default(true)] expected: bool) -> bool {
            matches!(self, Self::Empty) == expected
        }
        pub async fn async_is_empty(&self, #[boltffi::default(false)] expected: bool) -> bool {
            matches!(self, Self::Empty) == expected
        }
        "#,
    );
    assert_ne!(source, ENUMS);
    source
}

fn direct_custom_defaults_source() -> String {
    let source = PARAMETER_DEFAULTS.replace(
        "#[data]\npub struct DefaultAmount",
        "#[repr(C)]\n#[data]\npub struct DefaultAmount",
    );
    assert_ne!(source, PARAMETER_DEFAULTS);
    source
}

struct Program {
    name: &'static str,
    source: String,
    versions: &'static [JavaVersion],
    callers: &'static [(&'static str, &'static str)],
    main: Option<&'static str>,
}

impl Program {
    fn new(name: &'static str, source: impl Into<String>) -> Self {
        Self {
            name,
            source: source.into(),
            versions: &[JavaVersion::JAVA_8],
            callers: &[],
            main: None,
        }
    }

    fn on(mut self, versions: &'static [JavaVersion]) -> Self {
        self.versions = versions;
        self
    }

    fn calling(mut self, callers: &'static [(&'static str, &'static str)]) -> Self {
        self.callers = callers;
        self
    }

    fn running(mut self, main: &'static str) -> Self {
        self.main = Some(main);
        self
    }

    fn compile(&self, compiler: &JavaCompiler, version: JavaVersion) {
        let output = render_with_host(&self.source, versioned_host(version));
        assert!(output.files().iter().any(|file| {
            file.path().as_path() == Path::new("com/boltffi/demo/BoltFFINativeRuntime.java")
        }));
        let directory =
            temporary_directory(&format!("boltffi-java-{}-{}", self.name, version.release()));
        let classes = directory.join("classes");
        let generated = output
            .files()
            .iter()
            .filter(|file| {
                file.path()
                    .as_path()
                    .extension()
                    .is_some_and(|extension| extension == "java")
            })
            .map(|file| (file.path().as_path().to_path_buf(), file.contents()));
        let additional = self
            .callers
            .iter()
            .map(|(path, contents)| (PathBuf::from(path), *contents));
        let sources = generated
            .chain(additional)
            .map(|(path, contents)| {
                let source = directory.join(path);
                fs::create_dir_all(source.parent().expect("Java source parent"))
                    .expect("create Java package directory");
                fs::write(&source, contents).expect("write Java source");
                source
            })
            .collect::<Vec<_>>();
        fs::create_dir_all(&classes).expect("create Java classes directory");

        let mut javac = Command::new("javac");
        javac.args(["-encoding", "UTF-8"]);
        if !compiler.configure_release(&mut javac, version.release().into()) {
            fs::remove_dir_all(&directory).expect("remove unsupported Java release directory");
            return;
        }
        let compilation = javac
            .arg("-d")
            .arg(&classes)
            .args(&sources)
            .output()
            .expect("javac should execute");
        assert!(
            compilation.status.success(),
            "generated Java for {} failed to compile:\n{}",
            self.name,
            String::from_utf8_lossy(&compilation.stderr)
        );
        if let Some(main) = self.main {
            let execution = Command::new("java")
                .arg("-cp")
                .arg(&classes)
                .arg(main)
                .output()
                .expect("generated Java should execute");
            assert!(
                execution.status.success(),
                "generated Java for {} failed to execute:\n{}",
                self.name,
                String::from_utf8_lossy(&execution.stderr)
            );
        }
        fs::remove_dir_all(&directory).expect("remove generated Java test directory");
    }
}

fn programs() -> Vec<Program> {
    vec![
        Program::new("primitives", PRIMITIVE_FUNCTIONS),
        Program::new("associated-constants", ASSOCIATED_CONSTANTS),
        Program::new("enum-alias-collision", ENUM_ALIAS_COLLISION),
        Program::new("top-level-constants", TOP_LEVEL_CONSTANTS),
        Program::new("data-enum-constants", DATA_ENUM_CONSTANT),
        Program::new("sealed-constants", DATA_ENUM_ACCESSOR_CONSTANT).on(&[JavaVersion::JAVA_17]),
        Program::new("mutable-parameters", MUTABLE_PARAMETERS),
        Program::new("direct-records", DIRECT_RECORD_FUNCTIONS),
        Program::new("direct-record-calls", DIRECT_RECORD_CALLS),
        Program::new("encoded-record", ENCODED_RECORD),
        Program::new("custom-types", CUSTOM_TYPES),
        Program::new("implicit-direct-record-calls", IMPLICIT_DIRECT_RECORD_CALLS),
        Program::new("map", MAP_FUNCTIONS),
        Program::new(
            "record-semantics",
            format!("{RECORD_DEFAULTS}\n{ERROR_RECORD}"),
        ),
        Program::new("enum-record-defaults", ENUM_RECORD_DEFAULTS)
            .on(&[JavaVersion::JAVA_8, JavaVersion::JAVA_17]),
        Program::new("enums", ENUMS).on(&[JavaVersion::JAVA_8, JavaVersion::JAVA_17]),
        Program::new("enum-errors", ERROR_ENUMS),
        Program::new("classes", CLASSES)
            .calling(&[("consumer/ClassConsumer.java", CLASS_CONSUMER)]),
        Program::new("class-handle-ownership", CLASSES)
            .calling(&[("com/boltffi/demo/ClassHandleProbe.java", CLASS_HANDLE_PROBE)])
            .running("com.boltffi.demo.ClassHandleProbe"),
        Program::new("result-api", RESULT_RECORD)
            .calling(&[("consumer/ResultConsumer.java", RESULT_CONSUMER)]),
        Program::new("long-constructor-defaults", LONG_CONSTRUCTOR_DEFAULTS)
            .on(&[JavaVersion::JAVA_8, JavaVersion::JAVA_16])
            .calling(&[(
                "com/boltffi/demo/LongConstructorCaller.java",
                LONG_CONSTRUCTOR_CALLER,
            )]),
        Program::new("parameter-defaults", PARAMETER_DEFAULTS)
            .on(&[JavaVersion::JAVA_8, JavaVersion::JAVA_16])
            .calling(&[(
                "com/boltffi/demo/DefaultsCaller.java",
                PARAMETER_DEFAULTS_CALLER,
            )]),
        Program::new("data-enum-defaults", data_enum_defaults_source())
            .on(&[JavaVersion::JAVA_8, JavaVersion::JAVA_17])
            .calling(&[(
                "com/boltffi/demo/DefaultsCaller.java",
                DATA_ENUM_DEFAULTS_CALLER,
            )]),
        Program::new("direct-defaults", direct_custom_defaults_source())
            .on(&[JavaVersion::JAVA_8, JavaVersion::JAVA_16]),
        Program::new("builtin-defaults", BUILTIN_DEFAULTS),
        Program::new("callbacks", format!("{CALLBACKS}\n{ENCODED_CALLBACKS}")),
        Program::new("closures", CLOSURES),
        Program::new("streams", STREAMS),
        Program::new("stream-runtime", STREAMS)
            .calling(&[
                (
                    "com/boltffi/demo/StreamRuntimeProbe.java",
                    STREAM_RUNTIME_PROBE,
                ),
                ("com/boltffi/demo/StreamNativeCall.java", STREAM_NATIVE_CALL),
            ])
            .running("com.boltffi.demo.StreamRuntimeProbe"),
        Program::new("stream-flow", STREAMS)
            .on(&[JavaVersion::JAVA_9])
            .calling(&[
                (
                    "com/boltffi/demo/StreamFlowRuntimeProbe.java",
                    STREAM_FLOW_RUNTIME_PROBE,
                ),
                ("com/boltffi/demo/StreamNativeCall.java", STREAM_NATIVE_CALL),
            ])
            .running("com.boltffi.demo.StreamFlowRuntimeProbe"),
        Program::new("async", ASYNC_FUNCTIONS),
        Program::new("async-runtime", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncRuntimeProbe.java",
                ASYNC_RUNTIME_PROBE,
            )])
            .running("com.boltffi.demo.AsyncRuntimeProbe"),
        Program::new("async-executor", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncExecutorProbe.java",
                ASYNC_EXECUTOR_PROBE,
            )])
            .running("com.boltffi.demo.AsyncExecutorProbe"),
        Program::new("async-executor-rejection", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncExecutorRejectionProbe.java",
                ASYNC_EXECUTOR_REJECTION_PROBE,
            )])
            .running("com.boltffi.demo.AsyncExecutorRejectionProbe"),
        Program::new("async-executor-throw-after-run", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncExecutorThrowAfterRunProbe.java",
                ASYNC_EXECUTOR_THROW_AFTER_RUN_PROBE,
            )])
            .running("com.boltffi.demo.AsyncExecutorThrowAfterRunProbe"),
        Program::new("async-late-config", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncLateConfigProbe.java",
                ASYNC_LATE_CONFIG_PROBE,
            )])
            .running("com.boltffi.demo.AsyncLateConfigProbe"),
        Program::new("async-callbacks", ASYNC_CALLBACKS),
        Program::new("async-returned-callbacks", ASYNC_RETURNED_CALLBACKS),
    ]
}

#[test]
fn generated_java_compiles_and_runs_when_available() {
    let Some(compiler) = JavaCompiler::discover() else {
        return;
    };
    let programs = programs();
    let jobs = programs
        .iter()
        .flat_map(|program| {
            program
                .versions
                .iter()
                .map(move |version| (program, *version))
        })
        .collect::<Vec<_>>();
    let workers = thread::available_parallelism().map_or(1, usize::from);
    let compiler = &compiler;
    thread::scope(|scope| {
        jobs.chunks(workers).for_each(|chunk| {
            chunk
                .iter()
                .map(|(program, version)| scope.spawn(move || program.compile(compiler, *version)))
                .collect::<Vec<_>>()
                .into_iter()
                .for_each(|handle| {
                    if let Err(panic) = handle.join() {
                        std::panic::resume_unwind(panic);
                    }
                });
        });
    });
}

fn temporary_directory(prefix: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{}-{nonce}", std::process::id()))
}

#[test]
fn mutable_direct_parameters_are_refused_instead_of_losing_the_write() {
    let output = host()
        .render_with_coverage(
            &bindings(&support::fixtures(&["exports/mutable_direct_parameters"])),
            CoverageMode::Partial,
        )
        .expect("Java target renders partially");
    let refused = output
        .coverage()
        .unsupported()
        .iter()
        .map(|unsupported| {
            format!(
                "{} {}: {}",
                unsupported.declaration().kind(),
                unsupported.declaration().name(),
                unsupported.reason()
            )
        })
        .collect::<Vec<_>>();

    assert_eq!(
        refused,
        [
            "function bump: mutable direct function parameter",
            "function shift: mutable direct function parameter",
            "function toggle: mutable direct function parameter",
        ]
    );
    assert!(demo_source(&output, "Demo").contains("public static double readOnly(Point point)"));
}

#[test]
fn sync_only_module_omits_configure_async_executor() {
    let output = render(PRIMITIVE_FUNCTIONS);
    let demo = demo_source(&output, "Demo");
    assert!(!demo.contains("configureAsyncExecutor"));
    assert!(!demo.contains("BoltFfiAsync"));
}

#[test]
fn stream_only_omits_configurator_but_mixed_module_exposes_it() {
    let output = render(STREAMS);
    assert!(!demo_source(&output, "Demo").contains("public static void configureAsyncExecutor("));
    let output = render(&format!("{STREAMS}\n{ASYNC_FUNCTIONS}"));
    assert!(demo_source(&output, "Demo").contains("public static void configureAsyncExecutor("));
}

#[test]
fn async_module_emits_configure_async_executor_and_avoids_collision() {
    let output = render(ASYNC_FUNCTIONS);
    let demo = demo_source(&output, "Demo");
    assert!(demo.contains(
        "public static void configureAsyncExecutor(java.util.concurrent.Executor executor)"
    ));
    assert!(demo.contains("BoltFfiAsync.configureExecutor(executor);"));

    let colliding =
        format!("{ASYNC_FUNCTIONS}\n#[export]\npub fn configure_async_executor() -> i32 {{ 1 }}\n");
    let output = render(&colliding);
    let demo = demo_source(&output, "Demo");
    assert!(demo.contains("public static int configureAsyncExecutor()"));
    assert!(demo.contains(
        "public static void configureBoltFfiAsyncExecutor(java.util.concurrent.Executor executor)"
    ));
}

#[test]
fn generated_async_runtime_probes_compile_and_run_when_available() {
    let Some(compiler) = JavaCompiler::discover() else {
        return;
    };
    let probes = [
        Program::new("async-handoff", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncHandoffProbe.java",
                include_str!("fixtures/java/AsyncHandoffProbe.java"),
            )])
            .running("com.boltffi.demo.AsyncHandoffProbe"),
        Program::new("async-routing-only", ASYNC_ROUTING)
            .calling(&[(
                "com/boltffi/demo/AsyncRoutingProbe.java",
                ASYNC_ROUTING_PROBE,
            )])
            .running("com.boltffi.demo.AsyncRoutingProbe"),
        Program::new("async-runtime-only", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncRuntimeProbe.java",
                ASYNC_RUNTIME_PROBE,
            )])
            .running("com.boltffi.demo.AsyncRuntimeProbe"),
        Program::new("async-executor-only", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncExecutorProbe.java",
                ASYNC_EXECUTOR_PROBE,
            )])
            .running("com.boltffi.demo.AsyncExecutorProbe"),
        Program::new("async-executor-rejection-only", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncExecutorRejectionProbe.java",
                ASYNC_EXECUTOR_REJECTION_PROBE,
            )])
            .running("com.boltffi.demo.AsyncExecutorRejectionProbe"),
        Program::new("async-executor-throw-after-run-only", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncExecutorThrowAfterRunProbe.java",
                ASYNC_EXECUTOR_THROW_AFTER_RUN_PROBE,
            )])
            .running("com.boltffi.demo.AsyncExecutorThrowAfterRunProbe"),
        Program::new("async-late-config-only", ASYNC_FUNCTIONS)
            .calling(&[(
                "com/boltffi/demo/AsyncLateConfigProbe.java",
                ASYNC_LATE_CONFIG_PROBE,
            )])
            .running("com.boltffi.demo.AsyncLateConfigProbe"),
    ];
    for program in probes {
        program.compile(&compiler, JavaVersion::JAVA_8);
    }
}

const ASYNC_ROUTING: &str = r#"
    #[export]
    pub async fn fetch() -> u32 { 1 }

    #[export]
    pub struct Database;

    #[export]
    impl Database {
        pub async fn query(&self) -> u32 { 2 }
        pub async fn all(&self) -> u32 { 3 }
    }

    #[export]
    pub struct Cache;

    #[export]
    impl Cache {
        pub async fn read(&self) -> u32 { 4 }
    }
"#;

#[test]
fn async_namespaces_preserve_exports_and_group_default_overloads() {
    let src = r#"
        #[export]
        pub struct Async;
        #[export]
        impl Async {
            pub async fn fetch_all(&self, #[boltffi::default(1)] count: u32) -> u32 { count }
        }
        #[export]
        pub struct AsyncConfig;
        #[export]
        pub fn configure_async() {}
        #[export]
        pub fn with_async_executor() {}
    "#;
    let output = render(src);
    let module = demo_source(&output, "Demo");
    let owner = demo_source(&output, "Async");
    assert!(module.contains("class BoltFfiAsyncConfig"));
    assert!(module.contains("void configureBoltFfiAsync("));
    assert!(module.contains("withBoltFfiAsyncExecutor("));
    assert!(owner.contains("class BoltFfiAsyncOperations"));
    assert_eq!(owner.matches(" FETCH_ALL = ").count(), 1);
    assert_eq!(owner.matches("return BoltFfiAsync.call(").count(), 1);
    assert!(owner.contains("fetchAll()"));
    if let Some(compiler) = JavaCompiler::discover() {
        Program::new("async-name-collisions", src).compile(&compiler, JavaVersion::JAVA_8);
    }
}

#[test]
fn async_routing_exposes_typed_operations_and_groups() {
    let output = render(ASYNC_ROUTING);
    let module = demo_source(&output, "Demo");
    let database = demo_source(&output, "Database");
    assert!(module.contains("class AsyncConfig"));
    assert!(module.contains("class AsyncOperation"));
    assert!(module.contains("class AsyncOperationGroup"));
    assert!(module.contains("configureAsync("));
    assert!(module.contains("withAsyncExecutor("));
    assert!(module.contains("class Async"));
    assert!(database.contains("class Async"));
    assert!(database.contains("ALL"));
    assert!(database.contains("allOperations()"));
}
const ASYNC_ROUTING_PROBE: &str = r#"
package com.boltffi.demo;

import java.lang.reflect.Field;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;

public final class AsyncRoutingProbe {
    private static final class Recorder implements Executor {
        final AtomicInteger count = new AtomicInteger();
        public void execute(Runnable task) {
            count.incrementAndGet();
            task.run();
        }
    }

    private static void require(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static int index(Demo.AsyncOperation operation) {
        try {
            Field field = Demo.AsyncOperation.class.getDeclaredField("index");
            field.setAccessible(true);
            return field.getInt(operation);
        } catch (ReflectiveOperationException error) {
            throw new AssertionError(error);
        }
    }

    private static Runnable pending(Demo.AsyncOperation operation) {
        AtomicLong continuation = new AtomicLong();
        CompletableFuture<Integer> result = BoltFfiAsync.call(
            index(operation), () -> 1L,
            (future, handle) -> continuation.set(handle),
            future -> 42, future -> {}, future -> {}
        );
        require(!result.isDone(), "pending");
        return () -> {
            BoltFfiAsync.resume(continuation.get(), (byte) 1);
            BoltFfiAsync.resume(continuation.get(), (byte) 0);
            require(result.isDone() && result.join() == 42, "result");
        };
    }

    public static void main(String[] args) {
        Recorder fallback = new Recorder(), group = new Recorder(), individual = new Recorder();
        Recorder scope = new Recorder(), inner = new Recorder();
        Demo.AsyncConfig.Builder builder = Demo.AsyncConfig.builder()
            .executor(Database.Async.QUERY, individual)
            .executor(Database.Async.allOperations(), group)
            .defaultExecutor(fallback);
        Demo.AsyncConfig config = builder.build();
        builder.defaultExecutor(inner).executor(Database.Async.QUERY, inner);
        java.util.concurrent.CountDownLatch start = new java.util.concurrent.CountDownLatch(1);
        AtomicInteger configured = new AtomicInteger();
        Thread[] threads = new Thread[8];
        for (int i = 0; i < threads.length; i++) {
            threads[i] = new Thread(() -> {
                try {
                    start.await();
                    Demo.configureAsync(config);
                    configured.incrementAndGet();
                } catch (InterruptedException error) {
                    Thread.currentThread().interrupt();
                }
            });
            threads[i].start();
        }
        start.countDown();
        for (Thread thread : threads) {
            try { thread.join(); }
            catch (InterruptedException error) { throw new AssertionError(error); }
        }
        require(configured.get() == threads.length, "atomic configuration");
        Demo.configureAsync(config);
        try {
            Demo.configureAsync(builder.build());
            throw new AssertionError("configuration replaced");
        } catch (IllegalStateException expected) {}

        pending(Database.Async.QUERY).run();
        pending(Database.Async.ALL).run();
        pending(Cache.Async.READ).run();
        pending(Demo.Async.FETCH).run();
        require(individual.count.get() == 2, "individual");
        require(group.count.get() == 2, "group");
        require(fallback.count.get() == 4, "fallback");

        Runnable captured = Demo.withAsyncExecutor(scope, () -> {
            Thread other = new Thread(() -> pending(Cache.Async.READ).run());
            other.start();
            try { other.join(5000); }
            catch (InterruptedException error) { throw new AssertionError(error); }
            require(!other.isAlive() && fallback.count.get() == 6, "scope leaked across threads");
            Runnable first = pending(Database.Async.QUERY);
            try {
                Demo.withAsyncExecutor(inner, () -> {
                    pending(Database.Async.ALL).run();
                    throw new IllegalArgumentException();
                });
                throw new AssertionError("exception missing");
            } catch (IllegalArgumentException expected) {}
            pending(Cache.Async.READ).run();
            return first;
        });
        captured.run();
        pending(Database.Async.QUERY).run();
        require(scope.count.get() == 4, "scope restored and captured");
        require(inner.count.get() == 2, "nested scope");
        require(individual.count.get() == 4, "scope removed");
    }
}
"#;
