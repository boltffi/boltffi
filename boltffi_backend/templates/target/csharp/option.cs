{% for carrier in carriers %}    [StructLayout(LayoutKind.Sequential)]
    internal struct {{ carrier.name }}{{ carrier.constraint }}
    {
        internal byte isSome;
        internal {{ carrier.value }} value;

        public static implicit operator {{ carrier.name }}({{ carrier.value }}? optional) =>
            optional.HasValue ? new {{ carrier.name }} { isSome = 1, value = optional.Value } : default;

        public static implicit operator {{ carrier.value }}?({{ carrier.name }} option) =>
            option.isSome != 0 ? option.value : null;
    }

{% endfor %}    [StructLayout(LayoutKind.Sequential)]
    internal struct FfiOptionBool
    {
        internal byte isSome;
        internal byte value;

        public static implicit operator FfiOptionBool(bool? optional) =>
            optional.HasValue ? new FfiOptionBool { isSome = 1, value = (byte)(optional.Value ? 1 : 0) } : default;

        public static implicit operator bool?(FfiOptionBool option) =>
            option.isSome != 0 ? option.value != 0 : null;
    }
