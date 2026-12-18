        [DllImport(LibName, EntryPoint = {{ asynchronous.poll_entry }}, CallingConvention = global::System.Runtime.InteropServices.CallingConvention.Cdecl)]
        internal static extern void {{ asynchronous.poll_name }}(nint future, ulong callbackData, BoltFFIAsync.RustFutureContinuationCallback callback);

        [DllImport(LibName, EntryPoint = {{ asynchronous.complete_entry }}, CallingConvention = global::System.Runtime.InteropServices.CallingConvention.Cdecl)]
{% if asynchronous.complete_return_marshal_i1 %}        [return: MarshalAs(UnmanagedType.I1)]
{% endif %}        internal static extern {{ asynchronous.complete_return_type }} {{ asynchronous.complete_name }}(nint future, out FfiStatus status{% for parameter in asynchronous.complete_parameters %}, {{ parameter }}{% endfor %});

        [DllImport(LibName, EntryPoint = {{ asynchronous.cancel_entry }}, CallingConvention = global::System.Runtime.InteropServices.CallingConvention.Cdecl)]
        internal static extern void {{ asynchronous.cancel_name }}(nint future);

        [DllImport(LibName, EntryPoint = {{ asynchronous.free_entry }}, CallingConvention = global::System.Runtime.InteropServices.CallingConvention.Cdecl)]
        internal static extern void {{ asynchronous.free_name }}(nint future);
