//! Better Files' sandbox, the part shared by the program that asks for it
//! (`files-preview`) and the launcher that makes it (`better-files-sandbox`,
//! installed as `/usr/libexec/better-files/sandbox`; ticket 331, ADR 0049).
//!
//! - [`args`]: the bubblewrap arguments, one rule for every sandbox.
//! - [`seccomp`]: the filters.
//! - [`launcher`]: what the launcher accepts, checked before it runs
//!   bubblewrap, so the one program AppArmor lets make a user namespace can
//!   make no sandbox but these.

pub mod args;
pub mod launcher;
pub mod seccomp;
