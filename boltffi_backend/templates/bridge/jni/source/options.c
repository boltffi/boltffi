{%- for option in contract.options() %}
static {{ option.c_type() }} {{ option.from_java() }}(JNIEnv *env, {{ option.jni_type() }} array) {
    {{ option.c_type() }} option = {0};
    if (array != NULL) {
        {{ option.element().as_type_fragment() }} value = 0;
        (*env)->{{ option.element().array_region_getter() }}(env, array, 0, 1, &value);
        option.is_some = true;
        option.value = ({{ option.value_type() }})value;
    }
    return option;
}

static {{ option.jni_type() }} {{ option.to_java() }}(JNIEnv *env, {{ option.c_type() }} option) {
    if (!option.is_some) {
        return NULL;
    }
    {{ option.jni_type() }} array = (*env)->{{ option.element().new_array() }}(env, 1);
    if (array != NULL) {
        {{ option.element().as_type_fragment() }} value = ({{ option.element().as_type_fragment() }})option.value;
        (*env)->{{ option.element().set_array_region() }}(env, array, 0, 1, &value);
    }
    return array;
}
{%- endfor %}
