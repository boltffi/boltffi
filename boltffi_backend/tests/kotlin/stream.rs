use super::{
    files, fixture, kotlin_compiler, rendered_fixture, rendered_fixture_with_runtime,
    run_with_generated_kotlin,
};

#[test]
fn kotlin_target_renders_stream_protocols() {
    insta::assert_snapshot!(rendered_fixture("stream/protocol_functions"));
}

#[test]
fn kotlin_target_renders_stream_runtime() {
    insta::assert_snapshot!(rendered_fixture_with_runtime("stream/protocol_functions"));
}

#[test]
fn kotlin_stream_handles_outlive_in_flight_native_calls() {
    let Some(compiler) = kotlin_compiler() else {
        eprintln!("Kotlin compiler is unavailable; stream lifecycle coverage runs in the demo");
        return;
    };

    run_with_generated_kotlin(
        &compiler,
        "stream-lifecycle",
        files(&fixture("stream/protocol_functions")),
        "StreamLifecycle.kt",
        include_str!("../fixtures/kotlin/stream_lifecycle.kt"),
    );
}
