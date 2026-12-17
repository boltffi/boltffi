{%- macro locals(returned) %}
{%- if let Some(fallible) = returned.fallible %}
    {{ fallible.c_type }} {{ fallible.outcome }} = {0};
    int fallible_ok = 0;
    PyObject *fallible_payload = NULL;
{%- endif %}
{%- if returned.value.has_value() %}
    {{ returned.value.c_type }} {{ returned.value.value() }} = {{ returned.value.default_value }};
{%- endif %}
{%- endmacro %}

{%- macro receive(returned, subject, copy_buffer_storage) %}
{%- if let Some(fallible) = returned.fallible %}
    if (!PyTuple_Check(result) || PyTuple_GET_SIZE(result) != 2) {
        PyErr_SetString(PyExc_TypeError, "{{ subject }} must return a (success, payload) tuple");
        goto done;
    }
    fallible_ok = PyObject_IsTrue(PyTuple_GET_ITEM(result, 0));
    if (fallible_ok < 0) {
        goto done;
    }
    fallible_payload = PyTuple_GET_ITEM(result, 1);
    if (!fallible_ok) {
        if (!{{ fallible.error_parser }}(fallible_payload, &return_wire, &return_ptr, &return_len)) {
            goto done;
        }
        {{ fallible.outcome }}.outcome = 1;
        {{ fallible.outcome }}.error = {{ copy_buffer_storage }}(return_ptr, return_len);
        goto done;
    }
{%- endif %}
{%- if returned.value.has_value() %}
{%- if returned.value.wire %}
    if (!{{ returned.value.parser() }}({{ returned.source() }}, &return_wire, &return_ptr, &return_len)) {
        goto done;
    }
    {{ returned.value.value() }} = {{ copy_buffer_storage }}(return_ptr, return_len);
{%- else %}
    if (!{{ returned.value.parser() }}({{ returned.source() }}, &{{ returned.value.value() }})) {
        goto done;
    }
{%- endif %}
{%- if let Some(fallible) = returned.fallible %}
    {{ fallible.outcome }}.success = {{ returned.value.value() }};
{%- endif %}
{%- endif %}
{%- endmacro %}

{%- macro fail(returned) %}
{%- if let Some(fallible) = returned.fallible %}
        {{ fallible.outcome }}.outcome = 1;
        {{ fallible.outcome }}.error = boltffi_python_callback_error();
{%- else %}
        PyErr_Print();
{%- endif %}
{%- endmacro %}
