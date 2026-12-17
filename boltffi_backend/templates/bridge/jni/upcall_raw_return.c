{%- match returns %}
{%- when JvmMethodReturn::Option { .. } %}
    jobject __boltffi_return_array = (*env)->CallStaticObjectMethod(env, {{ class }}, {{ method_id }}, {{ arguments }});
{%- when JvmMethodReturn::Bytes { .. } | JvmMethodReturn::Record { .. } %}
    jbyteArray __boltffi_return_array = (jbyteArray)(*env)->CallStaticObjectMethod(env, {{ class }}, {{ method_id }}, {{ arguments }});
{%- when JvmMethodReturn::CallbackHandle { .. } | JvmMethodReturn::Closure { .. } %}
    jlong __boltffi_return_handle = (*env)->CallStaticLongMethod(env, {{ class }}, {{ method_id }}, {{ arguments }});
{%- when JvmMethodReturn::Value { c_type, jni_type } %}
    {{ c_type }} result = ({{ c_type }})(*env)->CallStatic{{ jni_type.call_method_suffix() }}Method(env, {{ class }}, {{ method_id }}, {{ arguments }});
{%- when JvmMethodReturn::Void { .. } %}
{%- endmatch %}