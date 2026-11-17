{%- for param in params %}
{%- if param.is_closure() %}
{{ param.closure_declaration() }}
{%- endif %}
{%- endfor %}
static PyObject *{{ wrapper }}(PyObject *self, PyObject *const *args, Py_ssize_t nargs) {
{%- for param in params %}
{%- if param.is_direct() %}
    {{ param.c_type() }} {{ param.name() }}{% if param.class_handle().is_some() %} = {0}{% endif %};
{%- if let Some(class) = param.class_handle() %}
{%- if class.release().is_some() %}
    int __boltffi_{{ param.name() }}_owned = 0;
{%- endif %}
{%- endif %}
{%- endif %}
{%- if param.is_encoded() %}
    PyObject *{{ param.wire() }} = NULL;
    const uint8_t *{{ param.pointer() }} = NULL;
    uintptr_t {{ param.length() }} = 0;
{%- if param.has_writeback() %}
    FfiWriteback {{ param.writeback() }} = {0};
{%- endif %}
{%- endif %}
{%- if param.is_closure() %}
    {{ param.closure_carrier_declaration() }} = {0};
    int {{ param.closure_release_needed() }} = 0;
{%- endif %}
{%- endfor %}
{%- if let Some(fallible) = fallible %}
    {{ fallible.outcome_type }} {{ fallible.outcome }} = {0};
    PyObject *error = NULL;
{%- endif %}
    PyObject *result = NULL;
    (void)self;
    if (nargs != {{ params.len() }}) {
        PyErr_Format(PyExc_TypeError, "{{ python_name }}() takes {{ params.len() }} positional arguments but %zd were given", nargs);
        goto done;
    }
    if ({{ storage }} == NULL) {
        PyErr_SetString(PyExc_ImportError, "native library is not initialized");
        goto done;
    }
{%- for param in params %}
{%- if param.is_direct() && param.class_handle().is_none() %}
    if (!{{ param.parser() }}(args[{{ param.index() }}], &{{ param.name() }})) {
        goto done;
    }
{%- endif %}
{%- if param.is_encoded() %}
    if (!{{ param.parser() }}(args[{{ param.index() }}], &{{ param.wire() }}, &{{ param.pointer() }}, &{{ param.length() }})) {
        goto done;
    }
{%- if param.has_writeback() %}
    {{ param.writeback() }}.input = boltffi_span({{ param.pointer() }}, {{ param.length() }});
{%- endif %}
{%- endif %}
{%- if param.is_closure() %}
    if (!{{ param.parser() }}(args[{{ param.index() }}], &{{ param.closure_carrier() }})) {
        goto done;
    }
    {{ param.closure_release_needed() }} = {{ param.closure_carrier() }}.release != NULL;
{%- endif %}
{%- endfor %}
{% include "target/python/class_arguments.c" %}
{%- for param in params %}
{%- if let Some(class) = param.class_handle() %}
{%- if class.release().is_some() %}
    __boltffi_{{ param.name() }}_owned = 0;
{%- endif %}
{%- endif %}
{%- if param.is_closure() %}
    {{ param.closure_release_needed() }} = 0;
{%- endif %}
{%- endfor %}
{%- if let Some(fallible) = fallible %}
    {{ fallible.outcome }} = {{ storage }}({%- for arg in call_args %}{{ arg }}{% if !loop.last %}, {% endif %}{%- endfor %});
{% include "target/python/fallible_outcome.c" %}
{%- if returns.is_void() %}
    Py_INCREF(Py_None);
    result = Py_None;
{%- else %}
    result = {{ returns.converter() }}({{ fallible.success_value() }});
{%- endif %}
{%- else %}
{%- if let Some(mutation) = mutation %}
    FfiStatus status = {{ storage }}({%- for arg in call_args %}{{ arg }}{% if !loop.last %}, {% endif %}{%- endfor %});
    if (status.code != 0) {
        PyErr_Format(PyExc_RuntimeError, "native call failed with status %d", status.code);
        goto done;
    }
    result = {{ mutation.conversion() }};
{%- else %}
{%- if returns.is_void() %}
    {{ storage }}({%- for arg in call_args %}{{ arg }}{% if !loop.last %}, {% endif %}{%- endfor %});
    Py_INCREF(Py_None);
    result = Py_None;
{%- else %}
    result = {{ returns.converter() }}({{ storage }}({%- for arg in call_args %}{{ arg }}{% if !loop.last %}, {% endif %}{%- endfor %}));
{%- endif %}
{%- endif %}
{%- endif %}
done:
{%- for param in params %}
{%- if let Some(class) = param.class_handle() %}
{%- if let Some(release) = class.release() %}
    if (__boltffi_{{ param.name() }}_owned) {{ release }}({{ param.name() }});
{%- endif %}
{%- endif %}
{%- if param.is_encoded() %}
    Py_XDECREF({{ param.wire() }});
{%- endif %}
{%- if param.is_closure() %}
    if ({{ param.closure_release_needed() }}) {
        {{ param.closure_carrier() }}.release({{ param.closure_carrier() }}.context);
    }
{%- endif %}
{%- endfor %}
{%- if fallible.is_some() %}
    Py_XDECREF(error);
{%- endif %}
    return result;
}
