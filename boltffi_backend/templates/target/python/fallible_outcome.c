    if ({{ fallible.outcome }}.outcome != 0) {
        if ({{ fallible.outcome }}.outcome == 1) {
            error = {{ fallible.error.converter() }}({{ fallible.error_value() }});
            if (error != NULL) {
                PyErr_SetObject(PyExc_RuntimeError, error);
            }
        } else {
            PyErr_SetString(PyExc_RuntimeError, "BoltFFI rejected the call arguments");
        }
        goto done;
    }