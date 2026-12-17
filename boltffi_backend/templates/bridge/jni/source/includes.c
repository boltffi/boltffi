#include <jni.h>
#include <stdint.h>
#include <stdbool.h>
{%- if helpers.contains(&Helper::Lifecycle) %}
#include <stdio.h>
{%- endif %}
{%- if helpers.contains(&Helper::Limits) %}
#include <limits.h>
{%- endif %}
{%- if helpers.contains(&Helper::DirectBuffers) %}
#include <string.h>
{%- endif %}
{%- if helpers.contains(&Helper::CallbackHandles) || helpers.contains(&Helper::ClosureHandles) || helpers.contains(&Helper::ByteArrays) %}
#include <stdlib.h>
{%- endif %}
#if defined(__ANDROID__)
#include <pthread.h>
#endif

#include {{ c_header }}
