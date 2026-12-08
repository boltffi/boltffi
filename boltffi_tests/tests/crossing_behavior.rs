use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;

use boltffi::__private::{
    FfiBuf, FfiClosure, FfiFallible, FfiOption, FfiSpan, FfiSpanMut, FfiStatus, FfiWriteback,
    rustfuture::RustFuturePoll,
};
use boltffi_core::wire::{WireDecode, WireEncode};
use boltffi_tests::*;

fn decode_buf<T: WireDecode<Home>, Home>(buf: FfiBuf) -> T {
    let (value, _) = T::decode_from(unsafe { buf.as_byte_slice() }).unwrap();
    value
}

fn decode_direct_or_wire_vec<T: WireDecode<Home> + WireEncode<Home>, Home>(buf: FfiBuf) -> Vec<T> {
    if buf.align() == core::mem::align_of::<T>() {
        unsafe { buf.into_vec::<T>() }
    } else {
        decode_buf(buf)
    }
}

fn encode_buf<T: WireEncode<Home>, Home>(value: &T) -> FfiBuf {
    FfiBuf::wire_encode(value)
}

fn with_encoded<T: WireEncode<Home>, R, Home>(
    value: &T,
    call: impl FnOnce(*const u8, usize) -> R,
) -> R {
    let buf = encode_buf(value);
    call(buf.as_ptr(), buf.len())
}

fn with_encoded_pair<
    A: WireEncode<FirstHome>,
    B: WireEncode<SecondHome>,
    R,
    FirstHome,
    SecondHome,
>(
    first: &A,
    second: &B,
    call: impl FnOnce(*const u8, usize, *const u8, usize) -> R,
) -> R {
    with_encoded(first, |first_ptr, first_len| {
        with_encoded(second, |second_ptr, second_len| {
            call(first_ptr, first_len, second_ptr, second_len)
        })
    })
}

fn settle<T, E: WireDecode<Home>, Home>(fallible: FfiFallible<T>) -> Result<T, E> {
    fallible
        .settle()
        .expect("the call accepts its arguments")
        .map_err(decode_buf)
}

fn assert_ok(status: FfiStatus) {
    assert_eq!(status, FfiStatus::OK);
}

mod primitives {
    use super::*;

    #[test]
    fn scalar_widths_cross_directly() {
        assert_eq!(unsafe { boltffi_function_13boltffi_tests6add_i8(3, 4) }, 7);
        assert_eq!(unsafe { boltffi_function_13boltffi_tests6add_u8(3, 4) }, 7);
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests7add_i16(30, 40) },
            70
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests7add_u16(30, 40) },
            70
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests7add_i32(300, 400) },
            700
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests7add_u32(300, 400) },
            700
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests7add_i64(3000, 4000) },
            7000
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests7add_u64(3000, 4000) },
            7000
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests9add_isize(5, 6) },
            11
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests9add_usize(5, 6) },
            11
        );
    }

    #[test]
    fn direct_ref_mut_and_void_crossings_run() {
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests10mix_floats(2.0, 3.5) },
            9.0
        );
        assert!(unsafe { boltffi_function_13boltffi_tests6toggle(false) });
        assert_eq!(unsafe { boltffi_function_13boltffi_tests8read_ref(42) }, 42);
        let mut bumped = 9;
        assert_ok(unsafe { boltffi_function_13boltffi_tests13bump_in_place(&mut bumped) });
        assert_eq!(bumped, 10);
        boltffi_function_13boltffi_tests4noop();
    }
}

mod bytes {
    use super::*;

