//! Lightsmith's eyes: Mirage, Cactus Compute's 22 MB vision model, run on the CPU.
//!
//! One pass over a picture gives a scene description, named objects with boxes and masks, the text in it, how the
//! objects sit relative to each other, and answers to small questions (a choice, a count, a short text). Boxes use a
//! 0 to 1000 scale relative to the picture.
//!
//! Lamplight can't run Mirage (its own architecture and engine), so it runs on Cactus's engine library inside a small
//! helper program, `lightsmith-vision`: a crash in the engine never takes the brain down, and the graphics card is
//! never touched. The brain talks to it through [`client::Helper`]. See `MAP.md` beside this crate.
//!
//! Off by default: nothing here runs, and nothing is downloaded, until a caller asks for it.
//!
//! Model and engine: Mirage and the Cactus engine by Cactus Compute, Apache-2.0
//! (huggingface.co/Cactus-Compute/mirage, huggingface.co/Cactus-Compute/cactus). Lightsmith downloads pinned,
//! checksummed copies; it does not ship them.

pub mod cactus;
pub mod client;
pub mod cpu;
pub mod engine;
pub mod fetch;
pub mod frame;
pub mod look;
pub mod options;
pub mod protocol;
pub mod server;
pub mod threads;
mod zip;

pub use engine::Engine;
pub use frame::Frame;
pub use options::Options;
