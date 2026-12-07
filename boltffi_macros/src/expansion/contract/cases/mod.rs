mod basic;
mod callbacks;
mod classes_streams;
mod closures;
mod expander;
mod functions_params;
mod records_enums;
mod returns_custom;

use crate::expansion::testing::{self, Case, Target};

const GROUPS: &[&[Case]] = &[
    basic::CASES,
    callbacks::CASES,
    classes_streams::CASES,
    closures::CASES,
    expander::CASES,
    functions_params::CASES,
    records_enums::CASES,
    returns_custom::CASES,
];

#[test]
fn cases_expand() {
    testing::run(GROUPS);
}

#[test]
fn native_cases_compile() {
    testing::compiles(GROUPS, Target::Native);
}

#[test]
fn wasm32_cases_compile() {
    testing::compiles(GROUPS, Target::Wasm32);
}
