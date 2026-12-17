use crate::core::{Error, Result};

const SUPPORTED_FRAMEWORKS: &str = "net5.0 or newer, netcoreapp3.0, netcoreapp3.1, netstandard2.0, netstandard2.1, net461 or newer, net45, net451, net452, or net46";

const NETFX45_FRAMEWORKS: &[&str] = &["net45", "net451", "net452", "net46"];

const NETFX46_FRAMEWORKS: &[&str] = &[
    "net461",
    "net462",
    "net47",
    "net471",
    "net472",
    "net48",
    "net481",
    "netstandard2.0",
];

/// Runtime the generated C# has to compile against.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum CSharpProfile {
    /// .NET 9 and newer.
    #[default]
    Modern,
    /// .NET 8. Needs a polyfill for `OverloadResolutionPriorityAttribute`, and like every
    /// older profile passes only blittable, non-generic structs by value.
    Net8,
    /// .NET 5 through .NET 7. Also avoids the big-endian `Guid` overloads added in .NET 8.
    Net5,
    /// .NET Core 3.x and .NET Standard 2.1. Also needs `IsExternalInit` and avoids the
    /// `Unsafe` class, which .NET Standard 2.1 only offers as a package.
    NetStandard21,
    /// .NET Framework 4.6.1 and newer, and .NET Standard 2.0, with the
    /// `System.Memory`, `System.Threading.Tasks.Extensions` and
    /// `Microsoft.Bcl.AsyncInterfaces` packages.
    NetFx46,
    /// .NET Framework 4.5 through 4.6, with `System.ValueTuple`. Async
    /// streams are not available.
    NetFx45,
}

/// Capabilities of the runtime that generated C# may rely on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CSharpFeatures {
    /// `Marshal.PtrToStringUTF8` is available.
    pub marshal_utf8_strings: bool,
    /// `BitConverter.SingleToInt32Bits` and `Int32BitsToSingle` are available.
    pub bit_converter_single_bits: bool,
    /// `DateTime.UnixEpoch` is available.
    pub unix_epoch: bool,
    /// `Guid` converts to and from big-endian bytes through `Span<byte>`.
    pub guid_big_endian: bool,
    /// P/Invoke marshals generic structs, and returns structs with `bool` fields by value.
    /// The .NET Framework rejects both at run time.
    pub flexible_struct_interop: bool,
    /// `System.Runtime.CompilerServices.IsExternalInit` ships with the runtime.
    pub is_external_init: bool,
    /// `System.Runtime.CompilerServices.OverloadResolutionPriorityAttribute` ships with the runtime.
    pub overload_resolution_priority: bool,
    /// `Span<T>`, `MemoryMarshal` and `BinaryPrimitives` are available.
    pub system_memory: bool,
    /// `System.Runtime.CompilerServices.Unsafe` is available.
    pub unsafe_class: bool,
    /// The generic `Marshal.SizeOf<T>`, `PtrToStructure<T>` and `GetDelegateForFunctionPointer<T>` overloads are available.
    pub generic_marshal: bool,
    /// `TaskCreationOptions.RunContinuationsAsynchronously` and `TaskCompletionSource.TrySetCanceled(CancellationToken)` are available.
    pub run_continuations_asynchronously: bool,
    /// `IAsyncEnumerable<T>` is available.
    pub async_streams: bool,
    /// `Array.Empty<T>()` is available.
    pub array_empty: bool,
}

impl CSharpFeatures {
    /// Returns whether generated code has to ship stand-ins for runtime types.
    pub const fn needs_polyfills(self) -> bool {
        !self.is_external_init || !self.overload_resolution_priority
    }

    /// Spells an empty array of the given element type.
    pub fn empty_array(self, element: &str) -> String {
        match self.array_empty {
            true => format!("global::System.Array.Empty<{element}>()"),
            false => format!("BoltFFIEmptyArray<{element}>.Value"),
        }
    }