    #[test]
    fn byte_inputs_and_returns_cross_as_bytes() {
        let data = vec![1u8, 2, 3, 4];
        assert_eq!(
            with_encoded(&data, |ptr, len| unsafe {
                boltffi_function_13boltffi_tests8byte_sum(FfiSpan { ptr, len })
            }),
            10
        );
        assert_eq!(
            with_encoded(&data, |ptr, len| unsafe {
                boltffi_function_13boltffi_tests17borrowed_byte_sum(FfiSpan { ptr, len })
            }),
            10
        );
        let echoed = with_encoded(&data, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests10echo_bytes(FfiSpan { ptr, len })
        });
        assert_eq!(decode_buf::<Vec<u8>, _>(echoed), data);
    }

    #[test]
    fn mutable_byte_slice_writes_into_current_buffer() {
        let mut input = vec![0u8; 6];
        let written = unsafe {
            boltffi_function_13boltffi_tests10fill_bytes(FfiSpanMut {
                ptr: input.as_mut_ptr(),
                len: input.len(),
            })
        };
        assert_eq!(written, 6);
        assert_eq!(input, vec![1, 4, 7, 10, 13, 16]);
    }
}

mod strings {
    use super::*;

    #[test]
    fn string_value_ref_and_mut_crossings_use_wire_bytes() {
        let shouted = with_encoded(&"hello".to_string(), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests5shout(FfiSpan { ptr, len })
        });
        assert_eq!(decode_buf::<String, _>(shouted), "HELLO");

        let borrowed_len = with_encoded(&"hello".to_string(), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests12borrowed_len(FfiSpan { ptr, len })
        });
        assert_eq!(borrowed_len, 5);

        let mut writeback = FfiWriteback::default();
        with_encoded_pair(
            &"base".to_string(),
            &":suffix".to_string(),
            |text_ptr, text_len, suffix_ptr, suffix_len| {
                writeback.input = FfiSpan {
                    ptr: text_ptr,
                    len: text_len,
                };
                assert_ok(unsafe {
                    boltffi_function_13boltffi_tests7rewrite(
                        &mut writeback,
                        FfiSpan {
                            ptr: suffix_ptr,
                            len: suffix_len,
                        },
                    )
                });
            },
        );
        assert_eq!(decode_buf::<String, _>(writeback.output), "base:suffix");
    }
}

mod records {
    use super::*;

    #[test]
    fn direct_record_functions_keep_c_layout_values() {
        let mut rect = unsafe { boltffi_function_13boltffi_tests9make_rect(1.0, 2.0, 3.0, 4.0) };
        assert_eq!(
            rect,
            FixtureRect {
                x: 1.0,
                y: 2.0,
                width: 3.0,
                height: 4.0,
            }
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests9rect_area(rect) },
            12.0
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests6rect_x(&rect) },
            1.0
        );
        assert_ok(unsafe { boltffi_function_13boltffi_tests19scale_rect_in_place(&mut rect, 2.0) });
        assert_eq!(rect.width, 6.0);
        assert_eq!(rect.height, 8.0);
    }

    #[test]
    fn encoded_record_functions_roundtrip_wire_values() {
        let record = FixtureMessageRecord {
            label: "old".to_string(),
            anchor: FixturePoint { x: 2.0, y: 3.0 },
            status: FixtureStatus::Completed,
        };
        let description = with_encoded(&record, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests16describe_message(FfiSpan { ptr, len })
        });
        assert_eq!(decode_buf::<String, _>(description), "old:2:3:Completed");

        let label_len = with_encoded(&record, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests10peek_label(FfiSpan { ptr, len })
        });
        assert_eq!(label_len, 3);

        let mut writeback = FfiWriteback::default();
        with_encoded_pair(
            &record,
            &"new".to_string(),
            |record_ptr, record_len, label_ptr, label_len| {
                writeback.input = FfiSpan {
                    ptr: record_ptr,
                    len: record_len,
                };
                assert_ok(unsafe {
                    boltffi_function_13boltffi_tests7relabel(
                        &mut writeback,
                        FfiSpan {
                            ptr: label_ptr,
                            len: label_len,
                        },
                    )
                });
            },
        );
        assert_eq!(
            decode_buf::<FixtureMessageRecord, _>(writeback.output),
            FixtureMessageRecord {
                label: "new".to_string(),
                anchor: FixturePoint { x: 2.0, y: 3.0 },
                status: FixtureStatus::Completed,
            }
        );
    }

    #[test]
    fn encoded_record_constructor_returns_expected_record() {
        let message = with_encoded(&"made".to_string(), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests12make_message(FfiSpan { ptr, len })
        });
        assert_eq!(
            decode_buf::<FixtureMessageRecord, _>(message),
            FixtureMessageRecord {
                label: "made".to_string(),
                anchor: FixturePoint { x: 5.0, y: 8.0 },
                status: FixtureStatus::Active,
            }
        );
    }
}

