// SPDX-License-Identifier: MIT
//! Where this project changes what the games do, each in a file of its own, with the addresses
//! for the lifter under `[binary.patch]` in the games' manifests. How each was found is in
//! docs/notes/.
//!
//! Patches are made from the runtime's means:
//!
//! - hooks: a wrapper in place of a function of the game (`dispatch::hook`); it is entered as
//!   the function would be and calls the lifted original;
//! - points: code run before an instruction, on the whole CPU state (`dispatch::on_point`);
//! - operands: a constant of an instruction read from guest memory, which a patch fills;
//! - code: instruction bytes replaced, for every run;
//! - and the game's data, written once it is loaded (`loaded`).

pub mod tropico1;
pub mod tropico2;