    /// Spells the in-memory byte size of an unmanaged element type.
    pub fn element_size(self, element: &str) -> String {
        match self.unsafe_class {
            true => format!("global::System.Runtime.CompilerServices.Unsafe.SizeOf<{element}>()"),
            false => format!("WireReader.SizeOf<{element}>()"),
        }
    }

    /// Spells the struct that carries an optional value across the C ABI.
    pub fn option_type(self, value: &str) -> String {
        self.carrier_type("FfiOption", value)
    }

    /// Spells the struct that carries a fallible value across the C ABI.
    pub fn fallible_type(self, success: &str) -> String {
        self.carrier_type("FfiFallible", success)
    }

    /// The .NET Framework refuses to marshal generic structs, so each carried
    /// type gets its own struct there. Generated type names never contain an
    /// underscore followed by a type, which keeps these names free.
    fn carrier_type(self, carrier: &str, value: &str) -> String {
        match self.flexible_struct_interop {
            true => format!("{carrier}<{value}>"),
            false => format!(
                "{carrier}_{}",
                value.replace(|character: char| !character.is_alphanumeric(), "_")
            ),
        }
    }

    /// Spells the marshalled byte size of a struct type.
    pub fn marshal_size_of(self, ty: &str) -> String {
        match self.generic_marshal {
            true => format!("global::System.Runtime.InteropServices.Marshal.SizeOf<{ty}>()"),
            false => format!("global::System.Runtime.InteropServices.Marshal.SizeOf(typeof({ty}))"),
        }
    }

    /// Spells reading a struct from native memory.
    pub fn ptr_to_structure(self, ty: &str, pointer: &str) -> String {
        match self.generic_marshal {
            true => format!(
                "global::System.Runtime.InteropServices.Marshal.PtrToStructure<{ty}>({pointer})"
            ),
            false => format!(
                "({ty})global::System.Runtime.InteropServices.Marshal.PtrToStructure({pointer}, typeof({ty}))"
            ),
        }
    }

    /// Spells wrapping a native function pointer in a delegate.
    pub fn delegate_for_pointer(self, delegate: &str, pointer: &str) -> String {
        match self.generic_marshal {
            true => format!(
                "global::System.Runtime.InteropServices.Marshal.GetDelegateForFunctionPointer<{delegate}>({pointer})"
            ),
            false => format!(
                "({delegate})global::System.Runtime.InteropServices.Marshal.GetDelegateForFunctionPointer({pointer}, typeof({delegate}))"
            ),
        }
    }

    /// Spells the type of a completion source whose continuations never run inline.
    pub fn completion_source_type(self, result: &str) -> String {
        match self.run_continuations_asynchronously {
            true => format!("global::System.Threading.Tasks.TaskCompletionSource<{result}>"),
            false => format!("BoltFFICompletionSource<{result}>"),
        }
    }

    /// Spells constructing a completion source whose continuations never run inline.
    pub fn completion_source(self, result: &str) -> String {
        match self.run_continuations_asynchronously {
            true => format!(
                "new global::System.Threading.Tasks.TaskCompletionSource<{result}>(global::System.Threading.Tasks.TaskCreationOptions.RunContinuationsAsynchronously)"
            ),
            false => format!("new BoltFFICompletionSource<{result}>()"),
        }
    }
}