mod enums_and_options {
    use super::*;

    #[test]
    fn c_style_enum_crosses_as_its_repr() {
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests11next_status(FixtureStatus::Pending as i32) },
            FixtureStatus::Active as i32
        );
    }

    #[test]
    fn data_enum_crosses_through_wire() {
        let shape = FixtureShape::Rect {
            width: 3.0,
            height: 4.0,
        };
        let area = with_encoded(&shape, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests4area(FfiSpan { ptr, len })
        });
        assert_eq!(area, 12.0);

        let widened = with_encoded(&FixtureShape::Line(5.0), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests5widen(FfiSpan { ptr, len }, 2.0)
        });
        assert_eq!(
            decode_buf::<FixtureShape, _>(widened),
            FixtureShape::Line(7.0)
        );
    }

    #[test]
    fn an_optional_c_style_enum_crosses_encoded_on_native() {
        let present = with_encoded(&Some(FixtureStatus::Active), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests12status_after(FfiSpan { ptr, len })
        });
        let absent = with_encoded(&None::<FixtureStatus>, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests12status_after(FfiSpan { ptr, len })
        });

        assert_eq!(
            decode_buf::<Option<FixtureStatus>, _>(present),
            Some(FixtureStatus::Completed)
        );
        assert_eq!(decode_buf::<Option<FixtureStatus>, _>(absent), None);
    }

    #[test]
    fn options_cover_scalar_encoded_and_direct_record_shapes() {
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests19simple_maybe_double(4) }.into_option(),
            Some(8)
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests12maybe_double(FfiOption::some(5)) }
                .into_option(),
            Some(10)
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests12maybe_double(FfiOption::none()) }
                .into_option(),
            None
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests11maybe_scale(FfiOption::some(4.0)) }
                .into_option(),
            Some(6.0)
        );

        assert_eq!(
            decode_buf::<Option<FixturePoint>, _>(unsafe {
                boltffi_function_13boltffi_tests11maybe_point(true)
            }),
            Some(FixturePoint { x: 2.0, y: 3.0 })
        );

        let rect = FixtureRect {
            x: 9.0,
            y: 8.0,
            width: 7.0,
            height: 6.0,
        };
        let direct = with_encoded(&Some(rect), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests15point_or_origin(FfiSpan { ptr, len })
        });
        assert_eq!(direct, rect);

        let label = with_encoded(&Some("tag".to_string()), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests11maybe_label(FfiSpan { ptr, len })
        });
        assert_eq!(
            decode_buf::<Option<String>, _>(label),
            Some("tag:seen".to_string())
        );
    }
}

mod vectors_and_collections {
    use super::*;

