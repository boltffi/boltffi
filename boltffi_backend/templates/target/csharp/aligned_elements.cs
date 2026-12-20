    // 32-bit runtimes align managed memory to 4 bytes, but Rust requires 8 for 64-bit
    // values. Misaligned elements are lent through an aligned copy.
    internal readonly unsafe struct FfiAlignedElements : global::System.IDisposable
    {
        private readonly long* source;
        private readonly long* copy;
        private readonly nint words;
        private readonly bool writable;

        internal FfiAlignedElements(nint source, nint byteCount, bool writable)
        {
            this.source = (long*)source;
            this.writable = writable;
            words = byteCount / sizeof(long);
            copy = null;
            if (((long)source & 7) == 0) return;
            copy = (long*)Marshal.AllocHGlobal(byteCount);
            for (nint index = 0; index < words; index++) copy[index] = this.source[index];
        }

        internal nint Pointer => (nint)(copy == null ? source : copy);

        public void Dispose()
        {
            if (copy == null) return;
            if (writable)
                for (nint index = 0; index < words; index++) source[index] = copy[index];
            Marshal.FreeHGlobal((nint)copy);
        }
    }