impl CSharpProfile {
    /// Selects the profile for a target framework moniker.
    pub fn from_target_framework(framework: &str) -> Result<Self> {
        let unsupported = || Error::CSharpTargetFramework {
            framework: framework.to_owned(),
            supported: SUPPORTED_FRAMEWORKS,
        };
        let moniker = framework.trim().to_ascii_lowercase();
        if NETFX46_FRAMEWORKS.contains(&moniker.as_str()) {
            return Ok(Self::NetFx46);
        }
        if NETFX45_FRAMEWORKS.contains(&moniker.as_str()) {
            return Ok(Self::NetFx45);
        }
        if matches!(
            moniker.as_str(),
            "netcoreapp3.0" | "netcoreapp3.1" | "netstandard2.1"
        ) {
            return Ok(Self::NetStandard21);
        }
        let (base, platform) = match moniker.split_once('-') {
            Some((base, platform)) => (base, Some(platform)),
            None => (moniker.as_str(), None),
        };
        if let Some(platform) = platform
            && !is_valid_os_platform_suffix(platform)
        {
            return Err(unsupported());
        }
        let version = base.strip_prefix("net").ok_or_else(unsupported)?;
        let (major_str, minor_str) = version.split_once('.').ok_or_else(unsupported)?;
        if minor_str != "0"
            || major_str.is_empty()
            || major_str.starts_with('0')
            || !major_str.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(unsupported());
        }
        let major = major_str.parse::<u32>().map_err(|_| unsupported())?;
        match major {
            9.. => Ok(Self::Modern),
            8 => Ok(Self::Net8),
            5..=7 => Ok(Self::Net5),
            _ => Err(unsupported()),
        }
    }

    /// Returns the more restrictive of two profiles, the one whose generated
    /// code also compiles for the other.
    pub const fn min(self, other: Self) -> Self {
        match self.rank() <= other.rank() {
            true => self,
            false => other,
        }
    }

    const fn rank(self) -> u8 {
        match self {
            Self::NetFx45 => 0,
            Self::NetFx46 => 1,
            Self::NetStandard21 => 2,
            Self::Net5 => 3,
            Self::Net8 => 4,
            Self::Modern => 5,
        }
    }

    /// Returns the capabilities generated code may rely on under this profile.
    pub const fn features(self) -> CSharpFeatures {
        match self {
            Self::Modern => CSharpFeatures {
                marshal_utf8_strings: true,
                bit_converter_single_bits: true,
                unix_epoch: true,
                guid_big_endian: true,
                flexible_struct_interop: true,
                is_external_init: true,
                overload_resolution_priority: true,
                system_memory: true,
                unsafe_class: true,
                generic_marshal: true,
                run_continuations_asynchronously: true,
                async_streams: true,
                array_empty: true,
            },
            Self::Net8 => CSharpFeatures {
                marshal_utf8_strings: true,
                bit_converter_single_bits: true,
                unix_epoch: true,
                guid_big_endian: true,
                flexible_struct_interop: false,
                is_external_init: true,
                overload_resolution_priority: false,
                system_memory: true,
                unsafe_class: true,
                generic_marshal: true,
                run_continuations_asynchronously: true,
                async_streams: true,
                array_empty: true,
            },
            Self::Net5 => CSharpFeatures {
                marshal_utf8_strings: true,
                bit_converter_single_bits: true,
                unix_epoch: true,
                guid_big_endian: false,
                flexible_struct_interop: false,
                is_external_init: true,
                overload_resolution_priority: false,
                system_memory: true,
                unsafe_class: true,
                generic_marshal: true,
                run_continuations_asynchronously: true,
                async_streams: true,
                array_empty: true,
            },
            Self::NetStandard21 => CSharpFeatures {
                marshal_utf8_strings: true,
                bit_converter_single_bits: true,
                unix_epoch: true,
                guid_big_endian: false,
                flexible_struct_interop: false,
                is_external_init: false,
                overload_resolution_priority: false,
                system_memory: true,
                unsafe_class: false,
                generic_marshal: true,
                run_continuations_asynchronously: true,
                async_streams: true,
                array_empty: true,
            },
            Self::NetFx46 => CSharpFeatures {
                marshal_utf8_strings: false,
                bit_converter_single_bits: false,
                unix_epoch: false,
                guid_big_endian: false,
                flexible_struct_interop: false,
                is_external_init: false,
                overload_resolution_priority: false,
                system_memory: true,
                unsafe_class: false,
                generic_marshal: true,
                run_continuations_asynchronously: true,
                async_streams: true,
                array_empty: true,
            },
            Self::NetFx45 => CSharpFeatures {
                marshal_utf8_strings: false,
                bit_converter_single_bits: false,
                unix_epoch: false,
                guid_big_endian: false,
                flexible_struct_interop: false,
                is_external_init: false,
                overload_resolution_priority: false,
                system_memory: false,
                unsafe_class: false,
                generic_marshal: false,
                run_continuations_asynchronously: false,
                async_streams: false,
                array_empty: false,
            },
        }
    }
}

