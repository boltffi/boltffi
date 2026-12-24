{% include "bridge/jni/source/includes.c" %}

{%- if helpers.contains(&Helper::Lifecycle) %}
{%- if worker_scopes %}
#ifndef BOLTFFI_JNI_WORKER_SCOPES
#define BOLTFFI_JNI_WORKER_SCOPES 1
#endif
{%- endif %}
{% include "bridge/jni/runtime.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::Continuations) %}
{% include "bridge/jni/continuation.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::Exceptions) %}
{% include "bridge/jni/source/exceptions.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::Status) %}
{% include "bridge/jni/source/status.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::ErrorBuffer) %}
{% include "bridge/jni/source/error_buffer.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::ByteArrays) %}
{% include "bridge/jni/source/byte_arrays.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::RecordArrays) %}
{% include "bridge/jni/source/records.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::DirectBuffers) %}
{% include "bridge/jni/source/direct_buffers.c" %}
{%- endif %}

{%- if contract.options().len() > 0 %}
{% include "bridge/jni/source/options.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::CallbackHandles) %}
{% include "bridge/jni/callback.c" %}
{%- endif %}

{%- if contract.closures().len() > 0 %}
{% include "bridge/jni/closure_registration/prototypes.c" %}
{%- endif %}

{%- if helpers.contains(&Helper::ClosureHandles) %}
{% include "bridge/jni/closure_callback_handle.c" %}
{%- endif %}

{%- if contract.closures().len() > 0 %}
{% include "bridge/jni/closure_registration.c" %}
{%- endif %}

{%- if contract.callbacks().len() > 0 %}
{% include "bridge/jni/callback_registration.c" %}
{%- endif %}

{%- for invoker in contract.callback_completions() %}
{%- if let Some(fallible) = invoker.fallible() %}
{% include "bridge/jni/callback_completion_fallible.c" %}
{%- else %}
{% include "bridge/jni/callback_completion.c" %}
{%- endif %}
{%- endfor %}

{%- if helpers.contains(&Helper::Lifecycle) %}
{% include "bridge/jni/lifecycle.c" %}
{%- endif %}

{%- for method in contract.native_methods() %}
{% include "bridge/jni/method.c" %}
{%- endfor %}

{%- for batch in contract.direct_batches() %}
{% include "bridge/jni/stream_direct_batch.c" %}
{%- endfor %}
