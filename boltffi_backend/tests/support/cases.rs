#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Swift,
    Kotlin,
    Jni,
}

#[derive(Clone, Copy, Debug)]
pub struct Case {
    pub fixtures: &'static [&'static str],
    targets: &'static [Target],
    pub(super) base: Option<&'static str>,
    name: Option<&'static str>,
}

impl Case {
    const fn new(fixtures: &'static [&'static str], targets: &'static [Target]) -> Self {
        Self {
            fixtures,
            targets,
            base: Some(BASELINE),
            name: None,
        }
    }

    const fn baseline(fixtures: &'static [&'static str], targets: &'static [Target]) -> Self {
        Self {
            base: None,
            ..Self::new(fixtures, targets)
        }
    }

    const fn named(self, name: &'static str) -> Self {
        Self {
            name: Some(name),
            ..self
        }
    }

    const fn after(self, base: &'static str) -> Self {
        Self {
            base: Some(base),
            ..self
        }
    }

    pub fn name(&self) -> &'static str {
        self.name.unwrap_or_else(|| {
            self.fixtures
                .last()
                .and_then(|fixture| fixture.rsplit('/').next())
                .expect("a case renders at least one fixture")
        })
    }

    pub fn is_rendered_by(&self, target: Target) -> bool {
        self.targets.contains(&target)
    }
}

pub const BASELINE: &str = "single_function";
const CALLBACKS: &str = "foreign_callback_parameter";
const CLOSURES: &str = "closure_parameter";

const S: &[Target] = &[Target::Swift];
const K: &[Target] = &[Target::Kotlin];
const J: &[Target] = &[Target::Jni];
const SK: &[Target] = &[Target::Swift, Target::Kotlin];
const SJ: &[Target] = &[Target::Swift, Target::Jni];
const KJ: &[Target] = &[Target::Kotlin, Target::Jni];
const SKJ: &[Target] = &[Target::Swift, Target::Kotlin, Target::Jni];