fn is_valid_os_platform_suffix(platform: &str) -> bool {
    let mut chars = platform.bytes();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && !platform.ends_with('.')
        && !platform.contains("..")
        && chars.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.')
}

#[cfg(test)]
mod tests {
    use super::CSharpProfile;

    #[test]
    fn modern_and_intermediate_dotnet_frameworks_select_matching_profiles() {
        for (framework, expected) in [
            ("net9.0", CSharpProfile::Modern),
            ("net10.0", CSharpProfile::Modern),
            ("net11.0", CSharpProfile::Modern),
            ("net9.0-windows", CSharpProfile::Modern),
            ("net8.0", CSharpProfile::Net8),
            ("net8.0-windows", CSharpProfile::Net8),
            ("net8.0-windows10.0.19041", CSharpProfile::Net8),
            ("NET8.0", CSharpProfile::Net8),
            ("net5.0", CSharpProfile::Net5),
            ("net6.0", CSharpProfile::Net5),
            ("net7.0", CSharpProfile::Net5),
            ("netcoreapp3.0", CSharpProfile::NetStandard21),
            ("netcoreapp3.1", CSharpProfile::NetStandard21),
            ("netstandard2.1", CSharpProfile::NetStandard21),
        ] {
            assert_eq!(
                CSharpProfile::from_target_framework(framework),
                Ok(expected),
                "{framework}"
            );
        }
    }

    #[test]
    fn framework_4_6_1_and_newer_select_the_netfx46_profile() {
        for framework in [
            "net461",
            "net462",
            "net47",
            "net471",
            "net472",
            "net48",
            "net481",
            "netstandard2.0",
            " net48 ",
        ] {
            assert_eq!(
                CSharpProfile::from_target_framework(framework),
                Ok(CSharpProfile::NetFx46),
                "{framework}"
            );
        }
    }

    #[test]
    fn framework_4_5_selects_the_netfx45_profile() {
        for framework in ["net45", "net451", "net452", "net46", "NET45"] {
            assert_eq!(
                CSharpProfile::from_target_framework(framework),
                Ok(CSharpProfile::NetFx45),
                "{framework}"
            );
        }
    }

    #[test]
    fn min_picks_the_more_restrictive_profile() {
        use CSharpProfile::{Modern, Net5, Net8, NetFx45, NetFx46, NetStandard21};
        for (left, right, expected) in [
            (Modern, Net8, Net8),
            (Net8, Net5, Net5),
            (Net5, NetStandard21, NetStandard21),
            (NetStandard21, NetFx46, NetFx46),
            (Modern, NetFx46, NetFx46),
            (NetFx46, Modern, NetFx46),
            (NetFx46, NetFx45, NetFx45),
            (Modern, NetFx45, NetFx45),
            (Modern, Modern, Modern),
        ] {
            assert_eq!(left.min(right), expected, "{left:?} {right:?}");
        }
    }

