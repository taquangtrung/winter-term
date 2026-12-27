//! The debugger's side of Winter: a program run under a debug adapter over
//! the Debug Adapter Protocol, stopped at breakpoints, stepped, and looked
//! into. Nothing here draws or knows of the window.
//!
//! - [`adapters`]: the debug adapters known, where they are, and what
//!   installs one.
//! - [`breakpoints`]: where programs are to stop, kept between runs.
//! - [`client`]: a running adapter, and the messages to and from it.
//! - [`launch`]: what can be debugged in a project, and how.
//! - [`protocol`]: what the messages say, read into plain values.
//! - [`session`]: one program being debugged.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod adapters;
pub mod breakpoints;
pub mod client;
pub mod launch;
pub mod protocol;
pub mod session;
