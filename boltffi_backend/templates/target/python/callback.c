static void {{ free }}(uint64_t handle) {
    PyGILState_STATE gil = PyGILState_Ensure();
    Py_XDECREF((PyObject *)(uintptr_t)handle);
    PyGILState_Release(gil);
}

static uint64_t {{ clone }}(uint64_t handle) {
    PyGILState_STATE gil = PyGILState_Ensure();
    PyObject *value = (PyObject *)(uintptr_t)handle;
    Py_XINCREF(value);
    PyGILState_Release(gil);
    return handle;
}

{%- import "target/python/foreign_return.c" as foreign_return %}
{%- for method in methods %}
static {{ method.c_return }} {{ method.function }}(uint64_t handle{% for param in method.params %}{% for declaration in param.declarations %}, {{ declaration }}{% endfor %}{% endfor %}{% if let Some(completion) = method.completion %}, {{ completion.declaration }}, {{ completion.data_declaration }}{% endif %}) {
    PyObject *callback = NULL;
    PyObject *arguments = NULL;
    PyObject *result = NULL;
{%- if method.wire_payload %}
    PyObject *return_wire = NULL;
    const uint8_t *return_ptr = NULL;
    uintptr_t return_len = 0;
{%- endif %}
{%- call foreign_return::locals(method.returned) %}{% endcall %}
{%- if method.completion.is_some() %}
    FfiStatus completion_status = FFI_STATUS_OK;
{%- endif %}
    PyGILState_STATE gil = PyGILState_Ensure();
    PyObject *receiver = (PyObject *)(uintptr_t)handle;
    callback = PyObject_GetAttrString(receiver, "{{ method.python_name }}");
    if (callback == NULL) {
        goto done;
    }
    arguments = PyTuple_New({{ method.params.len() }});
    if (arguments == NULL) {
        goto done;
    }
{%- for param in method.params %}
    PyObject *{{ param.object }} = {{ param.expression }};
    if ({{ param.object }} == NULL) {
        goto done;
    }
{%- if param.class_release.is_some() %}
    {{ param.name }} = 0;
{%- endif %}
    PyTuple_SET_ITEM(arguments, {{ loop.index0 }}, {{ param.object }});
{%- endfor %}
    result = PyObject_CallObject(callback, arguments);
    if (result == NULL) {
        goto done;
    }
    if (PyObject_HasAttrString(result, "__await__")) {
        PyErr_SetString(PyExc_TypeError, "{{ method.python_name }}() returned an awaitable, Python callback methods must return the value directly");
        goto done;
    }
{%- call foreign_return::receive(method.returned, method.subject(), copy_buffer_storage) %}{% endcall %}
done:
    if (PyErr_Occurred()) {
{%- if method.completion.is_some() && method.returned.fallible.is_none() %}
        completion_status = FFI_STATUS_INTERNAL_ERROR;
{%- endif %}
{%- call foreign_return::fail(method.returned) %}{% endcall %}
    }
{%- for param in method.params %}
{%- if let Some(release) = param.class_release %}
    if ({{ param.name }} != 0) {{ release }}({{ param.name }});
{%- endif %}
{%- endfor %}
{%- if method.wire_payload %}
    Py_XDECREF(return_wire);
{%- endif %}
    Py_XDECREF(result);
    Py_XDECREF(arguments);
    Py_XDECREF(callback);
    PyGILState_Release(gil);
{%- if let Some(completion) = method.completion %}
    {{ completion.callback }}({{ completion.data }}, completion_status{% if let Some(returned) = method.returned.local() %}, {{ returned }}{% endif %});
{%- elif let Some(returned) = method.returned.local() %}
    return {{ returned }};
{%- endif %}
}

{%- endfor %}
static {{ vtable_type }} {{ vtable }} = {
{%- for slot in slots %}
    .{{ slot.name }} = {{ slot.function }},
{%- endfor %}
};

static int {{ register }}(void) {
    if ({{ register_storage }} == NULL) {
        PyErr_SetString(PyExc_ImportError, "native library is not initialized");
        return 0;
    }
    {{ register_storage }}(&{{ vtable }});
    return 1;
}

static int {{ parser }}(PyObject *value, BoltFFICallbackHandle *out) {
    if (value == Py_None) {
        PyErr_SetString(PyExc_TypeError, "callback cannot be None");
        return 0;
    }
    Py_INCREF(value);
    *out = {{ create_handle_storage }}((uint64_t)(uintptr_t)value);
    if (out->vtable == NULL) {
        Py_DECREF(value);
        PyErr_SetString(PyExc_RuntimeError, "failed to create callback handle");
        return 0;
    }
    return 1;
}

static int {{ optional_parser }}(PyObject *value, BoltFFICallbackHandle *out) {
    if (value == Py_None) {
        out->handle = 0;
        out->vtable = NULL;
        return 1;
    }
    return {{ parser }}(value, out);
}