    #[test]
    fn direct_and_encoded_vectors_cross_correctly() {
        let values = [1u32, 2, 3, 4];
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests7sum_u32(FfiSpan::of(&values)) },
            10
        );

        let floats = [2.0f64, 4.0, 6.0];
        let halved = unsafe { boltffi_function_13boltffi_tests9halve_f64(FfiSpan::of(&floats)) };
        assert_eq!(
            decode_direct_or_wire_vec::<f64, _>(halved),
            vec![1.0, 2.0, 3.0]
        );

        let rects = [
            FixtureRect {
                x: 1.0,
                y: 1.0,
                width: 2.0,
                height: 2.0,
            },
            FixtureRect {
                x: -1.0,
                y: 0.0,
                width: 1.0,
                height: 5.0,
            },
        ];
        let bounds = unsafe { boltffi_function_13boltffi_tests12bounding_box(FfiSpan::of(&rects)) };
        assert_eq!(
            bounds,
            FixtureRect {
                x: -1.0,
                y: 0.0,
                width: 4.0,
                height: 5.0,
            }
        );

        let joined = with_encoded(&vec!["a".to_string(), "b".to_string()], |ptr, len| unsafe {
            boltffi_function_13boltffi_tests11join_labels(FfiSpan { ptr, len })
        });
        assert_eq!(decode_buf::<String, _>(joined), "a|b");

        let split = with_encoded(&"a|b|c".to_string(), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests12split_labels(FfiSpan { ptr, len })
        });
        assert_eq!(
            decode_buf::<Vec<String>, _>(split),
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );

        let statuses = unsafe { boltffi_function_13boltffi_tests8statuses(4) };
        assert_eq!(
            decode_direct_or_wire_vec::<i32, _>(statuses),
            vec![
                FixtureStatus::Pending as i32,
                FixtureStatus::Active as i32,
                FixtureStatus::Completed as i32,
                FixtureStatus::Failed as i32,
            ]
        );
    }

    #[test]
    fn maps_tuples_and_nested_options_cross_through_wire() {
        let labels = HashMap::from([("one".to_string(), 1), ("two".to_string(), 2)]);
        let total = with_encoded(&labels, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests5tally(FfiSpan { ptr, len })
        });
        assert_eq!(total, 3);

        let inverted = with_encoded(&labels, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests6invert(FfiSpan { ptr, len })
        });
        assert_eq!(
            decode_buf::<HashMap<String, i32>, _>(inverted),
            HashMap::from([("eno".to_string(), -1), ("owt".to_string(), -2)])
        );

        let pair = with_encoded(&"label".to_string(), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests7pair_up(7, FfiSpan { ptr, len })
        });
        assert_eq!(
            decode_buf::<(i32, String), _>(pair),
            (14, "label:7".to_string())
        );

        let nested = vec![Some("ab".to_string()), None, Some("cde".to_string())];
        let length = with_encoded(&nested, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests4deep(FfiSpan { ptr, len })
        });
        assert_eq!(length, 5);
    }
}

mod custom_types {
    use boltffi::__private::take_last_error;

    use super::*;

    #[test]
    fn a_custom_over_a_number_crosses_in_the_number_slot() {
        let shifted = unsafe { boltffi_function_13boltffi_tests13shift_instant(1000, 250) };

        assert_eq!(shifted, 1250);
    }

    #[test]
    fn a_number_the_custom_refuses_is_rejected_and_reported() {
        take_last_error();

        let shifted = unsafe { boltffi_function_13boltffi_tests13shift_instant(-1, 250) };

        assert_eq!(shifted, 0);
        let reported = take_last_error().expect("the refused number is reported");
        assert!(reported.starts_with("when: custom conversion failed"));
    }

    #[test]
    fn a_borrowed_custom_crosses_as_its_encoding() {
        let millis = with_encoded(&1000_i64, |ptr, len| unsafe {
            boltffi_function_13boltffi_tests14instant_millis(FfiSpan { ptr, len })
        });

        assert_eq!(millis, 1000);
    }

    #[test]
    fn a_mutably_borrowed_custom_is_written_back_as_its_encoding() {
        let mut writeback = FfiWriteback::default();
        with_encoded(&1000_i64, |ptr, len| {
            writeback.input = FfiSpan { ptr, len };
            assert_ok(unsafe {
                boltffi_function_13boltffi_tests15advance_instant(&mut writeback, 250)
            });
        });

        assert_eq!(decode_buf::<i64, _>(writeback.output), 1250);
    }

    #[test]
    fn optional_and_vector_customs_carry_their_representation_encoded() {
        assert_eq!(
            decode_buf::<Option<i64>, _>(unsafe {
                boltffi_function_13boltffi_tests13maybe_instant(true)
            }),
            Some(1234)
        );
        assert_eq!(
            decode_buf::<Option<i64>, _>(unsafe {
                boltffi_function_13boltffi_tests13maybe_instant(false)
            }),
            None
        );
        assert_eq!(
            decode_buf::<Vec<i64>, _>(unsafe { boltffi_function_13boltffi_tests8instants(3) }),
            vec![0, 1000, 2000]
        );
    }
}

