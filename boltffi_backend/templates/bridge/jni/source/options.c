{%- for option in options %}
static {{ option.c_type }} {{ option.from_java }}(JNIEnv *env, {{ option.array }} array) {
    {{ option.c_type }} option = {0};
    if (array != NULL) {
        {{ option.element }} value = 0;
        (*env)->{{ option.get_region }}(env, array, 0, 1, &value);
        option.is_some = true;
        option.value = ({{ option.value_type }})value;
    }
    return option;
}

static {{ option.array }} {{ option.to_java }}(JNIEnv *env, {{ option.c_type }} option) {
    if (!option.is_some) {
        return NULL;
    }
    {{ option.array }} array = (*env)->{{ option.new_array }}(env, 1);
    if (array != NULL) {
        {{ option.element }} value = ({{ option.element }})option.value;
        (*env)->{{ option.set_region }}(env, array, 0, 1, &value);
    }
    return array;
}
{%- endfor %}