    #[test]
    fn older_and_unknown_frameworks_are_rejected() {
        for framework in [
            "",
            "net",
            "net453",
            "net40",
            "net35",
            "net4.8",
            "net4",
            "netcoreapp2.1",
            "netcoreapp3",
            "netstandard1.6",
            "net8",
            "net8.1",
            "net10.1",
            "net+8.0",
            "net08.0",
            "net8.+0",
            "net8.00",
            "net8.0-",
            "net8.0-windows.",
            "net8.0-win;net48",
            "net48-windows",
            "netstandard2.0-windows",
            "net8.x",
            "uap10.0",
            "monoandroid13.0",
            "net8.0;net48",
        ] {
            let error = CSharpProfile::from_target_framework(framework).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("targets.csharp.target_framework"),
                "{framework}"
            );
        }
    }

    #[test]
    fn netfx45_lacks_the_apis_added_after_4_5() {
        let features = CSharpProfile::NetFx45.features();
        assert!(!features.system_memory);
        assert!(!features.generic_marshal);
        assert!(!features.run_continuations_asynchronously);
        assert!(!features.async_streams);
        assert!(!features.array_empty);
        let netfx46 = CSharpProfile::NetFx46.features();
        assert!(netfx46.system_memory && netfx46.generic_marshal && netfx46.array_empty);
        assert!(netfx46.run_continuations_asynchronously && netfx46.async_streams);
    }

    #[test]
    fn features_spell_apis_that_exist_on_the_profile() {
        let modern = CSharpProfile::Modern.features();
        let legacy = CSharpProfile::NetFx45.features();
        assert_eq!(
            modern.empty_array("byte"),
            "global::System.Array.Empty<byte>()"
        );
        assert_eq!(legacy.empty_array("byte"), "BoltFFIEmptyArray<byte>.Value");
        assert!(modern.element_size("int").contains("Unsafe.SizeOf<int>()"));
        assert_eq!(legacy.element_size("int"), "WireReader.SizeOf<int>()");
        assert_eq!(modern.option_type("int"), "FfiOption<int>");
        assert_eq!(legacy.option_type("int"), "FfiOption_int");
        assert_eq!(modern.fallible_type("Point"), "FfiFallible<Point>");
        assert_eq!(
            legacy.fallible_type("FfiOption_int"),
            "FfiFallible_FfiOption_int"
        );
        assert!(modern.marshal_size_of("Point").contains("SizeOf<Point>()"));
        assert!(
            legacy
                .marshal_size_of("Point")
                .contains("SizeOf(typeof(Point))")
        );
        assert!(
            modern
                .delegate_for_pointer("Fn", "pointer")
                .contains("GetDelegateForFunctionPointer<Fn>(pointer)")
        );
        assert_eq!(
            legacy.delegate_for_pointer("Fn", "pointer"),
            "(Fn)global::System.Runtime.InteropServices.Marshal.GetDelegateForFunctionPointer(pointer, typeof(Fn))"
        );
        assert!(
            modern
                .completion_source("int")
                .contains("RunContinuationsAsynchronously")
        );
        assert_eq!(
            legacy.completion_source("int"),
            "new BoltFFICompletionSource<int>()"
        );
    }

    #[test]
    fn only_the_modern_profile_has_modern_apis() {
        let modern = CSharpProfile::Modern.features();
        let net8 = CSharpProfile::Net8.features();
        let net5 = CSharpProfile::Net5.features();
        let netstandard21 = CSharpProfile::NetStandard21.features();
        let legacy = CSharpProfile::NetFx46.features();

        assert!(modern.overload_resolution_priority && !modern.needs_polyfills());
        assert!(!net8.overload_resolution_priority && net8.needs_polyfills());
        assert!(
            net8.guid_big_endian
                && net8.is_external_init
                && !net8.flexible_struct_interop
                && net8.unsafe_class
        );
        assert!(
            !net5.guid_big_endian
                && net5.is_external_init
                && !net5.flexible_struct_interop
                && net5.unsafe_class
        );
        assert!(
            netstandard21.marshal_utf8_strings
                && netstandard21.bit_converter_single_bits
                && netstandard21.unix_epoch
                && !netstandard21.is_external_init
                && !netstandard21.flexible_struct_interop
                && !netstandard21.unsafe_class
                && !netstandard21.guid_big_endian
        );
        assert!(modern.marshal_utf8_strings && modern.bit_converter_single_bits);
        assert!(modern.is_external_init && !legacy.is_external_init);
        assert!(!legacy.overload_resolution_priority);
        assert!(!legacy.marshal_utf8_strings && !legacy.bit_converter_single_bits);
        assert!(modern.unix_epoch && modern.guid_big_endian && modern.flexible_struct_interop);
        assert!(!legacy.unix_epoch && !legacy.guid_big_endian && !legacy.flexible_struct_interop);
    }
}
