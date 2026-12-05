const {{ factory }} = ({% match owner %}{% when Some with (_) %}ownerHandle: number{% when None %}{% endmatch %}): StreamSession<{{ item.ty }}> => {
  const handle = (_exports.{{ subscribe }} as Function)({% match owner %}{% when Some with (_) %}ownerHandle{% when None %}{% endmatch %}) as number;
  return new StreamSession<{{ item.ty }}>(
    handle,
    (subscription, maxCount) => {
{% if item.size > 0 %}      const allocation = _module.allocStreamBuffer(maxCount, {{ item.size }});
      const slots = _module.lendSpan(allocation.ptr, maxCount);
      try {
        const count = (_exports.{{ pop_batch }} as Function)(subscription, slots) as number;
        if (count === 0) {
          return [];
        }
{% match item.bulk %}{% when Some with (bulk) %}        return Array.from(_module.{{ bulk }}(allocation.ptr, count));
{% when None %}        const reader = _module.readerFromMemory(allocation.ptr, count * {{ item.size }});
{% match item.direct_decode %}{% when Some with (decode) %}        return Array.from({ length: count }, () => {{ decode }});
{% when None %}        return [];
{% endmatch %}{% endmatch %}      } finally {
        _module.releaseLent(slots);
        _module.freeAlloc(allocation);
      }
{% else %}      const returned = _module.reserveReturn({{ returned_buffer_size }});
      try {
        (_exports.{{ pop_batch }} as Function)(returned, subscription, maxCount);
{% match item.encoded_array %}{% when Some with (array) %}        return _module.takeBatch(returned, (reader) => Array.from(reader.{{ array }}()));
{% when None %}{% match item.encoded_decode %}{% when Some with (decode) %}        return _module.takeBatch(returned, (reader) => reader.readArray(() => {{ decode }}));
{% when None %}        return [];
{% endmatch %}{% endmatch %}      } finally {
        _module.releaseReturn(returned);
      }
{% endif %}    },
    (subscription) => {
      (_exports.{{ poll }} as Function)(subscription);
    },
    _module.streamManager,
    (subscription) => {
      (_exports.{{ unsubscribe }} as Function)(subscription);
    },
    (subscription) => {
      (_exports.{{ free }} as Function)(subscription);
    },
  );
};

{% match owner %}{% when Some with (owner) %}export interface {{ owner }} {
{% if asynchronous %}  {{ name }}(): AsyncIterable<{{ item.ty }}>;
{% else if batch %}  {{ name }}(): StreamSession<{{ item.ty }}>;
{% else if callback %}  {{ name }}(callback: (item: {{ item.ty }}) => void): StreamCancellable<{{ item.ty }}>;
{% endif %}}

{{ owner }}.prototype.{{ name }} = function (this: {{ owner }}{% if callback %}, callback: (item: {{ item.ty }}) => void{% endif %}) {
  const stream = {{ factory }}({{ owner }}._toHandle(this));
{% if callback %}  return stream.consume(callback);
{% else %}  return stream;
{% endif %}};
{% when None %}{% if asynchronous %}export function {{ name }}(): AsyncIterable<{{ item.ty }}> {
  return {{ factory }}();
}
{% else if batch %}export function {{ name }}(): StreamSession<{{ item.ty }}> {
  return {{ factory }}();
}
{% else if callback %}export function {{ name }}(callback: (item: {{ item.ty }}) => void): StreamCancellable<{{ item.ty }}> {
  return {{ factory }}().consume(callback);
}
{% endif %}{% endmatch %}
