/// An exported class `#[export(single_threaded)]` declares, which a `&mut self`
/// method may borrow.
#[diagnostic::on_unimplemented(
    message = "BoltFFI: a `&mut self` method needs `#[export(single_threaded)]` on its class's struct or enum `{Self}`, since a thread-safe class can be borrowed from many threads at once"
)]
pub trait SingleThreadedClass {}

/// A type `#[data]` or `#[error]` declares, which a `#[data(impl)]` block
/// adds methods to.
#[diagnostic::on_unimplemented(
    message = "`#[data(impl)]` adds methods to a `#[data]` type, and `{Self}` is not one",
    note = "use `#[export] impl` on the `impl` block of an exported class; a custom type takes no methods block"
)]
pub trait DeclaredData {}
