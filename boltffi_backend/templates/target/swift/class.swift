{{ class.documentation() }}public final class {{ class.name() }} {
    private let __boltffiHandle: UnsafeMutablePointer<UInt64> = {
        let storage = UnsafeMutablePointer<UInt64>.allocate(capacity: 1)
        storage.initialize(to: 0)
        return storage
    }()

    @usableFromInline var handle: {{ class.handle_type() }} {
        get { {{ class.handle_type() }}(boltffi_atomic_u64_load(__boltffiHandle)) }
        set { _ = boltffi_atomic_u64_exchange(__boltffiHandle, UInt64(newValue)) }
    }

    @usableFromInline init(handle: {{ class.handle_type() }}) {
        self.handle = handle
    }

    @usableFromInline func __boltffiTakeHandle() -> {{ class.handle_type() }} {
        {{ class.handle_type() }}(boltffi_atomic_u64_exchange(__boltffiHandle, 0))
    }

    deinit {
        let handle = __boltffiTakeHandle()
        if handle != 0 { {{ class.release() }}(handle) }
        __boltffiHandle.deinitialize(count: 1)
        __boltffiHandle.deallocate()
    }
{%- for constant in constants %}

{{ constant }}
{%- endfor %}
{%- for initializer in class.initializers() %}

{{ initializer.documentation() }}{% if initializer.factory() %}    public static func {{ initializer.name() }}({{ initializer.parameter_list() }}){{ initializer.effect_keywords() }} -> {{ initializer.factory_return() }} {
{% else %}    public init({{ initializer.parameter_list() }}){{ initializer.effect_keywords() }} {
{% endif -%}
{{ initializer.body() }}
    }
{%- endfor %}
{%- for method in class.static_methods() %}

{{ method.documentation() }}    public static func {{ method.name() }}({{ method.parameter_list() }}){{ method.async_keyword() }}{{ method.returns().signature() }} {
{{ method.body() }}
    }
{%- endfor %}
{%- for method in class.instance_methods() %}

{{ method.documentation() }}    public func {{ method.name() }}({{ method.parameter_list() }}){{ method.async_keyword() }}{{ method.returns().signature() }} {
{{ method.body() }}
    }
{%- endfor %}
}
