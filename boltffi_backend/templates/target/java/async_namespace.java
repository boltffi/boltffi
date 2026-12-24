    /** Executor configuration keys for this owner's asynchronous calls. */
    public static final class {{ name }} {
        private {{ name }}() {}
{% for (field, index) in fields %}
        public static final {{ operation }} {{ field }} = new {{ operation }}({{ index }});
{% endfor %}
        public static {{ group }} allOperations() {
            return new {{ group }}(new int[] { {% for (field, index) in fields %}{{ index }}{% if !loop.last %}, {% endif %}{% endfor %} });
        }
    }
