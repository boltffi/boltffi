{{ members }}

{{ documentation }}@override
{{ return_type }} {{ name }}({% for parameter in parameters %}{{ parameter }}{% if !loop.last %}, {% endif %}{% endfor %}) {
{{ body }}
}
