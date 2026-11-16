    [StructLayout(LayoutKind.Sequential)]
    internal struct FfiOption<T> where T : unmanaged
    {
        internal byte isSome;
        internal T value;

        public static implicit operator FfiOption<T>(T? optional) =>
            optional.HasValue ? new FfiOption<T> { isSome = 1, value = optional.Value } : default;

        public static implicit operator T?(FfiOption<T> option) =>
            option.isSome != 0 ? option.value : null;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FfiOptionBool
    {
        internal byte isSome;
        internal byte value;

        public static implicit operator FfiOptionBool(bool? optional) =>
            optional.HasValue ? new FfiOptionBool { isSome = 1, value = (byte)(optional.Value ? 1 : 0) } : default;

        public static implicit operator bool?(FfiOptionBool option) =>
            option.isSome != 0 ? option.value != 0 : null;
    }