mod asynchronous {
    use super::*;

    extern "C" fn noop(_: u64, _: RustFuturePoll) {}

    #[test]
    fn async_direct_completion_returns_value() {
        let future = unsafe { boltffi_function_13boltffi_tests9async_add(20, 22) };
        unsafe { boltffi_async_function_13boltffi_tests9async_add_poll(future, 0, noop) };
        let mut status = FfiStatus::OK;
        let value = unsafe {
            boltffi_async_function_13boltffi_tests9async_add_complete(future, &mut status)
        };
        assert_ok(status);
        assert_eq!(value, 42);
        unsafe { boltffi_async_function_13boltffi_tests9async_add_free(future) };
    }

    #[test]
    fn async_encoded_completion_returns_value() {
        let future = with_encoded(&"Ali".to_string(), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests11async_greet(FfiSpan { ptr, len })
        });
        unsafe { boltffi_async_function_13boltffi_tests11async_greet_poll(future, 0, noop) };
        let mut status = FfiStatus::OK;
        let value = unsafe {
            boltffi_async_function_13boltffi_tests11async_greet_complete(future, &mut status)
        };
        assert_ok(status);
        assert_eq!(decode_buf::<String, _>(value), "hello Ali");
        unsafe { boltffi_async_function_13boltffi_tests11async_greet_free(future) };
    }

    #[test]
    fn async_direct_record_completion_returns_value() {
        let future = unsafe { boltffi_function_13boltffi_tests15async_make_rect(2.0, -3.0) };
        unsafe { boltffi_async_function_13boltffi_tests15async_make_rect_poll(future, 0, noop) };
        let mut status = FfiStatus::OK;
        let rect = unsafe {
            boltffi_async_function_13boltffi_tests15async_make_rect_complete(future, &mut status)
        };
        assert_ok(status);
        assert_eq!(
            rect,
            FixtureRect {
                x: 2.0,
                y: -3.0,
                width: 3.0,
                height: 4.0,
            }
        );
        unsafe { boltffi_async_function_13boltffi_tests15async_make_rect_free(future) };
    }

    #[test]
    fn async_void_completion_sets_ok_status() {
        let future = boltffi_function_13boltffi_tests10async_ping();
        unsafe { boltffi_async_function_13boltffi_tests10async_ping_poll(future, 0, noop) };
        let mut status = FfiStatus::INTERNAL_ERROR;
        unsafe { boltffi_async_function_13boltffi_tests10async_ping_complete(future, &mut status) };
        assert_ok(status);
        unsafe { boltffi_async_function_13boltffi_tests10async_ping_free(future) };
    }
}

mod closures {
    use super::*;

    unsafe extern "C" fn add_three(_: *mut c_void, value: u32) -> u32 {
        value + 3
    }

    unsafe extern "C" fn uppercase(_: *mut c_void, label: FfiSpan) -> FfiBuf {
        let bytes = unsafe { label.as_slice() };
        let text = decode_buf::<String, _>(FfiBuf::from_vec(bytes.to_vec()));
        FfiBuf::wire_encode(&text.to_uppercase())
    }

    unsafe extern "C" fn release(_: *mut c_void) {}

