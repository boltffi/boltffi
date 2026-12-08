export type {{ name }} = ({% for parameter in parameters %}{{ parameter.imported.name }}: {{ parameter.imported.public_type }}{% if !loop.last %}, {% endif %}{% endfor %}) => {{ returns.public() }};

const {{ registry }} = new CallbackRegistry<{{ name }}>({{ registry_name }});

export function {{ register }}(callback: {{ name }}): number {
  return {{ registry }}.register(callback);
}

export function {{ unregister }}(handle: number): void {
  {{ registry }}.release(handle);
}

_callbackImports[{{ free_import }}] = (handle: number): void => {
  {{ registry }}.release(handle);
};

_callbackImports[{{ call_import }}] = ({% if returns.written() %}returned: number, {% endif %}handle: number{% for parameter in parameters %}{% for binding in parameter.imported.bindings %}, {{ binding.name }}: {{ binding.carrier_type }}{% endfor %}{% endfor %}): {{ returns.carrier() }} => {
{% let recovers = !returns.recovery().is_empty() %}{% let indent %}{% if recovers %}    {% else %}  {% endif %}{% endlet %}{% if recovers %}  try {
{% endif %}{{ indent }}const callback = {{ registry }}.get(handle);
{% for parameter in parameters %}{% for statement in parameter.imported.setup %}{{ indent }}{{ statement }}
{% endfor %}{% endfor %}{% if returns.binds_result() %}{{ indent }}const result = {{ invocation }};
{% else %}{{ indent }}{{ invocation }};
{% endif %}{% for statement in returns.statements() %}{{ indent }}{{ statement }}
{% endfor %}{% if recovers %}  } catch (error) {
{% for statement in returns.recovery() %}    {{ statement }}
{% endfor %}  }
{% endif %}};
