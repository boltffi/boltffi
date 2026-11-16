    [StructLayout(LayoutKind.Sequential)]
    internal struct FfiFallible<T> where T : unmanaged
    {
        internal byte outcome;
        internal T success;
        internal FfiBuf error;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FfiFallibleVoid
    {
        internal byte outcome;
        internal FfiBuf error;
    }