    #[test]
    fn closure_parameters_call_back_into_foreign_functions() {
        let add_three = || FfiClosure::new(add_three as _, ptr::null_mut(), release);
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests5apply(add_three(), 10) },
            23
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests11apply_boxed(add_three(), 10) },
            26
        );
        assert_eq!(
            unsafe {
                boltffi_function_13boltffi_tests14apply_optional(
                    FfiClosure::present(add_three()),
                    10,
                )
            },
            13
        );
        assert_eq!(
            unsafe { boltffi_function_13boltffi_tests14apply_optional(FfiClosure::absent(), 10) },
            10
        );
    }

    #[test]
    fn returned_closures_cross_as_one_value_the_caller_releases() {
        let (call, owner) = unsafe { boltffi_function_13boltffi_tests10make_adder(5) }
            .into_present()
            .expect("a returned closure is present")
            .into_owned();
        assert_eq!(unsafe { call(owner.context(), 7) }, 12);

        let (call, owner) = unsafe { boltffi_function_13boltffi_tests16make_boxed_adder(6) }
            .into_present()
            .expect("a returned boxed closure is present")
            .into_owned();
        assert_eq!(unsafe { call(owner.context(), 8) }, 14);
    }

    #[test]
    fn fallible_returned_closures_cross_inside_one_outcome() {
        let adder = settle::<_, String, _>(unsafe {
            boltffi_function_13boltffi_tests14try_make_adder(false)
        })
        .expect("the adder is available");
        let (call, owner) = adder
            .into_present()
            .expect("a successful closure is present")
            .into_owned();
        assert_eq!(unsafe { call(owner.context(), 4) }, 5);

        let failure = settle::<_, String, _>(unsafe {
            boltffi_function_13boltffi_tests14try_make_adder(true)
        });
        assert_eq!(failure.err().as_deref(), Some("adder unavailable"));
    }

    #[test]
    fn encoded_closure_parameters_move_wire_values_both_directions() {
        let result = with_encoded(&"hello".to_string(), |ptr, len| unsafe {
            boltffi_function_13boltffi_tests9map_label(
                FfiClosure::new(uppercase as _, ptr::null_mut(), release),
                FfiSpan { ptr, len },
            )
        });
        assert_eq!(decode_buf::<String, _>(result), "HELLO:IN");
    }
}

mod results {
    use std::error::Error;

    use super::*;

    #[test]
    fn thiserror_record_errors_cross_the_ffi_boundary() {
        let success = unsafe { boltffi_function_13boltffi_tests11try_service(false) };
        assert_eq!(settle::<_, FixtureServiceError, _>(success).ok(), Some(42));

        let failure = unsafe { boltffi_function_13boltffi_tests11try_service(true) };
        let Err(error) = settle::<_, FixtureServiceError, _>(failure) else {
            panic!("a failing service returns its error");
        };
        let rust_error: &dyn Error = &error;

        assert_eq!(error.message, "unavailable");
        assert_eq!(rust_error.to_string(), "request failed: unavailable");
    }

    #[test]
    fn fallible_direct_and_encoded_success_values_share_the_result_slot() {
        let divided = unsafe { boltffi_function_13boltffi_tests10try_divide(12, 3) };
        assert_eq!(settle::<_, String, _>(divided), Ok(4));

        let rect = unsafe { boltffi_function_13boltffi_tests8try_rect(false) };
        assert_eq!(
            settle::<_, String, _>(rect),
            Ok(FixtureRect {
                x: 1.0,
                y: 2.0,
                width: 3.0,
                height: 4.0,
            })
        );

        let message = unsafe { boltffi_function_13boltffi_tests11try_message(false) };
        assert_eq!(
            settle::<_, String, _>(message).map(decode_buf::<FixtureMessageRecord, _>),
            Ok(FixtureMessageRecord {
                label: "ok".to_string(),
                anchor: FixturePoint { x: 1.0, y: 1.5 },
                status: FixtureStatus::Completed,
            })
        );
    }

    #[test]
    fn fallible_errors_return_encoded_error_buffers() {
        let divided = unsafe { boltffi_function_13boltffi_tests10try_divide(12, 0) };
        assert_eq!(
            settle::<_, String, _>(divided),
            Err("divide by zero".to_string())
        );

        let status = unsafe { boltffi_function_13boltffi_tests14try_status_err(-1) };
        assert_eq!(
            settle::<_, FixtureStatus, _>(status),
            Err(FixtureStatus::Failed)
        );

        let shape = unsafe { boltffi_function_13boltffi_tests13try_shape_err(-5) };
        assert_eq!(
            settle::<_, FixtureShape, _>(shape),
            Err(FixtureShape::Line(5.0))
        );
    }
}
