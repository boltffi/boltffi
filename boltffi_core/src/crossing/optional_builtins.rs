#[cfg(feature = "url")]
pub use ::url;
#[cfg(feature = "uuid")]
pub use ::uuid;

#[cfg(feature = "uuid")]
#[doc(hidden)]
#[macro_export]
macro_rules! if_uuid {
    ($($tokens:tt)*) => { $($tokens)* };
}

#[cfg(not(feature = "uuid"))]
#[doc(hidden)]
#[macro_export]
macro_rules! if_uuid {
    ($($tokens:tt)*) => {};
}

#[cfg(feature = "url")]
#[doc(hidden)]
#[macro_export]
macro_rules! if_url {
    ($($tokens:tt)*) => { $($tokens)* };
}

#[cfg(not(feature = "url"))]
#[doc(hidden)]
#[macro_export]
macro_rules! if_url {
    ($($tokens:tt)*) => {};
}

#[cfg(feature = "duration")]
#[doc(hidden)]
#[macro_export]
macro_rules! if_duration {
    ($($tokens:tt)*) => { $($tokens)* };
}

#[cfg(not(feature = "duration"))]
#[doc(hidden)]
#[macro_export]
macro_rules! if_duration {
    ($($tokens:tt)*) => {};
}

#[cfg(feature = "system-time")]
#[doc(hidden)]
#[macro_export]
macro_rules! if_system_time {
    ($($tokens:tt)*) => { $($tokens)* };
}

#[cfg(not(feature = "system-time"))]
#[doc(hidden)]
#[macro_export]
macro_rules! if_system_time {
    ($($tokens:tt)*) => {};
}
