{% for carrier in carriers %}    [StructLayout(LayoutKind.Sequential)]
    internal struct {{ carrier.name }}{{ carrier.constraint }}
    {
        internal byte outcome;
        internal {{ carrier.value }} success;
        internal FfiBuf error;
    }

{% endfor %}    [StructLayout(LayoutKind.Sequential)]
    internal struct FfiFallibleVoid
    {
        internal byte outcome;
        internal FfiBuf error;
    }