pub const CASES: &[Case] = &[
    Case::baseline(&["exports/single_function"], SKJ),
    Case::new(&["exports/primitive_functions"], KJ),
    Case::new(&["exports/unsigned_functions"], K),
    Case::new(
        &[
            "exports/unsigned_functions",
            "exports/long_parameter_class_methods",
        ],
        S,
    )
    .named("long_parameter_lists"),
    Case::new(&["exports/string_functions"], SKJ),
    Case::new(
        &[
            "records/person",
            "enums/shape",
            "enums/message",
            "exports/encoded_functions",
        ],
        SKJ,
    ),
    Case::new(
        &[
            "enums/role",
            "records/encoded_user",
            "exports/encoded_record_functions",
        ],
        SK,
    ),
    Case::new(&["exports/nullable_primitive_functions"], SK),
    Case::new(&["exports/builtin_functions"], SK),
    Case::new(&["exports/map_functions"], SK),
    Case::new(&["exports/result_values"], SK),
    Case::new(&["exports/tuple_functions"], K),
    Case::new(&["exports/async_complete_return_shapes"], KJ),
    Case::new(
        &["records/person", "exports/async_complete_return_shapes"],
        S,
    )
    .named("async_returns_beside_record"),
    Case::new(&["exports/async_class_methods"], SKJ),
    Case::new(&["exports/async_initializer"], K),
    Case::new(&["exports/async_handles_and_callbacks"], J),
    Case::new(&["stream/protocol_functions"], SKJ).named("stream_protocols"),
    Case::new(&["exports/fallible_returns"], SKJ),
    Case::new(&["exports/fallible_unit_vectors"], S),
    Case::new(&["exports/direct_records_and_c_style_enums"], SKJ),
    Case::new(&["associated/direct_record_and_enum_callables"], SK),
    Case::new(&["exports/documented_class_and_data_enum"], K),
    Case::new(&["associated/mutable_record_receiver"], KJ),
    Case::new(&["associated/scoped_optional_enum_initializer"], S),
    Case::new(&["exports/kotlin_class_handles"], SK),
    Case::new(&["exports/class_handles_and_methods"], J),
    Case::new(&["exports/acronym_class"], SKJ),
    Case::new(&["constant/literals_and_accessors"], SK),
    Case::new(&["constant/data_enum"], K).named("data_enum_constants"),
    Case::new(&["constant/accessor_constants"], J),
    Case::new(&["direct_vector/primitive_vector_parameter"], SKJ),
    Case::new(&["direct_vector/mutable_primitive_slice_parameter"], SKJ),
    Case::new(&["direct_vector/primitive_vector_return"], SK),
    Case::new(&["direct_vector/unsigned_primitive_vector_parameter"], K),
    Case::new(&["direct_vector/record_vector_parameter"], SKJ),
    Case::new(&["direct_vector/record_vector_return"], SK),
    Case::new(&["direct_vector/callback_vector_parameter"], J),
    Case::new(&["exports/custom_type_functions"], SKJ),
    Case::new(&["records/custom_type_default"], SK),
    Case::new(&["exports/custom_string_type_functions"], SK),
    Case::new(&["exports/parameter_defaults"], SK),
    Case::new(&["exports/closure_parameter"], SKJ),
    Case::new(&["exports/multi_argument_closure_parameter"], KJ).after(CLOSURES),
    Case::new(&["exports/encoded_closure_parameter"], KJ).after(CLOSURES),
    Case::new(&["exports/direct_vector_closure_parameter"], SKJ).after(CLOSURES),
    Case::new(&["exports/closure_result_return"], KJ).after(CLOSURES),
    Case::new(&["exports/closure_direct_record_return"], KJ).after(CLOSURES),
    Case::new(&["exports/closure_callback_handle_return"], SKJ).after(CALLBACKS),
    Case::new(&["exports/encoded_closure_return_shapes"], SJ).after(CLOSURES),
    Case::new(&["exports/returned_closure_function"], S),
    Case::new(&["exports/c_style_enum_closure_return"], J).after(CLOSURES),
    Case::new(&["exports/closure_class_handle_return"], J).after(CLOSURES),
    Case::new(&["exports/nested_closure_parameter"], J).after(CLOSURES),
    Case::new(&["exports/nested_callback_owned_closure_parameter"], J).after(CLOSURES),
    Case::new(&["enums/error_message"], K),
    Case::new(&["enums/error_payload_shadow"], K),
    Case::new(&["enums/primitive_shadow"], K),
    Case::new(&["records/collection_sizes"], K),
    Case::new(&["records/padded_direct_record"], K),
    Case::new(&["records/array_fields"], K),
    Case::new(&["records/empty_record_methods"], K),
    Case::new(&["records/async_record_methods"], K),
    Case::new(&["associated/record_callables"], J),
    Case::new(&["associated/async_record_method"], J),
    Case::new(&["associated/enum_callables"], J),
    Case::new(&["associated/async_enum_method"], J),
    Case::new(&["callback/foreign_callback_parameter"], SKJ),
    Case::new(&["callback/constructor_callback_parameter"], J).after(CALLBACKS),
    Case::new(&["callback/callback_enum_parameter"], SK).after(CALLBACKS),
    Case::new(&["callback/callback_record_parameter"], SKJ).after(CALLBACKS),
    Case::new(&["callback/callback_record_return"], SJ).after(CALLBACKS),
    Case::new(&["callback/callback_byte_slice_parameter"], SKJ).after(CALLBACKS),
    Case::new(&["callback/callback_encoded_return"], SKJ).after(CALLBACKS),
    Case::new(&["callback/callback_encoded_status_result"], SK).after(CALLBACKS),
    Case::new(&["callback/callback_status_result"], SKJ).after(CALLBACKS),
    Case::new(&["callback/callback_optional_scalar_return"], SK).after(CALLBACKS),
    Case::new(&["callback/callback_optional_scalar_parameter"], S).after(CALLBACKS),
    Case::new(&["callback/callback_direct_vector_parameter"], SK).after(CALLBACKS),
    Case::new(&["callback/callback_handle_direct_vector_parameter"], S).after(CALLBACKS),
    Case::new(&["callback/callback_handle_direct_vector_return"], S).after(CALLBACKS),
    Case::new(&["callback/callback_handle_return"], SKJ).after(CALLBACKS),
    Case::new(&["callback/nullable_callback_handle_return"], SKJ).after(CALLBACKS),
    Case::new(&["callback/callback_method_callback_handle_parameter"], SJ).after(CALLBACKS),
    Case::new(&["callback/callback_method_callback_handle_return"], SJ).after(CALLBACKS),
    Case::new(&["callback_return/nullable_callback_handle_return"], J)
        .named("callback_method_nullable_callback_handle_return")
        .after(CALLBACKS),
    Case::new(&["callback/callback_closure_parameter"], J).after(CLOSURES),
    Case::new(&["callback/callback_encoded_closure_parameter"], J).after(CALLBACKS),
    Case::new(&["callback/callback_direct_vector_closure_parameter"], J).after(CALLBACKS),
    Case::new(&["callback/callback_closure_return"], J).after(CLOSURES),
    Case::new(&["callback/returned_callback_closure_return"], J).after(CALLBACKS),
    Case::new(&["callback/callback_encoded_closure_return"], J).after(CALLBACKS),
    Case::new(&["callback/async_callback_string_return"], KJ).after(CALLBACKS),
    Case::new(&["callback/async_callback_return_shapes"], SKJ).after(CALLBACKS),
    Case::new(&["callback/async_callback_unit_result"], SK).after(CALLBACKS),
    Case::new(&["callback/async_callback_c_style_enum_result"], J).after(CALLBACKS),
    Case::new(&["callback/async_callback_returning_callback_handle"], SKJ).after(CALLBACKS),
    Case::new(&["callback/returned_async_callback_handle"], J).after(CALLBACKS),
    Case::new(&["callback/returned_async_callback_return_shapes"], J).after(CALLBACKS),
];
