{%- import "target/python/foreign_return.c" as foreign_return %}
static {{ c_return }} {{ invoke }}(void *context{% for param in params %}{% for declaration in param.declarations %}, {{ declaration }}{% endfor %}{% endfor %}) {
{%- for param in params %}
    PyObject *{{ param.object }} = NULL;
{%- endfor %}
    PyObject *arguments = NULL;
    PyObject *result = NULL;
{%- if wire_payload %}
    PyObject *return_wire = NULL;
    const uint8_t *return_ptr = NULL;
    uintptr_t return_len = 0;
{%- endif %}
{%- call foreign_return::locals(returned) %}{% endcall %}
    PyGILState_STATE gil = PyGILState_Ensure();
    PyObject *callable = (PyObject *)context;
    arguments = PyTuple_New({{ params.len() }});
    if (arguments == NULL) {
        goto done;
    }
{%- for param in params %}
    {{ param.object }} = {{ param.expression }};
    if ({{ param.object }} == NULL) {
        goto done;
    }
    PyTuple_SET_ITEM(arguments, {{ loop.index0 }}, {{ param.object }});
    {{ param.object }} = NULL;
{%- endfor %}
    result = PyObject_CallObject(callable, arguments);
    if (result == NULL) {
        goto done;
    }
{%- call foreign_return::receive(returned, "closure", copy_buffer_storage) %}{% endcall %}
done:
    if (PyErr_Occurred()) {
{%- call foreign_return::fail(returned) %}{% endcall %}
    }
{%- for param in params %}
    Py_XDECREF({{ param.object }});
{%- endfor %}
{%- if wire_payload %}
    Py_XDECREF(return_wire);
{%- endif %}
    Py_XDECREF(result);
    Py_XDECREF(arguments);
    PyGILState_Release(gil);
{%- if let Some(returned) = returned.local() %}
    return {{ returned }};
{%- endif %}
}

static void {{ release }}(void *context) {
    PyGILState_STATE gil = PyGILState_Ensure();
    Py_XDECREF((PyObject *)context);
    PyGILState_Release(gil);
}

static int {{ parser }}(PyObject *value, {{ carrier }} *out) {
{%- if nullable %}
    if (value == Py_None) {
        *out = ({{ carrier }}){0};
        return 1;
    }
{%- endif %}
    if (!PyCallable_Check(value)) {
        PyErr_SetString(PyExc_TypeError, "expected callable");
        return 0;
    }
    Py_INCREF(value);
    *out = ({{ carrier }}){ .call = {{ invoke }}, .context = value, .release = {{ release }} };
    return 1;
}
